#[cfg(target_arch = "aarch64")]
use std::ffi::c_void;
#[cfg(target_arch = "aarch64")]
use std::sync::atomic::{AtomicUsize, Ordering};

use super::locate::{decode_movz_w, functions_referencing, read_u32};
#[cfg(target_arch = "aarch64")]
use crate::api::settings_model;
use crate::utils::arm64::{self, Ins};
#[cfg(target_arch = "aarch64")]
use crate::utils::hook::Hook;
use crate::utils::image::Image;

#[cfg(target_arch = "aarch64")]
static BLUR_NSFW_TRAMP: AtomicUsize = AtomicUsize::new(0);

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn locate_blur_nsfw(image: &Image) -> Result<usize, String> {
    let spoiler_fns = functions_referencing(image, b"SPOILER_");
    let mut to_obscure_inputs = Vec::new();
    for f in spoiler_fns {
        let Some((s, e)) = image.function_bounds(f) else {
            continue;
        };
        if e - s > 0x80 {
            continue;
        }
        let mut callers: Vec<usize> = image
            .call_refs(f)
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .collect();
        callers.sort_unstable();
        callers.dedup();
        for c in callers {
            let mut cc: Vec<usize> = image
                .call_refs(c)
                .into_iter()
                .filter_map(|site| image.function_start(site))
                .collect();
            cc.sort_unstable();
            cc.dedup();
            if cc.len() >= 8 {
                to_obscure_inputs.push(c);
            }
        }
    }
    to_obscure_inputs.sort_unstable();
    to_obscure_inputs.dedup();
    let [to_obscure] = to_obscure_inputs[..] else {
        return Err(format!(
            "Attachment::to_obscure_input not unique ({} matches)",
            to_obscure_inputs.len()
        ));
    };

    let mut hits = Vec::new();
    for site in image.call_refs(to_obscure) {
        let Some((fs, fe)) = image.function_bounds(site) else {
            continue;
        };
        let calls = image.calls_in(fs, fe);
        for pair in calls.windows(2) {
            if pair[0].1 != to_obscure {
                continue;
            }
            let cand = pair[1].1;
            let Some((cs, ce)) = image.function_bounds(cand) else {
                continue;
            };
            if ce - cs > 0x48 {
                continue;
            }
            // `classify_obscure_reason` ends in a tail-branch `B leaf` where `leaf`
            // selects `ObscureReason::Spoiler` (`mov w?, #4`).
            let mut pc = cs;
            while pc + 4 <= ce {
                if let Some(w) = read_u32(image, pc) {
                    if let Ins::B(leaf) = arm64::decode(w, pc) {
                        if (leaf < cs || leaf >= ce) && image.function_bounds(leaf).is_some_and(|(ls, le)| {
                            le - ls <= 0x80
                                && (ls..le).step_by(4).any(|p| {
                                    read_u32(image, p).is_some_and(|lw| decode_movz_w(lw).is_some_and(|(_, imm, hw)| imm == 4 && hw == 0))
                                })
                        }) {
                            hits.push(cand);
                        }
                    }
                }
                pc += 4;
            }
        }
    }
    hits.sort_unstable();
    hits.dedup();
    match hits[..] {
        [target] => Ok(target),
        _ => Err(format!("classify_obscure_reason not unique ({} matches)", hits.len())),
    }
}

#[cfg(target_arch = "aarch64")]
fn should_blur_active_nsfw_channel() -> bool {
    if !settings_model::get_or("plugins.BlurNSFW.enabled", false) {
        return false;
    }
    let blur_amount = settings_model::value("plugins.BlurNSFW.blurAmount")
        .and_then(|v| v.as_f64())
        .unwrap_or(10.0);
    if blur_amount <= 0.0 {
        return false;
    }
    let ctx = crate::api::extensions::live_context();
    let ch_id = if ctx.channel_id != 0 {
        ctx.channel_id.to_string()
    } else {
        String::new()
    };
    let ch = if !ch_id.is_empty() {
        crate::api::state::query("channel", &ch_id, "")
    } else {
        serde_json::Value::Null
    };
    let parent_id = ch["parent_id"].as_str().unwrap_or("");

    let ignored = settings_model::value("plugins.BlurNSFW.ignoredChannels")
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default();
    if !ignored.is_empty() && !ch_id.is_empty() {
        for tok in ignored.split(|c: char| c.is_ascii_whitespace() || c == ',') {
            let t = tok.trim();
            if !t.is_empty() && (t == ch_id || (!parent_id.is_empty() && t == parent_id)) {
                return false;
            }
        }
    }
    if settings_model::get_or("plugins.BlurNSFW.blurAllChannels", false) {
        return true;
    }
    if ch_id.is_empty() {
        return false;
    }
    if ch["nsfw"].as_bool() == Some(true) {
        return true;
    }
    if !parent_id.is_empty() {
        let parent = crate::api::state::query("channel", parent_id, "");
        if parent["nsfw"].as_bool() == Some(true) {
            return true;
        }
    }
    false
}

#[cfg(target_arch = "aarch64")]
extern "C" fn blur_nsfw_detour(policy: *const c_void, channel_ctx: u8, media_input: *const c_void) -> u8 {
    let orig = BLUR_NSFW_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(*const c_void, u8, *const c_void) -> u8 = unsafe { std::mem::transmute(orig) };
    let res = f(policy, channel_ctx, media_input);
    if res == 0xff && should_blur_active_nsfw_channel() {
        return 4; // ObscureReason::Spoiler
    }
    res
}

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    match locate_blur_nsfw(image) {
        Ok(target) => match unsafe { Hook::install(target, blur_nsfw_detour as *const () as usize, &BLUR_NSFW_TRAMP) } {
            Ok(h) => {
                std::mem::forget(h);
                format!(
                    "BlurNSFW: hooked classify_obscure_reason at {:#x}",
                    target - image.base
                )
            }
            Err(e) => format!("BlurNSFW: hook failed: {e}"),
        },
        Err(e) => format!("BlurNSFW: {e}"),
    }
}

#[cfg(target_arch = "x86_64")]
pub fn install(_image: &Image) -> String {
    "BlurNSFW: arm64 only, x86 builds inline the SPOILER_ check it is found by".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_the_arm64_hooks() {
        let Some((_mem, image)) = crate::utils::image::testing::load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let blur_nsfw = locate_blur_nsfw(&image).expect("BlurNSFW");
        assert!(blur_nsfw > image.base);
    }
}
