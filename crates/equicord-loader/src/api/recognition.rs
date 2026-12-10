use core::ffi::{c_char, c_void, CStr};
use core::sync::atomic::{AtomicU8, Ordering};
#[cfg(windows)]
use std::ffi::OsString;
#[cfg(windows)]
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

const CONTRIBUTORS: &[u64] = include!("contributors.rs");
pub const CONTRIBUTOR: u8 = 1;
pub const EQUICORD_DONOR: u8 = 2;
pub const VENCORD_DONOR: u8 = 4;
static FLAGS: AtomicU8 = AtomicU8::new(0);

#[cfg_attr(windows, link(name = "winsqlite3"))]
#[cfg_attr(
    target_os = "linux",
    link(name = "libsqlite3.so.0", kind = "dylib", modifiers = "+verbatim")
)]
#[cfg_attr(target_os = "macos", link(name = "sqlite3"))]
extern "C" {
    fn sqlite3_open_v2(path: *const c_char, db: *mut *mut c_void, flags: i32, vfs: *const c_char) -> i32;
    fn sqlite3_close(db: *mut c_void) -> i32;
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        len: i32,
        stmt: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> i32;
    fn sqlite3_bind_text(stmt: *mut c_void, index: i32, text: *const c_char, len: i32, destroy: *const c_void) -> i32;
    fn sqlite3_step(stmt: *mut c_void) -> i32;
    fn sqlite3_column_int64(stmt: *mut c_void, index: i32) -> i64;
    fn sqlite3_finalize(stmt: *mut c_void) -> i32;
}

#[cfg(windows)]
#[link(name = "urlmon")]
extern "system" {
    fn URLDownloadToCacheFileW(
        caller: *mut c_void,
        url: *const u16,
        path: *mut u16,
        len: u32,
        reserved: u32,
        callback: *mut c_void,
    ) -> i32;
}

struct Db(*mut c_void);

impl Drop for Db {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns the SQLite connection.
        unsafe { sqlite3_close(self.0) };
    }
}

impl Db {
    fn open(path: &CStr, flags: i32) -> Option<Self> {
        let mut db = std::ptr::null_mut();
        // SAFETY: the SQLite output slot and NUL-terminated path live through the call.
        let result = unsafe { sqlite3_open_v2(path.as_ptr(), &mut db, flags, std::ptr::null()) };
        let connection = Self(db);
        (result == 0).then_some(connection)
    }

    fn int(&self, sql: &CStr, args: &[&[u8]]) -> Option<i64> {
        const SQLITE_ROW: i32 = 100;
        let mut stmt = std::ptr::null_mut();
        // SAFETY: the arguments outlive the statement since it is finalized here.
        unsafe {
            if sqlite3_prepare_v2(self.0, sql.as_ptr(), -1, &mut stmt, std::ptr::null_mut()) != 0 {
                return None;
            }
            let bound = args.iter().enumerate().all(|(i, value)| {
                let Ok(len) = i32::try_from(value.len()) else {
                    return false;
                };
                sqlite3_bind_text(stmt, i as i32 + 1, value.as_ptr().cast(), len, std::ptr::null()) == 0
            });
            let result = (bound && sqlite3_step(stmt) == SQLITE_ROW).then(|| sqlite3_column_int64(stmt, 0));
            sqlite3_finalize(stmt);
            result
        }
    }
}

fn local_flags(root: PathBuf, memory: &Db) -> Option<(u64, u8)> {
    let accounts = std::fs::read(root.join("accounts.json")).ok()?;
    // Phoenix's public account list contains profile fields, not credentials.
    // With multiple saved accounts this file does not identify the active one.
    let id = memory.int(
        c"SELECT json_extract(?1, '$[0].id') WHERE json_array_length(?1) = 1",
        &[&accounts],
    )?;
    let id = u64::try_from(id).ok().filter(|id| *id != 0)?;
    let mut flags = if CONTRIBUTORS.binary_search(&id).is_ok() {
        CONTRIBUTOR
    } else {
        0
    };
    let db_path = root.join("store").join(id.to_string()).join("cache.sqlite");
    let path = std::ffi::CString::new(db_path.to_str()?).ok()?;
    if let Some(cache) = Db::open(&path, 1) {
        const MEMBER_ROLE: &CStr = c"SELECT EXISTS(SELECT 1 FROM members, json_each(CAST(members.v AS TEXT), '$.roles') WHERE members.k=?1 AND CAST(json_each.value AS TEXT)=?2)";
        for (guild, role, flag) in [
            (1173279886065029291u64, b"1173316879083896912", EQUICORD_DONOR),
            (1015060230222131221u64, b"1042507929485586532", VENCORD_DONOR),
        ] {
            let key = format!("{guild:020}:{id:020}");
            if cache.int(MEMBER_ROLE, &[key.as_bytes(), role]) == Some(1) {
                flags |= flag;
            }
        }
    }
    Some((id, flags))
}

#[cfg(windows)]
pub fn download(url: &str) -> Option<Vec<u8>> {
    let url: Vec<u16> = url.encode_utf16().chain([0]).collect();
    let mut path = [0u16; 1024];
    // SAFETY: URLMon fills the caller-owned UTF-16 path with its cached download.
    let result = unsafe {
        URLDownloadToCacheFileW(
            std::ptr::null_mut(),
            url.as_ptr(),
            path.as_mut_ptr(),
            path.len() as u32,
            0,
            std::ptr::null_mut(),
        )
    };
    if result < 0 {
        return None;
    }
    let len = path.iter().position(|&value| value == 0)?;
    std::fs::read(OsString::from_wide(&path[..len])).ok()
}

#[cfg(target_os = "macos")]
pub fn download(url: &str) -> Option<Vec<u8>> {
    crate::api::rest::download_https(url)
}

pub fn start() {
    #[cfg(windows)]
    let root = {
        let Some(root) = std::env::var_os("LOCALAPPDATA") else {
            return;
        };
        PathBuf::from(root).join("DiscordPhoenix")
    };
    #[cfg(target_os = "linux")]
    let root = {
        let Some(config) = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        else {
            return;
        };
        config.join("discord-phoenix")
    };
    #[cfg(target_os = "macos")]
    let root = {
        let Some(home) = std::env::var_os("HOME") else {
            return;
        };
        PathBuf::from(home).join("Library/Application Support/libdiscord")
    };
    let local = Db::open(c":memory:", 2 | 4).and_then(|memory| local_flags(root, &memory));
    let (local_id, flags) = local.map_or((None, 0u8), |(id, f)| (Some(id), f));
    if flags != 0 {
        FLAGS.store(flags, Ordering::Relaxed);
    }
    // Always download public donor badge registries even when `accounts.json` has 0 or
    // multiple saved accounts so Equicord/Vencord donor badges show on all profiles.
    #[cfg(any(windows, target_os = "macos"))]
    std::thread::spawn(move || {
        let memory = Db::open(c":memory:", 2 | 4);
        let id = local_id.map(|v| v.to_string());
        for (url, flag, is_equicord) in [
            ("https://badge.equicord.org/badges.json", EQUICORD_DONOR, true),
            ("https://badges.vencord.dev/badges.json", VENCORD_DONOR, false),
        ] {
            if let Some(data) = download(url) {
                if is_equicord {
                    crate::api::badges::ingest_equicord_donors(&data);
                } else {
                    crate::api::badges::ingest_vencord_donors(&data);
                }
                if let (Some(ref memory), Some(ref id_str)) = (&memory, &id) {
                    if flags & flag == 0
                        && memory.int(
                            c"SELECT EXISTS(SELECT 1 FROM json_each(?1) WHERE key=?2)",
                            &[&data, id_str.as_bytes()],
                        ) == Some(1)
                    {
                        FLAGS.fetch_or(flag, Ordering::Relaxed);
                    }
                }
            }
        }
    });
}

pub fn flags() -> u8 {
    FLAGS.load(Ordering::Relaxed)
}
