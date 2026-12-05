// Phoenix's send_message op copies the content into a CreateMessage inside its poll,
// before it builds the local echo, so a rewrite here shows up everywhere.
// See docs/re/messages.md.

use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::LocalKey;

use iced_x86::{Code, Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};
use serde_json::{json, Value};

use crate::api::gateway::{self, Verdict};
use crate::api::rest;
use crate::log;
use crate::utils::hook::Hook;
use crate::utils::image::{choose, Image, Survivors};

static POLL: AtomicUsize = AtomicUsize::new(0);
static CREATE: AtomicUsize = AtomicUsize::new(0);
static CHANNEL: AtomicUsize = AtomicUsize::new(0);
static OUTBOX: AtomicUsize = AtomicUsize::new(0);
static FLAG: AtomicUsize = AtomicUsize::new(0);
static SEND_FAIL: AtomicU8 = AtomicU8::new(0);
static POST_CHANNEL: AtomicUsize = AtomicUsize::new(0);
static POST_NONCE: AtomicUsize = AtomicUsize::new(0);
static SEND_BYTES: AtomicUsize = AtomicUsize::new(0);
static BODY: AtomicUsize = AtomicUsize::new(0);
static STATIC_BYTES: OnceLock<rest::StaticBytesVtable> = OnceLock::new();
static LAYOUT: OnceLock<&'static rest::Layout> = OnceLock::new();
static CANCELLED: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
static FLAGGED: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());

thread_local! {
    static FUTURE: Cell<usize> = const { Cell::new(0) };
    static POST: Cell<usize> = const { Cell::new(0) };
}

type Poll = extern "C-unwind" fn(usize, usize, usize) -> usize;
type Create = extern "C-unwind" fn(usize, *const u8, usize, u64) -> usize;
type Lookup = extern "C-unwind" fn(usize, usize) -> usize;

struct Restore(&'static LocalKey<Cell<usize>>, usize);

impl Drop for Restore {
    fn drop(&mut self) {
        self.0.set(self.1);
    }
}

extern "C-unwind" fn poll(out: usize, future: usize, cx: usize) -> usize {
    let original: Poll = unsafe { std::mem::transmute(POLL.load(Ordering::Acquire)) };
    let _restore = Restore(&FUTURE, FUTURE.replace(future));
    original(out, future, cx)
}

extern "C-unwind" fn create(out: usize, text: *const u8, len: usize, nonce: u64) -> usize {
    let original: Create = unsafe { std::mem::transmute(CREATE.load(Ordering::Acquire)) };
    let future = FUTURE.get();
    if future == 0 {
        return original(out, text, len, nonce);
    }
    // SAFETY: the op future outlives its poll, and the content is a &str.
    let (channel, content) = unsafe {
        let channel = ((future + CHANNEL.load(Ordering::Relaxed)) as *const u64).read_unaligned();
        let bytes = if len == 0 {
            &[][..]
        } else {
            std::slice::from_raw_parts(text, len)
        };
        (channel, std::str::from_utf8(bytes).unwrap_or_default())
    };
    let data = json!({ "channelId": channel.to_string(), "content": content, "nonce": nonce.to_string(), "flags": 0 });
    let verdict = catch_unwind(AssertUnwindSafe(|| gateway::local("equicord:send", data.to_string())));
    match verdict {
        Ok(Some(Verdict::Replace(json))) => {
            let message: Value = serde_json::from_str(&json).unwrap_or_default();
            // The poll sets the CreateMessage flags after this returns, so they are added to the POST body instead.
            let flags = message["flags"].as_u64().unwrap_or(0);
            if let (true, Ok(mut flagged)) = (flags != 0, FLAGGED.lock()) {
                if flagged.len() == 64 {
                    flagged.remove(0);
                }
                flagged.push((nonce, flags));
            }
            match message["content"].as_str() {
                Some(content) => original(out, content.as_ptr(), content.len(), nonce),
                None => original(out, text, len, nonce),
            }
        }
        Ok(Some(Verdict::Drop)) => {
            // The echo is built after this call, so the outbox fails the send instead.
            if let Ok(mut cancelled) = CANCELLED.lock() {
                if cancelled.len() == 64 {
                    cancelled.remove(0);
                }
                cancelled.push((channel, nonce));
            }
            log("messages: a plugin cancelled a send");
            original(out, text, len, nonce)
        }
        _ => original(out, text, len, nonce),
    }
}

extern "C-unwind" fn post(future: usize, cx: usize) -> usize {
    let original: Lookup = unsafe { std::mem::transmute(OUTBOX.load(Ordering::Acquire)) };
    let _restore = Restore(&POST, POST.replace(future));
    original(future, cx)
}

// Answering "send_fail_100" makes the outbox fail the POST with Phoenix's own error.
extern "C-unwind" fn flag(client: usize, index: usize) -> usize {
    let original: Lookup = unsafe { std::mem::transmute(FLAG.load(Ordering::Acquire)) };
    let future = POST.get();
    if future == 0 || index as u8 != SEND_FAIL.load(Ordering::Relaxed) {
        return original(client, index);
    }
    // SAFETY: the outbox future outlives its poll.
    let target = unsafe {
        let read = |at: &AtomicUsize| ((future + at.load(Ordering::Relaxed)) as *const u64).read_unaligned();
        (read(&POST_CHANNEL), read(&POST_NONCE))
    };
    if CANCELLED.lock().is_ok_and(|cancelled| cancelled.contains(&target)) {
        log("messages: blocked a cancelled send");
        return 1;
    }
    original(client, index)
}

extern "C" {
    fn eq_send_bytes();
}

// send_bytes returns a fat pointer in rax:rdx and takes stack arguments, so the
// detour is a shim: it returns the cancelled future or tail jumps to the original.
core::arch::global_asm!(
    ".globl eq_send_bytes",
    ".p2align 4",
    "eq_send_bytes:",
    "    push rcx",
    "    push rdx",
    "    push r8",
    "    push r9",
    "    sub rsp, 0x48",
    "    mov rax, [rsp + 0x90]",
    "    mov [rsp + 0x20], rax",
    "    mov rax, [rsp + 0x98]",
    "    mov [rsp + 0x28], rax",
    "    lea rax, [rsp + 0x38]",
    "    mov [rsp + 0x30], rax",
    "    call {edit}",
    "    test al, al",
    "    jnz 2f",
    "    add rsp, 0x48",
    "    pop r9",
    "    pop r8",
    "    pop rdx",
    "    pop rcx",
    "    jmp qword ptr [rip + {original}]",
    "2:",
    "    mov rax, [rsp + 0x38]",
    "    mov rdx, [rsp + 0x40]",
    "    add rsp, 0x68",
    "    ret",
    edit = sym edit,
    original = sym SEND_BYTES,
);

// Box<dyn Future> for send_bytes. Size 0 so Phoenix never frees it.
#[repr(C)]
struct FutureVtable {
    drop: extern "C" fn(usize),
    size: usize,
    align: usize,
    poll: unsafe extern "C" fn(*mut u64, usize, usize),
}

extern "C" fn keep(_: usize) {}

// Ready(Err) with the error variant that only holds a String. Capacity 0 is never freed.
unsafe extern "C" fn refuse(out: *mut u64, _: usize, _: usize) {
    const REASON: &str = "Cancelled by a plugin";
    out.cast::<[u64; 4]>()
        .write([2, 0, REASON.as_ptr() as u64, REASON.len() as u64]);
}

static REFUSED: FutureVtable = FutureVtable {
    drop: keep,
    size: 0,
    align: 8,
    poll: refuse,
};

const POST_METHOD: u8 = 2;
const PATCH: u8 = 8;
const JSON_TYPE: &str = "application/json";

extern "C" fn edit(
    _client: usize,
    method: *const u8,
    route: *const u8,
    len: usize,
    body: *const u64,
    options: *mut u64,
    out: *mut [usize; 2],
) -> bool {
    // SAFETY: send_bytes gets a Method, a borrowed route, an optional &Value and
    // options of the checked layout's size that live in the caller's future.
    catch_unwind(AssertUnwindSafe(|| unsafe {
        let (Some(layout), Some(&static_bytes)) = (LAYOUT.get(), STATIC_BYTES.get()) else {
            return false;
        };
        let sending = *method == POST_METHOD;
        let typed = |at: usize| *options.add(at / 8) != u64::MAX;
        if body.is_null()
            || !sending && *method != PATCH
            || typed(layout.content_type)
            || layout.parts_content_type.is_some_and(typed)
        {
            return false;
        }
        if sending && FLAGGED.lock().map_or(true, |flagged| flagged.is_empty()) {
            return false;
        }
        let route = std::str::from_utf8(std::slice::from_raw_parts(route, len)).unwrap_or_default();
        let Some((channel, message)) = route.strip_prefix("/channels/").and_then(|ids| match sending {
            true => Some((ids.strip_suffix("/messages")?, None)),
            false => ids
                .split_once("/messages/")
                .map(|(channel, message)| (channel, Some(message))),
        }) else {
            return false;
        };
        if [Some(channel), message]
            .into_iter()
            .flatten()
            .any(|id| id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()))
        {
            return false;
        }
        let mut built = [0u64; 13];
        let defaults = rest::defaults(layout);
        let build: extern "C-unwind" fn(*mut u64, *const u64, *const u64) =
            std::mem::transmute(BODY.load(Ordering::Relaxed));
        build(built.as_mut_ptr(), body, defaults.as_ptr());
        if built[0] != u64::MAX || built[1] != 1 {
            return false;
        }
        let mut json: Value = serde_json::from_str(&rest::take_bytes(built.as_mut_ptr().add(2))).unwrap_or_default();
        let Some(message) = message else {
            let nonce = json["nonce"].as_str().and_then(|nonce| nonce.parse::<u64>().ok());
            let flags = FLAGGED.lock().ok().and_then(|mut flagged| {
                let at = flagged.iter().position(|&(other, _)| Some(other) == nonce)?;
                Some(flagged.remove(at).1)
            });
            if let Some(flags) = flags {
                json["flags"] = (json["flags"].as_u64().unwrap_or(0) | flags).into();
                let body: &'static [u8] = Vec::leak(json.to_string().into_bytes());
                let options = std::slice::from_raw_parts_mut(options, layout.size / 8);
                rest::put_body(options, layout, JSON_TYPE, body, static_bytes);
            }
            return false;
        };
        let Some(content) = json["content"].as_str().map(str::to_owned) else {
            return false;
        };
        let data = json!({ "channelId": channel, "messageId": message, "content": content });
        match gateway::local("equicord:edit", data.to_string()) {
            Some(Verdict::Drop) => {
                log("messages: a plugin cancelled an edit");
                out.write([&REFUSED as *const FutureVtable as usize; 2]);
                true
            }
            Some(Verdict::Replace(next)) => {
                let next: Value = serde_json::from_str(&next).unwrap_or_default();
                if let Some(next) = next["content"].as_str().filter(|next| *next != content) {
                    json["content"] = next.into();
                    // Phoenix's static Bytes vtable needs data that lives forever.
                    let body: &'static [u8] = Vec::leak(json.to_string().into_bytes());
                    let options = std::slice::from_raw_parts_mut(options, layout.size / 8);
                    rest::put_body(options, layout, JSON_TYPE, body, static_bytes);
                }
                false
            }
            _ => false,
        }
    }))
    .unwrap_or(false)
}

fn decode(image: &Image, start: usize, end: usize) -> Decoder<'_> {
    let bytes = image.read(start, end - start).unwrap_or_default();
    Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
}

// Of the poll's callees only CreateMessage::new loads "unknown", its default mobile_network_type.
fn create_fn(image: &Image, (start, end): (usize, usize)) -> Result<usize, String> {
    let mut found: Vec<usize> = image
        .calls_in(start, end)
        .into_iter()
        .filter_map(|(_, target)| image.function_bounds(target).filter(|&(from, _)| from == target))
        .filter(|&(from, to)| {
            decode(image, from, to).into_iter().any(|ins| {
                ins.mnemonic() == Mnemonic::Lea
                    && ins.is_ip_rel_memory_operand()
                    && image.read(ins.ip_rel_memory_address() as usize, 7) == Some(&b"unknown"[..])
            })
        })
        .map(|(from, _)| from)
        .collect();
    found.sort_unstable();
    found.dedup();
    let [target] = found[..] else {
        return Err(format!(
            "messages: CreateMessage::new not unique ({} matches)",
            found.len()
        ));
    };
    Ok(target)
}

// On its first poll the op moves the channel id within the future: the first store
// through rdx copies a value just loaded through rdx.
fn channel_offset(image: &Image, (start, end): (usize, usize)) -> Result<usize, String> {
    let code: Vec<_> = decode(image, start, end).into_iter().take(64).collect();
    code.windows(2)
        .find(|pair| {
            pair[0].code() == Code::Mov_r64_rm64
                && pair[0].memory_base() == Register::RDX
                && pair[1].code() == Code::Mov_rm64_r64
                && pair[1].memory_base() == Register::RDX
                && pair[1].op1_register() == pair[0].op0_register()
        })
        .map(|pair| pair[1].memory_displacement64() as usize)
        .ok_or_else(|| "messages: channel id offset missing".to_owned())
}

fn locate(image: &Image) -> Result<(usize, usize, usize), String> {
    choose(
        image.functions_at_column(b"messages.rs", 79),
        Survivors::One,
        |bounds| Ok((bounds.0, create_fn(image, bounds)?, channel_offset(image, bounds)?)),
    )
    .named("messages: send poll")
}

// The fault flag lookups load a name table with "send_fail_100" at some index, the nearest table start
// below the name's slot that code loads. The POST poll is the caller that passes that index as
// `mov rcx, [fut+client]; mov dl, index`. It later passes the client, channel id and nonce in rcx,
// rdx and r8, loaded from the future in that order.
fn outbox(image: &Image) -> Result<(usize, usize, u8, usize, usize), String> {
    let names = image.find(b"send_fail_100");
    if names.is_empty() {
        return Err("messages: send_fail_100 not found".to_owned());
    }
    let mut lookups: Vec<usize> = names
        .iter()
        .flat_map(|&name| image.pointer_refs(name))
        .filter_map(|slot| {
            (0..=usize::from(u8::MAX))
                .map_while(|index| slot.checked_sub(8 * index))
                .map(|table| image.lea_refs(table))
                .find(|loads| !loads.is_empty())
        })
        .flatten()
        .filter_map(|site| image.function_start(site))
        .collect();
    lookups.sort_unstable();
    lookups.dedup();
    let mut callers: Vec<(usize, usize)> = lookups
        .into_iter()
        .flat_map(|lookup| image.call_refs(lookup))
        .filter_map(|site| image.function_bounds(site))
        .collect();
    callers.sort_unstable();
    callers.dedup();
    choose(callers, Survivors::One, |bounds| post_poll(image, bounds, &names)).named("messages: outbox poll")
}

fn post_poll(
    image: &Image,
    (start, end): (usize, usize),
    names: &[usize],
) -> Result<(usize, usize, u8, usize, usize), String> {
    let code: Vec<_> = decode(image, start, end).into_iter().collect();
    let loads = |ins: &Instruction, register: Register| {
        ins.code() == Code::Mov_r64_rm64
            && ins.op0_register() == register
            && ins.op1_kind() == OpKind::Memory
            && !ins.is_ip_rel_memory_operand()
    };
    let (lookup, index, client) = code
        .windows(3)
        .filter(|ins| {
            loads(&ins[0], Register::RCX)
                && ins[1].code() == Code::Mov_r8_imm8
                && ins[1].op0_register() == Register::DL
                && ins[2].code() == Code::Call_rel32_64
        })
        .map(|ins| {
            (
                ins[2].near_branch_target() as usize,
                ins[1].immediate8(),
                ins[0].memory_displacement64(),
            )
        })
        .find(|&(lookup, index, _)| {
            image.function_bounds(lookup).is_some_and(|(from, to)| {
                from == lookup
                    && decode(image, from, to).into_iter().any(|ins| {
                        ins.code() == Code::Lea_r64_m
                            && ins.is_ip_rel_memory_operand()
                            && image
                                .read(ins.ip_rel_memory_address() as usize + 8 * index as usize, 8)
                                .is_some_and(|word| names.contains(&usize::from_le_bytes(word.try_into().unwrap())))
                    })
            })
        })
        .ok_or("messages: send_fail_100 lookup not found")?;
    let (channel, nonce) = code
        .windows(3)
        .find(|ins| {
            loads(&ins[0], Register::RCX)
                && loads(&ins[1], Register::RDX)
                && loads(&ins[2], Register::R8)
                && ins[0].memory_displacement64() == client
                && ins.iter().all(|load| load.memory_base() == ins[0].memory_base())
        })
        .map(|ins| {
            (
                ins[1].memory_displacement64() as usize,
                ins[2].memory_displacement64() as usize,
            )
        })
        .ok_or("messages: outbox channel and nonce offsets missing")?;
    Ok((start, lookup, index, channel, nonce))
}

pub fn install(image: &Image) -> String {
    let (poll_at, create_at, channel) = match locate(image) {
        Ok(found) => found,
        Err(err) => return err,
    };
    let (post_at, flag_at, send_fail, post_channel, post_nonce) = match outbox(image) {
        Ok(found) => found,
        Err(err) => return err,
    };
    let native = match rest::resolved(image) {
        Ok(native) => native,
        Err(err) => return format!("messages: {err}"),
    };
    CHANNEL.store(channel, Ordering::Relaxed);
    SEND_FAIL.store(send_fail, Ordering::Relaxed);
    POST_CHANNEL.store(post_channel, Ordering::Relaxed);
    POST_NONCE.store(post_nonce, Ordering::Relaxed);
    BODY.store(native.body, Ordering::Relaxed);
    let _ = STATIC_BYTES.set(native.static_bytes);
    let mut hooks = vec![
        (create_at, create as *const () as usize, &CREATE),
        (poll_at, poll as *const () as usize, &POLL),
        (flag_at, flag as *const () as usize, &FLAG),
        (post_at, post as *const () as usize, &OUTBOX),
    ];
    let edits = native.layout();
    if let Ok(layout) = edits {
        let _ = LAYOUT.set(layout);
        hooks.push((native.send_bytes, eq_send_bytes as *const () as usize, &SEND_BYTES));
    }
    // SAFETY: each target starts a function with the ABI of its detour, and this runs before Phoenix has a thread.
    if let Err((_, err)) = unsafe { Hook::install_all(&hooks) } {
        return format!("messages: {err}");
    }
    match edits {
        Ok(_) => format!(
            "messages: hooked at {poll_at:#x}, {create_at:#x}, {post_at:#x}, {flag_at:#x} and {:#x}",
            native.send_bytes
        ),
        Err(err) => format!(
            "messages: hooked at {poll_at:#x}, {create_at:#x}, {post_at:#x} and {flag_at:#x}, edits not seen: {err}"
        ),
    }
}

#[cfg(test)]
mod tests {
    use iced_x86::{Code, Register};

    use crate::utils::image::testing::load;
    use crate::utils::pins::{Index, Offset, Pins};

    #[test]
    fn locates_the_send_hooks() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let (poll, create, channel) = super::locate(&image).unwrap();
        let mut pins = Pins::open(&image, "messages.send");
        pins.address("poll", poll);
        pins.address("create_message", create);
        pins.pin("channel_offset", Offset(channel));
    }

    #[test]
    fn locates_the_cancel_hooks() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let (post, flag, index, channel, nonce) = super::outbox(&image).unwrap();
        assert_ne!(channel, nonce);
        let mut pins = Pins::open(&image, "messages.outbox");
        pins.address("post", post);
        pins.address("flag_lookup", flag);
        pins.pin("index", Index(usize::from(index)));
        pins.pin("channel_offset", Offset(channel));
        pins.pin("nonce_offset", Offset(nonce));
    }

    #[test]
    fn a_missing_fault_flag_name_is_named_in_the_outbox_error() {
        let Some((mut memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let names = image.find(b"send_fail_100");
        assert!(!names.is_empty());
        let start = memory.as_ptr() as usize;
        // SAFETY: the image was loaded into `memory`, which stays alive and is only written here.
        let bytes = unsafe { std::slice::from_raw_parts_mut(memory.as_mut_ptr().cast::<u8>(), memory.len() * 8) };
        for at in names {
            bytes[at - start..at - start + 13].fill(0);
        }
        assert_eq!(
            super::outbox(&image),
            Err("messages: send_fail_100 not found".to_owned())
        );
    }

    #[test]
    fn a_lookup_call_with_another_index_is_not_the_outbox_poll() {
        let Some((mut memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let (post, flag, index, _, _) = super::outbox(&image).unwrap();
        let (from, to) = image.function_bounds(post).unwrap();
        let code: Vec<_> = super::decode(&image, from, to).into_iter().collect();
        let sites: Vec<usize> = code
            .windows(2)
            .filter(|ins| {
                ins[0].code() == Code::Mov_r8_imm8
                    && ins[0].op0_register() == Register::DL
                    && ins[0].immediate8() == index
                    && ins[1].near_branch_target() as usize == flag
            })
            .map(|ins| ins[0].ip() as usize + 1)
            .collect();
        let [immediate] = sites[..] else {
            panic!("{} lookup calls with index {index}", sites.len());
        };
        assert_eq!(image.read(immediate - 1, 2), Some(&[0xb2, index][..]));
        let start = memory.as_ptr() as usize;
        // SAFETY: the image was loaded into `memory`, which stays alive and is only written here.
        let bytes = unsafe { std::slice::from_raw_parts_mut(memory.as_mut_ptr().cast::<u8>(), memory.len() * 8) };
        bytes[immediate - start] = index.wrapping_add(1);
        let refused = super::outbox(&image).unwrap_err();
        assert!(refused.starts_with("messages: outbox poll not found ("), "{refused}");
        assert!(
            refused.ends_with(" candidates, last: messages: send_fail_100 lookup not found)"),
            "{refused}"
        );
    }
}
