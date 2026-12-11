use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use iced_x86::{MemorySize, Mnemonic, OpKind, Register};

use super::locate::{
    address_loads, external_callees_of, functions_referencing, last_external_b, lea_sites_in, read_u32, read_vtable_fn,
    x86_body, x86_calls, x86_code, x86_entry,
};
use crate::api::settings_model;
use crate::utils::arm64::{self, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::Image;

static ALT_KRISP_TRAMP: AtomicUsize = AtomicUsize::new(0);
static VOICE_PROC_PATCH_FN: AtomicUsize = AtomicUsize::new(0);
static ALT_KRISP_ACTIVE: AtomicBool = AtomicBool::new(true);

#[derive(Debug, Clone, Copy)]
pub struct AltKrispSwitchTargets {
    pub popout_switch_on_change: usize,
    pub set_voice_processing_patch: usize,
    pub on_change_is_call_mut: bool,
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn external_bl_targets(image: &Image, func: usize) -> Vec<usize> {
    let Some((s, e)) = image.function_bounds(func) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut pc = s;
    while pc + 4 <= e {
        if let Some(w) = read_u32(image, pc) {
            if let Ins::Bl(target) = arm64::decode(w, pc) {
                out.push(target);
            }
        }
        pc += 4;
    }
    out
}

/// Follow up to 3 closure-vtable tail-branch wrappers (stopping once a function
/// makes `BL` calls or has no external tail `B`).
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn follow_wrapper_tail_b(image: &Image, mut func: usize) -> usize {
    for _ in 0..4 {
        if !external_bl_targets(image, func).is_empty() {
            break;
        }
        if let Some(next) = last_external_b(image, func) {
            func = next;
        } else {
            break;
        }
    }
    func
}

pub fn locate_alt_krisp_switch(image: &Image) -> Result<AltKrispSwitchTargets, String> {
    let render_fns = functions_referencing(image, b"noise-cancellation-popout-switch-wrap");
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
    let start_sites = lea_sites_in(image, b"noise-cancellation-popout-switch", rs, re);
    let end_sites = lea_sites_in(image, b"noise-cancellation-popout-switch-wrap", rs, re);
    // Filter out sites that actually belong to the longer `-wrap` string when finding start.
    let end_pc = *end_sites
        .first()
        .ok_or_else(|| "noise-cancellation-popout-switch-wrap ref missing".to_owned())?;
    let start_pc = start_sites
        .into_iter()
        .find(|&p| p < end_pc)
        .ok_or_else(|| "noise-cancellation-popout-switch ref before wrap missing".to_owned())?;

    let voice_fns = functions_referencing(image, b"voice processing");
    if !image.arm64 {
        let mut handlers = Vec::new();
        for (cs, ce) in x86_calls(image, start_pc, end_pc)
            .into_iter()
            .filter(|callee| !(rs..re).contains(callee))
            .filter_map(|callee| image.function_bounds(callee))
        {
            for (_, vt) in address_loads(image, cs, ce) {
                let Some(call_mut) = read_vtable_fn(image, vt + 32) else {
                    continue;
                };
                let jump = x86_code(image, call_mut, call_mut + 0x20)
                    .into_iter()
                    .take_while(|ins| !matches!(ins.mnemonic(), Mnemonic::Call | Mnemonic::Ret))
                    .find(|ins| ins.mnemonic() == Mnemonic::Jmp);
                let target = jump.and_then(|ins| match ins.op0_kind() {
                    OpKind::NearBranch64 => Some(ins.near_branch_target() as usize),
                    OpKind::Memory if ins.is_ip_rel_memory_operand() => {
                        read_vtable_fn(image, ins.ip_rel_memory_address() as usize)
                    }
                    _ => None,
                });
                if let Some(target) = target.filter(|&t| t >= call_mut + 0x20 || t < call_mut) {
                    handlers.push((target, false));
                } else if image
                    .function_bounds(call_mut)
                    .is_some_and(|(s, e)| x86_calls(image, s, e).iter().any(|f| voice_fns.contains(f)))
                {
                    handlers.push((call_mut, true));
                }
            }
        }
        handlers.sort_unstable();
        handlers.dedup();
        let [(popout_switch_on_change, on_change_is_call_mut)] = handlers[..] else {
            return Err(format!(
                "noise popout switch on_change not unique ({} matches)",
                handlers.len()
            ));
        };
        let set_nc = image
            .function_bounds(popout_switch_on_change)
            .and_then(|(s, e)| x86_calls(image, s, e).last().copied())
            .ok_or("popout switch on_change makes no call")?;
        let nc_callees: HashSet<usize> = image
            .function_bounds(set_nc)
            .map(|(s, e)| x86_calls(image, s, e).into_iter().collect())
            .unwrap_or_default();
        // The patch setter is the `voice processing` sibling whose closure reads the 4-byte patch by value.
        let patch_fns: Vec<usize> = voice_fns
            .iter()
            .copied()
            .filter(|&f| f != set_nc)
            .filter(|&f| {
                image.function_bounds(f).is_some_and(|(s, e)| {
                    x86_calls(image, s, e)
                        .into_iter()
                        .filter(|c| nc_callees.contains(c))
                        .count()
                        >= 8
                        && address_loads(image, s, e).into_iter().any(|(_, vt)| {
                            read_vtable_fn(image, vt + 32)
                                .and_then(|body| x86_body(image, body))
                                .is_some_and(|(_, code)| {
                                    code.iter().any(|ins| {
                                        ins.mnemonic() == Mnemonic::Mov
                                            && ins.op0_kind() == OpKind::Register
                                            && ins.op1_kind() == OpKind::Memory
                                            && ins.memory_size() == MemorySize::UInt32
                                            && !matches!(
                                                ins.memory_base(),
                                                Register::RSP | Register::RBP | Register::RIP
                                            )
                                    })
                                })
                        })
                })
            })
            .collect();
        let [set_voice_processing_patch] = patch_fns[..] else {
            return Err(format!(
                "set_voice_processing_patch not unique ({} matches)",
                patch_fns.len()
            ));
        };
        return Ok(AltKrispSwitchTargets {
            popout_switch_on_change: x86_entry(
                image,
                popout_switch_on_change,
                if on_change_is_call_mut { 4 } else { 2 },
            )?,
            set_voice_processing_patch: x86_entry(image, set_voice_processing_patch, 4)?,
            on_change_is_call_mut,
        });
    }

    let mut switch_handlers = Vec::new();
    for (_, callee) in image.calls_in(start_pc, end_pc) {
        if callee >= rs && callee < re {
            continue;
        }
        let Some((cs, ce)) = image.function_bounds(callee) else {
            continue;
        };
        for (_, vt) in address_loads(image, cs, ce) {
            // Closure vtable slot 4 (+0x20) is `FnMut::call_mut`.
            if let Some(call_mut) = read_vtable_fn(image, vt + 32) {
                if image.function_bounds(call_mut).is_some() {
                    let target = follow_wrapper_tail_b(image, call_mut);
                    if external_bl_targets(image, target).iter().any(|f| voice_fns.contains(f)) {
                        switch_handlers.push((target, target == call_mut));
                    }
                }
            }
        }
    }
    switch_handlers.sort_unstable();
    switch_handlers.dedup();
    let [(popout_switch_on_change, on_change_is_call_mut)] = switch_handlers[..] else {
        return Err(format!(
            "noise popout switch on_change not unique ({} matches)",
            switch_handlers.len()
        ));
    };

    let bls = external_bl_targets(image, popout_switch_on_change);
    let set_nc = *bls
        .get(1)
        .or(bls.last())
        .ok_or_else(|| "popout switch on_change missing set_noise_cancellation BL".to_owned())?;
    let nc_callees: HashSet<usize> = external_callees_of(image, set_nc).into_iter().collect();

    let cam_fns = functions_referencing(image, b"NO_CAMERA_ACCESS");
    if cam_fns.len() != 1 {
        return Err(format!(
            "NO_CAMERA_ACCESS handler not unique ({} matches)",
            cam_fns.len()
        ));
    }
    let voice_settings_fn = *cam_fns.iter().next().unwrap();
    let mut patch_fns = Vec::new();
    for callee in external_callees_of(image, voice_settings_fn) {
        if callee == set_nc {
            continue;
        }
        let shared = external_callees_of(image, callee)
            .into_iter()
            .filter(|c| nc_callees.contains(c))
            .count();
        if shared >= 10 {
            patch_fns.push(callee);
        }
    }
    patch_fns.sort_unstable();
    patch_fns.dedup();
    if patch_fns.is_empty() {
        let mut siblings: Vec<usize> = nc_callees
            .iter()
            .flat_map(|&c| image.call_refs(c))
            .filter_map(|site| image.function_start(site))
            .collect();
        siblings.sort_unstable();
        siblings.dedup();
        patch_fns = siblings
            .into_iter()
            .filter(|&f| {
                f != set_nc
                    && external_callees_of(image, f)
                        .into_iter()
                        .filter(|c| nc_callees.contains(c))
                        .count()
                        >= 10
                    && image.function_bounds(f).is_some_and(|(s, e)| {
                        address_loads(image, s, e).into_iter().any(|(_, vt)| {
                            read_vtable_fn(image, vt + 32)
                                .and_then(|body| image.function_bounds(body))
                                .is_some_and(|(bs, be)| {
                                    (bs..be).step_by(4).any(|pc| {
                                        read_u32(image, pc).is_some_and(|w| match arm64::decode(w, pc) {
                                            Ins::Load {
                                                rn,
                                                size: 4,
                                                simd: false,
                                                ..
                                            } => rn != 29 && rn != 31,
                                            _ => false,
                                        })
                                    })
                                })
                        })
                    })
            })
            .collect();
    }
    let [set_voice_processing_patch] = patch_fns[..] else {
        return Err(format!(
            "set_voice_processing_patch not unique ({} matches)",
            patch_fns.len()
        ));
    };

    Ok(AltKrispSwitchTargets {
        popout_switch_on_change,
        set_voice_processing_patch,
        on_change_is_call_mut,
    })
}

pub fn toggle_alt_krisp(app: *mut c_void) {
    if app.is_null() {
        return;
    }
    let patch_fn = VOICE_PROC_PATCH_FN.load(Ordering::Acquire);
    if patch_fn == 0 {
        return;
    }
    let next = !ALT_KRISP_ACTIVE.load(Ordering::Relaxed);
    ALT_KRISP_ACTIVE.store(next, Ordering::Relaxed);
    let patch: [u8; 4] = [2, 0, u8::from(next), 2];
    let f: extern "C-unwind" fn(*mut c_void, u32, u8, *const [u8; 4]) = unsafe { std::mem::transmute(patch_fn) };
    f(app, 0x0000_0101, 1, &patch);
}

fn switch_alt_krisp(checked: u8, app: *mut c_void) -> bool {
    if !app.is_null() && settings_model::get_or("plugins.AltKrispSwitch.enabled", false) {
        let patch_fn = VOICE_PROC_PATCH_FN.load(Ordering::Acquire);
        if patch_fn != 0 {
            let krisp_on = (checked & 1) != 0;
            ALT_KRISP_ACTIVE.store(krisp_on, Ordering::Relaxed);
            // `[echo_cancellation=None(2), noise_suppression=Some(false)(0), noise_cancellation=Some(krisp_on), agc=None(2)]`
            let patch: [u8; 4] = [2, 0, u8::from(krisp_on), 2];
            let f: extern "C-unwind" fn(*mut c_void, u32, u8, *const [u8; 4]) =
                unsafe { std::mem::transmute(patch_fn) };
            f(app, 0x0000_0101, 1, &patch);
            return true;
        }
    }
    false
}

extern "C-unwind" fn alt_krisp_switch_detour(checked: u8, app: *mut c_void) {
    if switch_alt_krisp(checked, app) {
        return;
    }
    let orig = ALT_KRISP_TRAMP.load(Ordering::Acquire);
    let f: extern "C-unwind" fn(u8, *mut c_void) = unsafe { std::mem::transmute(orig) };
    f(checked, app);
}

extern "C-unwind" fn alt_krisp_call_mut_detour(this: *mut c_void, checked: u8, window: *mut c_void, app: *mut c_void) {
    if switch_alt_krisp(checked, app) {
        return;
    }
    let orig = ALT_KRISP_TRAMP.load(Ordering::Acquire);
    let f: extern "C-unwind" fn(*mut c_void, u8, *mut c_void, *mut c_void) = unsafe { std::mem::transmute(orig) };
    f(this, checked, window, app);
}

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    match locate_alt_krisp_switch(image) {
        Ok(targets) => {
            VOICE_PROC_PATCH_FN.store(targets.set_voice_processing_patch, Ordering::Release);
            let detour = if targets.on_change_is_call_mut {
                alt_krisp_call_mut_detour as *const () as usize
            } else {
                alt_krisp_switch_detour as *const () as usize
            };
            match unsafe { Hook::install(targets.popout_switch_on_change, detour, &ALT_KRISP_TRAMP) } {
                Ok(h) => {
                    std::mem::forget(h);
                    format!(
                        "AltKrispSwitch: hooked popout switch at {:#x} (patch_fn={:#x})",
                        targets.popout_switch_on_change - image.base,
                        targets.set_voice_processing_patch - image.base,
                    )
                }
                Err(e) => format!("AltKrispSwitch: hook failed: {e}"),
            }
        }
        Err(e) => format!("AltKrispSwitch: {e}"),
    }
}

#[cfg(target_arch = "x86_64")]
pub fn install(image: &Image) -> String {
    match locate_alt_krisp_switch(image) {
        Ok(targets) => {
            VOICE_PROC_PATCH_FN.store(targets.set_voice_processing_patch, Ordering::Release);
            let detour = if targets.on_change_is_call_mut {
                alt_krisp_call_mut_detour as *const () as usize
            } else {
                alt_krisp_switch_detour as *const () as usize
            };
            // SAFETY: the detour takes the handler's (checked, app) or call_mut's (self, checked, window, app) and forwards them.
            match unsafe { Hook::install(targets.popout_switch_on_change, detour, &ALT_KRISP_TRAMP) } {
                Ok(h) => {
                    std::mem::forget(h);
                    format!(
                        "AltKrispSwitch: hooked popout switch at {:#x} (patch_fn={:#x})",
                        targets.popout_switch_on_change - image.base,
                        targets.set_voice_processing_patch - image.base,
                    )
                }
                Err(e) => format!("AltKrispSwitch: hook failed: {e}"),
            }
        }
        Err(e) => format!("AltKrispSwitch: {e}"),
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
            let mut pins = Pins::open(&image, "alt_krisp_switch");
            let krisp = locate_alt_krisp_switch(&image).ok();
            pins.pin("popout_switch_on_change", krisp.map(|t| at(t.popout_switch_on_change)));
            pins.pin(
                "set_voice_processing_patch",
                krisp.map(|t| at(t.set_voice_processing_patch)),
            );
        }
    }

    #[test]
    fn locates_the_arm64_hooks() {
        let Some((_mem, image)) = crate::utils::image::testing::load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let alt_krisp = locate_alt_krisp_switch(&image).expect("AltKrispSwitch");
        assert!(alt_krisp.popout_switch_on_change > image.base);
        assert!(alt_krisp.set_voice_processing_patch > image.base);
        let mut pins = crate::utils::pins::Pins::open(&image, "alt_krisp_switch");
        pins.address("popout_switch_on_change", alt_krisp.popout_switch_on_change);
        pins.address("set_voice_processing_patch", alt_krisp.set_voice_processing_patch);
    }
}
