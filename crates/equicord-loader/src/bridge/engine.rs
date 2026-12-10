use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use rquickjs::context::EvalOptions;
use rquickjs::{CatchResultExt, Context, Ctx, Function, Object, Persistent, Runtime, Value as JsValue};
use serde_json::{json, Value};

use super::{Source, Task};
use crate::api::chrome::{self, Bar};
use crate::api::gateway::{self, Verdict};
use crate::api::message_render::{self, Rendered};
use crate::api::profiles::{self, Surface};
use crate::api::settings_model::{Choice, Choices, Literal, Setting};
use crate::api::{channel_list, guild_badges};
use crate::api::{
    chat_bar, context_menu, keybinds, message_popover, notifications, plugin_ui, rest, settings_model, stores,
};
use crate::patches::declared;
use crate::plugins::{self, Plugin};
use crate::utils::files;
use crate::utils::image::Image;
use crate::{home, log};

const PRELUDE: &str = include_str!("prelude.js");
const TASK_LIMIT: Duration = Duration::from_secs(2);
// How long past a time limit the jobs still queued keep being run.
const FLUSH_LIMIT: Duration = Duration::from_millis(50);
const MEMORY_LIMIT: usize = 256 << 20;
const STACK_LIMIT: usize = 1 << 20;
// A plugin that keeps hitting the time limit is stopped.
const MAX_STRIKES: u32 = 3;
const OWN_TIME: Duration = Duration::from_millis(50);
const MAX_EXCUSED: u32 = 10;

type Subscriptions = HashMap<(Kind, String), (u64, Vec<String>)>;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Before,
    After,
}

impl Kind {
    fn from_js(kind: &str) -> Option<Kind> {
        match kind {
            "before" => Some(Kind::Before),
            "after" => Some(Kind::After),
            _ => None,
        }
    }
}

#[derive(Default)]
struct Shared {
    owner: gateway::Owner,
    deadline: Cell<Option<Instant>>,
    interrupted: Cell<bool>,
    next_timer: Cell<u32>,
    next_request: Cell<u32>,
    timers: RefCell<BTreeMap<(Instant, u32), String>>,
    subscriptions: RefCell<Subscriptions>,
    settings: RefCell<HashMap<String, Value>>,
    renderers: RefCell<HashSet<String>>,
    profile_renderers: RefCell<HashSet<String>>,
    member_renderers: RefCell<HashSet<String>>,
    badgers: RefCell<HashSet<String>>,
    channel_renderers: RefCell<HashSet<String>>,
}

struct Loaded {
    plugin: &'static Plugin,
    context: Context,
    bridge: Persistent<Object<'static>>,
    running: bool,
    strikes: u32,
    excused: u32,
}

pub struct Engine {
    // Declared before the runtime so the persistent values drop first.
    loaded: Vec<Loaded>,
    shared: Rc<Shared>,
    runtime: Runtime,
}

fn leak(text: &str) -> &'static str {
    Box::leak(text.to_owned().into_boxed_str())
}

fn literal(value: &Value) -> Option<Literal> {
    match value {
        Value::Bool(value) => Some(Literal::Bool(*value)),
        Value::Number(value) => value.as_f64().map(Literal::Number),
        Value::String(value) => Some(Literal::Text(leak(value))),
        Value::Null | Value::Array(_) | Value::Object(_) => Some(Literal::Json(Box::leak(Box::new(value.clone())))),
    }
}

fn settings(name: &str, defined: &Value) -> &'static [Setting] {
    let mut out = Vec::new();
    for def in defined.as_array().into_iter().flatten() {
        let (Some(key), Some(default)) = (def["key"].as_str(), literal(&def["default"])) else {
            log(&format!("{name}: setting {} has no usable default", def["key"]));
            continue;
        };
        let kind = match plugin_ui::kind(def) {
            Ok(kind) => kind,
            Err(err) => {
                log(&format!("{name}: setting {key} has an {err}"));
                continue;
            }
        };
        let default = match kind {
            settings_model::Kind::Custom => Literal::Json(Box::leak(Box::new(def["default"].clone()))),
            _ => default,
        };
        let list: Vec<Choice> = def["choices"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|choice| {
                Some(Choice {
                    label: leak(choice["label"].as_str()?),
                    value: literal(&choice["value"])?,
                })
            })
            .collect();
        let choices = match (list.is_empty(), def["marks"] == true) {
            (true, _) => Choices::Free,
            (false, true) => Choices::Marks(Vec::leak(list)),
            (false, false) => Choices::Options(Vec::leak(list)),
        };
        out.push(Setting {
            key: leak(&plugins::setting_key(name, key)),
            label: leak(def["title"].as_str().unwrap_or(key)),
            description: leak(def["description"].as_str().unwrap_or("")),
            default,
            choices,
            restart_needed: def["restartNeeded"] == true,
            hidden: def["hidden"] == true,
            requires: None,
            kind,
            placeholder: leak(def["placeholder"].as_str().unwrap_or("")),
            validated: def["validated"] == true,
        });
    }
    Vec::leak(out)
}

// Whether a plugin may read or store this value under this key. A key the
// plugin has not declared, or not yet, takes any scalar.
fn fits(owner: &str, key: &str, value: &Value) -> bool {
    let declared = plugins::named(owner).and_then(|plugin| plugin.settings.iter().find(|setting| setting.key == key));
    match (declared, value) {
        (Some(setting), _) => setting.accepts(value),
        (None, Value::Bool(_) | Value::Number(_)) => true,
        (None, Value::String(text)) => text.len() <= settings_model::TEXT_LIMIT,
        (None, Value::Null | Value::Array(_) | Value::Object(_)) => false,
    }
}

fn storage_path(name: &str) -> PathBuf {
    home().join("plugins-data").join(format!("{name}.json"))
}

fn unsubscribe(shared: &Shared, name: &str, kind: Kind, event: &str) {
    let key = (kind, event.to_owned());
    let mut subscriptions = shared.subscriptions.borrow_mut();
    if let Some((id, names)) = subscriptions.get_mut(&key) {
        names.retain(|other| other != name);
        if names.is_empty() {
            gateway::remove(*id);
            subscriptions.remove(&key);
        }
    }
}

fn add_timer(shared: &Shared, name: &str, id: u32, wait: f64) {
    let wait = Duration::from_millis(wait.clamp(0.0, 1e10) as u64);
    shared
        .timers
        .borrow_mut()
        .insert((Instant::now() + wait, id), name.to_owned());
}

fn settle(plugin: String, id: u32) -> impl FnOnce(Result<rest::Response, rest::RestError>) + Send + 'static {
    move |result| {
        let json = match result {
            Ok(response) => json!({ "status": response.status, "headers": response.headers, "text": response.text }),
            Err(error) => json!({ "error": error.to_string() }),
        };
        super::send(Task::Settled {
            plugin,
            id,
            json: json.to_string(),
        });
    }
}

fn host<'js>(ctx: &Ctx<'js>, shared: &Rc<Shared>, name: &str) -> rquickjs::Result<Object<'js>> {
    let host = Object::new(ctx.clone())?;
    macro_rules! set {
        ($key:literal, $function:expr) => {
            host.set($key, Function::new(ctx.clone(), $function)?)?
        };
    }
    let owner = name.to_owned();
    set!("log", move |level: String, message: String| {
        log(&format!(
            "{owner}: {}{message}",
            if level == "info" {
                String::new()
            } else {
                format!("{level}: ")
            }
        ));
    });
    let owner = name.to_owned();
    set!("getSetting", move |key: String| {
        let key = plugins::setting_key(&owner, &key);
        settings_model::value(&key)
            .filter(|value| fits(&owner, &key, value))
            .map(|value| value.to_string())
    });
    let owner = name.to_owned();
    set!("setSetting", move |key: String, json: String| {
        let Ok(value) = serde_json::from_str(&json) else {
            return false;
        };
        let key = plugins::setting_key(&owner, &key);
        if !fits(&owner, &key, &value) {
            return false;
        }
        settings_model::put(&key, value);
        true
    });
    let (owner, state) = (name.to_owned(), shared.clone());
    set!("defineSettings", move |json: String| {
        let defined = serde_json::from_str(&json).unwrap_or_default();
        state.settings.borrow_mut().insert(owner.clone(), defined);
    });
    let owner = name.to_owned();
    set!("settingFlags", move |json: String| {
        plugin_ui::set_flags(&owner, &serde_json::from_str(&json).unwrap_or_default());
    });
    let owner = name.to_owned();
    set!("settingError", move |key: String, error: Option<String>| {
        plugin_ui::set_error(&plugins::setting_key(&owner, &key), error);
    });
    let owner = name.to_owned();
    set!("openModal", move |json: String| {
        let spec = serde_json::from_str(&json).unwrap_or_default();
        match plugin_ui::open(&owner, &spec) {
            Ok(id) => json!({ "value": id }),
            Err(error) => json!({ "error": error }),
        }
        .to_string()
    });
    let owner = name.to_owned();
    set!("updateModal", move |id: u32, json: String| {
        plugin_ui::update(&owner, id, &serde_json::from_str(&json).unwrap_or_default()).err()
    });
    let owner = name.to_owned();
    set!("closeModal", move |id: u32| plugin_ui::close(&owner, id));
    let (owner, state) = (name.to_owned(), shared.clone());
    set!("subscribe", move |kind: String, event: String| {
        let Some(kind) = Kind::from_js(&kind) else {
            log(&format!("{owner}: unknown gateway kind {kind}"));
            return;
        };
        let mut subscriptions = state.subscriptions.borrow_mut();
        let entry = subscriptions.entry((kind, event.clone())).or_insert_with(|| {
            let id = match kind {
                Kind::Before => gateway::before(state.owner, &event, super::ask),
                Kind::After => gateway::after(state.owner, &event, |event, data| {
                    super::send_after(event, data);
                }),
            };
            (id, Vec::new())
        });
        entry.1.push(owner.clone());
    });
    let (owner, state) = (name.to_owned(), shared.clone());
    set!("unsubscribe", move |kind: String, event: String| {
        if let Some(kind) = Kind::from_js(&kind) {
            unsubscribe(&state, &owner, kind, &event);
        }
    });
    let (owner, state) = (name.to_owned(), shared.clone());
    set!("setTimer", move |wait: f64| {
        let id = state.next_timer.get() + 1;
        state.next_timer.set(id);
        add_timer(&state, &owner, id, wait);
        id
    });
    let (owner, state) = (name.to_owned(), shared.clone());
    set!("restartTimer", move |id: u32, wait: f64| {
        add_timer(&state, &owner, id, wait);
    });
    let (owner, state) = (name.to_owned(), shared.clone());
    set!("clearTimer", move |id: u32| {
        state
            .timers
            .borrow_mut()
            .retain(|(_, other), name| *other != id || *name != owner);
    });
    let owner = name.to_owned();
    set!("readStorage", move || std::fs::read_to_string(storage_path(&owner))
        .ok());
    let owner = name.to_owned();
    set!("writeStorage", move |json: String| {
        if let Err(err) = files::replace(&storage_path(&owner), json) {
            log(&format!("{owner}: storage could not be saved: {err}"));
        }
    });
    let state = shared.clone();
    set!("requestId", move || {
        let id = state.next_request.get() + 1;
        state.next_request.set(id);
        id
    });
    let owner = name.to_owned();
    set!("request", move |id: u32, json: String| {
        rest::send(&json, settle(owner.clone(), id));
    });
    let owner = name.to_owned();
    set!("fetch", move |id: u32, json: String| {
        let request: Value = serde_json::from_str(&json).unwrap_or_default();
        match request["body"].as_str() {
            Some(body) => rest::external_raw(&request, body.as_bytes().to_vec(), settle(owner.clone(), id)),
            None => rest::external(&request, settle(owner.clone(), id)),
        }
    });
    set!("getUser", |id: String| {
        let id = discord_types::shared::ids::UserId::new(id.parse().ok()?);
        #[cfg(windows)]
        if let Some(user) = crate::api::users::get(id) {
            return Some(user.to_string());
        }
        let user = stores::user(id)?;
        Some(json!({ "id": user["id"], "username": user["username"], "globalName": user["global_name"], "avatar": user["avatar"] }).to_string())
    });
    set!("dispatch", |event: String, data: String| gateway::dispatch_local(
        &event, &data
    )
    .err());
    set!("queryStore", |method: String, args: String| {
        let args: Vec<Value> = serde_json::from_str(&args).unwrap_or_default();
        match stores::query(&method, &args) {
            Ok(value) => json!({ "value": value }),
            Err(error) => json!({ "error": error }),
        }
        .to_string()
    });
    let owner = name.to_owned();
    set!("addMenuItem", move |menu: String, spec: String| {
        let added = context_menu::Menu::parse(&menu)
            .ok_or_else(|| format!("unknown menu {menu}"))
            .and_then(|menu| {
                let spec = serde_json::from_str(&spec).map_err(|err| err.to_string())?;
                context_menu::add(&owner, menu, &spec)
            });
        match added {
            Ok(ids) => json!({ "value": ids }),
            Err(error) => json!({ "error": error }),
        }
        .to_string()
    });
    let owner = name.to_owned();
    set!("removeMenuItem", move |id: u32| context_menu::remove(&owner, id));
    let owner = name.to_owned();
    set!("provideMenu", move |menu: String, on: bool| {
        context_menu::Menu::parse(&menu)
            .map(|menu| context_menu::provide(&owner, menu, on))
            .ok_or_else(|| format!("unknown menu {menu}"))
            .err()
    });
    let owner = name.to_owned();
    set!("answerMenu", move |serial: f64, rows: String| {
        let answered = serde_json::from_str(&rows)
            .map_err(|err| err.to_string())
            .and_then(|rows| context_menu::answer(&owner, serial as usize, &rows));
        match answered {
            Ok(ids) => json!({ "value": ids }),
            Err(error) => json!({ "error": error }),
        }
        .to_string()
    });
    let owner = name.to_owned();
    set!("addChatBarButton", move |icon: String, tooltip: String| {
        match chat_bar::add(&owner, &icon, &tooltip) {
            Ok(id) => json!({ "value": id }),
            Err(error) => json!({ "error": error }),
        }
        .to_string()
    });
    let owner = name.to_owned();
    set!("setChatBarActive", move |id: u32, active: bool| chat_bar::set_active(
        &owner, id, active
    ));
    let owner = name.to_owned();
    set!("removeChatBarButton", move |id: u32| chat_bar::remove(&owner, id));
    let owner = name.to_owned();
    set!("addPopoverButton", move |icon: String, label: String| {
        match message_popover::add(&owner, &icon, &label) {
            Ok(id) => json!({ "value": id }),
            Err(error) => json!({ "error": error }),
        }
        .to_string()
    });
    let owner = name.to_owned();
    set!("removePopoverButton", move |id: u32| message_popover::remove(
        &owner, id
    ));
    let owner = name.to_owned();
    set!("addChromeItem", move |bar: String,
                                icon: Option<String>,
                                text: Option<String>,
                                tooltip: String| {
        let added = Bar::parse(&bar)
            .ok_or_else(|| format!("unknown bar {bar}"))
            .and_then(|bar| chrome::add(&owner, bar, icon.as_deref(), text.as_deref(), &tooltip));
        match added {
            Ok(id) => json!({ "value": id }),
            Err(error) => json!({ "error": error }),
        }
        .to_string()
    });
    let owner = name.to_owned();
    set!("setChromeActive", move |id: u32, active: bool| chrome::set_active(
        &owner, id, active
    ));
    let owner = name.to_owned();
    set!("removeChromeItem", move |id: u32| chrome::remove(&owner, id));
    let (owner, state) = (name.to_owned(), shared.clone());
    set!("badges", move |badges: bool| {
        let mut badgers = state.badgers.borrow_mut();
        if badges {
            badgers.insert(owner.clone());
        } else {
            badgers.remove(&owner);
        }
        guild_badges::set_renderers(badgers.len());
    });
    set!("rebadge", |guild: Option<String>| {
        match guild.map(|guild| guild.parse()) {
            Some(Ok(guild)) => guild_badges::refresh(Some(guild)),
            Some(Err(_)) => {}
            None => guild_badges::refresh(None),
        }
    });
    let (owner, state) = (name.to_owned(), shared.clone());
    set!("channelRenders", move |renders: bool| {
        let mut renderers = state.channel_renderers.borrow_mut();
        if renders {
            renderers.insert(owner.clone());
        } else {
            renderers.remove(&owner);
        }
        channel_list::set_renderers(renderers.len());
    });
    set!("rerenderChannels", |channel: Option<String>| {
        match channel.map(|channel| channel.parse()) {
            Some(Ok(channel)) => channel_list::refresh(Some(channel)),
            Some(Err(_)) => {}
            None => channel_list::refresh(None),
        }
    });
    let owner = name.to_owned();
    set!("addKeybind", move |keys: String, prevent: bool| {
        match keybinds::add(&owner, &keys, prevent) {
            Ok(id) => json!({ "value": id }),
            Err(error) => json!({ "error": error }),
        }
        .to_string()
    });
    let owner = name.to_owned();
    set!("removeKeybind", move |id: u32| keybinds::remove(&owner, id));
    set!("keyModifiers", || {
        let held = keybinds::modifiers();
        json!({ "ctrl": held.ctrl, "alt": held.alt, "shift": held.shift, "meta": held.meta }).to_string()
    });
    set!("showNotification", |title: String,
                              body: String,
                              icon: Option<String>| {
        match notifications::show_desktop(&title, &body, icon) {
            Ok(id) => json!({ "value": id }),
            Err(error) => json!({ "error": error }),
        }
        .to_string()
    });
    let (owner, state) = (name.to_owned(), shared.clone());
    set!("renders", move |renders: bool| {
        let mut renderers = state.renderers.borrow_mut();
        if renders {
            renderers.insert(owner.clone());
        } else {
            renderers.remove(&owner);
        }
        message_render::set_renderers(renderers.len());
    });
    let (owner, state) = (name.to_owned(), shared.clone());
    set!("profileRenders", move |surface: String, renders: bool| {
        let (surface, renderers) = match surface.as_str() {
            "profile" => (Surface::Profile, &state.profile_renderers),
            "member" => (Surface::Member, &state.member_renderers),
            _ => return,
        };
        let mut renderers = renderers.borrow_mut();
        if renders {
            renderers.insert(owner.clone());
        } else {
            renderers.remove(&owner);
        }
        profiles::set_renderers(surface, renderers.len());
        if surface == Surface::Member {
            channel_list::set_member_renderers(renderers.len());
        }
    });
    set!("rerenderProfiles", |user: Option<String>| {
        match user.map(|user| user.parse()) {
            Some(Ok(user)) => profiles::refresh(Some(user)),
            Some(Err(_)) => return,
            None => profiles::refresh(None),
        }
        channel_list::refresh(None);
    });
    set!("rerender", |message: Option<String>| {
        match message.map(|message| message.parse()) {
            Some(Ok(message)) => message_render::refresh(Some(message)),
            Some(Err(_)) => {}
            None => message_render::refresh(None),
        }
    });
    set!("natives", plugins::natives::names);
    set!("callNative", |name: String, args: String| {
        let args = serde_json::from_str(&args).unwrap_or_default();
        match plugins::natives::call(&name, &args) {
            Ok(value) => json!({ "value": value }),
            Err(error) => json!({ "error": error }),
        }
        .to_string()
    });
    set!("action", |name: String, args: String| {
        let args: Value = serde_json::from_str(&args).unwrap_or_default();
        #[cfg(windows)]
        let result = crate::api::actions::call(&name, &args);
        #[cfg(not(windows))]
        let result: Result<Value, String> = {
            drop(args);
            Err(format!("{name} is not available on this platform"))
        };
        match result {
            Ok(value) => json!({ "value": value }),
            Err(error) => json!({ "error": error }),
        }
        .to_string()
    });
    let owner = name.to_owned();
    set!("actionLater", move |id: u32, name: String, args: String| {
        let args: Value = serde_json::from_str(&args).unwrap_or_default();
        let plugin = owner.clone();
        let done = move |result: Result<Value, String>| {
            let json = match result {
                Ok(value) => json!({ "value": value }),
                Err(error) => json!({ "error": error }),
            };
            super::send(Task::Settled {
                plugin,
                id,
                json: json.to_string(),
            });
        };
        #[cfg(windows)]
        crate::api::actions::call_async(&name, &args, done);
        #[cfg(not(windows))]
        {
            drop(args);
            done(Err(format!("{name} is not available on this platform")));
        }
    });
    Ok(host)
}

impl Drop for Engine {
    fn drop(&mut self) {
        for (id, _) in self.shared.subscriptions.borrow().values() {
            gateway::remove(*id);
        }
    }
}

impl Engine {
    pub fn new() -> Result<Engine, String> {
        let runtime = Runtime::new().map_err(|err| err.to_string())?;
        runtime.set_memory_limit(MEMORY_LIMIT);
        runtime.set_max_stack_size(STACK_LIMIT);
        let shared = Rc::new(Shared::default());
        let state = shared.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || {
            let late = state.deadline.get().is_some_and(|deadline| Instant::now() > deadline);
            if late {
                state.interrupted.set(true);
            }
            late
        })));
        runtime.set_host_promise_rejection_tracker(Some(Box::new(|ctx, _, reason, handled| {
            if handled {
                return;
            }
            let name = ctx
                .globals()
                .get::<_, Object>("equicord")
                .and_then(|equicord| equicord.get::<_, String>("name"))
                .unwrap_or_default();
            let reason = reason
                .as_exception()
                .and_then(|exception| exception.message())
                .or_else(|| reason.as_string().and_then(|text| text.to_string().ok()))
                .unwrap_or_else(|| "unknown error".to_owned());
            log(&format!("{name}: unhandled rejection: {reason}"));
        })));
        Ok(Engine {
            loaded: Vec::new(),
            shared,
            runtime,
        })
    }

    pub fn load(&mut self, source: Source) {
        let name = source.name.clone();
        if let Err(err) = self.try_load(source) {
            self.release(&name);
            plugins::unregister(&name);
            log(&format!("{name}: failed to load: {err}"));
        }
    }

    fn try_load(&mut self, source: Source) -> Result<(), String> {
        let context = Context::full(&self.runtime).map_err(|err| err.to_string())?;
        let deadline = self.arm(TASK_LIMIT);
        let bridge = context.with(|ctx| {
            let run = || -> rquickjs::Result<(bool, Persistent<Object<'static>>)> {
                let setup: Function = ctx.eval(PRELUDE)?;
                let manifest = ctx.json_parse(source.manifest.to_string())?;
                let bridge: Object = setup.call((host(&ctx, &self.shared, &source.name)?, manifest))?;
                let mut options = EvalOptions::default();
                options.filename = Some(format!("{}.js", source.name));
                ctx.eval_with_options::<(), _>(source.code.as_str(), options)?;
                let ready = bridge.get::<_, Function>("ready")?.call(())?;
                Ok((ready, Persistent::save(&ctx, bridge)))
            };
            run().catch(&ctx).map_err(|err| err.to_string())
        });
        self.drain(&context, deadline);
        self.disarm();
        let (ready, bridge) = bridge?;
        if self.shared.interrupted.get() {
            return Err("the work it queued while loading took too long".to_owned());
        }
        if !ready {
            return Err("it never called definePlugin".to_owned());
        }

        let defined = self
            .shared
            .settings
            .borrow_mut()
            .remove(&source.name)
            .unwrap_or_default();
        let plugin: &'static Plugin = Box::leak(Box::new(Plugin {
            name: leak(&source.name),
            description: leak(source.manifest["description"].as_str().unwrap_or("")),
            authors: source.authors,
            tags: source.tags,
            restart_needed: false,
            required: source.required,
            enabled_by_default: source.enabled,
            userplugin: source.userplugin,
            settings: settings(&source.name, &defined),
        }));
        plugins::register(plugin);
        self.loaded.push(Loaded {
            plugin,
            context,
            bridge,
            running: false,
            strikes: 0,
            excused: 0,
        });
        self.sync(self.loaded.len() - 1);
        Ok(())
    }

    fn arm(&self, limit: Duration) -> Instant {
        let deadline = Instant::now() + limit;
        self.shared.interrupted.set(false);
        self.shared.deadline.set(Some(deadline));
        deadline
    }

    fn disarm(&self) {
        self.shared.deadline.set(None);
    }

    // Runs the queued promise jobs under the armed time limit. A job that throws
    // does not stop the rest. Past the limit a job runs until an interrupt check
    // lands in it, short ones finish. The run goes on a moment past the limit to
    // get through the jobs still waiting.
    // TODO: jobs still queued after that, such as ones that queue themselves
    // again, run in the next call and count against its plugin. All plugins
    // share one runtime and so one job queue.
    fn drain(&self, context: &Context, deadline: Instant) {
        context.with(|ctx| while ctx.drain_jobs().is_err() && Instant::now() < deadline + FLUSH_LIMIT {});
    }

    // Runs one bridge function, then whatever promise jobs it queued. The jobs
    // share the function's time limit, and running past it in either is a strike.
    fn call<T>(
        &mut self,
        index: usize,
        limit: Duration,
        run: impl for<'js> FnOnce(&Ctx<'js>, &Object<'js>) -> rquickjs::Result<T>,
    ) -> Option<T> {
        let began = Instant::now();
        let deadline = self.arm(limit);
        let loaded = &self.loaded[index];
        let result = loaded.context.with(|ctx| {
            let run = || run(&ctx, &loaded.bridge.clone().restore(&ctx)?);
            run().catch(&ctx).map_err(|err| err.to_string())
        });
        let stopped = self.shared.interrupted.get();
        self.drain(&loaded.context, deadline);
        let interrupted = self.shared.interrupted.get();
        self.disarm();
        let loaded = &mut self.loaded[index];
        if interrupted && began.elapsed() < OWN_TIME {
            loaded.excused += 1;
            if loaded.excused == 1 {
                log(&format!(
                    "{}: interrupted before it had run for {} ms, the event's time was used up, so this is no strike",
                    loaded.plugin.name,
                    OWN_TIME.as_millis()
                ));
            }
            if loaded.excused == MAX_EXCUSED {
                loaded.strikes = MAX_STRIKES;
                log(&format!(
                    "{}: stopped until the next restart, it was interrupted {MAX_EXCUSED} times in a row",
                    loaded.plugin.name
                ));
                self.stop(index);
            }
        } else if interrupted {
            loaded.strikes += 1;
            log(&format!("{}: took too long and was interrupted", loaded.plugin.name));
            if loaded.strikes == MAX_STRIKES {
                log(&format!("{}: stopped until the next restart", loaded.plugin.name));
                self.stop(index);
            }
        } else {
            loaded.excused = 0;
        }
        match result {
            Ok(value) => Some(value),
            Err(err) => {
                if !stopped {
                    log(&format!("{}: {err}", self.loaded[index].plugin.name));
                }
                None
            }
        }
    }

    fn release(&self, name: &str) {
        let keys: Vec<_> = self.shared.subscriptions.borrow().keys().cloned().collect();
        for (kind, event) in keys {
            unsubscribe(&self.shared, name, kind, &event);
        }
        self.shared.timers.borrow_mut().retain(|_, owner| owner != name);
        context_menu::release(name);
        plugin_ui::release(name);
        chat_bar::release(name);
        keybinds::release(name);
        message_popover::release(name);
        chrome::release(name);
        let mut renderers = self.shared.renderers.borrow_mut();
        if renderers.remove(name) {
            message_render::set_renderers(renderers.len());
        }
        for (surface, renderers) in [
            (Surface::Profile, &self.shared.profile_renderers),
            (Surface::Member, &self.shared.member_renderers),
        ] {
            let mut renderers = renderers.borrow_mut();
            if renderers.remove(name) {
                profiles::set_renderers(surface, renderers.len());
                if surface == Surface::Member {
                    channel_list::set_member_renderers(renderers.len());
                }
            }
        }
        let mut badgers = self.shared.badgers.borrow_mut();
        if badgers.remove(name) {
            guild_badges::set_renderers(badgers.len());
        }
        let mut renderers = self.shared.channel_renderers.borrow_mut();
        if renderers.remove(name) {
            channel_list::set_renderers(renderers.len());
        }
    }

    fn stop(&mut self, index: usize) {
        self.loaded[index].running = false;
        self.call(index, TASK_LIMIT, |_, bridge| {
            bridge.get::<_, Function>("stop")?.call::<_, ()>(())
        });
        self.release(self.loaded[index].plugin.name);
    }

    fn sync(&mut self, index: usize) {
        let loaded = &self.loaded[index];
        declared::toggle(loaded.plugin.name, loaded.plugin.enabled());
        let wanted = loaded.plugin.enabled() && loaded.strikes < MAX_STRIKES;
        if wanted == loaded.running {
            return;
        }
        if !wanted {
            return self.stop(index);
        }
        self.loaded[index].running = true;
        let started = self.call(index, TASK_LIMIT, |_, bridge| {
            bridge.get::<_, Function>("start")?.call::<_, ()>(())
        });
        if started.is_none() && self.loaded[index].running {
            self.stop(index);
        }
    }

    fn running(&self, name: &str) -> Option<usize> {
        self.loaded
            .iter()
            .position(|loaded| loaded.plugin.name == name && loaded.running)
    }

    fn listeners(&self, kind: Kind, event: &str) -> Vec<usize> {
        let subscriptions = self.shared.subscriptions.borrow();
        let listed = |event: &str| subscriptions.get(&(kind, event.to_owned())).map(|(_, names)| names);
        self.loaded
            .iter()
            .enumerate()
            .filter(|(_, loaded)| {
                loaded.running
                    && [event, "*"]
                        .into_iter()
                        .filter_map(listed)
                        .flatten()
                        .any(|name| name == loaded.plugin.name)
            })
            .map(|(index, _)| index)
            .collect()
    }

    fn before(&mut self, event: &str, data: String, deadline: Instant) -> Verdict {
        let open = self
            .listeners(Kind::Before, event)
            .into_iter()
            .map(|index| (index, deadline.saturating_duration_since(Instant::now())))
            .take_while(|(_, left)| !left.is_zero());
        gateway::chain(open, data, |(index, left), data| {
            self.call(index, left, |_, bridge| {
                let value: JsValue = bridge.get::<_, Function>("before")?.call((event, data))?;
                if value.as_bool() == Some(false) {
                    return Ok(Verdict::Drop);
                }
                match value.as_string() {
                    Some(text) => Ok(Verdict::Replace(text.to_string()?)),
                    None => Ok(Verdict::Pass),
                }
            })
            .unwrap_or(Verdict::Pass)
        })
    }

    pub fn handle(&mut self, task: Task) {
        match task {
            Task::Before {
                event,
                data,
                deadline,
                reply,
            } => {
                if Instant::now() < deadline {
                    let verdict = self.before(&event, data, deadline);
                    let _ = reply.try_send(verdict);
                }
            }
            Task::After { event, data } => {
                for index in self.listeners(Kind::After, &event) {
                    self.call(index, TASK_LIMIT, |_, bridge| {
                        bridge
                            .get::<_, Function>("after")?
                            .call::<_, ()>((event.as_str(), data.as_str()))
                    });
                }
            }
            Task::Alive => {}
            Task::Setting(key) => {
                for index in 0..self.loaded.len() {
                    let plugin = self.loaded[index].plugin;
                    if key == plugin.key() {
                        self.sync(index);
                    } else if let Some(setting) = plugin.settings.iter().find(|setting| setting.key == key) {
                        let name = setting.key.rsplit('.').next().unwrap_or_default();
                        let running = self.loaded[index].running;
                        self.call(index, TASK_LIMIT, |_, bridge| {
                            bridge
                                .get::<_, Function>("settingChanged")?
                                .call::<_, ()>((name, running))
                        });
                    }
                }
            }
            Task::Reload { name, source } => {
                let native = |name: &str| {
                    plugins::named(name).is_some() && !self.loaded.iter().any(|loaded| loaded.plugin.name == name)
                };
                if native(&name) {
                    return log(&format!("plugins: {name} is the name of a native plugin"));
                }
                if let Some(index) = self.loaded.iter().position(|loaded| loaded.plugin.name == name) {
                    if self.loaded[index].running {
                        self.stop(index);
                    }
                    self.release(&name);
                    self.loaded.remove(index);
                    plugins::unregister(&name);
                }
                if let Some(host) = Image::host() {
                    let patches = source.as_ref().map_or(&[][..], |source| &source.patches[..]);
                    let enabled = source.as_ref().is_some_and(Source::is_enabled);
                    if let Some(status) = declared::load(&host, &name, patches, enabled) {
                        log(&status);
                    }
                }
                match source {
                    Some(source) => {
                        self.load(source);
                        log(&format!("plugins: reloaded {name}"));
                    }
                    None => log(&format!("plugins: unloaded {name}")),
                }
            }
            Task::Render {
                shown,
                generation,
                stamp,
            } => {
                let context = message_render::context(&shown).to_string();
                let mut rendered = Rendered::default();
                for index in 0..self.loaded.len() {
                    let name = self.loaded[index].plugin.name;
                    if !self.loaded[index].running || !self.shared.renderers.borrow().contains(name) {
                        continue;
                    }
                    let answer = self.call(index, TASK_LIMIT, |_, bridge| {
                        bridge
                            .get::<_, Function>("render")?
                            .call::<_, Option<String>>((context.as_str(),))
                    });
                    if let Some(answer) = answer.flatten().and_then(|json| serde_json::from_str(&json).ok()) {
                        message_render::parse(name, shown.message, &answer, &mut rendered);
                    }
                }
                message_render::answer(shown.message, generation, stamp, rendered);
            }
            Task::Profile { shown, generation } => {
                let context = profiles::context(&shown).to_string();
                let mut rendered = profiles::Rendered::default();
                let shared = self.shared.clone();
                let renderers = match shown.surface {
                    Surface::Profile => &shared.profile_renderers,
                    Surface::Member => &shared.member_renderers,
                };
                for index in 0..self.loaded.len() {
                    let name = self.loaded[index].plugin.name;
                    if !self.loaded[index].running || !renderers.borrow().contains(name) {
                        continue;
                    }
                    let answer = self.call(index, TASK_LIMIT, |_, bridge| {
                        bridge
                            .get::<_, Function>("renderProfile")?
                            .call::<_, Option<String>>((context.as_str(),))
                    });
                    if let Some(answer) = answer.flatten().and_then(|json| serde_json::from_str(&json).ok()) {
                        profiles::parse(name, &shown, &answer, &mut rendered);
                    }
                }
                profiles::answer(shown, generation, rendered);
            }
            Task::ProfileClick(click) => {
                if let Some(index) = self.running(&click.plugin) {
                    self.call(index, TASK_LIMIT, |_, bridge| {
                        bridge.get::<_, Function>("profileClick")?.call::<_, ()>((
                            click.surface.name(),
                            click.user.to_string(),
                            click.key.as_str(),
                        ))
                    });
                }
            }
            Task::Badge { guild, generation } => {
                let (context, known) = guild_badges::context(guild);
                let context = context.to_string();
                let mut badge = None;
                for index in 0..self.loaded.len() {
                    let name = self.loaded[index].plugin.name;
                    if badge.is_some() || !self.loaded[index].running || !self.shared.badgers.borrow().contains(name) {
                        continue;
                    }
                    let found = self.call(index, TASK_LIMIT, |_, bridge| {
                        bridge
                            .get::<_, Function>("badge")?
                            .call::<_, Option<String>>((context.as_str(),))
                    });
                    badge = found
                        .flatten()
                        .and_then(|json| serde_json::from_str(&json).ok())
                        .and_then(|found| guild_badges::parse(&found));
                }
                guild_badges::answer(guild, generation, badge, known);
            }
            Task::Channel { channel, generation } => {
                let (context, known) = channel_list::context(channel);
                let json = context.to_string();
                let mut rendered = channel_list::Rendered::default();
                for index in 0..self.loaded.len() {
                    let name = self.loaded[index].plugin.name;
                    if !self.loaded[index].running || !self.shared.channel_renderers.borrow().contains(name) {
                        continue;
                    }
                    let answer = self.call(index, TASK_LIMIT, |_, bridge| {
                        bridge
                            .get::<_, Function>("renderChannel")?
                            .call::<_, Option<String>>((json.as_str(),))
                    });
                    if let Some(answer) = answer.flatten().and_then(|json| serde_json::from_str(&json).ok()) {
                        channel_list::parse(&answer, &mut rendered);
                    }
                }
                if let Some(user) = channel_list::recipient(&context) {
                    let shown = profiles::Shown {
                        surface: Surface::Member,
                        user,
                        guild: 0,
                    };
                    let member = profiles::context(&shown).to_string();
                    let mut decorated = profiles::Rendered::default();
                    for index in 0..self.loaded.len() {
                        let name = self.loaded[index].plugin.name;
                        if !self.loaded[index].running || !self.shared.member_renderers.borrow().contains(name) {
                            continue;
                        }
                        let answer = self.call(index, TASK_LIMIT, |_, bridge| {
                            bridge
                                .get::<_, Function>("renderProfile")?
                                .call::<_, Option<String>>((member.as_str(),))
                        });
                        if let Some(answer) = answer.flatten().and_then(|json| serde_json::from_str(&json).ok()) {
                            profiles::parse(name, &shown, &answer, &mut decorated);
                        }
                    }
                    rendered
                        .decorations
                        .extend(decorated.decorations.into_iter().map(|text| channel_list::Decoration {
                            text,
                            color: None,
                            tooltip: None,
                        }));
                }
                channel_list::answer(channel, generation, rendered, known);
            }
            Task::Click(click) => {
                if let Some(index) = self.running(&click.plugin) {
                    self.call(index, TASK_LIMIT, |_, bridge| {
                        bridge
                            .get::<_, Function>("click")?
                            .call::<_, ()>((click.message.to_string(), click.key.as_str()))
                    });
                }
            }
            Task::Ui(ask) => {
                let json = ask.json().to_string();
                if let Some(index) = self.loaded.iter().position(|loaded| loaded.plugin.name == ask.plugin()) {
                    self.call(index, TASK_LIMIT, |_, bridge| {
                        bridge.get::<_, Function>("ui")?.call::<_, ()>((json.as_str(),))
                    });
                }
            }
            Task::Settled { plugin, id, json } => {
                if let Some(index) = self.running(&plugin) {
                    self.call(index, TASK_LIMIT, |_, bridge| {
                        bridge.get::<_, Function>("settled")?.call::<_, ()>((id, json.as_str()))
                    });
                }
            }
        }
    }

    pub fn run(&mut self, tasks: &Receiver<Task>) {
        loop {
            let now = Instant::now();
            let due: Vec<_> = {
                let mut timers = self.shared.timers.borrow_mut();
                let later = timers.split_off(&(now, u32::MAX));
                std::mem::replace(&mut *timers, later).into_iter().collect()
            };
            for ((_, id), name) in due {
                if let Some(index) = self.running(&name) {
                    self.call(index, TASK_LIMIT, |_, bridge| {
                        bridge.get::<_, Function>("timer")?.call::<_, ()>((id,))
                    });
                }
            }
            let next = self.shared.timers.borrow().keys().next().map(|(at, _)| *at);
            let task = match next {
                Some(at) => tasks.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => tasks.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match task {
                Ok(task) => {
                    if matches!(task, Task::After { .. }) {
                        super::after_taken();
                    }
                    self.handle(task);
                    super::task_done();
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}
