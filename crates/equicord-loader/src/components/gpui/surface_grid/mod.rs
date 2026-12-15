mod runtime;
mod storage;
pub(super) mod template;
pub(super) use runtime::{enter_layout, install, remember};

use std::collections::{BTreeMap, BTreeSet};

use iced_x86::{Instruction, Mnemonic, OpKind, Register};

use super::{locate, surface_resolver::x64_function};
use crate::utils::{arm64::Ins, image::Image};

const GPUI_STYLE_SIZE: usize = 0x278;
const LAST_STYLE_FIELD: usize = 0x274;
const GRID_TEMPLATES: [usize; 2] = [0x25c, 0x258];

const GPUI_LAYOUT: &str = "taffy.rs";
const REPETITION_SIZE: u32 = 56;
const TRACK_SIZE: u32 = 16;
const ALIGNMENT: u32 = 8;

#[derive(Debug)]
struct GridConversion {
    style: usize,
    allocate: usize,
    deallocate: usize,
}

impl GridConversion {
    fn locate(image: &Image) -> Option<Self> {
        // The layout request uses the same error path for leaves and parents.
        // Its first call converts the borrowed GPUI style to a Taffy style.
        let [(request, end)] = locate::gpui_functions_at_column(image, GPUI_LAYOUT, 18)[..] else {
            return None;
        };
        let (style, repeat) = if image.arm64 {
            arm64_conversion(image, request, end)?
        } else {
            x64_conversion(image, request)?
        };
        if !uses_owned_line_names(image, style)? {
            return None;
        }
        let (allocate, deallocate) = if image.arm64 {
            (
                arm64_grid_allocator(image, repeat)?,
                arm64_grid_deallocator(image, repeat)?,
            )
        } else {
            (x64_grid_allocator(image, repeat)?, x64_grid_deallocator(image, repeat)?)
        };
        let entries = [style, repeat, allocate, deallocate];
        if entries.into_iter().collect::<BTreeSet<_>>().len() != entries.len()
            || entries
                .into_iter()
                .any(|entry| image.function_start(entry) != Some(entry))
        {
            return None;
        }
        Some(Self {
            style,
            allocate,
            deallocate,
        })
    }
}

pub(crate) fn locate_host_allocator(image: &Image) -> Option<(usize, usize)> {
    let conversion = GridConversion::locate(image)?;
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

fn x64_conversion(image: &Image, request: usize) -> Option<(usize, usize)> {
    let request = x64_function(image, request)?;
    let style = request.iter().find_map(|ins| locate::call_target(image, ins))?;
    let body = x64_function(image, style)?;
    // The conversion reads the GridTemplate options and the final byte field
    // of the 8-byte-aligned GPUI Style from the same borrowed object.
    let mut reads = BTreeMap::<_, BTreeSet<usize>>::new();
    for ins in &body {
        if ins.mnemonic() == Mnemonic::Movzx
            && ins.op1_kind() == OpKind::Memory
            && ins.memory_index() == Register::None
            && ins.memory_size().size() == 1
        {
            reads
                .entry(ins.memory_base())
                .or_default()
                .insert(ins.memory_displacement64() as usize);
        }
    }
    if !reads.values().any(|fields| {
        fields.contains(&LAST_STYLE_FIELD) && GRID_TEMPLATES.into_iter().all(|offset| fields.contains(&(offset + 2)))
    }) {
        return None;
    }
    let mut builders = BTreeSet::new();
    let mut previous = None;
    for section in body.split_inclusive(|ins| ins.mnemonic() == Mnemonic::Call) {
        let Some(call) = section.last().and_then(|ins| locate::call_target(image, ins)) else {
            continue;
        };
        // GPUI skips an absent template before invoking the same constructor
        // for the other axis. Each optional template has a byte discriminator.
        if section.iter().rev().take(8).any(compares_absent_template) {
            if previous == Some(call) {
                builders.insert(call);
            }
            previous = Some(call);
        } else {
            previous = None;
        }
    }
    one_builder(style, builders)
}

fn compares_absent_template(ins: &Instruction) -> bool {
    ins.mnemonic() == Mnemonic::Cmp
        && ins.op0_kind() == OpKind::Register
        && ins.op0_register().size() == 1
        && ins.op1_kind() == OpKind::Immediate8
        && ins.immediate8() == u8::MAX
}

fn arm64_conversion(image: &Image, request: usize, end: usize) -> Option<(usize, usize)> {
    let request = locate::decode_arm64(image, request, end.checked_sub(request)?).ok()?;
    let style = request.iter().find_map(|&(pc, ins)| match ins {
        Ins::Bl(target) => locate::unwrap_arm64_call(image, pc, target),
        _ => None,
    })?;
    let (start, end) = image.function_bounds(style)?;
    let body = locate::decode_arm64(image, style, end.checked_sub(start)?).ok()?;
    let mut reads = BTreeMap::<_, BTreeSet<usize>>::new();
    for &(_, ins) in &body {
        if let Ins::Load {
            rn,
            offset,
            size: 1,
            simd: false,
            ..
        } = ins
            && let Ok(offset) = usize::try_from(offset)
        {
            reads.entry(rn).or_default().insert(offset);
        }
    }
    if !reads.values().any(|fields| {
        fields.contains(&LAST_STYLE_FIELD) && GRID_TEMPLATES.into_iter().all(|offset| fields.contains(&(offset + 2)))
    }) {
        return None;
    }
    let mut builders = BTreeSet::new();
    let mut previous = None;
    for section in body.split_inclusive(|&(_, ins)| matches!(ins, Ins::Bl(_))) {
        let Some(&(pc, Ins::Bl(target))) = section.last() else {
            continue;
        };
        let Some(call) = locate::unwrap_arm64_call(image, pc, target) else {
            continue;
        };
        if section.iter().rev().take(8).any(|&(_, ins)| {
            matches!(
                ins,
                Ins::Add {
                    rd: 31,
                    imm: -0xff,
                    flags: true,
                    ..
                }
            )
        }) {
            if previous == Some(call) {
                builders.insert(call);
            }
            previous = Some(call);
        } else {
            previous = None;
        }
    }
    one_builder(style, builders)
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

fn one_builder(style: usize, builders: BTreeSet<usize>) -> Option<(usize, usize)> {
    sole(builders).map(|repeat| (style, repeat))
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
        let conversion =
            GridConversion::locate(&image).unwrap_or_else(|| panic!("{variable}: native grid conversion unavailable"));
        assert_eq!(image.function_start(conversion.style), Some(conversion.style));
        assert_eq!(image.function_start(conversion.allocate), Some(conversion.allocate));
        assert_eq!(image.function_start(conversion.deallocate), Some(conversion.deallocate));
        assert_ne!(conversion.allocate, conversion.deallocate);
    }
}
