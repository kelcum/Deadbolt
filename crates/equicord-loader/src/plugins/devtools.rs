// Discord staff-gates devtools. On Ctrl+Shift+I we flip the real devtools flag
// (bit 0 of byte 5 of the settings record) so its own close and pop-out controls
// keep working. The code sites are found from the DISCORD_DESKTOP_DEVTOOLS_OPEN
// string and the devtools.rs column 17 panic Locations.

use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use iced_x86::{Code, Decoder, DecoderOptions, Mnemonic, OpKind, Register};

use crate::plugins::{Dev, Plugin};
use crate::utils::hook::Hook;
use crate::utils::image::{choose, Image, Survivors};

pub static PLUGIN: Plugin = define_plugin! {
    name: "DevTools",
    description: "Toggle Phoenix's developer tools with Ctrl+Shift+I.",
    authors: &[Dev { name: "thororen", id: 848339671629299742 }],
    tags: &["Developers"],
    enabled_by_default: true,
    restart_needed: true,
};

#[link(name = "kernel32")]
extern "system" {
    fn SetEnvironmentVariableW(name: *const u16, value: *const u16) -> i32;
    fn GetCurrentProcessId() -> u32;
}

#[link(name = "user32")]
extern "system" {
    fn GetAsyncKeyState(key: i32) -> i16;
    fn GetForegroundWindow() -> *mut c_void;
    fn GetWindowThreadProcessId(wnd: *mut c_void, pid: *mut u32) -> u32;
}

static PENDING: AtomicBool = AtomicBool::new(false);
static BITS_TRAMP: AtomicUsize = AtomicUsize::new(0);
static RESOLVE: AtomicUsize = AtomicUsize::new(0);

extern "system" fn bitfield_detour(settings: *mut c_void) -> u64 {
    if PENDING.swap(false, Ordering::Relaxed) {
        let resolve: extern "system" fn(*mut c_void) -> *mut u8 =
            unsafe { std::mem::transmute(RESOLVE.load(Ordering::Relaxed)) };
        let record = resolve(settings);
        if !record.is_null() {
            // SAFETY: byte 5 of the settings record holds the devtools flag in bit 0;
            // the resolver returned a valid record, so the field is mapped.
            unsafe { *record.add(5) ^= 1 };
        }
    }
    let orig: extern "system" fn(*mut c_void) -> u64 =
        unsafe { std::mem::transmute(BITS_TRAMP.load(Ordering::Relaxed)) };
    orig(settings)
}

fn foreground_is_ours() -> bool {
    let mut pid = 0u32;
    // SAFETY: GetForegroundWindow may return null; GetWindowThreadProcessId tolerates it.
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
        pid == GetCurrentProcessId()
    }
}

// (render-gate je, bitfield getter, popout jne sites, record resolver)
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

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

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
}
