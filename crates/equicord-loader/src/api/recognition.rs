use core::ffi::{c_char, c_void, CStr};
use core::sync::atomic::{AtomicU8, Ordering};
#[cfg(windows)]
use std::ffi::OsString;
#[cfg(windows)]
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

use discord_types::shared::ids::{GuildId, RoleId, UserId};
use discord_types::stores::cache::member_key;

const CONTRIBUTORS: &[u64] = include!("contributors.rs");
pub const CONTRIBUTOR: u8 = 1;
pub const EQUICORD_DONOR: u8 = 2;
pub const VENCORD_DONOR: u8 = 4;
const EQUICORD_GUILD: GuildId = GuildId::new(1173279886065029291);
const EQUICORD_DONOR_ROLE: RoleId = RoleId::new(1173316879083896912);
const VENCORD_GUILD: GuildId = GuildId::new(1015060230222131221);
const VENCORD_DONOR_ROLE: RoleId = RoleId::new(1042507929485586532);
static FLAGS: AtomicU8 = AtomicU8::new(0);
pub(crate) const SQLITE_OPEN_READONLY: i32 = 1;
const SQLITE_OPEN_READWRITE: i32 = 2;
const SQLITE_OPEN_CREATE: i32 = 4;

#[cfg_attr(windows, link(name = "winsqlite3"))]
#[cfg_attr(
    target_os = "linux",
    link(name = "libsqlite3.so.0", kind = "dylib", modifiers = "+verbatim")
)]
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
    fn sqlite3_column_blob(stmt: *mut c_void, index: i32) -> *const u8;
    fn sqlite3_column_bytes(stmt: *mut c_void, index: i32) -> i32;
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

pub(crate) struct Db(*mut c_void);

impl Drop for Db {
    fn drop(&mut self) {
        // SAFETY: this wrapper owns the SQLite connection.
        unsafe { sqlite3_close(self.0) };
    }
}

impl Db {
    pub(crate) fn open(path: &CStr, flags: i32) -> Option<Self> {
        let mut db = std::ptr::null_mut();
        // SAFETY: the SQLite output slot and NUL-terminated path live through the call.
        let result = unsafe { sqlite3_open_v2(path.as_ptr(), &mut db, flags, std::ptr::null()) };
        let connection = Self(db);
        (result == 0).then_some(connection)
    }

    fn int(&self, sql: &CStr, args: &[&[u8]]) -> Option<i64> {
        // SAFETY: the column is read while the statement is on its row.
        self.query(sql, args, |stmt| unsafe { sqlite3_column_int64(stmt, 0) })?
            .into_iter()
            .next()
    }

    pub(crate) fn values(&self, sql: &CStr, args: &[&[u8]]) -> Vec<Vec<u8>> {
        // SAFETY: the column is read while the statement is on its row, and SQLite
        // returns the length of the bytes it points at.
        let read = |stmt: *mut c_void| unsafe {
            let bytes = sqlite3_column_blob(stmt, 0);
            let len = usize::try_from(sqlite3_column_bytes(stmt, 0)).unwrap_or(0);
            match bytes.is_null() || len == 0 {
                true => Vec::new(),
                false => std::slice::from_raw_parts(bytes, len).to_vec(),
            }
        };
        self.query(sql, args, read).unwrap_or_default()
    }

    fn query<T>(&self, sql: &CStr, args: &[&[u8]], mut read: impl FnMut(*mut c_void) -> T) -> Option<Vec<T>> {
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
            let mut rows = Vec::new();
            while bound && sqlite3_step(stmt) == SQLITE_ROW {
                rows.push(read(stmt));
            }
            sqlite3_finalize(stmt);
            bound.then_some(rows)
        }
    }
}

fn local_flags(root: PathBuf, memory: &Db) -> Option<(UserId, u8)> {
    let accounts = std::fs::read(root.join("accounts.json")).ok()?;
    // Phoenix's public account list contains profile fields, not credentials.
    // With multiple saved accounts this file does not identify the active one.
    let id = memory.int(
        c"SELECT json_extract(?1, '$[0].id') WHERE json_array_length(?1) = 1",
        &[&accounts],
    )?;
    let id = u64::try_from(id).ok().filter(|id| *id != 0).map(UserId::new)?;
    let mut flags = if CONTRIBUTORS.binary_search(&id.get()).is_ok() {
        CONTRIBUTOR
    } else {
        0
    };
    let db_path = root.join("store").join(id.to_string()).join("cache.sqlite");
    let path = std::ffi::CString::new(db_path.to_str()?).ok()?;
    if let Some(cache) = Db::open(&path, SQLITE_OPEN_READONLY) {
        const MEMBER_ROLE: &CStr = c"SELECT EXISTS(SELECT 1 FROM members, json_each(CAST(members.v AS TEXT), '$.roles') WHERE members.k=?1 AND CAST(json_each.value AS TEXT)=?2)";
        for (guild, role, flag) in [
            (EQUICORD_GUILD, EQUICORD_DONOR_ROLE, EQUICORD_DONOR),
            (VENCORD_GUILD, VENCORD_DONOR_ROLE, VENCORD_DONOR),
        ] {
            let key = member_key(guild, id);
            let role = role.to_string();
            if cache.int(MEMBER_ROLE, &[key.as_bytes(), role.as_bytes()]) == Some(1) {
                flags |= flag;
            }
        }
    }
    Some((id, flags))
}

#[cfg(windows)]
pub fn download(url: &str) -> Option<Vec<u8>> {
    let url = crate::utils::sys::wide(url);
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

pub fn start() {
    let Some(root) = crate::phoenix_dir() else {
        return;
    };
    let Some(memory) = Db::open(c":memory:", SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE) else {
        return;
    };
    let Some((_id, flags)) = local_flags(root, &memory) else {
        return;
    };
    FLAGS.store(flags, Ordering::Relaxed);
    // Public registries are downloaded whole. The account ID stays in this process.
    #[cfg(windows)]
    std::thread::spawn(move || {
        let Some(memory) = Db::open(c":memory:", SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE) else {
            return;
        };
        let id = _id.to_string();
        for (url, flag) in [
            ("https://badge.equicord.org/badges.json", EQUICORD_DONOR),
            ("https://badges.vencord.dev/badges.json", VENCORD_DONOR),
        ] {
            if flags & flag != 0 {
                continue;
            }
            if let Some(data) = download(url) {
                if memory.int(
                    c"SELECT EXISTS(SELECT 1 FROM json_each(?1) WHERE key=?2)",
                    &[&data, id.as_bytes()],
                ) == Some(1)
                {
                    FLAGS.fetch_or(flag, Ordering::Relaxed);
                }
            }
        }
    });
}

pub fn flags() -> u8 {
    FLAGS.load(Ordering::Relaxed)
}
