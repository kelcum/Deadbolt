use std::ops::ControlFlow;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::locate::{FEW_CALLERS_SITES_MAX, OUTSIDE_DIRECT_AND_SLOT_CALLS, functions_referencing};
use crate::api::settings_model;
use crate::utils::arguments::forwards;
use crate::utils::arm64;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::hook::Hook;
use crate::utils::image::{Bounded, Callees, Image, Survivors};
use crate::utils::ops::{self, Cond, Condition, Op};

static DOWNLOAD_TRAMP: AtomicUsize = AtomicUsize::new(0);
static DOMAIN_TRAMP: AtomicUsize = AtomicUsize::new(0);
static OPEN_DELETE_TRAMP: AtomicUsize = AtomicUsize::new(0);
static DELETE: AtomicUsize = AtomicUsize::new(0);
static NAME_PROMPT: Mutex<Option<NamePrompt>> = Mutex::new(None);

#[derive(Debug, Clone, PartialEq)]
pub struct NamePrompt {
    pub site: usize,
    pub original: Vec<u8>,
    pub skip: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeleteTargets {
    pub open: usize,
    pub name_prompt: NamePrompt,
    pub delete: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AlwaysTrustTargets {
    pub suspicious_download: usize,
    pub trusted_domain: usize,
}

#[repr(C)]
struct DownloadName([u64; 3]);

pub fn locate(image: &Image) -> Result<AlwaysTrustTargets, String> {
    let clicks: Vec<(usize, Vec<usize>)> = functions_referencing(image, b"getOnClick")
        .into_iter()
        .map(|f| (f, image.callees(f, OUTSIDE_DIRECT_AND_SLOT_CALLS)))
        .collect();
    let (suspicious_download, click) = image
        .choose_in_file(
            &[b"markup/src/suspicious_download.rs"],
            34,
            Survivors::One,
            |(download, _)| match clicks
                .iter()
                .filter(|(_, callees)| callees.contains(&download))
                .collect::<Vec<_>>()[..]
            {
                [&(click, _)] => Ok((download, click)),
                ref found => Err(format!("getOnClick not unique ({} matches)", found.len())),
            },
        )
        .named("suspicious_download")?;
    let mut checks: Vec<(usize, usize)> = Vec::new();
    for target in image.callees(click, OUTSIDE_DIRECT_AND_SLOT_CALLS) {
        if checks.iter().any(|&(check, _)| check == target) {
            continue;
        }
        let sites = match image.callers_within(target, FEW_CALLERS_SITES_MAX) {
            Bounded::Within(sites) => sites,
            Bounded::Over => continue,
        };
        let mut others: Vec<usize> = sites
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .filter(|&f| f != click)
            .collect();
        others.sort_unstable();
        others.dedup();
        let [trust] = others[..] else { continue };
        if image.function_bounds(trust).is_some_and(|(s, e)| e - s < 0x100)
            && image.callees(trust, OUTSIDE_DIRECT_AND_SLOT_CALLS).first() == Some(&target)
        {
            checks.push((target, trust));
        }
    }
    let confirms = |trust: usize| -> Vec<usize> {
        image
            .callers(trust)
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .collect()
    };
    let paired: Vec<usize> = checks
        .iter()
        .filter(|&&(check, trust)| {
            checks.iter().any(|&(other, other_trust)| {
                other != check && confirms(trust).iter().any(|f| confirms(other_trust).contains(f))
            })
        })
        .map(|&(check, _)| check)
        .collect();
    let domains: Vec<usize> = paired
        .iter()
        .copied()
        .filter(|&check| {
            image
                .callees(check, OUTSIDE_DIRECT_AND_SLOT_CALLS)
                .first()
                .is_some_and(|first| {
                    paired.iter().any(|&other| {
                        other != check && image.callees(other, OUTSIDE_DIRECT_AND_SLOT_CALLS).contains(first)
                    })
                })
        })
        .collect();
    let [trusted_domain] = domains[..] else {
        return Err(format!(
            "isTrustedDomain not unique ({} matches of {} checks)",
            domains.len(),
            paired.len()
        ));
    };
    Ok(AlwaysTrustTargets {
        suspicious_download,
        trusted_domain,
    })
}

pub fn locate_delete(image: &Image) -> Result<DeleteTargets, String> {
    let file: &[&[u8]] = &[b"src/delete_server.rs"];
    let titles = functions_referencing(image, b"Delete '{name}'");
    let (open, name_prompt) = image
        .choose_in_file(file, 37, Survivors::One, |(start, end)| {
            Ok((start, locate_name_prompt(image, start, end, &titles)?))
        })
        .named("delete server dialog")?;
    let clicks = functions_referencing(image, b"You didn't enter the server name correctly");
    let delete = image
        .choose_in_file(file, 16, Survivors::One, |(start, _)| {
            clicks
                .iter()
                .filter_map(|&click| image.function_bounds(click))
                .any(|(from, to)| {
                    let calls = image.branches(from, to, Callees::DIRECT_AND_SLOT_CALLS);
                    flow::walk(image, from, to, |insn, state| {
                        if calls.contains(&(insn.at, start))
                            && state.argument(0) == Value::Argument(0)
                            && matches!(
                                state.argument(1),
                                Value::Loaded {
                                    from: Holder::Argument(0),
                                    size: 8,
                                    ..
                                }
                            )
                            && matches!(
                                state.argument(2),
                                Value::Offset {
                                    from: Holder::Argument(0),
                                    ..
                                }
                            )
                            && state.argument(3) == Value::Argument(2)
                        {
                            return ControlFlow::Break(());
                        }
                        ControlFlow::Continue(())
                    })
                    .is_some()
                })
                .then_some(start)
                .ok_or_else(|| "not called by the dialog's delete button".to_string())
        })
        .named("delete server request")?;
    Ok(DeleteTargets {
        open,
        name_prompt,
        delete,
    })
}

// Both ways out of this branch build the same title first, and it is taken when the name has to be typed.
fn locate_name_prompt(
    image: &Image,
    start: usize,
    end: usize,
    titles: &std::collections::BTreeSet<usize>,
) -> Result<NamePrompt, String> {
    let calls = image.branches(start, end, Callees::DIRECT_AND_SLOT_CALLS);
    let title_first = |from: usize| {
        calls
            .iter()
            .find(|&&(site, _)| site >= from)
            .is_some_and(|(_, target)| titles.contains(target))
    };
    let found: Vec<(usize, usize)> = ops::code(image, start, end)
        .into_iter()
        .filter(|insn| {
            matches!(insn.op, Op::Branch(target) if target > insn.at && title_first(target))
                && title_first(insn.at + insn.len)
                && matches!(
                    insn.condition,
                    Some(Condition::Flags(Cond::Equal) | Condition::Compared(_, Cond::Equal))
                )
        })
        .map(|insn| (insn.at, insn.len))
        .collect();
    let [(site, len)] = found[..] else {
        return Err(format!("name prompt branch not unique ({} matches)", found.len()));
    };
    name_prompt(image, site, len)
}

fn locate_name_check(image: &Image) -> Result<NamePrompt, String> {
    let mut found: Vec<(usize, usize)> = image
        .find(b"You didn't enter the server name correctly")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|load| Some((load, image.function_bounds(load)?)))
        .flat_map(|(load, (start, end))| {
            ops::code(image, start, end)
                .into_iter()
                .filter(move |insn| matches!(insn.op, Op::Branch(target) if target == load))
                .map(|insn| (insn.at, insn.len))
        })
        .collect();
    found.dedup();
    let [(site, len)] = found[..] else {
        return Err(format!("server name check not unique ({} matches)", found.len()));
    };
    name_prompt(image, site, len)
}

fn name_prompt(image: &Image, site: usize, len: usize) -> Result<NamePrompt, String> {
    Ok(NamePrompt {
        site,
        original: image.read(site, len).ok_or("server name branch unreadable")?.to_vec(),
        skip: if image.arm64 {
            arm64::NOP.to_le_bytes().to_vec()
        } else {
            vec![0x90; len]
        },
    })
}

fn apply_name_prompt() {
    let Some(prompt) = NAME_PROMPT.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
        return;
    };
    let bytes = if enabled("noDeleteSafety") {
        &prompt.skip
    } else {
        &prompt.original
    };
    // SAFETY: the site is the conditional branch to the name field or to its error found above, and both byte
    // runs have its length.
    let _ = unsafe { crate::utils::sys::write_code(prompt.site, bytes) };
}

fn on_setting_change(path: &str) {
    if path == "plugins.AlwaysTrust.enabled" || path == "plugins.AlwaysTrust.noDeleteSafety" {
        apply_name_prompt();
    }
}

fn enabled(setting: &str) -> bool {
    settings_model::get_or("plugins.AlwaysTrust.enabled", false)
        && settings_model::get_or(&format!("plugins.AlwaysTrust.{setting}"), true)
}

extern "C-unwind" fn suspicious_download_detour(url: *const u8, len: usize) -> DownloadName {
    if enabled("file") {
        return DownloadName([u64::MAX, 0, 0]);
    }
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(*const u8, usize) -> DownloadName =
        unsafe { std::mem::transmute(DOWNLOAD_TRAMP.load(Ordering::Acquire)) };
    original(url, len)
}

extern "C-unwind" fn trusted_domain_detour(links: usize, url: *const u8, len: usize) -> bool {
    if enabled("domain") {
        return true;
    }
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(usize, *const u8, usize) -> bool =
        unsafe { std::mem::transmute(DOMAIN_TRAMP.load(Ordering::Acquire)) };
    original(links, url, len)
}

// Read one snapshot so disabling the plugin cannot look like turning off confirmation.
fn skip_delete_dialog(values: &std::collections::BTreeMap<String, serde_json::Value>) -> bool {
    let flag = |key: &str| values.get(key).and_then(serde_json::Value::as_bool);
    flag("plugins.AlwaysTrust.enabled") == Some(true)
        && flag("plugins.AlwaysTrust.noDeleteSafety").unwrap_or(true)
        && flag("plugins.AlwaysTrust.confirmModal") == Some(false)
}

extern "C-unwind" fn open_delete_detour(
    window: usize,
    settings: usize,
    guild: u64,
    on_close: *const [(*mut usize, *const usize); 2],
    app: usize,
) {
    if settings_model::with_read(skip_delete_dialog) {
        // SAFETY: set before the entry is patched. The delete button of Phoenix's own dialog passes the same
        // four values, and the two callbacks were moved to us, so they are released once it returned.
        unsafe {
            let delete: extern "C-unwind" fn(usize, u64, *const [(*mut usize, *const usize); 2], usize) =
                std::mem::transmute(DELETE.load(Ordering::Acquire));
            delete(settings, guild, on_close, app);
            for (callback, vtable) in *on_close {
                *callback -= 1;
                let [drop, _, align] = *vtable.cast::<[usize; 3]>();
                if *callback == 0 && drop != 0 {
                    let drop: extern "C-unwind" fn(usize) = std::mem::transmute(drop);
                    drop(callback as usize + align.max(16));
                }
            }
        }
        return;
    }
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(usize, usize, u64, *const [(*mut usize, *const usize); 2], usize) =
        unsafe { std::mem::transmute(OPEN_DELETE_TRAMP.load(Ordering::Acquire)) };
    original(window, settings, guild, on_close, app)
}

fn install_delete(image: &Image) -> Result<String, String> {
    let targets = locate_delete(image)?;
    forwards(image, targets.open, 5)
        .and(forwards(image, targets.delete, 4))
        .map_err(|refusal| refusal.describe("delete server"))?;
    DELETE.store(targets.delete, Ordering::Release);
    // SAFETY: the target starts the function found above, which takes the five arguments of the detour and
    // returns nothing.
    unsafe {
        Hook::install(
            targets.open,
            open_delete_detour as *const () as usize,
            &OPEN_DELETE_TRAMP,
        )
    }
    .map_err(|e| format!("delete server hook failed: {e}"))?;
    let line = format!(
        "AlwaysTrust: hooked the delete server dialog at {:#x}, name prompt at {:#x}",
        targets.open - image.base,
        targets.name_prompt.site - image.base
    );
    skip_name_prompt(targets.name_prompt);
    Ok(line)
}

fn skip_name_prompt(prompt: NamePrompt) {
    *NAME_PROMPT.lock().unwrap_or_else(|e| e.into_inner()) = Some(prompt);
    apply_name_prompt();
    settings_model::on_change(on_setting_change);
}

fn hookable(image: &Image, targets: &AlwaysTrustTargets) -> Result<(), String> {
    forwards(image, targets.suspicious_download, 3)
        .and(forwards(image, targets.trusted_domain, 3))
        .map_err(|refusal| refusal.describe("AlwaysTrust: hook target"))
}

pub fn install(image: &Image) -> Vec<String> {
    let delete = install_delete(image).unwrap_or_else(|e| match locate_name_check(image) {
        Ok(check) => {
            let line = format!(
                "AlwaysTrust: {e}, only the server name check at {:#x} is skipped",
                check.site - image.base
            );
            skip_name_prompt(check);
            line
        }
        Err(check) => format!("AlwaysTrust: {e}, {check}"),
    });
    let links = match locate(image) {
        Err(e) => format!("AlwaysTrust: {e}"),
        Ok(targets) => {
            match hookable(image, &targets) {
                Err(refusal) => refusal,
                // SAFETY: both targets start the functions found above, the download check returns its
                // 24 byte Option through the hidden result pointer and the domain check a bool, as the detours do.
                Ok(()) => match unsafe {
                    Hook::install_all(&[
                        (
                            targets.suspicious_download,
                            suspicious_download_detour as *const () as usize,
                            &DOWNLOAD_TRAMP,
                        ),
                        (
                            targets.trusted_domain,
                            trusted_domain_detour as *const () as usize,
                            &DOMAIN_TRAMP,
                        ),
                    ])
                } {
                    Ok(()) => format!(
                        "AlwaysTrust: hooked suspicious_download at {:#x} and isTrustedDomain at {:#x}",
                        targets.suspicious_download - image.base,
                        targets.trusted_domain - image.base,
                    ),
                    Err((idx, e)) => format!("AlwaysTrust: hook {idx} failed: {e}"),
                },
            }
        }
    };
    vec![delete, links]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skipping_the_dialog_requires_explicitly_disabling_confirmation() {
        let mut values = std::collections::BTreeMap::new();
        for enabled in [false, true] {
            for skip_name in [false, true] {
                for confirm in [false, true] {
                    values.insert("plugins.AlwaysTrust.enabled".into(), enabled.into());
                    values.insert("plugins.AlwaysTrust.noDeleteSafety".into(), skip_name.into());
                    values.insert("plugins.AlwaysTrust.confirmModal".into(), confirm.into());
                    assert_eq!(skip_delete_dialog(&values), enabled && skip_name && !confirm);
                }
            }
        }
        values.remove("plugins.AlwaysTrust.confirmModal");
        assert!(!skip_delete_dialog(&values));
        values.insert("plugins.AlwaysTrust.confirmModal".into(), "false".into());
        assert!(!skip_delete_dialog(&values));
        values.remove("plugins.AlwaysTrust.noDeleteSafety");
        values.insert("plugins.AlwaysTrust.confirmModal".into(), false.into());
        assert!(skip_delete_dialog(&values));
        values.remove("plugins.AlwaysTrust.enabled");
        assert!(!skip_delete_dialog(&values));
    }

    #[test]
    fn locates_the_link_checks_and_the_delete_dialog() {
        use crate::utils::pins::{Address, Pins};
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let at = |address: usize| Address(address - image.base);
            let found = locate(&image).ok().filter(|t| {
                forwards(&image, t.suspicious_download, 3)
                    .and(forwards(&image, t.trusted_domain, 3))
                    .is_ok()
            });
            let mut pins = Pins::open(&image, "always_trust");
            pins.pin("suspicious_download", found.map(|t| at(t.suspicious_download)));
            pins.pin("trusted_domain", found.map(|t| at(t.trusted_domain)));
            if image.functions_in_file(b"src/delete_server.rs").is_empty() {
                let check = locate_name_check(&image)
                    .inspect_err(|e| println!("{variable}: {e}"))
                    .ok();
                pins.pin("server_name_check", check.map(|check| at(check.site)));
                continue;
            }
            let delete = locate_delete(&image)
                .inspect_err(|e| println!("{variable}: {e}"))
                .ok()
                .filter(|t| forwards(&image, t.open, 5).and(forwards(&image, t.delete, 4)).is_ok());
            pins.pin("delete_dialog", delete.as_ref().map(|t| at(t.open)));
            pins.pin("delete_name_prompt", delete.as_ref().map(|t| at(t.name_prompt.site)));
            pins.pin("delete_request", delete.map(|t| at(t.delete)));
        }
    }
}
