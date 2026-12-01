use iced_x86::{Code, Decoder, DecoderOptions};

use crate::plugins::{Dev, Plugin};
use crate::utils::image::Image;

pub static PLUGIN: Plugin = define_plugin! {
    name: "NoBuildExpiry",
    description: "Keep using this Discord build after it expires.",
    authors: &[Dev { name: "thororen", id: 848339671629299742 }],
    tags: &["Utility"],
    restart_needed: true,
    required: true,
};

#[cfg(windows)]
const EXPIRY: &[u8] = &[0x00, 0x08, 0x19, 0x48];
#[cfg(windows)]
const NAG: &[u8] = &[0x00, 0x84, 0x0C, 0x24];
#[cfg(windows)]
const NEVER: &[u8] = &[0x31, 0xC0, 0x89, 0x01, 0x48, 0x89, 0xC8, 0xC3];
#[cfg(windows)]
const WINDOW: usize = 0x800;
#[cfg(target_os = "linux")]
const EXPIRY: &[u8] = b"\x48\x05\x00\x08\x19\x48";
#[cfg(target_os = "linux")]
const NAG: &[u8] = b"\x48\x3d\x00\x84\x0c\x24";
#[cfg(target_os = "linux")]
const NEVER: &[u8] = b"\x31\xc0\x89\x07\x48\x89\xf8\xc3";
#[cfg(target_os = "linux")]
const WINDOW: usize = 0x120;

pub fn disable(image: &Image) -> String {
    let state = match locate(image, [EXPIRY, NAG, NEVER]) {
        Ok(state) => state,
        Err(error) => return error,
    };

    // SAFETY: the unique candidate is a function called next to the build_expiry.rs:161
    // function, and contains both expiry constants and its ABI's position-independent no-expiry tail.
    if unsafe { image.write(state, NEVER) } {
        format!("build expiry: disabled at {state:#x}")
    } else {
        format!("build expiry: could not patch {state:#x}")
    }
}

// The expiry state fn shares its callers with the build_expiry.rs:161 fn, on Linux through the GOT.
fn locate(image: &Image, needles: [&[u8]; 3]) -> Result<usize, String> {
    let refs: Vec<usize> = image
        .location(b"build_expiry.rs", 161, 49)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    let [lea] = refs.as_slice() else {
        return Err(format!("build expiry: anchor not unique ({} matches)", refs.len()));
    };
    let Some(sibling) = image.function_start(*lea) else {
        return Err(format!("build expiry: no function around {lea:#x}"));
    };
    let slots = image.pointer_refs(sibling);
    let mut callers = image.call_refs(sibling);
    if let Some(code) = image.code().filter(|_| !slots.is_empty()) {
        let bytes = code.read(code.base, code.size).unwrap_or_default();
        for at in memchr::memchr_iter(0xFF, &bytes[..bytes.len().saturating_sub(6)]) {
            let rel = i32::from_le_bytes([bytes[at + 2], bytes[at + 3], bytes[at + 4], bytes[at + 5]]) as usize;
            if bytes[at + 1] == 0x15 && slots.contains(&(code.base + at + 6).wrapping_add(rel)) {
                callers.push(code.base + at);
            }
        }
    }

    let mut targets = Vec::new();
    for caller in callers {
        let Some((start, end)) = image.function_bounds(caller) else {
            continue;
        };
        let Some(bytes) = image.read(start, end - start) else {
            continue;
        };
        for ins in Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE) {
            match ins.code() {
                Code::Call_rel32_64 => targets.push(ins.near_branch_target() as usize),
                Code::Call_rm64 if ins.is_ip_rel_memory_operand() => {
                    if let Some(slot) = image.read(ins.ip_rel_memory_address() as usize, 8) {
                        targets.push(usize::from_le_bytes(slot.try_into().unwrap()));
                    }
                }
                _ => {}
            }
        }
    }
    targets.sort_unstable();
    targets.dedup();
    // Leaf functions have no unwind entry, so their window stops at the next callee.
    let candidates: Vec<usize> = targets
        .iter()
        .enumerate()
        .filter(|&(i, &target)| {
            let next = targets.get(i + 1).copied().unwrap_or(usize::MAX);
            let end = image
                .function_bounds(target)
                .map_or(target.saturating_add(WINDOW).min(next), |(_, end)| end);
            needles.into_iter().all(|needle| image.contains_in(target, end, needle))
        })
        .map(|(_, &target)| target)
        .collect();

    let [state] = candidates.as_slice() else {
        return Err(format!(
            "build expiry: locator not unique ({} matches)",
            candidates.len()
        ));
    };

    Ok(*state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;

    #[test]
    fn locates_the_expiry_state() {
        let pe: [&[u8]; 3] = [
            b"\x00\x08\x19\x48",
            b"\x00\x84\x0c\x24",
            b"\x31\xc0\x89\x01\x48\x89\xc8\xc3",
        ];
        let elf: [&[u8]; 3] = [
            b"\x48\x05\x00\x08\x19\x48",
            b"\x48\x3d\x00\x84\x0c\x24",
            b"\x31\xc0\x89\x07\x48\x89\xf8\xc3",
        ];
        for (variable, needles, expected) in [
            ("EQUICORD_TEST_PE", pe, 0x7fe6560),
            ("EQUICORD_TEST_ELF", elf, 0x1924ad40),
        ] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            assert_eq!(
                locate(&image, needles).map(|at| at - image.base),
                Ok(expected),
                "{variable}"
            );
        }
    }
}
