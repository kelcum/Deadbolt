use std::ops::ControlFlow;

use crate::utils::flow::{self, Value};
use crate::utils::image::Image;
use crate::utils::ops::{Compared, Flags, Op, Operand};

// No file I/O, so it is safe to call from the entry point under the loader lock.
pub fn open(image: &Image) -> String {
    const GRANTED: &[u8] = &[0xB0, 0x01, 0xC3]; // mov al,1; ret
    const GRANTED_ARM64: &[u8] = &[0x20, 0x00, 0x80, 0x52, 0xC0, 0x03, 0x5F, 0xD6]; // mov w0,#1; ret

    let target = match evaluator(image) {
        Ok(target) => target,
        Err(error) => return error,
    };
    // SAFETY: target starts the function that evaluates the app access experiments, inside this image's code.
    if unsafe { image.write(target, if image.arm64 { GRANTED_ARM64 } else { GRANTED }) } {
        format!("app access: granted (evaluator at {target:#x})")
    } else {
        format!("app access: found evaluator at {target:#x} but could not patch it")
    }
}

fn evaluator(image: &Image) -> Result<usize, String> {
    let mut readers: Vec<usize> = image
        .find(b"-phoenix-app-access")
        .into_iter()
        .flat_map(|at| image.pointer_refs(at - "2026-12".len()))
        .flat_map(|name| [0, 8, 16, 24].map(|back| name - back))
        .flat_map(|experiment| image.lea_refs(experiment))
        .filter_map(|lea| image.function_bounds(lea).map(|(start, _)| start))
        .collect();
    readers.sort_unstable();
    readers.dedup();
    if readers.is_empty() {
        return Err("app access: no function reads the experiments".to_owned());
    }
    // Only the evaluator has a caller that checks its answer for 1.
    readers.retain(|&reader| {
        image.call_refs(reader).into_iter().any(|site| {
            image.function_bounds(site).is_some_and(|(start, end)| {
                let mut masked = None;
                flow::walk(image, start, end, |insn, state| {
                    let answer = |reg| state.value(reg) == Value::Returned(Some(reader));
                    match (insn.op, insn.flags) {
                        // arm64 compares a copy cut to its low byte.
                        (
                            Op::And {
                                dst, src, imm: 0xff, ..
                            },
                            _,
                        ) if answer(src) => masked = Some((dst, insn.next())),
                        (
                            _,
                            Flags::Compared(Compared {
                                lhs: Operand::Reg(reg),
                                rhs: Operand::Imm(1),
                                and: false,
                                ..
                            }),
                        ) if answer(reg) || masked == Some((reg, insn.at)) => return ControlFlow::Break(()),
                        _ => {}
                    }
                    ControlFlow::Continue(())
                })
                .is_some()
            })
        })
    });
    let [target] = readers.as_slice() else {
        return Err(format!("app access: evaluator not unique ({} matches)", readers.len()));
    };
    Ok(*target)
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn locates_the_app_access_evaluator() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let evaluator = super::evaluator(&image).unwrap_or_else(|refusal| panic!("{variable}: {refusal}"));
            Pins::open(&image, "app_access").address("evaluator", evaluator);
        }
    }
}
