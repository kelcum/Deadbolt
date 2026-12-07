use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use rquickjs::context::EvalOptions;
use rquickjs::{CatchResultExt, Context, Ctx, Function, Object, Persistent, Runtime, Value as JsValue};
use serde_json::{json, Value};

use super::{Source, Task};
use crate::api::gateway::{self, Verdict};
use crate::api::settings_model::{Choice, Choices, Literal, Setting};
use crate::api::{rest, settings_model};
use crate::patches::declared;
use crate::plugins::{self, Plugin};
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

type Subscriptions = HashMap<(String, String), (u64, Vec<String>)>;

type Subscriptions = HashMap<(String, String), (u64, Vec<String>)>;

type Subscriptions = HashMap<(String, String), (u64, Vec<String>)>;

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
        _ => None,
    }
}

fn settings(name: &str, defined: &Value) -> &'static [Setting] {
    let mut out = Vec::new();
    for def in defined.as_array().into_iter().flatten() {
        let (Some(key), Some(default)) = (def["key"].as_str(), literal(&def["default"])) else {
            log(&format!("{name}: setting {} has no usable default", def["key"]));
            continue;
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
            key: leak(&format!("plugins.{name}.{key}")),
            label: leak(def["label"].as_str().unwrap_or(key)),
            description: leak(def["description"].as_str().unwrap_or("")),
            default,
            choices,
            restart_needed: def["restartNeeded"] == true,
            hidden: def["hidden"] == true,
            requires: None,
        });
    }
    Vec::leak(out)
}

// Whether a plugin may read or store this value under this key. A key the
// plugin has not declared, or not yet, takes any scalar.
fn fits(owner: &str, key: &str, value: &Value) -> bool {
    let declared = plugins::all()
        .into_iter()
        .find(|plugin| plugin.name == owner)
        .and_then(|plugin| plugin.settings.iter().find(|setting| setting.key == key));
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

fn unsubscribe(shared: &Shared, name: &str, kind: &str, event: &str) {
    let key = (kind.to_owned(), event.to_owned());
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

fn settle(plugin: String, id: u32) -> impl FnOnce(Result<rest::Response, String>) + Send + 'static {
    move |result| {
        let json = match result {
            Ok(response) => json!({ "status": response.status, "headers": response.headers, "text": response.text }),
            Err(error) => json!({ "error": error }),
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
    let owner = name.to_owned();
    host.set(
        "log",
        Function::new(ctx.clone(), move |level: String, message: String| {
            log(&format!(
                "{owner}: {}{message}",
                if level == "info" {
                    String::new()
                } else {
                    format!("{level}: ")
                }
            ));
        })?,
    )?;
    let owner = name.to_owned();
    host.set(
        "getSetting",
        Function::new(ctx.clone(), move |key: String| {
            let key = format!("plugins.{owner}.{key}");
            settings_model::value(&key)
                .filter(|value| fits(&owner, &key, value))
                .map(|value| value.to_string())
        })?,
    )?;
    let owner = name.to_owned();
    host.set(
        "setSetting",
        Function::new(ctx.clone(), move |key: String, json: String| {
            let Ok(value) = serde_json::from_str(&json) else {
                return false;
            };
            let key = format!("plugins.{owner}.{key}");
            if !fits(&owner, &key, &value) {
                return false;
            }
            settings_model::put(&key, value);
            true
        })?,
    )?;
    let (owner, state) = (name.to_owned(), shared.clone());
    host.set(
        "defineSettings",
        Function::new(ctx.clone(), move |json: String| {
            let defined = serde_json::from_str(&json).unwrap_or_default();
            state.settings.borrow_mut().insert(owner.clone(), defined);
        })?,
    )?;
    let (owner, state) = (name.to_owned(), shared.clone());
    host.set(
        "subscribe",
        Function::new(ctx.clone(), move |kind: String, event: String| {
            let mut subscriptions = state.subscriptions.borrow_mut();
            let entry = subscriptions.entry((kind.clone(), event.clone())).or_insert_with(|| {
                let id = if kind == "before" {
                    gateway::before(state.owner, &event, super::ask)
                } else {
                    gateway::after(state.owner, &event, |event, data| {
                        super::send_after(event, data);
                    })
                };
                (id, Vec::new())
            });
            entry.1.push(owner.clone());
        })?,
    )?;
    let (owner, state) = (name.to_owned(), shared.clone());
    host.set(
        "unsubscribe",
        Function::new(ctx.clone(), move |kind: String, event: String| {
            unsubscribe(&state, &owner, &kind, &event);
        })?,
    )?;
    let (owner, state) = (name.to_owned(), shared.clone());
    host.set(
        "setTimer",
        Function::new(ctx.clone(), move |wait: f64| {
            let id = state.next_timer.get() + 1;
            state.next_timer.set(id);
            add_timer(&state, &owner, id, wait);
            id
        })?,
    )?;
    let (owner, state) = (name.to_owned(), shared.clone());
    host.set(
        "restartTimer",
        Function::new(ctx.clone(), move |id: u32, wait: f64| {
            add_timer(&state, &owner, id, wait);
        })?,
    )?;
    let (owner, state) = (name.to_owned(), shared.clone());
    host.set(
        "clearTimer",
        Function::new(ctx.clone(), move |id: u32| {
            state
                .timers
                .borrow_mut()
                .retain(|(_, other), name| *other != id || *name != owner);
        })?,
    )?;
    let owner = name.to_owned();
    host.set(
        "readStorage",
        Function::new(ctx.clone(), move || std::fs::read_to_string(storage_path(&owner)).ok())?,
    )?;
    let owner = name.to_owned();
    host.set(
        "writeStorage",
        Function::new(ctx.clone(), move |json: String| {
            let path = storage_path(&owner);
            let tmp = path.with_extension("json.tmp");
            let written = std::fs::create_dir_all(home().join("plugins-data"))
                .and_then(|()| std::fs::write(&tmp, json))
                .and_then(|()| std::fs::rename(&tmp, &path));
            if let Err(err) = written {
                log(&format!("{owner}: storage could not be saved: {err}"));
            }
        })?,
    )?;
    let state = shared.clone();
    host.set(
        "requestId",
        Function::new(ctx.clone(), move || {
            let id = state.next_request.get() + 1;
            state.next_request.set(id);
            id
        })?,
    )?;
    let owner = name.to_owned();
    host.set(
        "request",
        Function::new(ctx.clone(), move |id: u32, json: String| {
            rest::send(&json, settle(owner.clone(), id));
        })?,
    )?;
    let owner = name.to_owned();
    host.set(
        "fetch",
        Function::new(ctx.clone(), move |id: u32, json: String| {
            let request: Value = serde_json::from_str(&json).unwrap_or_default();
            match request["body"].as_str() {
                Some(body) => rest::external_raw(&request, body.as_bytes().to_vec(), settle(owner.clone(), id)),
                None => rest::external(&request, settle(owner.clone(), id)),
            }
        })?,
    )?;
    host.set(
        "getUser",
        Function::new(ctx.clone(), |id: String| {
            #[cfg(windows)]
            return id
                .parse()
                .ok()
                .and_then(crate::api::users::get)
                .map(|user| user.to_string());
            #[cfg(not(windows))]
            return {
                let _ = id;
                None::<String>
            };
        })?,
    )?;
    host.set("natives", Function::new(ctx.clone(), plugins::natives::names)?)?;
    host.set(
        "callNative",
        Function::new(ctx.clone(), |name: String, args: String| {
            let args = serde_json::from_str(&args).unwrap_or_default();
            match plugins::natives::call(&name, &args) {
                Ok(value) => json!({ "value": value }),
                Err(error) => json!({ "error": error }),
            }
            .to_string()
        })?,
    )?;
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
            unsubscribe(&self.shared, name, &kind, &event);
        }
        self.shared.timers.borrow_mut().retain(|_, owner| owner != name);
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

    fn listeners(&self, kind: &str, event: &str) -> Vec<usize> {
        let subscriptions = self.shared.subscriptions.borrow();
        let listed = |event: &str| {
            subscriptions
                .get(&(kind.to_owned(), event.to_owned()))
                .map(|(_, names)| names)
        };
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
        let mut data = data;
        let mut changed = false;
        for index in self.listeners("before", event) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let result = self.call(index, left, |_, bridge| {
                let value: JsValue = bridge.get::<_, Function>("before")?.call((event, data.as_str()))?;
                if value.as_bool() == Some(false) {
                    return Ok(Verdict::Drop);
                }
                match value.as_string() {
                    Some(text) => Ok(Verdict::Replace(text.to_string()?)),
                    None => Ok(Verdict::Pass),
                }
            });
            match result {
                Some(Verdict::Drop) => return Verdict::Drop,
                Some(Verdict::Replace(next)) => {
                    data = next;
                    changed = true;
                }
                Some(Verdict::Pass) | None => {}
            }
        }
        if changed {
            Verdict::Replace(data)
        } else {
            Verdict::Pass
        }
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
                for index in self.listeners("after", &event) {
                    self.call(index, TASK_LIMIT, |_, bridge| {
                        bridge
                            .get::<_, Function>("after")?
                            .call::<_, ()>((event.as_str(), data.as_str()))
                    });
                }
            }
            Task::Setting(key) => {
                for index in 0..self.loaded.len() {
                    let plugin = self.loaded[index].plugin;
                    if key == plugin.key() {
                        self.sync(index);
                    } else if let Some(setting) = plugin.settings.iter().find(|setting| setting.key == key) {
                        let name = setting.key.rsplit('.').next().unwrap_or_default();
                        if self.loaded[index].running {
                            self.call(index, TASK_LIMIT, |_, bridge| {
                                bridge.get::<_, Function>("settingChanged")?.call::<_, ()>((name,))
                            });
                        }
                    }
                }
            }
            Task::Reload { name, source } => {
                let native = |name: &str| {
                    plugins::all().iter().any(|plugin| plugin.name == name)
                        && !self.loaded.iter().any(|loaded| loaded.plugin.name == name)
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
                    let enabled = source.as_ref().is_some_and(|source| {
                        source.required
                            || settings_model::get_or(&format!("plugins.{}.enabled", source.name), source.enabled)
                    });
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
            Task::Settled { plugin, id, json } => {
                let running = |loaded: &Loaded| loaded.plugin.name == plugin && loaded.running;
                if let Some(index) = self.loaded.iter().position(running) {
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
                if let Some(index) = self
                    .loaded
                    .iter()
                    .position(|loaded| loaded.plugin.name == name && loaded.running)
                {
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
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}
