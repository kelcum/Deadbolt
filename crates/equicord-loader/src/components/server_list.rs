//! Live native Server List / Guild Rail (`equicord.ui.serverList`) injection hook.
//!
//! Locates Phoenix's guild rail "Add a Server" item renderer via the call graph
//! from `"ADD_A_SERVER"` (zero hex byte patterns). When visible `server_list`
//! extensions exist in `api::extensions`, wraps the returned 32-byte `AnyElement`
//! in a vertical `flex_col` and stacks compact native Mana buttons directly in
//! the left server rail.

use std::collections::HashSet;
use std::sync::atomic::AtomicUsize;
#[cfg(target_arch = "x86_64")]
use std::sync::atomic::Ordering;
use std::sync::Mutex;

use serde_json::json;

use crate::components::gpui::{self, Gpui};
use crate::utils::arguments;
use crate::utils::image::Image;

static SERVER_LIST_TRAMP: AtomicUsize = AtomicUsize::new(0);

const MAX_SERVER_LIST_BUTTONS: usize = 6;
const ARGUMENTS: usize = 6;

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

/// Locate Phoenix's guild rail "Add a Server" button renderer via `"ADD_A_SERVER"` -> unique caller.
pub fn locate_server_list_render(image: &Image) -> Result<usize, String> {
    let mut intl_fns: Vec<usize> = image
        .find(b"ADD_A_SERVER")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect();
    intl_fns.sort_unstable();
    intl_fns.dedup();
    let [intl_fn] = intl_fns[..] else {
        return Err(format!("ADD_A_SERVER helper not unique ({} matches)", intl_fns.len()));
    };

    let mut callers: Vec<usize> = image
        .call_refs(intl_fn)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    callers.sort_unstable();
    callers.dedup();
    match callers[..] {
        [target] => Ok(target),
        _ => Err(format!(
            "server_list renderer caller not unique ({} matches for {intl_fn:#x})",
            callers.len()
        )),
    }
}

fn entry(image: &Image) -> Result<usize, String> {
    let target = locate_server_list_render(image)?;
    if !image.arm64 {
        arguments::forwards(image, target, ARGUMENTS).map_err(|refusal| refusal.describe("renderer"))?;
    }
    Ok(target)
}

fn on_server_list_click(arg: &'static str) {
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

extern "C" fn eq_server_list_post(out: *mut [u64; 4], kind: u32) {
    // Phoenix's special rail item renderer switches on `*(u32*)x2`:
    //   0xc = "rail-add", 0xd = "rail-discover", 0xe = "rail-download".
    // Only inject `server_list` extensions once on "rail-add" (0xc).
    if kind != 0xc || out.is_null() || !gpui::is_ready() {
        return;
    }
    // SAFETY: `out` holds the initialized 32-byte `AnyElement` written by the guild rail button renderer.
    let orig = unsafe { *out };
    if orig[0] == 0 {
        return;
    }
    let entries = crate::api::extensions::visible_for_slot("server_list");
    if entries.is_empty() {
        return;
    }

    let g = Gpui;
    let mut col = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.px::<2>(style.layout.gap, 6.0);
        style.put(style.layout.align_items, 4u8); // Center
    });
    col = g.push_any(col, orig);

    for entry in entries.iter().take(MAX_SERVER_LIST_BUTTONS) {
        if entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
            let owner = intern(&entry.owner);
            let id = intern(&entry.id);
            let rendered = crate::components::settings::tabs::plugins::render_extension_node(
                &g,
                "server_list",
                owner,
                id,
                &entry.meta["node"],
            );
            col = g.child(col, rendered);
            continue;
        }
        let arg = intern(&format!("server_list\x1f{}\x1f{}", entry.owner, entry.id));
        let icon = g.valid_icon(&entry.meta).map(intern);
        let show_label = entry.meta["showLabel"].as_bool().unwrap_or(false);
        if let (Some(icon_path), false) = (icon, show_label) {
            let tooltip = intern(&short_label(entry, 32));
            let (color, hover, bg) = Gpui::slot_icon_colors(&entry.meta);
            let rail_bg = bg.or(Some([0.65, 0.08, 0.22, 0.72]));
            let btn = g.slot_icon_button(
                arg,
                tooltip,
                icon_path,
                40.0,
                20.0,
                20.0,
                color,
                hover,
                rail_bg,
                on_server_list_click,
            );
            col = g.child(col, btn);
        } else {
            let label = intern(&short_label(entry, 12));
            let variant = Gpui::slot_button_variant(&entry.meta);
            col = g.button_for_icon(col, arg, label, variant, 0, icon, on_server_list_click);
        }
    }

    // SAFETY: `orig` was moved into `col`; `into_any` replaces `*out` with the wrapped `AnyElement`.
    g.into_any(col, out.cast());
}

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_server_list_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_server_list_entry",
    ".p2align 2",
    "_eq_server_list_entry:",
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
    tramp = sym SERVER_LIST_TRAMP,
    post = sym eq_server_list_post,
);

#[cfg(target_arch = "x86_64")]
type Renderer = extern "C-unwind" fn(*mut [u64; 4], usize, usize, *const u32, usize, usize) -> *mut [u64; 4];

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn detour(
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
    let original: Renderer = unsafe { std::mem::transmute(SERVER_LIST_TRAMP.load(Ordering::Acquire)) };
    original(out, a, b, item, c, d);
    eq_server_list_post(out, kind);
    out
}

pub fn install(image: &Image) -> String {
    use crate::utils::hook::Hook;
    let target = match entry(image) {
        Ok(t) => t,
        Err(err) => return format!("server_list: {err}"),
    };
    #[cfg(target_arch = "aarch64")]
    let detour = eq_server_list_entry as *const () as usize;
    #[cfg(target_arch = "x86_64")]
    let detour = detour as *const () as usize;
    // SAFETY: `target` is Phoenix's guild rail item renderer, which writes an `AnyElement` to its sret and
    // takes no stack argument the detour does not forward. Both detours pass every argument through.
    let hook = match unsafe { Hook::install(target, detour, &SERVER_LIST_TRAMP) } {
        Ok(h) => h,
        Err(err) => return format!("server_list: hook install failed at {target:#x}: {err}"),
    };
    std::mem::forget(hook);
    format!(
        "server_list: hooked guild rail item renderer at {:#x}",
        target - image.base
    )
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
            let found = super::entry(&image).ok().map(|at| Address(at - image.base));
            Pins::open(&image, "server_list").pin("renderer", found);
        }
    }
}
