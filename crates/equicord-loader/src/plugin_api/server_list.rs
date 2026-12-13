//! `equicord.ui.serverList` in the guild rail. Items go under Home (`position: "above"`) through the
//! rail's item renderer, the only function that loads `"rail-home"`, and over "Add a Server"
//! (`position: "below"`) through the only function that loads `"rail-add-menu"`.

use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
#[cfg(target_arch = "x86_64")]
use std::sync::atomic::Ordering;

use serde_json::json;

use crate::components::gpui::{self, Gpui};
use crate::components::plugin_modal::{RED, parse_color};
use crate::utils::arguments;
use crate::utils::image::Image;

static ITEM_TRAMP: AtomicUsize = AtomicUsize::new(0);
static ADD_TRAMP: AtomicUsize = AtomicUsize::new(0);

const ITEM_ARGUMENTS: usize = 8;
const ADD_ARGUMENTS: usize = 6;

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

fn only_loader(image: &Image, anchor: &[u8]) -> Result<usize, String> {
    let mut hits: Vec<usize> = image
        .find(anchor)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect();
    hits.sort_unstable();
    hits.dedup();
    match hits[..] {
        [target] => Ok(target),
        _ => Err(format!(
            "{} loader not unique ({} matches)",
            String::from_utf8_lossy(anchor),
            hits.len()
        )),
    }
}

fn entry(image: &Image, anchor: &[u8], count: usize) -> Result<usize, String> {
    let target = only_loader(image, anchor)?;
    if !image.arm64 {
        arguments::forwards(image, target, count).map_err(|refusal| refusal.describe("renderer"))?;
    }
    Ok(target)
}

fn on_server_list_click(arg: &'static str) {
    dispatch("equicord:extension-click", arg);
}

fn dispatch(event: &str, arg: &str) {
    let mut parts = arg.splitn(3, '\x1f');
    let (Some(slot), Some(owner), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
        return;
    };
    let ctx = crate::plugin_api::extensions::live_context();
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
    crate::bridge::dispatch_event(event, payload);
}

fn short_label(entry: &crate::plugin_api::extensions::ExtensionEntry, max_chars: usize) -> String {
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

fn on_server_list_right_click(arg: &'static str, _app: *mut c_void) {
    dispatch("equicord:extension-context", arg);
}

fn wrap(out: *mut [u64; 4], position: &str) {
    if out.is_null() || !gpui::is_ready() {
        return;
    }
    // SAFETY: `out` holds the initialized 32-byte `AnyElement` written by the hooked renderer.
    let orig = unsafe { *out };
    if orig[0] == 0 {
        return;
    }
    let mut entries = crate::plugin_api::extensions::visible_for_slot("server_list");
    entries.retain(|entry| entry.meta["position"].as_str().unwrap_or("above") == position);
    if entries.is_empty() {
        return;
    }
    let priority =
        |entry: &crate::plugin_api::extensions::ExtensionEntry| entry.meta["priority"].as_f64().unwrap_or(0.0);
    entries.sort_by(|a, b| priority(b).total_cmp(&priority(a)));

    let g = Gpui;
    let mut col = g.gap(g.flex_col(g.flex(g.div())), 8.0);
    if position == "above" {
        col = g.push_any(col, orig);
    }

    for entry in &entries {
        let owner = intern(&entry.owner);
        let id = intern(&entry.id);
        let arg = intern(&format!("server_list\x1f{owner}\x1f{id}"));
        let tooltip = match entry.meta["tooltip"].as_str().map(str::trim) {
            Some(tooltip) if !tooltip.is_empty() => intern(tooltip),
            _ => intern(&short_label(entry, 100)),
        };
        let selected = entry.meta["selected"].as_bool().unwrap_or(false);
        let unread = entry.meta["unread"].as_bool().unwrap_or(false);
        let radius = if selected { 12.0 } else { 20.0 };
        let (color, hover, bg) = Gpui::slot_icon_colors(&entry.meta);
        let bg = bg.or(Some([0.65, 0.08, 0.22, 0.72]));
        let icon = g.valid_icon(&entry.meta).map(intern);

        let tile = if entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
            let node = crate::components::settings::tabs::plugins::render_extension_node(
                &g,
                "server_list",
                owner,
                id,
                &entry.meta["node"],
            );
            g.slot_glyph_button(arg, tooltip, node, 40.0, radius, bg, on_server_list_click)
        } else if let (Some(icon), false) = (icon, entry.meta["showLabel"].as_bool().unwrap_or(false)) {
            g.slot_icon_button(
                arg,
                tooltip,
                icon,
                40.0,
                20.0,
                radius,
                color,
                hover,
                bg,
                on_server_list_click,
            )
        } else {
            let label = intern(&short_label(entry, 12));
            let variant = Gpui::slot_button_variant(&entry.meta);
            g.button_for_icon(g.div(), arg, label, variant, 0, icon, on_server_list_click)
        };
        let mut tile = g.child(g.flex(g.div()), tile);
        if entry.meta["contextMenu"].as_bool().unwrap_or(false) {
            tile = g.attach_right_click(tile, arg, on_server_list_right_click);
        }

        let badge = match &entry.meta["badge"] {
            serde_json::Value::Number(count) => count.as_u64().filter(|&count| count > 0).map(|count| {
                if count > 999 {
                    format!("{}k+", count / 1000)
                } else {
                    count.to_string()
                }
            }),
            serde_json::Value::String(text) if !text.is_empty() => Some(text.clone()),
            _ => None,
        };
        if let Some(badge) = badge {
            let badge = g.text(intern(&badge), 11.0, 700.0, [0.0, 0.0, 1.0, 1.0]);
            let color = parse_color(entry.meta["badgeColor"].as_str(), RED);
            let badge = g.style(badge, |style| {
                style.put(style.layout.position, 1u8); // Absolute
                style.px::<1>(style.layout.inset + 8, -4.0);
                style.px::<1>(style.layout.inset + 16, -4.0);
                style.px::<1>(style.layout.padding + 8, 4.0);
                style.px::<1>(style.layout.padding + 24, 4.0);
                style.px::<4>(style.layout.corner_radii, 8.0);
                style.background(color);
            });
            tile = g.child(tile, badge);
        }

        let mut row = g.style(g.flex(g.div()), |style| {
            style.width(1.0);
            style.put(style.layout.justify_content, 4u8); // Center
        });
        if selected || unread {
            let height = if selected { 40.0 } else { 8.0 };
            let pill = g.style(g.div(), |style| {
                style.put(style.layout.position, 1u8); // Absolute
                style.px::<1>(style.layout.inset, (40.0 - height) * 0.5);
                style.px::<1>(style.layout.inset + 24, 0.0);
                style.px::<1>(style.layout.size, 4.0);
                style.px::<1>(style.layout.size + 8, height);
                style.px::<4>(style.layout.corner_radii, 2.0);
                style.background([0.0, 0.0, 1.0, 1.0]);
            });
            row = g.child(row, pill);
        }
        col = g.child(col, g.child(row, tile));
    }
    if position == "below" {
        col = g.push_any(col, orig);
    }

    // SAFETY: `orig` was moved into `col`; `into_any` replaces `*out` with the wrapped `AnyElement`.
    g.into_any(col, out.cast());
}

extern "C" fn eq_rail_item_post(out: *mut [u64; 4], index: usize) {
    // Index 0 of the rail is Home.
    if index == 0 {
        wrap(out, "above");
    }
}

extern "C" fn eq_rail_add_post(out: *mut [u64; 4], kind: u32) {
    // The special item renderer switches on the item's u32 kind: 0xc is Add a Server.
    if kind == 0xc {
        wrap(out, "below");
    }
}

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    fn eq_rail_item_entry();
    fn eq_rail_add_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_rail_item_entry",
    ".p2align 2",
    "_eq_rail_item_entry:",
    "    stp x29, x30, [sp, #-32]!",
    "    mov x29, sp",
    "    stp x19, x20, [sp, #16]",
    "    mov x19, x8",
    "    mov x20, x1",
    "    adrp x16, {tramp}@PAGE",
    "    ldr x16, [x16, {tramp}@PAGEOFF]",
    "    blr x16",
    "    mov x0, x19",
    "    mov x1, x20",
    "    bl {post}",
    "    ldp x19, x20, [sp, #16]",
    "    ldp x29, x30, [sp], #32",
    "    ret",
    tramp = sym ITEM_TRAMP,
    post = sym eq_rail_item_post,
);

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_rail_add_entry",
    ".p2align 2",
    "_eq_rail_add_entry:",
    "    stp x29, x30, [sp, #-32]!",
    "    mov x29, sp",
    "    stp x19, x20, [sp, #16]",
    "    mov x19, x8",
    "    mov w20, #0",
    "    cbz x2, 1f",
    "    cmp x2, #0x10000",
    "    b.lo 1f",
    "    ldr w20, [x2]",
    "1:",
    "    adrp x16, {tramp}@PAGE",
    "    ldr x16, [x16, {tramp}@PAGEOFF]",
    "    blr x16",
    "    mov x0, x19",
    "    mov w1, w20",
    "    bl {post}",
    "    ldp x19, x20, [sp, #16]",
    "    ldp x29, x30, [sp], #32",
    "    ret",
    tramp = sym ADD_TRAMP,
    post = sym eq_rail_add_post,
);

#[cfg(target_arch = "x86_64")]
type Item = extern "C-unwind" fn(*mut [u64; 4], usize, usize, usize, usize, usize, usize, usize) -> *mut [u64; 4];

#[cfg(target_arch = "x86_64")]
#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn item_detour(
    out: *mut [u64; 4],
    state: usize,
    index: usize,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
) -> *mut [u64; 4] {
    // SAFETY: set before the entry is patched.
    let original: Item = unsafe { std::mem::transmute(ITEM_TRAMP.load(Ordering::Acquire)) };
    original(out, state, index, a, b, c, d, e);
    eq_rail_item_post(out, index);
    out
}

#[cfg(target_arch = "x86_64")]
type Add = extern "C-unwind" fn(*mut [u64; 4], usize, usize, *const u32, usize, usize) -> *mut [u64; 4];

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn add_detour(
    out: *mut [u64; 4],
    a: usize,
    b: usize,
    item: *const u32,
    c: usize,
    d: usize,
) -> *mut [u64; 4] {
    let kind = if item.is_null() || (item as usize) < 0x10000 {
        0
    } else {
        // SAFETY: `item` is the rail item the renderer switches on, read before the renderer takes it.
        unsafe { item.read_unaligned() }
    };
    // SAFETY: set before the entry is patched.
    let original: Add = unsafe { std::mem::transmute(ADD_TRAMP.load(Ordering::Acquire)) };
    original(out, a, b, item, c, d);
    eq_rail_add_post(out, kind);
    out
}

pub fn install(image: &Image) -> String {
    use crate::utils::hook::Hook;
    #[cfg(target_arch = "aarch64")]
    let detours = [
        eq_rail_item_entry as *const () as usize,
        eq_rail_add_entry as *const () as usize,
    ];
    #[cfg(target_arch = "x86_64")]
    let detours = [item_detour as *const () as usize, add_detour as *const () as usize];
    let mut status = Vec::new();
    for (name, anchor, count, detour, trampoline) in [
        (
            "rail item renderer",
            b"rail-home".as_slice(),
            ITEM_ARGUMENTS,
            detours[0],
            &ITEM_TRAMP,
        ),
        (
            "add button",
            b"rail-add-menu".as_slice(),
            ADD_ARGUMENTS,
            detours[1],
            &ADD_TRAMP,
        ),
    ] {
        let target = match entry(image, anchor, count) {
            Ok(target) => target,
            Err(err) => {
                status.push(format!("{name}: {err}"));
                continue;
            }
        };
        // SAFETY: both are guild rail renderers that write an `AnyElement` to their sret. On x86 `forwards`
        // checked that they take no argument the detour drops.
        match unsafe { Hook::install(target, detour, trampoline) } {
            Ok(hook) => {
                std::mem::forget(hook);
                status.push(format!("hooked the {name} at {:#x}", target - image.base));
            }
            Err(err) => status.push(format!("{name}: hook install failed at {target:#x}: {err}")),
        }
    }
    format!("server_list: {}", status.join(", "))
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Address, Pins};

    #[test]
    fn locates_server_list_hook() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let mut pins = Pins::open(&image, "server_list");
            let found = |anchor, count| {
                super::entry(&image, anchor, count)
                    .ok()
                    .map(|at| Address(at - image.base))
            };
            pins.pin("item_renderer", found(b"rail-home", super::ITEM_ARGUMENTS));
            pins.pin("renderer", found(b"rail-add-menu", super::ADD_ARGUMENTS));
        }
    }
}
