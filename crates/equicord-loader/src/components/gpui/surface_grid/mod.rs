mod runtime;
mod storage;
pub(super) mod template;
pub(super) use runtime::{enter_layout, install, remember};

use std::collections::{BTreeMap, BTreeSet};

use iced_x86::{FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess, OpKind, Register};

use super::{locate, surface_resolver::x64_function};
use crate::utils::{
    arm64::Ins,
    image::{self, Image, Survivors},
};

const LAYOUT_ERROR: &[u8] = b"we should avoid taffy layout errors by construction if possible";
const REPETITION_SIZE: u32 = 56;
const TRACK_SIZE: u32 = 16;
const ALIGNMENT: u32 = 8;
const VECTOR_MOVE: (u32, u32) = (0xBFE0_FC00, 0x0EA0_1C00);
const FLOAT_MOVE: (u32, u32) = (0xFF3F_FC00, 0x1E20_4000);

#[derive(Debug, PartialEq)]
struct GridConversion {
    style: usize,
    templates: [usize; 2],
    allocate: usize,
    deallocate: usize,
}

impl GridConversion {
    // The layout request that reports Taffy errors converts the borrowed GPUI
    // style to a Taffy style before it creates the node.
    fn locate(image: &Image) -> Result<Self, String> {
        let mut styles = BTreeSet::new();
        for (start, end) in image
            .find(LAYOUT_ERROR)
            .into_iter()
            .flat_map(|text| image.lea_refs(text))
            .filter_map(|site| image.function_bounds(site))
            .collect::<BTreeSet<_>>()
        {
            styles.extend(locate::direct_calls(image, start, end - start, false)?);
        }
        image::choose(styles, Survivors::One, |style| {
            let (repeat, templates) = if image.arm64 {
                arm64_conversion(image, style)
            } else {
                x64_conversion(image, style)
            }
            .ok_or("no grid template conversion")?;
            if !uses_owned_line_names(image, style).ok_or("conversion unreadable")? {
                return Err("no owned grid line names".into());
            }
            let (allocate, deallocate) = if image.arm64 {
                arm64_grid_allocator(image, repeat).zip(arm64_grid_deallocator(image, repeat))
            } else {
                x64_grid_allocator(image, repeat).zip(x64_grid_deallocator(image, repeat))
            }
            .ok_or("no grid repetition allocator")?;
            let entries = [style, repeat, allocate, deallocate];
            if entries.into_iter().collect::<BTreeSet<_>>().len() != entries.len()
                || entries
                    .into_iter()
                    .any(|entry| image.function_start(entry) != Some(entry))
            {
                return Err("grid entries overlap".into());
            }
            Ok(Self {
                style,
                templates,
                allocate,
                deallocate,
            })
        })
        .named("GPUI grid conversion")
    }
}

pub(crate) fn locate_host_allocator(image: &Image) -> Option<(usize, usize)> {
    let conversion = GridConversion::locate(image).ok()?;
    Some((conversion.allocate, conversion.deallocate))
}

// Each grid placement is a tag and a line number followed by the optional
// owned String. A different native string type changes the placement stride.
fn uses_owned_line_names(image: &Image, style: usize) -> Option<bool> {
    let mut stores = BTreeMap::<_, BTreeSet<usize>>::new();
    if image.arm64 {
        let (start, end) = image.function_bounds(style)?;
        for (_, ins) in locate::decode_arm64(image, style, end.checked_sub(start)?).ok()? {
            if let Ins::Store {
                rn,
                offset,
                size: 2,
                simd: false,
                ..
            } = ins
                && let Ok(offset) = usize::try_from(offset)
            {
                stores.entry(usize::from(rn)).or_default().insert(offset);
            }
        }
    } else {
        for ins in x64_function(image, style)? {
            if ins.mnemonic() == Mnemonic::Mov
                && ins.op0_kind() == OpKind::Memory
                && ins.memory_index() == Register::None
                && ins.memory_size().size() == 2
            {
                stores
                    .entry(ins.memory_base() as usize)
                    .or_default()
                    .insert(ins.memory_displacement64() as usize);
            }
        }
    }
    // Host Style stores four GridPlacement<String> values after its template vectors.
    const FIRST_PLACEMENT: usize = 0xb8;
    const PLACEMENT_SIZE: usize = 32;
    Some(stores.values().any(|offsets| {
        (0..4).all(|index| {
            let field = FIRST_PLACEMENT + index * PLACEMENT_SIZE;
            offsets.contains(&field) && offsets.contains(&(field + size_of::<u16>()))
        })
    }))
}

// The hook forwards the rem size and scale, so the converter has to read both
// float arguments first. GPUI converts the row and then the column template,
// each an optional repeat count followed by a byte that is u8::MAX when absent.
fn x64_conversion(image: &Image, style: usize) -> Option<(usize, [usize; 2])> {
    let body = x64_function(image, style)?;
    let (args, _) = locate::abi(image);
    let input = args[1];
    let mut floats = if args[0] == Register::RCX {
        vec![Register::ZMM2, Register::ZMM3]
    } else {
        vec![Register::ZMM0, Register::ZMM1]
    };
    let mut info = InstructionInfoFactory::new();
    for ins in body.iter().take_while(|ins| ins.flow_control() == FlowControl::Next) {
        for used in info.info(ins).used_registers() {
            let register = used.register().full_register();
            if !floats.contains(&register) {
                continue;
            }
            if !matches!(
                used.access(),
                OpAccess::Read | OpAccess::CondRead | OpAccess::ReadWrite | OpAccess::ReadCondWrite
            ) {
                return None;
            }
            floats.retain(|&float| float != register);
        }
    }
    if !floats.is_empty() {
        return None;
    }
    let mut found = BTreeSet::new();
    let mut previous = None;
    for section in body.split_inclusive(|ins| ins.mnemonic() == Mnemonic::Call) {
        let Some(call) = section.last().and_then(|ins| locate::call_target(image, ins)) else {
            continue;
        };
        let template = section
            .iter()
            .rposition(|ins| {
                ins.mnemonic() == Mnemonic::Cmp
                    && ins.op0_kind() == OpKind::Register
                    && ins.op0_register().size() == 1
                    && ins.op1_kind() == OpKind::Immediate8
                    && ins.immediate8() == u8::MAX
            })
            .filter(|&at| section.len() - at <= 8)
            .and_then(|at| {
                let flag = section[at].op0_register().full_register();
                let load = section[..at]
                    .iter()
                    .rev()
                    .find(|ins| ins.op0_kind() == OpKind::Register && ins.op0_register().full_register() == flag)?;
                if load.mnemonic() != Mnemonic::Movzx
                    || load.op1_kind() != OpKind::Memory
                    || load.memory_index() != Register::None
                    || load.memory_size().size() != 1
                {
                    return None;
                }
                let base = load.memory_base();
                let offset = (load.memory_displacement64() as usize).checked_sub(2)?;
                section[at..]
                    .iter()
                    .any(|ins| {
                        ins.op1_kind() == OpKind::Memory
                            && ins.memory_base() == base
                            && ins.memory_index() == Register::None
                            && ins.memory_displacement64() as usize == offset
                            && (2..=4).contains(&ins.memory_size().size())
                    })
                    .then_some((base, offset))
            });
        if let (Some((before, base, first)), Some((same, second))) = (previous, template)
            && before == call
            && base == same
            && (base == input
                || body.iter().any(|ins| {
                    ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == base && ins.op1_register() == input
                }))
        {
            found.insert((call, [first, second]));
        }
        previous = template.map(|(base, offset)| (call, base, offset));
    }
    let mut found = found.into_iter();
    found.next().filter(|_| found.next().is_none())
}

fn arm64_conversion(image: &Image, style: usize) -> Option<(usize, [usize; 2])> {
    let (start, end) = image.function_bounds(style)?;
    if start != style {
        return None;
    }
    let body = locate::decode_arm64(image, style, end.checked_sub(start)?).ok()?;
    let mut floats = vec![0, 1];
    for &(pc, ins) in body.iter().take_while(|&&(_, ins)| {
        !matches!(
            ins,
            Ins::Bl(_)
                | Ins::B(_)
                | Ins::Br(_)
                | Ins::Blr(_)
                | Ins::BCond { .. }
                | Ins::Cbz { .. }
                | Ins::Tbz { .. }
                | Ins::Ret
        )
    }) {
        let word = u32::try_from(image.read_uint(pc, 4)?).ok()?;
        let source = ((word >> 5) & 31) as u8;
        let moved = word & VECTOR_MOVE.0 == VECTOR_MOVE.1 && (word >> 16) & 31 == (word >> 5) & 31
            || word & FLOAT_MOVE.0 == FLOAT_MOVE.1;
        match ins {
            Ins::Load { rt, simd: true, .. } | Ins::LoadPair { rt, simd: true, .. } if floats.contains(&rt) => {
                return None;
            }
            Ins::LoadPair { rt2, simd: true, .. } if floats.contains(&rt2) => return None,
            Ins::Store { rt, simd: true, .. } => floats.retain(|&float| float != rt),
            Ins::StorePair {
                rt, rt2, simd: true, ..
            } => floats.retain(|&float| float != rt && float != rt2),
            _ if moved => floats.retain(|&float| float != source),
            _ => {}
        }
    }
    if !floats.is_empty() {
        return None;
    }
    let mut found = BTreeSet::new();
    let mut previous = None;
    for section in body.split_inclusive(|&(_, ins)| matches!(ins, Ins::Bl(_))) {
        let Some(&(pc, Ins::Bl(target))) = section.last() else {
            continue;
        };
        let Some(call) = locate::unwrap_arm64_call(image, pc, target) else {
            continue;
        };
        let template = section
            .iter()
            .rposition(|&(_, ins)| {
                matches!(
                    ins,
                    Ins::Add {
                        rd: 31,
                        imm: -0xff,
                        flags: true,
                        ..
                    }
                )
            })
            .filter(|&at| section.len() - at <= 8)
            .and_then(|at| {
                let (_, Ins::Add { rn: flag, .. }) = section[at] else {
                    return None;
                };
                let (base, offset) = section[..at].iter().rev().find_map(|&(_, ins)| match ins {
                    Ins::Load {
                        rt,
                        rn,
                        offset,
                        size,
                        simd: false,
                        ..
                    } if rt == flag => Some((size == 1).then_some((rn, offset.checked_sub(2)?))),
                    Ins::MovReg { rd, .. } | Ins::Mov { rd, .. } | Ins::Add { rd, .. } if rd == flag => Some(None),
                    _ => None,
                })??;
                section[at..]
                    .iter()
                    .any(|&(_, ins)| {
                        matches!(ins, Ins::Load { rn, offset: field, size: 2..=4, simd: false, .. }
                            if rn == base && field == offset)
                    })
                    .then_some((base, usize::try_from(offset).ok()?))
            });
        if let (Some((before, base, first)), Some((same, second))) = (previous, template)
            && before == call
            && base == same
            && (base == 0 || body.iter().any(|&(_, ins)| ins == (Ins::MovReg { rd: base, rm: 0 })))
        {
            found.insert((call, [first, second]));
        }
        previous = template.map(|(base, offset)| (call, base, offset));
    }
    let mut found = found.into_iter();
    found.next().filter(|_| found.next().is_none())
}

// The repeat constructor allocates the component and its initial track using
// the same Rust allocator. Require both independent call sites before using it.
fn x64_grid_allocator(image: &Image, repeat: usize) -> Option<usize> {
    let body = x64_function(image, repeat)?;
    let (_, args) = locate::abi(image);
    let sites = body.windows(3).filter_map(|code| {
        let [size, alignment, call] = code else { return None };
        for (ins, register) in [(size, args[0]), (alignment, args[1])] {
            if ins.mnemonic() != Mnemonic::Mov
                || ins.op0_register() != register
                || ins.op1_kind() != OpKind::Immediate32
            {
                return None;
            }
        }
        if alignment.immediate32() != ALIGNMENT {
            return None;
        }
        Some((size.immediate32(), locate::call_target(image, call)?))
    });
    agreed_allocator(sites)
}

fn arm64_grid_allocator(image: &Image, repeat: usize) -> Option<usize> {
    let (start, end) = image.function_bounds(repeat)?;
    let body = locate::decode_arm64(image, repeat, end.checked_sub(start)?).ok()?;
    let sites = body.windows(3).filter_map(|code| {
        let [
            (_, Ins::Mov { rd: 0, imm: size }),
            (_, Ins::Mov { rd: 1, imm: alignment }),
            (pc, Ins::Bl(target)),
        ] = code
        else {
            return None;
        };
        if *alignment != u64::from(ALIGNMENT) {
            return None;
        }
        Some((
            u32::try_from(*size).ok()?,
            locate::unwrap_arm64_call(image, *pc, *target)?,
        ))
    });
    agreed_allocator(sites)
}

fn x64_grid_deallocator(image: &Image, repeat: usize) -> Option<usize> {
    let (args, args32) = locate::abi(image);
    let is_windows = args[0] == Register::RCX;
    let body = x64_function(image, repeat)?;
    let cleanup = |body: &[Instruction]| {
        body.windows(4)
            .filter_map(|code| {
                let load = &code[2];
                if load.mnemonic() != Mnemonic::Mov || load.op0_register() != args[0] {
                    return None;
                }
                if is_windows && (load.op1_kind() != OpKind::Memory || load.memory_base() != Register::RBP) {
                    return None;
                }
                for (index, value) in [REPETITION_SIZE, ALIGNMENT].into_iter().enumerate() {
                    let ins = &code[index];
                    if ins.mnemonic() != Mnemonic::Mov
                        || ins.op0_register() != args32[index + 1]
                        || ins.op1_kind() != OpKind::Immediate32
                        || ins.immediate32() != value
                    {
                        return None;
                    }
                }
                locate::call_target(image, &code[3])
            })
            .collect::<BTreeSet<_>>()
    };
    if !is_windows {
        return sole(cleanup(&body));
    }

    // On PE the compiler emits the cleanup in consecutive unwind funclets.
    // The three sizing branches each free the same partially initialized repeat.
    let (_, mut end) = image.function_bounds(repeat)?;
    let mut common = None;
    for _ in 0..3 {
        let (next, next_end) =
            (end..end.checked_add(16)?).find_map(|pc| image.function_bounds(pc).filter(|&(start, _)| start == pc))?;
        let free = sole(cleanup(&x64_function(image, next)?))?;
        if common.is_some_and(|seen| seen != free) {
            return None;
        }
        common = Some(free);
        end = next_end;
    }
    common
}

fn arm64_grid_deallocator(image: &Image, repeat: usize) -> Option<usize> {
    let (start, end) = image.function_bounds(repeat)?;
    let body = locate::decode_arm64(image, repeat, end.checked_sub(start)?).ok()?;
    sole(
        body.windows(4)
            .filter_map(|code| {
                let [
                    (_, Ins::MovReg { rd: 0, .. }),
                    (_, Ins::Mov { rd: 1, imm: size }),
                    (_, Ins::Mov { rd: 2, imm: align }),
                    (pc, Ins::Bl(target)),
                ] = code
                else {
                    return None;
                };
                if *size != u64::from(REPETITION_SIZE) || *align != u64::from(ALIGNMENT) {
                    return None;
                }
                locate::unwrap_arm64_call(image, *pc, *target)
            })
            .collect(),
    )
}

fn agreed_allocator(sites: impl Iterator<Item = (u32, usize)>) -> Option<usize> {
    let mut components = BTreeSet::new();
    let mut tracks = BTreeSet::new();
    for (size, call) in sites {
        match size {
            REPETITION_SIZE => components.insert(call),
            TRACK_SIZE => tracks.insert(call),
            _ => continue,
        };
    }
    let mut candidates = components.intersection(&tracks).copied();
    candidates.next().filter(|_| candidates.next().is_none())
}

fn sole(mut entries: BTreeSet<usize>) -> Option<usize> {
    let entry = entries.pop_first()?;
    entries.is_empty().then_some(entry)
}

#[test]
fn surface_grid_locates_native_conversion_and_allocation() {
    for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
        let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
            continue;
        };
        let conversion = GridConversion::locate(&image).unwrap_or_else(|error| panic!("{variable}: {error}"));
        assert_eq!(image.function_start(conversion.style), Some(conversion.style));
        assert_eq!(image.function_start(conversion.allocate), Some(conversion.allocate));
        assert_eq!(image.function_start(conversion.deallocate), Some(conversion.deallocate));
        assert_ne!(conversion.allocate, conversion.deallocate);
        assert_ne!(conversion.templates[0], conversion.templates[1]);
    }
}
