// Discord staff-gates devtools. On Ctrl+Shift+I we flip the real devtools flag
// (bit 0 of byte 5 of the settings record) so its own close and pop-out controls
// keep working. The code sites are found from the DISCORD_DESKTOP_DEVTOOLS_OPEN
// string and the devtools.rs column 17 panic Locations.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use iced_x86::{Code, Mnemonic, OpKind, Register};

use crate::plugins::{Dev, Plugin};
use crate::utils::hook::{Hook, Trampoline};
use crate::utils::image::{choose, unique, Image, Survivors};
use crate::utils::sys;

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
}

static PENDING: AtomicBool = AtomicBool::new(false);
static BITS_TRAMP: Trampoline<extern "system" fn(*mut c_void) -> u64> = Trampoline::new();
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
    // SAFETY: set before the entry is patched.
    let orig = unsafe { BITS_TRAMP.original() };
    orig(settings)
}

struct Sites {
    render_je: usize,
    getter: usize,
    popout: Vec<usize>,
    resolver: Option<usize>,
}

fn locate(image: &Image) -> Result<Sites, String> {
    let refs: Vec<usize> = image.string_refs(b"DISCORD_DESKTOP_DEVTOOLS_OPEN");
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
            let Some((from, to)) = image.function_at(render) else {
                continue;
            };
            for pair in image.calls_in(from, to).windows(2) {
                if pair[1].1 != getter {
                    continue;
                }
                let Some(mut decoder) = image.decoder(pair[0].0, 0x20) else {
                    continue;
                };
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
        let (je, readiness) = unique(chain, "render gate")?;
        Ok((je, readiness, calls))
    })
    .named("devtools: popout fn")?;

    let mut popout = Vec::new();
    for &(call, _) in calls.iter().filter(|&&(_, target)| target == readiness) {
        let mut code = image
            .decoder(call, 0x20)
            .into_iter()
            .flatten()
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
            image
                .decoder(call, 0x20)
                .and_then(|code| code.into_iter().nth(1))
                .is_some_and(|test| {
                    test.mnemonic() == Mnemonic::Test
                        && test.op0_register() == Register::RAX
                        && test.op1_register() == Register::RAX
                })
        })
        .map(|(_, target)| target);
    Ok(Sites {
        render_je: je,
        getter,
        popout,
        resolver,
    })
}

pub fn enable(image: &Image) -> String {
    let name = sys::wide("DISCORD_DESKTOP_DEVTOOLS_OPEN");
    let one = sys::wide("1");
    // SAFETY: two null-terminated UTF-16 strings.
    unsafe { SetEnvironmentVariableW(name.as_ptr(), one.as_ptr()) };

    let sites = match locate(image) {
        Ok(found) => found,
        Err(error) => return error,
    };

    let mut status = String::from("devtools: Ctrl+Shift+I toggles devtools");

    if image
        .decoder(sites.render_je, 2)
        .is_some_and(|mut code| code.decode().code() == Code::Je_rel8_64)
    {
        // SAFETY: replacing the readiness je rel8 with two NOPs in the image's code.
        if !unsafe { image.write(sites.render_je, &[0x90, 0x90]) } {
            status.push_str("; render je could not be written");
        }
    } else {
        status.push_str("; render je guard mismatch, left unpatched");
    }

    // Popout teardown branch: the readiness `jne` skips the window close when the
    // staff gate passes. Flip it to jmp.
    match sites.popout.as_slice() {
        [jne] => {
            let jne = *jne;
            if image
                .decoder(jne, 2)
                .is_some_and(|mut code| code.decode().code() == Code::Jne_rel8_64)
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

    let Some(resolver) = sites.resolver else {
        return format!("{status}; record resolver not found, getter left unhooked");
    };
    RESOLVE.store(resolver, Ordering::Relaxed);

    // SAFETY: a wrapper over the settings getter; the detour matches its ABI.
    if let Err(err) = unsafe { Hook::install(sites.getter, &BITS_TRAMP, bitfield_detour) } {
        return format!("{status}; getter hook failed: {err}");
    }

    sys::on_hotkey(0x49, &[0x11, 0x10], &[], |_| {
        if PLUGIN.enabled() {
            PENDING.store(true, Ordering::Relaxed);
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
        let sites = super::locate(&image).unwrap();
        let mut pins = Pins::open(&image, "devtools");
        pins.address("render_branch", sites.render_je);
        pins.address("getter", sites.getter);
        pins.addresses("popout", sites.popout);
        pins.address("resolver", sites.resolver.expect("the resolver is found"));
    }
}
