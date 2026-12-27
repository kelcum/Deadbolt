use std::collections::BTreeMap;
use std::ffi::c_void;
use std::ops::ControlFlow;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use iced_x86::Mnemonic;
use serde_json::{Value, json};

use super::locate::{functions_referencing, read_u32, x86_code, x86_entry};
use crate::api::{settings_model, state};
use crate::plugin_api::extensions;
use crate::plugin_api::notifications;
use crate::plugins::natives;
use crate::utils::arm64::{self, Ins};
use crate::utils::flow;
use crate::utils::hook::Hook;
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Op, Target as CallTarget};

const WORKSPACE: &str = "discord_desktop_workspace::workspace::Workspace";
const LINK: &[u8] = b"discord_desktop_workspace::nav::channel_links::<impl discord_desktop_workspace::workspace::Workspace>::open_channel_link::{{closure}}";

static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static SELECT: AtomicUsize = AtomicUsize::new(0);
static PREVIOUS: AtomicU64 = AtomicU64::new(0);
static UPDATE: AtomicUsize = AtomicUsize::new(0);
static OPEN: AtomicUsize = AtomicUsize::new(0);
static FRIENDS_TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static HANDLE: Mutex<[u64; 4]> = Mutex::new([0; 4]);

#[repr(C)]
pub(crate) struct Vtable {
    pub(crate) drop: usize,
    pub(crate) size: usize,
    pub(crate) align: usize,
    pub(crate) call: [*const c_void; 3],
}

// SAFETY: the vtable contains only immutable function pointers and layout data.
unsafe impl Sync for Vtable {}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Target {
    guild: u64,
    channel: u64,
    message: u64,
}

#[derive(Debug)]
struct Found {
    show: usize,
    select: usize,
    open: usize,
    update: usize,
}

fn caller_functions(image: &Image, function: usize) -> Vec<usize> {
    let mut callers: Vec<usize> = image
        .callers(function)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    callers.sort_unstable();
    callers.dedup();
    callers
}

fn locate(image: &Image) -> Result<Found, String> {
    let mut opens: Vec<usize> = Vec::new();
    let mut links = functions_referencing(image, LINK);
    let explicit_mode = links.is_empty();
    if explicit_mode {
        links = functions_referencing(image,b"discord_desktop_workspace::nav::channel_links::<impl discord_desktop_workspace::workspace::Workspace>::open_channel_link_as::{{closure}}");
    }
    for mut function in links {
        while let [caller] = caller_functions(image, function)[..] {
            function = caller;
        }
        if explicit_mode {
            x86_entry(image, function, 9)?;
            for wrapper in caller_functions(image, function) {
                let Some((_, end)) = image.function_bounds(wrapper) else {
                    continue;
                };
                if flow::walk(image, wrapper, end, |ins, state| {
                    if let Op::Call(CallTarget::Direct(target)) = ins.op {
                        return ControlFlow::Break(
                            target == function
                                && state.argument(6) == flow::Value::Constant(0)
                                && state.argument(7) == flow::Value::Argument(6),
                        );
                    }
                    ControlFlow::Continue(())
                }) == Some(true)
                {
                    opens.push(x86_entry(image, wrapper, 8)?);
                }
            }
            continue;
        }
        opens.push(function);
    }
    opens.sort_unstable();
    opens.dedup();
    let [open] = opens[..] else {
        return Err(format!("open_channel_link not unique ({} matches)", opens.len()));
    };
    let file = b"ops/navigation.rs";
    let logged = image.functions_at_column(file, 44);
    let mut selects = image.functions_at_column(file, 26);
    selects.retain(|function| logged.contains(function));
    let [(select, _)] = selects[..] else {
        return Err(format!("navigation select op not unique ({} matches)", selects.len()));
    };
    let mut shows: BTreeMap<usize, usize> = BTreeMap::new();
    for wrapper in caller_functions(image, select) {
        for caller in caller_functions(image, wrapper) {
            *shows.entry(caller).or_default() += 1;
        }
    }
    shows.retain(|_, calls| *calls >= 3);
    let [show] = shows.into_keys().collect::<Vec<_>>()[..] else {
        return Err("show_channel not unique".to_owned());
    };
    Ok(Found {
        show: x86_entry(image, show, 5)?,
        select,
        open: x86_entry(image, open, 8)?,
        update: locate_update(image)?,
    })
}

fn locate_friends(image: &Image, show: usize) -> Result<usize, String> {
    let shared = image.callees(show, Callees::CALLS);
    let mut found = Vec::new();
    for deselect in functions_referencing(image, b"guild_onboarding_selected") {
        for caller in caller_functions(image, deselect) {
            let Some((start, end)) = image.function_bounds(caller) else {
                continue;
            };
            let mut friends = false;
            if flow::walk(image, start, end, |ins, state| {
                let Op::Call(CallTarget::Direct(target)) = ins.op else {
                    return ControlFlow::Continue(());
                };
                if target == deselect {
                    return ControlFlow::Break(
                        matches!(state.argument(0), flow::Value::Returned(Some(client)) if shared.contains(&client)),
                    );
                }
                friends |= state.argument(0) == flow::Value::Argument(0)
                    && state.pointee(state.argument(1)) == flow::Value::Constant(0)
                    && state.argument(2) == flow::Value::Argument(1);
                ControlFlow::Continue(())
            }) == Some(true)
                && friends
            {
                found.push(caller);
            }
        }
    }
    let [friends] = found[..] else {
        return Err(format!("show_friends not unique ({} matches)", found.len()));
    };
    x86_entry(image, friends, 2)
}

fn locate_update(image: &Image) -> Result<usize, String> {
    let mut uses: BTreeMap<usize, usize> = BTreeMap::new();
    for site in image
        .find(WORKSPACE.as_bytes())
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
    {
        let Some((_, end)) = image.function_bounds(site) else {
            continue;
        };
        let reach = if image.arm64 { end } else { end.min(site + 0x100) };
        if let Some(&(_, target)) = image.branches(site, reach, Callees::CALLS).first() {
            *uses.entry(target).or_default() += 1;
        }
    }
    uses.retain(|&target, _| {
        image.function_bounds(target).is_some_and(|(start, end)| {
            if image.arm64 {
                (start..end)
                    .step_by(4)
                    .any(|pc| read_u32(image, pc).is_some_and(|word| matches!(arm64::decode(word, pc), Ins::Ret)))
            } else {
                x86_code(image, start, end)
                    .iter()
                    .any(|ins| ins.mnemonic() == Mnemonic::Ret)
            }
        })
    });
    let mut ranked: Vec<(usize, usize)> = uses.into_iter().map(|(target, count)| (count, target)).collect();
    ranked.sort_unstable_by(|a, b| b.cmp(a));
    match ranked[..] {
        [(_, update)] => Ok(update),
        [(first, update), (second, _), ..] if first >= 2 * second => Ok(update),
        _ => Err("update_entity not clear".to_owned()),
    }
}

pub unsafe fn remember(entity: *const u64, name: *const u8, len: usize, data: *const *const u64) {
    if len != WORKSPACE.len()
        || (data as usize) < 0x10000
        || std::slice::from_raw_parts(name, len) != WORKSPACE.as_bytes()
    {
        return;
    }
    if data.add(1).read() == entity {
        *HANDLE.lock().unwrap_or_else(|err| err.into_inner()) = entity.cast::<[u64; 4]>().read();
    }
}

pub(crate) fn update_entity() -> Option<usize> {
    Some(UPDATE.load(Ordering::Relaxed)).filter(|&update| update != 0)
}

pub(crate) fn workspace_accessory_id() -> u64 {
    HANDLE.lock().unwrap_or_else(|error| error.into_inner())[0]
}

type Show = extern "C-unwind" fn(*mut c_void, u64, u64, u64, *const [u64; 5]);

extern "C-unwind" fn show_detour(workspace: *mut c_void, channel: u64, tag: u64, message: u64, cx: *const [u64; 5]) {
    // SAFETY: Phoenix passes its &mut Context<Workspace>, the app and then the WeakEntity.
    let [_, handle @ ..] = unsafe { cx.read() };
    *HANDLE.lock().unwrap_or_else(|err| err.into_inner()) = handle;
    extensions::record_active_channel(channel);
    // SAFETY: set before the entry is patched.
    let original: Show = unsafe { std::mem::transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    original(workspace, channel, tag, message, cx);
    if extensions::is_snowflake(channel) {
        if tag == 1 && extensions::is_snowflake(message) {
            crate::bridge::dispatch_event(
                "equicord:message-jump",
                json!({ "channelId": channel.to_string(), "messageId": message.to_string() }),
            );
        }
        let guild = crate::api::state::channel_guild_id(channel).filter(|&guild| extensions::is_snowflake(guild));
        crate::bridge::dispatch_event(
            "equicord:channel-select",
            json!({ "channelId": channel.to_string(), "guildId": guild.map(|guild| guild.to_string()) }),
        );
    }
}

type ShowFriends = extern "C-unwind" fn(*mut c_void, *mut c_void);

extern "C-unwind" fn friends_detour(workspace: *mut c_void, cx: *mut c_void) {
    // SAFETY: set before the entry is patched.
    let original: ShowFriends = unsafe { std::mem::transmute(FRIENDS_TRAMPOLINE.load(Ordering::Acquire)) };
    original(workspace, cx);
    crate::bridge::dispatch_event("equicord:friends-open", json!({}));
}

fn install_friends(image: &Image, show: usize) -> String {
    let target = match locate_friends(image, show) {
        Ok(target) => target,
        Err(err) => return format!("no friends page, {err}"),
    };
    // SAFETY: the target starts Workspace::show_friends, which takes the workspace and its context like the detour.
    if let Err(err) = unsafe { Hook::install(target, friends_detour as *const () as usize, &FRIENDS_TRAMPOLINE) } {
        return format!("no friends page, hook failed: {err}");
    }
    natives::register("openFriends", |_| {
        Ok(Value::Bool(notifications::run_on_app(|app| {
            update_workspace(app, |workspace, cx| friends_detour(workspace, cx))
        })))
    });
    format!("friends page at {:#x}", target - image.base)
}

type Update = extern "C-unwind" fn(*mut c_void, *const [u64; 4], *const u8, usize, *mut c_void, *const Vtable);

// Phoenix panics when the entity is leased already, so call it from the top of the main thread.
pub(crate) fn update<F: FnMut(*mut c_void, *mut c_void)>(app: *mut c_void, handle: [u64; 4], name: &str, run: F) {
    unsafe extern "C-unwind" fn call<F: FnMut(*mut c_void, *mut c_void)>(
        data: *mut ([u64; 4], F),
        entity: *mut c_void,
        _vtable: *const c_void,
        app: *mut c_void,
    ) {
        // SAFETY: update() keeps its closure alive for the call and nothing else holds it.
        let ([id, counts, low, high], run) = unsafe { &mut *data };
        let mut cx = [app as u64, *id, *counts, *low, *high];
        run(entity, cx.as_mut_ptr().cast());
    }
    let vtable = Vtable {
        drop: 0,
        size: size_of::<([u64; 4], F)>(),
        align: align_of::<([u64; 4], F)>(),
        call: [call::<F> as *const c_void; 3],
    };
    let mut data = (handle, run);
    // SAFETY: the type-erased App::update_entity takes the app, the entity, its type name and a boxed closure's data
    // and vtable. Phoenix handed out this handle, and the closure is only borrowed for the call.
    let update: Update = unsafe { std::mem::transmute(UPDATE.load(Ordering::Relaxed)) };
    update(app, &handle, name.as_ptr(), name.len(), (&raw mut data).cast(), &vtable);
}

pub(crate) fn update_workspace(app: *mut c_void, run: impl FnMut(*mut c_void, *mut c_void)) {
    let handle = *HANDLE.lock().unwrap_or_else(|err| err.into_inner());
    if handle[0] == 0 {
        return crate::log("open_channel: Phoenix has no workspace yet");
    }
    update(app, handle, WORKSPACE, run);
}

fn open(app: *mut c_void, target: Target) {
    let Target {
        guild,
        channel,
        message,
    } = target;
    update_workspace(app, |workspace, cx| {
        // SAFETY: Phoenix's own open_channel_link, called with the workspace leased to this closure and its context.
        let open: extern "C-unwind" fn(*mut c_void, u64, u64, u64, u64, u64, u64, *mut c_void) =
            unsafe { std::mem::transmute(OPEN.load(Ordering::Relaxed)) };
        open(
            workspace,
            (guild != 0) as u64,
            guild,
            channel,
            (message != 0) as u64,
            message,
            0,
            cx,
        );
    });
}

pub(crate) fn open_dm(channel: u64) {
    notifications::run_on_app(move |app| {
        open(
            app,
            Target {
                guild: 0,
                channel,
                message: 0,
            },
        )
    });
}

fn parse(args: &Value) -> Result<Target, String> {
    let id = |index: usize| match &args[index] {
        Value::Null => Ok(0),
        value => value
            .as_str()
            .and_then(|id| id.parse().ok())
            .filter(|&id| extensions::is_snowflake(id))
            .ok_or_else(|| format!("openChannel: argument {} is not a Discord id", index + 1)),
    };
    let (channel, guild, message) = (id(0)?, id(1)?, id(2)?);
    if channel == 0 {
        return Err("openChannel: argument 1 is not a Discord id".to_owned());
    }
    Ok(Target {
        guild,
        channel,
        message,
    })
}

fn selection_target(image: &Image, select: usize) -> Result<usize, String> {
    crate::utils::arguments::forwards(image, select, 6).map_err(|err| err.describe("select channel"))?;
    let mut modes = [false; 3];
    for caller in caller_functions(image, select) {
        let Some((_, end)) = image.function_bounds(caller) else {
            continue;
        };
        flow::walk::<()>(image, caller, end, |ins, state| {
            if let Op::Call(CallTarget::Direct(target)) | Op::Jump(CallTarget::Direct(target)) = ins.op
                && target == select
                && state.argument(1) == flow::Value::Argument(1)
                && let flow::Value::Constant(mode @ 0..=2) = state.argument(4)
                && (mode == 0 || state.argument(5) == flow::Value::Argument(2))
            {
                modes[mode as usize] = true;
            }
            ControlFlow::Continue(())
        });
    }
    if !modes.into_iter().all(|found| found) {
        return Err(format!("unknown channel selection arguments {modes:?}"));
    }
    Ok(select)
}

fn opening_message(mode: &str, acked: u64, latest: u64, minutes: u64, now: u64) -> Option<u64> {
    match mode {
        "saved" | "unread" => {
            let timestamp = 1_420_070_400_000 + (acked >> 22);
            if acked > 0 && acked < latest && (minutes == 0 || now.saturating_sub(timestamp) <= minutes * 60_000) {
                return Some(acked);
            }
        }
        "bottom" | "savedLatest" => {}
        _ => return None,
    }
    Some(latest)
}

extern "C-unwind" fn select_detour(context: usize, channel: u64, a: usize, b: usize, tag: u64, message: u64) -> usize {
    type Select = extern "C-unwind" fn(usize, u64, usize, usize, u64, u64) -> usize;
    // SAFETY: selection_target checks the selection wrappers and all six arguments.
    let original: Select = unsafe { std::mem::transmute(SELECT.load(Ordering::Acquire)) };
    if !extensions::is_snowflake(channel) || PREVIOUS.swap(channel, Ordering::Relaxed) == channel {
        return original(context, channel, a, b, tag, message);
    }
    // SAFETY: select and the folder handlers take the same client as their first argument.
    unsafe { super::better_folders::select_channel(context as *mut c_void, channel) };
    if tag == 0
        && settings_model::get_or("plugins.BetterBackreading.enabled", false)
        && let Some((acked, latest)) = state::channel_message_bounds(channel)
    {
        let mode = settings_model::value("plugins.BetterBackreading.channelOpenScrollMode");
        let minutes = settings_model::value("plugins.BetterBackreading.maximumLastReadAge")
            .and_then(|v| v.as_str()?.parse::<u64>().ok())
            .filter(|m| *m <= 5_256_000)
            .unwrap_or(10080);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        if let Some(target) = opening_message(
            mode.as_ref().and_then(Value::as_str).unwrap_or("saved"),
            acked,
            latest,
            minutes,
            now,
        ) && extensions::is_snowflake(target)
        {
            return original(context, channel, a, b, 1, target);
        }
    }
    original(context, channel, a, b, tag, message)
}

pub fn install(image: &Image) -> String {
    let found = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("open_channel: {err}"),
    };
    super::better_folders::prepare_selection(image, found.show);
    if let Err(err) = selection_target(image, found.select).and_then(|target| {
        // SAFETY: select_detour forwards the checked navigation arguments.
        unsafe { Hook::install(target, select_detour as *const () as usize, &SELECT) }.map(|_| ())
    }) {
        crate::log(&format!("open_channel: {err}"));
    }
    UPDATE.store(found.update, Ordering::Relaxed);
    OPEN.store(found.open, Ordering::Relaxed);
    // SAFETY: the target starts Workspace::show_channel and the detour forwards every argument it takes.
    match unsafe { Hook::install(found.show, show_detour as *const () as usize, &TRAMPOLINE) } {
        Ok(_) => {
            natives::register("openChannel", |args| {
                let target = parse(args)?;
                Ok(Value::Bool(notifications::run_on_app(move |app| open(app, target))))
            });
            format!(
                "open_channel: hooked at {:#x}, {}",
                found.show - image.base,
                install_friends(image, found.show)
            )
        }
        Err(err) => format!("open_channel: hook failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Target, opening_message, selection_target};

    #[test]
    fn locates_the_navigation() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let found = super::locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let folders = crate::patches::better_folders::locate_better_folders(&image).expect(variable);
            assert!(
                crate::patches::better_folders::check_client(&image, found.show, folders.collapse_all_guild_folders),
                "{variable}"
            );
            let mut pins = crate::utils::pins::Pins::open(&image, "open_channel");
            pins.address("show_channel", found.show);
            pins.address(
                "select_channel",
                selection_target(&image, found.select).expect(variable),
            );
            pins.address("open_channel_link", found.open);
            pins.address("update_entity", found.update);
            let friends = super::locate_friends(&image, found.show).unwrap_or_else(|err| panic!("{variable}: {err}"));
            pins.address("show_friends", friends);
        }
    }

    #[test]
    fn opening_modes_respect_unread_age_and_leave_default_navigation_alone() {
        let ack = 1_000_000 << 22;
        let latest = ack + 1;
        let now = 1_420_071_400_000 + 60_000;
        for mode in ["saved", "unread"] {
            assert_eq!(opening_message(mode, ack, latest, 1, now), Some(ack));
            assert_eq!(opening_message(mode, ack, latest, 1, now + 1), Some(latest));
            assert_eq!(opening_message(mode, ack, latest, 0, now + 1), Some(ack));
            assert_eq!(opening_message(mode, 0, latest, 0, now), Some(latest));
            assert_eq!(opening_message(mode, latest, ack, 0, now), Some(ack));
        }
        for mode in ["savedLatest", "bottom"] {
            assert_eq!(opening_message(mode, ack, latest, 0, now), Some(latest));
        }
        assert_eq!(opening_message("default", ack, latest, 0, now), None);
    }

    #[test]
    fn ids_are_checked_before_anything_runs() {
        assert_eq!(
            super::parse(&json!(["848339671629299742", null, "848339671629299743"])),
            Ok(Target {
                guild: 0,
                channel: 848339671629299742,
                message: 848339671629299743,
            })
        );
        assert_eq!(
            super::parse(&json!([null])),
            Err("openChannel: argument 1 is not a Discord id".to_owned())
        );
        assert_eq!(
            super::parse(&json!(["848339671629299742", "general"])),
            Err("openChannel: argument 2 is not a Discord id".to_owned())
        );
    }
}
