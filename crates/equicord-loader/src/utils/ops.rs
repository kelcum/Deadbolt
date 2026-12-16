use iced_x86::{
    Code, Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess, OpKind,
    Register,
};

pub use crate::utils::arm64::Addressing;
use crate::utils::arm64::{self, Ins};
use crate::utils::image::Image;

/// A register of either ISA: 0 to 30 are general registers (x86 in iced order, rsp excluded), 31 is the
/// stack pointer, 32 to 63 vector registers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Reg(pub u8);

impl Reg {
    pub const SP: Reg = Reg(31);
    /// The arm64 zero register, always reads as 0.
    pub const ZERO: Reg = Reg(64);
    pub const COUNT: usize = 65;

    pub fn bit(self) -> u64 {
        if self.0 < 64 { 1 << self.0 } else { 0 }
    }
}

/// A memory operand. Without a base, `offset` is the absolute address. With pre-indexing the access is at
/// `base + offset` and the base becomes that address, with post-indexing it is at `base` and the base moves by
/// `offset`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mem {
    pub base: Option<Reg>,
    pub offset: i64,
    pub mode: Addressing,
}

impl Mem {
    #[cfg(test)]
    pub fn at(base: Reg, offset: i64) -> Mem {
        Mem {
            base: Some(base),
            offset,
            mode: Addressing::Offset,
        }
    }

    pub fn accessed(self) -> i64 {
        match self.mode {
            Addressing::PostIndex => 0,
            Addressing::Offset | Addressing::PreIndex => self.offset,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operand {
    Reg(Reg),
    Imm(i64),
    Mem(Mem),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Direct(usize),
    /// Through the pointer stored at this image address.
    Slot(usize),
    Register(Reg),
    Memory(Mem),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Call(Target),
    Jump(Target),
    Branch(usize),
    Return,
    Trap,
    /// `pair` is loaded from the next `size` bytes.
    Load {
        dst: Reg,
        pair: Option<Reg>,
        mem: Mem,
        size: u8,
    },
    Store {
        src: Operand,
        pair: Option<Reg>,
        mem: Mem,
        size: u8,
    },
    Address {
        dst: Reg,
        target: usize,
    },
    /// The 4 KiB page of an address, completed by a later add or load offset.
    Page {
        dst: Reg,
        page: usize,
    },
    Add {
        dst: Reg,
        src: Reg,
        imm: i64,
    },
    /// `dst = src - (amount << shift)`, as a frame too large for an immediate is reserved.
    Sub {
        dst: Reg,
        src: Reg,
        amount: Reg,
        shift: u8,
    },
    Move {
        dst: Reg,
        src: Reg,
    },
    /// For a vector register `value` is its low 64 bits.
    Immediate {
        dst: Reg,
        value: u64,
    },
    Compare {
        lhs: Operand,
        rhs: Operand,
    },
    Other,
}

/// One decoded instruction. `writes` has a bit for every register it may change, its `op` included, `reads` for
/// every register it may read. `mem` is the memory it addresses, also when `op` is `Other`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Insn {
    pub at: usize,
    pub len: usize,
    pub op: Op,
    pub writes: u64,
    pub reads: u64,
    pub mem: Option<Mem>,
}

impl Insn {
    pub fn next(&self) -> usize {
        self.at + self.len
    }
}

pub fn code(image: &Image, start: usize, end: usize) -> Vec<Insn> {
    let Some(bytes) = end.checked_sub(start).and_then(|len| image.read(start, len)) else {
        return Vec::new();
    };
    if image.arm64 {
        arm64_code(bytes, start)
    } else {
        x86_code(bytes, start)
    }
}

pub fn x86_code(bytes: &[u8], start: usize) -> Vec<Insn> {
    let mut info = InstructionInfoFactory::new();
    Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
        .into_iter()
        .map(|ins| {
            let op = x86_op(&ins);
            let used = info.info(&ins).used_registers();
            let mask = |accesses: &[OpAccess]| {
                used.iter()
                    .filter(|used| accesses.contains(&used.access()))
                    .filter_map(|used| x86_reg(used.register()))
                    .fold(0, |mask, reg| mask | reg.bit())
            };
            let writes = match op {
                Op::Call(_) | Op::Jump(_) | Op::Branch(_) | Op::Return | Op::Trap => 0,
                _ => mask(&[
                    OpAccess::Write,
                    OpAccess::CondWrite,
                    OpAccess::ReadWrite,
                    OpAccess::ReadCondWrite,
                ]),
            };
            let reads = match op {
                Op::Immediate { .. } => 0,
                _ => mask(&[
                    OpAccess::Read,
                    OpAccess::CondRead,
                    OpAccess::ReadWrite,
                    OpAccess::ReadCondWrite,
                ]),
            };
            let mem = match op {
                Op::Load { mem, .. } | Op::Store { mem, .. } => Some(mem),
                _ => (0..ins.op_count())
                    .any(|operand| ins.op_kind(operand) == OpKind::Memory)
                    .then(|| x86_mem(&ins))
                    .flatten(),
            };
            Insn {
                at: ins.ip() as usize,
                len: ins.len(),
                op,
                writes,
                reads,
                mem,
            }
        })
        .collect()
}

fn x86_reg(register: Register) -> Option<Reg> {
    let full = register.full_register();
    if full == Register::RSP {
        return Some(Reg::SP);
    }
    if full.is_gpr64() {
        return Some(Reg((full as u32 - Register::RAX as u32) as u8));
    }
    full.is_zmm()
        .then(|| Reg(32 + (full as u32 - Register::ZMM0 as u32) as u8))
}

fn x86_mem(ins: &Instruction) -> Option<Mem> {
    if ins.is_ip_rel_memory_operand() {
        return Some(Mem {
            base: None,
            offset: ins.ip_rel_memory_address() as i64,
            mode: Addressing::Offset,
        });
    }
    if ins.memory_index() != Register::None || ins.segment_prefix() != Register::None {
        return None;
    }
    let base = match ins.memory_base() {
        Register::None => None,
        base => Some(x86_reg(base)?),
    };
    Some(Mem {
        base,
        offset: ins.memory_displacement64() as i64,
        mode: Addressing::Offset,
    })
}

fn x86_operand(ins: &Instruction, operand: u32) -> Option<Operand> {
    match ins.op_kind(operand) {
        OpKind::Register => x86_reg(ins.op_register(operand)).map(Operand::Reg),
        OpKind::Memory => x86_mem(ins).map(Operand::Mem),
        OpKind::Immediate8
        | OpKind::Immediate16
        | OpKind::Immediate32
        | OpKind::Immediate64
        | OpKind::Immediate8to16
        | OpKind::Immediate8to32
        | OpKind::Immediate8to64
        | OpKind::Immediate32to64 => Some(Operand::Imm(ins.immediate(operand) as i64)),
        _ => None,
    }
}

fn x86_target(ins: &Instruction) -> Option<Target> {
    match ins.op0_kind() {
        OpKind::NearBranch64 => Some(Target::Direct(ins.near_branch_target() as usize)),
        OpKind::Register => x86_reg(ins.op0_register()).map(Target::Register),
        OpKind::Memory => match x86_mem(ins)? {
            Mem { base: None, offset, .. } => Some(Target::Slot(offset as usize)),
            mem => Some(Target::Memory(mem)),
        },
        _ => None,
    }
}

fn x86_op(ins: &Instruction) -> Op {
    let (op0, op1) = (x86_operand(ins, 0), x86_operand(ins, 1));
    let wide = |reg: Option<Operand>| matches!(reg, Some(Operand::Reg(reg)) if reg.0 < 32);
    let size = ins.memory_size().size() as u8;
    match ins.flow_control() {
        FlowControl::Call | FlowControl::IndirectCall => {
            return x86_target(ins).map_or(Op::Other, Op::Call);
        }
        FlowControl::UnconditionalBranch | FlowControl::IndirectBranch => {
            return x86_target(ins).map_or(Op::Other, Op::Jump);
        }
        FlowControl::ConditionalBranch => return Op::Branch(ins.near_branch_target() as usize),
        FlowControl::Return => return Op::Return,
        FlowControl::Interrupt | FlowControl::Exception => return Op::Trap,
        _ => {}
    }
    match (ins.mnemonic(), op0, op1) {
        (
            Mnemonic::Mov
            | Mnemonic::Movzx
            | Mnemonic::Movsx
            | Mnemonic::Movsxd
            | Mnemonic::Movups
            | Mnemonic::Movaps
            | Mnemonic::Movdqu
            | Mnemonic::Movdqa
            | Mnemonic::Movq
            | Mnemonic::Movd
            | Mnemonic::Movsd
            | Mnemonic::Movss
            | Mnemonic::Vmovups
            | Mnemonic::Vmovaps
            | Mnemonic::Vmovdqu
            | Mnemonic::Vmovdqa,
            Some(Operand::Reg(dst)),
            Some(Operand::Mem(mem)),
        ) => Op::Load {
            dst,
            pair: None,
            mem,
            size,
        },
        (
            Mnemonic::Mov
            | Mnemonic::Movups
            | Mnemonic::Movaps
            | Mnemonic::Movdqu
            | Mnemonic::Movdqa
            | Mnemonic::Movq
            | Mnemonic::Movd
            | Mnemonic::Movsd
            | Mnemonic::Movss
            | Mnemonic::Vmovups
            | Mnemonic::Vmovaps
            | Mnemonic::Vmovdqu
            | Mnemonic::Vmovdqa,
            Some(Operand::Mem(mem)),
            Some(src @ (Operand::Reg(_) | Operand::Imm(_))),
        ) => Op::Store {
            src,
            pair: None,
            mem,
            size,
        },
        (Mnemonic::Mov, Some(Operand::Reg(dst)), Some(Operand::Reg(src)))
            if ins.op0_register().is_gpr64() && ins.op1_register().is_gpr64() =>
        {
            Op::Move { dst, src }
        }
        (Mnemonic::Mov, Some(Operand::Reg(dst)), Some(Operand::Imm(value))) if wide(op0) => Op::Immediate {
            dst,
            value: value as u64 & x86_width(ins.op0_register()),
        },
        (Mnemonic::Xor, Some(Operand::Reg(dst)), Some(Operand::Reg(src)))
            if dst == src && ins.op0_register() == ins.op1_register() && !ins.op0_register().is_gpr8() =>
        {
            Op::Immediate { dst, value: 0 }
        }
        (Mnemonic::Xorps | Mnemonic::Xorpd | Mnemonic::Pxor, Some(Operand::Reg(dst)), Some(Operand::Reg(src)))
            if dst == src && dst.0 >= 32 =>
        {
            Op::Immediate { dst, value: 0 }
        }
        (Mnemonic::Vxorps | Mnemonic::Vxorpd | Mnemonic::Vpxor, Some(Operand::Reg(dst)), Some(Operand::Reg(src)))
            if dst.0 >= 32 && x86_operand(ins, 2) == Some(Operand::Reg(src)) =>
        {
            Op::Immediate { dst, value: 0 }
        }
        (Mnemonic::Lea, Some(Operand::Reg(dst)), _) if ins.op0_register().is_gpr64() => match x86_mem(ins) {
            Some(Mem { base: None, offset, .. }) => Op::Address {
                dst,
                target: offset as usize,
            },
            Some(Mem {
                base: Some(src),
                offset,
                ..
            }) => Op::Add { dst, src, imm: offset },
            None => Op::Other,
        },
        (Mnemonic::Add | Mnemonic::Sub, Some(Operand::Reg(dst)), Some(Operand::Imm(imm)))
            if ins.op0_register().is_gpr64() =>
        {
            Op::Add {
                dst,
                src: dst,
                imm: if ins.mnemonic() == Mnemonic::Sub { -imm } else { imm },
            }
        }
        (Mnemonic::Sub, Some(Operand::Reg(dst)), Some(Operand::Reg(amount)))
            if ins.op0_register().is_gpr64() && ins.op1_register().is_gpr64() =>
        {
            Op::Sub {
                dst,
                src: dst,
                amount,
                shift: 0,
            }
        }
        (Mnemonic::Push, Some(src @ (Operand::Reg(_) | Operand::Imm(_))), _) if ins.code() != Code::Pushw_imm8 => {
            Op::Store {
                src,
                pair: None,
                mem: Mem {
                    base: Some(Reg::SP),
                    offset: -8,
                    mode: Addressing::PreIndex,
                },
                size: 8,
            }
        }
        (Mnemonic::Pop, Some(Operand::Reg(dst)), _) if ins.op0_register().is_gpr64() => Op::Load {
            dst,
            pair: None,
            mem: Mem {
                base: Some(Reg::SP),
                offset: 8,
                mode: Addressing::PostIndex,
            },
            size: 8,
        },
        (Mnemonic::Cmp | Mnemonic::Test, Some(lhs), Some(rhs)) => Op::Compare { lhs, rhs },
        _ => Op::Other,
    }
}

fn x86_width(register: Register) -> u64 {
    match register.size() {
        8 => u64::MAX,
        size => (1u64 << (8 * size)) - 1,
    }
}

pub fn arm64_code(bytes: &[u8], start: usize) -> Vec<Insn> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .map(|(i, word)| {
            let at = start + 4 * i;
            let word = u32::from_le_bytes(*word);
            let ins = arm64::decode(word, at);
            let op = arm64_op(word, ins);
            Insn {
                at,
                len: 4,
                op,
                writes: arm64_writes(word, op),
                reads: arm64_reads(word, ins),
                mem: match op {
                    Op::Load { mem, .. } | Op::Store { mem, .. } => Some(mem),
                    _ => None,
                },
            }
        })
        .collect()
}

const ARM64_WIDE: u32 = 1 << 31;
const ARM64_SHIFT_AMOUNT: u32 = 0x00c0_fc00;
const ARM64_SHIFT_TYPE: u32 = 0x00c0_0000;
const ARM64_CONDITIONAL_COMPARE_MASK: u32 = 0x7fe0_0410;
const ARM64_CONDITIONAL_COMPARE: u32 = 0x7a40_0000;
const ARM64_CONDITIONAL_COMPARE_IMMEDIATE: u32 = 1 << 11;
const ARM64_HINT_MASK: u32 = 0xffff_e000;
const ARM64_HINT: u32 = 0xd503_2000;
const ARM64_MOVI_BITS_MASK: u32 = 0xbff8_fc00;
const ARM64_MOVI_BITS: u32 = 0x2f00_e400;
const ARM64_RETURN_MASK: u32 = 0xffff_fc1f;
const ARM64_RETURN: u32 = 0xd65f_0000;
const ARM64_LOAD_STORE_MASK: u32 = 0x0a00_0000;
const ARM64_LOAD_STORE: u32 = 0x0800_0000;
const ARM64_LOAD_STORE_SIMD: u32 = 1 << 26;
const ARM64_SIMD_MASK: u32 = 0x0e00_0000;
const ARM64_SIMD: u32 = 0x0e00_0000;

fn general(reg: u8) -> Reg {
    if reg == 31 { Reg::ZERO } else { Reg(reg) }
}

fn vector(reg: u8) -> Reg {
    Reg(32 + reg)
}

fn arm64_op(word: u32, ins: Ins) -> Op {
    let wide = word & ARM64_WIDE != 0;
    let loaded = |rt: u8, simd: bool| if simd { vector(rt) } else { general(rt) };
    match ins {
        Ins::Bl(target) => Op::Call(Target::Direct(target)),
        Ins::Blr(rn) => Op::Call(Target::Register(general(rn))),
        Ins::B(target) => Op::Jump(Target::Direct(target)),
        Ins::Br(rn) => Op::Jump(Target::Register(general(rn))),
        Ins::BCond { target, .. } | Ins::Cbz { target, .. } | Ins::Tbz { target, .. } => Op::Branch(target),
        Ins::Ret => Op::Return,
        Ins::Brk | Ins::Udf => Op::Trap,
        Ins::Adr { rd, target } => Op::Address {
            dst: general(rd),
            target,
        },
        Ins::Adrp { rd, page } => Op::Page { dst: general(rd), page },
        Ins::Add {
            rd,
            rn,
            imm,
            flags: false,
        } if wide => Op::Add {
            dst: Reg(rd),
            src: Reg(rn),
            imm,
        },
        Ins::Add {
            rd: 31,
            rn,
            imm,
            flags: true,
        } => Op::Compare {
            lhs: Operand::Reg(Reg(rn)),
            rhs: Operand::Imm(-imm),
        },
        Ins::AddReg {
            rd: 31,
            rn,
            rm,
            sub: true,
            flags: true,
            extended: false,
        } if word & ARM64_SHIFT_AMOUNT == 0 => Op::Compare {
            lhs: Operand::Reg(general(rn)),
            rhs: Operand::Reg(general(rm)),
        },
        Ins::AddReg {
            rd,
            rn,
            rm,
            sub: true,
            flags: false,
            extended,
        } if wide && word & ARM64_SHIFT_TYPE == 0 => {
            let (shift, dst, src) = if extended {
                ((word >> 10 & 7) as u8, Reg(rd), Reg(rn))
            } else {
                ((word >> 10 & 63) as u8, general(rd), general(rn))
            };
            Op::Sub {
                dst,
                src,
                amount: general(rm),
                shift,
            }
        }
        Ins::Load {
            rt,
            rn,
            offset,
            size,
            mode,
            simd,
        } => Op::Load {
            dst: loaded(rt, simd),
            pair: None,
            mem: Mem {
                base: Some(Reg(rn)),
                offset,
                mode,
            },
            size,
        },
        Ins::LoadPair {
            rt,
            rt2,
            rn,
            offset,
            size,
            mode,
            simd,
        } => Op::Load {
            dst: loaded(rt, simd),
            pair: Some(loaded(rt2, simd)),
            mem: Mem {
                base: Some(Reg(rn)),
                offset,
                mode,
            },
            size,
        },
        Ins::Store {
            rt,
            rn,
            offset,
            size,
            mode,
            simd,
        } => Op::Store {
            src: Operand::Reg(loaded(rt, simd)),
            pair: None,
            mem: Mem {
                base: Some(Reg(rn)),
                offset,
                mode,
            },
            size,
        },
        Ins::StorePair {
            rt,
            rt2,
            rn,
            offset,
            size,
            mode,
            simd,
        } => Op::Store {
            src: Operand::Reg(loaded(rt, simd)),
            pair: Some(loaded(rt2, simd)),
            mem: Mem {
                base: Some(Reg(rn)),
                offset,
                mode,
            },
            size,
        },
        Ins::Mov { rd, imm } if rd != 31 => Op::Immediate {
            dst: Reg(rd),
            value: imm,
        },
        Ins::MovReg { rd, rm: 31 } if rd != 31 => Op::Immediate { dst: Reg(rd), value: 0 },
        Ins::MovReg { rd, rm } if rd != 31 && wide => Op::Move {
            dst: Reg(rd),
            src: Reg(rm),
        },
        Ins::MoviBytes { rd, imm } => Op::Immediate {
            dst: vector(rd),
            value: u64::from(imm) * 0x0101_0101_0101_0101,
        },
        Ins::Other if word & ARM64_MOVI_BITS_MASK == ARM64_MOVI_BITS => {
            let bits = (word >> 11 & 0xe0) | (word >> 5 & 31);
            Op::Immediate {
                dst: vector((word & 31) as u8),
                value: (0..8)
                    .filter(|bit| bits >> bit & 1 != 0)
                    .fold(0, |value, bit| value | 0xff << (8 * bit)),
            }
        }
        Ins::Other if word & ARM64_CONDITIONAL_COMPARE_MASK == ARM64_CONDITIONAL_COMPARE => {
            let rm = (word >> 16 & 31) as u8;
            Op::Compare {
                lhs: Operand::Reg(general((word >> 5 & 31) as u8)),
                rhs: if word & ARM64_CONDITIONAL_COMPARE_IMMEDIATE == 0 {
                    Operand::Reg(general(rm))
                } else {
                    Operand::Imm(i64::from(rm))
                },
            }
        }
        _ => Op::Other,
    }
}

fn arm64_writes(word: u32, op: Op) -> u64 {
    let written = |mem: Mem| match (mem.mode, mem.base) {
        (Addressing::PreIndex | Addressing::PostIndex, Some(base)) => base.bit(),
        _ => 0,
    };
    match op {
        Op::Call(_) | Op::Jump(_) | Op::Branch(_) | Op::Return | Op::Trap | Op::Compare { .. } => 0,
        Op::Load { dst, pair, mem, .. } => dst.bit() | pair.map_or(0, Reg::bit) | written(mem),
        Op::Store { mem, .. } => written(mem),
        Op::Address { dst, .. }
        | Op::Page { dst, .. }
        | Op::Add { dst, .. }
        | Op::Sub { dst, .. }
        | Op::Move { dst, .. }
        | Op::Immediate { dst, .. } => dst.bit(),
        Op::Other if word & ARM64_HINT_MASK == ARM64_HINT || word == arm64::NOP => 0,
        Op::Other => {
            let fields = [word & 31, word >> 5 & 31, word >> 10 & 31, word >> 16 & 31];
            let general = fields
                .into_iter()
                .filter(|&reg| arm64::writes_gpr(word, reg as u8))
                .fold(0, |mask, reg| mask | 1u64 << reg);
            let sp = if arm64::writes_sp(word) { Reg::SP.bit() } else { 0 };
            general | sp | vector((word & 31) as u8).bit()
        }
    }
}

fn arm64_reads(word: u32, ins: Ins) -> u64 {
    let field = |at: u32| (word >> at & 31) as u8;
    let held = |rt: u8, simd: bool| if simd { vector(rt) } else { general(rt) }.bit();
    let base = |rn: u8| Reg(rn).bit();
    match ins {
        Ins::Adrp { .. }
        | Ins::Adr { .. }
        | Ins::Mov { .. }
        | Ins::MoviBytes { .. }
        | Ins::Bl(_)
        | Ins::B(_)
        | Ins::BCond { .. }
        | Ins::Brk
        | Ins::Udf
        | Ins::Nop => 0,
        Ins::Add { rn, .. } | Ins::Load { rn, .. } | Ins::LoadPair { rn, .. } => base(rn),
        Ins::AddReg { rn, rm, extended, .. } => general(rm).bit() | if extended { base(rn) } else { general(rn).bit() },
        Ins::LoadIndexed { rn, rm, .. } => base(rn) | general(rm).bit(),
        Ins::Store { rt, rn, simd, .. } => base(rn) | held(rt, simd),
        Ins::StoreIndexed { rt, rn, rm, simd, .. } => base(rn) | general(rm).bit() | held(rt, simd),
        Ins::StorePair { rt, rt2, rn, simd, .. } => base(rn) | held(rt, simd) | held(rt2, simd),
        Ins::MovReg { rm: rn, .. }
        | Ins::And { rn, .. }
        | Ins::Movk { rd: rn, .. }
        | Ins::Br(rn)
        | Ins::Blr(rn)
        | Ins::Cbz { rt: rn, .. }
        | Ins::Tbz { rt: rn, .. } => general(rn).bit(),
        Ins::Csel { rn, rm, .. } | Ins::Csinc { rn, rm, .. } | Ins::Csneg { rn, rm, .. } => {
            general(rn).bit() | general(rm).bit()
        }
        Ins::Ret if word & ARM64_RETURN_MASK == ARM64_RETURN => general(field(5)).bit(),
        Ins::Ret => Reg(30).bit(),
        Ins::Other if word & ARM64_HINT_MASK == ARM64_HINT => 0,
        Ins::Other if word & ARM64_LOAD_STORE_MASK == ARM64_LOAD_STORE => {
            let simd = word & ARM64_LOAD_STORE_SIMD != 0;
            base(field(5)) | general(field(16)).bit() | held(field(0), simd) | held(field(10), simd)
        }
        Ins::Other if word & ARM64_SIMD_MASK == ARM64_SIMD => [0, 5, 10, 16]
            .into_iter()
            .fold(general(field(5)).bit(), |mask, at| mask | vector(field(at)).bit()),
        Ins::Other => [0, 5, 10, 16]
            .into_iter()
            .fold(0, |mask, at| mask | general(field(at)).bit()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: usize = 0x1000;

    fn x86(bytes: &[u8]) -> Vec<Op> {
        x86_code(bytes, AT).into_iter().map(|insn| insn.op).collect()
    }

    fn arm64(words: &[u32]) -> Vec<Op> {
        let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        arm64_code(&bytes, AT).into_iter().map(|insn| insn.op).collect()
    }

    #[test]
    fn x86_moves_loads_and_stores_decode_to_the_shared_form() {
        // ASM: mov rax, [rcx+0x10], mov [rsp+0x20], rcx, mov rsi, rdx, mov ecx, 0x160, xor edx, edx
        let ops = x86(&[
            0x48, 0x8b, 0x41, 0x10, 0x48, 0x89, 0x4c, 0x24, 0x20, 0x48, 0x89, 0xd6, 0xb9, 0x60, 0x01, 0x00, 0x00, 0x31,
            0xd2,
        ]);
        assert_eq!(
            ops,
            [
                Op::Load {
                    dst: Reg(0),
                    pair: None,
                    mem: Mem::at(Reg(1), 0x10),
                    size: 8
                },
                Op::Store {
                    src: Operand::Reg(Reg(1)),
                    pair: None,
                    mem: Mem::at(Reg::SP, 0x20),
                    size: 8
                },
                Op::Move {
                    dst: Reg(6),
                    src: Reg(2)
                },
                Op::Immediate {
                    dst: Reg(1),
                    value: 0x160
                },
                Op::Immediate { dst: Reg(2), value: 0 },
            ]
        );
    }

    #[test]
    fn x86_flow_and_stack_ops_decode_to_the_shared_form() {
        // ASM: push rbx, sub rsp, 0x28, lea rax, [rip+0x10], call +0, cmp rax, [rbx+0x30], je +0, pop rbx, ret
        let code = x86_code(
            &[
                0x53, 0x48, 0x83, 0xec, 0x28, 0x48, 0x8d, 0x05, 0x10, 0x00, 0x00, 0x00, 0xe8, 0x00, 0x00, 0x00, 0x00,
                0x48, 0x3b, 0x43, 0x30, 0x74, 0x00, 0x5b, 0xc3,
            ],
            AT,
        );
        let ops: Vec<Op> = code.iter().map(|insn| insn.op).collect();
        assert_eq!(
            ops,
            [
                Op::Store {
                    src: Operand::Reg(Reg(3)),
                    pair: None,
                    mem: Mem {
                        base: Some(Reg::SP),
                        offset: -8,
                        mode: Addressing::PreIndex
                    },
                    size: 8
                },
                Op::Add {
                    dst: Reg::SP,
                    src: Reg::SP,
                    imm: -0x28
                },
                Op::Address {
                    dst: Reg(0),
                    target: AT + 12 + 0x10
                },
                Op::Call(Target::Direct(AT + 17)),
                Op::Compare {
                    lhs: Operand::Reg(Reg(0)),
                    rhs: Operand::Mem(Mem::at(Reg(3), 0x30))
                },
                Op::Branch(AT + 23),
                Op::Load {
                    dst: Reg(3),
                    pair: None,
                    mem: Mem {
                        base: Some(Reg::SP),
                        offset: 8,
                        mode: Addressing::PostIndex
                    },
                    size: 8
                },
                Op::Return,
            ]
        );
        assert_eq!(code[0].writes, Reg::SP.bit());
        assert_eq!(code[3].writes, 0);
        assert_eq!(code[6].writes, Reg(3).bit() | Reg::SP.bit());
    }

    #[test]
    fn x86_instructions_outside_the_shared_form_name_what_they_write() {
        // ASM: mov al, [rcx+rdx*8], imul rcx, rdx
        let code = x86_code(&[0x8a, 0x04, 0xd1, 0x48, 0x0f, 0xaf, 0xca], AT);
        assert_eq!(code[0].op, Op::Other);
        assert_eq!(code[0].writes, Reg(0).bit());
        assert_eq!(code[1].op, Op::Other);
        assert_eq!(code[1].writes, Reg(1).bit());
    }

    #[test]
    fn arm64_loads_stores_and_moves_decode_to_the_shared_form() {
        // ASM: ldr x0, [x1, #8], str x1, [sp, #0x18], stp x29, x30, [sp, #-16]!, mov x19, x1, mov w1, #5,
        // ldp x1, x2, [x19, #0x50], str xzr, [x0]
        let ops = arm64(&[
            0xf940_0420,
            0xf900_0fe1,
            0xa9bf_7bfd,
            0xaa01_03f3,
            0x5280_00a1,
            0xa945_0a61,
            0xf900_001f,
        ]);
        assert_eq!(
            ops,
            [
                Op::Load {
                    dst: Reg(0),
                    pair: None,
                    mem: Mem::at(Reg(1), 8),
                    size: 8
                },
                Op::Store {
                    src: Operand::Reg(Reg(1)),
                    pair: None,
                    mem: Mem::at(Reg::SP, 0x18),
                    size: 8
                },
                Op::Store {
                    src: Operand::Reg(Reg(29)),
                    pair: Some(Reg(30)),
                    mem: Mem {
                        base: Some(Reg::SP),
                        offset: -16,
                        mode: Addressing::PreIndex
                    },
                    size: 8
                },
                Op::Move {
                    dst: Reg(19),
                    src: Reg(1)
                },
                Op::Immediate { dst: Reg(1), value: 5 },
                Op::Load {
                    dst: Reg(1),
                    pair: Some(Reg(2)),
                    mem: Mem::at(Reg(19), 0x50),
                    size: 8
                },
                Op::Store {
                    src: Operand::Reg(Reg::ZERO),
                    pair: None,
                    mem: Mem::at(Reg(0), 0),
                    size: 8
                },
            ]
        );
    }

    #[test]
    fn arm64_flow_compares_and_addresses_decode_to_the_shared_form() {
        let adrp = arm64::encode_adrp(AT, 8, 0x5000).unwrap();
        let add = arm64::encode_add_imm(8, 8, 0x10).unwrap();
        // ASM: adrp x8, 0x5000, add x8, x8, #0x10, sub sp, sp, #0x20, cmp x1, x9, ccmp x1, x9, #0, ne, cmp x0, #7,
        // bl +8, b.eq +8, ret
        let ops = arm64(&[
            adrp,
            add,
            0xd100_83ff,
            0xeb09_003f,
            0xfa49_1020,
            0xf100_1c1f,
            0x9400_0002,
            0x5400_0040,
            0xd65f_03c0,
        ]);
        assert_eq!(
            ops,
            [
                Op::Page {
                    dst: Reg(8),
                    page: 0x5000
                },
                Op::Add {
                    dst: Reg(8),
                    src: Reg(8),
                    imm: 0x10
                },
                Op::Add {
                    dst: Reg::SP,
                    src: Reg::SP,
                    imm: -0x20
                },
                Op::Compare {
                    lhs: Operand::Reg(Reg(1)),
                    rhs: Operand::Reg(Reg(9))
                },
                Op::Compare {
                    lhs: Operand::Reg(Reg(1)),
                    rhs: Operand::Reg(Reg(9))
                },
                Op::Compare {
                    lhs: Operand::Reg(Reg(0)),
                    rhs: Operand::Imm(7)
                },
                Op::Call(Target::Direct(AT + 6 * 4 + 8)),
                Op::Branch(AT + 7 * 4 + 8),
                Op::Return,
            ]
        );
    }

    #[test]
    fn arm64_instructions_outside_the_shared_form_name_what_they_write() {
        // ASM: csel x3, x4, x5, eq, ldr x6, [x7, x8], stp x1, x2, [x9], #16
        let bytes: Vec<u8> = [0x9a85_0083u32, 0xf868_68e6, 0xa881_0921]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let code = arm64_code(&bytes, AT);
        assert_eq!((code[0].op, code[0].writes & 0xffff_ffff), (Op::Other, Reg(3).bit()));
        assert_eq!((code[1].op, code[1].writes & 0xffff_ffff), (Op::Other, Reg(6).bit()));
        assert_eq!(code[2].writes, Reg(9).bit());
    }

    #[test]
    fn x86_reads_name_the_registers_an_instruction_reads() {
        // ASM: mov rax, [rcx+0x10], mov [rsp+0x20], rcx, xor edx, edx, add rax, rdx, cmp rax, [rbx+0x30], call rax
        let code = x86_code(
            &[
                0x48, 0x8b, 0x41, 0x10, 0x48, 0x89, 0x4c, 0x24, 0x20, 0x31, 0xd2, 0x48, 0x01, 0xd0, 0x48, 0x3b, 0x43,
                0x30, 0xff, 0xd0,
            ],
            AT,
        );
        let reads: Vec<u64> = code.iter().map(|insn| insn.reads).collect();
        assert_eq!(
            reads[..5],
            [
                Reg(1).bit(),
                Reg(1).bit() | Reg::SP.bit(),
                0,
                Reg(0).bit() | Reg(2).bit(),
                Reg(0).bit() | Reg(3).bit(),
            ]
        );
        assert_eq!(reads[5] & !Reg::SP.bit(), Reg(0).bit());
    }

    #[test]
    fn arm64_reads_name_the_registers_an_instruction_reads() {
        // ASM: ldr x0, [x1, #8], str x1, [sp, #0x18], stp x29, x30, [sp, #-16]!, csel x3, x4, x5, eq, mov w1, #5,
        // cbz x0, +12, blr x9, ret, madd x0, x1, x2, x3
        let bytes: Vec<u8> = [
            0xf940_0420u32,
            0xf900_0fe1,
            0xa9bf_7bfd,
            0x9a85_0083,
            0x5280_00a1,
            0xb400_0060,
            0xd63f_0120,
            0xd65f_03c0,
            0x9b02_0c20,
        ]
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect();
        let code = arm64_code(&bytes, AT);
        let reads: Vec<u64> = code.iter().map(|insn| insn.reads).collect();
        assert_eq!(
            reads[..8],
            [
                Reg(1).bit(),
                Reg(1).bit() | Reg::SP.bit(),
                Reg(29).bit() | Reg(30).bit() | Reg::SP.bit(),
                Reg(4).bit() | Reg(5).bit(),
                0,
                Reg(0).bit(),
                Reg(9).bit(),
                Reg(30).bit(),
            ]
        );
        let sources = Reg(1).bit() | Reg(2).bit() | Reg(3).bit();
        assert_eq!(reads[8] & sources, sources);
    }

    #[test]
    fn vector_immediates_decode_to_the_shared_form_on_both_isas() {
        // ASM: xorps xmm0, xmm0, pxor xmm1, xmm1, vxorps xmm2, xmm2, xmm2, xorps xmm3, xmm4
        let ops = x86(&[
            0x0f, 0x57, 0xc0, 0x66, 0x0f, 0xef, 0xc9, 0xc5, 0xe8, 0x57, 0xd2, 0x0f, 0x57, 0xdc,
        ]);
        assert_eq!(
            ops,
            [
                Op::Immediate { dst: Reg(32), value: 0 },
                Op::Immediate { dst: Reg(33), value: 0 },
                Op::Immediate { dst: Reg(34), value: 0 },
                Op::Other,
            ]
        );
        // ASM: movi v0.16b, #4, movi v1.2d, #0, movi v2.2d, #0xff00ff00ff00ff00, movi d3, #0xff
        let ops = arm64(&[0x4f00_e480, 0x6f00_e401, 0x6f05_e542, 0x2f00_e423]);
        assert_eq!(
            ops,
            [
                Op::Immediate {
                    dst: Reg(32),
                    value: 0x0404_0404_0404_0404
                },
                Op::Immediate { dst: Reg(33), value: 0 },
                Op::Immediate {
                    dst: Reg(34),
                    value: 0xff00_ff00_ff00_ff00
                },
                Op::Immediate {
                    dst: Reg(35),
                    value: 0xff
                },
            ]
        );
    }
}
