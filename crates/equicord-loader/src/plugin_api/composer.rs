// The chat input keeps its text in a RichTextState entity the chat pane owns. The chat bar's hook on the
// composer builder hands each pane here after it is drawn, and the text is read out of its editor. Phoenix's
// typing call reads the same editor, which is where its offsets come from.

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::{LazyLock, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;

use crate::api::gateway;
use crate::patches::locate::functions_referencing;
use crate::plugins::natives;
use crate::utils::flow::{self, Holder};
use crate::utils::image::{Image, Slots};
use crate::utils::ops::{Op, Target};

const EDITOR_TYPE: &[u8] = b"mana_gpui::components::rich_text::state::RichTextState";
const TEXT_LIMIT: usize = 32 << 10;
const MOST_CHANNELS: usize = 512;
const MOST_PANES: usize = 8;

#[derive(Debug)]
struct Fields {
    editor: usize,
    lookup: usize,
    entities: usize,
    text: usize,
}

struct Draft {
    text: String,
    timestamp: u64,
}

static FIELDS: OnceLock<Fields> = OnceLock::new();
static DRAFTS: LazyLock<Mutex<HashMap<u64, Draft>>> = LazyLock::new(Mutex::default);
static PANES: LazyLock<Mutex<HashMap<u64, u64>>> = LazyLock::new(Mutex::default);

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

/// # Safety
///
/// `pane` is the ChatPaneView and `cx` its Context the composer builder was called with, on the main thread.
pub(crate) unsafe fn remember(pane: usize, channel: u64, cx: usize) {
    let Some(fields) = FIELDS.get() else { return };
    if channel == 0 {
        return;
    }
    // SAFETY: the caller's promise. The lookup takes the App's entity map and the two halves of the editor's id,
    // and returns null for a released or leased entity. The text is a String at the located offset, checked before
    // it is read, and the editor is not changed while it is drawn.
    let (editor, bytes) = unsafe {
        let app = (cx as *const usize).read();
        let [low, high] = ((pane + fields.editor) as *const [u32; 2]).read_unaligned();
        let lookup: extern "C-unwind" fn(usize, u32, u32) -> *const u8 = std::mem::transmute(fields.lookup);
        let state = lookup(app + fields.entities, low, high);
        if state.is_null() {
            return;
        }
        let [pointer, len] = (state.add(fields.text) as *const [usize; 2]).read_unaligned();
        if len > TEXT_LIMIT || pointer == 0 && len != 0 {
            return;
        }
        (
            u64::from(low) | u64::from(high) << 32,
            std::slice::from_raw_parts(pointer as *const u8, len),
        )
    };
    let switched = {
        let mut panes = PANES.lock().unwrap_or_else(|error| error.into_inner());
        if panes.len() >= MOST_PANES && !panes.contains_key(&editor) {
            panes.clear();
        }
        panes.insert(editor, channel) != Some(channel)
    };
    let mut drafts = DRAFTS.lock().unwrap_or_else(|error| error.into_inner());
    let changed = drafts
        .get(&channel)
        .map_or(!bytes.is_empty(), |draft| draft.text.as_bytes() != bytes);
    if !changed && !switched {
        return;
    }
    if changed && !drafts.contains_key(&channel) && drafts.len() >= MOST_CHANNELS {
        drafts.retain(|_, draft| !draft.text.is_empty());
        if drafts.len() >= MOST_CHANNELS {
            return;
        }
    }
    let text = String::from_utf8_lossy(bytes).into_owned();
    let data = json!({ "channelId": channel.to_string(), "draft": text }).to_string();
    if changed {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as u64);
        drafts.insert(channel, Draft { text, timestamp });
    }
    drop(drafts);
    gateway::emit("equicord:draft-change", &data);
}

pub fn install(image: &Image) -> String {
    if !cfg!(target_arch = "x86_64") {
        return "composer: the chat bar hook passes no pane on arm64".to_owned();
    }
    let fields = match locate(image) {
        Ok(fields) => FIELDS.get_or_init(|| fields),
        Err(error) => return format!("composer: {error}"),
    };
    natives::register("getDraft", |args| {
        let channel: u64 = args[0]
            .as_str()
            .and_then(|id| id.parse().ok())
            .ok_or("getDraft expects a channel id")?;
        let drafts = DRAFTS.lock().unwrap_or_else(|error| error.into_inner());
        Ok(json!(drafts.get(&channel).map_or("", |draft| draft.text.as_str())))
    });
    natives::register("getDrafts", |_| {
        let drafts = DRAFTS.lock().unwrap_or_else(|error| error.into_inner());
        Ok(drafts
            .iter()
            .filter(|(_, draft)| !draft.text.is_empty())
            .map(|(channel, draft)| {
                json!({ "channelId": channel.to_string(), "draft": draft.text, "timestamp": draft.timestamp })
            })
            .collect())
    });
    format!(
        "composer: reads the editor at pane+{:#x}, text at +{:#x}",
        fields.editor, fields.text
    )
}

#[cfg(test)]
mod tests {
    use crate::utils::pins::{Offset, Pins};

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
        }
    }
}
