use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use iced_x86::{Code, Decoder, DecoderOptions, Instruction};

use crate::utils::arm64::{self, Ins};
use crate::utils::sync::lock;
use crate::utils::sys;

pub struct Image {
    pub base: usize,
    pub size: usize,
    mapped: Vec<(usize, usize)>,
    literals: Vec<(usize, usize)>,
    code: Option<(usize, usize)>,
    unwind: Option<(usize, usize)>,
    pub format: Format,
    pub arch: Arch,
    build: Option<Build>,
    index: Arc<Index>,
}

#[derive(Clone, Copy)]
pub enum Format {
    Pe,
    Elf,
    MachO,
    Raw,
}

#[derive(Clone, Copy)]
pub enum Arch {
    X64,
    Arm64,
}

#[derive(Clone, Copy)]
enum Refs {
    Calls,
    Loads,
}

#[derive(Default)]
struct Index {
    calls: OnceLock<Vec<u64>>,
    loads: OnceLock<Vec<u64>>,
    functions: OnceLock<Vec<Rva>>,
    answers: Mutex<Answers>,
}

#[derive(Clone, Copy)]
pub struct Build {
    stamp: u32,
    size: u32,
    checksum: u32,
}

impl Build {
    pub fn cache_name(self) -> String {
        format!("{SEARCH_RULES:08x}-{}", self.pin_name())
    }

    pub fn pin_name(self) -> String {
        format!("{:08x}-{:08x}-{:08x}", self.stamp, self.size, self.checksum)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Rva(u32);

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Query {
    Find(Vec<u8>),
    Pointed(Rva, Vec<u8>),
    Code(Vec<u8>),
    Lea(Rva),
    Call(Rva),
    Column(u32, Vec<u8>),
}

struct Answer {
    hits: Vec<Rva>,
    used: bool,
    saved: bool,
}

#[derive(Default)]
struct Answers {
    known: BTreeMap<Query, Answer>,
    changed: bool,
}

#[derive(Debug, PartialEq)]
pub struct MalformedAnswers;

const ANSWERS_MAGIC: &[u8; 5] = b"EQLA\x01";
const ANSWERS_MAX: usize = 4096;
const ANSWER_NEEDLE_MAX: usize = 4096;
const SEARCH_RULES: u32 = {
    let source = include_bytes!("image.rs");
    let (mut hash, mut at) = (0x811c_9dc5u32, 0);
    while at < source.len() {
        hash = (hash ^ source[at] as u32).wrapping_mul(0x0100_0193);
        at += 1;
    }
    hash
};
const ANSWER_HITS_MAX: usize = 1 << 16;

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
            format: Format::Raw,
            arch: Arch::X64,
            build: None,
            index: Arc::default(),
        }
    }

    pub fn host() -> Option<Image> {
        sys::host_image().map(|(base, size)| Image::loaded(base, size))
    }

    // `base` must start a loaded module whose headers are mapped.
    pub fn loaded(base: usize, size: usize) -> Image {
        let whole = Image::new(base, size);
        let int = |offset: usize, len: usize| whole.read(base.checked_add(offset)?, len).map(from_le);
        let mut mapped = vec![(0, size)];
        let mut sections = Vec::new();
        let mut code = None;
        let mut unwind = None;
        let mut format = Format::Raw;
        let mut arch = Arch::X64;
        let mut build = None;
        if let Some(pe) = int(0x3c, 4).filter(|&pe| whole.read(base + pe, 4) == Some(&b"PE\0\0"[..])) {
            format = Format::Pe;
            code = int(pe + 0x2c, 4)
                .zip(int(pe + 0x1c, 4))
                .map(|(start, len)| (start, start + len))
                .filter(|&(_, end)| end <= size);
            unwind = int(pe + 0xa0, 4).zip(int(pe + 0xa4, 4));
            const MACHINE_AMD64: usize = 0x8664;
            if int(pe + 4, 2) == Some(MACHINE_AMD64) {
                build =
                    int(pe + 8, 4)
                        .zip(int(pe + 0x50, 4))
                        .zip(int(pe + 0x58, 4))
                        .map(|((stamp, size), checksum)| Build {
                            stamp: stamp as u32,
                            size: size as u32,
                            checksum: checksum as u32,
                        });
            }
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
            format = Format::Elf;
            arch = if int(0x12, 2) == Some(0xb7) {
                Arch::Arm64
            } else {
                Arch::X64
            };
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
            format = Format::MachO;
            arch = if int(4, 4) == Some(0x0100000c) {
                Arch::Arm64
            } else {
                Arch::X64
            };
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
        let mut indexes = lock(&INDEXES);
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
            format,
            arch,
            build,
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

    fn rva(&self, addr: usize) -> Option<Rva> {
        addr.checked_sub(self.base)
            .filter(|&rva| rva < self.size)
            .map(|rva| Rva(rva as u32))
    }

    fn at(&self, rva: Rva) -> usize {
        self.base + rva.0 as usize
    }

    pub fn build(&self) -> Option<Build> {
        self.build
    }

    pub fn restore(&self, saved: &[u8]) -> Result<usize, MalformedAnswers> {
        fn take<'a>(rest: &mut &'a [u8], len: usize) -> Result<&'a [u8], MalformedAnswers> {
            let (taken, after) = rest.split_at_checked(len).ok_or(MalformedAnswers)?;
            *rest = after;
            Ok(taken)
        }
        fn int(rest: &mut &[u8]) -> Result<u32, MalformedAnswers> {
            take(rest, 4).map(|bytes| u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
        }
        fn bytes(rest: &mut &[u8]) -> Result<Vec<u8>, MalformedAnswers> {
            let len = int(rest)? as usize;
            if len > ANSWER_NEEDLE_MAX {
                return Err(MalformedAnswers);
            }
            take(rest, len).map(<[u8]>::to_vec)
        }
        let rva = |value: u32| {
            ((value as usize) < self.size)
                .then_some(Rva(value))
                .ok_or(MalformedAnswers)
        };
        let mut rest = saved.strip_prefix(ANSWERS_MAGIC).ok_or(MalformedAnswers)?;
        let mut known = BTreeMap::new();
        while !rest.is_empty() {
            let query = match take(&mut rest, 1)?[0] {
                0 => Query::Find(bytes(&mut rest)?),
                1 => Query::Lea(rva(int(&mut rest)?)?),
                2 => Query::Call(rva(int(&mut rest)?)?),
                3 => Query::Pointed(rva(int(&mut rest)?)?, bytes(&mut rest)?),
                4 => Query::Code(bytes(&mut rest)?),
                5 => Query::Column(int(&mut rest)?, bytes(&mut rest)?),
                _ => return Err(MalformedAnswers),
            };
            let count = int(&mut rest)? as usize;
            if count > ANSWER_HITS_MAX || known.len() == ANSWERS_MAX {
                return Err(MalformedAnswers);
            }
            let hits: Vec<Rva> = take(&mut rest, count * 4)?
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&hit| rva(u32::from_le_bytes(hit)))
                .collect::<Result<_, _>>()?;
            if !hits.is_sorted_by(|a, b| a < b)
                || known
                    .insert(
                        query,
                        Answer {
                            hits,
                            used: false,
                            saved: true,
                        },
                    )
                    .is_some()
            {
                return Err(MalformedAnswers);
            }
        }
        let restored = known.len();
        let mut answers = lock(&self.index.answers);
        answers.known = known;
        answers.changed = false;
        Ok(restored)
    }

    pub fn snapshot(&self) -> Option<Vec<u8>> {
        let mut answers = lock(&self.index.answers);
        if !std::mem::take(&mut answers.changed) {
            return None;
        }
        let mut saved = ANSWERS_MAGIC.to_vec();
        let put = |saved: &mut Vec<u8>, bytes: &[u8]| {
            saved.extend((bytes.len() as u32).to_le_bytes());
            saved.extend(bytes);
        };
        for (query, answer) in answers.known.iter().filter(|(_, answer)| answer.used) {
            let (tag, number, bytes): (u8, Option<u32>, Option<&[u8]>) = match query {
                Query::Find(needle) => (0, None, Some(needle)),
                Query::Lea(target) => (1, Some(target.0), None),
                Query::Call(target) => (2, Some(target.0), None),
                Query::Pointed(target, rest) => (3, Some(target.0), Some(rest)),
                Query::Code(needle) => (4, None, Some(needle)),
                Query::Column(col, file) => (5, Some(*col), Some(file)),
            };
            saved.push(tag);
            saved.extend(number.iter().flat_map(|number| number.to_le_bytes()));
            if let Some(bytes) = bytes {
                put(&mut saved, bytes);
            }
            saved.extend((answer.hits.len() as u32).to_le_bytes());
            saved.extend(answer.hits.iter().flat_map(|hit| hit.0.to_le_bytes()));
        }
        for answer in answers.known.values_mut() {
            answer.saved = answer.used;
        }
        Some(saved)
    }

    pub fn unsaved(&self) {
        lock(&self.index.answers).changed = true;
    }

    fn holds(&self, query: &Query, at: usize) -> bool {
        let reaches = |next: usize, rel: &[u8], target: Rva| {
            let rel = i32::from_le_bytes([rel[0], rel[1], rel[2], rel[3]]);
            next.wrapping_add(rel as usize) == self.at(target)
        };
        let within = |ranges: &[(usize, usize)], len: usize| {
            ranges
                .iter()
                .any(|&(start, end)| self.base + start <= at && at + len <= self.base + end)
        };
        let code = self.code.map_or([(0, 0)], |code| [code]);
        if !match query {
            Query::Find(needle) => within(&self.literals, needle.len()),
            Query::Pointed(_, rest) => within(&self.literals, 8 + rest.len()),
            Query::Code(needle) => within(&code, needle.len()),
            Query::Lea(_) => within(&code, 7),
            Query::Call(_) => within(&code, 5),
            Query::Column(..) => within(&self.literals, 24),
        } {
            return false;
        }
        match query {
            Query::Find(needle) | Query::Code(needle) => self.read(at, needle.len()) == Some(&needle[..]),
            Query::Pointed(target, rest) => self
                .read(at, 8 + rest.len())
                .is_some_and(|bytes| bytes[..8] == self.at(*target).to_le_bytes() && bytes[8..] == rest[..]),
            Query::Lea(target) => self.read(at, 7).is_some_and(|code| {
                matches!(code[0], 0x48 | 0x4C)
                    && code[1] == 0x8D
                    && code[2] & 0xC7 == 0x05
                    && reaches(at + 7, &code[3..], *target)
            }),
            Query::Call(target) => self
                .read(at, 5)
                .is_some_and(|code| matches!(code[0], 0xE8 | 0xE9) && reaches(at + 5, &code[1..], *target)),
            Query::Column(col, file) => self.is_location(at, file, *col),
        }
    }

    fn recall(&self, query: &Query) -> Option<Vec<usize>> {
        self.build?;
        let saved = {
            let mut answers = lock(&self.index.answers);
            let answer = answers.known.get_mut(query)?;
            let left_out = !answer.used && !answer.saved;
            answer.used = true;
            let hits = answer.hits.clone();
            answers.changed |= left_out;
            hits
        };
        let hits: Vec<usize> = saved.iter().map(|&hit| self.at(hit)).collect();
        hits.iter().all(|&at| self.holds(query, at)).then_some(hits)
    }

    fn remember(&self, query: Query, hits: &[usize]) {
        let needle = match &query {
            Query::Find(needle) | Query::Code(needle) | Query::Pointed(_, needle) | Query::Column(_, needle) => {
                needle.len()
            }
            Query::Lea(_) | Query::Call(_) => 0,
        };
        if self.build.is_none()
            || hits.len() > ANSWER_HITS_MAX
            || needle > ANSWER_NEEDLE_MAX
            || !hits.is_sorted_by(|a, b| a < b)
        {
            return;
        }
        let mut answers = lock(&self.index.answers);
        if answers.known.len() < ANSWERS_MAX || answers.known.contains_key(&query) {
            let Some(hits) = hits.iter().map(|&at| self.rva(at)).collect() else {
                return;
            };
            answers.known.insert(
                query,
                Answer {
                    hits,
                    used: true,
                    saved: false,
                },
            );
            answers.changed = true;
        }
    }

    fn answered(&self, query: Query, search: impl FnOnce() -> Vec<usize>) -> Vec<usize> {
        self.recall(&query).unwrap_or_else(|| {
            let hits = search();
            self.remember(query, &hits);
            hits
        })
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn find(&self, needle: &[u8]) -> Vec<usize> {
        if self.build.is_none() || needle.is_empty() {
            return self.search(needle);
        }
        let pointer = needle
            .first_chunk::<8>()
            .and_then(|pointer| self.rva(usize::from_le_bytes(*pointer)));
        let query = match pointer {
            Some(target) => Query::Pointed(target, needle[8..].to_vec()),
            None => Query::Find(needle.to_vec()),
        };
        self.answered(query, || self.search(needle))
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn find_code(&self, needle: &[u8]) -> Option<Vec<usize>> {
        let code = self.code()?;
        Some(if self.build.is_none() || needle.is_empty() {
            code.search(needle)
        } else {
            self.answered(Query::Code(needle.to_vec()), || code.search(needle))
        })
    }

    fn search(&self, needle: &[u8]) -> Vec<usize> {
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
            arch: self.arch,
            ..Self::new(self.base + start, end - start)
        })
    }

    fn scan(&self, refs: Refs, mut found: impl FnMut(usize, usize)) {
        let code = self.code();
        let image = code.as_ref().unwrap_or(self);
        for (base, h) in image.segments() {
            match self.arch {
                Arch::Arm64 => {
                    let word = |i: usize| u32::from_le_bytes(h[i * 4..i * 4 + 4].try_into().unwrap());
                    for i in 0..h.len() / 4 {
                        let at = base + i * 4;
                        if word(i) & 0x7C00_0000 != 0x1400_0000 && word(i) & 0x1F00_0000 != 0x1000_0000 {
                            continue;
                        }
                        match (refs, arm64::decode(word(i), at)) {
                            (Refs::Calls, Ins::Bl(target) | Ins::B(target)) => found(at, target),
                            (Refs::Loads, Ins::Adr { target, .. }) => found(at, target),
                            (Refs::Loads, Ins::Adrp { rd, page }) => {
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
                }
                Arch::X64 => match refs {
                    Refs::Calls => {
                        let Some(opcodes) = h.get(..h.len().saturating_sub(4)) else {
                            continue;
                        };
                        for i in memchr::memchr2_iter(0xE8, 0xE9, opcodes) {
                            let rel = i32::from_le_bytes([h[i + 1], h[i + 2], h[i + 3], h[i + 4]]);
                            found(base + i, (base + i).wrapping_add(5).wrapping_add(rel as usize));
                        }
                    }
                    Refs::Loads => {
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
                },
            }
        }
    }

    fn refs(&self, refs: Refs, target: usize) -> Vec<usize> {
        let mut out = Vec::new();
        if self.code.is_none() {
            self.scan(refs, |site, to| {
                if to == target {
                    out.push(site);
                }
            });
            return out;
        }
        let Some(rva) = self.rva(target) else {
            return out;
        };
        let (query, table) = match refs {
            Refs::Calls => (Query::Call(rva), &self.index.calls),
            Refs::Loads => (Query::Lea(rva), &self.index.loads),
        };
        if let Some(hits) = self.recall(&query) {
            return hits;
        }
        let table = table.get_or_init(|| {
            let mut table = Vec::new();
            self.scan(refs, |site, to| {
                if let Some(to) = self.rva(to) {
                    table.push(u64::from(to.0) << 32 | (site - self.base) as u64);
                }
            });
            table.sort_unstable();
            table.dedup();
            table
        });
        let from = table.partition_point(|&entry| entry >> 32 < u64::from(rva.0));
        out.extend(
            table[from..]
                .iter()
                .take_while(|&&entry| entry >> 32 == u64::from(rva.0))
                .map(|&entry| self.at(Rva(entry as u32))),
        );
        self.remember(query, &out);
        out
    }

    // Every `lea reg, [rip + disp]` whose effective address is `target`. On arm64 every `adr`, and
    // every `adrp` (the reported site) followed by an `add`/`ldr`/`str` on its register.
    pub fn lea_refs(&self, target: usize) -> Vec<usize> {
        self.refs(Refs::Loads, target)
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn string_refs(&self, needle: &[u8]) -> Vec<usize> {
        self.find(needle).into_iter().flat_map(|at| self.lea_refs(at)).collect()
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn call_refs(&self, target: usize) -> Vec<usize> {
        self.refs(Refs::Calls, target)
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn callers(&self, target: usize) -> Vec<usize> {
        let slots = self.pointer_refs(target);
        let mut callers = self.call_refs(target);
        let indirect = match self.arch {
            Arch::X64 => !slots.is_empty(),
            Arch::Arm64 => false,
        };
        if let Some(code) = self.code().filter(|_| indirect) {
            let bytes = code.read(code.base, code.size).unwrap_or_default();
            for at in memchr::memchr_iter(0xFF, &bytes[..bytes.len().saturating_sub(5)]) {
                let rel = i32::from_le_bytes([bytes[at + 2], bytes[at + 3], bytes[at + 4], bytes[at + 5]]) as usize;
                if bytes[at + 1] == 0x15 && slots.contains(&(code.base + at + 6).wrapping_add(rel)) {
                    callers.push(code.base + at);
                }
            }
        }
        callers
    }

    pub fn calls_in(&self, start: usize, end: usize) -> Vec<(usize, usize)> {
        let Some(bytes) = end.checked_sub(start).and_then(|len| self.read(start, len)) else {
            return Vec::new();
        };
        match self.arch {
            Arch::Arm64 => bytes
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter_map(
                    |(i, word)| match arm64::decode(u32::from_le_bytes(*word), start + i * 4) {
                        Ins::Bl(target) | Ins::B(target) => Some((start + i * 4, target)),
                        _ => None,
                    },
                )
                .collect(),
            Arch::X64 => Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
                .into_iter()
                .filter(|ins| matches!(ins.code(), Code::Call_rel32_64 | Code::Jmp_rel32_64))
                .map(|ins| (ins.ip() as usize, ins.near_branch_target() as usize))
                .collect(),
        }
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn calls_after(&self, site: usize) -> Vec<usize> {
        let (start, end) = self.function_bounds(site).unwrap_or((site, site));
        self.calls_in(site, end)
            .into_iter()
            .map(|(_, target)| target)
            .filter(|target| !(start..end).contains(target))
            .collect()
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn pointer_refs(&self, target: usize) -> Vec<usize> {
        let code = self.code.map(|(start, end)| self.base + start..self.base + end);
        self.find(&target.to_le_bytes())
            .into_iter()
            .filter(|&at| at % 8 == 0 && !code.as_ref().is_some_and(|code| code.contains(&at)))
            .collect()
    }

    // `core::panic::Location` structs whose file path ends with `file`.
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn locations_at_column(&self, file: &[u8], col: u32) -> Vec<usize> {
        let search = || {
            let mut out = Vec::new();
            for (base, haystack) in self.slices(&self.literals) {
                let first = base.next_multiple_of(8) - base;
                for offset in (first..haystack.len().saturating_sub(23)).step_by(8) {
                    if haystack[offset + 20..offset + 24] == col.to_le_bytes()
                        && self.is_location(base + offset, file, col)
                    {
                        out.push(base + offset);
                    }
                }
            }
            out
        };
        if self.build.is_none() {
            return search();
        }
        self.answered(Query::Column(col, file.to_vec()), search)
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn column_refs(&self, file: &[u8], col: u32) -> Vec<usize> {
        self.locations_at_column(file, col)
            .into_iter()
            .flat_map(|at| self.lea_refs(at))
            .collect()
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn functions_at_column(&self, file: &[u8], col: u32) -> Vec<(usize, usize)> {
        let mut functions: Vec<(usize, usize)> = self
            .column_refs(file, col)
            .into_iter()
            .filter_map(|site| self.function_bounds(site))
            .collect();
        functions.sort_unstable();
        functions.dedup();
        functions
    }

    fn is_location(&self, at: usize, file: &[u8], col: u32) -> bool {
        at.is_multiple_of(8)
            && !self
                .code
                .is_some_and(|(start, end)| (self.base + start..self.base + end).contains(&at))
            && self.read(at + 20, 4) == Some(&col.to_le_bytes()[..])
            && self
                .read_usize(at)
                .zip(self.read_usize(at + 8))
                .is_some_and(|(ptr, len)| {
                    let separator = |byte: u8| byte == b'/' || byte == b'\\';
                    let Some(path) = self.read(ptr, len).filter(|path| path.len() >= file.len()) else {
                        return false;
                    };
                    let (before, name) = path.split_at(path.len() - file.len());
                    before.last().is_none_or(|&byte| separator(byte))
                        && name
                            .iter()
                            .zip(file)
                            .all(|(&have, &want)| have == want || separator(have) && separator(want))
                })
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn function_start(&self, addr: usize) -> Option<usize> {
        self.function_bounds(addr).map(|(start, _)| start)
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn function_at(&self, start: usize) -> Option<(usize, usize)> {
        self.function_bounds(start).filter(|&(from, _)| from == start)
    }

    pub fn function_bounds(&self, addr: usize) -> Option<(usize, usize)> {
        let (start, len) = self.unwind?;
        let elf = match self.format {
            Format::Elf => true,
            Format::Pe | Format::Raw => false,
            Format::MachO => {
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
                            out.push(Rva(function as u32));
                            (delta, shift) = (0, 0);
                        }
                    }
                    out
                });
                let i = starts
                    .partition_point(|&function| self.at(function) <= addr)
                    .checked_sub(1)?;
                let end = self.base
                    + starts
                        .get(i + 1)
                        .map(|&next| next.0 as usize)
                        .or(self.code.map(|(_, end)| end))?;
                return (addr < end).then_some((self.at(starts[i]), end));
            }
        };
        let at = self.base + start;
        let int = |addr: usize, len: usize| self.read(addr, len).map(from_le);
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
    pub fn decoder(&self, start: usize, len: usize) -> Option<Decoder<'_>> {
        Some(Decoder::with_ip(
            64,
            self.read(start, len)?,
            start as u64,
            DecoderOptions::NONE,
        ))
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn instructions(&self, start: usize, len: usize) -> Option<Vec<Instruction>> {
        Some(self.decoder(start, len)?.into_iter().collect())
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn read_i32(&self, addr: usize) -> Option<i32> {
        Some(i32::from_le_bytes(self.read(addr, 4)?.try_into().ok()?))
    }

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn read_usize(&self, addr: usize) -> Option<usize> {
        Some(usize::from_le_bytes(self.read(addr, 8)?.try_into().ok()?))
    }

    /// # Safety
    ///
    /// `addr..addr + bytes.len()` must be this image's code and stay valid code.
    pub unsafe fn write(&self, addr: usize, bytes: &[u8]) -> bool {
        sys::write_code(addr, bytes)
    }
}

pub fn from_le(bytes: &[u8]) -> usize {
    bytes.iter().rev().fold(0, |value, &byte| value << 8 | byte as usize)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub enum Survivors {
    One,
    Agree,
}

#[derive(Debug, PartialEq)]
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub enum Chosen<T> {
    One(T),
    Ambiguous(usize),
    Refused { candidates: usize, last: String },
    NoCandidates,
}

impl<T> Chosen<T> {
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn named(self, name: &str) -> Result<T, String> {
        match self {
            Chosen::One(found) => Ok(found),
            Chosen::Ambiguous(survivors) => Err(format!("{name} not unique ({survivors} matches)")),
            Chosen::Refused { candidates, last } => {
                Err(format!("{name} not found ({candidates} candidates, last: {last})"))
            }
            Chosen::NoCandidates => Err(format!("{name} not found (no candidates)")),
        }
    }
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn unique<T: Ord>(mut found: Vec<T>, name: &str) -> Result<T, String> {
    found.sort_unstable();
    found.dedup();
    let count = found.len();
    match <[T; 1]>::try_from(found) {
        Ok([one]) => Chosen::One(one),
        Err(_) => Chosen::Ambiguous(count),
    }
    .named(name)
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn choose<C, T: PartialEq>(
    candidates: impl IntoIterator<Item = C>,
    survivors: Survivors,
    mut check: impl FnMut(C) -> Result<T, String>,
) -> Chosen<T> {
    let (mut found, mut tried, mut last) = (Vec::new(), 0, None);
    for candidate in candidates {
        tried += 1;
        match check(candidate) {
            Ok(value) => found.push(value),
            Err(reason) => last = Some(reason),
        }
    }
    let count = found.len();
    let Some(first) = found.pop() else {
        return last.map_or(Chosen::NoCandidates, |last| Chosen::Refused {
            candidates: tried,
            last,
        });
    };
    match survivors {
        Survivors::One if found.is_empty() => Chosen::One(first),
        Survivors::Agree if found.iter().all(|other| *other == first) => Chosen::One(first),
        Survivors::One | Survivors::Agree => Chosen::Ambiguous(count),
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use super::{from_le, Image};
    use iced_x86::{Decoder, DecoderOptions, Instruction};
    use std::io::{Read, Seek, SeekFrom};

    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub fn decoded(ip: u64, bytes: &[u8]) -> Vec<Instruction> {
        Decoder::with_ip(64, bytes, ip, DecoderOptions::NONE)
            .into_iter()
            .collect()
    }

    pub fn load(variable: &str) -> Option<(Vec<u64>, Image)> {
        let Ok(path) = std::env::var(variable) else {
            println!("{variable} is not set, skipping");
            return None;
        };
        let mut file = std::fs::File::open(path).unwrap();
        let mut head = vec![0u8; 0x10000];
        file.read_exact(&mut head).unwrap();
        let int = |bytes: &[u8], at: usize, len: usize| from_le(&bytes[at..at + len]);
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
                            (base + (raw & 0xf_ffff_ffff)) | ((raw >> 36 & 0xff) << 56)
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
    use crate::utils::pins::Pins;

    #[test]
    fn finds_locations_by_column_on_any_line() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let at_column = |file: &[u8], col: u32| {
            image
                .locations_at_column(file, col)
                .into_iter()
                .map(|at| at - image.base)
                .collect::<Vec<_>>()
        };
        let found = at_column(b"ops\\messages.rs", 79);
        assert_eq!(found.len(), 1);
        assert_eq!(at_column(b"messages.rs", 79), found);
        assert_eq!(at_column(b"ops/messages.rs", 79), found);
        assert!(at_column(b"ops\\messages.rs", 78).is_empty());
        Pins::open(&image, "image.messages_location").address("column_79", image.base + found[0]);
    }

    #[test]
    fn locates_typing_entry_through_its_location() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let locations = image.locations_at_column(b"ops/typing.rs", 14);
            assert_eq!(locations.len(), 1);
            let refs = image.lea_refs(locations[0]);
            assert_eq!(refs.len(), 1);
            let (start, end) = image.function_bounds(refs[0]).unwrap();
            let mut pins = Pins::open(&image, "image.typing_location");
            pins.address("location", locations[0]);
            pins.address("lea", refs[0]);
            pins.address("function", start);
            drop(pins);
            let file = image.read_usize(locations[0]).unwrap();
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

    fn amd64_image(anchor_at: usize) -> Vec<u8> {
        let mut memory = vec![0u8; 0x3000];
        let mut put = |at: usize, bytes: &[u8]| memory[at..at + bytes.len()].copy_from_slice(bytes);
        put(0x3c, &0x80u32.to_le_bytes());
        put(0x80, b"PE\0\0");
        put(0x84, &0x8664u16.to_le_bytes());
        put(0x86, &2u16.to_le_bytes());
        put(0x88, &0x6000_0001u32.to_le_bytes());
        put(0x94, &0xf0u16.to_le_bytes());
        put(0x9c, &0x1000u32.to_le_bytes());
        put(0xac, &0x1000u32.to_le_bytes());
        put(0xd0, &0x3000u32.to_le_bytes());
        for (i, (name, start, flags)) in [
            (b".text\0\0\0", 0x1000u32, 0x6000_0020u32),
            (b".rdata\0\0", 0x2000, 0x4000_0040),
        ]
        .into_iter()
        .enumerate()
        {
            let header = 0x188 + i * 40;
            put(header, name);
            put(header + 8, &0x1000u32.to_le_bytes());
            put(header + 12, &start.to_le_bytes());
            put(header + 36, &flags.to_le_bytes());
        }
        put(anchor_at, b"anchor");
        let lea_to_anchor = (anchor_at as i32 - 0x1047).to_le_bytes();
        put(0x1040, &[0x48, 0x8D, 0x05]);
        put(0x1043, &lea_to_anchor);
        memory
    }

    fn loaded(memory: &mut [u8]) -> super::Image {
        let base = memory.as_ptr() as usize;
        memory[0x2208..0x2210].copy_from_slice(&(base + 0x2100).to_le_bytes());
        super::Image::loaded(base, memory.len())
    }

    const LEA: [u8; 3] = [0x48, 0x8D, 0x05];

    #[test]
    fn an_elf_header_sets_the_format_and_the_arch() {
        const EM_X86_64: u16 = 0x3e;
        const EM_AARCH64: u16 = 0xb7;
        let mut memory = [0u8; 0x40];
        memory[..4].copy_from_slice(b"\x7fELF");
        memory[0x12..0x14].copy_from_slice(&EM_X86_64.to_le_bytes());
        let image = super::Image::loaded(memory.as_ptr() as usize, memory.len());
        assert!(matches!(
            (image.format, image.arch),
            (super::Format::Elf, super::Arch::X64)
        ));
        memory[0x12..0x14].copy_from_slice(&EM_AARCH64.to_le_bytes());
        let image = super::Image::loaded(memory.as_ptr() as usize, memory.len());
        assert!(matches!(
            (image.format, image.arch),
            (super::Format::Elf, super::Arch::Arm64)
        ));
    }

    #[test]
    fn a_pe_header_sets_the_format_and_the_arch() {
        let mut memory = [0u8; 0x80];
        memory[0x3c..0x40].copy_from_slice(&0x40u32.to_le_bytes());
        memory[0x40..0x44].copy_from_slice(b"PE\0\0");
        let image = super::Image::loaded(memory.as_ptr() as usize, memory.len());
        assert!(matches!(
            (image.format, image.arch),
            (super::Format::Pe, super::Arch::X64)
        ));
    }

    #[test]
    fn a_macho_header_sets_the_format_and_the_arch() {
        const CPU_TYPE_X86_64: u32 = 0x0100_0007;
        const CPU_TYPE_ARM64: u32 = 0x0100_000c;
        let mut memory = [0u8; 0x40];
        memory[..4].copy_from_slice(&0xfeed_facfu32.to_le_bytes());
        memory[4..8].copy_from_slice(&CPU_TYPE_X86_64.to_le_bytes());
        let image = super::Image::loaded(memory.as_ptr() as usize, memory.len());
        assert!(matches!(
            (image.format, image.arch),
            (super::Format::MachO, super::Arch::X64)
        ));
        memory[4..8].copy_from_slice(&CPU_TYPE_ARM64.to_le_bytes());
        let image = super::Image::loaded(memory.as_ptr() as usize, memory.len());
        assert!(matches!(
            (image.format, image.arch),
            (super::Format::MachO, super::Arch::Arm64)
        ));
    }

    #[test]
    fn saved_answers_are_reused_only_while_the_bytes_still_agree() {
        let mut first = amd64_image(0x2100);
        let image = loaded(&mut first);
        assert_eq!(image.build().unwrap().pin_name(), "60000001-00003000-00000000");
        assert!(image
            .build()
            .unwrap()
            .cache_name()
            .ends_with("-60000001-00003000-00000000"));
        assert_eq!(image.find(b"anchor"), [image.base + 0x2100]);
        assert_eq!(image.lea_refs(image.base + 0x2100), [image.base + 0x1040]);
        assert_eq!(image.pointer_refs(image.base + 0x2100), [image.base + 0x2208]);
        assert_eq!(image.find_code(&LEA), Some(vec![image.base + 0x1040]));
        let saved = image.snapshot().unwrap();
        assert_eq!(image.snapshot(), None);

        let mut same = amd64_image(0x2100);
        same[0x2500..0x2506].copy_from_slice(b"anchor");
        same[0x1080..0x1083].copy_from_slice(&LEA);
        let image = loaded(&mut same);
        assert_eq!(image.restore(&saved), Ok(4));
        assert_eq!(image.find(b"anchor"), [image.base + 0x2100]);
        assert_eq!(image.lea_refs(image.base + 0x2100), [image.base + 0x1040]);
        assert_eq!(image.pointer_refs(image.base + 0x2100), [image.base + 0x2208]);
        assert_eq!(image.find_code(&LEA), Some(vec![image.base + 0x1040]));
        assert_eq!(image.snapshot(), None);

        let mut moved = amd64_image(0x2300);
        let image = loaded(&mut moved);
        assert_eq!(image.restore(&saved), Ok(4));
        assert_eq!(image.find(b"anchor"), [image.base + 0x2300]);
        assert!(image.lea_refs(image.base + 0x2100).is_empty());
        assert_eq!(image.lea_refs(image.base + 0x2300), [image.base + 0x1040]);
        assert!(image.snapshot().is_some());
    }

    #[test]
    fn answers_nobody_asked_for_again_are_not_saved_again() {
        let mut first = amd64_image(0x2100);
        let image = loaded(&mut first);
        image.find(b"anchor");
        image.lea_refs(image.base + 0x2100);
        let saved = image.snapshot().unwrap();

        let mut second = amd64_image(0x2100);
        let image = loaded(&mut second);
        assert_eq!(image.restore(&saved), Ok(2));
        image.find(b"anchor");
        assert!(image.find(b"missing").is_empty());
        let saved = image.snapshot().unwrap();

        let mut third = amd64_image(0x2100);
        let image = loaded(&mut third);
        assert_eq!(image.restore(&saved), Ok(2));
        assert_eq!(image.find(b"anchor"), [image.base + 0x2100]);
        assert!(image.find(b"missing").is_empty());
        assert_eq!(image.snapshot(), None);
    }

    #[test]
    fn an_answer_the_last_save_left_out_is_saved_once_it_is_used() {
        let mut first = amd64_image(0x2100);
        let image = loaded(&mut first);
        image.find(b"anchor");
        image.lea_refs(image.base + 0x2100);
        let saved = image.snapshot().unwrap();

        let mut second = amd64_image(0x2100);
        let image = loaded(&mut second);
        assert_eq!(image.restore(&saved), Ok(2));
        image.find(b"anchor");
        image.find(b"missing");
        let without_the_reference = image.snapshot().unwrap();
        assert_eq!(image.snapshot(), None);
        assert_eq!(image.lea_refs(image.base + 0x2100), [image.base + 0x1040]);
        let with_the_reference = image.snapshot().unwrap();
        assert_eq!(image.snapshot(), None);
        image.unsaved();
        assert_eq!(image.snapshot(), Some(with_the_reference.clone()));

        let mut third = amd64_image(0x2100);
        let image = loaded(&mut third);
        assert_eq!(image.restore(&without_the_reference), Ok(2));
        assert_eq!(image.restore(&with_the_reference), Ok(3));
    }

    #[test]
    fn malformed_saved_answers_are_refused_whole() {
        let mut memory = amd64_image(0x2100);
        let image = loaded(&mut memory);
        image.find(b"anchor");
        let saved = image.snapshot().unwrap();
        let mut fresh = amd64_image(0x2100);
        let image = loaded(&mut fresh);
        let wrong_magic = [&b"EQLA\x02"[..], &saved[5..]].concat();
        let unknown_kind = [&saved[..5], &[9u8][..]].concat();
        let huge_count = [&saved[..5], &[1u8, 0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff][..]].concat();
        let repeated_hit = [
            &saved[..5],
            &[1u8, 0, 0x21, 0, 0, 2, 0, 0, 0, 0x40, 0x10, 0, 0, 0x40, 0x10, 0, 0][..],
        ]
        .concat();
        let hit_past_the_end = [&saved[..5], &[1u8, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0x30, 0, 0][..]].concat();
        let target_past_the_end = [&saved[..5], &[1u8, 0, 0x30, 0, 0, 0, 0, 0, 0][..]].concat();
        let outside_literals = [
            &saved[..5],
            &[0u8, 2, 0, 0, 0, b'P', b'E', 1, 0, 0, 0, 0x80, 0, 0, 0][..],
        ]
        .concat();
        for bad in [
            &saved[..saved.len() - 1],
            &wrong_magic[..],
            &unknown_kind[..],
            &huge_count[..],
            &hit_past_the_end[..],
            &target_past_the_end[..],
            &b""[..],
        ] {
            assert_eq!(image.restore(bad), Err(super::MalformedAnswers));
        }
        assert_eq!(image.restore(&repeated_hit), Err(super::MalformedAnswers));
        assert_eq!(image.find(b"anchor"), [image.base + 0x2100]);
        assert_eq!(image.restore(&outside_literals), Ok(1));
        assert!(image.find(b"PE").is_empty());
        assert_eq!(image.restore(&saved), Ok(1));
    }

    fn put_location(memory: &mut [u8], at: usize) {
        let base = memory.as_ptr() as usize;
        memory[0x2400..0x2408].copy_from_slice(b"src/x.rs");
        memory[at..at + 8].copy_from_slice(&(base + 0x2400).to_le_bytes());
        memory[at + 8..at + 16].copy_from_slice(&8usize.to_le_bytes());
        memory[at + 16..at + 20].copy_from_slice(&3u32.to_le_bytes());
        memory[at + 20..at + 24].copy_from_slice(&7u32.to_le_bytes());
    }

    #[test]
    fn saved_column_answers_are_reused_only_while_the_location_is_still_there() {
        let mut first = amd64_image(0x2100);
        put_location(&mut first, 0x2600);
        let image = loaded(&mut first);
        assert_eq!(image.locations_at_column(b"x.rs", 7), [image.base + 0x2600]);
        assert!(image.locations_at_column(b"x.rs", 8).is_empty());
        let saved = image.snapshot().unwrap();

        let mut same = amd64_image(0x2100);
        put_location(&mut same, 0x2600);
        let image = loaded(&mut same);
        assert_eq!(image.restore(&saved), Ok(2));
        assert_eq!(image.locations_at_column(b"x.rs", 7), [image.base + 0x2600]);
        assert!(image.locations_at_column(b"x.rs", 8).is_empty());
        assert_eq!(image.snapshot(), None);

        let mut moved = amd64_image(0x2100);
        put_location(&mut moved, 0x2640);
        let image = loaded(&mut moved);
        assert_eq!(image.restore(&saved), Ok(2));
        assert_eq!(image.locations_at_column(b"x.rs", 7), [image.base + 0x2640]);
        assert!(image.snapshot().is_some());
    }

    #[test]
    fn the_chooser_names_each_outcome() {
        use super::{choose, Chosen, Survivors};
        let check = |n: u32| {
            if n.is_multiple_of(2) {
                Ok(n / 2)
            } else {
                Err(format!("{n} is odd"))
            }
        };
        assert_eq!(choose([1, 4, 5], Survivors::One, check), Chosen::One(2));
        assert_eq!(choose([2, 4], Survivors::One, check), Chosen::Ambiguous(2));
        assert_eq!(choose([4, 4, 3], Survivors::One, check), Chosen::Ambiguous(2));
        assert_eq!(choose([4, 4, 3], Survivors::Agree, check), Chosen::One(2));
        assert_eq!(choose([4, 6], Survivors::Agree, check), Chosen::Ambiguous(2));
        assert_eq!(
            choose([1, 3], Survivors::One, check),
            Chosen::Refused {
                candidates: 2,
                last: "3 is odd".to_owned()
            }
        );
        assert_eq!(choose([], Survivors::One, check), Chosen::NoCandidates);
        assert_eq!(
            choose([1], Survivors::One, check).named("half"),
            Err("half not found (1 candidates, last: 1 is odd)".to_owned())
        );
        assert_eq!(
            choose([2, 6], Survivors::One, check).named("half"),
            Err("half not unique (2 matches)".to_owned())
        );
    }

    #[test]
    fn unique_counts_matches_after_dropping_repeats() {
        use super::unique;
        assert_eq!(unique(vec![7, 7, 7], "entry"), Ok(7));
        assert_eq!(
            unique(vec![9, 3, 9], "entry"),
            Err("entry not unique (2 matches)".to_owned())
        );
        assert_eq!(
            unique(Vec::<usize>::new(), "entry"),
            Err("entry not unique (0 matches)".to_owned())
        );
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
            let location = image.locations_at_column(b"ops/typing.rs", 14)[0];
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
