//! Live native top-of-workspace notice banner hook for `crate::plugin_api::notices`.
//!
//! Hooks Phoenix's `render_live_global_banner` provider (located via the unique
//! `"live-global-banner-"` string anchor — zero hex byte patterns). When
//! Phoenix has no active global banner of its own (`Option<AnyElement>::None`)
//! and a plugin has queued a notice via `equicord.notices.show(...)`, we render
//! a native GPUI banner bar with color-coded severity, message text, an action
//! button (dispatching `equicord:notice-action`), and a Dismiss button. Builds without the
//! live banner get the same bar as their only frame notice when Phoenix shows none.

use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
#[cfg(target_arch = "x86_64")]
use std::sync::atomic::Ordering;

use crate::components::gpui::{self, Div, Gpui};
use crate::utils::arguments;
use crate::utils::image::Image;

static BANNER_TRAMP: AtomicUsize = AtomicUsize::new(0);

const ARGUMENTS: usize = 4;
const FRAME_NOTICES_ARGUMENTS: usize = 3;

#[cfg(target_arch = "x86_64")]
#[repr(C)]
struct FrameNotices {
    cap: usize,
    ptr: *mut [u64; 4],
    len: usize,
    shown: bool,
}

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
        _ => Err(format!("render_live_global_banner not unique ({} matches)", hits.len())),
    }
}

// Builds without the live banner show notices through frame_notices.rs, whose renderer returns
// `(Vec<AnyElement>, bool)` through a wrapper with one caller.
fn locate_frame_notices(image: &Image) -> Result<usize, String> {
    let [(render, _)] = image.functions_at_column(b"frame_notices.rs", 44)[..] else {
        return Err("frame notices renderer not unique".to_owned());
    };
    let mut wrappers: Vec<usize> = image
        .callers(render)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    wrappers.sort_unstable();
    wrappers.dedup();
    match wrappers[..] {
        [wrapper] => Ok(wrapper),
        _ => Err(format!("frame notices wrapper not unique ({} matches)", wrappers.len())),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Site {
    Live(usize),
    FrameNotices(usize),
}

fn entry(image: &Image) -> Result<Site, String> {
    let site = if image.find(b"live-global-banner-").is_empty() {
        Site::FrameNotices(locate_frame_notices(image)?)
    } else {
        Site::Live(locate_render_live_global_banner(image)?)
    };
    if !image.arm64 {
        match site {
            Site::Live(target) => arguments::forwards(image, target, ARGUMENTS)
                .map_err(|refusal| refusal.describe("render_live_global_banner"))?,
            Site::FrameNotices(target) => arguments::forwards(image, target, FRAME_NOTICES_ARGUMENTS)
                .map_err(|refusal| refusal.describe("the frame notices wrapper"))?,
        }
    }
    Ok(site)
}

fn on_notice_action(id: &'static str) {
    crate::plugin_api::notices::trigger_action(id);
}

fn on_notice_dismiss(id: &'static str) {
    crate::plugin_api::notices::dismiss(id);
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
    let Some(notice) = crate::plugin_api::notices::current_notice() else {
        return;
    };
    // SAFETY: `out` is an `Option<AnyElement>` slot currently holding `None`; writing a valid
    // 32-byte `AnyElement` (non-null first word) populates `Some(AnyElement)`.
    Gpui.into_any(notice_bar(&notice), out.cast());
}

fn notice_bar(notice: &crate::plugin_api::notices::Notice) -> Div {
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
    g.child(bar, actions)
}

#[cfg(target_arch = "x86_64")]
fn frame_notices_post(out: *mut FrameNotices) {
    if out.is_null() || !gpui::is_ready() {
        return;
    }
    // SAFETY: the original initialized `out`, a `Vec<AnyElement>` followed by its shown flag.
    let notices = unsafe { &mut *out };
    if notices.len != 0 {
        return;
    }
    let Some(notice) = crate::plugin_api::notices::current_notice() else {
        return;
    };
    if notices.cap == 0 {
        let ptr = gpui::allocate(8, size_of::<[u64; 4]>()).cast::<[u64; 4]>();
        if ptr.is_null() {
            return;
        }
        notices.ptr = ptr;
        notices.cap = 1;
    }
    Gpui.into_any(notice_bar(&notice), notices.ptr.cast());
    notices.len = 1;
    notices.shown = true;
}

fn on_notice_dismiss_arg(arg: &'static str) {
    let id = arg.strip_prefix("dismiss:").unwrap_or(arg);
    on_notice_dismiss(id);
}

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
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

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn frame_notices_detour(out: *mut FrameNotices, a: usize, b: usize) -> *mut FrameNotices {
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(*mut FrameNotices, usize, usize) -> *mut FrameNotices =
        unsafe { std::mem::transmute(BANNER_TRAMP.load(Ordering::Acquire)) };
    original(out, a, b);
    frame_notices_post(out);
    out
}

pub fn install(image: &Image) -> String {
    use crate::utils::hook::Hook;
    let site = match entry(image) {
        Ok(site) => site,
        Err(err) => return format!("banner: {err}"),
    };
    #[cfg(target_arch = "aarch64")]
    let (target, detour) = match site {
        Site::Live(target) => (target, eq_global_banner_entry as *const () as usize),
        Site::FrameNotices(target) => return format!("banner: no arm64 entry for the frame notices at {target:#x}"),
    };
    #[cfg(target_arch = "x86_64")]
    let (target, detour) = match site {
        Site::Live(target) => (target, detour as *const () as usize),
        Site::FrameNotices(target) => (target, frame_notices_detour as *const () as usize),
    };
    // SAFETY: `target` is Phoenix's `render_live_global_banner`, which writes an `Option<AnyElement>` to its
    // sret, or the frame notices wrapper, which writes `(Vec<AnyElement>, bool)`. Neither takes a stack argument
    // the detours do not forward, and every detour passes all arguments through.
    let hook = match unsafe { Hook::install(target, detour, &BANNER_TRAMP) } {
        Ok(h) => h,
        Err(err) => return format!("banner: hook install failed at {target:#x}: {err}"),
    };
    std::mem::forget(hook);
    let what = match site {
        Site::Live(_) => "render_live_global_banner",
        Site::FrameNotices(_) => "the frame notices",
    };
    format!("banner: hooked {what} at {:#x}", target - image.base)
}

#[cfg(test)]
mod tests {
    use super::Site;
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Address, Pins};

    #[test]
    fn locates_global_banner_hook() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let found = super::entry(&image).ok();
            let mut pins = Pins::open(&image, "banner");
            pins.pin(
                "render_live_global_banner",
                found.and_then(|site| match site {
                    Site::Live(at) => Some(Address(at - image.base)),
                    Site::FrameNotices(_) => None,
                }),
            );
            pins.pin(
                "frame_notices",
                found.and_then(|site| match site {
                    Site::FrameNotices(at) => Some(Address(at - image.base)),
                    Site::Live(_) => None,
                }),
            );
        }
    }
}
