use std::ops::ControlFlow;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::api::SharedString;
use crate::components::gpui;
use crate::plugin_api::extensions;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::hook::Hook;
use crate::utils::image::{Image, Slots, Survivors, choose};
use crate::utils::ops::{Op, Target};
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

type Assemble = extern "C-unwind" fn(usize, *mut u8) -> usize;
type Layout = extern "C-unwind" fn(usize, usize, usize, *mut usize) -> usize;
type Append = extern "C-unwind" fn(usize, usize) -> usize;
type Style = extern "C-unwind" fn(usize) -> usize;

static ASSEMBLE: AtomicUsize = AtomicUsize::new(0);
static COZY: AtomicUsize = AtomicUsize::new(0);
static COMPACT: AtomicUsize = AtomicUsize::new(0);
static TARGET: OnceLock<HeaderTarget> = OnceLock::new();

fn called(image: &Image, target: Target) -> Option<usize> {
    match target {
        Target::Direct(at) => Some(at),
        Target::Slot(slot) => image.slot(slot, Slots::InImage),
        Target::Register(_) | Target::Memory(_) => None,
    }
}

pub fn locate(image: &Image) -> Result<HeaderTarget, String> {
    let referencing = |needle: &[u8]| crate::patches::locate::functions_referencing(image, needle);
    let both = |first: &[u8], second: &[u8]| -> Vec<usize> {
        referencing(first).intersection(&referencing(second)).copied().collect()
    };
    let builder =
        choose(both(b"\x0fmessage-author-", b"username-badges"), Survivors::One, Ok).named("message header builder")?;
    let assembler =
        choose(both(b"message-time-line", b"name-colon"), Survivors::One, Ok).named("message header assembler")?;
    let template =
        choose(image.find(b"\x0fmessage-author-"), Survivors::One, Ok).named("message author id template")?;

    let (from, to) = image
        .function_bounds(builder)
        .ok_or("message header builder bounds missing")?;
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
            formatted = Some(id);
        }
        if called(image, target) == Some(assembler)
            && let Value::Stack(parts) = state.argument(1)
            && let Some(id) = formatted
        {
            let found: Vec<usize> = (0..0x100)
                .step_by(8)
                .filter(|&offset| state.pointee(Value::Stack(parts + offset as i64)) == Value::Stack(id))
                .collect();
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
    let time_line = site(b"message-time-line", "message-time-line node")?;
    let colon = site(b"name-colon", "name-colon text")?;
    let mut compact = Vec::new();
    let mut styles: Vec<usize> = Vec::new();
    let mut styling = false;
    let mut tag = None;
    let mut compact_slot = None;
    flow::walk::<()>(image, from, to, |insn, state| {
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
        if styling {
            let chained = match state.argument(0) {
                Value::Argument(0) => styles.is_empty(),
                Value::Returned(previous) => previous.is_some() && previous == styles.last().copied(),
                _ => false,
            };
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
    let (Some((tag, append)), Some((compact_slot, compact_append))) = (tag, compact_slot) else {
        return Err("message header tag or compact slot not found".to_owned());
    };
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

extern "C-unwind" fn build_time(out: usize, id: usize, len: usize, attrs: usize, text: *const SharedString) -> usize {
    let target = TIME_BUILDER.load(Ordering::Acquire);
    let (channel, message) = RENDERING_ROW.get();
    let replacement = (message != 0
        && gpui::is_ready()
        && crate::api::settings_model::get_or("plugins.CustomTimestamps.enabled", false))
    .then(|| crate::plugin_api::message_accessories::custom_timestamp(channel, message))
    .flatten()
    .and_then(|value| SharedString::try_owned(&value));
    let label = replacement.as_ref().map_or(text, std::ptr::from_ref);
    // SAFETY: the builder borrows its final SharedString and writes the result through the caller's output pointer.
    let result = unsafe {
        #[cfg(target_arch = "x86_64")]
        {
            let build: extern "C-unwind" fn(usize, usize, usize, usize, *const SharedString) -> usize =
                std::mem::transmute(target);
            build(out, id, len, attrs, label)
        }
        #[cfg(target_arch = "aarch64")]
        {
            crate::utils::arm64::call_sret(target, out as *mut u8, [id, len, attrs, label as usize, 0, 0, 0, 0]);
            out
        }
    };
    if let Some(value) = replacement {
        REPLACED_TIME.set(message);
        // SAFETY: the builder took its own copy and this is our last use of the temporary owner.
        unsafe { SharedString::release(std::mem::transmute::<SharedString, [usize; 3]>(value)) };
    }
    result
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
    let borrowed = flow::walk_with_output(image, target, end, |ins, state| {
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
    borrowed.ok_or("message time text tag not found")?;
    Ok(([a, b], target))
}

pub fn locate_layouts(image: &Image) -> Result<[usize; 2], String> {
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
                && let Value::Returned(_) = state.argument(2)
                && let Value::Stack(_) = state.argument(3)
                && let Some(layout) = called(image, target)
                && !layouts.contains(&layout)
            {
                layouts.push(layout);
            }
            ControlFlow::Continue(())
        });
    }
    let taking = |count: u64| {
        choose(
            layouts.iter().copied().filter(|&layout| {
                let Some((from, to)) = image.function_bounds(layout) else {
                    return false;
                };
                let (mut body, mut name, mut nodes) = (None, None, None);
                flow::walk::<()>(image, from, to, |insn, state| {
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
                nodes == Some(Value::Constant(count))
            }),
            Survivors::One,
            Ok,
        )
    };
    Ok([
        taking(4).named("cozy message header layout")?,
        taking(3).named("compact message header layout")?,
    ])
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

unsafe fn decorate_row(nodes: *mut usize, compact: bool) {
    let (channel, message) = RENDERING_ROW.take();
    if channel != 0
        && message != 0
        && let Some(target) = TARGET.get()
        && gpui::is_ready()
        && extensions::has_visible_slot(RowKind::Decoration.slot())
    {
        // SAFETY: the first node of the array is the one after the name.
        unsafe { place(target, nodes, channel, message, compact) };
    }
}

extern "C-unwind" fn assemble(header: usize, parts: *mut u8) -> usize {
    // SAFETY: the trampoline is stored before the entry is patched.
    let original: Assemble = unsafe { std::mem::transmute(ASSEMBLE.load(Ordering::Acquire)) };
    if let Some(target) = TARGET.get()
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
    let target = locate(image)?;
    let [cozy_layout, compact_layout] = locate_layouts(image)?;
    for (function, count) in [
        (target.assembler, 2),
        (target.append, 2),
        (cozy_layout, 4),
        (compact_layout, 4),
    ]
    .into_iter()
    .chain(target.styles.iter().map(|&style| (style, 1)))
    {
        forwards(image, function, count).map_err(|refusal| refusal.describe("message header"))?;
    }
    let assembler = target.assembler;
    TARGET
        .set(target)
        .map_err(|_| "message header already prepared".to_owned())?;
    // SAFETY: the assembler takes the header node and the parts pointer, the layouts a style, two nodes and
    // the node array. All return the node, checked above.
    let hooks = unsafe {
        [
            Hook::install(assembler, assemble as *const () as usize, &ASSEMBLE)?,
            Hook::install(cozy_layout, cozy as *const () as usize, &COZY)?,
            Hook::install(compact_layout, compact as *const () as usize, &COMPACT)?,
        ]
    };
    std::mem::forget(hooks);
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
#[test]
fn locates_the_message_header_slots() {
    use crate::utils::pins::{Address, Offset, Pins};
    for fixture in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
        let Some((_memory, image)) = crate::utils::image::testing::load(fixture) else {
            continue;
        };
        let found = locate(&image).unwrap_or_else(|error| panic!("{fixture}: {error}"));
        let [cozy, compact] = locate_layouts(&image).unwrap_or_else(|error| panic!("{fixture}: {error}"));
        for (function, count) in [(found.assembler, 2), (found.append, 2), (cozy, 4), (compact, 4)]
            .into_iter()
            .chain(found.styles.iter().map(|&style| (style, 1)))
        {
            crate::utils::arguments::forwards(&image, function, count)
                .unwrap_or_else(|refusal| panic!("{fixture}: {}", refusal.describe("message header")));
        }
        let mut pins = Pins::open(&image, "message_header");
        let (sites, builder) = timestamp_calls(&image).unwrap_or_else(|error| panic!("{fixture}: {error}"));
        pins.list("time_calls", sites.map(|site| Address(site - image.base)));
        pins.address("time_builder", builder);
        pins.pin("assembler", Address(found.assembler - image.base));
        pins.pin("cozy_layout", Address(cozy - image.base));
        pins.pin("compact_layout", Address(compact - image.base));
        pins.pin("append", Address(found.append - image.base));
        pins.list("styles", found.styles.iter().map(|style| Address(style - image.base)));
        pins.pin("compact_offset", Offset(found.compact));
        pins.pin("tag_offset", Offset(found.tag));
        pins.pin("compact_slot_offset", Offset(found.compact_slot));
        pins.pin("message_offset", Offset(found.message));
    }
}
