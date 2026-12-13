use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use iced_x86::{Code, ConditionCode, Decoder, DecoderOptions, Register};

use super::BADGES;
use crate::api::settings_model::{self, ANALYTICS};
use crate::utils::arguments::{self, Abi, Refusal};
use crate::utils::arm64::{self, Addressing, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::Image;

static GATE_TRAMP: AtomicUsize = AtomicUsize::new(0);
static TRACK_TRAMP: AtomicUsize = AtomicUsize::new(0);
static GATE_INLINED: AtomicBool = AtomicBool::new(false);
static NO_ANALYTICS: [u64; 0x200] = [0; 0x200];

thread_local! {
    static SKIP_NEXT: Cell<bool> = const { Cell::new(false) };
}

type Gate = extern "C-unwind" fn(usize, *const u8, usize) -> bool;
#[cfg(not(target_arch = "aarch64"))]
type Track = extern "C-unwind" fn(
    usize,
    usize,
    usize,
    *const u8,
    usize,
    *const u64,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
) -> usize;
const GATE_ARGUMENTS: usize = 3;
const TRACK_ARGUMENTS: usize = 13;

// The properties are a serde_json Value with preserve_order. An Object keeps its entries
// Vec at +0, the other variants store 1 << 63 | variant there. An entry is 0x68 bytes:
// the key String, the Value at +0x18, then the hash.
unsafe fn property<'a>(value: *const u64, key: &[u8]) -> Option<&'a [u8]> {
    if (*value as i64) < 0 {
        return None;
    }
    let text = |ptr: u64, len: u64| std::slice::from_raw_parts(ptr as *const u8, len as usize);
    let (entries, len) = (*value.add(1) as *const u64, *value.add(2) as usize);
    let entry = (0..len)
        .map(|i| entries.add(i * 13))
        .find(|&entry| text(*entry.add(1), *entry.add(2)) == key)?;
    let value = entry.add(3);
    (*value == 1 << 63 | 3).then(|| text(*value.add(2), *value.add(3)))
}

fn blocked(name: &[u8], properties: Option<*const u64>) -> bool {
    if !settings_model::get(ANALYTICS.key) {
        return false;
    }
    if !settings_model::get_or(BADGES, true) {
        return true;
    }
    match name {
        b"launch_game" | b"running_game_heartbeat" => false,
        b"media_session_joined" | b"video_stream_started" | b"video_stream_ended" => {
            // SAFETY: the tracker's properties argument is a live Value.
            properties.is_some_and(|properties| unsafe {
                property(properties, b"context") != Some(b"stream")
                    || property(properties, b"participant_type") == Some(b"receiver")
            })
        }
        _ => true,
    }
}

extern "C-unwind" fn gate_detour(analytics: usize, name: *const u8, len: usize) -> bool {
    // SAFETY: the event name is a &str.
    if SKIP_NEXT.take() || blocked(unsafe { std::slice::from_raw_parts(name, len) }, None) {
        return true;
    }
    // SAFETY: set before the entry is patched.
    let original: Gate = unsafe { std::mem::transmute(GATE_TRAMP.load(Ordering::Acquire)) };
    original(analytics, name, len)
}

#[cfg(not(target_arch = "aarch64"))]
#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn track_detour(
    out: usize,
    analytics: usize,
    flag: usize,
    name: *const u8,
    len: usize,
    properties: *const u64,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
    g: usize,
) -> usize {
    // The tracker asks the gate before anything else, so it reads this skip.
    // SAFETY: the event name is a &str.
    let skip = blocked(unsafe { std::slice::from_raw_parts(name, len) }, Some(properties));
    let inlined = GATE_INLINED.load(Ordering::Acquire);
    SKIP_NEXT.set(skip && !inlined);
    let analytics = if skip && inlined {
        NO_ANALYTICS.as_ptr() as usize
    } else {
        analytics
    };
    // SAFETY: set before the entry is patched.
    let original: Track = unsafe { std::mem::transmute(TRACK_TRAMP.load(Ordering::Acquire)) };
    original(out, analytics, flag, name, len, properties, a, b, c, d, e, f, g)
}

// On AArch64, the 8 non-sret arguments arrive in x0..x7 and indirect return `out` arrives in x8.
// Stack arguments sit above `sp`, so tail-branching after updating `x0` keeps all 13 arguments intact.
#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_track_entry",
    "_eq_track_entry:",
    "stp x29, x30, [sp, #-96]!",
    "mov x29, sp",
    "stp x0, x1, [sp, #16]",
    "stp x2, x3, [sp, #32]",
    "stp x4, x5, [sp, #48]",
    "stp x6, x7, [sp, #64]",
    "str x8, [sp, #80]",
    "add x0, sp, #16",
    "bl _eq_track_prepare",
    "mov x9, x0",
    "ldr x8, [sp, #80]",
    "ldp x6, x7, [sp, #64]",
    "ldp x4, x5, [sp, #48]",
    "ldp x2, x3, [sp, #32]",
    "ldp x0, x1, [sp, #16]",
    "ldp x29, x30, [sp], #96",
    "br x9",
);

#[cfg(target_arch = "aarch64")]
unsafe extern "C-unwind" {
    fn eq_track_entry();
}

#[cfg(target_arch = "aarch64")]
#[unsafe(no_mangle)]
extern "C-unwind" fn eq_track_prepare(args: *mut [usize; 8]) -> usize {
    // SAFETY: `eq_track_entry` spilled x0..x7 into `args`.
    let args = unsafe { &mut *args };
    let name = args[2] as *const u8;
    let len = args[3];
    let properties = args[4] as *const u64;
    // SAFETY: the event name is a &str and properties is a live serde_json Value.
    let skip = blocked(unsafe { std::slice::from_raw_parts(name, len) }, Some(properties));
    let inlined = GATE_INLINED.load(Ordering::Acquire);
    SKIP_NEXT.set(skip && !inlined);
    if skip && inlined {
        args[0] = NO_ANALYTICS.as_ptr() as usize;
    }
    TRACK_TRAMP.load(Ordering::Acquire)
}

fn locate(image: &Image) -> Result<([usize; 2], bool), String> {
    let unique = |name: &str, mut found: Vec<usize>| {
        found.sort_unstable();
        found.dedup();
        match found[..] {
            [found] => Ok(found),
            _ => Err(format!("notrack: {name} not unique ({} matches)", found.len())),
        }
    };
    let lists = image
        .find(b"session_start_client")
        .into_iter()
        .flat_map(|name| image.pointer_refs(name))
        .filter(|&entry| image.read(entry + 8, 8) == Some(&20usize.to_le_bytes()[..]));
    let mut functions: Vec<usize> = lists
        .flat_map(|list| image.lea_refs(list))
        .filter_map(|site| image.function_start(site))
        .collect();
    functions.sort_unstable();
    functions.dedup();
    // The Linux build calls through GOT slots as well as directly.
    let calls = |function: usize| {
        let Some((start, end)) = image.function_bounds(function) else {
            return Vec::new();
        };
        if image.arm64 {
            return image
                .calls_in(start, end)
                .into_iter()
                .filter_map(|(_, target)| image.function_bounds(target).filter(|&(from, _)| from == target))
                .map(|(from, _)| from)
                .collect();
        }
        let bytes = image.read(start, end - start).unwrap_or_default();
        Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
            .into_iter()
            .filter_map(|ins| match ins.code() {
                Code::Call_rel32_64 | Code::Jmp_rel32_64 => Some(ins.near_branch_target() as usize),
                Code::Call_rm64 if ins.is_ip_rel_memory_operand() => image
                    .read(ins.ip_rel_memory_address() as usize, 8)
                    .map(|slot| usize::from_le_bytes(slot.try_into().unwrap())),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let inlined = functions.len() > 1;
    let (gate, track) = if inlined {
        let track = unique(
            "event tracker",
            functions
                .iter()
                .copied()
                .filter(|&function| {
                    functions
                        .iter()
                        .any(|&other| other != function && calls(other).contains(&function))
                })
                .collect(),
        )?;
        let checks = calls(track);
        let gate = unique(
            "event gate",
            functions
                .iter()
                .copied()
                .filter(|&function| matches!(calls(function)[..], [check] if checks.contains(&check)))
                .collect(),
        )?;
        if image.arm64 {
            let (start, end) = image.function_bounds(track).unwrap_or((track, track));
            let words = image.read(start, end - start).unwrap_or_default();
            let insns: Vec<Ins> = words
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .map(|(i, chunk)| arm64::decode(u32::from_le_bytes(*chunk), start + i * 4))
                .collect();
            let pos = insns.iter().position(|ins| {
                matches!(
                    ins,
                    Ins::Load { rn: 0, .. }
                        | Ins::LoadPair { rn: 0, .. }
                        | Ins::Store { rn: 0, .. }
                        | Ins::Add { rn: 0, .. }
                        | Ins::AddReg { rn: 0, .. }
                        | Ins::AddReg { rm: 0, .. }
                        | Ins::MovReg { rm: 0, .. }
                        | Ins::Cbz { rt: 0, .. }
                        | Ins::Tbz { rt: 0, .. }
                )
            });
            let checked = pos.is_some_and(|i| {
                matches!(
                    (insns.get(i), insns.get(i + 1)),
                    (
                        Some(Ins::Load {
                            rt,
                            rn: 0,
                            offset,
                            size: 1,
                            mode: Addressing::Offset,
                            simd: false,
                        }),
                        Some(Ins::Tbz {
                            rt: brt,
                            bit: 0,
                            nonzero: false,
                            ..
                        } | Ins::Cbz {
                            rt: brt,
                            nonzero: false,
                            ..
                        }),
                    ) if brt == rt && (0..size_of_val(&NO_ANALYTICS) as i64).contains(offset)
                )
            });
            if !checked {
                return Err(format!(
                    "notrack: event tracker at {track:#x} does not test the analytics flag first"
                ));
            }
        } else {
            let analytics = match arguments::abi(image) {
                Ok(Abi::Win64) => Register::RDX,
                _ => Register::RSI,
            };
            let (start, end) = image.function_bounds(track).unwrap_or((track, track));
            let code = image.read(start, end - start).unwrap_or_default();
            let mut decoder = Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE);
            let read = decoder.iter().find(|ins| {
                ins.memory_base() == analytics || (0..ins.op_count()).any(|op| ins.op_register(op) == analytics)
            });
            let next = decoder.iter().next();
            let checked = read.zip(next).is_some_and(|(read, next)| {
                read.code() == Code::Cmp_rm8_imm8
                    && read.memory_base() == analytics
                    && read.memory_index() == Register::None
                    && read.immediate8() == 0
                    && read.memory_displacement64() < size_of_val(&NO_ANALYTICS) as u64
                    && next.condition_code() == ConditionCode::e
            });
            if !checked {
                return Err(format!(
                    "notrack: event tracker at {track:#x} does not test the analytics flag first"
                ));
            }
        }
        (gate, track)
    } else {
        let gate = unique("event gate", functions)?;
        let launch = unique(
            "launch_game tracking",
            image
                .find(b"launch_game")
                .into_iter()
                .flat_map(|name| image.lea_refs(name))
                .filter_map(|site| image.function_start(site))
                .filter(|&function| calls(function).contains(&gate))
                .collect(),
        )?;
        let callees = calls(launch);
        let direct: Vec<usize> = callees
            .iter()
            .copied()
            .filter(|&target| target != gate && calls(target).contains(&gate))
            .collect();
        // Windows 61a206dc reaches the tracker through a wrapper that takes the same arguments.
        let track = unique(
            "event tracker",
            if direct.is_empty() {
                callees
                    .into_iter()
                    .filter(|&target| {
                        target != gate
                            && calls(target)
                                .into_iter()
                                .any(|inner| inner != gate && calls(inner).contains(&gate))
                    })
                    .collect()
            } else {
                direct
            },
        )?;
        (gate, track)
    };
    let track_args = TRACK_ARGUMENTS;
    for (what, target, forwarded) in [
        ("event gate", gate, GATE_ARGUMENTS),
        ("event tracker", track, track_args),
    ] {
        match arguments::forwards(image, target, forwarded) {
            Ok(()) | Err(Refusal::Fewer { .. }) => {}
            Err(refusal) => return Err(refusal.describe(&format!("notrack: {what}"))),
        }
    }
    Ok(([gate, track], inlined))
}

pub fn install(image: &Image) -> String {
    let ([gate, track], inlined) = match locate(image) {
        Ok(found) => found,
        Err(err) => return err,
    };
    GATE_INLINED.store(inlined, Ordering::Release);
    #[cfg(not(target_arch = "aarch64"))]
    let track_entry = track_detour as *const () as usize;
    #[cfg(target_arch = "aarch64")]
    let track_entry = eq_track_entry as *const () as usize;
    // SAFETY: both start functions with the ABIs above, and Phoenix has not started yet.
    match unsafe {
        Hook::install_all(&[
            (gate, gate_detour as *const () as usize, &GATE_TRAMP),
            (track, track_entry, &TRACK_TRAMP),
        ])
    } {
        Ok(()) => format!("notrack: event gate hooked at {gate:#x}, tracker at {track:#x}"),
        Err((_, err)) => format!("notrack: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn locates_the_event_gate() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let ([gate, track], _) = super::locate(&image).unwrap_or_else(|refusal| panic!("{variable}: {refusal}"));
            assert_ne!(gate, track, "{variable}");
            let mut pins = Pins::open(&image, "notrack");
            pins.address("gate", gate);
            pins.address("tracker", track);
        }
    }
}
