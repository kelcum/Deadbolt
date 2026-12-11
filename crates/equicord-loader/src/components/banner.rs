//! Live native top-of-workspace notice banner hook for `api::notices`.
//!
//! Hooks Phoenix's `render_live_global_banner` provider (located via the unique
//! `"live-global-banner-"` string anchor — zero hex byte patterns). When
//! Phoenix has no active global banner of its own (`Option<AnyElement>::None`)
//! and a plugin has queued a notice via `equicord.notices.show(...)`, we render
//! a native GPUI banner bar with color-coded severity, message text, an action
//! button (dispatching `equicord:notice-action`), and a Dismiss button.

use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::atomic::AtomicUsize;
#[cfg(target_arch = "x86_64")]
use std::sync::atomic::Ordering;
use std::sync::Mutex;

use crate::components::gpui::{self, Gpui};
use crate::utils::arguments;
use crate::utils::image::Image;

static BANNER_TRAMP: AtomicUsize = AtomicUsize::new(0);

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

/// Locate Phoenix's `render_live_global_banner` function via the `"live-global-banner-"`
/// string literal (checks both `at` and `at - 1` for length-prefixed format pieces).
pub fn locate_render_live_global_banner(image: &Image) -> Result<usize, String> {
    let mut hits: Vec<usize> = image
        .find(b"live-global-banner-")
        .into_iter()
        .flat_map(|at| {
            let mut refs = image.lea_refs(at);
            if at > image.base {
                refs.extend(image.lea_refs(at - 1));
            }
            refs
        })
        .filter_map(|site| image.function_start(site))
        .collect();
    hits.sort_unstable();
    hits.dedup();
    match hits[..] {
        [target] => Ok(target),
        _ => Err(format!(
            "render_live_global_banner not unique ({} matches)",
            hits.len()
        )),
    }
}

fn entry(image: &Image) -> Result<usize, String> {
    let target = locate_render_live_global_banner(image)?;
    if !image.arm64 {
        arguments::forwards(image, target, ARGUMENTS)
            .map_err(|refusal| refusal.describe("render_live_global_banner"))?;
    }
    Ok(target)
}

fn on_notice_action(id: &'static str) {
    crate::api::notices::trigger_action(id);
}

fn on_notice_dismiss(id: &'static str) {
    crate::api::notices::dismiss(id);
}

fn banner_bg(kind: &str) -> [f32; 4] {
    match kind.to_ascii_uppercase().as_str() {
        "DANGER" | "CRITICAL" | "ERROR" => [0.997, 0.71, 0.45, 1.0],
        "WARNING" | "WARN" => [0.105, 0.78, 0.40, 1.0],
        "SUCCESS" => [0.388, 0.58, 0.34, 1.0],
        _ => [0.653, 0.76, 0.56, 1.0],
    }
}

extern "C" fn eq_global_banner_post(out: *mut [u64; 4], _app: *mut c_void) {
    if out.is_null() || !gpui::is_ready() {
        return;
    }
    // Respect Phoenix's own live global banner when present (`out[0] != 0` => Some(AnyElement)).
    // SAFETY: `out` is the caller's valid 32-byte `Option<AnyElement>` sret slot initialized by original.
    let existing = unsafe { (*out)[0] };
    if existing != 0 {
        return;
    }
    let Some(notice) = crate::api::notices::current_notice() else {
        return;
    };

    let g = Gpui;
    let bg = banner_bg(&notice.kind);
    let trimmed_msg = notice.message.trim();
    let label = intern(if trimmed_msg.is_empty() {
        &notice.owner
    } else {
        trimmed_msg
    });
    let trimmed_btn = notice.button_text.trim();
    let action_label = if trimmed_btn.is_empty() {
        "OK"
    } else {
        intern(trimmed_btn)
    };
    let action_id = intern(&notice.id);

    let bar = g.style(g.flex(g.div()), |style| {
        style.width(1.0);
        style.background(bg);
        style.px::<4>(style.layout.padding, 6.0);
        style.px::<2>(style.layout.gap, 10.0);
        style.put(style.layout.align_items, 4u8); // Center
        style.put(style.layout.justify_content, 4u8); // Center
    });

    let msg = g.style(g.text(label, 13.0, 600.0, [0.0, 0.0, 1.0, 1.0]), |style| {
        style.flex_shrink(1.0);
        style.px::<1>(style.layout.min_size, 0.0);
    });
    let bar = g.child(bar, msg);

    let mut actions = g.style(g.flex(g.div()), |style| {
        style.flex_shrink(0.0);
        style.px::<2>(style.layout.gap, 6.0);
        style.put(style.layout.align_items, 4u8);
    });
    actions = g.button_for_with(actions, action_id, action_label, 1, 0, false, on_notice_action);
    if !action_label.eq_ignore_ascii_case("dismiss") {
        let dismiss_id = intern(&format!("dismiss:{}", notice.id));
        actions = g.button_for_with(actions, dismiss_id, "Dismiss", 1, 0, false, on_notice_dismiss_arg);
    }
    let bar = g.child(bar, actions);

    // SAFETY: `out` is an `Option<AnyElement>` slot currently holding `None`; writing a valid
    // 32-byte `AnyElement` (non-null first word) populates `Some(AnyElement)`.
    g.into_any(bar, out.cast());
}

fn on_notice_dismiss_arg(arg: &'static str) {
    let id = arg.strip_prefix("dismiss:").unwrap_or(arg);
    on_notice_dismiss(id);
}

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_global_banner_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_global_banner_entry",
    ".p2align 2",
    "_eq_global_banner_entry:",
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
    tramp = sym BANNER_TRAMP,
    post = sym eq_global_banner_post,
);

#[cfg(target_arch = "x86_64")]
type Render = extern "C-unwind" fn(*mut [u64; 4], usize, *mut c_void, usize) -> *mut [u64; 4];

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn detour(out: *mut [u64; 4], a: usize, app: *mut c_void, b: usize) -> *mut [u64; 4] {
    // SAFETY: set before the entry is patched.
    let original: Render = unsafe { std::mem::transmute(BANNER_TRAMP.load(Ordering::Acquire)) };
    original(out, a, app, b);
    eq_global_banner_post(out, app);
    out
}

pub fn install(image: &Image) -> String {
    use crate::utils::hook::Hook;
    let target = match entry(image) {
        Ok(t) => t,
        Err(err) => return format!("banner: {err}"),
    };
    #[cfg(target_arch = "aarch64")]
    let detour = eq_global_banner_entry as *const () as usize;
    #[cfg(target_arch = "x86_64")]
    let detour = detour as *const () as usize;
    // SAFETY: `target` is Phoenix's `render_live_global_banner`, which writes an `Option<AnyElement>` to its
    // sret and takes no stack argument the detour does not forward. Both detours pass every argument through.
    let hook = match unsafe { Hook::install(target, detour, &BANNER_TRAMP) } {
        Ok(h) => h,
        Err(err) => return format!("banner: hook install failed at {target:#x}: {err}"),
    };
    std::mem::forget(hook);
    format!(
        "banner: hooked render_live_global_banner at {:#x}",
        target - image.base
    )
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Address, Pins};

    #[test]
    fn locates_global_banner_hook() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let found = super::entry(&image).ok().map(|at| Address(at - image.base));
            Pins::open(&image, "banner").pin("render_live_global_banner", found);
        }
    }
}
