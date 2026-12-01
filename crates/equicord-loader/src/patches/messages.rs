// Phoenix's send_message op copies the content into a CreateMessage inside its poll,
// before it builds the local echo, so a rewrite here shows up everywhere.
// See docs/re/messages.md.

use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};

use iced_x86::{Code, Decoder, DecoderOptions, Mnemonic, Register};
use serde_json::{json, Value};

use crate::api::gateway::{self, Verdict};
use crate::log;
use crate::utils::hook::{self, Hook};
use crate::utils::image::Image;

static POLL: AtomicUsize = AtomicUsize::new(0);
static CREATE: AtomicUsize = AtomicUsize::new(0);
static CHANNEL: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static FUTURE: Cell<usize> = const { Cell::new(0) };
}

type Poll = extern "C-unwind" fn(usize, usize, usize) -> usize;
type Create = extern "C-unwind" fn(usize, *const u8, usize, u64) -> usize;

struct Restore(usize);

impl Drop for Restore {
    fn drop(&mut self) {
        FUTURE.set(self.0);
    }
}

extern "C-unwind" fn poll(out: usize, future: usize, cx: usize) -> usize {
    let original: Poll = unsafe { std::mem::transmute(hook::trampoline(&POLL)) };
    let _restore = Restore(FUTURE.replace(future));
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
            log("messages: cancelling a send is not supported yet, sent unchanged");
            original(out, text, len, nonce)
        }
        _ => original(out, text, len, nonce),
    }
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

pub fn install(image: &Image) -> String {
    let (poll_at, create_at, channel) = match locate(image) {
        Ok(found) => found,
        Err(err) => return err,
    };
    CHANNEL.store(channel, Ordering::Relaxed);
    // SAFETY: both targets start functions with the ABIs of the detours.
    unsafe {
        match Hook::install(create_at, create as *const () as usize) {
            Ok(hook) => CREATE.store(hook.trampoline(), Ordering::Release),
            Err(err) => return format!("messages: hook failed: {err}"),
        }
        match Hook::install(poll_at, poll as *const () as usize) {
            Ok(hook) => POLL.store(hook.trampoline(), Ordering::Release),
            Err(err) => return format!("messages: hook failed: {err}"),
        }
    }
    format!("messages: hooked at {poll_at:#x} and {create_at:#x}")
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
}
