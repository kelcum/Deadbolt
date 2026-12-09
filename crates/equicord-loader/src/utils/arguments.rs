// How many arguments an x86-64 function reads. The first ones come in registers (four on
// Windows x64, six in the System V ABI of Linux and macOS), so only a read of the caller's
// frame above the return address (and the Windows shadow space) shows a later one.

use std::cmp::Ordering;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use iced_x86::{
    Code, Decoder, DecoderOptions, Instruction, InstructionInfoFactory, Mnemonic, OpAccess, OpKind, Register,
};

use crate::utils::image::{Arch, Format, Image};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Abi {
    Win64,
    SysV,
}

impl Abi {
    fn registers(self) -> usize {
        match self {
            Abi::Win64 => 4,
            Abi::SysV => 6,
        }
    }

    fn first_stack_argument(self) -> i64 {
        match self {
            Abi::Win64 => 0x28,
            Abi::SysV => 8,
        }
    }

    fn stack_probe(self) -> Option<&'static [u8]> {
        match self {
            Abi::Win64 => Some(&CHKSTK),
            Abi::SysV => None,
        }
    }

    fn volatile(self) -> &'static [Register] {
        match self {
            Abi::Win64 => &[
                Register::RAX,
                Register::RCX,
                Register::RDX,
                Register::R8,
                Register::R9,
                Register::R10,
                Register::R11,
            ],
            Abi::SysV => &[
                Register::RAX,
                Register::RCX,
                Register::RDX,
                Register::RSI,
                Register::RDI,
                Register::R8,
                Register::R9,
                Register::R10,
                Register::R11,
            ],
        }
    }
}

pub struct Holding {
    abi: Abi,
    info: InstructionInfoFactory,
    registers: Vec<Register>,
}

impl Holding {
    pub fn new(source: Register, abi: Abi) -> Self {
        Self {
            abi,
            info: InstructionInfoFactory::new(),
            registers: vec![source.full_register()],
        }
    }

    pub fn holds(&self, register: Register) -> bool {
        self.registers.contains(&register.full_register())
    }

    pub fn step(&mut self, ins: &Instruction) {
        let copy = matches!(ins.code(), Code::Mov_r64_rm64 | Code::Mov_rm64_r64)
            && ins.op0_kind() == OpKind::Register
            && ins.op1_kind() == OpKind::Register
            && self.holds(ins.op1_register());
        if ins.mnemonic() == Mnemonic::Call {
            let volatile = self.abi.volatile();
            self.registers.retain(|register| !volatile.contains(register));
        }
        for used in self.info.info(ins).used_registers() {
            if matches!(
                used.access(),
                OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite
            ) {
                let written = used.register().full_register();
                self.registers.retain(|&register| register != written);
            }
        }
        if copy {
            self.registers.push(ins.op0_register());
        }
    }
}

// ASM: the whole of MSVC's __chkstk, which a Windows function calls with its frame size in eax.
const CHKSTK: [u8; 78] = [
    0x48, 0x83, 0xEC, 0x10, 0x4C, 0x89, 0x14, 0x24, 0x4C, 0x89, 0x5C, 0x24, 0x08, 0x4D, 0x33, 0xDB, 0x4C, 0x8D, 0x54,
    0x24, 0x18, 0x4C, 0x2B, 0xD0, 0x4D, 0x0F, 0x42, 0xD3, 0x65, 0x4C, 0x8B, 0x1C, 0x25, 0x10, 0x00, 0x00, 0x00, 0x4D,
    0x3B, 0xD3, 0x73, 0x16, 0x66, 0x41, 0x81, 0xE2, 0x00, 0xF0, 0x4D, 0x8D, 0x9B, 0x00, 0xF0, 0xFF, 0xFF, 0x41, 0xC6,
    0x03, 0x00, 0x4D, 0x3B, 0xD3, 0x75, 0xF0, 0x4C, 0x8B, 0x14, 0x24, 0x4C, 0x8B, 0x5C, 0x24, 0x08, 0x48, 0x83, 0xC4,
    0x10, 0xC3,
];

const PAGE: i64 = 0x1000;

#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    Arm64,
    NotAFunctionStart(usize),
    OutsideImage,
    Undecodable(usize),
    TailJump { at: usize, target: usize },
    CallInsideFunction { at: usize, target: usize },
    BranchOutsideBody { at: usize, target: usize },
    NotStackProbe { at: usize, target: usize },
    UnknownStackChange(usize),
    PushInPrologue(usize),
    FrameDiffersAtBranch(usize),
    MixedFramePointer(usize),
    IndirectJumpFramePointer(usize),
    UnsettledFramePointer(usize),
    UnfollowedFramePointerWrite(usize),
    FrameUnderflow(usize),
    StackReadAfterRestore(usize),
    BranchAfterRestore(usize),
    FramePointerAfterRestore(usize),
    IndexedStackRead(usize),
    Fewer { found: usize, forwarded: usize },
    More { found: usize, forwarded: usize },
}

impl Refusal {
    pub fn describe(&self, what: &str) -> String {
        match self {
            Refusal::Arm64 => format!("{what} is arm64 code, and the argument check reads only x86-64 code."),
            Refusal::NotAFunctionStart(at) => format!("{what} at {at:#x} is not the start of a function."),
            Refusal::OutsideImage => format!("{what} lies outside the image."),
            Refusal::Undecodable(at) => format!("{what} has bytes at {at:#x} that do not decode."),
            Refusal::TailJump { at, target } => format!(
                "{what} jumps out of the function at {at:#x} to {target:#x}, where the argument check cannot follow."
            ),
            Refusal::CallInsideFunction { at, target } => format!(
                "{what} calls into its own body at {at:#x}, to {target:#x}, where the argument check cannot follow."
            ),
            Refusal::BranchOutsideBody { at, target } => format!(
                "{what} branches at {at:#x} to {target:#x}, which is not the start of an instruction in its body."
            ),
            Refusal::NotStackProbe { at, target } => format!(
                "{what} reserves its stack at {at:#x} through a call to {target:#x}, which is not the stack probe."
            ),
            Refusal::UnknownStackChange(at) => {
                format!("{what} moves the stack pointer at {at:#x} in a way the argument check does not follow.")
            }
            Refusal::PushInPrologue(at) => {
                format!("{what} pushes something other than a register at {at:#x} before its body starts.")
            }
            Refusal::FrameDiffersAtBranch(at) => {
                format!("{what} branches, or is branched to, at {at:#x} with a stack depth other than its body's.")
            }
            Refusal::MixedFramePointer(at) => {
                format!("{what} reads through rbp at {at:#x}, where its paths disagree on what rbp points at.")
            }
            Refusal::IndirectJumpFramePointer(at) => {
                format!("{what} reads through rbp at {at:#x}, where an indirect jump may land with another rbp.")
            }
            Refusal::UnsettledFramePointer(at) => {
                format!("{what} branches back to {at:#x} with an rbp the argument check could not settle.")
            }
            Refusal::UnfollowedFramePointerWrite(at) => format!(
                "{what} changes rbp at {at:#x}, while rbp points into its frame, in a way the argument check does not follow."
            ),
            Refusal::FrameUnderflow(at) => format!("{what} releases more stack at {at:#x} than it reserved."),
            Refusal::StackReadAfterRestore(at) => {
                format!("{what} reads the stack at {at:#x} after restoring the stack pointer from rbp.")
            }
            Refusal::BranchAfterRestore(at) => {
                format!("{what} branches, or is branched to, at {at:#x} after restoring the stack pointer from rbp.")
            }
            Refusal::FramePointerAfterRestore(at) => {
                format!("{what} sets rbp from the stack pointer at {at:#x} after restoring the stack pointer from rbp.")
            }
            Refusal::IndexedStackRead(at) => {
                format!("{what} reads the stack through an index register at {at:#x}.")
            }
            Refusal::Fewer { found, forwarded } => {
                format!("{what} reads {found} arguments, fewer than the {forwarded} its hook passes on.")
            }
            Refusal::More { found, forwarded } => {
                format!("{what} reads {found} arguments, more than the {forwarded} its hook passes on.")
            }
        }
    }
}

pub fn abi(image: &Image) -> Result<Abi, Refusal> {
    match image.arch {
        Arch::Arm64 => Err(Refusal::Arm64),
        Arch::X64 => match image.format {
            Format::Pe => Ok(Abi::Win64),
            Format::Elf | Format::MachO | Format::Raw => Ok(Abi::SysV),
        },
    }
}

pub fn stack_probe(image: &Image, abi: Abi) -> impl Fn(usize) -> bool + '_ {
    move |at| {
        abi.stack_probe()
            .is_some_and(|probe| image.read(at, probe.len()) == Some(probe))
    }
}

fn is_register(ins: &Instruction, operand: u32, register: Register) -> bool {
    ins.op_kind(operand) == OpKind::Register && ins.op_register(operand) == register
}

fn immediate(ins: &Instruction, operand: u32) -> Option<i64> {
    matches!(ins.op_kind(operand), OpKind::Immediate8to64 | OpKind::Immediate32to64)
        .then(|| ins.immediate(operand) as i64)
}

fn rsp_reserved_by(ins: &Instruction) -> Option<i64> {
    (ins.mnemonic() == Mnemonic::Sub && is_register(ins, 0, Register::RSP))
        .then(|| immediate(ins, 1))
        .flatten()
}

fn leaves_function(ins: &Instruction, function: &Range<usize>) -> Option<usize> {
    let target = ins.near_branch_target() as usize;
    (ins.op0_kind() == OpKind::NearBranch64 && ins.mnemonic() != Mnemonic::Call && !function.contains(&target))
        .then_some(target)
}

fn calls_inside_function(ins: &Instruction, function: &Range<usize>) -> Option<usize> {
    let target = ins.near_branch_target() as usize;
    (ins.op0_kind() == OpKind::NearBranch64
        && ins.mnemonic() == Mnemonic::Call
        && target != function.start
        && function.contains(&target))
    .then_some(target)
}

fn branches_conditionally(ins: &Instruction) -> bool {
    ins.is_jcc_short_or_near() || ins.is_jcx_short() || ins.is_loop() || ins.is_loopcc()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RbpWrite {
    Untouched,
    Replaced,
    Unfollowed,
}

fn rbp_write(info: &mut InstructionInfoFactory, ins: &Instruction) -> RbpWrite {
    if ins.mnemonic() == Mnemonic::Leave {
        return RbpWrite::Replaced;
    }
    let (mut read, mut written) = (false, false);
    for used in info.info(ins).used_registers() {
        if used.register().full_register() != Register::RBP {
            continue;
        }
        match used.access() {
            OpAccess::Write => written = true,
            OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite => return RbpWrite::Unfollowed,
            _ => read = true,
        }
    }
    match (written, read) {
        (false, _) => RbpWrite::Untouched,
        (true, false) => RbpWrite::Replaced,
        (true, true) => RbpWrite::Unfollowed,
    }
}

struct Reserved {
    size: i64,
    instructions: usize,
}

fn probe_call(next: &[Instruction], probe: &dyn Fn(usize) -> bool) -> Result<Option<Reserved>, Refusal> {
    let [mov, call, sub, ..] = next else {
        return Ok(None);
    };
    if mov.code() != Code::Mov_r32_imm32
        || mov.op0_register() != Register::EAX
        || call.code() != Code::Call_rel32_64
        || sub.code() != Code::Sub_rm64_r64
        || !is_register(sub, 0, Register::RSP)
        || sub.op1_register() != Register::RAX
    {
        return Ok(None);
    }
    let target = call.near_branch_target() as usize;
    if !probe(target) {
        return Err(Refusal::NotStackProbe {
            at: call.ip() as usize,
            target,
        });
    }
    Ok(Some(Reserved {
        size: i64::from(mov.immediate32()),
        instructions: 3,
    }))
}

fn probed_page(next: &[Instruction]) -> Option<Reserved> {
    let [sub, store, then, ..] = next else {
        return None;
    };
    (rsp_reserved_by(sub) == Some(PAGE)
        && store.code() == Code::Mov_rm64_imm32
        && store.memory_base() == Register::RSP
        && store.memory_index() == Register::None
        && store.memory_displacement64() == 0
        && store.immediate(1) == 0
        && rsp_reserved_by(then).is_some())
    .then_some(Reserved {
        size: PAGE,
        instructions: 2,
    })
}

fn reserved_frame(
    next: &[Instruction],
    targets: &HashSet<u64>,
    probe: &dyn Fn(usize) -> bool,
) -> Result<Option<Reserved>, Refusal> {
    let reserved = match probe_call(next, probe)? {
        Some(reserved) => Some(reserved),
        None => probed_page(next),
    };
    Ok(reserved.filter(|reserved| {
        next[1..reserved.instructions]
            .iter()
            .all(|ins| !targets.contains(&ins.ip()))
    }))
}

enum Effect {
    PushRegister,
    PushValue,
    Pop,
    Reserve(i64),
    Release(i64),
    FramePointerAt(i64),
    FramePointerCopy,
    RestoreFromFramePointer,
    OtherStackChange,
    Jump(Option<u64>),
    ConditionalJump(u64),
    Exit,
    Other,
}

fn branch_target(ins: &Instruction) -> Option<u64> {
    (ins.op0_kind() == OpKind::NearBranch64).then(|| ins.near_branch_target())
}

fn effect(ins: &Instruction) -> Effect {
    let into = |register| is_register(ins, 0, register);
    match ins.mnemonic() {
        Mnemonic::Push | Mnemonic::Pop | Mnemonic::Pushf | Mnemonic::Popf
            if ins.stack_pointer_increment().abs() != 8 =>
        {
            Effect::OtherStackChange
        }
        Mnemonic::Pushfq | Mnemonic::Enter => Effect::OtherStackChange,
        Mnemonic::Push => match ins.op0_kind() {
            OpKind::Register => Effect::PushRegister,
            _ => Effect::PushValue,
        },
        Mnemonic::Pop if !into(Register::RSP) => Effect::Pop,
        Mnemonic::Popfq => Effect::Pop,
        Mnemonic::Leave => Effect::RestoreFromFramePointer,
        Mnemonic::Sub if into(Register::RSP) => immediate(ins, 1).map_or(Effect::OtherStackChange, Effect::Reserve),
        Mnemonic::Add if into(Register::RSP) => immediate(ins, 1).map_or(Effect::OtherStackChange, Effect::Release),
        Mnemonic::Lea
            if into(Register::RBP) && ins.memory_base() == Register::RSP && ins.memory_index() == Register::None =>
        {
            Effect::FramePointerAt(ins.memory_displacement64() as i64)
        }
        Mnemonic::Mov if into(Register::RBP) && ins.op1_register() == Register::RSP => Effect::FramePointerCopy,
        Mnemonic::Mov | Mnemonic::Lea
            if into(Register::RSP) && (ins.memory_base() == Register::RBP || ins.op1_register() == Register::RBP) =>
        {
            Effect::RestoreFromFramePointer
        }
        _ if into(Register::RSP) => Effect::OtherStackChange,
        Mnemonic::Jmp => Effect::Jump(branch_target(ins)),
        Mnemonic::Ret | Mnemonic::Ud2 | Mnemonic::Int3 => Effect::Exit,
        _ if branches_conditionally(ins) => Effect::ConditionalJump(ins.near_branch_target()),
        _ => Effect::Other,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FramePointer {
    Absent,
    At(i64),
    Mixed,
}

impl FramePointer {
    fn merge(self, other: FramePointer) -> FramePointer {
        if self == other {
            self
        } else {
            FramePointer::Mixed
        }
    }
}

#[derive(Clone, Copy)]
struct Frame {
    depth: i64,
    base: FramePointer,
}

#[derive(Clone, Copy)]
enum Phase {
    Prologue,
    Body { entry: Frame },
    Restored { entry: Frame },
}

enum Stop {
    Refused(Refusal),
    Mixed(u64),
    Indirect(FramePointer),
}

impl From<Refusal> for Stop {
    fn from(refusal: Refusal) -> Stop {
        Stop::Refused(refusal)
    }
}

struct Reader<'a> {
    abi: Abi,
    function: Range<usize>,
    targets: &'a HashSet<u64>,
    starts: &'a HashSet<u64>,
    mixed: &'a HashSet<u64>,
    indirect: Option<FramePointer>,
    probe: &'a dyn Fn(usize) -> bool,
    info: InstructionInfoFactory,
    phase: Phase,
    frame: Frame,
    body_start: u64,
    arriving: HashMap<u64, FramePointer>,
    reachable: bool,
    highest: usize,
}

impl Reader<'_> {
    fn start_body(&mut self, base: FramePointer) -> Frame {
        let entry = Frame {
            depth: self.frame.depth,
            base,
        };
        self.phase = Phase::Body { entry };
        entry
    }

    fn landing(&self, base: FramePointer) -> FramePointer {
        self.indirect.map_or(base, |indirect| indirect.merge(base))
    }

    fn jump_indirect(&self) -> Result<(), Stop> {
        let landing = self.landing(self.frame.base);
        if self.indirect == Some(landing) {
            Ok(())
        } else {
            Err(Stop::Indirect(landing))
        }
    }

    fn branch(&self, entry: Frame, at: usize) -> Result<(), Refusal> {
        if let Phase::Restored { .. } = self.phase {
            Err(Refusal::BranchAfterRestore(at))
        } else if self.frame.depth == entry.depth {
            Ok(())
        } else {
            Err(Refusal::FrameDiffersAtBranch(at))
        }
    }

    fn reach(&mut self, target: u64, at: usize) -> Result<(), Stop> {
        if target < self.body_start || !self.starts.contains(&target) {
            return Err(Refusal::BranchOutsideBody {
                at,
                target: target as usize,
            }
            .into());
        }
        match self.arriving.entry(target) {
            Entry::Occupied(mut known) => {
                let merged = known.get().merge(self.frame.base);
                if merged != *known.get() {
                    if target <= at as u64 {
                        return Err(Stop::Mixed(target));
                    }
                    known.insert(merged);
                }
            }
            Entry::Vacant(slot) => {
                slot.insert(self.frame.base);
            }
        }
        Ok(())
    }

    fn arrive(&mut self, at: usize, entry: Frame) -> Result<(), Stop> {
        let ip = at as u64;
        let base = if self.targets.contains(&ip) {
            let falling = if self.reachable {
                self.branch(entry, at)?;
                Some(self.frame.base)
            } else {
                None
            };
            let base = match (falling, self.arriving.get(&ip).copied()) {
                (Some(falling), Some(recorded)) => falling.merge(recorded),
                (Some(base), None) | (None, Some(base)) => base,
                (None, None) => self.indirect.unwrap_or(entry.base),
            };
            let base = if self.mixed.contains(&ip) {
                FramePointer::Mixed
            } else {
                base
            };
            self.arriving.insert(ip, base);
            base
        } else if !self.reachable {
            self.indirect.unwrap_or(entry.base)
        } else {
            return Ok(());
        };
        self.frame = Frame {
            depth: entry.depth,
            base,
        };
        self.phase = Phase::Body { entry };
        self.reachable = true;
        Ok(())
    }

    fn prologue_step(&mut self, effect: Effect, at: usize, base_before: FramePointer) -> Result<i64, Stop> {
        match effect {
            Effect::PushRegister => self.frame.depth += 8,
            Effect::Reserve(size) => self.frame.depth += size,
            Effect::PushValue => return Err(Refusal::PushInPrologue(at).into()),
            Effect::Release(_) | Effect::RestoreFromFramePointer | Effect::OtherStackChange => {
                return Err(Refusal::UnknownStackChange(at).into())
            }
            Effect::FramePointerAt(displacement) => {
                self.frame.base = FramePointer::At(self.frame.depth - displacement);
                self.start_body(self.frame.base);
            }
            Effect::FramePointerCopy => self.frame.base = FramePointer::At(self.frame.depth),
            Effect::Pop => {
                self.start_body(base_before);
                self.frame.depth -= 8;
            }
            Effect::Jump(_) | Effect::ConditionalJump(_) | Effect::Exit | Effect::Other => {
                let entry = self.start_body(self.frame.base);
                return self.body_step(effect, at, entry);
            }
        }
        Ok(0)
    }

    fn body_step(&mut self, effect: Effect, at: usize, entry: Frame) -> Result<i64, Stop> {
        let mut after = 0;
        match effect {
            Effect::PushRegister | Effect::PushValue => after = 8,
            Effect::Pop => self.frame.depth -= 8,
            Effect::Reserve(size) => after = size,
            Effect::Release(size) => self.frame.depth -= size,
            Effect::FramePointerAt(_) | Effect::FramePointerCopy if matches!(self.phase, Phase::Restored { .. }) => {
                return Err(Refusal::FramePointerAfterRestore(at).into())
            }
            Effect::FramePointerAt(displacement) => self.frame.base = FramePointer::At(self.frame.depth - displacement),
            Effect::FramePointerCopy => self.frame.base = FramePointer::At(self.frame.depth),
            Effect::RestoreFromFramePointer => self.phase = Phase::Restored { entry },
            Effect::OtherStackChange => return Err(Refusal::UnknownStackChange(at).into()),
            Effect::Jump(target) => {
                self.branch(entry, at)?;
                match target {
                    Some(target) => self.reach(target, at)?,
                    None => self.jump_indirect()?,
                }
                self.reachable = false;
            }
            Effect::Exit => self.reachable = false,
            Effect::ConditionalJump(target) => {
                self.branch(entry, at)?;
                self.reach(target, at)?;
            }
            Effect::Other => {}
        }
        Ok(after)
    }

    fn count_read(&mut self, ins: &Instruction, at: usize, base_before: FramePointer) -> Result<(), Refusal> {
        if !(0..ins.op_count()).any(|operand| ins.op_kind(operand) == OpKind::Memory) {
            return Ok(());
        }
        let below = match ins.memory_base() {
            Register::RSP if matches!(self.phase, Phase::Restored { .. }) => {
                return Err(Refusal::StackReadAfterRestore(at))
            }
            Register::RSP => self.frame.depth,
            Register::RBP => match (base_before, self.landing(base_before)) {
                (_, FramePointer::At(base)) => base,
                (_, FramePointer::Absent) => return Ok(()),
                (FramePointer::Mixed, FramePointer::Mixed) => return Err(Refusal::MixedFramePointer(at)),
                (FramePointer::Absent | FramePointer::At(_), FramePointer::Mixed) => {
                    return Err(Refusal::IndirectJumpFramePointer(at))
                }
            },
            _ => return Ok(()),
        };
        if ins.memory_index() != Register::None {
            return Err(Refusal::IndexedStackRead(at));
        }
        let top = ins.memory_displacement64() as i64 - below + ins.memory_size().size().max(1) as i64 - 1;
        let first = self.abi.first_stack_argument();
        if top >= first {
            self.highest = self
                .highest
                .max(self.abi.registers() + 1 + ((top - first) / 8) as usize);
        }
        Ok(())
    }

    fn step(&mut self, next: &[Instruction]) -> Result<usize, Stop> {
        let ins = &next[0];
        let at = ins.ip() as usize;
        if ins.is_invalid() {
            return Err(Refusal::Undecodable(at).into());
        }
        if let Some(target) = leaves_function(ins, &self.function) {
            return Err(Refusal::TailJump { at, target }.into());
        }
        if let Some(target) = calls_inside_function(ins, &self.function) {
            return Err(Refusal::CallInsideFunction { at, target }.into());
        }
        match self.phase {
            Phase::Prologue => {
                if let Some(reserved) = reserved_frame(next, self.targets, self.probe)? {
                    self.frame.depth += reserved.size;
                    return Ok(reserved.instructions);
                }
                self.body_start = ins.next_ip();
            }
            Phase::Body { entry } | Phase::Restored { entry } => self.arrive(at, entry)?,
        }
        let base_before = self.frame.base;
        match rbp_write(&mut self.info, ins) {
            RbpWrite::Untouched => {}
            RbpWrite::Replaced => self.frame.base = FramePointer::Absent,
            RbpWrite::Unfollowed if self.landing(base_before) == FramePointer::Absent => {}
            RbpWrite::Unfollowed => return Err(Refusal::UnfollowedFramePointerWrite(at).into()),
        }
        let after = match self.phase {
            Phase::Prologue => self.prologue_step(effect(ins), at, base_before)?,
            Phase::Body { entry } | Phase::Restored { entry } => self.body_step(effect(ins), at, entry)?,
        };
        if self.frame.depth < 0 {
            return Err(Refusal::FrameUnderflow(at).into());
        }
        self.count_read(ins, at, base_before)?;
        self.frame.depth += after;
        Ok(1)
    }
}

pub fn read(code: &[u8], start: usize, abi: Abi, probe: impl Fn(usize) -> bool) -> Result<usize, Refusal> {
    let instructions: Vec<Instruction> = Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
        .into_iter()
        .collect();
    let targets = instructions
        .iter()
        .filter(|ins| ins.op0_kind() == OpKind::NearBranch64 && ins.mnemonic() != Mnemonic::Call)
        .map(|ins| ins.near_branch_target())
        .collect();
    let starts = instructions.iter().map(Instruction::ip).collect();
    let mut mixed = HashSet::new();
    let mut indirect = None;
    loop {
        let mut reader = Reader {
            abi,
            function: start..start + code.len(),
            targets: &targets,
            starts: &starts,
            mixed: &mixed,
            indirect,
            probe: &probe,
            info: InstructionInfoFactory::new(),
            phase: Phase::Prologue,
            frame: Frame {
                depth: 0,
                base: FramePointer::Absent,
            },
            body_start: start as u64,
            arriving: HashMap::new(),
            reachable: true,
            highest: abi.registers(),
        };
        let mut index = 0;
        let stop = loop {
            if index == instructions.len() {
                return Ok(reader.highest);
            }
            match reader.step(&instructions[index..]) {
                Ok(taken) => index += taken,
                Err(stop) => break stop,
            }
        };
        match stop {
            Stop::Refused(refusal) => return Err(refusal),
            Stop::Mixed(target) => {
                if !mixed.insert(target) {
                    return Err(Refusal::UnsettledFramePointer(target as usize));
                }
            }
            Stop::Indirect(landing) => indirect = Some(landing),
        }
    }
}

fn compare(found: usize, forwarded: usize, abi: Abi) -> Result<(), Refusal> {
    match found.cmp(&forwarded.max(abi.registers())) {
        Ordering::Equal => Ok(()),
        Ordering::Less => Err(Refusal::Fewer { found, forwarded }),
        Ordering::Greater => Err(Refusal::More { found, forwarded }),
    }
}

#[cfg(test)]
pub fn check(
    code: &[u8],
    start: usize,
    forwarded: usize,
    abi: Abi,
    probe: impl Fn(usize) -> bool,
) -> Result<(), Refusal> {
    compare(read(code, start, abi, probe)?, forwarded, abi)
}

pub fn count(image: &Image, target: usize) -> Result<usize, Refusal> {
    let abi = abi(image)?;
    let (start, end) = image.function_at(target).ok_or(Refusal::NotAFunctionStart(target))?;
    read(
        image.read(start, end - start).ok_or(Refusal::OutsideImage)?,
        start,
        abi,
        stack_probe(image, abi),
    )
}

// Up to the ABI's register count this only proves the target reads no stack argument.
pub fn forwards(image: &Image, target: usize, forwarded: usize) -> Result<(), Refusal> {
    compare(count(image, target)?, forwarded, abi(image)?)
}

#[cfg(test)]
mod tests {
    use super::{check, read, Abi, Holding, Refusal};
    use iced_x86::{Decoder, DecoderOptions, Register};

    fn holding_after(source: Register, abi: Abi, code: &[u8]) -> Holding {
        let mut holding = Holding::new(source, abi);
        for ins in Decoder::with_ip(64, code, 0x1000, DecoderOptions::NONE) {
            holding.step(&ins);
        }
        holding
    }

    #[test]
    fn a_register_move_copies_the_value() {
        let holding = holding_after(Register::R9, Abi::Win64, &[0x4C, 0x89, 0xCB]);
        assert!(holding.holds(Register::RBX));
        assert!(holding.holds(Register::R9));
    }

    #[test]
    fn a_call_drops_the_volatile_registers_of_its_abi() {
        let win64 = holding_after(Register::RSI, Abi::Win64, &[0xE8, 0, 0, 0, 0]);
        assert!(win64.holds(Register::RSI));
        let sysv = holding_after(Register::RSI, Abi::SysV, &[0xE8, 0, 0, 0, 0]);
        assert!(!sysv.holds(Register::RSI));
        let kept = holding_after(Register::RCX, Abi::SysV, &[0x48, 0x89, 0xCB, 0xE8, 0, 0, 0, 0]);
        assert!(kept.holds(Register::RBX));
        assert!(!kept.holds(Register::RCX));
    }

    #[test]
    fn a_32_bit_move_is_not_a_copy_and_drops_the_target() {
        let holding = holding_after(Register::RCX, Abi::Win64, &[0x48, 0x89, 0xCA, 0x89, 0xC2]);
        assert!(!holding.holds(Register::RDX));
        let narrowed = holding_after(Register::RCX, Abi::Win64, &[0x89, 0xCA]);
        assert!(!narrowed.holds(Register::RDX));
    }

    #[test]
    fn an_implicit_write_drops_the_register() {
        let div = holding_after(Register::RDX, Abi::Win64, &[0x48, 0xF7, 0xF1]);
        assert!(!div.holds(Register::RDX));
        let xchg = holding_after(Register::RCX, Abi::Win64, &[0x48, 0x87, 0xD1]);
        assert!(!xchg.holds(Register::RCX));
    }

    fn no_probe(_: usize) -> bool {
        false
    }

    const PROLOGUE: [u8; 11] = [0x55, 0x56, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x8D, 0x6C, 0x24, 0x20];
    const EPILOGUE: [u8; 7] = [0x48, 0x83, 0xC4, 0x28, 0x5E, 0x5D, 0xC3];

    fn entry_reading(body: &[u8]) -> Vec<u8> {
        [&PROLOGUE[..], body, &EPILOGUE[..]].concat()
    }

    #[test]
    fn accepts_an_entry_reading_six_arguments() {
        let code = entry_reading(&[0x0F, 0x10, 0x45, 0x40]);
        assert_eq!(read(&code, 0x1000, Abi::Win64, no_probe), Ok(6));
        assert_eq!(check(&code, 0x1000, 6, Abi::Win64, no_probe), Ok(()));
    }

    #[test]
    fn refuses_an_entry_reading_five_arguments() {
        let code = entry_reading(&[0x48, 0x8B, 0x4D, 0x40]);
        assert_eq!(
            check(&code, 0x1000, 6, Abi::Win64, no_probe),
            Err(Refusal::Fewer { found: 5, forwarded: 6 })
        );
    }

    #[test]
    fn refuses_an_entry_reading_seven_arguments() {
        let code = entry_reading(&[0x0F, 0x10, 0x45, 0x40, 0x48, 0x8B, 0x54, 0x24, 0x70]);
        assert_eq!(
            check(&code, 0x1000, 6, Abi::Win64, no_probe),
            Err(Refusal::More { found: 7, forwarded: 6 })
        );
    }

    #[test]
    fn a_pushed_immediate_popped_into_a_register_is_a_move() {
        let code = entry_reading(&[0x6A, 0x0B, 0x41, 0x58, 0x48, 0x8B, 0x4D, 0x40]);
        assert_eq!(read(&code, 0x1000, Abi::Win64, no_probe), Ok(5));
        let kept = entry_reading(&[0x6A, 0x0B, 0x48, 0x8B, 0x44, 0x24, 0x68]);
        assert_eq!(read(&kept, 0x1000, Abi::Win64, no_probe), Ok(5));
    }

    #[test]
    fn pushes_and_releases_in_the_body_move_the_stack_pointer() {
        let pushed = entry_reading(&[
            0x50, 0x48, 0x8B, 0x44, 0x24, 0x68, 0x48, 0x83, 0xC4, 0x08, 0x48, 0x8B, 0x44, 0x24, 0x60,
        ]);
        assert_eq!(read(&pushed, 0x1000, Abi::Win64, no_probe), Ok(5));
        let reserved = entry_reading(&[0x48, 0x83, 0xEC, 0x10, 0x48, 0x8B, 0x44, 0x24, 0x70]);
        assert_eq!(read(&reserved, 0x1000, Abi::Win64, no_probe), Ok(5));
    }

    #[test]
    fn refuses_a_branch_while_a_value_is_pushed() {
        let body = 0x1000 + PROLOGUE.len();
        for (code, at) in [
            (&[0x6A, 0x01, 0x74, 0x00][..], body + 2),
            (&[0x6A, 0x01, 0xEB, 0x00], body + 2),
            (&[0x50, 0x74, 0x00], body + 1),
            (&[0x74, 0x01, 0x50, 0x48, 0x8B, 0x44, 0x24, 0x70], body + 3),
            (&[0x74, 0x02, 0x6A, 0x01, 0x59], body + 4),
        ] {
            assert_eq!(
                read(&entry_reading(code), 0x1000, Abi::Win64, no_probe),
                Err(Refusal::FrameDiffersAtBranch(at)),
                "{code:02X?}"
            );
        }
    }

    #[test]
    fn a_return_puts_the_body_frame_back() {
        let early = entry_reading(&[0x48, 0x83, 0xC4, 0x28, 0x5E, 0x5D, 0xC3, 0x48, 0x8B, 0x45, 0x40]);
        assert_eq!(read(&early, 0x1000, Abi::Win64, no_probe), Ok(5));
        let early_rsp = entry_reading(&[0x48, 0x83, 0xC4, 0x28, 0x5E, 0x5D, 0xC3, 0x48, 0x8B, 0x44, 0x24, 0x60]);
        assert_eq!(read(&early_rsp, 0x1000, Abi::Win64, no_probe), Ok(5));
    }

    #[test]
    fn a_register_only_entry_forwards_up_to_four() {
        let code = entry_reading(&[0x48, 0x8B, 0x45, 0x00]);
        assert_eq!(read(&code, 0x1000, Abi::Win64, no_probe), Ok(4));
        assert_eq!(check(&code, 0x1000, 2, Abi::Win64, no_probe), Ok(()));
        assert_eq!(check(&code, 0x1000, 4, Abi::Win64, no_probe), Ok(()));
        assert_eq!(
            check(&code, 0x1000, 5, Abi::Win64, no_probe),
            Err(Refusal::Fewer { found: 4, forwarded: 5 })
        );
        let five = entry_reading(&[0x48, 0x8B, 0x4D, 0x40]);
        assert_eq!(
            check(&five, 0x1000, 3, Abi::Win64, no_probe),
            Err(Refusal::More { found: 5, forwarded: 3 })
        );
    }

    const SYSV_PROLOGUE: [u8; 9] = [0x55, 0x48, 0x89, 0xE5, 0x53, 0x48, 0x83, 0xEC, 0x18];
    const SYSV_EPILOGUE: [u8; 7] = [0x48, 0x83, 0xC4, 0x18, 0x5B, 0x5D, 0xC3];

    fn sysv_entry_reading(body: &[u8]) -> Vec<u8> {
        [&SYSV_PROLOGUE[..], body, &SYSV_EPILOGUE[..]].concat()
    }

    #[test]
    fn a_sysv_entry_reads_six_register_arguments_then_the_frame_above_rbp() {
        let registers = sysv_entry_reading(&[0x48, 0x8B, 0x45, 0x08, 0x48, 0x8B, 0x45, 0xF0]);
        assert_eq!(read(&registers, 0x1000, Abi::SysV, no_probe), Ok(6));
        assert_eq!(check(&registers, 0x1000, 3, Abi::SysV, no_probe), Ok(()));
        assert_eq!(check(&registers, 0x1000, 6, Abi::SysV, no_probe), Ok(()));
        assert_eq!(
            check(&registers, 0x1000, 9, Abi::SysV, no_probe),
            Err(Refusal::Fewer { found: 6, forwarded: 9 })
        );
        let seventh = sysv_entry_reading(&[0x48, 0x8B, 0x45, 0x10]);
        assert_eq!(read(&seventh, 0x1000, Abi::SysV, no_probe), Ok(7));
        assert_eq!(
            check(&seventh, 0x1000, 6, Abi::SysV, no_probe),
            Err(Refusal::More { found: 7, forwarded: 6 })
        );
        let ninth = sysv_entry_reading(&[0x48, 0x8B, 0x45, 0x10, 0x48, 0x8B, 0x45, 0x20]);
        assert_eq!(check(&ninth, 0x1000, 9, Abi::SysV, no_probe), Ok(()));
    }

    #[test]
    fn a_sysv_call_with_pushed_arguments_keeps_its_own_frame() {
        let call = sysv_entry_reading(&[
            0x48, 0x89, 0xF8, 0x48, 0x83, 0xEC, 0x08, 0x6A, 0x18, 0xFF, 0x74, 0x24, 0x08, 0xE8, 0, 0x10, 0, 0, 0x48,
            0x83, 0xC4, 0x18, 0x48, 0x8B, 0x44, 0x24, 0x28,
        ]);
        assert_eq!(read(&call, 0x1000, Abi::SysV, no_probe), Ok(6));
        let seventh = sysv_entry_reading(&[
            0x48, 0x89, 0xF8, 0x48, 0x83, 0xEC, 0x08, 0xFF, 0x74, 0x24, 0x38, 0x48, 0x83, 0xC4, 0x08,
        ]);
        assert_eq!(read(&seventh, 0x1000, Abi::SysV, no_probe), Ok(7));
    }

    const PROBED: [u8; 25] = [
        0x55, 0x41, 0x57, 0xB8, 0x28, 0x10, 0x00, 0x00, 0xE8, 0xF3, 0x0F, 0x00, 0x00, 0x48, 0x29, 0xC4, 0x48, 0x8B,
        0x84, 0x24, 0x60, 0x10, 0x00, 0x00, 0xC3,
    ];

    const PAGED: [u8; 51] = [
        0x55, 0x48, 0x81, 0xEC, 0x00, 0x10, 0x00, 0x00, 0x48, 0xC7, 0x04, 0x24, 0x00, 0x00, 0x00, 0x00, 0x48, 0x81,
        0xEC, 0x00, 0x10, 0x00, 0x00, 0x48, 0xC7, 0x04, 0x24, 0x00, 0x00, 0x00, 0x00, 0x48, 0x81, 0xEC, 0x48, 0x08,
        0x00, 0x00, 0x85, 0xFF, 0x74, 0x00, 0x48, 0x8B, 0x84, 0x24, 0x58, 0x28, 0x00, 0x00, 0xC3,
    ];

    #[test]
    fn a_frame_reserved_through_the_stack_probe_call_counts_its_size() {
        assert_eq!(read(&PROBED, 0x1000, Abi::Win64, |at| at == 0x2000), Ok(5));
    }

    #[test]
    fn a_frame_reserved_page_by_page_counts_every_page() {
        assert_eq!(read(&PAGED, 0x1000, Abi::SysV, no_probe), Ok(7));
    }

    #[test]
    fn refuses_a_frame_reserved_by_an_unknown_size() {
        assert_eq!(
            read(&[0x55, 0x48, 0x29, 0xC4, 0xC3], 0x1000, Abi::SysV, no_probe),
            Err(Refusal::UnknownStackChange(0x1001))
        );
        let uncalled = [0x55, 0xB8, 0x28, 0x10, 0x00, 0x00, 0x48, 0x29, 0xC4, 0xC3];
        assert_eq!(
            read(&uncalled, 0x1000, Abi::Win64, no_probe),
            Err(Refusal::UnknownStackChange(0x1006))
        );
    }

    #[test]
    fn a_size_moved_into_eax_without_the_probe_ends_the_prologue() {
        let reserved_in_the_body = [
            0x48, 0x83, 0xEC, 0x28, 0xB8, 0x01, 0x00, 0x00, 0x00, 0x48, 0x83, 0xEC, 0x10, 0x85, 0xC9, 0x74, 0x06, 0x48,
            0x83, 0xC4, 0x10, 0xEB, 0x04, 0x48, 0x83, 0xC4, 0x10, 0x48, 0x8B, 0x44, 0x24, 0x50, 0x48, 0x83, 0xC4, 0x28,
            0xC3,
        ];
        assert_eq!(
            read(&reserved_in_the_body, 0x1000, Abi::Win64, no_probe),
            Err(Refusal::FrameDiffersAtBranch(0x100F))
        );
        let popped_in_the_body = [
            0x53, 0xB8, 0x01, 0x00, 0x00, 0x00, 0x5B, 0x48, 0x8B, 0x44, 0x24, 0x08, 0xC3,
        ];
        assert_eq!(read(&popped_in_the_body, 0x1000, Abi::SysV, no_probe), Ok(7));
    }

    #[test]
    fn refuses_a_frame_reserved_by_a_call_to_anything_but_the_probe() {
        let code = [
            0x55, 0xB8, 0x00, 0x10, 0x00, 0x00, 0xE8, 0x00, 0x00, 0x00, 0x00, 0x48, 0x29, 0xC4, 0x48, 0x8B, 0x44, 0x24,
            0x50, 0xC3,
        ];
        assert_eq!(
            read(&code, 0x1000, Abi::Win64, |at| at == 0x2000),
            Err(Refusal::NotStackProbe {
                at: 0x1006,
                target: 0x100B
            })
        );
        assert_eq!(read(&code, 0x1000, Abi::Win64, |at| at == 0x100B), Ok(4));
    }

    #[test]
    fn the_windows_image_has_one_stack_probe_and_calls_it() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let found = image.find_code(&super::CHKSTK).unwrap();
        assert_eq!(found.len(), 1);
        assert!(super::stack_probe(&image, Abi::Win64)(found[0]));
        assert!(!super::stack_probe(&image, Abi::SysV)(found[0]));
        assert!(!image.call_refs(found[0]).is_empty());
    }

    #[test]
    fn a_page_store_without_another_page_ends_the_prologue() {
        let code = [
            0x48, 0x81, 0xEC, 0x00, 0x10, 0x00, 0x00, 0x48, 0xC7, 0x04, 0x24, 0x00, 0x00, 0x00, 0x00, 0x53, 0x85, 0xFF,
            0x74, 0x00, 0x5B, 0xC3,
        ];
        assert_eq!(
            read(&code, 0x1000, Abi::SysV, no_probe),
            Err(Refusal::FrameDiffersAtBranch(0x1012))
        );
    }

    #[test]
    fn a_frame_pointer_set_after_the_prologue_is_followed() {
        let moved = [
            0x55, 0xB8, 0x01, 0x00, 0x00, 0x00, 0x48, 0x89, 0xE5, 0x48, 0x8B, 0x45, 0x10, 0x5D, 0xC3,
        ];
        assert_eq!(read(&moved, 0x1000, Abi::SysV, no_probe), Ok(7));
        let cleared = [0x55, 0x31, 0xC0, 0x48, 0x89, 0xE5, 0x48, 0x8B, 0x45, 0x10, 0x5D, 0xC3];
        assert_eq!(read(&cleared, 0x1000, Abi::SysV, no_probe), Ok(7));
        let pointed = [
            0x55, 0x48, 0x83, 0xEC, 0x20, 0xB8, 0x01, 0x00, 0x00, 0x00, 0x48, 0x8D, 0x6C, 0x24, 0x20, 0x48, 0x8B, 0x45,
            0x30, 0x48, 0x83, 0xC4, 0x20, 0x5D, 0xC3,
        ];
        assert_eq!(read(&pointed, 0x1000, Abi::Win64, no_probe), Ok(5));
        let reserved_late = [
            0x55, 0xB8, 0x01, 0x00, 0x00, 0x00, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x8D, 0x6C, 0x24, 0x20, 0x48, 0x8B, 0x45,
            0x30, 0xC3,
        ];
        assert_eq!(read(&reserved_late, 0x1000, Abi::Win64, no_probe), Ok(5));
    }

    #[test]
    fn a_frame_pointer_set_in_the_body_reaches_a_branch_target() {
        let branched = [
            0x55, 0x31, 0xC0, 0x48, 0x89, 0xE5, 0x85, 0xFF, 0x74, 0x02, 0x5D, 0xC3, 0x48, 0x8B, 0x45, 0x10, 0x5D, 0xC3,
        ];
        assert_eq!(read(&branched, 0x1000, Abi::SysV, no_probe), Ok(7));
        let looped = [
            0x55, 0x48, 0x83, 0xEC, 0x20, 0xB8, 0x01, 0x00, 0x00, 0x00, 0x48, 0x8D, 0x6C, 0x24, 0x20, 0x48, 0x8B, 0x45,
            0x30, 0xFF, 0xC9, 0x75, 0xF8, 0x48, 0x83, 0xC4, 0x20, 0x5D, 0xC3,
        ];
        assert_eq!(read(&looped, 0x1000, Abi::Win64, no_probe), Ok(5));
    }

    #[test]
    fn refuses_a_read_through_rbp_where_paths_disagree_on_it() {
        let forward = [
            0x55, 0x31, 0xC0, 0x85, 0xFF, 0x74, 0x03, 0x48, 0x89, 0xE5, 0x48, 0x8B, 0x45, 0x10, 0x5D, 0xC3,
        ];
        assert_eq!(
            read(&forward, 0x1000, Abi::SysV, no_probe),
            Err(Refusal::MixedFramePointer(0x100A))
        );
        let backward = [
            0x55, 0x31, 0xC0, 0x48, 0x8B, 0x45, 0x10, 0x48, 0x89, 0xE5, 0x85, 0xFF, 0x75, 0xF5, 0x5D, 0xC3,
        ];
        assert_eq!(
            read(&backward, 0x1000, Abi::SysV, no_probe),
            Err(Refusal::MixedFramePointer(0x1003))
        );
        let unread = [0x55, 0x31, 0xC0, 0x85, 0xFF, 0x74, 0x03, 0x48, 0x89, 0xE5, 0x5D, 0xC3];
        assert_eq!(read(&unread, 0x1000, Abi::SysV, no_probe), Ok(6));
    }

    #[test]
    fn code_after_an_indirect_jump_takes_the_frame_pointer_at_the_jump() {
        let code = [
            0x55, 0x31, 0xC0, 0x48, 0x89, 0xE5, 0xFF, 0xE0, 0x48, 0x8B, 0x45, 0x10, 0x5D, 0xC3,
        ];
        assert_eq!(read(&code, 0x1000, Abi::SysV, no_probe), Ok(7));
    }

    #[test]
    fn refuses_a_read_through_rbp_where_an_indirect_jump_may_land_with_another_rbp() {
        let popped = [
            0x55, 0x31, 0xC0, 0x48, 0x89, 0xE5, 0xFF, 0xE0, 0x5D, 0x48, 0x8B, 0x45, 0x10, 0xC3,
        ];
        assert_eq!(
            read(&popped, 0x1000, Abi::SysV, no_probe),
            Err(Refusal::IndirectJumpFramePointer(0x1009))
        );
        let earlier = [
            0x55, 0x31, 0xC0, 0x48, 0x8B, 0x45, 0x10, 0x48, 0x89, 0xE5, 0xFF, 0xE0, 0x5D, 0xC3,
        ];
        assert_eq!(
            read(&earlier, 0x1000, Abi::SysV, no_probe),
            Err(Refusal::IndirectJumpFramePointer(0x1003))
        );
    }

    #[test]
    fn rbp_loaded_from_another_register_is_no_frame_pointer() {
        let code = [
            0x55, 0x48, 0x89, 0xE5, 0x48, 0x89, 0xFD, 0x48, 0x8B, 0x45, 0x10, 0x5D, 0xC3,
        ];
        assert_eq!(read(&code, 0x1000, Abi::SysV, no_probe), Ok(6));
    }

    #[test]
    fn refuses_a_conditional_or_self_relative_write_to_the_frame_pointer() {
        let conditional = [
            0x55, 0x48, 0x89, 0xE5, 0x31, 0xC0, 0x85, 0xFF, 0x48, 0x0F, 0x44, 0xEE, 0x75, 0x02, 0x5D, 0xC3, 0x48, 0x8B,
            0x45, 0x10, 0x5D, 0xC3,
        ];
        assert_eq!(
            read(&conditional, 0x1000, Abi::SysV, no_probe),
            Err(Refusal::UnfollowedFramePointerWrite(0x1008))
        );
        for write in [&[0x48, 0x8D, 0x6D, 0x08][..], &[0x48, 0x83, 0xC5, 0x08]] {
            let code = [
                &[0x55, 0x48, 0x89, 0xE5, 0x31, 0xC0][..],
                write,
                &[0x48, 0x8B, 0x45, 0x10, 0x5D, 0xC3],
            ]
            .concat();
            assert_eq!(
                read(&code, 0x1000, Abi::SysV, no_probe),
                Err(Refusal::UnfollowedFramePointerWrite(0x1006)),
                "{write:02X?}"
            );
        }
        let unframed = [
            0x48, 0x89, 0xF8, 0x85, 0xFF, 0x48, 0x0F, 0x44, 0xEE, 0x48, 0x8D, 0x6D, 0x08, 0xC3,
        ];
        assert_eq!(read(&unframed, 0x1000, Abi::SysV, no_probe), Ok(6));
    }

    #[test]
    fn a_pop_right_after_the_prologue_lowers_the_frame() {
        let popped = [0x53, 0x5B, 0x48, 0x8B, 0x44, 0x24, 0x08, 0xC3];
        assert_eq!(read(&popped, 0x1000, Abi::SysV, no_probe), Ok(7));
        let probed = [
            0x50, 0xB8, 0x00, 0x10, 0x00, 0x00, 0xE8, 0xF5, 0x0F, 0x00, 0x00, 0x48, 0x29, 0xC4, 0x58, 0x48, 0x8B, 0x84,
            0x24, 0x28, 0x10, 0x00, 0x00, 0xC3,
        ];
        assert_eq!(read(&probed, 0x1000, Abi::Win64, |at| at == 0x2000), Ok(5));
    }

    #[test]
    fn refuses_a_jump_while_the_frame_differs_from_the_body() {
        let code = [
            0x55, 0x48, 0x83, 0xEC, 0x20, 0x85, 0xC9, 0x74, 0x06, 0x48, 0x83, 0xC4, 0x20, 0xEB, 0x04, 0x48, 0x83, 0xC4,
            0x20, 0x48, 0x8B, 0x44, 0x24, 0x30, 0x5D, 0xC3,
        ];
        assert_eq!(
            read(&code, 0x1000, Abi::Win64, no_probe),
            Err(Refusal::FrameDiffersAtBranch(0x100D))
        );
    }

    #[test]
    fn refuses_a_jump_out_of_the_function() {
        let tail = [0x48, 0x89, 0xF8, 0xE9, 0x00, 0x10, 0x00, 0x00, 0xC3];
        assert_eq!(
            read(&tail, 0x1000, Abi::SysV, no_probe),
            Err(Refusal::TailJump {
                at: 0x1003,
                target: 0x2008
            })
        );
        let framed = [0x55, 0x48, 0x89, 0xE5, 0x5D, 0xE9, 0x00, 0x10, 0x00, 0x00];
        assert_eq!(
            read(&framed, 0x1000, Abi::SysV, no_probe),
            Err(Refusal::TailJump {
                at: 0x1005,
                target: 0x200A
            })
        );
        let conditional = [0x85, 0xFF, 0x0F, 0x84, 0x00, 0x10, 0x00, 0x00, 0xC3];
        assert_eq!(
            read(&conditional, 0x1000, Abi::SysV, no_probe),
            Err(Refusal::TailJump {
                at: 0x1002,
                target: 0x2008
            })
        );
    }

    #[test]
    fn a_counter_branch_is_a_conditional_jump() {
        for branch in [0xE3, 0xE2, 0xE1, 0xE0] {
            let code = [
                0x53, 0x48, 0x89, 0xF8, 0x5B, branch, 0x02, 0x53, 0xC3, 0x48, 0x8B, 0x44, 0x24, 0x08, 0xC3,
            ];
            assert_eq!(
                read(&code, 0x1000, Abi::SysV, no_probe),
                Err(Refusal::FrameDiffersAtBranch(0x1005)),
                "{branch:#x}"
            );
        }
    }

    #[test]
    fn refuses_a_call_into_the_function_body() {
        let code = [
            0x41, 0x54, 0xE8, 0x04, 0x00, 0x00, 0x00, 0x48, 0x83, 0xEC, 0x10, 0x48, 0x8B, 0x44, 0x24, 0x68, 0x5B, 0xC3,
        ];
        assert_eq!(
            read(&code, 0x1000, Abi::Win64, no_probe),
            Err(Refusal::CallInsideFunction {
                at: 0x1002,
                target: 0x100B
            })
        );
        let recursive = [
            0x48, 0x89, 0xF8, 0xE8, 0xF8, 0xFF, 0xFF, 0xFF, 0x48, 0x8B, 0x44, 0x24, 0x08, 0xC3,
        ];
        assert_eq!(read(&recursive, 0x1000, Abi::SysV, no_probe), Ok(7));
    }

    #[test]
    fn refuses_a_push_of_anything_but_a_register_in_the_prologue() {
        assert_eq!(
            read(&[0x6A, 0x01, 0xC3], 0x1000, Abi::SysV, no_probe),
            Err(Refusal::PushInPrologue(0x1000))
        );
        assert_eq!(
            read(&[0xFF, 0x74, 0x24, 0x08, 0xC3], 0x1000, Abi::SysV, no_probe),
            Err(Refusal::PushInPrologue(0x1000))
        );
    }

    #[test]
    fn refuses_a_pop_below_the_entry_stack() {
        assert_eq!(
            read(&[0x48, 0x89, 0xF8, 0x5B, 0xC3], 0x1000, Abi::SysV, no_probe),
            Err(Refusal::FrameUnderflow(0x1003))
        );
    }

    #[test]
    fn refuses_a_stack_read_after_the_stack_pointer_comes_back_from_rbp() {
        let code = [
            0x55, 0x48, 0x89, 0xE5, 0x31, 0xC0, 0x48, 0x89, 0xEC, 0x48, 0x8B, 0x04, 0x24, 0x5D, 0xC3,
        ];
        assert_eq!(
            read(&code, 0x1000, Abi::SysV, no_probe),
            Err(Refusal::StackReadAfterRestore(0x1009))
        );
    }

    #[test]
    fn refuses_a_stack_read_through_an_index_register() {
        assert_eq!(
            read(
                &[0x48, 0x89, 0xF8, 0x48, 0x8B, 0x04, 0x0C, 0xC3],
                0x1000,
                Abi::SysV,
                no_probe
            ),
            Err(Refusal::IndexedStackRead(0x1003))
        );
    }

    #[test]
    fn refuses_bytes_that_do_not_decode() {
        assert_eq!(
            read(&[0x48, 0x89, 0xF8, 0x06, 0xC3], 0x1000, Abi::SysV, no_probe),
            Err(Refusal::Undecodable(0x1003))
        );
    }

    #[test]
    fn a_constant_popped_into_rbp_ends_the_frame_pointer_past_a_branch_target() {
        let code = [
            0x55, 0x48, 0x89, 0xE5, 0x31, 0xC0, 0x6A, 0x00, 0x5D, 0x85, 0xFF, 0x74, 0x00, 0x48, 0x8B, 0x45, 0x40, 0xC3,
        ];
        assert_eq!(read(&code, 0x1000, Abi::SysV, no_probe), Ok(6));
    }

    #[test]
    fn a_constant_pushed_below_the_entry_stack_underflows() {
        let code = [0x48, 0x89, 0xF8, 0x48, 0x83, 0xEC, 0xF8, 0x6A, 0x0B, 0x5B, 0xC3];
        assert_eq!(
            read(&code, 0x1000, Abi::Win64, no_probe),
            Err(Refusal::FrameUnderflow(0x1007))
        );
    }

    #[test]
    fn a_pop_into_memory_lowers_the_frame() {
        let code = [
            0x48, 0x89, 0xF8, 0x50, 0x8F, 0x44, 0x24, 0xF0, 0x48, 0x8B, 0x44, 0x24, 0x08, 0xC3,
        ];
        assert_eq!(read(&code, 0x1000, Abi::SysV, no_probe), Ok(7));
    }

    #[test]
    fn a_pop_into_memory_addresses_the_stack_after_it_moves() {
        let code = [0x48, 0x89, 0xF8, 0x50, 0x8F, 0x44, 0x24, 0x08, 0xC3];
        assert_eq!(read(&code, 0x1000, Abi::SysV, no_probe), Ok(7));
    }

    #[test]
    fn a_pop_into_the_flags_lowers_the_frame() {
        let code = [0x48, 0x89, 0xF8, 0x50, 0x9D, 0x48, 0x8B, 0x44, 0x24, 0x08, 0xC3];
        assert_eq!(read(&code, 0x1000, Abi::SysV, no_probe), Ok(7));
    }

    #[test]
    fn refuses_a_stack_step_of_other_than_eight_bytes() {
        for step in [
            &[0x66, 0x8F, 0x44, 0x24, 0x08][..],
            &[0x66, 0x58],
            &[0x66, 0x9D],
            &[0x66, 0x9C],
            &[0x66, 0x50],
            &[0x66, 0x6A, 0x01],
            &[0x66, 0xFF, 0x74, 0x24, 0x08],
        ] {
            let code = [
                &[0x48, 0x89, 0xF8, 0x50][..],
                step,
                &[0x48, 0x8B, 0x44, 0x24, 0x08, 0xC3],
            ]
            .concat();
            assert_eq!(
                read(&code, 0x1000, Abi::SysV, no_probe),
                Err(Refusal::UnknownStackChange(0x1004)),
                "{step:02X?}"
            );
        }
    }

    #[test]
    fn refuses_rbp_set_from_the_stack_pointer_after_it_comes_back_from_rbp() {
        let code = [
            0x55, 0x56, 0x48, 0x83, 0xEC, 0x28, 0x48, 0x8D, 0x6C, 0x24, 0x20, 0x48, 0x89, 0xEC, 0x48, 0x89, 0xE5, 0x48,
            0x8B, 0x45, 0x30, 0x5E, 0x5D, 0xC3,
        ];
        assert_eq!(
            read(&code, 0x1000, Abi::SysV, no_probe),
            Err(Refusal::FramePointerAfterRestore(0x100E))
        );
    }

    #[test]
    fn leave_restores_the_stack_pointer_from_rbp() {
        let code = [
            0x55, 0x48, 0x89, 0xE5, 0x31, 0xC0, 0x48, 0x83, 0xEC, 0x10, 0xC9, 0x48, 0x8B, 0x44, 0x24, 0x08, 0xC3,
        ];
        assert_eq!(
            read(&code, 0x1000, Abi::SysV, no_probe),
            Err(Refusal::StackReadAfterRestore(0x100B))
        );
    }

    #[test]
    fn refuses_a_branch_after_leave() {
        let jumped = [
            0x55, 0x48, 0x89, 0xE5, 0x31, 0xC0, 0xC9, 0xEB, 0x00, 0x48, 0x8B, 0x44, 0x24, 0x08, 0xC3,
        ];
        assert_eq!(
            read(&jumped, 0x1000, Abi::SysV, no_probe),
            Err(Refusal::BranchAfterRestore(0x1007))
        );
        let fallen = [0x55, 0x48, 0x89, 0xE5, 0x31, 0xC0, 0x85, 0xFF, 0x74, 0x01, 0xC9, 0xC3];
        assert_eq!(
            read(&fallen, 0x1000, Abi::SysV, no_probe),
            Err(Refusal::BranchAfterRestore(0x100B))
        );
    }

    #[test]
    fn refuses_a_branch_back_to_the_instruction_that_ends_the_prologue() {
        let code = [
            0x55, 0x31, 0xC0, 0x85, 0xFF, 0x74, 0xFA, 0x48, 0x89, 0xE5, 0x75, 0xF5, 0x5D, 0xC3,
        ];
        for abi in [Abi::SysV, Abi::Win64] {
            assert_eq!(
                read(&code, 0x1000, abi, no_probe),
                Err(Refusal::BranchOutsideBody {
                    at: 0x1005,
                    target: 0x1001
                }),
                "{abi:?}"
            );
        }
    }

    #[test]
    fn refuses_a_branch_back_to_the_load_that_ends_a_reserved_prologue() {
        let code = [
            0x55, 0x53, 0x48, 0x83, 0xEC, 0x18, 0x48, 0x8B, 0x07, 0x48, 0x85, 0xC0, 0x74, 0x0C, 0x48, 0x8D, 0x6C, 0x24,
            0x08, 0x75, 0xF1, 0x48, 0x89, 0xC5, 0xEB, 0xEC, 0x48, 0x83, 0xC4, 0x18, 0x5B, 0x5D, 0xC3,
        ];
        for abi in [Abi::SysV, Abi::Win64] {
            assert_eq!(
                read(&code, 0x1000, abi, no_probe),
                Err(Refusal::BranchOutsideBody {
                    at: 0x1013,
                    target: 0x1006
                }),
                "{abi:?}"
            );
        }
    }

    #[test]
    fn refuses_a_sysv_branch_back_to_a_stack_read_before_rbp_is_set() {
        let code = [
            0x55, 0x48, 0x8B, 0x45, 0x10, 0x48, 0x89, 0xE5, 0x85, 0xFF, 0x75, 0xF5, 0x5D, 0xC3,
        ];
        assert_eq!(
            read(&code, 0x1000, Abi::SysV, no_probe),
            Err(Refusal::BranchOutsideBody {
                at: 0x100A,
                target: 0x1001
            })
        );
    }

    #[test]
    fn refuses_a_win64_branch_back_to_a_stack_read_before_rbp_is_set() {
        let code = [
            0x55, 0x48, 0x8B, 0x45, 0x30, 0x48, 0x89, 0xE5, 0x85, 0xC9, 0x75, 0xF5, 0x5D, 0xC3,
        ];
        assert_eq!(
            read(&code, 0x1000, Abi::Win64, no_probe),
            Err(Refusal::BranchOutsideBody {
                at: 0x100A,
                target: 0x1001
            })
        );
    }

    #[test]
    fn refuses_a_branch_into_the_prologue_or_inside_an_instruction() {
        for (code, at, target) in [
            (
                &[0x55, 0x53, 0x31, 0xC0, 0x85, 0xFF, 0x75, 0xF9, 0x5B, 0x5D, 0xC3][..],
                0x1006,
                0x1001,
            ),
            (&[0x31, 0xC0, 0x85, 0xFF, 0x75, 0xFD, 0xC3], 0x1004, 0x1003),
            (
                &[0x31, 0xC0, 0x85, 0xFF, 0x74, 0x01, 0x48, 0x8B, 0x45, 0x10, 0xC3],
                0x1004,
                0x1007,
            ),
        ] {
            assert_eq!(
                read(code, 0x1000, Abi::SysV, no_probe),
                Err(Refusal::BranchOutsideBody { at, target }),
                "{code:02X?}"
            );
        }
    }

    #[test]
    fn a_read_in_the_windows_shadow_space_is_a_stack_argument_in_sysv() {
        let spill = entry_reading(&[0x48, 0x89, 0x4D, 0x28]);
        assert_eq!(read(&spill, 0x1000, Abi::Win64, no_probe), Ok(4));
        assert_eq!(read(&spill, 0x1000, Abi::SysV, no_probe), Ok(8));
    }
}
