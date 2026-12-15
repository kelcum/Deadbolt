use iced_x86::{Instruction, Mnemonic, OpKind, Register};

use super::super::surface_pointer::{MouseControl, MouseEventLayout};
use super::locate::{body, target};
use crate::utils::image::Image;

pub(super) fn locate(image: &Image) -> Option<MouseEventLayout> {
    // The event-name table in Window::dispatch_event puts MouseDown, MouseUp,
    // MousePressure, MouseMove and MouseExit at indexes 3 through 7.
    let dispatch = crate::patches::middle_click_tweaks::locate_dispatch_event(image).ok()?;
    let code = body(image, dispatch)?;
    let (control, window) = locate_control(image, &code)?;
    let mut layouts = code.windows(4).filter_map(|sequence| {
        let [table, index, add, jump] = sequence else {
            return None;
        };
        let base = table.op0_register();
        let branch = index.op0_register();
        if table.mnemonic() != Mnemonic::Lea
            || !table.is_ip_rel_memory_operand()
            || index.mnemonic() != Mnemonic::Movsxd
            || index.memory_base() != base
            || index.memory_index_scale() != 4
            || add.mnemonic() != Mnemonic::Add
            || add.op0_register() != branch
            || add.op1_register() != base
            || jump.mnemonic() != Mnemonic::Jmp
            || jump.op0_register() != branch
        {
            return None;
        }
        let table = table.ip_rel_memory_address() as usize;
        let case = |number: usize| {
            let displacement = i32::from_le_bytes(image.read(table + number * 4, 4)?.try_into().ok()?);
            let entry = table.checked_add_signed(displacement as isize)?;
            let start = code.binary_search_by_key(&(entry as u64), Instruction::ip).ok()?;
            code.get(start..start + 16)
        };
        let (down, down_slot) = mouse_fields(case(3)?, window)?;
        let (up, up_slot) = mouse_fields(case(4)?, window)?;
        let (movement, movement_slot) = mouse_fields(case(6)?, window)?;
        let exit = modifiers_offset(case(7)?)?;
        // Down/Up copy a count following the Point. Move/Exit share a layout
        // with a one-byte Option<MouseButton> between the Point and Modifiers.
        let point = size_of::<[f32; 2]>();
        (down == up && down == point + size_of::<usize>() + 1 && movement == point + 1 && exit == movement + 4).then(
            || {
                (
                    down - 1,
                    movement - 1,
                    movement_slot.filter(|slot| down_slot == Some(*slot) && up_slot == Some(*slot)),
                )
            },
        )
    });
    let (down_button, move_button, window_position) = layouts.next()?;
    if layouts.next().is_some() {
        return None;
    }
    Some(MouseEventLayout {
        down_button,
        move_button,
        window_position,
        control,
    })
}

fn byte_flag(ins: &Instruction, operation: Mnemonic, value: u8) -> Option<usize> {
    (ins.mnemonic() == operation
        && ins.op0_kind() == OpKind::Memory
        && ins.op1_kind() == OpKind::Immediate8
        && ins.immediate8() == value
        && ins.memory_size().size() == 1
        && ins.memory_index() == Register::None
        && !matches!(
            ins.memory_base(),
            Register::None | Register::RSP | Register::RBP | Register::RIP
        ))
    .then(|| ins.memory_displacement64() as usize)
}

fn locate_control(image: &Image, code: &[Instruction]) -> Option<(MouseControl, Register)> {
    // Window::dispatch_event resets App::propagate_event and then
    // Window::default_prevented before entering the typed input cases.
    let mut sites = code.windows(2).enumerate().filter_map(|(i, pair)| {
        let propagate = byte_flag(&pair[0], Mnemonic::Mov, 1)?;
        let prevent = byte_flag(&pair[1], Mnemonic::Mov, 0)?;
        let app = pair[0].memory_base();
        let window = pair[1].memory_base();
        if app == window
            || !code[..i].iter().take(40).any(|ins| {
                ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == app && ins.op1_register() == Register::R8
            })
        {
            return None;
        }
        let mut matches = code[i + 2..].windows(4).filter_map(|call| {
            let [win, event, context, invoke] = call else {
                return None;
            };
            if win.mnemonic() != Mnemonic::Mov
                || win.op0_register() != Register::RCX
                || win.op1_register() != window
                || event.mnemonic() != Mnemonic::Mov
                || event.op0_register() != Register::RDX
                || context.mnemonic() != Mnemonic::Mov
                || context.op0_register() != Register::R9
                || context.op1_register() != app
            {
                return None;
            }
            let entry = target(invoke)?;
            let mouse = body(image, entry)?;
            let context = mouse
                .iter()
                .take(25)
                .find(|ins| {
                    ins.mnemonic() == Mnemonic::Mov
                        && ins.op1_register() == Register::R9
                        && ins.op0_register().is_gpr64()
                })?
                .op0_register();
            // Both dispatch phases check the flag immediately after calling a native listener.
            let checks = mouse
                .windows(3)
                .filter(|sequence| {
                    sequence[0].mnemonic() == Mnemonic::Call
                        && sequence[0].op0_kind() == OpKind::Memory
                        && sequence[1].mnemonic() == Mnemonic::Nop
                        && byte_flag(&sequence[2], Mnemonic::Cmp, 0) == Some(propagate)
                        && sequence[2].memory_base() == context
                })
                .count();
            (checks == 2).then_some(entry)
        });
        let entry = matches.next()?;
        let reads_default = code[i + 2..]
            .iter()
            .any(|ins| byte_flag(ins, Mnemonic::Cmp, 0) == Some(prevent));
        (matches.next().is_none() && reads_default).then_some((
            MouseControl {
                entry,
                prevent,
                propagate,
            },
            window,
        ))
    });
    let site = sites.next()?;
    sites.next().is_none().then_some(site)
}

fn mouse_fields(case: &[Instruction], window: Register) -> Option<(usize, Option<usize>)> {
    let mods = modifiers_offset(case)?;
    // The position is the eight-byte field copied into Window::mouse_position.
    let (position, slot) = case.windows(2).find_map(|instructions| {
        let [read, store] = instructions else { return None };
        (read.mnemonic() == Mnemonic::Movq
            && read.op1_kind() == OpKind::Memory
            && store.mnemonic() == Mnemonic::Movq
            && store.op0_kind() == OpKind::Memory
            && store.op1_register() == read.op0_register())
        .then(|| {
            let slot = (store.memory_base() == window && store.memory_index() == Register::None)
                .then_some(store.memory_displacement64() as usize);
            (read.memory_displacement64() as usize, slot)
        })
    })?;
    Some((mods.checked_sub(position)?, slot))
}

fn modifiers_offset(case: &[Instruction]) -> Option<usize> {
    case.windows(4).find_map(|instructions| {
        let [one, one_store, other, other_store] = instructions else {
            return None;
        };
        // Window assigns the five bools together, as a byte and the other
        // four bytes in either order. Match both copies and their common bases.
        let (last, last_store, first, first_store) = if one.mnemonic() == Mnemonic::Movzx {
            (one, one_store, other, other_store)
        } else {
            (other, other_store, one, one_store)
        };
        let source = first.memory_displacement64() as usize;
        (last.mnemonic() == Mnemonic::Movzx
            && last.op1_kind() == OpKind::Memory
            && first.mnemonic() == Mnemonic::Mov
            && first.op1_kind() == OpKind::Memory
            && last.memory_base() == first.memory_base()
            && last.memory_displacement64() as usize == source + 4
            && last_store.mnemonic() == Mnemonic::Mov
            && first_store.mnemonic() == Mnemonic::Mov
            && last_store.op0_kind() == OpKind::Memory
            && first_store.op0_kind() == OpKind::Memory
            && last_store.memory_base() == first_store.memory_base()
            && last_store.memory_displacement64() == first_store.memory_displacement64() + 4
            && last_store.memory_size().size() == 1
            && first_store.memory_size().size() == 4
            && last.op0_register().full_register() == last_store.op1_register().full_register()
            && first.op0_register() == first_store.op1_register())
        .then_some(source)
    })
}
