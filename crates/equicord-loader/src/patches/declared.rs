use std::sync::Mutex;

use iced_x86::{Decoder, DecoderOptions};
use serde_json::Value;

use crate::utils::image::Image;

struct Site {
    addr: usize,
    original: Vec<u8>,
    replace: Vec<u8>,
}

struct Patched {
    plugin: String,
    sites: Vec<Site>,
    applied: bool,
}

static PATCHED: Mutex<Vec<Patched>> = Mutex::new(Vec::new());

const PLATFORM: &str = if cfg!(windows) { "windows" } else { "linux" };

fn hex(text: &str) -> Option<(Vec<u8>, Vec<bool>)> {
    let bytes: Option<Vec<(u8, bool)>> = text
        .split_whitespace()
        .map(|byte| {
            if byte == "??" {
                Some((0, false))
            } else {
                u8::from_str_radix(byte, 16).ok().map(|byte| (byte, true))
            }
        })
        .collect();
    bytes
        .filter(|bytes| !bytes.is_empty())
        .map(|bytes| bytes.into_iter().unzip())
}

// Functions that load the find string.
fn functions(image: &Image, text: &str) -> Vec<usize> {
    image
        .find(text.as_bytes())
        .into_iter()
        .flat_map(|string| image.lea_refs(string))
        .filter_map(|lea| image.function_start(lea))
        .collect()
}

// `skip: "load"`: the code that loads a find function's address is guarded by a
// conditional branch, the last one before the load. It is rewritten so the load
// is never reached: removed when it jumps to the load, made unconditional when it
// jumps past it.
fn locate_skip(image: &Image, patch: &Value) -> Result<Site, String> {
    if patch["skip"].as_str() != Some("load") {
        return Err("skip is not \"load\"".to_owned());
    }
    let text = patch["find"].as_str().ok_or("skip needs find")?;
    let mut sites: Vec<(usize, Vec<u8>)> = Vec::new();
    for load in functions(image, text)
        .into_iter()
        .flat_map(|function| image.lea_refs(function))
    {
        let Some(start) = image.function_start(load) else {
            continue;
        };
        let Some(code) = image.read(start, load - start) else {
            continue;
        };
        let branch = Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
            .into_iter()
            .filter(|ins| {
                matches!(
                    image.read(ins.ip() as usize, 2),
                    Some([0x70..=0x7F, _] | [0x0F, 0x80..=0x8F])
                )
            })
            .last();
        let Some(branch) = branch else { continue };
        let at = branch.ip() as usize;
        let replace = if branch.near_branch_target() as usize <= load {
            vec![0x90; branch.len()]
        } else {
            match image.read(at, 2) {
                Some([0x70..=0x7F, _]) => vec![0xEB],
                Some([0x0F, 0x80..=0x8F]) => vec![0x90, 0xE9],
                _ => continue,
            }
        };
        if !sites.iter().any(|(site, _)| *site == at) {
            sites.push((at, replace));
        }
    }
    let [(addr, replace)] = &sites[..] else {
        return Err(format!("skip found {} times", sites.len()));
    };
    let original = image
        .read(*addr, replace.len())
        .ok_or("skip is outside the image")?
        .to_vec();
    Ok(Site {
        addr: *addr,
        original,
        replace: replace.clone(),
    })
}

fn locate(image: &Image, patch: &Value) -> Result<Site, String> {
    if !patch["skip"].is_null() {
        return locate_skip(image, patch);
    }
    let pattern = patch["match"][PLATFORM].as_str().ok_or("match is not a string")?;
    let (needle, mask) = hex(pattern).ok_or("match is not hex bytes")?;
    let replace = hex(patch["replace"].as_str().unwrap_or_default())
        .filter(|(_, mask)| mask.iter().all(|&known| known))
        .ok_or("replace is not hex bytes")?
        .0;
    if replace.len() > needle.len() {
        return Err("replace is longer than match".to_owned());
    }
    let mut found = image.code().ok_or("no code section")?.find_masked(&needle, &mask);
    if let Some(text) = patch["find"].as_str() {
        let functions = functions(image, text);
        // A run of four ?? is taken as a rip relative operand ending the instruction.
        found.retain(|&site| {
            image
                .function_start(site)
                .is_some_and(|function| functions.contains(&function))
                || mask
                    .windows(4)
                    .enumerate()
                    .filter(|(_, run)| run.iter().all(|&known| !known))
                    .any(|(at, _)| {
                        functions.contains(
                            &site
                                .wrapping_add(at + 4)
                                .wrapping_add(image.read_i32(site + at) as usize),
                        )
                    })
        });
    }
    let [addr] = found[..] else {
        return Err(format!("match found {} times", found.len()));
    };
    let original = image
        .read(addr, replace.len())
        .ok_or("match is outside the image")?
        .to_vec();
    Ok(Site {
        addr,
        original,
        replace,
    })
}

fn write(patched: &mut Patched, applied: bool) -> Result<(), String> {
    if patched.applied == applied {
        return Ok(());
    }
    fn bytes(site: &Site, applied: bool) -> &[u8] {
        if applied {
            &site.replace
        } else {
            &site.original
        }
    }
    for (written, site) in patched.sites.iter().enumerate() {
        // SAFETY: the site was matched in the host's code and the bytes are as long as the original.
        if unsafe { crate::utils::sys::write_code(site.addr, bytes(site, applied)) } {
            continue;
        }
        let mut restored = true;
        for earlier in patched.sites[..written].iter().rev() {
            // SAFETY: the same site, given back the bytes it held before this call.
            restored &= unsafe { crate::utils::sys::write_code(earlier.addr, bytes(earlier, !applied)) };
        }
        let rollback = if restored { "" } else { ", rollback incomplete" };
        return Err(format!("write at {:#x} failed{rollback}", site.addr));
    }
    patched.applied = applied;
    Ok(())
}

// No file I/O, so built-ins can patch from the entry point under the loader lock.
pub fn load(image: &Image, plugin: &str, patches: &[Value], enabled: bool) -> Option<String> {
    let mut all = PATCHED.lock().ok()?;
    if let Some(index) = all.iter().position(|patched| patched.plugin == plugin) {
        if let Err(err) = write(&mut all[index], false) {
            return Some(format!("{plugin}: old patches still applied, {err}"));
        }
        all.remove(index);
    }
    if patches.is_empty() {
        return None;
    }
    let mut status = Vec::new();
    let mut sites = Vec::new();
    for (index, patch) in patches
        .iter()
        .enumerate()
        .filter(|(_, patch)| !patch["skip"].is_null() || !patch["match"][PLATFORM].is_null())
    {
        match locate(image, patch) {
            Ok(site) => {
                status.push(format!("patch {index} at {:#x}", site.addr));
                sites.push(site);
            }
            Err(err) => status.push(format!("patch {index} skipped, {err}")),
        }
    }
    let mut patched = Patched {
        plugin: plugin.to_owned(),
        sites,
        applied: false,
    };
    let written = write(&mut patched, enabled);
    all.push(patched);
    match written {
        Ok(()) => (!status.is_empty()).then(|| format!("{plugin}: {}", status.join("; "))),
        Err(err) => Some(format!("{plugin}: patches not applied, {err}")),
    }
}

pub fn toggle(plugin: &str, enabled: bool) {
    let Ok(mut all) = PATCHED.lock() else { return };
    let Some(patched) = all.iter_mut().find(|patched| patched.plugin == plugin) else {
        return;
    };
    let written = write(patched, enabled);
    drop(all);
    if let Err(err) = written {
        crate::log(&format!("{plugin}: patches left as they were, {err}"));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn a_failed_write_puts_the_earlier_sites_back_and_stays_unapplied() {
        const UNMAPPED: usize = 8;
        let code = crate::utils::sys::alloc_exec(64);
        // SAFETY: memory we allocated, 64 bytes long.
        assert!(unsafe { crate::utils::sys::write_code(code, &[0x74, 0x06, 0x75, 0x02]) });
        let site = |addr: usize, original: &[u8], replace: &[u8]| super::Site {
            addr,
            original: original.to_vec(),
            replace: replace.to_vec(),
        };
        let mut patched = super::Patched {
            plugin: "Example".to_owned(),
            sites: vec![
                site(code, &[0x74, 0x06], &[0x90, 0x90]),
                site(code + 2, &[0x75], &[0xEB]),
                site(UNMAPPED, &[0x75], &[0xEB]),
            ],
            applied: false,
        };
        assert_eq!(super::write(&mut patched, true), Err("write at 0x8 failed".to_owned()));
        assert!(!patched.applied);
        // SAFETY: the four bytes written above.
        assert_eq!(
            unsafe { std::slice::from_raw_parts(code as *const u8, 4) },
            [0x74, 0x06, 0x75, 0x02]
        );

        patched.sites.pop();
        assert_eq!(super::write(&mut patched, true), Ok(()));
        // SAFETY: the same four bytes.
        assert_eq!(
            unsafe { std::slice::from_raw_parts(code as *const u8, 4) },
            [0x90, 0x90, 0xEB, 0x02]
        );
    }

    // The branch before the gate screen's load; a new branch in between would be
    // picked silently, so the sites are pinned here.
    #[test]
    #[ignore = "Maps the local Phoenix binaries."]
    fn skip_finds_the_gate_branch() {
        let patch = json!({ "find": "This app isn't available for your account", "skip": "load" });
        for (variable, rva, original, replace) in [
            ("EQUICORD_TEST_PE", 0x58d4c56, &[0x74u8, 0x06][..], &[0x90u8, 0x90][..]),
            ("EQUICORD_TEST_ELF", 0xe4714e5, &[0x75], &[0xEB]),
        ] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let site = super::locate(&image, &patch).unwrap();
            assert_eq!(
                (site.addr - image.base, &site.original[..], &site.replace[..]),
                (rva, original, replace),
                "{variable}"
            );
        }
    }
}
