// RestAPI through Phoenix's own HTTP client, so Phoenix adds the token, super
// properties and rate limits. Offsets are from docs/re/rest.md.

use std::collections::BTreeMap;

use serde_json::Value;

pub struct Response {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub text: String,
    pub bytes: Vec<u8>,
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
type Done = Box<dyn FnOnce(Result<Response, String>) + Send>;

#[cfg(any(windows, target_os = "macos"))]
pub use native::{core, defaults, install, put_body, resolved, take_bytes, Layout, StaticBytesVtable};

// request is {"method", "path", "body"?, "headers"?}.
#[cfg(test)]
type MockRest = Box<dyn FnMut(&Value) -> Result<Response, String> + Send>;

#[cfg(test)]
static MOCK_REST: std::sync::Mutex<Option<MockRest>> = std::sync::Mutex::new(None);

#[cfg(test)]
pub fn set_test_mock(mock: Option<impl FnMut(&Value) -> Result<Response, String> + Send + 'static>) {
    *MOCK_REST.lock().unwrap_or_else(|e| e.into_inner()) = mock.map(|f| Box::new(f) as MockRest);
}

#[cfg(test)]
pub fn clear_test_mock() {
    *MOCK_REST.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub fn send(request: &str, done: impl FnOnce(Result<Response, String>) + Send + 'static) {
    let request: Value = serde_json::from_str(request).unwrap_or_default();
    let path = request["path"].as_str().unwrap_or_default();
    if !path.starts_with('/') || path.starts_with("//") {
        return done(Err("url must be an API path like /users/@me".to_owned()));
    }
    #[cfg(test)]
    {
        if let Some(mock) = MOCK_REST.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            return done(mock(&request));
        }
    }
    #[cfg(any(windows, target_os = "macos"))]
    native::send(&request, false, Box::new(done));
    #[cfg(not(any(windows, target_os = "macos")))]
    done(Err("RestAPI is not available on this platform yet".to_owned()));
}

// Our own calls to other hosts, straight to Phoenix's HTTP transport. Only our headers go out.
pub fn external(request: &Value, done: impl FnOnce(Result<Response, String>) + Send + 'static) {
    let body = (!request["body"].is_null()).then(|| (request["body"].to_string().into_bytes(), "application/json"));
    fetch(request, body, Box::new(done));
}

pub fn external_raw(request: &Value, body: Vec<u8>, done: impl FnOnce(Result<Response, String>) + Send + 'static) {
    fetch(request, Some((body, "application/octet-stream")), Box::new(done));
}

fn is_allowed_external_url(url: &str) -> bool {
    if url.starts_with("https://") {
        return true;
    }
    if let Some(rest) = url.strip_prefix("http://") {
        let host_port = rest.split(['/', '?', '#']).next().unwrap_or_default();
        return host_port.eq_ignore_ascii_case("localhost")
            || host_port.starts_with("localhost:")
            || host_port == "127.0.0.1"
            || host_port.starts_with("127.0.0.1:")
            || host_port == "[::1]"
            || host_port.starts_with("[::1]:");
    }
    false
}

#[cfg_attr(not(any(windows, target_os = "macos")), allow(unused_variables))]
fn fetch(request: &Value, body: Option<(Vec<u8>, &'static str)>, done: Done) {
    if !is_allowed_external_url(request["path"].as_str().unwrap_or_default()) {
        return done(Err("url must start with https://".to_owned()));
    }
    #[cfg(test)]
    {
        if let Some(mock) = MOCK_REST.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            return done(mock(request));
        }
    }
    #[cfg(windows)]
    native::external(request, body, done);
    #[cfg(target_os = "macos")]
    macos_http::external(request, body, done);
    #[cfg(not(any(windows, target_os = "macos")))]
    done(Err("RestAPI is not available on this platform yet".to_owned()));
}

pub fn download_https(url: &str) -> Option<Vec<u8>> {
    if !url.starts_with("https://") {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        macos_http::download(url)
    }
    #[cfg(windows)]
    {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let req = serde_json::json!({ "method": "GET", "path": url });
        native::external(&req, None, Box::new(move |res| {
            let bytes = res.ok().filter(|r| (200..300).contains(&r.status)).map(|r| r.bytes);
            let _ = tx.try_send(bytes);
        }));
        rx.recv_timeout(std::time::Duration::from_secs(15)).ok().flatten()
    }
    #[cfg(target_os = "linux")]
    {
        let out = std::process::Command::new("curl")
            .env_remove("DYLD_INSERT_LIBRARIES")
            .env_remove("LD_PRELOAD")
            .args([
                "-fsSL",
                "--max-time",
                "15",
                "--max-filesize",
                "10485760",
                "--",
                url,
            ])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()?;
        (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
    }
    #[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
    {
        None
    }
}

#[cfg(target_os = "macos")]
mod macos_http {
    use std::collections::BTreeMap;
    use std::ffi::{c_char, c_int, c_long, c_void, CStr, CString};
    use std::sync::Once;

    use serde_json::Value;

    use super::{Done, Response};

    #[repr(C)]
    struct CurlSlist {
        _private: [u8; 0],
    }

    #[link(name = "curl")]
    extern "C" {
        fn curl_global_init(flags: c_long) -> c_int;
        fn curl_easy_init() -> *mut c_void;
        fn curl_easy_cleanup(curl: *mut c_void);
        fn curl_easy_setopt(curl: *mut c_void, option: c_int, ...) -> c_int;
        fn curl_easy_perform(curl: *mut c_void) -> c_int;
        fn curl_easy_getinfo(curl: *mut c_void, info: c_int, ...) -> c_int;
        fn curl_easy_strerror(code: c_int) -> *const c_char;
        fn curl_slist_append(list: *mut CurlSlist, string: *const c_char) -> *mut CurlSlist;
        fn curl_slist_free_all(list: *mut CurlSlist);
    }

    const CURL_GLOBAL_DEFAULT: c_long = 3;
    const CURLOPT_WRITEDATA: c_int = 10001;
    const CURLOPT_URL: c_int = 10002;
    const CURLOPT_POSTFIELDS: c_int = 10015;
    const CURLOPT_HTTPHEADER: c_int = 10023;
    const CURLOPT_HEADERDATA: c_int = 10029;
    const CURLOPT_CUSTOMREQUEST: c_int = 10036;
    const CURLOPT_WRITEFUNCTION: c_int = 20011;
    const CURLOPT_HEADERFUNCTION: c_int = 20079;
    const CURLOPT_TIMEOUT: c_int = 13;
    const CURLOPT_NOBODY: c_int = 44;
    const CURLOPT_FOLLOWLOCATION: c_int = 52;
    const CURLOPT_MAXREDIRS: c_int = 68;
    const CURLOPT_POSTFIELDSIZE_LARGE: c_int = 30120;
    const CURLOPT_NOSIGNAL: c_int = 99;
    const CURLOPT_PROTOCOLS: c_int = 181;
    const CURLOPT_REDIR_PROTOCOLS: c_int = 182;
    const CURLPROTO_HTTP: c_long = 1;
    const CURLPROTO_HTTPS: c_long = 2;
    const CURLINFO_EFFECTIVE_URL: c_int = 0x10_0001;
    const CURLINFO_RESPONSE_CODE: c_int = 0x20_0002;
    const MAX_RESPONSE_BYTES: usize = 32 * 1024 * 1024;

    extern "C" fn write_body(ptr: *const u8, size: usize, nmemb: usize, userdata: *mut c_void) -> usize {
        let Some(len) = size.checked_mul(nmemb) else {
            return 0;
        };
        // SAFETY: userdata is a `&mut Vec<u8>` valid for the duration of `curl_easy_perform`.
        let out = unsafe { &mut *(userdata as *mut Vec<u8>) };
        if out.len().saturating_add(len) > MAX_RESPONSE_BYTES {
            return 0;
        }
        if len > 0 {
            // SAFETY: libcurl guarantees `ptr` is valid for `len` bytes.
            out.extend_from_slice(unsafe { std::slice::from_raw_parts(ptr, len) });
        }
        len
    }

    extern "C" fn write_header(ptr: *const u8, size: usize, nmemb: usize, userdata: *mut c_void) -> usize {
        let Some(len) = size.checked_mul(nmemb) else {
            return 0;
        };
        if len == 0 {
            return 0;
        }
        // SAFETY: userdata is a `&mut BTreeMap<String, String>` valid for `curl_easy_perform`.
        let headers = unsafe { &mut *(userdata as *mut BTreeMap<String, String>) };
        // SAFETY: libcurl guarantees `ptr` is valid for `len` bytes.
        let line = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(ptr, len) });
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.starts_with("HTTP/") {
            headers.clear();
        } else if let Some((name, value)) = trimmed.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
        len
    }

    fn perform(
        method: &str,
        url: &str,
        req_headers: &[(String, String)],
        body: Option<(Vec<u8>, &'static str)>,
    ) -> Result<Response, String> {
        static INIT: Once = Once::new();
        INIT.call_once(|| {
            // SAFETY: called once before any easy handle is created.
            unsafe {
                curl_global_init(CURL_GLOBAL_DEFAULT);
            }
        });
        if !super::is_allowed_external_url(url) {
            return Err("url must start with https://".to_owned());
        }
        let url_c = CString::new(url).map_err(|_| "url contains NUL byte".to_owned())?;
        if method.bytes().any(|b| b == b'\r' || b == b'\n' || b == b'\0') {
            return Err("invalid request method".to_owned());
        }
        let method_c = CString::new(method).map_err(|_| "method contains NUL byte".to_owned())?;
        for (k, v) in req_headers {
            if k.is_empty()
                || k.bytes().any(|b| b == b'\r' || b == b'\n' || b == b'\0' || b == b':')
                || v.bytes().any(|b| b == b'\r' || b == b'\n' || b == b'\0')
            {
                return Err("invalid request header".to_owned());
            }
        }
        let is_head = method.eq_ignore_ascii_case("HEAD");
        let allowed_proto = if url.starts_with("https://") {
            CURLPROTO_HTTPS
        } else {
            CURLPROTO_HTTP
        };
        // SAFETY: libcurl easy handle lifecycle is confined to this function.
        unsafe {
            let curl = curl_easy_init();
            if curl.is_null() {
                return Err("curl_easy_init failed".to_owned());
            }
            let mut body_out = Vec::<u8>::new();
            let mut headers_out = BTreeMap::<String, String>::new();
            let mut slist: *mut CurlSlist = std::ptr::null_mut();

            let mut has_ct = false;
            for (k, v) in req_headers {
                if k.eq_ignore_ascii_case("content-type") {
                    has_ct = true;
                }
                if let Ok(line) = CString::new(format!("{k}: {v}")) {
                    slist = curl_slist_append(slist, line.as_ptr());
                }
            }
            if let Some((_, default_ct)) = &body {
                if !has_ct {
                    if let Ok(line) = CString::new(format!("content-type: {default_ct}")) {
                        slist = curl_slist_append(slist, line.as_ptr());
                    }
                }
            }

            curl_easy_setopt(curl, CURLOPT_URL, url_c.as_ptr());
            curl_easy_setopt(curl, CURLOPT_PROTOCOLS, allowed_proto);
            curl_easy_setopt(curl, CURLOPT_REDIR_PROTOCOLS, CURLPROTO_HTTPS);
            curl_easy_setopt(curl, CURLOPT_MAXREDIRS, 5 as c_long);
            if is_head {
                curl_easy_setopt(curl, CURLOPT_NOBODY, 1 as c_long);
            } else {
                curl_easy_setopt(curl, CURLOPT_CUSTOMREQUEST, method_c.as_ptr());
            }
            curl_easy_setopt(curl, CURLOPT_FOLLOWLOCATION, 1 as c_long);
            curl_easy_setopt(curl, CURLOPT_NOSIGNAL, 1 as c_long);
            curl_easy_setopt(curl, CURLOPT_TIMEOUT, 30 as c_long);
            curl_easy_setopt(curl, CURLOPT_WRITEFUNCTION, write_body as *const c_void);
            curl_easy_setopt(curl, CURLOPT_WRITEDATA, (&mut body_out as *mut Vec<u8>).cast::<c_void>());
            curl_easy_setopt(curl, CURLOPT_HEADERFUNCTION, write_header as *const c_void);
            curl_easy_setopt(
                curl,
                CURLOPT_HEADERDATA,
                (&mut headers_out as *mut BTreeMap<String, String>).cast::<c_void>(),
            );
            if !slist.is_null() {
                curl_easy_setopt(curl, CURLOPT_HTTPHEADER, slist);
            }
            let body_buf = (!is_head).then(|| body.map(|(bytes, _)| bytes)).flatten();
            if let Some(bytes) = &body_buf {
                curl_easy_setopt(curl, CURLOPT_POSTFIELDS, bytes.as_ptr());
                curl_easy_setopt(curl, CURLOPT_POSTFIELDSIZE_LARGE, bytes.len() as i64);
            }

            let code = curl_easy_perform(curl);
            let mut status: c_long = 0;
            let mut eff_url: Option<String> = None;
            if code == 0 {
                curl_easy_getinfo(curl, CURLINFO_RESPONSE_CODE, &mut status as *mut c_long);
                let mut eff_ptr: *const c_char = std::ptr::null();
                if curl_easy_getinfo(curl, CURLINFO_EFFECTIVE_URL, &mut eff_ptr as *mut *const c_char) == 0
                    && !eff_ptr.is_null()
                {
                    let s = CStr::from_ptr(eff_ptr).to_string_lossy().into_owned();
                    if !s.is_empty() {
                        eff_url = Some(s);
                    }
                }
            }
            if !slist.is_null() {
                curl_slist_free_all(slist);
            }
            curl_easy_cleanup(curl);

            if code != 0 {
                let err = CStr::from_ptr(curl_easy_strerror(code)).to_string_lossy().into_owned();
                return Err(err);
            }
            if let Some(final_url) = eff_url {
                headers_out.insert("x-equicord-effective-url".to_owned(), final_url);
            }
            let text = String::from_utf8_lossy(&body_out).into_owned();
            Ok(Response {
                status: status as u16,
                headers: headers_out,
                text,
                bytes: body_out,
            })
        }
    }

    pub fn external(request: &Value, body: Option<(Vec<u8>, &'static str)>, done: Done) {
        #[cfg(test)]
        {
            let _ = (request, body);
            return done(Err("fetch is disabled in offline unit tests".to_owned()));
        }
        #[cfg(not(test))]
        {
            let method = request["method"].as_str().unwrap_or("GET").to_ascii_uppercase();
            let url = request["path"].as_str().unwrap_or_default().to_owned();
            let mut headers = Vec::new();
            if let Some(map) = request["headers"].as_object() {
                for (k, v) in map {
                    if let Some(v) = v.as_str() {
                        headers.push((k.clone(), v.to_owned()));
                    }
                }
            }
            std::thread::spawn(move || {
                done(perform(&method, &url, &headers, body));
            });
        }
    }

    pub fn download(url: &str) -> Option<Vec<u8>> {
        if !url.starts_with("https://") {
            return None;
        }
        let resp = perform("GET", url, &[], None).ok()?;
        (200..300).contains(&resp.status).then_some(resp.bytes)
    }
}

#[cfg(any(windows, target_os = "macos"))]
mod native {
    use std::collections::BTreeMap;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::OnceLock;

    use iced_x86::{
        Code, Decoder, DecoderOptions, Instruction, InstructionInfoFactory, Mnemonic, OpAccess, OpKind, Register,
    };
    use serde_json::Value;

    use super::{Done, Response};
    use crate::log;
    use crate::utils::arguments;
    use crate::utils::arm64::{self, Addressing, Ins};
    use crate::utils::hook::Hook;
    use crate::utils::image::Image;

    const OPTIONS_WORDS: usize = 0x298 / 8;
    const SPAWN_ARGUMENTS: usize = 6;
    pub type Options = [u64; OPTIONS_WORDS];

    #[derive(Debug, PartialEq)]
    pub struct Layout {
        pub size: usize,
        tag: usize,
        empty_lists: &'static [usize],
        none: &'static [usize],
        none_dwords: &'static [usize],
        pub parts_content_type: Option<usize>,
        pub content_type: usize,
        body: usize,
        headers: usize,
        pub(crate) flags: usize,
    }

    pub(crate) const OPTIONS_218: Layout = Layout {
        size: 0x218,
        tag: 0x10,
        empty_lists: &[0xc8],
        none: &[0xd8, 0x120, 0x138, 0x150, 0x188, 0x1a0],
        none_dwords: &[0x1c0, 0x1d0, 0x1e0],
        parts_content_type: None,
        content_type: 0x150,
        body: 0x168,
        headers: 0x1a0,
        flags: 0x208,
    };

    pub(crate) const OPTIONS_258: Layout = Layout {
        size: 0x258,
        tag: 0,
        empty_lists: &[0xd0, 0xe8],
        none: &[0xf8, 0x140, 0x158, 0x170, 0x1a8, 0x1c0],
        none_dwords: &[0x1e0, 0x1f0, 0x200, 0x210],
        parts_content_type: None,
        content_type: 0x170,
        body: 0x188,
        headers: 0x1c0,
        flags: 0x240,
    };

    pub(crate) const OPTIONS_290: Layout = Layout {
        size: 0x290,
        tag: 0,
        empty_lists: &[0xf0, 0x108],
        none: &[0xc8, 0x118, 0x160, 0x178, 0x190, 0x1c8, 0x1f8, 0x210],
        none_dwords: &[0x230, 0x240, 0x250],
        parts_content_type: Some(0x1c8),
        content_type: 0x190,
        body: 0x1a8,
        headers: 0x210,
        flags: 0x280,
    };

    pub(crate) const OPTIONS_298: Layout = Layout {
        size: 0x298,
        tag: 0,
        empty_lists: &[0xf0, 0x108],
        none: &[0xc8, 0x118, 0x160, 0x178, 0x190, 0x1c8, 0x1f8, 0x210],
        none_dwords: &[0x230, 0x240, 0x250],
        parts_content_type: Some(0x1c8),
        content_type: 0x190,
        body: 0x1a8,
        headers: 0x210,
        flags: 0x288,
    };

    static LAYOUTS: [&Layout; 4] = [&OPTIONS_218, &OPTIONS_258, &OPTIONS_290, &OPTIONS_298];

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(crate) struct Shape {
        pub(crate) size: usize,
        pub(crate) parts_content_type: Option<usize>,
        pub(crate) content_type: Option<usize>,
        pub(crate) flags: Option<usize>,
    }

    #[derive(Debug, PartialEq)]
    pub enum LayoutError {
        Size(usize),
        ContentTypeUnread,
        FlagsUnread,
        ContentTypeMoved { layout: usize, code: usize },
        PartsContentTypeMoved { layout: Option<usize>, code: Option<usize> },
        FlagsMoved { layout: usize, code: usize },
    }

    impl std::fmt::Display for LayoutError {
        fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            match self {
                LayoutError::Size(size) => write!(f, "request options are {size:#x} bytes, no layout has that size"),
                LayoutError::ContentTypeUnread => write!(f, "the body builder's content type check was not found"),
                LayoutError::FlagsUnread => write!(f, "the request builder's token flag check was not found"),
                LayoutError::ContentTypeMoved { layout, code } => {
                    write!(f, "content type is at {code:#x} in Phoenix, the layout has {layout:#x}")
                }
                LayoutError::PartsContentTypeMoved { layout, code } => {
                    let at = |offset: &Option<usize>| offset.map_or_else(|| "none".to_owned(), |at| format!("{at:#x}"));
                    write!(
                        f,
                        "the body parts content type is at {} in Phoenix, the layout has {}",
                        at(code),
                        at(layout)
                    )
                }
                LayoutError::FlagsMoved { layout, code } => {
                    write!(
                        f,
                        "request flags are at {code:#x} in Phoenix, the layout has {layout:#x}"
                    )
                }
            }
        }
    }

    const _: () = assert!(
        OPTIONS_218.size <= OPTIONS_WORDS * 8
            && OPTIONS_258.size <= OPTIONS_WORDS * 8
            && OPTIONS_290.size <= OPTIONS_WORDS * 8
            && OPTIONS_298.size <= OPTIONS_WORDS * 8
    );

    const PENDING: u64 = -2i64 as u64;
    const OK: u64 = -1i64 as u64;

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct StaticBytesVtable(usize);

    #[cfg(test)]
    impl StaticBytesVtable {
        pub(super) const fn new(address: usize) -> StaticBytesVtable {
            StaticBytesVtable(address)
        }

        pub(super) const fn address(self) -> usize {
            self.0
        }
    }

    pub(crate) struct Native {
        pub(crate) send_bytes: usize,
        pub(crate) join_drop: usize,
        pub(crate) box_drop: usize,
        pub(crate) error_drop: usize,
        pub(crate) body: usize,
        pub(crate) static_bytes: StaticBytesVtable,
        pub(crate) options: Shape,
        pub(crate) token: TokenField,
        pub(crate) spawn_args: SpawnArgs,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(crate) enum SpawnArgs {
        LocationFifth,
        ZeroThenLocation,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(crate) struct TokenField {
        pub(crate) client: usize,
        pub(crate) no_token: usize,
    }

    impl Native {
        pub(crate) fn layout(&self) -> Result<&'static Layout, LayoutError> {
            let Shape {
                size,
                parts_content_type,
                content_type,
                flags,
            } = self.options;
            let layout = LAYOUTS
                .into_iter()
                .find(|layout| layout.size == size)
                .ok_or(LayoutError::Size(size))?;
            let content_type = content_type.ok_or(LayoutError::ContentTypeUnread)?;
            if content_type != layout.content_type {
                return Err(LayoutError::ContentTypeMoved {
                    layout: layout.content_type,
                    code: content_type,
                });
            }
            if parts_content_type != layout.parts_content_type {
                return Err(LayoutError::PartsContentTypeMoved {
                    layout: layout.parts_content_type,
                    code: parts_content_type,
                });
            }
            let flags = flags.ok_or(LayoutError::FlagsUnread)?;
            if flags != layout.flags {
                return Err(LayoutError::FlagsMoved {
                    layout: layout.flags,
                    code: flags,
                });
            }
            Ok(layout)
        }
    }

    static NATIVE: OnceLock<Result<Native, String>> = OnceLock::new();
    static IMAGE: OnceLock<(usize, usize)> = OnceLock::new();
    static SPAWN_TRAMP: AtomicUsize = AtomicUsize::new(0);
    // Pointer to the shared client state Arc, kept alive by one strong count.
    static CORE: AtomicUsize = AtomicUsize::new(0);
    static REFUSAL_LOGGED: OnceLock<()> = OnceLock::new();
    static FIRST_ANSWER: OnceLock<()> = OnceLock::new();

    pub fn core() -> usize {
        CORE.load(Ordering::Acquire)
    }

    pub fn resolved(image: &Image) -> Result<&'static Native, String> {
        NATIVE.get_or_init(|| resolve(image)).as_ref().map_err(Clone::clone)
    }

    #[repr(C)]
    struct Location {
        file: *const u8,
        len: usize,
        line: u32,
        col: u32,
    }

    // SAFETY: points at a static string.
    unsafe impl Sync for Location {}

    static LOCATION: Location = Location {
        file: "equicord".as_ptr(),
        len: 8,
        line: 1,
        col: 1,
    };

    // Box<dyn Future<Output = ()> + Send>. Size 0 so Phoenix never frees our memory.
    #[repr(C)]
    struct FutureVtable<T = Request> {
        drop: unsafe extern "C-unwind" fn(*mut T),
        size: usize,
        align: usize,
        poll: unsafe extern "C-unwind" fn(*mut T, *mut c_void) -> u8,
    }

    static FUTURE_VTABLE: FutureVtable = FutureVtable {
        drop: drop_request,
        size: 0,
        align: 8,
        poll: poll_request,
    };

    #[cfg(windows)]
    static FETCH_VTABLE: FutureVtable<Fetch> = FutureVtable {
        drop: drop_fetch,
        size: 0,
        align: 8,
        poll: poll_fetch,
    };

    // HttpRequest, 0x140 bytes: HeaderMap +0, body kind +0x60 with Bytes +0x68, URL String +0x98, Method +0xd0.
    #[cfg(windows)]
    const HTTP_REQUEST: usize = 0x140 / 8;

    #[cfg(windows)]
    pub(crate) struct External {
        pub(crate) execute: usize,
        pub(crate) request: usize,
        pub(crate) insert: usize,
        pub(crate) to_owned: usize,
        pub(crate) response_drop: usize,
        pub(crate) header_iter: usize,
        pub(crate) header_next: usize,
        pub(crate) header_name: usize,
    }

    #[cfg(windows)]
    static EXTERNAL: OnceLock<Result<External, String>> = OnceLock::new();
    // Our clone and drop, with to_vec, to_mut and is_unique from Phoenix's static vtable, which ignore the data word.
    #[cfg(windows)]
    static BODY_VTABLE: OnceLock<[usize; 5]> = OnceLock::new();

    #[cfg(windows)]
    struct Body {
        refs: AtomicUsize,
        _bytes: Vec<u8>,
    }

    #[cfg(windows)]
    struct Fetch {
        client: usize,
        method: u64,
        url: String,
        headers: Vec<(String, String)>,
        body: Option<Vec<u8>>,
        future: Option<[usize; 2]>,
        done: Option<Done>,
    }

    #[cfg(target_arch = "x86_64")]
    extern "C" {
        fn eq_call_fat(a: usize, b: usize, c: usize, d: usize, e: usize, f: usize, target: usize, out: *mut [usize; 2]);
    }

    // Calls a six argument function that returns a fat pointer in rax:rdx.
    #[cfg(target_arch = "x86_64")]
    core::arch::global_asm!(
        ".globl eq_call_fat",
        ".p2align 4",
        "eq_call_fat:",
        "    push rbx",
        "    sub rsp, 0x30",
        "    mov rax, [rsp + 0x60]",
        "    mov [rsp + 0x20], rax",
        "    mov rax, [rsp + 0x68]",
        "    mov [rsp + 0x28], rax",
        "    mov rbx, [rsp + 0x78]",
        "    call qword ptr [rsp + 0x70]",
        "    mov [rbx], rax",
        "    mov [rbx + 8], rdx",
        "    add rsp, 0x30",
        "    pop rbx",
        "    ret",
    );

    #[cfg(target_arch = "aarch64")]
    unsafe fn eq_call_fat(
        a: usize,
        b: usize,
        c: usize,
        d: usize,
        e: usize,
        f: usize,
        target: usize,
        out: *mut [usize; 2],
    ) {
        let pair = arm64::call_sret(target, std::ptr::null_mut(), [a, b, c, d, e, f, 0, 0]);
        *out = [pair.0, pair.1];
    }

    struct Request {
        method: [u64; 3],
        route: String,
        options: Options,
        layout: &'static Layout,
        _content_type: &'static str,
        _headers: Vec<[usize; 6]>,
        _header_text: Vec<String>,
        future: Option<[usize; 2]>,
        done: Option<Done>,
    }

    fn function(image: &Image, name: &str, sites: Vec<usize>) -> Result<usize, String> {
        let mut found: Vec<_> = sites
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .collect();
        found.sort_unstable();
        found.dedup();
        match found.as_slice() {
            [found] => Ok(*found),
            found => Err(format!("{name} not unique ({} matches)", found.len())),
        }
    }

    fn callees(image: &Image, function: usize) -> Vec<usize> {
        let Some((start, end)) = image.function_bounds(function) else {
            return Vec::new();
        };
        let direct: Vec<usize> = image
            .calls_in(start, end)
            .into_iter()
            .map(|(_, target)| target)
            .filter(|target| !(start..end).contains(target))
            .collect();
        if !image.arm64 {
            return direct;
        }
        // Unwrap LLVM AArch64 outlined tail-call helpers (tiny functions without a prologue ending in `b target`).
        let mut out = Vec::with_capacity(direct.len());
        for target in direct {
            out.push(target);
            if let Some((from, to)) = image.function_bounds(target).filter(|&(from, _)| from == target) {
                if to - from <= 48 {
                    let insns = decoded_arm64(image, from, to);
                    let has_prologue = insns.iter().any(|&(_, _, ins)| {
                        matches!(
                            ins,
                            Ins::Add {
                                rd: 31,
                                rn: 31,
                                imm,
                                flags: false,
                            } if imm < 0
                        ) || matches!(
                            ins,
                            Ins::StorePair {
                                rn: 31,
                                mode: Addressing::PreIndex,
                                ..
                            }
                        )
                    });
                    if !has_prologue {
                        if let Some(&(_, _, Ins::B(dest))) = insns.last() {
                            if !(from..to).contains(&dest) {
                                out.push(dest);
                            }
                        }
                    }
                }
            }
        }
        out
    }

    fn decoded(image: &Image, start: usize, end: usize) -> Vec<Instruction> {
        let code = image.read(start, end - start).unwrap_or_default();
        Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
            .into_iter()
            .collect()
    }

    fn decoded_arm64(image: &Image, start: usize, end: usize) -> Vec<(usize, u32, Ins)> {
        let code = image.read(start, end.saturating_sub(start)).unwrap_or_default();
        code.chunks_exact(4)
            .enumerate()
            .map(|(i, chunk)| {
                let at = start + i * 4;
                let word = u32::from_le_bytes(chunk.try_into().unwrap());
                (at, word, arm64::decode(word, at))
            })
            .collect()
    }

    // Resolve every `adr`/`adrp + add` address materialized inside `start..end`, returning `(rd, target)`.
    fn arm64_addresses(image: &Image, start: usize, end: usize) -> Vec<(u8, usize)> {
        let insns = decoded_arm64(image, start, end);
        let mut out = Vec::new();
        for i in 0..insns.len() {
            match insns[i].2 {
                Ins::Adr { rd, target } => out.push((rd, target)),
                Ins::Adrp { rd, page } => {
                    for &(_, word, next) in insns[i + 1..].iter().take(8) {
                        match next {
                            Ins::Add {
                                rd: dst,
                                rn,
                                imm,
                                flags: false,
                            } if rn == rd => out.push((dst, page.wrapping_add(imm as usize))),
                            _ => {}
                        }
                        if arm64::writes_gpr(word, rd)
                            || matches!(next, Ins::B(_) | Ins::Bl(_) | Ins::Br(_) | Ins::Blr(_) | Ins::Ret)
                        {
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    // ASM: has_token opens with the lock, then `cmp byte ptr [inner+no_token], 0xff` and `setne`.
    fn no_token_check(image: &Image, target: usize) -> Option<usize> {
        let (start, end) = image.function_bounds(target).filter(|&(start, _)| start == target)?;
        if image.arm64 {
            let insns = decoded_arm64(image, start, end.min(start + 0x100));
            for i in 0..insns.len() {
                if let Ins::Load {
                    rt,
                    offset,
                    size: 1,
                    mode: Addressing::Offset,
                    simd: false,
                    ..
                } = insns[i].2
                {
                    if offset >= 0
                        && insns[i + 1..].iter().take(3).any(|&(_, _, next)| {
                            matches!(
                                next,
                                Ins::Add {
                                    rd: 31,
                                    rn,
                                    imm: -0xff,
                                    flags: true,
                                } if rn == rt
                            )
                        })
                    {
                        return Some(offset as usize);
                    }
                }
            }
            return None;
        }
        decoded(image, start, end.min(start + 0x80))
            .windows(2)
            .find(|pair| {
                pair[0].code() == Code::Cmp_rm8_imm8
                    && pair[0].op0_kind() == OpKind::Memory
                    && pair[0].immediate8() == 0xff
                    && pair[0].memory_index() == Register::None
                    && !pair[0].is_ip_rel_memory_operand()
                    && pair[1].mnemonic() == Mnemonic::Setne
            })
            .map(|pair| pair[0].memory_displacement64() as usize)
    }

    // ASM: the fingerprint op asks has_token before it spawns: `lea reg, [core+client]`, `mov rcx, reg`, call.
    pub(super) fn token_field(image: &Image) -> Result<TokenField, String> {
        let mut found = Vec::new();
        for site in image
            .locations_at_column(b"ops/fingerprint.rs", 14)
            .into_iter()
            .flat_map(|at| image.lea_refs(at))
        {
            let Some((start, end)) = image.function_bounds(site) else {
                continue;
            };
            if image.arm64 {
                let insns = decoded_arm64(image, start, end);
                for (at, &(_, _, ins)) in insns.iter().enumerate() {
                    let Ins::Bl(target) = ins else { continue };
                    let Some(no_token) = no_token_check(image, target) else {
                        continue;
                    };
                    let window = &insns[at.saturating_sub(6)..at];
                    let arg = window
                        .iter()
                        .rev()
                        .find_map(|&(_, _, ins)| match ins {
                            Ins::MovReg { rd: 0, rm } => Some(rm),
                            _ => None,
                        })
                        .unwrap_or(0);
                    let client = window.iter().rev().find_map(|&(_, _, ins)| match ins {
                        Ins::Add {
                            rd,
                            rn,
                            imm,
                            flags: false,
                        } if rd == arg && rn != 31 && imm > 0 => Some(imm as usize),
                        _ => None,
                    });
                    if let Some(client) = client {
                        found.push(TokenField { client, no_token });
                    }
                }
                continue;
            }
            let code = decoded(image, start, end);
            for (at, ins) in code.iter().enumerate() {
                if ins.code() != Code::Call_rel32_64 {
                    continue;
                }
                let Some(no_token) = no_token_check(image, ins.near_branch_target() as usize) else {
                    continue;
                };
                let window = &code[at.saturating_sub(3)..at];
                let argument = window
                    .iter()
                    .rev()
                    .find(|ins| {
                        matches!(ins.code(), Code::Mov_r64_rm64 | Code::Mov_rm64_r64)
                            && ins.op0_register() == Register::RCX
                            && ins.op1_kind() == OpKind::Register
                    })
                    .map_or(Register::RCX, |ins| ins.op1_register());
                let client = window.iter().rev().find(|ins| {
                    ins.code() == Code::Lea_r64_m
                        && ins.op0_register() == argument
                        && !ins.is_ip_rel_memory_operand()
                        && ins.memory_index() == Register::None
                });
                if let Some(client) = client {
                    found.push(TokenField {
                        client: client.memory_displacement64() as usize,
                        no_token,
                    });
                }
            }
        }
        found.sort_unstable_by_key(|field| (field.client, field.no_token));
        found.dedup();
        match found[..] {
            [field] => Ok(field),
            _ => Err(format!("client token field not unique ({} matches)", found.len())),
        }
    }

    // ops/typing.rs column 14 passes its Location to spawn, then drops the JoinHandle.
    pub(super) fn spawn(image: &Image) -> Result<[usize; 2], String> {
        let sites = image.column_refs(b"ops/typing.rs", 14);
        let [site] = sites[..] else {
            return Err(format!("spawn caller not unique ({} matches)", sites.len()));
        };
        let (start, end) = image.function_bounds(site).ok_or("spawn caller has no unwind info")?;
        let calls = image.calls_in(site, end).into_iter().map(|(_, target)| target);
        match calls
            .filter(|target| !(start..end).contains(target))
            .collect::<Vec<_>>()[..]
        {
            [spawn, join_drop, ..] => Ok([spawn, join_drop]),
            _ => Err("spawn call not found".to_owned()),
        }
    }

    // ASM: right after its lea the Location goes to [rsp+0x20], or to [rsp+0x28] with a 0 stored at [rsp+0x20].
    pub(super) fn spawn_args(image: &Image) -> Result<SpawnArgs, String> {
        let sites = image.column_refs(b"ops/typing.rs", 14);
        let [site] = sites[..] else {
            return Err(format!("spawn caller not unique ({} matches)", sites.len()));
        };
        let (_, end) = image.function_bounds(site).ok_or("spawn caller has no unwind info")?;
        if image.arm64 {
            let insns = decoded_arm64(image, site, end.min(site + 0x40));
            let call = insns
                .iter()
                .position(|&(_, _, ins)| matches!(ins, Ins::Bl(_)))
                .ok_or("spawn call not found")?;
            let mut reg = match insns.first().map(|&(_, _, ins)| ins) {
                Some(Ins::Adrp { rd, .. } | Ins::Adr { rd, .. }) => rd,
                _ => return Err("spawn Location argument not found".to_owned()),
            };
            let mut zero_x4 = false;
            for &(_, _, ins) in &insns[1..call] {
                match ins {
                    Ins::Add { rd, rn, flags: false, .. } if rn == reg => reg = rd,
                    Ins::MovReg { rd, rm } if rm == reg => reg = rd,
                    Ins::Mov { rd: 4, imm: 0 } => zero_x4 = true,
                    _ => {}
                }
            }
            return match reg {
                4 => Ok(SpawnArgs::LocationFifth),
                5 if zero_x4 => Ok(SpawnArgs::ZeroThenLocation),
                _ => Err("spawn Location argument not found".to_owned()),
            };
        }
        let code = decoded(image, site, end.min(site + 0x40));
        let call = code
            .iter()
            .position(|ins| ins.code() == Code::Call_rel32_64)
            .ok_or("spawn call not found")?;
        let stack = |ins: &Instruction, at: u64| {
            ins.op0_kind() == OpKind::Memory
                && ins.memory_base() == Register::RSP
                && ins.memory_index() == Register::None
                && ins.memory_displacement64() == at
        };
        let location = match &code[..call] {
            [lea, store, ..] if lea.code() == Code::Lea_r64_m && store.code() == Code::Mov_rm64_r64 => {
                (store.op1_register() == lea.op0_register()).then(|| store.memory_displacement64())
            }
            _ => None,
        };
        let zero_first = code[..call]
            .iter()
            .any(|ins| ins.code() == Code::Mov_rm64_imm32 && stack(ins, 0x20) && ins.immediate32() == 0);
        match location {
            Some(0x20) => Ok(SpawnArgs::LocationFifth),
            Some(0x28) if zero_first => Ok(SpawnArgs::ZeroThenLocation),
            _ => Err("spawn Location argument not found".to_owned()),
        }
    }

    // ASM: the body builder tests each content type in turn with `cmp qword ptr [options+offset], -1`,
    // options in r8 or in a register copied from it.
    fn content_type_offsets(image: &Image, body: usize) -> Vec<usize> {
        let Some((start, end)) = image.function_bounds(body).filter(|&(start, _)| start == body) else {
            return Vec::new();
        };
        if image.arm64 {
            let insns = decoded_arm64(image, start, end.min(start + 0x100));
            // On arm64, `options` arrives in x1 (when sret is x8) or x2 (when sret is x0).
            let mut found = Vec::new();
            for start_reg in [1u8, 2u8] {
                let mut options = vec![start_reg];
                let mut loaded: [Option<usize>; 32] = [None; 32];
                let mut offsets = Vec::new();
                for &(_, word, ins) in &insns {
                    match ins {
                        Ins::Load {
                            rt,
                            rn,
                            offset,
                            size: 8,
                            mode: Addressing::Offset,
                            simd: false,
                        } if options.contains(&rn) && offset >= 0 && rt < 31 => {
                            loaded[rt as usize] = Some(offset as usize);
                            options.retain(|&r| r != rt);
                            continue;
                        }
                        Ins::Add {
                            rd: 31,
                            rn,
                            imm: 1,
                            flags: true,
                        } if rn < 31 => {
                            if let Some(off) = loaded[rn as usize] {
                                offsets.push(off);
                            }
                        }
                        Ins::MovReg { rd, rm } if rd < 31 => {
                            if options.contains(&rm) {
                                if !options.contains(&rd) {
                                    options.push(rd);
                                }
                                loaded[rd as usize] = None;
                                continue;
                            }
                            loaded[rd as usize] = loaded.get(rm as usize).copied().flatten();
                        }
                        Ins::Bl(mut helper) => {
                            // Follow linker branch islands and simulate pure register-copy outlined helpers
                            // (e.g. `mov x19, x8; mov x20, x1; ret`) without clobbering `options`.
                            for _ in 0..2 {
                                let Some(bytes) = image.read(helper, 4) else { break };
                                let w = u32::from_le_bytes(bytes.try_into().unwrap());
                                if let Ins::B(dest) = arm64::decode(w, helper) {
                                    helper = dest;
                                } else {
                                    break;
                                }
                            }
                            let h_insns = decoded_arm64(image, helper, helper + 32);
                            let pure_copy = h_insns
                                .iter()
                                .position(|&(_, _, hi)| matches!(hi, Ins::Ret))
                                .filter(|&ret| {
                                    ret > 0
                                        && h_insns[..ret].iter().all(|&(_, _, hi)| {
                                            matches!(hi, Ins::MovReg { .. } | Ins::Mov { .. } | Ins::Add { .. })
                                        })
                                });
                            if let Some(ret) = pure_copy {
                                for &(_, _, hi) in &h_insns[..ret] {
                                    if let Ins::MovReg { rd, rm } = hi {
                                        if rd < 31 {
                                            if options.contains(&rm) {
                                                if !options.contains(&rd) {
                                                    options.push(rd);
                                                }
                                            } else {
                                                options.retain(|&r| r != rd);
                                            }
                                            loaded[rd as usize] = loaded.get(rm as usize).copied().flatten();
                                        }
                                    }
                                }
                                continue;
                            }
                            options.retain(|&r| r >= 19);
                            for slot in &mut loaded[..19] {
                                *slot = None;
                            }
                        }
                        Ins::Blr(_) => {
                            options.retain(|&r| r >= 19);
                            for slot in &mut loaded[..19] {
                                *slot = None;
                            }
                        }
                        _ => {}
                    }
                    for r in 0..31u8 {
                        if arm64::writes_gpr(word, r) {
                            options.retain(|&reg| reg != r);
                            loaded[r as usize] = None;
                        }
                    }
                }
                if !offsets.is_empty() {
                    found = offsets;
                    break;
                }
            }
            return found;
        }
        let mut options = vec![Register::R8];
        let mut info = InstructionInfoFactory::new();
        let mut found = Vec::new();
        for ins in decoded(image, start, end.min(start + 0x80)) {
            if ins.code() == Code::Cmp_rm64_imm8
                && ins.immediate8to64() == -1
                && ins.memory_index() == Register::None
                && options.contains(&ins.memory_base())
            {
                found.push(ins.memory_displacement64() as usize);
            }
            let copy = matches!(ins.code(), Code::Mov_r64_rm64 | Code::Mov_rm64_r64)
                && ins.op0_kind() == OpKind::Register
                && ins.op1_kind() == OpKind::Register
                && options.contains(&ins.op1_register());
            if ins.mnemonic() == Mnemonic::Call {
                options.retain(|register| {
                    !matches!(
                        register,
                        Register::RAX
                            | Register::RCX
                            | Register::RDX
                            | Register::R8
                            | Register::R9
                            | Register::R10
                            | Register::R11
                    )
                });
            }
            for used in info.info(&ins).used_registers() {
                if matches!(
                    used.access(),
                    OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite
                ) {
                    options.retain(|&register| register != used.register().full_register());
                }
            }
            if copy {
                options.push(ins.op0_register());
            }
        }
        found
    }

    fn content_types(image: &Image, body: usize) -> (Option<usize>, Option<usize>) {
        match content_type_offsets(image, body)[..] {
            [content_type] => (None, Some(content_type)),
            [parts, content_type] => (Some(parts), Some(content_type)),
            _ => (None, None),
        }
    }

    fn flags_offset(image: &Image, body: usize) -> Option<usize> {
        let mfa: Vec<usize> = image
            .find(b"x-discord-mfa-authorization")
            .into_iter()
            .flat_map(|at| image.lea_refs(at))
            .filter_map(|site| image.function_start(site))
            .collect();
        let mut builders: Vec<usize> = image
            .call_refs(body)
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .flat_map(|caller| callees(image, caller))
            .filter(|callee| mfa.contains(callee))
            .collect();
        builders.sort_unstable();
        builders.dedup();
        let [builder] = builders[..] else {
            return None;
        };
        let (start, end) = image.function_bounds(builder)?;
        if image.arm64 {
            let insns = decoded_arm64(image, start, end.min(start + 0x100));
            // Skip past an outlined prologue (`mov x3, x30; bl ...; mov x30, x3; add x29, sp, ...`).
            let after_fp = insns
                .iter()
                .take(12)
                .position(|&(_, _, ins)| matches!(ins, Ins::Add { rd: 29, rn: 31, flags: false, .. }))
                .map_or(0, |i| i + 1);
            // Track `options` (x1 when sret is x8, or x2).
            for start_reg in [1u8, 2u8, 3u8] {
                let mut options = vec![start_reg];
                let mut byte_at: [Option<usize>; 32] = [None; 32];
                for &(_, word, ins) in &insns[after_fp..] {
                    match ins {
                        Ins::Load {
                            rt,
                            rn,
                            offset,
                            size: 1,
                            mode: Addressing::Offset,
                            simd: false,
                        } if options.contains(&rn) && offset >= 0x100 && rt < 31 => {
                            byte_at[rt as usize] = Some(offset as usize);
                            options.retain(|&r| r != rt);
                            continue;
                        }
                        Ins::Cbz { rt, .. } | Ins::Tbz { rt, bit: 0, .. } if rt < 31 => {
                            if let Some(off) = byte_at[rt as usize] {
                                return Some(off);
                            }
                        }
                        Ins::Add {
                            rd: 31,
                            rn,
                            imm: 0,
                            flags: true,
                        } if rn < 31 => {
                            if let Some(off) = byte_at[rn as usize] {
                                return Some(off);
                            }
                        }
                        Ins::MovReg { rd, rm } if rd < 31 && options.contains(&rm) => {
                            if !options.contains(&rd) {
                                options.push(rd);
                            }
                            byte_at[rd as usize] = None;
                            continue;
                        }
                        Ins::Bl(_) | Ins::Blr(_) => {
                            options.retain(|&r| r >= 19);
                            for slot in &mut byte_at[..19] {
                                *slot = None;
                            }
                        }
                        _ => {}
                    }
                    for r in 0..31u8 {
                        if arm64::writes_gpr(word, r) {
                            options.retain(|&reg| reg != r);
                            byte_at[r as usize] = None;
                        }
                    }
                }
            }
            return None;
        }
        let code = decoded(image, start, end.min(start + 0x80));
        let options = code.iter().find_map(|ins| {
            let from_r8 = ins.op0_kind() == OpKind::Register
                && ins.op1_kind() == OpKind::Register
                && ins.op1_register() == Register::R8;
            (matches!(ins.code(), Code::Mov_r64_rm64 | Code::Mov_rm64_r64) && from_r8).then(|| ins.op0_register())
        })?;
        code.iter()
            .find(|ins| {
                ins.code() == Code::Cmp_rm8_imm8
                    && ins.immediate8() == 0
                    && ins.memory_base() == options
                    && ins.memory_index() == Register::None
            })
            .map(|ins| ins.memory_displacement64() as usize)
    }

    pub(super) fn resolve(image: &Image) -> Result<Native, String> {
        let code = image.code().ok_or("executable code range missing")?;
        let word = |at: usize| {
            image
                .read(at, 8)
                .map(|bytes| usize::from_le_bytes(bytes.try_into().unwrap()))
        };

        // Bytes::new() makes empty Bytes with the static vtable, the only lea pointing at code behind several panics.
        let mut vtable_lines: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
        for location in image.locations_at_column(b"bytes.rs", 9) {
            let line = image
                .read(location + 16, 4)
                .and_then(|bytes| bytes.try_into().ok())
                .map(u32::from_le_bytes)
                .ok_or("bytes.rs location outside image")?;
            for (start, end) in image
                .lea_refs(location)
                .into_iter()
                .filter_map(|site| image.function_bounds(site))
            {
                let vtables: Vec<usize> = if image.arm64 {
                    arm64_addresses(image, start, end)
                        .into_iter()
                        .map(|(_, at)| at)
                        .filter(|&at| word(at).is_some_and(|slot| (code.base..code.base + code.size).contains(&slot)))
                        .collect()
                } else {
                    let body = image.read(start, end - start).unwrap_or_default();
                    Decoder::with_ip(64, body, start as u64, DecoderOptions::NONE)
                        .into_iter()
                        .filter(|ins| ins.code() == Code::Lea_r64_m && ins.is_ip_rel_memory_operand())
                        .map(|ins| ins.ip_rel_memory_address() as usize)
                        .filter(|&at| word(at).is_some_and(|slot| (code.base..code.base + code.size).contains(&slot)))
                        .collect()
                };
                for vtable in vtables {
                    vtable_lines.entry(vtable).or_default().push(line);
                }
            }
        }
        let shared: Vec<usize> = vtable_lines
            .into_iter()
            .filter_map(|(vtable, mut lines)| {
                lines.sort_unstable();
                lines.dedup();
                (lines.len() > 1).then_some(vtable)
            })
            .collect();
        let [static_bytes] = shared[..] else {
            return Err(format!("static Bytes vtable not unique ({} matches)", shared.len()));
        };

        let poll_sites = image.locations_at_column(b"http/src/client.rs", 22);
        let poll_sites: Vec<usize> = poll_sites.into_iter().flat_map(|at| image.lea_refs(at)).collect();
        let mut boxed = Vec::new();
        let routes: Vec<usize> = image
            .find(b"/users/@me/saved-messages")
            .into_iter()
            .flat_map(|at| image.lea_refs(at))
            .collect();
        for &route in &routes {
            for send_bytes in callees(image, route) {
                let mut candidates_fn = callees(image, send_bytes);
                if image.arm64 && candidates_fn.is_empty() {
                    // Only inspect `send_bytes` directly if it has no callees and isn't a tiny
                    // outlined vtable-load snippet.
                    if image
                        .function_bounds(send_bytes)
                        .is_some_and(|(s, e)| s == send_bytes && e - s > 0x18)
                    {
                        candidates_fn.push(send_bytes);
                    }
                }
                for boxer in candidates_fn {
                    let Some((start, end)) = image.function_bounds(boxer).filter(|&(start, _)| start == boxer) else {
                        continue;
                    };
                    let candidates: Vec<usize> = if image.arm64 {
                        arm64_addresses(image, start, end)
                            .into_iter()
                            .filter(|&(rd, _)| rd == 1)
                            .map(|(_, at)| at)
                            .collect()
                    } else {
                        let code = image.read(start, end - start).unwrap_or_default();
                        Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
                            .into_iter()
                            .filter(|ins| {
                                ins.code() == Code::Lea_r64_m
                                    && ins.op0_register() == Register::RDX
                                    && ins.is_ip_rel_memory_operand()
                            })
                            .map(|ins| ins.ip_rel_memory_address() as usize)
                            .collect()
                    };
                    for vtable in candidates {
                        let polls_column = word(vtable + 0x18)
                            .and_then(|poll| image.function_bounds(poll).filter(|&(from, _)| from == poll))
                            .is_some_and(|(from, to)| poll_sites.iter().any(|site| (from..to).contains(site)));
                        if polls_column {
                            boxed.push((send_bytes, vtable));
                        }
                    }
                }
            }
        }
        boxed.sort_unstable();
        boxed.dedup();
        let [(send_bytes, vtable)] = boxed[..] else {
            return Err(format!("send_bytes not unique ({} matches)", boxed.len()));
        };
        let mut sizes: Vec<usize> = routes
            .iter()
            .filter_map(|&route| image.function_bounds(route))
            .flat_map(|(start, end)| {
                if image.arm64 {
                    let scan_memcpy = |from: usize, to: usize| -> Vec<usize> {
                        let insns = decoded_arm64(image, from, to);
                        insns
                            .iter()
                            .enumerate()
                            .filter_map(|(i, &(_, _, ins))| {
                                let Ins::Mov { rd: 2, imm } = ins else {
                                    return None;
                                };
                                let size = imm as usize;
                                if !(0x180..=0x400).contains(&size) || size % 8 != 0 {
                                    return None;
                                }
                                let calls = insns[i + 1..]
                                    .iter()
                                    .take(4)
                                    .any(|&(_, _, next)| matches!(next, Ins::Bl(_) | Ins::B(_)));
                                calls.then_some(size)
                            })
                            .collect()
                    };
                    let mut out = scan_memcpy(start, end);
                    for target in callees(image, start) {
                        if let Some((from, to)) = image.function_bounds(target).filter(|&(from, _)| from == target) {
                            if to - from <= 32 {
                                out.extend(scan_memcpy(from, to));
                            }
                        }
                    }
                    return out;
                }
                let code: Vec<_> = Decoder::with_ip(
                    64,
                    image.read(start, end - start).unwrap_or_default(),
                    start as u64,
                    DecoderOptions::NONE,
                )
                .into_iter()
                .collect();
                code.windows(4)
                    .filter(|window| {
                        window[0].code() == Code::Mov_r32_imm32
                            && window[0].op0_register() == Register::ECX
                            && window[1..]
                                .iter()
                                .any(|ins| ins.has_rep_prefix() && ins.mnemonic() == Mnemonic::Movsb)
                    })
                    .map(|window| window[0].immediate32() as usize)
                    .collect::<Vec<_>>()
            })
            .collect();
        sizes.sort_unstable();
        sizes.dedup();
        let [options] = sizes[..] else {
            return Err(format!("request options size not unique ({} sizes)", sizes.len()));
        };

        // The future's drop frees the boxed send future, then the arguments.
        let box_drop = if image.arm64 {
            let mut found: Vec<usize> = callees(image, word(vtable).unwrap_or_default())
                .into_iter()
                .filter(|&target| {
                    let Some((from, to)) = image.function_bounds(target).filter(|&(from, _)| from == target) else {
                        return false;
                    };
                    let insns = decoded_arm64(image, from, to.min(from + 0x60));
                    let loads_vtable = insns.iter().any(|&(_, _, ins)| {
                        matches!(
                            ins,
                            Ins::Load {
                                rn: 0,
                                offset: 8,
                                size: 8,
                                mode: Addressing::Offset,
                                simd: false,
                                ..
                            }
                        )
                    });
                    let indirect_call = insns.iter().any(|&(_, _, ins)| matches!(ins, Ins::Blr(_)));
                    loads_vtable && indirect_call
                })
                .collect();
            found.sort_unstable();
            found.dedup();
            match found[..] {
                [box_drop] => box_drop,
                _ => return Err(format!("Box drop not unique ({} matches)", found.len())),
            }
        } else {
            match callees(image, word(vtable).unwrap_or_default())[..] {
                [box_drop, _] => box_drop,
                ref found => return Err(format!("Box drop not found ({} calls)", found.len())),
            }
        };

        // ASM: only the Error drop opens with `sub rcx, 2` and then `cmp rax, 7`, two registers.
        let send_poll = image
            .find(b"captcha: retry answered")
            .into_iter()
            .flat_map(|at| image.lea_refs(at))
            .collect();
        let send_poll = function(image, "send poll", send_poll)?;
        let mut errors: Vec<usize> = callees(image, send_poll)
            .into_iter()
            .filter(|&target| {
                let Some((start, end)) = image.function_bounds(target).filter(|&(start, _)| start == target) else {
                    return false;
                };
                if image.arm64 {
                    let insns = decoded_arm64(image, start, end.min(start + 0x60));
                    let has_sub2 = insns
                        .iter()
                        .any(|&(_, _, ins)| matches!(ins, Ins::Add { imm: -2, .. }));
                    let has_cmp7 = insns.iter().any(|&(_, _, ins)| {
                        matches!(
                            ins,
                            Ins::Add {
                                rd: 31,
                                imm: -7,
                                flags: true,
                                ..
                            }
                        )
                    });
                    return has_sub2 && has_cmp7;
                }
                let code = image.read(start, (end - start).min(0x40)).unwrap_or_default();
                let mut code = Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE).into_iter();
                code.any(|ins| ins.mnemonic() == Mnemonic::Sub && ins.try_immediate(1).ok() == Some(2))
                    && code.any(|ins| ins.mnemonic() == Mnemonic::Cmp && ins.try_immediate(1).ok() == Some(7))
            })
            .collect();
        errors.sort_unstable();
        errors.dedup();
        let [error_drop] = errors[..] else {
            return Err(format!("Error drop not unique ({} matches)", errors.len()));
        };

        let body = image
            .find(b"invalid Content-Type")
            .into_iter()
            .flat_map(|at| image.lea_refs(at))
            .collect();
        let body = function(image, "body builder", body)?;
        let (parts_content_type, content_type) = content_types(image, body);
        Ok(Native {
            send_bytes,
            join_drop: spawn(image)?[1],
            box_drop,
            error_drop,
            body,
            static_bytes: StaticBytesVtable(static_bytes),
            options: Shape {
                size: options,
                parts_content_type,
                content_type,
                flags: flags_offset(image, body),
            },
            token: token_field(image)?,
            spawn_args: spawn_args(image)?,
        })
    }

    // external_streaming.rs calls a foreign host the way external does: a default HttpRequest, then
    // Client::execute right before box_drop frees its future, then the response drop.
    #[cfg(windows)]
    pub(super) fn resolve_external(image: &Image, box_drop: usize) -> Result<External, String> {
        let first_call = |site: usize| {
            let (start, end) = image.function_bounds(site)?;
            let mut calls = image.calls_in(site, end).into_iter().map(|(_, target)| target);
            calls.find(|target| !(start..end).contains(target))
        };

        let builder = image
            .find(b"X-Installation-ID")
            .into_iter()
            .flat_map(|at| image.lea_refs(at))
            .collect();
        let builder = function(image, "header builder", builder)?;
        let header_map = *callees(image, builder).first().ok_or("HeaderMap::new not found")?;
        let mut inserts: Vec<usize> = [&b"X-Installation-ID"[..], b"X-Fingerprint"]
            .into_iter()
            .flat_map(|name| image.find(name))
            .flat_map(|at| image.lea_refs(at))
            .filter_map(first_call)
            .collect();
        inserts.sort_unstable();
        inserts.dedup();
        let [insert] = inserts[..] else {
            return Err(format!("header insert not unique ({} matches)", inserts.len()));
        };

        // The transport turns this message into its error with a helper that only calls str::to_owned.
        let mut messages: Vec<usize> = image
            .find(b"a host file body needs the host's transport")
            .into_iter()
            .flat_map(|at| image.lea_refs(at))
            .filter_map(first_call)
            .collect();
        messages.sort_unstable();
        messages.dedup();
        let message = match messages[..] {
            [message] => message,
            [] => return Err("transport error helper not found".to_owned()),
            _ => {
                return Err(format!(
                    "transport error helper not unique ({} matches)",
                    messages.len()
                ))
            }
        };
        let to_owned = match callees(image, message)[..] {
            [to_owned] => to_owned,
            ref found => return Err(format!("str::to_owned not found ({} calls)", found.len())),
        };

        let streaming = function(
            image,
            "external streaming poll",
            image.column_refs(b"external_streaming.rs", 22),
        )?;
        let calls = callees(image, streaming);
        let execute = match calls.iter().position(|&target| target == box_drop) {
            Some(at) if at > 0 => calls[at - 1],
            _ => return Err("Client::execute not found".to_owned()),
        };
        // ASM: the request is moved into execute with `mov ecx, size` and `rep movsb`.
        let (start, end) = image
            .function_bounds(streaming)
            .ok_or("external streaming poll has no unwind info")?;
        let code = decoded(image, start, end);
        let call = code
            .iter()
            .position(|ins| ins.code() == Code::Call_rel32_64 && ins.near_branch_target() as usize == execute)
            .ok_or("Client::execute call not found")?;
        let size = code[call.saturating_sub(6)..call]
            .iter()
            .find(|ins| ins.code() == Code::Mov_r32_imm32 && ins.op0_register() == Register::ECX)
            .map(|ins| ins.immediate32() as usize);
        if size != Some(HTTP_REQUEST * 8) {
            return Err(format!(
                "HttpRequest is {size:x?} bytes, expected {:#x}",
                HTTP_REQUEST * 8
            ));
        }
        let mut requests: Vec<usize> = calls
            .iter()
            .copied()
            .filter(|&target| callees(image, target).contains(&header_map))
            .collect();
        requests.sort_unstable();
        requests.dedup();
        let [request] = requests[..] else {
            return Err(format!("default HttpRequest not unique ({} matches)", requests.len()));
        };
        // The response drop frees the HeaderMap and the body Vec, both also dropped directly there.
        let mut drops: Vec<usize> = calls
            .iter()
            .copied()
            .filter(|&target| match callees(image, target)[..] {
                [map, vec] => calls.contains(&map) && calls.contains(&vec),
                _ => false,
            })
            .collect();
        drops.sort_unstable();
        drops.dedup();
        let [response_drop] = drops[..] else {
            return Err(format!("response drop not unique ({} matches)", drops.len()));
        };

        // hyper's h1 encode calls write_headers (HeaderMap::iter, Iter::next, HeaderName::as_str,
        // Vec::extend) and its title case twin, which starts with the same three. Encode calls as_str too.
        let encode = function(image, "hyper encode", image.column_refs(b"h1/role.rs", 13))?;
        let encode_calls = callees(image, encode);
        let lists: Vec<Vec<usize>> = encode_calls
            .iter()
            .map(|&target| {
                callees(image, target).into_iter().fold(Vec::new(), |mut calls, call| {
                    if !calls.contains(&call) {
                        calls.push(call);
                    }
                    calls
                })
            })
            .collect();
        let mut writers: Vec<&Vec<usize>> = lists
            .iter()
            .filter(|calls| {
                calls.len() == 4
                    && encode_calls.contains(&calls[2])
                    && lists.iter().any(|twin| twin.len() > 4 && twin[..3] == calls[..3])
            })
            .collect();
        writers.sort_unstable();
        writers.dedup();
        let [writer] = writers[..] else {
            return Err(format!("write_headers not unique ({} matches)", writers.len()));
        };
        Ok(External {
            execute,
            request,
            insert,
            to_owned,
            response_drop,
            header_iter: writer[0],
            header_next: writer[1],
            header_name: writer[2],
        })
    }

    extern "C-unwind" fn spawn_detour(
        core: *const usize,
        flag: usize,
        data: usize,
        vtable: usize,
        fifth: usize,
        sixth: usize,
    ) -> usize {
        // SAFETY: spawn reads the Arc pointer from its first argument too.
        let arc = unsafe { *core };
        if CORE.load(Ordering::Relaxed) != arc {
            // SAFETY: the strong count is the first word of the ArcInner.
            unsafe { (*(arc as *const AtomicUsize)).fetch_add(1, Ordering::Relaxed) };
            CORE.store(arc, Ordering::Release);
        }
        // SAFETY: the trampoline is set before the entry is patched. Newer spawns take a sixth
        // stack argument, and where spawn takes five the extra slot is the caller's and goes unread.
        let original: extern "C-unwind" fn(*const usize, usize, usize, usize, usize, usize) -> usize =
            unsafe { std::mem::transmute(SPAWN_TRAMP.load(Ordering::Acquire)) };
        original(core, flag, data, vtable, fifth, sixth)
    }

    // Only the spawn hook has to be in place before Phoenix starts. The rest is
    // resolved on the first request.
    pub fn install(image: &Image) -> String {
        let _ = IMAGE.set((image.base, image.size));
        let spawn = match spawn(image) {
            Ok([spawn, _]) => spawn,
            Err(err) => return format!("rest: {err}"),
        };
        match arguments::forwards(image, spawn, SPAWN_ARGUMENTS) {
            Ok(_) | Err(arguments::Refusal::Fewer { .. }) => {}
            Err(refusal) => return format!("rest: {}", refusal.describe("spawn")),
        }
        // SAFETY: the signature starts at spawn's entry and the detour matches its ABI.
        match unsafe { Hook::install(spawn, spawn_detour as *const () as usize, &SPAWN_TRAMP) } {
            Ok(_) => format!("rest: spawn hooked at {spawn:#x}"),
            Err(err) => format!("rest: spawn hook failed: {err}"),
        }
    }

    fn put_bytes(options: &mut Options, at: usize, bytes: &[u8]) {
        for (at, &byte) in (at..).zip(bytes) {
            let shift = at % 8 * 8;
            let word = &mut options[at / 8];
            *word = *word & !(0xff << shift) | u64::from(byte) << shift;
        }
    }

    fn put_words(options: &mut [u64], at: usize, words: &[u64]) {
        options[at / 8..at / 8 + words.len()].copy_from_slice(words);
    }

    pub fn put_body(
        options: &mut [u64],
        layout: &Layout,
        content_type: &'static str,
        body: &'static [u8],
        static_bytes: StaticBytesVtable,
    ) {
        let text = [0, content_type.as_ptr() as usize, content_type.len()];
        put_words(options, layout.content_type, &text.map(|word| word as u64));
        let bytes = [static_bytes.0, body.as_ptr() as usize, body.len(), 0];
        put_words(options, layout.body, &bytes.map(|word| word as u64));
    }

    pub fn defaults(layout: &Layout) -> Options {
        let mut options = [0u64; OPTIONS_WORDS];
        options[layout.tag / 8] = 2;
        for &at in layout.empty_lists {
            options[at / 8] = 8;
        }
        for &at in layout.none {
            options[at / 8] = u64::MAX;
        }
        for &at in layout.none_dwords {
            put_bytes(&mut options, at, &u32::MAX.to_le_bytes());
        }
        options
    }

    pub(crate) fn fill(
        layout: &Layout,
        anonymous: bool,
        content_type: &'static str,
        body: Option<(&'static [u8], StaticBytesVtable)>,
        headers: &[[usize; 6]],
    ) -> Options {
        let mut options = defaults(layout);
        if anonymous {
            put_bytes(&mut options, layout.flags, &[1, 0, 0, 0, 1, 1]);
        }
        if let Some((body, static_bytes)) = body {
            put_body(&mut options, layout, content_type, body, static_bytes);
        }
        if !headers.is_empty() {
            let list = [headers.len(), headers.as_ptr() as usize, headers.len()];
            put_words(&mut options, layout.headers, &list.map(|word| word as u64));
        }
        options
    }

    // Bytes is {vtable, ptr, len, data}; its vtable drop is at +0x20.
    pub unsafe fn take_bytes(bytes: *mut u64) -> String {
        let [vtable, ptr, len] = [*bytes, *bytes.add(1), *bytes.add(2)].map(|word| word as usize);
        let text = String::from_utf8_lossy(std::slice::from_raw_parts(ptr as *const u8, len)).into_owned();
        let drop: extern "C-unwind" fn(*mut u64, usize, usize) =
            std::mem::transmute(*((vtable + 0x20) as *const usize));
        drop(bytes.add(3), ptr, len);
        text
    }

    // send_bytes output: -1 Ok (Bytes +0x30, status +0x50), else an Error.
    unsafe fn finish(native: &Native, layout: &Layout, out: &mut [u64; 16]) -> Result<Response, String> {
        let words = out.as_mut_ptr();
        if out[0] == OK {
            let status = *words.cast::<u8>().add(0x50).cast::<u16>();
            let text = take_bytes(words.add(6));
            return Ok(Response {
                status,
                headers: Default::default(),
                text,
                bytes: Vec::new(),
            });
        }
        let tag = out[0];
        let status = match tag {
            0 | 1 | 3 => Some(*words.cast::<u8>().add(0x70).cast::<u16>()),
            4 | 5 => Some(400),
            6 | 8 => Some(401),
            7 => Some(429),
            _ => None,
        };
        let mut text = String::new();
        if matches!(tag, 0 | 1 | 3) {
            let mut body = [0u64; 13];
            let options = defaults(layout);
            #[cfg(target_arch = "aarch64")]
            arm64::call_sret(
                native.body,
                body.as_mut_ptr().cast(),
                [words.add(5) as usize, options.as_ptr() as usize, 0, 0, 0, 0, 0, 0],
            );
            #[cfg(not(target_arch = "aarch64"))]
            {
                let build: extern "C-unwind" fn(*mut u64, *const u64, *const u64) = std::mem::transmute(native.body);
                build(body.as_mut_ptr(), words.add(5), options.as_ptr());
            }
            if body[0] == OK && body[1] == 1 {
                text = take_bytes(body.as_mut_ptr().add(2));
            }
        }
        let drop: extern "C-unwind" fn(*mut u64) = std::mem::transmute(native.error_drop);
        drop(words);
        match status {
            Some(status) => Ok(Response {
                status,
                headers: Default::default(),
                text,
                bytes: Vec::new(),
            }),
            None => Err(format!("request failed (error {tag})")),
        }
    }

    unsafe fn drop_future(future: &mut Option<[usize; 2]>) {
        if let Some(future) = future.take() {
            let native = NATIVE.get().and_then(|native| native.as_ref().ok()).unwrap();
            let drop: extern "C-unwind" fn(*const [usize; 2]) = std::mem::transmute(native.box_drop);
            drop(&future);
        }
    }

    // Runs a reply handler on Phoenix's executor. A panic in it ends there and
    // never unwinds into Phoenix.
    pub(super) fn settle(done: Option<Done>, result: Result<Response, String>) {
        let Some(done) = done else { return };
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| done(result))).is_err() {
            log("rest: a reply handler panicked, its reply is dropped");
        }
    }

    unsafe extern "C-unwind" fn poll_request(data: *mut Request, cx: *mut c_void) -> u8 {
        let request = &mut *data;
        let Some(Ok(native)) = NATIVE.get() else { return 0 };
        let future = match request.future {
            Some(future) => future,
            None => {
                let core = CORE.load(Ordering::Acquire);
                let client = core + native.token.client;
                if *((*(client as *const usize) + native.token.no_token) as *const u8) == 0xff {
                    settle(request.done.take(), Err("not signed in".to_owned()));
                    return 0;
                }
                let mut future = [0usize; 2];
                eq_call_fat(
                    client,
                    request.method.as_mut_ptr() as usize,
                    request.route.as_ptr() as usize,
                    request.route.len(),
                    0,
                    request.options.as_ptr() as usize,
                    native.send_bytes,
                    &mut future,
                );
                request.future = Some(future);
                future
            }
        };
        let mut out = [0u64; 16];
        #[cfg(target_arch = "aarch64")]
        {
            let poll = *((future[1] + 0x18) as *const usize);
            arm64::call_sret(poll, out.as_mut_ptr().cast(), [future[0], cx as usize, 0, 0, 0, 0, 0, 0]);
        }
        #[cfg(not(target_arch = "aarch64"))]
        {
            let poll: extern "C-unwind" fn(*mut u64, usize, *mut c_void) =
                std::mem::transmute(*((future[1] + 0x18) as *const usize));
            poll(out.as_mut_ptr(), future[0], cx);
        }
        if out[0] == PENDING {
            return 1;
        }
        let result = finish(native, request.layout, &mut out);
        if FIRST_ANSWER.set(()).is_ok() {
            log(&match &result {
                Ok(response) => format!(
                    "rest: first answer {} with {} bytes",
                    response.status,
                    response.text.len()
                ),
                Err(err) => format!("rest: first answer failed: {err}"),
            });
        }
        drop_future(&mut request.future);
        settle(request.done.take(), result);
        0
    }

    unsafe extern "C-unwind" fn drop_request(data: *mut Request) {
        let mut request = Box::from_raw(data);
        drop_future(&mut request.future);
        settle(request.done.take(), Err("the request was cancelled".to_owned()));
    }

    #[cfg(windows)]
    unsafe extern "C" fn clone_body(
        out: *mut [usize; 4],
        data: *const *const Body,
        ptr: usize,
        len: usize,
    ) -> *mut [usize; 4] {
        (**data).refs.fetch_add(1, Ordering::Relaxed);
        *out = [BODY_VTABLE.get().unwrap().as_ptr() as usize, ptr, len, *data as usize];
        out
    }

    #[cfg(windows)]
    unsafe extern "C" fn drop_body(data: *mut *mut Body, _: usize, _: usize) {
        if (**data).refs.fetch_sub(1, Ordering::Release) == 1 {
            std::sync::atomic::fence(Ordering::Acquire);
            drop(Box::from_raw(*data));
        }
    }

    #[cfg(windows)]
    unsafe extern "C-unwind" fn poll_fetch(data: *mut Fetch, cx: *mut c_void) -> u8 {
        let fetch = &mut *data;
        let (Some(Ok(native)), Some(Ok(external))) = (NATIVE.get(), EXTERNAL.get()) else {
            return 0;
        };
        let future = match fetch.future {
            Some(future) => future,
            None => {
                let mut request = [0u64; HTTP_REQUEST];
                let new: extern "C-unwind" fn(*mut u64) -> *mut u64 = std::mem::transmute(external.request);
                new(request.as_mut_ptr());
                let insert: extern "C-unwind" fn(*mut u64, *const u8, usize, *const u8, usize) =
                    std::mem::transmute(external.insert);
                for (name, value) in &fetch.headers {
                    insert(
                        request.as_mut_ptr(),
                        name.as_ptr(),
                        name.len(),
                        value.as_ptr(),
                        value.len(),
                    );
                }
                // Phoenix frees the URL, so it has to come from Phoenix's allocator.
                let to_owned: extern "C-unwind" fn(*mut u64, *const u8, usize) -> *mut u64 =
                    std::mem::transmute(external.to_owned);
                to_owned(request.as_mut_ptr().add(0x98 / 8), fetch.url.as_ptr(), fetch.url.len());
                put_words(&mut request, 0xd0, &[fetch.method, 0, 0]);
                if let Some(bytes) = fetch.body.take() {
                    let vtable = BODY_VTABLE.get_or_init(|| {
                        let phoenix = native.static_bytes.0 as *const usize;
                        [
                            clone_body as *const () as usize,
                            *phoenix.add(1),
                            *phoenix.add(2),
                            *phoenix.add(3),
                            drop_body as *const () as usize,
                        ]
                    });
                    let (ptr, len) = (bytes.as_ptr() as u64, bytes.len() as u64);
                    let body = Box::into_raw(Box::new(Body {
                        refs: AtomicUsize::new(1),
                        _bytes: bytes,
                    }));
                    put_words(&mut request, 0x60, &[1, vtable.as_ptr() as u64, ptr, len, body as u64]);
                }
                let mut future = [0usize; 2];
                let request = request.as_mut_ptr() as usize;
                eq_call_fat(fetch.client, request, 0, 0, 0, 0, external.execute, &mut future);
                fetch.future = Some(future);
                future
            }
        };
        let mut out = [0u64; 16];
        #[cfg(target_arch = "aarch64")]
        {
            let poll = *((future[1] + 0x18) as *const usize);
            arm64::call_sret(poll, out.as_mut_ptr().cast(), [future[0], cx as usize, 0, 0, 0, 0, 0, 0]);
        }
        #[cfg(not(target_arch = "aarch64"))]
        {
            let poll: extern "C-unwind" fn(*mut u64, usize, *mut c_void) =
                std::mem::transmute(*((future[1] + 0x18) as *const usize));
            poll(out.as_mut_ptr(), future[0], cx);
        }
        if out[0] == PENDING {
            return 1;
        }
        drop_future(&mut fetch.future);
        // Transport output: -1 an error at +8, leaked since its drop is not located. Else
        // HeaderMap +0, body Vec cap +0x60, ptr +0x68, len +0x70, status +0x78.
        let result = if out[0] == u64::MAX {
            Err("the request failed".to_owned())
        } else {
            const BODY_LIMIT: usize = 32 << 20;
            let body = (out[14] as usize <= BODY_LIMIT)
                .then(|| std::slice::from_raw_parts(out[13] as *const u8, out[14] as usize).to_vec());
            let status = out[15] as u16;
            // Iter::next yields every value of a name, HeaderValue is Bytes {vtable, ptr, len, data}.
            let mut headers = std::collections::BTreeMap::new();
            let mut iter = [0usize; 4];
            let start: extern "C-unwind" fn(*mut [usize; 4], *const u64) = std::mem::transmute(external.header_iter);
            start(&mut iter, out.as_ptr());
            let iter = iter.as_mut_ptr() as usize;
            loop {
                let mut pair = [0usize; 2];
                eq_call_fat(iter, 0, 0, 0, 0, 0, external.header_next, &mut pair);
                let [name, value] = pair;
                if name == 0 {
                    break;
                }
                let mut text = [0usize; 2];
                eq_call_fat(name, 0, 0, 0, 0, 0, external.header_name, &mut text);
                let name = std::slice::from_raw_parts(text[0] as *const u8, text[1]);
                let value =
                    std::slice::from_raw_parts(*((value + 8) as *const *const u8), *((value + 16) as *const usize));
                let value = String::from_utf8_lossy(value).into_owned();
                headers
                    .entry(String::from_utf8_lossy(name).to_ascii_lowercase())
                    .and_modify(|joined: &mut String| {
                        joined.push_str(", ");
                        joined.push_str(&value);
                    })
                    .or_insert(value);
            }
            let drop: extern "C-unwind" fn(*mut u64) = std::mem::transmute(external.response_drop);
            drop(out.as_mut_ptr());
            match body {
                Some(bytes) => Ok(Response {
                    status,
                    headers,
                    text: String::from_utf8_lossy(&bytes).into_owned(),
                    bytes,
                }),
                None => Err(format!("the response is larger than {} MiB", BODY_LIMIT >> 20)),
            }
        };
        settle(fetch.done.take(), result);
        0
    }

    #[cfg(windows)]
    unsafe extern "C-unwind" fn drop_fetch(data: *mut Fetch) {
        let mut fetch = Box::from_raw(data);
        drop_future(&mut fetch.future);
        settle(fetch.done.take(), Err("the request was cancelled".to_owned()));
    }

    fn loaded() -> Option<&'static Native> {
        NATIVE
            .get_or_init(|| {
                let native = IMAGE
                    .get()
                    .ok_or_else(|| "host image not found".to_owned())
                    .and_then(|&(base, size)| {
                        let image = Image::loaded(base, size);
                        let res = resolve(&image);
                        image.release_tables();
                        crate::utils::sys::release_memory_pressure();
                        res
                    });
                if let Err(err) = &native {
                    log(&format!("rest: {err}"));
                }
                native
            })
            .as_ref()
            .ok()
    }

    fn method(request: &Value) -> Option<u64> {
        match request["method"].as_str()?.to_ascii_uppercase().as_str() {
            "GET" => Some(1),
            "POST" => Some(2),
            "PUT" => Some(3),
            "DELETE" => Some(4),
            "HEAD" => Some(5),
            "PATCH" => Some(8),
            _ => None,
        }
    }

    // SAFETY: spawn takes a Box<dyn Future> as data and vtable, and its stack arguments are the
    // ones Phoenix's typing.rs caller passes. CORE holds a strong count.
    unsafe fn spawn_future(native: &Native, data: usize, vtable: usize) {
        let core = &CORE;
        let tramp = SPAWN_TRAMP.load(Ordering::Acquire);
        let handle = match native.spawn_args {
            SpawnArgs::LocationFifth => {
                let spawn: extern "C-unwind" fn(*const AtomicUsize, usize, usize, usize, *const Location) -> usize =
                    std::mem::transmute(tramp);
                spawn(core, 0, data, vtable, &LOCATION)
            }
            SpawnArgs::ZeroThenLocation => {
                let spawn: extern "C-unwind" fn(
                    *const AtomicUsize,
                    usize,
                    usize,
                    usize,
                    usize,
                    *const Location,
                ) -> usize = std::mem::transmute(tramp);
                spawn(core, 0, data, vtable, 0, &LOCATION)
            }
        };
        let join_drop: extern "C-unwind" fn(*const usize) = std::mem::transmute(native.join_drop);
        join_drop(&handle);
    }

    pub fn send(request: &Value, anonymous: bool, done: Done) {
        let Some(native) = loaded() else {
            return done(Err("RestAPI is not available on this Discord build".to_owned()));
        };
        let layout = match native.layout() {
            Ok(layout) => layout,
            Err(err) => {
                if REFUSAL_LOGGED.set(()).is_ok() {
                    log(&format!("rest: {err}"));
                }
                return done(Err("RestAPI is not available on this Discord build".to_owned()));
            }
        };
        let core = CORE.load(Ordering::Acquire);
        if core == 0 {
            return done(Err("Discord is not ready yet".to_owned()));
        }
        let Some(method) = method(request) else {
            return done(Err("unsupported method".to_owned()));
        };

        let mut content_type = "";
        let mut body = None;
        if !request["body"].is_null() {
            content_type = "application/json";
            // Phoenix's static Bytes vtable needs data that lives forever.
            let bytes: &'static [u8] = Vec::leak(request["body"].to_string().into_bytes());
            body = Some((bytes, native.static_bytes));
        }
        let header_text: Vec<String> = request["headers"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(key, value)| Some([key.clone(), value.as_str()?.to_owned()]))
            .flatten()
            .collect();
        let headers: Vec<[usize; 6]> = header_text
            .chunks(2)
            .map(|pair| {
                let [key, value] = [&pair[0], &pair[1]];
                [
                    key.len(),
                    key.as_ptr() as usize,
                    key.len(),
                    value.len(),
                    value.as_ptr() as usize,
                    value.len(),
                ]
            })
            .collect();
        let options = fill(layout, anonymous, content_type, body, &headers);

        let request = Box::into_raw(Box::new(Request {
            method: [method, 0, 0],
            route: request["path"].as_str().unwrap_or_default().to_owned(),
            options,
            layout,
            _content_type: content_type,
            _headers: headers,
            _header_text: header_text,
            future: None,
            done: Some(done),
        }));
        unsafe { spawn_future(native, request as usize, &FUTURE_VTABLE as *const FutureVtable as usize) };
    }

    #[cfg(windows)]
    pub fn external(request: &Value, body: Option<(Vec<u8>, &'static str)>, done: Done) {
        let Some(native) = loaded() else {
            return done(Err("RestAPI is not available on this Discord build".to_owned()));
        };
        let external = EXTERNAL.get_or_init(|| {
            let external = IMAGE
                .get()
                .ok_or_else(|| "host image not found".to_owned())
                .and_then(|&(base, size)| {
                    let image = Image::loaded(base, size);
                    let res = resolve_external(&image, native.box_drop);
                    image.release_tables();
                    crate::utils::sys::release_memory_pressure();
                    res
                });
            if let Err(err) = &external {
                log(&format!("rest: {err}"));
            }
            external
        });
        if external.is_err() {
            return done(Err("RestAPI is not available on this Discord build".to_owned()));
        }
        let core = CORE.load(Ordering::Acquire);
        if core == 0 {
            return done(Err("Discord is not ready yet".to_owned()));
        }
        let Some(method) = method(request) else {
            return done(Err("unsupported method".to_owned()));
        };
        let mut headers: Vec<(String, String)> = request["headers"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
            .collect();
        // GitHub's API refuses requests without a User-Agent.
        let content_type = body.as_ref().map(|&(_, kind)| ("Content-Type", kind));
        for (name, value) in [("User-Agent", "Equicord")].into_iter().chain(content_type) {
            if !headers.iter().any(|(key, _)| key.eq_ignore_ascii_case(name)) {
                headers.push((name.to_owned(), value.to_owned()));
            }
        }
        let fetch = Box::into_raw(Box::new(Fetch {
            client: core + native.token.client,
            method,
            url: request["path"].as_str().unwrap_or_default().to_owned(),
            headers,
            body: body.map(|(bytes, _)| bytes),
            future: None,
            done: Some(done),
        }));
        unsafe {
            spawn_future(
                native,
                fetch as usize,
                &FETCH_VTABLE as *const FutureVtable<Fetch> as usize,
            )
        };
    }
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    #[test]
    fn a_reply_handler_that_panics_does_not_unwind_into_its_caller() {
        let ran = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = ran.clone();
        super::native::settle(
            Some(Box::new(move |_| {
                seen.store(true, std::sync::atomic::Ordering::Release);
                panic!("made-up handler failure");
            })),
            Err("the request failed".to_owned()),
        );
        assert!(ran.load(std::sync::atomic::Ordering::Acquire));
        super::native::settle(None, Err("the request failed".to_owned()));
    }
    #[cfg(windows)]
    use std::ffi::c_void;

    #[cfg(windows)]
    use crate::utils::image::Image;
    #[cfg(windows)]
    use crate::utils::pins::Count;
    use crate::utils::pins::{Offset, Pins, Size};

    #[cfg(windows)]
    #[link(name = "kernel32")]
    extern "system" {
        fn VirtualAlloc(addr: *const c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
    }

    // Copies the sections to their RVAs at the preferred base, so absolute
    // pointers in the image are right without applying relocations.
    #[cfg(windows)]
    fn map(path: &std::path::Path) -> Image {
        let file = std::fs::read(path).unwrap();
        let read = |at: usize, len: usize| {
            u64::from_le_bytes(file[at..at + 8].try_into().unwrap()) & (u64::MAX >> (64 - 8 * len))
        };
        let pe = read(0x3c, 4) as usize;
        let (base, size) = (read(pe + 0x30, 8) as usize, read(pe + 0x50, 4) as usize);
        // SAFETY: a fresh allocation at the image's preferred base.
        let mapped = unsafe { VirtualAlloc(base as *const c_void, size, 0x3000, 0x04) } as usize;
        assert_eq!(mapped, base, "the preferred base is taken in this process");
        let copy = |to: usize, from: usize, len: usize| {
            // SAFETY: to..to + len lies inside the allocation, from..from + len inside the file.
            unsafe { std::ptr::copy_nonoverlapping(file[from..from + len].as_ptr(), (base + to) as *mut u8, len) };
        };
        copy(0, 0, read(pe + 0x54, 4) as usize);
        let sections = pe + 0x18 + read(pe + 0x14, 2) as usize;
        for i in 0..read(pe + 6, 2) as usize {
            let at = sections + i * 40;
            let len = (read(at + 0x10, 4) as usize).min(read(at + 8, 4) as usize);
            copy(read(at + 0xc, 4) as usize, read(at + 0x14, 4) as usize, len);
        }
        Image::loaded(base, size)
    }

    #[test]
    fn spawn_reads_no_argument_past_the_six_its_detour_forwards() {
        use crate::utils::arguments::{forwards, Refusal};
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let [spawn, _] = super::native::spawn(&image).unwrap();
            let checked = forwards(&image, spawn, 6);
            assert!(
                matches!(checked, Ok(()) | Err(Refusal::Fewer { .. })),
                "{variable}: {checked:?}"
            );
        }
    }

    #[test]
    fn locates_rest_functions() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let [spawn, join_drop] = super::native::spawn(&image).unwrap();
            let native = super::native::resolve(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            assert_eq!(native.join_drop, join_drop);
            assert!(native.layout().is_ok(), "{variable}: {:?}", native.options);
            let mut pins = Pins::open(&image, "rest.native");
            pins.address("spawn", spawn);
            pins.address("join_drop", join_drop);
            pins.address("send_bytes", native.send_bytes);
            pins.address("box_drop", native.box_drop);
            pins.address("error_drop", native.error_drop);
            pins.address("body", native.body);
            pins.address("static_bytes", native.static_bytes.address());
            let shape = &native.options;
            pins.pin("options.size", Size(shape.size));
            pins.pin(
                "options.parts_content_type_offset",
                shape.parts_content_type.map(Offset),
            );
            pins.pin("options.content_type_offset", shape.content_type.map(Offset));
            pins.pin("options.flags_offset", shape.flags.map(Offset));
            let token = super::native::token_field(&image).unwrap();
            pins.pin("token.client_offset", Offset(token.client));
            pins.pin("token.no_token_offset", Offset(token.no_token));
            if !image.arm64 {
                assert_eq!(native.spawn_args, super::native::SpawnArgs::ZeroThenLocation);
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn locates_external_functions() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let native = super::native::resolve(&image).unwrap();
        let external = super::native::resolve_external(&image, native.box_drop).unwrap();
        let mut pins = Pins::open(&image, "rest.external");
        pins.address("execute", external.execute);
        pins.address("request", external.request);
        pins.address("insert", external.insert);
        pins.address("to_owned", external.to_owned);
        pins.address("response_drop", external.response_drop);
        pins.address("header_iter", external.header_iter);
        pins.address("header_next", external.header_next);
        pins.address("header_name", external.header_name);
    }

    const NO_TOKEN_FLAGS: u64 = 0x0000_0101_0000_0001;
    const LOW_DWORD: u64 = 0xffff_ffff;

    fn filled(layout: &super::native::Layout) -> ([u64; 83], [u64; 3]) {
        static CONTENT_TYPE: &str = "application/json";
        static BODY: &[u8] = b"{}";
        let headers = vec![[1, 2, 3, 4, 5, 6]];
        let options = super::native::fill(
            layout,
            true,
            CONTENT_TYPE,
            Some((BODY, super::native::StaticBytesVtable::new(0x5150))),
            &headers,
        );
        let pointers = [CONTENT_TYPE.as_ptr(), BODY.as_ptr(), headers.as_ptr().cast()].map(|at| at as u64);
        (options, pointers)
    }

    #[test]
    fn fills_the_218_byte_options() {
        let (options, [text, body, headers]) = filled(&super::native::OPTIONS_218);
        let mut expected = [0u64; 83];
        expected[0x10 / 8] = 2;
        expected[0xc8 / 8] = 8;
        for at in [0xd8, 0x120, 0x138, 0x188] {
            expected[at / 8] = u64::MAX;
        }
        expected[0x150 / 8..0x168 / 8].copy_from_slice(&[0, text, 16]);
        expected[0x168 / 8..0x188 / 8].copy_from_slice(&[0x5150, body, 2, 0]);
        expected[0x1a0 / 8..0x1b8 / 8].copy_from_slice(&[1, headers, 1]);
        for at in [0x1c0, 0x1d0, 0x1e0] {
            expected[at / 8] = LOW_DWORD;
        }
        expected[0x208 / 8] = NO_TOKEN_FLAGS;
        assert_eq!(options, expected);
    }

    #[test]
    fn fills_the_258_byte_options() {
        let (options, [text, body, headers]) = filled(&super::native::OPTIONS_258);
        let mut expected = [0u64; 83];
        expected[0] = 2;
        expected[0xd0 / 8] = 8;
        expected[0xe8 / 8] = 8;
        for at in [0xf8, 0x140, 0x158, 0x1a8] {
            expected[at / 8] = u64::MAX;
        }
        expected[0x170 / 8..0x188 / 8].copy_from_slice(&[0, text, 16]);
        expected[0x188 / 8..0x1a8 / 8].copy_from_slice(&[0x5150, body, 2, 0]);
        expected[0x1c0 / 8..0x1d8 / 8].copy_from_slice(&[1, headers, 1]);
        for at in [0x1e0, 0x1f0, 0x200, 0x210] {
            expected[at / 8] = LOW_DWORD;
        }
        expected[0x240 / 8] = NO_TOKEN_FLAGS;
        assert_eq!(options, expected);
    }

    #[test]
    fn fills_the_290_byte_options() {
        let (options, [text, body, headers]) = filled(&super::native::OPTIONS_290);
        let mut expected = [0u64; 83];
        expected[0] = 2;
        expected[0xf0 / 8] = 8;
        expected[0x108 / 8] = 8;
        for at in [0xc8, 0x118, 0x160, 0x178, 0x1c8, 0x1f8] {
            expected[at / 8] = u64::MAX;
        }
        expected[0x190 / 8..0x1a8 / 8].copy_from_slice(&[0, text, 16]);
        expected[0x1a8 / 8..0x1c8 / 8].copy_from_slice(&[0x5150, body, 2, 0]);
        expected[0x210 / 8..0x228 / 8].copy_from_slice(&[1, headers, 1]);
        for at in [0x230, 0x240, 0x250] {
            expected[at / 8] = LOW_DWORD;
        }
        expected[0x280 / 8] = NO_TOKEN_FLAGS;
        assert_eq!(options, expected);
    }

    #[test]
    fn fills_the_298_byte_options() {
        let (options, [text, body, headers]) = filled(&super::native::OPTIONS_298);
        let mut expected = [0u64; 83];
        expected[0] = 2;
        expected[0xf0 / 8] = 8;
        expected[0x108 / 8] = 8;
        for at in [0xc8, 0x118, 0x160, 0x178, 0x1c8, 0x1f8] {
            expected[at / 8] = u64::MAX;
        }
        expected[0x190 / 8..0x1a8 / 8].copy_from_slice(&[0, text, 16]);
        expected[0x1a8 / 8..0x1c8 / 8].copy_from_slice(&[0x5150, body, 2, 0]);
        expected[0x210 / 8..0x228 / 8].copy_from_slice(&[1, headers, 1]);
        for at in [0x230, 0x240, 0x250] {
            expected[at / 8] = LOW_DWORD;
        }
        expected[0x288 / 8] = NO_TOKEN_FLAGS;
        assert_eq!(options, expected);
    }

    #[test]
    fn leaves_content_type_and_headers_unset_without_them() {
        let options = super::native::fill(&super::native::OPTIONS_258, false, "", None, &[]);
        assert_eq!(
            [0x170, 0x188, 0x1c0, 0x240].map(|at| options[at / 8]),
            [u64::MAX, 0, u64::MAX, 0]
        );
        let options = super::native::fill(&super::native::OPTIONS_218, false, "", None, &[]);
        assert_eq!(
            [0x150, 0x168, 0x1a0, 0x208].map(|at| options[at / 8]),
            [u64::MAX, 0, u64::MAX, 0]
        );
        let options = super::native::fill(&super::native::OPTIONS_290, false, "", None, &[]);
        assert_eq!(
            [0x190, 0x1a8, 0x1c8, 0x210, 0x280].map(|at| options[at / 8]),
            [u64::MAX, 0, u64::MAX, u64::MAX, 0]
        );
        let options = super::native::fill(&super::native::OPTIONS_298, false, "", None, &[]);
        assert_eq!(
            [0x190, 0x1a8, 0x1c8, 0x210, 0x280, 0x288].map(|at| options[at / 8]),
            [u64::MAX, 0, u64::MAX, u64::MAX, 0, 0]
        );
    }

    #[cfg(windows)]
    #[test]
    fn defaults_match_the_saved_messages_options() {
        use iced_x86::{Decoder, DecoderOptions, Mnemonic, OpKind, Register};
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let mut pins = Pins::open(&image, "rest.defaults");
        let start = pins.address_by_hand(
            "store.start",
            "It is the first of the stores through rdx that fill the default request options in the saved \
             messages send.",
        );
        let end = pins.address_by_hand("store.end", "It is the address just past the last of those stores.");
        let code = image.read(start, end - start).unwrap();
        let widest = |register: Register| match register {
            Register::AL | Register::EAX => Register::RAX,
            other => other,
        };
        let mut registers: std::collections::HashMap<Register, u128> = std::collections::HashMap::new();
        let mut pushed = 0u64;
        let mut written = std::collections::BTreeMap::new();
        for ins in Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE) {
            match ins.mnemonic() {
                Mnemonic::Xor | Mnemonic::Xorps => {
                    registers.insert(widest(ins.op0_register()), 0u128);
                }
                Mnemonic::Push => pushed = ins.try_immediate(0).unwrap(),
                Mnemonic::Pop => {
                    registers.insert(widest(ins.op0_register()), u128::from(pushed));
                }
                _ if ins.op0_kind() == OpKind::Memory && ins.memory_base() == Register::RDX => {
                    let value = match ins.op1_kind() {
                        OpKind::Register => registers[&widest(ins.op1_register())],
                        _ => u128::from(ins.try_immediate(1).unwrap()),
                    };
                    let value = match ins.mnemonic() {
                        Mnemonic::And if value == 0 => 0,
                        Mnemonic::Or if value == u128::from(u64::MAX) => u128::MAX,
                        Mnemonic::Mov | Mnemonic::Movups => value,
                        other => panic!("unexpected store {other:?} at {:#x}", ins.ip()),
                    };
                    let at = ins.memory_displacement64() as usize;
                    for byte in 0..ins.memory_size().size() {
                        written.insert(at + byte, (value >> (8 * byte)) as u8);
                    }
                }
                _ => {}
            }
        }
        pins.pin("store.written_bytes", Count(written.len()));
        let layout = super::native::resolve(&image).unwrap().layout().unwrap();
        let idempotent_retries = match layout.size {
            0x290 => 0x28d,
            0x298 => 0x295,
            size => panic!("no idempotent retry limit offset known for {size:#x} byte options"),
        };
        assert_eq!(written.get(&idempotent_retries), Some(&2));
        let defaults = super::native::defaults(layout);
        let defaults: Vec<u8> = defaults.iter().flat_map(|word| word.to_le_bytes()).collect();
        let differing: Vec<usize> = written
            .iter()
            .filter(|&(&at, &byte)| at != idempotent_retries && defaults[at] != byte)
            .map(|(&at, _)| at)
            .collect();
        assert_eq!(differing, Vec::<usize>::new());
        let unwritten: Vec<usize> = (0..layout.size)
            .filter(|at| defaults[*at] != 0 && !written.contains_key(at))
            .collect();
        assert_eq!(unwritten, Vec::<usize>::new());
    }

    fn native(options: super::native::Shape) -> super::native::Native {
        super::native::Native {
            send_bytes: 0,
            join_drop: 0,
            box_drop: 0,
            error_drop: 0,
            body: 0,
            static_bytes: super::native::StaticBytesVtable::new(0),
            options,
            token: super::native::TokenField {
                client: 0x6e8,
                no_token: 0xf0,
            },
            spawn_args: super::native::SpawnArgs::ZeroThenLocation,
        }
    }

    fn shape(size: usize, content_type: Option<usize>, flags: Option<usize>) -> super::native::Shape {
        super::native::Shape {
            size,
            parts_content_type: None,
            content_type,
            flags,
        }
    }

    fn parts_shape(parts_content_type: Option<usize>, content_type: usize) -> super::native::Shape {
        super::native::Shape {
            parts_content_type,
            ..shape(0x290, Some(content_type), Some(0x280))
        }
    }

    #[test]
    fn refuses_an_options_size_without_a_layout() {
        let refused = native(shape(0x238, Some(0x170), Some(0x240))).layout();
        assert_eq!(refused, Err(super::native::LayoutError::Size(0x238)));
        assert_eq!(
            refused.unwrap_err().to_string(),
            "request options are 0x238 bytes, no layout has that size"
        );
    }

    #[test]
    fn refuses_a_moved_flag_block() {
        assert_eq!(
            native(shape(0x258, Some(0x170), Some(0x248))).layout(),
            Err(super::native::LayoutError::FlagsMoved {
                layout: 0x240,
                code: 0x248
            })
        );
    }

    #[test]
    fn refuses_a_moved_content_type() {
        assert_eq!(
            native(shape(0x258, Some(0x150), Some(0x240))).layout(),
            Err(super::native::LayoutError::ContentTypeMoved {
                layout: 0x170,
                code: 0x150
            })
        );
    }

    #[test]
    fn refuses_a_parts_content_type_the_layout_does_not_have() {
        assert_eq!(
            native(parts_shape(None, 0x190)).layout(),
            Err(super::native::LayoutError::PartsContentTypeMoved {
                layout: Some(0x1c8),
                code: None
            })
        );
        assert_eq!(
            native(parts_shape(Some(0x1d0), 0x190)).layout(),
            Err(super::native::LayoutError::PartsContentTypeMoved {
                layout: Some(0x1c8),
                code: Some(0x1d0)
            })
        );
        let refused = native(super::native::Shape {
            parts_content_type: Some(0x150),
            ..shape(0x258, Some(0x170), Some(0x240))
        })
        .layout();
        assert_eq!(
            refused,
            Err(super::native::LayoutError::PartsContentTypeMoved {
                layout: None,
                code: Some(0x150)
            })
        );
        assert_eq!(
            refused.unwrap_err().to_string(),
            "the body parts content type is at 0x150 in Phoenix, the layout has none"
        );
    }

    #[test]
    fn refuses_offsets_it_could_not_read() {
        assert_eq!(
            native(shape(0x258, None, Some(0x240))).layout(),
            Err(super::native::LayoutError::ContentTypeUnread)
        );
        assert_eq!(
            native(shape(0x218, Some(0x150), None)).layout(),
            Err(super::native::LayoutError::FlagsUnread)
        );
    }

    #[test]
    fn accepts_each_layout_its_code_agrees_with() {
        assert_eq!(
            native(shape(0x218, Some(0x150), Some(0x208))).layout(),
            Ok(&super::native::OPTIONS_218)
        );
        assert_eq!(
            native(shape(0x258, Some(0x170), Some(0x240))).layout(),
            Ok(&super::native::OPTIONS_258)
        );
        assert_eq!(
            native(parts_shape(Some(0x1c8), 0x190)).layout(),
            Ok(&super::native::OPTIONS_290)
        );
        assert_eq!(
            native(super::native::Shape {
                parts_content_type: Some(0x1c8),
                ..shape(0x298, Some(0x190), Some(0x288))
            })
            .layout(),
            Ok(&super::native::OPTIONS_298)
        );
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "Maps EQUICORD_TEST_PE at its preferred base."]
    fn locators_resolve_on_the_installed_build() {
        let Some(path) = std::env::var_os("EQUICORD_TEST_PE") else {
            println!("EQUICORD_TEST_PE is not set, skipping");
            return;
        };
        let image = map(path.as_ref());
        let (_memory, loaded) = crate::utils::image::testing::load("EQUICORD_TEST_PE").unwrap();
        assert!(crate::patches::gateway::install(&image).starts_with("gateway: hooked"));
        assert!(super::native::install(&image).starts_with("rest: spawn hooked"));
        assert!(crate::patches::typing::install(&image).starts_with("typing: hooked at "));
        let rvas = |image: &Image| {
            let native = super::native::resolve(image).unwrap();
            [
                native.send_bytes,
                native.join_drop,
                native.box_drop,
                native.error_drop,
                native.body,
                native.static_bytes.address(),
            ]
            .map(|va| va - image.base)
        };
        assert_eq!(rvas(&image), rvas(&loaded));
        let applied = crate::bridge::patch_builtins(&image);
        let [line] = &applied[..] else {
            panic!("{applied:?}");
        };
        let site = line
            .strip_prefix("NoAccountGate: patch 0 at 0x")
            .and_then(|at| usize::from_str_radix(at, 16).ok())
            .unwrap_or_else(|| panic!("{line}"));
        let original = loaded.read(loaded.base + site - image.base, 2).unwrap();
        assert_eq!(image.read(site, 2), Some(&[0x90, 0x90][..]));
        crate::patches::declared::toggle("NoAccountGate", false);
        assert_eq!(image.read(site, 2), Some(original));
    }
}
