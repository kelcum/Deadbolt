use iced_x86::{Code, Instruction, Mnemonic, OpKind, Register};

use crate::utils::arguments::{self, Abi, Holding};
use crate::utils::arm64::{self, Ins};
use crate::utils::image::{unique, Arch, Image};

const PARSES: &[u8] = b"built-in theme file parses";
const GENERATED: &[u8] = b"\"generated\": \"mana-gpui/tools/gen_tokens.py; do not edit\"";
const UPDATE_FILE: &[u8] = b"mana-gpui/src/theme.rs";
const UPDATE_COLUMN: u32 = 13;
const BLOB_LEAD: usize = 1024;
const BLOB_MOST: usize = 4 << 20;
const CALL_MUT_SLOT: usize = 0x20;
const SMALL_FUNCTION: usize = 0x80;
const CURRENT_SPAN: usize = 0x400;
pub const GLOBAL_SPAN: usize = 0xc0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blob {
    pub at: usize,
    pub len: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Table {
    pub at: usize,
    pub stride: usize,
    pub colors_offset: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Current {
    pub global: usize,
    pub id_offset: usize,
    pub gradient_offset: usize,
    pub no_gradient: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Located {
    pub blob: Blob,
    pub getter: usize,
    pub table: Table,
    pub set_theme: usize,
    pub current: Current,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Init(String),
    Blob(String),
    BlobUnreadable(usize),
    BlobNotJson(usize),
    Wrapper(String),
    Getter(String),
    TableStatic(usize),
    Stride(String),
    Colors(String),
    SetTheme(String),
    Signature(&'static str),
    Current(&'static str),
    GlobalOutside(i64),
    NotX64,
}

impl Refusal {
    pub fn describe(&self) -> String {
        match self {
            Refusal::Init(why) => format!("the built-in theme loader: {why}"),
            Refusal::Blob(why) => format!("the built-in theme file: {why}"),
            Refusal::BlobUnreadable(at) => format!("the built-in theme file at {at:#x} is outside the image"),
            Refusal::BlobNotJson(at) => format!("the built-in theme file at {at:#x} does not parse as JSON"),
            Refusal::Wrapper(why) => format!("the theme table's init wrapper: {why}"),
            Refusal::Getter(why) => format!("the theme getter: {why}"),
            Refusal::TableStatic(at) => format!("the theme getter at {at:#x} hands no table to its init wrapper"),
            Refusal::Stride(why) => format!("the theme table stride: {why}"),
            Refusal::Colors(why) => format!("the colors getter: {why}"),
            Refusal::SetTheme(why) => format!("set theme: {why}"),
            Refusal::Signature(why) => format!("set theme does not have the signature Equicord calls: {why}"),
            Refusal::Current(why) => format!("the current theme reader: {why}"),
            Refusal::GlobalOutside(at) => {
                let at = match u64::try_from(*at) {
                    Ok(at) => format!("{at:#x}"),
                    Err(_) => format!("-{:#x}", at.unsigned_abs()),
                };
                format!("the current theme reader: the update reads byte {at} of the theme global, outside its {GLOBAL_SPAN:#x} bytes")
            }
            Refusal::NotX64 => "reading the current theme is only written for x86-64".to_owned(),
        }
    }
}

fn registers(abi: Abi) -> [Register; 3] {
    match abi {
        Abi::Win64 => [Register::RCX, Register::RDX, Register::R8],
        Abi::SysV => [Register::RDI, Register::RSI, Register::RDX],
    }
}

fn target(image: &Image, ins: &Instruction) -> Option<usize> {
    if !matches!(ins.mnemonic(), Mnemonic::Call | Mnemonic::Jmp) {
        return None;
    }
    match ins.op0_kind() {
        OpKind::NearBranch64 => Some(ins.near_branch_target() as usize),
        OpKind::Memory if ins.is_ip_rel_memory_operand() => image.read_usize(ins.ip_rel_memory_address() as usize),
        _ => None,
    }
}

fn decode(image: &Image, (start, end): (usize, usize)) -> Vec<Instruction> {
    image.instructions(start, end - start).unwrap_or_default()
}

fn words(image: &Image, (start, end): (usize, usize)) -> Vec<(usize, Ins)> {
    image
        .read(start, end - start)
        .map(|bytes| {
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .map(|(at, word)| (start + at * 4, arm64::decode(u32::from_le_bytes(*word), start + at * 4)))
                .collect()
        })
        .unwrap_or_default()
}

pub fn init(image: &Image) -> Result<(usize, usize), Refusal> {
    let found = image
        .string_refs(PARSES)
        .into_iter()
        .filter_map(|site| image.function_bounds(site))
        .collect();
    unique(found, "function that expects it to parse").map_err(Refusal::Init)
}

fn readable(image: &Image, at: usize, most: usize) -> usize {
    let (mut low, mut high) = (0, most);
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        if image.read(at, middle).is_some() {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    low
}

pub fn blob(image: &Image, (start, end): (usize, usize)) -> Result<Blob, Refusal> {
    let mut found = Vec::new();
    for hit in image.find(GENERATED) {
        let from = hit.saturating_sub(BLOB_LEAD);
        let Some(lead) = image.read(from, hit - from) else {
            continue;
        };
        for brace in memchr::memchr_iter(b'{', lead).map(|at| from + at) {
            if image.lea_refs(brace).iter().any(|site| (start..end).contains(site)) {
                found.push(brace);
            }
        }
    }
    let at = unique(found, "text the loader reads").map_err(Refusal::Blob)?;
    let bytes = image
        .read(at, readable(image, at, BLOB_MOST))
        .ok_or(Refusal::BlobUnreadable(at))?;
    let mut values = serde_json::Deserializer::from_slice(bytes).into_iter::<serde_json::Value>();
    match values.next() {
        Some(Ok(_)) => Ok(Blob {
            at,
            len: values.byte_offset(),
        }),
        _ => Err(Refusal::BlobNotJson(at)),
    }
}

pub fn getter(image: &Image, init: usize) -> Result<(usize, (usize, usize)), Refusal> {
    let wrappers = image
        .pointer_refs(init)
        .into_iter()
        .filter_map(|slot| slot.checked_sub(CALL_MUT_SLOT))
        .flat_map(|vtable| image.lea_refs(vtable))
        .filter_map(|site| image.function_start(site))
        .collect();
    let wrapper = unique(wrappers, "function that leas the init closure's vtable").map_err(Refusal::Wrapper)?;
    let getters = image
        .callers(wrapper)
        .into_iter()
        .filter_map(|site| image.function_bounds(site))
        .collect();
    let getter = unique(getters, "caller of the init wrapper").map_err(Refusal::Getter)?;
    Ok((wrapper, getter))
}

pub fn table(image: &Image, getter: (usize, usize), wrapper: usize) -> Result<(usize, usize), Refusal> {
    match image.arch {
        Arch::X64 => {
            let abi = arguments::abi(image).map_err(|_| Refusal::NotX64)?;
            let code = decode(image, getter);
            let call = code
                .iter()
                .position(|ins| ins.mnemonic() == Mnemonic::Call && target(image, ins) == Some(wrapper))
                .ok_or(Refusal::TableStatic(getter.0))?;
            let at = code[..call]
                .iter()
                .rev()
                .find(|ins| ins.code() == Code::Lea_r64_m && ins.op0_register() == registers(abi)[0])
                .filter(|ins| ins.is_ip_rel_memory_operand())
                .map(|ins| ins.ip_rel_memory_address() as usize)
                .ok_or(Refusal::TableStatic(getter.0))?;
            let strides = code
                .iter()
                .filter(|ins| matches!(ins.code(), Code::Imul_r64_rm64_imm32 | Code::Imul_r64_rm64_imm8))
                .map(|ins| ins.immediate(2) as usize)
                .collect();
            Ok((at, unique(strides, "multiply in the getter").map_err(Refusal::Stride)?))
        }
        Arch::Arm64 => {
            let code = words(image, getter);
            let call = code
                .iter()
                .position(|&(_, ins)| ins == Ins::Bl(wrapper))
                .ok_or(Refusal::TableStatic(getter.0))?;
            let before = &code[..call];
            let at = before
                .iter()
                .rposition(|&(_, ins)| {
                    matches!(
                        ins,
                        Ins::Add {
                            rd: 0,
                            rn: 0,
                            flags: false,
                            ..
                        }
                    )
                })
                .and_then(|add| {
                    let (_, Ins::Add { imm, .. }) = before[add] else {
                        return None;
                    };
                    before[..add].iter().rev().find_map(|&(_, ins)| match ins {
                        Ins::Adrp { rd: 0, page } => Some(page.wrapping_add(imm as usize)),
                        _ => None,
                    })
                })
                .ok_or(Refusal::TableStatic(getter.0))?;
            let strides = code
                .iter()
                .filter_map(|&(_, ins)| match ins {
                    Ins::Mov { imm, .. } if imm >= 0x100 => Some(imm as usize),
                    _ => None,
                })
                .collect();
            Ok((
                at,
                unique(strides, "move of a wide constant in the getter").map_err(Refusal::Stride)?,
            ))
        }
    }
}

pub fn colors(image: &Image, getter: usize) -> Result<usize, Refusal> {
    let mut found = Vec::new();
    for site in image.callers(getter) {
        let Some((start, end)) = image.function_bounds(site) else {
            continue;
        };
        if end - start > SMALL_FUNCTION {
            continue;
        }
        let offset = match image.arch {
            Arch::X64 => {
                let code = decode(image, (site, end));
                match code.as_slice() {
                    [call, add, rest @ ..]
                        if target(image, call) == Some(getter)
                            && matches!(add.code(), Code::Add_rm64_imm8 | Code::Add_rm64_imm32)
                            && add.op0_kind() == OpKind::Register
                            && add.op0_register() == Register::RAX
                            && rest.iter().take(3).any(|ins| ins.mnemonic() == Mnemonic::Ret) =>
                    {
                        usize::try_from(add.immediate(1) as i64)
                            .ok()
                            .filter(|&offset| offset > 0)
                    }
                    _ => None,
                }
            }
            Arch::Arm64 => match words(image, (site, end)).as_slice() {
                [_, (
                    _,
                    Ins::Add {
                        rd: 0,
                        rn: 0,
                        imm,
                        flags: false,
                    },
                ), rest @ ..]
                    if *imm > 0 && rest.iter().take(3).any(|&(_, ins)| ins == Ins::Ret) =>
                {
                    Some(*imm as usize)
                }
                _ => None,
            },
        };
        found.extend(offset);
    }
    unique(found, "offset a small caller adds to the getter's answer").map_err(Refusal::Colors)
}

fn tail(image: &Image, (start, end): (usize, usize)) -> Option<usize> {
    match image.arch {
        Arch::X64 => decode(image, (start, end))
            .iter()
            .rev()
            .find(|ins| !matches!(ins.mnemonic(), Mnemonic::Int3 | Mnemonic::Nop | Mnemonic::INVALID))
            .filter(|ins| ins.mnemonic() == Mnemonic::Jmp)
            .and_then(|ins| target(image, ins)),
        Arch::Arm64 => words(image, (start, end)).iter().rev().find_map(|&(_, ins)| match ins {
            Ins::B(to) if !(start..end).contains(&to) => Some(to),
            _ => None,
        }),
    }
}

pub fn set_theme(image: &Image, getter: usize) -> Result<(usize, usize), Refusal> {
    let updates: Vec<usize> = image
        .functions_at_column(UPDATE_FILE, UPDATE_COLUMN)
        .into_iter()
        .map(|(start, _)| start)
        .collect();
    let found = image
        .callers(getter)
        .into_iter()
        .filter_map(|site| image.function_bounds(site))
        .filter(|&(start, end)| end - start <= SMALL_FUNCTION)
        .filter_map(|bounds| Some((bounds, tail(image, bounds).filter(|target| updates.contains(target))?)))
        .collect();
    let (bounds, update) =
        unique(found, "small caller of the getter that ends in a theme update").map_err(Refusal::SetTheme)?;
    signature(image, bounds, getter, update)?;
    Ok((bounds.0, update))
}

fn signature(image: &Image, bounds: (usize, usize), getter: usize, update: usize) -> Result<(), Refusal> {
    match image.arch {
        Arch::X64 => {
            let abi = arguments::abi(image).map_err(|_| Refusal::NotX64)?;
            signature_x64(&decode(image, bounds), abi, getter, update, |ins| target(image, ins))
        }
        Arch::Arm64 => {
            let code = words(image, bounds);
            let call = code
                .iter()
                .position(|&(_, ins)| ins == Ins::Bl(getter))
                .ok_or(Refusal::Signature("no call to the getter"))?;
            let writes_first = code[..call].iter().any(|&(_, ins)| match ins {
                Ins::Adrp { rd, .. }
                | Ins::Adr { rd, .. }
                | Ins::Add { rd, .. }
                | Ins::Mov { rd, .. }
                | Ins::Movk { rd, .. }
                | Ins::And { rd, .. } => rd == 0,
                Ins::Load { rt, .. } => rt == 0,
                _ => false,
            });
            if writes_first {
                return Err(Refusal::Signature("the id is not handed on to the getter"));
            }
            let after = &code[call + 1..];
            let branch = after
                .iter()
                .position(|&(_, ins)| ins == Ins::B(update))
                .ok_or(Refusal::Signature("no tail branch to the update"))?;
            if after[..branch].iter().any(|&(_, ins)| matches!(ins, Ins::Bl(_))) {
                return Err(Refusal::Signature("the update is not reached straight from the getter"));
            }
            Ok(())
        }
    }
}

fn signature_x64(
    code: &[Instruction],
    abi: Abi,
    getter: usize,
    update: usize,
    target: impl Fn(&Instruction) -> Option<usize>,
) -> Result<(), Refusal> {
    let [first, second, third] = registers(abi);
    let (mut id, mut cx) = (Holding::new(first, abi), Holding::new(second, abi));
    let mut theme: Option<Holding> = None;
    let mut zeroed = false;
    for ins in code {
        if ins.mnemonic() == Mnemonic::Call && target(ins) == Some(getter) {
            if !id.holds(first) {
                return Err(Refusal::Signature("the id is not handed on to the getter"));
            }
            cx.step(ins);
            theme = Some(Holding::new(Register::RAX, abi));
            zeroed = false;
            continue;
        }
        if ins.mnemonic() == Mnemonic::Jmp && target(ins) == Some(update) {
            let theme = theme.ok_or(Refusal::Signature("the update runs before the getter"))?;
            if !cx.holds(first) {
                return Err(Refusal::Signature("the context is not the update's first argument"));
            }
            if !zeroed {
                return Err(Refusal::Signature("the update's second argument is not zero"));
            }
            if !theme.holds(third) {
                return Err(Refusal::Signature(
                    "the getter's answer is not the update's third argument",
                ));
            }
            return Ok(());
        }
        let zeroes = ins.mnemonic() == Mnemonic::Xor
            && ins.op0_kind() == OpKind::Register
            && ins.op1_kind() == OpKind::Register
            && ins.op0_register() == ins.op1_register()
            && ins.op0_register().full_register() == second.full_register();
        zeroed = zeroes || (zeroed && !writes(ins, second));
        id.step(ins);
        cx.step(ins);
        if let Some(theme) = theme.as_mut() {
            theme.step(ins);
        }
    }
    Err(Refusal::Signature("no tail jump to the update"))
}

fn writes(ins: &Instruction, register: Register) -> bool {
    let mut info = iced_x86::InstructionInfoFactory::new();
    info.info(ins).used_registers().iter().any(|used| {
        used.register().full_register() == register.full_register()
            && matches!(
                used.access(),
                iced_x86::OpAccess::Write
                    | iced_x86::OpAccess::CondWrite
                    | iced_x86::OpAccess::ReadWrite
                    | iced_x86::OpAccess::ReadCondWrite
            )
    })
}

fn byte_field(ins: &Instruction) -> Option<(i64, Register)> {
    let offset = ins.memory_displacement64() as i64;
    (ins.code() == Code::Movzx_r32_rm8
        && ins.op1_kind() == OpKind::Memory
        && ins.memory_index() == Register::None
        && ins.memory_base() == Register::RAX)
        .then_some((offset, ins.op0_register()))
}

fn global_fields(code: &[Instruction]) -> Result<Vec<(usize, Register, Option<u8>)>, i64> {
    let mut valid = true;
    let mut reached = std::collections::HashSet::new();
    let mut found = Vec::new();
    for (at, ins) in code.iter().enumerate() {
        valid |= reached.contains(&ins.ip());
        if !valid {
            continue;
        }
        if let Some((displacement, register)) = byte_field(ins) {
            let offset = usize::try_from(displacement)
                .ok()
                .filter(|&offset| offset < GLOBAL_SPAN)
                .ok_or(displacement)?;
            let compared = code.get(at + 1).filter(|cmp| {
                cmp.code() == Code::Cmp_rm8_imm8
                    && cmp.op0_kind() == OpKind::Register
                    && cmp.op0_register().full_register() == register.full_register()
            });
            found.push((offset, register, compared.map(Instruction::immediate8)));
        }
        if matches!(ins.op0_kind(), OpKind::NearBranch64) && ins.mnemonic() != Mnemonic::Call {
            reached.insert(ins.near_branch_target());
        }
        if ins.mnemonic() == Mnemonic::Call || writes(ins, Register::RAX) {
            valid = false;
        }
        if matches!(ins.mnemonic(), Mnemonic::Jmp | Mnemonic::Ret) {
            valid = false;
        }
    }
    Ok(found)
}

pub fn current(image: &Image, update: usize) -> Result<Current, Refusal> {
    let abi = match image.arch {
        Arch::X64 => arguments::abi(image).map_err(|_| Refusal::NotX64)?,
        Arch::Arm64 => return Err(Refusal::NotX64),
    };
    let first = registers(abi)[0];
    let end = image
        .function_bounds(update)
        .map_or(update + CURRENT_SPAN, |(_, end)| end.min(update + CURRENT_SPAN));
    let code = decode(image, (update, end));
    let mut cx = Holding::new(first, abi);
    for (at, ins) in code.iter().enumerate() {
        let tested = || {
            code[at + 1..].iter().take(3).any(|next| {
                next.mnemonic() == Mnemonic::Test
                    && next.op0_kind() == OpKind::Register
                    && next.op0_register() == Register::RAX
                    && next.op1_register() == Register::RAX
            })
        };
        let global = (ins.mnemonic() == Mnemonic::Call && cx.holds(first) && tested())
            .then(|| target(image, ins))
            .flatten();
        let Some(global) = global else {
            cx.step(ins);
            continue;
        };
        let (mut id, mut gradient) = (None, None);
        for (offset, _, compared) in global_fields(&code[at + 1..]).map_err(Refusal::GlobalOutside)? {
            match compared {
                Some(value) if gradient.is_none() => gradient = Some((offset, value)),
                None if id.is_none() => id = Some(offset),
                _ => {}
            }
        }
        let id = id.ok_or(Refusal::Current("no theme id is read from the theme global"))?;
        let (gradient, no_gradient) =
            gradient.ok_or(Refusal::Current("no gradient state is read from the theme global"))?;
        return Ok(Current {
            global,
            id_offset: id,
            gradient_offset: gradient,
            no_gradient,
        });
    }
    Err(Refusal::Current("the update reads no theme global from its context"))
}

pub fn locate(image: &Image) -> Result<Located, Refusal> {
    let init = init(image)?;
    let blob = blob(image, init)?;
    let (wrapper, getter) = getter(image, init.0)?;
    let (at, stride) = table(image, getter, wrapper)?;
    let colors = colors(image, getter.0)?;
    let (set_theme, update) = set_theme(image, getter.0)?;
    let current = current(image, update)?;
    Ok(Located {
        blob,
        getter: getter.0,
        table: Table {
            at,
            stride,
            colors_offset: colors,
        },
        set_theme,
        current,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patches::themes::table::{parse_mana, Base};
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Byte, Count, Id, Offset, Pins, Size};

    fn fnv(bytes: &[u8]) -> usize {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        }) as usize
    }

    fn named<T>(variable: &str, found: Result<T, Refusal>) -> T {
        found.unwrap_or_else(|refusal| panic!("{variable}: {}", refusal.describe()))
    }

    fn set_theme_body(zero_after_the_call: bool) -> Vec<Instruction> {
        let mut bytes = vec![0x48, 0x89, 0xd6];
        let zero = [0x31, 0xd2];
        if !zero_after_the_call {
            bytes.extend(zero);
        }
        let call = 0x1000 + bytes.len() as i64 + 5;
        bytes.push(0xe8);
        bytes.extend(((0x2000 - call) as i32).to_le_bytes());
        bytes.extend([0x48, 0x89, 0xf1]);
        if zero_after_the_call {
            bytes.extend(zero);
        }
        bytes.extend([0x49, 0x89, 0xc0]);
        let jump = 0x1000 + bytes.len() as i64 + 5;
        bytes.push(0xe9);
        bytes.extend(((0x3000 - jump) as i32).to_le_bytes());
        crate::utils::image::testing::decoded(0x1000, &bytes)
    }

    #[test]
    fn a_zeroed_second_argument_does_not_survive_the_getter_call() {
        let near = |ins: &Instruction| Some(ins.near_branch_target() as usize);
        assert_eq!(
            signature_x64(&set_theme_body(false), Abi::Win64, 0x2000, 0x3000, near),
            Err(Refusal::Signature("the update's second argument is not zero"))
        );
        assert_eq!(
            signature_x64(&set_theme_body(true), Abi::Win64, 0x2000, 0x3000, near),
            Ok(())
        );
    }

    #[test]
    fn a_global_field_must_sit_after_rax_at_a_small_offset() {
        let decoded = |bytes: &[u8]| crate::utils::image::testing::decoded(0, bytes)[0];
        assert_eq!(
            byte_field(&decoded(&[0x0f, 0xb6, 0x50, 0xf8])),
            Some((-8, Register::EDX))
        );
        assert_eq!(
            byte_field(&decoded(&[0x0f, 0xb6, 0x90, 0xb8, 0, 0, 0])),
            Some((0xb8, Register::EDX))
        );
        assert_eq!(
            byte_field(&decoded(&[0x0f, 0xb6, 0x90, 0xbf, 0, 0, 0])),
            Some((0xbf, Register::EDX))
        );
        assert_eq!(
            byte_field(&decoded(&[0x0f, 0xb6, 0x90, 0xc8, 0, 0, 0])),
            Some((0xc8, Register::EDX))
        );
    }

    #[test]
    fn a_global_byte_past_the_span_refuses_instead_of_falling_back_to_the_next_compare() {
        let code = crate::utils::image::testing::decoded(
            0x100,
            &[
                0x0f, 0xb6, 0x90, 0xc8, 0, 0, 0, 0x80, 0xfa, 0x02, 0x0f, 0xb6, 0x88, 0xa0, 0, 0, 0, 0x80, 0xf9, 0x02,
            ],
        );
        assert_eq!(global_fields(&code), Err(0xc8));
        assert_eq!(
            Refusal::GlobalOutside(0xc8).describe(),
            "the current theme reader: the update reads byte 0xc8 of the theme global, outside its 0xc0 bytes"
        );
    }

    #[test]
    fn a_global_byte_before_the_global_refuses_instead_of_being_skipped() {
        let code =
            crate::utils::image::testing::decoded(0x100, &[0x0f, 0xb6, 0x50, 0xf8, 0x0f, 0xb6, 0x90, 0xb8, 0, 0, 0]);
        assert_eq!(global_fields(&code), Err(-8));
        assert_eq!(
            Refusal::GlobalOutside(-8).describe(),
            "the current theme reader: the update reads byte -0x8 of the theme global, outside its 0xc0 bytes"
        );
    }

    #[test]
    fn global_fields_stop_where_rax_is_overwritten_and_resume_at_a_branch_target() {
        let code = crate::utils::image::testing::decoded(
            0x100,
            &[
                0x0f, 0xb6, 0x90, 0xb8, 0, 0, 0, 0x75, 0x08, 0x48, 0x83, 0xc0, 0x30, 0x0f, 0xb6, 0x48, 0x10, 0x0f,
                0xb6, 0x88, 0xa0, 0, 0, 0, 0x80, 0xf9, 0x02,
            ],
        );
        assert_eq!(
            global_fields(&code),
            Ok(vec![(0xb8, Register::EDX, None), (0xa0, Register::ECX, Some(2))])
        );
    }

    #[test]
    fn locates_the_theme_table_and_set_theme() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let init = named(variable, init(&image));
            let blob = named(variable, blob(&image, init));
            let text = image.read(blob.at, blob.len).unwrap();
            assert!(text.starts_with(b"{"), "{variable}");
            let json: serde_json::Value = serde_json::from_slice(text).unwrap();
            let (tokens, colors) =
                parse_mana(&json).unwrap_or_else(|refusal| panic!("{variable}: {}", refusal.describe()));
            let (wrapper, getter) = named(variable, getter(&image, init.0));
            let (at, stride) = named(variable, table(&image, getter, wrapper));
            let colors_at = named(variable, super::colors(&image, getter.0));
            assert!(
                colors_at + tokens.len() * 4 <= stride,
                "{variable}: the colors overrun one theme"
            );
            assert!(
                image.read(at, stride * Base::ALL.len()).is_some(),
                "{variable}: the table is outside the image"
            );
            let (set_theme, update) = named(variable, set_theme(&image, getter.0));
            let low = tokens
                .find("background-base-low")
                .expect("background-base-low is a token");
            assert_ne!(colors.get(Base::Dark, low), colors.get(Base::Light, low), "{variable}");

            let mut pins = Pins::open(&image, "themes");
            pins.address("loader", init.0);
            pins.address("json", blob.at);
            pins.pin("json_size", Size(blob.len));
            pins.pin("json_hash", Id(fnv(text)));
            pins.pin("tokens", Count(tokens.len()));
            pins.address("getter", getter.0);
            pins.address("table", at);
            pins.pin("theme_size", Size(stride));
            pins.pin("colors_offset", Offset(colors_at));
            pins.address("set_theme", set_theme);
            pins.address("update", update);
            match image.arch {
                Arch::X64 => {
                    let current = named(variable, current(&image, update));
                    pins.address("global", current.global);
                    pins.pin("id_offset", Offset(current.id_offset));
                    pins.pin("gradient_offset", Offset(current.gradient_offset));
                    pins.pin("no_gradient", Byte(current.no_gradient));
                }
                Arch::Arm64 => assert_eq!(current(&image, update), Err(Refusal::NotX64), "{variable}"),
            }
        }
    }

    #[test]
    fn the_whole_engine_locates_on_the_x64_images() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let located = locate(&image).unwrap_or_else(|refusal| panic!("{variable}: {}", refusal.describe()));
            assert_eq!(located.blob, blob(&image, init(&image).unwrap()).unwrap(), "{variable}");
        }
    }
}
