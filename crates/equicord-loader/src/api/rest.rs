// RestAPI through Phoenix's own HTTP client, so Phoenix adds the token, super
// properties and rate limits. Offsets are from docs/re/rest.md.

use std::collections::BTreeMap;

use serde_json::Value;

pub struct Response {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub text: String,
}

#[cfg_attr(not(windows), allow(dead_code))]
type Done = Box<dyn FnOnce(Result<Response, String>) + Send>;

#[cfg(windows)]
pub use native::install;

// request is {"method", "path", "body"?, "headers"?}.
pub fn send(request: &str, done: impl FnOnce(Result<Response, String>) + Send + 'static) {
    let request: Value = serde_json::from_str(request).unwrap_or_default();
    let path = request["path"].as_str().unwrap_or_default();
    if !path.starts_with('/') || path.starts_with("//") {
        return done(Err("url must be an API path like /users/@me".to_owned()));
    }
    #[cfg(windows)]
    native::send(&request, Box::new(done));
    #[cfg(not(windows))]
    done(Err("RestAPI is not available on this platform yet".to_owned()));
}

#[cfg(windows)]
mod native {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::OnceLock;

    use serde_json::Value;

    use super::{Done, Response};
    use crate::log;
    use crate::utils::hook::Hook;
    use crate::utils::image::Image;

    const SPAWN: &str = "55 41 57 41 56 56 57 53 48 81 EC 58 01 00 00 48 8D AC 24 80 00 00 00 48 C7 85 D0 00 00 00 \
        FE FF FF FF 4D 89 CE 4D 89 C7 4C 89 45 18";
    const SEND_BYTES: &str = "48 83 EC 78 4C 8B 94 24 A8 00 00 00 4C 8B 9C 24 A0 00 00 00 48 8D 44 24 20";
    const SEND_BYTES_POLL: &str = "55 41 57 41 56 41 55 41 54 56 57 53 48 81 EC 48 02 00 00 48 8D AC 24 80 00 00 00 \
        48 C7 85 C0 01 00 00 FE FF FF FF 4C 89 C7 49 89 D1";
    const SEND_POLL: &str = "55 41 57 41 56 41 55 41 54 56 57 53 48 81 EC 28 07 00 00 48 8D AC 24 80 00 00 00 \
        48 C7 85 A0 06 00 00 FE FF FF FF 4D 89 C6 49 89 D3";
    const JOIN_DROP: &str = "48 8B 09 BA 84 00 00 00 B8 CC 00 00 00 F0 48 0F B1 11";
    const BODY: &str = "55 41 57 41 56 41 54 56 57 53 48 81 EC 00 01 00 00 48 8D AC 24 80 00 00 00 0F 29 75 70 \
        48 C7 45 68 FE FF FF FF 48 89 CE 49 83 B8 50 01 00 00 FF";
    // Bytes::from_static's clone, which loads the static vtable.
    const STATIC_CLONE: &str = "48 89 C8 4C 89 41 08 4C 89 49 10 48 83 61 18 00 48 8D 0D ? ? ? ? 48 89 08 C3";
    // Box<dyn> drop: drop_in_place through the vtable, then free by its layout.
    const BOX_DROP: &str = "55 48 83 EC 30 48 8D 6C 24 30 48 C7 45 F8 FE FF FF FF 48 89 4D F0 48 8B 41 08 48 8B 00 \
        48 85 C0 74 0E 48 8B 4D F0 48 8B 09 FF 15 ? ? ? ? 90 48 8B 4D F0 48 83 C4 30 5D E9";
    // Result<_, Error> drop: both error arms jump to the Error drop.
    const RESULT_DROP: &str = "83 39 FF 74 05 E9 ? ? ? ? 48 83 C1 08 E9 ? ? ? ? 83 39 FF 0F 85 ? ? ? ? C3";

    // Offsets from the shared client state Arc.
    const CLIENT: usize = 0x690;
    const NO_TOKEN: usize = 0x100;

    const OPTIONS: usize = 0x218 / 8;
    const PENDING: u64 = -2i64 as u64;
    const OK: u64 = -1i64 as u64;

    pub(super) struct Native {
        pub(super) send_bytes: usize,
        pub(super) join_drop: usize,
        pub(super) box_drop: usize,
        pub(super) error_drop: usize,
        pub(super) body: usize,
        pub(super) static_bytes: usize,
    }

    static NATIVE: OnceLock<Result<Native, String>> = OnceLock::new();
    static IMAGE: OnceLock<(usize, usize)> = OnceLock::new();
    static SPAWN_TRAMP: AtomicUsize = AtomicUsize::new(0);
    // Pointer to the shared client state Arc, kept alive by one strong count.
    static CORE: AtomicUsize = AtomicUsize::new(0);

    #[repr(C)]
    struct Location {
        file: *const u8,
        len: usize,
        line: u32,
        col: u32,
    }

    // SAFETY: points at a static string.
    unsafe impl Sync for Location {}

    static LOCATION: Location = Location { file: "equicord".as_ptr(), len: 8, line: 1, col: 1 };

    // Box<dyn Future<Output = ()> + Send>. Size 0 so Phoenix never frees our memory.
    #[repr(C)]
    struct FutureVtable {
        drop: unsafe extern "C-unwind" fn(*mut Request),
        size: usize,
        align: usize,
        poll: unsafe extern "C-unwind" fn(*mut Request, *mut c_void) -> u8,
    }

    static FUTURE_VTABLE: FutureVtable = FutureVtable { drop: drop_request, size: 0, align: 8, poll: poll_request };

    extern "C" {
        fn eq_call_fat(a: usize, b: usize, c: usize, d: usize, e: usize, f: usize, target: usize, out: *mut [usize; 2]);
    }

    // Calls a six argument function that returns a fat pointer in rax:rdx.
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

    struct Request {
        method: [u64; 3],
        route: String,
        options: [u64; OPTIONS],
        _content_type: &'static str,
        _headers: Vec<[usize; 6]>,
        _header_text: Vec<String>,
        future: Option<[usize; 2]>,
        done: Option<Done>,
    }

    fn pattern(text: &str) -> (Vec<u8>, Vec<bool>) {
        text.split_whitespace().map(|byte| u8::from_str_radix(byte, 16).map_or((0, false), |byte| (byte, true))).unzip()
    }

    fn find(image: &Image, name: &str, text: &str) -> Result<usize, String> {
        let (bytes, mask) = pattern(text);
        match image.find_masked(&bytes, &mask).as_slice() {
            [found] => Ok(*found),
            found => Err(format!("{name} not unique ({} matches)", found.len())),
        }
    }

    fn calls(image: &Image, from: usize, len: usize) -> Vec<usize> {
        let code = image.read(from, len).unwrap_or_default();
        (0..code.len().saturating_sub(5))
            .filter(|&i| code[i] == 0xE8)
            .map(|i| (from + i + 5).wrapping_add(image.read_i32(from + i + 1) as usize))
            .collect()
    }

    pub(super) fn resolve() -> Result<Native, String> {
        let &(base, size) = IMAGE.get().ok_or("host image not found")?;
        let image = Image::loaded(base, size);
        let code = image.code().ok_or("executable code range missing")?;

        let clone = find(&code, "static Bytes clone", STATIC_CLONE)?;
        let static_bytes = (clone + 23).wrapping_add(image.read_i32(clone + 19) as usize);
        if image.read(static_bytes, 8).map(|bytes| usize::from_le_bytes(bytes.try_into().unwrap())) != Some(clone) {
            return Err("static Bytes vtable does not match its clone".to_owned());
        }

        let (box_bytes, box_mask) = pattern(BOX_DROP);
        let sb_poll = find(&code, "send_bytes poll", SEND_BYTES_POLL)?;
        let mut boxes: Vec<_> = calls(&image, sb_poll, 0x400)
            .into_iter()
            .filter(|&target| {
                image.read(target, box_bytes.len()).is_some_and(|code| {
                    code.iter().zip(&box_bytes).zip(&box_mask).all(|((a, b), &fixed)| !fixed || a == b)
                })
            })
            .collect();
        boxes.dedup();
        let [box_drop] = boxes.as_slice() else {
            return Err(format!("Box drop not unique ({} matches)", boxes.len()));
        };

        let (result_bytes, result_mask) = pattern(RESULT_DROP);
        let error_drops: Vec<_> = code
            .find_masked(&result_bytes, &result_mask)
            .into_iter()
            .filter_map(|stub| {
                let jmp = (stub + 19).wrapping_add(image.read_i32(stub + 15) as usize);
                let jne = (stub + 28).wrapping_add(image.read_i32(stub + 24) as usize);
                (jmp == jne).then_some(jmp)
            })
            .collect();
        let send_poll = find(&code, "send poll", SEND_POLL)?;
        let mut errors: Vec<_> =
            calls(&image, send_poll, 0x1800).into_iter().filter(|target| error_drops.contains(target)).collect();
        errors.sort_unstable();
        errors.dedup();
        let [error_drop] = errors.as_slice() else {
            return Err(format!("Error drop not unique ({} matches)", errors.len()));
        };

        Ok(Native {
            send_bytes: find(&code, "send_bytes", SEND_BYTES)?,
            join_drop: find(&code, "JoinHandle drop", JOIN_DROP)?,
            box_drop: *box_drop,
            error_drop: *error_drop,
            body: find(&code, "body builder", BODY)?,
            static_bytes,
        })
    }

    extern "C-unwind" fn spawn_detour(core: *const usize, flag: usize, data: usize, vtable: usize, at: usize) -> usize {
        // SAFETY: spawn reads the Arc pointer from its first argument too.
        let arc = unsafe { *core };
        if CORE.load(Ordering::Relaxed) != arc {
            // SAFETY: the strong count is the first word of the ArcInner.
            unsafe { (*(arc as *const AtomicUsize)).fetch_add(1, Ordering::Relaxed) };
            CORE.store(arc, Ordering::Release);
        }
        // SAFETY: the trampoline is set before the entry is patched.
        let original: extern "C-unwind" fn(*const usize, usize, usize, usize, usize) -> usize =
            unsafe { std::mem::transmute(SPAWN_TRAMP.load(Ordering::Acquire)) };
        original(core, flag, data, vtable, at)
    }

    // Only the spawn hook has to be in place before Phoenix starts. The rest is
    // resolved on the first request.
    pub fn install(image: &Image) -> String {
        let _ = IMAGE.set((image.base, image.size));
        let Some(code) = image.code() else { return "rest: executable code range missing".to_owned() };
        let spawn = match find(&code, "spawn", SPAWN) {
            Ok(spawn) => spawn,
            Err(err) => return format!("rest: {err}"),
        };
        // SAFETY: the signature starts at spawn's entry and the detour matches its ABI.
        match unsafe { Hook::install(spawn, spawn_detour as *const () as usize) } {
            Ok(hook) => {
                SPAWN_TRAMP.store(hook.trampoline(), Ordering::Release);
                format!("rest: spawn hooked at {spawn:#x}")
            }
            Err(err) => format!("rest: spawn hook failed: {err}"),
        }
    }

    fn defaults() -> [u64; OPTIONS] {
        let mut options = [0u64; OPTIONS];
        options[0x10 / 8] = 2;
        options[0xc8 / 8] = 8;
        for at in [0xd8, 0x120, 0x138, 0x150, 0x188, 0x1a0] {
            options[at / 8] = u64::MAX;
        }
        let words = options.as_mut_ptr().cast::<u32>();
        for at in [0x1c0, 0x1d0, 0x1e0] {
            // SAFETY: each offset is inside the buffer and u32 aligned.
            unsafe { *words.add(at / 4) = u32::MAX };
        }
        options
    }

    // Bytes is {vtable, ptr, len, data}; its vtable drop is at +0x20.
    unsafe fn take_bytes(bytes: *mut u64) -> String {
        let [vtable, ptr, len] = [*bytes, *bytes.add(1), *bytes.add(2)].map(|word| word as usize);
        let text = String::from_utf8_lossy(std::slice::from_raw_parts(ptr as *const u8, len)).into_owned();
        let drop: extern "C-unwind" fn(*mut u64, usize, usize) = std::mem::transmute(*((vtable + 0x20) as *const usize));
        drop(bytes.add(3), ptr, len);
        text
    }

    // send_bytes output: -1 Ok (Bytes +0x30, status +0x50), else an Error.
    unsafe fn finish(native: &Native, out: &mut [u64; 16]) -> Result<Response, String> {
        let words = out.as_mut_ptr();
        if out[0] == OK {
            let status = *words.cast::<u8>().add(0x50).cast::<u16>();
            let text = take_bytes(words.add(6));
            return Ok(Response { status, headers: Default::default(), text });
        }
        let tag = out[0];
        let status = match tag {
            0 | 1 => Some(*words.cast::<u8>().add(0x70).cast::<u16>()),
            4 | 5 => Some(400),
            6 | 8 => Some(401),
            7 => Some(429),
            _ => None,
        };
        let mut text = String::new();
        if tag <= 1 {
            let mut body = [0u64; 13];
            let options = defaults();
            let build: extern "C-unwind" fn(*mut u64, *const u64, *const u64) = std::mem::transmute(native.body);
            build(body.as_mut_ptr(), words.add(5), options.as_ptr());
            if body[0] == OK && body[1] == 1 {
                text = take_bytes(body.as_mut_ptr().add(2));
            }
        }
        let drop: extern "C-unwind" fn(*mut u64) = std::mem::transmute(native.error_drop);
        drop(words);
        match status {
            Some(status) => Ok(Response { status, headers: Default::default(), text }),
            None => Err(format!("request failed (error {tag})")),
        }
    }

    unsafe fn drop_future(request: &mut Request) {
        if let Some(future) = request.future.take() {
            let native = NATIVE.get().and_then(|native| native.as_ref().ok()).unwrap();
            let drop: extern "C-unwind" fn(*const [usize; 2]) = std::mem::transmute(native.box_drop);
            drop(&future);
        }
    }

    unsafe extern "C-unwind" fn poll_request(data: *mut Request, cx: *mut c_void) -> u8 {
        let request = &mut *data;
        let Some(Ok(native)) = NATIVE.get() else { return 0 };
        let future = match request.future {
            Some(future) => future,
            None => {
                let core = CORE.load(Ordering::Acquire);
                let client = core + CLIENT;
                if *((*(client as *const usize) + NO_TOKEN) as *const u8) == 0xff {
                    if let Some(done) = request.done.take() {
                        done(Err("not signed in".to_owned()));
                    }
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
        let poll: extern "C-unwind" fn(*mut u64, usize, *mut c_void) =
            std::mem::transmute(*((future[1] + 0x18) as *const usize));
        poll(out.as_mut_ptr(), future[0], cx);
        if out[0] == PENDING {
            return 1;
        }
        let result = finish(native, &mut out);
        drop_future(request);
        if let Some(done) = request.done.take() {
            done(result);
        }
        0
    }

    unsafe extern "C-unwind" fn drop_request(data: *mut Request) {
        let mut request = Box::from_raw(data);
        drop_future(&mut request);
        if let Some(done) = request.done.take() {
            done(Err("the request was cancelled".to_owned()));
        }
    }

    pub fn send(request: &Value, done: Done) {
        let native = match NATIVE.get_or_init(|| {
            let native = resolve();
            if let Err(err) = &native {
                log(&format!("rest: {err}"));
            }
            native
        }) {
            Ok(native) => native,
            Err(_) => return done(Err("RestAPI is not available on this Discord build".to_owned())),
        };
        let core = CORE.load(Ordering::Acquire);
        if core == 0 {
            return done(Err("Discord is not ready yet".to_owned()));
        }
        let method = match request["method"].as_str() {
            Some("GET") => 1,
            Some("POST") => 2,
            Some("PUT") => 3,
            Some("DELETE") => 4,
            Some("PATCH") => 8,
            _ => return done(Err("unsupported method".to_owned())),
        };

        let mut options = defaults();
        let mut content_type = "";
        if !request["body"].is_null() {
            content_type = "application/json";
            // Phoenix's static Bytes vtable needs data that lives forever.
            let body: &'static [u8] = Vec::leak(request["body"].to_string().into_bytes());
            options[0x150 / 8..0x168 / 8]
                .copy_from_slice(&[content_type.len() as u64, content_type.as_ptr() as u64, content_type.len() as u64]);
            options[0x168 / 8..0x188 / 8]
                .copy_from_slice(&[native.static_bytes as u64, body.as_ptr() as u64, body.len() as u64, 0]);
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
                [key.len(), key.as_ptr() as usize, key.len(), value.len(), value.as_ptr() as usize, value.len()]
            })
            .collect();
        if !headers.is_empty() {
            options[0x1a0 / 8..0x1b8 / 8]
                .copy_from_slice(&[headers.len() as u64, headers.as_ptr() as u64, headers.len() as u64]);
        }

        let request = Box::into_raw(Box::new(Request {
            method: [method, 0, 0],
            route: request["path"].as_str().unwrap_or_default().to_owned(),
            options,
            _content_type: content_type,
            _headers: headers,
            _header_text: header_text,
            future: None,
            done: Some(done),
        }));
        // SAFETY: spawn takes a Box<dyn Future> as data and vtable. CORE holds a strong count.
        unsafe {
            let spawn: extern "C-unwind" fn(*const AtomicUsize, usize, usize, usize, *const Location) -> usize =
                std::mem::transmute(SPAWN_TRAMP.load(Ordering::Acquire));
            let handle = spawn(&CORE, 0, request as usize, &FUTURE_VTABLE as *const FutureVtable as usize, &LOCATION);
            let join_drop: extern "C-unwind" fn(*const usize) = std::mem::transmute(native.join_drop);
            join_drop(&handle);
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::ffi::c_void;

    use crate::utils::image::Image;

    #[link(name = "kernel32")]
    extern "system" {
        fn VirtualAlloc(addr: *const c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
    }

    // Copies the sections to their RVAs at the preferred base, so absolute
    // pointers in the image are right without applying relocations.
    fn map(path: &std::path::Path) -> Image {
        let file = std::fs::read(path).unwrap();
        let read = |at: usize, len: usize| u64::from_le_bytes(file[at..at + 8].try_into().unwrap()) & (u64::MAX >> (64 - 8 * len));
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
    #[ignore = "Maps the local Phoenix Discord.exe."]
    fn locators_resolve_on_the_installed_build() {
        let path = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("DiscordPhoenix/app/Discord.exe");
        let image = map(&path);
        assert!(crate::patches::gateway::install(&image).starts_with("gateway: hooked"));
        assert!(super::native::install(&image).starts_with("rest: spawn hooked"));
        assert_eq!(crate::patches::typing::install(&image), format!("typing: hooked at {:#x}", image.base + 0x7061400));
        let native = super::native::resolve().unwrap();
        let found = [native.send_bytes, native.join_drop, native.box_drop, native.error_drop, native.body, native.static_bytes];
        assert_eq!(found.map(|va| va - image.base), [0x790be0f, 0x7a63ef0, 0x1010, 0xfe18010, 0x790b82a, 0x16cbd6d0]);
        let site = image.base + 0x58d4c56;
        assert_eq!(crate::bridge::patch_builtins(&image), [format!("NoAccountGate: patch 0 at {site:#x}")]);
        assert_eq!(image.read(site, 2), Some(&[0x90, 0x90][..]));
        crate::patches::declared::toggle("NoAccountGate", false);
        assert_eq!(image.read(site, 2), Some(&[0x74, 0x06][..]));
    }
}
