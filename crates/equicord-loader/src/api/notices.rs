// Global top-of-app notice banner queue matching Equicord's @api/Notices.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::RwLock;

use serde_json::{json, Value};

#[derive(Clone, Debug)]
pub struct Notice {
    pub id: String,
    pub owner: String,
    pub kind: String, // "GENERIC" | "WARNING" | "DANGER" | "INFO"
    pub message: String,
    pub button_text: String,
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static QUEUE_LEN: AtomicUsize = AtomicUsize::new(0);
static QUEUE: RwLock<VecDeque<Notice>> = RwLock::new(VecDeque::new());

fn emit_dismiss(notice: &Notice) {
    crate::bridge::dispatch_event(
        "equicord:notice-dismiss",
        json!({
            "id": notice.id,
            "owner": notice.owner,
            "type": notice.kind,
        }),
    );
}

pub fn show(owner: &str, def: &Value) -> Result<String, String> {
    let message = def["message"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("notice.message is required")?
        .to_owned();
    let kind = def["type"].as_str().unwrap_or("GENERIC").to_owned();
    let button_text = def["buttonText"].as_str().unwrap_or("OK").to_owned();
    let id = format!("notice-{}", NEXT_ID.fetch_add(1, Ordering::Relaxed));
    let mut q = QUEUE.write().unwrap_or_else(|e| e.into_inner());
    let evicted = if q.len() >= 32 { q.pop_front() } else { None };
    let toast_kind = match kind.to_ascii_uppercase().as_str() {
        "WARNING" | "WARN" => 2,
        "DANGER" | "CRITICAL" | "ERROR" => 3,
        "SUCCESS" => 1,
        _ => 0,
    };
    let live_text = format!("[{owner}] {message}");
    q.push_back(Notice {
        id: id.clone(),
        owner: owner.to_owned(),
        kind,
        message,
        button_text,
    });
    QUEUE_LEN.store(q.len(), Ordering::Release);
    drop(q);
    if let Some(evicted) = evicted {
        emit_dismiss(&evicted);
    }
    crate::api::notifications::show_with_kind(
        crate::api::notifications::intern_toast(live_text),
        toast_kind,
    );
    Ok(id)
}

pub fn pop() -> Option<Value> {
    let mut q = QUEUE.write().unwrap_or_else(|e| e.into_inner());
    let popped = q.pop_front();
    QUEUE_LEN.store(q.len(), Ordering::Release);
    drop(q);
    if let Some(notice) = popped {
        emit_dismiss(&notice);
        Some(to_json(notice))
    } else {
        None
    }
}

pub fn dismiss(id: &str) -> bool {
    let mut q = QUEUE.write().unwrap_or_else(|e| e.into_inner());
    let mut removed = Vec::new();
    q.retain(|n| {
        if n.id == id {
            removed.push(n.clone());
            false
        } else {
            true
        }
    });
    QUEUE_LEN.store(q.len(), Ordering::Release);
    drop(q);
    for notice in &removed {
        emit_dismiss(notice);
    }
    !removed.is_empty()
}

pub fn current() -> Option<Value> {
    if QUEUE_LEN.load(Ordering::Acquire) == 0 {
        return None;
    }
    let q = QUEUE.read().unwrap_or_else(|e| e.into_inner());
    q.front().cloned().map(to_json)
}

pub fn current_notice() -> Option<Notice> {
    if QUEUE_LEN.load(Ordering::Acquire) == 0 {
        return None;
    }
    let q = QUEUE.read().unwrap_or_else(|e| e.into_inner());
    q.front().cloned()
}

pub fn trigger_action(id: &str) -> bool {
    let mut q = QUEUE.write().unwrap_or_else(|e| e.into_inner());
    let Some(pos) = q.iter().position(|n| n.id == id) else {
        return false;
    };
    let Some(notice) = q.remove(pos) else {
        return false;
    };
    QUEUE_LEN.store(q.len(), Ordering::Release);
    drop(q);
    crate::bridge::dispatch_event(
        "equicord:notice-action",
        json!({
            "id": notice.id,
            "owner": notice.owner,
            "type": notice.kind,
        }),
    );
    true
}

pub fn list() -> Value {
    let q = QUEUE.read().unwrap_or_else(|e| e.into_inner());
    Value::Array(q.iter().cloned().map(to_json).collect())
}

pub fn clear_owner(owner: &str) {
    let mut q = QUEUE.write().unwrap_or_else(|e| e.into_inner());
    q.retain(|n| n.owner != owner);
    QUEUE_LEN.store(q.len(), Ordering::Release);
}

fn to_json(n: Notice) -> Value {
    json!({
        "id": n.id,
        "owner": n.owner,
        "type": n.kind,
        "message": n.message,
        "buttonText": n.button_text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notice_queue_fifo_dismiss_and_cleanup() {
        let id1 = show("NoticeTest", &json!({ "message": "First", "buttonText": "Got it" })).unwrap();
        let id2 = show("NoticeTest", &json!({ "type": "WARNING", "message": "Second" })).unwrap();
        assert_eq!(current().unwrap()["id"], id1);
        assert!(dismiss(&id1));
        assert_eq!(current().unwrap()["id"], id2);
        assert_eq!(pop().unwrap()["message"], "Second");
        let _ = show("NoticeTest", &json!({ "message": "Third" })).unwrap();
        clear_owner("NoticeTest");
        assert!(list()
            .as_array()
            .unwrap()
            .iter()
            .all(|n| n["owner"] != "NoticeTest"));
    }
}
