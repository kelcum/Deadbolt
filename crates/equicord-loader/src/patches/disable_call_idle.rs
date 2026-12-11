use std::collections::BTreeSet;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};

use iced_x86::{Mnemonic, OpKind};

use super::locate::{functions_referencing, read_u32, x86_body, x86_entry, x86_has_immediate};
use crate::api::settings_model;
use crate::utils::arm64::{self, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::Image;

static CALL_IDLE_TRAMP: AtomicUsize = AtomicUsize::new(0);

fn functions_referencing_cells(image: &Image, needle: &[u8]) -> BTreeSet<usize> {
    image
        .find(needle)
        .into_iter()
        .flat_map(|at| image.pointer_refs(at))
        .flat_map(|cell| image.lea_refs(cell))
        .filter_map(|site| image.function_start(site))
        .collect()
}

pub fn locate_disable_call_idle(image: &Image) -> Result<usize, String> {
    let f1 = functions_referencing(image, b"CallIdleManager");
    let f2 = functions_referencing(image, b"2026-10-camp-in-dm");
    let mut tail_targets = Vec::new();
    if !image.arm64 {
        let cells = functions_referencing_cells(image, b"2026-10-camp-in-dm");
        for wrapper in f1.iter().filter(|f| f2.contains(f) || cells.contains(f)) {
            let Some(((start, end), code)) = x86_body(image, *wrapper) else {
                continue;
            };
            for ins in code
                .iter()
                .filter(|ins| ins.mnemonic() == Mnemonic::Jmp && ins.op0_kind() == OpKind::NearBranch64)
            {
                let target = ins.near_branch_target() as usize;
                if !(start..end).contains(&target)
                    && x86_body(image, target)
                        .is_some_and(|(_, body)| body.iter().any(|ins| x86_has_immediate(ins, 180)))
                {
                    tail_targets.push(target);
                }
            }
        }
        tail_targets.sort_unstable();
        tail_targets.dedup();
        return match tail_targets[..] {
            [arm_timer] => x86_entry(image, arm_timer, 2),
            _ => Err(format!(
                "CallIdleManager::arm_idle_timer not unique ({})",
                tail_targets.len()
            )),
        };
    }
    for wrapper in f1.intersection(&f2).copied() {
        let Some((start, end)) = image.function_bounds(wrapper) else {
            continue;
        };
        let mut pc = start;
        while pc + 4 <= end {
            if let Some(w) = read_u32(image, pc) {
                if let Ins::B(target) = arm64::decode(w, pc) {
                    if target < start || target >= end {
                        // Verify target arms the 180s (`0xb4`) idle disconnect timer.
                        if let Some((ts, te)) = image.function_bounds(target) {
                            let mut tpc = ts;
                            while tpc + 4 <= te {
                                if let Some(tw) = read_u32(image, tpc) {
                                    if matches!(arm64::decode(tw, tpc), Ins::Mov { rd: 1, imm: 180 }) {
                                        tail_targets.push(target);
                                        break;
                                    }
                                }
                                tpc += 4;
                            }
                        }
                    }
                }
            }
            pc += 4;
        }
    }
    tail_targets.sort_unstable();
    tail_targets.dedup();
    match tail_targets[..] {
        [arm_timer] => Ok(arm_timer),
        _ => Err(format!(
            "CallIdleManager::arm_idle_timer not unique ({})",
            tail_targets.len()
        )),
    }
}

extern "C-unwind" fn call_idle_detour(app: *const c_void, force_reset: u8) {
    if settings_model::get_or("plugins.DisableCallIdle.enabled", false) {
        return;
    }
    let orig = CALL_IDLE_TRAMP.load(Ordering::Acquire);
    if orig != 0 {
        let f: extern "C-unwind" fn(*const c_void, u8) = unsafe { std::mem::transmute(orig) };
        f(app, force_reset);
    }
}

pub fn install(image: &Image) -> String {
    match locate_disable_call_idle(image) {
        Ok(target) => {
            match unsafe { Hook::install(target, call_idle_detour as *const () as usize, &CALL_IDLE_TRAMP) } {
                Ok(h) => {
                    std::mem::forget(h);
                    format!("DisableCallIdle: hooked arm_idle_timer at {:#x}", target - image.base)
                }
                Err(e) => format!("DisableCallIdle: hook failed: {e}"),
            }
        }
        Err(e) => format!("DisableCallIdle: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_the_sites() {
        use crate::utils::pins::{Address, Pins};
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let at = |address: usize| Address(address - image.base);
            let mut pins = Pins::open(&image, "disable_call_idle");
            pins.pin("arm_idle_timer", locate_disable_call_idle(&image).ok().map(at));
        }
    }
}
