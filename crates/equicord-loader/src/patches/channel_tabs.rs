use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::api::settings_model;
use crate::plugins::natives;
use crate::utils::arguments::{Abi, abi};
use crate::utils::flow::{self, Value};
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Callees, Image};

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

fn locate(image: &Image) -> Result<(usize, Vec<usize>), String> {
    let mut sites = Vec::new();
    let sysv = matches!(abi(image), Ok(Abi::SysV));
    for suffix in image.find(b"-desktop-channel-tabs") {
        for name in image.pointer_refs(suffix - 7) {
            let descriptor = name - 16;
            let Some(variants) = image.read_uint(descriptor, 8) else {
                continue;
            };
            if image.read_uint(name + 8, 8) != Some(28)
                || image.read_uint(descriptor + 8, 8) != Some(3)
                || image.read(variants, 6) != Some(&[0, 0, 1, 0, 1, 1])
            {
                continue;
            }
            for reference in image.lea_refs(descriptor) {
                let Some((start, end)) = image.function_bounds(reference) else {
                    continue;
                };
                let calls = image.branches_of(start, Callees::DIRECT_AND_SLOT_CALLS);
                flow::walk::<()>(image, start, end, |insn, state| {
                    if let Some(&(_, target)) = calls.iter().find(|&&(at, _)| at == insn.at)
                        && (!sysv || state.argument(3) == Value::Constant(0))
                        && state.argument(1) == Value::Address(descriptor)
                        && matches!(state.argument(2), Value::Stack(_))
                    {
                        sites.push((insn.at, target));
                    }
                    ControlFlow::Continue(())
                });
            }
        }
    }
    let &(_, reader) = sites.first().ok_or("no channel tab experiment reads")?;
    sites.sort_unstable();
    sites.dedup();
    if sites.len() != 5 || sites.iter().any(|&(_, target)| target != reader) {
        return Err(format!(
            "expected five reads of the channel tab experiment, found {}",
            sites.len()
        ));
    }
    Ok((reader, sites.into_iter().map(|(site, _)| site).collect()))
}

#[unsafe(naked)]
unsafe extern "C" fn enabled() {
    #[cfg(all(windows, target_arch = "x86_64"))]
    core::arch::naked_asm!(
        "sub rsp, 40",
        "call qword ptr [rip + {original}]",
        "add rsp, 40",
        "mov eax, 1",
        "mov edx, 1",
        "ret",
        original = sym ORIGINAL,
    );
    #[cfg(all(not(windows), target_arch = "x86_64"))]
    core::arch::naked_asm!(
        "sub rsp, 8",
        "call qword ptr [rip + {original}]",
        "add rsp, 8",
        "mov eax, 1",
        "ret",
        original = sym ORIGINAL,
    );
    #[cfg(all(target_arch = "aarch64", target_os = "macos"))]
    core::arch::naked_asm!(
        "stp x29, x30, [sp, #-16]!",
        "adrp x16, {original}@PAGE",
        "add x16, x16, {original}@PAGEOFF",
        "ldr x16, [x16]",
        "blr x16",
        "mov x0, #1",
        "mov x1, #1",
        "ldp x29, x30, [sp], #16",
        "ret",
        original = sym ORIGINAL,
    );
}

pub fn install(image: &Image) -> String {
    if !settings_model::get_or("plugins.ChannelTabs.enabled", false) {
        return "ChannelTabs: off".into();
    }
    let (reader, sites) = match locate(image) {
        Ok(found) => found,
        Err(error) => return format!("ChannelTabs: {error}"),
    };
    ORIGINAL.store(reader, Ordering::Release);
    for site in sites {
        if let Err(err) = replace_direct_call(image, site, reader, enabled as *const () as usize, || Ok(())) {
            return format!("ChannelTabs: {err}");
        }
    }
    natives::register("hasNativeChannelTabs", |_| Ok(serde_json::Value::Bool(true)));
    "ChannelTabs: native tab bar enabled".into()
}

#[cfg(test)]
mod tests {
    use crate::utils::pins::Pins;

    #[test]
    fn locates_channel_tabs() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let (reader, sites) = super::locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "channel_tabs");
            pins.address("experiment", reader);
            pins.addresses("read", sites);
        }
    }
}
