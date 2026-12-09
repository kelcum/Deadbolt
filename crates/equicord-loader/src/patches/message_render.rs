// Phoenix builds each message of the chat in row_body (discord-desktop-message-row), which
// returns the header, text and attachments as one GPUI element. The hook puts that element
// in a column and adds what plugins answered under it. See docs/re/message-render.md.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::OnceLock;

use iced_x86::{Code, Instruction, Register};

use crate::api::message_render::{self, Click, Rendered, Shown};
use crate::components::gpui::{self, Div, Gpui, Variant};
use crate::utils::arguments::{self, Holding};
use crate::utils::hook::{Hook, Trampoline};
use crate::utils::image::{unique, Arch, Image};

// The width of the avatar column in front of a message's text, measured live on 2.0.101081.
const GUTTER: f32 = 65.0;
// An Arc's data follows its two counts.
const ARC_DATA: usize = 0x10;
const ARGUMENTS: usize = 11;

static TRAMPOLINE: Trampoline<RowBody> = Trampoline::new();
static LAYOUT: OnceLock<Layout> = OnceLock::new();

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

fn read<T: Copy>(at: usize) -> T {
    // SAFETY: the callers only read fields the locator found in the record Phoenix is rendering.
    unsafe { (at as *const T).read_unaligned() }
}

fn snowflake(id: u64) -> bool {
    id > 1 << 32
}

// The record's id, a stamp that changes with its text, and how to read the rest.
fn message(row: usize, fields: &Fields) -> Option<(u64, u64, impl FnOnce() -> Shown)> {
    let record = read::<usize>(row + fields.row_message).checked_add(ARC_DATA)?;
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

fn on_click(id: &'static str) {
    if let Some(click) = Click::parse(id) {
        message_render::click(click);
    }
}

fn text(g: &Gpui, text: &str, size: f32, color: Option<[f32; 4]>) -> Div {
    g.inline_text(gpui::intern(text.to_owned()), size, color)
}

fn build(g: &Gpui, element: &mut [u64; 4], rendered: &Rendered) -> Div {
    let indent = |div: Div| g.style(div, |style| style.px::<1>(style.layout.padding + 24, GUTTER));
    let mut column = g.push_any(g.flex_col(g.flex(g.div())), element);
    if !rendered.decorations.is_empty() {
        let mut row = g.style(indent(g.gap(g.flex(g.div()), 4.0)), |style| {
            style.align_items(gpui::AlignItems::Center)
        });
        for decoration in &rendered.decorations {
            let color = decoration.color.unwrap_or([0.0, 0.0, 0.6, 1.0]);
            if let Some(icon) = &decoration.icon {
                row = g.child(row, g.hover_icon(gpui::intern(icon.clone()), 14.0, color, color));
            }
            row = match &decoration.click {
                Some(click) => g.button_for(
                    row,
                    gpui::intern(click.id()),
                    gpui::intern(decoration.text.clone()),
                    Variant::Secondary,
                    on_click,
                ),
                None => g.child(row, text(g, &decoration.text, 12.0, Some(color))),
            };
        }
        column = g.child(column, row);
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
        let (id, stamp, shown) = message(row, &fields)?;
        message_render::rendered(id, stamp, shown)
    }))
    .ok()
    .flatten()
    .filter(|rendered| !rendered.decorations.is_empty() || !rendered.accessories.is_empty());
    let Some(rendered) = rendered else {
        return original(out, row, a, b, c, scale, d, e, f, g, h);
    };
    let mut element = [0u64; 4];
    original(&mut element, row, a, b, c, scale, d, e, f, g, h);
    let gpui = Gpui;
    let column = build(&gpui, &mut element, &rendered);
    gpui.into_any(column, out.cast());
    out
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
    // SAFETY: at starts row_body, located by its panic Location, and the detour forwards all eleven arguments
    // with their types, the float in its own slot.
    match unsafe { Hook::install(at, &TRAMPOLINE, detour) } {
        Ok(_) => format!("message render: hooked at {at:#x}"),
        Err(err) => format!("message render: hook failed: {err}"),
    }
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
    }
}
