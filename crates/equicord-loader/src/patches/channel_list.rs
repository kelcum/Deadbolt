// Text rows of the channel list are leyline trees: the list's row closure makes the row's props
// from the channel model, then builds the row. Voice rows come from a GPUI builder that gets the
// model inside its row, DM rows from a view that clones its DM model. The hooks lend the model a
// name with what plugins answered for the call, and hide the channel rows plugins hid. See
// docs/re/chrome.md.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use iced_x86::{Code, Instruction, Mnemonic, OpKind, Register};

use crate::api::channel_list;
use crate::components::gpui::{self, call_target, Gpui};
use crate::patches::message_render::immortal;
use crate::utils::arguments::{self, Abi, Holding};
use crate::utils::hook::{Hook, Planned, Trampoline};
use crate::utils::image::{unique, Arch, Image};

const TEXT_ROW: &[u8] = b"sidebar-channel";
const VOICE_ROW: &[u8] = b"ch-outer";
const DM_ROW: &[u8] = b"dm-row-frame";
const STYLE_TAKEN: &[u8] = b"internal error: entered unreachable code: a style taken is held once";
const PROPS_ARGUMENTS: usize = 6;
const ROW_ARGUMENTS: usize = 7;
const VOICE_ARGUMENTS: usize = 4;
const DM_ARGUMENTS: usize = 4;
// An Arc's data follows its two counts.
const ARC_DATA: usize = 0x10;
// taffy's Display::None.
const DISPLAY_NONE: u8 = 3;

static PROPS: Trampoline<Props> = Trampoline::new();
static ROW: Trampoline<Row> = Trampoline::new();
static VOICE: Trampoline<Voice> = Trampoline::new();
static DM: Trampoline<Dm> = Trampoline::new();
static LAYOUT: OnceLock<Layout> = OnceLock::new();
// Set by the props hook for the text row the closure builds next.
static HIDE: AtomicBool = AtomicBool::new(false);

type Props = extern "C-unwind" fn(usize, usize, usize, usize, usize, usize) -> usize;
type Row = extern "C-unwind" fn(usize, usize, usize, usize, usize, usize, usize) -> usize;
type Dm = extern "C-unwind" fn(usize, usize, usize, usize) -> usize;
type Voice = extern "C-unwind" fn(*mut [u64; 4], usize, usize, usize) -> *mut [u64; 4];
type Lent = Option<(*mut [usize; 2], [usize; 2])>;
type StyleMut = extern "C" fn(*mut usize) -> *mut u8;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Fields {
    id: usize,
    name: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Layout {
    props: usize,
    row: usize,
    style: usize,
    voice: usize,
    // The channel model in the voice row.
    model: usize,
    fields: Fields,
    dm: usize,
    dm_model: usize,
    dm_fields: Fields,
}

fn code(image: &Image, start: usize) -> Vec<Instruction> {
    image
        .function_bounds(start)
        .and_then(|(start, end)| image.instructions(start, end - start))
        .unwrap_or_default()
}

fn plain_memory(ins: &Instruction) -> bool {
    ins.memory_index() == Register::None && !matches!(ins.memory_base(), Register::RIP | Register::RSP | Register::RBP)
}

// The first and second integer arguments.
fn arguments(abi: Abi) -> (Register, Register) {
    match abi {
        Abi::Win64 => (Register::RCX, Register::RDX),
        Abi::SysV => (Register::RDI, Register::RSI),
    }
}

fn functions(image: &Image, anchor: &[u8]) -> Vec<usize> {
    let mut found: Vec<_> = image
        .string_refs(anchor)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

// The text row builder and the voice row builder both load "sidebar-channel", the voice row
// builder also "ch-outer".
fn builders(image: &Image) -> Result<(usize, usize), String> {
    let voice = unique(functions(image, VOICE_ROW), "channel list: voice row builder")?;
    let row = unique(
        functions(image, TEXT_ROW)
            .into_iter()
            .filter(|&found| found != voice)
            .collect(),
        "channel list: text row builder",
    )?;
    Ok((row, voice))
}

fn only_caller(image: &Image, target: usize, name: &str) -> Result<usize, String> {
    let mut found: Vec<_> = image
        .callers(target)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    found.dedup();
    unique(found, name)
}

// A function that takes a channel model second: its first load through the model is the id, and
// the first Arc it clones from the model (lea first argument, [model + name], then a call) the name.
fn fields(image: &Image, start: usize, abi: Abi) -> Option<Fields> {
    let (first, second) = arguments(abi);
    let code = code(image, start);
    let mut holding = Holding::new(second, abi);
    let (mut id, mut name) = (None, None);
    for (at, ins) in code.iter().enumerate() {
        if id.is_none() && ins.code() == Code::Mov_r64_rm64 && plain_memory(ins) && holding.holds(ins.memory_base()) {
            id = Some(ins.memory_displacement64() as usize);
        }
        if name.is_none()
            && ins.code() == Code::Lea_r64_m
            && ins.op0_register() == first
            && plain_memory(ins)
            && holding.holds(ins.memory_base())
            && code.get(at + 1).is_some_and(|next| next.mnemonic() == Mnemonic::Call)
        {
            name = Some(ins.memory_displacement64() as usize);
        }
        if let (Some(id), Some(name)) = (id, name) {
            return (name + ARC_DATA == id).then_some(Fields { id, name });
        }
        holding.step(ins);
    }
    None
}

// The row closure builds the props into a frame slot, then hands that slot to the row builder.
fn props_builder(image: &Image, closure: usize, row: usize, abi: Abi) -> Result<usize, String> {
    let (first, _) = arguments(abi);
    let mut slot = None;
    let mut calls = Vec::new();
    for ins in code(image, closure) {
        if ins.code() == Code::Lea_r64_m && ins.op0_register() == first && ins.memory_base() != Register::RIP {
            slot = Some((ins.memory_base(), ins.memory_displacement64()));
            continue;
        }
        if ins.mnemonic() != Mnemonic::Call {
            continue;
        }
        let target = call_target(image, &ins);
        if target == Some(row) {
            let found = calls.iter().rev().find(|(given, _)| *given == slot).map(|(_, at)| *at);
            return found
                .flatten()
                .ok_or_else(|| "channel list: the row closure builds no props".to_owned());
        }
        calls.push((slot.take(), target));
    }
    Err("channel list: the row closure never calls the row builder".to_owned())
}

// A builder that points its second argument at a model inside its own second argument (add or lea)
// and clones the model, whose id and name the clone reads.
fn model_in(image: &Image, builder: usize, abi: Abi) -> Option<(usize, Fields)> {
    let (_, second) = arguments(abi);
    let probe = arguments::stack_probe(image, abi);
    let mut holding = Holding::new(second, abi);
    let mut derived: Vec<(Register, usize)> = Vec::new();
    for ins in code(image, builder) {
        if ins.mnemonic() == Mnemonic::Call {
            let Some(target) = call_target(image, &ins).filter(|&target| !probe(target)) else {
                continue;
            };
            let model = derived
                .iter()
                .find(|(register, _)| *register == second)
                .map(|&(_, offset)| offset);
            if let (Some(model), Some(found)) = (model, fields(image, target, abi)) {
                return Some((model, found));
            }
        }
        let found = match ins.code() {
            Code::Add_rm64_imm8 | Code::Add_rm64_imm32
                if ins.op0_kind() == OpKind::Register && holding.holds(ins.op0_register()) =>
            {
                Some(ins.immediate32to64() as usize)
            }
            Code::Lea_r64_m if ins.memory_index() == Register::None && holding.holds(ins.memory_base()) => {
                Some(ins.memory_displacement64() as usize)
            }
            Code::Mov_r64_rm64 | Code::Mov_rm64_r64 if ins.op1_kind() == OpKind::Register => derived
                .iter()
                .find(|(register, _)| *register == ins.op1_register())
                .map(|&(_, offset)| offset),
            _ => None,
        };
        if ins.op0_kind() == OpKind::Register {
            derived.retain(|(register, _)| *register != ins.op0_register());
            if let Some(offset) = found {
                derived.push((ins.op0_register(), offset));
            }
        }
        holding.step(&ins);
    }
    None
}

// Leyline's style accessor takes the element and returns its GPUI StyleRefinement. The row's
// style setters call it, then store through the result. It makes the element unique and tail
// calls the accessor of its style, which panics with "a style taken is held once".
fn style_accessor(image: &Image, row: usize) -> Result<usize, String> {
    let taken: Vec<usize> = image
        .string_refs(STYLE_TAKEN)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    let accessor = |candidate: usize| {
        let code = code(image, candidate);
        code.len() < 16
            && code.iter().any(|ins| {
                matches!(ins.code(), Code::Jmp_rel32_64 | Code::Jmp_rel8_64)
                    && taken.contains(&(ins.near_branch_target() as usize))
            })
    };
    let mut found: Vec<usize> = code(image, row)
        .iter()
        .filter_map(|ins| call_target(image, ins))
        .filter(|&setter| {
            image
                .function_bounds(setter)
                .is_some_and(|(start, end)| end - start < 0x100)
        })
        .flat_map(|setter| code(image, setter))
        .filter_map(|ins| call_target(image, &ins))
        .filter(|&candidate| accessor(candidate))
        .collect();
    found.sort_unstable();
    found.dedup();
    unique(found, "channel list: leyline style accessor")
}

fn locate(image: &Image) -> Result<Layout, String> {
    if matches!(image.arch, Arch::Arm64) {
        return Err("channel list: arm64 is not decoded".to_owned());
    }
    let abi = arguments::abi(image).map_err(|refusal| refusal.describe("channel list"))?;
    let (row, voice) = builders(image)?;
    let closure = only_caller(image, row, "channel list: text row closure")?;
    let props = props_builder(image, closure, row, abi)?;
    let found = fields(image, props, abi).ok_or("channel list: the props builder reads no channel id and name")?;
    let (model, voice_fields) =
        model_in(image, voice, abi).ok_or("channel list: the voice row clones no channel model")?;
    if voice_fields != found {
        return Err("channel list: the voice row's model differs from the text row's".to_owned());
    }
    let dm = only_caller(
        image,
        unique(functions(image, DM_ROW), "channel list: DM row")?,
        "channel list: DM row view",
    )?;
    let (dm_model, dm_fields) = model_in(image, dm, abi).ok_or("channel list: the DM row view clones no model")?;
    Ok(Layout {
        props,
        row,
        style: style_accessor(image, row)?,
        voice,
        model,
        fields: found,
        dm,
        dm_model,
        dm_fields,
    })
}

fn read<T: Copy>(at: usize) -> T {
    // SAFETY: callers pass a field of a live channel model, located in the code that reads it.
    unsafe { (at as *const T).read_unaligned() }
}

// The model's name with what plugins answered, as an Arc<str> Phoenix may clone and drop.
fn renamed(model: usize, rendered: &channel_list::Rendered, fields: &Fields) -> Option<(usize, usize)> {
    let (arc, len) = (
        read::<usize>(model + fields.name),
        read::<usize>(model + fields.name + 8),
    );
    if arc == 0 || len > 1 << 10 {
        return None;
    }
    // SAFETY: the model keeps its name as an Arc<str> of len bytes for as long as it lives.
    let own = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts((arc + ARC_DATA) as *const u8, len) });
    let shown = rendered.name(&own)?;
    Some((immortal(&shown)?, shown.len()))
}

// Gives the model the name plugins answered until the returned field is put back, and says whether they hid it.
fn lend(model: usize, dm: bool) -> (Lent, bool) {
    let found = catch_unwind(AssertUnwindSafe(|| {
        let layout = LAYOUT.get()?;
        let fields = if dm { layout.dm_fields } else { layout.fields };
        if !channel_list::active(dm) || model == 0 {
            return None;
        }
        let rendered = channel_list::rendered(read::<u64>(model + fields.id), dm)?;
        Some((
            renamed(model, &rendered, &fields).map(|name| (name, fields.name)),
            rendered.hidden,
        ))
    }))
    .ok()
    .flatten();
    let Some((swap, hidden)) = found else {
        return (None, false);
    };
    // SAFETY: at is the model's Arc<str> name, located in the code that clones it. Phoenix builds rows on the UI
    // thread, and the caller gives the model its own name back before it returns.
    let lent = swap.map(|((arc, len), at)| unsafe {
        let field = (model + at) as *mut [usize; 2];
        (field, field.replace([arc, len]))
    });
    (lent, hidden)
}

fn give_back(lent: Lent) {
    if let Some((field, own)) = lent {
        // SAFETY: the field lend took the name from, given back its own.
        unsafe { field.write_unaligned(own) };
    }
}

extern "C-unwind" fn props(out: usize, model: usize, a: usize, b: usize, c: usize, d: usize) -> usize {
    // SAFETY: set before the entry is patched.
    let original = unsafe { PROPS.original() };
    let (lent, hidden) = lend(model, false);
    let out = original(out, model, a, b, c, d);
    give_back(lent);
    HIDE.store(hidden, Ordering::Relaxed);
    out
}

extern "C-unwind" fn row(props: usize, a: usize, b: usize, c: usize, d: usize, e: usize, f: usize) -> usize {
    // SAFETY: set before the entry is patched.
    let original = unsafe { ROW.original() };
    let hide = HIDE.swap(false, Ordering::Relaxed);
    let mut element = original(props, a, b, c, d, e, f);
    if hide && element != 0 && gpui::readiness().is_ok() {
        if let Some(layout) = LAYOUT.get() {
            // SAFETY: element is the leyline element the builder returned, and the accessor makes it unique before
            // it returns its style.
            unsafe {
                let style_mut: StyleMut = std::mem::transmute(layout.style);
                let style = style_mut(&mut element);
                Gpui.refine(style, |style| style.put(style.layout.display, DISPLAY_NONE));
            }
        }
    }
    element
}

extern "C-unwind" fn voice(out: *mut [u64; 4], row: usize, a: usize, b: usize) -> *mut [u64; 4] {
    // SAFETY: set before the entry is patched.
    let original = unsafe { VOICE.original() };
    let (lent, hidden) = lend(LAYOUT.get().map_or(0, |layout| row + layout.model), false);
    if hidden && gpui::readiness().is_ok() {
        give_back(lent);
        let g = Gpui;
        g.into_any(g.div(), out.cast());
        return out;
    }
    let out = original(out, row, a, b);
    give_back(lent);
    out
}

extern "C-unwind" fn dm(out: usize, state: usize, a: usize, b: usize) -> usize {
    // SAFETY: set before the entry is patched.
    let original = unsafe { DM.original() };
    let (lent, _) = lend(LAYOUT.get().map_or(0, |layout| state + layout.dm_model), true);
    let out = original(out, state, a, b);
    give_back(lent);
    out
}

pub fn install(image: &Image) -> String {
    let layout = match locate(image) {
        Ok(layout) => layout,
        Err(err) => return err,
    };
    for (at, count, name) in [
        (layout.props, PROPS_ARGUMENTS, "channel list: props builder"),
        (layout.row, ROW_ARGUMENTS, "channel list: text row builder"),
        (layout.voice, VOICE_ARGUMENTS, "channel list: voice row builder"),
        (layout.dm, DM_ARGUMENTS, "channel list: DM row view"),
    ] {
        if let Err(refusal) = arguments::forwards(image, at, count) {
            return refusal.describe(name);
        }
    }
    let _ = LAYOUT.set(layout);
    let hooks = [
        Planned::new(layout.props, &PROPS, props as Props),
        Planned::new(layout.row, &ROW, row as Row),
        Planned::new(layout.voice, &VOICE, voice as Voice),
        Planned::new(layout.dm, &DM, dm as Dm),
    ];
    // SAFETY: props builds a text row's props from the channel model it gets second, row builds the text row from
    // them and returns a leyline element, voice renders a voice row into an AnyElement. All three were found from
    // their element ids and the call graph, and the detours forward every argument.
    match unsafe { Hook::install_all(&hooks) } {
        Ok(()) => format!(
            "channel list: hooked the props builder at {:#x}, the text row at {:#x}, the voice row at {:#x} and the DM row at {:#x}",
            layout.props, layout.row, layout.voice, layout.dm
        ),
        Err((_, err)) => format!("channel list: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::image::Arch;
    use crate::utils::pins::{Offset, Pins};

    #[test]
    fn locates_the_channel_rows() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let mut pins = Pins::open(&image, "channel_list");
            if matches!(image.arch, Arch::Arm64) {
                let (row, voice) = super::builders(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
                pins.address("text_row", row);
                pins.address("voice_row", voice);
                let dm = crate::utils::image::unique(super::functions(&image, super::DM_ROW), "DM row");
                pins.address("dm_row", dm.unwrap_or_else(|err| panic!("{variable}: {err}")));
                continue;
            }
            let layout = super::locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            pins.address("props_builder", layout.props);
            pins.address("text_row", layout.row);
            pins.address("style_accessor", layout.style);
            pins.address("voice_row", layout.voice);
            pins.pin("voice_model_offset", Offset(layout.model));
            pins.pin("channel_id_offset", Offset(layout.fields.id));
            pins.pin("channel_name_offset", Offset(layout.fields.name));
            pins.address("dm_view", layout.dm);
            pins.pin("dm_model_offset", Offset(layout.dm_model));
            pins.pin("dm_id_offset", Offset(layout.dm_fields.id));
            pins.pin("dm_name_offset", Offset(layout.dm_fields.name));
        }
    }

    #[test]
    fn the_hooks_forward_every_argument() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let layout = super::locate(&image).unwrap();
        for (at, count) in [
            (layout.props, super::PROPS_ARGUMENTS),
            (layout.row, super::ROW_ARGUMENTS),
            (layout.voice, super::VOICE_ARGUMENTS),
            (layout.dm, super::DM_ARGUMENTS),
        ] {
            assert_eq!(crate::utils::arguments::count(&image, at), Ok(count));
        }
    }
}
