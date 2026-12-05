// Native Equicord settings section, prepended to the sidebar's section table.

pub mod tabs;

use core::arch::global_asm;
use core::mem::transmute;
use core::sync::atomic::{AtomicUsize, Ordering};

use crate::components::gpui;
use crate::utils::arguments;
use crate::utils::hook::Hook;
use crate::utils::image::Image;

use crate::utils::sys;

// id-hash: a map key, exact hash algorithm unknown; a distinct value works live.
const EQ_ID_HASH: u64 = 0x45717569636f7264;
const EQ_SECTION_HASH: u64 = 0x53514569636f7264;
const SECTION_ARGUMENTS: usize = 6;

static IMAGE_BASE: AtomicUsize = AtomicUsize::new(0);
static PAGE_AT: AtomicUsize = AtomicUsize::new(0);
static SECTION_TRAMP: AtomicUsize = AtomicUsize::new(0);
static LABEL_TRAMP: AtomicUsize = AtomicUsize::new(0);
static LABEL_CTOR: AtomicUsize = AtomicUsize::new(0);
static NAV_TRAMP: AtomicUsize = AtomicUsize::new(0);
static NORMALIZE_TRAMP: AtomicUsize = AtomicUsize::new(0);
static PARENT_TRAMP: AtomicUsize = AtomicUsize::new(0);
static PAGE_NAME_TRAMP: AtomicUsize = AtomicUsize::new(0);
static WRITE_STR: AtomicUsize = AtomicUsize::new(0);

const EQ_ID: &str = "DESKTOP_EQUICORD_SECTION";
const EQ_NAME: &str = "Equicord Settings";
const FIRST_PAGE: u8 = 30;
const PAGE_LABELS: [(&str, &str, &str); 10] = [
    ("Equicord", "DESKTOP_EQUICORD", "icons/Settings.svg"),
    ("Plugins", "DESKTOP_EQUICORD_PLUGINS", "icons/PuzzlePiece.svg"),
    ("Themes", "DESKTOP_EQUICORD_THEMES", "icons/PaintbrushThick.svg"),
    ("Updater", "DESKTOP_EQUICORD_UPDATER", "icons/Download.svg"),
    ("Changelog", "DESKTOP_EQUICORD_CHANGELOG", "icons/Paper.svg"),
    ("Cloud", "DESKTOP_EQUICORD_CLOUD", "icons/Cloud.svg"),
    (
        "Backup & Restore",
        "DESKTOP_EQUICORD_BACKUP_RESTORE",
        "icons/Refresh.svg",
    ),
    ("Patch Helper", "DESKTOP_EQUICORD_PATCH_HELPER", "icons/Wrench.svg"),
    ("Startup Timings", "DESKTOP_EQUICORD_STARTUP_TIMINGS", "icons/Clock.svg"),
    ("Scan QR Code", "DESKTOP_EQUICORD_SCAN_QR_CODE", "icons/QrCode.svg"),
];
const END_PAGE: u8 = FIRST_PAGE + PAGE_LABELS.len() as u8;

static EQ_SECTION_PAGEIDS: [u8; PAGE_LABELS.len()] = {
    let mut ids = [0; PAGE_LABELS.len()];
    let mut i = 0;
    while i < ids.len() {
        ids[i] = FIRST_PAGE + i as u8;
        i += 1;
    }
    ids
};

extern "C" {
    fn eq_section_detour(out: usize, view: *mut u8, a: usize, b: usize, c: usize, d: usize) -> usize;
}

// Section render takes stack arguments, so the native path must be a tail jump.
macro_rules! section_detour {
    ($view:literal) => {
        global_asm!(
            ".globl eq_section_detour",
            ".p2align 4",
            "eq_section_detour:",
            "    mov rax, qword ptr [rip + {page_at}]",
            concat!("    movzx eax, byte ptr [", $view, " + rax]"),
            "    sub eax, {first}",
            "    cmp eax, {count}",
            "    jb 2f",
            "    jmp qword ptr [rip + {tramp}]",
            "2:",
            "    jmp {render}",
            page_at = sym PAGE_AT,
            tramp = sym SECTION_TRAMP,
            render = sym eq_section_render,
            first = const FIRST_PAGE,
            count = const PAGE_LABELS.len(),
        );
    };
}
#[cfg(windows)]
section_detour!("rdx");
#[cfg(not(windows))]
section_detour!("rsi");

extern "C" fn eq_label_detour(sret: *mut u8, page: u8) -> *mut u8 {
    let index = page.wrapping_sub(FIRST_PAGE) as usize;
    // SAFETY: the trampoline and constructor use the host's ABI. The
    // constructor takes the same borrowed name layout as the original label function.
    unsafe {
        if let Some(&(name, id, _)) = PAGE_LABELS.get(index) {
            let text = [name.as_ptr() as usize, name.len(), 1, 0];
            let ctor: extern "C" fn(*mut u8, *const u8, usize, u64, &[usize; 4]) =
                transmute(LABEL_CTOR.load(Ordering::Relaxed));
            ctor(sret, id.as_ptr(), id.len(), EQ_ID_HASH + index as u64, &text);
            sret
        } else {
            let original: extern "C" fn(*mut u8, u8) -> *mut u8 = transmute(LABEL_TRAMP.load(Ordering::Relaxed));
            original(sret, page)
        }
    }
}

// Run custom pages through the original's shared dev-page arm, then restore the
// active page so each Equicord tab keeps its own identity.
extern "C" fn eq_nav_detour(view: *mut u8, context: usize) {
    // SAFETY: the trampoline runs the original nav bridge with the same ABI, and
    // the settings locator found the active-page field it reads.
    unsafe {
        let original: extern "C" fn(*mut u8, usize) = transmute(NAV_TRAMP.load(Ordering::Relaxed));
        let active = view.add(PAGE_AT.load(Ordering::Relaxed));
        let page = *active;
        if !(FIRST_PAGE..END_PAGE).contains(&page) {
            return original(view, context);
        }
        *active = 24;
        original(view, context);
        *active = page;
    }
}

// Phoenix folds Account's sub-pages 4..=7 into Account with `page & 0x1c == 4`,
// which also matches our pages 36..=39. Keep our range out of both lookups.
extern "C" fn eq_normalize_detour(page: u32) -> u32 {
    if (FIRST_PAGE..END_PAGE).contains(&(page as u8)) {
        return page & 0xff;
    }
    // SAFETY: the trampoline runs the original normalizer with the same ABI.
    let original: extern "C" fn(u32) -> u32 = unsafe { transmute(NORMALIZE_TRAMP.load(Ordering::Relaxed)) };
    original(page)
}

extern "C" fn eq_parent_detour(page: u32) -> u32 {
    if (FIRST_PAGE..END_PAGE).contains(&(page as u8)) {
        return 0xff;
    }
    // SAFETY: the trampoline runs the original parent lookup with the same ABI.
    let original: extern "C" fn(u32) -> u32 = unsafe { transmute(PARENT_TRAMP.load(Ordering::Relaxed)) };
    original(page)
}

// The page's Debug impl, which the gear menu formats into each row's element id.
extern "C" fn eq_page_name_detour(page: *const u8, formatter: usize) -> bool {
    // SAFETY: Phoenix passes a live page and Formatter, and the trampoline and
    // write_str use the host's ABI.
    unsafe {
        if let Some(&(_, id, _)) = PAGE_LABELS.get((*page).wrapping_sub(FIRST_PAGE) as usize) {
            let write_str: extern "C" fn(usize, *const u8, usize) -> bool =
                transmute(WRITE_STR.load(Ordering::Relaxed));
            return write_str(formatter, id.as_ptr(), id.len());
        }
        let original: extern "C" fn(*const u8, usize) -> bool = transmute(PAGE_NAME_TRAMP.load(Ordering::Relaxed));
        original(page, formatter)
    }
}

extern "C" fn eq_section_render(
    sret: *mut u8,
    view: *mut u8,
    _a: usize,
    _b: usize,
    window: *mut core::ffi::c_void,
    cx: *const *mut core::ffi::c_void,
) -> *mut u8 {
    let g = gpui::Gpui::new(IMAGE_BASE.load(Ordering::Relaxed));
    // SAFETY: the settings locator found the active-page field used by the detour.
    let page = unsafe { *view.add(PAGE_AT.load(Ordering::Relaxed)) };
    // SAFETY: the section's context argument starts with the app pointer.
    let app = unsafe { *cx };
    let content = gpui::render_with_app(app, || match PAGE_LABELS.get(page.wrapping_sub(FIRST_PAGE) as usize) {
        Some(&(name, "DESKTOP_EQUICORD", _)) => render_when_ready(&g, name, tabs::equicord::render),
        Some(&(name, "DESKTOP_EQUICORD_PLUGINS", _)) => {
            gpui::remember_workspace(view, app);
            gpui::with_window(app, window, || render_when_ready(&g, name, tabs::plugins::render))
        }
        Some(&(name, "DESKTOP_EQUICORD_UPDATER", _)) => render_when_ready(&g, name, tabs::updater::render),
        Some(&(name, "DESKTOP_EQUICORD_CHANGELOG", _)) => {
            gpui::remember_workspace(view, app);
            render_when_ready(&g, name, tabs::changelog::render)
        }
        Some(&(name, "DESKTOP_EQUICORD_CLOUD", _)) => {
            gpui::remember_workspace(view, app);
            gpui::with_window(app, window, || render_when_ready(&g, name, tabs::cloud::render))
        }
        Some(&(name, "DESKTOP_EQUICORD_BACKUP_RESTORE", _)) => {
            render_when_ready(&g, name, tabs::backup_restore::render)
        }
        Some(&(name, "DESKTOP_EQUICORD_STARTUP_TIMINGS", _)) => {
            render_when_ready(&g, name, tabs::startup_timings::render)
        }
        Some(&(name, ..)) => g.text_block(
            &gpui::SharedString::new(name),
            &gpui::SharedString::new("Not available yet."),
        ),
        _ => g.div(),
    });
    g.into_any(content, sret);
    sret
}

fn render_when_ready(g: &gpui::Gpui, title: &'static str, render: fn(&gpui::Gpui) -> gpui::Div) -> gpui::Div {
    match gpui::readiness() {
        Ok(()) => render(g),
        Err(message) => g.text_block(&gpui::SharedString::new(title), &gpui::SharedString::new(message)),
    }
}

fn table_patches(
    image: &Image,
    s: &gpui::Sidebar,
    reloc: usize,
    icon_table: usize,
) -> Result<Vec<(usize, i32, i32)>, String> {
    let relocated_end = reloc + s.entry + (s.table_end - s.table);
    let mut patches: Vec<_> = s
        .icon_sites
        .iter()
        .map(|&site| (site, Some(s.icon_table), icon_table))
        .chain(s.table_starts.iter().map(|&site| (site, Some(s.table), reloc)))
        .chain(s.table_ends.iter().map(|&site| (site, None, relocated_end)))
        .map(|(site, previous, next)| {
            let rip = (site + 7) as i64;
            let disp = i32::try_from(next as i64 - rip)
                .map_err(|_| format!("relocated table out of rel32 range of {site:#x}"))?;
            let original = previous.map_or_else(|| image.read_i32(site + 3), |previous| (previous as i64 - rip) as i32);
            Ok::<_, String>((site + 3, disp, original))
        })
        .collect::<Result<_, _>>()?;
    // Restore the native table if any write fails. The prepended row would
    // otherwise displace the last native section with the original loop bound.
    patches.extend(
        s.bounds
            .iter()
            .map(|&bound| (bound, image.read_i32(bound) + s.entry as i32, image.read_i32(bound))),
    );
    Ok(patches)
}

fn install_section(image: &Image, s: &gpui::Sidebar) -> Result<(), String> {
    let native = s.table_end - s.table;
    let section_size = s.entry + native;
    let reloc = sys::alloc_exec_near(s.render, section_size + usize::from(END_PAGE) * 2);
    if reloc == 0 {
        return Err("section table alloc failed".to_owned());
    }

    let icon_table = reloc + section_size;
    let patches = table_patches(image, s, reloc, icon_table)?;
    let entry = [
        0,
        EQ_ID.as_ptr() as usize,
        EQ_ID.len(),
        EQ_NAME.as_ptr() as usize,
        EQ_NAME.len(),
        EQ_SECTION_HASH as usize,
        EQ_SECTION_PAGEIDS.as_ptr() as usize,
        EQ_SECTION_PAGEIDS.len(),
    ];
    // SAFETY: the allocation fits both tables. The native sections contain
    // absolute pointers already relocated by the host loader.
    unsafe {
        std::ptr::copy_nonoverlapping(entry.as_ptr(), reloc as *mut usize, entry.len());
        std::ptr::copy_nonoverlapping(s.table as *const u8, (reloc + s.entry) as *mut u8, native);
        let icons = icon_table as *mut u16;
        std::ptr::copy_nonoverlapping(s.icon_table as *const u16, icons, usize::from(FIRST_PAGE));
        std::ptr::copy_nonoverlapping(s.icons.as_ptr(), icons.add(usize::from(FIRST_PAGE)), s.icons.len());
    }

    for (i, &(addr, value, _)) in patches.iter().enumerate() {
        // SAFETY: each address points to a located lea displacement or cmp immediate.
        if !unsafe { sys::write_code(addr, &value.to_le_bytes()) } {
            let mut rollback_failed = false;
            for &(site, _, original) in patches[..i].iter().rev() {
                // SAFETY: restoring the original instruction operand.
                if !unsafe { sys::write_code(site, &original.to_le_bytes()) } {
                    rollback_failed = true;
                }
            }
            let rollback = if rollback_failed { "; rollback incomplete" } else { "" };
            return Err(format!("section table write at {addr:#x} failed{rollback}"));
        }
    }
    Ok(())
}

pub fn install(image: &Image) -> Result<usize, String> {
    IMAGE_BASE.store(image.base, Ordering::Relaxed);
    let developer_mode = gpui::anchor(image, b"set-devmode")?;
    let sidebar = gpui::sidebar(image, developer_mode, &PAGE_LABELS.map(|(_, _, icon)| icon))?;
    if image.read(sidebar.icon_table, usize::from(FIRST_PAGE) * 2).is_none() {
        return Err("sidebar icon table outside image".to_owned());
    }
    gpui::install(image, developer_mode)?;
    if let Err(err) = gpui::prepare_modals(image, sidebar.render) {
        crate::log(&format!("settings: plugin modals unavailable: {err}"));
    }
    arguments::forwards(image, sidebar.render, SECTION_ARGUMENTS)
        .map_err(|refusal| refusal.describe("section render"))?;
    PAGE_AT.store(sidebar.page_at, Ordering::Relaxed);
    LABEL_CTOR.store(sidebar.label_ctor, Ordering::Relaxed);
    WRITE_STR.store(sidebar.write_str, Ordering::Relaxed);

    let hooks: [(&str, usize, usize, &AtomicUsize); 6] = [
        (
            "section render",
            sidebar.render,
            eq_section_detour as *const () as usize,
            &SECTION_TRAMP,
        ),
        (
            "label",
            sidebar.label,
            eq_label_detour as *const () as usize,
            &LABEL_TRAMP,
        ),
        (
            "nav bridge",
            sidebar.nav,
            eq_nav_detour as *const () as usize,
            &NAV_TRAMP,
        ),
        (
            "page normalizer",
            sidebar.normalize,
            eq_normalize_detour as *const () as usize,
            &NORMALIZE_TRAMP,
        ),
        (
            "parent page",
            sidebar.parent,
            eq_parent_detour as *const () as usize,
            &PARENT_TRAMP,
        ),
        (
            "page name",
            sidebar.page_name,
            eq_page_name_detour as *const () as usize,
            &PAGE_NAME_TRAMP,
        ),
    ];
    // SAFETY: each located target starts a relocatable function with the detour's ABI, and this runs before
    // Phoenix has a thread.
    unsafe { Hook::install_all(&hooks.map(|(_, target, detour, slot)| (target, detour, slot))) }
        .map_err(|(position, err)| format!("{} {err}", hooks[position].0))?;

    install_section(image, &sidebar)?;
    Ok(developer_mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_icons_are_native() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let developer_mode = gpui::anchor(&image, b"set-devmode").unwrap();
            let sidebar = gpui::sidebar(&image, developer_mode, &PAGE_LABELS.map(|(_, _, icon)| icon));
            assert!(sidebar.is_ok(), "{variable}: {:?}", sidebar.err());
        }
    }

    #[test]
    fn the_table_ends_install_section_moves_sit_after_the_located_sections() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let developer_mode = gpui::anchor(&image, b"set-devmode").unwrap();
            let sidebar = gpui::sidebar(&image, developer_mode, &PAGE_LABELS.map(|(_, _, icon)| icon)).unwrap();
            assert_eq!(sidebar.entry, 0x40, "{variable}");
            assert_eq!(sidebar.table_end, sidebar.table + 0x180, "{variable}");
            assert!(!sidebar.table_ends.is_empty(), "{variable}");
            let reloc = sidebar.table + 0x10_0000;
            let patches = super::table_patches(&image, &sidebar, reloc, reloc + 0x1c0).unwrap();
            for &site in &sidebar.table_ends {
                let &(_, moved, original) = patches.iter().find(|&&(at, _, _)| at == site + 3).unwrap();
                let rip = site as i64 + 7;
                assert_eq!(
                    (rip + i64::from(original)) as usize,
                    sidebar.table + 0x180,
                    "{variable} at {site:#x}"
                );
                assert_eq!(
                    (rip + i64::from(moved)) as usize,
                    reloc + 0x1c0,
                    "{variable} at {site:#x}"
                );
            }
            for &bound in &sidebar.bounds {
                let &(_, moved, original) = patches.iter().find(|&&(at, _, _)| at == bound).unwrap();
                assert_eq!(moved, original + 0x40, "{variable} at {bound:#x}");
            }
        }
    }

    #[test]
    fn the_section_render_reads_the_six_arguments_its_detour_forwards() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let developer_mode = gpui::anchor(&image, b"set-devmode").unwrap();
            let sidebar = gpui::sidebar(&image, developer_mode, &PAGE_LABELS.map(|(_, _, icon)| icon)).unwrap();
            assert_eq!(
                arguments::forwards(&image, sidebar.render, SECTION_ARGUMENTS),
                Ok(()),
                "{variable}"
            );
        }
    }

    static SEEN: AtomicUsize = AtomicUsize::new(0);

    extern "C" fn native_nav(view: *mut u8, context: usize) {
        SEEN.store(
            ((unsafe { *view.add(0x61f) } as usize) << 32) | context,
            Ordering::Relaxed,
        );
    }

    #[test]
    fn navigation_preserves_the_page_and_context() {
        NAV_TRAMP.store(native_nav as *const () as usize, Ordering::Relaxed);
        PAGE_AT.store(0x61f, Ordering::Relaxed);
        let mut view = [0; 0x620];
        for page in 0..=END_PAGE {
            view[0x61f] = page;
            eq_nav_detour(view.as_mut_ptr(), 0x1234);
            let native_page = if (FIRST_PAGE..END_PAGE).contains(&page) {
                24
            } else {
                page
            };
            assert_eq!(SEEN.load(Ordering::Relaxed), (usize::from(native_page) << 32) | 0x1234);
            assert_eq!(view[0x61f], page);
        }
    }

    extern "C" fn native_section(out: usize, view: *mut u8, a: usize, b: usize, c: usize, d: usize) -> usize {
        out ^ (unsafe { *view.add(0x61f) } as usize)
            ^ a.rotate_left(8)
            ^ b.rotate_left(16)
            ^ c.rotate_left(24)
            ^ d.rotate_left(32)
    }

    #[test]
    fn native_sections_receive_all_original_arguments() {
        SECTION_TRAMP.store(native_section as *const () as usize, Ordering::Relaxed);
        PAGE_AT.store(0x61f, Ordering::Relaxed);
        let mut view = [0; 0x620];
        view[0x61f] = 17;
        let expected = native_section(0x1234, view.as_mut_ptr(), 3, 5, 7, 11);
        let result = unsafe { eq_section_detour(0x1234, view.as_mut_ptr(), 3, 5, 7, 11) };
        assert_eq!(result, expected);
        assert_eq!(view[0x61f], 17);
    }

    static NAMED: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

    extern "C" fn native_write_str(formatter: usize, text: *const u8, len: usize) -> bool {
        let text = unsafe { std::slice::from_raw_parts(text, len) };
        *NAMED.lock().unwrap() = format!("{formatter:#x} {}", String::from_utf8_lossy(text));
        false
    }

    extern "C" fn native_page_name(page: *const u8, formatter: usize) -> bool {
        *NAMED.lock().unwrap() = format!("{formatter:#x} native {}", unsafe { *page });
        true
    }

    #[test]
    fn custom_pages_have_names() {
        WRITE_STR.store(native_write_str as *const () as usize, Ordering::Relaxed);
        PAGE_NAME_TRAMP.store(native_page_name as *const () as usize, Ordering::Relaxed);
        for page in 0..=END_PAGE {
            let failed = eq_page_name_detour(&page, 0x1234);
            let expected = match PAGE_LABELS.get(page.wrapping_sub(FIRST_PAGE) as usize) {
                Some(&(_, id, _)) => (format!("0x1234 {id}"), false),
                None => (format!("0x1234 native {page}"), true),
            };
            assert_eq!((NAMED.lock().unwrap().clone(), failed), expected);
        }
    }
}
