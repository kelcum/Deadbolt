use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};

use iced_x86::{Code, Mnemonic, OpKind};

use super::locate::{
    address_loads, follow_tail_branches, functions_referencing, read_u32, read_vtable_fn, x86_calls, x86_code,
    x86_entry, x86_has_immediate,
};
use crate::api::settings_model;
use crate::utils::arm64::{self, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::Image;

static UNLIMITED_ACC_TRAMP: AtomicUsize = AtomicUsize::new(0);

pub fn locate_unlimited_accounts(image: &Image) -> Result<usize, String> {
    let refs: Vec<usize> = image
        .find(b"accounts-add")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();

    // Inspect callees shortly after `"accounts-add"` to find the on_click closure chain
    // that reaches a callee containing `cmp x1, #5` (`SUBS xzr, x1, #5`).
    let has_cmp_x1_5 = |fn_start: usize| -> bool {
        let Some((s, e)) = image.function_bounds(fn_start) else {
            return false;
        };
        if e - s > 0x100 {
            return false;
        }
        if !image.arm64 {
            return x86_code(image, s, e).iter().any(|ins| {
                ins.mnemonic() == Mnemonic::Cmp && ins.op0_kind() == OpKind::Register && x86_has_immediate(ins, 5)
            });
        }
        let mut pc = s;
        while pc + 4 <= e {
            if let Some(w) = read_u32(image, pc) {
                if matches!(
                    arm64::decode(w, pc),
                    Ins::Add {
                        rd: 31,
                        rn: 1,
                        imm: -5,
                        flags: true
                    }
                ) {
                    return true;
                }
            }
            pc += 4;
        }
        false
    };
    let callees = |start: usize, end: usize| -> Vec<usize> {
        if image.arm64 {
            image
                .calls_in(start, end)
                .into_iter()
                .map(|(_, target)| target)
                .collect()
        } else {
            x86_calls(image, start, end)
        }
    };

    let mut roots: Vec<Vec<usize>> = refs
        .into_iter()
        .filter_map(|site| {
            let (_, render_end) = image.function_bounds(site)?;
            Some(callees(site, (site + 0x120).min(render_end)))
        })
        .collect();
    if !image.arm64 {
        // Canary boxes the page's view from the accounts modal, with a wrapper around each closure body.
        roots.push(
            functions_referencing(image, b"SWITCH_ACCOUNTS_MODAL_SUBHEADER")
                .into_iter()
                .collect(),
        );
    }
    let with_callees = |function: usize| -> Vec<usize> {
        let inner = image
            .function_bounds(function)
            .filter(|_| !image.arm64)
            .map(|(start, end)| callees(start, end));
        std::iter::once(function).chain(inner.into_iter().flatten()).collect()
    };

    let mut hits = Vec::new();
    for reg_fns in roots {
        for reg_fn in reg_fns {
            let Some((rs, re)) = image.function_bounds(reg_fn) else {
                continue;
            };
            for (_, vt1) in address_loads(image, rs, re) {
                let Some(cb1) = read_vtable_fn(image, vt1 + 32) else {
                    continue;
                };
                let loads = with_callees(cb1)
                    .into_iter()
                    .filter_map(|body| image.function_bounds(body))
                    .flat_map(|(start, end)| address_loads(image, start, end));
                for (_, vt2) in loads {
                    let Some(cb2) = read_vtable_fn(image, vt2 + 32) else {
                        continue;
                    };
                    let on_add = if image.arm64 {
                        follow_tail_branches(image, cb2)
                    } else {
                        x86_code(image, cb2, cb2 + 0x20)
                            .into_iter()
                            .take_while(|ins| !matches!(ins.mnemonic(), Mnemonic::Call | Mnemonic::Ret))
                            .find(|ins| ins.code() == Code::Jmp_rel32_64)
                            .map_or(cb2, |ins| ins.near_branch_target() as usize)
                    };
                    for (os, oe) in with_callees(on_add)
                        .into_iter()
                        .filter_map(|body| image.function_bounds(body))
                    {
                        for callee in callees(os, oe) {
                            if has_cmp_x1_5(callee) {
                                hits.push(callee);
                            }
                        }
                    }
                    // Also follow a single non-thunk tail `B` inside `cb2`.
                    let Some((c2s, c2e)) = image.function_bounds(cb2).filter(|_| image.arm64) else {
                        continue;
                    };
                    let mut pc = c2s;
                    while pc + 4 <= c2e {
                        if let Some(w) = read_u32(image, pc) {
                            if let Ins::B(target) = arm64::decode(w, pc) {
                                if target < c2s || target >= c2e {
                                    let dest = follow_tail_branches(image, target);
                                    if let Some((ds, de)) = image.function_bounds(dest) {
                                        for (_, callee) in image.calls_in(ds, de) {
                                            if has_cmp_x1_5(callee) {
                                                hits.push(callee);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        pc += 4;
                    }
                }
            }
        }
    }
    hits.sort_unstable();
    hits.dedup();
    match hits[..] {
        [target] => x86_entry(image, target, 2),
        _ => Err(format!("can_add_account not unique ({})", hits.len())),
    }
}

extern "C-unwind" fn can_add_account_detour(notice_state: *mut c_void, count: usize) -> u8 {
    if settings_model::get_or("plugins.UnlimitedAccounts.enabled", false) {
        let max = settings_model::value("plugins.UnlimitedAccounts.maxAccounts")
            .and_then(|v| v.as_f64())
            .map(|n| n.max(0.0).round() as usize)
            .unwrap_or(0);
        return if max > 0 { u8::from(count < max) } else { 1 };
    }
    let orig = UNLIMITED_ACC_TRAMP.load(Ordering::Acquire);
    if orig != 0 {
        let f: extern "C-unwind" fn(*mut c_void, usize) -> u8 = unsafe { std::mem::transmute(orig) };
        f(notice_state, count)
    } else {
        1
    }
}

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    match locate_unlimited_accounts(image) {
        Ok(target) => match unsafe {
            Hook::install(
                target,
                can_add_account_detour as *const () as usize,
                &UNLIMITED_ACC_TRAMP,
            )
        } {
            Ok(h) => {
                std::mem::forget(h);
                format!(
                    "UnlimitedAccounts: hooked can_add_account at {:#x}",
                    target - image.base
                )
            }
            Err(e) => format!("UnlimitedAccounts: hook failed: {e}"),
        },
        Err(e) => format!("UnlimitedAccounts: {e}"),
    }
}

#[cfg(target_arch = "x86_64")]
pub fn install(image: &Image) -> String {
    match locate_unlimited_accounts(image) {
        // SAFETY: `target` starts can_add_account and the detour forwards both arguments.
        Ok(target) => match unsafe {
            Hook::install(
                target,
                can_add_account_detour as *const () as usize,
                &UNLIMITED_ACC_TRAMP,
            )
        } {
            Ok(h) => {
                std::mem::forget(h);
                format!(
                    "UnlimitedAccounts: hooked can_add_account at {:#x}",
                    target - image.base
                )
            }
            Err(e) => format!("UnlimitedAccounts: hook failed: {e}"),
        },
        Err(e) => format!("UnlimitedAccounts: {e}"),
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
            let mut pins = Pins::open(&image, "unlimited_accounts");
            pins.pin("can_add_account", locate_unlimited_accounts(&image).ok().map(at));
        }
    }
}
