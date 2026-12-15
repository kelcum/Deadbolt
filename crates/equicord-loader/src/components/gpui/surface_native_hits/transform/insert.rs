use std::collections::BTreeSet;

use iced_x86::{Instruction, Mnemonic, OpKind, Register};

use super::super::{Addressing, Image, Ins, arm_function, locate, x64_function, x64_load};

pub(super) fn locate(image: &Image, hitboxes: usize, mask: usize) -> Option<usize> {
    // Pointer cover and Drawable prepaint use the same native hitbox producer.
    let owners: BTreeSet<_> = [("pointer_cover.rs", 31), ("gpui-pre/src/element.rs", 18)]
        .into_iter()
        .flat_map(|(file, col)| image.functions_at_column(file.as_bytes(), col))
        .collect();
    let candidates: BTreeSet<_> = owners
        .into_iter()
        .flat_map(|(start, end)| {
            if image.arm64 {
                image
                    .calls_in(start, end)
                    .into_iter()
                    .map(|(_, target)| target)
                    .collect::<Vec<_>>()
            } else {
                x64_function(image, start)
                    .into_iter()
                    .flatten()
                    .filter_map(|op| locate::call_target(image, &op))
                    .collect()
            }
        })
        .collect();
    let mut targets = candidates.into_iter().filter(|&entry| {
        if image.arm64 {
            arm_insert(image, entry, hitboxes, mask)
        } else {
            x64_insert(image, entry, hitboxes, mask)
        }
    });
    targets.next().filter(|_| targets.next().is_none())
}

fn x64_insert(image: &Image, entry: usize, hitboxes: usize, mask: usize) -> bool {
    let ([out, window, bounds, ..], _) = locate::abi(image);
    let Some(code) = x64_function(image, entry) else {
        return false;
    };
    let saved = |arg| {
        code.iter().take(18).find_map(|op| {
            (op.mnemonic() == Mnemonic::Mov && op.op0_register().is_gpr64() && op.op1_register() == arg)
                .then_some(op.op0_register())
        })
    };
    let (Some(out), Some(owner)) = (saved(out), saved(window)) else {
        return false;
    };
    let from_window = |op: &Instruction, at| x64_load(op, owner, 8) == Some(at) || x64_load(op, window, 8) == Some(at);
    if !code.iter().take(38).any(|op| from_window(op, mask + 8))
        || !code.iter().take(38).any(|op| from_window(op, mask))
    {
        return false;
    }
    let output = |op: &Instruction, field, size| {
        op.op0_kind() == OpKind::Memory
            && op.memory_base() == out
            && op.memory_index() == Register::None
            && op.memory_displacement64() as usize == field
            && op.memory_size().size() == size
    };
    let record = code.windows(7).find_map(|ops| {
        let [id, load, rect, _, clip, behavior, cursor] = ops else {
            return None;
        };
        (id.mnemonic() == Mnemonic::Mov
            && output(id, 0, 8)
            && load.mnemonic() == Mnemonic::Movups
            && x64_load(load, bounds, 16) == Some(0)
            && rect.mnemonic() == Mnemonic::Movups
            && output(rect, 8, 16)
            && rect.op1_register() == load.op0_register()
            && clip.mnemonic() == Mnemonic::Movups
            && output(clip, 24, 16)
            && behavior.mnemonic() == Mnemonic::Mov
            && output(behavior, 40, 1)
            && cursor.mnemonic() == Mnemonic::Mov
            && x64_load(cursor, owner, 8) == Some(hitboxes + 8))
        .then_some((id.op1_register(), cursor.op0_register()))
    });
    let Some((id, cursor)) = record else { return false };
    code.windows(9).any(|ops| {
        let [data, triple, shift, write, rect, clip, tag, advance, len] = ops else {
            return false;
        };
        let data_reg = data.op0_register();
        let index = triple.op0_register();
        let field = |op: &Instruction, at| {
            op.op0_kind() == OpKind::Memory
                && op.memory_base() == data_reg
                && op.memory_index() == index
                && op.memory_displacement64() as usize == at
        };
        data.mnemonic() == Mnemonic::Mov
            && x64_load(data, owner, 8) == Some(hitboxes)
            && triple.mnemonic() == Mnemonic::Lea
            && triple.memory_base() == cursor
            && triple.memory_index() == cursor
            && triple.memory_index_scale() == 2
            && shift.mnemonic() == Mnemonic::Shl
            && shift.op0_register() == index
            && shift.immediate8() == 4
            && write.mnemonic() == Mnemonic::Mov
            && field(write, 0)
            && write.op1_register() == id
            && rect.mnemonic() == Mnemonic::Movups
            && field(rect, 8)
            && clip.mnemonic() == Mnemonic::Movups
            && field(clip, 24)
            && tag.mnemonic() == Mnemonic::Mov
            && field(tag, 40)
            && advance.mnemonic() == Mnemonic::Lea
            && advance.memory_base() == cursor
            && advance.memory_displacement64() == 1
            && len.mnemonic() == Mnemonic::Mov
            && len.op0_kind() == OpKind::Memory
            && len.memory_base() == owner
            && len.memory_displacement64() as usize == hitboxes + 8
            && len.op1_register() == advance.op0_register()
    })
}

fn arm_insert(image: &Image, entry: usize, hitboxes: usize, mask: usize) -> bool {
    let Some(code) = arm_function(image, entry) else {
        return false;
    };
    let Some(window) = code.iter().take(12).find_map(|&(_, op)| match op {
        Ins::MovReg { rd, rm: 0 } => Some(rd),
        _ => None,
    }) else {
        return false;
    };
    let read = |op, field| {
        matches!(op, Ins::Load {
        rn, offset, size: 8, simd: false, mode: Addressing::Offset, ..
    } if offset == field as i64 && (rn == 0 || rn == window))
    };
    let head = || code.iter().take(24);
    if !head().any(|&(_, op)| read(op, mask)) || !head().any(|&(_, op)| read(op, mask + 8)) {
        return false;
    }
    let written = |base: u8, from: &[(usize, Ins)]| {
        let field = |wanted: i64, width: u8| {
            from.iter().find_map(|&(_, op)| match op {
                Ins::Store {
                    rt,
                    rn,
                    offset,
                    size,
                    simd: false,
                    ..
                } if rn == base && offset == wanted && size == width => Some(rt),
                _ => None,
            })
        };
        Some((field(0, 8)?, field(40, 1)?))
    };
    let Some((id, behavior)) = written(8, &code) else {
        return false;
    };
    code.iter().enumerate().any(|(at, &(_, data))| {
        let after = &code[at + 1..(at + 13).min(code.len())];
        read(data, hitboxes)
            && after
                .iter()
                .take(2)
                .any(|&(_, op)| matches!(op, Ins::Mov { imm, .. } if imm == super::STRIDE as u64))
            && after
                .iter()
                .find_map(|&(_, op)| match op {
                    Ins::Store {
                        rt,
                        rn,
                        offset: 0,
                        size: 8,
                        simd: false,
                        ..
                    } if rt == id => Some(rn),
                    _ => None,
                })
                .is_some_and(|record| written(record, after) == Some((id, behavior)))
            && after.iter().any(|&(_, op)| {
                matches!(op, Ins::Store { rn, offset, size: 8, simd: false, .. }
                    if rn == window && offset == hitboxes as i64 + 8)
            })
    })

}
