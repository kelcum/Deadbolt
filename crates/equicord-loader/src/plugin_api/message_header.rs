use std::ops::ControlFlow;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::api::SharedString;
use crate::components::gpui;
use crate::plugin_api::extensions;
use crate::utils::flow::{self, Holder, Test, Value};
use crate::utils::hook::Hook;
use crate::utils::image::{Arm64Jumps, Callees, Image, Slots, Survivors, choose};
use crate::utils::ops::{Cond, Op, Target};
use crate::utils::sys::is_plausible_ptr;

use super::native_accessories::runtime::decorations_box;
use super::{HEADER_DECORATIONS, RENDERING_ROW, RowKind, header_decorations, rendered_channel};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeaderTarget {
    pub assembler: usize,
    pub append: usize,
    pub styles: Vec<usize>,
    pub compact: usize,
    pub tag: usize,
    pub compact_slot: usize,
    pub message: usize,
}

impl HeaderTarget {
    fn forwarded(&self) -> impl Iterator<Item = (usize, usize)> {
        [(self.assembler, 2), (self.append, 2)]
            .into_iter()
            .chain(self.styles.iter().map(|&style| (style, 1)))
    }
}

type Assemble = extern "C-unwind" fn(usize, *mut u8) -> usize;
type Layout = extern "C-unwind" fn(usize, usize, usize, *mut usize) -> usize;
type SpacedLayout = extern "C-unwind" fn(usize, usize, usize, usize, *mut usize) -> usize;
type TaggedLayout = extern "C-unwind" fn(usize, usize, usize, usize, usize, *mut usize) -> usize;
type Append = extern "C-unwind" fn(usize, usize) -> usize;
type Style = extern "C-unwind" fn(usize) -> usize;

const COPIES: usize = 3;
const TAGGED_NODES: usize = 5;
const ELEMENT_NODE: u32 = 0;
const SPACER_NODE: u32 = 1;
const EMPTY_NODE: u32 = 2;

static ASSEMBLE: [AtomicUsize; COPIES] = [const { AtomicUsize::new(0) }; COPIES];
static COZY: AtomicUsize = AtomicUsize::new(0);
static COMPACT: AtomicUsize = AtomicUsize::new(0);
static TARGETS: OnceLock<Vec<HeaderTarget>> = OnceLock::new();

fn called(image: &Image, target: Target) -> Option<usize> {
    match target {
        Target::Direct(at) => Some(at),
        Target::Slot(slot) => image.slot(slot, Slots::InImage),
        Target::Register(_) | Target::Memory(_) => None,
    }
}

pub fn locate(image: &Image) -> Result<Vec<HeaderTarget>, String> {
    let referencing = |needle: &[u8]| crate::patches::locate::functions_referencing(image, needle);
    let both = |first: &[u8], second: &[u8]| -> Vec<usize> {
        let (helpers, holders) = (referencing(first), referencing(second));
        let direct: Vec<usize> = helpers.intersection(&holders).copied().collect();
        if !direct.is_empty() {
            return direct;
        }
        let mut callers: Vec<usize> = helpers
            .iter()
            .flat_map(|&helper| image.callers(helper))
            .filter_map(|site| image.function_start(site))
            .filter(|caller| holders.contains(caller))
            .collect();
        callers.sort_unstable();
        callers.dedup();
        callers
    };
    let builders = both(b"\x0fmessage-author-", b"username-badges");
    let assemblers = both(b"message-time-line", b"name-colon");
    if !(1..=COPIES).contains(&builders.len()) || builders.len() != assemblers.len() {
        return Err(format!(
            "message header builders and assemblers do not pair up ({} and {} matches)",
            builders.len(),
            assemblers.len()
        ));
    }
    let template =
        choose(image.find(b"\x0fmessage-author-"), Survivors::One, Ok).named("message author id template")?;
    let mut targets: Vec<HeaderTarget> = Vec::new();
    for builder in builders {
        let mut rule = Callees::CALLS;
        rule.arm64.jumps = Arm64Jumps::Skipped;
        let called = image.callees(builder, rule);
        let assembler = choose(
            assemblers.iter().copied().filter(|at| called.contains(at)),
            Survivors::One,
            Ok,
        )
        .named("message header assembler")?;
        let target = locate_copy(image, builder, assembler, template)?;
        if let Some(first) = targets.first()
            && (targets.iter().any(|other| other.assembler == assembler)
                || [target.compact, target.tag, target.compact_slot, target.message]
                    != [first.compact, first.tag, first.compact_slot, first.message]
                || target.styles.len() != first.styles.len()
                || box_calls(image, target.append)? != box_calls(image, first.append)?)
        {
            return Err("message header copies differ".to_owned());
        }
        targets.push(target);
    }
    Ok(targets)
}

fn box_calls(image: &Image, append: usize) -> Result<[usize; 2], String> {
    let (from, to) = image
        .function_bounds(append)
        .ok_or("message header append bounds missing")?;
    let calls = image.calls_in(from, to);
    let [(_, node), (_, reserve), ..] = calls[..] else {
        return Err("message header append does not reach the box".to_owned());
    };
    Ok([node, reserve])
}

fn formats_argument(image: &Image, helper: usize, template: usize) -> bool {
    let Some((from, to)) = image.function_bounds(helper).filter(|&(from, _)| from == helper) else {
        return false;
    };
    flow::walk::<()>(image, from, to, |insn, state| {
        if let Op::Call(_) = insn.op
            && let Some(at) = (0..4).position(|n| state.argument(n) == Value::Address(template))
            && let Value::Stack(arguments) = state.argument(at + 1)
            && let id @ Value::Stack(_) = state.pointee(Value::Stack(arguments))
            && state.pointee(id) == Value::Argument(0)
        {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    })
    .is_some()
}

fn locate_copy(image: &Image, builder: usize, assembler: usize, template: usize) -> Result<HeaderTarget, String> {
    let (from, to) = image
        .function_bounds(builder)
        .ok_or("message header builder bounds missing")?;
    let authors = crate::patches::locate::functions_referencing(image, b"\x0fmessage-author-");
    let mut formatted = None;
    let mut message = None;
    flow::walk::<()>(image, from, to, |insn, state| {
        let Op::Call(target) = insn.op else {
            return ControlFlow::Continue(());
        };
        if let Some(at) = (0..4).position(|n| state.argument(n) == Value::Address(template))
            && let Value::Stack(arguments) = state.argument(at + 1)
            && let Value::Stack(id) = state.pointee(Value::Stack(arguments))
        {
            formatted = Some((Some(id), state.pointee(Value::Stack(id))));
        }
        if formatted.is_none()
            && let value @ Value::Loaded { .. } = state.argument(0)
            && let Some(helper) = called(image, target)
            && authors.contains(&helper)
            && formats_argument(image, helper, template)
        {
            formatted = Some((None, value));
        }
        if called(image, target) == Some(assembler)
            && let Value::Stack(parts) = state.argument(1)
            && let Some((id, value)) = formatted
        {
            let holding = |same: &dyn Fn(Value) -> bool| -> Vec<usize> {
                (0..0x100)
                    .step_by(8)
                    .filter(|&offset| same(state.pointee(Value::Stack(parts + offset as i64))))
                    .collect()
            };
            let mut found = holding(&|held| id.is_some_and(|id| held == Value::Stack(id)));
            if found.is_empty()
                && let Value::Loaded {
                    from: Holder::Argument(_),
                    size: 8,
                    ..
                } = value
            {
                found = holding(&|held| matches!(held, Value::Stack(_)) && state.pointee(held) == value);
            }
            message = Some(found);
        }
        ControlFlow::Continue(())
    });
    let message = match message.as_deref() {
        Some(&[offset]) => offset,
        Some(found) => {
            return Err(format!(
                "message id in the header parts not unique ({} matches)",
                found.len()
            ));
        }
        None => return Err("message header builder never calls the assembler with the formatted id".to_owned()),
    };

    let (from, to) = image
        .function_bounds(assembler)
        .filter(|&(from, _)| from == assembler)
        .ok_or("message header assembler bounds missing")?;
    let formed = flow::addresses(image, from, to);
    let site = |text: &[u8], name: &str| {
        let strings = image.find(text);
        choose(
            formed
                .iter()
                .filter(|(_, target)| strings.contains(target))
                .map(|&(at, _)| at),
            Survivors::One,
            Ok,
        )
        .named(name)
    };
    let time_line = match site(b"message-time-line", "message-time-line node") {
        Ok(at) => at,
        Err(_) => {
            let helpers = crate::patches::locate::functions_referencing(image, b"message-time-line");
            choose(
                image
                    .calls_in(from, to)
                    .into_iter()
                    .filter(|(_, callee)| helpers.contains(callee))
                    .map(|(at, _)| at),
                Survivors::One,
                Ok,
            )
            .named("message-time-line helper call")?
        }
    };
    let colon = site(b"name-colon", "name-colon text")?;
    let mut compact = Vec::new();
    let mut styles: Vec<usize> = Vec::new();
    let mut styling = false;
    let mut tag = None;
    let mut compact_slot = None;
    let mut appended: Vec<(usize, usize)> = Vec::new();
    let mut checked: Option<(i64, usize)> = None;
    let mut wrapped: Vec<(usize, usize)> = Vec::new();
    flow::walk::<()>(image, from, to, |insn, state| {
        if let Op::Branch(absent) = insn.op {
            checked = match state.test(insn) {
                Some(Test {
                    lhs:
                        Value::Loaded {
                            from: Holder::Argument(1),
                            offset,
                            size: 8,
                        },
                    rhs: Value::Constant(0),
                    and: false,
                    size: 8,
                    cond: Cond::Equal,
                }) => Some((offset, absent)),
                _ => None,
            };
        }
        if compact.is_empty()
            && matches!(insn.op, Op::Load { size: 1, .. } | Op::Compare { .. })
            && let Some(mem) = insn.mem
            && mem.accessed() == 0
            && let Some(base) = mem.base
            && let Value::Loaded {
                from: Holder::Argument(1),
                offset,
                size: 8,
            } = state.value(base)
        {
            compact.push(offset as usize);
            styling = true;
        }
        let Op::Call(target) = insn.op else {
            return ControlFlow::Continue(());
        };
        let callee = called(image, target);
        if let Some((offset, absent)) = checked
            && state.argument(0)
                == (Value::Loaded {
                    from: Holder::Argument(1),
                    offset,
                    size: 8,
                })
        {
            wrapped.push((offset as usize, absent));
        }
        if styling {
            let chained = match state.argument(0) {
                Value::Argument(0) => styles.is_empty(),
                Value::Returned(previous) => previous.is_some() && previous == styles.last().copied(),
                _ => false,
            } && matches!(state.argument(1), Value::Argument(1) | Value::SecondReturned(_));
            match callee.filter(|_| chained) {
                Some(style) => styles.push(style),
                None => styling = false,
            }
        }
        if let Value::Loaded {
            from: Holder::Argument(1),
            offset,
            size: 8,
        } = state.argument(1)
            && let Some(callee) = callee
        {
            appended.push((offset as usize, callee));
            if insn.at < time_line {
                tag = Some((offset as usize, callee));
            }
            if insn.at < colon {
                compact_slot = Some((offset as usize, callee));
            }
        }
        ControlFlow::Continue(())
    });
    let [compact] = compact[..] else {
        return Err("compact flag of the message header parts not found".to_owned());
    };
    let (Some((mut tag, append)), Some((compact_slot, compact_append))) = (tag, compact_slot) else {
        return Err("message header tag or compact slot not found".to_owned());
    };
    if tag == compact_slot
        && let [(offset, absent)] = wrapped[..]
        && appended.contains(&(offset, append))
        && image
            .calls_in(absent, time_line)
            .iter()
            .filter(|&&(_, callee)| callee == append)
            .count()
            == 1
    {
        tag = offset;
    }
    if append != compact_append || tag == compact_slot || styles.is_empty() {
        return Err("message header slots are not appended the same way".to_owned());
    }
    Ok(HeaderTarget {
        assembler,
        append,
        styles,
        compact,
        tag,
        compact_slot,
        message,
    })
}

static TIME_BUILDER: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static REPLACED_TIME: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
extern "C-unwind" fn time_entry() {
    core::arch::naked_asm!(
        "mov x4, x3", "mov x3, x2", "mov x2, x1", "mov x1, x0", "mov x0, x8",
        "b {build}", build = sym build_time,
    );
}

struct OriginalTime {
    words: Option<[usize; 3]>,
    release: unsafe fn([usize; 3]),
}

impl Drop for OriginalTime {
    fn drop(&mut self) {
        if let Some(words) = self.words.take() {
            // SAFETY: Phoenix's caller moved ownership of its SharedString into this call, and we passed a
            // replacement instead, so nothing else reads or drops these words.
            unsafe { (self.release)(words) };
        }
    }
}

unsafe fn call_time_builder(
    target: usize,
    out: usize,
    id: usize,
    len: usize,
    attrs: usize,
    label: *const SharedString,
) -> usize {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: `target` takes `label` by value via pointer and writes the result through `out`.
        let build: extern "C-unwind" fn(usize, usize, usize, usize, *const SharedString) -> usize =
            unsafe { std::mem::transmute(target) };
        build(out, id, len, attrs, label)
    }
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: `target` takes `out` in x8 and `label` by value via pointer in x3.
        unsafe {
            crate::utils::arm64::call_sret(target, out as *mut u8, [id, len, attrs, label as usize, 0, 0, 0, 0]);
        }
        out
    }
}

unsafe fn substitute_time(
    text: *const SharedString,
    replacement: Option<SharedString>,
    message: u64,
    release: unsafe fn([usize; 3]),
    call: impl FnOnce(*const SharedString) -> usize,
) -> usize {
    let replaced = replacement.is_some();
    let original = (replaced && !text.is_null()).then(|| {
        // SAFETY: Phoenix's caller passed a live owned SharedString by pointer.
        unsafe { text.cast::<[usize; 3]>().read_unaligned() }
    });
    let _drop_original = OriginalTime {
        words: original,
        release,
    };
    // Phoenix's time builder consumes `label` by value, cloning it twice and moving the third copy into GPUI
    // (or dropping it on unwind), so `replacement` transfers ownership and must not be released here.
    let label = replacement.as_ref().map_or(text, std::ptr::from_ref);
    let result = call(label);
    if replaced {
        REPLACED_TIME.set(message);
    }
    result
}

extern "C-unwind" fn build_time(out: usize, id: usize, len: usize, attrs: usize, text: *const SharedString) -> usize {
    let target = TIME_BUILDER.load(Ordering::Acquire);
    let (channel, message) = RENDERING_ROW.get();
    let replacement = std::panic::catch_unwind(|| {
        (message != 0
            && gpui::is_ready()
            && crate::api::settings_model::get_or("plugins.CustomTimestamps.enabled", false))
        .then(|| crate::plugin_api::message_accessories::custom_timestamp(channel, message))
        .flatten()
        .and_then(|value| SharedString::try_owned(&value))
    })
    .ok()
    .flatten();
    // SAFETY: `text` is an owned SharedString moved from the caller, and `target` consumes `label` by value.
    unsafe {
        substitute_time(text, replacement, message, SharedString::release, |label| {
            call_time_builder(target, out, id, len, attrs, label)
        })
    }
}

fn timestamp_calls(image: &Image) -> Result<([usize; 2], usize), String> {
    let key = b"message-time-text";
    let first = usize::from(!image.arm64);
    let mut calls = Vec::new();
    for header in crate::patches::locate::functions_referencing(image, key) {
        let Some((start, end)) = image.function_bounds(header) else {
            continue;
        };
        flow::walk::<()>(image, start, end, |ins, state| {
            if let Op::Call(target) = ins.op
                && let Value::Address(id) = state.argument(first)
                && image.read(id, key.len()) == Some(key)
                && state.argument(first + 1) == Value::Constant(key.len() as u64)
                && matches!(state.argument(first + 2), Value::Stack(_))
                && matches!(state.argument(first + 3), Value::Stack(_))
                && let Some(target) = called(image, target)
            {
                calls.push((ins.at, target));
            }
            ControlFlow::Continue(())
        });
    }
    calls.sort_unstable();
    calls.dedup();
    let [(a, target), (b, other)] = calls[..] else {
        return Err(format!("expected two timestamp calls, found {}", calls.len()));
    };
    if target != other {
        return Err("message time builders differ".to_owned());
    }
    crate::utils::arguments::forwards(image, target, first + 4).map_err(|e| e.describe("message time"))?;
    let (_, end) = image
        .function_bounds(target)
        .ok_or("message time builder bounds missing")?;
    let reads_tag = flow::walk_with_output(image, target, end, |ins, state| {
        if let Op::Branch(_) = ins.op
            && let Some(test) = state.test(ins)
            && matches!(
                test.lhs,
                Value::Loaded {
                    from: Holder::Argument(3),
                    offset: 0,
                    size: 1
                }
            )
            && test.rhs == Value::Constant(u64::from(crate::api::ARC_TAG))
        {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    });
    reads_tag.ok_or("message time text tag not found")?;
    Ok(([a, b], target))
}

pub fn locate_layouts(image: &Image) -> Result<([usize; 2], usize), String> {
    let referencing = |needle: &[u8]| crate::patches::locate::functions_referencing(image, needle);
    let headers = referencing(b"message-time-text");
    let mut layouts = Vec::new();
    for &header in headers.intersection(&referencing(b"\x0fheader-app-tag-")) {
        let (from, to) = image
            .function_bounds(header)
            .ok_or("message row header bounds missing")?;
        flow::walk::<()>(image, from, to, |insn, state| {
            if let Op::Call(target) = insn.op
                && let Value::Stack(_) = state.argument(0)
                && let Value::Returned(_) = state.argument(1)
                && let Some(nodes) = match state.argument(2) {
                    Value::Returned(_) => [3, 4]
                        .into_iter()
                        .find(|&n| matches!(state.argument(n), Value::Stack(_))),
                    Value::Stack(_) => Some(TAGGED_NODES).filter(|&n| matches!(state.argument(n), Value::Stack(_))),
                    _ => None,
                }
                && let Some(layout) = called(image, target)
                && !layouts.contains(&(layout, nodes))
            {
                layouts.push((layout, nodes));
            }
            ControlFlow::Continue(())
        });
    }
    let taking = |count: u64| {
        choose(
            layouts.iter().copied().filter(|&(layout, from_argument)| {
                let Some((from, to)) = image.function_bounds(layout) else {
                    return false;
                };
                let (mut body, mut name, mut nodes) = (None, None, None);
                let (mut read, mut extent) = (false, 0);
                flow::walk::<()>(image, from, to, |insn, state| {
                    if let Op::Load { mem, size, pair, .. } = insn.op
                        && let Some(base) = mem.base
                        && state.value(base) == Value::Argument(from_argument as u8)
                    {
                        read |= mem.accessed() == 0;
                        extent = extent.max(mem.accessed() + i64::from(size) * (1 + i64::from(pair.is_some())));
                    }
                    let Op::Call(target) = insn.op else {
                        return ControlFlow::Continue(());
                    };
                    match state.argument(1) {
                        Value::Argument(1) => body = called(image, target),
                        Value::Returned(_) if body.is_some() && called(image, target) == body => name = body,
                        Value::Stack(array)
                            if name.is_some() && state.pointee(Value::Stack(array)) == Value::Constant(1) =>
                        {
                            nodes = Some(state.pointee(Value::Stack(array + 16)));
                        }
                        _ => {}
                    }
                    ControlFlow::Continue(())
                });
                read && nodes == Some(Value::Constant(count))
                    && (from_argument != TAGGED_NODES
                        || extent == 16 * count as i64 && takes_tagged_nodes(image, layout))
            }),
            Survivors::One,
            Ok,
        )
    };
    let (cozy, nodes) = taking(4).named("cozy message header layout")?;
    let (compact, compact_nodes) = taking(3).named("compact message header layout")?;
    if nodes != compact_nodes {
        return Err("message header layouts take their nodes differently".to_owned());
    }
    Ok(([cozy, compact], nodes))
}

fn takes_tagged_nodes(image: &Image, layout: usize) -> bool {
    let tests = |function: usize, found: &dyn Fn(Test) -> bool| {
        let Some((from, to)) = image.function_bounds(function).filter(|&(from, _)| from == function) else {
            return false;
        };
        flow::walk(image, from, to, |insn, state| match state.test(insn) {
            Some(test) if matches!(insn.op, Op::Branch(_)) && found(test) => ControlFlow::Break(()),
            _ => ControlFlow::Continue(()),
        })
        .is_some()
    };
    let converts = |function: usize| {
        tests(function, &|test| {
            test.lhs
                == (Value::Loaded {
                    from: Holder::Argument(0),
                    offset: 0,
                    size: 4,
                })
                && test.rhs == Value::Constant(u64::from(SPACER_NODE))
        }) && image.function_bounds(function).is_some_and(|(from, to)| {
            flow::walk(image, from, to, |insn, state| match insn.op {
                Op::Load { mem, size: 8, .. }
                    if mem.accessed() == 8 && mem.base.is_some_and(|base| state.value(base) == Value::Argument(0)) =>
                {
                    ControlFlow::Break(())
                }
                _ => ControlFlow::Continue(()),
            })
            .is_some()
        })
    };
    image.callees(layout, Callees::CALLS).into_iter().any(|children| {
        tests(children, &|test| {
            test.rhs == Value::Constant(u64::from(EMPTY_NODE)) && test.size == 4
        }) && image.callees(children, Callees::CALLS).into_iter().any(converts)
    })
}

extern "C-unwind" fn tagged_cozy(
    style: usize,
    body: usize,
    extra: usize,
    name: usize,
    spaced: usize,
    nodes: *mut usize,
) -> usize {
    // SAFETY: the trampoline is stored before the entry is patched, and `nodes` is the array of the layout.
    unsafe {
        decorate_tagged_row(nodes, false);
        std::mem::transmute::<usize, TaggedLayout>(COZY.load(Ordering::Acquire))(
            style, body, extra, name, spaced, nodes,
        )
    }
}

extern "C-unwind" fn tagged_compact(
    style: usize,
    body: usize,
    extra: usize,
    name: usize,
    spaced: usize,
    nodes: *mut usize,
) -> usize {
    // SAFETY: the trampoline is stored before the entry is patched, and `nodes` is the array of the layout.
    unsafe {
        decorate_tagged_row(nodes, true);
        std::mem::transmute::<usize, TaggedLayout>(COMPACT.load(Ordering::Acquire))(
            style, body, extra, name, spaced, nodes,
        )
    }
}

unsafe fn decorate_tagged_row(nodes: *mut usize, compact: bool) {
    // SAFETY: the first node is a live `{u32 tag, f32 space, Div}` that the layout consumes.
    unsafe {
        let tag = nodes.cast::<u32>();
        let old = match tag.read() {
            ELEMENT_NODE => nodes.add(1).read(),
            EMPTY_NODE => 0,
            _ => return,
        };
        let mut node = old;
        decorate_row(&mut node, compact);
        if node != old {
            nodes.add(1).write(node);
            tag.write(ELEMENT_NODE);
        }
    }
}

extern "C-unwind" fn cozy(style: usize, body: usize, name: usize, nodes: *mut usize) -> usize {
    // SAFETY: the trampoline is stored before the entry is patched, and `nodes` is the array of the layout.
    unsafe {
        decorate_row(nodes, false);
        std::mem::transmute::<usize, Layout>(COZY.load(Ordering::Acquire))(style, body, name, nodes)
    }
}

extern "C-unwind" fn compact(style: usize, body: usize, name: usize, nodes: *mut usize) -> usize {
    // SAFETY: the trampoline is stored before the entry is patched, and `nodes` is the array of the layout.
    unsafe {
        decorate_row(nodes, true);
        std::mem::transmute::<usize, Layout>(COMPACT.load(Ordering::Acquire))(style, body, name, nodes)
    }
}

extern "C-unwind" fn spaced_cozy(style: usize, body: usize, name: usize, spaced: usize, nodes: *mut usize) -> usize {
    unsafe {
        decorate_row(nodes, false);
        std::mem::transmute::<usize, SpacedLayout>(COZY.load(Ordering::Acquire))(style, body, name, spaced, nodes)
    }
}

extern "C-unwind" fn spaced_compact(style: usize, body: usize, name: usize, spaced: usize, nodes: *mut usize) -> usize {
    unsafe {
        decorate_row(nodes, true);
        std::mem::transmute::<usize, SpacedLayout>(COMPACT.load(Ordering::Acquire))(style, body, name, spaced, nodes)
    }
}

unsafe fn decorate_row(nodes: *mut usize, compact: bool) {
    let (channel, message) = RENDERING_ROW.take();
    if channel != 0
        && message != 0
        && let Some([target, ..]) = TARGETS.get().map(Vec::as_slice)
        && gpui::is_ready()
        && extensions::has_visible_slot(RowKind::Decoration.slot())
    {
        // SAFETY: the first node of the array is the one after the name.
        unsafe { place(target, nodes, channel, message, compact) };
    }
}

extern "C-unwind" fn assemble<const COPY: usize>(header: usize, parts: *mut u8) -> usize {
    // SAFETY: the trampoline is stored before the entry is patched.
    let original: Assemble = unsafe { std::mem::transmute(ASSEMBLE[COPY].load(Ordering::Acquire)) };
    if let Some(target) = TARGETS.get().and_then(|targets| targets.get(COPY))
        && gpui::is_ready()
        && extensions::has_visible_slot(RowKind::Decoration.slot())
    {
        // SAFETY: the locator decoded these parts offsets from this build's builder and assembler.
        unsafe { decorate(target, parts) };
    }
    original(header, parts)
}

unsafe fn decorate(target: &HeaderTarget, parts: *mut u8) {
    // SAFETY: the parts struct is live for the assembler call and holds these pointer words.
    let word = |offset: usize| unsafe { parts.add(offset).cast::<usize>().read() };
    let (flag, id) = (word(target.compact), word(target.message));
    if !is_plausible_ptr(flag) || !is_plausible_ptr(id) {
        return;
    }
    // SAFETY: both point into the builder's frame, a bool and the message id it formatted.
    let (compact, message) = unsafe { (*(flag as *const u8) != 0, *(id as *const u64)) };
    let Some(channel) = rendered_channel(message) else {
        return;
    };
    // SAFETY: the locator decoded this slot of the live parts.
    unsafe {
        let slot = parts.add(if compact { target.compact_slot } else { target.tag });
        place(target, slot.cast(), channel, message, compact);
    }
}

unsafe fn place(target: &HeaderTarget, slot: *mut usize, channel: u64, message: u64, compact: bool) {
    let replaced = REPLACED_TIME.take() == message;
    let Some(mut decorations) = header_decorations(channel, message, compact) else {
        return;
    };
    if replaced
        && let Some(entry) = decorations
            .entries
            .iter_mut()
            .find(|entry| entry.owner == "CustomTimestamps")
        && let Some(children) = entry.meta["node"]["children"].as_array_mut()
    {
        children.retain(|child| child["id"] != "custom-time");
    }
    // SAFETY: the slot is an `Option<Node>` the native caller consumes. Its old node moves into the box
    // and the box takes its place, so the native side still owns exactly one node there.
    unsafe {
        let append: Append = std::mem::transmute(target.append);
        let built = decorations_box(decorations, |node| {
            let node = target
                .styles
                .iter()
                .fold(node, |node, &style| std::mem::transmute::<usize, Style>(style)(node));
            append(node, slot.read())
        });
        if let Some(node) = built {
            slot.write(node);
        }
    }
}

pub(super) fn install(image: &Image) -> Result<(), String> {
    use crate::utils::arguments::forwards;
    let targets = locate(image)?;
    let ([cozy_layout, compact_layout], nodes) = locate_layouts(image)?;
    for (function, count) in [(cozy_layout, nodes + 1), (compact_layout, nodes + 1)]
        .into_iter()
        .chain(targets.iter().flat_map(HeaderTarget::forwarded))
    {
        forwards(image, function, count).map_err(|refusal| refusal.describe("message header"))?;
    }
    let assemblers: Vec<usize> = targets.iter().map(|target| target.assembler).collect();
    TARGETS
        .set(targets)
        .map_err(|_| "message header already prepared".to_owned())?;
    let [cozy_detour, compact_detour] = if nodes == TAGGED_NODES {
        [tagged_cozy as *const () as usize, tagged_compact as *const () as usize]
    } else if nodes == 4 {
        [spaced_cozy as *const () as usize, spaced_compact as *const () as usize]
    } else {
        [cozy as *const () as usize, compact as *const () as usize]
    };
    // SAFETY: the assembler takes the header node and the parts pointer, the layouts a style, two nodes,
    // an extra style and a flag on newer builds and the node array. All return the node, checked above.
    unsafe {
        let detours: [Assemble; COPIES] = [assemble::<0>, assemble::<1>, assemble::<2>];
        let hooks: Vec<(usize, usize, &AtomicUsize)> = assemblers
            .into_iter()
            .zip(detours)
            .zip(&ASSEMBLE)
            .map(|((assembler, detour), trampoline)| (assembler, detour as *const () as usize, trampoline))
            .chain([
                (cozy_layout, cozy_detour, &COZY),
                (compact_layout, compact_detour, &COMPACT),
            ])
            .collect();
        Hook::install_all(&hooks).map_err(|(_, error)| error)?;
    }
    HEADER_DECORATIONS.store(true, Ordering::Release);
    #[cfg(target_arch = "x86_64")]
    let time_entry = build_time;
    if let Err(error) = timestamp_calls(image).and_then(|(sites, builder)| {
        for site in sites {
            crate::utils::hook::replace_direct_call(image, site, builder, time_entry as *const () as usize, || {
                TIME_BUILDER.store(builder, Ordering::Release);
                Ok(())
            })?;
        }
        Ok(())
    }) {
        crate::log(&format!("CustomTimestamps: {error}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::atomic::AtomicUsize;

    thread_local! {
        static FREED: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    }

    unsafe fn mock_release(words: [usize; 3]) {
        if words[0] as u8 != crate::api::ARC_TAG {
            return;
        }
        let [strong, weak] = [0, 1].map(|at| (words[1] as *mut usize).wrapping_add(at));
        // SAFETY: test fixtures allocate an ArcInner-like `[strong, weak, ...]` buffer.
        unsafe {
            if AtomicUsize::from_ptr(strong).fetch_sub(1, Ordering::Release) != 1 {
                return;
            }
            if AtomicUsize::from_ptr(weak).fetch_sub(1, Ordering::Release) == 1 {
                FREED.with(|freed| freed.borrow_mut().push(words[1]));
            }
        }
    }

    fn arc_string(arc: &mut [usize; 6], len: usize) -> SharedString {
        arc[0] = 1;
        arc[1] = 1;
        // SAFETY: matches SharedString's `#[repr(C)]` layout for an `ARC_TAG` string.
        unsafe {
            std::mem::transmute::<[usize; 3], SharedString>([
                usize::from(crate::api::ARC_TAG),
                arc.as_mut_ptr() as usize,
                len,
            ])
        }
    }

    #[test]
    fn substituting_an_arc_timestamp_transfers_the_replacement_and_releases_the_original() {
        FREED.with(|freed| freed.borrow_mut().clear());
        REPLACED_TIME.set(0);
        let mut original_arc = [0usize; 6];
        let mut replacement_arc = [0usize; 6];
        let original = arc_string(&mut original_arc, 32);
        let replacement = arc_string(&mut replacement_arc, 32);
        let original_ptr = original_arc.as_ptr() as usize;
        let replacement_ptr = replacement_arc.as_ptr() as usize;
        let mut owners = Vec::new();

        // SAFETY: `original` and `replacement` point to live mock Arc buffers on the stack.
        let out = unsafe {
            substitute_time(&original, Some(replacement), 99, mock_release, |label| {
                // Mirror Phoenix's time builder: clone `label` twice and move the third copy into GPUI.
                let words = label.cast::<[usize; 3]>().read_unaligned();
                owners.push(SharedString::second_owner(words).unwrap());
                owners.push(SharedString::second_owner(words).unwrap());
                owners.push(words);
                777
            })
        };

        assert_eq!(out, 777);
        assert_eq!(REPLACED_TIME.take(), 99);
        assert_eq!(original_arc[..2], [0, 0]);
        assert_eq!(FREED.with(|freed| freed.borrow().clone()), vec![original_ptr]);
        assert_eq!(replacement_arc[..2], [3, 1]);

        for owner in owners {
            // SAFETY: each entry is one of the three live owners held by the mock GPUI tree.
            unsafe { mock_release(owner) };
        }
        assert_eq!(replacement_arc[..2], [0, 0]);
        assert_eq!(
            FREED.with(|freed| freed.borrow().clone()),
            vec![original_ptr, replacement_ptr]
        );
    }

    #[test]
    fn unwinding_through_a_substituted_timestamp_still_releases_the_original_once() {
        FREED.with(|freed| freed.borrow_mut().clear());
        REPLACED_TIME.set(0);
        let mut original_arc = [0usize; 6];
        let mut replacement_arc = [0usize; 6];
        let original = arc_string(&mut original_arc, 32);
        let replacement = arc_string(&mut replacement_arc, 32);
        let original_ptr = original_arc.as_ptr() as usize;
        let replacement_ptr = replacement_arc.as_ptr() as usize;

        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY: `original` and `replacement` point to live mock Arc buffers on the stack.
            unsafe {
                substitute_time(&original, Some(replacement), 88, mock_release, |label| {
                    // Mirror Phoenix's time builder unwind pad dropping its consumed `label`.
                    let words = label.cast::<[usize; 3]>().read_unaligned();
                    mock_release(words);
                    panic!("simulated gpui panic");
                })
            }
        }));

        assert!(result.is_err());
        assert_eq!(REPLACED_TIME.take(), 0);
        assert_eq!(original_arc[..2], [0, 0]);
        assert_eq!(replacement_arc[..2], [0, 0]);
        assert_eq!(
            FREED.with(|freed| freed.borrow().clone()),
            vec![replacement_ptr, original_ptr]
        );
    }

    #[test]
    fn leaving_the_timestamp_unreplaced_passes_ownership_of_the_original_unchanged() {
        FREED.with(|freed| freed.borrow_mut().clear());
        REPLACED_TIME.set(0);
        let mut original_arc = [0usize; 6];
        let original = arc_string(&mut original_arc, 32);
        let original_ptr = original_arc.as_ptr() as usize;
        let mut moved = None;

        // SAFETY: `original` points to a live mock Arc buffer on the stack.
        let out = unsafe {
            substitute_time(&original, None, 77, mock_release, |label| {
                assert_eq!(label, std::ptr::from_ref(&original));
                moved = Some(label.cast::<[usize; 3]>().read_unaligned());
                555
            })
        };

        assert_eq!(out, 555);
        assert_eq!(REPLACED_TIME.take(), 0);
        assert_eq!(original_arc[..2], [1, 1]);
        assert!(FREED.with(|freed| freed.borrow().is_empty()));

        // SAFETY: `moved` is the single owner transferred to the mock builder.
        unsafe { mock_release(moved.unwrap()) };
        assert_eq!(FREED.with(|freed| freed.borrow().clone()), vec![original_ptr]);
    }

    #[test]
    fn locates_the_message_header_slots() {
        use crate::utils::pins::{Address, Offset, Pins};
        for fixture in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(fixture) else {
                continue;
            };
            let found = locate(&image).unwrap_or_else(|error| panic!("{fixture}: {error}"));
            let ([cozy, compact], nodes) = locate_layouts(&image).unwrap_or_else(|error| panic!("{fixture}: {error}"));
            for (function, count) in [(cozy, nodes + 1), (compact, nodes + 1)]
                .into_iter()
                .chain(found.iter().flat_map(HeaderTarget::forwarded))
            {
                crate::utils::arguments::forwards(&image, function, count)
                    .unwrap_or_else(|refusal| panic!("{fixture}: {}", refusal.describe("message header")));
            }
            let mut pins = Pins::open(&image, "message_header");
            let (sites, builder) = timestamp_calls(&image).unwrap_or_else(|error| panic!("{fixture}: {error}"));
            pins.list("time_calls", sites.map(|site| Address(site - image.base)));
            pins.address("time_builder", builder);
            pins.pin("cozy_layout", Address(cozy - image.base));
            pins.pin("compact_layout", Address(compact - image.base));
            for (at, found) in found.iter().enumerate() {
                let name = |name: &str| {
                    if at == 0 {
                        name.to_owned()
                    } else {
                        format!("{name}_{at}")
                    }
                };
                pins.pin(&name("assembler"), Address(found.assembler - image.base));
                pins.pin(&name("append"), Address(found.append - image.base));
                pins.list(
                    &name("styles"),
                    found.styles.iter().map(|style| Address(style - image.base)),
                );
            }
            let found = &found[0];
            pins.pin("compact_offset", Offset(found.compact));
            pins.pin("tag_offset", Offset(found.tag));
            pins.pin("compact_slot_offset", Offset(found.compact_slot));
            pins.pin("message_offset", Offset(found.message));
        }
    }
}
