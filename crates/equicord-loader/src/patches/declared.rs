use std::sync::Mutex;

use iced_x86::{FlowControl, Instruction, Mnemonic, OpKind};
use serde_json::Value;

use crate::utils::image::Image;

struct Site {
    addr: usize,
    original: Vec<u8>,
    replace: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Bytes {
    Original,
    Replaced,
}

impl Bytes {
    fn wanted(enabled: bool) -> Bytes {
        match enabled {
            true => Bytes::Replaced,
            false => Bytes::Original,
        }
    }
}

impl Site {
    fn bytes(&self, which: Bytes) -> &[u8] {
        match which {
            Bytes::Original => &self.original,
            Bytes::Replaced => &self.replace,
        }
    }

    fn span(&self) -> Span {
        Span {
            addr: self.addr,
            len: self.replace.len(),
        }
    }
}

struct Patched {
    plugin: String,
    sites: Vec<Site>,
    written: Bytes,
}

static PATCHED: Mutex<Vec<Patched>> = Mutex::new(Vec::new());

const PLATFORM: &str = if cfg!(windows) { "windows" } else { "linux" };
// A match needs this many fixed bytes in a row. With fewer, close to every
// address in the code is a candidate.
const FIXED_RUN: usize = 4;

#[derive(Clone, Copy)]
struct Span {
    addr: usize,
    len: usize,
}

impl Span {
    fn overlaps(self, other: Span) -> bool {
        self.addr < other.addr + other.len && other.addr < self.addr + self.len
    }
}

fn anchored(mask: &[bool]) -> bool {
    mask.split(|&fixed| !fixed).any(|run| run.len() >= FIXED_RUN)
}

// The plugin that declares a patch over part of this stretch, applied or not.
// A plugin that is off still holds its site, its restore would undo the other's bytes.
// Returned with the address of that patch.
fn owner(all: &[Patched], span: Span) -> Option<(&str, usize)> {
    all.iter().find_map(|patched| {
        patched
            .sites
            .iter()
            .find(|site| span.overlaps(site.span()))
            .map(|site| (patched.plugin.as_str(), site.addr))
    })
}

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
        .string_refs(text.as_bytes())
        .into_iter()
        .filter_map(|lea| image.function_start(lea))
        .collect()
}

// `skip: "load"`: the code that loads a find function's address is guarded by a
// conditional branch, the last one before the load. It is rewritten so the load
// is never reached: removed when it jumps to the load, made unconditional when it
// jumps past it. The branch is picked by reading the code before the load, so a
// patch of another plugin in that code is refused, it has changed what is read.
fn locate_skip(image: &Image, text: &str, taken: &[Span]) -> Result<Site, String> {
    let mut sites: Vec<(usize, Vec<u8>)> = Vec::new();
    for load in functions(image, text)
        .into_iter()
        .flat_map(|function| image.lea_refs(function))
    {
        let Some(start) = image.function_start(load) else {
            continue;
        };
        let Some(code) = image.decoder(start, load - start) else {
            continue;
        };
        let read = Span {
            addr: start,
            len: load - start,
        };
        if let Some(&Span { addr, .. }) = taken.iter().find(|span| span.overlaps(read)) {
            return Err(format!("another plugin declares a patch in this code at {addr:#x}"));
        }
        let branch = code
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
    let site = Site {
        addr: *addr,
        original,
        replace: replace.clone(),
    };
    guards_the_load(image, text, &site).map_err(|why| format!("skip refused, {why}"))?;
    Ok(site)
}

fn guards_the_load(image: &Image, text: &str, site: &Site) -> Result<(), String> {
    let start = image
        .function_start(site.addr)
        .ok_or("the site is outside every function")?;
    let mut loads: Vec<usize> = functions(image, text)
        .into_iter()
        .flat_map(|function| image.lea_refs(function))
        .filter(|&load| image.function_start(load) == Some(start))
        .collect();
    loads.sort_unstable();
    loads.dedup();
    if let Some(earlier) = loads.iter().find(|&&load| load < site.addr) {
        return Err(format!("a load at {earlier:#x} sits before the site"));
    }
    let [load] = loads[..] else {
        return Err(format!("{} loads follow the site in its function", loads.len()));
    };
    let instructions = image
        .instructions(site.addr, load - site.addr)
        .ok_or("the code before the load is unreadable")?;
    let branch = instructions[0];
    if !branch.is_jcc_short_or_near() {
        return Err("the site is not a conditional branch".to_owned());
    }
    if instructions[1..].iter().any(Instruction::is_jcc_short_or_near) {
        return Err("another conditional branch sits between the site and the load".to_owned());
    }
    let (_, end) = image
        .function_bounds(site.addr)
        .ok_or("the site is outside every function")?;
    let whole = image
        .instructions(start, end - start)
        .ok_or("the function is unreadable")?;
    let load_end = whole
        .iter()
        .find(|ins| ins.ip() as usize == load)
        .map(|ins| ins.next_ip() as usize)
        .ok_or("the load does not decode from the function start")?;
    if let Some(indirect) = whole
        .iter()
        .find(|ins| ins.flow_control() == FlowControl::IndirectBranch)
    {
        return Err(format!(
            "the function jumps through a register or memory at {:#x}",
            indirect.ip()
        ));
    }
    if let Some(other) = whole.iter().find(|ins| {
        ins.ip() as usize != site.addr
            && ins.op0_kind() == OpKind::NearBranch64
            && ins.mnemonic() != Mnemonic::Call
            && (site.addr + 1..=load_end).contains(&(ins.near_branch_target() as usize))
    }) {
        return Err(format!(
            "the branch at {:#x} also lands between the site and the load",
            other.ip()
        ));
    }
    let target = branch.near_branch_target() as usize;
    let after = site.addr + branch.len();
    let short = branch.len() == 2;
    match &site.replace[..] {
        nops if nops.iter().all(|&byte| byte == 0x90) && nops.len() == branch.len() => {
            if !(after < target && target <= load) {
                return Err(format!(
                    "the branch to {target:#x} does not jump toward the load at {load:#x}"
                ));
            }
            let leaves = instructions.iter().any(|ins| {
                (after..target).contains(&(ins.ip() as usize))
                    && match ins.flow_control() {
                        FlowControl::Return => true,
                        FlowControl::UnconditionalBranch => {
                            !(site.addr..=load).contains(&(ins.near_branch_target() as usize))
                        }
                        _ => false,
                    }
            });
            if leaves {
                Ok(())
            } else {
                Err("the code the removed branch falls into does not leave before the load".to_owned())
            }
        }
        [0xEB] if short && target > load => Ok(()),
        [0x90, 0xE9] if !short && target > load => Ok(()),
        replace => Err(format!(
            "{replace:02X?} does not turn the branch to {target:#x} into a jump past the load at {load:#x}"
        )),
    }
}

enum Declared<'a> {
    SkipLoad { find: &'a str },
    Match(Pattern<'a>),
    OtherPlatform,
}

struct Pattern<'a> {
    needle: Vec<u8>,
    mask: Vec<bool>,
    replace: Vec<u8>,
    find: Option<&'a str>,
}

fn parse(patch: &Value) -> Result<Declared<'_>, String> {
    if !patch["skip"].is_null() {
        if patch["skip"].as_str() != Some("load") {
            return Err("skip is not \"load\"".to_owned());
        }
        let find = patch["find"].as_str().ok_or("skip needs find")?;
        return Ok(Declared::SkipLoad { find });
    }
    let pattern = &patch["match"][PLATFORM];
    if pattern.is_null() {
        return Ok(Declared::OtherPlatform);
    }
    let pattern = pattern.as_str().ok_or("match is not a string")?;
    let (needle, mask) = hex(pattern).ok_or("match is not hex bytes")?;
    if !anchored(&mask) {
        return Err(format!("match needs {FIXED_RUN} fixed bytes in a row"));
    }
    let replace = hex(patch["replace"].as_str().unwrap_or_default())
        .filter(|(_, mask)| mask.iter().all(|&known| known))
        .ok_or("replace is not hex bytes")?
        .0;
    if replace.len() > needle.len() {
        return Err("replace is longer than match".to_owned());
    }
    Ok(Declared::Match(Pattern {
        needle,
        mask,
        replace,
        find: patch["find"].as_str(),
    }))
}

fn locate_match(image: &Image, pattern: Pattern) -> Result<Site, String> {
    let mut found = image
        .code()
        .ok_or("no code section")?
        .find_masked(&pattern.needle, &pattern.mask);
    if let Some(text) = pattern.find {
        let functions = functions(image, text);
        // A run of four ?? is taken as a rip relative operand ending the instruction.
        found.retain(|&site| {
            image
                .function_start(site)
                .is_some_and(|function| functions.contains(&function))
                || pattern
                    .mask
                    .windows(4)
                    .enumerate()
                    .filter(|(_, run)| run.iter().all(|&known| !known))
                    .any(|(at, _)| {
                        image.read_i32(site + at).is_some_and(|rel| {
                            functions.contains(&site.wrapping_add(at + 4).wrapping_add(rel as usize))
                        })
                    })
        });
    }
    let [addr] = found[..] else {
        return Err(format!("match found {} times", found.len()));
    };
    let original = image
        .read(addr, pattern.replace.len())
        .ok_or("match is outside the image")?
        .to_vec();
    Ok(Site {
        addr,
        original,
        replace: pattern.replace,
    })
}

fn write(patched: &mut Patched, to: Bytes) -> Result<(), String> {
    if patched.written == to {
        return Ok(());
    }
    for (written, site) in patched.sites.iter().enumerate() {
        // SAFETY: the site was matched in the host's code and the bytes are as long as the original.
        if unsafe { crate::utils::sys::write_code(site.addr, site.bytes(to)) } {
            continue;
        }
        let mut restored = true;
        for earlier in patched.sites[..written].iter().rev() {
            // SAFETY: the same site, given back the bytes it held before this call.
            restored &= unsafe { crate::utils::sys::write_code(earlier.addr, earlier.bytes(patched.written)) };
        }
        let rollback = if restored { "" } else { ", rollback incomplete" };
        return Err(format!("write at {:#x} failed{rollback}", site.addr));
    }
    patched.written = to;
    Ok(())
}

// No file I/O, so built-ins can patch from the entry point under the loader lock.
pub fn load(image: &Image, plugin: &str, patches: &[Value], enabled: bool) -> Option<String> {
    let mut all = PATCHED.lock().ok()?;
    if let Some(index) = all.iter().position(|patched| patched.plugin == plugin) {
        if let Err(err) = write(&mut all[index], Bytes::Original) {
            return Some(format!("{plugin}: old patches still applied, {err}"));
        }
        all.remove(index);
    }
    if patches.is_empty() {
        return None;
    }
    let taken: Vec<Span> = all.iter().flat_map(|patched| &patched.sites).map(Site::span).collect();
    let mut status = Vec::new();
    let mut sites = Vec::new();
    for (index, patch) in patches.iter().enumerate() {
        let located = match parse(patch) {
            Ok(Declared::SkipLoad { find }) => locate_skip(image, find, &taken),
            Ok(Declared::Match(pattern)) => locate_match(image, pattern),
            Ok(Declared::OtherPlatform) => continue,
            Err(err) => Err(err),
        };
        match located {
            Ok(site) => match owner(&all, site.span()) {
                Some((other, at)) => {
                    status.push(format!("patch {index} skipped, {other} declares a patch at {at:#x}"));
                }
                None => {
                    status.push(format!("patch {index} at {:#x}", site.addr));
                    sites.push(site);
                }
            },
            Err(err) => status.push(format!("patch {index} skipped, {err}")),
        }
    }
    let mut patched = Patched {
        plugin: plugin.to_owned(),
        sites,
        written: Bytes::Original,
    };
    let written = write(&mut patched, Bytes::wanted(enabled));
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
    let written = write(patched, Bytes::wanted(enabled));
    drop(all);
    if let Err(err) = written {
        crate::log(&format!("{plugin}: patches left as they were, {err}"));
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{anchored, guards_the_load, hex, locate_skip, owner, parse, Bytes, Patched, Site, Span};
    use crate::utils::pins::{Byte, Pins};

    #[test]
    fn a_match_without_a_run_of_fixed_bytes_is_refused_before_any_search() {
        for weak in ["??", "E8 ?? ?? ?? ??", "48 8B ?? 05 ?? 90 90 90"] {
            let patch = json!({ "match": { "windows": weak, "linux": weak }, "replace": "90" });
            let refused = parse(&patch).err().unwrap();
            assert_eq!(refused, "match needs 4 fixed bytes in a row", "{weak}");
            assert_eq!(
                super::load(&crate::utils::image::Image::new(0, 0), "Weak", &[patch], false),
                Some("Weak: patch 0 skipped, match needs 4 fixed bytes in a row".to_owned()),
                "{weak}"
            );
        }
    }

    #[test]
    fn four_fixed_bytes_in_a_row_anchor_a_match() {
        let mask = |text| hex(text).unwrap().1;
        assert!(anchored(&mask("?? 48 8B 05 90 ??")));
        assert!(anchored(&mask("48 8B 05 90")));
        assert!(!anchored(&mask("48 8B 05 ?? 90 90 90")));
    }

    #[test]
    fn a_stretch_another_plugin_patches_has_an_owner() {
        let site = |addr, len| Site {
            addr,
            original: vec![0x74; len],
            replace: vec![0x90; len],
        };
        let all = [
            Patched {
                plugin: "First".to_owned(),
                sites: vec![site(0x1000, 2)],
                written: Bytes::Replaced,
            },
            Patched {
                plugin: "Second".to_owned(),
                sites: vec![site(0x2000, 5), site(0x3000, 1)],
                written: Bytes::Original,
            },
        ];
        let span = |addr, len| Span { addr, len };
        assert_eq!(owner(&all, span(0x1000, 2)), Some(("First", 0x1000)));
        assert_eq!(owner(&all, span(0x1001, 4)), Some(("First", 0x1000)));
        assert_eq!(owner(&all, span(0x0ffe, 2)), None);
        assert_eq!(owner(&all, span(0x1002, 6)), None);
        assert_eq!(owner(&all, span(0x2004, 1)), Some(("Second", 0x2000)));
        assert_eq!(owner(&all, span(0x2fff, 2)), Some(("Second", 0x3000)));
    }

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
            written: Bytes::Original,
        };
        assert_eq!(
            super::write(&mut patched, Bytes::Replaced),
            Err("write at 0x8 failed".to_owned())
        );
        assert_eq!(patched.written, Bytes::Original);
        // SAFETY: the four bytes written above.
        assert_eq!(
            unsafe { std::slice::from_raw_parts(code as *const u8, 4) },
            [0x74, 0x06, 0x75, 0x02]
        );

        patched.sites.pop();
        assert_eq!(super::write(&mut patched, Bytes::Replaced), Ok(()));
        // SAFETY: the same four bytes.
        assert_eq!(
            unsafe { std::slice::from_raw_parts(code as *const u8, 4) },
            [0x90, 0x90, 0xEB, 0x02]
        );
    }

    // The branch before the gate screen's load; a new branch in between would be
    // picked silently, so the sites are pinned here.
    #[test]
    fn skip_finds_the_gate_branch() {
        let patch = json!({ "find": "This client is only available for select users", "skip": "load" });
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let find = patch["find"].as_str().unwrap();
            let site = locate_skip(&image, find, &[]).unwrap();
            assert_eq!(site.original.len(), site.replace.len(), "{variable}");
            let wrong = Site {
                addr: site.addr,
                original: site.original.clone(),
                replace: vec![0xCC; site.replace.len()],
            };
            let refused = guards_the_load(&image, find, &wrong).unwrap_err();
            assert!(refused.contains("does not turn the branch"), "{variable}: {refused}");
            let mut pins = Pins::open(&image, "declared.gate_skip");
            pins.address("site", site.addr);
            pins.list("original", site.original.iter().copied().map(Byte));
            pins.list("replace", site.replace.iter().copied().map(Byte));
            drop(pins);

            let taken = [site.span()];
            let refused = locate_skip(&image, find, &taken).err().unwrap();
            let at = format!("{:#x}", site.addr);
            assert_eq!(
                refused,
                format!("another plugin declares a patch in this code at {at}"),
                "{variable}"
            );

            let bytes: Vec<String> = image
                .read(site.addr - 1, 16)
                .unwrap()
                .iter()
                .map(|byte| format!("{byte:02X}"))
                .collect();
            let same = json!({ "match": { "windows": bytes.join(" "), "linux": bytes.join(" ") }, "replace": "90 90" });
            let load =
                |plugin, patch: &serde_json::Value| super::load(&image, plugin, std::slice::from_ref(patch), false);
            assert_eq!(
                load("TestGateFirst", &patch).unwrap(),
                format!("TestGateFirst: patch 0 at {at}")
            );
            assert_eq!(
                load("TestGateSecond", &patch).unwrap(),
                format!("TestGateSecond: patch 0 skipped, another plugin declares a patch in this code at {at}")
            );
            assert_eq!(
                load("TestGateThird", &same).unwrap(),
                format!("TestGateThird: patch 0 skipped, TestGateFirst declares a patch at {at}")
            );
            for plugin in ["TestGateFirst", "TestGateSecond", "TestGateThird"] {
                assert!(super::load(&image, plugin, &[], false).is_none());
            }
        }
    }
}
