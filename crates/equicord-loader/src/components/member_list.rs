//! Live native Member List (`equicord.ui.memberList`) decorator injection hook.
//!
//! Hooks Phoenix's `MemberList::render` (located uniquely via the
//! `"member-list-heading"` string anchor — zero hex byte patterns). When
//! visible `member_list` extensions exist in `api::extensions`, wraps the
//! returned 32-byte `AnyElement` in a vertical `flex_col` with a compact
//! decorator strip at the top of the member list sidebar whose clicks dispatch
//! `equicord:extension-click`.

#[cfg(target_arch = "aarch64")]
use core::ffi::c_void;
use std::collections::HashSet;
use std::sync::atomic::AtomicUsize;
use std::sync::Mutex;

use serde_json::json;

#[cfg(target_arch = "aarch64")]
use crate::components::gpui::Div;
use crate::components::gpui::{self, Gpui};
use crate::utils::image::Image;

#[cfg(target_arch = "aarch64")]
static MEMBER_LIST_TRAMP: AtomicUsize = AtomicUsize::new(0);

const MAX_MEMBER_LIST_ITEMS: usize = 6;

static INTERNED: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);

fn intern(s: &str) -> &'static str {
    let mut guard = INTERNED.lock().unwrap_or_else(|e| e.into_inner());
    let set = guard.get_or_insert_with(HashSet::new);
    if let Some(&existing) = set.get(s) {
        return existing;
    }
    let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
    set.insert(leaked);
    leaked
}

/// Locate Phoenix's `MemberList::render` via `"member-list-heading"`.
pub fn locate_member_list_render(image: &Image) -> Result<usize, String> {
    let mut hits: Vec<usize> = image
        .find(b"member-list-heading")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect();
    hits.sort_unstable();
    hits.dedup();
    match hits[..] {
        [target] => Ok(target),
        _ => Err(format!("MemberList::render not unique ({} matches)", hits.len())),
    }
}

fn on_member_list_click(arg: &'static str) {
    let mut parts = arg.splitn(3, '\x1f');
    let (Some(slot), Some(owner), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
        return;
    };
    let ctx = crate::api::extensions::live_context();
    let mut payload = json!({
        "slot": slot,
        "owner": owner,
        "id": id,
    });
    if ctx.channel_id != 0 {
        payload["channelId"] = json!(ctx.channel_id.to_string());
    }
    if ctx.guild_id != 0 {
        payload["guildId"] = json!(ctx.guild_id.to_string());
    }
    if ctx.user_id != 0 {
        payload["userId"] = json!(ctx.user_id.to_string());
    }
    crate::bridge::dispatch_event("equicord:extension-click", payload);
}

fn short_label(entry: &crate::api::extensions::ExtensionEntry, max_chars: usize) -> String {
    let raw = entry.meta["label"]
        .as_str()
        .or_else(|| entry.meta["text"].as_str())
        .or_else(|| entry.meta["tooltip"].as_str())
        .or_else(|| entry.meta["title"].as_str())
        .unwrap_or(&entry.id)
        .trim();
    if raw.is_empty() {
        entry.id.clone()
    } else if raw.chars().count() > max_chars {
        let mut s: String = raw.chars().take(max_chars.saturating_sub(1)).collect();
        s.push('…');
        s
    } else {
        raw.to_owned()
    }
}

#[cfg(target_arch = "aarch64")]
fn on_member_list_left_click(arg: &'static str, _app: *mut c_void) {
    on_member_list_click(arg);
}

#[cfg(target_arch = "aarch64")]
fn is_member_list_header_entry(
    entry: &crate::api::extensions::ExtensionEntry,
    guild_str: &str,
    ch_str: &str,
) -> bool {
    let is_header = entry.owner == "MemberCount"
        || entry.meta["header"].as_bool() == Some(true)
        || entry.meta["position"].as_str() == Some("header");
    if !is_header {
        return false;
    }
    crate::api::extensions::entry_matches_context(entry, "", ch_str, guild_str, "")
}

#[cfg(target_arch = "aarch64")]
fn member_count_display_text(entry: &crate::api::extensions::ExtensionEntry) -> Option<String> {
    if let Some(tip) = entry.meta["tooltip"].as_str().map(str::trim).filter(|s| s.contains('·')) {
        return Some(tip.to_owned());
    }
    if let Some(txt) = entry.meta["text"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        return Some(txt.to_owned());
    }
    None
}

#[cfg(target_arch = "aarch64")]
extern "C" fn eq_member_list_post(out: *mut [u64; 4]) {
    if out.is_null() || !gpui::is_ready() {
        return;
    }
    // SAFETY: `out` holds the initialized 32-byte `AnyElement` written by `MemberList::render`.
    let orig = unsafe { *out };
    if orig[0] == 0 {
        return;
    }
    let ctx = crate::api::extensions::live_context();
    let guild_str = if ctx.guild_id != 0 { ctx.guild_id.to_string() } else { String::new() };
    let ch_str = if ctx.channel_id != 0 { ctx.channel_id.to_string() } else { String::new() };

    // Only keep true list-header items (such as `MemberCount`); do NOT merge global
    // `nickname_icon`s or per-member row decorators into the top of the member list.
    let entries: Vec<_> = crate::api::extensions::visible_for_slot("member_list")
        .into_iter()
        .filter(|e| is_member_list_header_entry(e, &guild_str, &ch_str))
        .filter(|e| e.owner != "MemberCount" || member_count_display_text(e).is_some())
        .collect();
    if entries.is_empty() {
        return;
    }

    let g = Gpui;
    let percent_100 = (u64::from(1.0f32.to_bits()) << 32) | 2;
    let mut outer = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.put(style.layout.size, [percent_100; 2]);
        style.flex_grow(1.0);
        style.px::<2>(style.layout.min_size, 0.0);
        style.put(style.layout.overflow, [2u8; 2]);
    });

    // Lazily allocate `strip` only when at least one item is actually added so we never leak
    // an unused host `Div`.
    let mut strip: Option<Div> = None;
    let mut rendered_any = false;
    for entry in entries.iter().take(MAX_MEMBER_LIST_ITEMS) {
        let arg = intern(&format!("member_list\x1f{}\x1f{}", entry.owner, entry.id));

        // Render `MemberCount` as compact muted inline text (never a giant gray Mana button).
        if entry.owner == "MemberCount" {
            let Some(count_text) = member_count_display_text(entry) else {
                continue;
            };
            let mut s = strip.take().unwrap_or_else(|| {
                g.style(g.flex(g.div()), |style| {
                    style.width(1.0);
                    style.flex_shrink(0.0);
                    style.put(style.layout.flex_wrap, 1u8);
                    style.px::<1>(style.layout.padding, 6.0);
                    style.px::<1>(style.layout.padding + 8, 12.0);
                    style.px::<1>(style.layout.padding + 16, 4.0);
                    style.px::<1>(style.layout.padding + 24, 16.0);
                    style.px::<2>(style.layout.gap, 6.0);
                    style.put(style.layout.align_items, 4u8);
                })
            });
            let mut row = g.style(g.flex(g.div()), |style| {
                style.px::<1>(style.layout.padding, 2.0);
                style.px::<1>(style.layout.padding + 8, 6.0);
                style.px::<1>(style.layout.padding + 16, 2.0);
                style.px::<1>(style.layout.padding + 24, 4.0);
                style.px::<2>(style.layout.gap, 6.0);
                style.put(style.layout.align_items, 4u8);
                style.px::<4>(style.layout.corner_radii, 4.0);
            });
            row = g.hover_background(row, [0.0, 0.0, 1.0, 0.06]);
            row = g.attach_left_click(row, arg, on_member_list_left_click);
            let dot = g.style(g.div(), |style| {
                style.px::<2>(style.layout.size, 7.0);
                style.flex_shrink(0.0);
                style.px::<4>(style.layout.corner_radii, 3.5);
                style.background([0.388, 0.62, 0.45, 1.0]); // Discord online green dot
            });
            let label = g.text(intern(&count_text), 11.5, 600.0, [0.65, 0.06, 0.66, 1.0]);
            row = g.child(g.child(row, dot), label);
            s = g.child(s, row);
            strip = Some(s);
            rendered_any = true;
            continue;
        }

        if entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
            let owner = intern(&entry.owner);
            let id = intern(&entry.id);
            let rendered = crate::components::settings::tabs::plugins::render_extension_node(
                &g,
                "member_list",
                owner,
                id,
                &entry.meta["node"],
            );
            outer = g.child(outer, rendered);
            rendered_any = true;
            continue;
        }

        let mut s = strip.take().unwrap_or_else(|| {
            g.style(g.flex(g.div()), |style| {
                style.width(1.0);
                style.flex_shrink(0.0);
                style.put(style.layout.flex_wrap, 1u8);
                style.px::<4>(style.layout.padding, 6.0);
                style.px::<2>(style.layout.gap, 4.0);
                style.put(style.layout.align_items, 4u8);
            })
        });
        let icon = g.valid_icon(&entry.meta).map(intern);
        let has_label = entry.meta["label"]
            .as_str()
            .or_else(|| entry.meta["text"].as_str())
            .is_some_and(|t| !t.trim().is_empty());
        let icon_only = entry.meta["iconOnly"].as_bool().unwrap_or(!has_label)
            && entry.meta["showLabel"].as_bool() != Some(true);
        if let (Some(icon_path), true) = (icon, icon_only) {
            let tooltip = intern(&short_label(entry, 32));
            let (color, hover, bg) = Gpui::slot_icon_colors(&entry.meta);
            let btn = g.slot_icon_button(
                arg,
                tooltip,
                icon_path,
                26.0,
                16.0,
                4.0,
                color,
                hover,
                bg,
                on_member_list_click,
            );
            s = g.child(s, btn);
        } else {
            let label = intern(&short_label(entry, 22));
            let variant = Gpui::slot_button_variant(&entry.meta);
            s = g.button_for_icon(s, arg, label, variant, 0, icon, on_member_list_click);
        }
        strip = Some(s);
        rendered_any = true;
    }

    if let Some(s) = strip {
        outer = g.child(outer, s);
    }
    if !rendered_any {
        // Still attach `orig` into `outer` so `outer` is not leaked, or pass through cleanly.
        let outer = g.push_any(outer, orig);
        g.into_any(outer, out.cast());
        return;
    }
    let body = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.put(style.layout.size, [percent_100; 2]);
        style.flex_grow(1.0);
        style.px::<2>(style.layout.min_size, 0.0);
        style.put(style.layout.overflow, [2u8; 2]);
    });
    let body = g.push_any(body, orig);
    let outer = g.child(outer, body);
    // SAFETY: `orig` was moved into `body` -> `outer`; `into_any` replaces `*out` with the wrapped `AnyElement`.
    g.into_any(outer, out.cast());
}

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_member_list_entry();
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C" fn eq_member_list_try_collapse(out: *mut u8) -> u32 {
    if out.is_null() || !gpui::is_ready() {
        return 0;
    }
    if crate::api::settings_model::get_or("plugins.CollapsibleUI.enabled", false)
        && crate::api::settings_model::get_or("plugins.CollapsibleUI.membersListCollapsed", false)
    {
        let g = Gpui;
        g.into_any(g.div(), out);
        return 1;
    }
    0
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_member_list_entry",
    ".p2align 2",
    "_eq_member_list_entry:",
    "    stp x29, x30, [sp, #-64]!",
    "    mov x29, sp",
    "    stp x19, x20, [sp, #16]",
    "    stp x0, x1, [sp, #32]",
    "    str x2, [sp, #48]",
    "    mov x19, x8",
    "    mov x0, x8",
    "    bl _eq_member_list_try_collapse",
    "    cbnz w0, 1f",
    "    ldp x0, x1, [sp, #32]",
    "    ldr x2, [sp, #48]",
    "    mov x8, x19",
    "    adrp x16, {tramp}@PAGE",
    "    ldr x16, [x16, {tramp}@PAGEOFF]",
    "    blr x16",
    "    mov x0, x19",
    "    bl {post}",
    "1:",
    "    ldp x19, x20, [sp, #16]",
    "    ldp x29, x30, [sp], #64",
    "    ret",
    tramp = sym MEMBER_LIST_TRAMP,
    post = sym eq_member_list_post,
);

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    use crate::utils::hook::Hook;
    let target = match locate_member_list_render(image) {
        Ok(t) => t,
        Err(err) => return format!("member_list: {err}"),
    };
    // SAFETY: `target` is Phoenix's `MemberList::render` (zero stack args, `x0..x2`, `x8` sret
    // `AnyElement`); `_eq_member_list_entry` preserves `x0..x2` and `x8`.
    let hook = match unsafe { Hook::install(target, eq_member_list_entry as *const () as usize, &MEMBER_LIST_TRAMP) } {
        Ok(h) => h,
        Err(err) => return format!("member_list: hook install failed at {target:#x}: {err}"),
    };
    std::mem::forget(hook);
    format!(
        "member_list: hooked MemberList::render at {:#x}",
        target - image.base
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_member_list_hook() {
        let Some((_mem, image)) = crate::utils::image::testing::load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let target = locate_member_list_render(&image).expect("MemberList::render");
        assert!(target > image.base);
    }
}
