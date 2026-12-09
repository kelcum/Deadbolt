#[cfg(windows)]
mod imp {
    use std::ffi::c_void;

    type Handle = *mut c_void;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> Handle;
        fn VirtualAlloc(addr: *const c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
        fn VirtualProtect(addr: *const c_void, size: usize, new: u32, old: *mut u32) -> i32;
        fn FlushInstructionCache(process: Handle, addr: *const c_void, size: usize) -> i32;
        fn GetCurrentProcess() -> Handle;
    }

    const MEM_COMMIT_RESERVE: u32 = 0x3000;
    const PAGE_EXECUTE_READWRITE: u32 = 0x40;

    pub fn host_image() -> Option<(usize, usize)> {
        // SAFETY: a null name asks for the process's own executable.
        let base = unsafe { GetModuleHandleW(std::ptr::null()) } as usize;
        if base == 0 {
            return None;
        }
        // PE32+: SizeOfImage is 0x38 into the optional header (0x18 past the PE sig).
        let e_lfanew = unsafe { std::ptr::read_unaligned((base + 0x3C) as *const u32) } as usize;
        let size = unsafe { std::ptr::read_unaligned((base + e_lfanew + 0x18 + 0x38) as *const u32) } as usize;
        (size != 0).then_some((base, size))
    }

    pub fn alloc_exec(size: usize) -> usize {
        // SAFETY: a fresh anonymous allocation.
        let p = unsafe { VirtualAlloc(std::ptr::null(), size, MEM_COMMIT_RESERVE, PAGE_EXECUTE_READWRITE) };
        p as usize
    }

    pub fn alloc_exec_near(near: usize, size: usize) -> usize {
        super::candidates_near(near)
            .find_map(|cand| {
                // SAFETY: fixed-address; VirtualAlloc returns null if already taken.
                let p =
                    unsafe { VirtualAlloc(cand as *const c_void, size, MEM_COMMIT_RESERVE, PAGE_EXECUTE_READWRITE) };
                (!p.is_null()).then_some(p as usize)
            })
            .unwrap_or_else(|| alloc_exec(size))
    }

    /// # Safety
    ///
    /// `addr..addr + bytes.len()` must be mapped code.
    pub unsafe fn write_code(addr: usize, bytes: &[u8]) -> bool {
        let mut old = 0u32;
        if VirtualProtect(addr as *const c_void, bytes.len(), PAGE_EXECUTE_READWRITE, &mut old) == 0 {
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), addr as *mut u8, bytes.len());
        let mut ignored = 0u32;
        VirtualProtect(addr as *const c_void, bytes.len(), old, &mut ignored);
        FlushInstructionCache(GetCurrentProcess(), addr as *const c_void, bytes.len());
        true
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetAsyncKeyState(key: i32) -> i16;
        fn GetForegroundWindow() -> Handle;
        fn GetWindowThreadProcessId(wnd: Handle, pid: *mut u32) -> u32;
        fn PostThreadMessageW(thread: u32, message: u32, wparam: usize, lparam: isize) -> i32;
    }

    pub fn on_hotkey(key: i32, held: &'static [i32], released: &'static [i32], pressed: impl Fn(u32) + Send + 'static) {
        std::thread::spawn(move || {
            // SAFETY: GetAsyncKeyState takes any virtual key code.
            let down = |k| unsafe { GetAsyncKeyState(k) as u16 & 0x8000 != 0 };
            let mut prev = false;
            loop {
                std::thread::sleep(std::time::Duration::from_millis(40));
                let now = down(key);
                if now && !prev && held.iter().all(|&k| down(k)) && !released.iter().any(|&k| down(k)) {
                    let mut pid = 0u32;
                    // SAFETY: GetForegroundWindow may return null; GetWindowThreadProcessId tolerates it.
                    let thread = unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
                    if pid == std::process::id() {
                        pressed(thread);
                    }
                }
                prev = now;
            }
        });
    }

    pub fn quit_thread(thread: u32) -> std::io::Result<()> {
        const WM_QUIT: u32 = 0x0012;
        // SAFETY: WM_QUIT is a thread message and carries no pointers.
        match unsafe { PostThreadMessageW(thread, WM_QUIT, 0, 0) } {
            0 => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        }
    }
}

#[cfg(unix)]
mod imp {
    use std::ffi::{c_int, c_void};

    const PROT_READ: c_int = 0x1;
    const PROT_WRITE: c_int = 0x2;
    const PROT_EXEC: c_int = 0x4;
    const MAP_PRIVATE: c_int = 0x2;
    #[cfg(not(target_os = "macos"))]
    const MAP_ANONYMOUS: c_int = 0x20;
    #[cfg(target_os = "macos")]
    const MAP_ANONYMOUS: c_int = 0x1000;
    #[cfg(target_os = "macos")]
    const MAP_JIT: c_int = 0x800;
    #[cfg(not(target_os = "macos"))]
    const PAGE: usize = 0x1000;

    #[cfg(not(target_os = "macos"))]
    #[repr(C)]
    struct DlPhdrInfo {
        addr: usize,
        name: *const i8,
        phdr: *const Elf64Phdr,
        phnum: u16,
    }

    #[cfg(not(target_os = "macos"))]
    #[repr(C)]
    struct Elf64Phdr {
        p_type: u32,
        p_flags: u32,
        p_offset: u64,
        p_vaddr: u64,
        p_paddr: u64,
        p_filesz: u64,
        p_memsz: u64,
        p_align: u64,
    }

    #[cfg(not(target_os = "macos"))]
    const PT_LOAD: u32 = 1;

    #[cfg(not(target_os = "macos"))]
    const MAP_FIXED_NOREPLACE: c_int = 0x100000;

    extern "C" {
        #[cfg(not(target_os = "macos"))]
        fn mprotect(addr: *mut c_void, len: usize, prot: c_int) -> c_int;
        fn mmap(addr: *mut c_void, len: usize, prot: c_int, flags: c_int, fd: c_int, off: i64) -> *mut c_void;
    }

    #[cfg(not(target_os = "macos"))]
    extern "C" {
        fn munmap(addr: *mut c_void, len: usize) -> c_int;
        fn dl_iterate_phdr(
            callback: extern "C" fn(*mut DlPhdrInfo, usize, *mut c_void) -> c_int,
            data: *mut c_void,
        ) -> c_int;
    }

    // The first object dl_iterate_phdr reports is the main executable. Report its
    // load bias and the end of its last PT_LOAD. Image reads the mapped ranges
    // from the ELF header, so a PT_LOAD must map that header at the bias.
    #[cfg(not(target_os = "macos"))]
    extern "C" fn first_object(info: *mut DlPhdrInfo, _size: usize, data: *mut c_void) -> c_int {
        // SAFETY: the loader hands us a valid info record and phdr array.
        unsafe {
            let info = &*info;
            let (mut end, mut header) = (0, false);
            for i in 0..info.phnum as usize {
                let ph = &*info.phdr.add(i);
                if ph.p_type == PT_LOAD {
                    end = end.max((ph.p_vaddr + ph.p_memsz) as usize);
                    header |= ph.p_offset == 0 && ph.p_vaddr == 0;
                }
            }
            if header {
                *(data as *mut (usize, usize)) = (info.addr, end);
            }
        }
        // Stop after the first object.
        1
    }

    #[cfg(not(target_os = "macos"))]
    pub fn host_image() -> Option<(usize, usize)> {
        let mut span = (0usize, 0usize);
        // SAFETY: standard dl_iterate_phdr call with our callback and out slot.
        unsafe { dl_iterate_phdr(first_object, &mut span as *mut _ as *mut c_void) };
        (span.1 != 0).then_some(span)
    }

    #[cfg(target_os = "macos")]
    #[repr(C)]
    struct MachHeader64 {
        magic: u32,
        cputype: i32,
        cpusubtype: i32,
        filetype: u32,
        ncmds: u32,
        sizeofcmds: u32,
        flags: u32,
        reserved: u32,
    }

    #[cfg(target_os = "macos")]
    #[repr(C)]
    struct SegmentCommand64 {
        cmd: u32,
        cmdsize: u32,
        segname: [u8; 16],
        vmaddr: u64,
        vmsize: u64,
        fileoff: u64,
        filesize: u64,
        maxprot: i32,
        initprot: i32,
        nsects: u32,
        flags: u32,
    }

    #[cfg(target_os = "macos")]
    extern "C" {
        fn _dyld_get_image_header(index: u32) -> *const MachHeader64;
        fn _dyld_get_image_vmaddr_slide(index: u32) -> isize;
        static mach_task_self_: u32;
        fn mach_vm_protect(task: u32, addr: u64, size: u64, set_maximum: i32, prot: c_int) -> c_int;
        fn pthread_jit_write_protect_np(enabled: c_int);
        fn sys_icache_invalidate(start: *mut c_void, len: usize);
    }

    #[cfg(target_os = "macos")]
    static JIT: std::sync::Mutex<Vec<(usize, usize)>> = std::sync::Mutex::new(Vec::new());

    #[cfg(target_os = "macos")]
    pub fn host_image() -> Option<(usize, usize)> {
        const LC_SEGMENT_64: u32 = 0x19;
        // Image 0 is the main executable.
        // SAFETY: _dyld reports image 0 as the main executable; we walk its
        // load commands, which lie right after the header it hands back.
        unsafe {
            let header = _dyld_get_image_header(0);
            if header.is_null() {
                return None;
            }
            let slide = _dyld_get_image_vmaddr_slide(0) as usize;
            let ncmds = (*header).ncmds;
            let mut cmd = (header as *const u8).add(std::mem::size_of::<MachHeader64>());
            let (mut lo, mut hi) = (usize::MAX, 0usize);
            for _ in 0..ncmds {
                let seg = &*(cmd as *const SegmentCommand64);
                if seg.cmd == LC_SEGMENT_64 && !seg.segname.starts_with(b"__PAGEZERO") {
                    lo = lo.min(seg.vmaddr as usize);
                    hi = hi.max((seg.vmaddr + seg.vmsize) as usize);
                }
                cmd = cmd.add(seg.cmdsize as usize);
            }
            (hi > lo).then(|| (lo + slide, hi - lo))
        }
    }

    #[cfg(not(target_os = "macos"))]
    pub fn alloc_exec(size: usize) -> usize {
        // SAFETY: a fresh anonymous mapping.
        let p = unsafe {
            mmap(
                std::ptr::null_mut(),
                size,
                PROT_READ | PROT_WRITE | PROT_EXEC,
                MAP_PRIVATE | MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        if p as isize == -1 {
            0
        } else {
            p as usize
        }
    }

    // Apple silicon only maps W+X with MAP_JIT; write into it through write_code.
    #[cfg(target_os = "macos")]
    pub fn alloc_exec(size: usize) -> usize {
        // SAFETY: a fresh anonymous mapping.
        let p = unsafe {
            mmap(
                std::ptr::null_mut(),
                size,
                PROT_READ | PROT_WRITE | PROT_EXEC,
                MAP_PRIVATE | MAP_ANONYMOUS | MAP_JIT,
                -1,
                0,
            )
        };
        if p as isize == -1 {
            return 0;
        }
        JIT.lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((p as usize, p as usize + size));
        p as usize
    }

    // No MAP_FIXED_NOREPLACE on macOS, and hardened runtime bars RWX anyway.
    #[cfg(target_os = "macos")]
    pub fn alloc_exec_near(_near: usize, size: usize) -> usize {
        alloc_exec(size)
    }

    #[cfg(not(target_os = "macos"))]
    pub fn alloc_exec_near(near: usize, size: usize) -> usize {
        super::candidates_near(near)
            .find(|&cand| {
                // SAFETY: NOREPLACE means the kernel never clobbers an existing
                // mapping; a different return address means the slot was taken.
                let p = unsafe {
                    mmap(
                        cand as *mut c_void,
                        size,
                        PROT_READ | PROT_WRITE | PROT_EXEC,
                        MAP_PRIVATE | MAP_ANONYMOUS | MAP_FIXED_NOREPLACE,
                        -1,
                        0,
                    )
                };
                if p as usize != cand && p as isize != -1 {
                    // SAFETY: unmapping the mapping we just created elsewhere.
                    unsafe { munmap(p, size) };
                }
                p as usize == cand
            })
            .unwrap_or_else(|| alloc_exec(size))
    }

    // x86 keeps I/D caches coherent, so no explicit flush after the write.
    /// # Safety
    ///
    /// `addr..addr + bytes.len()` must be mapped code.
    #[cfg(not(target_os = "macos"))]
    pub unsafe fn write_code(addr: usize, bytes: &[u8]) -> bool {
        let start = addr & !(PAGE - 1);
        let len = (addr + bytes.len() - start).div_ceil(PAGE) * PAGE;
        if mprotect(start as *mut c_void, len, PROT_READ | PROT_WRITE | PROT_EXEC) != 0 {
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), addr as *mut u8, bytes.len());
        mprotect(start as *mut c_void, len, PROT_READ | PROT_EXEC);
        true
    }

    // No W+X outside MAP_JIT: VM_PROT_COPY maps a private RW copy, executable again after the restore.
    /// # Safety
    ///
    /// `addr..addr + bytes.len()` must be mapped code.
    #[cfg(target_os = "macos")]
    pub unsafe fn write_code(addr: usize, bytes: &[u8]) -> bool {
        const VM_PROT_READ: c_int = 0x1;
        const VM_PROT_WRITE: c_int = 0x2;
        const VM_PROT_EXECUTE: c_int = 0x4;
        const VM_PROT_COPY: c_int = 0x10;
        let end = addr + bytes.len();
        let jit = JIT
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|&(lo, hi)| lo <= addr && end <= hi);
        if jit {
            pthread_jit_write_protect_np(0);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), addr as *mut u8, bytes.len());
            pthread_jit_write_protect_np(1);
        } else {
            let (task, len) = (mach_task_self_, bytes.len() as u64);
            if mach_vm_protect(task, addr as u64, len, 0, VM_PROT_READ | VM_PROT_WRITE | VM_PROT_COPY) != 0 {
                return false;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), addr as *mut u8, bytes.len());
            mach_vm_protect(task, addr as u64, len, 0, VM_PROT_READ | VM_PROT_EXECUTE);
        }
        sys_icache_invalidate(addr as *mut c_void, bytes.len());
        true
    }
}

pub use imp::{alloc_exec, alloc_exec_near, host_image, write_code};

// Within +/-2GB of `near`, so a relocated rip-relative operand still reaches.
#[cfg(not(target_os = "macos"))]
fn candidates_near(near: usize) -> impl Iterator<Item = usize> {
    const GRAN: usize = 0x10000;
    const RANGE: usize = 0x7000_0000;
    let (lo, hi) = (near.saturating_sub(RANGE), near.saturating_add(RANGE));
    (0..(2 * RANGE / GRAN))
        .flat_map(move |i| {
            [
                (near & !(GRAN - 1)).wrapping_sub(i * GRAN),
                ((near + GRAN - 1) & !(GRAN - 1)).wrapping_add(i * GRAN),
            ]
        })
        .filter(move |&cand| lo <= cand && cand <= hi && cand != 0)
}

#[cfg(windows)]
pub use imp::{on_hotkey, quit_thread};

#[cfg(windows)]
pub fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    text.as_ref().encode_wide().chain([0]).collect()
}

#[cfg(test)]
mod tests {
    #[cfg(not(target_os = "macos"))]
    #[test]
    fn near_candidates_alternate_down_and_up_and_skip_zero() {
        use super::candidates_near;
        assert_eq!(
            candidates_near(0x1_0000_8000).take(4).collect::<Vec<_>>(),
            [0x1_0000_0000, 0x1_0001_0000, 0xFFFF_0000, 0x1_0002_0000]
        );
        assert_eq!(candidates_near(0x8000).next(), Some(0x10000));
        assert!(candidates_near(0x8000).all(|candidate| candidate != 0));
    }

    #[cfg(windows)]
    #[test]
    fn wide_text_ends_in_one_nul_and_keeps_surrogate_pairs() {
        use super::wide;
        assert_eq!(wide(""), [0]);
        assert_eq!(wide("aé😀"), [0x61, 0xE9, 0xD83D, 0xDE00, 0]);
        assert_eq!(wide(std::path::Path::new(r"C:\x")), [0x43, 0x3A, 0x5C, 0x78, 0]);
    }
}
