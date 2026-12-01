use iced_x86::{Code, Decoder, DecoderOptions};

use crate::utils::sys;

pub struct Image {
    pub base: usize,
    pub size: usize,
    mapped: Vec<(usize, usize)>,
    code: Option<(usize, usize)>,
    unwind: Option<(usize, usize)>,
}

impl Image {
    pub fn new(base: usize, size: usize) -> Image {
        Image {
            base,
            size,
            mapped: vec![(0, size)],
            code: None,
            unwind: None,
        }
    }

    pub fn host() -> Option<Image> {
        sys::host_image().map(|(base, size)| Image::loaded(base, size))
    }

    // `base` must start a loaded module whose headers are mapped.
    pub fn loaded(base: usize, size: usize) -> Image {
        let whole = Image::new(base, size);
        let int = |offset: usize, len: usize| {
            whole
                .read(base.checked_add(offset)?, len)
                .map(|bytes| bytes.iter().rev().fold(0, |v, &b| v << 8 | b as usize))
        };
        let mut mapped = vec![(0, size)];
        let mut code = None;
        let mut unwind = None;
        if let Some(pe) = int(0x3c, 4).filter(|&pe| whole.read(base + pe, 4) == Some(&b"PE\0\0"[..])) {
            code = int(pe + 0x2c, 4)
                .zip(int(pe + 0x1c, 4))
                .map(|(start, len)| (start, start + len))
                .filter(|&(_, end)| end <= size);
            unwind = int(pe + 0xa0, 4).zip(int(pe + 0xa4, 4));
        } else if whole.read(base, 4) == Some(&b"\x7fELF"[..]) {
            const PT_LOAD: usize = 1;
            const PT_GNU_EH_FRAME: usize = 0x6474e550;
            const PF_X: usize = 1;
            mapped.clear();
            let (phoff, phentsize, phnum) = (
                int(0x20, 8).unwrap_or(0),
                int(0x36, 2).unwrap_or(0),
                int(0x38, 2).unwrap_or(0),
            );
            for header in (0..phnum).map(|i| phoff + i * phentsize) {
                let (Some(kind), Some(flags), Some(vaddr), Some(memsz)) = (
                    int(header, 4),
                    int(header + 4, 4),
                    int(header + 0x10, 8),
                    int(header + 0x28, 8),
                ) else {
                    continue;
                };
                if kind == PT_GNU_EH_FRAME {
                    unwind = Some((vaddr, memsz));
                }
                if kind != PT_LOAD {
                    continue;
                }
                let (start, end) = (vaddr & !0xfff, ((vaddr + memsz + 0xfff) & !0xfff).min(size));
                match mapped.last_mut() {
                    Some((_, last)) if *last >= start => *last = end.max(*last),
                    _ => mapped.push((start, end)),
                }
                if flags & PF_X != 0 && code.is_none() {
                    code = Some((vaddr, vaddr + memsz));
                }
            }
        }
        Image {
            base,
            size,
            mapped,
            code,
            unwind,
        }
    }

    fn segments(&self) -> impl Iterator<Item = (usize, &[u8])> {
        // SAFETY: each recorded range of a loaded module is mapped.
        self.mapped.iter().map(|&(start, end)| {
            (self.base + start, unsafe {
                std::slice::from_raw_parts((self.base + start) as *const u8, end - start)
            })
        })
    }

    pub fn read(&self, addr: usize, len: usize) -> Option<&[u8]> {
        let end = addr.checked_add(len)?;
        self.segments()
            .find(|&(start, bytes)| start <= addr && end <= start + bytes.len())
            .map(|(start, bytes)| &bytes[addr - start..end - start])
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn find(&self, needle: &[u8]) -> Vec<usize> {
        let mut out = Vec::new();
        if needle.is_empty() {
            return out;
        }
        let finder = memchr::memmem::Finder::new(needle);
        for (base, haystack) in self.segments() {
            let mut start = 0;
            while let Some(offset) = finder.find(&haystack[start..]) {
                let offset = start + offset;
                out.push(base + offset);
                start = offset + 1;
            }
        }
        out
    }

    pub fn contains_in(&self, start: usize, end: usize, needle: &[u8]) -> bool {
        !needle.is_empty()
            && start <= end
            && self
                .read(start, end - start)
                .is_some_and(|bytes| bytes.windows(needle.len()).any(|w| w == needle))
    }

    // A false in `mask` makes that position a wildcard.
    pub fn find_masked(&self, needle: &[u8], mask: &[bool]) -> Vec<usize> {
        let mut out = Vec::new();
        if needle.is_empty() || needle.len() != mask.len() {
            return out;
        }
        let mut anchor = 0..0;
        let mut start = 0;
        for (end, &fixed) in mask.iter().chain(std::iter::once(&false)).enumerate() {
            if !fixed {
                if end - start > anchor.len() {
                    anchor = start..end;
                }
                start = end + 1;
            }
        }
        for (base, haystack) in self.segments() {
            if needle.len() > haystack.len() {
                continue;
            }
            let candidates = haystack.len() - needle.len() + 1;
            if anchor.is_empty() {
                out.extend((0..candidates).map(|offset| base + offset));
                continue;
            }

            let search = &haystack[anchor.start..candidates + anchor.end - 1];
            let finder = memchr::memmem::Finder::new(&needle[anchor.clone()]);
            let mut start = 0;
            while let Some(offset) = finder.find(&search[start..]) {
                let offset = start + offset;
                if needle
                    .iter()
                    .zip(mask)
                    .enumerate()
                    .all(|(i, (&byte, &fixed))| !fixed || haystack[offset + i] == byte)
                {
                    out.push(base + offset);
                }
                start = offset + 1;
            }
        }
        out
    }

    pub fn code(&self) -> Option<Self> {
        let (start, end) = self.code?;
        Some(Self::new(self.base + start, end - start))
    }

    // Every `lea reg, [rip + disp]` whose effective address is `target`.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn lea_refs(&self, target: usize) -> Vec<usize> {
        let code = self.code();
        let image = code.as_ref().unwrap_or(self);
        let mut out = Vec::new();
        for (base, h) in image.segments() {
            let Some(opcodes) = h.get(1..h.len().saturating_sub(6)) else {
                continue;
            };
            for i in memchr::memchr_iter(0x8D, opcodes) {
                if (h[i] == 0x48 || h[i] == 0x4C) && h[i + 2] & 0xC7 == 0x05 {
                    let rel = i32::from_le_bytes([h[i + 3], h[i + 4], h[i + 5], h[i + 6]]);
                    if (base + i).wrapping_add(7).wrapping_add(rel as usize) == target {
                        out.push(base + i);
                    }
                }
            }
        }
        out
    }

    #[allow(dead_code)]
    pub fn call_refs(&self, target: usize) -> Vec<usize> {
        let code = self.code();
        let image = code.as_ref().unwrap_or(self);
        let mut out = Vec::new();
        for (base, h) in image.segments() {
            let Some(opcodes) = h.get(..h.len().saturating_sub(4)) else {
                continue;
            };
            for i in memchr::memchr2_iter(0xE8, 0xE9, opcodes) {
                let rel = i32::from_le_bytes([h[i + 1], h[i + 2], h[i + 3], h[i + 4]]);
                if (base + i).wrapping_add(5).wrapping_add(rel as usize) == target {
                    out.push(base + i);
                }
            }
        }
        out
    }

    #[allow(dead_code)]
    pub fn calls_in(&self, start: usize, end: usize) -> Vec<(usize, usize)> {
        let Some(bytes) = end.checked_sub(start).and_then(|len| self.read(start, len)) else {
            return Vec::new();
        };
        Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
            .into_iter()
            .filter(|ins| matches!(ins.code(), Code::Call_rel32_64 | Code::Jmp_rel32_64))
            .map(|ins| (ins.ip() as usize, ins.near_branch_target() as usize))
            .collect()
    }

    #[allow(dead_code)]
    pub fn pointer_refs(&self, target: usize) -> Vec<usize> {
        let code = self.code.map(|(start, end)| self.base + start..self.base + end);
        self.find(&target.to_le_bytes())
            .into_iter()
            .filter(|&at| at % 8 == 0 && !code.as_ref().is_some_and(|code| code.contains(&at)))
            .collect()
    }

    // `core::panic::Location` structs whose file path ends with `file`.
    #[allow(dead_code)]
    pub fn location(&self, file: &[u8], line: u32, col: u32) -> Vec<usize> {
        let ends: Vec<usize> = self.find(file).into_iter().map(|at| at + file.len()).collect();
        let code = self.code.map(|(start, end)| self.base + start..self.base + end);
        let int = |addr: usize| {
            self.read(addr, 8)
                .map(|bytes| usize::from_le_bytes(bytes.try_into().unwrap()))
        };
        self.find(&[line.to_le_bytes(), col.to_le_bytes()].concat())
            .into_iter()
            .filter_map(|at| at.checked_sub(16))
            .filter(|&at| at % 8 == 0 && !code.as_ref().is_some_and(|code| code.contains(&at)))
            .filter(|&at| {
                int(at)
                    .zip(int(at + 8))
                    .is_some_and(|(ptr, len)| len >= file.len() && ends.contains(&ptr.wrapping_add(len)))
            })
            .collect()
    }

    pub fn function_start(&self, addr: usize) -> Option<usize> {
        self.function_bounds(addr).map(|(start, _)| start)
    }

    pub fn function_bounds(&self, addr: usize) -> Option<(usize, usize)> {
        let (start, len) = self.unwind?;
        let at = self.base + start;
        let int = |addr: usize, len: usize| {
            self.read(addr, len)
                .map(|bytes| bytes.iter().rev().fold(0, |v, &b| v << 8 | b as usize))
        };
        let elf = self.read(self.base, 4) == Some(&b"\x7fELF"[..]);
        // .eh_frame_hdr must use the usual pcrel/udata4/datarel sdata4 encodings.
        if elf && self.read(at, 4)? != [1, 0x1b, 0x03, 0x3b] {
            return None;
        }
        let (table, stride, count) = if elf {
            (at + 12, 8, int(at + 8, 4)?)
        } else {
            (at, 12, len / 12)
        };
        let begin = |i: usize| {
            let value = int(table + i * stride, 4)?;
            Some(if elf {
                at.wrapping_add(value as u32 as i32 as usize)
            } else {
                self.base + value
            })
        };
        let (mut low, mut high) = (0, count);
        while low < high {
            let middle = (low + high) / 2;
            if begin(middle)? <= addr {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        let index = low.checked_sub(1)?;
        let function = begin(index)?;
        let end = if elf {
            let fde = at.wrapping_add(int(table + index * 8 + 4, 4)? as u32 as i32 as usize);
            let pc = (fde + 8).wrapping_add(int(fde + 8, 4)? as u32 as i32 as usize);
            (pc == function).then_some(function + int(fde + 12, 4)?)?
        } else {
            self.base + int(table + index * 12 + 4, 4)?
        };
        (addr < end).then_some((function, end))
    }

    pub fn read_i32(&self, addr: usize) -> i32 {
        // SAFETY: callers pass an address within this mapped image.
        unsafe { std::ptr::read_unaligned(addr as *const i32) }
    }

    /// # Safety
    ///
    /// `addr..addr + bytes.len()` must be this image's code and stay valid code.
    pub unsafe fn write(&self, addr: usize, bytes: &[u8]) -> bool {
        sys::write_code(addr, bytes)
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::Image;
    use std::io::{Read, Seek, SeekFrom};

    pub fn load(variable: &str) -> Option<(Vec<u64>, Image)> {
        let Ok(path) = std::env::var(variable) else {
            println!("{variable} is not set, skipping");
            return None;
        };
        let mut file = std::fs::File::open(path).unwrap();
        let mut head = vec![0u8; 0x1000];
        file.read_exact(&mut head).unwrap();
        let int =
            |bytes: &[u8], at: usize, len: usize| bytes[at..at + len].iter().rev().fold(0, |v, &b| v << 8 | b as usize);
        let (mut pieces, mut dynamic, mut relocs, mut size) = (Vec::new(), None, None, 0);
        if head.starts_with(b"MZ") {
            let pe = int(&head, 0x3c, 4);
            size = int(&head, pe + 0x50, 4);
            relocs = Some((
                int(&head, pe + 0x30, 8),
                int(&head, pe + 0xb0, 4),
                int(&head, pe + 0xb4, 4),
            ));
            pieces.push((0, 0, int(&head, pe + 0x54, 4)));
            let sections = pe + 0x18 + int(&head, pe + 0x14, 2);
            for section in (0..int(&head, pe + 6, 2)).map(|i| sections + i * 40) {
                let len = int(&head, section + 16, 4).min(int(&head, section + 8, 4));
                pieces.push((int(&head, section + 20, 4), int(&head, section + 12, 4), len));
            }
        } else {
            for header in (0..int(&head, 0x38, 2)).map(|i| int(&head, 0x20, 8) + i * 56) {
                let vaddr = int(&head, header + 0x10, 8);
                match int(&head, header, 4) {
                    1 => {
                        pieces.push((int(&head, header + 8, 8), vaddr, int(&head, header + 0x20, 8)));
                        size = size.max(vaddr + int(&head, header + 0x28, 8));
                    }
                    2 => dynamic = Some((vaddr, int(&head, header + 0x28, 8))),
                    _ => {}
                }
            }
        }
        let mut memory = vec![0u64; size.div_ceil(8)];
        // SAFETY: the allocation holds at least `size` bytes.
        let bytes = unsafe { std::slice::from_raw_parts_mut(memory.as_mut_ptr().cast::<u8>(), size) };
        for (offset, rva, len) in pieces {
            file.seek(SeekFrom::Start(offset as u64)).unwrap();
            file.read_exact(&mut bytes[rva..rva + len]).unwrap();
        }
        let base = bytes.as_ptr() as usize;
        if let Some((preferred, mut block, end)) = relocs.map(|(preferred, at, len)| (preferred, at, at + len)) {
            while block < end {
                let (page, next) = (int(bytes, block, 4), block + int(bytes, block + 4, 4));
                for entry in (block + 8..next).step_by(2) {
                    let (kind, offset) = (int(bytes, entry, 2) >> 12, page + (int(bytes, entry, 2) & 0xfff));
                    if kind != 10 {
                        continue;
                    }
                    let value = int(bytes, offset, 8).wrapping_sub(preferred).wrapping_add(base);
                    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
                }
                block = next;
            }
        }
        if let Some((at, len)) = dynamic {
            let tag = |bytes: &[u8], wanted: usize| {
                (at..at + len)
                    .step_by(16)
                    .find(|&entry| int(bytes, entry, 8) == wanted)
                    .map(|entry| int(bytes, entry + 8, 8))
            };
            let (rela, rela_size) = (tag(bytes, 7).unwrap(), tag(bytes, 8).unwrap());
            for entry in (rela..rela + rela_size).step_by(24) {
                if int(bytes, entry + 8, 4) == 8 {
                    let (offset, value) = (int(bytes, entry, 8), base.wrapping_add(int(bytes, entry + 16, 8)));
                    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
                }
            }
        }
        Some((memory, Image::loaded(base, size)))
    }
}

#[cfg(test)]
mod tests {
    use super::testing::load;

    #[test]
    fn locates_typing_entry_through_its_location() {
        for (variable, expected) in [
            ("EQUICORD_TEST_PE", Some([0x15ffbcb8, 0x706172b, 0x7061400])),
            ("EQUICORD_TEST_ELF", None),
        ] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let locations = image.location(b"typing.rs", 81, 14);
            assert_eq!(locations.len(), 1);
            let refs = image.lea_refs(locations[0]);
            assert_eq!(refs.len(), 1);
            let (start, end) = image.function_bounds(refs[0]).unwrap();
            let found = [locations[0], refs[0], start].map(|addr| addr - image.base);
            println!("{variable}: location, lea, function {found:x?}");
            if let Some(expected) = expected {
                assert_eq!(found, expected);
            }
            let file = usize::from_le_bytes(image.read(locations[0], 8).unwrap().try_into().unwrap());
            assert!(image.pointer_refs(file).contains(&locations[0]));
            let &(site, target) = image
                .calls_in(start, end)
                .iter()
                .find(|&&(site, _)| site > refs[0])
                .unwrap();
            assert!(image.call_refs(target).contains(&site));
        }
    }
}
