use std::collections::BTreeSet;
use std::sync::atomic::AtomicUsize;
#[cfg(target_arch = "x86_64")]
use std::sync::atomic::Ordering;

use super::locate::functions_referencing;
use crate::api::settings_model;
use crate::components::gpui::{self, Gpui};
use crate::plugin_api::server_list;
use crate::utils::hook::Hook;
use crate::utils::image::Image;

static GUILD_BAR_TRAMP: AtomicUsize = AtomicUsize::new(0);
static CHANNEL_LIST_TRAMP: AtomicUsize = AtomicUsize::new(0);
static HEADER_BAR_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static USER_AREA_PANEL_TRAMP: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, Clone, Copy)]
pub struct CollapsibleUiTargets {
    pub guild_bar: usize,
    pub channel_list: usize,
    pub header_bar: usize,
    pub user_area: usize,
}

#[cfg(target_arch = "x86_64")]
const GUILD_BAR_ARGUMENTS: usize = 4;
#[cfg(target_arch = "x86_64")]
const CHANNEL_LIST_ARGUMENTS: usize = 5;
#[cfg(target_arch = "x86_64")]
const HEADER_BAR_ARGUMENTS: usize = 7;

#[cfg(target_arch = "x86_64")]
fn panel_hookable(image: &Image, name: &str, target: usize, count: usize) -> Result<(), String> {
    // Older builds read one header or channel list argument less.
    let fewer = if name == "guild" { count } else { count - 1 };
    crate::utils::arguments::forwards(image, target, count)
        .or_else(|_| crate::utils::arguments::forwards(image, target, fewer))
        .map_err(|refusal| refusal.describe(&format!("CollapsibleUI: {name}")))
}

pub fn locate_collapsible_ui(image: &Image) -> Result<CollapsibleUiTargets, String> {
    let rail_scroll = functions_referencing(image, b"rail-scroll");
    let rail_nav = functions_referencing(image, b"rail-nav");
    let mut guild_hits: Vec<usize> = rail_scroll.intersection(&rail_nav).copied().collect();
    if guild_hits.is_empty() {
        guild_hits = rail_nav
            .iter()
            .flat_map(|&f| image.call_refs(f))
            .filter_map(|site| image.function_start(site))
            .filter(|f| rail_scroll.contains(f))
            .collect();
        guild_hits.sort_unstable();
        guild_hits.dedup();
    }
    let [guild_bar] = guild_hits[..] else {
        return Err(format!("GuildRail::render not unique ({} matches)", guild_hits.len()));
    };

    let ch_hits = functions_referencing(image, b"sidebar-nav");
    if ch_hits.len() != 1 {
        return Err(format!("SidebarNav render not unique ({} matches)", ch_hits.len()));
    }
    let channel_list = *ch_hits.iter().next().unwrap();

    let hdr_a11y = functions_referencing(image, b"CHANNEL_HEADER_BAR_A11Y_LABEL");
    let hdr_jump = functions_referencing(image, b"channel-header-jump");
    let mut hdr_hits: Vec<usize> = hdr_a11y.intersection(&hdr_jump).copied().collect();
    if hdr_hits.is_empty() {
        let reaching = |refs: &BTreeSet<usize>| -> BTreeSet<usize> {
            refs.iter()
                .flat_map(|&f| image.call_refs(f))
                .filter_map(|site| image.function_start(site))
                .chain(refs.iter().copied())
                .collect()
        };
        hdr_hits = reaching(&hdr_a11y)
            .intersection(&reaching(&hdr_jump))
            .copied()
            .collect();
    }
    let [header_bar] = hdr_hits[..] else {
        return Err(format!("ChannelHeader render not unique ({} matches)", hdr_hits.len()));
    };

    let mut user_hits = functions_referencing(image, b"user-panels");
    if user_hits.len() > 1 {
        user_hits = image
            .find(b"user-panels")
            .into_iter()
            .filter(|&at| image.read(at + 11, 1) != Some(b"-"))
            .flat_map(|at| image.lea_refs(at))
            .filter_map(|site| image.function_start(site))
            .collect();
    }
    if user_hits.len() != 1 {
        return Err(format!("UserPanels render not unique ({} matches)", user_hits.len()));
    }
    let user_area = *user_hits.iter().next().unwrap();

    Ok(CollapsibleUiTargets {
        guild_bar,
        channel_list,
        header_bar,
        user_area,
    })
}

#[unsafe(no_mangle)]
extern "C" fn eq_try_collapse_any(out: *mut u8) -> u32 {
    if out.is_null() || !gpui::is_ready() {
        return 0;
    }
    if !settings_model::get_or("plugins.CollapsibleUI.enabled", false)
        || !settings_model::get_or("plugins.CollapsibleUI.channelListCollapsed", false)
    {
        return 0;
    }
    // `SidebarNav` returns a `0x20`-byte `AnyElement` in `x8`.
    let g = Gpui;
    g.into_any(g.div(), out);
    1
}

#[unsafe(no_mangle)]
extern "C" fn eq_try_collapse_div(out: *mut u8, panel_kind: u32) -> u32 {
    if out.is_null() || !gpui::is_ready() {
        return 0;
    }
    if !settings_model::get_or("plugins.CollapsibleUI.enabled", false) {
        return 0;
    }
    let key = match panel_kind {
        0 => "plugins.CollapsibleUI.guildBarCollapsed",
        1 => "plugins.CollapsibleUI.headerBarCollapsed",
        _ => return 0,
    };
    if !settings_model::get_or(key, false) {
        return 0;
    }
    // Both `GuildRail::render` and `ChannelHeader` return a `0x88`-byte `gpui::Div` directly in `x8`.
    let div = std::mem::ManuallyDrop::new(Gpui.div());
    unsafe {
        core::ptr::copy_nonoverlapping((&*div as *const gpui::Div).cast::<u8>(), out, 0x88);
    }
    1
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn collapse_guild_bar_detour(out: *mut u8, rail: usize, window: usize, cx: usize) -> *mut u8 {
    if eq_try_collapse_div(out, 0) != 0 {
        return out;
    }
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(*mut u8, usize, usize, usize) -> *mut u8 =
        unsafe { std::mem::transmute(GUILD_BAR_TRAMP.load(Ordering::Acquire)) };
    let rendered = original(out, rail, window, cx);
    server_list::fit_rail(rail);
    rendered
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn collapse_channel_list_detour(out: *mut u8, a: usize, b: usize, c: usize, d: usize) -> *mut u8 {
    if eq_try_collapse_any(out) != 0 {
        return out;
    }
    // SAFETY: set before the entry is patched. Where the list takes four arguments the fifth slot is the caller's
    // and goes unread.
    let original: extern "C-unwind" fn(*mut u8, usize, usize, usize, usize) -> *mut u8 =
        unsafe { std::mem::transmute(CHANNEL_LIST_TRAMP.load(Ordering::Acquire)) };
    original(out, a, b, c, d)
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn collapse_header_bar_detour(
    out: *mut u8,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
) -> *mut u8 {
    if eq_try_collapse_div(out, 1) != 0 {
        return out;
    }
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(*mut u8, usize, usize, usize, usize, usize, usize) -> *mut u8 =
        unsafe { std::mem::transmute(HEADER_BAR_TRAMP.load(Ordering::Acquire)) };
    original(out, a, b, c, d, e, f)
}

pub fn hidden_user_area(g: &Gpui) -> Option<gpui::Div> {
    (settings_model::get_or("plugins.CollapsibleUI.enabled", false)
        && settings_model::get_or("plugins.CollapsibleUI.userAreaCollapsed", false))
    .then(|| {
        g.style(g.div(), |style| {
            style.px::<2>(style.layout.size, 0.0);
            style.px::<2>(style.layout.max_size, 0.0);
            style.put(style.layout.overflow, [2u8; 2]);
            style.put(style.layout.opacity, 1u32);
            style.put(style.layout.opacity + 4, 0.0f32);
        })
    })
}

#[cfg(target_arch = "aarch64")]
#[unsafe(no_mangle)]
extern "C" fn eq_user_area_post_collapse(out: *mut u8, app: *mut core::ffi::c_void, window: *mut core::ffi::c_void) {
    if out.is_null() || !gpui::is_ready() {
        return;
    }
    Gpui::capture_user_panels_view(window);
    // `UserPanels` returns a `0x88`-byte Mana wrapper whose `[0x00..0x68]` holds its Rc,
    // `ElementId("user-panels")`, and overlay slot, and whose `[0x68..0x88]` holds the
    // inner `AnyElement` (`[u64; 4]`). Replacing only the `AnyElement` at `+0x68` preserves
    // the outer wrapper's `ElementId` and metadata intact.
    let inner_ptr = unsafe { out.add(0x68).cast::<[u64; 4]>() };
    let orig_any = unsafe { inner_ptr.read() };
    if orig_any[0] == 0 {
        return;
    }
    if let Some(hidden) = hidden_user_area(&Gpui) {
        // Keep `orig_any` inside a 0x0 hidden wrapper so GPUI still drops its ArenaCell/subtree
        // at frame teardown instead of leaking it every frame.
        let g = Gpui;
        let hidden = g.push_any(hidden, orig_any);
        g.into_any(hidden, inner_ptr.cast());
        return;
    }
    Gpui::enter_render_guard();
    if !app.is_null() {
        gpui::render_with_app(app, || {
            crate::plugin_api::user_area::attach_user_panels_overlays(orig_any, app);
        });
    } else {
        crate::plugin_api::user_area::attach_user_panels_overlays(orig_any, app);
    }
    Gpui::leave_render_guard();
}

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    fn eq_collapse_guild_bar_entry();
    fn eq_collapse_channel_list_entry();
    fn eq_collapse_header_bar_entry();
    fn eq_collapse_user_area_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_collapse_guild_bar_entry",
    ".p2align 2",
    "_eq_collapse_guild_bar_entry:",
    "    stp x29, x30, [sp, #-64]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x8, [sp, #32]",
    "    mov x0, x8",
    "    mov w1, #0",
    "    bl _eq_try_collapse_div",
    "    cbnz w0, 1f",
    "    ldp x2, x8, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    adrp x16, {guild_bar_tramp}@PAGE",
    "    ldr x16, [x16, {guild_bar_tramp}@PAGEOFF]",
    "    blr x16",
    "    ldr x0, [sp, #16]",
    "    bl {fit_rail}",
    "1:",
    "    ldp x29, x30, [sp], #64",
    "    ret",
    ".globl _eq_collapse_channel_list_entry",
    ".p2align 2",
    "_eq_collapse_channel_list_entry:",
    "    stp x29, x30, [sp, #-64]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x8, [sp, #32]",
    "    mov x0, x8",
    "    bl _eq_try_collapse_any",
    "    cbnz w0, 1f",
    "    ldp x2, x8, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #64",
    "    adrp x16, {channel_list_tramp}@PAGE",
    "    ldr x16, [x16, {channel_list_tramp}@PAGEOFF]",
    "    br x16",
    "1:",
    "    ldp x29, x30, [sp], #64",
    "    ret",
    ".globl _eq_collapse_header_bar_entry",
    ".p2align 2",
    "_eq_collapse_header_bar_entry:",
    "    stp x29, x30, [sp, #-80]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    stp x4, x5, [sp, #48]",
    "    str x8, [sp, #64]",
    "    mov x0, x8",
    "    mov w1, #1",
    "    bl _eq_try_collapse_div",
    "    cbnz w0, 1f",
    "    ldr x8, [sp, #64]",
    "    ldp x4, x5, [sp, #48]",
    "    ldp x2, x3, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #80",
    "    adrp x16, {header_bar_tramp}@PAGE",
    "    ldr x16, [x16, {header_bar_tramp}@PAGEOFF]",
    "    br x16",
    "1:",
    "    ldp x29, x30, [sp], #80",
    "    ret",
    ".globl _eq_collapse_user_area_entry",
    ".p2align 2",
    "_eq_collapse_user_area_entry:",
    "    stp x29, x30, [sp, #-48]!",
    "    mov x29, sp",
    "    stp x19, x20, [sp, #16]",
    "    str x21, [sp, #32]",
    "    mov x19, x8",
    "    mov x20, x3",
    "    mov x21, x2",
    "    adrp x16, {user_area_tramp}@PAGE",
    "    ldr x16, [x16, {user_area_tramp}@PAGEOFF]",
    "    blr x16",
    "    mov x0, x19",
    "    mov x1, x20",
    "    mov x2, x21",
    "    bl _eq_user_area_post_collapse",
    "    ldr x21, [sp, #32]",
    "    ldp x19, x20, [sp, #16]",
    "    ldp x29, x30, [sp], #48",
    "    ret",
    guild_bar_tramp = sym GUILD_BAR_TRAMP,
    fit_rail = sym server_list::fit_rail,
    channel_list_tramp = sym CHANNEL_LIST_TRAMP,
    header_bar_tramp = sym HEADER_BAR_TRAMP,
    user_area_tramp = sym USER_AREA_PANEL_TRAMP,
);

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> Vec<String> {
    let mut lines = Vec::new();

    match locate_collapsible_ui(image) {
        Ok(targets) => {
            let h1 = unsafe {
                Hook::install(
                    targets.guild_bar,
                    eq_collapse_guild_bar_entry as *const () as usize,
                    &GUILD_BAR_TRAMP,
                )
            };
            let h2 = unsafe {
                Hook::install(
                    targets.channel_list,
                    eq_collapse_channel_list_entry as *const () as usize,
                    &CHANNEL_LIST_TRAMP,
                )
            };
            let h3 = unsafe {
                Hook::install(
                    targets.header_bar,
                    eq_collapse_header_bar_entry as *const () as usize,
                    &HEADER_BAR_TRAMP,
                )
            };
            let h4 = unsafe {
                Hook::install(
                    targets.user_area,
                    eq_collapse_user_area_entry as *const () as usize,
                    &USER_AREA_PANEL_TRAMP,
                )
            };
            match (h1, h2, h3, h4) {
                (Ok(h1), Ok(h2), Ok(h3), Ok(h4)) => {
                    std::mem::forget(h1);
                    std::mem::forget(h2);
                    std::mem::forget(h3);
                    std::mem::forget(h4);
                    lines.push(format!(
                        "CollapsibleUI: hooked guild={:#x}, channel={:#x}, header={:#x}, user_area={:#x} (+ member_list)",
                        targets.guild_bar - image.base,
                        targets.channel_list - image.base,
                        targets.header_bar - image.base,
                        targets.user_area - image.base,
                    ));
                    lines.push(server_list::rail_render_hooked(Some(targets.guild_bar - image.base)));
                    return lines;
                }
                (r1, r2, r3, r4) => lines.push(format!(
                    "CollapsibleUI: hook failed (guild={:?}, ch={:?}, hdr={:?}, user={:?})",
                    r1.err(),
                    r2.err(),
                    r3.err(),
                    r4.err(),
                )),
            }
        }
        Err(e) => lines.push(format!("CollapsibleUI: {e}")),
    }
    lines.push(server_list::rail_render_hooked(None));
    lines
}

#[cfg(target_arch = "x86_64")]
pub fn install(image: &Image) -> Vec<String> {
    let mut lines = Vec::new();
    let mut rail_render = None;

    match locate_collapsible_ui(image) {
        Ok(t) => {
            let panels: [(&str, usize, usize, usize, &AtomicUsize); 3] = [
                (
                    "guild",
                    t.guild_bar,
                    GUILD_BAR_ARGUMENTS,
                    collapse_guild_bar_detour as *const () as usize,
                    &GUILD_BAR_TRAMP,
                ),
                (
                    "channel",
                    t.channel_list,
                    CHANNEL_LIST_ARGUMENTS,
                    collapse_channel_list_detour as *const () as usize,
                    &CHANNEL_LIST_TRAMP,
                ),
                (
                    "header",
                    t.header_bar,
                    HEADER_BAR_ARGUMENTS,
                    collapse_header_bar_detour as *const () as usize,
                    &HEADER_BAR_TRAMP,
                ),
            ];
            for (name, target, count, detour, slot) in panels {
                if let Err(refusal) = panel_hookable(image, name, target, count) {
                    lines.push(refusal);
                    continue;
                }
                // SAFETY: each panel renders into its first argument, the detour forwards every argument.
                match unsafe { Hook::install(target, detour, slot) } {
                    Ok(h) => {
                        std::mem::forget(h);
                        lines.push(format!("CollapsibleUI: hooked {name} at {:#x}", target - image.base));
                        if name == "guild" {
                            rail_render = Some(target - image.base);
                        }
                    }
                    Err(e) => lines.push(format!("CollapsibleUI: {name} hook failed: {e}")),
                }
            }
            lines.push(format!(
                "CollapsibleUI: user area at {:#x} is hidden by the user_area hook",
                t.user_area - image.base
            ));
        }
        Err(e) => lines.push(format!("CollapsibleUI: {e}")),
    }
    lines.push(server_list::rail_render_hooked(rail_render));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_the_x86_sites() {
        use crate::utils::arguments::forwards;
        use crate::utils::pins::{Address, Pins};
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            if image.arm64 {
                continue;
            }
            let at = |address: usize| Address(address - image.base);
            let mut pins = Pins::open(&image, "collapsible_ui");
            let collapse = locate_collapsible_ui(&image).ok();
            let hooked = |target: usize, count: usize| forwards(&image, target, count).is_ok().then(|| at(target));
            pins.pin("guild_bar", collapse.and_then(|t| hooked(t.guild_bar, 4)));
            pins.pin(
                "channel_list",
                collapse.and_then(|t| hooked(t.channel_list, 5).or_else(|| hooked(t.channel_list, 4))),
            );
            pins.pin(
                "header_bar",
                collapse.and_then(|t| hooked(t.header_bar, 7).or_else(|| hooked(t.header_bar, 6))),
            );
            pins.pin("user_area", collapse.map(|t| at(t.user_area)));
        }
    }

    #[test]
    fn locates_the_arm64_hooks() {
        use crate::utils::pins::{Address, Pins};
        let Some((_mem, image)) = crate::utils::image::testing::load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let at = |address: usize| Address(address - image.base);
        let mut pins = Pins::open(&image, "collapsible_ui");
        let collapse = locate_collapsible_ui(&image).expect("CollapsibleUI");
        assert!(collapse.guild_bar > image.base);
        assert!(collapse.channel_list > image.base);
        assert!(collapse.header_bar > image.base);
        assert!(collapse.user_area > image.base);
        pins.pin("guild_bar", at(collapse.guild_bar));
        pins.pin("channel_list", at(collapse.channel_list));
        pins.pin("header_bar", at(collapse.header_bar));
        pins.pin("user_area", at(collapse.user_area));
    }
}
