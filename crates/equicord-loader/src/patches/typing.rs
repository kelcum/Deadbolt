// Every typing indicator Phoenix sends starts in one function, which returns
// nothing. Returning early is the same exit its throttle takes. See docs/re/typing.md.

use std::cmp::Ordering as Compare;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use iced_x86::{Decoder, DecoderOptions, Mnemonic, OpKind, Register};
use serde_json::Value;

use crate::plugins::natives;
use crate::utils::hook::Hook;
use crate::utils::image::Image;

static SILENT: AtomicBool = AtomicBool::new(false);
static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);

type Entry = extern "C-unwind" fn(usize, usize, usize, usize, usize, usize);

extern "C-unwind" fn detour(handle: usize, arg1: usize, arg2: usize, arg3: usize, arg4: usize, arg5: usize) {
    if SILENT.load(Ordering::Relaxed) {
        return;
    }
    // SAFETY: set before the entry is patched.
    let original: Entry = unsafe { std::mem::transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    original(handle, arg1, arg2, arg3, arg4, arg5);
}

const ARGUMENTS: usize = 6;
const FIRST_STACK_ARGUMENT: i64 = 0x28;

#[derive(Debug, PartialEq, Eq)]
enum Refusal {
    NotUnique(usize),
    NoFunction(usize),
    Unreadable,
    UnknownFrame(usize),
    TooFewArguments(usize),
    TooManyArguments(usize),
}

impl Refusal {
    fn describe(&self) -> String {
        match self {
            Refusal::NotUnique(found) => format!("typing: entry not unique ({found} matches)"),
            Refusal::NoFunction(site) => format!("typing: no function around {site:#x}"),
            Refusal::Unreadable => "typing: entry code outside the image".to_owned(),
            Refusal::UnknownFrame(at) => format!("typing: entry stack frame not understood at {at:#x}"),
            Refusal::TooFewArguments(found) => {
                format!("typing: entry reads {found} arguments, fewer than the {ARGUMENTS} the detour forwards")
            }
            Refusal::TooManyArguments(found) => {
                format!("typing: entry reads {found} arguments, more than the {ARGUMENTS} the detour forwards")
            }
        }
    }
}

fn locate(image: &Image) -> Result<(usize, usize), Refusal> {
    let mut found = image
        .column_refs(b"ops/typing.rs", 14)
        .into_iter()
        .map(|site| image.function_bounds(site).ok_or(Refusal::NoFunction(site)))
        .collect::<Result<Vec<_>, _>>()?;
    found.sort_unstable();
    found.dedup();
    let [bounds] = found[..] else {
        return Err(Refusal::NotUnique(found.len()));
    };
    Ok(bounds)
}

fn arguments(code: &[u8], start: usize) -> Result<usize, Refusal> {
    let (mut frame, mut base, mut prologue, mut highest) = (0i64, None, true, 4usize);
    for ins in Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE) {
        let at = ins.ip() as usize;
        if ins.is_invalid() {
            return Err(Refusal::UnknownFrame(at));
        }
        let immediate = matches!(ins.op1_kind(), OpKind::Immediate8to64 | OpKind::Immediate32to64);
        let target = (ins.op0_kind() == OpKind::Register).then(|| ins.op0_register());
        match (ins.mnemonic(), target) {
            (Mnemonic::Push, Some(_)) if prologue => frame += 8,
            (Mnemonic::Sub, Some(Register::RSP)) if prologue && immediate => frame += ins.immediate(1) as i64,
            (Mnemonic::Lea, Some(Register::RBP))
                if prologue && ins.memory_base() == Register::RSP && ins.memory_index() == Register::None =>
            {
                base = Some(frame - ins.memory_displacement64() as i64);
                prologue = false;
            }
            (Mnemonic::Mov, Some(Register::RBP)) if prologue && ins.op1_register() == Register::RSP => {
                base = Some(frame);
                prologue = false;
            }
            (Mnemonic::Push | Mnemonic::Pushfq | Mnemonic::Enter, _) => return Err(Refusal::UnknownFrame(at)),
            (Mnemonic::Add | Mnemonic::Lea | Mnemonic::Pop, Some(Register::RSP)) => prologue = false,
            (_, Some(Register::RSP)) => return Err(Refusal::UnknownFrame(at)),
            _ => prologue = false,
        }
        if !(0..ins.op_count()).any(|operand| ins.op_kind(operand) == OpKind::Memory) {
            continue;
        }
        let below = match ins.memory_base() {
            Register::RSP => Some(frame),
            Register::RBP => base,
            _ => None,
        };
        let Some(below) = below else {
            continue;
        };
        if ins.memory_index() != Register::None {
            return Err(Refusal::UnknownFrame(at));
        }
        let top = ins.memory_displacement64() as i64 - below + ins.memory_size().size().max(1) as i64 - 1;
        if top >= FIRST_STACK_ARGUMENT {
            highest = highest.max(5 + ((top - FIRST_STACK_ARGUMENT) / 8) as usize);
        }
    }
    Ok(highest)
}

fn forwarded(code: &[u8], start: usize) -> Result<(), Refusal> {
    let found = arguments(code, start)?;
    match found.cmp(&ARGUMENTS) {
        Compare::Equal => Ok(()),
        Compare::Less => Err(Refusal::TooFewArguments(found)),
        Compare::Greater => Err(Refusal::TooManyArguments(found)),
    }
}

fn entry(image: &Image) -> Result<usize, Refusal> {
    let (start, end) = locate(image)?;
    forwarded(image.read(start, end - start).ok_or(Refusal::Unreadable)?, start)?;
    Ok(start)
}

pub fn install(image: &Image) -> String {
    let target = match entry(image) {
        Ok(target) => target,
        Err(refusal) => return refusal.describe(),
    };
    // SAFETY: target starts the function that spawns the ops/typing.rs column 14 task,
    // and the detour forwards every argument it takes.
    match unsafe { Hook::install(target, detour as *const () as usize, &TRAMPOLINE) } {
        Ok(_) => {
            natives::register("setSilentTyping", |args| {
                let enabled = args[0].as_bool().ok_or("expected a boolean")?;
                SILENT.store(enabled, Ordering::Relaxed);
                Ok(Value::Null)
            });
            format!("typing: hooked at {target:#x}")
        }
        Err(err) => format!("typing: hook failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::Refusal;
    use crate::utils::image::testing::load;

    const PROLOGUE: [u8; 11] = [0x55, 0x56, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x8D, 0x6C, 0x24, 0x20];
    const EPILOGUE: [u8; 7] = [0x48, 0x83, 0xC4, 0x28, 0x5E, 0x5D, 0xC3];

    fn entry_reading(body: &[u8]) -> Vec<u8> {
        [&PROLOGUE[..], body, &EPILOGUE[..]].concat()
    }

    #[test]
    fn accepts_an_entry_reading_six_arguments() {
        let code = entry_reading(&[0x0F, 0x10, 0x45, 0x40]);
        assert_eq!(super::arguments(&code, 0x1000), Ok(6));
        assert_eq!(super::forwarded(&code, 0x1000), Ok(()));
    }

    #[test]
    fn refuses_an_entry_reading_five_arguments() {
        let code = entry_reading(&[0x48, 0x8B, 0x4D, 0x40]);
        assert_eq!(super::forwarded(&code, 0x1000), Err(Refusal::TooFewArguments(5)));
    }

    #[test]
    fn refuses_an_entry_reading_seven_arguments() {
        let code = entry_reading(&[0x0F, 0x10, 0x45, 0x40, 0x48, 0x8B, 0x54, 0x24, 0x70]);
        assert_eq!(super::forwarded(&code, 0x1000), Err(Refusal::TooManyArguments(7)));
    }

    #[test]
    fn locates_the_entry() {
        for (variable, expected) in [("EQUICORD_TEST_PE", 0xabdbc80), ("EQUICORD_TEST_ELF", 0xbb84530)] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            assert_eq!(
                super::locate(&image).map(|(at, _)| at - image.base),
                Ok(expected),
                "{variable}"
            );
        }
    }

    #[test]
    fn the_entry_reads_six_arguments() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let (start, end) = super::locate(&image).unwrap();
        assert_eq!(super::arguments(image.read(start, end - start).unwrap(), start), Ok(6));
        assert_eq!(super::entry(&image).map(|at| at - image.base), Ok(0xabdbc80));
    }
}
