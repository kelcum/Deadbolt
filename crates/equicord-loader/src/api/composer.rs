// Phoenix's chat input keeps its text in a RichTextState entity the chat pane owns. A hook on the
// composer's builder remembers each pane's editor and its text, and edits run on the main thread
// through the replace call Phoenix's own Paste as Plain Text makes. See docs/re/composer.md.

use core::ffi::c_void;
use core::mem::transmute;
use std::panic::catch_unwind;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use iced_x86::{Instruction, MemorySize, Mnemonic, OpKind, Register};
use serde_json::{json, Value};

use crate::api::{actions, notifications};
use crate::components::gpui;
use crate::utils::arguments;
use crate::utils::hook::{Hook, Trampoline};
use crate::utils::image::{unique, Arch, Image};
use crate::utils::sync::lock;
use crate::LogOnce;

const EDITOR_TYPE: &str = "mana_gpui::components::rich_text::state::RichTextState";
const BUILDER_ID: &[u8] = b"composer-send-fg";
const PASTE_PLAIN_ID: &[u8] = b"paste-as-plain-text";
const TYPING_FILE: &[u8] = b"ops/typing.rs";
const TYPING_COLUMN: u32 = 14;
// The builder's sret, the pane, three values it passes on, and its Context<ChatPaneView>, whose first word is the App.
const ARGUMENTS: usize = 6;
const TEXT_LIMIT: usize = 32 << 10;
const KEPT: usize = 4;
const MOST_EDITS: usize = 16;
// What Paste as Plain Text passes after the text: no newline handling, and keep the ranges the input protects.
const NEWLINE_HANDLER: u8 = 0;
const KEEP_PROTECTED: u8 = 1;

#[derive(Debug, PartialEq)]
struct Pane {
    editor: usize,
    channel_tag: usize,
    channel: usize,
}

#[derive(Debug, PartialEq)]
struct Editor {
    lookup: usize,
    entities: usize,
    text: usize,
    marked_tag: usize,
    marked: [usize; 2],
    selection: [usize; 2],
    replace: usize,
}

struct Found {
    builder: Result<usize, String>,
    pane: Result<(Pane, usize), String>,
    editor: Result<Editor, String>,
}

#[derive(Clone)]
struct Composer {
    handle: [u64; 4],
    channel: u64,
    seen: Instant,
    text: Option<String>,
}

enum Edit {
    Insert(String),
    Set(String),
}

struct Job {
    edit: Edit,
    handle: [u64; 4],
}

static FOUND: OnceLock<Found> = OnceLock::new();
static COMPOSERS: Mutex<Vec<Composer>> = Mutex::new(Vec::new());
static EDITS: Mutex<Vec<Edit>> = Mutex::new(Vec::new());
static TRAMPOLINE: Trampoline<Builder> = Trampoline::new();
static GONE: LogOnce = LogOnce::new();

type Builder = extern "C-unwind" fn(usize, usize, usize, usize, usize, usize) -> usize;
type Replace = extern "C-unwind" fn(*mut u8, usize, usize, *const u8, usize, u8, u8, *mut u64);

static IN_EDITOR: actions::Vtable = actions::Vtable {
    drop: 0,
    size: size_of::<Job>(),
    align: align_of::<Job>(),
    call_once: in_editor as *const c_void,
    call_mut: in_editor as *const c_void,
    call: in_editor as *const c_void,
};

/// # Safety
///
/// `at` holds a readable `T`.
unsafe fn read<T: Copy>(at: usize) -> T {
    // SAFETY: the caller's promise.
    unsafe { (at as *const T).read_unaligned() }
}

// The entity's data, or null once it was released, through the lookup Entity::read makes. Main thread only.
fn data(editor: &Editor, app: usize, id: u64) -> *mut u8 {
    // SAFETY: the lookup takes the App's entity map and the two halves of the id, and returns null for an unknown id.
    unsafe {
        let lookup: extern "C-unwind" fn(usize, u32, u32) -> *mut u8 = transmute(editor.lookup);
        lookup(app + editor.entities, id as u32, (id >> 32) as u32)
    }
}

/// # Safety
///
/// `state` is a live RichTextState.
unsafe fn text(editor: &Editor, state: *const u8) -> Option<String> {
    // SAFETY: the caller's promise, and the text is a String at the located offset.
    unsafe {
        let (at, len): (usize, usize) = (
            read(state as usize + editor.text),
            read(state as usize + editor.text + 8),
        );
        (len <= TEXT_LIMIT && (at != 0 || len == 0))
            .then(|| String::from_utf8_lossy(std::slice::from_raw_parts(at as *const u8, len)).into_owned())
    }
}

fn remember(pane: usize, cx: usize) {
    let Some(Found {
        pane: Ok((fields, _)),
        editor: Ok(editor),
        ..
    }) = FOUND.get()
    else {
        return;
    };
    // SAFETY: Phoenix builds the composer from its leased pane and Context, and reads the editor in it.
    let composer = unsafe {
        let handle: [u64; 4] = read(pane + fields.editor);
        let channel = match read::<u32>(pane + fields.channel_tag) {
            1 => read(pane + fields.channel),
            _ => 0,
        };
        let state = data(editor, read(cx), handle[0]);
        Composer {
            handle,
            channel,
            seen: Instant::now(),
            text: (!state.is_null()).then(|| text(editor, state)).flatten(),
        }
    };
    let mut composers = lock(&COMPOSERS);
    composers.retain(|known| known.handle[0] != composer.handle[0]);
    composers.push(composer);
    if composers.len() > KEPT {
        composers.remove(0);
    }
}

extern "C-unwind" fn detour(out: usize, pane: usize, a: usize, b: usize, c: usize, cx: usize) -> usize {
    // SAFETY: set before the entry is patched.
    let original = unsafe { TRAMPOLINE.original() };
    let built = original(out, pane, a, b, c, cx);
    let _ = catch_unwind(|| remember(pane, cx));
    built
}

// The chat input of the main window's channel, or the last one drawn when no pane shows that channel.
fn current() -> Option<Composer> {
    let composers = lock(&COMPOSERS);
    let channel = actions::channel();
    composers
        .iter()
        .filter(|composer| composer.channel == channel)
        .max_by_key(|composer| composer.seen)
        .or_else(|| composers.iter().max_by_key(|composer| composer.seen))
        .cloned()
}

unsafe extern "C" fn in_editor(job: *mut Job, state: *mut u8, _vtable: *const c_void, app: *mut c_void) {
    let Some(Found { editor: Ok(editor), .. }) = FOUND.get() else {
        return;
    };
    // SAFETY: run() passes a Job it keeps alive for the update, and Phoenix the leased RichTextState. The
    // Context is the App and the entity's weak handle, the four words of its Entity, which replace may clone and drop.
    unsafe {
        let job = &*job;
        let mut cx = [app as u64, job.handle[0], job.handle[1], job.handle[2], job.handle[3]];
        let (text, start, end) = match &job.edit {
            Edit::Set(text) => (text, 0, usize::MAX),
            Edit::Insert(text) => {
                let range = match read::<u8>(state as usize + editor.marked_tag) {
                    0 => editor.selection,
                    _ => editor.marked,
                };
                (text, read(state as usize + range[0]), read(state as usize + range[1]))
            }
        };
        let replace: Replace = transmute(editor.replace);
        replace(
            state,
            start,
            end,
            text.as_ptr(),
            text.len(),
            NEWLINE_HANDLER,
            KEEP_PROTECTED,
            cx.as_mut_ptr(),
        );
    }
}

fn run(app: *mut c_void) {
    let edits = std::mem::take(&mut *lock(&EDITS));
    let (Some(Found { editor: Ok(editor), .. }), Some(update)) = (FOUND.get(), actions::updater()) else {
        return;
    };
    let Some(composer) = current() else { return };
    for edit in edits {
        // The pane may have closed since it was drawn.
        if data(editor, app as usize, composer.handle[0]).is_null() {
            GONE.log(|| "composer: the chat input was closed before an edit ran".to_owned());
            return;
        }
        let mut job = Job {
            edit,
            handle: composer.handle,
        };
        // SAFETY: the erased update_entity, on the main thread with &mut App, and the handle names a live
        // RichTextState.
        unsafe {
            let update: actions::Update = transmute(update);
            update(
                app,
                composer.handle.as_ptr(),
                EDITOR_TYPE.as_ptr(),
                EDITOR_TYPE.len(),
                (&raw mut job).cast(),
                &IN_EDITOR,
            );
        }
    }
}

fn queue(edit: Edit) -> Result<Value, String> {
    let mut edits = lock(&EDITS);
    if edits.len() >= MOST_EDITS {
        return Err("too many chat input edits are waiting for the main thread".to_owned());
    }
    edits.push(edit);
    notifications::on_app(run).map_err(|refused| match refused {
        notifications::AppRefusal::NotHooked => {
            "App::push_effect is not hooked, nothing runs on the main thread".to_owned()
        }
        notifications::AppRefusal::Full => "too many tasks are waiting for the main thread".to_owned(),
    })?;
    Ok(Value::Null)
}

pub fn call(name: &str, args: &Value) -> Result<Value, String> {
    let text = || {
        args[0]
            .as_str()
            .map(str::to_owned)
            .filter(|text| text.len() <= TEXT_LIMIT)
            .ok_or_else(|| format!("{name}: argument 1 is not a string of at most {TEXT_LIMIT} bytes"))
    };
    let edit = match name {
        "getText" => None,
        "setText" => Some(Edit::Set(text()?)),
        "insertText" => Some(Edit::Insert(text()?)),
        _ => return Err(format!("{name} is not a chat input call")),
    };
    let found = FOUND
        .get()
        .ok_or_else(|| format!("{name} is not available, Phoenix was not searched"))?;
    for result in [
        found.builder.as_ref().map(|_| ()),
        found.pane.as_ref().map(|_| ()),
        found.editor.as_ref().map(|_| ()),
    ] {
        result.map_err(|err| format!("{name} is not available on this build: {err}"))?;
    }
    let Some(edit) = edit else {
        return Ok(json!(current().and_then(|composer| composer.text)));
    };
    actions::updater().ok_or_else(|| format!("{name}: update_entity is not available"))?;
    current().ok_or_else(|| format!("{name}: no chat input was drawn yet"))?;
    queue(edit)
}

fn function_of(image: &Image, sites: Vec<usize>, name: &str) -> Result<usize, String> {
    unique(
        sites
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .collect(),
        name,
    )
}

fn body(image: &Image, function: usize) -> Result<Vec<Instruction>, String> {
    let (start, end) = image
        .function_bounds(function)
        .ok_or_else(|| format!("{function:#x} has no bounds"))?;
    image
        .instructions(start, end - start)
        .ok_or_else(|| format!("{function:#x} is unreadable"))
}

fn is_frame(register: Register) -> bool {
    matches!(register, Register::RSP | Register::RBP | Register::RIP | Register::None)
}

fn is_load(ins: &Instruction, base: Register) -> bool {
    ins.mnemonic() == Mnemonic::Mov
        && ins.op0_kind() == OpKind::Register
        && ins.op1_kind() == OpKind::Memory
        && ins.memory_base() == base
        && ins.memory_index() == Register::None
        && ins.memory_size() == MemorySize::UInt64
}

// Phoenix tells the server it is typing from the chat pane: `add pane, editor; call Entity::read` gives the
// RichTextState, whose text it copies, after it read the channel out of the pane as `cmp [pane], 1` and
// `mov reg, [pane + channel]`. Returns the pane's fields and Entity<RichTextState>::read.
fn locate_pane(image: &Image) -> Result<(Pane, usize), String> {
    if !matches!(image.arch, Arch::X64) {
        return Err("only read on x64".to_owned());
    }
    let entries: Vec<usize> = image
        .functions_at_column(TYPING_FILE, TYPING_COLUMN)
        .into_iter()
        .map(|(start, _)| start)
        .collect();
    let entry = unique(entries, "typing entry")?;
    let mut callers: Vec<usize> = image
        .callers(entry)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    callers.sort_unstable();
    callers.dedup();
    let found: Vec<(Pane, usize)> = callers
        .into_iter()
        .filter_map(|caller| {
            let body = body(image, caller).ok()?;
            body.iter().enumerate().find_map(|(at, ins)| {
                let (pane, editor) = match (ins.mnemonic(), ins.op1_kind()) {
                    (Mnemonic::Add, OpKind::Immediate32to64) => (ins.op0_register(), ins.immediate32to64() as usize),
                    (Mnemonic::Lea, OpKind::Memory) if !ins.is_ip_rel_memory_operand() => {
                        (ins.memory_base(), ins.memory_displacement64() as usize)
                    }
                    _ => return None,
                };
                if is_frame(pane) || editor < 0x100 {
                    return None;
                }
                let read = body[at + 1..]
                    .iter()
                    .take(3)
                    .find_map(|ins| gpui::call_target(image, ins))?;
                let before = &body[..at];
                let channel_tag = before.iter().find_map(|ins| {
                    (ins.mnemonic() == Mnemonic::Cmp
                        && ins.op0_kind() == OpKind::Memory
                        && ins.memory_base() == pane
                        && ins.memory_size() == MemorySize::UInt32
                        && matches!(ins.op1_kind(), OpKind::Immediate8to32 | OpKind::Immediate32)
                        && ins.immediate(1) == 1)
                        .then(|| ins.memory_displacement64() as usize)
                })?;
                let channel = before
                    .iter()
                    .find(|ins| is_load(ins, pane))
                    .map(|ins| ins.memory_displacement64() as usize)?;
                Some((
                    Pane {
                        editor,
                        channel_tag,
                        channel,
                    },
                    read,
                ))
            })
        })
        .collect();
    match <[_; 1]>::try_from(found) {
        Ok([found]) => Ok(found),
        Err(found) => Err(format!("the chat pane's typing call is in {} functions", found.len())),
    }
}

// Paste as Plain Text is the handler whose address the chat input's menu takes just before the row's id. It
// picks the marked text, or the selection when nothing is marked, out of four fields of the RichTextState and
// replaces it. The replace call clamps both ends to the text, a String whose pointer and length it loads first.
fn locate_editor(image: &Image, read: usize) -> Result<Editor, String> {
    if !matches!(image.arch, Arch::X64) {
        return Err("only read on x64".to_owned());
    }
    let id = unique(image.string_refs(PASTE_PLAIN_ID), "paste-as-plain-text id")?;
    let menu = body(image, id)?;
    // The ELF loads the address out of its GOT.
    let handler = menu
        .iter()
        .filter(|ins| ins.ip() < id as u64 && ins.is_ip_rel_memory_operand())
        .filter_map(|ins| match ins.mnemonic() {
            Mnemonic::Lea => Some(ins.ip_rel_memory_address() as usize),
            Mnemonic::Mov if ins.op0_kind() == OpKind::Register => {
                image.read_usize(ins.ip_rel_memory_address() as usize)
            }
            _ => None,
        })
        .rfind(|&target| image.function_start(target) == Some(target))
        .ok_or("no handler before the paste-as-plain-text id")?;
    let handler = body(image, handler)?;
    let (call, fields) = handler
        .iter()
        .enumerate()
        .filter_map(|(at, ins)| Some((at, gpui::call_target(image, ins)?)))
        .find_map(|(at, target)| {
            let window = &handler[at.saturating_sub(16)..at];
            let tag = window.iter().find(|ins| {
                ins.mnemonic() == Mnemonic::Cmp
                    && ins.memory_size() == MemorySize::UInt8
                    && ins.op1_kind() == OpKind::Immediate8
                    && ins.immediate8() == 0
            })?;
            let mut fields: Vec<usize> = window
                .iter()
                .filter(|ins| {
                    ins.mnemonic() == Mnemonic::Lea
                        && ins.memory_base() == tag.memory_base()
                        && ins.memory_index() == Register::None
                })
                .map(|ins| ins.memory_displacement64() as usize)
                .collect();
            fields.sort_unstable();
            let fields: [usize; 4] = fields.try_into().ok()?;
            Some((target, (tag.memory_displacement64() as usize, fields)))
        })
        .ok_or("Paste as Plain Text does not pick a range and replace it")?;
    let (marked_tag, [marked_start, marked_end, start, end]) = fields;
    let replace = body(image, call)?;
    let head = &replace[..replace.len().min(16)];
    let base = head
        .iter()
        .find(|ins| ins.mnemonic() == Mnemonic::Mov && ins.op1_kind() == OpKind::Memory && !is_frame(ins.memory_base()))
        .map_or(Register::None, Instruction::memory_base);
    let loads: Vec<usize> = head
        .iter()
        .filter(|ins| is_load(ins, base))
        .map(|ins| ins.memory_displacement64() as usize)
        .take(2)
        .collect();
    let [text, len] = loads[..] else {
        return Err(format!("replace at {call:#x} does not load the text first"));
    };
    if len != text + 8 {
        return Err(format!(
            "replace at {call:#x} loads {text:#x} and {len:#x}, not a pointer and its length"
        ));
    }
    let reader = body(image, read)?;
    let lookup_at = reader
        .iter()
        .position(|ins| gpui::call_target(image, ins).is_some())
        .ok_or("Entity::read calls nothing")?;
    let entities = reader[..lookup_at]
        .iter()
        .find(|ins| ins.mnemonic() == Mnemonic::Lea && !is_frame(ins.memory_base()) && !ins.is_ip_rel_memory_operand())
        .map(|ins| ins.memory_displacement64() as usize)
        .ok_or("Entity::read does not offset the App to its entities")?;
    Ok(Editor {
        lookup: gpui::call_target(image, &reader[lookup_at]).unwrap_or_default(),
        entities,
        text,
        marked_tag,
        marked: [marked_start, marked_end],
        selection: [start, end],
        replace: call,
    })
}

fn locate(image: &Image) -> Found {
    let pane = locate_pane(image);
    Found {
        // The builder reads its stack by index, so the hook sits on its one caller, which passes the same arguments.
        builder: function_of(image, image.string_refs(BUILDER_ID), "composer builder")
            .and_then(|builder| function_of(image, image.callers(builder), "composer builder's caller")),
        editor: pane
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|(_, read)| locate_editor(image, *read)),
        pane,
    }
}

pub fn install(image: &Image) -> String {
    let found = FOUND.get_or_init(|| locate(image));
    let hooked = (|| {
        let builder = found.builder.clone()?;
        found.pane.as_ref().map_err(Clone::clone)?;
        found.editor.as_ref().map_err(Clone::clone)?;
        arguments::forwards(image, builder, ARGUMENTS).map_err(|refusal| refusal.describe("the builder"))?;
        // SAFETY: builder starts the one caller of the only function that names composer-send-fg, and the detour
        // forwards its arguments.
        unsafe { Hook::install(builder, &TRAMPOLINE, detour) }.map(|_| builder)
    })();
    match hooked {
        Ok(at) => format!("composer: hooked at {at:#x}"),
        Err(err) => format!("composer: off: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::utils::image::testing::load;
    use crate::utils::pins::{Offset, Pins};

    #[test]
    fn edits_are_checked_before_anything_runs() {
        let call = |name: &str, args: serde_json::Value| super::call(name, &args).unwrap_err();
        assert_eq!(
            call("setText", json!([1])),
            "setText: argument 1 is not a string of at most 32768 bytes"
        );
        assert_eq!(
            call("insertText", json!(["x".repeat(super::TEXT_LIMIT + 1)])),
            "insertText: argument 1 is not a string of at most 32768 bytes"
        );
        assert_eq!(call("clear", json!([])), "clear is not a chat input call");
    }

    #[test]
    fn locates_the_chat_input() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let found = super::locate(&image);
            let mut pins = Pins::open(&image, "composer");
            pins.address(
                "builder",
                found.builder.unwrap_or_else(|err| panic!("{variable}: {err}")),
            );
            if !matches!(image.arch, crate::utils::image::Arch::X64) {
                continue;
            }
            let (pane, read) = found.pane.unwrap_or_else(|err| panic!("{variable}: {err}"));
            let editor = found.editor.unwrap_or_else(|err| panic!("{variable}: {err}"));
            pins.pin("pane_editor_offset", Offset(pane.editor));
            pins.pin("pane_channel_tag_offset", Offset(pane.channel_tag));
            pins.pin("pane_channel_offset", Offset(pane.channel));
            pins.address("editor_read", read);
            pins.address("entity_lookup", editor.lookup);
            pins.pin("app_entities_offset", Offset(editor.entities));
            pins.pin("editor_text_offset", Offset(editor.text));
            pins.pin("editor_marked_tag_offset", Offset(editor.marked_tag));
            pins.pin("editor_marked_offset", Offset(editor.marked[0]));
            pins.pin("editor_selection_offset", Offset(editor.selection[0]));
            assert_eq!(editor.marked[1], editor.marked[0] + 8, "{variable}");
            assert_eq!(editor.selection[1], editor.selection[0] + 8, "{variable}");
            pins.address("editor_replace", editor.replace);
        }
    }

    #[test]
    fn the_hooked_builder_reads_six_arguments() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let builder = super::locate(&image).builder.unwrap();
        assert_eq!(crate::utils::arguments::count(&image, builder), Ok(super::ARGUMENTS));
    }
}
