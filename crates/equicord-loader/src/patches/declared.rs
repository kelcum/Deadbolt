use std::sync::Mutex;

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

fn locate(image: &Image, patch: &Value) -> Result<Site, String> {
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
        let functions: Vec<usize> = image
            .find(text.as_bytes())
            .into_iter()
            .flat_map(|string| image.lea_refs(string))
            .filter_map(|lea| image.function_start(lea))
            .collect();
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

fn write(patched: &mut Patched, applied: bool) {
    if patched.applied == applied {
        return;
    }
    for site in &patched.sites {
        let bytes = if applied { &site.replace } else { &site.original };
        // SAFETY: the site was matched in the host's code and the bytes are as long as the original.
        unsafe { crate::utils::sys::write_code(site.addr, bytes) };
    }
    patched.applied = applied;
}

// No file I/O, so built-ins can patch from the entry point under the loader lock.
pub fn load(image: &Image, plugin: &str, patches: &[Value], enabled: bool) -> Option<String> {
    let mut all = PATCHED.lock().ok()?;
    if let Some(index) = all.iter().position(|patched| patched.plugin == plugin) {
        write(&mut all[index], false);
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
        .filter(|(_, patch)| !patch["match"][PLATFORM].is_null())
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
    write(&mut patched, enabled);
    all.push(patched);
    (!status.is_empty()).then(|| format!("{plugin}: {}", status.join("; ")))
}

pub fn toggle(plugin: &str, enabled: bool) {
    if let Ok(mut all) = PATCHED.lock() {
        if let Some(patched) = all.iter_mut().find(|patched| patched.plugin == plugin) {
            write(patched, enabled);
        }
    }
}
