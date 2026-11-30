use crate::sys;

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

    #[cfg_attr(unix, allow(dead_code))]
    pub fn find(&self, needle: &[u8]) -> Vec<usize> {
        let haystack = self.bytes();
        let mut out = Vec::new();
        if needle.is_empty() || needle.len() > haystack.len() {
            return out;
        }
        let (first, len) = (needle[0], needle.len());
        for i in 0..=haystack.len() - len {
            if haystack[i] == first && &haystack[i..i + len] == needle {
                out.push(self.base + i);
            }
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
        'scan: for i in 0..=haystack.len() - needle.len() {
            for (j, &b) in needle.iter().enumerate() {
                if mask[j] && haystack[i + j] != b {
                    continue 'scan;
                }
            }
            out.push(self.base + i);
        }
        out
    }

    // Every `lea reg, [rip + disp]` whose effective address is `target`.
    #[cfg_attr(unix, allow(dead_code))]
    pub fn lea_refs(&self, target: usize) -> Vec<usize> {
        let h = self.bytes();
        let mut out = Vec::new();
        for i in 0..h.len().saturating_sub(7) {
            if (h[i] == 0x48 || h[i] == 0x4C) && h[i + 1] == 0x8D && h[i + 2] & 0xC7 == 0x05 {
                let rel = i32::from_le_bytes([h[i + 3], h[i + 4], h[i + 5], h[i + 6]]);
                if (self.base + i).wrapping_add(7).wrapping_add(rel as usize) == target {
                    out.push(self.base + i);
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
