// The chat input keeps its text in a RichTextState entity the chat pane owns. The chat bar's hook on the
// composer builder hands each pane here after it is drawn, and the text is read out of its editor. Phoenix's
// typing call reads the same editor, which is where its offsets come from. Edits go through the replace call
// Phoenix's Paste as Plain Text makes, inside an update of the editor on the main thread.

use std::collections::HashMap;
use std::ffi::c_void;
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::Instant;
#[cfg(target_arch = "x86_64")]
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

#[cfg(target_arch = "x86_64")]
use crate::api::gateway;
use crate::api::state;
use crate::patches::locate::functions_referencing;
use crate::patches::middle_click_tweaks::focus_offsets;
use crate::patches::open_channel::{self, Vtable};
use crate::plugin_api::{extensions, notifications};
use crate::plugins::natives;
use crate::utils::flow::{self, Holder, Root};
use crate::utils::image::{Image, Slots};
use crate::utils::ops::{self, Mem, Op, Operand, Target};

const EDITOR_TYPE: &[u8] = b"mana_gpui::components::rich_text::state::RichTextState";
const PASTE_PLAIN_ID: &[u8] = b"paste-as-plain-text";
const TEXT_LIMIT: usize = 32 << 10;
#[cfg(target_arch = "x86_64")]
const MOST_CHANNELS: usize = 512;
#[cfg(target_arch = "x86_64")]
const MOST_PANES: usize = 8;
const MOST_EDITS: usize = 16;

#[derive(Debug)]
struct Fields {
    editor: usize,
    lookup: usize,
    entities: usize,
    text: usize,
}

#[derive(Debug)]
struct Edits {
    replace: usize,
    paste_plain: bool,
    marked_tag: usize,
    marked: usize,
    selection: usize,
}

#[derive(Clone)]
struct Draft {
    text: String,
    timestamp: u64,
}

struct Pane {
    view: [u64; 4],
    channel: u64,
    handle: [u64; 4],
    #[cfg(target_arch = "x86_64")]
    selection: [usize; 2],
    seen: Instant,
}

enum Edit {
    Insert(String),
    Set(String),
    Replace {
        channel: u64,
        draft: String,
        start: usize,
        end: usize,
        text: String,
    },
}

struct Job {
    edit: Edit,
    handle: [u64; 4],
}

static FIELDS: OnceLock<Fields> = OnceLock::new();
static EDITS: OnceLock<Edits> = OnceLock::new();
static FOCUS: OnceLock<usize> = OnceLock::new();
static DRAFTS: LazyLock<Mutex<HashMap<u64, Draft>>> = LazyLock::new(Mutex::default);
static PANES: LazyLock<Mutex<HashMap<u64, Pane>>> = LazyLock::new(Mutex::default);
static WAITING: AtomicUsize = AtomicUsize::new(0);

static IN_EDITOR: Vtable = Vtable {
    drop: 0,
    size: size_of::<Job>(),
    align: align_of::<Job>(),
    call: [in_editor as *const c_void; 3],
};

fn loaded(value: flow::Value, holder: Holder) -> Option<(i64, u8)> {
    match value {
        flow::Value::Loaded { from, offset, size } if from == holder => Some((offset, size)),
        _ => None,
    }
}

fn locate(image: &Image) -> Result<Fields, String> {
    let mut entries: Vec<usize> = image
        .functions_at_column(b"ops/typing.rs", 14)
        .into_iter()
        .map(|(start, _)| start)
        .collect();
    entries.dedup();
    let [entry] = entries[..] else {
        return Err(format!("typing entry not unique ({} matches)", entries.len()));
    };
    let named = functions_referencing(image, EDITOR_TYPE);
    let mut found: Vec<Fields> = image
        .callers(entry)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .filter(|caller| named.contains(caller))
        .filter_map(|caller| {
            // `lookup(app + entities, [pane + editor], [pane + editor + 4])` finds the RichTextState, and the text's
            // pointer and length are the first two words loaded out of it.
            let (start, end) = image.function_bounds(caller)?;
            let mut entities = None;
            let mut call: Option<(usize, usize, usize)> = None;
            let mut text = None;
            flow::walk(image, start, end, |insn, state| {
                match (insn.op, call) {
                    (Op::Add { src, imm, .. }, None)
                        if loaded(state.value(src), Holder::Argument(1)) == Some((0, 8)) =>
                    {
                        entities = Some(imm as usize);
                    }
                    (Op::Call(target), None) => {
                        let target = match target {
                            Target::Direct(at) => Some(at),
                            Target::Slot(slot) => image.slot(slot, Slots::InImage),
                            Target::Register(_) | Target::Memory(_) => None,
                        };
                        if let (Some(target), Some((editor, 4)), Some((high, 4)), Some(entities)) = (
                            target,
                            loaded(state.argument(1), Holder::Argument(0)),
                            loaded(state.argument(2), Holder::Argument(0)),
                            entities,
                        ) && high == editor + 4
                        {
                            call = Some((target, editor as usize, entities));
                        }
                    }
                    (Op::Load { mem, size: 8, .. }, Some((lookup, ..))) => {
                        let Some((offset, 8)) = loaded(state.load(mem, 0, 8), Holder::Returned(Some(lookup))) else {
                            return ControlFlow::Continue(());
                        };
                        match text {
                            Some(pointer) if offset == pointer + 8 => return ControlFlow::Break(()),
                            _ => text = Some(offset),
                        }
                    }
                    _ => {}
                }
                ControlFlow::Continue(())
            })?;
            let (lookup, editor, entities) = call?;
            Some(Fields {
                editor,
                lookup,
                entities,
                text: text? as usize,
            })
        })
        .collect();
    if found.len() != 1 {
        return Err(format!("the chat pane's typing call is in {} functions", found.len()));
    }
    Ok(found.remove(0))
}

fn locate_edits(image: &Image, text: usize) -> Result<Edits, String> {
    let sites: Vec<usize> = image
        .find(PASTE_PLAIN_ID)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    let [site] = sites[..] else {
        return Err(format!("paste-as-plain-text id not unique ({} matches)", sites.len()));
    };
    let menu = image
        .function_start(site)
        .ok_or("the paste-as-plain-text id is in no function")?;
    // The menu takes the handler's address just before the row's id, the ELF out of its GOT.
    let handler = ops::code(image, menu, site)
        .into_iter()
        .filter_map(|insn| match insn.op {
            Op::Address { target, .. } => Some(target),
            Op::Load {
                mem: Mem { base: None, offset, .. },
                size: 8,
                ..
            } => image.read_uint(offset as usize, 8),
            _ => None,
        })
        .rfind(|&target| image.function_start(target) == Some(target))
        .ok_or("no handler before the paste-as-plain-text id")?;
    // It replaces the marked range when the tag is set and the selection otherwise, `(state, start, end, ...)`.
    let (start, end) = image
        .function_bounds(handler)
        .ok_or("the paste handler has no bounds")?;
    let mut fields = Vec::new();
    let mut tag = None;
    let edits = flow::walk(image, start, end, |insn, state| {
        match insn.op {
            Op::Add { src, imm, .. } if state.value(src) == flow::Value::Argument(0) => fields.push(imm as usize),
            Op::Compare {
                lhs: Operand::Mem(mem),
                rhs: Operand::Imm(0),
            } => {
                if let Some((offset, _)) = loaded(state.load(mem, 0, 1), Holder::Argument(0)) {
                    tag = Some(offset as usize);
                }
            }
            Op::Call(Target::Direct(replace)) => {
                fields.sort_unstable();
                if state.argument(0) == flow::Value::Argument(0)
                    && let Some(marked_tag) = tag
                    && let [marked, marked_end, selection, selection_end] = fields[..]
                    && marked == marked_tag + 8
                    && marked_end == marked + 8
                    && selection_end == selection + 8
                {
                    return ControlFlow::Break(Edits {
                        replace,
                        paste_plain: false,
                        marked_tag,
                        marked,
                        selection,
                    });
                }
                fields.clear();
                tag = None;
            }
            _ => {}
        }
        ControlFlow::Continue(())
    })
    .ok_or("Paste as Plain Text does not pick a range and replace it")?;
    let (start, end) = image
        .function_bounds(edits.replace)
        .ok_or("the replace call has no bounds")?;
    let mut loads = Vec::new();
    flow::walk(image, start, end, |insn, state| {
        if let Op::Load { mem, size: 8, .. } = insn.op
            && let Some((offset, 8)) = loaded(state.load(mem, 0, 8), Holder::Argument(0))
        {
            loads.push(offset as usize);
        }
        match loads.len() {
            2 => ControlFlow::Break(()),
            _ => ControlFlow::Continue(()),
        }
    });
    if loads != [text, text + 8] {
        return Err(format!(
            "replace at {:#x} loads {loads:#x?} first, not the text at {text:#x}",
            edits.replace - image.base
        ));
    }
    let entry = if image.read(image.base, 2) == Some(b"MZ") {
        80
    } else {
        72
    };
    let paste_plain = crate::patches::edit_attachments::paste_handler(image, entry).is_ok_and(|paste| {
        image
            .callees(paste, crate::utils::image::Callees::CALLS)
            .contains(&edits.replace)
    });
    Ok(Edits { paste_plain, ..edits })
}

fn locate_focus(image: &Image, window_focus: usize) -> Result<usize, String> {
    let compares_focus = |function: usize| {
        let Some((start, end)) = image.function_bounds(function) else {
            return false;
        };
        let reads: Vec<usize> = iced_x86::Decoder::with_ip(
            64,
            image.read(start, end - start).unwrap_or_default(),
            start as u64,
            iced_x86::DecoderOptions::NONE,
        )
        .into_iter()
        .filter(|insn| insn.op1_kind() == iced_x86::OpKind::Memory && insn.memory_size().size() == 4)
        .map(|insn| insn.memory_displacement64() as usize)
        .collect();
        reads == [0, 4, window_focus, window_focus + 4]
    };
    let mut found: Vec<usize> = image
        .functions_at_column(b"rich_text/state.rs", 31)
        .into_iter()
        .filter_map(|(start, end)| {
            let mut called = false;
            flow::walk(image, start, end, |insn, state| {
                let Op::Call(target) = insn.op else {
                    return ControlFlow::Continue(());
                };
                let focus = match (target, state.argument(0)) {
                    (Target::Direct(target), flow::Value::Offset { from, offset }) if compares_focus(target) => {
                        Some((from, offset as usize))
                    }
                    _ => None,
                };
                let captured = flow::Value::Loaded {
                    from: Holder::Loaded {
                        from: Root::Argument(0),
                        offset: 0,
                    },
                    offset: 0,
                    size: 8,
                };
                let first = !std::mem::replace(&mut called, true);
                match (focus, state.argument(1)) {
                    (Some((Holder::Argument(0), offset)), flow::Value::Argument(1)) if first => {
                        ControlFlow::Break(Some(offset))
                    }
                    (Some((Holder::Argument(1), offset)), window) if window == captured => {
                        ControlFlow::Break(Some(offset))
                    }
                    (Some(_), _) => ControlFlow::Break(None),
                    _ => ControlFlow::Continue(()),
                }
            })?
        })
        .collect();
    found.dedup();
    let [focus] = found[..] else {
        return Err(format!("editor focus handle not unique ({} matches)", found.len()));
    };
    Ok(focus)
}

/// Whether the focused id is a chat input's, None when the editor's focus handle was not found.
///
/// # Safety
///
/// `app` is the App, on the main thread.
pub(crate) unsafe fn focused_channel(app: *mut c_void, focused: [u32; 2]) -> Option<Option<u64>> {
    let (fields, focus) = (FIELDS.get()?, FOCUS.get()?);
    let panes: Vec<(u64, u64)> = PANES
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .iter()
        .map(|(&id, pane)| (id, pane.channel))
        .collect();
    Some(
        panes
            .into_iter()
            .find(|&(id, _)| {
                // SAFETY: the caller's promise. The lookup returns null for a released or leased editor, and a live one keeps
                // its FocusId at the located offset, generation first like the window's.
                unsafe {
                    let state = editor_state(fields, app as usize, id);
                    !state.is_null() && state.add(*focus).cast::<[u32; 2]>().read_unaligned() == focused
                }
            })
            .map(|(_, channel)| channel),
    )
}

/// # Safety
///
/// `pane` is the ChatPaneView and `cx` its Context the composer builder was called with, on the main thread.
#[cfg(target_arch = "x86_64")]
pub(crate) unsafe fn remember(pane: usize, channel: u64, cx: usize) {
    let Some(fields) = FIELDS.get() else { return };
    if channel == 0 {
        return;
    }
    // SAFETY: the caller's promise. The lookup takes the App's entity map and the two halves of the editor's id,
    // and returns null for a released or leased entity. The text is a String at the located offset, checked before
    // it is read, and the editor is not changed while it is drawn.
    let (handle, bytes, selection) = unsafe {
        let app = (cx as *const usize).read();
        let handle = ((pane + fields.editor) as *const [u64; 4]).read_unaligned();
        let state = editor_state(fields, app, handle[0]);
        if state.is_null() {
            return;
        }
        let [pointer, len] = (state.add(fields.text) as *const [usize; 2]).read_unaligned();
        if len > TEXT_LIMIT || pointer == 0 {
            return;
        }
        let selection = EDITS
            .get()
            .map(|edits| (state.add(edits.selection) as *const [usize; 2]).read_unaligned())
            .filter(|[start, end]| start < end && *end <= len)
            .unwrap_or_default();
        (handle, std::slice::from_raw_parts(pointer as *const u8, len), selection)
    };
    let previous = {
        let mut panes = PANES.lock().unwrap_or_else(|error| error.into_inner());
        if panes.len() >= MOST_PANES && !panes.contains_key(&handle[0]) {
            panes.clear();
        }
        let seen = Instant::now();
        panes.insert(
            handle[0],
            Pane {
                // SAFETY: the live pane Context begins with App followed by the entity handle.
                view: unsafe { (cx as *const u64).add(1).cast::<[u64; 4]>().read_unaligned() },
                channel,
                handle,
                selection,
                seen,
            },
        )
    };
    let switched = previous.as_ref().is_none_or(|pane| pane.channel != channel);
    let mut drafts = DRAFTS.lock().unwrap_or_else(|error| error.into_inner());
    let changed = drafts
        .get(&channel)
        .map_or(!bytes.is_empty(), |draft| draft.text.as_bytes() != bytes);
    if !changed && !switched {
        if previous.is_some_and(|pane| pane.selection != selection) {
            let Some(draft) = drafts.get(&channel) else { return };
            let selected = selection_length(&draft.text, selection);
            let length = draft.text.encode_utf16().count();
            drop(drafts);
            let data = json!({ "channelId": channel.to_string(), "selected": selected, "length": length });
            gateway::emit("equicord:draft-selection", &data.to_string());
        }
        return;
    }
    if changed && !drafts.contains_key(&channel) && drafts.len() >= MOST_CHANNELS {
        drafts.retain(|_, draft| !draft.text.is_empty());
        if drafts.len() >= MOST_CHANNELS {
            return;
        }
    }
    let text = String::from_utf8_lossy(bytes).into_owned();
    let selected = selection_length(&text, selection);
    let data = json!({ "channelId": channel.to_string(), "draft": text, "selected": selected }).to_string();
    if changed {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as u64);
        drafts.insert(channel, Draft { text, timestamp });
    }
    drop(drafts);
    gateway::emit("equicord:draft-change", &data);
}

#[cfg(any(target_arch = "x86_64", test))]
fn selection_length(text: &str, [start, end]: [usize; 2]) -> usize {
    text.get(start..end).map_or(0, |part| part.encode_utf16().count())
}

/// # Safety
///
/// `app` is the App, on the main thread.
unsafe fn editor_state(fields: &Fields, app: usize, id: u64) -> *mut u8 {
    // SAFETY: the caller's promise. The lookup takes the App's entity map and the two halves of the editor's id,
    // and returns null for a released or leased entity.
    unsafe {
        let lookup: extern "C-unwind" fn(usize, u32, u32) -> *mut u8 = std::mem::transmute(fields.lookup);
        lookup(app + fields.entities, id as u32, (id >> 32) as u32)
    }
}

pub(crate) fn clear_account() {
    PANES.lock().unwrap_or_else(|e| e.into_inner()).clear();
    DRAFTS.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

fn drafts() -> HashMap<u64, Draft> {
    let Some(user) = state::query("me", "", "")["id"]
        .as_str()
        .and_then(|id| id.parse::<u64>().ok())
    else {
        return HashMap::new();
    };
    let folder = |variable| {
        std::env::var_os(variable)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
    };
    let roots = if let Some(root) = folder("LIBDISCORD_ROAMING_DIR") {
        vec![Some(root)]
    } else {
        vec![
            #[cfg(windows)]
            folder("APPDATA").map(|appdata| appdata.join("DiscordPhoenix")),
            #[cfg(target_os = "linux")]
            folder("XDG_DATA_HOME")
                .or_else(|| Some(folder("HOME")?.join(".local/share")))
                .map(|data| data.join("discord-phoenix")),
            #[cfg(target_os = "macos")]
            folder("HOME").map(|home| home.join("Library/Application Support/discord-phoenix")),
            crate::phoenix_home(),
        ]
    };
    let saved = roots.into_iter().flatten().find_map(|root| {
        std::fs::read_to_string(root.join("accounts").join(user.to_string()).join("drafts.json")).ok()
    });
    let live = DRAFTS.lock().unwrap_or_else(|error| error.into_inner());
    merge_drafts(saved.as_deref().unwrap_or_default(), &live)
}

fn merge_drafts(saved: &str, live: &HashMap<u64, Draft>) -> HashMap<u64, Draft> {
    let mut drafts = HashMap::new();
    if let Ok(Value::Object(saved)) = serde_json::from_str(saved) {
        drafts.extend(saved.into_iter().filter_map(|(key, draft)| {
            let channel = key.strip_suffix(":0")?.parse().ok()?;
            let text = draft["draft"].as_str()?.to_owned();
            Some((
                channel,
                Draft {
                    text,
                    timestamp: draft["timestamp_ms"].as_u64()?,
                },
            ))
        }));
    }
    for (channel, draft) in live {
        if drafts
            .get(channel)
            .is_none_or(|saved| saved.text != draft.text && saved.timestamp <= draft.timestamp)
        {
            drafts.insert(*channel, draft.clone());
        }
    }
    drafts
}

unsafe extern "C-unwind" fn in_editor(job: *const Job, state: *mut u8, _vtable: *const c_void, app: *mut c_void) {
    let Some(edits) = EDITS.get() else { return };
    // SAFETY: edit() keeps the job alive for the update and Phoenix leases the RichTextState to this closure. The
    // Context is the App and the editor's handle, and the range fields hold byte offsets that replace clamps.
    unsafe {
        let Job { edit, handle } = &*job;
        let [id, counts, low, high] = *handle;
        let mut cx = [app as u64, id, counts, low, high];
        let (text, start, end) = match edit {
            Edit::Set(text) => (text, 0, usize::MAX),
            Edit::Replace {
                channel,
                draft,
                start,
                end,
                text,
            } => {
                let Some(fields) = FIELDS.get() else { return };
                if extensions::live_context().channel_id != *channel {
                    return;
                }
                let [ptr, len] = (state.add(fields.text) as *const [usize; 2]).read_unaligned();
                if ptr == 0
                    || len != draft.len()
                    || std::slice::from_raw_parts(ptr as *const u8, len) != draft.as_bytes()
                {
                    return;
                }
                (text, *start, *end)
            }
            Edit::Insert(text) => {
                let range = match state.add(edits.marked_tag).read() {
                    0 => edits.selection,
                    _ => edits.marked,
                };
                let [start, end] = (state.add(range) as *const [usize; 2]).read_unaligned();
                (text, start, end)
            }
        };
        let replace: Replace = std::mem::transmute(edits.replace);
        // The two flags Paste as Plain Text passes: no newline handling, and keep the protected ranges.
        replace(state, start, end, text.as_ptr(), text.len(), 0, 1, &mut cx);
    }
}

type Replace = extern "C-unwind" fn(*mut u8, usize, usize, *const u8, usize, u8, u8, *mut [u64; 5]);

fn is_link(text: &str) -> bool {
    text.len() <= TEXT_LIMIT
        && !text.chars().any(char::is_whitespace)
        && text.parse::<ureq::http::Uri>().is_ok_and(|url| {
            matches!(url.scheme_str(), Some("http" | "https")) && url.host().is_some_and(|host| !host.is_empty())
        })
}

pub(crate) unsafe fn paste_link(state: *mut u8, item: *const [usize; 3], cx: *const [u64; 5], editing: bool) -> bool {
    let Some(edits) = EDITS.get().filter(|edits| edits.paste_plain) else {
        return false;
    };
    // SAFETY: the paste handler borrows the editor, clipboard item and context used by the located replace call.
    unsafe {
        if (*item)[2] != 1 || state.add(edits.marked_tag).read() != 0 {
            return false;
        }
        if !editing && !PANES.lock().unwrap_or_else(|e| e.into_inner()).contains_key(&(*cx)[1]) {
            return false;
        }
        let [start, end] = state.add(edits.selection).cast::<[usize; 2]>().read_unaligned();
        if start >= end {
            return false;
        }
        let Some(text) = crate::components::gpui::Gpui::clipboard_item_text(&*item).filter(|text| is_link(text)) else {
            return false;
        };
        let replace: Replace = std::mem::transmute(edits.replace);
        replace(state, start, end, text.as_ptr(), text.len(), 0, 1, cx.cast_mut());
    }
    true
}

pub(crate) fn attach_image(channel: u64, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    if !cfg!(all(windows, target_arch = "x86_64")) || channel == 0 || channel != extensions::live_context().channel_id {
        return Err("Open the original chat or save the image instead.".into());
    }
    let extension = match image::guess_format(bytes) {
        Ok(image::ImageFormat::Png) => "png",
        Ok(image::ImageFormat::Gif) => "gif",
        _ => return Err("Expected a PNG or GIF.".into()),
    };
    let dir = crate::home().join("cache").join("composer-images");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // Phoenix reads staged files asynchronously. Expire only our generated images.
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some(id) = name
                .strip_prefix("image-")
                .and_then(|s| s.strip_suffix(".png").or_else(|| s.strip_suffix(".gif")))
            else {
                continue;
            };
            if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                continue;
            }
            if let Ok(meta) = entry.metadata()
                && meta.is_file()
                && let Ok(modified) = meta.modified()
                && modified.elapsed().is_ok_and(|age| age.as_secs() > 7 * 86400)
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    let nonce = getrandom::u64().map_err(|e| e.to_string())?;
    let path = dir.join(format!("image-{nonce:016x}.{extension}"));
    let filename = path.to_str().ok_or("Invalid cache path")?.to_owned();
    let mut file = std::fs::File::create_new(&path).map_err(|e| e.to_string())?;
    let result = (|| {
        file.write_all(bytes).map_err(|e| e.to_string())?;
        drop(file);
        let (done, wait) = std::sync::mpsc::channel();
        if !notifications::run_on_app(move |app| {
            let Some(fields) = FIELDS.get() else { return };
            let view = PANES
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .values()
                .filter(|pane| pane.channel == channel)
                .max_by_key(|pane| pane.seen)
                .map(|pane| pane.view);
            let Some(view) = view else { return };
            if channel != extensions::live_context().channel_id || open_channel::update_entity().is_none() {
                return;
            }
            // SAFETY: the same entity map lookup as for the editor, on the app thread.
            if unsafe { editor_state(fields, app as usize, view[0]) }.is_null() {
                return;
            }
            open_channel::update(
                app,
                view,
                "discord_desktop_chat::chat::pane::ChatPaneView",
                |pane, cx| {
                    // SAFETY: update leases the current pane and its Context for the call.
                    let added = unsafe { crate::patches::auto_zipper::add_generated(pane, cx, &filename) };
                    let _ = done.send(added);
                },
            );
        }) {
            return Err("The chat window is not ready.".to_owned());
        }
        if wait.recv() != Ok(true) {
            return Err("Composer no longer available. Save the image instead.".to_owned());
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(path);
    }
    result
}

fn edit(args: &Value, edit: impl FnOnce(String) -> Edit) -> Result<Value, String> {
    let text = args[0]
        .as_str()
        .filter(|text| text.len() <= TEXT_LIMIT)
        .ok_or("the text is not a string of at most 32 KiB")?;
    let edit = edit(text.to_owned());
    let channel = extensions::live_context().channel_id;
    let handle = {
        let panes = PANES.lock().unwrap_or_else(|error| error.into_inner());
        panes
            .values()
            .filter(|pane| pane.channel == channel)
            .max_by_key(|pane| pane.seen)
            .or_else(|| match edit {
                Edit::Replace { .. } => None,
                _ => panes.values().max_by_key(|pane| pane.seen),
            })
            .map(|pane| pane.handle)
            .ok_or("no chat input was drawn yet")?
    };
    if WAITING.fetch_add(1, Ordering::AcqRel) >= MOST_EDITS {
        WAITING.fetch_sub(1, Ordering::AcqRel);
        return Err("too many chat input edits are waiting".to_owned());
    }
    let mut job = Job { edit, handle };
    let queued = notifications::run_on_app(move |app| {
        WAITING.fetch_sub(1, Ordering::AcqRel);
        let (Some(fields), Some(update)) = (FIELDS.get(), open_channel::update_entity()) else {
            return;
        };
        // SAFETY: run_on_app runs this on the main thread with the App.
        if unsafe { editor_state(fields, app as usize, handle[0]) }.is_null() {
            return crate::log("composer: the chat input closed before an edit ran");
        }
        // SAFETY: the type-erased App::update_entity takes the app, the entity, its type name and a boxed closure's
        // data and vtable. The handle is the pane's own and names a live RichTextState, and the closure only borrows
        // the job.
        unsafe {
            let update: extern "C-unwind" fn(*mut c_void, *const [u64; 4], *const u8, usize, *mut Job, *const Vtable) =
                std::mem::transmute(update);
            update(
                app,
                &handle,
                EDITOR_TYPE.as_ptr(),
                EDITOR_TYPE.len(),
                &mut job,
                &IN_EDITOR,
            );
        }
    });
    if !queued {
        WAITING.fetch_sub(1, Ordering::AcqRel);
        return Err("nothing runs on the main thread yet".to_owned());
    }
    Ok(Value::Null)
}

pub fn install(image: &Image) -> String {
    natives::register("getDraft", |args| {
        let channel: u64 = args[0]
            .as_str()
            .and_then(|id| id.parse().ok())
            .ok_or("getDraft expects a channel id")?;
        Ok(json!(drafts().get(&channel).map_or("", |draft| draft.text.as_str())))
    });
    natives::register("getDrafts", |_| {
        Ok(drafts()
            .iter()
            .filter(|(_, draft)| !draft.text.is_empty())
            .map(|(channel, draft)| {
                json!({ "channelId": channel.to_string(), "draft": draft.text, "timestamp": draft.timestamp })
            })
            .collect())
    });
    if !cfg!(target_arch = "x86_64") {
        return "composer: drafts only from drafts.json, the chat bar hook passes no pane on arm64".to_owned();
    }
    let fields = match locate(image) {
        Ok(fields) => FIELDS.get_or_init(|| fields),
        Err(error) => return format!("composer: drafts only from drafts.json, {error}"),
    };
    let edits = match (locate_edits(image, fields.text), open_channel::update_entity()) {
        (Ok(edits), Some(_)) => {
            let edits = EDITS.get_or_init(|| edits);
            natives::register("insertText", |args| edit(args, Edit::Insert));
            natives::register("setDraft", |args| edit(args, Edit::Set));
            natives::register("replaceLastInDraft", |args| {
                let channel = args[1]
                    .as_str()
                    .and_then(|id| id.parse::<u64>().ok())
                    .ok_or("missing channel")?;
                if channel == 0 || channel != extensions::live_context().channel_id {
                    return Ok(Value::Null);
                }
                let draft = args[2]
                    .as_str()
                    .filter(|s| s.len() <= TEXT_LIMIT)
                    .ok_or("invalid draft")?;
                let needle = args[3]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("missing text to replace")?;
                let Some(start) = draft.rfind(needle) else {
                    return Ok(Value::Null);
                };
                edit(args, |text| Edit::Replace {
                    channel,
                    draft: draft.to_owned(),
                    start,
                    end: start + needle.len(),
                    text,
                })
            });
            format!("edits through {:#x}", edits.replace - image.base)
        }
        (Ok(_), None) => "no edits, update_entity was not found".to_owned(),
        (Err(error), _) => format!("no edits, {error}"),
    };
    let focus = match focus_offsets(image).and_then(|offsets| locate_focus(image, offsets.window)) {
        Ok(focus) => format!("focus at +{:#x}", FOCUS.get_or_init(|| focus)),
        Err(error) => format!("no chat input focus, {error}"),
    };
    format!(
        "composer: reads the editor at pane+{:#x}, text at +{:#x}, {focus}, {edits}",
        fields.editor, fields.text
    )
}

#[cfg(test)]
mod tests {
    use crate::utils::pins::{Offset, Pins};

    #[test]
    fn live_drafts_survive_reconnects_but_not_account_changes() {
        use crate::api::state;

        let _guard = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        state::reset();
        state::ingest("READY", r#"{"user":{"id":"100"}}"#);
        super::DRAFTS.lock().unwrap().insert(
            1,
            super::Draft {
                text: "private".into(),
                timestamp: 1,
            },
        );
        state::ingest("READY", r#"{"user":{"id":"100"}}"#);
        assert_eq!(super::DRAFTS.lock().unwrap()[&1].text, "private");
        state::ingest("READY", r#"{"user":{"id":"200"}}"#);
        let empty = super::DRAFTS.lock().unwrap().is_empty();
        state::reset();
        assert!(empty);
    }

    #[test]
    fn a_cleared_input_overrides_its_saved_draft_and_keeps_unopened_channels() {
        let saved = r#"{
            "1:0":{"draft":"old","timestamp_ms":10},
            "2:0":{"draft":"unopened","timestamp_ms":20},
            "3:1":{"draft":"edit","timestamp_ms":30}
        }"#;
        let live = [(
            1,
            super::Draft {
                text: String::new(),
                timestamp: 11,
            },
        )]
        .into();
        let drafts = super::merge_drafts(saved, &live);
        assert!(drafts[&1].text.is_empty());
        assert_eq!(drafts[&2].text, "unopened");
        assert!(!drafts.contains_key(&3));
    }

    #[test]
    fn plain_paste_accepts_only_standalone_web_links() {
        for text in ["https://example.org/a(b)?x=1#part", "http://localhost:8080/path"] {
            assert!(super::is_link(text), "{text}");
        }
        for text in [
            "https://",
            "look https://example.org",
            "https://a.org\nhttps://b.org",
            "[link](https://example.org)",
            "file:///local",
        ] {
            assert!(!super::is_link(text), "{text}");
        }
    }

    #[test]
    fn selection_uses_javascript_string_lengths() {
        let text = "a🦀é";
        assert_eq!(super::selection_length(text, [1, 5]), 2);
        assert_eq!(super::selection_length(text, [1, 7]), 3);
        assert_eq!(super::selection_length(text, [2, 5]), 0);
        assert_eq!(super::selection_length(text, [5, 5]), 0);
        assert_eq!(super::selection_length(text, [0, 8]), 0);
    }

    #[test]
    fn locates_the_chat_input() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            if image.arm64 {
                continue;
            }
            let fields = super::locate(&image).unwrap_or_else(|error| panic!("{variable}: {error}"));
            let mut pins = Pins::open(&image, "composer");
            pins.pin("pane_editor_offset", Offset(fields.editor));
            pins.address("entity_lookup", fields.lookup);
            pins.pin("app_entities_offset", Offset(fields.entities));
            pins.pin("editor_text_offset", Offset(fields.text));
            let edits = super::locate_edits(&image, fields.text).unwrap_or_else(|error| panic!("{variable}: {error}"));
            assert!(edits.paste_plain, "{variable}: paste does not call replace");
            pins.address("editor_replace", edits.replace);
            pins.pin("editor_marked_tag_offset", Offset(edits.marked_tag));
            pins.pin("editor_marked_offset", Offset(edits.marked));
            pins.pin("editor_selection_offset", Offset(edits.selection));
            let focus = super::focus_offsets(&image)
                .and_then(|offsets| super::locate_focus(&image, offsets.window))
                .unwrap_or_else(|error| panic!("{variable}: {error}"));
            pins.pin("editor_focus_offset", Offset(focus));
        }
    }
}
