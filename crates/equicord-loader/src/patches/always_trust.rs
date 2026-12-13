use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::locate::{FEW_CALLERS_SITES_MAX, functions_referencing, read_u32, x86_calls, x86_code};
use crate::api::settings_model;
use crate::utils::arguments::forwards;
use crate::utils::arm64::{self, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::{Bounded, Image};

static DOWNLOAD_TRAMP: AtomicUsize = AtomicUsize::new(0);
static DOMAIN_TRAMP: AtomicUsize = AtomicUsize::new(0);
static NAME_CHECK: Mutex<Option<NameCheck>> = Mutex::new(None);

#[derive(Debug, Clone, PartialEq)]
pub struct NameCheck {
    pub site: usize,
    pub original: Vec<u8>,
    pub skip: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AlwaysTrustTargets {
    pub suspicious_download: usize,
    pub trusted_domain: usize,
}

#[repr(C)]
struct DownloadName([u64; 3]);

fn callees(image: &Image, func: usize) -> Vec<usize> {
    let Some((start, end)) = image.function_bounds(func) else {
        return Vec::new();
    };
    let mut out: Vec<(usize, usize)> = image.calls_in(start, end);
    if !image.arm64 {
        out.extend(
            x86_code(image, start, end)
                .iter()
                .filter(|ins| ins.mnemonic() == iced_x86::Mnemonic::Call && ins.is_ip_rel_memory_operand())
                .filter_map(|ins| {
                    let at = ins.ip() as usize;
                    x86_calls(image, at, ins.next_ip() as usize).first().map(|&t| (at, t))
                }),
        );
        out.sort_unstable();
    }
    out.into_iter()
        .map(|(_, target)| target)
        .filter(|target| !(start..end).contains(target))
        .collect()
}

pub fn locate(image: &Image) -> Result<AlwaysTrustTargets, String> {
    let downloads = image.functions_at_column(b"markup/src/suspicious_download.rs", 34);
    let [(suspicious_download, _)] = downloads[..] else {
        return Err(format!("suspicious_download not unique ({} matches)", downloads.len()));
    };
    let clicks: Vec<usize> = functions_referencing(image, b"getOnClick")
        .into_iter()
        .filter(|&f| callees(image, f).contains(&suspicious_download))
        .collect();
    let [click] = clicks[..] else {
        return Err(format!("getOnClick not unique ({} matches)", clicks.len()));
    };
    let mut checks: Vec<(usize, usize)> = Vec::new();
    for target in callees(image, click) {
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
            && callees(image, trust).first() == Some(&target)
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
            callees(image, check).first().is_some_and(|first| {
                paired
                    .iter()
                    .any(|&other| other != check && callees(image, other).contains(first))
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

pub fn locate_name_check(image: &Image) -> Result<NameCheck, String> {
    let anchor = b"You didn't enter the server name correctly";
    let mut found: Vec<NameCheck> = Vec::new();
    for load in image.find(anchor).into_iter().flat_map(|at| image.lea_refs(at)) {
        let Some((start, end)) = image.function_bounds(load) else {
            continue;
        };
        if image.arm64 {
            for pc in (start..end).step_by(4) {
                let Some(word) = read_u32(image, pc) else { continue };
                if let Ins::BCond { target, .. } | Ins::Cbz { target, .. } | Ins::Tbz { target, .. } =
                    arm64::decode(word, pc)
                    && target == load
                {
                    found.push(NameCheck {
                        site: pc,
                        original: word.to_le_bytes().to_vec(),
                        skip: arm64::NOP.to_le_bytes().to_vec(),
                    });
                }
            }
        } else {
            for ins in x86_code(image, start, end) {
                if ins.is_jcc_short_or_near() && ins.near_branch_target() as usize == load {
                    let site = ins.ip() as usize;
                    found.push(NameCheck {
                        site,
                        original: image.read(site, ins.len()).unwrap_or_default().to_vec(),
                        skip: vec![0x90; ins.len()],
                    });
                }
            }
        }
    }
    found.dedup();
    match &found[..] {
        [check] if check.original.len() == check.skip.len() => Ok(check.clone()),
        _ => Err(format!("server name check not unique ({} matches)", found.len())),
    }
}

fn apply_name_check() {
    let Some(check) = NAME_CHECK.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
        return;
    };
    let bytes = if enabled("noDeleteSafety") {
        &check.skip
    } else {
        &check.original
    };
    // SAFETY: the site is the conditional branch to the wrong name error found above, and both
    // byte runs have its length.
    let _ = unsafe { crate::utils::sys::write_code(check.site, bytes) };
}

fn on_setting_change(path: &str) {
    if path == "plugins.AlwaysTrust.enabled" || path == "plugins.AlwaysTrust.noDeleteSafety" {
        apply_name_check();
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

pub fn install(image: &Image) -> Vec<String> {
    let name_check = match locate_name_check(image) {
        Ok(check) => {
            let line = format!("AlwaysTrust: server name check found at {:#x}", check.site - image.base);
            *NAME_CHECK.lock().unwrap_or_else(|e| e.into_inner()) = Some(check);
            apply_name_check();
            settings_model::on_change(on_setting_change);
            line
        }
        Err(e) => format!("AlwaysTrust: {e}"),
    };
    let links = match locate(image) {
        Err(e) => format!("AlwaysTrust: {e}"),
        Ok(targets) => {
            match forwards(image, targets.suspicious_download, 3).and(forwards(image, targets.trusted_domain, 3)) {
                Err(refusal) => refusal.describe("AlwaysTrust: hook target"),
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
    vec![name_check, links]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_the_link_checks() {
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
            pins.pin("server_name_check", locate_name_check(&image).ok().map(|c| at(c.site)));
        }
    }
}
