#[cfg(not(windows))]
fn main() {
    use std::os::unix::process::CommandExt;
    use std::path::PathBuf;
    use std::process::Command;

    #[cfg(target_os = "macos")]
    const PRELOAD: &str = "DYLD_INSERT_LIBRARIES";
    #[cfg(target_os = "macos")]
    const LIB: &str = "libequicord.dylib";
    #[cfg(not(target_os = "macos"))]
    const PRELOAD: &str = "LD_PRELOAD";
    #[cfg(not(target_os = "macos"))]
    const LIB: &str = "libequicord.so";

    let mut args = std::env::args_os().skip(1).map(PathBuf::from).peekable();
    // A leading .so/.dylib overrides the library shipped beside the installer.
    let lib = if args
        .peek()
        .and_then(|p| p.extension())
        .is_some_and(|e| e == "so" || e == "dylib")
    {
        args.next().unwrap()
    } else {
        std::env::current_exe().unwrap().with_file_name(LIB)
    };
    let lib = std::fs::canonicalize(&lib).unwrap_or(lib);
    if !lib.exists() {
        eprintln!("equicord-inject: library not found: {}", lib.display());
        std::process::exit(1);
    }

    #[cfg(target_os = "macos")]
    let target = args
        .next()
        .unwrap_or_else(|| PathBuf::from("/Applications/Discord Phoenix.app"));
    #[cfg(not(target_os = "macos"))]
    let Some(target) = args.next() else {
        eprintln!("equicord-inject: usage: equicord-inject [LIBRARY] <discord-binary> [args...]");
        std::process::exit(1);
    };
    if !target.exists() {
        eprintln!("equicord-inject: Discord Phoenix not found at {}", target.display());
        std::process::exit(1);
    }

    // The shipped app uses the hardened runtime, which ignores DYLD_INSERT_LIBRARIES.
    #[cfg(target_os = "macos")]
    let target = if target.extension().is_some_and(|e| e == "app") {
        use std::os::unix::fs::MetadataExt;
        let apps = std::env::var_os("HOME")
            .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
            .join("Applications");
        let copy = apps.join("Equicord Phoenix.app");
        let meta = match std::fs::metadata(target.join("Contents/MacOS/Discord")) {
            Ok(meta) => meta,
            Err(err) => {
                eprintln!("equicord-inject: {} is not Discord Phoenix: {err}", target.display());
                std::process::exit(1);
            }
        };
        let stamp = format!("{} {} {}", meta.size(), meta.mtime(), lib.display());
        let stamp_file = copy.join("Contents/Resources/equicord-source");
        let adhoc = Command::new("/usr/bin/codesign")
            .arg("-dv")
            .arg(&copy)
            .output()
            .is_ok_and(|out| String::from_utf8_lossy(&out.stderr).contains("Signature=adhoc"));
        if !adhoc || std::fs::read_to_string(&stamp_file).ok().as_deref() != Some(stamp.as_str()) {
            println!("equicord-inject: copying {} to {}", target.display(), copy.display());
            let _ = std::fs::remove_dir_all(&copy);
            let _ = std::fs::create_dir_all(&apps);
            let ready = Command::new("/usr/bin/ditto")
                .arg(&target)
                .arg(&copy)
                .status()
                .is_ok_and(|s| s.success())
                && std::fs::write(&stamp_file, &stamp).is_ok()
                && [
                    ("LSEnvironment.DYLD_INSERT_LIBRARIES", lib.as_os_str()),
                    ("LSEnvironment.DISCORD_DESKTOP_MALLOC_REEXEC", "1".as_ref()),
                ]
                .iter()
                .all(|(key, value)| {
                    Command::new("/usr/bin/plutil")
                        .arg("-replace")
                        .arg(key)
                        .arg("-string")
                        .arg(value)
                        .arg(copy.join("Contents/Info.plist"))
                        .status()
                        .is_ok_and(|s| s.success())
                })
                && Command::new("/usr/bin/xattr")
                    .arg("-cr")
                    .arg(&copy)
                    .status()
                    .is_ok_and(|s| s.success())
                && Command::new("/usr/bin/codesign")
                    .args(["--force", "--deep", "--sign", "-"])
                    .arg(&copy)
                    .status()
                    .is_ok_and(|s| s.success());
            if !ready {
                eprintln!("equicord-inject: could not prepare {}", copy.display());
                let _ = std::fs::remove_dir_all(&copy);
                std::process::exit(1);
            }
        }
        copy.join("Contents/MacOS/Discord")
    } else {
        target
    };

    let mut cmd = Command::new(&target);
    // AppImages need FUSE; extract-and-run avoids it and keeps the preload valid.
    if target.extension().is_some_and(|e| e.eq_ignore_ascii_case("appimage")) {
        cmd.arg("--appimage-extract-and-run");
    }
    cmd.args(args);
    let preload = match std::env::var_os(PRELOAD) {
        Some(prev) if !prev.is_empty() => {
            let mut s = lib.clone().into_os_string();
            s.push(":");
            s.push(prev);
            s
        }
        _ => lib.clone().into_os_string(),
    };
    cmd.env(PRELOAD, preload);
    let err = cmd.exec();
    eprintln!("equicord-inject: could not launch {}: {err}", target.display());
    std::process::exit(1);
}

#[cfg(windows)]
fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--install") => install(),
        Some("--uninstall") => uninstall(),
        Some("--relaunch") => {
            if let Err(error) = wait_for_previous_client() {
                eprintln!("equicord-inject: relaunch failed: {error}");
                std::process::exit(1);
            }
            launch_and_inject();
        }
        _ => launch_and_inject(),
    }
}

#[cfg(windows)]
fn wait_for_previous_client() -> std::io::Result<()> {
    use std::ffi::c_void;
    use std::io::{Error, ErrorKind};

    #[link(name = "kernel32")]
    extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    const SYNCHRONIZE: u32 = 0x00100000;
    const ERROR_INVALID_PARAMETER: i32 = 87;
    let pid = std::env::args()
        .nth(2)
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|&pid| pid != 0)
        .ok_or_else(|| Error::new(ErrorKind::InvalidInput, "expected a Discord process ID"))?;
    // SAFETY: the handle is requested only for waiting and closed here.
    unsafe {
        let handle = OpenProcess(SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            let error = Error::last_os_error();
            return if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER) {
                Ok(())
            } else {
                Err(error)
            };
        }
        let wait = WaitForSingleObject(handle, u32::MAX);
        let error = Error::last_os_error();
        CloseHandle(handle);
        if wait == 0 {
            Ok(())
        } else {
            Err(error)
        }
    }
}

#[cfg(windows)]
fn app_dir() -> std::path::PathBuf {
    let local = std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA is not set");
    std::path::PathBuf::from(local).join("DiscordPhoenix").join("app")
}

// Discord.exe DependentLoadFlags (load config + 0x4E): file offset and value.
#[cfg(windows)]
fn load_flags(exe: &std::path::Path) -> Option<(u64, u16)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(exe).ok()?;
    let mut h = vec![0u8; 0x2000];
    f.read_exact(&mut h).ok()?;
    let g16 = |o: usize| u16::from_le_bytes(h[o..o + 2].try_into().unwrap());
    let g32 = |o: usize| u32::from_le_bytes(h[o..o + 4].try_into().unwrap());
    let pe = g32(0x3C) as usize;
    let num_sec = g16(pe + 6) as usize;
    let opt = pe + 24;
    let lc_rva = g32(opt + 112 + 10 * 8) as u64;
    if lc_rva == 0 {
        return None;
    }
    let sec = opt + g16(pe + 20) as usize;
    let mut lc_off = None;
    for i in 0..num_sec {
        let o = sec + i * 40;
        let (vsize, vaddr, raw) = (g32(o + 8) as u64, g32(o + 12) as u64, g32(o + 20) as u64);
        if vaddr <= lc_rva && lc_rva < vaddr + vsize {
            lc_off = Some(raw + (lc_rva - vaddr));
            break;
        }
    }
    let off = lc_off? + 0x4E;
    f.seek(SeekFrom::Start(off)).ok()?;
    let mut b = [0u8; 2];
    f.read_exact(&mut b).ok()?;
    Some((off, u16::from_le_bytes(b)))
}

#[cfg(windows)]
fn install() {
    use std::io::{Seek, SeekFrom, Write};
    const APP_DIR: u16 = 0x0200; // LOAD_LIBRARY_SEARCH_APPLICATION_DIR
    let app = app_dir();
    let exe = app.join("Discord.exe");
    let src = std::env::current_exe().unwrap().with_file_name("equicord.dll");
    if !src.exists() {
        return eprintln!("equicord-inject: equicord.dll not found next to the installer");
    }
    let Some((off, val)) = load_flags(&exe) else {
        return eprintln!("equicord-inject: could not locate DependentLoadFlags in Discord.exe");
    };
    if val & APP_DIR == 0 {
        let _ = std::fs::write(app.join("equicord-loadcfg.bak"), format!("{off} {val}"));
        let mut f = std::fs::OpenOptions::new().write(true).open(&exe).unwrap();
        f.seek(SeekFrom::Start(off)).unwrap();
        f.write_all(&(val | APP_DIR).to_le_bytes()).unwrap();
        println!(
            "equicord-inject: DependentLoadFlags {val:#06x} -> {:#06x}",
            val | APP_DIR
        );
    } else {
        println!("equicord-inject: DependentLoadFlags already allows the app dir");
    }
    match std::fs::copy(&src, app.join("version.dll")) {
        Ok(_) => println!("equicord-inject: installed. Launch Discord Phoenix normally."),
        Err(e) => eprintln!("equicord-inject: could not write version.dll: {e}"),
    }
}

#[cfg(windows)]
fn uninstall() {
    use std::io::{Seek, SeekFrom, Write};
    let app = app_dir();
    let bak = app.join("equicord-loadcfg.bak");
    if let Ok(s) = std::fs::read_to_string(&bak) {
        let mut it = s.split_whitespace();
        if let (Some(off), Some(val)) = (
            it.next().and_then(|x| x.parse::<u64>().ok()),
            it.next().and_then(|x| x.parse::<u16>().ok()),
        ) {
            if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(app.join("Discord.exe")) {
                let _ = f.seek(SeekFrom::Start(off));
                let _ = f.write_all(&val.to_le_bytes());
                println!("equicord-inject: restored DependentLoadFlags to {val:#06x}");
            }
        }
        let _ = std::fs::remove_file(&bak);
    }
    let _ = std::fs::remove_file(app.join("version.dll"));
    println!("equicord-inject: uninstalled.");
}

#[cfg(windows)]
fn launch_and_inject() {
    use std::env;
    use std::ffi::{c_void, OsStr, OsString};
    use std::os::windows::ffi::OsStrExt;
    use std::path::PathBuf;
    use std::ptr;

    type Handle = *mut c_void;

    #[repr(C)]
    struct ProcessInformation {
        process: Handle,
        thread: Handle,
        process_id: u32,
        thread_id: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateProcessW(
            application: *const u16,
            command_line: *mut u16,
            process_attributes: *const c_void,
            thread_attributes: *const c_void,
            inherit_handles: i32,
            flags: u32,
            environment: *const c_void,
            directory: *const u16,
            startup: *const c_void,
            info: *mut ProcessInformation,
        ) -> i32;
        fn VirtualAllocEx(process: Handle, addr: *const c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
        fn WriteProcessMemory(
            process: Handle,
            addr: *mut c_void,
            buffer: *const c_void,
            size: usize,
            written: *mut usize,
        ) -> i32;
        fn GetModuleHandleW(name: *const u16) -> Handle;
        fn GetProcAddress(module: Handle, name: *const u8) -> *const c_void;
        fn QueueUserAPC(func: *const c_void, thread: Handle, data: usize) -> u32;
        fn ResumeThread(thread: Handle) -> u32;
        fn TerminateProcess(process: Handle, code: u32) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
        fn GetLastError() -> u32;
    }

    const CREATE_SUSPENDED: u32 = 0x4;
    const MEM_COMMIT_RESERVE: u32 = 0x3000;
    const PAGE_READWRITE: u32 = 0x4;

    fn wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }
    fn fail(message: &str) -> ! {
        eprintln!("equicord-inject: {message}");
        std::process::exit(1);
    }

    let dll = env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll")))
        .unwrap_or_else(|| env::current_exe().unwrap().with_file_name("equicord.dll"));
    let dll = std::fs::canonicalize(&dll).unwrap_or(dll);
    if !dll.exists() {
        fail(&format!("library not found: {}", dll.display()));
    }

    let local = env::var_os("LOCALAPPDATA").unwrap_or_else(|| fail("LOCALAPPDATA is not set"));
    let exe = PathBuf::from(local)
        .join("DiscordPhoenix")
        .join("app")
        .join("Discord.exe");
    if !exe.exists() {
        fail(&format!("Discord Phoenix is not installed at {}", exe.display()));
    }

    let exe_w = wide(exe.as_os_str());
    let mut cmd_w = wide(&OsString::from(format!("\"{}\"", exe.display())));
    let dir_w = wide(exe.parent().unwrap().as_os_str());

    // STARTUPINFOW is 104 bytes on x64; only `cb` matters here.
    let mut startup = [0u8; 104];
    startup[0..4].copy_from_slice(&104u32.to_le_bytes());
    let mut info: ProcessInformation = unsafe { std::mem::zeroed() };

    // SAFETY: standard CreateProcessW with a null-terminated path and command.
    let started = unsafe {
        CreateProcessW(
            exe_w.as_ptr(),
            cmd_w.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            0,
            CREATE_SUSPENDED,
            ptr::null(),
            dir_w.as_ptr(),
            startup.as_ptr().cast(),
            &mut info,
        )
    };
    if started == 0 {
        fail(&format!("could not launch Discord: error {}", unsafe {
            GetLastError()
        }));
    }

    let dll_w = wide(dll.as_os_str());
    let bytes = dll_w.len() * 2;
    // SAFETY: the process was just created suspended; the handle is valid.
    let remote = unsafe { VirtualAllocEx(info.process, ptr::null(), bytes, MEM_COMMIT_RESERVE, PAGE_READWRITE) };
    let kernel32 = unsafe { GetModuleHandleW(wide(OsStr::new("kernel32.dll")).as_ptr()) };
    let load_library = unsafe { GetProcAddress(kernel32, c"LoadLibraryW".as_ptr().cast()) };

    let queued = !remote.is_null()
        && !load_library.is_null()
        && unsafe { WriteProcessMemory(info.process, remote, dll_w.as_ptr().cast(), bytes, ptr::null_mut()) } != 0
        && unsafe { QueueUserAPC(load_library, info.thread, remote as usize) } != 0;

    if !queued {
        let error = unsafe { GetLastError() };
        // SAFETY: the suspended process we created, torn down since injection failed.
        unsafe {
            TerminateProcess(info.process, 1);
            CloseHandle(info.thread);
            CloseHandle(info.process);
        }
        fail(&format!("injection failed: error {error}"));
    }

    // SAFETY: resuming the thread runs the queued LoadLibraryW during init.
    unsafe {
        ResumeThread(info.thread);
        CloseHandle(info.thread);
        CloseHandle(info.process);
    }
    println!("equicord-inject: loaded into Discord Phoenix (pid {})", info.process_id);
}
