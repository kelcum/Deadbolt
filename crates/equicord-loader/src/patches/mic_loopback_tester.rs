use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};

use iced_x86::Code;
use serde_json::Value;

use super::locate::{address_loads, functions_referencing, last_external_b, lea_sites_in, x86_code};
use crate::plugin_api::notifications;
use crate::plugins::natives;
use crate::utils::image::{Callees, Image, Slots};

static SET_MIC_TEST_FN: AtomicUsize = AtomicUsize::new(0);

#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
fn entry(image: &Image) -> Result<usize, String> {
    let target = locate_mic_loopback_tester(image)?;
    if !image.arm64 {
        crate::utils::arguments::forwards(image, target, 2).map_err(|refusal| refusal.describe("set_mic_test"))?;
    }
    Ok(target)
}

pub fn locate_mic_loopback_tester(image: &Image) -> Result<usize, String> {
    let render_fns = functions_referencing(image, b"noise-popout-mic-test");
    if render_fns.len() != 1 {
        return Err(format!(
            "noise_popout::render not unique ({} matches)",
            render_fns.len()
        ));
    }
    let render_fn = *render_fns.iter().next().unwrap();
    let Some((rs, re)) = image.function_bounds(render_fn) else {
        return Err("noise_popout::render missing bounds".to_owned());
    };
    let start_pc = *lea_sites_in(image, b"noise-popout-mic-test", rs, re)
        .last()
        .ok_or_else(|| "noise-popout-mic-test ref missing".to_owned())?;
    let end_pc = lea_sites_in(image, b"NOISE_CANCELLATION_POPOUT_MIC_TEST_TITLE", rs, re)
        .first()
        .copied()
        .unwrap_or(re);
    if start_pc >= end_pc {
        return Err("noise-popout-mic-test range inverted".to_owned());
    }
    let mut hits = Vec::new();
    for (_, callee) in image.branches(start_pc, end_pc, Callees::CALLS) {
        if callee >= rs && callee < re {
            continue;
        }
        let Some((cs, ce)) = image.function_bounds(callee) else {
            continue;
        };
        for (_, vt) in address_loads(image, cs, ce) {
            if let Some(call_mut) = image.slot(vt + 32, Slots::InImage) {
                let tail = if image.arm64 {
                    last_external_b(image, call_mut)
                } else {
                    image.function_bounds(call_mut).and_then(|(s, e)| {
                        x86_code(image, s, e)
                            .iter()
                            .filter(|ins| ins.code() == Code::Jmp_rel32_64)
                            .map(|ins| ins.near_branch_target() as usize)
                            .rfind(|&t| t < s || t >= e)
                    })
                };
                if let Some(target) = tail
                    && image.function_bounds(target).is_some_and(|(ts, te)| te - ts >= 0x100)
                {
                    hits.push(target);
                }
            }
        }
    }
    hits.sort_unstable();
    hits.dedup();
    match hits[..] {
        [target] => Ok(target),
        _ => Err(format!(
            "noise_popout::set_mic_test not unique ({} matches)",
            hits.len()
        )),
    }
}

fn set_mic_loopback(app: *mut c_void, enabled: bool) {
    if app.is_null() {
        return;
    }
    let f_addr = SET_MIC_TEST_FN.load(Ordering::Acquire);
    if f_addr == 0 {
        return;
    }
    // SAFETY: `f_addr` is noise_popout::set_mic_test, which takes the new state and the app it runs on.
    let f: extern "C" fn(u8, *mut c_void) = unsafe { std::mem::transmute(f_addr) };
    f(u8::from(enabled), app);
}

fn register_native() {
    natives::register("setMicLoopback", |args| {
        let enabled = args[0].as_bool().ok_or("setMicLoopback expects a boolean")?;
        Ok(Value::Bool(notifications::run_on_app(move |app| {
            set_mic_loopback(app, enabled)
        })))
    });
}

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    match locate_mic_loopback_tester(image) {
        Ok(target) => {
            SET_MIC_TEST_FN.store(target, Ordering::Release);
            register_native();
            format!(
                "MicLoopbackTester: bound noise_popout::set_mic_test at {:#x}",
                target - image.base
            )
        }
        Err(e) => format!("MicLoopbackTester: {e}"),
    }
}

#[cfg(target_arch = "x86_64")]
pub fn install(image: &Image) -> String {
    match entry(image) {
        Ok(target) => {
            SET_MIC_TEST_FN.store(target, Ordering::Release);
            register_native();
            format!(
                "MicLoopbackTester: bound noise_popout::set_mic_test at {:#x}",
                target - image.base
            )
        }
        Err(e) => format!("MicLoopbackTester: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_the_x86_sites() {
        use crate::utils::pins::{Address, Pins};
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            if image.arm64 {
                continue;
            }
            let at = |address: usize| Address(address - image.base);
            let mut pins = Pins::open(&image, "mic_loopback_tester");
            let found = locate_mic_loopback_tester(&image)
                .and_then(|target| super::super::locate::x86_entry(&image, target, 2));
            pins.pin("set_mic_test", found.ok().map(at));
        }
    }

    #[test]
    fn locates_the_arm64_hooks() {
        let Some((_mem, image)) = crate::utils::image::testing::load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let mic_test = locate_mic_loopback_tester(&image).expect("MicLoopbackTester");
        assert!(mic_test > image.base);
        crate::utils::pins::Pins::open(&image, "mic_loopback_tester").address("set_mic_test", mic_test);
    }
}
