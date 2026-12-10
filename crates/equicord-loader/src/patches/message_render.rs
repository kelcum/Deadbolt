// Phoenix builds each message of the chat in row_body (discord-desktop-message-row), which
// returns the header, text and attachments as one GPUI element. The hook puts that element
// in a column and adds what plugins answered under it. See docs/re/message-render.md.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use iced_x86::{Code, Instruction, Register};

use crate::api::message_render::{self, Click, Decoration, Position, Rendered, Shown};
use crate::components::gpui::{self, Div, Gpui, Variant};
use crate::utils::arguments::{self, Holding};
use crate::utils::hook::{Hook, Planned, Trampoline};
use crate::utils::image::{unique, Arch, Image};

// The width of the avatar column in front of a message's text, measured live on 2.0.101081.
const GUTTER: f32 = 65.0;
// An Arc's data follows its two counts.
const ARC_DATA: usize = 0x10;
const ARGUMENTS: usize = 11;

const PREPARE_ARGUMENTS: usize = 9;
const LOOKUP_ARGUMENTS: usize = 7;
// Phoenix clones and drops our texts like its own Arc<str>, so they start with a count it never brings to zero.
const IMMORTAL: usize = 1 << 40;
const KEPT_TEXTS: usize = 4096;

static TRAMPOLINE: Trampoline<RowBody> = Trampoline::new();
static PREPARE: Trampoline<Prepare> = Trampoline::new();
static LOOKUP: Trampoline<Lookup> = Trampoline::new();
static LAYOUT: OnceLock<Layout> = OnceLock::new();
// The row's copy of the author's display name, an Arc<str> and its length.
static NAME: OnceLock<usize> = OnceLock::new();
static PREPARED: Mutex<Option<HashMap<u64, u64>>> = Mutex::new(None);
static TEXTS: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);
static MISS: AtomicBool = AtomicBool::new(false);

type Prepare = extern "C-unwind" fn(usize, usize, usize, usize, usize, usize, usize, usize, usize) -> usize;
type Lookup = extern "C-unwind" fn(usize, usize, usize, usize, usize, usize, usize) -> usize;

type RowBody = extern "C-unwind" fn(
    *mut [u64; 4],
    usize,
    usize,
    usize,
    usize,
    f32,
    usize,
    usize,
    usize,
    usize,
    usize,
) -> *mut [u64; 4];

#[derive(Clone, Copy, Debug, PartialEq)]
struct Fields {
    // The row's Arc of the message record.
    row_message: usize,
    id: usize,
    channel: usize,
    author: usize,
    author_id: usize,
    content: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Layout {
    row_body: usize,
    fields: Fields,
}

// The chat model's prepare, which turns a message into what the row draws and keeps it per row,
// and the cache lookup it starts with.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Preparer {
    prepare: usize,
    lookup: usize,
}

struct Functions {
    row_body: usize,
    // The chat crate's content part, which reads the message from the row and calls both below.
    part: (usize, usize),
    prepare: (usize, usize),
    builder: (usize, usize),
    badges: (usize, usize, usize),
}

fn functions(image: &Image) -> Result<Functions, String> {
    let row_body = unique(
        image.functions_at_column(b"discord-desktop-message-row/src/chat/row_body.rs", 15),
        "message render: row body",
    )?;
    let prepare = unique(
        image.functions_at_column(b"discord-desktop-chat/src/ui/content.rs", 24),
        "message render: content prepare",
    )?;
    let builder = unique(
        image.functions_at_column(b"discord-desktop-chat/src/ui/content.rs", 28),
        "message render: content builder",
    )?;
    let callers = |(start, _): (usize, usize)| -> Vec<(usize, usize)> {
        image
            .callers(start)
            .into_iter()
            .filter_map(|site| image.function_bounds(site))
            .collect()
    };
    let calling_builder = callers(builder);
    let part = unique(
        callers(prepare)
            .into_iter()
            .filter(|bounds| calling_builder.contains(bounds))
            .collect(),
        "message render: content part",
    )?;
    let badges = unique(
        image
            .find(b"\x10username-badges-\xc0")
            .into_iter()
            .flat_map(|at| image.lea_refs(at))
            .filter_map(|site| image.function_bounds(site).map(|(start, end)| (start, end, site)))
            .collect(),
        "message render: username badges",
    )?;
    Ok(Functions {
        row_body: row_body.0,
        part,
        prepare,
        builder,
        badges,
    })
}

fn code(image: &Image, (start, end): (usize, usize)) -> Vec<Instruction> {
    image.instructions(start, end - start).unwrap_or_default()
}

fn plain_memory(ins: &Instruction) -> bool {
    ins.memory_index() == Register::None && !matches!(ins.memory_base(), Register::RIP | Register::RSP | Register::RBP)
}

// The first field the function loads through its second argument, and the instruction that loads it.
fn argument_load(image: &Image, bounds: (usize, usize), abi: arguments::Abi) -> Option<(usize, Register)> {
    let second = match abi {
        arguments::Abi::Win64 => Register::RDX,
        arguments::Abi::SysV => Register::RSI,
    };
    let probe = arguments::stack_probe(image, abi);
    let mut holding = Holding::new(second, abi);
    for ins in code(image, bounds) {
        if ins.code() == Code::Mov_r64_rm64 && plain_memory(&ins) && holding.holds(ins.memory_base()) {
            return Some((ins.memory_displacement64() as usize, ins.op0_register()));
        }
        if ins.code() == Code::Call_rel32_64 && probe(ins.near_branch_target() as usize) {
            continue;
        }
        holding.step(&ins);
    }
    None
}

fn fields(image: &Image, found: &Functions) -> Result<Fields, String> {
    let abi = arguments::abi(image).map_err(|refusal| refusal.describe("message render"))?;
    let (row_message, _) =
        argument_load(image, found.part, abi).ok_or("message render: the content part reads no row field")?;
    let (channel, _) =
        argument_load(image, found.prepare, abi).ok_or("message render: the content prepare reads no channel")?;
    let (start, end, site) = found.badges;
    let id = code(image, (start, end))
        .iter()
        .take_while(|ins| (ins.ip() as usize) < site)
        .filter(|ins| ins.code() == Code::Lea_r64_m && plain_memory(ins))
        .last()
        .and_then(|ins| (ins.memory_displacement64() as usize).checked_sub(ARC_DATA))
        .ok_or("message render: the username badges id has no message id")?;
    if channel != id + 8 {
        return Err(format!(
            "message render: message id {id:#x} and channel id {channel:#x} are not next to each other"
        ));
    }
    // The record keeps its author, its text (an Arc<str>), its id and its channel id in that order.
    // The content builder reads the author's user id and borrows the text at exactly those places.
    let (author, content) = (id - 0x18, id - 0x10);
    let builder = code(image, found.builder);
    let author_id = builder
        .windows(2)
        .find(|pair| {
            pair[0].code() == Code::Mov_r64_rm64
                && plain_memory(&pair[0])
                && pair[0].memory_displacement64() as usize == author
                && pair[1].code() == Code::Mov_r64_rm64
                && pair[1].memory_base() == pair[0].op0_register()
        })
        .map(|pair| pair[1].memory_displacement64() as usize)
        .ok_or(format!(
            "message render: the content builder reads no author at {author:#x}"
        ))?;
    if !builder.iter().any(|ins| {
        ins.code() == Code::Lea_r64_m && plain_memory(ins) && ins.memory_displacement64() as usize == content
    }) {
        return Err(format!(
            "message render: the content builder reads no text at {content:#x}"
        ));
    }
    Ok(Fields {
        row_message,
        id,
        channel,
        author,
        author_id,
        content,
    })
}

fn locate(image: &Image) -> Result<Layout, String> {
    if matches!(image.arch, Arch::Arm64) {
        return Err("message render: arm64 is not decoded".to_owned());
    }
    let found = functions(image)?;
    Ok(Layout {
        row_body: found.row_body,
        fields: fields(image, &found)?,
    })
}

// The row keeps the author's display name right after its message, and row_body clones that Arc.
fn author_name(image: &Image, row_body: usize, row_message: usize) -> Result<usize, String> {
    let abi = arguments::abi(image).map_err(|refusal| refusal.describe("message render"))?;
    let first = match abi {
        arguments::Abi::Win64 => Register::RCX,
        arguments::Abi::SysV => Register::RDI,
    };
    // Past a frame pointer prologue on macOS.
    let clones = |target: usize| {
        let code = image.instructions(target, 0x18).unwrap_or_default();
        code.windows(2).take(3).any(|pair| {
            pair[0].code() == Code::Mov_r64_rm64
                && pair[0].memory_base() == first
                && pair[0].memory_displacement64() == 0
                && pair[1].code() == Code::Inc_rm64
                && pair[1].has_lock_prefix()
                && pair[1].memory_base() == pair[0].op0_register()
        })
    };
    let code = code(
        image,
        image
            .function_at(row_body)
            .ok_or("message render: row body has no bounds")?,
    );
    let name = row_message + 8;
    let found = code.iter().enumerate().any(|(at, ins)| {
        ins.code() == Code::Lea_r64_m
            && plain_memory(ins)
            && ins.memory_displacement64() as usize == name
            && code[at + 1..]
                .iter()
                .take(4)
                .find(|next| next.code() == Code::Call_rel32_64)
                .is_some_and(|call| clones(call.near_branch_target() as usize))
    });
    if !found {
        return Err(format!(
            "message render: the row body clones no author name at {name:#x}"
        ));
    }
    Ok(name)
}

fn preparer(image: &Image) -> Result<Preparer, String> {
    let ours = image.functions_at_column(b"discord-desktop-chat-model/src/prepare.rs", 24);
    // The ELF calls some of these through the GOT, which Image::callers follows.
    let callers = |target: usize| -> Vec<usize> {
        image
            .callers(target)
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .collect()
    };
    let (row, _) = unique(
        image.functions_at_column(b"discord-desktop-message-row/src/chat/message_row.rs", 19),
        "message render: message row",
    )?;
    let prepare = unique(
        ours.iter()
            .map(|&(start, _)| start)
            .filter(|&start| {
                callers(start)
                    .into_iter()
                    .any(|caller| caller == row || callers(caller).contains(&row))
            })
            .collect(),
        "message render: prepare",
    )?;
    let lookup = unique(
        ours.iter()
            .map(|&(start, _)| start)
            .filter(|&start| callers(start) == [prepare])
            .collect(),
        "message render: prepare lookup",
    )?;
    Ok(Preparer { prepare, lookup })
}

fn read<T: Copy>(at: usize) -> T {
    // SAFETY: the callers only read fields the locator found in the record Phoenix is rendering.
    unsafe { (at as *const T).read_unaligned() }
}

fn snowflake(id: u64) -> bool {
    id > 1 << 32
}

// The record's id, a stamp that changes with its text, and how to read the rest.
fn message(record: usize, fields: &Fields) -> Option<(u64, u64, impl FnOnce() -> Shown)> {
    let (id, channel) = (read::<u64>(record + fields.id), read::<u64>(record + fields.channel));
    if !snowflake(id) || !snowflake(channel) {
        return None;
    }
    let (text, len) = (
        read::<usize>(record + fields.content),
        read::<usize>(record + fields.content + 8),
    );
    let stamp = (text as u64).rotate_left(16) ^ len as u64;
    let fields = *fields;
    Some((id, stamp, move || Shown {
        message: id,
        channel,
        author: match read::<usize>(record + fields.author) {
            0 => 0,
            user => read::<u64>(user + fields.author_id),
        },
        content: if len < 1 << 16 {
            // SAFETY: Phoenix keeps the message text as an Arc<str> of len bytes for as long as the row lives.
            let bytes = unsafe { std::slice::from_raw_parts((text + ARC_DATA) as *const u8, len) };
            String::from_utf8_lossy(bytes).into_owned()
        } else {
            String::new()
        },
    }))
}

pub fn immortal(text: &str) -> Option<usize> {
    let mut texts = TEXTS.lock().ok()?;
    let texts = texts.get_or_insert_default();
    if let Some(&arc) = texts.get(text) {
        return Some(arc);
    }
    if texts.len() >= KEPT_TEXTS {
        return None;
    }
    let mut bytes = Vec::with_capacity(ARC_DATA + text.len());
    bytes.extend_from_slice(&IMMORTAL.to_ne_bytes());
    bytes.extend_from_slice(&IMMORTAL.to_ne_bytes());
    bytes.extend_from_slice(text.as_bytes());
    let arc = Box::leak(bytes.into_boxed_slice()).as_ptr() as usize;
    texts.insert(text.to_owned(), arc);
    Some(arc)
}

fn replacement(record: usize, fields: &Fields) -> Option<(Option<(usize, usize)>, bool)> {
    let (id, stamp, shown) = message(record, fields)?;
    let content = message_render::rendered(id, stamp, shown).and_then(|rendered| rendered.content.clone());
    let swap = content.as_deref().and_then(|text| Some((immortal(text)?, text.len())));
    let hash = content.map_or(0, |text| {
        let mut hasher = DefaultHasher::new();
        text.hash(&mut hasher);
        hasher.finish() | 1
    });
    let mut prepared = PREPARED.try_lock().ok()?;
    let prepared = prepared.get_or_insert_default();
    let stale = prepared.get(&id).copied().unwrap_or(0) != hash;
    if stale {
        if prepared.len() >= KEPT_TEXTS {
            prepared.clear();
        }
        prepared.insert(id, hash);
    }
    Some((swap, stale))
}

#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn prepare_detour(
    state: usize,
    a: usize,
    b: usize,
    record: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
    g: usize,
) -> usize {
    // SAFETY: set before the entry is patched.
    let original = unsafe { PREPARE.original() };
    let found = catch_unwind(AssertUnwindSafe(|| {
        let fields = LAYOUT.get()?.fields;
        if !message_render::active() || record == 0 {
            return None;
        }
        Some((replacement(record, &fields)?, fields.content))
    }))
    .ok()
    .flatten();
    let Some(((swap, stale), at)) = found else {
        return original(state, a, b, record, c, d, e, f, g);
    };
    MISS.store(stale, Ordering::Relaxed);
    let own = swap.map(|text| {
        // SAFETY: at is the record's Arc<str> text, located in the code that reads it. Phoenix prepares on the
        // UI thread, and the record gets its own text back before this returns.
        unsafe {
            let field = (record + at) as *mut [usize; 2];
            let own = field.read_unaligned();
            field.write_unaligned([text.0, text.1]);
            own
        }
    });
    let out = original(state, a, b, record, c, d, e, f, g);
    if let Some(own) = own {
        // SAFETY: the same field, given back its own text.
        unsafe { ((record + at) as *mut [usize; 2]).write_unaligned(own) };
    }
    MISS.store(false, Ordering::Relaxed);
    out
}

extern "C-unwind" fn lookup_detour(state: usize, a: usize, b: usize, c: usize, d: usize, e: usize, f: usize) -> usize {
    if MISS.swap(false, Ordering::Relaxed) {
        return 0;
    }
    // SAFETY: set before the entry is patched.
    let original = unsafe { LOOKUP.original() };
    original(state, a, b, c, d, e, f)
}

fn on_click(id: &'static str) {
    if let Some(click) = Click::parse(id) {
        message_render::click(click);
    }
}

fn text(g: &Gpui, text: &str, size: f32, color: Option<[f32; 4]>) -> Div {
    g.inline_text(gpui::intern(text.to_owned()), size, color)
}

// Header decorations follow the author's name as text, and go under the message when its field is not found.
fn below(decoration: &Decoration) -> bool {
    decoration.position == Position::Body || NAME.get().is_none()
}

fn decorations<'a>(
    g: &Gpui,
    mut row: Div,
    message: u64,
    decorations: impl Iterator<Item = (usize, &'a Decoration)>,
) -> Div {
    for (index, decoration) in decorations {
        let color = decoration.color.unwrap_or([0.0, 0.0, 0.6, 1.0]);
        if let Some(icon) = &decoration.icon {
            row = g.child(row, g.hover_icon(gpui::intern(icon.clone()), 14.0, color, color));
        }
        let label = gpui::intern(decoration.text.clone());
        row = match (&decoration.click, &decoration.tooltip) {
            (click, Some(tooltip)) => g.tooltip_button(
                row,
                gpui::intern(
                    click
                        .as_ref()
                        .map_or_else(|| format!("equicord-tip:{message}:{index}"), Click::id),
                ),
                label,
                Variant::Secondary,
                gpui::intern(tooltip.clone()),
                click.as_ref().map(|_| on_click as fn(&'static str)),
            ),
            (Some(click), None) => g.button_for(row, gpui::intern(click.id()), label, Variant::Secondary, on_click),
            (None, None) => g.child(row, text(g, &decoration.text, 12.0, Some(color))),
        };
    }
    row
}

fn build(g: &Gpui, element: &mut [u64; 4], message: u64, rendered: &Rendered) -> Div {
    let indent = |div: Div| g.style(div, |style| style.px::<1>(style.layout.padding + 24, GUTTER));
    let mut column = g.push_any(g.flex_col(g.flex(g.div())), element);
    let below = || {
        rendered
            .decorations
            .iter()
            .enumerate()
            .filter(|(_, decoration)| below(decoration))
    };
    if below().next().is_some() {
        let row = g.style(indent(g.gap(g.flex(g.div()), 4.0)), |style| {
            style.align_items(gpui::AlignItems::Center)
        });
        column = g.child(column, decorations(g, row, message, below()));
    }
    for accessory in &rendered.accessories {
        let mut block = indent(g.stack(4.0));
        block = g.child(block, text(g, &accessory.text, 14.0, accessory.color));
        if !accessory.buttons.is_empty() {
            let mut buttons = g.gap(g.flex(g.div()), 6.0);
            for button in &accessory.buttons {
                buttons = g.button_for(
                    buttons,
                    gpui::intern(button.click.id()),
                    gpui::intern(button.label.clone()),
                    Variant::Secondary,
                    on_click,
                );
            }
            block = g.child(block, buttons);
        }
        column = g.child(column, block);
    }
    column
}

#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn detour(
    out: *mut [u64; 4],
    row: usize,
    a: usize,
    b: usize,
    c: usize,
    scale: f32,
    d: usize,
    e: usize,
    f: usize,
    g: usize,
    h: usize,
) -> *mut [u64; 4] {
    // SAFETY: set before the entry is patched.
    let original = unsafe { TRAMPOLINE.original() };
    let rendered = catch_unwind(AssertUnwindSafe(|| {
        let fields = LAYOUT.get()?.fields;
        if !message_render::active() || gpui::readiness().is_err() {
            return None;
        }
        let record = read::<usize>(row + fields.row_message).checked_add(ARC_DATA)?;
        let (id, stamp, shown) = message(record, &fields)?;
        Some((id, message_render::rendered(id, stamp, shown)?))
    }))
    .ok()
    .flatten();
    let Some((id, rendered)) = rendered else {
        return original(out, row, a, b, c, scale, d, e, f, g, h);
    };
    let name = catch_unwind(AssertUnwindSafe(|| {
        let &at = NAME.get()?;
        Some((at, renamed(row + at, &rendered)?))
    }))
    .ok()
    .flatten();
    let own = name.map(|(at, text)| {
        // SAFETY: at is the row's Arc<str> display name, located where row_body clones it. The row is Phoenix's
        // UI state for this message and gets its own name back before this returns.
        unsafe {
            let field = (row + at) as *mut [usize; 2];
            let own = field.read_unaligned();
            field.write_unaligned([text.0, text.1]);
            (field, own)
        }
    });
    if rendered.accessories.is_empty() && !rendered.decorations.iter().any(below) {
        original(out, row, a, b, c, scale, d, e, f, g, h);
    } else {
        let mut element = [0u64; 4];
        original(&mut element, row, a, b, c, scale, d, e, f, g, h);
        let gpui = Gpui;
        let column = build(&gpui, &mut element, id, &rendered);
        gpui.into_any(column, out.cast());
    }
    if let Some((field, own)) = own {
        // SAFETY: the same field, given back its own name.
        unsafe { field.write_unaligned(own) };
    }
    out
}

fn renamed(field: usize, rendered: &Rendered) -> Option<(usize, usize)> {
    let header: Vec<&str> = rendered
        .decorations
        .iter()
        .filter(|decoration| decoration.position == Position::Header)
        .map(|decoration| decoration.text.as_str())
        .collect();
    if rendered.author_name.is_none() && header.is_empty() {
        return None;
    }
    let mut name = match &rendered.author_name {
        Some(name) => name.clone(),
        None => {
            let (text, len) = (read::<usize>(field), read::<usize>(field + 8));
            if text == 0 || len > 1 << 10 {
                return None;
            }
            // SAFETY: Phoenix keeps the row's name as an Arc<str> of len bytes for as long as the row lives.
            let bytes = unsafe { std::slice::from_raw_parts((text + ARC_DATA) as *const u8, len) };
            String::from_utf8_lossy(bytes).into_owned()
        }
    };
    for text in header {
        name.push(' ');
        name.push_str(text);
    }
    Some((immortal(&name)?, name.len()))
}

pub fn install(image: &Image) -> String {
    let layout = match locate(image) {
        Ok(layout) => layout,
        Err(err) => return err,
    };
    if let Err(refusal) = arguments::forwards(image, layout.row_body, ARGUMENTS) {
        return refusal.describe("message render: row body");
    }
    let _ = LAYOUT.set(layout);
    let at = layout.row_body;
    let name = match author_name(image, at, layout.fields.row_message) {
        Ok(name) => {
            let _ = NAME.set(name);
            format!("name at row {name:#x}")
        }
        Err(err) => format!("names off: {err}"),
    };
    // SAFETY: at starts row_body, located by its panic Location, and the detour forwards all eleven arguments
    // with their types, the float in its own slot.
    if let Err(err) = unsafe { Hook::install(at, &TRAMPOLINE, detour) } {
        return format!("message render: hook failed: {err}");
    }
    let content = match preparer(image).and_then(|found| {
        arguments::forwards(image, found.prepare, PREPARE_ARGUMENTS)
            .and_then(|()| arguments::forwards(image, found.lookup, LOOKUP_ARGUMENTS))
            .map_err(|refusal| refusal.describe("message render: prepare"))?;
        Ok(found)
    }) {
        // SAFETY: both start functions located by their panic Locations under the row's caller, and the detours
        // forward all their arguments. The lookup detour only answers None, which the prepare handles as a miss.
        Ok(Preparer { prepare, lookup }) => match unsafe {
            Hook::install_all(&[
                Planned::new(prepare, &PREPARE, prepare_detour),
                Planned::new(lookup, &LOOKUP, lookup_detour),
            ])
        } {
            Ok(()) => format!("content at {prepare:#x} and {lookup:#x}"),
            Err((target, err)) => format!("content off, hook at {target:#x} failed: {err}"),
        },
        Err(err) => format!("content off: {err}"),
    };
    format!("message render: hooked at {at:#x}, {name}, {content}")
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::image::Arch;
    use crate::utils::pins::{Offset, Pins};

    #[test]
    fn locates_the_row_body_and_the_message_fields() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let mut pins = Pins::open(&image, "message_render");
            if matches!(image.arch, Arch::Arm64) {
                let row_body = crate::utils::image::unique(
                    image.functions_at_column(b"discord-desktop-message-row/src/chat/row_body.rs", 15),
                    "row body",
                )
                .unwrap_or_else(|err| panic!("{variable}: {err}"));
                pins.address("row_body", row_body.0);
                continue;
            }
            let layout = super::locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            pins.address("row_body", layout.row_body);
            let fields = layout.fields;
            pins.pin("row_message_offset", Offset(fields.row_message));
            pins.pin("id_offset", Offset(fields.id));
            pins.pin("author_offset", Offset(fields.author));
            pins.pin("author_id_offset", Offset(fields.author_id));
            let preparer = super::preparer(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            pins.address("prepare", preparer.prepare);
            pins.address("prepare_lookup", preparer.lookup);
            let name = super::author_name(&image, layout.row_body, fields.row_message)
                .unwrap_or_else(|err| panic!("{variable}: {err}"));
            pins.pin("row_name_offset", Offset(name));
            assert_eq!(fields.channel, fields.id + 8, "{variable}");
            assert_eq!(fields.content, fields.author + 8, "{variable}");
        }
    }

    #[test]
    fn the_row_body_reads_eleven_arguments() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let layout = super::locate(&image).unwrap();
        assert_eq!(
            crate::utils::arguments::count(&image, layout.row_body),
            Ok(super::ARGUMENTS)
        );
        let preparer = super::preparer(&image).unwrap();
        assert_eq!(
            crate::utils::arguments::count(&image, preparer.prepare),
            Ok(super::PREPARE_ARGUMENTS)
        );
        assert_eq!(
            crate::utils::arguments::count(&image, preparer.lookup),
            Ok(super::LOOKUP_ARGUMENTS)
        );
    }
}
