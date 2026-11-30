// Phoenix routes all sockets through ws2_32 getaddrinfo, so we drop the DNS lookup
// for Discord's dedicated telemetry hosts (Sentry, metrics) before a socket opens.
// Only dedicated analytics subdomains, never the shared API host.

use std::ffi::{c_void, CStr};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::utils::hook::Hook;
use crate::api::settings_model::{self, ANALYTICS};
use crate::plugins::Plugin;

pub const PLUGIN: Plugin = Plugin {
    name: "NoTrack",
    description: "Block Discord's analytics and Sentry crash reporting.",
    key: "plugins.NoTrack.enabled",
    restart_needed: false,
    required: true,
    enabled_by_default: true,
};

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
}

const WSAHOST_NOT_FOUND: i32 = 11001;

static GAI_TRAMP: AtomicUsize = AtomicUsize::new(0);
static GAIW_TRAMP: AtomicUsize = AtomicUsize::new(0);

fn is_analytics_host(host: &str) -> bool {
    let under = |root: &str| host == root || host.ends_with(&[".", root].concat());
    under("sentry.io") || under("vibeyard.tools") || host == "science.discord.com"
}

extern "system" fn getaddrinfo_detour(
    node: *const u8,
    service: *const u8,
    hints: *const c_void,
    result: *mut *mut c_void,
) -> i32 {
    if !node.is_null() && settings_model::get(ANALYTICS.key) {
        // SAFETY: getaddrinfo's node name is a NUL-terminated C string when non-null.
        let host = unsafe { CStr::from_ptr(node.cast()) }.to_string_lossy().to_lowercase();
        if is_analytics_host(&host) {
            if !result.is_null() {
                // SAFETY: ppResult is a valid out pointer per the getaddrinfo contract.
                unsafe { *result = std::ptr::null_mut() };
            }
            return WSAHOST_NOT_FOUND;
        }
    }
    let orig: extern "system" fn(*const u8, *const u8, *const c_void, *mut *mut c_void) -> i32 =
        unsafe { std::mem::transmute(GAI_TRAMP.load(Ordering::Relaxed)) };
    orig(node, service, hints, result)
}

extern "system" fn getaddrinfow_detour(
    node: *const u16,
    service: *const u16,
    hints: *const c_void,
    result: *mut *mut c_void,
) -> i32 {
    if !node.is_null() && settings_model::get(ANALYTICS.key) {
        let mut len = 0usize;
        // SAFETY: a NUL-terminated wide string per the GetAddrInfoW contract.
        while unsafe { *node.add(len) } != 0 {
            len += 1;
        }
        // SAFETY: len counts the code units up to the terminator.
        let host = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(node, len) })
            .to_lowercase();
        if is_analytics_host(&host) {
            if !result.is_null() {
                // SAFETY: ppResult is a valid out pointer per the GetAddrInfoW contract.
                unsafe { *result = std::ptr::null_mut() };
            }
            return WSAHOST_NOT_FOUND;
        }
    }
    let orig: extern "system" fn(*const u16, *const u16, *const c_void, *mut *mut c_void) -> i32 =
        unsafe { std::mem::transmute(GAIW_TRAMP.load(Ordering::Relaxed)) };
    orig(node, service, hints, result)
}

pub fn install() -> String {
    let name: Vec<u16> = "ws2_32.dll".encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: a null-terminated module name; the host loads ws2_32 for its sockets.
    let module = unsafe { GetModuleHandleW(name.as_ptr()) };
    if module.is_null() {
        return "notrack: ws2_32 not loaded".to_owned();
    }
    // SAFETY: GetProcAddress for known ws2_32 exports.
    let gai = unsafe { GetProcAddress(module, b"getaddrinfo\0".as_ptr()) as usize };
    let gaiw = unsafe { GetProcAddress(module, b"GetAddrInfoW\0".as_ptr()) as usize };
    if gai == 0 {
        return "notrack: getaddrinfo not found".to_owned();
    }

    // SAFETY: getaddrinfo has a relocatable prologue; the detour matches its ABI.
    match unsafe { Hook::install(gai, getaddrinfo_detour as *const () as usize) } {
        Ok(hook) => GAI_TRAMP.store(hook.trampoline(), Ordering::Relaxed),
        Err(err) => return format!("notrack: getaddrinfo hook failed: {err}"),
    }
    let mut hooked = vec!["getaddrinfo"];
    if gaiw != 0 {
        // SAFETY: GetAddrInfoW has a relocatable prologue; the detour matches its ABI.
        match unsafe { Hook::install(gaiw, getaddrinfow_detour as *const () as usize) } {
            Ok(hook) => {
                GAIW_TRAMP.store(hook.trampoline(), Ordering::Relaxed);
                hooked.push("GetAddrInfoW");
            }
            Err(err) => crate::log(&format!("notrack: GetAddrInfoW hook failed: {err}")),
        }
    }
    format!("notrack: telemetry DNS block installed ({})", hooked.join(", "))
}
