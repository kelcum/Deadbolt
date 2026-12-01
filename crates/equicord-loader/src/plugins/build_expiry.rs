use iced_x86::{Code, Decoder, DecoderOptions, Instruction, Mnemonic, Register};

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

const EXPIRY: u64 = 0x4819_0800;
const NAG: u64 = 0x240C_8400;
#[cfg(windows)]
const ARG: Register = Register::RCX;
#[cfg(windows)]
const WINDOW: usize = 0x800;
#[cfg(target_os = "linux")]
const ARG: Register = Register::RDI;
#[cfg(target_os = "linux")]
const WINDOW: usize = 0x120;

pub fn disable(image: &Image) -> String {
    let (state, never) = match locate(image, ARG) {
        Ok(found) => found,
        Err(error) => return error,
    };
    let Some(never) = image.read(never.start, never.len()).map(<[u8]>::to_vec) else {
        return format!("build expiry: could not read {:#x}", never.start);
    };

    // SAFETY: the unique candidate is a function called next to the build_expiry.rs:161
    // function, and gets its own position-independent no-expiry tail as its entry.
    if unsafe { image.write(state, &never) } {
        format!("build expiry: disabled at {state:#x}")
    } else {
        format!("build expiry: could not patch {state:#x}")
    }
}

// The expiry state fn shares its callers with the build_expiry.rs:161 fn, on Linux through the GOT.
fn locate(image: &Image, arg: Register) -> Result<(usize, std::ops::Range<usize>), String> {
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
    let candidates: Vec<(usize, std::ops::Range<usize>)> = targets
        .iter()
        .enumerate()
        .filter_map(|(i, &target)| {
            let next = targets.get(i + 1).copied().unwrap_or(usize::MAX);
            let end = image
                .function_bounds(target)
                .map_or(target.saturating_add(WINDOW).min(next), |(_, end)| end);
            let code: Vec<Instruction> = Decoder::with_ip(
                64,
                image.read(target, end - target).unwrap_or_default(),
                target as u64,
                DecoderOptions::NONE,
            )
            .into_iter()
            .collect();
            let immediates: Vec<u64> = code
                .iter()
                .flat_map(|ins| (0..ins.op_count()).filter_map(move |op| ins.try_immediate(op).ok()))
                .collect();
            let never = code.windows(4).find_map(|tail| {
                let [xor, store, mov, ret] = tail else {
                    return None;
                };
                (xor.mnemonic() == Mnemonic::Xor
                    && (xor.op0_register(), xor.op1_register()) == (Register::EAX, Register::EAX)
                    && store.code() == Code::Mov_rm32_r32
                    && (store.memory_base(), store.memory_index(), store.memory_displacement64())
                        == (arg, Register::None, 0)
                    && store.op1_register() == Register::EAX
                    && mov.mnemonic() == Mnemonic::Mov
                    && (mov.op0_register(), mov.op1_register()) == (Register::RAX, arg)
                    && ret.code() == Code::Retnq)
                    .then(|| xor.ip() as usize..ret.next_ip() as usize)
            })?;
            (immediates.contains(&EXPIRY) && immediates.contains(&NAG)).then_some((target, never))
        })
        .collect();

    let [state] = candidates.as_slice() else {
        return Err(format!(
            "build expiry: locator not unique ({} matches)",
            candidates.len()
        ));
    };

    Ok(state.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;

    #[test]
    fn locates_the_expiry_state() {
        for (variable, arg, expected) in [
            ("EQUICORD_TEST_PE", Register::RCX, 0x7fe6560),
            ("EQUICORD_TEST_ELF", Register::RDI, 0x1924ad40),
        ] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            assert_eq!(
                locate(&image, arg).map(|(at, never)| (at - image.base, never.len())),
                Ok((expected, 8)),
                "{variable}"
            );
        }
    }
}
