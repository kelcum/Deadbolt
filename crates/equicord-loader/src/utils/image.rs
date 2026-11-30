use crate::utils::sys;

pub struct Image {
    pub base: usize,
    pub size: usize,
}

impl Image {
    pub fn host() -> Option<Image> {
        sys::host_image().map(|(base, size)| Image { base, size })
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: a loaded module occupies [base, base + size) of mapped memory.
        unsafe { std::slice::from_raw_parts(self.base as *const u8, self.size) }
    }

    #[cfg(any(windows, target_os = "linux"))]
    pub fn read(&self, addr: usize, len: usize) -> Option<&[u8]> {
        let start = addr.checked_sub(self.base)?;
        self.bytes().get(start..start.checked_add(len)?)
    }

    #[cfg_attr(unix, allow(dead_code))]
    pub fn find(&self, needle: &[u8]) -> Vec<usize> {
        let haystack = self.bytes();
        let mut out = Vec::new();
        if needle.is_empty() || needle.len() > haystack.len() {
            return out;
        }
        let finder = memchr::memmem::Finder::new(needle);
        let mut start = 0;
        while let Some(offset) = finder.find(&haystack[start..]) {
            let offset = start + offset;
            out.push(self.base + offset);
            start = offset + 1;
        }
        out
    }

    pub fn contains_in(&self, start: usize, end: usize, needle: &[u8]) -> bool {
        if needle.is_empty() || start < self.base || end > self.base.saturating_add(self.size) {
            return false;
        }
        let (start, end) = (start - self.base, end - self.base);
        let bytes = self.bytes();
        start <= end
            && end <= bytes.len()
            && end - start >= needle.len()
            && bytes[start..end].windows(needle.len()).any(|w| w == needle)
    }

    // A false in `mask` makes that position a wildcard.
    pub fn find_masked(&self, needle: &[u8], mask: &[bool]) -> Vec<usize> {
        let haystack = self.bytes();
        let mut out = Vec::new();
        if needle.is_empty() || needle.len() != mask.len() || needle.len() > haystack.len() {
            return out;
        }
        let candidates = haystack.len() - needle.len() + 1;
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
        if anchor.is_empty() {
            out.extend((0..candidates).map(|offset| self.base + offset));
            return out;
        }

        let search = &haystack[anchor.start..candidates + anchor.end - 1];
        let finder = memchr::memmem::Finder::new(&needle[anchor]);
        let mut start = 0;
        while let Some(offset) = finder.find(&search[start..]) {
            let offset = start + offset;
            if needle.iter().zip(mask).enumerate().all(|(i, (&byte, &fixed))| {
                !fixed || haystack[offset + i] == byte
            }) {
                out.push(self.base + offset);
            }
            start = offset + 1;
        }
        out
    }

    #[cfg(windows)]
    pub fn code(&self) -> Option<Self> {
        let bytes = self.bytes();
        let dword = |offset: usize| {
            Some(u32::from_le_bytes(bytes.get(offset..offset.checked_add(4)?)?.try_into().ok()?) as usize)
        };
        let pe = dword(0x3c)?;
        if bytes.get(pe..pe.checked_add(4)?)? != b"PE\0\0" {
            return None;
        }
        let size = dword(pe.checked_add(0x1c)?)?;
        let start = dword(pe.checked_add(0x2c)?)?;
        bytes.get(start..start.checked_add(size)?)?;
        Some(Self { base: self.base + start, size })
    }

    // Every `lea reg, [rip + disp]` whose effective address is `target`.
    #[cfg_attr(unix, allow(dead_code))]
    pub fn lea_refs(&self, target: usize) -> Vec<usize> {
        #[cfg(windows)]
        let code = self.code();
        #[cfg(windows)]
        let image = code.as_ref().unwrap_or(self);
        #[cfg(not(windows))]
        let image = self;
        let h = image.bytes();
        let mut out = Vec::new();
        let Some(opcodes) = h.get(1..h.len().saturating_sub(6)) else { return out };
        for i in memchr::memchr_iter(0x8D, opcodes) {
            if (h[i] == 0x48 || h[i] == 0x4C) && h[i + 2] & 0xC7 == 0x05 {
                let rel = i32::from_le_bytes([h[i + 3], h[i + 4], h[i + 5], h[i + 6]]);
                if (image.base + i).wrapping_add(7).wrapping_add(rel as usize) == target {
                    out.push(image.base + i);
                }
            }
        }
        out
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
