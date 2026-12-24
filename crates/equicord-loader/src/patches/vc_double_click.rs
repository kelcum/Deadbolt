use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::api::gateway::{self, Verdict};
use crate::utils::flow::{self, Value};
use crate::utils::hook::Hook;
use crate::utils::image::Image;
use crate::utils::ops::{Cond, Op};

static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);

fn locate(image: &Image) -> Result<usize, String> {
    let mut checks = Vec::new();
    for (start, end) in image.functions_at_column(b"discord-desktop-voice/src/voice/joins.rs", 10) {
        let mut called = false;
        let check = flow::walk(image, start, end, |insn, state| {
            if matches!(insn.op, Op::Call(_)) {
                if called
                    || state.argument(0) != Value::Argument(0)
                    || state.argument(1) != Value::Argument(1)
                    || state.argument(2) != Value::Constant(0)
                    || state.argument(3) != Value::Argument(4)
                {
                    return ControlFlow::Break(None);
                }
                called = true;
            }
            if let Some(test) = state.test(insn)
                && let Value::Returned(Some(target)) = test.lhs
                && matches!(test.cond, Cond::NotEqual | Cond::Equal)
                && matches!(
                    (test.rhs, test.and),
                    (Value::Constant(0), false) | (Value::Constant(1), true)
                )
            {
                return ControlFlow::Break(Some(target));
            }
            ControlFlow::Continue(())
        });
        if let Some(Some(target)) = check {
            checks.push(target);
        }
    }
    let [target, rest @ ..] = checks.as_slice() else {
        return Err("voice join check not found".into());
    };
    if rest.is_empty() || rest.iter().any(|other| other != target) {
        return Err("voice joins have no unique shared check".into());
    }
    super::locate::x86_entry(image, *target, 4)
}

type Check = extern "C-unwind" fn(usize, u64, u8, usize) -> bool;

extern "C-unwind" fn check(voice: usize, channel: u64, flag: u8, cx: usize) -> bool {
    let original: Check = unsafe { std::mem::transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    original(voice, channel, flag, cx)
        || std::panic::catch_unwind(|| {
            gateway::has_before("equicord:voice-join")
                && matches!(
                    gateway::local("equicord:voice-join", format!(r#"{{"channel_id":"{channel}"}}"#)),
                    Some(Verdict::Drop)
                )
        })
        .unwrap_or(false)
}

pub fn install(image: &Image) -> String {
    let target = match locate(image) {
        Ok(target) => target,
        Err(error) => return format!("VoiceChatDoubleClick: {error}"),
    };
    match unsafe { Hook::install(target, check as *const () as usize, &TRAMPOLINE) } {
        Ok(hook) => {
            std::mem::forget(hook);
            format!(
                "VoiceChatDoubleClick: hooked voice join check at {:#x}",
                target - image.base
            )
        }
        Err(error) => format!("VoiceChatDoubleClick: hook failed: {error}"),
    }
}

#[test]
fn locates_the_shared_voice_join_check() {
    use crate::utils::pins::{Address, Pins};

    for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
        let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
            continue;
        };
        let mut pins = Pins::open(&image, "vc_double_click");
        let target = locate(&image).unwrap_or_else(|error| panic!("{variable}: {error}"));
        pins.pin("check", Some(Address(target - image.base)));
    }
}
