use std::collections::BTreeSet;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};

use iced_x86::{Code, Register};

use super::locate::{functions_referencing, x86_code};
use crate::api::settings_model;
use crate::utils::arguments;
use crate::utils::flow::{self, Value};
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Op, Target};

const ENABLED: u64 = 1 << 40;
const FIELD: u64 = 255 * ENABLED;
const IS_ON: &[u8] = &[0x48, 0xc1, 0xea, 40, 0x84, 0xd2, 0x0f, 0x95, 0xc0, 0x20, 0xc8, 0xc3];
static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

fn locate(image: &Image) -> Option<(usize, [usize; 2])> {
    let readers: BTreeSet<_> = image
        .find(b"desktop.media_pip")
        .into_iter()
        .flat_map(|key| image.pointer_refs(key))
        .flat_map(|descriptor| image.lea_refs(descriptor))
        .filter_map(|site| image.function_start(site))
        .collect();
    let mut sites = [0; 2];
    let mut reader = None;
    for (idx, anchor) in [b"media-pip-capture".as_slice(), b"media-pip-toggle"]
        .into_iter()
        .enumerate()
    {
        let mut found = BTreeSet::new();
        for entry in functions_referencing(image, anchor) {
            for getter in image.callees(entry, Callees::DIRECT_AND_SLOT_CALLS) {
                let Some((start, end)) = image.function_bounds(getter) else {
                    continue;
                };
                if end - start > 256 {
                    continue;
                }
                for (site, target) in image.branches_of(start, Callees::DIRECT_AND_SLOT_CALLS) {
                    if !readers.contains(&target) {
                        continue;
                    }
                    let mut gate = None;
                    let mut forwarded = false;
                    let mut mask = false;
                    let mut bit = false;
                    let mut asked = false;
                    flow::walk::<()>(image, start, end, |insn, state| {
                        if let Op::Branch(skip) = insn.op
                            && insn.at < site
                            && skip > site
                            && let Some(test) = state.test(insn)
                            && let Value::Returned(Some(check)) = test.lhs
                            && test.rhs == Value::Constant(0)
                        {
                            gate = Some(check);
                        }
                        if insn.at == site {
                            forwarded = state.argument(0) == Value::Argument(0);
                        } else if insn.at > site {
                            asked |= matches!(insn.op, Op::Call(Target::Direct(check)) if image.read(check, IS_ON.len()) == Some(IS_ON))
                                && state.argument(0) == Value::Constant(1)
                                && state.argument(1) == Value::Returned(Some(target));
                            mask |= matches!(insn.op, Op::Immediate { value: FIELD, .. } | Op::And { imm: FIELD, .. });
                            bit |= state.test(insn).is_some_and(|test| {
                                test.and
                                    && test.lhs == Value::Returned(Some(target))
                                    && test.rhs == Value::Constant(ENABLED)
                            });
                        }
                        ControlFlow::Continue(())
                    });
                    if idx == 0 && !image.arm64 {
                        bit = x86_code(image, site, end).iter().any(|insn| {
                            insn.code() == Code::Bt_rm64_imm8
                                && insn.op0_register() == Register::RAX
                                && insn.immediate8() == ENABLED.trailing_zeros() as u8
                        });
                    }
                    if let Some(check) = gate
                        && forwarded
                        && (idx == 1 || mask && bit || asked)
                    {
                        found.insert((site, target, check));
                    }
                }
            }
        }
        let mut found = found.into_iter();
        let (site, target, check) = found.next()?;
        if found.next().is_some()
            || reader
                .replace((target, check))
                .is_some_and(|other| other != (target, check))
        {
            return None;
        }
        sites[idx] = site;
    }
    let (reader, _) = reader?;
    arguments::forwards(image, reader, 1).ok()?;
    (sites[0] != sites[1]).then_some((reader, sites))
}

fn playback(settings: u64, enabled: bool) -> u64 {
    if enabled && settings & FIELD == 0 {
        settings | ENABLED
    } else {
        settings
    }
}

extern "C-unwind" fn read_settings(app: usize) -> u64 {
    // SAFETY: both getters forward the app and read a packed word from the return register.
    let original: extern "C-unwind" fn(usize) -> u64 = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    playback(
        original(app),
        settings_model::get_or("plugins.PictureInPicture.enabled", false),
    )
}

pub fn install(image: &Image) -> String {
    let Some((reader, sites)) = locate(image) else {
        return "PictureInPicture: media settings reads unavailable".into();
    };
    ORIGINAL.store(reader, Ordering::Release);
    for site in sites {
        if let Err(error) = replace_direct_call(image, site, reader, read_settings as *const () as usize, || Ok(())) {
            return format!("PictureInPicture: {error}");
        }
    }
    "PictureInPicture: hooked sticky media playback".into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changes_disabled_playback() {
        let other = !FIELD;
        for state in 0..=255 {
            let settings = other | (state * ENABLED);
            assert_eq!(playback(settings, false), settings);
            assert_eq!(playback(settings, true), other | (state.max(1) * ENABLED));
        }
    }

    #[test]
    fn locates_the_player_and_toggle_reads() {
        for var in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(var) else {
                continue;
            };
            let (reader, [player, toggle]) = locate(&image).expect(var);
            let mut pins = crate::utils::pins::Pins::open(&image, "picture_in_picture");
            pins.address("reader", reader);
            pins.address("player", player);
            pins.address("toggle", toggle);
        }
    }
}
