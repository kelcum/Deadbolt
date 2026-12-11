// Discord staff-gates devtools. On Windows, Ctrl+Shift+I flips the real devtools
// flag (bit 0 of byte 5 of the settings record) so its own close and pop-out
// controls keep working. On macOS ARM64, we hook the devtools readiness gate so
// Phoenix's own DevTools UI, pop-out, and shortcuts work when enabled, and hook
// the settings getter so `toggle()` flips the same bit cleanly.

#![cfg_attr(all(target_os = "macos", target_arch = "x86_64"), allow(dead_code, unused_imports))]
use std::ffi::c_void;
#[cfg(windows)]
use std::ffi::OsStr;
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
#[cfg(windows)]
use std::time::Duration;

#[cfg(windows)]
use iced_x86::{Code, Decoder, DecoderOptions, Mnemonic, OpKind, Register};

use crate::plugins::{Dev, Plugin};
#[cfg(target_arch = "aarch64")]
use crate::utils::arm64::{self, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::Image;
#[cfg(windows)]
use crate::utils::image::{choose, Survivors};

pub static PLUGIN: Plugin = define_plugin! {
    name: "DevTools",
    description: "Unlock and toggle Phoenix's developer tools.",
    authors: &[Dev { name: "thororen", id: 848339671629299742 }],
    tags: &["Developers"],
    enabled_by_default: true,
    restart_needed: true,
};

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn SetEnvironmentVariableW(name: *const u16, value: *const u16) -> i32;
    fn GetCurrentProcessId() -> u32;
}

#[cfg(windows)]
#[link(name = "user32")]
extern "system" {
    fn GetAsyncKeyState(key: i32) -> i16;
    fn GetForegroundWindow() -> *mut c_void;
    fn GetWindowThreadProcessId(wnd: *mut c_void, pid: *mut u32) -> u32;
}

static PENDING: AtomicBool = AtomicBool::new(false);
static BITS_TRAMP: AtomicUsize = AtomicUsize::new(0);
static RESOLVE: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static READY_TRAMP: AtomicUsize = AtomicUsize::new(0);

/// Request Phoenix's devtools open/closed bit to flip on the next getter read.
pub fn toggle() -> bool {
    if !PLUGIN.enabled() {
        return false;
    }
    PENDING.store(true, Ordering::Relaxed);
    true
}

extern "C" fn bitfield_detour(settings: *mut c_void) -> u64 {
    let orig: extern "C" fn(*mut c_void) -> u64 = unsafe { std::mem::transmute(BITS_TRAMP.load(Ordering::Acquire)) };
    if PENDING.swap(false, Ordering::Relaxed) {
        let resolve_addr = RESOLVE.load(Ordering::Relaxed);
        if resolve_addr != 0 {
            let resolve: extern "C" fn(*mut c_void) -> *mut u8 = unsafe { std::mem::transmute(resolve_addr) };
            let mut record = resolve(settings);
            let mut cached_ret = None;
            if record.is_null() {
                cached_ret = Some(orig(settings));
                record = resolve(settings);
            }
            if !record.is_null() {
                // SAFETY: byte 5 of the settings record holds the devtools flag in bit 0;
                // the resolver returned a valid record, so the field is mapped.
                unsafe { *record.add(5) ^= 1 };
            } else {
                PENDING.store(true, Ordering::Relaxed);
                if let Some(ret) = cached_ret {
                    return ret;
                }
            }
        }
    }
    orig(settings)
}

#[cfg(target_arch = "aarch64")]
extern "C" fn readiness_detour(a0: usize, a1: usize) -> u8 {
    if PLUGIN.enabled() {
        return 1;
    }
    let orig: extern "C" fn(usize, usize) -> u8 = unsafe { std::mem::transmute(READY_TRAMP.load(Ordering::Acquire)) };
    orig(a0, a1)
}

#[cfg(windows)]
fn foreground_is_ours() -> bool {
    let mut pid = 0u32;
    // SAFETY: GetForegroundWindow may return null; GetWindowThreadProcessId tolerates it.
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
        pid == GetCurrentProcessId()
    }
}

// (render-gate je, bitfield getter, popout jne sites, record resolver)
#[cfg(windows)]
fn locate(image: &Image) -> Result<(usize, usize, Vec<usize>, Option<usize>), String> {
    let refs: Vec<usize> = image
        .find(b"DISCORD_DESKTOP_DEVTOOLS_OPEN")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    let [lea] = refs.as_slice() else {
        return Err(format!("devtools: bitfield getter not unique ({} refs)", refs.len()));
    };
    let Some((getter, getter_end)) = image.function_bounds(*lea) else {
        return Err(format!("devtools: no function around {lea:#x}"));
    };
    // Render gate: call readiness; test al,al; je; ...; call getter.
    let functions = image.functions_at_column(b"ui/devtools.rs", 17);
    let (je, readiness, calls) = choose(functions, Survivors::One, |(start, end)| {
        let calls = image.calls_in(start, end);
        let mut chain = Vec::new();
        for &(_, render) in &calls {
            let Some((from, to)) = image.function_bounds(render).filter(|&(from, _)| from == render) else {
                continue;
            };
            for pair in image.calls_in(from, to).windows(2) {
                if pair[1].1 != getter {
                    continue;
                }
                let code = image.read(pair[0].0, 0x20).unwrap_or_default();
                let mut decoder = Decoder::with_ip(64, code, pair[0].0 as u64, DecoderOptions::NONE);
                let [_, test, je] = [decoder.decode(), decoder.decode(), decoder.decode()];
                if test.mnemonic() == Mnemonic::Test
                    && test.op0_register() == Register::AL
                    && test.op1_register() == Register::AL
                    && je.mnemonic() == Mnemonic::Je
                {
                    chain.push((je.ip() as usize, pair[0].1));
                }
            }
        }
        chain.sort_unstable();
        chain.dedup();
        match chain[..] {
            [(je, readiness)] => Ok((je, readiness, calls)),
            _ => Err(format!("render gate not unique ({} matches)", chain.len())),
        }
    })
    .named("devtools: popout fn")?;

    let mut popout = Vec::new();
    for &(call, _) in calls.iter().filter(|&&(_, target)| target == readiness) {
        let code = image.read(call, 0x20).unwrap_or_default();
        let mut code = Decoder::with_ip(64, code, call as u64, DecoderOptions::NONE)
            .into_iter()
            .skip(1)
            .skip_while(|ins| {
                ins.mnemonic() == Mnemonic::Nop
                    || (ins.mnemonic() == Mnemonic::Mov
                        && ins.op0_kind() == OpKind::Register
                        && !matches!(
                            ins.op0_register(),
                            Register::RAX | Register::EAX | Register::AX | Register::AL | Register::AH
                        ))
            });
        let (Some(test), Some(jne)) = (code.next(), code.next()) else {
            continue;
        };
        if test.mnemonic() == Mnemonic::Test
            && test.op0_register() == Register::AL
            && test.op1_register() == Register::AL
            && jne.mnemonic() == Mnemonic::Jne
        {
            popout.push(jne.ip() as usize);
        }
    }

    // Record resolver: the first `call rel32; test rax,rax` in the getter.
    let resolver = image
        .calls_in(getter, getter_end)
        .into_iter()
        .find(|&(call, _)| {
            let code = image.read(call, 0x20).unwrap_or_default();
            Decoder::with_ip(64, code, call as u64, DecoderOptions::NONE)
                .into_iter()
                .nth(1)
                .is_some_and(|test| {
                    test.mnemonic() == Mnemonic::Test
                        && test.op0_register() == Register::RAX
                        && test.op1_register() == Register::RAX
                })
        })
        .map(|(_, target)| target);
    Ok((je, getter, popout, resolver))
}

// ARM64: (readiness fn, bitfield getter, record resolver).
// Anchored by the unique `"DISCORD_DESKTOP_DEVTOOLS_OPEN"` string ref inside the
// bitfield getter, then:
// - `resolver`: first `bl target; cbz x0, ...` inside the getter.
// - `readiness`: unique callee paired immediately before `bl getter` (`bl readiness; cbz/tbz w0, ...; ...; bl getter`).
#[cfg(target_arch = "aarch64")]
fn locate_arm64(image: &Image) -> Result<(usize, usize, usize), String> {
    let refs: Vec<usize> = image
        .find(b"DISCORD_DESKTOP_DEVTOOLS_OPEN")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    let [lea] = refs.as_slice() else {
        return Err(format!("devtools: bitfield getter not unique ({} refs)", refs.len()));
    };
    let Some((getter, getter_end)) = image.function_bounds(*lea) else {
        return Err(format!("devtools: no function around {lea:#x}"));
    };

    let read_u32 = |addr: usize| -> Option<u32> {
        let bytes = image.read(addr, 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };

    let resolver = image
        .calls_in(getter, getter_end)
        .into_iter()
        .find(|&(call, _)| {
            read_u32(call + 4)
                .map(|w| arm64::decode(w, call + 4))
                .is_some_and(|ins| {
                    matches!(
                        ins,
                        Ins::Cbz {
                            rt: 0,
                            nonzero: false,
                            ..
                        }
                    )
                })
        })
        .map(|(_, target)| target)
        .ok_or_else(|| format!("devtools: record resolver not found in getter {getter:#x}"))?;

    let mut readiness_hits = Vec::new();
    for call_site in image.call_refs(getter) {
        let Some((from, to)) = image.function_bounds(call_site) else {
            continue;
        };
        for pair in image.calls_in(from, to).windows(2) {
            if pair[1].1 != getter {
                continue;
            }
            // Look for `bl readiness; cbz/tbz w0, ...` right before `bl getter`.
            if pair[1].0.saturating_sub(pair[0].0) > 0x18 {
                continue;
            }
            let Some(next_word) = read_u32(pair[0].0 + 4) else {
                continue;
            };
            let is_zero_branch = matches!(
                arm64::decode(next_word, pair[0].0 + 4),
                Ins::Cbz {
                    rt: 0,
                    nonzero: false,
                    ..
                } | Ins::Tbz {
                    rt: 0,
                    bit: 0,
                    nonzero: false,
                    ..
                }
            );
            if is_zero_branch {
                readiness_hits.push(pair[0].1);
            }
        }
    }
    readiness_hits.sort_unstable();
    readiness_hits.dedup();
    let [readiness] = readiness_hits.as_slice() else {
        return Err(format!(
            "devtools: readiness gate not unique ({} matches)",
            readiness_hits.len()
        ));
    };

    Ok((*readiness, getter, resolver))
}

#[cfg(windows)]
pub fn enable(image: &Image) -> String {
    let name: Vec<u16> = OsStr::new("DISCORD_DESKTOP_DEVTOOLS_OPEN")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let one: Vec<u16> = OsStr::new("1").encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: two null-terminated UTF-16 strings.
    unsafe { SetEnvironmentVariableW(name.as_ptr(), one.as_ptr()) };

    let (render_je, getter, popout, resolver) = match locate(image) {
        Ok(found) => found,
        Err(error) => return error,
    };

    let mut status = String::from("devtools: Ctrl+Shift+I toggles devtools");

    let code = image.read(render_je, 2).unwrap_or_default();
    if Decoder::with_ip(64, code, render_je as u64, DecoderOptions::NONE)
        .decode()
        .code()
        == Code::Je_rel8_64
    {
        // SAFETY: replacing the readiness je rel8 with two NOPs in the image's code.
        if !unsafe { image.write(render_je, &[0x90, 0x90]) } {
            status.push_str("; render je could not be written");
        }
    } else {
        status.push_str("; render je guard mismatch, left unpatched");
    }

    // Popout teardown branch: the readiness `jne` skips the window close when the
    // staff gate passes. Flip it to jmp.
    match popout.as_slice() {
        [jne] => {
            let jne = *jne;
            let code = image.read(jne, 2).unwrap_or_default();
            if Decoder::with_ip(64, code, jne as u64, DecoderOptions::NONE)
                .decode()
                .code()
                == Code::Jne_rel8_64
            {
                // SAFETY: flipping the jne opcode to jmp (rel8 unchanged) in the image's code.
                if !unsafe { image.write(jne, &[0xEB]) } {
                    status.push_str("; popout jne could not be written");
                }
            } else {
                status.push_str("; popout jne guard mismatch, left unpatched");
            }
        }
        [] => status.push_str("; popout jne site not found, left unpatched"),
        many => status.push_str(&format!(
            "; popout jne ambiguous ({} sites), left unpatched",
            many.len()
        )),
    }

    let Some(resolver) = resolver else {
        return format!("{status}; record resolver not found, getter left unhooked");
    };
    RESOLVE.store(resolver, Ordering::Relaxed);

    // SAFETY: a wrapper over the settings getter; the detour matches its ABI.
    if let Err(err) = unsafe { Hook::install(getter, bitfield_detour as *const () as usize, &BITS_TRAMP) } {
        return format!("{status}; getter hook failed: {err}");
    }

    std::thread::spawn(|| {
        let down = |k| unsafe { GetAsyncKeyState(k) as u16 & 0x8000 != 0 };
        let mut prev = false;
        loop {
            std::thread::sleep(Duration::from_millis(40));
            let i = down(0x49);
            if i && !prev && down(0x11) && down(0x10) && foreground_is_ours() && PLUGIN.enabled() {
                PENDING.store(true, Ordering::Relaxed);
            }
            prev = i;
        }
    });

    status
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
pub fn enable(image: &Image) -> String {
    let (readiness, getter, resolver) = match locate_arm64(image) {
        Ok(found) => found,
        Err(error) => return error,
    };

    RESOLVE.store(resolver, Ordering::Relaxed);

    // SAFETY: `readiness` takes two pointer args and returns bool in w0.
    let ready_res = unsafe { Hook::install(readiness, readiness_detour as *const () as usize, &READY_TRAMP) };
    // SAFETY: `getter` takes the settings pointer in x0 and returns packed bitfield in x0.
    let getter_res = unsafe { Hook::install(getter, bitfield_detour as *const () as usize, &BITS_TRAMP) };

    match (ready_res, getter_res) {
        (Ok(_), Ok(_)) => format!(
            "devtools: ARM64 gate unlocked (readiness={:#x}, getter={:#x}, resolver={:#x})",
            readiness - image.base,
            getter - image.base,
            resolver - image.base,
        ),
        (r, g) => format!(
            "devtools: ARM64 hook failed (readiness={:?}, getter={:?})",
            r.err(),
            g.err()
        ),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    #[cfg(windows)]
    use crate::utils::pins::Pins;

    #[cfg(windows)]
    #[test]
    fn locates_the_devtools_sites() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let (render_je, getter, popout, resolver) = super::locate(&image).unwrap();
        let mut pins = Pins::open(&image, "devtools");
        pins.address("render_branch", render_je);
        pins.address("getter", getter);
        pins.addresses("popout", popout);
        pins.address("resolver", resolver.expect("the resolver is found"));
    }

    #[cfg(target_arch = "aarch64")]
    #[test]
    fn locates_the_devtools_sites_macho() {
        let Some((_memory, image)) = load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let (readiness, getter, resolver) = super::locate_arm64(&image).unwrap();
        assert!(readiness > image.base);
        assert!(getter > image.base);
        assert!(resolver > image.base);
        assert_ne!(readiness, getter);
        assert_ne!(resolver, getter);
    }
}
