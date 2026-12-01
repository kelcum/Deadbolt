// Phoenix's send_message op copies the content into a CreateMessage inside its poll,
// before it builds the local echo, so a rewrite here shows up everywhere.
// See docs/re/messages.md.

use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::thread::LocalKey;

use iced_x86::{Code, Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};
use serde_json::{json, Value};

use crate::api::gateway::{self, Verdict};
use crate::api::rest;
use crate::log;
use crate::utils::hook::{self, Hook};
use crate::utils::image::Image;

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
static STATIC_BYTES: AtomicUsize = AtomicUsize::new(0);
static CANCELLED: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());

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
    let original: Poll = unsafe { std::mem::transmute(hook::trampoline(&POLL)) };
    let _restore = Restore(&FUTURE, FUTURE.replace(future));
    original(out, future, cx)
}

extern "C-unwind" fn create(out: usize, text: *const u8, len: usize, nonce: u64) -> usize {
    let original: Create = unsafe { std::mem::transmute(hook::trampoline(&CREATE)) };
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
    let data = json!({ "channelId": channel.to_string(), "content": content, "nonce": nonce.to_string() });
    let verdict = catch_unwind(AssertUnwindSafe(|| gateway::local("equicord:send", data.to_string())));
    match verdict {
        Ok(Some(Verdict::Replace(json))) => {
            let message: Value = serde_json::from_str(&json).unwrap_or_default();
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
    let original: Lookup = unsafe { std::mem::transmute(hook::trampoline(&OUTBOX)) };
    let _restore = Restore(&POST, POST.replace(future));
    original(future, cx)
}

// Answering "send_fail_100" makes the outbox fail the POST with Phoenix's own error.
extern "C-unwind" fn flag(client: usize, index: usize) -> usize {
    let original: Lookup = unsafe { std::mem::transmute(hook::trampoline(&FLAG)) };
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
    // options that live in the caller's future.
    catch_unwind(AssertUnwindSafe(|| unsafe {
        if body.is_null() || *method != PATCH || *options.add(0x150 / 8) != u64::MAX {
            return false;
        }
        let route = std::str::from_utf8(std::slice::from_raw_parts(route, len)).unwrap_or_default();
        let Some((channel, message)) = route
            .strip_prefix("/channels/")
            .and_then(|ids| ids.split_once("/messages/"))
        else {
            return false;
        };
        if [channel, message]
            .iter()
            .any(|id| id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()))
        {
            return false;
        }
        let mut built = [0u64; 13];
        let defaults = rest::defaults();
        let build: extern "C-unwind" fn(*mut u64, *const u64, *const u64) =
            std::mem::transmute(BODY.load(Ordering::Relaxed));
        build(built.as_mut_ptr(), body, defaults.as_ptr());
        if built[0] != u64::MAX || built[1] != 1 {
            return false;
        }
        let mut json: Value = serde_json::from_str(&rest::take_bytes(built.as_mut_ptr().add(2))).unwrap_or_default();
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
                    options.add(0x150 / 8).cast::<[u64; 7]>().write([
                        0,
                        JSON_TYPE.as_ptr() as u64,
                        JSON_TYPE.len() as u64,
                        STATIC_BYTES.load(Ordering::Relaxed) as u64,
                        body.as_ptr() as u64,
                        body.len() as u64,
                        0,
                    ]);
                }
                false
            }
            _ => false,
        }
    }))
    .unwrap_or(false)
}

fn poll_fn(image: &Image) -> Result<(usize, usize), String> {
    let mut found: Vec<(usize, usize)> = image
        .location(b"messages.rs", 566, 79)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|lea| image.function_bounds(lea))
        .collect();
    found.dedup();
    let [bounds] = found[..] else {
        return Err(format!("messages: send poll not unique ({} matches)", found.len()));
    };
    Ok(bounds)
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
    let bounds = poll_fn(image)?;
    Ok((bounds.0, create_fn(image, bounds)?, channel_offset(image, bounds)?))
}

// The POST poll calls the fault flag lookup as `mov rcx, [fut+client]; mov dl, index`, and the
// lookup's name table has "send_fail_100" at that index. It later passes the client, channel id
// and nonce in rcx, rdx and r8, loaded from the future in that order.
fn outbox(image: &Image) -> Result<(usize, usize, u8, usize, usize), String> {
    let mut polls: Vec<(usize, usize)> = image
        .location(b"outbox.rs", 1301, 40)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|lea| image.function_bounds(lea))
        .collect();
    polls.dedup();
    let [(start, end)] = polls[..] else {
        return Err(format!("messages: outbox poll not unique ({} matches)", polls.len()));
    };
    let names = image.find(b"send_fail_100");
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
    STATIC_BYTES.store(native.static_bytes, Ordering::Relaxed);
    let hooks = [
        (create_at, create as *const () as usize, &CREATE),
        (poll_at, poll as *const () as usize, &POLL),
        (flag_at, flag as *const () as usize, &FLAG),
        (post_at, post as *const () as usize, &OUTBOX),
        (native.send_bytes, eq_send_bytes as *const () as usize, &SEND_BYTES),
    ];
    for (at, detour, slot) in hooks {
        // SAFETY: each target starts a function with the ABI of its detour.
        match unsafe { Hook::install(at, detour) } {
            Ok(hook) => slot.store(hook.trampoline(), Ordering::Release),
            Err(err) => return format!("messages: hook failed: {err}"),
        }
    }
    format!(
        "messages: hooked at {poll_at:#x}, {create_at:#x}, {post_at:#x}, {flag_at:#x} and {:#x}",
        native.send_bytes
    )
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;

    #[test]
    fn locates_the_send_hooks() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        assert_eq!(
            super::locate(&image).map(|(poll, create, channel)| (poll - image.base, create - image.base, channel)),
            Ok((0x6c9c240, 0x74f89e0, 0x2a0))
        );
    }

    #[test]
    fn locates_the_cancel_hooks() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        assert_eq!(
            super::outbox(&image).map(|(post, flag, index, channel, nonce)| (
                post - image.base,
                flag - image.base,
                index,
                channel,
                nonce
            )),
            Ok((0x73284f0, 0x6d6c7f0, 1, 0x50, 0x58))
        );
    }
}
