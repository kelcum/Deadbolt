use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use iced_x86::{Code, Decoder, DecoderOptions, OpKind, Register};
use serde_json::Value;

use crate::plugins::natives;
use crate::utils::arm64::{self, Ins};
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Callees, Image, Survivors, choose};

const FRINTA: u32 = 0x1E66_4000;
const FRINTM: u32 = 0x1E65_4000;
const FMOV_HALF: u32 = 0x1E6C_1000;
const FMOV_ONE: u32 = 0x1E6E_1000;
const TRUNCATE: u8 = 0xb;
const LEAF_BYTES: usize = 0x400;

static FLOOR: AtomicBool = AtomicBool::new(false);
static PATCHES: Mutex<Vec<Patch>> = Mutex::new(Vec::new());

struct Patch {
    at: usize,
    original: Vec<u8>,
    floored: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Round {
    Function(usize),
    Slot(usize),
    Inline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Site {
    Call(usize),
    // A `mov reg, [rip + slot]` whose register is then called.
    Load(usize),
    // A `frinta`, or on Intel the `addsd` of the signed half before a truncating `roundsd`.
    Inline(usize),
}

#[derive(Debug)]
struct Found {
    select: usize,
    round: Round,
    sites: Vec<Site>,
    step: Site,
    // Where inline rounding gets the 0.5 the step adds.
    half: Option<usize>,
}

fn round_uses(image: &Image, function: usize) -> Vec<(Round, Site)> {
    let bounds = image.function_bounds(function).or_else(|| {
        // Windows arm64 has no unwind entry for a leaf, it ends at the first exit no branch jumps over.
        let mut furthest = function;
        (function..function + LEAF_BYTES)
            .step_by(4)
            .take_while(|_| image.arm64)
            .find(
                |&at| match image.read_uint(at, 4).map(|word| arm64::decode(word as u32, at)) {
                    Some(Ins::BCond { target, .. } | Ins::Cbz { target, .. } | Ins::Tbz { target, .. }) => {
                        furthest = furthest.max(target);
                        false
                    }
                    Some(Ins::B(target)) => {
                        furthest = furthest.max(target);
                        furthest <= at
                    }
                    Some(Ins::Ret) => furthest <= at,
                    _ => false,
                },
            )
            .map(|exit| (function, exit + 4))
    });
    let Some((start, end)) = bounds else {
        return Vec::new();
    };
    let Some(bytes) = image.read(start, end - start) else {
        return Vec::new();
    };
    if image.arm64 {
        return (start..)
            .step_by(4)
            .zip(bytes.as_chunks::<4>().0)
            .filter(|(_, word)| u32::from_le_bytes(**word) & !0x3FF == FRINTA)
            .map(|(site, _)| (Round::Inline, Site::Inline(site)))
            .collect();
    }
    let mut loaded = HashMap::new();
    let mut signed = Register::None;
    let mut biased = HashMap::new();
    let mut uses = Vec::new();
    for ins in Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE) {
        let site = ins.ip() as usize;
        match ins.code() {
            Code::Call_rel32_64 => uses.push((Round::Function(ins.near_branch_target() as usize), Site::Call(site))),
            Code::Call_rm64 if ins.is_ip_rel_memory_operand() => {
                uses.push((Round::Slot(ins.ip_rel_memory_address() as usize), Site::Call(site)));
            }
            Code::Call_rm64 if ins.op0_kind() == OpKind::Register => {
                if let Some(&(slot, load)) = loaded.get(&ins.op0_register()) {
                    uses.push((Round::Slot(slot), Site::Load(load)));
                }
            }
            Code::Mov_r64_rm64 if ins.is_ip_rel_memory_operand() => {
                loaded.insert(ins.op0_register(), (ins.ip_rel_memory_address() as usize, site));
            }
            Code::Addsd_xmm_xmmm64 if ins.op1_kind() == OpKind::Register && ins.op0_register() == signed => {
                biased.insert(signed, site);
            }
            Code::Roundsd_xmm_xmmm64_imm8 if ins.immediate8() == TRUNCATE => {
                if let Some(add) = biased.remove(&ins.op1_register()) {
                    uses.push((Round::Inline, Site::Inline(add)));
                }
            }
            _ => {}
        }
        signed = match ins.code() {
            Code::Orpd_xmm_xmmm128 | Code::Orps_xmm_xmmm128 => ins.op0_register(),
            _ => Register::None,
        };
    }
    uses
}

fn locate(image: &Image) -> Result<Found, String> {
    let functions: BTreeSet<usize> = image
        .functions_in_file(b"intl/src/relative.rs")
        .into_iter()
        .map(|(start, _)| start)
        .collect();
    let callees: BTreeSet<usize> = functions
        .iter()
        .flat_map(|&function| image.callees(function, Callees::CALLS))
        .collect();
    let (select, round, sites) = choose(callees, Survivors::One, |callee| {
        let uses = round_uses(image, callee);
        let repeated: BTreeSet<Round> = uses
            .iter()
            .map(|&(round, _)| round)
            .filter(|&round| uses.iter().filter(|&&(other, _)| other == round).count() >= 5)
            .collect();
        let [round] = repeated.into_iter().collect::<Vec<_>>()[..] else {
            return Err("does not repeat one call per unit".to_owned());
        };
        if let Round::Function(function) = round
            && !image.callees(function, Callees::CALLS).is_empty()
        {
            return Err("its repeated callee is not a leaf".to_owned());
        }
        let sites: BTreeSet<Site> = uses
            .into_iter()
            .filter(|&(other, _)| other == round)
            .map(|(_, site)| site)
            .collect();
        Ok((callee, round, sites.into_iter().collect::<Vec<_>>()))
    })
    .named("relative time unit picker")?;
    let (function, step) = choose(functions.iter().copied(), Survivors::One, |function| {
        if function == select || !image.callees(function, Callees::CALLS).contains(&select) {
            return Err("does not pick a unit".to_owned());
        }
        let [site] = round_uses(image, function)
            .into_iter()
            .filter(|&(other, _)| other == round)
            .map(|(_, site)| site)
            .collect::<Vec<_>>()[..]
        else {
            return Err("does not round once".to_owned());
        };
        Ok((function, site))
    })
    .named("relative time refresh step")?;
    let half = match step {
        Site::Inline(at) => Some(added_half(image, function, at).ok_or("relative time refresh step adds no half")?),
        _ => None,
    };
    Ok(Found {
        select,
        round,
        sites,
        step,
        half,
    })
}

fn added_half(image: &Image, function: usize, round: usize) -> Option<usize> {
    let (start, end) = image.function_bounds(function)?;
    if image.arm64 {
        let words: Vec<(usize, u32)> = (start..)
            .step_by(4)
            .zip(image.read(start, end - start)?.as_chunks::<4>().0)
            .map(|(site, word)| (site, u32::from_le_bytes(*word)))
            .collect();
        let rounded = image.read_uint(round, 4)? as u32 & 0x1F;
        let (add, half) = words
            .iter()
            .filter(|&&(site, _)| site > round)
            .find_map(|&(site, word)| {
                let (left, right) = (word >> 5 & 0x1F, word >> 16 & 0x1F);
                (word & 0xFFE0_FC00 == 0x1E60_2800 && (left == rounded || right == rounded))
                    .then_some((site, if left == rounded { right } else { left }))
            })?;
        return words
            .iter()
            .rev()
            .find(|&&(site, word)| site < add && word == FMOV_HALF | half)
            .map(|&(site, _)| site);
    }
    let mut code = Decoder::with_ip(64, image.read(round, end - round)?, round as u64, DecoderOptions::NONE)
        .into_iter()
        .skip_while(|ins| ins.code() != Code::Roundsd_xmm_xmmm64_imm8);
    let rounded = code.next()?.op0_register();
    code.find(|ins| ins.code() == Code::Addsd_xmm_xmmm64 && ins.op0_register() == rounded)
        .filter(|ins| {
            ins.is_ip_rel_memory_operand()
                && image.read_uint(ins.ip_rel_memory_address() as usize, 8) == Some(0.5f64.to_bits() as usize)
        })
        .map(|ins| ins.ip() as usize)
}

// Counts are never negative, so on Intel the truncation floors once the half is left out before it.
fn inline_patch(image: &Image, at: usize) -> Option<Patch> {
    if image.arm64 {
        let word = image.read_uint(at, 4)? as u32;
        return Some(Patch {
            at,
            original: word.to_le_bytes().to_vec(),
            floored: (word ^ FRINTA ^ FRINTM).to_le_bytes().to_vec(),
        });
    }
    let code = image.read(at, 16)?;
    let len = Decoder::with_ip(64, code, at as u64, DecoderOptions::NONE)
        .decode()
        .len();
    let original = code[..len].to_vec();
    let mut floored = original.clone();
    floored[0] = 0x66;
    floored[len - 2] = 0x28;
    Some(Patch { at, original, floored })
}

fn half_patch(image: &Image, at: usize) -> Result<Patch, String> {
    if image.arm64 {
        let word = image.read_uint(at, 4).ok_or("the half is outside the image")? as u32;
        return Ok(Patch {
            at,
            original: word.to_le_bytes().to_vec(),
            floored: (word ^ FMOV_HALF ^ FMOV_ONE).to_le_bytes().to_vec(),
        });
    }
    let code = image.read(at, 16).ok_or("the half is outside the image")?;
    let mut decoder = Decoder::with_ip(64, code, at as u64, DecoderOptions::NONE);
    let ins = decoder.decode();
    let offset = decoder.get_constant_offsets(&ins).displacement_offset();
    let cell = crate::utils::sys::alloc_data_near(at, 8);
    if cell == 0 {
        return Err("no memory near the half".to_owned());
    }
    // SAFETY: a fresh allocation of at least 8 bytes.
    unsafe { (cell as *mut f64).write(1.0) };
    let disp = i32::try_from(cell as i64 - (at + ins.len()) as i64).map_err(|_| "no memory near the half")?;
    Ok(Patch {
        at: at + offset,
        original: code[offset..offset + 4].to_vec(),
        floored: disp.to_le_bytes().to_vec(),
    })
}

fn write(patches: &[Patch], floor: bool) -> bool {
    patches.iter().all(|patch| {
        let bytes = if floor { &patch.floored } else { &patch.original };
        // SAFETY: each patch is one located instruction, or its displacement, and both versions are as long.
        unsafe { crate::utils::sys::write_code(patch.at, bytes) }
    })
}

extern "C" fn rounded(value: f64) -> f64 {
    if FLOOR.load(Ordering::Relaxed) {
        value.floor()
    } else {
        value.round()
    }
}

// Phoenix adds 0.5 to this to get the point where the shown count next changes.
extern "C" fn next_change(value: f64) -> f64 {
    if FLOOR.load(Ordering::Relaxed) {
        value.floor() + 0.5
    } else {
        value.round()
    }
}

pub fn install(image: &Image) -> String {
    let found = match locate(image) {
        Ok(found) => found,
        Err(error) => return format!("relative time: {error}"),
    };
    let original = match found.round {
        Round::Function(function) => function,
        Round::Slot(slot) => image.read_uint(slot, 8).unwrap_or_default(),
        Round::Inline => 0,
    };
    let mut patches = Vec::new();
    let redirects = found
        .sites
        .iter()
        .map(|&site| (site, rounded as *const () as usize))
        .chain([(found.step, next_change as *const () as usize)]);
    for (site, detour) in redirects {
        let result = match site {
            Site::Call(at) => replace_direct_call(image, at, original, detour, || Ok(())),
            Site::Load(at) => {
                let cell = crate::utils::sys::alloc_data_near(at, 8);
                let bytes = image.read(at, 16).unwrap_or_default();
                let mut decoder = Decoder::with_ip(64, bytes, at as u64, DecoderOptions::NONE);
                let ins = decoder.decode();
                let offset = decoder.get_constant_offsets(&ins).displacement_offset();
                match i32::try_from(cell as i64 - (at + ins.len()) as i64) {
                    // SAFETY: the cell is a fresh 8 byte allocation, and the load's displacement then points at it.
                    Ok(disp) if cell != 0 => unsafe {
                        (cell as *mut usize).write(detour);
                        crate::utils::sys::write_code(at + offset, &disp.to_le_bytes())
                    }
                    .then_some(())
                    .ok_or_else(|| "could not write the load".to_owned()),
                    _ => Err("no memory near the load".to_owned()),
                }
            }
            Site::Inline(at) => inline_patch(image, at)
                .map(|patch| patches.push(patch))
                .ok_or_else(|| "rounding is outside the image".to_owned()),
        };
        if let Err(error) = result {
            return format!("relative time: redirect failed: {error}");
        }
    }
    if let Some(at) = found.half {
        match half_patch(image, at) {
            Ok(patch) => patches.push(patch),
            Err(error) => return format!("relative time: {error}"),
        }
    }
    *PATCHES.lock().unwrap_or_else(|e| e.into_inner()) = patches;
    natives::register("setRelativeTimeFloor", |args| {
        let enabled = args[0].as_bool().ok_or("setRelativeTimeFloor expects a boolean")?;
        let patches = PATCHES.lock().unwrap_or_else(|e| e.into_inner());
        if FLOOR.load(Ordering::Relaxed) != enabled && !write(&patches, enabled) {
            write(&patches, !enabled);
            return Err("could not write the rounding".to_owned());
        }
        FLOOR.store(enabled, Ordering::Relaxed);
        Ok(Value::Bool(true))
    });
    format!("relative time: rounding redirected in {:#x}", found.select - image.base)
}

#[cfg(test)]
mod tests {
    use super::{Round, Site};

    #[test]
    fn locates_relative_time() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let found = super::locate(&image).unwrap_or_else(|error| panic!("{variable}: {error}"));
            let address = |site| match site {
                Site::Call(at) | Site::Load(at) | Site::Inline(at) => at,
            };
            let mut pins = crate::utils::pins::Pins::open(&image, "relative_time");
            pins.address("select", found.select);
            match found.round {
                Round::Function(function) => pins.address("round", function),
                Round::Slot(slot) => pins.address("round_slot", slot),
                Round::Inline => pins.address("half", found.half.expect("half")),
            }
            pins.addresses("sites", found.sites.iter().copied().map(address));
            pins.address("step", address(found.step));
        }
    }

    #[test]
    fn rounds_until_floored() {
        assert_eq!(super::rounded(7.6), 8.0);
        assert_eq!(super::next_change(3.7), 4.0);
        super::FLOOR.store(true, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(super::rounded(7.6), 7.0);
        assert_eq!(super::next_change(3.7) + 0.5, 4.0);
        super::FLOOR.store(false, std::sync::atomic::Ordering::Relaxed);
    }
}
