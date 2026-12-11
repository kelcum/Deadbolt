use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

use iced_x86::{Code, Decoder, DecoderOptions};

use super::BADGES;
use crate::api::settings_model::{self, ANALYTICS};
use crate::utils::arguments;
use crate::utils::hook::Hook;
use crate::utils::image::Image;

static GATE_TRAMP: AtomicUsize = AtomicUsize::new(0);
static TRACK_TRAMP: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static SKIP_NEXT: Cell<bool> = const { Cell::new(false) };
}

type Gate = extern "C-unwind" fn(usize, *const u8, usize) -> bool;
#[cfg(not(target_arch = "aarch64"))]
type Track = extern "C-unwind" fn(usize, usize, usize, *const u8, usize, *const u64, usize, usize, usize) -> usize;
const GATE_ARGUMENTS: usize = 3;
const TRACK_ARGUMENTS: usize = 9;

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
) -> usize {
    // The tracker asks the gate before anything else, so it reads this skip.
    // SAFETY: the event name is a &str.
    SKIP_NEXT.set(blocked(
        unsafe { std::slice::from_raw_parts(name, len) },
        Some(properties),
    ));
    // SAFETY: set before the entry is patched.
    let original: Track = unsafe { std::mem::transmute(TRACK_TRAMP.load(Ordering::Acquire)) };
    original(out, analytics, flag, name, len, properties, a, b, c)
}

// On AArch64, the 8 non-sret arguments arrive in x0..x7 and indirect return `out` arrives in x8.
#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_track_entry",
    "_eq_track_entry:",
    "stp x29, x30, [sp, #-80]!",
    "mov x29, sp",
    "stp x0, x1, [sp, #16]",
    "stp x2, x3, [sp, #32]",
    "stp x4, x5, [sp, #48]",
    "stp x6, x7, [sp, #64]",
    "mov x0, x8",
    "add x1, sp, #16",
    "bl _eq_track_detour",
    "ldp x29, x30, [sp], #80",
    "ret",
);

#[cfg(target_arch = "aarch64")]
extern "C-unwind" {
    fn eq_track_entry();
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C-unwind" fn eq_track_detour(out: *mut u8, args: *const [usize; 8]) -> crate::utils::arm64::Pair {
    // SAFETY: `eq_track_entry` spilled x0..x7 into `args`.
    let args = unsafe { *args };
    let name = args[2] as *const u8;
    let len = args[3];
    let properties = args[4] as *const u64;
    // SAFETY: the event name is a &str and properties is a live serde_json Value.
    SKIP_NEXT.set(blocked(
        unsafe { std::slice::from_raw_parts(name, len) },
        Some(properties),
    ));
    let tramp = TRACK_TRAMP.load(Ordering::Acquire);
    // SAFETY: set before the entry is patched, preserving x8 (`out`) and x0..x7.
    unsafe { crate::utils::arm64::call_sret(tramp, out, args) }
}

fn locate(image: &Image) -> Result<[usize; 2], String> {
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
    let gate = unique(
        "event gate",
        lists
            .flat_map(|list| image.lea_refs(list))
            .filter_map(|site| image.function_start(site))
            .collect(),
    )?;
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
    // On AArch64, `out` is in x8 rather than counted among the 8 GP arg registers x0..x7.
    let track_args = if image.arm64 {
        TRACK_ARGUMENTS - 1
    } else {
        TRACK_ARGUMENTS
    };
    for (what, target, forwarded) in [
        ("event gate", gate, GATE_ARGUMENTS),
        ("event tracker", track, track_args),
    ] {
        arguments::forwards(image, target, forwarded)
            .map_err(|refusal| refusal.describe(&format!("notrack: {what}")))?;
    }
    Ok([gate, track])
}

pub fn install(image: &Image) -> String {
    let [gate, track] = match locate(image) {
        Ok(found) => found,
        Err(err) => return err,
    };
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
            let [gate, track] = super::locate(&image).unwrap_or_else(|refusal| panic!("{variable}: {refusal}"));
            assert_ne!(gate, track, "{variable}");
            let mut pins = Pins::open(&image, "notrack");
            pins.address("gate", gate);
            pins.address("tracker", track);
        }
    }
}
