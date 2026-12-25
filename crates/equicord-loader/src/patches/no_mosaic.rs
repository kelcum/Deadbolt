use std::collections::BTreeSet;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use iced_x86::{Mnemonic, OpKind};

use super::locate::{OUTSIDE_CALLS, functions_referencing, read_u32, x86_code, x86_entry};
use crate::api::settings_model;
use crate::utils::arguments::{self, Abi};
use crate::utils::arm64::{self, Ins};
use crate::utils::flow::{self, Returns, State, Value};
use crate::utils::hook::Hook;
use crate::utils::image::{Image, Slots};
use crate::utils::ops::{self, Flags, Insn, Mem, Op, Operand, Reg, Target};

static NO_MOSAIC_TRAMP: AtomicUsize = AtomicUsize::new(0);
static ENABLED: AtomicBool = AtomicBool::new(false);
static NO_MOSAIC_DEALLOC: AtomicUsize = AtomicUsize::new(0);

const ALIGN: usize = 8;
const SETTING: &str = "plugins.NoMosaic.enabled";

#[derive(Debug, Clone, Copy)]
pub struct NoMosaicTargets {
    pub layout_mosaic: usize,
    pub host_alloc: usize,
    pub host_dealloc: usize,
}

impl NoMosaicTargets {
    fn verify_allocator(&self, allocator: usize) -> Result<(), &'static str> {
        if allocator == 0 {
            return Err("Phoenix allocator unavailable");
        }
        if self.host_alloc != allocator || self.host_dealloc == allocator {
            return Err("mosaic and gateway allocator checks disagree");
        }
        Ok(())
    }
}

#[repr(C)]
struct RawVec<T> {
    cap: usize,
    ptr: *mut T,
    len: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MosaicCol {
    idx_cap: usize,
    idx_ptr: *mut usize,
    idx_len: usize,
    width: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MosaicRow {
    cols_cap: usize,
    cols_ptr: *mut MosaicCol,
    cols_len: usize,
    height: f32,
    flag: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HostCall {
    Alloc,
    Dealloc,
}

pub fn locate_no_mosaic(image: &Image) -> Result<NoMosaicTargets, String> {
    let notices = functions_referencing(image, b"clip-message-notice");
    if notices.is_empty() {
        return Err("clip-message-notice not found".to_owned());
    }
    let callees = |func: usize| image.callees(func, OUTSIDE_CALLS);
    let switches_on_four = |func: usize| -> bool {
        let Some((start, end)) = image.function_bounds(func) else {
            return false;
        };
        if image.arm64 {
            let row_height = u64::from(173.0f32.to_bits());
            return (start..end)
                .step_by(4)
                .filter_map(|pc| Some(arm64::decode(read_u32(image, pc)?, pc)))
                .any(|ins| matches!(ins, Ins::Mov { imm, .. } if imm == row_height))
                && flow::walk(image, start, end, |insn, state| match insn.flags {
                    Flags::Compared(compared)
                        if state.operand(compared.lhs) == Value::Argument(1) && compared.rhs == Operand::Imm(4) =>
                    {
                        ControlFlow::Break(())
                    }
                    _ => ControlFlow::Continue(()),
                })
                .is_some();
        }
        let body = x86_code(image, start, end);
        body.windows(8).any(|w| {
            w[0].mnemonic() == Mnemonic::Cmp
                && w[0].op0_kind() == OpKind::Register
                && w[0].op1_kind() == OpKind::Immediate8to64
                && w[0].immediate(1) == 4
                && w[1].mnemonic() == Mnemonic::Ja
                && w[2..]
                    .iter()
                    .any(|ins| ins.mnemonic() == Mnemonic::Jmp && ins.op0_kind() == OpKind::Register)
        })
    };
    let mut seen = BTreeSet::new();
    let mut frontier: Vec<usize> = notices.into_iter().collect();
    let mut layouts = BTreeSet::new();
    for _ in 0..2 {
        let mut next = Vec::new();
        for func in frontier {
            for callee in callees(func) {
                if seen.insert(callee) {
                    if switches_on_four(callee) {
                        layouts.insert(callee);
                    }
                    next.push(callee);
                }
            }
        }
        frontier = next;
    }
    let layouts: Vec<usize> = layouts.into_iter().collect();
    let [layout_mosaic] = layouts[..] else {
        return Err(format!("layout_mosaic not unique ({} matches)", layouts.len()));
    };

    let (start, end) = image
        .function_bounds(layout_mosaic)
        .ok_or("layout_mosaic has no bounds")?;
    let abi = arguments::abi(image).map_err(|refusal| refusal.describe("layout_mosaic"))?;
    // Windows keeps the cleanup that frees the rows in funclets right after the function.
    let (mut funclets, mut at) = (Vec::new(), end);
    while abi == Abi::Win64
        && let Some(funclet) = image.function_bounds(at).filter(|&(s, _)| s == at)
        && let Some(first) = ops::code(image, at, at + 16).first().copied()
        && let Op::Store {
            src: Operand::Reg(spilled),
            mem: Mem {
                base: Some(Reg::SP), ..
            },
            ..
        } = first.op
        && spilled == flow::argument_registers(abi)[1]
    {
        funclets.push(funclet);
        at = funclet.1;
    }
    let mut calls = Vec::new();
    let visit = |insn: &Insn, state: &State| {
        let target = match insn.op {
            Op::Call(Target::Direct(target)) => Some(target),
            Op::Call(Target::Slot(slot)) => image.slot(slot, Slots::InImage),
            _ => None,
        };
        if let Some(target) = target
            && let (first, Value::Constant(second)) = (state.argument(0), state.argument(1))
        {
            if matches!(first, Value::Constant(size) if size > ALIGN as u64) && second == ALIGN as u64 {
                calls.push((HostCall::Alloc, target));
            } else if state.argument(2) == Value::Constant(ALIGN as u64) {
                calls.push((HostCall::Dealloc, target));
            }
        }
        ControlFlow::<()>::Continue(())
    };
    if image.arm64 {
        flow::walk_outlined(image, Returns::InRegister, start, end, visit);
    } else {
        flow::walk_funclets(image, Returns::InRegister, (start, end), &funclets, visit);
    }
    let unique = |kind: HostCall| -> Vec<usize> {
        calls
            .iter()
            .filter(|(k, _)| *k == kind)
            .map(|&(_, target)| target)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    };
    let (allocs, deallocs) = (unique(HostCall::Alloc), unique(HostCall::Dealloc));
    let (&[host_alloc], &[host_dealloc]) = (allocs.as_slice(), deallocs.as_slice()) else {
        return Err(format!(
            "NoMosaic host allocators not unique (alloc={}, dealloc={})",
            allocs.len(),
            deallocs.len()
        ));
    };

    Ok(NoMosaicTargets {
        layout_mosaic: x86_entry(image, layout_mosaic, 4)?,
        host_alloc,
        host_dealloc,
    })
}

fn attachment_width(ratio: f32, available: f32) -> f32 {
    if !ratio.is_finite() || ratio <= 0.0 {
        return available;
    }
    (ratio * 350.0).max(160.0).min(available)
}

fn single_rows(
    out: *mut RawVec<MosaicRow>,
    ratios: *const f32,
    len: usize,
    max_width: f32,
    layout: impl Fn(*mut RawVec<MosaicRow>, *const f32, usize, f32),
) -> bool {
    let alloc_addr = super::gateway::allocator();
    let dealloc_addr = NO_MOSAIC_DEALLOC.load(Ordering::Relaxed);
    if !ENABLED.load(Ordering::Acquire)
        || ratios.is_null()
        || out.is_null()
        || !max_width.is_finite()
        || max_width <= 0.0
        || len <= 1
        || len > 128
        || alloc_addr == 0
        || dealloc_addr == 0
    {
        return false;
    }

    // SAFETY: both were read from layout_mosaic's own calls to Phoenix's allocator, (size, align) and (ptr, size, align).
    let host_alloc: extern "C-unwind" fn(usize, usize) -> *mut u8 = unsafe { std::mem::transmute(alloc_addr) };
    // SAFETY: as above.
    let host_dealloc: extern "C-unwind" fn(*mut u8, usize, usize) = unsafe { std::mem::transmute(dealloc_addr) };
    let row_size = core::mem::size_of::<MosaicRow>();
    let out_bytes = len * row_size;
    let out_ptr = host_alloc(out_bytes, ALIGN) as *mut MosaicRow;
    if out_ptr.is_null() {
        return false;
    }

    let mut built = 0usize;
    for i in 0..len {
        let mut tmp = RawVec::<MosaicRow> {
            cap: 0,
            ptr: core::ptr::null_mut(),
            len: 0,
        };
        // SAFETY: `ratios` holds `len` floats.
        let ratio = unsafe { *ratios.add(i) };
        let item_max_width = attachment_width(ratio, max_width);
        // SAFETY: as above, one ratio from index `i`.
        layout(&mut tmp, unsafe { ratios.add(i) }, 1, item_max_width);
        if tmp.len == 1 && !tmp.ptr.is_null() {
            // SAFETY: Phoenix returned one initialized row in a buffer of `tmp.cap` rows, `out_ptr` has room for `len`.
            unsafe {
                let row = *tmp.ptr;
                if row.cols_len >= 1 && !row.cols_ptr.is_null() {
                    let col = &*row.cols_ptr;
                    if col.idx_len >= 1 && !col.idx_ptr.is_null() {
                        *col.idx_ptr = i;
                    }
                }
                *out_ptr.add(built) = row;
            }
            built += 1;
        }
        if !tmp.ptr.is_null() && tmp.cap > 0 {
            host_dealloc(tmp.ptr as *mut u8, tmp.cap * row_size, ALIGN);
        }
    }

    if built == 0 {
        host_dealloc(out_ptr as *mut u8, out_bytes, ALIGN);
        return false;
    }

    // SAFETY: `out` is the caller's sret slot for a Vec<MosaicRow>.
    unsafe {
        *out = RawVec {
            cap: len,
            ptr: out_ptr,
            len: built,
        };
    }
    true
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl {eq_no_mosaic_entry}",
    ".p2align 2",
    "{eq_no_mosaic_entry}:",
    "    mov x2, x8",
    "    b {eq_no_mosaic_detour}",
    ".globl {eq_call_no_mosaic_tramp}",
    ".p2align 2",
    "{eq_call_no_mosaic_tramp}:",
    "    mov x16, x0",
    "    mov x8, x1",
    "    mov x0, x2",
    "    mov x1, x3",
    "    br x16",
    eq_no_mosaic_entry = sym eq_no_mosaic_entry,
    eq_no_mosaic_detour = sym eq_no_mosaic_detour,
    eq_call_no_mosaic_tramp = sym eq_call_no_mosaic_tramp,
);

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    fn eq_no_mosaic_entry();
    fn eq_call_no_mosaic_tramp(
        tramp: usize,
        sret: *mut RawVec<MosaicRow>,
        ratios: *const f32,
        len: usize,
        max_width: f32,
    );
}

#[cfg(target_arch = "aarch64")]
#[unsafe(no_mangle)]
extern "C" fn eq_no_mosaic_detour(ratios: *const f32, len: usize, sret: *mut RawVec<MosaicRow>, max_width: f32) {
    let tramp = NO_MOSAIC_TRAMP.load(Ordering::Acquire);
    // SAFETY: the trampoline keeps layout_mosaic's signature, the shim moves the sret pointer into x8.
    let layout = |out, ratios, len, width| unsafe { eq_call_no_mosaic_tramp(tramp, out, ratios, len, width) };
    if !single_rows(sret, ratios, len, max_width, layout) {
        layout(sret, ratios, len, max_width);
    }
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn no_mosaic_detour(
    out: *mut RawVec<MosaicRow>,
    ratios: *const f32,
    len: usize,
    max_width: f32,
) -> *mut RawVec<MosaicRow> {
    // SAFETY: the trampoline is set before the hook is written and keeps layout_mosaic's signature.
    let orig: extern "C-unwind" fn(*mut RawVec<MosaicRow>, *const f32, usize, f32) -> *mut RawVec<MosaicRow> =
        unsafe { std::mem::transmute(NO_MOSAIC_TRAMP.load(Ordering::Acquire)) };
    if single_rows(out, ratios, len, max_width, |out, ratios, len, width| {
        orig(out, ratios, len, width);
    }) {
        return out;
    }
    orig(out, ratios, len, max_width)
}

pub fn install(image: &Image) -> String {
    #[cfg(target_arch = "aarch64")]
    let detour = eq_no_mosaic_entry as *const () as usize;
    #[cfg(target_arch = "x86_64")]
    let detour = no_mosaic_detour as *const () as usize;
    match locate_no_mosaic(image) {
        Ok(targets) => {
            if let Err(reason) = targets.verify_allocator(super::gateway::allocator()) {
                return format!("NoMosaic: {reason}");
            }
            NO_MOSAIC_DEALLOC.store(targets.host_dealloc, Ordering::Relaxed);
            // SAFETY: `layout_mosaic` was matched by its anchors and the detour keeps its signature.
            match unsafe { Hook::install(targets.layout_mosaic, detour, &NO_MOSAIC_TRAMP) } {
                Ok(h) => {
                    std::mem::forget(h);
                    settings_model::on_change(|key| {
                        if key == SETTING {
                            let enabled = settings_model::get_or(SETTING, false);
                            crate::log(if enabled {
                                "NoMosaic: enabled"
                            } else {
                                "NoMosaic: disabled"
                            });
                            ENABLED.store(enabled, Ordering::Release);
                        }
                    });
                    let enabled = settings_model::get_or(SETTING, false);
                    ENABLED.store(enabled, Ordering::Release);
                    format!(
                        "NoMosaic: hooked layout_mosaic at {:#x}, alloc {:#x}, dealloc {:#x}, enabled {enabled}, build {:.8}",
                        targets.layout_mosaic - image.base,
                        targets.host_alloc - image.base,
                        targets.host_dealloc - image.base,
                        env!("EQUICORD_GIT_HASH")
                    )
                }
                Err(e) => format!("NoMosaic: hook failed: {e}"),
            }
        }
        Err(e) => format!("NoMosaic: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachments_fit_the_chat_column_even_below_the_thumbnail_minimum() {
        for ratio in [0.02, 0.5, 1.0, 2.0, f32::NAN, f32::INFINITY] {
            assert_eq!(attachment_width(ratio, 120.0), 120.0);
        }
        assert_eq!(attachment_width(0.02, 600.0), 160.0);
        assert_eq!(attachment_width(0.5, 600.0), 175.0);
        assert_eq!(attachment_width(1.0, 600.0), 350.0);
        assert_eq!(attachment_width(2.0, 600.0), 600.0);
    }

    #[test]
    fn refuses_an_unverified_mosaic_allocator() {
        let targets = NoMosaicTargets {
            layout_mosaic: 1,
            host_alloc: 2,
            host_dealloc: 3,
        };
        assert!(targets.verify_allocator(0).is_err());
        assert!(targets.verify_allocator(4).is_err());
        assert!(targets.verify_allocator(2).is_ok());
        assert!(
            NoMosaicTargets {
                host_dealloc: 2,
                ..targets
            }
            .verify_allocator(2)
            .is_err()
        );
    }

    #[test]
    fn mosaic_rows_and_columns_match_phoenix() {
        use std::mem::{offset_of, size_of};

        assert_eq!(size_of::<super::MosaicRow>(), 32);
        assert_eq!(offset_of!(super::MosaicRow, flag), 28);
        assert_eq!(size_of::<super::MosaicCol>(), 32);
        assert_eq!(offset_of!(super::MosaicCol, width), 24);
    }

    #[test]
    fn locates_the_sites() {
        use crate::utils::pins::{Address, Pins};
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let at = |address: usize| Address(address - image.base);
            let found = locate_no_mosaic(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "no_mosaic");
            pins.pin("layout_mosaic", Some(at(found.layout_mosaic)));
            pins.pin("host_alloc", Some(at(found.host_alloc)));
            pins.pin("host_dealloc", Some(at(found.host_dealloc)));
        }
    }
}
