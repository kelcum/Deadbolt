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

const PREF: usize = 0x140000000;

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

// Widen the loop bound last, so a half-applied repoint only ever reads the 6
// verbatim copies and never exposes the 7th entry.
fn install_section(at: impl Fn(usize) -> usize) -> Result<(), String> {
    const ENTRY: usize = 0x40;
    const SECTIONS: usize = 6;
    let table_src = at(0x1532e4e90);

    let reloc = sys::alloc_exec_near(at(0x1401139eb), (SECTIONS + 1) * ENTRY);
    if reloc == 0 {
        return Err("section table alloc failed".to_owned());
    }

    // SAFETY: reloc is our own (SECTIONS+1)*0x40 allocation; table_src is the
    // mapped .rdata table with its absolute pointers already relocated.
    unsafe {
        std::ptr::copy_nonoverlapping(table_src as *const u8, reloc as *mut u8, SECTIONS * ENTRY);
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

    for lea in [0x14010d625usize, 0x1401139eb, 0x140113ab9] {
        let site = at(lea);
        let disp = (reloc as i64) - (site as i64 + 7);
        if i32::try_from(disp).is_err() {
            return Err(format!("relocated table out of rel32 range of {lea:#x}"));
        }
        // SAFETY: overwriting the disp32 of a `48 8D /r` rip-relative lea in place.
        if !unsafe { sys::write_code(site + 3, &(disp as i32).to_le_bytes()) } {
            return Err(format!("repoint lea {lea:#x} failed"));
        }
    }

    // cmp rsi,0x180 (6*0x40) -> 0x1c0 (7*0x40); applied last.
    let bound = at(0x1401139d7) + 3;
    // SAFETY: overwriting the imm32 of the loop-bound cmp in place.
    if !unsafe { sys::write_code(bound, &0x1c0u32.to_le_bytes()) } {
        return Err("widen loop bound failed".to_owned());
    }
    Ok(())
}

pub fn install(image: &Image) {
    let base = image.base;
    IMAGE_BASE.store(base, Ordering::Relaxed);
    let at = |va: usize| base + (va - PREF);
    LABEL_TAIL.store(at(0x148b78244), Ordering::Relaxed);

    let hooks: [(&str, usize, usize, &AtomicUsize); 3] = [
        ("section render", at(0x14010e06a), eq_section_detour as *const () as usize, &SECTION_TRAMP),
        ("label", at(0x148b77abe), eq_label_detour as *const () as usize, &LABEL_TRAMP),
        ("nav bridge", at(0x14010a711), eq_nav_detour as *const () as usize, &NAV_TRAMP),
    ];
    for (name, target, detour, slot) in hooks {
        // SAFETY: each target starts a function with a relocatable prologue
        // (confirmed from the disassembly) and the detour shares its ABI.
        match unsafe { Hook::install(target, detour) } {
            Ok(hook) => {
                slot.store(hook.trampoline(), Ordering::Relaxed);
                log(&format!("settings: {name} hook at {target:#x}"));
            }
            Err(err) => log(&format!("settings: {name} hook failed: {err}")),
        }
    }

    match install_section(at) {
        Ok(()) => log("settings: Equicord section installed"),
        Err(err) => log(&format!("settings: section install failed: {err}")),
    }
}
