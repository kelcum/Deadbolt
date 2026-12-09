use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use discord_types::shared::gateway::*;
use serde_json::value::RawValue;

use crate::log;

pub enum Verdict {
    Pass,
    Replace(String),
    Drop,
}

type Before = Arc<dyn Fn(&str, &str) -> Verdict + Send + Sync>;
type After = Arc<dyn Fn(&str, &str) + Send + Sync>;

#[derive(Clone)]
enum Handler {
    Before(Before),
    After(After),
}

// Who registered an entry. One owner's "*" entry is skipped for an event its
// own named entry of the same kind already takes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Owner(u64);

impl Owner {
    pub fn new() -> Owner {
        Owner(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

impl Default for Owner {
    fn default() -> Owner {
        Owner::new()
    }
}

struct Entry {
    id: u64,
    owner: Owner,
    event: String,
    handler: Handler,
}

static ENTRIES: RwLock<Vec<Entry>> = RwLock::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(1);

fn add(owner: Owner, event: &str, handler: Handler) -> u64 {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut entries) = ENTRIES.write() {
        entries.push(Entry {
            id,
            owner,
            event: event.to_owned(),
            handler,
        });
    }
    id
}

pub fn before(owner: Owner, event: &str, handler: impl Fn(&str, &str) -> Verdict + Send + Sync + 'static) -> u64 {
    add(owner, event, Handler::Before(Arc::new(handler)))
}

pub fn after(owner: Owner, event: &str, handler: impl Fn(&str, &str) + Send + Sync + 'static) -> u64 {
    add(owner, event, Handler::After(Arc::new(handler)))
}

pub fn remove(id: u64) {
    if let Ok(mut entries) = ENTRIES.write() {
        entries.retain(|entry| entry.id != id);
    }
}

#[cfg(test)]
pub fn registered(event: &str) -> usize {
    ENTRIES
        .read()
        .map_or(0, |entries| entries.iter().filter(|entry| entry.event == event).count())
}

fn handlers(event: &str) -> Vec<Handler> {
    ENTRIES
        .read()
        .map(|entries| {
            let named = |entry: &&Entry| entry.event == event;
            let wildcard = |entry: &&Entry| {
                entry.event == "*"
                    && !event.starts_with("equicord:")
                    && !entries.iter().filter(named).any(|other| {
                        other.owner == entry.owner
                            && matches!(
                                (&other.handler, &entry.handler),
                                (Handler::Before(_), Handler::Before(_)) | (Handler::After(_), Handler::After(_))
                            )
                    })
            };
            entries
                .iter()
                .filter(|entry| named(entry) || wildcard(entry))
                .map(|entry| entry.handler.clone())
                .collect()
        })
        .unwrap_or_default()
}

pub struct Dispatch {
    event: String,
    data: String,
    after: Vec<After>,
    pub frame: Option<Vec<u8>>,
}

impl Dispatch {
    pub fn finish(self) {
        for handler in self.after {
            handler(&self.event, &self.data);
        }
    }
}

pub fn chain<T>(
    askers: impl IntoIterator<Item = T>,
    mut data: String,
    mut ask: impl FnMut(T, &str) -> Verdict,
) -> Verdict {
    let mut changed = false;
    for asker in askers {
        match ask(asker, &data) {
            Verdict::Pass => {}
            Verdict::Replace(next) => {
                data = next;
                changed = true;
            }
            Verdict::Drop => return Verdict::Drop,
        }
    }
    if changed {
        Verdict::Replace(data)
    } else {
        Verdict::Pass
    }
}

// Runs the before handlers of an event Phoenix raises in process. None means nobody listens.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn local(event: &str, data: String) -> Option<Verdict> {
    let handlers = handlers(event);
    if handlers.is_empty() {
        return None;
    }
    let before = handlers.into_iter().filter_map(|handler| match handler {
        Handler::Before(handler) => Some(handler),
        Handler::After(_) => None,
    });
    Some(chain(before, data, |handler, data| handler(event, data)))
}

pub const LOCAL_EVENTS: [&str; 8] = [
    MESSAGE_CREATE,
    MESSAGE_UPDATE,
    MESSAGE_DELETE,
    MESSAGE_DELETE_BULK,
    MESSAGE_REACTION_ADD,
    MESSAGE_REACTION_REMOVE,
    TYPING_START,
    PRESENCE_UPDATE,
];
const LOCAL_QUEUE: usize = 64;

static LOCAL: Mutex<VecDeque<(&'static str, String)>> = Mutex::new(VecDeque::new());
static LOCAL_READY: AtomicBool = AtomicBool::new(false);
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub fn enable_local() {
    LOCAL_READY.store(true, Ordering::Relaxed);
}

pub fn dispatch_local(event: &str, data: &str) -> Result<(), String> {
    if !LOCAL_READY.load(Ordering::Relaxed) {
        return Err("local events are not available, the gateway hook is not installed".to_owned());
    }
    let Some(event) = LOCAL_EVENTS.into_iter().find(|known| *known == event) else {
        return Err(format!("{event} cannot be dispatched locally"));
    };
    if !serde_json::from_str::<&RawValue>(data).is_ok_and(|raw| raw.get().starts_with('{')) {
        return Err("the data must be a JSON object".to_owned());
    }
    let mut local = LOCAL.lock().map_err(|_| "local events are not available".to_owned())?;
    if local.len() >= LOCAL_QUEUE {
        return Err(format!("{LOCAL_QUEUE} local events are already waiting"));
    }
    local.push_back((event, data.to_owned()));
    Ok(())
}

pub fn local_frames() -> Vec<Vec<u8>> {
    let sequence = SEQUENCE.load(Ordering::Relaxed);
    if sequence == 0 {
        return Vec::new();
    }
    let Ok(mut local) = LOCAL.lock() else {
        return Vec::new();
    };
    local
        .drain(..)
        .map(|(event, data)| format!(r#"{{"op":0,"s":{sequence},"t":"{event}","d":{data}}}"#).into_bytes())
        .collect()
}

// Runs the after handlers of an event Phoenix raises in process.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn emit(event: &str, data: &str) {
    for handler in handlers(event) {
        if let Handler::After(handler) = handler {
            handler(event, data);
        }
    }
}

// Runs the before handlers on a JSON frame. None means nobody listens, so the
// original frame goes through untouched.
pub fn inbound(frame: &[u8]) -> Option<Dispatch> {
    if ENTRIES.read().map_or(true, |entries| entries.is_empty()) {
        return None;
    }
    let mut envelope: BTreeMap<&str, &RawValue> = serde_json::from_slice(frame).ok()?;
    if let Some(sequence) = envelope.get(SEQUENCE_FIELD).and_then(|raw| raw.get().parse().ok()) {
        SEQUENCE.store(sequence, Ordering::Relaxed);
    }
    let event: String = serde_json::from_str(envelope.get(EVENT_FIELD)?.get()).ok()?;
    let handlers = handlers(&event);
    if handlers.is_empty() {
        return None;
    }

    let original = *envelope.get(DATA_FIELD)?;
    let mut data = original.get().to_owned();
    let mut changed = false;
    let mut after = Vec::new();
    for handler in handlers {
        match handler {
            Handler::After(handler) => after.push(handler),
            Handler::Before(handler) => match handler(&event, &data) {
                Verdict::Pass => {}
                Verdict::Replace(next) if serde_json::from_str::<&RawValue>(&next).is_ok() => {
                    data = next;
                    changed = true;
                }
                Verdict::Replace(_) => log(&format!("gateway: a handler returned invalid JSON for {event}")),
                Verdict::Drop => {
                    // Keep the sequence number, Phoenix needs it to resume.
                    let dropped = RawValue::from_string("\"EQUICORD_DROPPED\"".to_owned()).ok()?;
                    let empty = RawValue::from_string("{}".to_owned()).ok()?;
                    envelope.insert(EVENT_FIELD, &dropped);
                    envelope.insert(DATA_FIELD, &empty);
                    let frame = serde_json::to_vec(&envelope).ok();
                    return Some(Dispatch {
                        event,
                        data,
                        after: Vec::new(),
                        frame,
                    });
                }
            },
        }
    }
    let frame = if changed {
        let raw = RawValue::from_string(data.clone()).ok()?;
        envelope.insert(DATA_FIELD, &raw);
        serde_json::to_vec(&envelope).ok()
    } else {
        None
    };
    Some(Dispatch {
        event,
        data,
        after,
        frame,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::sync::Mutex;

    use crate::api::settings_model::tests::Home;

    const FRAME: &[u8] = br#"{"t":"TEST_EVENT","s":7,"op":0,"d":{"id":"123456789012345678","n":1}}"#;

    #[test]
    fn frames_nobody_listens_to_are_untouched() {
        let _home = Home::new("gateway");
        assert!(inbound(FRAME).is_none());
        let id = after(Owner::new(), "OTHER_EVENT", |_, _| {});
        assert!(inbound(FRAME).is_none());
        assert!(inbound(br#"{"t":null,"s":null,"op":11,"d":null}"#).is_none());
        assert!(inbound(b"\x83not json").is_none());
        remove(id);
    }

    #[test]
    fn before_handlers_chain_and_after_sees_the_result() {
        let _home = Home::new("gateway");
        let seen = Arc::new(Mutex::new(String::new()));
        let out = seen.clone();
        let owner = Owner::new();
        let ids = [
            before(owner, "TEST_EVENT", |_, _| Verdict::Replace(r#"{"n":2}"#.to_owned())),
            before(owner, "TEST_EVENT", |_, data| Verdict::Replace(data.replace('2', "3"))),
            before(owner, "TEST_EVENT", |_, _| Verdict::Replace("{broken".to_owned())),
            after(owner, "*", move |_, data| *out.lock().unwrap() = data.to_owned()),
        ];
        let dispatch = inbound(FRAME).unwrap();
        let frame: Value = serde_json::from_slice(dispatch.frame.as_ref().unwrap()).unwrap();
        assert_eq!(frame, json!({ "t": "TEST_EVENT", "s": 7, "op": 0, "d": { "n": 3 } }));
        dispatch.finish();
        assert_eq!(*seen.lock().unwrap(), r#"{"n":3}"#);
        ids.into_iter().for_each(remove);
    }

    #[test]
    fn dropped_events_keep_their_sequence() {
        let _home = Home::new("gateway");
        let id = before(Owner::new(), "TEST_EVENT", |_, _| Verdict::Drop);
        let dispatch = inbound(FRAME).unwrap();
        let frame: Value = serde_json::from_slice(dispatch.frame.as_ref().unwrap()).unwrap();
        assert_eq!(frame["s"], 7);
        assert_eq!(frame["t"], "EQUICORD_DROPPED");
        remove(id);
        assert!(inbound(FRAME).is_none());
    }

    #[test]
    fn local_events_are_checked_and_wait_for_a_sequence_to_repeat() {
        let _home = Home::new("gateway");
        LOCAL.lock().unwrap().clear();
        LOCAL_READY.store(false, Ordering::Relaxed);
        SEQUENCE.store(0, Ordering::Relaxed);
        assert!(dispatch_local(MESSAGE_CREATE, "{}").is_err());
        enable_local();
        assert_eq!(
            dispatch_local(READY, "{}").unwrap_err(),
            "READY cannot be dispatched locally"
        );
        for data in ["[]", "{broken", "1"] {
            assert_eq!(
                dispatch_local(MESSAGE_CREATE, data).unwrap_err(),
                "the data must be a JSON object"
            );
        }
        dispatch_local(MESSAGE_CREATE, r#"{"id":"1"}"#).unwrap();
        assert!(local_frames().is_empty());
        let id = after(Owner::new(), "OTHER_EVENT", |_, _| {});
        assert!(inbound(FRAME).is_none());
        let frames = local_frames();
        let frame: Value = serde_json::from_slice(&frames[0]).unwrap();
        assert_eq!(
            frame,
            json!({ "op": 0, "s": 7, "t": "MESSAGE_CREATE", "d": { "id": "1" } })
        );
        assert_eq!(frames.len(), 1);
        assert!(local_frames().is_empty());
        for _ in 0..LOCAL_QUEUE {
            dispatch_local(TYPING_START, "{}").unwrap();
        }
        assert_eq!(
            dispatch_local(TYPING_START, "{}").unwrap_err(),
            "64 local events are already waiting"
        );
        LOCAL.lock().unwrap().clear();
        remove(id);
    }

    #[test]
    fn an_owner_with_a_named_and_a_wildcard_entry_is_asked_once() {
        let _home = Home::new("gateway");
        let (mine, other) = (Owner::new(), Owner::new());
        let calls = Arc::new(Mutex::new(Vec::new()));
        let note = |name: &'static str| {
            let calls = calls.clone();
            move |_: &str, _: &str| calls.lock().unwrap().push(name)
        };
        let pass = |name: &'static str| {
            let note = note(name);
            move |event: &str, data: &str| {
                note(event, data);
                Verdict::Pass
            }
        };
        let ids = [
            before(mine, "TEST_EVENT", pass("mine before named")),
            before(mine, "KIND_EVENT", pass("mine before kind")),
            before(mine, "*", pass("mine before wildcard")),
            after(mine, "*", note("mine after wildcard")),
            before(other, "*", pass("other before wildcard")),
            after(mine, "TEST_EVENT", note("mine after named")),
        ];
        inbound(FRAME).unwrap().finish();
        assert_eq!(
            *calls.lock().unwrap(),
            ["mine before named", "other before wildcard", "mine after named"]
        );
        calls.lock().unwrap().clear();
        inbound(br#"{"t":"UNNAMED_EVENT","s":8,"op":0,"d":{}}"#)
            .unwrap()
            .finish();
        assert_eq!(
            *calls.lock().unwrap(),
            ["mine before wildcard", "other before wildcard", "mine after wildcard"]
        );
        calls.lock().unwrap().clear();
        inbound(br#"{"t":"KIND_EVENT","s":9,"op":0,"d":{}}"#).unwrap().finish();
        assert_eq!(
            *calls.lock().unwrap(),
            ["mine before kind", "other before wildcard", "mine after wildcard"]
        );
        ids.into_iter().for_each(remove);
    }
}
