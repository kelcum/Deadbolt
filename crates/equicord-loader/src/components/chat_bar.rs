//! Live native Chat Bar (`equicord.ui.chatButtons`) injection hook.
//!
//! Hooks Phoenix's `ComposerPane::render` (located uniquely via the intersection
//! of the `"GIF_BUTTON_LABEL"`, `"gift-button"`, and `"composer-send-fg"` string
//! anchors — zero hex byte patterns). When one or more visible `chat_button`
//! entries are registered in `api::extensions`, wraps the composer's returned
//! `AnyElement` in a full-width `flex_col` and appends a compact native Mana
//! button strip whose clicks dispatch `equicord:extension-click` back to plugins.

use std::collections::{HashSet, BTreeSet};
use std::sync::atomic::AtomicUsize;
#[cfg(target_arch = "x86_64")]
use std::sync::atomic::Ordering;
use std::sync::Mutex;

use serde_json::json;

use crate::api::extensions::ExtensionEntry;
use crate::components::gpui::{self, Div, Gpui};
use crate::utils::arguments;
use crate::utils::image::Image;

static COMPOSER_TRAMP: AtomicUsize = AtomicUsize::new(0);

const MAX_CHAT_BUTTONS: usize = 12;
const ARGUMENTS: usize = 4;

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

fn functions_referencing(image: &Image, needle: &[u8]) -> BTreeSet<usize> {
    image
        .find(needle)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect()
}

/// Locate Phoenix's `ComposerPane::render` via three independent composer string anchors.
pub fn locate_composer_render(image: &Image) -> Result<usize, String> {
    let gif = functions_referencing(image, b"GIF_BUTTON_LABEL");
    let gift = functions_referencing(image, b"gift-button");
    let send = functions_referencing(image, b"composer-send-fg");

    let hits: Vec<usize> = gif
        .intersection(&gift)
        .copied()
        .filter(|f| send.contains(f))
        .collect();
    match hits[..] {
        [target] => Ok(target),
        _ => Err(format!(
            "ComposerPane::render not unique ({} matches; gif={}, gift={}, send={})",
            hits.len(),
            gif.len(),
            gift.len(),
            send.len()
        )),
    }
}

fn entry(image: &Image) -> Result<usize, String> {
    if image.arm64 {
        return locate_composer_render(image);
    }
    let found: Vec<usize> = functions_referencing(image, b"STICKER_BUTTON_LABEL")
        .into_iter()
        .collect();
    let [target] = found[..] else {
        return Err(format!("sticker button builder not unique ({} matches)", found.len()));
    };
    arguments::forwards(image, target, ARGUMENTS).map_err(|refusal| refusal.describe("sticker button builder"))?;
    Ok(target)
}

fn on_chat_button_click(arg: &'static str) {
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
    crate::bridge::dispatch_event("equicord:extension-click", payload);
}

fn display_label(entry: &ExtensionEntry) -> String {
    let raw = entry.meta["label"]
        .as_str()
        .or_else(|| entry.meta["text"].as_str())
        .or_else(|| entry.meta["tooltip"].as_str())
        .or_else(|| entry.meta["title"].as_str())
        .unwrap_or(&entry.id)
        .trim();
    if raw.is_empty() {
        entry.id.clone()
    } else if raw.chars().count() > 24 {
        let mut s: String = raw.chars().take(23).collect();
        s.push('…');
        s
    } else {
        raw.to_owned()
    }
}

#[cfg(target_arch = "aarch64")]
extern "C" fn eq_chat_bar_post(out: *mut [u64; 4]) {
    if out.is_null() || !gpui::is_ready() {
        return;
    }
    // SAFETY: `out` is the initialized 32-byte `AnyElement` written by `ComposerPane::render`.
    let orig = unsafe { *out };
    if orig[0] == 0 {
        return;
    }
    let entries = crate::api::extensions::visible_for_slot("chat_button");
    if entries.is_empty() {
        return;
    }

    let g = Gpui;
    let outer = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.width(1.0);
        style.px::<2>(style.layout.gap, 2.0);
    });
    let outer = g.push_any(outer, orig);

    let strip = g.style(g.flex(g.div()), |style| {
        style.width(1.0);
        style.put(style.layout.flex_wrap, 1u8);
        style.px::<2>(style.layout.gap, 2.0);
        style.px::<1>(style.layout.padding + 8, 16.0); // right
        style.px::<1>(style.layout.padding + 24, 16.0); // left
        style.px::<1>(style.layout.padding + 16, 2.0); // bottom
        style.put(style.layout.align_items, 4u8); // Center
        style.put(style.layout.justify_content, 3u8); // FlexEnd (right-aligned, clear of typing indicator)
    });
    let strip = add_buttons(&g, strip, &entries);

    let outer = g.child(outer, strip);
    // SAFETY: `orig` was moved into `outer`, and `into_any` writes the replacement `AnyElement` into `out`.
    g.into_any(outer, out.cast());
}

fn add_buttons(g: &Gpui, mut strip: Div, entries: &[ExtensionEntry]) -> Div {
    for entry in entries.iter().take(MAX_CHAT_BUTTONS) {
        if entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
            let owner = intern(&entry.owner);
            let id = intern(&entry.id);
            let rendered = crate::components::settings::tabs::plugins::render_extension_node(
                g,
                "chat_button",
                owner,
                id,
                &entry.meta["node"],
            );
            strip = g.child(strip, rendered);
            continue;
        }
        let arg = intern(&format!("chat_button\x1f{}\x1f{}", entry.owner, entry.id));
        let icon = g.valid_icon(&entry.meta).map(intern);
        let show_label = entry.meta["showLabel"].as_bool().unwrap_or(false);
        if let (Some(icon_path), false) = (icon, show_label) {
            let tooltip = intern(&display_label(entry));
            let (color, hover, bg) = Gpui::slot_icon_colors(&entry.meta);
            let btn = g.slot_icon_button(
                arg,
                tooltip,
                icon_path,
                24.0,
                16.0,
                4.0,
                color,
                hover,
                bg,
                on_chat_button_click,
            );
            strip = g.child(strip, btn);
        } else {
            let label = intern(&display_label(entry));
            let variant = Gpui::slot_button_variant(&entry.meta);
            strip = g.button_for_icon(strip, arg, label, variant, 0, icon, on_chat_button_click);
        }
    }
    strip
}

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_chat_bar_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_chat_bar_entry",
    ".p2align 2",
    "_eq_chat_bar_entry:",
    "    stp x29, x30, [sp, #-32]!",
    "    mov x29, sp",
    "    str x19, [sp, #16]",
    "    mov x19, x8",
    "    adrp x16, {tramp}@PAGE",
    "    ldr x16, [x16, {tramp}@PAGEOFF]",
    "    blr x16",
    "    mov x0, x19",
    "    bl {post}",
    "    ldr x19, [sp, #16]",
    "    ldp x29, x30, [sp], #32",
    "    ret",
    tramp = sym COMPOSER_TRAMP,
    post = sym eq_chat_bar_post,
);

#[cfg(target_arch = "x86_64")]
type Sticker = extern "C-unwind" fn(*mut Div, *mut Div, usize, usize) -> *mut Div;

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn detour(out: *mut Div, row: *mut Div, state: usize, closure: usize) -> *mut Div {
    // SAFETY: set before the entry is patched.
    let original: Sticker = unsafe { std::mem::transmute(COMPOSER_TRAMP.load(Ordering::Acquire)) };
    original(out, row, state, closure);
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let entries = crate::api::extensions::visible_for_slot("chat_button");
        if out.is_null() || entries.is_empty() || !gpui::is_ready() {
            return;
        }
        // SAFETY: the builder wrote the row to `out`, and the row moves through the buttons back into it.
        unsafe { out.write_unaligned(add_buttons(&Gpui, out.read_unaligned(), &entries)) };
    }));
    out
}

pub fn install(image: &Image) -> String {
    use crate::utils::hook::Hook;
    let target = match entry(image) {
        Ok(t) => t,
        Err(err) => return format!("chat_bar: {err}"),
    };
    #[cfg(target_arch = "aarch64")]
    let (detour, name) = (eq_chat_bar_entry as *const () as usize, "ComposerPane::render");
    #[cfg(target_arch = "x86_64")]
    let (detour, name) = (detour as *const () as usize, "the sticker button builder");
    // SAFETY: on arm64 `target` is Phoenix's `ComposerPane::render` and `_eq_chat_bar_entry` forwards `x0..x4`
    // and `x8` unchanged. On x86-64 it is the sticker button builder, which takes and returns the composer's
    // button row, and the detour forwards its four arguments.
    let hook = match unsafe { Hook::install(target, detour, &COMPOSER_TRAMP) } {
        Ok(h) => h,
        Err(err) => return format!("chat_bar: hook install failed at {target:#x}: {err}"),
    };
    std::mem::forget(hook);
    format!("chat_bar: hooked {name} at {:#x}", target - image.base)
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Address, Pins};

    #[test]
    fn locates_composer_render_hook() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let found = super::entry(&image).ok().map(|at| Address(at - image.base));
            Pins::open(&image, "chat_bar").pin("entry", found);
        }
    }
}
