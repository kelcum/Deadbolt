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
    let lib = library(
        args.next_if(|p| p.extension().is_some_and(|e| e == "so" || e == "dylib")),
        LIB,
    );

    #[cfg(target_os = "macos")]
    let target = args.next().unwrap_or_else(|| {
        let dev = PathBuf::from("/Applications/Discord Development.app");
        if dev.exists() {
            dev
        } else {
            PathBuf::from("/Applications/Discord Phoenix.app")
        }
    });
    #[cfg(not(target_os = "macos"))]
    let Some(target) = args.next() else {
        fail("usage: equicord-inject [LIBRARY] <discord-binary> [args...]");
    };
    if !target.exists() {
        fail(format_args!("Discord Phoenix not found at {}", target.display()));
    }

    // The shipped app uses the hardened runtime, which ignores DYLD_INSERT_LIBRARIES.
    #[cfg(target_os = "macos")]
    let target = if target.extension().is_some_and(|e| e == "app") {
        use std::os::unix::fs::MetadataExt;
        let apps = std::env::var_os("HOME")
            .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
            .join("Applications");
        let copy = apps.join("Equicord Phoenix.app");
        let exe_rel = ["Contents/MacOS/Discord Development", "Contents/MacOS/Discord"]
            .into_iter()
            .find(|rel| target.join(rel).exists())
            .unwrap_or("Contents/MacOS/Discord");
        let meta = match std::fs::metadata(target.join(exe_rel)) {
            Ok(meta) => meta,
            Err(err) => fail(format_args!("{} is not Discord Phoenix: {err}", target.display())),
        };
        let stamp = format!("{} {} {} {}", meta.size(), meta.mtime(), exe_rel, lib.display());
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
                let _ = std::fs::remove_dir_all(&copy);
                fail(format_args!("could not prepare {}", copy.display()));
            }
        }
        copy.join(exe_rel)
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
    fail(format_args!("could not launch {}: {err}", target.display()));
}

fn library(given: Option<std::path::PathBuf>, beside_installer: &str) -> std::path::PathBuf {
    let lib = given.unwrap_or_else(|| {
        std::env::current_exe()
            .unwrap_or_else(|err| fail(format_args!("could not find the installer's own path: {err}")))
            .with_file_name(beside_installer)
    });
    let lib = std::fs::canonicalize(&lib).unwrap_or(lib);
    if !lib.exists() {
        fail(format_args!("library not found: {}", lib.display()));
    }
    lib
}

fn fail(message: impl std::fmt::Display) -> ! {
    eprintln!("equicord-inject: {message}");
    std::process::exit(1);
}

#[cfg(windows)]
mod branding;

#[cfg(windows)]
fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--install") => report(
            app_dir().and_then(|app| {
                let loader = std::env::current_exe().map_err(SetupError::NoInstallerPath)?;
                install(&app, &loader.with_file_name("equicord.dll")).map(Some)
            }),
            "installed. Launch Equicord normally.",
        ),
        Some("--uninstall") => report(app_dir().and_then(|app| uninstall(&app)), "uninstalled."),
        _ => launch_and_inject(),
    }
}

#[cfg(windows)]
const LOAD_LIBRARY_SEARCH_APPLICATION_DIR: u16 = 0x0200;

#[cfg(windows)]
#[derive(Debug)]
enum SetupError {
    NoLocalAppData,
    NoInstallerPath(std::io::Error),
    DiscordMissing(std::path::PathBuf),
    LoaderMissing(std::path::PathBuf),
    LoadFlagsNotFound,
    ExeNotWritable(std::io::Error),
    Write(&'static str, std::io::Error),
}

#[cfg(windows)]
impl std::fmt::Display for SetupError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            SetupError::NoLocalAppData => write!(f, "LOCALAPPDATA is not set"),
            SetupError::NoInstallerPath(err) => write!(f, "could not find the installer's own path: {err}"),
            SetupError::DiscordMissing(path) => write!(f, "Discord Phoenix not found at {}", path.display()),
            SetupError::LoaderMissing(path) => write!(f, "{} not found next to the installer", path.display()),
            SetupError::LoadFlagsNotFound => write!(f, "could not locate DependentLoadFlags in Discord.exe"),
            SetupError::ExeNotWritable(err) => write!(
                f,
                "could not open Discord.exe for writing ({err}). Close Discord Phoenix if it is running. Nothing was changed"
            ),
            SetupError::Write(what, err) => write!(f, "could not write {what}: {err}"),
        }
    }
}

#[cfg(windows)]
#[derive(Debug, PartialEq)]
enum Installed {
    Patched { from: DependentFlags, to: DependentFlags },
    AlreadyAllowsAppDir,
}

#[cfg(windows)]
impl std::fmt::Display for Installed {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Installed::Patched { from, to } => write!(f, "DependentLoadFlags {:#06x} -> {:#06x}", from.0, to.0),
            Installed::AlreadyAllowsAppDir => write!(f, "DependentLoadFlags already allows the app dir"),
        }
    }
}

#[cfg(windows)]
#[derive(Debug, PartialEq)]
enum Uninstalled {
    Restored(DependentFlags),
    OtherFlags(DependentFlags),
    OtherBuild,
    NoRecord,
}

#[cfg(windows)]
impl std::fmt::Display for Uninstalled {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Uninstalled::Restored(flags) => write!(f, "restored DependentLoadFlags to {:#06x}", flags.0),
            Uninstalled::OtherFlags(flags) => write!(
                f,
                "Discord.exe has other DependentLoadFlags ({:#06x}) than the install wrote, left its DependentLoadFlags alone",
                flags.0
            ),
            Uninstalled::OtherBuild => write!(
                f,
                "Discord.exe is not the build that was patched, left its DependentLoadFlags alone"
            ),
            Uninstalled::NoRecord => write!(f, "no install record, left DependentLoadFlags as it is"),
        }
    }
}

#[cfg(windows)]
fn app_dir() -> Result<std::path::PathBuf, SetupError> {
    let local = std::env::var_os("LOCALAPPDATA").ok_or(SetupError::NoLocalAppData)?;
    Ok(std::path::PathBuf::from(local).join("DiscordPhoenix").join("app"))
}

#[cfg(windows)]
fn phoenix_exe(app: &std::path::Path) -> std::path::PathBuf {
    [
        "Discord.exe",
        "DiscordDevelopment.exe",
        "DiscordPTB.exe",
        "DiscordCanary.exe",
    ]
    .iter()
    .map(|name| app.join(name))
    .find(|exe| exe.is_file())
    .unwrap_or_else(|| app.join("Discord.exe"))
}

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct FileOffset(u64);

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct BuildStamp(u32);

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct DependentFlags(u16);

#[cfg(windows)]
impl DependentFlags {
    fn allows_app_dir(self) -> bool {
        self.0 & LOAD_LIBRARY_SEARCH_APPLICATION_DIR != 0
    }

    fn with_app_dir(self) -> DependentFlags {
        DependentFlags(self.0 | LOAD_LIBRARY_SEARCH_APPLICATION_DIR)
    }
}

#[cfg(windows)]
#[derive(Debug, PartialEq)]
struct LoadFlags {
    offset: FileOffset,
    value: DependentFlags,
    build: BuildStamp,
}

#[cfg(windows)]
#[derive(Debug)]
struct SavedFlags {
    offset: FileOffset,
    value: DependentFlags,
    build: Option<BuildStamp>,
}

#[cfg(windows)]
impl SavedFlags {
    fn parse(text: &str) -> Option<SavedFlags> {
        let mut fields = text.split_whitespace();
        let (offset, value) = (fields.next()?.parse().ok()?, fields.next()?.parse().ok()?);
        Some(SavedFlags {
            offset: FileOffset(offset),
            value: DependentFlags(value),
            build: fields.next().and_then(|build| build.parse().ok()).map(BuildStamp),
        })
    }

    fn same_place(&self, now: &LoadFlags) -> bool {
        self.offset == now.offset && self.build.is_none_or(|build| build == now.build)
    }

    fn was_patched_into(&self, now: &LoadFlags) -> bool {
        self.same_place(now) && !self.value.allows_app_dir() && now.value == self.value.with_app_dir()
    }
}

// Discord.exe DependentLoadFlags (load config + 0x4E) and the build's TimeDateStamp.
#[cfg(windows)]
fn load_flags(exe: &std::path::Path) -> Option<LoadFlags> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(exe).ok()?;
    let mut h = vec![0u8; 0x2000];
    f.read_exact(&mut h).ok()?;
    let g16 = |o: usize| Some(u16::from_le_bytes(h.get(o..o.checked_add(2)?)?.try_into().ok()?));
    let g32 = |o: usize| Some(u32::from_le_bytes(h.get(o..o.checked_add(4)?)?.try_into().ok()?));
    let pe = g32(0x3C)? as usize;
    const PE32_PLUS: u16 = 0x20B;
    if !h.starts_with(b"MZ") || h.get(pe..pe.checked_add(4)?)? != b"PE\0\0" || g16(pe.checked_add(24)?)? != PE32_PLUS {
        return None;
    }
    let num_sec = g16(pe.checked_add(6)?)? as usize;
    let build = g32(pe.checked_add(8)?)?;
    let opt = pe.checked_add(24)?;
    let lc_rva = g32(opt + 112 + 10 * 8)? as u64;
    if lc_rva == 0 {
        return None;
    }
    let sec = opt + g16(pe + 20)? as usize;
    let mut lc_off = None;
    for i in 0..num_sec {
        let o = sec + i * 40;
        let (vsize, vaddr, raw) = (g32(o + 8)? as u64, g32(o + 12)? as u64, g32(o + 20)? as u64);
        if vaddr <= lc_rva && lc_rva < vaddr + vsize {
            lc_off = Some(raw + (lc_rva - vaddr));
            break;
        }
    }
    let off = lc_off? + 0x4E;
    f.seek(SeekFrom::Start(off)).ok()?;
    let mut b = [0u8; 2];
    f.read_exact(&mut b).ok()?;
    Some(LoadFlags {
        offset: FileOffset(off),
        value: DependentFlags(u16::from_le_bytes(b)),
        build: BuildStamp(build),
    })
}

#[cfg(windows)]
fn open_for_patching(exe: &std::path::Path) -> Result<std::fs::File, SetupError> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(exe)
        .map_err(SetupError::ExeNotWritable)
}

#[cfg(windows)]
fn write_flags(exe: &mut std::fs::File, off: FileOffset, val: DependentFlags) -> Result<(), SetupError> {
    use std::io::{Seek, SeekFrom, Write};
    exe.seek(SeekFrom::Start(off.0))
        .and_then(|_| exe.write_all(&val.0.to_le_bytes()))
        .and_then(|()| exe.sync_all())
        .map_err(|err| SetupError::Write("Discord.exe", err))
}

#[cfg(windows)]
fn remove_if_present(path: &std::path::Path, what: &'static str) -> Result<(), SetupError> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(SetupError::Write(what, err)),
        _ => Ok(()),
    }
}

#[cfg(windows)]
fn install(app: &std::path::Path, loader: &std::path::Path) -> Result<Installed, SetupError> {
    if !loader.is_file() {
        return Err(SetupError::LoaderMissing(loader.to_owned()));
    }
    let exe = phoenix_exe(app);
    if !exe.is_file() {
        return Err(SetupError::DiscordMissing(exe));
    }
    let LoadFlags {
        offset: off,
        value: val,
        build,
    } = load_flags(&exe).ok_or(SetupError::LoadFlagsNotFound)?;
    let mut patching = open_for_patching(&exe)?;
    let staged = app.join("version.dll.new");
    std::fs::copy(loader, &staged)
        .and_then(|_| std::fs::rename(&staged, app.join("version.dll")))
        .map_err(|err| {
            let _ = std::fs::remove_file(&staged);
            SetupError::Write("version.dll", err)
        })?;
    if val.allows_app_dir() {
        drop(patching);
        branding::install(app, &exe).map_err(|err| SetupError::Write("Equicord branding", err))?;
        return Ok(Installed::AlreadyAllowsAppDir);
    }
    std::fs::write(
        app.join("equicord-loadcfg.bak"),
        format!("{} {} {}", off.0, val.0, build.0),
    )
    .map_err(|err| SetupError::Write("equicord-loadcfg.bak", err))?;
    let patched = val.with_app_dir();
    write_flags(&mut patching, off, patched)?;
    drop(patching);
    branding::install(app, &exe).map_err(|err| SetupError::Write("Equicord branding", err))?;
    Ok(Installed::Patched { from: val, to: patched })
}

#[cfg(windows)]
fn uninstall(app: &std::path::Path) -> Result<Option<Uninstalled>, SetupError> {
    let exe = phoenix_exe(app);
    let bak = app.join("equicord-loadcfg.bak");
    if !exe.is_file() {
        return Err(SetupError::DiscordMissing(exe));
    }
    let saved = std::fs::read_to_string(&bak)
        .ok()
        .and_then(|text| SavedFlags::parse(&text));
    let mut patching = open_for_patching(&exe)?;
    branding::uninstall(app, &mut patching).map_err(|err| SetupError::Write("Equicord branding backup", err))?;
    remove_if_present(&app.join("version.dll"), "version.dll")?;
    let outcome = if let Some(saved) = saved {
        match load_flags(&exe) {
            Some(now) if saved.was_patched_into(&now) => {
                write_flags(&mut patching, now.offset, saved.value)?;
                Some(Uninstalled::Restored(saved.value))
            }
            Some(now) if (now.offset, now.value) == (saved.offset, saved.value) => None,
            Some(now) if saved.same_place(&now) => Some(Uninstalled::OtherFlags(now.value)),
            Some(_) => Some(Uninstalled::OtherBuild),
            None => return Err(SetupError::LoadFlagsNotFound),
        }
    } else if load_flags(&exe).is_some_and(|now| now.value.allows_app_dir()) {
        Some(Uninstalled::NoRecord)
    } else {
        None
    };
    remove_if_present(&bak, "equicord-loadcfg.bak")?;
    Ok(outcome)
}

#[cfg(windows)]
fn report(result: Result<Option<impl std::fmt::Display>, SetupError>, closing: &str) {
    match result {
        Ok(outcome) => {
            if let Some(line) = outcome {
                println!("equicord-inject: {line}");
            }
            println!("equicord-inject: {closing}");
        }
        Err(err) => fail(err),
    }
}

#[cfg(windows)]
fn launch_and_inject() {
    use std::env;
    use std::ffi::{c_void, OsStr, OsString};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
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

    #[repr(C)]
    struct StartupInfo {
        cb: u32,
        strings: [*mut u16; 3],
        placement: [u32; 8],
        show_window: u16,
        reserved_size: u16,
        reserved: *mut u8,
        std_handles: [Handle; 3],
    }

    #[cfg(target_pointer_width = "64")]
    const _: () = assert!(std::mem::size_of::<StartupInfo>() == 104);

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
            startup: *const StartupInfo,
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
        fn GetLastError() -> u32;
    }

    const CREATE_SUSPENDED: u32 = 0x4;
    const MEM_COMMIT_RESERVE: u32 = 0x3000;
    const PAGE_READWRITE: u32 = 0x4;

    fn wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    let dll = library(
        env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll"))),
        "equicord.dll",
    );

    let app = app_dir().unwrap_or_else(|err| fail(err));
    let exe = phoenix_exe(&app);
    if !exe.exists() {
        fail(format_args!("Discord Phoenix is not installed at {}", exe.display()));
    }
    if open_for_patching(&exe).is_ok() {
        if let Err(err) = branding::install(&app, &exe) {
            eprintln!("equicord-inject: could not apply Equicord branding: {err}");
        }
    }

    let exe_w = wide(exe.as_os_str());
    let mut cmd_w = wide(&OsString::from(format!("\"{}\"", exe.display())));
    let dir_w = wide(app.as_os_str());

    let startup = StartupInfo {
        cb: std::mem::size_of::<StartupInfo>() as u32,
        strings: [ptr::null_mut(); 3],
        placement: [0; 8],
        show_window: 0,
        reserved_size: 0,
        reserved: ptr::null_mut(),
        std_handles: [ptr::null_mut(); 3],
    };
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
            &startup,
            &mut info,
        )
    };
    if started == 0 {
        fail(format_args!("could not launch Discord: error {}", unsafe {
            GetLastError()
        }));
    }
    // SAFETY: CreateProcessW succeeded, so both handles are open and owned by nothing else.
    let (process, thread) = unsafe {
        (
            OwnedHandle::from_raw_handle(info.process),
            OwnedHandle::from_raw_handle(info.thread),
        )
    };

    let dll_w = wide(dll.as_os_str());
    let bytes = dll_w.len() * 2;
    // SAFETY: the process was just created suspended; the handle is valid.
    let remote = unsafe {
        VirtualAllocEx(
            process.as_raw_handle(),
            ptr::null(),
            bytes,
            MEM_COMMIT_RESERVE,
            PAGE_READWRITE,
        )
    };
    let kernel32 = unsafe { GetModuleHandleW(wide(OsStr::new("kernel32.dll")).as_ptr()) };
    let load_library = unsafe { GetProcAddress(kernel32, c"LoadLibraryW".as_ptr().cast()) };

    let queued = !remote.is_null()
        && !load_library.is_null()
        && unsafe {
            WriteProcessMemory(
                process.as_raw_handle(),
                remote,
                dll_w.as_ptr().cast(),
                bytes,
                ptr::null_mut(),
            )
        } != 0
        && unsafe { QueueUserAPC(load_library, thread.as_raw_handle(), remote as usize) } != 0;

    if !queued {
        let error = unsafe { GetLastError() };
        // SAFETY: the suspended process we created, torn down since injection failed.
        unsafe { TerminateProcess(process.as_raw_handle(), 1) };
        drop(thread);
        drop(process);
        fail(format_args!("injection failed: error {error}"));
    }

    // SAFETY: resuming the thread runs the queued LoadLibraryW during init.
    unsafe { ResumeThread(thread.as_raw_handle()) };
    drop(thread);
    drop(process);
    println!("equicord-inject: loaded into Discord Phoenix (pid {})", info.process_id);
    if app.join("version.dll").is_file() {
        println!(
            "equicord-inject: version.dll is installed there, so that copy attached first and this one stays idle"
        );
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};

    const SHIPPED_FLAGS: u16 = 0x0800;
    const BUILD: u32 = 0x6000_0001;
    const RECORD: &str = "8286 2048 1610612737";
    const FILE_SHARE_READ: u32 = 1;

    fn discord_exe(build: u32, load_config_rva: u32, flags: u16) -> Vec<u8> {
        let mut exe = vec![0u8; 0x3000];
        let put16 = |exe: &mut [u8], at: usize, value: u16| exe[at..at + 2].copy_from_slice(&value.to_le_bytes());
        let put32 = |exe: &mut [u8], at: usize, value: u32| exe[at..at + 4].copy_from_slice(&value.to_le_bytes());
        exe[..2].copy_from_slice(b"MZ");
        put32(&mut exe, 0x3C, 0x80);
        exe[0x80..0x84].copy_from_slice(b"PE\0\0");
        put16(&mut exe, 0x86, 1);
        put32(&mut exe, 0x88, build);
        put16(&mut exe, 0x98, 0x20B);
        put16(&mut exe, 0x94, 240);
        put32(&mut exe, 0x98 + 192, load_config_rva);
        put32(&mut exe, 0x188 + 8, 0x1000);
        put32(&mut exe, 0x188 + 12, 0x3000);
        put32(&mut exe, 0x188 + 20, 0x2000);
        put16(&mut exe, 0x2000 + (load_config_rva as usize - 0x3000) + 0x4E, flags);
        exe
    }

    fn shipped() -> Vec<u8> {
        discord_exe(BUILD, 0x3010, SHIPPED_FLAGS)
    }

    fn app_with(name: &str, exe: &[u8]) -> (PathBuf, PathBuf) {
        let app = std::env::temp_dir().join(format!("equicord-inject-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&app);
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join("Discord.exe"), exe).unwrap();
        let loader = app.join("equicord.dll");
        std::fs::write(&loader, b"loader bytes").unwrap();
        (app, loader)
    }

    fn hold_like_a_running_image(path: &Path) -> std::fs::File {
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(path)
            .unwrap()
    }

    #[test]
    fn install_patches_the_flags_and_uninstall_puts_every_byte_back() {
        let shipped = shipped();
        let (app, loader) = app_with("roundtrip", &shipped);

        assert_eq!(
            install(&app, &loader).unwrap(),
            Installed::Patched {
                from: DependentFlags(SHIPPED_FLAGS),
                to: DependentFlags(0x0A00)
            }
        );
        let mut patched = shipped.clone();
        patched[0x205E..0x2060].copy_from_slice(&0x0A00u16.to_le_bytes());
        assert_eq!(std::fs::read(app.join("Discord.exe")).unwrap(), patched);
        assert_eq!(std::fs::read(app.join("version.dll")).unwrap(), b"loader bytes");
        assert_eq!(
            std::fs::read_to_string(app.join("equicord-loadcfg.bak")).unwrap(),
            RECORD
        );

        assert_eq!(install(&app, &loader).unwrap(), Installed::AlreadyAllowsAppDir);
        assert_eq!(
            std::fs::read_to_string(app.join("equicord-loadcfg.bak")).unwrap(),
            RECORD
        );

        assert_eq!(
            uninstall(&app).unwrap(),
            Some(Uninstalled::Restored(DependentFlags(SHIPPED_FLAGS)))
        );
        assert_eq!(std::fs::read(app.join("Discord.exe")).unwrap(), shipped);
        assert!(!app.join("version.dll").exists());
        assert!(!app.join("equicord-loadcfg.bak").exists());
        std::fs::remove_dir_all(&app).unwrap();
    }

    #[test]
    fn install_changes_nothing_while_discord_holds_its_exe() {
        let shipped = shipped();
        let (app, loader) = app_with("install-locked", &shipped);
        let running = hold_like_a_running_image(&app.join("Discord.exe"));

        assert!(matches!(install(&app, &loader), Err(SetupError::ExeNotWritable(_))));
        drop(running);
        assert_eq!(std::fs::read(app.join("Discord.exe")).unwrap(), shipped);
        assert!(!app.join("version.dll").exists());
        assert!(!app.join("equicord-loadcfg.bak").exists());
        std::fs::remove_dir_all(&app).unwrap();
    }

    #[test]
    fn install_without_the_loader_leaves_discord_alone() {
        let shipped = shipped();
        let (app, loader) = app_with("no-loader", &shipped);
        std::fs::remove_file(&loader).unwrap();

        assert!(matches!(install(&app, &loader), Err(SetupError::LoaderMissing(_))));
        assert_eq!(std::fs::read(app.join("Discord.exe")).unwrap(), shipped);
        assert!(!app.join("equicord-loadcfg.bak").exists());
        std::fs::remove_dir_all(&app).unwrap();
    }

    #[test]
    fn uninstall_keeps_its_record_while_discord_holds_its_exe() {
        let (app, loader) = app_with("uninstall-locked", &shipped());
        install(&app, &loader).unwrap();
        let installed = std::fs::read(app.join("Discord.exe")).unwrap();
        let running = hold_like_a_running_image(&app.join("Discord.exe"));

        assert!(matches!(uninstall(&app), Err(SetupError::ExeNotWritable(_))));
        drop(running);
        assert_eq!(std::fs::read(app.join("Discord.exe")).unwrap(), installed);
        assert!(app.join("version.dll").exists());
        assert_eq!(
            std::fs::read_to_string(app.join("equicord-loadcfg.bak")).unwrap(),
            RECORD
        );

        uninstall(&app).unwrap();
        assert!(!app.join("equicord-loadcfg.bak").exists());
        std::fs::remove_dir_all(&app).unwrap();
    }

    #[test]
    fn uninstall_does_not_write_into_another_build() {
        let later_builds = [
            (discord_exe(BUILD + 1, 0x3400, SHIPPED_FLAGS), Uninstalled::OtherBuild),
            (discord_exe(BUILD + 1, 0x3400, 0x0A00), Uninstalled::OtherBuild),
            (discord_exe(BUILD + 1, 0x3010, 0x0A00), Uninstalled::OtherBuild),
            (
                discord_exe(BUILD, 0x3010, 0x0100),
                Uninstalled::OtherFlags(DependentFlags(0x0100)),
            ),
        ];
        for (case, (updated, left_alone)) in later_builds.into_iter().enumerate() {
            let (app, loader) = app_with(&format!("updated-{case}"), &shipped());
            install(&app, &loader).unwrap();
            std::fs::write(app.join("Discord.exe"), &updated).unwrap();

            assert_eq!(uninstall(&app).unwrap(), Some(left_alone), "case {case}");
            assert_eq!(std::fs::read(app.join("Discord.exe")).unwrap(), updated, "case {case}");
            assert!(!app.join("version.dll").exists());
            assert!(!app.join("equicord-loadcfg.bak").exists());
            std::fs::remove_dir_all(&app).unwrap();
        }
    }

    #[test]
    fn every_outcome_reads_as_the_injector_prints_it() {
        let installed: Vec<String> = [
            Installed::Patched {
                from: DependentFlags(0x0800),
                to: DependentFlags(0x0A00),
            },
            Installed::AlreadyAllowsAppDir,
        ]
        .iter()
        .map(Installed::to_string)
        .collect();
        assert_eq!(
            installed,
            [
                "DependentLoadFlags 0x0800 -> 0x0a00",
                "DependentLoadFlags already allows the app dir",
            ]
        );
        let uninstalled: Vec<String> = [
            Uninstalled::Restored(DependentFlags(0x0800)),
            Uninstalled::OtherFlags(DependentFlags(0x0100)),
            Uninstalled::OtherBuild,
            Uninstalled::NoRecord,
        ]
        .iter()
        .map(Uninstalled::to_string)
        .collect();
        assert_eq!(
            uninstalled,
            [
                "restored DependentLoadFlags to 0x0800",
                "Discord.exe has other DependentLoadFlags (0x0100) than the install wrote, left its DependentLoadFlags alone",
                "Discord.exe is not the build that was patched, left its DependentLoadFlags alone",
                "no install record, left DependentLoadFlags as it is",
            ]
        );
    }

    #[test]
    fn uninstall_keeps_its_record_when_discord_cannot_be_read() {
        let (app, loader) = app_with("unreadable", &shipped());
        install(&app, &loader).unwrap();
        std::fs::write(app.join("Discord.exe"), b"MZ, cut short by an update").unwrap();

        assert!(matches!(uninstall(&app), Err(SetupError::LoadFlagsNotFound)));
        assert_eq!(
            std::fs::read_to_string(app.join("equicord-loadcfg.bak")).unwrap(),
            RECORD
        );
        std::fs::remove_dir_all(&app).unwrap();
    }

    #[test]
    fn uninstall_restores_from_a_record_without_a_build() {
        let (app, loader) = app_with("old-record", &shipped());
        install(&app, &loader).unwrap();
        std::fs::write(app.join("equicord-loadcfg.bak"), "8286 2048").unwrap();

        uninstall(&app).unwrap();
        assert_eq!(std::fs::read(app.join("Discord.exe")).unwrap(), shipped());
        std::fs::remove_dir_all(&app).unwrap();
    }

    #[test]
    fn setup_without_discord_says_where_it_looked() {
        let (app, loader) = app_with("no-discord", &shipped());
        std::fs::remove_file(app.join("Discord.exe")).unwrap();

        assert!(
            matches!(install(&app, &loader), Err(SetupError::DiscordMissing(path)) if path == app.join("Discord.exe"))
        );
        assert!(matches!(uninstall(&app), Err(SetupError::DiscordMissing(_))));
        assert!(!app.join("version.dll").exists());
        std::fs::remove_dir_all(&app).unwrap();
    }

    #[test]
    fn install_patches_a_development_build() {
        let shipped = shipped();
        let (app, loader) = app_with("development", &shipped);
        std::fs::rename(app.join("Discord.exe"), app.join("DiscordDevelopment.exe")).unwrap();

        install(&app, &loader).unwrap();
        assert_ne!(std::fs::read(app.join("DiscordDevelopment.exe")).unwrap(), shipped);
        uninstall(&app).unwrap();
        assert_eq!(std::fs::read(app.join("DiscordDevelopment.exe")).unwrap(), shipped);
        std::fs::remove_dir_all(&app).unwrap();
    }
}
