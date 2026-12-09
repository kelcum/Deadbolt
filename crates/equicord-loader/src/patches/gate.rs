use iced_x86::{Mnemonic, OpKind, Register};

use crate::utils::arm64::{self, Ins};
use crate::utils::image::{unique, Arch, Image};

// No file I/O, so it is safe to call from the entry point under the loader lock.
pub fn open(image: &Image) -> String {
    access_gate(image)
}

fn access_gate(image: &Image) -> String {
    const ALLOWED: &[u8] = &[0xB0, 0x02, 0xC3]; // mov al,2; ret
    const ALLOWED_ARM64: &[u8] = &[0x40, 0x00, 0x80, 0x52, 0xC0, 0x03, 0x5F, 0xD6]; // mov w0,#2; ret

    let target = match access(image) {
        Ok(target) => target,
        Err(error) => return error,
    };
    let allowed = match image.arch {
        Arch::Arm64 => ALLOWED_ARM64,
        Arch::X64 => ALLOWED,
    };
    // SAFETY: target starts the access function, inside this image's code.
    if unsafe { image.write(target, allowed) } {
        format!("access gate: opened (access fn at {target:#x})")
    } else {
        format!("access gate: found fn at {target:#x} but could not patch it")
    }
}

fn access(image: &Image) -> Result<usize, String> {
    let refs: Vec<usize> = image.string_refs(b"desktop_access_gate_blocked");
    let [lea] = refs.as_slice() else {
        return Err(format!("access gate: blocked string not unique ({} refs)", refs.len()));
    };
    let Some((start, end)) = image.function_bounds(*lea) else {
        return Err(format!("access gate: no function around {lea:#x}"));
    };
    let calls = image.calls_in(start, end);
    let mut found = Vec::new();
    for &(_, wrapper) in &calls {
        let Some((from, to)) = image.function_at(wrapper) else {
            continue;
        };
        for (site, target) in image.calls_in(from, to) {
            if !calls.iter().any(|&(_, called)| called == target) {
                continue;
            }
            let compares = match image.arch {
                Arch::Arm64 => {
                    let word = |at: usize| {
                        image.read(at, 4).map_or(Ins::Other, |word| {
                            arm64::decode(u32::from_le_bytes(word.try_into().unwrap()), at)
                        })
                    };
                    // The outliner can move `and w8, w0, #0xff; cmp w8, #2` into a shared helper.
                    let mut at = match word(site + 4) {
                        Ins::Bl(helper) => helper,
                        _ => site + 4,
                    };
                    let mut register = 0;
                    loop {
                        match word(at) {
                            Ins::And { rd, rn, imm: 0xff } if rn == register => register = rd,
                            Ins::Add {
                                rd: 31,
                                rn,
                                imm: -2,
                                flags: true,
                            } if rn == register => break true,
                            _ => break false,
                        }
                        at += 4;
                    }
                }
                Arch::X64 => image
                    .decoder(site, 20)
                    .and_then(|code| code.into_iter().nth(1))
                    .is_some_and(|ins| {
                        ins.mnemonic() == Mnemonic::Cmp
                            && ins.op0_register() == Register::AL
                            && ins.op1_kind() == OpKind::Immediate8
                            && ins.immediate8() == 2
                    }),
            };
            if compares {
                found.push(target);
            }
        }
    }
    unique(found, "access gate: access fn")
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn locates_the_access_fn() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let access = super::access(&image).unwrap_or_else(|refusal| panic!("{variable}: {refusal}"));
            Pins::open(&image, "gate").address("access", access);
        }
    }
}
