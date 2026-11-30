// Phoenix resolves through libc getaddrinfo, which this preloaded library interposes.

use std::ffi::{c_char, c_int, c_void, CStr};
use std::sync::OnceLock;

use crate::api::settings_model::{self, ANALYTICS};
use super::is_analytics_host;

type Resolve = unsafe extern "C" fn(*const c_char, *const c_char, *const c_void, *mut *mut c_void) -> c_int;
static RESOLVE: OnceLock<Option<Resolve>> = OnceLock::new();

const EAI_NONAME: c_int = -2;
const EAI_SYSTEM: c_int = -11;
const RTLD_NEXT: *mut c_void = -1isize as *mut c_void;

#[link(name = "dl")]
extern "C" {
    fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
}

fn resolver() -> Option<Resolve> {
    *RESOLVE.get_or_init(|| unsafe {
        let address = dlsym(RTLD_NEXT, c"getaddrinfo".as_ptr());
        (!address.is_null()).then(|| std::mem::transmute::<*mut c_void, Resolve>(address))
    })
}

#[no_mangle]
unsafe extern "C" fn getaddrinfo(
    node: *const c_char,
    service: *const c_char,
    hints: *const c_void,
    result: *mut *mut c_void,
) -> c_int {
    if !node.is_null()
        && settings_model::get(ANALYTICS.key)
        && is_analytics_host(&CStr::from_ptr(node).to_string_lossy())
    {
        if !result.is_null() {
            *result = std::ptr::null_mut();
        }
        return EAI_NONAME;
    }
    match resolver() {
        Some(resolve) => resolve(node, service, hints, result),
        None => EAI_SYSTEM,
    }
}

pub fn install() -> String {
    match resolver() {
        Some(_) => "notrack: telemetry DNS block installed (getaddrinfo)".to_owned(),
        None => "notrack: the native DNS resolver is unavailable".to_owned(),
    }
}
