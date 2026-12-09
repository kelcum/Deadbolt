// Drops DNS lookups for Discord's dedicated telemetry hosts (Sentry, metrics)
// before a socket opens. Only dedicated analytics subdomains, never the shared API host.
// Phoenix resolves hosts through the platform getaddrinfo: ws2_32 on Windows, libc on Linux.

use std::borrow::Cow;
use std::ffi::{c_char, c_int, c_void, CStr};

use discord_types::shared::routes::SCIENCE_HOST;

use crate::api::settings_model::{Choices, Kind, Literal, Setting, ANALYTICS};
use crate::plugins::{Dev, Plugin};
use crate::utils::hook::{Hook, HookFn, Trampoline};

#[cfg(any(windows, target_os = "linux"))]
pub mod events;

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
}

#[cfg(not(windows))]
#[link(name = "dl")]
extern "C" {
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
}

#[cfg(not(windows))]
const RTLD_DEFAULT: *mut c_void = std::ptr::null_mut();

#[cfg(windows)]
const HOST_NOT_FOUND: c_int = 11001;
#[cfg(not(windows))]
const HOST_NOT_FOUND: c_int = -2;

const BADGES: &str = "plugins.NoTrack.allowBadgeTracking";

type GetAddrInfo = extern "C" fn(*const c_char, *const c_char, *const c_void, *mut *mut c_void) -> c_int;
#[cfg(windows)]
type GetAddrInfoW = extern "C" fn(*const u16, *const u16, *const c_void, *mut *mut c_void) -> c_int;

static GAI_TRAMP: Trampoline<GetAddrInfo> = Trampoline::new();
#[cfg(windows)]
static GAIW_TRAMP: Trampoline<GetAddrInfoW> = Trampoline::new();

#[cfg_attr(not(windows), allow(dead_code))]
pub static PLUGIN: Plugin = define_plugin! {
    name: "NoTrack",
    description: "Block Discord's analytics and Sentry crash reporting.",
    authors: &[
        Dev { name: "Cynosphere", id: 150745989836308480 },
        Dev { name: "V", id: 343383572805058560 },
        Dev { name: "Nuckyz", id: 235834946571337729 },
        Dev { name: "arrow", id: 958158495302176778 },
        Dev { name: "Cramber", id: 342564015974907914 },
    ],
    required: true,
    tags: &["Privacy"],
    settings: &[
        Setting {
            key: ANALYTICS.key,
            label: ANALYTICS.label,
            description: "",
            default: Literal::Bool(ANALYTICS.default),
            choices: Choices::Free,
            restart_needed: false,
            hidden: false,
            requires: None,
            kind: Kind::Plain,
            placeholder: "",
            validated: false,
        },
        Setting {
            key: BADGES,
            label: "Allow Badge Tracking",
            description: "Still send the events badges need, like hours played and hours streamed",
            default: Literal::Bool(true),
            choices: Choices::Free,
            restart_needed: false,
            hidden: false,
            requires: Some(ANALYTICS.key),
            kind: Kind::Plain,
            placeholder: "",
            validated: false,
        },
    ],
};

fn is_analytics_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let under = |root: &str| host == root || host.ends_with(&[".", root].concat());
    under("sentry.io") || under("vibeyard.tools") || host == SCIENCE_HOST
}

/// # Safety
///
/// `result` is null or a valid out pointer.
unsafe fn block_if_analytics<'a>(host: impl FnOnce() -> Cow<'a, str>, result: *mut *mut c_void) -> bool {
    let blocked = ANALYTICS.get() && is_analytics_host(&host());
    if blocked && !result.is_null() {
        // SAFETY: result is non-null and the caller vouches it is a valid out pointer.
        unsafe { *result = std::ptr::null_mut() };
    }
    blocked
}

extern "C" fn getaddrinfo_detour(
    node: *const c_char,
    service: *const c_char,
    hints: *const c_void,
    result: *mut *mut c_void,
) -> c_int {
    // SAFETY: set before the entry is patched.
    let orig = unsafe { GAI_TRAMP.original() };
    if node.is_null() {
        return orig(node, service, hints, result);
    }
    // SAFETY: getaddrinfo's node name is a NUL-terminated C string when non-null, and its result a valid out pointer.
    if unsafe { block_if_analytics(|| CStr::from_ptr(node).to_string_lossy(), result) } {
        return HOST_NOT_FOUND;
    }
    orig(node, service, hints, result)
}

#[cfg(windows)]
extern "C" fn getaddrinfow_detour(
    node: *const u16,
    service: *const u16,
    hints: *const c_void,
    result: *mut *mut c_void,
) -> c_int {
    // SAFETY: set before the entry is patched.
    let orig = unsafe { GAIW_TRAMP.original() };
    if node.is_null() {
        return orig(node, service, hints, result);
    }
    let host = || {
        let mut len = 0usize;
        // SAFETY: a NUL-terminated wide string per the GetAddrInfoW contract.
        while unsafe { *node.add(len) } != 0 {
            len += 1;
        }
        // SAFETY: len counts the code units up to the terminator.
        Cow::Owned(String::from_utf16_lossy(unsafe {
            std::slice::from_raw_parts(node, len)
        }))
    };
    // SAFETY: node is non-null here, and ppResult is a valid out pointer per the GetAddrInfoW contract.
    if unsafe { block_if_analytics(host, result) } {
        return HOST_NOT_FOUND;
    }
    orig(node, service, hints, result)
}

enum ExportRefusal {
    NotFound,
    Hook(String),
}

/// # Safety
///
/// `detour` has the ABI of the resolver export `name`.
unsafe fn hook_export<F: HookFn>(
    module: *mut c_void,
    name: &CStr,
    slot: &Trampoline<F>,
    detour: F,
) -> Result<Hook, ExportRefusal> {
    // SAFETY: GetProcAddress for a known ws2_32 export.
    #[cfg(windows)]
    let target = unsafe { GetProcAddress(module, name.as_ptr().cast()) } as usize;
    // SAFETY: dlsym with RTLD_DEFAULT for a known libc export.
    #[cfg(not(windows))]
    let target = unsafe { dlsym(module, name.as_ptr()) } as usize;
    if target == 0 {
        return Err(ExportRefusal::NotFound);
    }
    // SAFETY: the resolver export has a relocatable prologue; the detour matches its ABI.
    unsafe { Hook::install(target, slot, detour) }.map_err(ExportRefusal::Hook)
}

pub fn install() -> String {
    #[cfg(windows)]
    let module = {
        let name = crate::utils::sys::wide("ws2_32.dll");
        // SAFETY: a null-terminated module name; the host loads ws2_32 for its sockets.
        let module = unsafe { GetModuleHandleW(name.as_ptr()) };
        if module.is_null() {
            return "notrack: ws2_32 not loaded".to_owned();
        }
        module
    };
    #[cfg(not(windows))]
    let module = RTLD_DEFAULT;

    let mut hooked = Vec::new();
    // SAFETY: the detour has getaddrinfo's ABI.
    match unsafe { hook_export(module, c"getaddrinfo", &GAI_TRAMP, getaddrinfo_detour) } {
        Ok(_) => hooked.push("getaddrinfo"),
        Err(ExportRefusal::Hook(err)) => return format!("notrack: getaddrinfo hook failed: {err}"),
        Err(ExportRefusal::NotFound) => return "notrack: getaddrinfo not found".to_owned(),
    }
    // SAFETY: the detour has GetAddrInfoW's ABI.
    #[cfg(windows)]
    match unsafe { hook_export(module, c"GetAddrInfoW", &GAIW_TRAMP, getaddrinfow_detour) } {
        Ok(_) => hooked.push("GetAddrInfoW"),
        Err(ExportRefusal::Hook(err)) => crate::log(&format!("notrack: GetAddrInfoW hook failed: {err}")),
        Err(ExportRefusal::NotFound) => {}
    }
    format!("notrack: telemetry DNS block installed ({})", hooked.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_dedicated_analytics_hosts_are_blocked() {
        for host in [
            "sentry.io",
            "o123.ingest.sentry.io",
            "VIBEYARD.TOOLS.",
            "science.discord.com",
        ] {
            assert!(is_analytics_host(host));
        }
        for host in [
            "discord.com",
            "gateway.discord.gg",
            "notsentry.io",
            "sentry.io.example.org",
        ] {
            assert!(!is_analytics_host(host));
        }
    }
}
