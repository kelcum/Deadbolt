use std::collections::BTreeSet;

use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind};

use crate::utils::arm64::{self, Ins};
use crate::utils::image::Image;

pub(super) fn read_u32(image: &Image, addr: usize) -> Option<u32> {
    Some(u32::from_le_bytes(image.read(addr, 4)?.try_into().ok()?))
}

pub(super) fn read_vtable_fn(image: &Image, slot_addr: usize) -> Option<usize> {
    let raw = u64::from_le_bytes(image.read(slot_addr, 8)?.try_into().ok()?);
    let cand = raw as usize;
    if cand >= image.base && cand < image.base + image.size {
        return Some(cand);
    }
    if (raw >> 63) == 0 {
        let rva = (raw & 0x000f_ffff_ffff) as usize;
        if rva > 0 && rva < image.size {
            return Some(image.base + rva);
        }
    }
    None
}

pub(super) fn functions_referencing(image: &Image, needle: &[u8]) -> BTreeSet<usize> {
    image
        .find(needle)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect()
}

/// Find every `ADRP + ADD` materialized address inside `[start, end)`.
pub(super) fn adrp_add_targets(image: &Image, start: usize, end: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut pc = start;
    while pc + 8 <= end {
        if let (Some(w0), Some(w1)) = (read_u32(image, pc), read_u32(image, pc + 4)) {
            if let (Ins::Adrp { rd, page }, Ins::Add { rn, imm, .. }) =
                (arm64::decode(w0, pc), arm64::decode(w1, pc + 4))
            {
                if rd == rn && imm >= 0 {
                    out.push((pc, page.wrapping_add(imm as usize)));
                }
            }
        }
        pc += 4;
    }
    out
}

pub(super) fn address_loads(image: &Image, start: usize, end: usize) -> Vec<(usize, usize)> {
    if image.arm64 {
        return adrp_add_targets(image, start, end);
    }
    x86_code(image, start, end)
        .into_iter()
        .filter(|ins| ins.mnemonic() == Mnemonic::Lea && ins.is_ip_rel_memory_operand())
        .map(|ins| (ins.ip() as usize, ins.ip_rel_memory_address() as usize))
        .collect()
}

pub(super) fn x86_code(image: &Image, start: usize, end: usize) -> Vec<Instruction> {
    let Some(bytes) = end.checked_sub(start).and_then(|len| image.read(start, len)) else {
        return Vec::new();
    };
    Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
        .into_iter()
        .collect()
}

/// Follow up to 3 unconditional tail-jump (`B target`) thunks.
pub(super) fn follow_tail_branches(image: &Image, mut func: usize) -> usize {
    for _ in 0..3 {
        let Some((start, end)) = image.function_bounds(func) else {
            break;
        };
        let mut last_b = None;
        let mut pc = start;
        while pc + 4 <= end {
            if let Some(w) = read_u32(image, pc) {
                if let Ins::B(target) = arm64::decode(w, pc) {
                    if target < start || target >= end {
                        last_b = Some(target);
                    }
                }
            }
            pc += 4;
        }
        // Only follow pure thunk functions (very small body ending in `B`).
        if end - start <= 0x20 {
            if let Some(next) = last_b {
                func = next;
                continue;
            }
        }
        break;
    }
    func
}

pub(super) fn x86_calls(image: &Image, start: usize, end: usize) -> Vec<usize> {
    x86_code(image, start, end)
        .into_iter()
        .filter(|ins| ins.mnemonic() == Mnemonic::Call)
        .filter_map(|ins| match ins.op0_kind() {
            OpKind::NearBranch64 => Some(ins.near_branch_target() as usize),
            OpKind::Memory if ins.is_ip_rel_memory_operand() => {
                read_vtable_fn(image, ins.ip_rel_memory_address() as usize)
            }
            _ => None,
        })
        .collect()
}

pub(super) fn calls(image: &Image, start: usize, end: usize) -> Vec<(usize, usize)> {
    let mut out = image.calls_in(start, end);
    if !image.arm64 {
        out.extend(
            x86_code(image, start, end)
                .iter()
                .filter(|ins| ins.mnemonic() == Mnemonic::Call && ins.is_ip_rel_memory_operand())
                .filter_map(|ins| {
                    let target = read_vtable_fn(image, ins.ip_rel_memory_address() as usize)?;
                    Some((ins.ip() as usize, target))
                }),
        );
        out.sort_unstable();
    }
    out
}

pub(super) fn x86_body(image: &Image, func: usize) -> Option<((usize, usize), Vec<Instruction>)> {
    let (start, end) = image.function_bounds(func)?;
    Some(((start, end), x86_code(image, start, end)))
}

pub(super) fn x86_has_immediate(ins: &Instruction, value: u64) -> bool {
    (0..ins.op_count()).any(|op| {
        matches!(
            ins.op_kind(op),
            OpKind::Immediate8
                | OpKind::Immediate16
                | OpKind::Immediate32
                | OpKind::Immediate64
                | OpKind::Immediate8to16
                | OpKind::Immediate8to32
                | OpKind::Immediate8to64
                | OpKind::Immediate32to64
        ) && ins.immediate(op) == value
    })
}

pub(super) fn x86_entry(image: &Image, target: usize, arguments: usize) -> Result<usize, String> {
    if !image.arm64 {
        crate::utils::arguments::forwards(image, target, arguments)
            .map_err(|refusal| refusal.describe("hook target"))?;
    }
    Ok(target)
}

pub(super) const FMOV_S0_1_0: u32 = 0x1e2e_1000;

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub(super) fn decode_movz_w(w: u32) -> Option<(u8, u16, u8)> {
    if (w & 0xff80_0000) != 0x5280_0000 {
        return None;
    }
    let rd = (w & 0x1f) as u8;
    let imm16 = ((w >> 5) & 0xffff) as u16;
    let hw = ((w >> 21) & 0x3) as u8;
    Some((rd, imm16, hw))
}

pub(super) fn unique_caller_of(image: &Image, func: usize, label: &str) -> Result<usize, String> {
    let mut callers: Vec<usize> = image
        .call_refs(func)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    callers.sort_unstable();
    callers.dedup();
    match callers[..] {
        [only] => Ok(only),
        _ => Err(format!("{label} not unique ({} matches)", callers.len())),
    }
}

pub(super) fn unique_caller(image: &Image, func: usize, label: &str) -> Result<usize, String> {
    if image.arm64 || !image.call_refs(func).is_empty() {
        return unique_caller_of(image, func, label);
    }
    let callers: BTreeSet<usize> = image
        .callers(func)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    match callers.into_iter().collect::<Vec<_>>()[..] {
        [only] => Ok(only),
        ref all => Err(format!("{label} not unique ({} matches)", all.len())),
    }
}

#[derive(Debug, Clone, Copy)]
pub struct LivePatchTarget {
    pub site: usize,
    pub orig_word: u32,
    pub enabled_word: u32,
}

pub(super) fn external_callees_of(image: &Image, func: usize) -> Vec<usize> {
    let Some((s, e)) = image.function_bounds(func) else {
        return Vec::new();
    };
    let mut out: Vec<usize> = image
        .calls_in(s, e)
        .into_iter()
        .filter_map(|(_, c)| (c < s || c >= e).then_some(c))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

pub(super) fn last_external_b(image: &Image, func: usize) -> Option<usize> {
    let (s, e) = image.function_bounds(func)?;
    let mut last = None;
    let mut pc = s;
    while pc + 4 <= e {
        if let Some(w) = read_u32(image, pc) {
            if let Ins::B(target) = arm64::decode(w, pc) {
                if target < s || target >= e {
                    last = Some(target);
                }
            }
        }
        pc += 4;
    }
    last
}

pub(super) fn lea_sites_in(image: &Image, needle: &[u8], start: usize, end: usize) -> Vec<usize> {
    let mut sites: Vec<usize> = image
        .find(needle)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter(|&site| site >= start && site < end)
        .collect();
    sites.sort_unstable();
    sites.dedup();
    sites
}
