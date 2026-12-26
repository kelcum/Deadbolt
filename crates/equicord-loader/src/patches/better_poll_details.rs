use std::mem::{MaybeUninit, transmute};
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::api::settings_model;
use crate::plugins::natives;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Root, Value};
use crate::utils::hook::Hook;
use crate::utils::image::Image;
use crate::utils::ops::{Cond, Op};

static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static WORDS: AtomicUsize = AtomicUsize::new(0);

#[repr(C)]
#[derive(Clone, Copy)]
struct Captures {
    visible: *const u8,
    rest: [MaybeUninit<usize>; 8],
}

fn locate(image: &Image) -> Result<(usize, usize), String> {
    let refs: Vec<_> = image
        .find(b"poll-vote-count")
        .into_iter()
        .flat_map(|addr| image.lea_refs(addr))
        .collect();
    let &[label] = refs.as_slice() else {
        return Err(format!("expected one vote count label, found {}", refs.len()));
    };
    let (count, end) = image.function_bounds(label).ok_or("vote count renderer missing")?;
    let card = image
        .only_caller(count)
        .and_then(|site| image.function_start(site))
        .ok_or("poll card call not unique")?;
    if !super::locate::functions_referencing(image, b"POLL_OPTIONS_ARIA").contains(&card) {
        return Err("vote count outside poll options".into());
    }
    arguments::forwards(image, count, 2).map_err(|err| err.describe("poll vote count"))?;
    let flag = Value::Loaded {
        from: Holder::Loaded {
            from: Root::Argument(1),
            offset: 0,
        },
        offset: 0,
        size: 1,
    };
    let mut fields = [false; size_of::<Captures>() / 8];
    let mut guard = false;
    let valid = flow::walk(image, count, end, |ins, state| {
        match ins.op {
            Op::Load { mem, size: 8, pair, .. } => {
                for extra in [0, 8].into_iter().take(1 + usize::from(pair.is_some())) {
                    if let Value::Loaded {
                        from: Holder::Argument(1),
                        offset,
                        ..
                    } = state.load(mem, extra, 8)
                    {
                        let Some(field) = fields.get_mut(offset as usize / 8) else {
                            return ControlFlow::Break(false);
                        };
                        *field = offset % 8 == 0;
                    }
                }
            }
            Op::Branch(skip) => {
                if guard {
                    return ControlFlow::Break(false);
                }
                guard = skip > label
                    && skip < end
                    && state.test(ins).is_some_and(|test| {
                        !test.and
                            && test.lhs == flag
                            && matches!(
                                (test.cond, test.rhs),
                                (Cond::NotEqual, Value::Constant(1)) | (Cond::Equal, Value::Constant(0))
                            )
                    });
            }
            Op::Call(_) => return ControlFlow::Break(guard && !fields[..8].contains(&false)),
            _ => {}
        }
        ControlFlow::Continue(())
    });
    if valid != Some(true) {
        return Err("unrecognized vote count visibility guard or captures".into());
    }
    Ok((count, 8 + usize::from(fields[8])))
}

extern "C-unwind" fn render(parent: usize, captures: *const Captures) -> usize {
    // SAFETY: install verifies the renderer takes a parent and a borrowed capture block.
    let original: extern "C-unwind" fn(usize, *const Captures) -> usize =
        unsafe { transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    if captures.is_null() || !settings_model::get_or("plugins.BetterPollDetails.enabled", false) {
        return original(parent, captures);
    }
    let mut local = Captures {
        visible: &1,
        rest: [MaybeUninit::uninit(); 8],
    };
    // SAFETY: locate counts the words the renderer reads before its first call.
    unsafe {
        captures
            .cast::<MaybeUninit<usize>>()
            .copy_to_nonoverlapping((&raw mut local).cast(), WORDS.load(Ordering::Relaxed));
    }
    local.visible = &1;
    original(parent, &local)
}

pub fn install(image: &Image) -> String {
    let (target, words) = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("BetterPollDetails: {err}"),
    };
    WORDS.store(words, Ordering::Relaxed);
    // SAFETY: locate checks the entry, arguments and visibility guard before installing.
    if let Err(err) = unsafe { Hook::install(target, render as *const () as usize, &TRAMPOLINE) } {
        return format!("BetterPollDetails: {err}");
    }
    natives::register("nativePollCounts", |_| Ok(serde_json::Value::Bool(true)));
    format!("BetterPollDetails: vote count at {:#x}", target - image.base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn locates_vote_count_renderer() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let (count, _) = locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "better_poll_details");
            pins.address("render", count);
        }
    }
}
