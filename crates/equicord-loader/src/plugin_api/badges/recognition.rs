use crate::sqlite::Db;
use core::ffi::CStr;
#[cfg(windows)]
use core::ffi::c_void;
use core::sync::atomic::{AtomicU8, AtomicU64, Ordering};
#[cfg(windows)]
use std::ffi::OsString;
#[cfg(windows)]
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;

pub const EQUICORD_DONOR: u8 = 2;
pub const VENCORD_DONOR: u8 = 4;
static FLAGS: AtomicU8 = AtomicU8::new(0);
static USER: AtomicU64 = AtomicU64::new(0);
const DONORS_REFRESH: std::time::Duration = std::time::Duration::from_secs(30 * 60);

#[cfg(windows)]
#[link(name = "urlmon")]
unsafe extern "system" {
    fn URLDownloadToCacheFileW(
        caller: *mut c_void,
        url: *const u16,
        path: *mut u16,
        len: u32,
        reserved: u32,
        callback: *mut c_void,
    ) -> i32;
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
    let mut flags = 0;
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

#[cfg(not(windows))]
pub fn download(url: &str) -> Option<Vec<u8>> {
    crate::api::rest::download_https(url)
}

pub fn start() {
    let Some(root) = crate::phoenix_home() else {
        return;
    };
    let local = Db::open(c":memory:", 2 | 4).and_then(|memory| local_flags(root, &memory));
    let (local_id, flags) = local.map_or((None, 0u8), |(id, f)| (Some(id), f));
    USER.store(local_id.unwrap_or(0), Ordering::Relaxed);
    if flags != 0 {
        FLAGS.store(flags, Ordering::Relaxed);
    }
    std::thread::spawn(move || {
        let memory = Db::open(c":memory:", 2 | 4);
        let id = local_id.map(|v| v.to_string());
        let mut fresh = false;
        loop {
            for (flag, data) in fetch_donors(fresh) {
                if let (Some(memory), Some(id_str)) = (&memory, &id)
                    && flags & flag == 0
                    && memory.int(
                        c"SELECT EXISTS(SELECT 1 FROM json_each(?1) WHERE key=?2)",
                        &[&data, id_str.as_bytes()],
                    ) == Some(1)
                {
                    FLAGS.fetch_or(flag, Ordering::Relaxed);
                }
            }
            fresh = true;
            std::thread::sleep(DONORS_REFRESH);
        }
    });
}

fn fetch_donors(fresh: bool) -> Vec<(u8, Vec<u8>)> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    [
        ("https://badge.equicord.org/badges.json", EQUICORD_DONOR),
        ("https://badges.vencord.dev/badges.json", VENCORD_DONOR),
    ]
    .into_iter()
    .filter_map(|(url, flag)| {
        let url = if fresh {
            format!("{url}?{stamp}")
        } else {
            url.to_owned()
        };
        #[cfg(feature = "quickjs")]
        let data = download(&url)?;
        #[cfg(not(feature = "quickjs"))]
        let data = {
            let response = crate::bridge::fetch_public(serde_json::json!({"method":"GET","path":url})).ok()?;
            if response.status != 200 {
                return None;
            }
            response.bytes
        };
        let ingested = if flag == EQUICORD_DONOR {
            crate::plugin_api::badges::ingest_equicord_donors(&data)
        } else {
            crate::plugin_api::badges::ingest_vencord_donors(&data)
        };
        ingested.then_some((flag, data))
    })
    .collect()
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn refetch() {
    std::thread::spawn(|| {
        let (text, variant) = if fetch_donors(true).len() == 2 {
            ("Successfully refetched badges!", "success")
        } else {
            ("Failed to refetch badges.", "danger")
        };
        let _ = crate::plugins::natives::call("showToast", &serde_json::json!([text, variant]));
    });
}

pub fn flags() -> u8 {
    FLAGS.load(Ordering::Relaxed)
}

pub fn user() -> Option<u64> {
    Some(USER.load(Ordering::Relaxed)).filter(|id| *id != 0)
}
