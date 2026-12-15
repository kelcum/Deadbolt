use std::collections::BTreeMap;
use std::ops::ControlFlow;

use crate::utils::arguments::{self, Abi};
use crate::utils::image::{Image, Slots};
use crate::utils::ops::{self, Insn, Mem, Op, Operand, Reg, Target};

/// What a register or stack slot holds at some point of a function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value {
    Unknown,
    /// The function's own argument N, as it came in.
    Argument(u8),
    Constant(u64),
    /// An address in the image.
    Address(usize),
    /// The address of the stack pointer at entry plus this offset.
    Stack(i64),
    /// The value stored at this image address.
    Static(usize),
    Loaded {
        from: Holder,
        offset: i64,
        size: u8,
    },
    /// What a call returned, with the callee when it is known.
    Returned(Option<usize>),
}

/// The pointer a value was loaded through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Holder {
    Argument(u8),
    Returned(Option<usize>),
    /// Whatever this register held when nothing better is known.
    Register(Reg),
}

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    regs: [Value; Reg::COUNT],
    slots: BTreeMap<i64, Value>,
    abi: Abi,
}

pub fn argument_registers(abi: Abi) -> &'static [Reg] {
    match abi {
        Abi::Win64 => &[Reg(1), Reg(2), Reg(8), Reg(9)],
        Abi::SysV => &[Reg(7), Reg(6), Reg(2), Reg(1), Reg(8), Reg(9)],
        Abi::Arm64 => &[Reg(0), Reg(1), Reg(2), Reg(3), Reg(4), Reg(5), Reg(6), Reg(7)],
    }
}

fn preserved(abi: Abi) -> u64 {
    let range = |from: u8, to: u8| (from..=to).fold(0u64, |mask, reg| mask | Reg(reg).bit());
    Reg::SP.bit()
        | match abi {
            Abi::Win64 => range(3, 3) | range(5, 7) | range(12, 15) | range(38, 47),
            Abi::SysV => range(3, 3) | range(5, 5) | range(12, 15),
            Abi::Arm64 => range(19, 29) | range(40, 47),
        }
}

impl State {
    pub fn entry(abi: Abi) -> State {
        let mut regs = [Value::Unknown; Reg::COUNT];
        for (n, reg) in argument_registers(abi).iter().enumerate() {
            regs[reg.0 as usize] = Value::Argument(n as u8);
        }
        regs[Reg::SP.0 as usize] = Value::Stack(0);
        State {
            regs,
            slots: BTreeMap::new(),
            abi,
        }
    }

    pub fn value(&self, reg: Reg) -> Value {
        if reg == Reg::ZERO {
            return Value::Constant(0);
        }
        self.regs[reg.0 as usize]
    }

    /// The value in the register that carries argument `n` of a call made here.
    pub fn argument(&self, n: usize) -> Value {
        argument_registers(self.abi)
            .get(n)
            .map_or(Value::Unknown, |&reg| self.value(reg))
    }

    pub fn operand(&self, operand: Operand) -> Value {
        match operand {
            Operand::Reg(reg) => self.value(reg),
            Operand::Imm(imm) => Value::Constant(imm as u64),
            Operand::Mem(mem) => self.load(mem, 0, 8),
        }
    }

    /// The address `mem` accesses, `extra` bytes on.
    pub fn address(&self, mem: Mem, extra: i64) -> Value {
        let offset = mem.accessed() + extra;
        match mem.base {
            None => Value::Address(offset as usize),
            Some(base) => offset_by(self.value(base), offset),
        }
    }

    /// The value a load of `mem` reads, `extra` bytes on.
    pub fn load(&self, mem: Mem, extra: i64, size: u8) -> Value {
        let offset = mem.accessed() + extra;
        let Some(base) = mem.base else {
            return Value::Static(offset as usize);
        };
        let from = match self.value(base) {
            Value::Stack(at) => return self.slots.get(&(at + offset)).copied().unwrap_or(Value::Unknown),
            Value::Address(at) => return Value::Static(at.wrapping_add(offset as usize)),
            Value::Argument(n) => Holder::Argument(n),
            Value::Returned(callee) => Holder::Returned(callee),
            _ => Holder::Register(base),
        };
        Value::Loaded { from, offset, size }
    }

    fn merge(&mut self, other: &State) {
        for (mine, theirs) in self.regs.iter_mut().zip(other.regs.iter()) {
            if mine != theirs {
                *mine = Value::Unknown;
            }
        }
        self.slots.retain(|at, value| other.slots.get(at) == Some(value));
    }

    pub fn step(&mut self, image: &Image, insn: &Insn) {
        let mut set: Vec<(Reg, Value)> = Vec::new();
        let written_back = |state: &State, mem: Mem| match (mem.mode, mem.base) {
            (ops::Addressing::PreIndex | ops::Addressing::PostIndex, Some(base)) => {
                Some((base, offset_by(state.value(base), mem.offset)))
            }
            _ => None,
        };
        match insn.op {
            Op::Load { dst, pair, mem, size } => {
                set.push((dst, self.load(mem, 0, size)));
                set.extend(pair.map(|pair| (pair, self.load(mem, i64::from(size), size))));
                set.extend(written_back(self, mem));
            }
            Op::Store { src, pair, mem, size } => {
                if let Value::Stack(at) = self.address(mem, 0) {
                    let value = self.operand(src);
                    self.slots.insert(at, value);
                    if let Some(pair) = pair {
                        let value = self.value(pair);
                        self.slots.insert(at + i64::from(size), value);
                    }
                }
                set.extend(written_back(self, mem));
            }
            Op::Address { dst, target } | Op::Page { dst, page: target } => set.push((dst, Value::Address(target))),
            Op::Add { dst, src, imm } => set.push((dst, offset_by(self.value(src), imm))),
            Op::Sub {
                dst,
                src,
                amount,
                shift,
            } => {
                let value = match self.value(amount) {
                    Value::Constant(amount) => amount.checked_shl(u32::from(shift)).map_or(Value::Unknown, |amount| {
                        offset_by(self.value(src), (amount as i64).wrapping_neg())
                    }),
                    _ => Value::Unknown,
                };
                set.push((dst, value));
            }
            Op::Move { dst, src } => set.push((dst, self.value(src))),
            Op::Immediate { dst, value } => set.push((dst, Value::Constant(value))),
            Op::Call(target) => {
                let callee = match target {
                    Target::Direct(at) => Some(at),
                    Target::Slot(slot) => image.slot(slot, Slots::InImage),
                    Target::Register(reg) => match self.value(reg) {
                        Value::Address(at) => Some(at),
                        _ => None,
                    },
                    Target::Memory(_) => None,
                };
                let kept = preserved(self.abi);
                for (reg, value) in self.regs.iter_mut().enumerate() {
                    if kept & Reg(reg as u8).bit() == 0 && reg != Reg::ZERO.0 as usize {
                        *value = Value::Unknown;
                    }
                }
                if let Value::Stack(sp) = self.value(Reg::SP) {
                    self.slots.retain(|&at, _| at >= sp);
                }
                set.push((Reg(0), Value::Returned(callee)));
            }
            Op::Jump(_) | Op::Branch(_) | Op::Return | Op::Trap | Op::Compare { .. } | Op::Other => {}
        }
        for (reg, value) in self.regs.iter_mut().enumerate() {
            if insn.writes & Reg(reg as u8).bit() != 0 {
                *value = Value::Unknown;
            }
        }
        for (reg, value) in set {
            if reg != Reg::ZERO {
                self.regs[reg.0 as usize] = value;
            }
        }
    }
}

fn offset_by(value: Value, by: i64) -> Value {
    match value {
        Value::Stack(at) => Value::Stack(at + by),
        Value::Address(at) => Value::Address(at.wrapping_add(by as usize)),
        Value::Constant(constant) => Value::Constant(constant.wrapping_add(by as u64)),
        _ => Value::Unknown,
    }
}

/// Walks `[start, end)` in address order and calls `visit` with each instruction and the state before it.
/// A forward branch carries its state to its target, where it meets the state that falls through. Code
/// that only a return, a jump or a trap precedes and no branch reaches starts from the state after the
/// last call or indirect jump, as an unwind landing pad would. A stack probe call changes nothing.
pub fn walk<T>(
    image: &Image,
    start: usize,
    end: usize,
    mut visit: impl FnMut(&Insn, &State) -> ControlFlow<T>,
) -> Option<T> {
    let abi = arguments::abi(image).ok()?;
    let probe = arguments::stack_probe(image, abi);
    let mut state = State::entry(abi);
    let mut resume = state.clone();
    let mut pending: BTreeMap<usize, State> = BTreeMap::new();
    let mut reached = true;
    for insn in ops::code(image, start, end) {
        match (pending.remove(&insn.at), reached) {
            (Some(other), true) => state.merge(&other),
            (Some(other), false) => state = other,
            (None, false) => state = resume.clone(),
            (None, true) => {}
        }
        if let ControlFlow::Break(found) = visit(&insn, &state) {
            return Some(found);
        }
        let probes = matches!(insn.op, Op::Call(Target::Direct(at)) if probe(at));
        if !probes {
            state.step(image, &insn);
        }
        if let Op::Branch(target) | Op::Jump(Target::Direct(target)) = insn.op
            && target > insn.at
            && target < end
        {
            match pending.get_mut(&target) {
                Some(waiting) => waiting.merge(&state),
                None => {
                    pending.insert(target, state.clone());
                }
            }
        }
        if !probes && matches!(insn.op, Op::Call(_) | Op::Jump(Target::Register(_) | Target::Memory(_))) {
            resume = state.clone();
        }
        reached = !matches!(insn.op, Op::Return | Op::Trap | Op::Jump(_));
    }
    None
}

/// Every address the code in `[start, end)` forms, with where it is formed: an x86 `lea` of a
/// rip-relative address, an arm64 `adr`, or an add to an `adrp` page.
pub fn addresses(image: &Image, start: usize, end: usize) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    walk::<()>(image, start, end, |insn, state| {
        match insn.op {
            Op::Address { target, .. } => found.push((insn.at, target)),
            Op::Add { src, imm, .. } => {
                if let Value::Address(page) = state.value(src) {
                    found.push((insn.at, page.wrapping_add(imm as usize)));
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    });
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::arm64;

    // ASM: the "MZ" of a PE header, so the image reads as Windows x64.
    const PE: &[u8] = b"MZ";
    const CODE: usize = 0x40;

    fn image(code: &[u8], header: &[u8], arm64: bool) -> (Vec<u8>, Image) {
        let mut memory = vec![0u8; CODE + code.len()];
        memory[..header.len()].copy_from_slice(header);
        memory[CODE..].copy_from_slice(code);
        let mut image = Image::new(memory.as_ptr() as usize, memory.len());
        image.arm64 = arm64;
        (memory, image)
    }

    fn words(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|word| word.to_le_bytes()).collect()
    }

    fn states(image: &Image) -> Vec<(Op, State)> {
        let mut seen = Vec::new();
        walk::<()>(image, image.base + CODE, image.base + image.size, |insn, state| {
            seen.push((insn.op, state.clone()));
            ControlFlow::Continue(())
        });
        seen
    }

    #[test]
    fn x86_arguments_follow_moves_and_spills_and_survive_calls_only_in_preserved_registers() {
        // ASM: push rbx, sub rsp, 0x20, mov rbx, rdx, mov [rsp+0x18], r8, call +0, mov rcx, rbx,
        // mov rdx, [rsp+0x18], mov r8, [rbx+0x40], call +0
        let code = [
            0x53, 0x48, 0x83, 0xec, 0x20, 0x48, 0x89, 0xd3, 0x4c, 0x89, 0x44, 0x24, 0x18, 0xe8, 0x00, 0x00, 0x00, 0x00,
            0x48, 0x89, 0xd9, 0x48, 0x8b, 0x54, 0x24, 0x18, 0x4c, 0x8b, 0x43, 0x40, 0xe8, 0x00, 0x00, 0x00, 0x00,
        ];
        let (_memory, image) = image(&code, PE, false);
        let seen = states(&image);
        let (_, first) = &seen[4];
        assert_eq!(first.value(Reg::SP), Value::Stack(-0x28));
        assert_eq!(first.argument(0), Value::Argument(0));
        assert_eq!(first.load(Mem::at(Reg::SP, 0x18), 0, 8), Value::Argument(2));
        let (op, last) = seen.last().unwrap();
        assert!(matches!(op, Op::Call(_)));
        assert_eq!(last.argument(0), Value::Argument(1));
        assert_eq!(last.argument(1), Value::Argument(2));
        assert_eq!(
            last.argument(2),
            Value::Loaded {
                from: Holder::Argument(1),
                offset: 0x40,
                size: 8
            }
        );
        assert_eq!(last.argument(3), Value::Unknown);
    }

    #[test]
    fn sysv_arguments_come_in_other_registers() {
        // ASM: mov eax, 7, mov rdi, rsi, call +0
        let code = [
            0xb8, 0x07, 0x00, 0x00, 0x00, 0x48, 0x89, 0xf7, 0xe8, 0x00, 0x00, 0x00, 0x00,
        ];
        let (_memory, image) = image(&code, b"\x7fELF", false);
        let (_, state) = states(&image).pop().unwrap();
        assert_eq!(state.argument(0), Value::Argument(1));
        assert_eq!(state.argument(1), Value::Argument(1));
        assert_eq!(state.value(Reg(0)), Value::Constant(7));
    }

    #[test]
    fn arm64_arguments_follow_pairs_frames_and_page_addresses() {
        let at = |index: usize| CODE + 4 * index;
        // ASM: stp x29, x30, [sp, #-16]!, mov x19, x1, str x0, [sp, #8], adrp x8, page, add x8, x8, #0x10,
        // ldp x1, x2, [x19, #0x50], ldr x0, [sp, #8], ldr x3, [x8, #8], bl +0
        let page = 0x1000;
        let code = words(&[
            0xa9bf_7bfd,
            0xaa01_03f3,
            0xf900_07e0,
            0,
            arm64::encode_add_imm(8, 8, 0x10).unwrap(),
            0xa945_0a61,
            0xf940_07e0,
            0xf940_0503,
            0x9400_0000,
        ]);
        let (mut memory, image) = image(&code, &[], true);
        let base = memory.as_ptr() as usize;
        let adrp = arm64::encode_adrp(base + at(3), 8, (base + page) & !0xfff).unwrap();
        memory[at(3)..at(4)].copy_from_slice(&adrp.to_le_bytes());
        let (_, state) = states(&image).pop().unwrap();
        let page = (base + page) & !0xfff;
        assert_eq!(state.value(Reg::SP), Value::Stack(-16));
        assert_eq!(state.argument(0), Value::Argument(0));
        assert_eq!(
            state.argument(1),
            Value::Loaded {
                from: Holder::Argument(1),
                offset: 0x50,
                size: 8
            }
        );
        assert_eq!(
            state.argument(2),
            Value::Loaded {
                from: Holder::Argument(1),
                offset: 0x58,
                size: 8
            }
        );
        assert_eq!(state.argument(3), Value::Static(page + 0x18));
        assert_eq!(
            addresses(&image, image.base + CODE, image.base + image.size),
            [(base + at(4), page + 0x10)]
        );
    }

    #[test]
    fn a_branch_target_keeps_only_what_both_paths_agree_on() {
        // ASM: mov w1, #1, mov w2, #2, cbz x0, +12, mov w1, #3, mov w2, #2, ret, bl +0
        let code = words(&[
            0x5280_0021,
            0x5280_0042,
            0xb400_0060,
            0x5280_0061,
            0x5280_0042,
            0xd65f_03c0,
            0x9400_0000,
        ]);
        let (_memory, image) = image(&code, &[], true);
        let seen = states(&image);
        assert_eq!(seen.len(), 7);
        let (_, joined) = &seen[5];
        assert_eq!(joined.value(Reg(1)), Value::Unknown);
        assert_eq!(joined.value(Reg(2)), Value::Constant(2));
        assert_eq!(joined.argument(0), Value::Argument(0));
    }

    #[test]
    fn code_after_a_return_starts_from_the_last_call() {
        // ASM: push rbx, mov rbx, rcx, call +0, pop rbx, ret, mov rcx, rbx, call +0
        let code = [
            0x53, 0x48, 0x89, 0xcb, 0xe8, 0x00, 0x00, 0x00, 0x00, 0x5b, 0xc3, 0x48, 0x89, 0xd9, 0xe8, 0x00, 0x00, 0x00,
            0x00,
        ];
        let (_memory, image) = image(&code, PE, false);
        let seen = states(&image);
        let (_, after_pop) = &seen[4];
        assert_eq!(after_pop.value(Reg(3)), Value::Unknown);
        let (_, pad) = seen.last().unwrap();
        assert_eq!(pad.argument(0), Value::Argument(0));
        assert_eq!(pad.value(Reg(0)), Value::Returned(Some(image.base + CODE + 9)));
    }
}
