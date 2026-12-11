// Live native injection of `equicord.ui.contextMenus` items into Phoenix's popup context menus
// via `Menu::from_entries` (user, channel, guild, search, image, role, and overflow menus) and
// `Vec<MenuEntry>::extend` (chat message right-click with quick-reactions header bar and `...`
// More button). Uses string and call-graph anchors (no hex byte signatures).

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU16, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use iced_x86::{Decoder, DecoderOptions, Instruction, MemorySize, Mnemonic, OpKind, Register};
use serde_json::json;

use crate::api::extensions;
use crate::api::SharedString;
use crate::bridge;
use crate::components::gpui;
#[cfg(target_arch = "aarch64")]
use crate::log;
use crate::utils::arm64::{self, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::Image;

const ENTRY_SIZE: usize = 0x210;
const ITEM_OFFSET: usize = 0x20;
const SUBMENU_ITEM_OFFSET: usize = 0x30;
const ITEM_LABEL_OFFSET: usize = 0x90;
const ITEM_LEADING_ICON_OFFSET: usize = 0x1c8;
const ITEM_SIZE: usize = 0x1e0;
const MAX_INJECTED_ITEMS: usize = 24;
const MAX_SUBMENU_DEPTH: u8 = 4;

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Targets {
    pub menu_from_entries: usize,
    pub menu_extend: Option<usize>,
    pub chat_message_menu: Option<usize>,
    pub join_menu_groups: usize,
    pub grow_one: usize,
    pub menu_item_new: usize,
}

#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
#[derive(Clone, Copy, Debug)]
struct Leyline {
    row_new: usize,
    push: usize,
    danger: usize,
    check: Option<usize>,
}

#[cfg(target_arch = "x86_64")]
#[repr(C, align(8))]
struct LeylineRow([u8; LEYLINE_ROW_LIMIT]);

const LEYLINE_ROW_LIMIT: usize = 0x800;
#[cfg(target_arch = "x86_64")]
const LEYLINE_ID_PREFIX: &str = "equicord-menu-";

static MENU_TRAMP: AtomicUsize = AtomicUsize::new(0);
static MENU_EXTEND_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "x86_64")]
static GUILD_CLICK_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "x86_64")]
static LEYLINE: std::sync::OnceLock<Leyline> = std::sync::OnceLock::new();
#[cfg(target_arch = "x86_64")]
static LEYLINE_ACTIONS: Mutex<Vec<usize>> = Mutex::new(Vec::new());
static CHAT_MSG_MENU_TRAMP: AtomicUsize = AtomicUsize::new(0);
static GROW_ONE: AtomicUsize = AtomicUsize::new(0);
static MENU_ITEM_NEW: AtomicUsize = AtomicUsize::new(0);
static HARVESTED_CLOCK_ICON: AtomicU16 = AtomicU16::new(0xffff);
/// Dynamically harvested `(offset << 8) | byte_value` for Phoenix's red Danger menu item flag
/// (diffed from live native `"Report Message"` / `"Delete Message"` / `"Leave Server"` items).
static HARVESTED_DANGER_BYTE: AtomicUsize = AtomicUsize::new(0);
static GUILD_MENU_TRAMP: AtomicUsize = AtomicUsize::new(0);
static CHANNEL_MENU_TRAMP: AtomicUsize = AtomicUsize::new(0);
static GDM_MENU_TRAMP: AtomicUsize = AtomicUsize::new(0);
static USER_MENU_TRAMP: AtomicUsize = AtomicUsize::new(0);
static LAST_MENU_CONTEXT: Mutex<Option<extensions::LiveUiContext>> = Mutex::new(None);
static CHAT_MSG_AUTHOR_FOR_MSG: AtomicU64 = AtomicU64::new(0);
static CHAT_MSG_AUTHOR: AtomicU64 = AtomicU64::new(0);
static LAST_GDM_CHANNEL_ID: AtomicU64 = AtomicU64::new(0);

#[repr(C)]
struct RawVecMenuEntry {
    cap: usize,
    ptr: *mut u8,
    len: usize,
}

#[derive(Clone, Copy)]
#[repr(C, align(8))]
struct MenuEntry([u8; ENTRY_SIZE]);

unsafe extern "C" fn noop_drop(_: *mut c_void) {}

#[repr(C)]
struct MenuAction {
    target: &'static str,
    owner: &'static str,
    id: &'static str,
    label: &'static str,
    value: &'static str,
    has_value: bool,
}

#[repr(C)]
struct RcMenuCallback {
    strong: usize,
    weak: usize,
    action: MenuAction,
}

#[repr(C)]
struct MenuCallbackVtable {
    drop: unsafe extern "C" fn(*mut c_void),
    size: usize,
    align: usize,
    call_once: *const c_void,
    call_mut: *const c_void,
    call: *const c_void,
}

// SAFETY: contains only immutable function pointers and layout constants.
unsafe impl Sync for MenuCallbackVtable {}

#[repr(C)]
struct SubmenuAction {
    target: &'static str,
    owner: &'static str,
    id: &'static str,
    path: &'static str,
    depth: u8,
}

#[repr(C)]
struct RcSubmenuCallback {
    strong: usize,
    weak: usize,
    action: SubmenuAction,
}

static MENU_CALLBACK_VTABLE: MenuCallbackVtable = MenuCallbackVtable {
    drop: noop_drop,
    size: size_of::<MenuAction>(),
    align: align_of::<MenuAction>(),
    call_once: on_menu_click as *const c_void,
    call_mut: on_menu_click as *const c_void,
    call: on_menu_click as *const c_void,
};

static SUBMENU_CALLBACK_VTABLE: MenuCallbackVtable = MenuCallbackVtable {
    drop: noop_drop,
    size: size_of::<SubmenuAction>(),
    align: align_of::<SubmenuAction>(),
    call_once: SUBMENU_CALL,
    call_mut: SUBMENU_CALL,
    call: SUBMENU_CALL,
};

#[cfg(target_arch = "aarch64")]
const SUBMENU_CALL: *const c_void = eq_submenu_call_entry as *const c_void;
#[cfg(target_arch = "x86_64")]
const SUBMENU_CALL: *const c_void = eq_submenu_call_x86 as *const c_void;

#[cfg(target_arch = "x86_64")]
extern "C" fn eq_submenu_call_x86(
    out: *mut RawVecMenuEntry,
    action: *const SubmenuAction,
    _: *mut c_void,
    _: *mut c_void,
) -> *mut RawVecMenuEntry {
    eq_submenu_call_detour(action, out);
    out
}

fn snapshotted_menu_context() -> extensions::LiveUiContext {
    LAST_MENU_CONTEXT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .unwrap_or_else(extensions::live_context)
}

unsafe extern "C-unwind" fn on_menu_click(action: *const MenuAction, _window: *mut c_void, _app: *mut c_void) {
    if action.is_null() {
        return;
    }
    // SAFETY: action points inside a leaked RcMenuCallback whose strings are &'static str.
    let act = unsafe { &*action };
    let ctx = snapshotted_menu_context();
    let mut payload = json!({
        "slot": "context_menu",
        "target": act.target,
        "owner": act.owner,
        "id": act.id,
        "label": act.label,
    });
    if act.has_value {
        payload["value"] = json!(act.value);
    }
    if ctx.message_id != 0 {
        payload["messageId"] = json!(ctx.message_id.to_string());
    }
    if ctx.channel_id != 0 {
        payload["channelId"] = json!(ctx.channel_id.to_string());
    }
    if ctx.guild_id != 0 {
        payload["guildId"] = json!(ctx.guild_id.to_string());
    }
    if ctx.user_id != 0 {
        payload["userId"] = json!(ctx.user_id.to_string());
    }
    bridge::dispatch_event("equicord:context-menu-click", payload);
}

fn intern_str(s: &str) -> &'static str {
    static STRINGS: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    let mut guard = STRINGS.lock().unwrap_or_else(|e| e.into_inner());
    let set = guard.get_or_insert_with(HashSet::new);
    if let Some(&existing) = set.get(s) {
        return existing;
    }
    let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
    set.insert(leaked);
    leaked
}

fn callback_for(
    target: &'static str,
    owner: &str,
    id: &str,
    label: &str,
    value: Option<&str>,
) -> *const RcMenuCallback {
    #[allow(clippy::type_complexity)]
    static CACHE: Mutex<Option<HashMap<(&'static str, String, String, String, Option<String>), usize>>> =
        Mutex::new(None);
    let key = (
        target,
        owner.to_owned(),
        id.to_owned(),
        label.to_owned(),
        value.map(str::to_owned),
    );
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if let Some(&ptr) = map.get(&key) {
        let cb = ptr as *mut RcMenuCallback;
        // SAFETY: cb is a leaked RcMenuCallback owned for process lifetime.
        unsafe {
            if (*cb).strong < (1usize << 30) {
                (*cb).strong = 1usize << 40;
            }
        }
        return ptr as *const RcMenuCallback;
    }
    let boxed = Box::new(RcMenuCallback {
        strong: 1usize << 40,
        weak: 1,
        action: MenuAction {
            target,
            owner: intern_str(owner),
            id: intern_str(id),
            label: intern_str(label),
            value: value.map(intern_str).unwrap_or(""),
            has_value: value.is_some(),
        },
    });
    let ptr = Box::into_raw(boxed) as usize;
    map.insert(key, ptr);
    ptr as *const RcMenuCallback
}

fn submenu_callback_for(
    target: &'static str,
    owner: &str,
    id: &str,
    path: &str,
    depth: u8,
) -> *const RcSubmenuCallback {
    #[allow(clippy::type_complexity)]
    static CACHE: Mutex<Option<HashMap<(&'static str, String, String, String, u8), usize>>> = Mutex::new(None);
    let key = (target, owner.to_owned(), id.to_owned(), path.to_owned(), depth);
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if let Some(&ptr) = map.get(&key) {
        let cb = ptr as *mut RcSubmenuCallback;
        // SAFETY: cb is a leaked RcSubmenuCallback owned for process lifetime.
        unsafe {
            if (*cb).strong < (1usize << 30) {
                (*cb).strong = 1usize << 40;
            }
        }
        return ptr as *const RcSubmenuCallback;
    }
    let boxed = Box::new(RcSubmenuCallback {
        strong: 1usize << 40,
        weak: 1,
        action: SubmenuAction {
            target,
            owner: intern_str(owner),
            id: intern_str(id),
            path: if path.is_empty() { "" } else { intern_str(path) },
            depth,
        },
    });
    let ptr = Box::into_raw(boxed) as usize;
    map.insert(key, ptr);
    ptr as *const RcSubmenuCallback
}

fn classify_menu(labels: &[String]) -> Option<&'static str> {
    if labels.is_empty() {
        return None;
    }
    let has = |needle: &str| labels.iter().any(|l| l.eq_ignore_ascii_case(needle));
    let has_sub = |needle: &str| {
        let n = needle.to_ascii_lowercase();
        labels.iter().any(|l| l.to_ascii_lowercase().contains(&n))
    };

    if has("Copy Message Link")
        || has("Copy Message ID")
        || has("Mark Unread")
        || has("Copy Text")
        || has("Pin Message")
        || has("Unpin Message")
        || has("Delete Message")
        || has("Edit Message")
        || has("Add Reaction")
        || (has("Reply") && has("Forward"))
    {
        return Some("message");
    }
    if has("Copy Image")
        || has("Save Image")
        || has("Save Image As")
        || has("Save Image As...")
        || has("Copy Image Link")
        || has("Copy Image Address")
        || has("Open Image")
        || (has("Open Link") && has("Copy Link") && !has("Reply"))
    {
        return Some("image-context");
    }
    if has("Copy Role ID") || has("Edit Role") || has("Delete Role") || has("View Server as Role") {
        return Some("dev-context");
    }
    if has("Copy Category ID")
        || has("Edit Category")
        || has("Delete Category")
        || has("Collapse Category")
        || has("Collapse All Categories")
    {
        return Some("channel-category-context");
    }
    if has("Leave Group") {
        return Some("gdm-context");
    }
    if has("Copy Channel ID")
        || has("Mute Channel")
        || has("Unmute Channel")
        || has("Edit Channel")
        || has("Delete Channel")
        || has("Duplicate Channel")
        || has("Close DM")
        || (has("Mark As Read") && (has("Notification Settings") || has("Invite People") || has("Create Invite")) && !has("Server Settings"))
    {
        return Some("channel-context");
    }
    if has("Copy Server ID")
        || has("Server Settings")
        || has("Leave Server")
        || has("Mute Server")
        || has("Unmute Server")
        || has("Create Channel")
        || has("Create Category")
        || has("Hide Muted Channels")
        || has("Edit Server Profile")
        || has("Folder Settings")
        || has("Mark Folder As Read")
        || has("Collapse Folder")
    {
        return Some("guild-context");
    }
    if has("Watch Stream")
        || has("Stop Watching")
        || has("Stream Volume")
        || has("Mute Stream")
        || has("Stream Quality")
        || has("Hide Stream Preview")
    {
        return Some("stream-context");
    }
    if has("Copy User ID")
        || has("Remove Friend")
        || has("Add Friend")
        || has("Change Nickname")
        || (has("Profile") && (has("Message") || has("Mention") || has("Block") || has("Ignore") || has("Call") || has("Roles")))
        || has_sub("Copy User ID")
    {
        return Some("user-context");
    }
    if has("Upload a File")
        || has("Create Poll")
        || has("Create Thread")
        || has("Send Voice Message")
        || has("Use Apps")
    {
        return Some("channel-attach");
    }
    if has("Copy Emoji")
        || has("Open Emoji Image Link")
        || has("Copy Emoji Link")
        || has("Copy Sticker ID")
        || has("Copy Sticker Image Link")
        || has("Remove from Frequently Used")
    {
        return Some("expression-picker");
    }
    if has("Favorite GIF") || has("Unfavorite GIF") || has("Copy GIF Link") || has("Open GIF Link") {
        return Some("gif-picker");
    }
    if has("Accept Quest") || has("Claim Reward") || has("Copy Quest Link") || has("Hide Quest") {
        return Some("quests-entry");
    }
    if has("Favorite Sound")
        || has("Unfavorite Sound")
        || has("Play Sound")
        || has("Sound Volume")
        || has("Send Sound")
        || has("Copy Sound")
    {
        return Some("sound-button-context");
    }
    if has("Toggle Detection") || has("Remove Game") || has("Toggle Overlay") {
        return Some("registered-game-overflow-menu");
    }
    if has("Hide Member List") || has("Show Member List") || has("Collapsible UI") {
        return Some("vc-collapsible-ui-toolbar-menu");
    }
    if has("Switch Accounts")
        || has("Set Custom Status")
        || has("Edit Custom Status")
        || (has("Online") && has("Idle") && has("Do Not Disturb"))
    {
        return Some("account");
    }
    if has("User Settings")
        || has("Log Out")
        || (has("Appearance") && has("Voice & Video"))
        || (has("My Account") && has("Profiles"))
    {
        return Some("user-settings-cog");
    }
    if has("Spellcheck")
        || has("Add to Dictionary")
        || (has("Paste") && (has("Cut") || has("Copy") || has("Select All")))
    {
        return Some("textarea-context");
    }
    None
}

fn target_matches_menu(menu_target: &str, entry_target: &str) -> bool {
    match menu_target {
        "message" => matches!(entry_target, "message" | "" | "message-actions"),
        "user-context" => matches!(
            entry_target,
            "user-context" | "user-profile-actions" | "user-profile-overflow-menu" | "avatar-edit-context"
        ),
        "channel-category-context" => {
            matches!(entry_target, "channel-category-context" | "channel-context")
        }
        "channel-context" => matches!(
            entry_target,
            "channel-context" | "channel-mention-context" | "thread-context" | "forum-tag"
        ),
        "gdm-context" => matches!(entry_target, "gdm-context" | "channel-context"),
        "guild-context" => matches!(entry_target, "guild-context" | "guild-header-popout" | "folder-context"),
        "image-context" => matches!(
            entry_target,
            "image-context" | "attachment-context" | "attachment-link-context"
        ),
        "dev-context" => matches!(
            entry_target,
            "dev-context" | "role-context" | "guild-settings-role-context"
        ),
        "expression-picker" => matches!(entry_target, "expression-picker" | "forum-tag"),
        other => entry_target == other,
    }
}

fn entry_label(ext: &extensions::ExtensionEntry) -> &str {
    ext.meta["label"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&ext.id)
}

fn select_menu_entries(
    entries: Vec<extensions::ExtensionEntry>,
    target: &str,
    limit: usize,
) -> Vec<extensions::ExtensionEntry> {
    let mut seen_ids: HashSet<(String, String)> = HashSet::new();
    let mut seen_labels: HashSet<(String, String)> = HashSet::new();
    let mut out = Vec::new();
    for ext in entries {
        if ext.slot != "context_menu"
            || !target_matches_menu(target, ext.target.as_str())
            || ext.hidden
            || extensions::is_hidden(&ext.slot, &ext.owner, &ext.id)
        {
            continue;
        }
        let id_key = (ext.owner.clone(), ext.id.clone());
        let label_key = (ext.owner.clone(), entry_label(&ext).to_ascii_lowercase());
        if !seen_ids.insert(id_key) || !seen_labels.insert(label_key) {
            continue;
        }
        out.push(ext);
        if out.len() >= limit {
            break;
        }
    }
    out
}

unsafe fn read_shared_string(at: *const u8) -> Option<String> {
    // GPUI SharedString: tag < 0x18 => inline bytes at at+1; 0x18 => &'static str; 0x19 => Arc<str>.
    let tag = unsafe { *at };
    let (ptr, len) = match tag {
        0..0x18 => (unsafe { at.add(1) }, usize::from(tag)),
        0x18 => {
            let ptr = unsafe { at.add(8).cast::<*const u8>().read_unaligned() };
            let len = unsafe { at.add(16).cast::<usize>().read_unaligned() };
            (ptr, len)
        }
        0x19 => {
            let arc = unsafe { at.add(8).cast::<*const u8>().read_unaligned() };
            let len = unsafe { at.add(16).cast::<usize>().read_unaligned() };
            if arc.is_null() {
                return None;
            }
            (unsafe { arc.add(16) }, len)
        }
        _ => return None,
    };
    if ptr.is_null() || len == 0 || len > 256 {
        return None;
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
    std::str::from_utf8(slice).ok().map(str::to_owned)
}

unsafe fn read_slice_labels(ptr: *const u8, len: usize) -> Vec<String> {
    if ptr.is_null() || len == 0 || len > 128 {
        return Vec::new();
    }
    let mut labels = Vec::with_capacity(len.min(64));
    for i in 0..len.min(64) {
        let entry = unsafe { ptr.add(i * ENTRY_SIZE) };
        let disc = unsafe { entry.cast::<u64>().read_unaligned() };
        let item_offset = match disc {
            2 => Some(ITEM_OFFSET),
            0 | 1 | 3 => Some(SUBMENU_ITEM_OFFSET),
            _ => None,
        };
        if let Some(off) = item_offset {
            let label_ptr = unsafe { entry.add(off + ITEM_LABEL_OFFSET) };
            if let Some(label) = unsafe { read_shared_string(label_ptr) } {
                labels.push(label);
            }
        }
    }
    labels
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_menu_from_entries_entry",
    ".p2align 2",
    "_eq_menu_from_entries_entry:",
    "    stp x29, x30, [sp, #-48]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    str x8, [sp, #32]",
    "    bl _eq_transform_menu_vec",
    "    ldr x8, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #48",
    "    adrp x16, {menu_tramp}@PAGE",
    "    ldr x16, [x16, {menu_tramp}@PAGEOFF]",
    "    br x16",
    ".globl _eq_menu_extend_entry",
    ".p2align 2",
    "_eq_menu_extend_entry:",
    "    stp x29, x30, [sp, #-48]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    bl _eq_transform_menu_extend",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #48",
    "    adrp x16, {extend_tramp}@PAGE",
    "    ldr x16, [x16, {extend_tramp}@PAGEOFF]",
    "    br x16",
    ".globl _eq_call_menu_item_new",
    ".p2align 2",
    "_eq_call_menu_item_new:",
    "    mov x9, x0",
    "    mov x0, x1",
    "    mov w1, w2",
    "    mov w2, w3",
    "    mov x8, x4",
    "    br x9",
    ".globl _eq_submenu_call_entry",
    ".p2align 2",
    "_eq_submenu_call_entry:",
    "    mov x1, x8",
    "    b _eq_submenu_call_detour",
    ".globl _eq_chat_msg_menu_entry",
    ".p2align 2",
    "_eq_chat_msg_menu_entry:",
    "    stp x29, x30, [sp, #-128]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    stp x4, x5, [sp, #48]",
    "    stp x6, x7, [sp, #64]",
    "    str x8, [sp, #80]",
    "    str q0, [sp, #96]",
    "    bl {rec_chat_msg}",
    "    ldr q0, [sp, #96]",
    "    ldr x8, [sp, #80]",
    "    ldp x6, x7, [sp, #64]",
    "    ldp x4, x5, [sp, #48]",
    "    ldp x2, x3, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #128",
    "    adrp x16, {chat_msg_tramp}@PAGE",
    "    ldr x16, [x16, {chat_msg_tramp}@PAGEOFF]",
    "    br x16",
    menu_tramp = sym MENU_TRAMP,
    extend_tramp = sym MENU_EXTEND_TRAMP,
    rec_chat_msg = sym record_chat_message_menu_ids,
    chat_msg_tramp = sym CHAT_MSG_MENU_TRAMP,
);

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_menu_from_entries_entry();
    fn eq_menu_extend_entry();
    fn eq_call_menu_item_new(fn_ptr: usize, label: *const SharedString, kind: u8, checked: u8, out: *mut u8);
    fn eq_submenu_call_entry();
    fn eq_chat_msg_menu_entry();
}

unsafe fn push_entry(vec: *mut RawVecMenuEntry, entry: &MenuEntry) {
    let v = unsafe { &mut *vec };
    if v.len == v.cap {
        let grow: extern "C" fn(*mut RawVecMenuEntry) =
            unsafe { core::mem::transmute(GROW_ONE.load(Ordering::Relaxed)) };
        grow(vec);
    }
    if v.ptr.is_null() || v.len >= v.cap {
        return;
    }
    let dst = unsafe { v.ptr.add(v.len * ENTRY_SIZE) };
    unsafe { core::ptr::copy_nonoverlapping(entry.0.as_ptr(), dst, ENTRY_SIZE) };
    v.len += 1;
}

fn entry_matches_context(
    meta: &serde_json::Value,
    ctx: &extensions::LiveUiContext,
    msg_ov: Option<&crate::api::state::MessageRowOverride>,
) -> bool {
    let Some(req) = meta["requires"].as_str() else {
        return true;
    };
    match req {
        "guild" => ctx.guild_id != 0,
        "channel" => ctx.channel_id != 0,
        "user" => ctx.user_id != 0,
        "message" => ctx.message_id != 0,
        "message-deleted" => msg_ov.is_some_and(|ov| ov.deleted),
        "message-history" => msg_ov.is_some_and(|ov| ov.has_history || ov.deleted || !ov.edit_lines.is_empty()),
        "message-edits" => msg_ov.is_some_and(|ov| !ov.edit_lines.is_empty()),
        "message-diff" => {
            msg_ov.is_some_and(|ov| (ov.has_history || !ov.edit_lines.is_empty()) && ov.show_edit_diffs)
        }
        _ => true,
    }
}

unsafe fn build_menu_item(item_new: usize, label_static: &'static str, meta: &serde_json::Value, item_buf: *mut u8) {
    // MenuItem::new(&label, kind, checked) where kind: 0 = plain action, 1 = checkbox, 2 = radio.
    let (kind, checked): (u8, u8) = if let Some(b) = meta["checked"].as_bool() {
        let k = if meta["radio"].as_bool() == Some(true) { 2 } else { 1 };
        (k, u8::from(b))
    } else {
        (0, 0)
    };
    let shared = SharedString::new(label_static);
    // SAFETY: item_new initializes a 0x1e0-byte MenuItem at `item_buf`.
    #[cfg(target_arch = "aarch64")]
    unsafe {
        eq_call_menu_item_new(item_new, &shared, kind, checked, item_buf)
    };
    // SAFETY: item_new is `MenuItem::new(sret, &label, kind, checked)` and initializes a 0x1e0-byte MenuItem.
    #[cfg(target_arch = "x86_64")]
    unsafe {
        let item_new: extern "C" fn(*mut u8, *const SharedString, u8, u8) = core::mem::transmute(item_new);
        item_new(item_buf, &shared, kind, checked);
    }
    // Native leading icon (+0x1c8): copy dynamically harvested native icon IDs when requested.
    if meta["nativeIcon"].as_str() == Some("history") {
        let icon_id = HARVESTED_CLOCK_ICON.load(Ordering::Relaxed);
        if icon_id != 0xffff {
            // SAFETY: `item_buf` points to an initialized 0x1e0-byte MenuItem.
            unsafe { item_buf.add(ITEM_LEADING_ICON_OFFSET).cast::<u16>().write_unaligned(icon_id) };
        }
    }
    // Apply Phoenix's exact harvested Danger (red) flag byte (never hardcode an unverified enum offset).
    if meta["danger"].as_bool() == Some(true) || meta["color"].as_str() == Some("danger") {
        let encoded = HARVESTED_DANGER_BYTE.load(Ordering::Relaxed);
        if encoded != 0 {
            let off = encoded >> 8;
            let val = (encoded & 0xff) as u8;
            if (0x1d0..ITEM_SIZE).contains(&off) {
                // SAFETY: `item_buf` points to an initialized 0x1e0-byte MenuItem and `(off, val)`
                // was harvested directly from a live native Danger item (e.g. Report/Delete Message).
                unsafe { item_buf.add(off).write(val) };
            }
        }
    }
}

fn action_value(meta: &serde_json::Value) -> Option<String> {
    match &meta["value"] {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        serde_json::Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

unsafe fn build_action_entry(
    item_new: usize,
    cb_target: &'static str,
    owner: &str,
    id: &str,
    label_static: &'static str,
    meta: &serde_json::Value,
) -> MenuEntry {
    let cb_ptr = callback_for(cb_target, owner, id, label_static, action_value(meta).as_deref());
    let mut entry = MenuEntry([0u8; ENTRY_SIZE]);
    entry.0[0..8].copy_from_slice(&2u64.to_le_bytes()); // MenuEntry::Action
    entry.0[8..16].copy_from_slice(&0u64.to_le_bytes()); // Rc callback variant
    entry.0[16..24].copy_from_slice(&(cb_ptr as usize as u64).to_le_bytes());
    entry.0[24..32].copy_from_slice(
        &(&MENU_CALLBACK_VTABLE as *const MenuCallbackVtable as usize as u64).to_le_bytes(),
    );
    let item_buf = entry.0[ITEM_OFFSET..ITEM_OFFSET + ITEM_SIZE].as_mut_ptr();
    // SAFETY: `item_buf` is an aligned 0x1e0-byte slice inside `MenuEntry`.
    unsafe { build_menu_item(item_new, label_static, meta, item_buf) };
    entry
}

#[allow(clippy::too_many_arguments)]
unsafe fn build_submenu_entry(
    item_new: usize,
    cb_target: &'static str,
    owner: &str,
    id: &str,
    path: &str,
    depth: u8,
    label_static: &'static str,
    meta: &serde_json::Value,
) -> MenuEntry {
    let sub_ptr = submenu_callback_for(cb_target, owner, id, path, depth);
    let mut entry = MenuEntry([0u8; ENTRY_SIZE]);
    entry.0[0..8].copy_from_slice(&1u64.to_le_bytes()); // MenuEntry::Submenu (disc=1: App-only Fn(&mut App) -> Vec<MenuEntry>; disc=0 re-enters Workspace::update!)
    entry.0[8..16].copy_from_slice(&(sub_ptr as usize as u64).to_le_bytes());
    entry.0[16..24].copy_from_slice(
        &(&SUBMENU_CALLBACK_VTABLE as *const MenuCallbackVtable as usize as u64).to_le_bytes(),
    );
    entry.0[24..32].copy_from_slice(&2u64.to_le_bytes()); // Option<ActionCallback>::None
    let item_buf = entry.0[SUBMENU_ITEM_OFFSET..SUBMENU_ITEM_OFFSET + ITEM_SIZE].as_mut_ptr();
    // SAFETY: `item_buf` is an aligned 0x1e0-byte slice inside `MenuEntry` at +0x30.
    unsafe { build_menu_item(item_new, label_static, meta, item_buf) };
    entry
}

fn separator_entry() -> MenuEntry {
    let mut sep = MenuEntry([0u8; ENTRY_SIZE]);
    sep.0[0..8].copy_from_slice(&4u64.to_le_bytes());
    sep
}

#[cfg_attr(target_arch = "aarch64", no_mangle)]
extern "C" fn eq_submenu_call_detour(action: *const SubmenuAction, out: *mut RawVecMenuEntry) {
    if out.is_null() {
        return;
    }
    // SAFETY: `out` is Phoenix's sret buffer for `Vec<MenuEntry>`.
    unsafe {
        (*out).cap = 0;
        (*out).ptr = core::ptr::NonNull::<MenuEntry>::dangling().as_ptr().cast();
        (*out).len = 0;
    }
    let item_new = MENU_ITEM_NEW.load(Ordering::Relaxed);
    if action.is_null() || item_new == 0 || GROW_ONE.load(Ordering::Relaxed) == 0 {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `action` points inside a leaked `RcSubmenuCallback`.
        let act = unsafe { &*action };
        let ctx = snapshotted_menu_context();
        let msg_ov = crate::api::state::message_override(ctx.message_id);
        let Some(ext) = extensions::all_entries().into_iter().find(|e| {
            e.slot == "context_menu"
                && e.owner == act.owner
                && e.id == act.id
                && (e.target == act.target || e.target.is_empty())
        }) else {
            return;
        };
        let mut current_children = ext.meta["children"].as_array();
        if !act.path.is_empty() {
            for seg in act.path.split('\x1f') {
                let Some(arr) = current_children else {
                    return;
                };
                let matched = arr.iter().find(|ch| {
                    let cid = ch["id"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .or_else(|| ch["label"].as_str().map(str::trim));
                    cid == Some(seg)
                });
                current_children = matched.and_then(|ch| ch["children"].as_array());
            }
        }
        let Some(children) = current_children else {
            return;
        };
        let mut pending_sep = false;
        let mut pushed_any = false;
        for child in children {
            if child["type"].as_str() == Some("separator") || child["separator"].as_bool() == Some(true) {
                if pushed_any {
                    pending_sep = true;
                }
                continue;
            }
            if !entry_matches_context(child, &ctx, msg_ov.as_ref()) {
                continue;
            }
            let Some(label) = child["label"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            let child_id = child["id"].as_str().filter(|s| !s.is_empty()).unwrap_or(label);
            let label_static = intern_str(label);
            if pending_sep {
                let sep = separator_entry();
                unsafe { push_entry(out, &sep) };
                pending_sep = false;
            }
            let has_nested = child["children"].as_array().is_some_and(|c| !c.is_empty());
            let entry = if has_nested && act.depth < MAX_SUBMENU_DEPTH {
                let next_path = if act.path.is_empty() {
                    child_id.to_owned()
                } else {
                    format!("{}\x1f{child_id}", act.path)
                };
                unsafe {
                    build_submenu_entry(
                        item_new,
                        act.target,
                        act.owner,
                        act.id,
                        &next_path,
                        act.depth + 1,
                        label_static,
                        child,
                    )
                }
            } else {
                unsafe { build_action_entry(item_new, act.target, act.owner, child_id, label_static, child) }
            };
            unsafe { push_entry(out, &entry) };
            pushed_any = true;
        }
    }));
}

fn find_entry_index_by_labels(entries: &[MenuEntry], needles: &[&str], last: bool) -> Option<usize> {
    let mut found = None;
    for (i, entry) in entries.iter().enumerate() {
        let ptr = entry.0.as_ptr();
        let disc = unsafe { ptr.cast::<u64>().read_unaligned() };
        let item_offset = match disc {
            2 => Some(ITEM_OFFSET),
            0 | 1 | 3 => Some(SUBMENU_ITEM_OFFSET),
            _ => None,
        };
        let Some(off) = item_offset else { continue };
        let Some(label) = (unsafe { read_shared_string(ptr.add(off + ITEM_LABEL_OFFSET)) }) else {
            continue;
        };
        if needles.iter().any(|n| label.eq_ignore_ascii_case(n)) {
            if !last {
                return Some(i);
            }
            found = Some(i);
        }
    }
    found
}

fn anchor_labels(val: &serde_json::Value) -> Vec<&str> {
    if let Some(s) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
        return vec![s];
    }
    val.as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
                .collect()
        })
        .unwrap_or_default()
}

// Exact native buttons removed by Original Equicord's MessageLogger on deleted messages
// (`buttonsToRemove` + first reaction section + Phoenix-only Share Link).
const DELETED_MSG_BUTTONS_TO_REMOVE: &[&str] = &[
    "Add Reaction",
    "Edit Message",
    "Reply",
    "Forward",
    "Create Thread",
    "Pin Message",
    "Unpin Message",
    "Delete Message",
    "Mark Unread",
    "Apps",
    "Bookmark Message",
    "Create Reminder",
    "Share Link",
];

fn harvest_native_styles(entries: &[MenuEntry]) {
    let need_clock = HARVESTED_CLOCK_ICON.load(Ordering::Relaxed) == 0xffff;
    let need_danger = HARVESTED_DANGER_BYTE.load(Ordering::Relaxed) == 0;
    if !need_clock && !need_danger {
        return;
    }
    let mut normal_tail: Option<[u8; 16]> = None;
    let mut danger_tail: Option<[u8; 16]> = None;
    for entry in entries {
        let ptr = entry.0.as_ptr();
        let disc = unsafe { ptr.cast::<u64>().read_unaligned() };
        let off = match disc {
            2 => Some(ITEM_OFFSET),
            0 | 1 | 3 => Some(SUBMENU_ITEM_OFFSET),
            _ => None,
        };
        let Some(off) = off else { continue };
        let Some(label) = (unsafe { read_shared_string(ptr.add(off + ITEM_LABEL_OFFSET)) }) else {
            continue;
        };
        if need_clock && label.eq_ignore_ascii_case("Create Reminder") {
            let icon = unsafe { ptr.add(off + ITEM_LEADING_ICON_OFFSET).cast::<u16>().read_unaligned() };
            if icon != 0xffff {
                HARVESTED_CLOCK_ICON.store(icon, Ordering::Relaxed);
            }
        }
        if need_danger && disc == 2 {
            let mut tail = [0u8; 16];
            tail.copy_from_slice(&entry.0[off + 0x1d0..off + 0x1e0]);
            if normal_tail.is_none()
                && (label.eq_ignore_ascii_case("Copy Text")
                    || label.eq_ignore_ascii_case("Copy Message Link")
                    || label.eq_ignore_ascii_case("Copy Message ID")
                    || label.eq_ignore_ascii_case("Mark As Read")
                    || label.eq_ignore_ascii_case("Server Settings")
                    || label.eq_ignore_ascii_case("Profile"))
            {
                normal_tail = Some(tail);
            } else if danger_tail.is_none()
                && (label.eq_ignore_ascii_case("Report Message")
                    || label.eq_ignore_ascii_case("Delete Message")
                    || label.eq_ignore_ascii_case("Leave Server")
                    || label.eq_ignore_ascii_case("Delete Channel")
                    || label.eq_ignore_ascii_case("Remove Friend")
                    || label.eq_ignore_ascii_case("Block"))
            {
                danger_tail = Some(tail);
            }
        }
    }
    if need_danger {
        if let (Some(norm), Some(dang)) = (normal_tail, danger_tail) {
            // Scan candidate variant/color bytes inside `+0x1d3..+0x1e0` starting with `+0x1de`
            // (`Option<MenuItemVariant>`, initialized to `0xff` in `MenuItem::new` and defaulted
            // to `2` in `0x1066186f8`).
            for rel in [0x0eusize, 0x0d, 0x04, 0x03, 0x06, 0x07, 0x08, 0x0c, 0x0f] {
                if dang[rel] != norm[rel] {
                    let abs_off = 0x1d0 + rel;
                    HARVESTED_DANGER_BYTE.store((abs_off << 8) | usize::from(dang[rel]), Ordering::Relaxed);
                    break;
                }
            }
        }
    }
}

/// Remove entries matching `remove_labels` (and optionally `disc == 5` custom header bars such as
/// the 4 quick-reaction emoji buttons) from our borrowed slice copy, then collapse leading,
/// trailing, and duplicate consecutive separators (`disc == 4`).
fn strip_menu_entries(entries: &mut Vec<MenuEntry>, remove_labels: &[&str], strip_custom: bool) {
    let mut filtered: Vec<(MenuEntry, bool)> = Vec::with_capacity(entries.len());
    for entry in entries.drain(..) {
        let ptr = entry.0.as_ptr();
        let disc = unsafe { ptr.cast::<u64>().read_unaligned() };
        if strip_custom && disc == 5 {
            continue;
        }
        let off = match disc {
            2 => Some(ITEM_OFFSET),
            0 | 1 | 3 => Some(SUBMENU_ITEM_OFFSET),
            _ => None,
        };
        if let Some(off) = off {
            if let Some(label) = unsafe { read_shared_string(ptr.add(off + ITEM_LABEL_OFFSET)) } {
                if remove_labels.iter().any(|r| label.eq_ignore_ascii_case(r)) {
                    continue;
                }
            }
        }
        filtered.push((entry, disc == 4));
    }
    let mut prev_sep = true;
    for (entry, is_sep) in filtered {
        if is_sep {
            if prev_sep {
                continue;
            }
            prev_sep = true;
            entries.push(entry);
        } else {
            prev_sep = false;
            entries.push(entry);
        }
    }
    while let Some(last) = entries.last() {
        let disc = unsafe { last.0.as_ptr().cast::<u64>().read_unaligned() };
        if disc == 4 {
            entries.pop();
        } else {
            break;
        }
    }
}

/// Universal menu transformer invoked once per popup menu before `Menu::from_entries` or
/// `Vec<MenuEntry>::extend`. Returns `Some((target, transformed))` when the menu was modified,
/// or `None` to leave the original `Vec<MenuEntry>` untouched.
fn transform_menu_slice(entries_ptr: *const u8, entries_len: usize) -> Option<(&'static str, Vec<MenuEntry>)> {
    let item_new = MENU_ITEM_NEW.load(Ordering::Relaxed);
    if entries_ptr.is_null() || entries_len == 0 || entries_len > 128 || item_new == 0 {
        return None;
    }
    catch_unwind(AssertUnwindSafe(|| {
        // Double-injection guard: check whether this `Vec<MenuEntry>` already contains any
        // Equicord-built action or submenu callback vtable, and whether any `disc == 5` custom
        // header bar (e.g. quick-reactions bar prepended in `A` before `extend`) is present.
        let action_vt = &MENU_CALLBACK_VTABLE as *const MenuCallbackVtable as usize as u64;
        let submenu_vt = &SUBMENU_CALLBACK_VTABLE as *const MenuCallbackVtable as usize as u64;
        let mut already_injected = false;
        let mut has_custom_header = false;
        for i in 0..entries_len {
            // SAFETY: `i < entries_len` and each `MenuEntry` is `ENTRY_SIZE` bytes.
            let entry = unsafe { entries_ptr.add(i * ENTRY_SIZE) };
            let disc = unsafe { entry.cast::<u64>().read_unaligned() };
            if disc == 5 {
                has_custom_header = true;
            }
            if (disc == 2 && unsafe { entry.add(24).cast::<u64>().read_unaligned() } == action_vt)
                || (disc == 1 && unsafe { entry.add(16).cast::<u64>().read_unaligned() } == submenu_vt)
            {
                already_injected = true;
            }
        }
        // SAFETY: `(entries_ptr, entries_len)` is Phoenix's live `&[MenuEntry]`.
        let labels = unsafe { read_slice_labels(entries_ptr, entries_len) };
        let mut target = classify_menu(&labels)?;
        let mut ctx = extensions::live_context();
        if target == "message"
            && ctx.message_id != 0
            && CHAT_MSG_AUTHOR_FOR_MSG.load(Ordering::Acquire) == ctx.message_id
        {
            ctx.user_id = CHAT_MSG_AUTHOR.load(Ordering::Acquire);
        }
        if target == "channel-context" && ctx.channel_id != 0 {
            let is_gdm = LAST_GDM_CHANNEL_ID.load(Ordering::Acquire) == ctx.channel_id
                || crate::api::state::query("channel", &ctx.channel_id.to_string(), "")["type"].as_u64() == Some(3);
            if is_gdm {
                target = "gdm-context";
            }
        }
        let msg_ov = if target == "message" {
            crate::api::state::message_override(ctx.message_id)
        } else {
            None
        };
        let is_deleted_message = target == "message" && msg_ov.as_ref().is_some_and(|ov| ov.deleted);

        if already_injected {
            // Even after `extend` already injected items into `B`, strip any `disc == 5`
            // quick-reactions bar still living at the front of `A` on deleted messages.
            if is_deleted_message && has_custom_header {
                let mut buf: Vec<MenuEntry> = Vec::with_capacity(entries_len);
                for i in 0..entries_len {
                    let mut raw = MenuEntry([0u8; ENTRY_SIZE]);
                    unsafe {
                        core::ptr::copy_nonoverlapping(entries_ptr.add(i * ENTRY_SIZE), raw.0.as_mut_ptr(), ENTRY_SIZE);
                    }
                    buf.push(raw);
                }
                strip_menu_entries(&mut buf, &[], true);
                return Some((target, buf));
            }
            return None;
        }

        // Snapshot live context at menu-build time so pointer movement while the menu is open
        // cannot drift `messageId`/`channelId`/`userId` before click or submenu expansion.
        *LAST_MENU_CONTEXT.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx);

        let mut buf: Vec<MenuEntry> = Vec::with_capacity(entries_len + 8);
        for i in 0..entries_len {
            let mut raw = MenuEntry([0u8; ENTRY_SIZE]);
            // SAFETY: `i < entries_len` and each `MenuEntry` is `ENTRY_SIZE` bytes; `MenuEntry`
            // has no Rust `Drop` so Phoenix's caller retains sole ownership of the original `Vec`.
            unsafe {
                core::ptr::copy_nonoverlapping(entries_ptr.add(i * ENTRY_SIZE), raw.0.as_mut_ptr(), ENTRY_SIZE);
            }
            buf.push(raw);
        }
        harvest_native_styles(&buf);

        if is_deleted_message {
            strip_menu_entries(&mut buf, DELETED_MSG_BUTTONS_TO_REMOVE, true);
        }
        let items: Vec<_> = select_menu_entries(extensions::all_entries(), target, MAX_INJECTED_ITEMS)
            .into_iter()
            .filter(|ext| entry_matches_context(&ext.meta, &ctx, msg_ov.as_ref()))
            .collect();
        if items.is_empty() {
            return is_deleted_message.then_some((target, buf));
        }
        let mut trailing = Vec::new();
        for ext in items {
            let dynamic_label = if msg_ov.as_ref().is_some_and(|ov| ov.diff_disabled) {
                ext.meta["labelWhenDiffDisabled"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            } else {
                None
            };
            let label = dynamic_label.unwrap_or_else(|| entry_label(&ext));
            let label_static = intern_str(label);
            let cb_target = if ext.target.is_empty() {
                target
            } else {
                intern_str(&ext.target)
            };
            let is_submenu = ext.meta["children"].as_array().is_some_and(|c| !c.is_empty());
            let entry = if is_submenu {
                unsafe { build_submenu_entry(item_new, cb_target, &ext.owner, &ext.id, "", 0, label_static, &ext.meta) }
            } else {
                unsafe { build_action_entry(item_new, cb_target, &ext.owner, &ext.id, label_static, &ext.meta) }
            };

            let after = anchor_labels(&ext.meta["after"]);
            let before = anchor_labels(&ext.meta["before"]);
            if !after.is_empty() {
                if let Some(pos) = find_entry_index_by_labels(&buf, &after, true) {
                    buf.insert(pos + 1, entry);
                    continue;
                }
            }
            if !before.is_empty() {
                if let Some(pos) = find_entry_index_by_labels(&buf, &before, false) {
                    buf.insert(pos, entry);
                    continue;
                }
            }
            trailing.push((ext.meta["separatorBefore"].as_bool() == Some(true), entry));
        }
        if !trailing.is_empty() {
            if !buf.is_empty() {
                buf.push(separator_entry());
            }
            for (i, (sep_before, entry)) in trailing.into_iter().enumerate() {
                if i > 0 && sep_before {
                    buf.push(separator_entry());
                }
                buf.push(entry);
            }
        }
        Some((target, buf))
    }))
    .ok()
    .flatten()
}

fn transform_menu_vec_inner(vec: *mut RawVecMenuEntry) -> Option<&'static str> {
    let grow_addr = GROW_ONE.load(Ordering::Relaxed);
    if vec.is_null() || grow_addr == 0 {
        return None;
    }
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `vec` is Phoenix's live `&mut Vec<MenuEntry>` passed to `Menu::from_entries`
        // or `Vec<MenuEntry>::extend`.
        let v = unsafe { &mut *vec };
        let (target, transformed) = transform_menu_slice(v.ptr, v.len)?;
        let needed = transformed.len();
        if needed > v.cap {
            // SAFETY: `GROW_ONE` is Phoenix's `RawVec<MenuEntry>::grow_one(&mut self)` (reads `cap` at `[x0]`).
            let grow: extern "C" fn(*mut RawVecMenuEntry) = unsafe { core::mem::transmute(grow_addr) };
            for _ in 0..8 {
                if v.cap >= needed {
                    break;
                }
                let prev_cap = v.cap;
                grow(vec);
                if v.cap <= prev_cap {
                    return None;
                }
            }
        }
        if v.ptr.is_null() || v.cap < needed {
            return None;
        }
        // SAFETY: `v.ptr` has capacity for at least `needed` `MenuEntry` elements allocated by Phoenix;
        // `MenuEntry` is `Copy` so Phoenix's `Vec` retains sole ownership of every kept native entry.
        unsafe {
            core::ptr::copy_nonoverlapping(
                transformed.as_ptr().cast::<u8>(),
                v.ptr,
                needed * ENTRY_SIZE,
            );
        }
        v.len = needed;
        Some(target)
    }))
    .ok()
    .flatten()
}

fn strip_custom_header_from_vec(vec: *mut RawVecMenuEntry) {
    if vec.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let v = unsafe { &mut *vec };
        if v.ptr.is_null() || v.len == 0 || v.len > 128 {
            return;
        }
        let mut has_custom = false;
        for i in 0..v.len {
            let disc = unsafe { v.ptr.add(i * ENTRY_SIZE).cast::<u64>().read_unaligned() };
            if disc == 5 {
                has_custom = true;
                break;
            }
        }
        if !has_custom {
            return;
        }
        let mut buf: Vec<MenuEntry> = Vec::with_capacity(v.len);
        for i in 0..v.len {
            let mut raw = MenuEntry([0u8; ENTRY_SIZE]);
            unsafe {
                core::ptr::copy_nonoverlapping(v.ptr.add(i * ENTRY_SIZE), raw.0.as_mut_ptr(), ENTRY_SIZE);
            }
            buf.push(raw);
        }
        strip_menu_entries(&mut buf, &[], true);
        if buf.len() <= v.cap {
            unsafe {
                core::ptr::copy_nonoverlapping(buf.as_ptr().cast::<u8>(), v.ptr, buf.len() * ENTRY_SIZE);
            }
            v.len = buf.len();
        }
    }));
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C" fn eq_transform_menu_vec(vec: *mut RawVecMenuEntry) {
    let _ = transform_menu_vec_inner(vec);
}

#[cfg_attr(target_arch = "aarch64", no_mangle)]
extern "C" fn eq_transform_menu_extend(dst: *mut RawVecMenuEntry, src: *mut RawVecMenuEntry) {
    let target = transform_menu_vec_inner(src);
    if target == Some("message") {
        let ctx = snapshotted_menu_context();
        if crate::api::state::message_override(ctx.message_id).is_some_and(|ov| ov.deleted) {
            strip_custom_header_from_vec(dst);
        }
    }
}

extern "C" fn record_chat_message_menu_ids(ctx_ptr: *const u8) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let addr = ctx_ptr as usize;
        if !(0x10000..0x0001_0000_0000_0000).contains(&addr) || (addr & 7) != 0 {
            return;
        }
        // Verified in `build_chat_message_context_menu` (`0x103ccc65c` ldp, `0x103cce950` Copy Message ID,
        // `0x103ccd810` Report Message): `[x0 + 0x80]` = `channel_id`, `[x0 + 0x88]` = `message_id`.
        let ch_id = unsafe { *(ctx_ptr.add(0x80).cast::<u64>()) };
        let msg_id = unsafe { *(ctx_ptr.add(0x88).cast::<u64>()) };
        if extensions::is_snowflake(msg_id) {
            extensions::record_hovered_message(msg_id, ch_id, 0);
            let author_id = if extensions::is_snowflake(ch_id) {
                crate::api::state::query("message", &ch_id.to_string(), &msg_id.to_string())["author"]["id"]
                    .as_str()
                    .and_then(|s| s.parse::<u64>().ok())
                    .filter(|&id| extensions::is_snowflake(id))
                    .unwrap_or(0)
            } else {
                0
            };
            // Always record the message's author (or 0 on cache miss) so `transform_menu_slice`
            // never leaks a stale `LAST_PROFILE_USER_ID` onto a message menu on cache miss.
            CHAT_MSG_AUTHOR.store(author_id, Ordering::Release);
            CHAT_MSG_AUTHOR_FOR_MSG.store(msg_id, Ordering::Release);
            if author_id != 0 {
                extensions::record_profile_user(author_id);
            }
        }
    }));
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn unwrap_arm64_tail(image: &Image, mut target: usize) -> usize {
    let Some(code) = image.code() else {
        return target;
    };
    let range = code.base..code.base + code.size;
    for _ in 0..4 {
        if !range.contains(&target) {
            break;
        }
        let len = (range.end - target).min(24);
        let Some(bytes) = image.read(target, len) else {
            break;
        };
        let mut next = None;
        for (i, chunk) in bytes.chunks_exact(4).enumerate() {
            let pc = target + i * 4;
            let word = u32::from_le_bytes(chunk.try_into().unwrap());
            match arm64::decode(word, pc) {
                Ins::B(dest) => {
                    next = Some(dest);
                    break;
                }
                Ins::Ret | Ins::Bl(_) | Ins::Blr(_) | Ins::Br(_) => break,
                _ => {}
            }
        }
        match next {
            Some(dest) if dest != target => target = dest,
            _ => break,
        }
    }
    target
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
#[allow(clippy::type_complexity)]
fn decode_func_arm64(image: &Image, func: usize) -> Option<((usize, usize), Vec<(usize, Ins)>)> {
    let (from, to) = image.function_bounds(func)?;
    if from != func || to <= from || to - from > 0x20_000 {
        return None;
    }
    let bytes = image.read(from, to - from)?;
    let words = bytes
        .chunks_exact(4)
        .enumerate()
        .map(|(i, chunk)| {
            let at = from + i * 4;
            (at, arm64::decode(u32::from_le_bytes(chunk.try_into().unwrap()), at))
        })
        .collect();
    Some(((from, to), words))
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn is_leaf_menu_item_new(image: &Image, func: usize) -> bool {
    let Some(((_, _), words)) = decode_func_arm64(image, func) else {
        return false;
    };
    if words.len() < 15 || words.len() > 80 {
        return false;
    }
    let has_calls = words
        .iter()
        .any(|&(_, ins)| matches!(ins, Ins::Bl(_) | Ins::Blr(_) | Ins::B(_)));
    if has_calls {
        return false;
    }
    let stores_ff = words.iter().any(|&(_, ins)| matches!(ins, Ins::Mov { imm: 0xff, .. }));
    let stores_color = words.iter().any(|&(_, ins)| {
        matches!(
            ins,
            Ins::Store {
                rt: 1,
                rn: 8,
                offset: 0x1d0,
                size: 1,
                ..
            }
        )
    });
    let stores_disabled = words.iter().any(|&(_, ins)| {
        matches!(
            ins,
            Ins::Store {
                rt: 2,
                rn: 8,
                offset: 0x1d1,
                size: 1,
                ..
            }
        )
    });
    stores_ff && stores_color && stores_disabled
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn locate_menu_from_entries_arm64(image: &Image, menu_from: usize) -> Result<usize, String> {
    // `"search-result-menu-"` is stored as an inline GPUI SharedString (`0x13` + 19 ASCII bytes)
    // inside the message menu opener right after it calls `build_message_context_menu`.
    let opener_refs: Vec<usize> = image
        .find(b"\x13search-result-menu-")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    let mut opener_funcs = Vec::new();
    for site in opener_refs {
        let Some((from, to)) = image.function_bounds(site) else {
            continue;
        };
        if image
            .calls_in(from, to)
            .into_iter()
            .any(|(_, t)| unwrap_arm64_tail(image, t) == menu_from)
        {
            opener_funcs.push((from, to, site));
        }
    }
    opener_funcs.sort_unstable();
    opener_funcs.dedup_by_key(|f| f.0);
    let [(_, opener_to, menu_id_site)] = opener_funcs[..] else {
        return Err(format!(
            "message menu opener not unique ({} matches)",
            opener_funcs.len()
        ));
    };

    // Walk calls after the menu id literal to find the PopupMenu opener (`0x103bc1724`) which
    // passes `(x0 = &sp[...], x8 = &sp[...])` directly into `Menu::from_entries`.
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    for (_, raw_target) in image.calls_in(menu_id_site, opener_to) {
        queue.push_back((unwrap_arm64_tail(image, raw_target), 0usize));
    }
    let mut matches = Vec::new();
    while let Some((func, depth)) = queue.pop_front() {
        if depth > 3 || !visited.insert(func) {
            continue;
        }
        let Some(((from, to), words)) = decode_func_arm64(image, func) else {
            continue;
        };
        for win in words.windows(3) {
            let sets_x8 = matches!(win[0].1, Ins::Add { rd: 8, rn: 31, .. });
            let sets_x0 = matches!(win[1].1, Ins::Add { rd: 0, rn: 31, .. });
            if sets_x8 && sets_x0 {
                if let Ins::Bl(raw_callee) = win[2].1 {
                    let callee = unwrap_arm64_tail(image, raw_callee);
                    if let Some(((_, _), cwords)) = decode_func_arm64(image, callee) {
                        let bl_count = cwords
                            .iter()
                            .filter(|&&(_, ins)| matches!(ins, Ins::Bl(_)))
                            .count();
                        if (8..=16).contains(&cwords.len()) && bl_count >= 2 {
                            matches.push(callee);
                        }
                    }
                }
            }
        }
        if to - from <= 0x140 {
            for (_, raw_target) in image.calls_in(from, to) {
                let next = unwrap_arm64_tail(image, raw_target);
                if !(from..to).contains(&next) {
                    queue.push_back((next, depth + 1));
                }
            }
        }
    }
    matches.sort_unstable();
    matches.dedup();
    let [menu_from_entries] = matches[..] else {
        return Err(format!(
            "Menu::from_entries not unique ({} matches)",
            matches.len()
        ));
    };
    // `Menu::from_entries` (24 callers) immediately delegates to the universal inner menu
    // builder (56 callers, including direct message/channel/guild/user/image/role/folder/sound
    // popup menus) with the exact same `(x0 = &mut Vec<MenuEntry>, x8 = sret)` ABI. Prefer the
    // inner builder when uniquely identifiable as the first non-helper callee (`>= 0x40` bytes).
    if let Some((from, to)) = image.function_bounds(menu_from_entries) {
        let inner = image
            .calls_in(from, to)
            .into_iter()
            .map(|(_, raw)| unwrap_arm64_tail(image, raw))
            .find(|&callee| {
                image
                    .function_bounds(callee)
                    .is_some_and(|(cf, ct)| cf == callee && ct.saturating_sub(cf) >= 0x40)
            });
        if let Some(inner_builder) = inner {
            return Ok(inner_builder);
        }
    }
    Ok(menu_from_entries)
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
/// Locate Phoenix's `Vec<MenuEntry>::extend(dst, src)` (`0x1021cc1a4`) structurally from the
/// callers of `chat_message_menu`: right after building chat message entries (and optionally
/// prepending the 4-emoji quick-reaction header), both the right-click menu and the `...` More
/// button pass the finished `Vec<MenuEntry>` into a small `<= 16`-instruction `extend` wrapper
/// carrying `ENTRY_SIZE` (`0x210`).
fn locate_menu_extend_arm64(image: &Image, chat_message_menu: usize) -> Option<usize> {
    let mut hits = Vec::new();
    for call_site in image.call_refs(chat_message_menu) {
        let Some((from, to)) = image.function_bounds(call_site) else {
            continue;
        };
        let scan_to = (call_site + 0x60).min(to);
        for (_, raw_callee) in image.calls_in(call_site + 4, scan_to) {
            let callee = unwrap_arm64_tail(image, raw_callee);
            if (from..to).contains(&callee) || callee == chat_message_menu {
                continue;
            }
            let Some(((_, _), words)) = decode_func_arm64(image, callee) else {
                continue;
            };
            if words.len() <= 16
                && words
                    .iter()
                    .any(|&(_, ins)| matches!(ins, Ins::Mov { imm, .. } if imm as usize == ENTRY_SIZE))
            {
                hits.push(callee);
            }
        }
    }
    hits.sort_unstable();
    hits.dedup();
    match hits[..] {
        [only] => Some(only),
        _ => None,
    }
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn locate_arm64(image: &Image) -> Result<Targets, String> {
    let link_refs: Vec<usize> = image
        .find(b"COPY_MESSAGE_LINK")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    let id_refs: Vec<usize> = image
        .find(b"COPY_ID_MESSAGE")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();

    let chat_message_menu = unique_intersection(image, b"COPY_MESSAGE_LINK", b"SPEAK_MESSAGE");
    // Find the unique message menu builder function referencing both COPY_MESSAGE_LINK and COPY_ID_MESSAGE.
    let mut candidates = Vec::new();
    for &link_site in &link_refs {
        let Some((from, to)) = image.function_bounds(link_site) else {
            continue;
        };
        if let Some(&id_site) = id_refs.iter().find(|&&s| (from..to).contains(&s)) {
            candidates.push((from, to, id_site));
        }
    }
    candidates.sort_unstable();
    candidates.dedup_by_key(|c| c.0);
    candidates.retain(|c| Some(c.0) != chat_message_menu);
    let [(menu_from, menu_to, id_site)] = candidates[..] else {
        return Err(format!(
            "message menu builder not unique ({} candidates)",
            candidates.len()
        ));
    };

    // 1. Locate `join_menu_groups` and `Vec<MenuEntry>::grow_one` from the callees of message_menu.
    let mut joins = Vec::new();
    for (_, raw_target) in image.calls_in(menu_from, menu_to) {
        let target = unwrap_arm64_tail(image, raw_target);
        let Some(((f_from, f_to), words)) = decode_func_arm64(image, target) else {
            continue;
        };
        let has_stride = words
            .iter()
            .any(|&(_, ins)| matches!(ins, Ins::Mov { imm, .. } if imm as usize == ENTRY_SIZE));
        let has_sep = words.iter().any(|&(_, ins)| matches!(ins, Ins::Mov { imm: 4, .. }));
        let has_groups = words.iter().any(|&(_, ins)| matches!(ins, Ins::Mov { imm: 5, .. }));
        if !(has_stride && has_sep && has_groups) {
            continue;
        }
        let grow = words.windows(8).find_map(|win| {
            let bl = win.iter().find_map(|&(_, ins)| match ins {
                Ins::Bl(t) if !(f_from..f_to).contains(&t) => Some(unwrap_arm64_tail(image, t)),
                _ => None,
            })?;
            let writes_sep = win
                .iter()
                .any(|&(_, ins)| matches!(ins, Ins::StoreIndexed { size: 8, .. }));
            writes_sep.then_some(bl)
        });
        if let Some(grow_one) = grow {
            joins.push((target, grow_one));
        }
    }
    joins.sort_unstable();
    joins.dedup();
    let [(join_menu_groups, grow_one)] = joins[..] else {
        return Err(format!("join_menu_groups not unique ({} matches)", joins.len()));
    };

    // 2. Locate leaf `MenuItem::new` by BFS over callees shortly after `COPY_ID_MESSAGE`.
    let scan_to = (id_site + 0x90).min(menu_to);
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    for (_, raw_target) in image.calls_in(id_site, scan_to) {
        queue.push_back((unwrap_arm64_tail(image, raw_target), 0usize));
    }
    let mut item_news = Vec::new();
    while let Some((func, depth)) = queue.pop_front() {
        if depth > 3 || !visited.insert(func) {
            continue;
        }
        if is_leaf_menu_item_new(image, func) {
            item_news.push(func);
            continue;
        }
        if let Some((from, to)) = image.function_bounds(func).filter(|&(f, _)| f == func) {
            for (_, raw_target) in image.calls_in(from, to) {
                let next = unwrap_arm64_tail(image, raw_target);
                if !(from..to).contains(&next) {
                    queue.push_back((next, depth + 1));
                }
            }
        }
    }
    item_news.sort_unstable();
    item_news.dedup();
    let [menu_item_new] = item_news[..] else {
        return Err(format!("MenuItem::new not unique ({} matches)", item_news.len()));
    };

    // 3. Locate `Menu::from_entries` (handles 54 popup menus: user, channel, guild, search,
    //    image, role, folder, soundboard, etc.).
    let menu_from_entries = locate_menu_from_entries_arm64(image, menu_from)?;

    // 4. Locate chat pane message context menu builder (`COPY_MESSAGE_LINK` ∩ `SPEAK_MESSAGE`)
    //    for passive message_id/channel_id capture, and its downstream `Vec<MenuEntry>::extend`
    //    (`0x1021cc1a4`) which handles both chat right-click (with quick-reactions bar) and `...`.
    let menu_extend = chat_message_menu.and_then(|addr| locate_menu_extend_arm64(image, addr));

    Ok(Targets {
        menu_from_entries,
        menu_extend,
        chat_message_menu,
        join_menu_groups,
        grow_one,
        menu_item_new,
    })
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn locate(image: &Image) -> Result<Targets, String> {
    if image.arm64 {
        locate_arm64(image)
    } else {
        Err("Menu::from_entries locator reads only arm64 code".to_owned())
    }
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
#[derive(Clone, Copy, Debug, Default)]
pub struct EntityCaptureTargets {
    pub guild_menu: Option<usize>,
    pub channel_menu: Option<usize>,
    pub gdm_menu: Option<usize>,
    pub user_menu: Option<usize>,
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn funcs_ref(image: &Image, needle: &[u8]) -> std::collections::BTreeSet<usize> {
    image
        .find(needle)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect()
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn unique_intersection(image: &Image, a: &[u8], b: &[u8]) -> Option<usize> {
    let fa = funcs_ref(image, a);
    let fb = funcs_ref(image, b);
    let hits: Vec<usize> = fa.intersection(&fb).copied().collect();
    match hits[..] {
        [only] => Some(only),
        _ => None,
    }
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
/// Locate Phoenix's right-click Guild, Channel, Group DM, and Universal User/Member
/// context menu builders via zero-hex string intersections.
pub fn locate_entity_capture_arm64(image: &Image) -> EntityCaptureTargets {
    EntityCaptureTargets {
        guild_menu: unique_intersection(image, b"context menu", b"Leave Server"),
        channel_menu: unique_intersection(
            image,
            b"COLLAPSE_ALL_CATEGORIES",
            b"VOICE_CHANNEL_MUTED_CUSTOM_JOIN_SOUND",
        ),
        gdm_menu: unique_intersection(image, b"LEAVE_GROUP_DM", b"EDIT_GDM"),
        user_menu: unique_intersection(image, b"GuildUserContextMenu", b"DMUserContextMenu"),
    }
}

#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
fn at_column_x86(image: &Image, file: &[u8], col: u32) -> Result<usize, String> {
    match image.functions_at_column(file, col)[..] {
        [(start, _)] => Ok(start),
        ref found => Err(format!(
            "{}:{col} is in {} functions",
            String::from_utf8_lossy(file),
            found.len()
        )),
    }
}

#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
fn outside_calls_x86(image: &Image, function: usize) -> Vec<(usize, usize)> {
    let Some((start, end)) = image.function_bounds(function) else {
        return Vec::new();
    };
    let Some(code) = image.read(start, end - start) else {
        return Vec::new();
    };
    Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
        .into_iter()
        .filter_map(|ins| Some((ins.ip() as usize, gpui::call_target(image, &ins)?)))
        .filter(|(_, target)| !(start..end).contains(target))
        .collect()
}

#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
fn locate_builders_x86(image: &Image) -> [(&'static str, Result<usize, String>); 5] {
    let anchored = |key: &[u8]| {
        let site = gpui::anchor(image, key)?;
        image
            .function_start(site)
            .ok_or_else(|| format!("no function around {site:#x}"))
    };
    [
        ("message", anchored(b"message_context_menu")),
        ("user", anchored(b"guild channel user menu")),
        (
            "channel",
            at_column_x86(image, b"discord-desktop-channel-list/src/channel_menu.rs", 84),
        ),
        (
            "gdm",
            at_column_x86(image, b"discord-desktop-friends/src/nav/menus/group_dm.rs", 15),
        ),
        ("guild", anchored(b"[STAFF] Test Guild Report")),
    ]
}

// `MenuItem::new` is the first call of the submenu row built just before `message-details`.
#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
fn locate_rows_x86(image: &Image, message: usize) -> Result<(usize, usize), String> {
    let site = gpui::anchor(image, b"message-details")?;
    if image.function_start(site) != Some(message) {
        return Err(format!("message-details is outside the message menu, at {site:#x}"));
    }
    let calls = outside_calls_x86(image, message);
    let submenu = calls
        .iter()
        .rev()
        .find(|(at, _)| *at < site)
        .ok_or("no submenu row before message-details")?
        .1;
    let menu_item_new = outside_calls_x86(image, submenu)
        .first()
        .ok_or_else(|| format!("the submenu row at {submenu:#x} calls nothing"))?
        .1;
    let stores_check = image.read(menu_item_new, 0x60).is_some_and(|code| {
        Decoder::with_ip(64, code, menu_item_new as u64, DecoderOptions::NONE)
            .into_iter()
            .any(|ins| {
                ins.mnemonic() == Mnemonic::Mov
                    && ins.op0_kind() == OpKind::Memory
                    && ins.memory_size() == MemorySize::UInt8
                    && ins.memory_displacement64() == 0x1d0
            })
    });
    if !stores_check {
        return Err(format!(
            "MenuItem::new at {menu_item_new:#x} does not set its check byte"
        ));
    }
    let grow_one = calls
        .iter()
        .filter(|(at, _)| *at > site)
        .take(4)
        .find_map(|&(_, push)| {
            let code = image.read(push, 0x60)?;
            let mut grow = None;
            for ins in Decoder::with_ip(64, code, push as u64, DecoderOptions::NONE) {
                if ins.mnemonic() == Mnemonic::Imul && ins.op_count() == 3 && ins.immediate(2) as usize == ENTRY_SIZE {
                    return grow;
                }
                if grow.is_none() {
                    grow = gpui::call_target(image, &ins);
                }
            }
            None
        })
        .ok_or("no Vec<MenuEntry>::push after message-details")?;
    Ok((grow_one, menu_item_new))
}

#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
fn locate_extend_x86(image: &Image, message: usize) -> Result<usize, String> {
    let mut shared: Option<HashSet<usize>> = None;
    for site in image.call_refs(message) {
        let Some(code) = image.read(site, 0x80) else {
            continue;
        };
        let found: HashSet<usize> = Decoder::with_ip(64, code, site as u64, DecoderOptions::NONE)
            .into_iter()
            .filter_map(|ins| gpui::call_target(image, &ins))
            .filter(|&target| {
                target != message
                    && image
                        .function_bounds(target)
                        .is_some_and(|(start, end)| start == target && end - start <= 0x40)
                    && image.read(target, 0x40).is_some_and(|body| {
                        Decoder::with_ip(64, body, target as u64, DecoderOptions::NONE)
                            .into_iter()
                            .any(|ins| {
                                ins.mnemonic() == Mnemonic::Imul
                                    && ins.op_count() == 3
                                    && ins.immediate(2) as usize == ENTRY_SIZE
                            })
                    })
            })
            .collect();
        shared = Some(match shared {
            Some(before) => before.intersection(&found).copied().collect(),
            None => found,
        });
    }
    match shared.unwrap_or_default().into_iter().collect::<Vec<_>>()[..] {
        [extend] => Ok(extend),
        ref found => Err(format!(
            "Vec<MenuEntry>::extend after the message menu not unique ({} matches)",
            found.len()
        )),
    }
}

#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
fn locate_from_entries_x86(image: &Image, gdm: usize) -> Result<usize, String> {
    let mut found: Vec<usize> = outside_calls_x86(image, gdm)
        .into_iter()
        .filter_map(|(_, call)| {
            let first = Decoder::with_ip(64, image.read(call, 16)?, call as u64, DecoderOptions::NONE).decode();
            let target = match (first.mnemonic(), first.op0_kind()) {
                (Mnemonic::Jmp, OpKind::NearBranch64) => first.near_branch_target() as usize,
                (Mnemonic::Jmp, OpKind::Memory) if first.is_ip_rel_memory_operand() => {
                    usize::from_le_bytes(image.read(first.ip_rel_memory_address() as usize, 8)?.try_into().ok()?)
                }
                _ => call,
            };
            let (start, end) = image
                .function_bounds(target)
                .filter(|&(start, end)| start == target && end - start <= 0x1000)?;
            let (mut stride, mut separator) = (false, false);
            for ins in Decoder::with_ip(64, image.read(start, end - start)?, start as u64, DecoderOptions::NONE) {
                stride |=
                    ins.mnemonic() == Mnemonic::Imul && ins.op_count() == 3 && ins.immediate(2) as usize == ENTRY_SIZE;
                separator |= ins.mnemonic() == Mnemonic::Cmp
                    && ins.op_count() == 2
                    && !matches!(ins.op1_kind(), OpKind::Register | OpKind::Memory)
                    && ins.immediate(1) == 4;
            }
            (stride && separator).then_some(target)
        })
        .collect();
    found.sort_unstable();
    found.dedup();
    match found[..] {
        [collapse] => Ok(collapse),
        ref found => Err(format!("Menu::from_entries not unique ({} matches)", found.len())),
    }
}

#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
fn byte_store(ins: &Instruction, value: Option<u8>) -> Option<usize> {
    let stored = match value {
        Some(value) => ins.op1_kind() == OpKind::Immediate8 && ins.immediate8() == value,
        None => ins.op1_kind() == OpKind::Register,
    };
    (ins.mnemonic() == Mnemonic::Mov
        && ins.op0_kind() == OpKind::Memory
        && ins.memory_size() == MemorySize::UInt8
        && !matches!(ins.memory_base(), Register::RSP | Register::RBP)
        && stored)
        .then(|| ins.memory_displacement64() as usize)
}

#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
fn locate_leyline_x86(image: &Image, guild: usize) -> Result<Leyline, String> {
    let site = gpui::anchor(image, b"[STAFF] Test Guild Report")?;
    let calls = outside_calls_x86(image, guild);
    let after: Vec<(usize, usize)> = calls.iter().copied().filter(|(at, _)| *at > site).collect();
    let &(call, row_new) = after.first().ok_or("no row after the staff report label")?;
    let danger = image
        .read(call, 0x40)
        .and_then(|code| {
            Decoder::with_ip(64, code, call as u64, DecoderOptions::NONE)
                .into_iter()
                .find_map(|ins| byte_store(&ins, Some(2)))
        })
        .ok_or("the staff report row is not made red")?;
    let (push, size) = after[1..]
        .iter()
        .take(3)
        .find_map(|&(_, push)| {
            let code = image.read(push, 0x60)?;
            Decoder::with_ip(64, code, push as u64, DecoderOptions::NONE)
                .into_iter()
                .find(|ins| ins.mnemonic() == Mnemonic::Imul && ins.op_count() == 3)
                .map(|ins| (push, ins.immediate(2) as usize))
        })
        .ok_or("no row push after the staff report row")?;
    if size == ENTRY_SIZE {
        return Err("the server menu holds mana rows".to_owned());
    }
    if danger >= size || size > LEYLINE_ROW_LIMIT {
        return Err(format!("leyline row of {size:#x} bytes with its color at {danger:#x}"));
    }
    let check = image
        .find(b"hide-muted-channels")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .find(|&at| image.function_start(at) == Some(guild))
        .and_then(|at| calls.iter().find(|(call, _)| *call > at))
        .and_then(|&(_, constructor)| {
            let (start, end) = image.function_bounds(constructor)?;
            let body: Vec<_> =
                Decoder::with_ip(64, image.read(start, end - start)?, start as u64, DecoderOptions::NONE)
                    .into_iter()
                    .collect();
            body.windows(2).find_map(|pair| {
                let offset = byte_store(&pair[0], Some(1))?;
                (byte_store(&pair[1], None) == Some(offset + 1) && offset + 1 < size).then_some(offset)
            })
        });
    Ok(Leyline {
        row_new,
        push,
        danger,
        check,
    })
}

#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
fn locate_guild_click_x86(image: &Image) -> Result<usize, String> {
    let select = at_column_x86(image, b"discord-desktop-channel-list-view/src/guild_menu.rs", 47)?;
    match image.callers(select)[..] {
        [site] => image
            .function_start(site)
            .ok_or_else(|| format!("no function around {site:#x}")),
        ref found => Err(format!(
            "the server menu choice at {select:#x} has {} callers",
            found.len()
        )),
    }
}

extern "C" fn record_guild_menu_id(guild_id: u64) {
    extensions::record_active_guild(guild_id);
}

extern "C" fn record_channel_menu_id(channel_id: u64) {
    LAST_GDM_CHANNEL_ID.store(0, Ordering::Release);
    extensions::record_active_channel(channel_id);
}

extern "C" fn record_gdm_menu_id(channel_id: u64) {
    if extensions::is_snowflake(channel_id) {
        LAST_GDM_CHANNEL_ID.store(channel_id, Ordering::Release);
    }
    extensions::record_active_channel(channel_id);
}

extern "C" fn record_user_menu_ids(user_id: u64, a1: usize, a2: usize, opts_ptr: *const u64) {
    extensions::record_profile_user(user_id);
    // Record channel BEFORE guild so uncached channels don't wipe `LAST_GUILD_ID` back to 0.
    if !opts_ptr.is_null() && (opts_ptr as usize) > 0x10000 {
        // SAFETY: `opts_ptr` is `&UserContextMenuOptions`; Phoenix cascades `Option<ChannelId>`
        // `(tag, id)` pairs at `+0x00, +0x20, +0x10, +0x40` (skipping `+0x30`).
        for idx in [0usize, 4, 2, 8] {
            let tag = unsafe { *opts_ptr.add(idx) };
            if (tag & 0xff) == 1 {
                let ch_id = unsafe { *opts_ptr.add(idx + 1) };
                if extensions::is_snowflake(ch_id) {
                    extensions::record_active_channel(ch_id);
                    break;
                }
            }
        }
    }
    if (a1 & 0xff) == 1 && extensions::is_snowflake(a2 as u64) {
        extensions::record_active_guild(a2 as u64);
    } else {
        extensions::record_active_guild(0);
    }
}

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_guild_menu_entry();
    fn eq_channel_menu_entry();
    fn eq_gdm_menu_entry();
    fn eq_user_menu_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_guild_menu_entry",
    ".p2align 2",
    "_eq_guild_menu_entry:",
    "    stp x29, x30, [sp, #-96]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    stp x4, x5, [sp, #48]",
    "    stp x6, x7, [sp, #64]",
    "    str x8, [sp, #80]",
    "    bl {rec_guild}",
    "    ldr x8, [sp, #80]",
    "    ldp x6, x7, [sp, #64]",
    "    ldp x4, x5, [sp, #48]",
    "    ldp x2, x3, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #96",
    "    adrp x16, {guild_tramp}@PAGE",
    "    ldr x16, [x16, {guild_tramp}@PAGEOFF]",
    "    br x16",

    ".globl _eq_channel_menu_entry",
    ".p2align 2",
    "_eq_channel_menu_entry:",
    "    stp x29, x30, [sp, #-96]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    stp x4, x5, [sp, #48]",
    "    stp x6, x7, [sp, #64]",
    "    str x8, [sp, #80]",
    "    bl {rec_ch}",
    "    ldr x8, [sp, #80]",
    "    ldp x6, x7, [sp, #64]",
    "    ldp x4, x5, [sp, #48]",
    "    ldp x2, x3, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #96",
    "    adrp x16, {ch_tramp}@PAGE",
    "    ldr x16, [x16, {ch_tramp}@PAGEOFF]",
    "    br x16",

    ".globl _eq_gdm_menu_entry",
    ".p2align 2",
    "_eq_gdm_menu_entry:",
    "    stp x29, x30, [sp, #-96]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    stp x4, x5, [sp, #48]",
    "    stp x6, x7, [sp, #64]",
    "    str x8, [sp, #80]",
    "    bl {rec_gdm}",
    "    ldr x8, [sp, #80]",
    "    ldp x6, x7, [sp, #64]",
    "    ldp x4, x5, [sp, #48]",
    "    ldp x2, x3, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #96",
    "    adrp x16, {gdm_tramp}@PAGE",
    "    ldr x16, [x16, {gdm_tramp}@PAGEOFF]",
    "    br x16",

    ".globl _eq_user_menu_entry",
    ".p2align 2",
    "_eq_user_menu_entry:",
    "    stp x29, x30, [sp, #-96]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    stp x4, x5, [sp, #48]",
    "    stp x6, x7, [sp, #64]",
    "    str x8, [sp, #80]",
    "    bl {rec_user}",
    "    ldr x8, [sp, #80]",
    "    ldp x6, x7, [sp, #64]",
    "    ldp x4, x5, [sp, #48]",
    "    ldp x2, x3, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #96",
    "    adrp x16, {user_tramp}@PAGE",
    "    ldr x16, [x16, {user_tramp}@PAGEOFF]",
    "    br x16",

    rec_guild = sym record_guild_menu_id,
    rec_ch = sym record_channel_menu_id,
    rec_gdm = sym record_gdm_menu_id,
    rec_user = sym record_user_menu_ids,
    guild_tramp = sym GUILD_MENU_TRAMP,
    ch_tramp = sym CHANNEL_MENU_TRAMP,
    gdm_tramp = sym GDM_MENU_TRAMP,
    user_tramp = sym USER_MENU_TRAMP,
);

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    let targets = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("context_menu: {err}"),
    };
    GROW_ONE.store(targets.grow_one, Ordering::Relaxed);
    MENU_ITEM_NEW.store(targets.menu_item_new, Ordering::Relaxed);
    // SAFETY: `targets.menu_from_entries` begins with 4 relocatable prologue instructions
    // and uses ARM64 ABI `(x0 = &mut Vec<MenuEntry>, x8 = sret Menu)`.
    let mut msg = match unsafe {
        Hook::install(
            targets.menu_from_entries,
            eq_menu_from_entries_entry as *const () as usize,
            &MENU_TRAMP,
        )
    } {
        Ok(h) => {
            std::mem::forget(h);
            format!(
                "context_menu: hooked Menu::from_entries at {:#x} (grow={:#x}, item_new={:#x})",
                targets.menu_from_entries, targets.grow_one, targets.menu_item_new
            )
        }
        Err(err) => {
            log(&format!("context_menu: hook failed: {err}"));
            return format!("context_menu: hook failed: {err}");
        }
    };

    // Hook `Vec<MenuEntry>::extend` (chat message right-click with 4-emoji reaction header bar
    // and `...` More button, which bypass `Menu::from_entries`).
    if let Some(addr) = targets.menu_extend {
        if let Ok(h) = unsafe {
            Hook::install(
                addr,
                eq_menu_extend_entry as *const () as usize,
                &MENU_EXTEND_TRAMP,
            )
        } {
            std::mem::forget(h);
            msg.push_str(&format!("; extend={:#x}", addr - image.base));
        }
    }

    // Hook passive chat message ID capture so `Menu::from_entries` knows the exact clicked
    // message & channel snowflakes (for deleted-message stripping and MessageLogger actions).
    if let Some(addr) = targets.chat_message_menu {
        if let Ok(h) = unsafe {
            Hook::install(
                addr,
                eq_chat_msg_menu_entry as *const () as usize,
                &CHAT_MSG_MENU_TRAMP,
            )
        } {
            std::mem::forget(h);
            msg.push_str(&format!("; chat_msg={:#x}", addr - image.base));
        }
    }

    // Install passive right-click entity capture hooks (Guild, Channel, Group DM, Universal User/Member).
    let cap = locate_entity_capture_arm64(image);
    let mut captured = Vec::new();
    for (label, target, entry, tramp) in [
        ("guild", cap.guild_menu, eq_guild_menu_entry as *const () as usize, &GUILD_MENU_TRAMP),
        ("channel", cap.channel_menu, eq_channel_menu_entry as *const () as usize, &CHANNEL_MENU_TRAMP),
        ("gdm", cap.gdm_menu, eq_gdm_menu_entry as *const () as usize, &GDM_MENU_TRAMP),
        ("user", cap.user_menu, eq_user_menu_entry as *const () as usize, &USER_MENU_TRAMP),
    ] {
        if let Some(addr) = target {
            if let Ok(h) = unsafe { Hook::install(addr, entry, tramp) } {
                std::mem::forget(h);
                captured.push(format!("{label}={:#x}", addr - image.base));
            }
        }
    }
    if !captured.is_empty() {
        msg.push_str(&format!("; entity capture [{}]", captured.join(", ")));
    }
    msg
}

#[cfg(target_arch = "x86_64")]
type Rows = *mut RawVecMenuEntry;

#[cfg(target_arch = "x86_64")]
#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn eq_message_menu_x86(
    out: Rows,
    menu: *const u8,
    a2: usize,
    a3: usize,
    a4: usize,
    a5: usize,
    a6: usize,
    a7: usize,
) -> Rows {
    record_chat_message_menu_ids(menu);
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(Rows, *const u8, usize, usize, usize, usize, usize, usize) -> Rows =
        unsafe { core::mem::transmute(CHAT_MSG_MENU_TRAMP.load(Ordering::Acquire)) };
    let ret = original(out, menu, a2, a3, a4, a5, a6, a7);
    if MENU_EXTEND_TRAMP.load(Ordering::Acquire) == 0 {
        transform_menu_vec_inner(out);
    }
    ret
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn eq_user_menu_x86(
    out: Rows,
    user_id: u64,
    a1: usize,
    a2: usize,
    opts_ptr: *const u64,
    a5: usize,
    a6: usize,
) -> Rows {
    record_user_menu_ids(user_id, a1, a2, opts_ptr);
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(Rows, u64, usize, usize, *const u64, usize, usize) -> Rows =
        unsafe { core::mem::transmute(USER_MENU_TRAMP.load(Ordering::Acquire)) };
    let ret = original(out, user_id, a1, a2, opts_ptr, a5, a6);
    transform_menu_vec_inner(out);
    ret
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn eq_channel_menu_x86(out: Rows, channel_id: u64, a2: usize, a3: usize) -> Rows {
    record_channel_menu_id(channel_id);
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(Rows, u64, usize, usize) -> Rows =
        unsafe { core::mem::transmute(CHANNEL_MENU_TRAMP.load(Ordering::Acquire)) };
    let ret = original(out, channel_id, a2, a3);
    transform_menu_vec_inner(out);
    ret
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn eq_gdm_menu_x86(out: Rows, channel_id: u64, a2: usize) -> Rows {
    record_gdm_menu_id(channel_id);
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(Rows, u64, usize) -> Rows =
        unsafe { core::mem::transmute(GDM_MENU_TRAMP.load(Ordering::Acquire)) };
    let ret = original(out, channel_id, a2);
    transform_menu_vec_inner(out);
    ret
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn eq_guild_menu_x86(out: usize, a1: usize, guild_id: u64, a3: usize, a4: usize) -> usize {
    record_guild_menu_id(guild_id);
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(usize, usize, u64, usize, usize) -> usize =
        unsafe { core::mem::transmute(GUILD_MENU_TRAMP.load(Ordering::Acquire)) };
    let ret = original(out, a1, guild_id, a3, a4);
    let Some(leyline) = LEYLINE.get() else {
        return ret;
    };
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let ctx = extensions::live_context();
        let items: Vec<_> = select_menu_entries(extensions::all_entries(), "guild-context", MAX_INJECTED_ITEMS)
            .into_iter()
            .filter(|ext| entry_matches_context(&ext.meta, &ctx, None))
            .collect();
        if items.is_empty() {
            return;
        }
        // SAFETY: row_new is the leyline row constructor called right after the staff report label.
        let row_new: extern "C" fn(*mut u8, *const u8, usize, *const u8, usize) =
            unsafe { core::mem::transmute(leyline.row_new) };
        // SAFETY: push is the leyline Vec push that takes the staff report row.
        let push: extern "C" fn(usize, *const u8) = unsafe { core::mem::transmute(leyline.push) };
        let mut separator = LeylineRow([0; LEYLINE_ROW_LIMIT]);
        separator.0[..8].copy_from_slice(&4u64.to_le_bytes());
        push(out, separator.0.as_ptr());
        for (i, ext) in items.into_iter().enumerate() {
            if i > 0 && ext.meta["separatorBefore"].as_bool() == Some(true) {
                push(out, separator.0.as_ptr());
            }
            let label = intern_str(entry_label(&ext));
            let target = if ext.target.is_empty() {
                "guild-context"
            } else {
                intern_str(&ext.target)
            };
            let action = callback_for(target, &ext.owner, &ext.id, label, action_value(&ext.meta).as_deref()) as usize;
            let index = {
                let mut actions = LEYLINE_ACTIONS.lock().unwrap_or_else(|e| e.into_inner());
                actions.iter().position(|&known| known == action).unwrap_or_else(|| {
                    actions.push(action);
                    actions.len() - 1
                })
            };
            let id = format!("{LEYLINE_ID_PREFIX}{index}");
            let mut row = LeylineRow([0; LEYLINE_ROW_LIMIT]);
            row_new(row.0.as_mut_ptr(), id.as_ptr(), id.len(), label.as_ptr(), label.len());
            if ext.meta["danger"].as_bool() == Some(true) || ext.meta["color"].as_str() == Some("danger") {
                row.0[leyline.danger] = 2;
            }
            if let (Some(checked), Some(check)) = (ext.meta["checked"].as_bool(), leyline.check) {
                row.0[check] = 1;
                row.0[check + 1] = u8::from(checked);
            }
            push(out, row.0.as_ptr());
        }
    }));
    ret
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn eq_guild_click_x86(closure: *const u8, a1: usize, a2: usize, a3: usize) {
    let ours = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the click closure holds the row id as a SharedString, then the server id.
        let (id, guild) = unsafe {
            (
                read_shared_string(closure)?,
                closure.add(0x18).cast::<u64>().read_unaligned(),
            )
        };
        let index: usize = id.strip_prefix(LEYLINE_ID_PREFIX)?.parse().ok()?;
        let action = *LEYLINE_ACTIONS.lock().unwrap_or_else(|e| e.into_inner()).get(index)?;
        Some((action, guild))
    }));
    if let Ok(Some((action, guild))) = ours {
        record_guild_menu_id(guild);
        *LAST_MENU_CONTEXT.lock().unwrap_or_else(|e| e.into_inner()) = Some(extensions::live_context());
        // SAFETY: action is a leaked RcMenuCallback from callback_for.
        unsafe {
            on_menu_click(
                &raw const (*(action as *const RcMenuCallback)).action,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
            )
        };
        return;
    }
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(*const u8, usize, usize, usize) =
        unsafe { core::mem::transmute(GUILD_CLICK_TRAMP.load(Ordering::Acquire)) };
    original(closure, a1, a2, a3)
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn eq_menu_extend_x86(dst: Rows, src: Rows) {
    eq_transform_menu_extend(dst, src);
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(Rows, Rows) =
        unsafe { core::mem::transmute(MENU_EXTEND_TRAMP.load(Ordering::Acquire)) };
    original(dst, src)
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn eq_menu_from_entries_x86(out: Rows, entries: Rows) -> Rows {
    transform_menu_vec_inner(entries);
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(Rows, Rows) -> Rows =
        unsafe { core::mem::transmute(MENU_TRAMP.load(Ordering::Acquire)) };
    original(out, entries)
}

#[cfg(target_arch = "x86_64")]
pub fn install(image: &Image) -> String {
    let builders = locate_builders_x86(image);
    let rows = builders[0]
        .1
        .clone()
        .and_then(|message| locate_rows_x86(image, message));
    let (grow_one, menu_item_new) = match rows {
        Ok(found) => found,
        Err(err) => return format!("context_menu: {err}"),
    };
    GROW_ONE.store(grow_one, Ordering::Relaxed);
    MENU_ITEM_NEW.store(menu_item_new, Ordering::Relaxed);
    let extend = builders[0]
        .1
        .clone()
        .and_then(|message| locate_extend_x86(image, message));
    let from_entries = builders[3]
        .1
        .clone()
        .and_then(|gdm| locate_from_entries_x86(image, gdm));
    let leyline = builders[4].1.clone().and_then(|guild| locate_leyline_x86(image, guild));
    let guild_click = leyline.clone().and_then(|_| locate_guild_click_x86(image));
    let mut hooked = Vec::new();
    for (label, found, arguments, detour, tramp) in [
        (
            "extend",
            extend,
            2,
            eq_menu_extend_x86 as *const () as usize,
            &MENU_EXTEND_TRAMP,
        ),
        (
            "from_entries",
            from_entries,
            2,
            eq_menu_from_entries_x86 as *const () as usize,
            &MENU_TRAMP,
        ),
        (
            "guild_click",
            guild_click,
            4,
            eq_guild_click_x86 as *const () as usize,
            &GUILD_CLICK_TRAMP,
        ),
    ]
    .into_iter()
    .chain(
        builders
            .into_iter()
            .zip([
                (8, eq_message_menu_x86 as *const () as usize, &CHAT_MSG_MENU_TRAMP),
                (7, eq_user_menu_x86 as *const () as usize, &USER_MENU_TRAMP),
                (4, eq_channel_menu_x86 as *const () as usize, &CHANNEL_MENU_TRAMP),
                (3, eq_gdm_menu_x86 as *const () as usize, &GDM_MENU_TRAMP),
                (5, eq_guild_menu_x86 as *const () as usize, &GUILD_MENU_TRAMP),
            ])
            .map(|((label, found), (arguments, detour, tramp))| (label, found, arguments, detour, tramp)),
    ) {
        let hooked_at = found.and_then(|target| {
            crate::utils::arguments::forwards(image, target, arguments)
                .map_err(|refusal| refusal.describe("builder"))?;
            // SAFETY: target starts the function its anchor names, and the detour forwards every argument it reads.
            let hook = unsafe { Hook::install(target, detour, tramp) }?;
            std::mem::forget(hook);
            Ok(target)
        });
        hooked.push(match hooked_at {
            Ok(at) => format!("{label}={:#x}", at - image.base),
            Err(err) => format!("{label} off: {err}"),
        });
    }
    if let (Ok(found), true) = (leyline, GUILD_CLICK_TRAMP.load(Ordering::Acquire) != 0) {
        let _ = LEYLINE.set(found);
    }
    format!(
        "context_menu: hooked menu builders [{}] (grow={:#x}, item_new={:#x})",
        hooked.join(", "),
        grow_one - image.base,
        menu_item_new - image.base
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Address, Offset, Pins};

    #[test]
    fn classifies_context_menu_targets() {
        let s = |items: &[&str]| items.iter().map(|v| (*v).to_owned()).collect::<Vec<_>>();
        assert_eq!(classify_menu(&s(&["Reply", "Copy Message Link", "Delete Message"])), Some("message"));
        assert_eq!(classify_menu(&s(&["Profile", "Message", "Copy User ID"])), Some("user-context"));
        assert_eq!(classify_menu(&s(&["Mute Channel", "Edit Channel", "Copy Channel ID"])), Some("channel-context"));
        assert_eq!(classify_menu(&s(&["Mute Channel", "Leave Group", "Copy Channel ID"])), Some("gdm-context"));
        assert_eq!(classify_menu(&s(&["Edit Category", "Delete Category", "Copy Category ID"])), Some("channel-category-context"));
        assert_eq!(classify_menu(&s(&["Server Settings", "Mute Server", "Leave Server"])), Some("guild-context"));
        assert_eq!(classify_menu(&s(&["Copy Image", "Save Image", "Copy Image Link"])), Some("image-context"));
        assert_eq!(classify_menu(&s(&["Copy Role ID"])), Some("dev-context"));
        assert_eq!(classify_menu(&s(&["Watch Stream", "Stream Volume"])), Some("stream-context"));
        assert_eq!(classify_menu(&s(&["Upload a File", "Create Poll", "Create Thread"])), Some("channel-attach"));
        assert_eq!(classify_menu(&s(&["Copy Emoji", "Open Emoji Image Link"])), Some("expression-picker"));
        assert_eq!(classify_menu(&s(&["Favorite GIF", "Copy GIF Link"])), Some("gif-picker"));
        assert_eq!(classify_menu(&s(&["Accept Quest", "Claim Reward"])), Some("quests-entry"));
        assert_eq!(classify_menu(&s(&["Play Sound", "Favorite Sound"])), Some("sound-button-context"));
        assert_eq!(classify_menu(&s(&["Toggle Detection", "Remove Game"])), Some("registered-game-overflow-menu"));
        assert_eq!(classify_menu(&s(&["Hide Member List"])), Some("vc-collapsible-ui-toolbar-menu"));
        assert_eq!(classify_menu(&s(&["Online", "Idle", "Do Not Disturb"])), Some("account"));
        assert_eq!(classify_menu(&s(&["Appearance", "Voice & Video", "Log Out"])), Some("user-settings-cog"));
        assert_eq!(classify_menu(&s(&["Cut", "Copy", "Paste"])), Some("textarea-context"));
        assert_eq!(classify_menu(&s(&["Unrelated Option"])), None);
        assert_eq!(classify_menu(&[]), None);

        // Verify all Equicord plugin context-menu targets match at least one classified menu,
        // without bleeding `gdm-context` into `user-context` or `channel-category-context` into `channel-context`.
        for (menu, expected_targets) in [
            ("message", &["message", "message-actions"][..]),
            ("user-context", &["user-context", "user-profile-actions", "user-profile-overflow-menu", "avatar-edit-context"][..]),
            ("channel-context", &["channel-context", "channel-mention-context", "thread-context", "forum-tag"][..]),
            ("gdm-context", &["gdm-context", "channel-context"][..]),
            ("channel-category-context", &["channel-category-context", "channel-context"][..]),
            ("guild-context", &["guild-context", "guild-header-popout", "folder-context"][..]),
            ("image-context", &["image-context", "attachment-context", "attachment-link-context"][..]),
            ("dev-context", &["dev-context", "role-context", "guild-settings-role-context"][..]),
            ("stream-context", &["stream-context"][..]),
            ("channel-attach", &["channel-attach"][..]),
            ("expression-picker", &["expression-picker", "forum-tag"][..]),
            ("gif-picker", &["gif-picker"][..]),
            ("quests-entry", &["quests-entry"][..]),
            ("sound-button-context", &["sound-button-context"][..]),
            ("registered-game-overflow-menu", &["registered-game-overflow-menu"][..]),
            ("vc-collapsible-ui-toolbar-menu", &["vc-collapsible-ui-toolbar-menu"][..]),
            ("account", &["account"][..]),
            ("user-settings-cog", &["user-settings-cog"][..]),
            ("textarea-context", &["textarea-context"][..]),
        ] {
            for &entry_target in expected_targets {
                assert!(target_matches_menu(menu, entry_target), "{menu} should match {entry_target}");
            }
        }
        assert!(!target_matches_menu("user-context", "gdm-context"));
        assert!(!target_matches_menu("channel-context", "gdm-context"));
        assert!(!target_matches_menu("channel-context", "channel-category-context"));

        // Verify deduplication by (owner, id) and (owner, label) across aliased targets.
        let mk = |owner: &str, target: &str, id: &str, label: &str| extensions::ExtensionEntry {
            slot: "context_menu".to_owned(),
            target: target.to_owned(),
            id: id.to_owned(),
            owner: owner.to_owned(),
            meta: serde_json::json!({ "label": label }),
            hidden: false,
        };
        let picked = select_menu_entries(
            vec![
                mk("ReviewDB", "user-context", "vc-rdb-user-reviews", "View Reviews"),
                mk("ReviewDB", "user-profile-actions", "vc-rdb-user-reviews", "View Reviews"),
                mk("ReviewDB", "user-profile-overflow-menu", "vc-rdb-alt-id", "view reviews"),
                mk("OtherPlugin", "user-context", "vc-rdb-user-reviews", "View Reviews"),
            ],
            "user-context",
            MAX_INJECTED_ITEMS,
        );
        assert_eq!(picked.len(), 2);
        assert_eq!(picked[0].owner, "ReviewDB");
        assert_eq!(picked[1].owner, "OtherPlugin");
    }

    #[test]
    fn locates_the_x86_menu_builders() {
        for (variable, arguments) in [("EQUICORD_TEST_PE", [8, 7, 4, 3, 5]), ("EQUICORD_TEST_ELF", [0, 7, 4, 3, 5])] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let builders = locate_builders_x86(&image);
            let mut pins = Pins::open(&image, "context_menu");
            for ((label, found), arguments) in builders.iter().zip(arguments) {
                let target = found.clone().unwrap_or_else(|err| panic!("{variable} {label}: {err}"));
                pins.address(&format!("builders.{label}"), target);
                if arguments != 0 {
                    assert_eq!(
                        crate::utils::arguments::forwards(&image, target, arguments),
                        Ok(()),
                        "{variable} {label}"
                    );
                }
            }
            let message = builders[0].1.clone().unwrap();
            let (grow_one, menu_item_new) =
                locate_rows_x86(&image, message).unwrap_or_else(|err| panic!("{variable}: {err}"));
            pins.address("rows.grow_one", grow_one);
            pins.address("rows.menu_item_new", menu_item_new);
            let extend = locate_extend_x86(&image, message).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let from_entries = locate_from_entries_x86(&image, builders[3].1.clone().unwrap())
                .unwrap_or_else(|err| panic!("{variable}: {err}"));
            pins.address("rows.extend", extend);
            pins.address("rows.from_entries", from_entries);
            for (label, target) in [("extend", extend), ("from_entries", from_entries)] {
                assert_eq!(
                    crate::utils::arguments::forwards(&image, target, 2),
                    Ok(()),
                    "{variable} {label}"
                );
            }
            let leyline = locate_leyline_x86(&image, builders[4].1.clone().unwrap()).ok();
            let guild_click = leyline.and(locate_guild_click_x86(&image).ok());
            if let Some(click) = guild_click {
                assert_eq!(
                    crate::utils::arguments::forwards(&image, click, 4),
                    Ok(()),
                    "{variable} guild_click"
                );
            }
            pins.pin(
                "leyline.row_new",
                leyline.map(|found| Address(found.row_new - image.base)),
            );
            pins.pin("leyline.push", leyline.map(|found| Address(found.push - image.base)));
            pins.pin("leyline.danger_offset", leyline.map(|found| Offset(found.danger)));
            pins.pin(
                "leyline.check_offset",
                leyline.and_then(|found| found.check).map(Offset),
            );
            pins.pin("leyline.guild_click", guild_click.map(|at| Address(at - image.base)));
        }
    }

    #[test]
    fn locates_message_context_menu_hooks() {
        let Some((_memory, image)) = load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let found = locate(&image).expect("context_menu locator should resolve on macOS Mach-O");
        assert!(found.menu_from_entries > image.base, "{found:?}");
        assert!(found.menu_extend.is_some(), "menu_extend missing: {found:?}");
        assert!(found.chat_message_menu.is_some(), "chat_message_menu missing: {found:?}");
        assert!(found.join_menu_groups > image.base, "{found:?}");
        assert!(found.grow_one > image.base, "{found:?}");
        assert!(found.menu_item_new > image.base, "{found:?}");
        assert_ne!(found.menu_from_entries, found.join_menu_groups);
        assert_ne!(found.menu_from_entries, found.grow_one);
        assert_ne!(found.menu_from_entries, found.menu_item_new);

        let cap = locate_entity_capture_arm64(&image);
        assert!(cap.guild_menu.is_some(), "guild context menu capture");
        assert!(cap.channel_menu.is_some(), "channel context menu capture");
        assert!(cap.gdm_menu.is_some(), "gdm context menu capture");
        assert!(cap.user_menu.is_some(), "user context menu capture");
    }
}
