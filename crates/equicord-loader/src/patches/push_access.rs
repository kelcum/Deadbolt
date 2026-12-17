use std::ops::ControlFlow;

use crate::utils::flow::{self, Value};
use crate::utils::image::Image;

// No file I/O, so it is safe to call from the entry point under the loader lock.
pub fn open(image: &Image) -> String {
    const GRANTED: &[u8] = &[0xB0, 0x02, 0xC3]; // mov al,2; ret
    const GRANTED_ARM64: &[u8] = &[0x40, 0x00, 0x80, 0x52, 0xC0, 0x03, 0x5F, 0xD6]; // mov w0,#2; ret

    let target = match verdict(image) {
        Ok(target) => target,
        Err(error) => return error,
    };
    // SAFETY: target starts the app-access verdict function, inside this image's code.
    if unsafe { image.write(target, if image.arm64 { GRANTED_ARM64 } else { GRANTED }) } {
        format!("push access: granted (verdict fn at {target:#x})")
    } else {
        format!("push access: found fn at {target:#x} but could not patch it")
    }
}

fn verdict(image: &Image) -> Result<usize, String> {
    let Some(&text) = image
        .find(b"declarative notification settings save failed no open network capture session")
        .first()
    else {
        return Err("push access: notif string not found".to_owned());
    };
    // The evaluator loads the text through a header in front of it.
    let mut evals: Vec<usize> = [0, 8, 16, 24]
        .into_iter()
        .flat_map(|back| image.lea_refs(text - back))
        .filter_map(|lea| image.function_bounds(lea).map(|(start, _)| start))
        .collect();
    evals.sort_unstable();
    evals.dedup();
    // The gate's wrapper returns whether the evaluator's verdict is 1; the sibling returns it unchanged.
    let mut found: Vec<usize> = evals
        .into_iter()
        .flat_map(|eval| {
            image.call_refs(eval).into_iter().filter_map(move |site| {
                let (start, end) = image.function_bounds(site)?;
                flow::walk(image, start, end, |insn, state| match state.test(insn) {
                    Some(test) if test.lhs == Value::Returned(Some(eval)) && test.rhs == Value::Constant(1) => {
                        ControlFlow::Break(start)
                    }
                    _ => ControlFlow::Continue(()),
                })
            })
        })
        .collect();
    found.sort_unstable();
    found.dedup();
    let [target] = found.as_slice() else {
        return Err(format!("push access: verdict fn not unique ({} matches)", found.len()));
    };
    Ok(*target)
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn locates_the_verdict_fn() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let verdict = super::verdict(&image).unwrap_or_else(|refusal| panic!("{variable}: {refusal}"));
            Pins::open(&image, "push_access").address("verdict", verdict);
        }
    }
}
