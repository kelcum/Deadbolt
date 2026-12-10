// RestAPI through Phoenix's own HTTP client, so Phoenix adds the token, super
// properties and rate limits. Offsets are from docs/re/rest.md.

use std::collections::BTreeMap;

use serde_json::Value;

const BODY_LIMIT: usize = 32 << 20;

pub struct Response {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub text: String,
    pub bytes: Vec<u8>,
}

impl Response {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.text).unwrap_or_default()
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub enum RestError {
    NotAnApiPath,
    NotHttps,
    #[cfg_attr(windows, allow(dead_code))]
    NoPlatform,
    NoBuild,
    NotReady,
    UnsupportedMethod,
    NotSignedIn,
    Cancelled,
    Failed(u64),
    TransportFailed,
    TooLarge,
}

impl std::fmt::Display for RestError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            RestError::NotAnApiPath => write!(f, "url must be an API path like /users/@me"),
            RestError::NotHttps => write!(f, "url must start with https://"),
            RestError::NoPlatform => write!(f, "RestAPI is not available on this platform yet"),
            RestError::NoBuild => write!(f, "RestAPI is not available on this Discord build"),
            RestError::NotReady => write!(f, "Discord is not ready yet"),
            RestError::UnsupportedMethod => write!(f, "unsupported method"),
            RestError::NotSignedIn => write!(f, "not signed in"),
            RestError::Cancelled => write!(f, "the request was cancelled"),
            RestError::Failed(tag) => write!(f, "request failed (error {tag})"),
            RestError::TransportFailed => write!(f, "the request failed"),
            RestError::TooLarge => write!(f, "the response is larger than {} MiB", BODY_LIMIT >> 20),
        }
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
type Done = Box<dyn FnOnce(Result<Response, RestError>) + Send>;

#[cfg(windows)]
pub use native::{core, defaults, install, put_body, resolved, take_bytes, Layout, StaticBytesVtable};

#[cfg(test)]
pub static SENT: std::sync::Mutex<Vec<Value>> = std::sync::Mutex::new(Vec::new());

// request is {"method", "path", "body"?, "headers"?}.
pub fn send(request: &str, done: impl FnOnce(Result<Response, RestError>) + Send + 'static) {
    let request: Value = serde_json::from_str(request).unwrap_or_default();
    #[cfg(test)]
    SENT.lock().unwrap().push(request.clone());
    let path = request["path"].as_str().unwrap_or_default();
    if !path.starts_with('/') || path.starts_with("//") {
        return done(Err(RestError::NotAnApiPath));
    }
    #[cfg(windows)]
    native::send(&request, Box::new(done));
    #[cfg(not(windows))]
    done(Err(RestError::NoPlatform));
}

// Our own calls to other hosts, straight to Phoenix's HTTP transport. Only our headers go out.
pub fn external(request: &Value, done: impl FnOnce(Result<Response, RestError>) + Send + 'static) {
    let body = (!request["body"].is_null()).then(|| (request["body"].to_string().into_bytes(), "application/json"));
    fetch(request, body, Box::new(done));
}

pub fn external_raw(request: &Value, body: Vec<u8>, done: impl FnOnce(Result<Response, RestError>) + Send + 'static) {
    fetch(request, Some((body, "application/octet-stream")), Box::new(done));
}

#[cfg_attr(not(windows), allow(unused_variables))]
fn fetch(request: &Value, body: Option<(Vec<u8>, &'static str)>, done: Done) {
    if !request["path"].as_str().unwrap_or_default().starts_with("https://") {
        return done(Err(RestError::NotHttps));
    }
    #[cfg(windows)]
    native::external(request, body, done);
    #[cfg(not(windows))]
    done(Err(RestError::NoPlatform));
}

#[cfg(windows)]
mod native {
    use std::collections::BTreeMap;
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::OnceLock;

    use iced_x86::{Code, FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess, OpKind, Register};
    use serde_json::Value;

    use super::{Done, Response, RestError, BODY_LIMIT};
    use crate::api::{Location, LOCATION};
    use crate::utils::arguments::{self, Abi, Holding};
    use crate::utils::hook::{Hook, Trampoline};
    use crate::utils::image::{unique, Image};
    use crate::{log, LogOnce};

    const SPAWN_ARGUMENTS: usize = 6;
    const BYTES_SIZE: usize = 0x20;
    const HEADER_SIZE: usize = std::mem::size_of::<[usize; 6]>();
    const OPTIONS_LIMIT: usize = 0x1000;
    const REPLY_SIZE: usize = 0x80;
    const STRING_SIZE: usize = 0x18;
    const VEC_SIZE: usize = 0x18;
    pub type Options = Vec<u64>;

    #[derive(Debug, PartialEq)]
    pub struct Layout {
        pub size: usize,
        defaults: Options,
        pub parts_content_type: Option<usize>,
        pub content_type: usize,
        pub(crate) body: usize,
        pub(crate) headers: usize,
        pub(crate) flags: usize,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(crate) struct Shape {
        pub(crate) size: usize,
        pub(crate) parts_content_type: Option<usize>,
        pub(crate) content_type: Option<usize>,
        pub(crate) flags: Option<usize>,
        pub(crate) headers: Option<usize>,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Field {
        ContentType,
        PartsContentType,
        Body,
        Headers,
        Flags,
    }

    impl Field {
        fn width(self) -> usize {
            match self {
                Field::ContentType | Field::PartsContentType => STRING_SIZE,
                Field::Body => BYTES_SIZE,
                Field::Headers => VEC_SIZE,
                Field::Flags => 1,
            }
        }

        fn alignment(self) -> usize {
            match self {
                Field::ContentType | Field::PartsContentType | Field::Body | Field::Headers => 8,
                Field::Flags => 1,
            }
        }

        fn empty_in(self, defaults: &Defaults, at: usize) -> bool {
            match self {
                Field::ContentType | Field::PartsContentType | Field::Headers => {
                    defaults.holds(at, &u64::MAX.to_le_bytes())
                }
                Field::Flags => defaults.holds(at, &[0]),
                Field::Body => defaults.zero(at, BYTES_SIZE),
            }
        }
    }

    impl std::fmt::Display for Field {
        fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str(match self {
                Field::ContentType => "content type",
                Field::PartsContentType => "body parts content type",
                Field::Body => "body",
                Field::Headers => "header list",
                Field::Flags => "request flags",
            })
        }
    }

    #[derive(Clone, Debug, PartialEq)]
    pub enum LayoutError {
        ContentTypeUnread,
        FlagsUnread,
        HeadersUnread,
        Defaults(DefaultsError),
        OutOfBounds { field: Field, offset: usize, size: usize },
        Overlap { first: Field, second: Field },
        NotEmpty { field: Field, offset: usize },
        BodyUnplaced { parts: Option<usize>, expected: usize },
        Misaligned { field: Field, offset: usize },
    }

    impl Layout {
        pub(crate) fn new(shape: Shape, defaults: Defaults) -> Result<Layout, LayoutError> {
            let content_type = shape.content_type.ok_or(LayoutError::ContentTypeUnread)?;
            let flags = shape.flags.ok_or(LayoutError::FlagsUnread)?;
            let headers = shape.headers.ok_or(LayoutError::HeadersUnread)?;
            let body = content_type.saturating_add(STRING_SIZE);
            let parts = body.saturating_add(BYTES_SIZE);
            if shape.parts_content_type != Some(parts) {
                return Err(LayoutError::BodyUnplaced {
                    parts: shape.parts_content_type,
                    expected: parts,
                });
            }
            let fields: Vec<(Field, usize)> = [
                (Field::ContentType, content_type),
                (Field::Body, body),
                (Field::Headers, headers),
                (Field::Flags, flags),
            ]
            .into_iter()
            .chain(shape.parts_content_type.map(|at| (Field::PartsContentType, at)))
            .collect();
            for &(field, offset) in &fields {
                if offset.checked_add(field.width()).is_none_or(|end| end > shape.size) {
                    return Err(LayoutError::OutOfBounds {
                        field,
                        offset,
                        size: shape.size,
                    });
                }
            }
            if let Some(&(field, offset)) = fields.iter().find(|&&(field, offset)| offset % field.alignment() != 0) {
                return Err(LayoutError::Misaligned { field, offset });
            }
            for (at, &(first, one)) in fields.iter().enumerate() {
                for &(second, other) in &fields[at + 1..] {
                    if one < other + second.width() && other < one + first.width() {
                        return Err(LayoutError::Overlap { first, second });
                    }
                }
            }
            if let Some(&(field, offset)) = fields
                .iter()
                .find(|&&(field, offset)| !field.empty_in(&defaults, offset))
            {
                return Err(LayoutError::NotEmpty { field, offset });
            }
            let mut words = vec![0u64; shape.size.div_ceil(8)];
            for (at, byte) in defaults.written() {
                if let Some(word) = words.get_mut(at / 8) {
                    *word |= u64::from(byte) << (at % 8 * 8);
                }
            }
            Ok(Layout {
                size: shape.size,
                defaults: words,
                parts_content_type: shape.parts_content_type,
                content_type,
                body,
                headers,
                flags,
            })
        }
    }

    impl std::fmt::Display for LayoutError {
        fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            match self {
                LayoutError::ContentTypeUnread => write!(f, "the body builder's content type check was not found"),
                LayoutError::FlagsUnread => write!(f, "the request builder's token flag check was not found"),
                LayoutError::HeadersUnread => write!(f, "the request builder's header list check was not found"),
                LayoutError::Defaults(err) => write!(f, "{err}"),
                LayoutError::OutOfBounds { field, offset, size } => {
                    write!(
                        f,
                        "the {field} at {offset:#x} runs past the {size:#x} byte request options"
                    )
                }
                LayoutError::Overlap { first, second } => {
                    write!(f, "the {first} and the {second} overlap in the request options")
                }
                LayoutError::Misaligned { field, offset } => {
                    write!(f, "the {field} at {offset:#x} is not on an 8 byte boundary")
                }
                LayoutError::BodyUnplaced { parts, expected } => {
                    let parts = parts.map_or_else(|| "none".to_owned(), |at| format!("{at:#x}"));
                    write!(
                        f,
                        "the body is placed between the two content types, but the body parts content type is at {parts}, not {expected:#x}"
                    )
                }
                LayoutError::NotEmpty { field, offset } => {
                    write!(
                        f,
                        "Phoenix's request defaults do not hold the {field} at {offset:#x} empty"
                    )
                }
            }
        }
    }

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
        pub(crate) layout: Result<Layout, LayoutError>,
        pub(crate) token: TokenField,
        pub(crate) spawn_args: SpawnArgs,
        pub(crate) reply: ReplyField,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(crate) struct ReplyField {
        pub(crate) bytes: usize,
        pub(crate) status: usize,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub(crate) enum SpawnArgs {
        LocationFifth,
        ZeroThenLocation,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
    pub(crate) struct TokenField {
        pub(crate) client: usize,
        pub(crate) no_token: usize,
    }

    impl Native {
        pub(crate) fn layout(&self) -> Result<&Layout, LayoutError> {
            self.layout.as_ref().map_err(Clone::clone)
        }
    }

    static NATIVE: OnceLock<Result<Native, String>> = OnceLock::new();
    static IMAGE: OnceLock<(usize, usize)> = OnceLock::new();
    static SPAWN_TRAMP: Trampoline<SpawnWidest> = Trampoline::new();
    // Pointer to the shared client state Arc, kept alive by one strong count.
    static CORE: AtomicUsize = AtomicUsize::new(0);
    static REFUSAL_LOGGED: LogOnce = LogOnce::new();
    static FIRST_ANSWER: LogOnce = LogOnce::new();

    pub fn core() -> usize {
        CORE.load(Ordering::Acquire)
    }

    pub fn resolved(image: &Image) -> Result<&'static Native, String> {
        NATIVE.get_or_init(|| resolve(image)).as_ref().map_err(Clone::clone)
    }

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

    static FETCH_VTABLE: FutureVtable<Fetch> = FutureVtable {
        drop: drop_fetch,
        size: 0,
        align: 8,
        poll: poll_fetch,
    };

    // HttpRequest, 0x140 bytes: HeaderMap +0, body kind +0x60 with Bytes +0x68, URL String +0x98, Method +0xd0.
    const HTTP_REQUEST: usize = 0x140 / 8;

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

    static EXTERNAL: OnceLock<Result<External, String>> = OnceLock::new();
    // Our clone and drop, with to_vec, to_mut and is_unique from Phoenix's static vtable, which ignore the data word.
    static BODY_VTABLE: OnceLock<[usize; 5]> = OnceLock::new();

    struct Body {
        refs: AtomicUsize,
        _bytes: Vec<u8>,
    }

    struct Fetch {
        client: usize,
        method: u64,
        url: String,
        headers: Vec<(String, String)>,
        body: Option<Vec<u8>>,
        future: Option<[usize; 2]>,
        done: Option<Done>,
    }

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
        options: Options,
        layout: &'static Layout,
        _content_type: &'static str,
        _headers: Vec<[usize; 6]>,
        _header_text: Vec<(String, String)>,
        future: Option<[usize; 2]>,
        done: Option<Done>,
    }

    fn function(image: &Image, name: &str, sites: Vec<usize>) -> Result<usize, String> {
        let found: Vec<_> = sites
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .collect();
        unique(found, name)
    }

    fn callees(image: &Image, function: usize) -> Vec<usize> {
        let Some((start, end)) = image.function_bounds(function) else {
            return Vec::new();
        };
        let calls = image.calls_in(start, end).into_iter().map(|(_, target)| target);
        calls.filter(|target| !(start..end).contains(target)).collect()
    }

    // The boxed future's poll writes Ok(Response) through the pointer it gets in rcx: the u16 status, right after the four word Bytes.
    pub(crate) fn reply_field(image: &Image, poll: usize) -> Result<ReplyField, String> {
        let (start, end) = image
            .function_at(poll)
            .ok_or_else(|| format!("reply poll {poll:#x} is not a function start"))?;
        let mut out = Holding::new(Register::RCX, Abi::Win64);
        let mut stores = Vec::new();
        let mut past_end = Vec::new();
        for ins in image.instructions(start, end - start).unwrap_or_default() {
            if ins.mnemonic() == Mnemonic::Mov
                && ins.op0_kind() == OpKind::Memory
                && ins.memory_index() == Register::None
                && out.holds(ins.memory_base())
            {
                let at = ins.memory_displacement64() as usize;
                if at.saturating_add(ins.memory_size().size()) > REPLY_SIZE {
                    past_end.push(ins.ip());
                }
                if ins.code() == Code::Mov_rm16_r16 {
                    stores.push(at);
                }
            }
            out.step(&ins);
        }
        if let Some(at) = past_end.first() {
            return Err(format!(
                "reply poll writes past the {REPLY_SIZE:#x} byte answer at {at:#x}"
            ));
        }
        let status = unique(stores, "reply status store")?;
        let bytes = status
            .checked_sub(BYTES_SIZE)
            .filter(|&bytes| bytes >= 8 && bytes % 8 == 0 && status + 2 <= REPLY_SIZE)
            .ok_or_else(|| format!("reply status at {status:#x} leaves no room for Bytes"))?;
        Ok(ReplyField { bytes, status })
    }

    // ASM: has_token opens with the lock, then `cmp byte ptr [inner+no_token], 0xff` and `setne`.
    fn no_token_check(image: &Image, target: usize) -> Option<usize> {
        let (start, end) = image.function_at(target)?;
        image
            .instructions(start, (end - start).min(0x80))
            .unwrap_or_default()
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
            let code = image.instructions(start, end - start).unwrap_or_default();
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
        unique(found, "client token field")
    }

    // ops/typing.rs column 14 passes its Location to spawn, then drops the JoinHandle.
    pub(super) fn spawn(image: &Image) -> Result<[usize; 2], String> {
        let sites = image.column_refs(b"ops/typing.rs", 14);
        let [site] = sites[..] else {
            return Err(format!("spawn caller not unique ({} matches)", sites.len()));
        };
        image.function_bounds(site).ok_or("spawn caller has no unwind info")?;
        match image.calls_after(site)[..] {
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
        let code = image.instructions(site, (end - site).min(0x40)).unwrap_or_default();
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
        let Some((start, end)) = image.function_at(body) else {
            return Vec::new();
        };
        let mut options = Holding::new(Register::R8, Abi::Win64);
        let mut found = Vec::new();
        for ins in image.instructions(start, (end - start).min(0x80)).unwrap_or_default() {
            if ins.code() == Code::Cmp_rm64_imm8
                && ins.immediate8to64() == -1
                && ins.memory_index() == Register::None
                && options.holds(ins.memory_base())
            {
                found.push(ins.memory_displacement64() as usize);
            }
            options.step(&ins);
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

    fn request_builder(image: &Image, body: usize) -> Option<usize> {
        let mfa: Vec<usize> = image
            .string_refs(b"x-discord-mfa-authorization")
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .collect();
        let mfa: std::collections::HashSet<usize> = mfa
            .iter()
            .copied()
            .chain(
                mfa.iter()
                    .flat_map(|&header| image.call_refs(header))
                    .filter_map(|site| image.function_start(site)),
            )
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
        Some(builder)
    }

    fn flags_offset(image: &Image, builder: usize) -> Option<usize> {
        let (start, end) = image.function_bounds(builder)?;
        let code = image.instructions(start, (end - start).min(0x80)).unwrap_or_default();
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

    // ASM: the request builder tests the header list with `cmp qword ptr [options+headers], -1`, then sizes
    // it with `imul r, [options+headers+0x10], 0x30`, the size of one header entry.
    pub(crate) fn header_list(code: &[Instruction]) -> Option<usize> {
        let mut found: Vec<usize> = code
            .iter()
            .enumerate()
            .filter(|(_, ins)| {
                ins.code() == Code::Cmp_rm64_imm8
                    && ins.immediate8to64() == -1
                    && ins.memory_index() == Register::None
                    && !ins.is_ip_rel_memory_operand()
            })
            .filter(|&(at, cmp)| {
                code[at + 1..].iter().take(4).any(|ins| {
                    ins.code() == Code::Imul_r64_rm64_imm8
                        && ins.immediate8to64() == HEADER_SIZE as i64
                        && ins.memory_base() == cmp.memory_base()
                        && ins.memory_index() == Register::None
                        && ins.memory_displacement64() == cmp.memory_displacement64().wrapping_add(0x10)
                })
            })
            .map(|(_, cmp)| cmp.memory_displacement64() as usize)
            .collect();
        found.sort_unstable();
        found.dedup();
        match found[..] {
            [headers] => Some(headers),
            _ => None,
        }
    }

    fn headers_offset(image: &Image, builder: usize) -> Option<usize> {
        let (start, end) = image.function_bounds(builder)?;
        header_list(&image.instructions(start, end - start)?)
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Slot {
        base: Register,
        offset: u64,
    }

    impl Slot {
        fn of(ins: &Instruction) -> Option<Slot> {
            let frame = ins.code() == Code::Lea_r64_m
                && !ins.is_ip_rel_memory_operand()
                && ins.memory_index() == Register::None;
            frame.then(|| Slot {
                base: ins.memory_base(),
                offset: ins.memory_displacement64(),
            })
        }
    }

    #[derive(Debug, PartialEq)]
    pub(crate) struct Defaults {
        pub(crate) stores: std::ops::Range<usize>,
        bytes: Vec<u8>,
        written: Vec<bool>,
    }

    impl Defaults {
        pub(crate) fn written(&self) -> impl Iterator<Item = (usize, u8)> + '_ {
            self.bytes
                .iter()
                .zip(&self.written)
                .enumerate()
                .filter(|(_, (_, &written))| written)
                .map(|(at, (&byte, _))| (at, byte))
        }

        fn holds(&self, at: usize, expected: &[u8]) -> bool {
            let range = at..at.saturating_add(expected.len());
            self.written
                .get(range.clone())
                .is_some_and(|written| written.iter().all(|&written| written))
                && self.bytes.get(range) == Some(expected)
        }

        fn zero(&self, at: usize, len: usize) -> bool {
            self.bytes
                .get(at..at.saturating_add(len))
                .is_some_and(|bytes| bytes.iter().all(|&byte| byte == 0))
        }
    }

    #[derive(Clone, Debug, PartialEq)]
    pub enum DefaultsError {
        TooLarge(usize),
        NotFound,
        NotUnique(usize),
        UnknownStore { at: usize },
        UnknownValue { at: usize },
        PastEnd { at: usize, offset: usize, size: usize },
        TwoBases { at: usize },
        Derived { at: usize },
        NotHandedOn { at: usize },
    }

    impl std::fmt::Display for DefaultsError {
        fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            match self {
                DefaultsError::TooLarge(size) => write!(
                    f,
                    "request defaults: the options are {size:#x} bytes, more than the {OPTIONS_LIMIT:#x} they are read for"
                ),
                DefaultsError::NotFound => write!(
                    f,
                    "request defaults: no run of stores into the options copy was found in the saved messages send"
                ),
                DefaultsError::NotUnique(count) => {
                    write!(f, "request defaults: the run of stores is not unique ({count} matches)")
                }
                DefaultsError::UnknownStore { at } => write!(f, "request defaults: unknown store at {at:#x}"),
                DefaultsError::UnknownValue { at } => {
                    write!(f, "request defaults: the value stored at {at:#x} is not known")
                }
                DefaultsError::PastEnd { at, offset, size } => write!(
                    f,
                    "request defaults: the store at {at:#x} writes at {offset:#x}, past the {size:#x} byte options"
                ),
                DefaultsError::Derived { at } => write!(
                    f,
                    "request defaults: the instruction at {at:#x} makes a pointer from the options that is not followed"
                ),
                DefaultsError::NotHandedOn { at } => write!(
                    f,
                    "request defaults: the run of stores ends at {at:#x} without a call that takes the options"
                ),
                DefaultsError::TwoBases { at } => write!(
                    f,
                    "request defaults: the store at {at:#x} reaches the options through a second register"
                ),
            }
        }
    }

    fn writes(access: OpAccess) -> bool {
        matches!(
            access,
            OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite
        )
    }

    fn reads(access: OpAccess) -> bool {
        matches!(
            access,
            OpAccess::Read | OpAccess::CondRead | OpAccess::ReadWrite | OpAccess::ReadCondWrite
        )
    }

    fn ends_block(ins: &Instruction) -> bool {
        ins.flow_control() != FlowControl::Next
    }

    fn slot_in(window: &[Instruction], register: Register) -> Option<Slot> {
        let mut wanted = register;
        for ins in window.iter().rev() {
            if ins.op0_kind() != OpKind::Register || ins.op0_register() != wanted {
                continue;
            }
            match ins.code() {
                Code::Mov_r64_rm64 | Code::Mov_rm64_r64 if ins.op1_kind() == OpKind::Register => {
                    wanted = ins.op1_register();
                }
                _ => return Slot::of(ins),
            }
        }
        None
    }

    // ASM: a copy of the options is `mov ecx, size` and `rep movsb`, with rdi or rsi set from `lea reg, [frame+slot]`.
    fn copied_slots(code: &[Instruction], size: usize) -> Vec<Slot> {
        let mut slots = Vec::new();
        for (at, ins) in code.iter().enumerate() {
            if !(ins.has_rep_prefix() && ins.mnemonic() == Mnemonic::Movsb) {
                continue;
            }
            let window = &code[at.saturating_sub(6)..at];
            let sized = window.iter().any(|ins| {
                ins.code() == Code::Mov_r32_imm32
                    && ins.op0_register() == Register::ECX
                    && ins.immediate32() as usize == size
            });
            if sized {
                slots.extend(
                    [Register::RDI, Register::RSI]
                        .into_iter()
                        .filter_map(|end| slot_in(window, end)),
                );
            }
        }
        slots
    }

    fn stored(ins: &Instruction, values: &BTreeMap<Register, u128>) -> Result<u128, DefaultsError> {
        let at = ins.ip() as usize;
        let width = ins.memory_size().size();
        let all = 1u128.checked_shl(8 * width as u32).map_or(u128::MAX, |bit| bit - 1);
        match (ins.mnemonic(), ins.try_immediate(1).ok().map(u128::from)) {
            (Mnemonic::Mov, Some(value)) => Ok(value),
            (Mnemonic::And, Some(0)) => Ok(0),
            (Mnemonic::Or, Some(value)) if value & all == all => Ok(all),
            (Mnemonic::Mov | Mnemonic::Movups | Mnemonic::Movaps | Mnemonic::Movdqu | Mnemonic::Movdqa, None)
                if ins.op1_kind() == OpKind::Register =>
            {
                let source = ins.op1_register();
                let high = matches!(source, Register::AH | Register::BH | Register::CH | Register::DH);
                let value = values.get(&source.full_register()).filter(|_| !high);
                value.copied().ok_or(DefaultsError::UnknownValue { at })
            }
            _ => Err(DefaultsError::UnknownStore { at }),
        }
    }

    pub(crate) fn emulate(block: &[Instruction], lea: usize, size: usize) -> Result<Option<Defaults>, DefaultsError> {
        let (Some(first), Some(slot)) = (block.first(), block.get(lea).and_then(Slot::of)) else {
            return Ok(None);
        };
        let primary = block[lea].op0_register();
        let mut values: BTreeMap<Register, u128> = BTreeMap::new();
        let mut pushed: Vec<Option<u128>> = Vec::new();
        let mut holders: Vec<Register> = Vec::new();
        let mut bytes = vec![0u8; size];
        let mut written = vec![false; size];
        let mut end = None;
        let mut factory = InstructionInfoFactory::new();
        let mut handed_on = false;
        for ins in block {
            let at = ins.ip() as usize;
            if ends_block(ins) {
                handed_on = ins.flow_control() == FlowControl::Call
                    && holders.contains(&primary)
                    && matches!(primary, Register::RCX | Register::RDX | Register::R8 | Register::R9);
                break;
            }
            let info = factory.info(ins);
            for memory in info.used_memory().iter().filter(|memory| writes(memory.access())) {
                let held = holders.contains(&memory.base());
                let framed =
                    memory.base() == slot.base && memory.displacement().wrapping_sub(slot.offset) < size as u64;
                if !held && !framed {
                    continue;
                }
                if !held || memory.base() != primary {
                    return Err(DefaultsError::TwoBases { at });
                }
                if memory.index() != Register::None || ins.op0_kind() != OpKind::Memory {
                    return Err(DefaultsError::UnknownStore { at });
                }
                let value = stored(ins, &values)?;
                let width = ins.memory_size().size();
                let offset = ins.memory_displacement64() as usize;
                if offset.checked_add(width).is_none_or(|end| end > size) {
                    return Err(DefaultsError::PastEnd { at, offset, size });
                }
                for byte in 0..width {
                    bytes[offset + byte] = (value >> (8 * byte)) as u8;
                    written[offset + byte] = true;
                }
                end = Some(ins.next_ip() as usize);
            }
            let target = ins.op0_register().full_register();
            let register_to_register = ins.op0_kind() == OpKind::Register && ins.op1_kind() == OpKind::Register;
            let copy = ins.mnemonic() == Mnemonic::Mov
                && register_to_register
                && ins.op0_register().size() == 8
                && ins.op1_register().size() == 8;
            let registers = info.used_registers();
            let from_holder = registers
                .iter()
                .any(|used| reads(used.access()) && holders.contains(&used.register().full_register()));
            let into_register = registers.iter().any(|used| writes(used.access()));
            let interior = ins.mnemonic() == Mnemonic::Lea
                && ins.memory_base() == slot.base
                && Slot::of(ins) != Some(slot)
                && (ins.memory_index() != Register::None
                    || ins.memory_displacement64().wrapping_sub(slot.offset) < size as u64);
            if from_holder && into_register && !copy || interior {
                return Err(DefaultsError::Derived { at });
            }
            for used in registers.iter().filter(|used| writes(used.access())) {
                let register = used.register().full_register();
                values.remove(&register);
                holders.retain(|&holder| holder != register);
            }
            match ins.mnemonic() {
                Mnemonic::Xor | Mnemonic::Xorps | Mnemonic::Pxor
                    if register_to_register
                        && ins.op0_register() == ins.op1_register()
                        && ins.op0_register().size() >= 4 =>
                {
                    values.insert(target, 0);
                }
                Mnemonic::Push => pushed.push(match ins.op0_kind() {
                    OpKind::Register => values.get(&target).copied(),
                    _ => ins.try_immediate(0).ok().map(u128::from),
                }),
                Mnemonic::Pop if ins.op0_kind() == OpKind::Register => {
                    if let Some(value) = pushed.pop().flatten() {
                        values.insert(target, value);
                    }
                }
                Mnemonic::Mov if copy => {
                    let source = ins.op1_register();
                    if let Some(&value) = values.get(&source) {
                        values.insert(target, value);
                    }
                    if holders.contains(&source) {
                        holders.push(target);
                    }
                }
                Mnemonic::Mov if ins.op0_kind() == OpKind::Register => {
                    let value = ins.try_immediate(1).ok().map(u128::from);
                    match (ins.op0_register().size(), value) {
                        (8, Some(value)) => {
                            values.insert(target, value);
                        }
                        (4, Some(value)) => {
                            values.insert(target, value & 0xffff_ffff);
                        }
                        _ => {}
                    }
                }
                Mnemonic::Lea if Slot::of(ins) == Some(slot) => holders.push(target),
                _ => {}
            }
        }
        let Some(end) = end else {
            return Ok(None);
        };
        if !handed_on {
            let at = block
                .iter()
                .find(|ins| ends_block(ins))
                .or(block.last())
                .map_or(end, |ins| ins.ip() as usize);
            return Err(DefaultsError::NotHandedOn { at });
        }
        Ok(Some(Defaults {
            stores: first.ip() as usize..end,
            bytes,
            written,
        }))
    }

    pub(crate) fn default_fill(functions: &[Vec<Instruction>], size: usize) -> Result<Defaults, DefaultsError> {
        if size > OPTIONS_LIMIT {
            return Err(DefaultsError::TooLarge(size));
        }
        let mut found = Vec::new();
        for code in functions {
            let copied = copied_slots(code, size);
            let mut emulated = None;
            for (lea, ins) in code.iter().enumerate() {
                if !Slot::of(ins).is_some_and(|slot| copied.contains(&slot)) {
                    continue;
                }
                let start = code[..lea].iter().rposition(ends_block).map_or(0, |at| at + 1);
                let end = code[lea..]
                    .iter()
                    .position(ends_block)
                    .map_or(code.len(), |at| lea + at + 1);
                let block = &code[start..end];
                if emulated == Some(start) || block.iter().any(Instruction::is_string_instruction) {
                    continue;
                }
                emulated = Some(start);
                found.extend(emulate(block, lea - start, size)?);
            }
        }
        match found.len() {
            0 => Err(DefaultsError::NotFound),
            1 => Ok(found.remove(0)),
            count => Err(DefaultsError::NotUnique(count)),
        }
    }

    pub(super) fn route_functions(image: &Image, routes: &[usize]) -> Vec<Vec<Instruction>> {
        let mut functions: Vec<(usize, usize)> = routes
            .iter()
            .filter_map(|&route| image.function_bounds(route))
            .collect();
        functions.sort_unstable();
        functions.dedup();
        functions
            .into_iter()
            .map(|(start, end)| image.instructions(start, end - start).unwrap_or_default())
            .collect()
    }

    pub(super) fn resolve(image: &Image) -> Result<Native, String> {
        let code = image.code().ok_or("executable code range missing")?;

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
                let vtables = image
                    .decoder(start, end - start)
                    .into_iter()
                    .flatten()
                    .filter(|ins| ins.code() == Code::Lea_r64_m && ins.is_ip_rel_memory_operand())
                    .map(|ins| ins.ip_rel_memory_address() as usize)
                    .filter(|&at| {
                        image
                            .read_usize(at)
                            .is_some_and(|slot| (code.base..code.base + code.size).contains(&slot))
                    });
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
        let static_bytes = unique(shared, "static Bytes vtable")?;

        let poll_sites = image.locations_at_column(b"http/src/client.rs", 22);
        let poll_sites: Vec<usize> = poll_sites.into_iter().flat_map(|at| image.lea_refs(at)).collect();
        let mut boxed = Vec::new();
        let routes: Vec<usize> = image.string_refs(b"/users/@me/saved-messages");
        for &route in &routes {
            for send_bytes in callees(image, route) {
                for boxer in callees(image, send_bytes) {
                    let Some((start, end)) = image.function_at(boxer) else {
                        continue;
                    };
                    for ins in image.decoder(start, end - start).into_iter().flatten() {
                        if ins.code() != Code::Lea_r64_m
                            || ins.op0_register() != Register::RDX
                            || !ins.is_ip_rel_memory_operand()
                        {
                            continue;
                        }
                        let vtable = ins.ip_rel_memory_address() as usize;
                        let polls_column = image
                            .read_usize(vtable + 0x18)
                            .and_then(|poll| image.function_at(poll))
                            .is_some_and(|(from, to)| poll_sites.iter().any(|site| (from..to).contains(site)));
                        if polls_column {
                            boxed.push((send_bytes, vtable));
                        }
                    }
                }
            }
        }
        let (send_bytes, vtable) = unique(boxed, "send_bytes")?;
        let poll = image
            .read_usize(vtable + 0x18)
            .ok_or_else(|| format!("reply poll unreadable in vtable {vtable:#x}"))?;
        let reply = reply_field(image, poll)?;
        let functions = route_functions(image, &routes);
        let mut sizes: Vec<usize> = functions
            .iter()
            .flat_map(|code| {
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
        let defaults = default_fill(&functions, options);

        // The future's drop frees the boxed send future, then the arguments.
        let box_drop = match callees(image, image.read_usize(vtable).unwrap_or_default())[..] {
            [box_drop, _] => box_drop,
            ref found => return Err(format!("Box drop not found ({} calls)", found.len())),
        };

        // ASM: only the Error drop opens with `sub rcx, 2` and then `cmp rax, 7`, two registers.
        let send_poll = image.string_refs(b"captcha: retry answered");
        let send_poll = function(image, "send poll", send_poll)?;
        let errors: Vec<usize> = callees(image, send_poll)
            .into_iter()
            .filter(|&target| {
                let Some((start, end)) = image.function_at(target) else {
                    return false;
                };
                let mut code = image.decoder(start, (end - start).min(0x40)).into_iter().flatten();
                code.any(|ins| ins.mnemonic() == Mnemonic::Sub && ins.try_immediate(1).ok() == Some(2))
                    && code.any(|ins| ins.mnemonic() == Mnemonic::Cmp && ins.try_immediate(1).ok() == Some(7))
            })
            .collect();
        let error_drop = unique(errors, "Error drop")?;

        let body = image.string_refs(b"invalid Content-Type");
        let body = function(image, "body builder", body)?;
        let (parts_content_type, content_type) = content_types(image, body);
        let builder = request_builder(image, body);
        let shape = Shape {
            size: options,
            parts_content_type,
            content_type,
            flags: builder.and_then(|builder| flags_offset(image, builder)),
            headers: builder.and_then(|builder| headers_offset(image, builder)),
        };
        let layout = defaults
            .map_err(LayoutError::Defaults)
            .and_then(|defaults| Layout::new(shape, defaults));
        Ok(Native {
            send_bytes,
            join_drop: spawn(image)?[1],
            box_drop,
            error_drop,
            body,
            static_bytes: StaticBytesVtable(static_bytes),
            layout,
            token: token_field(image)?,
            spawn_args: spawn_args(image)?,
            reply,
        })
    }

    // external_streaming.rs calls a foreign host the way external does: a default HttpRequest, then
    // Client::execute right before box_drop frees its future, then the response drop.
    pub(super) fn resolve_external(image: &Image, box_drop: usize) -> Result<External, String> {
        let first_call = |site: usize| image.calls_after(site).first().copied();

        let builder = image.string_refs(b"X-Installation-ID");
        let builder = function(image, "header builder", builder)?;
        let header_map = *callees(image, builder).first().ok_or("HeaderMap::new not found")?;
        let inserts: Vec<usize> = [&b"X-Installation-ID"[..], b"X-Fingerprint"]
            .into_iter()
            .flat_map(|name| image.string_refs(name))
            .filter_map(first_call)
            .collect();
        let insert = unique(inserts, "header insert")?;

        // The transport turns this message into its error with a helper that only calls str::to_owned.
        let mut messages: Vec<usize> = image
            .string_refs(b"a host file body needs the host's transport")
            .into_iter()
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
        let code = image.instructions(start, end - start).unwrap_or_default();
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
        let requests: Vec<usize> = calls
            .iter()
            .copied()
            .filter(|&target| callees(image, target).contains(&header_map))
            .collect();
        let request = unique(requests, "default HttpRequest")?;
        // The response drop frees the HeaderMap and the body Vec, both also dropped directly there.
        let drops: Vec<usize> = calls
            .iter()
            .copied()
            .filter(|&target| match callees(image, target)[..] {
                [map, vec] => calls.contains(&map) && calls.contains(&vec),
                _ => false,
            })
            .collect();
        let response_drop = unique(drops, "response drop")?;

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
        let writers: Vec<&Vec<usize>> = lists
            .iter()
            .filter(|calls| {
                calls.len() == 4
                    && encode_calls.contains(&calls[2])
                    && lists.iter().any(|twin| twin.len() > 4 && twin[..3] == calls[..3])
            })
            .collect();
        let writer = unique(writers, "write_headers")?;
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

    type SpawnWidest = extern "C-unwind" fn(*const usize, usize, usize, usize, usize, usize) -> usize;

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
        let original = unsafe { SPAWN_TRAMP.original() };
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
        match unsafe { Hook::install(spawn, &SPAWN_TRAMP, spawn_detour) } {
            Ok(_) => format!("rest: spawn hooked at {spawn:#x}"),
            Err(err) => format!("rest: spawn hook failed: {err}"),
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
        layout.defaults.clone()
    }

    pub(crate) fn fill(
        layout: &Layout,
        content_type: &'static str,
        body: Option<(&'static [u8], StaticBytesVtable)>,
        headers: &[[usize; 6]],
    ) -> Options {
        let mut options = defaults(layout);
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

    // send_bytes output: -1 Ok (Bytes and status where reply_field found them), else an Error.
    unsafe fn finish(native: &Native, layout: &Layout, out: &mut [u64; 16]) -> Result<Response, RestError> {
        let words = out.as_mut_ptr();
        if out[0] == OK {
            let status = *words.cast::<u8>().add(native.reply.status).cast::<u16>();
            let text = take_bytes(words.add(native.reply.bytes / 8));
            return Ok(Response {
                status,
                headers: Default::default(),
                text,
                bytes: Vec::new(),
            });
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
            let options = defaults(layout);
            let build: extern "C-unwind" fn(*mut u64, *const u64, *const u64) = std::mem::transmute(native.body);
            build(body.as_mut_ptr(), words.add(5), options.as_ptr());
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
            None => Err(RestError::Failed(tag)),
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
    pub(super) fn settle(done: Option<Done>, result: Result<Response, RestError>) {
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
                    settle(request.done.take(), Err(RestError::NotSignedIn));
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
        let result = finish(native, request.layout, &mut out);
        FIRST_ANSWER.log(|| match &result {
            Ok(response) => format!(
                "rest: first answer {} with {} bytes",
                response.status,
                response.text.len()
            ),
            Err(err) => format!("rest: first answer failed: {err}"),
        });
        drop_future(&mut request.future);
        settle(request.done.take(), result);
        0
    }

    unsafe extern "C-unwind" fn drop_request(data: *mut Request) {
        let mut request = Box::from_raw(data);
        drop_future(&mut request.future);
        settle(request.done.take(), Err(RestError::Cancelled));
    }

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

    unsafe extern "C" fn drop_body(data: *mut *mut Body, _: usize, _: usize) {
        if (**data).refs.fetch_sub(1, Ordering::Release) == 1 {
            std::sync::atomic::fence(Ordering::Acquire);
            drop(Box::from_raw(*data));
        }
    }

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
        let poll: extern "C-unwind" fn(*mut u64, usize, *mut c_void) =
            std::mem::transmute(*((future[1] + 0x18) as *const usize));
        poll(out.as_mut_ptr(), future[0], cx);
        if out[0] == PENDING {
            return 1;
        }
        drop_future(&mut fetch.future);
        // Transport output: -1 an error at +8, leaked since its drop is not located. Else
        // HeaderMap +0, body Vec cap +0x60, ptr +0x68, len +0x70, status +0x78.
        let result = if out[0] == u64::MAX {
            Err(RestError::TransportFailed)
        } else {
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
                None => Err(RestError::TooLarge),
            }
        };
        settle(fetch.done.take(), result);
        0
    }

    unsafe extern "C-unwind" fn drop_fetch(data: *mut Fetch) {
        let mut fetch = Box::from_raw(data);
        drop_future(&mut fetch.future);
        settle(fetch.done.take(), Err(RestError::Cancelled));
    }

    fn loaded() -> Option<&'static Native> {
        NATIVE
            .get_or_init(|| {
                let native = IMAGE
                    .get()
                    .ok_or_else(|| "host image not found".to_owned())
                    .and_then(|&(base, size)| resolve(&Image::loaded(base, size)));
                if let Err(err) = &native {
                    log(&format!("rest: {err}"));
                }
                native
            })
            .as_ref()
            .ok()
    }

    fn method(request: &Value) -> Option<u64> {
        match request["method"].as_str()? {
            "GET" => Some(1),
            "POST" => Some(2),
            "PUT" => Some(3),
            "DELETE" => Some(4),
            "PATCH" => Some(8),
            _ => None,
        }
    }

    // SAFETY: spawn takes a Box<dyn Future> as data and vtable, and its stack arguments are the
    // ones Phoenix's typing.rs caller passes. CORE holds a strong count.
    unsafe fn spawn_future(native: &Native, data: usize, vtable: usize) {
        let core = &CORE;
        // SAFETY: CORE is only set by the spawn detour, which runs through the trampoline.
        let tramp = SPAWN_TRAMP.original();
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

    struct Ready<T> {
        native: &'static Native,
        built: T,
        core: usize,
        method: u64,
    }

    fn ready<T>(request: &Value, build: impl FnOnce(&'static Native) -> Option<T>) -> Result<Ready<T>, RestError> {
        let native = loaded().ok_or(RestError::NoBuild)?;
        let built = build(native).ok_or(RestError::NoBuild)?;
        let core = CORE.load(Ordering::Acquire);
        if core == 0 {
            return Err(RestError::NotReady);
        }
        let method = method(request).ok_or(RestError::UnsupportedMethod)?;
        Ok(Ready {
            native,
            built,
            core,
            method,
        })
    }

    fn headers(request: &Value) -> Vec<(String, String)> {
        request["headers"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
            .collect()
    }

    pub fn send(request: &Value, done: Done) {
        let layout = |native: &'static Native| {
            native
                .layout()
                .inspect_err(|err| REFUSAL_LOGGED.log(|| format!("rest: {err}")))
                .ok()
        };
        let Ready {
            native,
            built: layout,
            method,
            ..
        } = match ready(request, layout) {
            Ok(ready) => ready,
            Err(err) => return done(Err(err)),
        };

        let mut content_type = "";
        let mut body = None;
        if !request["body"].is_null() {
            content_type = "application/json";
            // Phoenix's static Bytes vtable needs data that lives forever.
            let bytes: &'static [u8] = Vec::leak(request["body"].to_string().into_bytes());
            body = Some((bytes, native.static_bytes));
        }
        let header_text = headers(request);
        let headers: Vec<[usize; 6]> = header_text
            .iter()
            .map(|(key, value)| {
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
        let options = fill(layout, content_type, body, &headers);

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

    pub fn external(request: &Value, body: Option<(Vec<u8>, &'static str)>, done: Done) {
        let external = |native: &'static Native| {
            EXTERNAL
                .get_or_init(|| {
                    let external = IMAGE
                        .get()
                        .ok_or_else(|| "host image not found".to_owned())
                        .and_then(|&(base, size)| resolve_external(&Image::loaded(base, size), native.box_drop));
                    if let Err(err) = &external {
                        log(&format!("rest: {err}"));
                    }
                    external
                })
                .as_ref()
                .ok()
        };
        let Ready {
            native, core, method, ..
        } = match ready(request, external) {
            Ok(ready) => ready,
            Err(err) => return done(Err(err)),
        };
        let mut headers = headers(request);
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

#[cfg(all(test, windows))]
mod tests {
    use std::ffi::c_void;

    use super::native::{Defaults, DefaultsError, Field, Layout, LayoutError, Shape};
    use crate::utils::image::Image;
    use crate::utils::pins::{Count, Offset, Pins, Size};

    #[link(name = "kernel32")]
    extern "system" {
        fn VirtualAlloc(addr: *const c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
    }

    // Copies the sections to their RVAs at the preferred base, so absolute
    // pointers in the image are right without applying relocations.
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
    fn a_reply_handler_that_panics_does_not_unwind_into_its_caller() {
        let ran = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = ran.clone();
        super::native::settle(
            Some(Box::new(move |_| {
                seen.store(true, std::sync::atomic::Ordering::Release);
                panic!("made-up handler failure");
            })),
            Err(super::RestError::TransportFailed),
        );
        assert!(ran.load(std::sync::atomic::Ordering::Acquire));
        super::native::settle(None, Err(super::RestError::TransportFailed));
    }

    #[test]
    fn spawn_reads_no_argument_past_the_six_its_detour_forwards() {
        use crate::utils::arguments::{forwards, Refusal};
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let [spawn, _] = super::native::spawn(&image).unwrap();
        let checked = forwards(&image, spawn, 6);
        assert!(matches!(checked, Ok(()) | Err(Refusal::Fewer { .. })), "{checked:?}");
    }

    #[test]
    fn locates_rest_functions() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let [spawn, join_drop] = super::native::spawn(&image).unwrap();
        let native = super::native::resolve(&image).unwrap();
        assert_eq!(native.join_drop, join_drop);
        let layout = native.layout().unwrap_or_else(|err| panic!("{err}"));
        let mut pins = Pins::open(&image, "rest.native");
        pins.address("spawn", spawn);
        pins.address("join_drop", join_drop);
        pins.address("send_bytes", native.send_bytes);
        pins.address("box_drop", native.box_drop);
        pins.address("error_drop", native.error_drop);
        pins.address("body", native.body);
        pins.address("static_bytes", native.static_bytes.address());
        pins.pin("options.size", Size(layout.size));
        pins.pin(
            "options.parts_content_type_offset",
            layout.parts_content_type.map(Offset),
        );
        pins.pin("options.content_type_offset", Some(Offset(layout.content_type)));
        pins.pin("options.flags_offset", Some(Offset(layout.flags)));
        pins.pin("options.headers_offset", Some(Offset(layout.headers)));
        pins.pin("options.body_offset", Offset(layout.body));
        let token = super::native::token_field(&image).unwrap();
        pins.pin("token.client_offset", Offset(token.client));
        pins.pin("token.no_token_offset", Offset(token.no_token));
        pins.pin("reply.bytes_offset", Offset(native.reply.bytes));
        pins.pin("reply.status_offset", Offset(native.reply.status));
        assert_eq!(native.spawn_args, super::native::SpawnArgs::ZeroThenLocation);
    }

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

    #[test]
    fn locates_the_saved_messages_defaults() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let native = super::native::resolve(&image).unwrap();
        let layout = native.layout().unwrap_or_else(|err| panic!("{err}"));
        let routes = image.string_refs(b"/users/@me/saved-messages");
        let functions = super::native::route_functions(&image, &routes);
        let defaults = super::native::default_fill(&functions, layout.size).unwrap_or_else(|err| panic!("{err}"));
        let mut pins = Pins::open(&image, "rest.defaults");
        pins.address("store.start", defaults.stores.start);
        pins.address("store.end", defaults.stores.end);
        let written: Vec<(usize, u8)> = defaults.written().collect();
        pins.pin("store.written_bytes", Count(written.len()));
        let twos: Vec<usize> = written
            .iter()
            .filter(|&&(at, byte)| at > layout.flags && byte == 2)
            .map(|&(at, _)| at)
            .collect();
        let [idempotent_retries] = twos[..] else {
            panic!("the idempotent retry limit is not the one 2 past the flags: {twos:x?}");
        };
        pins.pin("store.idempotent_retries_offset", Offset(idempotent_retries));
        let filled: Vec<u8> = super::native::defaults(layout)
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        assert_eq!(filled[idempotent_retries], 2, "Phoenix's own retry limit is kept");
        let bytes: std::collections::BTreeMap<usize, u8> = written.iter().copied().collect();
        let value = |at: usize, len: usize| -> Option<u64> {
            (at..at + len)
                .rev()
                .try_fold(0u64, |value, at| Some(value << 8 | u64::from(*bytes.get(&at)?)))
        };
        let (mut unset_qwords, mut unset_dwords, mut eights, mut tags, mut others) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for qword in (0..layout.size).step_by(8) {
            match value(qword, 8) {
                Some(u64::MAX) => unset_qwords.push(Offset(qword)),
                Some(8) => eights.push(Offset(qword)),
                Some(2) => tags.push(qword),
                _ => {
                    for dword in [qword, qword + 4] {
                        if value(dword, 4) == Some(0xffff_ffff) {
                            unset_dwords.push(Offset(dword));
                        } else {
                            others.extend((dword..dword + 4).filter_map(|at| Some((at, *bytes.get(&at)?))));
                        }
                    }
                }
            }
        }
        let [tag] = tags[..] else {
            panic!("the defaults do not hold one qword tag of 2: {tags:x?}");
        };
        let unexplained: Vec<(usize, u8)> = others
            .into_iter()
            .filter(|&(at, byte)| byte != 0 && at != idempotent_retries)
            .collect();
        assert_eq!(unexplained, [], "every other written byte is 0");
        pins.pin("store.tag_offset", Offset(tag));
        pins.list("store.unset_qword_offsets", unset_qwords);
        pins.list("store.unset_dword_offsets", unset_dwords);
        pins.list("store.eight_qword_offsets", eights);
    }

    // ASM: xor eax, eax
    const XOR_EAX: &[u8] = &[0x31, 0xc0];
    // ASM: mov byte ptr [r10+0x328], al
    const OTHER_BASE: &[u8] = &[0x41, 0x88, 0x82, 0x28, 0x03, 0x00, 0x00];
    // ASM: lea rdx, [rbp-0x50]
    const LEA_RDX: &[u8] = &[0x48, 0x8d, 0x55, 0xb0];
    // ASM: mov qword ptr [rdx], 2
    const TAG: &[u8] = &[0x48, 0xc7, 0x02, 0x02, 0x00, 0x00, 0x00];
    // ASM: push 8 then pop rcx then mov [rdx+0xd8], rcx
    const LIST: &[u8] = &[0x6a, 0x08, 0x59, 0x48, 0x89, 0x8a, 0xd8, 0x00, 0x00, 0x00];
    // ASM: xorps xmm0, xmm0 then movups [rdx+0xe0], xmm0
    const ZEROED: &[u8] = &[0x0f, 0x57, 0xc0, 0x0f, 0x11, 0x82, 0xe0, 0x00, 0x00, 0x00];
    // ASM: or qword ptr [rdx+0x178], -1
    const CONTENT_TYPE_NONE: &[u8] = &[0x48, 0x83, 0x8a, 0x78, 0x01, 0x00, 0x00, 0xff];
    // ASM: or qword ptr [rdx+0x1b0], -1
    const PARTS_NONE: &[u8] = &[0x48, 0x83, 0x8a, 0xb0, 0x01, 0x00, 0x00, 0xff];
    // ASM: or qword ptr [rdx+0x1f8], -1
    const HEADERS_NONE: &[u8] = &[0x48, 0x83, 0x8a, 0xf8, 0x01, 0x00, 0x00, 0xff];
    // ASM: or dword ptr [rdx+0x218], -1
    const DWORD_NONE: &[u8] = &[0x83, 0x8a, 0x18, 0x02, 0x00, 0x00, 0xff];
    // ASM: mov [rdx+0x280], al
    const FLAGS_280: &[u8] = &[0x88, 0x82, 0x80, 0x02, 0x00, 0x00];
    // ASM: mov [rdx+0x288], al
    const FLAGS_288: &[u8] = &[0x88, 0x82, 0x88, 0x02, 0x00, 0x00];
    // ASM: mov byte ptr [rdx+0x28c], 2
    const RETRIES: &[u8] = &[0xc6, 0x82, 0x8c, 0x02, 0x00, 0x00, 0x02];
    // ASM: or qword ptr [rdx+0x190], -1
    const BODY_NONE: &[u8] = &[0x48, 0x83, 0x8a, 0x90, 0x01, 0x00, 0x00, 0xff];
    // ASM: or qword ptr [rdx+0x1b8], -1
    const PARTS_NONE_1B8: &[u8] = &[0x48, 0x83, 0x8a, 0xb8, 0x01, 0x00, 0x00, 0xff];
    // ASM: add qword ptr [rdx+0xd0], 1
    const ADD: &[u8] = &[0x48, 0x83, 0x82, 0xd0, 0x00, 0x00, 0x00, 0x01];
    // ASM: mov [rdx+0xf0], rcx
    const UNSET_RCX: &[u8] = &[0x48, 0x89, 0x8a, 0xf0, 0x00, 0x00, 0x00];
    // ASM: mov rax, rdx then and qword ptr [rax+8], 0
    const SECOND_REGISTER: &[u8] = &[0x48, 0x89, 0xd0, 0x48, 0x83, 0x60, 0x08, 0x00];
    // ASM: mov qword ptr [rbp-0x48], 0
    const THROUGH_FRAME: &[u8] = &[0x48, 0xc7, 0x45, 0xb8, 0x00, 0x00, 0x00, 0x00];
    // ASM: lea rax, [rdx+0x240] then or qword ptr [rax], -1
    const LEA_FROM_BASE: &[u8] = &[0x48, 0x8d, 0x82, 0x40, 0x02, 0x00, 0x00, 0x48, 0x83, 0x08, 0xff];
    // ASM: lea rax, [rbp+0x1f0] then or qword ptr [rax], -1
    const LEA_INSIDE_SLOT: &[u8] = &[0x48, 0x8d, 0x85, 0xf0, 0x01, 0x00, 0x00, 0x48, 0x83, 0x08, 0xff];
    // ASM: add rdx, 8 then and qword ptr [rdx], 0
    const ADD_TO_BASE: &[u8] = &[0x48, 0x83, 0xc2, 0x08, 0x48, 0x83, 0x22, 0x00];
    // ASM: xchg rdx, rax then and qword ptr [rax], 0
    const XCHG_BASE: &[u8] = &[0x48, 0x92, 0x48, 0x83, 0x20, 0x00];
    // ASM: push rdx then pop rax then and qword ptr [rax], 0
    const PUSH_BASE: &[u8] = &[0x52, 0x58, 0x48, 0x83, 0x20, 0x00];
    // ASM: mov rdx, rbx
    const OVERWRITE_BASE: &[u8] = &[0x48, 0x89, 0xda];
    // ASM: lea rbx, [rbp-0x50] then mov qword ptr [rbx], 2
    const FILL_THROUGH_RBX: &[u8] = &[0x48, 0x8d, 0x5d, 0xb0, 0x48, 0xc7, 0x03, 0x02, 0x00, 0x00, 0x00];
    // ASM: mov al, 1 then mov byte ptr [rdx+0x280], al
    const PARTIAL_AL: &[u8] = &[0xb0, 0x01, 0x88, 0x82, 0x80, 0x02, 0x00, 0x00];
    // ASM: mov byte ptr [rdx+0x280], ah
    const FROM_AH: &[u8] = &[0x88, 0xa2, 0x80, 0x02, 0x00, 0x00];
    // ASM: mov ecx, -1 then mov qword ptr [rdx+8], rcx
    const ECX_ALL_ONES: &[u8] = &[0xb9, 0xff, 0xff, 0xff, 0xff, 0x48, 0x89, 0x4a, 0x08];
    // ASM: mov rdx, qword ptr [rbp] then and qword ptr [rdx], 0
    const RELOAD_BASE: &[u8] = &[0x48, 0x8b, 0x55, 0x00, 0x48, 0x83, 0x22, 0x00];
    // ASM: jmp rax
    const JMP_RAX: &[u8] = &[0xff, 0xe0];
    // ASM: call +0
    const CALL: &[u8] = &[0xe8, 0x00, 0x00, 0x00, 0x00];
    // ASM: lea rdx, [rbp-0x50] then mov ecx, 0x290 then mov rdi, rdx then rep movsb
    const COPY_290: &[u8] = &[
        0x48, 0x8d, 0x55, 0xb0, 0xb9, 0x90, 0x02, 0x00, 0x00, 0x48, 0x89, 0xd7, 0xf3, 0xa4,
    ];

    fn decoded(code: &[&[u8]]) -> Vec<iced_x86::Instruction> {
        crate::utils::image::testing::decoded(0x1000, &code.concat())
    }

    fn run(code: &[&[u8]], size: usize) -> Result<Option<Defaults>, DefaultsError> {
        let mut code = code.to_vec();
        code.push(CALL);
        run_to_its_end(&code, size)
    }

    fn run_to_its_end(code: &[&[u8]], size: usize) -> Result<Option<Defaults>, DefaultsError> {
        let block = decoded(code);
        let lea = block
            .iter()
            .position(|ins| ins.code() == iced_x86::Code::Lea_r64_m)
            .unwrap();
        super::native::emulate(&block, lea, size)
    }

    fn located(code: &[&[u8]]) -> Defaults {
        run(code, 0x290).unwrap().unwrap()
    }

    const FILL: [&[u8]; 8] = [
        XOR_EAX,
        LEA_RDX,
        TAG,
        CONTENT_TYPE_NONE,
        PARTS_NONE,
        HEADERS_NONE,
        FLAGS_280,
        RETRIES,
    ];

    fn shape(flags: usize) -> Shape {
        Shape {
            size: 0x290,
            parts_content_type: Some(0x1b0),
            content_type: Some(0x178),
            flags: Some(flags),
            headers: Some(0x1f8),
        }
    }

    #[test]
    fn models_the_stores_of_a_saved_messages_fill() {
        let defaults = located(&[
            XOR_EAX,
            OTHER_BASE,
            LEA_RDX,
            TAG,
            LIST,
            ZEROED,
            CONTENT_TYPE_NONE,
            DWORD_NONE,
            FLAGS_280,
            RETRIES,
        ]);
        let mut expected = vec![(0, 2)];
        expected.extend((1..8).map(|at| (at, 0)));
        expected.push((0xd8, 8));
        expected.extend((0xd9..0xf0).map(|at| (at, 0)));
        expected.extend((0x178..0x180).map(|at| (at, 0xff)));
        expected.extend((0x218..0x21c).map(|at| (at, 0xff)));
        expected.extend([(0x280, 0), (0x28c, 2)]);
        assert_eq!(defaults.written().collect::<Vec<_>>(), expected);
        assert_eq!(defaults.stores, 0x1000..0x1044);
    }

    #[test]
    fn a_block_with_no_store_through_the_slot_is_not_a_fill() {
        assert_eq!(run(&[XOR_EAX, LEA_RDX, OTHER_BASE], 0x290), Ok(None));
    }

    #[test]
    fn a_store_past_the_options_size_refuses() {
        let refused = run(&[LEA_RDX, TAG, RETRIES], 0x28c);
        assert_eq!(
            refused,
            Err(DefaultsError::PastEnd {
                at: 0x100b,
                offset: 0x28c,
                size: 0x28c
            })
        );
        assert_eq!(
            refused.unwrap_err().to_string(),
            "request defaults: the store at 0x100b writes at 0x28c, past the 0x28c byte options"
        );
    }

    #[test]
    fn an_instruction_the_emulation_does_not_know_refuses_with_its_address() {
        let refused = run(&[LEA_RDX, TAG, ADD], 0x290);
        assert_eq!(refused, Err(DefaultsError::UnknownStore { at: 0x100b }));
        assert_eq!(
            LayoutError::Defaults(refused.unwrap_err()).to_string(),
            "request defaults: unknown store at 0x100b"
        );
    }

    #[test]
    fn a_register_the_emulation_does_not_know_refuses_with_its_address() {
        assert_eq!(
            run(&[LEA_RDX, UNSET_RCX], 0x290),
            Err(DefaultsError::UnknownValue { at: 0x1004 })
        );
    }

    #[test]
    fn a_run_with_two_base_registers_refuses() {
        assert_eq!(
            run(&[LEA_RDX, TAG, SECOND_REGISTER], 0x290),
            Err(DefaultsError::TwoBases { at: 0x100e })
        );
        assert_eq!(
            run(&[LEA_RDX, TAG, THROUGH_FRAME], 0x290),
            Err(DefaultsError::TwoBases { at: 0x100b })
        );
    }

    #[test]
    fn a_pointer_made_from_the_options_that_is_not_followed_refuses() {
        for derived in [LEA_FROM_BASE, LEA_INSIDE_SLOT, ADD_TO_BASE, XCHG_BASE, PUSH_BASE] {
            assert_eq!(
                run(&[LEA_RDX, derived], 0x290),
                Err(DefaultsError::Derived { at: 0x1004 }),
                "{derived:02x?}"
            );
        }
        assert_eq!(
            DefaultsError::Derived { at: 0x1004 }.to_string(),
            "request defaults: the instruction at 0x1004 makes a pointer from the options that is not followed"
        );
    }

    #[test]
    fn a_run_that_is_not_handed_on_in_a_call_refuses() {
        assert_eq!(
            run_to_its_end(&[LEA_RDX, TAG, JMP_RAX], 0x290),
            Err(DefaultsError::NotHandedOn { at: 0x100b })
        );
        assert_eq!(
            run_to_its_end(&[LEA_RDX, TAG], 0x290),
            Err(DefaultsError::NotHandedOn { at: 0x1004 })
        );
        assert_eq!(
            run(&[LEA_RDX, TAG, OVERWRITE_BASE], 0x290),
            Err(DefaultsError::NotHandedOn { at: 0x100e })
        );
        assert_eq!(
            run(&[FILL_THROUGH_RBX], 0x290),
            Err(DefaultsError::NotHandedOn { at: 0x100b })
        );
        let jumped = decoded(&[JMP_RAX, XOR_EAX, LEA_RDX, TAG, JMP_RAX, COPY_290]);
        assert_eq!(
            super::native::default_fill(&[jumped], 0x290),
            Err(DefaultsError::NotHandedOn { at: 0x100f })
        );
        assert_eq!(
            DefaultsError::NotHandedOn { at: 0x100f }.to_string(),
            "request defaults: the run of stores ends at 0x100f without a call that takes the options"
        );
    }

    #[test]
    fn a_partly_written_register_is_not_a_known_value() {
        assert_eq!(
            run(&[LEA_RDX, XOR_EAX, PARTIAL_AL], 0x290),
            Err(DefaultsError::UnknownValue { at: 0x1008 })
        );
        assert_eq!(
            run(&[LEA_RDX, XOR_EAX, FROM_AH], 0x290),
            Err(DefaultsError::UnknownValue { at: 0x1006 })
        );
    }

    #[test]
    fn a_32_bit_move_clears_the_upper_half() {
        let written: Vec<(usize, u8)> = located(&[LEA_RDX, ECX_ALL_ONES]).written().collect();
        assert_eq!(
            written,
            [
                (8, 0xff),
                (9, 0xff),
                (10, 0xff),
                (11, 0xff),
                (12, 0),
                (13, 0),
                (14, 0),
                (15, 0)
            ]
        );
    }

    #[test]
    fn a_register_that_no_longer_holds_the_options_is_not_a_store() {
        assert_eq!(run(&[LEA_RDX, RELOAD_BASE], 0x290), Ok(None));
    }

    #[test]
    fn a_block_that_takes_the_slot_twice_is_one_fill() {
        let code = decoded(&[JMP_RAX, XOR_EAX, LEA_RDX, TAG, LEA_RDX, TAG, CALL, COPY_290]);
        let defaults = super::native::default_fill(&[code], 0x290).unwrap();
        assert_eq!(defaults.stores, 0x1002..0x101a);
    }

    #[test]
    fn finds_the_fill_by_the_copy_of_its_slot_with_the_options_size() {
        let function = decoded(&[JMP_RAX, XOR_EAX, LEA_RDX, TAG, CALL, COPY_290]);
        let found = super::native::default_fill(std::slice::from_ref(&function), 0x290).unwrap();
        assert_eq!(found.stores, 0x1002..0x100f);
        assert_eq!(
            super::native::default_fill(std::slice::from_ref(&function), 0x298),
            Err(DefaultsError::NotFound)
        );
        assert_eq!(
            super::native::default_fill(&[function.clone(), function], 0x290),
            Err(DefaultsError::NotUnique(2))
        );
        assert_eq!(
            super::native::default_fill(&[], 0x1008),
            Err(DefaultsError::TooLarge(0x1008))
        );
    }

    #[test]
    fn accepts_offsets_the_defaults_hold_empty() {
        let layout = Layout::new(shape(0x280), located(&FILL)).unwrap();
        let offsets = (
            layout.size,
            layout.content_type,
            layout.parts_content_type,
            layout.body,
            layout.headers,
            layout.flags,
        );
        assert_eq!(offsets, (0x290, 0x178, Some(0x1b0), 0x190, 0x1f8, 0x280));
    }

    #[test]
    fn a_content_type_reader_that_lands_on_a_slot_the_defaults_do_not_hold_empty_refuses() {
        let refused = Layout::new(
            Shape {
                content_type: Some(0x160),
                parts_content_type: Some(0x198),
                ..shape(0x280)
            },
            located(&FILL),
        );
        assert_eq!(
            refused,
            Err(LayoutError::NotEmpty {
                field: Field::ContentType,
                offset: 0x160
            })
        );
        assert_eq!(
            refused.unwrap_err().to_string(),
            "Phoenix's request defaults do not hold the content type at 0x160 empty"
        );
        let mut no_parts = FILL.to_vec();
        no_parts.remove(4);
        assert_eq!(
            Layout::new(shape(0x280), located(&no_parts)),
            Err(LayoutError::NotEmpty {
                field: Field::PartsContentType,
                offset: 0x1b0
            })
        );
    }

    #[test]
    fn two_runs_that_differ_only_in_the_flags_slot_give_different_flags_offsets() {
        let mut moved = FILL;
        moved[6] = FLAGS_288;
        let first = Layout::new(shape(0x280), located(&FILL)).unwrap();
        let second = Layout::new(shape(0x288), located(&moved)).unwrap();
        assert_eq!((first.flags, second.flags), (0x280, 0x288));
        assert_eq!(
            Layout::new(shape(0x288), located(&FILL)),
            Err(LayoutError::NotEmpty {
                field: Field::Flags,
                offset: 0x288
            })
        );
    }

    #[test]
    fn a_body_slot_the_defaults_write_refuses() {
        let mut code = FILL.to_vec();
        code.push(BODY_NONE);
        assert_eq!(
            Layout::new(shape(0x280), located(&code)),
            Err(LayoutError::NotEmpty {
                field: Field::Body,
                offset: 0x190
            })
        );
    }

    #[test]
    fn a_parts_content_type_not_right_after_the_body_refuses() {
        let mut code = FILL.to_vec();
        code[4] = PARTS_NONE_1B8;
        let refused = Layout::new(
            Shape {
                parts_content_type: Some(0x1b8),
                ..shape(0x280)
            },
            located(&code),
        );
        assert_eq!(
            refused,
            Err(LayoutError::BodyUnplaced {
                parts: Some(0x1b8),
                expected: 0x1b0
            })
        );
        assert_eq!(
            refused.unwrap_err().to_string(),
            "the body is placed between the two content types, but the body parts content type is at 0x1b8, not 0x1b0"
        );
        let refused = Layout::new(
            Shape {
                parts_content_type: None,
                ..shape(0x280)
            },
            located(&FILL),
        );
        assert_eq!(
            refused,
            Err(LayoutError::BodyUnplaced {
                parts: None,
                expected: 0x1b0
            })
        );
    }

    #[test]
    fn refuses_offsets_past_the_options_or_on_top_of_each_other() {
        let refused = Layout::new(
            Shape {
                headers: Some(0x280),
                ..shape(0x288)
            },
            located(&FILL),
        );
        assert_eq!(
            refused,
            Err(LayoutError::OutOfBounds {
                field: Field::Headers,
                offset: 0x280,
                size: 0x290
            })
        );
        let refused = Layout::new(
            Shape {
                headers: Some(0x1b8),
                ..shape(0x280)
            },
            located(&FILL),
        );
        assert_eq!(
            refused,
            Err(LayoutError::Overlap {
                first: Field::Headers,
                second: Field::PartsContentType
            })
        );
        assert_eq!(
            refused.unwrap_err().to_string(),
            "the header list and the body parts content type overlap in the request options"
        );
    }

    #[test]
    fn refuses_a_field_off_its_8_byte_boundary() {
        let refused = Layout::new(
            Shape {
                headers: Some(0x1fc),
                ..shape(0x280)
            },
            located(&FILL),
        );
        assert_eq!(
            refused,
            Err(LayoutError::Misaligned {
                field: Field::Headers,
                offset: 0x1fc
            })
        );
        assert_eq!(
            refused.unwrap_err().to_string(),
            "the header list at 0x1fc is not on an 8 byte boundary"
        );
    }

    #[test]
    fn refuses_offsets_it_could_not_read() {
        let unread = |shape: Shape| Layout::new(shape, located(&FILL));
        assert_eq!(
            unread(Shape {
                content_type: None,
                ..shape(0x280)
            }),
            Err(LayoutError::ContentTypeUnread)
        );
        assert_eq!(
            unread(Shape {
                flags: None,
                ..shape(0x280)
            }),
            Err(LayoutError::FlagsUnread)
        );
        assert_eq!(
            unread(Shape {
                headers: None,
                ..shape(0x280)
            }),
            Err(LayoutError::HeadersUnread)
        );
    }

    fn header_reads(bytes: &[u8]) -> Option<usize> {
        super::native::header_list(&crate::utils::image::testing::decoded(0x1000, bytes))
    }

    #[test]
    fn reads_the_header_list_from_its_entry_size() {
        // ASM: cmp qword ptr [rdx+0x1f8], -1 then je +0x13 then mov rax, [rdx+0x200] then imul rdi, [rdx+0x208], 0x30
        let found = [
            0x48, 0x83, 0xba, 0xf8, 0x01, 0x00, 0x00, 0xff, 0x74, 0x13, 0x48, 0x8b, 0x82, 0x00, 0x02, 0x00, 0x00, 0x48,
            0x6b, 0xba, 0x08, 0x02, 0x00, 0x00, 0x30,
        ];
        assert_eq!(header_reads(&found), Some(0x1f8));
        // ASM: the same, with a 0x28 byte entry
        let other_entry = [
            0x48, 0x83, 0xba, 0xf8, 0x01, 0x00, 0x00, 0xff, 0x74, 0x13, 0x48, 0x8b, 0x82, 0x00, 0x02, 0x00, 0x00, 0x48,
            0x6b, 0xba, 0x08, 0x02, 0x00, 0x00, 0x28,
        ];
        assert_eq!(header_reads(&other_entry), None);
        // ASM: cmp qword ptr [rdx+0x1e0], -1 then je +0x13 then mov rax, [rdx+0x200] then imul rdi, [rdx+0x208], 0x30
        let other_list = [
            0x48, 0x83, 0xba, 0xe0, 0x01, 0x00, 0x00, 0xff, 0x74, 0x13, 0x48, 0x8b, 0x82, 0x00, 0x02, 0x00, 0x00, 0x48,
            0x6b, 0xba, 0x08, 0x02, 0x00, 0x00, 0x30,
        ];
        assert_eq!(header_reads(&other_list), None);
    }

    #[test]
    fn fills_the_fields_it_sets_over_phoenixs_defaults() {
        static CONTENT_TYPE: &str = "application/json";
        static BODY: &[u8] = b"{}";
        let layout = Layout::new(shape(0x280), located(&FILL)).unwrap();
        let headers = vec![[1, 2, 3, 4, 5, 6]];
        let options = super::native::fill(
            &layout,
            CONTENT_TYPE,
            Some((BODY, super::native::StaticBytesVtable::new(0x5150))),
            &headers,
        );
        let [text, body, list] = [CONTENT_TYPE.as_ptr(), BODY.as_ptr(), headers.as_ptr().cast()].map(|at| at as u64);
        let mut expected = vec![0u64; 0x52];
        expected[0] = 2;
        expected[0x178 / 8..0x178 / 8 + 3].copy_from_slice(&[0, text, 16]);
        expected[0x190 / 8..0x190 / 8 + 4].copy_from_slice(&[0x5150, body, 2, 0]);
        expected[0x1b0 / 8] = u64::MAX;
        expected[0x1f8 / 8..0x1f8 / 8 + 3].copy_from_slice(&[1, list, 1]);
        expected[0x288 / 8] = 0x0000_0002_0000_0000;
        assert_eq!(options, expected);
        let bytes: Vec<u8> = options.iter().flat_map(|word| word.to_le_bytes()).collect();
        assert_eq!(bytes[0x28c], 2, "Phoenix's own retry limit is kept");
    }

    #[test]
    fn leaves_content_type_and_headers_unset_without_them() {
        let layout = Layout::new(shape(0x280), located(&FILL)).unwrap();
        let options = super::native::fill(&layout, "", None, &[]);
        let read: Vec<u64> = [0x178, 0x190, 0x1b0, 0x1f8, 0x280]
            .iter()
            .map(|at| options[at / 8])
            .collect();
        assert_eq!(read, [u64::MAX, 0, u64::MAX, u64::MAX, 0]);
        assert_eq!(options, super::native::defaults(&layout));
    }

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

#[cfg(test)]
mod error_tests {
    use super::RestError;

    #[test]
    fn each_rest_error_reads_as_its_own_text() {
        for (error, text) in [
            (RestError::NotAnApiPath, "url must be an API path like /users/@me"),
            (RestError::NotHttps, "url must start with https://"),
            (RestError::NoPlatform, "RestAPI is not available on this platform yet"),
            (RestError::NoBuild, "RestAPI is not available on this Discord build"),
            (RestError::NotReady, "Discord is not ready yet"),
            (RestError::UnsupportedMethod, "unsupported method"),
            (RestError::NotSignedIn, "not signed in"),
            (RestError::Cancelled, "the request was cancelled"),
            (RestError::Failed(7), "request failed (error 7)"),
            (RestError::TransportFailed, "the request failed"),
            (RestError::TooLarge, "the response is larger than 32 MiB"),
        ] {
            assert_eq!(error.to_string(), text);
        }
    }
}
