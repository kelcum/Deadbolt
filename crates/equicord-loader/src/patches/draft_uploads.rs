use std::collections::BTreeSet;
use std::ffi::c_void;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use iced_x86::{Instruction, Mnemonic, OpKind, Register};
use serde_json::{Value, json};

use super::auto_zipper;
use super::locate::{x86_code, x86_has_immediate};
use crate::components::gpui::{Gpui, allocate};
use crate::plugin_api::composer;
use crate::plugin_api::notifications;
use crate::utils::flow::{self, Holder};
use crate::utils::image::{Callees, Image, Survivors, choose};
use crate::utils::ops::{Op, Target};

const FILE: &[u8] = b"ops-uploads/src/uploads.rs";
const TAKE_COLUMN: u32 = 67;
const READ_COLUMN: u32 = 72;
const MOST_METHODS: usize = 64;
const MOST_UPLOADS: usize = 256;
const MOST_TEXT: usize = 8 << 10;
const MOST_BYTES: usize = 32 << 20;
const MESSAGE: u8 = 0;
const NONE: usize = usize::MAX;
const PATH_SOURCE: u32 = 1;
const EDITABLE: [&str; 3] = ["image/png", "image/jpeg", "image/webp"];

static FOUND: OnceLock<Found> = OnceLock::new();
static CROPPABLE: Mutex<(u64, Vec<u64>)> = Mutex::new((0, Vec::new()));

#[derive(Debug, Clone, Copy, PartialEq)]
struct Layout {
    mutex: usize,
    uploads: usize,
    stride: usize,
    id: usize,
    name: usize,
    mime: usize,
    description: usize,
    size: usize,
    spoiler: usize,
    source: usize,
}

#[derive(Debug)]
struct Found {
    session: usize,
    core: usize,
    lookup: usize,
    unlock: usize,
    modify: usize,
    remove: usize,
    layout: Layout,
}

#[repr(C)]
struct Edited {
    name: [usize; 3],
    description: [usize; 3],
    spoiler: u8,
}

struct Upload {
    id: u64,
    name: String,
    mime: Option<String>,
    description: Option<String>,
    size: u64,
    spoiler: bool,
    path: Option<String>,
}

pub(crate) enum Change {
    List,
    Bytes(u64),
    Edit {
        id: u64,
        name: Option<String>,
        description: Option<Option<String>>,
        spoiler: Option<bool>,
    },
    Move(u64, usize),
    Remove(u64),
}

pub(crate) enum Answer {
    Value(Value),
    Bytes(Vec<u8>),
    Path(String),
}

fn memory(ins: &Instruction, op: u32) -> Option<(Register, i64)> {
    (ins.op_kind(op) == OpKind::Memory && ins.memory_index() == Register::None && !ins.is_ip_rel_memory_operand())
        .then(|| (ins.memory_base(), ins.memory_displacement64() as i64))
}

fn immediate(ins: &Instruction, op: u32) -> Option<i64> {
    matches!(
        ins.op_kind(op),
        OpKind::Immediate8
            | OpKind::Immediate32
            | OpKind::Immediate8to32
            | OpKind::Immediate8to64
            | OpKind::Immediate32to64
    )
    .then(|| ins.immediate(op) as i64)
}

fn called(ins: &Instruction) -> Option<usize> {
    (ins.mnemonic() == Mnemonic::Call && ins.op0_kind() == OpKind::NearBranch64)
        .then(|| ins.near_branch_target() as usize)
}

fn only<T: Ord>(found: impl IntoIterator<Item = T>, name: &str) -> Result<T, String> {
    let mut found: BTreeSet<T> = found.into_iter().collect();
    if found.len() != 1 {
        return Err(format!("{name} not unique ({} matches)", found.len()));
    }
    found.pop_first().ok_or_else(|| format!("{name} not found"))
}

fn body(image: &Image, function: usize) -> Vec<Instruction> {
    image
        .function_bounds(function)
        .filter(|&(start, _)| start == function)
        .map_or_else(Vec::new, |(start, end)| x86_code(image, start, end))
}

fn ignores_receiver(code: &[Instruction]) -> bool {
    for ins in code {
        for op in 0..ins.op_count() {
            if ins.op_kind(op) == OpKind::Register && ins.op_register(op).full_register() == Register::RCX {
                return op == 0 && matches!(ins.mnemonic(), Mnemonic::Mov | Mnemonic::Lea);
            }
            if ins.op_kind(op) == OpKind::Memory
                && [ins.memory_base(), ins.memory_index()].contains(&Register::RCX)
            {
                return false;
            }
        }
        if ins.mnemonic() == Mnemonic::Call {
            return false;
        }
    }
    false
}

fn guarded(code: &[Instruction]) -> Option<(usize, usize, usize, usize)> {
    let (at, core, mutex) = code.iter().enumerate().find_map(|(at, ins)| {
        let (base, offset) = memory(ins, 0)?;
        (ins.mnemonic() == Mnemonic::Cmpxchg && ins.has_lock_prefix()).then_some((at, base, offset))
    })?;
    let core_read = code[..at]
        .iter()
        .any(|ins| ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == core && memory(ins, 1) == Some((Register::RDX, 0)));
    let (added, uploads) = code.iter().enumerate().skip(at).find_map(|(at, ins)| {
        (ins.mnemonic() == Mnemonic::Add && ins.op0_register() == core)
            .then(|| immediate(ins, 1))
            .flatten()
            .map(|offset| (at, offset))
    })?;
    let (call, callee) = code
        .iter()
        .enumerate()
        .skip(added)
        .find_map(|(at, ins)| called(ins).map(|callee| (at, callee)))?;
    (core_read && 0 < mutex && mutex < uploads && uploads - mutex < 0x200 && mutex < 0x10_0000)
        .then_some((mutex as usize, uploads as usize, callee, call))
}

fn listed(code: &[Instruction], call: usize) -> Option<Register> {
    let after = &code[call + 1..];
    let length = after
        .iter()
        .find(|ins| ins.mnemonic() == Mnemonic::Mov && memory(ins, 1) == Some((Register::RAX, 0x10)))?
        .op0_register();
    after.iter().find(|ins| {
        ins.mnemonic() == Mnemonic::Imul && ins.op_count() == 3 && ins.op1_register() == length
    })?;
    after
        .iter()
        .find(|ins| ins.mnemonic() == Mnemonic::Mov && memory(ins, 1) == Some((Register::RAX, 8)))
        .map(Instruction::op0_register)
}

fn stride(code: &[Instruction]) -> Option<usize> {
    only(
        code.iter()
            .filter(|ins| ins.mnemonic() == Mnemonic::Imul && ins.op_count() == 3)
            .filter_map(|ins| immediate(ins, 2).map(|size| size.unsigned_abs() as usize)),
        "stride",
    )
    .ok()
}

fn compared(code: &[Instruction], base: Register) -> Vec<i64> {
    code.iter()
        .filter(|ins| ins.mnemonic() == Mnemonic::Cmp && ins.op1_kind() == OpKind::Register)
        .filter_map(|ins| memory(ins, 0))
        .filter(|&(register, _)| register == base)
        .map(|(_, offset)| offset)
        .collect()
}

fn byte_stores(code: &[Instruction], base: Register) -> Vec<i64> {
    code.iter()
        .filter(|ins| {
            ins.mnemonic() == Mnemonic::Mov && ins.op1_kind() == OpKind::Register && ins.op1_register().size() == 1
        })
        .filter_map(|ins| memory(ins, 0))
        .filter(|&(register, _)| register == base)
        .map(|(_, offset)| offset)
        .collect()
}

#[derive(Debug, PartialEq)]
struct Toggle {
    shared: (usize, usize, usize),
    stride: usize,
    id: usize,
    spoiler: usize,
    unlock: usize,
}

fn toggle(code: &[Instruction]) -> Result<Toggle, String> {
    let (mutex, uploads, lookup, call) = guarded(code).ok_or("no locked lookup")?;
    let item = listed(code, call).ok_or("no upload list")?;
    let stride = stride(code).ok_or("no stride")?;
    let moved: Vec<i64> = code
        .iter()
        .filter(|ins| ins.mnemonic() == Mnemonic::Add && ins.op0_register() == item)
        .filter_map(|ins| immediate(ins, 1))
        .collect();
    let [base, step] = moved[..] else {
        return Err("the walk over the uploads changed".into());
    };
    if step != stride as i64 {
        return Err("the walk does not step by one upload".into());
    }
    let id = only(compared(code, item), "id")?;
    let flag = only(byte_stores(code, item), "spoiler")?;
    let flips = code.iter().any(|ins| {
        ins.mnemonic() == Mnemonic::Xor && ins.op0_register().size() == 1 && immediate(ins, 1) == Some(1)
    });
    let reads = code.iter().any(|ins| {
        ins.mnemonic() == Mnemonic::Mov && ins.op0_register().size() == 1 && memory(ins, 1) == Some((item, flag))
    });
    if !flips || !reads {
        return Err("it does not flip a flag".into());
    }
    let unlocks: Vec<usize> = code
        .windows(2)
        .filter(|pair| {
            pair[0].mnemonic() == Mnemonic::Xor
                && pair[0].op0_register() == Register::EDX
                && pair[0].op1_register() == Register::EDX
        })
        .filter_map(|pair| called(&pair[1]))
        .collect();
    if unlocks.len() != 2 {
        return Err("the slow unlock changed".into());
    }
    Ok(Toggle {
        shared: (mutex, uploads, lookup),
        stride,
        id: (base + id) as usize,
        spoiler: (base + flag) as usize,
        unlock: only(unlocks, "slow unlock")?,
    })
}

#[derive(Debug, PartialEq)]
struct Modify {
    shared: (usize, usize, usize),
    stride: usize,
    id: usize,
    spoiler: usize,
    name: usize,
    mime: usize,
    description: usize,
}

fn modify(image: &Image, function: usize, code: &[Instruction]) -> Result<Modify, String> {
    let (mutex, uploads, lookup, call) = guarded(code).ok_or("no locked lookup")?;
    let item = listed(code, call).ok_or("no upload list")?;
    let (field, name) = code[call..]
        .iter()
        .find_map(|ins| {
            let (base, offset) = memory(ins, 1)?;
            (ins.mnemonic() == Mnemonic::Lea && base == item).then_some((ins.op0_register(), offset))
        })
        .ok_or("no name")?;
    let stores = |offset: i64| {
        code.iter().any(|ins| {
            ins.mnemonic() == Mnemonic::Mov && ins.op1_kind() == OpKind::Register && memory(ins, 0) == Some((field, offset))
        })
    };
    if ![0, 8, 0x10].into_iter().all(stores) {
        return Err("the name is not a String".into());
    }
    let id = only(compared(code, field), "id")?;
    let spoiler = only(byte_stores(code, field), "spoiler")?;
    let description = only(
        code.iter()
            .filter(|ins| ins.mnemonic() == Mnemonic::Lea)
            .filter_map(|ins| memory(ins, 1))
            .filter(|&(base, _)| base == field)
            .map(|(_, offset)| offset),
        "description",
    )?;
    let optional = |base: Register| -> BTreeSet<i64> {
        code.iter()
            .filter(|ins| ins.mnemonic() == Mnemonic::Cmp && immediate(ins, 1) == Some(-1))
            .filter_map(|ins| memory(ins, 0))
            .filter(|&(register, _)| register == base)
            .map(|(_, offset)| offset)
            .collect()
    };
    let mut options = optional(field);
    if !options.remove(&description) {
        return Err("the description is not optional".into());
    }
    let mime = only(options, "mime type")?;
    if !code.iter().any(|ins| x86_has_immediate(ins, 0x400)) {
        return Err("the description is not cut".into());
    }
    let (start, end) = image.function_bounds(function).ok_or("no bounds")?;
    let mut read: BTreeSet<(i64, u8)> = BTreeSet::new();
    let _ = flow::walk(image, start, end, |insn, state| {
        if let Op::Load { mem, size, .. } = insn.op
            && let flow::Value::Loaded {
                from: Holder::Argument(5),
                offset,
                ..
            } = state.load(mem, 0, size)
        {
            read.insert((offset, size));
        }
        ControlFlow::<()>::Continue(())
    });
    if ![(8, 8), (0x10, 8), (0x18, 8), (0x20, 16), (0x30, 1)].iter().all(|field| read.contains(field)) {
        return Err(format!("the edit is read as {read:x?}"));
    }
    Ok(Modify {
        shared: (mutex, uploads, lookup),
        stride: stride(code).ok_or("no stride")?,
        id: (name + id) as usize,
        spoiler: (name + spoiler) as usize,
        name: name as usize,
        mime: (name + mime) as usize,
        description: (name + description) as usize,
    })
}

fn methods(image: &Image, slot: usize) -> Result<Vec<usize>, String> {
    let word = |at: usize| image.read_uint(at, 8);
    let header = (1..MOST_METHODS)
        .map(|back| slot - back * 8)
        .find(|&at| word(at).is_none_or(|value| value < image.base))
        .ok_or("the uploads table has no start")?;
    if (word(header), word(header - 8), word(header - 16)) != (Some(1), Some(0), Some(0)) {
        return Err("the uploads table has a receiver".into());
    }
    Ok((1..=MOST_METHODS)
        .map_while(|at| word(header + at * 8).filter(|&value| image.read(value, 1).is_some()))
        .collect())
}

fn source(code: &[Instruction], layout: (usize, usize, usize)) -> Result<usize, String> {
    let (mutex, stride, id) = layout;
    let by_id = compared_any(code, id as i64 - stride as i64);
    let locks = code.iter().any(|ins| {
        ins.mnemonic() == Mnemonic::Cmpxchg
            && ins.has_lock_prefix()
            && memory(ins, 0).is_some_and(|(_, offset)| offset == mutex as i64)
    });
    let steps = code
        .iter()
        .any(|ins| ins.mnemonic() == Mnemonic::Add && immediate(ins, 1) == Some(stride as i64));
    if !by_id || !locks || !steps {
        return Err("it does not look an upload up".into());
    }
    only(
        code.iter().filter_map(|ins| {
            let (base, offset) = memory(ins, 0)?;
            let tagged = ins.mnemonic() == Mnemonic::Cmp && immediate(ins, 1) == Some(i64::from(PATH_SOURCE));
            let loads = code
                .iter()
                .filter(|ins| ins.mnemonic() == Mnemonic::Mov && memory(ins, 1) == Some((base, offset + 8)))
                .count();
            (tagged && loads == 2 && offset > 0x100).then_some(offset as usize)
        }),
        "source",
    )
}

fn compared_any(code: &[Instruction], offset: i64) -> bool {
    code.iter()
        .any(|ins| ins.mnemonic() == Mnemonic::Cmp && memory(ins, 0).is_some_and(|(_, at)| at == offset))
}

fn sized(image: &Image, function: usize, fields: [usize; 4]) -> Result<usize, String> {
    let (start, end) = image.function_bounds(function).ok_or("no bounds")?;
    let mut sizes = BTreeSet::new();
    let mut written = BTreeSet::new();
    let _ = flow::walk(image, start, end, |insn, state| {
        if let Op::Store { mem, src, size, .. } = insn.op
            && let flow::Value::Offset {
                from: Holder::Argument(0),
                offset,
            } = state.address(mem, 0)
        {
            written.insert(offset as usize);
            if size == 8 && state.operand(src) == flow::Value::Argument(2) {
                sizes.insert(offset as usize);
            }
        }
        ControlFlow::<()>::Continue(())
    });
    if !fields.iter().all(|field| written.contains(field)) {
        return Err("it does not build an upload".into());
    }
    only(sizes, "size")
}

fn staged(image: &Image, function: usize) -> Result<(usize, usize), String> {
    let (start, end) = image.function_bounds(function).ok_or("no bounds")?;
    let mut found = BTreeSet::new();
    let mut sessions = BTreeSet::new();
    let _ = flow::walk(image, start, end, |insn, state| {
        if let Op::Call(Target::Direct(callee)) = insn.op {
            if state.argument(0) == flow::Value::Argument(3) {
                sessions.insert(callee);
            }
            if let flow::Value::Returned(Some(session)) = state.argument(0)
                && sessions.contains(&session)
            {
                found.insert((session, callee));
            }
        }
        ControlFlow::<()>::Continue(())
    });
    let (session, core) = only(found, "session")?;
    let mut used = false;
    let _ = flow::walk(image, start, end, |insn, state| {
        used |= matches!(insn.op, Op::Call(_))
            && state.argument(1) == flow::Value::Returned(Some(core))
            && matches!(
                state.argument(2),
                flow::Value::Loaded { from: Holder::Argument(0), offset: 8, .. }
            );
        ControlFlow::<()>::Continue(())
    });
    used.then_some((session, core))
        .ok_or_else(|| "the core is not asked for the pane's channel".into())
}

fn holds_path(image: &Image, function: usize) -> bool {
    let code = body(image, function);
    let [_, ref call, _, ref tag, ..] = code[..] else {
        return false;
    };
    code.len() <= 7
        && tag.mnemonic() == Mnemonic::Mov
        && tag.op0_register() == Register::EAX
        && immediate(tag, 1) == Some(i64::from(PATH_SOURCE))
        && called(call).is_some_and(|made| {
            let code = body(image, made);
            code.iter()
                .any(|ins| ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == Register::ECX && immediate(ins, 1) == Some(0x38))
                && [0, 0x10]
                    .iter()
                    .all(|&at| code.iter().any(|ins| ins.mnemonic() == Mnemonic::Movups && memory(ins, 1) == Some((Register::RCX, at))))
        })
}

fn holds_bytes(image: &Image, function: usize, source: usize) -> bool {
    let code = body(image, function);
    let store = |at: usize| {
        code.iter()
            .find(|ins| ins.mnemonic() == Mnemonic::Mov && memory(ins, 0).is_some_and(|(_, offset)| offset == at as i64))
            .map(|ins| ins.op1_register())
    };
    let (Some(tag), Some(_)) = (store(source), store(source + 8)) else {
        return false;
    };
    code.iter().any(|ins| {
        ins.mnemonic() == Mnemonic::Xor && ins.op0_register().full_register() == tag && ins.op1_register().full_register() == tag
    }) && code
        .iter()
        .any(|ins| ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == Register::ECX && immediate(ins, 1) == Some(0x28))
}

fn locate(image: &Image) -> Result<Found, String> {
    if image.arm64 || !cfg!(windows) {
        return Err("only Windows x86-64 is supported".into());
    }
    let (stage, add) = auto_zipper::staging(image)?;
    let take = only(
        image.functions_at_column(FILE, TAKE_COLUMN).into_iter().map(|(start, _)| start),
        "take upload",
    )?;
    let reader = only(
        image.functions_at_column(FILE, READ_COLUMN).into_iter().map(|(start, _)| start),
        "read upload",
    )?;
    let takers: BTreeSet<usize> = image
        .callers(take)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    let (remove, slot) = only(
        takers
            .into_iter()
            .flat_map(|function| image.pointer_refs(function).into_iter().map(move |slot| (function, slot))),
        "remove upload",
    )?;
    let table = methods(image, slot)?;
    let (toggles, toggled) = choose(table.iter().copied(), Survivors::One, |function| {
        let code = body(image, function);
        toggle(&code).map(|found| (function, found))
    })
    .named("toggle spoiler")?;
    let (edits, edited) = choose(table.iter().copied(), Survivors::One, |function| {
        modify(image, function, &body(image, function)).map(|found| (function, found))
    })
    .named("modify upload")?;
    if (toggled.shared, toggled.stride, toggled.id, toggled.spoiler)
        != (edited.shared, edited.stride, edited.id, edited.spoiler)
    {
        return Err("the upload methods disagree".into());
    }
    let (mutex, uploads, lookup) = toggled.shared;
    let removing = body(image, remove);
    let taking = body(image, take);
    if guarded(&removing).is_none_or(|(at, map, callee, _)| (at, map, callee) != (mutex, uploads, take))
        || taking.iter().find_map(called) != Some(lookup)
        || stride(&taking) != Some(toggled.stride)
        || !taking.iter().any(|ins| {
            ins.mnemonic() == Mnemonic::Cmp
                && ins.op0_kind() == OpKind::Memory
                && ins.memory_displacement64() == toggled.id as u64
        })
    {
        return Err("the remove method looks elsewhere".into());
    }
    for (name, function) in [("remove", remove), ("modify", edits), ("toggle", toggles)] {
        if !ignores_receiver(&body(image, function)) {
            return Err(format!("{name} uses its receiver"));
        }
    }
    let source = source(&body(image, reader), (mutex, toggled.stride, toggled.id))?;
    let callees = |function: usize| -> BTreeSet<usize> { image.callees(function, Callees::CALLS).into_iter().collect() };
    let size = choose(callees(stage), Survivors::One, |function| {
        sized(image, function, [edited.name, edited.mime, edited.description, edited.spoiler])
    })
    .named("new upload")?;
    if !callees(stage).into_iter().any(|function| holds_path(image, function)) {
        return Err("the staged paths changed".into());
    }
    let (chat, (session, core)) = choose(callees(add), Survivors::One, |function| {
        staged(image, function).map(|found| (function, found))
    })
    .named("chat staging")?;
    if !image
        .callers(chat)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .any(|function| holds_bytes(image, function, source))
    {
        return Err("the pasted bytes changed".into());
    }
    Ok(Found {
        session,
        core,
        lookup,
        unlock: toggled.unlock,
        modify: edits,
        remove,
        layout: Layout {
            mutex,
            uploads,
            stride: toggled.stride,
            id: toggled.id,
            name: edited.name,
            mime: edited.mime,
            description: edited.description,
            size,
            spoiler: toggled.spoiler,
            source,
        },
    })
}

struct Locked<'a> {
    state: &'a AtomicU8,
    unlock: usize,
}

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        if self.state.compare_exchange(1, 0, Ordering::Release, Ordering::Relaxed).is_err() {
            // SAFETY: the located slow path of Discord's own unlock, for a lock held here that others wait for.
            unsafe {
                let unlock: extern "C-unwind" fn(*const AtomicU8, u8) = std::mem::transmute(self.unlock);
                unlock(self.state, 0);
            }
        }
    }
}

fn lock(state: &AtomicU8, unlock: usize) -> Option<Locked<'_>> {
    let started = Instant::now();
    loop {
        let seen = state.load(Ordering::Relaxed);
        if seen & 1 == 0
            && state
                .compare_exchange(seen, seen | 1, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
        {
            return Some(Locked { state, unlock });
        }
        if started.elapsed() > Duration::from_millis(5) {
            return None;
        }
        std::thread::yield_now();
    }
}

unsafe fn text(at: *const u8) -> Option<String> {
    // SAFETY: the caller points at a String or an Option of one in a live upload, None with its capacity all ones.
    unsafe {
        let [capacity, bytes, len] = at.cast::<[usize; 3]>().read_unaligned();
        if capacity == NONE {
            return None;
        }
        if bytes == 0 || len > capacity || len > MOST_TEXT {
            return Some(String::new());
        }
        Some(String::from_utf8_lossy(std::slice::from_raw_parts(bytes as *const u8, len)).into_owned())
    }
}

unsafe fn contents(layout: &Layout, item: *const u8) -> (bool, *const u8, usize) {
    // SAFETY: the caller's live upload keeps an Arc of a PathBuf or a Vec of bytes, counts first and then its capacity.
    unsafe {
        let path = item.add(layout.source).cast::<u32>().read_unaligned() == PATH_SOURCE;
        let shared = item.add(layout.source + 8).cast::<*const u8>().read_unaligned();
        let [bytes, len] = shared.add(0x18).cast::<[usize; 2]>().read_unaligned();
        (path, bytes as *const u8, len)
    }
}

unsafe fn read(layout: &Layout, item: *const u8) -> Upload {
    // SAFETY: the caller holds the lock over this live upload.
    unsafe {
        let (path, bytes, len) = contents(layout, item);
        Upload {
            id: item.add(layout.id).cast::<u64>().read_unaligned(),
            name: text(item.add(layout.name)).unwrap_or_default(),
            mime: text(item.add(layout.mime)),
            description: text(item.add(layout.description)),
            size: item.add(layout.size).cast::<u64>().read_unaligned(),
            spoiler: item.add(layout.spoiler).read() != 0,
            path: (path && len <= MOST_TEXT)
                .then(|| std::str::from_utf8(std::slice::from_raw_parts(bytes, len)).ok().map(str::to_owned))
                .flatten(),
        }
    }
}

unsafe fn core(found: &Found, cx: *mut c_void) -> *const *mut u8 {
    // SAFETY: the two calls Discord makes with a chat pane's Context to reach the state its uploads are kept in.
    unsafe {
        let session: extern "C-unwind" fn(*mut c_void) -> *mut c_void = std::mem::transmute(found.session);
        let core: extern "C-unwind" fn(*mut c_void) -> *const *mut u8 = std::mem::transmute(found.core);
        core(session(cx))
    }
}

unsafe fn with_uploads<R>(
    found: &Found,
    core: *const *mut u8,
    channel: u64,
    run: impl FnOnce(*mut u8, usize) -> R,
) -> Result<R, String> {
    let layout = &found.layout;
    // SAFETY: the caller got the core from Discord. Its uploads are only read or moved while their lock is held.
    unsafe {
        let state = core.read();
        let _locked = lock(&*state.add(layout.mutex).cast::<AtomicU8>(), found.unlock).ok_or("The draft is busy.")?;
        let lookup: extern "C-unwind" fn(*mut u8, *const (u64, u8)) -> *const [usize; 3] =
            std::mem::transmute(found.lookup);
        let list = lookup(state.add(layout.uploads), &(channel, MESSAGE));
        let (items, len) = if list.is_null() { (0, 0) } else { ((*list)[1], (*list)[2]) };
        if len > MOST_UPLOADS {
            return Err("The draft has too many attachments.".into());
        }
        Ok(run(items as *mut u8, len))
    }
}

unsafe fn position(layout: &Layout, items: *const u8, len: usize, id: u64) -> Option<usize> {
    // SAFETY: the caller's list holds this many uploads.
    (0..len).find(|at| unsafe { items.add(at * layout.stride + layout.id).cast::<u64>().read_unaligned() } == id)
}

unsafe fn reorder(items: *mut u8, stride: usize, from: usize, to: usize) {
    let mut moved = vec![0u8; stride];
    // SAFETY: both places are inside the caller's list, whose values can be moved like Vec::remove moves them.
    unsafe {
        std::ptr::copy_nonoverlapping(items.add(from * stride), moved.as_mut_ptr(), stride);
        if from < to {
            std::ptr::copy(items.add((from + 1) * stride), items.add(from * stride), (to - from) * stride);
        } else {
            std::ptr::copy(items.add(to * stride), items.add((to + 1) * stride), (from - to) * stride);
        }
        std::ptr::copy_nonoverlapping(moved.as_ptr(), items.add(to * stride), stride);
    }
}

fn host_string(text: &str) -> Option<[usize; 3]> {
    if text.is_empty() {
        return Some([0, 1, 0]);
    }
    let bytes = allocate(1, text.len());
    if bytes.is_null() {
        return None;
    }
    // SAFETY: the allocation holds the text and Discord drops it as a String.
    unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), bytes, text.len()) };
    Some([text.len(), bytes as usize, text.len()])
}

unsafe fn apply(found: &Found, core: *const *mut u8, channel: u64, change: &Change) -> Result<(Answer, bool), String> {
    let layout = &found.layout;
    let missing = || "That attachment is no longer in the draft.".to_owned();
    // SAFETY: the caller is on the main thread with a core Discord returned for the open pane.
    unsafe {
        let done = match change {
            Change::List => {
                let uploads = with_uploads(found, core, channel, |items, len| {
                    (0..len).map(|at| read(layout, items.add(at * layout.stride))).collect::<Vec<_>>()
                })?;
                let list = uploads
                    .into_iter()
                    .map(|upload| {
                        json!({
                            "id": upload.id.to_string(),
                            "filename": upload.name,
                            "size": upload.size,
                            "spoiler": upload.spoiler,
                            "description": upload.description,
                            "mimeType": upload.mime,
                            "path": upload.path,
                        })
                    })
                    .collect();
                return Ok((Answer::Value(list), false));
            }
            Change::Bytes(id) => {
                let answer = with_uploads(found, core, channel, |items, len| {
                    let item = items.add(position(layout, items, len, *id).ok_or_else(missing)? * layout.stride);
                    let (path, bytes, len) = contents(layout, item);
                    if len > if path { MOST_TEXT } else { MOST_BYTES } {
                        return Err("The attachment is larger than 32 MiB.".to_owned());
                    }
                    let bytes = std::slice::from_raw_parts(bytes, len).to_vec();
                    if path {
                        return String::from_utf8(bytes).map(Answer::Path).map_err(|err| err.to_string());
                    }
                    Ok(Answer::Bytes(bytes))
                })??;
                return Ok((answer, false));
            }
            Change::Move(id, to) => with_uploads(found, core, channel, |items, len| {
                position(layout, items, len, *id)
                    .filter(|_| *to < len)
                    .is_some_and(|from| {
                        if from != *to {
                            reorder(items, layout.stride, from, *to);
                        }
                        true
                    })
            })?,
            Change::Edit {
                id,
                name,
                description,
                spoiler,
            } => {
                let upload = with_uploads(found, core, channel, |items, len| {
                    position(layout, items, len, *id).map(|at| read(layout, items.add(at * layout.stride)))
                })?
                .ok_or_else(missing)?;
                let description = description.as_ref().unwrap_or(&upload.description);
                let name = host_string(name.as_ref().unwrap_or(&upload.name)).ok_or("no memory")?;
                let mut edited = Edited {
                    name,
                    description: match description {
                        Some(text) => host_string(text).ok_or("no memory")?,
                        None => [NONE, 0, 0],
                    },
                    spoiler: spoiler.unwrap_or(upload.spoiler).into(),
                };
                let modify: extern "C-unwind" fn(usize, *const *mut u8, u64, u8, u64, *mut Edited) -> bool =
                    std::mem::transmute(found.modify);
                modify(1, core, channel, MESSAGE, *id, &mut edited)
            }
            Change::Remove(id) => {
                let known = with_uploads(found, core, channel, |items, len| {
                    position(layout, items, len, *id).is_some()
                })?;
                if known {
                    let remove: extern "C-unwind" fn(usize, *const *mut u8, u64, u8, u64) =
                        std::mem::transmute(found.remove);
                    remove(1, core, channel, MESSAGE, *id);
                }
                known
            }
        };
        if done { Ok((Answer::Value(Value::Bool(true)), true)) } else { Err(missing()) }
    }
}

fn parse(op: &str, args: &Value) -> Option<Change> {
    let id = || args["id"].as_str()?.parse::<u64>().ok();
    let short = |value: &Value| value.as_str().filter(|text| text.len() <= MOST_TEXT).map(str::to_owned);
    Some(match op {
        "list" => Change::List,
        "bytes" => Change::Bytes(id()?),
        "move" => Change::Move(id()?, args["index"].as_u64()? as usize),
        "remove" => Change::Remove(id()?),
        "edit" => Change::Edit {
            id: id()?,
            name: match &args["filename"] {
                Value::Null => None,
                name => Some(short(name).filter(|name| !name.trim().is_empty())?),
            },
            description: match args.get("description") {
                None => None,
                Some(Value::Null) => Some(None),
                Some(text) => Some(Some(short(text)?)),
            },
            spoiler: match &args["spoiler"] {
                Value::Null => None,
                spoiler => Some(spoiler.as_bool()?),
            },
        },
        _ => return None,
    })
}

pub(crate) fn run(channel: u64, op: &str, args: &Value) -> Result<Answer, String> {
    let found = FOUND.get().ok_or("Draft attachments are not available on this Discord version.")?;
    let change = parse(op, args).ok_or("invalid draft attachment request")?;
    let (done, wait) = std::sync::mpsc::channel();
    let queued = notifications::run_on_app(move |app| {
        composer::with_pane(app, channel, |_, cx| {
            // SAFETY: the pane is leased with its Context on the main thread, as when Discord changes its uploads.
            let answer = unsafe { apply(found, core(found, cx), channel, &change) };
            if matches!(answer, Ok((_, true))) {
                // SAFETY: a Context starts with the App and the id of its entity.
                Gpui::notify_entity(app, unsafe { cx.cast::<u64>().add(1).read() });
            }
            let _ = done.send(answer.map(|(answer, _)| answer));
        });
    });
    if !queued {
        return Err("The chat window is not ready.".into());
    }
    let answer = wait
        .recv()
        .unwrap_or_else(|_| Err("Open the channel the draft is in first.".into()))?;
    let Answer::Path(path) = answer else {
        return Ok(answer);
    };
    let size = std::fs::metadata(&path).map_err(|err| err.kind().to_string())?.len();
    if size > MOST_BYTES as u64 {
        return Err("The attachment is larger than 32 MiB.".into());
    }
    std::fs::read(path).map(Answer::Bytes).map_err(|err| err.kind().to_string())
}

pub(crate) unsafe fn note(channel: u64, cx: *mut c_void) {
    if channel == 0 || !crate::api::settings_model::get_or("plugins.PasteCrop.enabled", false) {
        return;
    }
    let Some(found) = FOUND.get() else { return };
    // SAFETY: the caller's promise.
    let images = unsafe {
        with_uploads(found, core(found, cx), channel, |items, len| {
            (0..len)
                .map(|at| read(&found.layout, items.add(at * found.layout.stride)))
                .filter(|upload| upload.mime.as_deref().is_some_and(|mime| EDITABLE.contains(&mime)))
                .map(|upload| upload.id)
                .collect::<Vec<_>>()
        })
    };
    if let Ok(images) = images {
        *CROPPABLE.lock().unwrap_or_else(|err| err.into_inner()) = (channel, images);
    }
}

pub(crate) fn croppable(upload: u64) -> Option<u64> {
    let croppable = CROPPABLE.lock().unwrap_or_else(|err| err.into_inner());
    croppable.1.contains(&upload).then_some(croppable.0)
}

pub fn install(image: &Image) -> String {
    match locate(image) {
        Ok(found) => {
            let at = found.modify - image.base;
            let _ = FOUND.set(found);
            format!("draft_uploads: the draft's attachments are edited at {at:#x}")
        }
        Err(err) => format!("draft_uploads: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_the_draft_uploads() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let found = locate(&image).unwrap_or_else(|err| panic!("{err}"));
        for (name, at) in [
            ("session", found.session),
            ("core", found.core),
            ("lookup", found.lookup),
            ("unlock", found.unlock),
            ("modify", found.modify),
            ("remove", found.remove),
        ] {
            println!("{name} {:#x}", at - image.base);
        }
        println!("{:#x?}", found.layout);
    }

    #[test]
    fn moves_an_upload_and_keeps_the_rest_in_order() {
        const STRIDE: usize = 24;
        for (from, to, expected) in [(0, 3, [1, 2, 3, 0]), (3, 0, [3, 0, 1, 2]), (1, 2, [0, 2, 1, 3]), (2, 1, [0, 2, 1, 3])] {
            let mut items: Vec<u8> = (0..4u8).flat_map(|id| [id; STRIDE]).collect();
            // SAFETY: both places are inside the list.
            unsafe { reorder(items.as_mut_ptr(), STRIDE, from, to) };
            assert_eq!(items, expected.into_iter().flat_map(|id| [id; STRIDE]).collect::<Vec<u8>>());
        }
    }

    #[test]
    fn a_held_lock_is_not_taken_and_a_free_one_is_released() {
        let state = AtomicU8::new(1);
        assert!(lock(&state, 0).is_none());
        state.store(0, Ordering::Relaxed);
        drop(lock(&state, 0).unwrap());
        assert_eq!(state.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn reads_an_upload_by_its_layout() {
        let layout = Layout {
            mutex: 0,
            uploads: 0,
            stride: 128,
            id: 0,
            name: 8,
            mime: 32,
            description: 56,
            size: 80,
            spoiler: 88,
            source: 96,
        };
        let name = "a.png";
        let shared = [1usize, 1, 5, name.as_ptr() as usize, 5];
        let mut item = [0usize; 16];
        item[0] = 7;
        item[1..4].copy_from_slice(&[5, name.as_ptr() as usize, 5]);
        item[4] = NONE;
        item[7] = NONE;
        item[10] = 99;
        item[11] = 1;
        item[12] = 1;
        item[13] = shared.as_ptr() as usize;
        // SAFETY: the item holds each field at its offset.
        let upload = unsafe { read(&layout, item.as_ptr().cast()) };
        assert_eq!((upload.id, upload.size, upload.spoiler), (7, 99, true));
        assert_eq!((upload.name.as_str(), upload.path.as_deref()), (name, Some(name)));
        assert_eq!((upload.mime, upload.description), (None, None));
    }

    #[test]
    fn refuses_a_request_it_does_not_know() {
        assert!(parse("send", &json!({})).is_none());
        assert!(parse("remove", &json!({ "id": 5 })).is_none());
        assert!(parse("edit", &json!({ "id": "5", "filename": "  " })).is_none());
        assert!(matches!(
            parse("edit", &json!({ "id": "5", "description": null })),
            Some(Change::Edit { name: None, description: Some(None), spoiler: None, .. })
        ));
        assert!(matches!(parse("move", &json!({ "id": "5", "index": 2 })), Some(Change::Move(5, 2))));
    }
}
