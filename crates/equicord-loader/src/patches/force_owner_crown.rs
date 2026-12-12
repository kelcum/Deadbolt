use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use iced_x86::{Code, Mnemonic, OpKind, Register};

use super::locate::{functions_referencing, x86_code};
use crate::api::{settings_model, state};
use crate::utils::arguments::{self, Abi};
use crate::utils::arm64::{self, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::Image;

static TRAMPOLINES: [AtomicUsize; 3] = [AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0)];
static USER_ID: AtomicUsize = AtomicUsize::new(0);
static IS_OWNER: AtomicUsize = AtomicUsize::new(0);
static PROPS_FIRST: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone)]
pub struct Targets {
    pub rows: Vec<usize>,
    pub user_id: usize,
    pub is_owner: usize,
    pub props_first: bool,
}

fn x86_offsets(image: &Image, props: Register, start: usize, site: usize) -> Option<(usize, usize)> {
    let code = x86_code(image, start, site);
    let frame = |ins: &iced_x86::Instruction| {
        matches!(ins.memory_base(), Register::RBP | Register::RSP) && ins.memory_index() == Register::None
    };
    let tail = &code[code.len().saturating_sub(32)..];
    let slot = tail.iter().enumerate().rev().find_map(|(i, test)| {
        if test.code() == Code::Cmp_rm8_imm8
            && test.op0_kind() == OpKind::Memory
            && frame(test)
            && test.immediate8() == 0
        {
            return Some(test.memory_displacement64());
        }
        if test.mnemonic() != Mnemonic::Test
            || test.op0_kind() != OpKind::Register
            || test.op1_kind() != OpKind::Register
            || test.op0_register() != test.op1_register()
        {
            return None;
        }
        let reg = test.op0_register().full_register();
        let load = tail[..i].iter().rev().find(|ins| {
            ins.op_count() > 0 && ins.op0_kind() == OpKind::Register && ins.op0_register().full_register() == reg
        })?;
        (matches!(load.code(), Code::Mov_r8_rm8 | Code::Movzx_r32_rm8) && frame(load))
            .then(|| load.memory_displacement64())
    })?;
    let mut loaded: HashMap<Register, usize> = HashMap::new();
    let mut user_id = None;
    for ins in code.iter().take(160) {
        let from_props = ins.op_count() > 1
            && ins.op1_kind() == OpKind::Memory
            && ins.memory_base() == props
            && ins.memory_index() == Register::None;
        match ins.code() {
            Code::Mov_r8_rm8 | Code::Movzx_r32_rm8 if from_props => {
                loaded.insert(ins.op0_register().full_register(), ins.memory_displacement64() as usize);
            }
            Code::Mov_r64_rm64 if from_props && ins.memory_displacement64() >= 0x100 => {
                user_id.get_or_insert(ins.memory_displacement64() as usize);
            }
            Code::Mov_rm8_r8 if frame(ins) && ins.memory_displacement64() == slot => {
                return Some((user_id?, *loaded.get(&ins.op1_register().full_register())?));
            }
            _ if ins.op_count() > 0
                && ins.op0_kind() == OpKind::Register
                && ins.op0_register().full_register() == props =>
            {
                return None;
            }
            _ => {}
        }
    }
    None
}

fn arm64_offsets(image: &Image, start: usize, site: usize) -> Option<(usize, usize)> {
    let code: Vec<Ins> = image
        .read(start, site.checked_sub(start)?)?
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .map(|(i, w)| arm64::decode(u32::from_le_bytes(*w), start + i * 4))
        .collect();
    let tail = &code[code.len().saturating_sub(10)..];
    let slot = tail.iter().enumerate().rev().find_map(|(i, ins)| {
        let Ins::Cbz { rt, .. } = *ins else {
            return None;
        };
        tail[..i].iter().rev().find_map(|ins| match *ins {
            Ins::Load {
                rt: r,
                rn: 31 | 29,
                offset,
                ..
            } if r == rt => Some(offset),
            _ => None,
        })
    })?;
    let mut loaded = [None; 32];
    let mut user_id = None;
    for ins in code.iter().take(160) {
        match *ins {
            Ins::Load {
                rt,
                rn: 0,
                offset,
                size,
                simd: false,
                ..
            } if rt != 0 => {
                loaded[rt as usize] = (size == 1).then_some(offset as usize);
                if size == 8 && offset >= 0x100 {
                    user_id.get_or_insert(offset as usize);
                }
            }
            Ins::Store {
                rt,
                rn: 31 | 29,
                offset,
                simd: false,
                ..
            } if offset == slot => {
                return Some((user_id?, loaded[rt as usize]?));
            }
            Ins::MovReg { rd: 0, .. } | Ins::Add { rd: 0, .. } | Ins::Load { rt: 0, simd: false, .. } => return None,
            _ => {}
        }
    }
    None
}

pub fn locate(image: &Image) -> Result<Targets, String> {
    let helpers = functions_referencing(image, b"GROUP_OWNER");
    let [helper] = helpers.iter().copied().collect::<Vec<_>>()[..] else {
        return Err(format!("owner crown not unique ({} matches)", helpers.len()));
    };
    let sites = if image.arm64 || !image.call_refs(helper).is_empty() {
        image.call_refs(helper)
    } else {
        image.callers(helper)
    };
    if sites.is_empty() || sites.len() > TRAMPOLINES.len() {
        return Err(format!("owner crown has {} callers", sites.len()));
    }
    let abi = arguments::abi(image).map_err(|r| r.describe("owner crown"))?;
    let mut rows = Vec::new();
    let mut offsets = None;
    for site in sites {
        let row = image
            .function_start(site)
            .ok_or_else(|| format!("owner crown call at {:#x} has no function", site - image.base))?;
        let found = match abi {
            Abi::Arm64 => arm64_offsets(image, row, site).map(|found| (found, false)),
            Abi::Win64 => x86_offsets(image, Register::RDX, row, site)
                .map(|found| (found, false))
                .or_else(|| x86_offsets(image, Register::RCX, row, site).map(|found| (found, true))),
            Abi::SysV => x86_offsets(image, Register::RSI, row, site)
                .map(|found| (found, false))
                .or_else(|| x86_offsets(image, Register::RDI, row, site).map(|found| (found, true))),
        }
        .ok_or_else(|| format!("member row {:#x}: is_owner flag not found", row - image.base))?;
        if offsets.is_some_and(|known| known != found) {
            return Err(format!(
                "member row {:#x} disagrees on the props layout",
                row - image.base
            ));
        }
        offsets = Some(found);
        rows.push(row);
    }
    let ((user_id, is_owner), props_first) = offsets.ok_or("owner crown has no callers")?;
    Ok(Targets {
        rows,
        user_id,
        is_owner,
        props_first,
    })
}

fn entry(image: &Image) -> Result<Targets, String> {
    let targets = locate(image)?;
    for &row in &targets.rows {
        let forwarded = if image.arm64 { 8 } else { 6 };
        arguments::forwards(image, row, forwarded)
            .or_else(|_| arguments::forwards(image, row, 5))
            .or_else(|_| arguments::forwards(image, row, 4))
            .map_err(|r| r.describe(&format!("member row {:#x}", row - image.base)))?;
    }
    Ok(targets)
}

unsafe fn force(props: *mut u8) -> *mut u8 {
    if props.is_null() || !settings_model::get_or("plugins.ForceOwnerCrown.enabled", false) {
        return std::ptr::null_mut();
    }
    // SAFETY: the guild option at +0 and +8, the user id and the flag offsets were read out of the row builders.
    unsafe {
        let flag = props.add(IS_OWNER.load(Ordering::Relaxed));
        let guild = props.cast::<u64>().read_unaligned();
        let guild_id = props.add(8).cast::<u64>().read_unaligned();
        let user_id = props
            .add(USER_ID.load(Ordering::Relaxed))
            .cast::<u64>()
            .read_unaligned();
        if guild == 0 || *flag != 0 || !state::is_guild_owner(guild_id, user_id) {
            return std::ptr::null_mut();
        }
        flag.write(1);
        flag
    }
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn detour<const SLOT: usize>(a: usize, b: usize, c: usize, d: usize, e: usize, f: usize) -> usize {
    let props = if PROPS_FIRST.load(Ordering::Relaxed) { a } else { b } as *mut u8;
    // SAFETY: `props` is the row builder's props argument.
    let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
        super::better_activities::decorate(props)
    }));
    // SAFETY: as above.
    let forced = catch_unwind(AssertUnwindSafe(|| unsafe { force(props) })).unwrap_or(std::ptr::null_mut());
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(usize, usize, usize, usize, usize, usize) -> usize =
        unsafe { std::mem::transmute(TRAMPOLINES[SLOT].load(Ordering::Acquire)) };
    let out = original(a, b, c, d, e, f);
    if !forced.is_null() {
        // SAFETY: `force` set this byte in the caller's props, which outlive the call.
        unsafe { forced.write(0) };
    }
    out
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C" fn eq_force_owner_crown_pre(props: *mut u8) -> *mut u8 {
    // SAFETY: `props` is the row builder's x0.
    let _ = catch_unwind(AssertUnwindSafe(|| unsafe {
        super::better_activities::decorate(props)
    }));
    // SAFETY: as above.
    catch_unwind(AssertUnwindSafe(|| unsafe { force(props) })).unwrap_or(std::ptr::null_mut())
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C" fn eq_force_owner_crown_post(forced: *mut u8) {
    if !forced.is_null() {
        // SAFETY: `force` set this byte in the caller's props, which outlive the call.
        unsafe { forced.write(0) };
    }
}

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_force_owner_crown_entry_0();
    fn eq_force_owner_crown_entry_1();
    fn eq_force_owner_crown_entry_2();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_force_owner_crown_entry_0",
    ".globl _eq_force_owner_crown_entry_1",
    ".globl _eq_force_owner_crown_entry_2",
    ".p2align 2",
    "_eq_force_owner_crown_entry_0:",
    "    mov x17, #0",
    "    b 1f",
    "_eq_force_owner_crown_entry_1:",
    "    mov x17, #1",
    "    b 1f",
    "_eq_force_owner_crown_entry_2:",
    "    mov x17, #2",
    "1:",
    "    stp x29, x30, [sp, #-112]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    stp x4, x5, [sp, #48]",
    "    stp x6, x7, [sp, #64]",
    "    stp x8, x17, [sp, #80]",
    "    bl _eq_force_owner_crown_pre",
    "    str x0, [sp, #96]",
    "    ldp x8, x17, [sp, #80]",
    "    adrp x16, {tramps}@PAGE",
    "    add x16, x16, {tramps}@PAGEOFF",
    "    ldr x16, [x16, x17, lsl #3]",
    "    ldp x6, x7, [sp, #64]",
    "    ldp x4, x5, [sp, #48]",
    "    ldp x2, x3, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    blr x16",
    "    stp x0, x1, [sp, #16]",
    "    ldr x0, [sp, #96]",
    "    bl _eq_force_owner_crown_post",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #112",
    "    ret",
    tramps = sym TRAMPOLINES,
);

pub fn install(image: &Image) -> String {
    let targets = match entry(image) {
        Ok(targets) => targets,
        Err(e) => return format!("ForceOwnerCrown: {e}"),
    };
    USER_ID.store(targets.user_id, Ordering::Relaxed);
    IS_OWNER.store(targets.is_owner, Ordering::Relaxed);
    PROPS_FIRST.store(targets.props_first, Ordering::Relaxed);
    #[cfg(target_arch = "x86_64")]
    let detours = [
        detour::<0> as *const () as usize,
        detour::<1> as *const () as usize,
        detour::<2> as *const () as usize,
    ];
    #[cfg(target_arch = "aarch64")]
    let detours = [
        eq_force_owner_crown_entry_0 as *const () as usize,
        eq_force_owner_crown_entry_1 as *const () as usize,
        eq_force_owner_crown_entry_2 as *const () as usize,
    ];
    let hooks: Vec<(usize, usize, &AtomicUsize)> = targets
        .rows
        .iter()
        .zip(detours)
        .zip(&TRAMPOLINES)
        .map(|((&row, detour), slot)| (row, detour, slot))
        .collect();
    // SAFETY: each row builder was found through its call to the owner crown and checked with `arguments::forwards`.
    match unsafe { Hook::install_all(&hooks) } {
        Ok(()) => format!(
            "ForceOwnerCrown: hooked {} member rows at {}",
            targets.rows.len(),
            targets
                .rows
                .iter()
                .map(|row| format!("{:#x}", row - image.base))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Err((at, e)) => format!("ForceOwnerCrown: hook at {:#x} failed: {e}", at - image.base),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Address, Offset, Pins};

    #[test]
    fn locates_the_member_rows_and_the_owner_flag() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let mut pins = Pins::open(&image, "force_owner_crown");
            let targets = entry(&image).expect(variable);
            pins.list("rows", targets.rows.iter().map(|&row| Address(row - image.base)));
            pins.pin("user_id_offset", Offset(targets.user_id));
            pins.pin("is_owner_offset", Offset(targets.is_owner));
        }
    }
}
