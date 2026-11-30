// Native Equicord settings section, prepended to the sidebar's section table.

use core::arch::global_asm;
use core::mem::transmute;
use core::sync::atomic::{AtomicUsize, Ordering};

use super::tabs;
use crate::components::gpui;
use crate::utils::hook::Hook;
use crate::utils::image::Image;

use crate::utils::sys;

// r9 id-hash: a map key, exact hash algorithm unknown; a distinct value works live.
const EQ_ID_HASH: u64 = 0x45717569636f7264;
const EQ_SECTION_HASH: u64 = 0x53514569636f7264;

static IMAGE_BASE: AtomicUsize = AtomicUsize::new(0);
static SECTION_TRAMP: AtomicUsize = AtomicUsize::new(0);
static LABEL_TRAMP: AtomicUsize = AtomicUsize::new(0);
static LABEL_CTOR: AtomicUsize = AtomicUsize::new(0);
static NAV_TRAMP: AtomicUsize = AtomicUsize::new(0);
static NORMALIZE_TRAMP: AtomicUsize = AtomicUsize::new(0);
static PARENT_TRAMP: AtomicUsize = AtomicUsize::new(0);

const EQ_NAME: &str = "Equicord Settings";
const FIRST_PAGE: u8 = 30;
const PAGE_LABELS: [(&str, &str, &str); 10] = [
    ("Equicord", "DESKTOP_EQUICORD", "icons/Settings.svg"),
    ("Plugins", "DESKTOP_EQUICORD_PLUGINS", "icons/Link.svg"),
    ("Themes", "DESKTOP_EQUICORD_THEMES", "icons/PaintbrushThick.svg"),
    ("Updater", "DESKTOP_EQUICORD_UPDATER", "icons/Download.svg"),
    ("Changelog", "DESKTOP_EQUICORD_CHANGELOG", "icons/Paper.svg"),
    ("Cloud", "DESKTOP_EQUICORD_CLOUD", "icons/Cloud.svg"),
    ("Backup & Restore", "DESKTOP_EQUICORD_BACKUP_RESTORE", "icons/Refresh.svg"),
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
    fn eq_section_detour();
    fn eq_nav_detour();
}

global_asm!(
    ".globl eq_section_detour",
    ".p2align 4",
    "eq_section_detour:",
    "    movzx eax, byte ptr [rdx + 0x61f]",
    "    sub eax, {first}",
    "    cmp eax, {count}",
    "    jb 2f",
    "    jmp qword ptr [rip + {tramp}]",
    "2:",
    "    jmp {render}",
    tramp = sym SECTION_TRAMP,
    render = sym eq_section_render,
    first = const FIRST_PAGE,
    count = const PAGE_LABELS.len(),
);

extern "C" fn eq_label_detour(sret: *mut u8, page: u8) -> *mut u8 {
    let index = page.wrapping_sub(FIRST_PAGE) as usize;
    // SAFETY: the trampoline and constructor use the host's Win64 ABI. The
    // constructor takes the same borrowed name layout as the original label function.
    unsafe {
        if let Some(&(name, id, _)) = PAGE_LABELS.get(index) {
            let text = [name.as_ptr() as usize, name.len(), 1, 0];
            let ctor: extern "C" fn(*mut u8, *const u8, usize, u64, &[usize; 4]) =
                transmute(LABEL_CTOR.load(Ordering::Relaxed));
            ctor(sret, id.as_ptr(), id.len(), EQ_ID_HASH + index as u64, &text);
            sret
        } else {
            let original: extern "C" fn(*mut u8, u8) -> *mut u8 =
                transmute(LABEL_TRAMP.load(Ordering::Relaxed));
            original(sret, page)
        }
    }
}

// Run custom pages through the original's shared dev-page arm, then restore the
// active page so each Equicord tab keeps its own identity.
global_asm!(
    ".globl eq_nav_detour",
    ".p2align 4",
    "eq_nav_detour:",
    "    movzx eax, byte ptr [rcx + 0x61f]",
    "    cmp eax, {first}",
    "    jb 2f",
    "    cmp eax, {end}",
    "    jae 2f",
    "    push rbx",
    "    push rdi",
    "    mov rbx, rcx",
    "    mov edi, eax",
    "    mov byte ptr [rcx + 0x61f], 24",
    "    sub rsp, 0x28",
    "    call qword ptr [rip + {tramp}]",
    "    add rsp, 0x28",
    "    mov byte ptr [rbx + 0x61f], dil",
    "    pop rdi",
    "    pop rbx",
    "    ret",
    "2:",
    "    jmp qword ptr [rip + {tramp}]",
    tramp = sym NAV_TRAMP,
    first = const FIRST_PAGE,
    end = const END_PAGE,
);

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

extern "C" fn eq_section_render(
    sret: *mut u8,
    view: *mut u8,
    _r8: usize,
    _r9: usize,
    _arg5: usize,
    cx: *const *mut core::ffi::c_void,
) -> *mut u8 {
    let g = gpui::Gpui::new(IMAGE_BASE.load(Ordering::Relaxed));
    // SAFETY: the settings resolver verifies the active-page field used by the detour.
    let page = unsafe { *view.add(0x61f) };
    let content = match PAGE_LABELS.get(page.wrapping_sub(FIRST_PAGE) as usize) {
        Some(&(name, "DESKTOP_EQUICORD", _)) => render_when_ready(&g, name, tabs::equicord::render),
        Some(&(name, "DESKTOP_EQUICORD_PLUGINS", _)) => {
            // SAFETY: the section's context argument starts with the app pointer.
            gpui::remember_workspace(view, unsafe { *cx });
            render_when_ready(&g, name, tabs::plugins::render)
        }
        Some(&(name, "DESKTOP_EQUICORD_BACKUP_RESTORE", _)) => {
            render_when_ready(&g, name, tabs::backup_restore::render)
        }
        Some(&(name, "DESKTOP_EQUICORD_STARTUP_TIMINGS", _)) => {
            render_when_ready(&g, name, tabs::startup_timings::render)
        }
        Some(&(name, ..)) => g.text_block(&gpui::SharedString::new(name), &gpui::SharedString::new("Not available yet.")),
        None => g.div(),
    };
    g.into_any(content, sret);
    sret
}

fn render_when_ready(g: &gpui::Gpui, title: &'static str, render: fn(&gpui::Gpui) -> gpui::Div) -> gpui::Div {
    match gpui::readiness() {
        Ok(()) => render(g),
        Err(message) => g.text_block(&gpui::SharedString::new(title), &gpui::SharedString::new(message)),
    }
}

// Resolve the sidebar hooks and tables before installing the settings section.

// 8 pushes + sub rsp,0x8f8: the host::section frame. Shared by other 0x8f8-frame
// functions, so it is only used as the nearest entry preceding the set-devmode lea.
const HOST_PROLOGUE: &[u8] =
    &[0x55, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0xF8, 0x08, 0x00, 0x00];

// push rsi; sub rsp,0x50; mov rsi,rcx; movzx eax,dl: the label() prologue, used to
// pick the row-builder's call to it out of its nearby calls.
const LABEL_PROLOGUE: &[u8] =
    &[0x56, 0x48, 0x83, 0xEC, 0x50, 0x48, 0x89, 0xCE, 0x0F, 0xB6, 0xC2];

// Same 8-push frame but sub rsp,0x5a8 and the frame setup through mov rsi,rcx:
// unique to the nav bridge on this build.
const NAV_SIG: &[u8] = &[
    0x55, 0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0xA8,
    0x05, 0x00, 0x00, 0x48, 0x8D, 0xAC, 0x24, 0x80, 0x00, 0x00, 0x00, 0x48, 0xC7, 0x85, 0x20, 0x05,
    0x00, 0x00, 0xFE, 0xFF, 0xFF, 0xFF, 0x49, 0x89, 0xD7, 0x48, 0x89, 0xCE,
];

// mov rcx,rsi; call <ctor>; mov rax,rsi; add rsp,0x50; pop rsi; ret: label()'s
// convergence tail, scoped to label()'s body (not globally unique).
const LABEL_TAIL_SIG: &[u8] = &[
    0x48, 0x89, 0xF1, 0xE8, 0, 0, 0, 0, 0x48, 0x89, 0xF0, 0x48, 0x83, 0xC4, 0x50, 0x5E, 0xC3,
];
const LABEL_TAIL_MASK: &[bool] = &[
    true, true, true, true, false, false, false, false, true, true, true, true, true, true, true,
    true, true,
];

// cmp rsi,0x180; je; mov [rbp+?],rcx; lea rcx,[rip+table]; mov rax,[rsi+rcx+0x30];
// mov rcx,[rsi+rcx+0x38]: the row-builder section loop. Yields the loop-bound cmp
// (match) and the section table (from the lea disp).
const LOOP_SIG: &[u8] = &[
    0x48, 0x81, 0xFE, 0x80, 0x01, 0x00, 0x00, 0x0F, 0x84, 0, 0, 0, 0, 0x48, 0x89, 0x8D, 0, 0, 0, 0,
    0x48, 0x8D, 0x0D, 0, 0, 0, 0, 0x48, 0x8B, 0x44, 0x0E, 0x30, 0x48, 0x8B, 0x4C, 0x0E, 0x38,
];
const LOOP_MASK: &[bool] = &[
    true, true, true, true, true, true, true, true, true, false, false, false, false, true, true,
    true, false, false, false, false, true, true, true, false, false, false, false, true, true,
    true, true, true, true, true, true, true, true,
];

// mov bl,[r15+0x61f]: the active_page read. Guards the +0x61f offset the detours
// bake in; if it is gone the whole install is skipped.
const ACTIVE_PAGE_SIG: &[u8] = &[0x41, 0x8A, 0x9F, 0x1F, 0x06, 0x00, 0x00];

// movzx edx,cl; and cl,0x1c; cmp cl,4; mov eax,1; cmovne eax,edx; ret: the page
// normalizer the sidebar compares against each row's id.
const NORMALIZE_SIG: &[u8] = &[
    0x0F, 0xB6, 0xD1, 0x80, 0xE1, 0x1C, 0x80, 0xF9, 0x04, 0xB8, 0x01, 0x00, 0x00, 0x00, 0x0F, 0x45, 0xC2, 0xC3,
];

// and cl,0x1c; cmp cl,4; setne al; neg al; or al,1; ret: the parent page lookup
// (Account or 0xff for none) behind the breadcrumb and expanded group.
const PARENT_SIG: &[u8] = &[0x80, 0xE1, 0x1C, 0x80, 0xF9, 0x04, 0x0F, 0x95, 0xC0, 0xF6, 0xD8, 0x0C, 0x01, 0xC3];

struct Addrs {
    developer_mode: usize,
    host_section: usize,
    label: usize,
    label_ctor: usize,
    nav_bridge: usize,
    normalize: usize,
    parent: usize,
    table: usize,
    lea_sites: Vec<usize>,
    loop_bound: usize,
    icon_lea: usize,
    icon_table: usize,
    page_icons: [u16; PAGE_LABELS.len()],
}

fn resolve_page_icons(image: &Image) -> Result<[u16; PAGE_LABELS.len()], String> {
    // IconName's path getter indexes the enum table, then reads the path slice
    // from its descriptor. The packed asset catalog uses a different index.
    const PATH_GETTER: &[u8] = &[
        0x0F, 0xB7, 0xC1, 0x48, 0x6B, 0xC0, 0x50, 0x48, 0x8D, 0x0D, 0, 0, 0, 0,
        0x48, 0x8B, 0x4C, 0x08, 0x10, 0x48, 0x8B, 0x41, 0x18, 0x48, 0x8B, 0x51, 0x20, 0xC3,
    ];
    let mut mask = [true; PATH_GETTER.len()];
    mask[10..14].fill(false);
    let getters = image.code().ok_or("executable code range missing")?.find_masked(PATH_GETTER, &mask);
    let [getter] = getters.as_slice() else {
        return Err("native icon path getter not unique".to_owned());
    };
    let catalog = (getter + 14).wrapping_add(image.read_i32(getter + 10) as usize);

    // SAFETY: these are the mapped bytes of the host image.
    let bytes = unsafe { std::slice::from_raw_parts(image.base as *const u8, image.size) };
    let read = |addr: usize, len: usize| {
        let offset = addr.wrapping_sub(image.base);
        bytes.get(offset..offset.checked_add(len)?)
    };
    let mut icons = [None; PAGE_LABELS.len()];
    let records = bytes.get(catalog.wrapping_sub(image.base)..).ok_or("native icon table outside image")?;
    for (id, record) in records.chunks_exact(0x50).enumerate().take(usize::from(u16::MAX)) {
        let descriptor = usize::from_le_bytes(record[0x10..0x18].try_into().unwrap());
        let Some(path_slice) = read(descriptor.wrapping_add(0x18), 16) else {
            break;
        };
        let addr = usize::from_le_bytes(path_slice[..8].try_into().unwrap());
        let len = usize::from_le_bytes(path_slice[8..].try_into().unwrap());
        let Some(path) = read(addr, len) else {
            break;
        };
        if !path.starts_with(b"icons/") || !path.ends_with(b".svg") {
            break;
        }
        if let Some(index) = PAGE_LABELS.iter().position(|&(_, _, expected)| path == expected.as_bytes()) {
            icons[index] = Some(id as u16);
        }
        if icons.iter().all(Option::is_some) {
            break;
        }
    }
    let mut result = [0; PAGE_LABELS.len()];
    for (i, icon) in icons.into_iter().enumerate() {
        result[i] = icon.ok_or_else(|| format!("native icon {} not found", PAGE_LABELS[i].2))?;
    }
    Ok(result)
}

// The unique E8 call inside [from, from+window) whose target begins with `prologue`.
// None if absent or ambiguous.
fn call_to_prologue(image: &Image, from: usize, window: usize, prologue: &[u8]) -> Option<usize> {
    // SAFETY: [base, base+size) is this module's mapped bytes.
    let bytes = unsafe { std::slice::from_raw_parts(image.base as *const u8, image.size) };
    let start = from - image.base;
    let end = (start + window).min(bytes.len().saturating_sub(5));
    let mut found: Option<usize> = None;
    for i in start..end {
        if bytes[i] != 0xE8 {
            continue;
        }
        let rel = i32::from_le_bytes([bytes[i + 1], bytes[i + 2], bytes[i + 3], bytes[i + 4]]);
        let target = (image.base + i + 5).wrapping_add(rel as usize);
        let off = target.wrapping_sub(image.base);
        if off + prologue.len() <= bytes.len() && &bytes[off..off + prologue.len()] == prologue {
            if found.is_some_and(|f| f != target) {
                return None;
            }
            found = Some(target);
        }
    }
    found
}

fn resolve(image: &Image) -> Result<Addrs, String> {
    let code = image.code().ok_or("executable code range missing")?;

    if code.find(ACTIVE_PAGE_SIG).is_empty() {
        return Err("active_page +0x61f read not found".to_owned());
    }

    // host::section: nearest 0x8f8-frame prologue before the unique set-devmode lea.
    let mut devlea: Vec<usize> =
        image.find(b"set-devmode").into_iter().flat_map(|s| image.lea_refs(s)).collect();
    devlea.sort_unstable();
    devlea.dedup();
    let [devlea] = devlea.as_slice() else {
        return Err(format!("set-devmode lea not unique ({} matches)", devlea.len()));
    };
    let host_section = code
        .find(HOST_PROLOGUE)
        .into_iter()
        .filter(|&a| a < *devlea)
        .max()
        .ok_or("host::section prologue not found before set-devmode lea")?;

    let nav = code.find(NAV_SIG);
    let [nav_bridge] = nav.as_slice() else {
        return Err(format!("nav bridge not unique ({} matches)", nav.len()));
    };

    let normalizers = code.find(NORMALIZE_SIG);
    let [normalize] = normalizers.as_slice() else {
        return Err(format!("page normalizer not unique ({} matches)", normalizers.len()));
    };
    let parents = code.find(PARENT_SIG);
    let [parent] = parents.as_slice() else {
        return Err(format!("parent page lookup not unique ({} matches)", parents.len()));
    };

    let loops = code.find_masked(LOOP_SIG, LOOP_MASK);
    let [loop_bound] = loops.as_slice() else {
        return Err(format!("row-builder loop not unique ({} matches)", loops.len()));
    };
    let table = loop_bound.wrapping_add(27).wrapping_add(image.read_i32(loop_bound + 23) as usize);
    if table.wrapping_sub(image.base) >= image.size {
        return Err(format!("section table {table:#x} outside image"));
    }

    let lea_sites = image.lea_refs(table);
    if lea_sites.len() != 3 {
        return Err(format!("section table has {} lea loaders, expected 3", lea_sites.len()));
    }

    // The row builder loads a u16 icon ID indexed by the page byte.
    let row_window = (*loop_bound - image.base + 0x2000).min(image.size);
    // SAFETY: the window begins at the resolved loop and ends inside the image.
    let row_code = unsafe {
        std::slice::from_raw_parts(*loop_bound as *const u8, row_window - (*loop_bound - image.base))
    };
    let icon_loads: Vec<_> = row_code
        .windows(12)
        .enumerate()
        .filter_map(|(offset, bytes)| {
            matches!(bytes, [0x48, 0x8D, 0x05, _, _, _, _, 0x44, 0x0F, 0xB7, 0x0C, 0x78])
                .then_some(loop_bound + offset)
        })
        .collect();
    let [icon_lea] = icon_loads.as_slice() else {
        return Err("sidebar icon table load not unique".to_owned());
    };
    let icon_table = (icon_lea + 7).wrapping_add(image.read_i32(icon_lea + 3) as usize);
    if icon_table.wrapping_sub(image.base) > image.size.saturating_sub(usize::from(FIRST_PAGE) * 2) {
        return Err("sidebar icon table outside image".to_owned());
    }
    let page_icons = resolve_page_icons(image)?;

    // label(): the row-builder reaches it by a call within ~0x2000 bytes of the loop.
    let label = call_to_prologue(image, *loop_bound, 0x2000, LABEL_PROLOGUE)
        .ok_or("label call not found in row builder")?;

    let label_body = Image::new(label, code.size.saturating_sub(label.wrapping_sub(code.base)).min(0x7a0));
    let tails = label_body.find_masked(LABEL_TAIL_SIG, LABEL_TAIL_MASK);
    let [label_tail] = tails.as_slice() else {
        return Err(format!("label tail not unique in body ({} matches)", tails.len()));
    };

    let label_ctor = (label_tail + 8).wrapping_add(image.read_i32(label_tail + 4) as usize);
    if label_ctor.wrapping_sub(image.base) >= image.size {
        return Err(format!("label constructor {label_ctor:#x} outside image"));
    }

    Ok(Addrs {
        developer_mode: *devlea,
        host_section,
        label,
        label_ctor,
        nav_bridge: *nav_bridge,
        normalize: *normalize,
        parent: *parent,
        table,
        lea_sites,
        loop_bound: *loop_bound,
        icon_lea: *icon_lea,
        icon_table,
        page_icons,
    })
}

fn install_section(a: &Addrs) -> Result<(), String> {
    const ENTRY: usize = 0x40;
    const SECTIONS: usize = 6;

    let section_size = (SECTIONS + 1) * ENTRY;
    let reloc = sys::alloc_exec_near(a.loop_bound, section_size + usize::from(END_PAGE) * 2);
    if reloc == 0 {
        return Err("section table alloc failed".to_owned());
    }

    let icon_table = reloc + section_size;
    // SAFETY: the allocation fits both tables. The native sections contain
    // absolute pointers already relocated by the host loader.
    unsafe {
        std::ptr::copy_nonoverlapping(a.table as *const u8, (reloc + ENTRY) as *mut u8, SECTIONS * ENTRY);
        let e = reloc as *mut u8;
        let name = EQ_NAME.as_ptr() as u64;
        std::ptr::write_unaligned(e.add(0x00) as *mut u32, 0);
        std::ptr::write_unaligned(e.add(0x04) as *mut u32, 0);
        std::ptr::write_unaligned(e.add(0x08) as *mut u64, name);
        std::ptr::write_unaligned(e.add(0x10) as *mut u64, EQ_NAME.len() as u64);
        std::ptr::write_unaligned(e.add(0x18) as *mut u64, name);
        std::ptr::write_unaligned(e.add(0x20) as *mut u64, EQ_NAME.len() as u64);
        std::ptr::write_unaligned(e.add(0x28) as *mut u64, EQ_SECTION_HASH);
        std::ptr::write_unaligned(e.add(0x30) as *mut u64, EQ_SECTION_PAGEIDS.as_ptr() as u64);
        std::ptr::write_unaligned(e.add(0x38) as *mut u64, EQ_SECTION_PAGEIDS.len() as u64);
        let icons = icon_table as *mut u16;
        std::ptr::copy_nonoverlapping(a.icon_table as *const u16, icons, usize::from(FIRST_PAGE));
        std::ptr::copy_nonoverlapping(a.page_icons.as_ptr(), icons.add(usize::from(FIRST_PAGE)), a.page_icons.len());
    }

    let mut patches: Vec<_> = [(a.icon_lea, a.icon_table, icon_table)]
        .into_iter()
        .chain(a.lea_sites.iter().map(|&site| (site, a.table, reloc)))
        .map(|(site, previous, next)| {
            let rip = (site + 7) as i64;
            let disp = i32::try_from(next as i64 - rip)
                .map_err(|_| format!("relocated table out of rel32 range of {site:#x}"))?;
            Ok::<_, String>((site + 3, disp, (previous as i64 - rip) as i32))
        })
        .collect::<Result<_, _>>()?;

    // Restore the native table if any write fails. The prepended row would
    // otherwise displace the last native section with the original loop bound.
    patches.push((a.loop_bound + 3, section_size as i32, (SECTIONS * ENTRY) as i32));
    for (i, &(addr, value, _)) in patches.iter().enumerate() {
        // SAFETY: each address points to a resolved lea displacement or cmp immediate.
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
    let addresses = resolve(image)?;
    gpui::install(image, addresses.developer_mode)?;
    if let Err(err) = gpui::prepare_modals(image, addresses.host_section) {
        crate::log(&format!("settings: plugin modals unavailable: {err}"));
    }
    LABEL_CTOR.store(addresses.label_ctor, Ordering::Relaxed);

    let hooks: [(&str, usize, usize, &AtomicUsize); 5] = [
        ("section render", addresses.host_section, eq_section_detour as *const () as usize, &SECTION_TRAMP),
        ("label", addresses.label, eq_label_detour as *const () as usize, &LABEL_TRAMP),
        ("nav bridge", addresses.nav_bridge, eq_nav_detour as *const () as usize, &NAV_TRAMP),
        ("page normalizer", addresses.normalize, eq_normalize_detour as *const () as usize, &NORMALIZE_TRAMP),
        ("parent page", addresses.parent, eq_parent_detour as *const () as usize, &PARENT_TRAMP),
    ];
    for (name, target, detour, slot) in hooks {
        // SAFETY: each resolved target starts a relocatable function with the detour's ABI.
        let hook = unsafe { Hook::install(target, detour) }
            .map_err(|err| format!("{name} hook failed: {err}"))?;
        slot.store(hook.trampoline(), Ordering::Relaxed);
    }

    install_section(&addresses)?;
    Ok(addresses.developer_mode)
}
#[cfg(test)]
mod tmp_dump {
    use super::*;
    use std::io::{Read, Seek, SeekFrom};
    fn load(path: &str) -> (Vec<u64>, Image) {
        let mut file = std::fs::File::open(path).unwrap();
        let mut head = vec![0u8; 0x1000];
        file.read_exact(&mut head).unwrap();
        let int = |bytes: &[u8], at: usize, len: usize| bytes[at..at + len].iter().rev().fold(0, |v, &b| v << 8 | b as usize);
        let (mut pieces, mut dynamic, mut relocs, mut size) = (Vec::new(), None, None, 0);
        if head.starts_with(b"MZ") {
            let pe = int(&head, 0x3c, 4);
            size = int(&head, pe + 0x50, 4);
            relocs = Some((int(&head, pe + 0x30, 8), int(&head, pe + 0xb0, 4), int(&head, pe + 0xb4, 4)));
            pieces.push((0, 0, int(&head, pe + 0x54, 4)));
            let sections = pe + 0x18 + int(&head, pe + 0x14, 2);
            for section in (0..int(&head, pe + 6, 2)).map(|i| sections + i * 40) {
                let len = int(&head, section + 16, 4).min(int(&head, section + 8, 4));
                pieces.push((int(&head, section + 20, 4), int(&head, section + 12, 4), len));
            }
        } else {
            for header in (0..int(&head, 0x38, 2)).map(|i| int(&head, 0x20, 8) + i * 56) {
                let vaddr = int(&head, header + 0x10, 8);
                match int(&head, header, 4) {
                    1 => {
                        pieces.push((int(&head, header + 8, 8), vaddr, int(&head, header + 0x20, 8)));
                        size = size.max(vaddr + int(&head, header + 0x28, 8));
                    }
                    2 => dynamic = Some((vaddr, int(&head, header + 0x28, 8))),
                    _ => {}
                }
            }
        }
        let mut memory = vec![0u64; size.div_ceil(8)];
        // SAFETY: the allocation holds at least `size` bytes.
        let bytes = unsafe { std::slice::from_raw_parts_mut(memory.as_mut_ptr().cast::<u8>(), size) };
        for (offset, rva, len) in pieces {
            file.seek(SeekFrom::Start(offset as u64)).unwrap();
            file.read_exact(&mut bytes[rva..rva + len]).unwrap();
        }
        let base = bytes.as_ptr() as usize;
        if let Some((preferred, mut block, end)) = relocs.map(|(preferred, at, len)| (preferred, at, at + len)) {
            while block < end {
                let (page, next) = (int(bytes, block, 4), block + int(bytes, block + 4, 4));
                for entry in (block + 8..next).step_by(2) {
                    let (kind, offset) = (int(bytes, entry, 2) >> 12, page + (int(bytes, entry, 2) & 0xfff));
                    if kind != 10 {
                        continue;
                    }
                    let value = int(bytes, offset, 8).wrapping_sub(preferred).wrapping_add(base);
                    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
                }
                block = next;
            }
        }
        if let Some((at, len)) = dynamic {
            let tag = |bytes: &[u8], wanted: usize| (at..at + len).step_by(16).find(|&entry| int(bytes, entry, 8) == wanted).map(|entry| int(bytes, entry + 8, 8));
            let (rela, rela_size) = (tag(bytes, 7).unwrap(), tag(bytes, 8).unwrap());
            for entry in (rela..rela + rela_size).step_by(24) {
                if int(bytes, entry + 8, 4) == 8 {
                    let (offset, value) = (int(bytes, entry, 8), base.wrapping_add(int(bytes, entry + 16, 8)));
                    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
                }
            }
        }
        (memory, Image::loaded(base, size))
    }

    #[test]
    fn dump_windows_resolve() {
        let (_m, image) = load(&std::env::var("EQUICORD_TEST_PE").unwrap());
        let a = resolve(&image).unwrap();
        let r = |x: usize| x - image.base;
        println!("DUMP dev={:#x} host={:#x} label={:#x} ctor={:#x} nav={:#x} norm={:#x} parent={:#x} table={:#x} loop={:#x} icon_lea={:#x} icon_table={:#x}",
            r(a.developer_mode), r(a.host_section), r(a.label), r(a.label_ctor), r(a.nav_bridge), r(a.normalize), r(a.parent), r(a.table), r(a.loop_bound), r(a.icon_lea), r(a.icon_table));
        println!("DUMP lea_sites={:x?} page_icons={:?}", a.lea_sites.iter().map(|&x| r(x)).collect::<Vec<_>>(), a.page_icons);
        let code = image.code().unwrap();
        println!("DUMP active={:x?}", code.find(ACTIVE_PAGE_SIG).iter().map(|&x| r(x)).collect::<Vec<_>>());
        let t = image.read(a.table, 6 * 0x40).unwrap();
        for e in t.chunks(0x40) { println!("DUMP entry {:02x?}", e.chunks(8).map(|c| u64::from_le_bytes(c.try_into().unwrap())).map(|v| if v > image.base as u64 && v < (image.base + image.size) as u64 { v - image.base as u64 } else { v }).collect::<Vec<_>>()); }
    }
}
