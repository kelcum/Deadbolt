// Native "Equicord" settings section (page id 30): a persistent 7th entry in the
// sidebar section table plus render/label/nav hooks. See docs/re/settings-pages.md.

use core::arch::global_asm;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::gpui;
use crate::hook::Hook;
use crate::image::Image;
use crate::log;
use crate::settings_model;
use crate::sys;

// r9 id-hash: a map key, exact hash algorithm unknown; a distinct value works live.
const EQ_ID_HASH: u64 = 0x45717569636f7264;
const EQ_SECTION_HASH: u64 = 0x53514569636f7264;

static IMAGE_BASE: AtomicUsize = AtomicUsize::new(0);
static SECTION_TRAMP: AtomicUsize = AtomicUsize::new(0);
static LABEL_TRAMP: AtomicUsize = AtomicUsize::new(0);
static LABEL_TAIL: AtomicUsize = AtomicUsize::new(0);
static NAV_TRAMP: AtomicUsize = AtomicUsize::new(0);
static RENDER_LOGGED: AtomicBool = AtomicBool::new(false);

static EQ_NAME: [u8; 8] = *b"Equicord";
static EQ_ID: [u8; 16] = *b"DESKTOP_EQUICORD";

static EQ_SECTION_PAGEIDS: [u8; 1] = [30];

extern "C" {
    fn eq_section_detour();
    fn eq_label_detour();
    fn eq_nav_detour();
}

global_asm!(
    ".globl eq_section_detour",
    ".p2align 4",
    "eq_section_detour:",
    "    movzx eax, byte ptr [rdx + 0x61f]",
    "    cmp eax, 30",
    "    je 2f",
    "    jmp qword ptr [rip + {tramp}]",
    "2:",
    "    jmp {render}",
    tramp = sym SECTION_TRAMP,
    render = sym eq_section_render,
);

global_asm!(
    ".globl eq_label_detour",
    ".p2align 4",
    "eq_label_detour:",
    "    cmp dl, 30",
    "    jne 2f",
    "    push rsi",
    "    sub rsp, 0x50",
    "    mov rsi, rcx",
    "    lea rcx, [rsp + 0x30]",
    "    lea rax, [rip + {name}]",
    "    mov [rcx], rax",
    "    mov qword ptr [rcx + 0x8], 8",
    "    mov qword ptr [rcx + 0x10], 1",
    "    mov qword ptr [rcx + 0x18], 0",
    "    mov [rsp + 0x20], rcx",
    "    lea rdx, [rip + {id}]",
    "    mov r8d, 16",
    "    movabs r9, {hash}",
    "    jmp qword ptr [rip + {tail}]",
    "2:",
    "    jmp qword ptr [rip + {tramp}]",
    name = sym EQ_NAME,
    id = sym EQ_ID,
    hash = const EQ_ID_HASH,
    tail = sym LABEL_TAIL,
    tramp = sym LABEL_TRAMP,
);

// For id 30 run the original as dev page 24 (shared table arm) then restore 30,
// avoiding the out-of-bounds jump-table index that would otherwise fault.
global_asm!(
    ".globl eq_nav_detour",
    ".p2align 4",
    "eq_nav_detour:",
    "    movzx eax, byte ptr [rcx + 0x61f]",
    "    cmp eax, 30",
    "    jne 2f",
    "    push rbx",
    "    mov rbx, rcx",
    "    mov byte ptr [rcx + 0x61f], 24",
    "    sub rsp, 0x20",
    "    call qword ptr [rip + {tramp}]",
    "    add rsp, 0x20",
    "    mov byte ptr [rbx + 0x61f], 30",
    "    pop rbx",
    "    ret",
    "2:",
    "    jmp qword ptr [rip + {tramp}]",
    tramp = sym NAV_TRAMP,
);

extern "C" fn eq_section_render(
    sret: *mut u8,
    _view: *mut u8,
    _r8: usize,
    _r9: usize,
) -> *mut u8 {
    if !RENDER_LOGGED.swap(true, Ordering::Relaxed) {
        log("settings: Equicord page render invoked");
    }
    let g = gpui::Gpui::new(IMAGE_BASE.load(Ordering::Relaxed));
    let title = gpui::SharedString::new("Equicord");
    let subtitle = gpui::SharedString::new("Native settings (build gb71ec80).");
    let mut root = g.flex_col(g.div());
    root = g.child(root, g.text_block(&title, &subtitle));
    // Switches reflect stored values but are read-only until on_change is wired.
    for t in &settings_model::TOGGLES {
        let label = gpui::SharedString::new(t.label);
        let key = gpui::SharedString::new(t.key);
        root = g.child(root, g.text_block(&label, &key));
        root = g.child(root, g.switch_div(g.switch(t.key, settings_model::get(t.key))));
    }
    g.into_any(root, sret);
    sret
}

// Signatures resolve every build-specific address at load time so the section
// survives Discord updates. Each one was checked with capstone against build
// gb71ec80 to resolve uniquely to the documented VA; on an update that moves a
// site, its signature fails to resolve and that patch is skipped (logged), so a
// wrong address is never patched. Re-derive on update. See docs/re/settings-pages.md.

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

struct Addrs {
    host_section: usize,
    label: usize,
    label_tail: usize,
    nav_bridge: usize,
    table: usize,
    lea_sites: Vec<usize>,
    loop_bound: usize,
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
    let fixed = |n: &[u8]| vec![true; n.len()];

    if image.find_masked(ACTIVE_PAGE_SIG, &fixed(ACTIVE_PAGE_SIG)).is_empty() {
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
    let host_section = image
        .find_masked(HOST_PROLOGUE, &fixed(HOST_PROLOGUE))
        .into_iter()
        .filter(|&a| a < *devlea)
        .max()
        .ok_or("host::section prologue not found before set-devmode lea")?;

    let nav = image.find_masked(NAV_SIG, &fixed(NAV_SIG));
    let [nav_bridge] = nav.as_slice() else {
        return Err(format!("nav bridge not unique ({} matches)", nav.len()));
    };

    let loops = image.find_masked(LOOP_SIG, LOOP_MASK);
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

    // label(): the row-builder reaches it by a call within ~0x2000 bytes of the loop.
    let label = call_to_prologue(image, *loop_bound, 0x2000, LABEL_PROLOGUE)
        .ok_or("label call not found in row builder")?;

    let tails: Vec<usize> = image
        .find_masked(LABEL_TAIL_SIG, LABEL_TAIL_MASK)
        .into_iter()
        .filter(|a| (label..label + 0x7a0).contains(a))
        .collect();
    let [label_tail] = tails.as_slice() else {
        return Err(format!("label tail not unique in body ({} matches)", tails.len()));
    };

    Ok(Addrs {
        host_section,
        label,
        label_tail: *label_tail,
        nav_bridge: *nav_bridge,
        table,
        lea_sites,
        loop_bound: *loop_bound,
    })
}

// Widen the loop bound last, so a half-applied repoint only ever reads the 6
// verbatim copies and never exposes the 7th entry.
fn install_section(a: &Addrs) -> Result<(), String> {
    const ENTRY: usize = 0x40;
    const SECTIONS: usize = 6;

    let reloc = sys::alloc_exec_near(a.loop_bound, (SECTIONS + 1) * ENTRY);
    if reloc == 0 {
        return Err("section table alloc failed".to_owned());
    }

    // SAFETY: reloc is our own (SECTIONS+1)*0x40 allocation; a.table is the mapped
    // .rdata table with its absolute pointers already relocated.
    unsafe {
        std::ptr::copy_nonoverlapping(a.table as *const u8, reloc as *mut u8, SECTIONS * ENTRY);
        let e = (reloc + SECTIONS * ENTRY) as *mut u8;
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
    }

    for &site in &a.lea_sites {
        let disp = (reloc as i64) - (site as i64 + 7);
        if i32::try_from(disp).is_err() {
            return Err(format!("relocated table out of rel32 range of {site:#x}"));
        }
        // SAFETY: overwriting the disp32 of a `48 8D /r` rip-relative lea in place.
        if !unsafe { sys::write_code(site + 3, &(disp as i32).to_le_bytes()) } {
            return Err(format!("repoint lea {site:#x} failed"));
        }
    }

    // cmp rsi,0x180 (6*0x40) -> 0x1c0 (7*0x40); applied last.
    // SAFETY: overwriting the imm32 of the loop-bound cmp in place.
    if !unsafe { sys::write_code(a.loop_bound + 3, &0x1c0u32.to_le_bytes()) } {
        return Err("widen loop bound failed".to_owned());
    }
    Ok(())
}

pub fn install(image: &Image) {
    IMAGE_BASE.store(image.base, Ordering::Relaxed);
    let a = match resolve(image) {
        Ok(a) => a,
        Err(err) => {
            log(&format!("settings: not installing, resolve failed: {err}"));
            return;
        }
    };
    LABEL_TAIL.store(a.label_tail, Ordering::Relaxed);

    let hooks: [(&str, usize, usize, &AtomicUsize); 3] = [
        ("section render", a.host_section, eq_section_detour as *const () as usize, &SECTION_TRAMP),
        ("label", a.label, eq_label_detour as *const () as usize, &LABEL_TRAMP),
        ("nav bridge", a.nav_bridge, eq_nav_detour as *const () as usize, &NAV_TRAMP),
    ];
    let mut hooked = true;
    for (name, target, detour, slot) in hooks {
        // SAFETY: each target starts a function with a relocatable prologue
        // (confirmed from the disassembly) and the detour shares its ABI.
        match unsafe { Hook::install(target, detour) } {
            Ok(hook) => {
                slot.store(hook.trampoline(), Ordering::Relaxed);
                log(&format!("settings: {name} hook at {target:#x}"));
            }
            Err(err) => {
                log(&format!("settings: {name} hook failed: {err}"));
                hooked = false;
            }
        }
    }

    // Without the hooks a page-30 row would dispatch out of bounds, so only add
    // the row once every hook is in.
    if !hooked {
        log("settings: a hook failed, skipping the section row");
        return;
    }
    match install_section(&a) {
        Ok(()) => log("settings: Equicord section installed"),
        Err(err) => log(&format!("settings: section install failed: {err}")),
    }
}
