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
        Image { base, size, mapped: vec![(0, size)], code: None, unwind: None }
    }

    pub fn host() -> Option<Image> {
        sys::host_image().map(|(base, size)| Image::loaded(base, size))
    }

    // `base` must start a loaded module whose headers are mapped.
    pub fn loaded(base: usize, size: usize) -> Image {
        let whole = Image::new(base, size);
        let int = |offset: usize, len: usize| {
            whole.read(base.checked_add(offset)?, len).map(|bytes| bytes.iter().rev().fold(0, |v, &b| v << 8 | b as usize))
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
            let (phoff, phentsize, phnum) = (int(0x20, 8).unwrap_or(0), int(0x36, 2).unwrap_or(0), int(0x38, 2).unwrap_or(0));
            for header in (0..phnum).map(|i| phoff + i * phentsize) {
                let (Some(kind), Some(flags), Some(vaddr), Some(memsz)) =
                    (int(header, 4), int(header + 4, 4), int(header + 0x10, 8), int(header + 0x28, 8))
                else {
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
        Image { base, size, mapped, code, unwind }
    }

    fn segments(&self) -> impl Iterator<Item = (usize, &[u8])> {
        // SAFETY: each recorded range of a loaded module is mapped.
        self.mapped.iter().map(|&(start, end)| {
            (self.base + start, unsafe { std::slice::from_raw_parts((self.base + start) as *const u8, end - start) })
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
            && self.read(start, end - start).is_some_and(|bytes| bytes.windows(needle.len()).any(|w| w == needle))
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
                if needle.iter().zip(mask).enumerate().all(|(i, (&byte, &fixed))| {
                    !fixed || haystack[offset + i] == byte
                }) {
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
            let Some(opcodes) = h.get(1..h.len().saturating_sub(6)) else { continue };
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

    pub fn function_start(&self, addr: usize) -> Option<usize> {
        let (start, len) = self.unwind?;
        let at = self.base + start;
        let int = |addr: usize, len: usize| self.read(addr, len).map(|bytes| bytes.iter().rev().fold(0, |v, &b| v << 8 | b as usize));
        let elf = self.read(self.base, 4) == Some(&b"\x7fELF"[..]);
        // .eh_frame_hdr must use the usual pcrel/udata4/datarel sdata4 encodings.
        if elf && self.read(at, 4)? != [1, 0x1b, 0x03, 0x3b] {
            return None;
        }
        let (table, stride, count) = if elf { (at + 12, 8, int(at + 8, 4)?) } else { (at, 12, len / 12) };
        let begin = |i: usize| {
            let value = int(table + i * stride, 4)?;
            Some(if elf { at.wrapping_add(value as u32 as i32 as usize) } else { self.base + value })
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
        (addr < end).then_some(function)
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
