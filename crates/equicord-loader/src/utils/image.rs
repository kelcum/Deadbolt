use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use iced_x86::{Code, Decoder, DecoderOptions};

use crate::utils::arm64::{self, Ins};
use crate::utils::sys;

pub struct Image {
    pub base: usize,
    pub size: usize,
    mapped: Vec<(usize, usize)>,
    literals: Vec<(usize, usize)>,
    code: Option<(usize, usize)>,
    unwind: Option<(usize, usize)>,
    pub arm64: bool,
    index: Arc<Index>,
}

#[derive(Default)]
struct Index {
    calls: OnceLock<Vec<u64>>,
    loads: OnceLock<Vec<u64>>,
    functions: OnceLock<Vec<u32>>,
}

static INDEXES: Mutex<Vec<(usize, usize, Weak<Index>)>> = Mutex::new(Vec::new());

impl Image {
    pub fn new(base: usize, size: usize) -> Image {
        Image {
            base,
            size,
            mapped: vec![(0, size)],
            literals: vec![(0, size)],
            code: None,
            unwind: None,
            arm64: false,
            index: Arc::default(),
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
        let mut sections = Vec::new();
        let mut code = None;
        let mut unwind = None;
        let mut arm64 = false;
        if let Some(pe) = int(0x3c, 4).filter(|&pe| whole.read(base + pe, 4) == Some(&b"PE\0\0"[..])) {
            code = int(pe + 0x2c, 4)
                .zip(int(pe + 0x1c, 4))
                .map(|(start, len)| (start, start + len))
                .filter(|&(_, end)| end <= size);
            unwind = int(pe + 0xa0, 4).zip(int(pe + 0xa4, 4));
            const MEM_EXECUTE: usize = 0x2000_0000;
            const NEVER_LITERALS: [&[u8; 8]; 4] = [b".pdata\0\0", b".xdata\0\0", b".reloc\0\0", b".rsrc\0\0\0"];
            let table = pe + 0x18 + int(pe + 0x14, 2).unwrap_or(0);
            for header in (0..int(pe + 6, 2).unwrap_or(0)).map(|i| table + i * 40) {
                let (Some(name), Some(len), Some(start), Some(flags)) = (
                    whole.read(base + header, 8),
                    int(header + 8, 4),
                    int(header + 12, 4),
                    int(header + 36, 4),
                ) else {
                    break;
                };
                let end = start.saturating_add(len).min(size);
                if flags & MEM_EXECUTE == 0 && start < end && !NEVER_LITERALS.iter().any(|skip| name == &skip[..]) {
                    sections.push((start, end));
                }
            }
        } else if whole.read(base, 4) == Some(&b"\x7fELF"[..]) {
            const PT_LOAD: usize = 1;
            const PT_GNU_EH_FRAME: usize = 0x6474e550;
            const PF_X: usize = 1;
            mapped.clear();
            arm64 = int(0x12, 2) == Some(0xb7);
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
            sections.clone_from(&mapped);
        } else if int(0, 4) == Some(0xfeedfacf) {
            const LC_SEGMENT_64: usize = 0x19;
            const LC_FUNCTION_STARTS: usize = 0x26;
            mapped.clear();
            arm64 = int(4, 4) == Some(0x0100000c);
            let (mut text, mut files, mut starts, mut header) = (None, Vec::new(), None, 0x20);
            for _ in 0..int(0x10, 4).unwrap_or(0) {
                let (Some(kind), Some(len)) = (int(header, 4), int(header + 4, 4)) else {
                    break;
                };
                if kind == LC_FUNCTION_STARTS {
                    starts = int(header + 8, 4).zip(int(header + 12, 4));
                }
                if kind == LC_SEGMENT_64 && whole.read(base + header + 8, 16) != Some(b"__PAGEZERO\0\0\0\0\0\0") {
                    let (Some(vaddr), Some(memsz), Some(offset), Some(filesz), Some(sections)) = (
                        int(header + 0x18, 8),
                        int(header + 0x20, 8),
                        int(header + 0x28, 8),
                        int(header + 0x30, 8),
                        int(header + 0x40, 4),
                    ) else {
                        break;
                    };
                    let rva = vaddr - *text.get_or_insert(vaddr);
                    let end = (rva + memsz).min(size);
                    match mapped.last_mut() {
                        Some((_, last)) if *last >= rva => *last = end.max(*last),
                        _ => mapped.push((rva, end)),
                    }
                    files.push((offset, filesz, rva));
                    for section in (0..sections).map(|i| header + 0x48 + i * 0x50) {
                        if rva == 0 && whole.read(base + section, 16) == Some(b"__text\0\0\0\0\0\0\0\0\0\0") {
                            code = int(section + 0x20, 8)
                                .zip(int(section + 0x28, 8))
                                .map(|(at, len)| (at - vaddr, at - vaddr + len));
                        }
                    }
                }
                header += len;
            }
            unwind = starts.and_then(|(at, len)| {
                files
                    .iter()
                    .find(|&&(offset, filesz, _)| (offset..offset + filesz).contains(&at))
                    .map(|&(offset, _, rva)| (rva + at - offset, len))
            });
        }
        let literals = if sections.is_empty() {
            let (from, to) = code.unwrap_or((0, 0));
            mapped
                .iter()
                .flat_map(|&(start, end)| [(start, end.min(from)), (start.max(to), end)])
                .filter(|&(start, end)| start < end)
                .collect()
        } else {
            sections
        };
        let mut indexes = INDEXES.lock().unwrap_or_else(PoisonError::into_inner);
        indexes.retain(|(_, _, index)| index.strong_count() > 0);
        let index = match indexes.iter().find(|&&(at, len, _)| (at, len) == (base, size)) {
            Some((_, _, index)) => index.upgrade().unwrap_or_default(),
            None => {
                let index = Arc::<Index>::default();
                indexes.push((base, size, Arc::downgrade(&index)));
                index
            }
        };
        Image {
            base,
            size,
            mapped,
            literals,
            code,
            unwind,
            arm64,
            index,
        }
    }

    fn slices<'a>(&'a self, ranges: &'a [(usize, usize)]) -> impl Iterator<Item = (usize, &'a [u8])> {
        // SAFETY: each recorded range of a loaded module is mapped.
        ranges.iter().map(|&(start, end)| {
            (self.base + start, unsafe {
                std::slice::from_raw_parts((self.base + start) as *const u8, end - start)
            })
        })
    }

    fn segments(&self) -> impl Iterator<Item = (usize, &[u8])> {
        self.slices(&self.mapped)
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
        for (base, haystack) in self.slices(&self.literals) {
            let mut start = 0;
            while let Some(offset) = finder.find(&haystack[start..]) {
                let offset = start + offset;
                out.push(base + offset);
                start = offset + 1;
            }
        }
        out
    }

    // A false in `mask` makes that position a wildcard.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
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
        Some(Self {
            arm64: self.arm64,
            ..Self::new(self.base + start, end - start)
        })
    }

    fn scan(&self, calls: bool, mut found: impl FnMut(usize, usize)) {
        let code = self.code();
        let image = code.as_ref().unwrap_or(self);
        for (base, h) in image.segments() {
            if self.arm64 {
                let word = |i: usize| u32::from_le_bytes(h[i * 4..i * 4 + 4].try_into().unwrap());
                for i in 0..h.len() / 4 {
                    let at = base + i * 4;
                    if word(i) & 0x7C00_0000 != 0x1400_0000 && word(i) & 0x1F00_0000 != 0x1000_0000 {
                        continue;
                    }
                    match arm64::decode(word(i), at) {
                        Ins::Bl(target) | Ins::B(target) if calls => found(at, target),
                        Ins::Adr { target, .. } if !calls => found(at, target),
                        Ins::Adrp { rd, page } if !calls => {
                            for j in i + 1..(i + 9).min(h.len() / 4) {
                                let ins = arm64::decode(word(j), base + j * 4);
                                match ins {
                                    Ins::Add {
                                        rn, imm, flags: false, ..
                                    } if rn == rd => found(at, page.wrapping_add(imm as usize)),
                                    Ins::Load { rn, offset, .. } | Ins::Store { rn, offset, .. } if rn == rd => {
                                        found(at, page + offset)
                                    }
                                    _ => {}
                                }
                                let reads = matches!(
                                    ins,
                                    Ins::Store { .. }
                                        | Ins::StorePair { .. }
                                        | Ins::BCond { .. }
                                        | Ins::Cbz { .. }
                                        | Ins::Tbz { .. }
                                );
                                if (word(j) & 31 == rd as u32 && !reads)
                                    || matches!(ins, Ins::B(_) | Ins::Bl(_) | Ins::Ret)
                                {
                                    break;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            } else if calls {
                let Some(opcodes) = h.get(..h.len().saturating_sub(4)) else {
                    continue;
                };
                for i in memchr::memchr2_iter(0xE8, 0xE9, opcodes) {
                    let rel = i32::from_le_bytes([h[i + 1], h[i + 2], h[i + 3], h[i + 4]]);
                    found(base + i, (base + i).wrapping_add(5).wrapping_add(rel as usize));
                }
            } else {
                let Some(opcodes) = h.get(1..h.len().saturating_sub(6)) else {
                    continue;
                };
                for i in memchr::memchr_iter(0x8D, opcodes) {
                    if (h[i] == 0x48 || h[i] == 0x4C) && h[i + 2] & 0xC7 == 0x05 {
                        let rel = i32::from_le_bytes([h[i + 3], h[i + 4], h[i + 5], h[i + 6]]);
                        found(base + i, (base + i).wrapping_add(7).wrapping_add(rel as usize));
                    }
                }
            }
        }
    }

    fn refs(&self, calls: bool, target: usize) -> Vec<usize> {
        let mut out = Vec::new();
        if self.code.is_none() {
            self.scan(calls, |site, to| {
                if to == target {
                    out.push(site);
                }
            });
            return out;
        }
        let Some(rva) = target.checked_sub(self.base).filter(|&rva| rva < self.size) else {
            return out;
        };
        let table = if calls { &self.index.calls } else { &self.index.loads }.get_or_init(|| {
            let mut table = Vec::new();
            self.scan(calls, |site, to| {
                if let Some(to) = to.checked_sub(self.base).filter(|&to| to < self.size) {
                    table.push((to as u64) << 32 | (site - self.base) as u64);
                }
            });
            table.sort_unstable();
            table.dedup();
            table
        });
        let from = table.partition_point(|&entry| entry >> 32 < rva as u64);
        out.extend(
            table[from..]
                .iter()
                .take_while(|&&entry| entry >> 32 == rva as u64)
                .map(|&entry| self.base + (entry as u32) as usize),
        );
        out
    }

    // Every `lea reg, [rip + disp]` whose effective address is `target`. On arm64 every `adr`, and
    // every `adrp` (the reported site) followed by an `add`/`ldr`/`str` on its register.
    pub fn lea_refs(&self, target: usize) -> Vec<usize> {
        self.refs(false, target)
    }

    #[allow(dead_code)]
    pub fn call_refs(&self, target: usize) -> Vec<usize> {
        self.refs(true, target)
    }

    #[allow(dead_code)]
    pub fn calls_in(&self, start: usize, end: usize) -> Vec<(usize, usize)> {
        let Some(bytes) = end.checked_sub(start).and_then(|len| self.read(start, len)) else {
            return Vec::new();
        };
        if self.arm64 {
            return bytes
                .chunks_exact(4)
                .enumerate()
                .filter_map(|(i, word)| {
                    match arm64::decode(u32::from_le_bytes(word.try_into().unwrap()), start + i * 4) {
                        Ins::Bl(target) | Ins::B(target) => Some((start + i * 4, target)),
                        _ => None,
                    }
                })
                .collect();
        }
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
        if self.read(self.base, 4) == Some(&0xfeedfacfu32.to_le_bytes()[..]) {
            let starts = self.index.functions.get_or_init(|| {
                let (mut out, mut function, mut delta, mut shift) = (Vec::new(), 0, 0, 0);
                for &byte in self.read(self.base + start, len).unwrap_or_default() {
                    delta |= (byte as usize & 0x7f) << shift;
                    shift += 7;
                    if byte & 0x80 == 0 {
                        if delta == 0 {
                            break;
                        }
                        function += delta;
                        out.push(function as u32);
                        (delta, shift) = (0, 0);
                    }
                }
                out
            });
            let i = starts
                .partition_point(|&function| self.base + function as usize <= addr)
                .checked_sub(1)?;
            let end = self.base
                + starts
                    .get(i + 1)
                    .map(|&next| next as usize)
                    .or(self.code.map(|(_, end)| end))?;
            return (addr < end).then_some((self.base + starts[i] as usize, end));
        }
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

    #[cfg_attr(target_os = "macos", allow(dead_code))]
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
        let mut head = vec![0u8; 0x10000];
        file.read_exact(&mut head).unwrap();
        let int =
            |bytes: &[u8], at: usize, len: usize| bytes[at..at + len].iter().rev().fold(0, |v, &b| v << 8 | b as usize);
        let (mut pieces, mut dynamic, mut relocs, mut size) = (Vec::new(), None, None, 0);
        let mut fixups = Vec::new();
        if head.starts_with(&[0xcf, 0xfa, 0xed, 0xfe]) {
            let (mut text, mut header) = (None, 0x20);
            for _ in 0..int(&head, 0x10, 4) {
                match int(&head, header, 4) {
                    0x19 if !head[header + 8..].starts_with(b"__PAGEZERO\0") => {
                        let vaddr = int(&head, header + 0x18, 8);
                        let rva = vaddr - *text.get_or_insert(vaddr);
                        pieces.push((int(&head, header + 0x28, 8), rva, int(&head, header + 0x30, 8)));
                        size = size.max(rva + int(&head, header + 0x20, 8));
                    }
                    0x80000034 => {
                        fixups = vec![0u8; int(&head, header + 12, 4)];
                        file.seek(SeekFrom::Start(int(&head, header + 8, 4) as u64)).unwrap();
                        file.read_exact(&mut fixups).unwrap();
                    }
                    _ => {}
                }
                header += int(&head, header + 4, 4);
            }
        } else if head.starts_with(b"MZ") {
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
        let mut memory = vec![0u64; size.div_ceil(8) + 0x800];
        // adrp computes pages from the code address, so the base must be page aligned.
        let align = memory.as_ptr().align_offset(0x4000);
        // SAFETY: the allocation holds at least `size` bytes past the aligned start.
        let bytes = unsafe { std::slice::from_raw_parts_mut(memory.as_mut_ptr().add(align).cast::<u8>(), size) };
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
        if !fixups.is_empty() {
            let starts = int(&fixups, 4, 4);
            for segment in (0..int(&fixups, starts, 4)).map(|i| int(&fixups, starts + 4 + i * 4, 4)) {
                if segment == 0 {
                    continue;
                }
                let at = starts + segment;
                assert_eq!(int(&fixups, at + 6, 2), 6, "only DYLD_CHAINED_PTR_64_OFFSET is handled");
                let (page_size, offset) = (int(&fixups, at + 4, 2), int(&fixups, at + 8, 8));
                for page in 0..int(&fixups, at + 20, 2) {
                    let start = int(&fixups, at + 22 + page * 2, 2);
                    if start == 0xffff {
                        continue;
                    }
                    let mut slot = offset + page * page_size + start;
                    loop {
                        let raw = int(bytes, slot, 8);
                        let value = if raw >> 63 == 0 {
                            base + (raw & 0xf_ffff_ffff) | (raw >> 36 & 0xff) << 56
                        } else {
                            0
                        };
                        bytes[slot..slot + 8].copy_from_slice(&value.to_le_bytes());
                        if raw >> 51 & 0xfff == 0 {
                            break;
                        }
                        slot += (raw >> 51 & 0xfff) * 4;
                    }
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
            ("EQUICORD_TEST_MACHO", Some([0x14bbcc50, 0x964286c, 0x96425a0])),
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

    #[test]
    fn find_reads_literal_sections_and_skips_code_and_unwind_data() {
        let mut memory = vec![0u8; 0x4000];
        let mut put = |at: usize, bytes: &[u8]| memory[at..at + bytes.len()].copy_from_slice(bytes);
        put(0x3c, &0x80u32.to_le_bytes());
        put(0x80, b"PE\0\0");
        put(0x86, &3u16.to_le_bytes());
        put(0x94, &0xf0u16.to_le_bytes());
        put(0x9c, &0x1000u32.to_le_bytes());
        put(0xac, &0x1000u32.to_le_bytes());
        for (i, (name, start, flags)) in [
            (b".text\0\0\0", 0x1000u32, 0x6000_0020u32),
            (b".rdata\0\0", 0x2000, 0x4000_0040),
            (b".pdata\0\0", 0x3000, 0x4000_0040),
        ]
        .into_iter()
        .enumerate()
        {
            let header = 0x188 + i * 40;
            put(header, name);
            put(header + 8, &0x1000u32.to_le_bytes());
            put(header + 12, &start.to_le_bytes());
            put(header + 36, &flags.to_le_bytes());
            put(start as usize + 0x100, b"anchor");
        }
        let image = super::Image::loaded(memory.as_ptr() as usize, memory.len());
        assert_eq!(image.find(b"anchor"), [image.base + 0x2100]);
        assert_eq!(image.code().unwrap().find(b"anchor"), [image.base + 0x1100]);
    }

    #[test]
    #[ignore = "Release timing, run with --nocapture."]
    fn times_loading_and_the_reference_index() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let started = std::time::Instant::now();
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            println!("{variable}: load {:?}", started.elapsed());
            let location = image.location(b"typing.rs", 81, 14)[0];
            for _ in 0..2 {
                let started = std::time::Instant::now();
                let function = image.function_start(image.lea_refs(location)[0]).unwrap();
                image.call_refs(function);
                println!(
                    "{variable}: lea_refs, function_start, call_refs {:?}",
                    started.elapsed()
                );
            }
            let (calls, loads) = (
                image.index.calls.get().unwrap().len(),
                image.index.loads.get().unwrap().len(),
            );
            println!("{variable}: index {calls} calls, {loads} loads");
        }
    }
}
