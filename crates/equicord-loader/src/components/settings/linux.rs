use core::arch::global_asm;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::tabs;
use crate::components::gpui::{self, Gpui, SharedString};
use crate::utils::{hook::Hook, image::Image, sys};

const PAGE: u8 = 30;
const TIMINGS_PAGE: u8 = PAGE + 8;
const PAGES: [(&str, &str, u16); 10] = [
    ("Equicord", "DESKTOP_EQUICORD", 547),
    ("Plugins", "DESKTOP_EQUICORD_PLUGINS", 375),
    ("Themes", "DESKTOP_EQUICORD_THEMES", 431),
    ("Updater", "DESKTOP_EQUICORD_UPDATER", 166),
    ("Changelog", "DESKTOP_EQUICORD_CHANGELOG", 441),
    ("Cloud", "DESKTOP_EQUICORD_CLOUD", 141),
    ("Backup & Restore", "DESKTOP_EQUICORD_BACKUP_RESTORE", 524),
    ("Patch Helper", "DESKTOP_EQUICORD_PATCH_HELPER", 695),
    ("Startup Timings", "DESKTOP_EQUICORD_STARTUP_TIMINGS", 136),
    ("Scan QR Code", "DESKTOP_EQUICORD_SCAN_QR_CODE", 510),
];
const END_PAGE: u8 = PAGE + PAGES.len() as u8;
const TABLE_RVA: usize = 0x193724f0;
const TABLE_SIZE: usize = 6 * 64;
const CHECKS: &[(usize, &[u8])] = &[
    (
        0x957f6f0,
        b"\x55\x41\x57\x41\x56\x41\x55\x41\x54\x53\x48\x81\xec\xf8\x06\x00\x00",
    ),
    (
        0x957de69,
        b"\x55\x41\x57\x41\x56\x41\x55\x41\x54\x53\x48\x81\xec\x58\x05\x00\x00",
    ),
    (
        0x1267546b,
        b"\x53\x48\x83\xec\x20\x48\x89\xfb\x40\x0f\xb6\xc6\x48\x8d\x0d\x4e\x83\x49\xf2",
    ),
    (
        0x95798eb,
        b"\x40\x0f\xb6\xc7\x48\x8d\x0d\x52\xa0\x3b\xf9\x0f\xb7\x04\x41\xc3",
    ),
    (
        0x144901c0,
        b"\x55\x41\x57\x41\x56\x41\x55\x41\x54\x53\x48\x81\xec\x18\x01\x00\x00\x4d\x89\xc4",
    ),
    (0x955f2da, b"\x48\x8d\x05\x0f\x32\xe1\x0f"),
    (0x955f2ea, b"\x48\x8d\x05\x7f\x33\xe1\x0f"),
    (0x9583a93, b"\x48\x8d\x0d\x56\xea\xde\x0f"),
    (0x9583b2a, b"\x48\x8d\x05\xbf\xe9\xde\x0f"),
    (0x95e1bc4, b"\x4c\x8d\x3d\x25\x09\xd9\x0f"),
    (0x9583a86, b"\x49\x81\xfc\xc0\x01\x00\x00"),
    (0x95e1bd0, b"\x49\x81\xfe\xb8\x01\x00\x00"),
    (0x95e1c10, b"\x49\x81\xfe\x78\x01\x00\x00"),
    (0x15233a2f, b"\x0f\xb7\xc7\x48\x6b\xc0\x50\x48\x8d\x0d\x8b\x4e\x7e\x04\x48\x8b\x4c\x08\x10\x48\x8b\x41\x18\x48\x8b\x51\x20\xc3\x55"),
    (0x12afb4f2, b"\x41\x57\x41\x56\x41\x54\x53\x48\x81\xec\x08\x01\x00\x00\x49\x89\xd6\x49\x89\xf7\x48\x89\xfb\x49"),
];

static BASE: AtomicUsize = AtomicUsize::new(0);
static RENDER_TRAMP: AtomicUsize = AtomicUsize::new(0);
static NAV_TRAMP: AtomicUsize = AtomicUsize::new(0);
static LABEL_TRAMP: AtomicUsize = AtomicUsize::new(0);
static ICON_TRAMP: AtomicUsize = AtomicUsize::new(0);
static PAGE_IDS: [u8; PAGES.len()] = {
    let mut pages = [0; PAGES.len()];
    let mut index = 0;
    while index < pages.len() {
        pages[index] = PAGE + index as u8;
        index += 1;
    }
    pages
};

extern "C" {
    fn equicord_section_detour(out: usize, view: *mut u8, a: usize, b: usize, c: usize, d: usize) -> usize;
    fn equicord_nav_detour(view: *mut u8, context: usize) -> usize;
}

global_asm!(
    ".globl equicord_section_detour",
    ".p2align 4",
    "equicord_section_detour:",
    "    cmp byte ptr [rsi + 0x61f], {page}",
    "    jb 2f",
    "    cmp byte ptr [rsi + 0x61f], {end}",
    "    jb {render}",
    "2:",
    "    jmp qword ptr [rip + {original}]",
    page = const PAGE,
    end = const END_PAGE,
    render = sym render,
    original = sym RENDER_TRAMP,
);

global_asm!(
    ".globl equicord_nav_detour",
    ".p2align 4",
    "equicord_nav_detour:",
    "    cmp byte ptr [rdi + 0x61f], {page}",
    "    jb 3f",
    "    cmp byte ptr [rdi + 0x61f], {end}",
    "    jae 3f",
    "    push rbx",
    "    sub rsp, 16",
    "    mov rbx, rdi",
    "    mov al, byte ptr [rdi + 0x61f]",
    "    mov byte ptr [rsp], al",
    "    mov byte ptr [rdi + 0x61f], 24",
    "    call qword ptr [rip + {original}]",
    "    mov cl, byte ptr [rsp]",
    "    mov byte ptr [rbx + 0x61f], cl",
    "    add rsp, 16",
    "    pop rbx",
    "    ret",
    "3:",
    "    jmp qword ptr [rip + {original}]",
    page = const PAGE,
    end = const END_PAGE,
    original = sym NAV_TRAMP,
);

extern "C" fn label(out: *mut u8, page: u8) -> *mut u8 {
    unsafe {
        if let Some(&(name, id, _)) = PAGES.get(page.wrapping_sub(PAGE) as usize) {
            let text = [name.as_ptr() as usize, name.len(), 1, 0];
            let construct: extern "C" fn(*mut u8, *const u8, usize, u64, *const usize) =
                std::mem::transmute(BASE.load(Ordering::Relaxed) + 0x144901c0);
            construct(
                out,
                id.as_ptr(),
                id.len(),
                0x45717569636f7264 + u64::from(page - PAGE),
                text.as_ptr(),
            );
            out
        } else {
            let original: extern "C" fn(*mut u8, u8) -> *mut u8 =
                std::mem::transmute(LABEL_TRAMP.load(Ordering::Relaxed));
            original(out, page)
        }
    }
}

extern "C" fn icon(page: u8) -> u16 {
    if let Some(&(_, _, icon)) = PAGES.get(page.wrapping_sub(PAGE) as usize) {
        return icon;
    }
    let original: extern "C" fn(u8) -> u16 = unsafe { std::mem::transmute(ICON_TRAMP.load(Ordering::Relaxed)) };
    original(page)
}

extern "C" fn render(out: *mut u8, view: *mut u8) -> *mut u8 {
    let g = Gpui::new(BASE.load(Ordering::Relaxed));
    let page = unsafe { *view.add(0x61f) };
    let content = match (gpui::readiness(), page) {
        (Err(message), PAGE | TIMINGS_PAGE) => {
            g.text_block(&SharedString::new(PAGES[usize::from(page - PAGE)].0), &SharedString::new(message))
        }
        (_, PAGE) => tabs::equicord::render(&g),
        (_, TIMINGS_PAGE) => tabs::startup_timings::render(&g),
        _ => g.div(),
    };
    g.into_any(content, out);
    out
}

pub fn install(image: &Image) -> Result<usize, String> {
    let base = image.base;
    if !CHECKS.iter().all(|&(rva, expected)| image.read(base + rva, expected.len()) == Some(expected)) {
        return Err("unsupported Phoenix build".to_owned());
    }
    let developer_mode = gpui::anchor(image, b"set-devmode")?;
    gpui::install(image, developer_mode)?;
    let table = sys::alloc_exec_near(base + 0x9583a86, TABLE_SIZE + 64);
    if table == 0 {
        return Err("could not allocate the settings table".to_owned());
    }
    let mut patches = Vec::new();
    for (site, end) in [(0x955f2da, false), (0x955f2ea, true), (0x9583a93, false), (0x9583b2a, false), (0x95e1bc4, false)] {
        let target = table + if end { TABLE_SIZE + 64 } else { 0 };
        let offset = i32::try_from(target as i64 - (base + site + 7) as i64)
            .map_err(|_| "settings table out of range".to_owned())?;
        patches.push((base + site + 3, offset.to_le_bytes()));
    }
    for (site, size) in [(0x9583a89, 0x200i32), (0x95e1bd3, 0x1f8), (0x95e1c13, 0x1b8)] {
        patches.push((base + site, size.to_le_bytes()));
    }

    let id = "DESKTOP_EQUICORD_SECTION";
    let name = "Equicord Settings";
    let entry = [
        0usize,
        id.as_ptr() as usize,
        id.len(),
        name.as_ptr() as usize,
        name.len(),
        0x53514569636f7264,
        PAGE_IDS.as_ptr() as usize,
        PAGE_IDS.len(),
    ];
    unsafe {
        std::ptr::copy_nonoverlapping(entry.as_ptr(), table as *mut usize, entry.len());
        std::ptr::copy_nonoverlapping((base + TABLE_RVA) as *const u8, (table + 64) as *mut u8, TABLE_SIZE);
    }
    BASE.store(base, Ordering::Relaxed);
    for (rva, detour, slot) in [
        (0x957f6f0, equicord_section_detour as *const () as usize, &RENDER_TRAMP),
        (0x957de69, equicord_nav_detour as *const () as usize, &NAV_TRAMP),
        (0x1267546b, label as *const () as usize, &LABEL_TRAMP),
        (0x95798eb, icon as *const () as usize, &ICON_TRAMP),
    ] {
        let hook = unsafe { Hook::install(base + rva, detour) }?;
        slot.store(hook.trampoline(), Ordering::Relaxed);
    }
    for (address, bytes) in patches {
        if !unsafe { sys::write_code(address, &bytes) } {
            return Err(format!("could not patch the settings table reference at {address:#x}"));
        }
    }
    Ok(developer_mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "C" fn native_nav(view: *mut u8, context: usize) -> usize {
        ((unsafe { *view.add(0x61f) } as usize) << 32) | context
    }

    #[test]
    fn navigation_preserves_the_page_context_and_return_value() {
        NAV_TRAMP.store(native_nav as *const () as usize, Ordering::Relaxed);
        let mut view = [0; 0x620];
        for page in 0..=END_PAGE {
            view[0x61f] = page;
            let result = unsafe { equicord_nav_detour(view.as_mut_ptr(), 0x1234) };
            let native_page = if (PAGE..END_PAGE).contains(&page) { 24 } else { page };
            assert_eq!(result, (usize::from(native_page) << 32) | 0x1234);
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
        RENDER_TRAMP.store(native_section as *const () as usize, Ordering::Relaxed);
        let mut view = [0; 0x620];
        view[0x61f] = 17;
        let expected = native_section(0x1234, view.as_mut_ptr(), 3, 5, 7, 11);
        let result = unsafe { equicord_section_detour(0x1234, view.as_mut_ptr(), 3, 5, 7, 11) };
        assert_eq!(result, expected);
        assert_eq!(view[0x61f], 17);
    }
}
