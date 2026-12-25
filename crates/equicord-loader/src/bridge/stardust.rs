use super::host::{self, Shared};
use super::{Source, Task};
use crate::api::gateway::Verdict;
use crate::patches::declared;
use crate::plugin_api::audio_player;
use crate::plugin_api::settings as settings_api;
use crate::plugins::{self, Plugin};
use crate::utils::image::Image;
use crate::{home, log};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[path = "plugin_settings.rs"]
mod plugin_settings;
#[path = "stardust/trusted.rs"]
mod trusted;

use plugin_settings::{leak, settings};

#[allow(dead_code)]
mod client {
    include!(concat!(env!("STARDUST_DIR"), "/src/worker.rs"));
}
use client::{PendingWorker, Worker};

const PRELUDE: &str = concat!(
    "((__equicordPrelude) => {\n",
    include_str!("stardust/adapter.js"),
    "\n})(\n",
    include_str!(concat!(env!("OUT_DIR"), "/prelude.min.js")),
    "\n);"
);

static WORKER: &[u8] = include_bytes!(env!("STARDUST_WORKER"));

fn executable() -> Result<PathBuf, String> {
    static PATH: Mutex<Option<PathBuf>> = Mutex::new(None);
    let dir = home().join("stardust");
    let mut path = PATH.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(path) = path.as_ref().filter(|path| path.starts_with(&dir) && path.is_file()) {
        return Ok(path.clone());
    }
    let installed =
        install(&dir).map_err(|err| format!("could not install the Stardust worker in {}: {err}", dir.display()))?;
    *path = Some(installed.clone());
    Ok(installed)
}

fn install(dir: &Path) -> std::io::Result<PathBuf> {
    let hash: String = Sha256::digest(WORKER)[..8].iter().map(|b| format!("{b:02x}")).collect();
    let path = dir.join(format!("stardust-worker-{hash}{}", std::env::consts::EXE_SUFFIX));
    let installed = || fs::read(&path).is_ok_and(|bytes| bytes == WORKER);
    if !installed() {
        fs::create_dir_all(dir)?;
        let staged = dir.join(format!("{}.new", std::process::id()));
        fs::write(&staged, WORKER)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&staged, fs::Permissions::from_mode(0o755))?;
        }
        if let Err(err) = fs::rename(&staged, &path) {
            let _ = fs::remove_file(&staged);
            if !installed() {
                return Err(err);
            }
        }
    }
    for entry in fs::read_dir(dir)?.flatten() {
        if entry.path() != path {
            let _ = fs::remove_file(entry.path());
        }
    }
    Ok(path)
}

pub(crate) fn fetch_public(request: Value) -> Result<crate::api::rest::Response, String> {
    trusted::fetch(&executable()?, request)
}

#[derive(Debug)]
enum Error {
    Closed,
    HeapLimit,
    Timeout,
    Script(String),
    Host(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Host(reason) | Self::Script(reason) => f.write_str(reason),
            Self::Closed => f.write_str("worker disconnected"),
            Self::HeapLimit => f.write_str("worker message too large"),
            Self::Timeout => f.write_str("worker timed out"),
        }
    }
}

const TASK_LIMIT: Duration = Duration::from_secs(2);

struct Loaded {
    plugin: &'static Plugin,
    source: Source,
    worker: Option<Worker>,
    running: bool,
    checked: bool,
    settings_loaded: bool,
    cleanup: Option<std::thread::JoinHandle<()>>,
}

impl Loaded {
    fn retire(&mut self, shared: &Arc<Shared>) {
        self.running = false;
        shared
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(self.plugin.name);
        host::release_owner(shared, self.plugin.name);
        let Some(worker) = self.worker.take() else { return };
        if let Ok(handle) = std::thread::Builder::new()
            .name("stardust-cleanup".into())
            .spawn(move || drop(worker))
        {
            self.cleanup = Some(handle);
        }
    }

    fn shutdown(&mut self, shared: &Arc<Shared>) {
        self.running = false;
        shared
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(self.plugin.name);
        if let Some(cleanup) = self.cleanup.take() {
            let _ = cleanup.join();
        }
        if let Some(worker) = self.worker.take()
            && let Err(err) = worker.stop(TASK_LIMIT)
        {
            log(&format!("{}: stop failed: {err}", self.source.name));
        }
        host::release_owner(shared, self.plugin.name);
    }
}

pub struct Engine {
    executable: PathBuf,
    loaded: Vec<Loaded>,
    shared: Arc<Shared>,
}

impl Engine {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            executable: executable()?,
            loaded: Vec::new(),
            shared: Arc::new(Shared::default()),
        })
    }

    pub fn active_count(&self) -> usize {
        self.loaded.iter().filter(|p| p.running && p.worker.is_some()).count()
    }

    pub fn load_all(&mut self, sources: Vec<Source>, mut before: impl FnMut(&Source)) {
        let count = sources.iter().filter(|source| source.enabled()).count();
        let executable = self.executable.clone();
        std::thread::scope(|scope| {
            let (tx, rx) = std::sync::mpsc::sync_channel(0);
            let lanes = count.min(4);
            for lane in 0..lanes {
                let tx = tx.clone();
                let path = &executable;
                let _ = std::thread::Builder::new()
                    .name("stardust-launch".into())
                    .spawn_scoped(scope, move || {
                        for _ in (lane..count).step_by(lanes) {
                            if tx.send(PendingWorker::spawn(path)).is_err() {
                                break;
                            }
                        }
                    });
            }
            drop(tx);
            let mut pending = rx.into_iter();
            for source in sources {
                before(&source);
                self.load_with_pending(source, &mut pending);
            }
        });
        self.run_audio();
    }

    pub fn load(&mut self, source: Source) {
        self.load_with_pending(source, &mut std::iter::empty());
        self.run_audio();
    }

    fn load_with_pending(&mut self, source: Source, pending: &mut impl Iterator<Item = Result<PendingWorker, Error>>) {
        let plugin = Box::leak(Box::new(Plugin {
            name: leak(&source.name),
            description: leak(source.manifest["description"].as_str().unwrap_or("")),
            authors: source.authors,
            tags: source.tags,
            restart_needed: source.manifest["requiresRestart"] == true,
            required: source.required,
            vencord: source.vencord,
            modified: source.modified,
            enabled_by_default: source.enabled,
            userplugin: source.userplugin,
            ..Plugin::DEFAULT
        }));
        plugins::register(plugin);
        self.shared
            .scripted
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(source.name.clone());
        self.loaded.push(Loaded {
            plugin,
            source,
            worker: None,
            running: false,
            checked: false,
            settings_loaded: false,
            cleanup: None,
        });
        self.sync(self.loaded.len() - 1, pending);
    }

    fn materialize(
        &self,
        source: &Source,
        pending: &mut impl Iterator<Item = Result<PendingWorker, Error>>,
    ) -> Result<(Worker, Value), String> {
        let grants = host::grants_for(&source.name, source.userplugin);
        let process = pending.next().unwrap_or_else(|| PendingWorker::spawn(&self.executable));
        let shared = Arc::clone(&self.shared);
        let owner = source.name.clone();
        let rej_owner = source.name.clone();
        let mut worker = process
            .and_then(|mut worker| {
                worker.on_rejection = Some(Box::new(move |reason| {
                    log(&format!("{rej_owner}: unhandled rejection: {reason}"));
                }));
                worker.start_with_host(
                    &source.code,
                    &source.manifest,
                    TASK_LIMIT,
                    PRELUDE,
                    &grants,
                    move |method, args| host::call_json(&shared, &owner, method, args),
                )
            })
            .map_err(|e| e.to_string())?;
        let ready = worker.call("ready", &[], TASK_LIMIT).map_err(|e| e.to_string())?;
        if ready != Value::Bool(true) {
            return Err("it never called definePlugin".to_owned());
        }
        let defined = self
            .shared
            .settings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&source.name)
            .unwrap_or(Value::Array(Vec::new()));
        Ok((worker, defined))
    }

    fn record_definitions(&mut self, index: usize, defined: &Value) {
        let loaded = &mut self.loaded[index];
        if loaded.settings_loaded {
            return;
        }
        loaded.checked = defined
            .as_array()
            .into_iter()
            .flatten()
            .any(|def| def["checked"] == true);
        if defined.as_array().is_some_and(|a| !a.is_empty() && a.len() <= 512) && defined.to_string().len() <= 256 << 10
        {
            let updated: &'static Plugin = Box::leak(Box::new(Plugin {
                settings: settings(&loaded.source.name, defined),
                ..*loaded.plugin
            }));
            plugins::register(updated);
            loaded.plugin = updated;
        }
        loaded.settings_loaded = true;
    }

    fn ensure_live(&mut self, index: usize, pending: &mut impl Iterator<Item = Result<PendingWorker, Error>>) -> bool {
        if self.loaded[index].worker.is_some() {
            return true;
        }
        let name = self.loaded[index].plugin.name;
        match self.materialize(&self.loaded[index].source, pending) {
            Ok((worker, defined)) => {
                self.record_definitions(index, &defined);
                self.loaded[index].worker = Some(worker);
                true
            }
            Err(err) => {
                self.shared
                    .settings
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(name);
                host::release_owner(&self.shared, name);
                log(&format!("{name}: Stardust could not start the plugin: {err}"));
                false
            }
        }
    }

    fn call_worker(&mut self, index: usize, method: &str, args: &[Value], limit: Duration) -> Option<Value> {
        let worker = self.loaded[index].worker.as_mut()?;
        match worker.call(method, args, limit) {
            Ok(value) => Some(value),
            Err(err) => {
                let name = self.loaded[index].plugin.name;
                log(&format!("{name}: Stardust stopped the plugin: {err}"));
                self.loaded[index].retire(&self.shared);
                None
            }
        }
    }

    fn stop(&mut self, index: usize) {
        self.loaded[index].shutdown(&self.shared);
    }

    fn sync(&mut self, index: usize, pending: &mut impl Iterator<Item = Result<PendingWorker, Error>>) {
        let plugin = self.loaded[index].plugin;
        declared::toggle(plugin.name, plugin.enabled());
        let wanted = plugin.enabled();
        if wanted == self.loaded[index].running {
            return;
        }
        if !wanted {
            return self.stop(index);
        }
        if !self.ensure_live(index, pending) {
            return;
        }
        self.loaded[index].running = true;
        self.shared
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(self.loaded[index].plugin.name.to_owned());
        let Some(started) = self.call_worker(index, "begin", &[], TASK_LIMIT) else {
            return;
        };
        if !self.loaded[index].running {
            return;
        }
        if started == Value::Bool(true) {
            crate::components::settings::set_tab(self.loaded[index].plugin.name, true);
        }
        #[cfg(windows)]
        self.refresh_toolbox(index);
    }

    #[cfg(windows)]
    fn refresh_toolbox(&mut self, index: usize) {
        let Some(value) = self.call_worker(index, "toolboxLabels", &[], TASK_LIMIT) else {
            return;
        };
        let loaded = &self.loaded[index];
        if !loaded.running {
            return;
        }
        let labels: std::sync::Arc<[&'static str]> = value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter_map(|label| crate::components::gpui::interned(label).ok())
            .collect();
        let mut toolbox = super::TOOLBOX.lock().unwrap_or_else(|error| error.into_inner());
        if toolbox
            .get(loaded.plugin.name)
            .map_or(&[][..], |actions| &actions.labels[..])
            == &labels[..]
        {
            return;
        }
        if labels.is_empty() {
            toolbox.remove(loaded.plugin.name);
        } else {
            toolbox.insert(
                loaded.plugin.name,
                super::ToolboxActions {
                    owner: loaded.plugin,
                    labels,
                },
            );
        }
        drop(toolbox);
        let _ = crate::plugin_api::notifications::on_app(crate::components::gpui::Gpui::notify_current_view);
    }

    fn listeners(&self, kind: &str, event: &str) -> Vec<usize> {
        let subscriptions = self.shared.subscriptions.lock().unwrap_or_else(|e| e.into_inner());
        let listed = |event: &str| {
            subscriptions
                .get(&(kind.to_owned(), event.to_owned()))
                .map(|(_, names)| names)
        };
        let wildcard = if event.starts_with("equicord:out:") {
            Some("equicord:out:*")
        } else if !event.starts_with("equicord:") {
            Some("*")
        } else {
            None
        };
        self.loaded
            .iter()
            .enumerate()
            .filter(|(_, loaded)| {
                loaded.running
                    && [Some(event), wildcard]
                        .into_iter()
                        .flatten()
                        .filter_map(listed)
                        .flatten()
                        .any(|name| name == loaded.plugin.name)
            })
            .map(|(index, _)| index)
            .collect()
    }

    fn verdict_from(value: Option<Value>) -> Verdict {
        match value {
            Some(Value::Bool(false)) => Verdict::Drop,
            Some(Value::String(text)) => Verdict::Replace(text),
            _ => Verdict::Pass,
        }
    }

    fn before(&mut self, event: &str, mut data: String, deadline: Instant) -> Verdict {
        let mut changed = false;
        let async_allowed = matches!(event, "equicord:send" | "equicord:edit");
        for index in self.listeners("before", event) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let verdict = if async_allowed {
                let owner = self.loaded[index].plugin.name;
                let started = Instant::now();
                let existing = self
                    .shared
                    .timers
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .range((started, 0)..(deadline, 0))
                    .filter_map(|(&key, name)| (name == owner).then_some(key))
                    .collect::<std::collections::BTreeSet<_>>();
                let (sender, replies) = std::sync::mpsc::channel();
                *self.shared.message_replies.lock().unwrap_or_else(|e| e.into_inner()) = Some(sender);
                let first = self.call_worker(
                    index,
                    "startBefore",
                    &[Value::String(event.to_owned()), Value::String(data.clone())],
                    left,
                );
                let verdict = match first {
                    Some(v) if v["done"] == true => Self::verdict_from(v.get("value").cloned()),
                    Some(_) => loop {
                        let timer = self
                            .shared
                            .timers
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .range((started, 0)..)
                            .take_while(|((at, _), _)| *at < deadline)
                            .find_map(|(&key, name)| (name == owner && !existing.contains(&key)).then_some(key));
                        let until = timer.map_or(deadline, |(at, _)| at);
                        let reply = replies.recv_timeout(until.saturating_duration_since(Instant::now()));
                        let left = deadline.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            break Verdict::Pass;
                        }
                        if let Ok(mut reply) = reply
                            && let Some(Task::Settled { id, json, .. }) = reply.0.take()
                        {
                            self.call_worker(index, "settled", &[json!(id), Value::String(json)], left);
                        } else if let Some((at, id)) = timer {
                            self.shared
                                .timers
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .remove(&(at, id));
                            self.call_worker(index, "timer", &[json!(id)], left);
                        } else {
                            break Verdict::Pass;
                        }
                        let left = deadline.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            break Verdict::Pass;
                        }
                        match self.call_worker(index, "pollBefore", &[], left) {
                            Some(v) if v["done"] == true => break Self::verdict_from(v.get("value").cloned()),
                            Some(_) => continue,
                            None => break Verdict::Pass,
                        }
                    },
                    None => Verdict::Pass,
                };
                self.shared
                    .message_replies
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take();
                verdict
            } else {
                let value = self.call_worker(
                    index,
                    "before",
                    &[Value::String(event.to_owned()), Value::String(data.clone())],
                    left,
                );
                Self::verdict_from(value)
            };
            match verdict {
                Verdict::Drop => return Verdict::Drop,
                Verdict::Replace(next) => {
                    data = next;
                    changed = true;
                }
                Verdict::Pass => {}
            }
        }
        if changed { Verdict::Replace(data) } else { Verdict::Pass }
    }

    #[cfg(any(
        all(any(windows, target_os = "linux"), target_arch = "x86_64"),
        all(target_os = "macos", target_arch = "aarch64")
    ))]
    fn deliver_surface_event(
        &mut self,
        surface: &str,
        element: u64,
        event: crate::plugin_api::surface_classes::SurfaceEvent,
        data: &str,
        mut flags: u8,
        deadline: Option<Instant>,
    ) -> u8 {
        let element = element.to_string();
        for (owner, provider) in crate::plugin_api::surface_classes::event_providers(surface, event) {
            let limit = deadline.map_or(TASK_LIMIT, |at| at.saturating_duration_since(Instant::now()));
            if limit.is_zero() {
                break;
            }
            if let Some(index) = self
                .loaded
                .iter()
                .position(|loaded| loaded.running && loaded.plugin.name == owner)
                && let Some(updated) = self.call_worker(
                    index,
                    "surfaceEvent",
                    &[
                        json!(provider),
                        json!(event.property()),
                        json!(event.name()),
                        json!(element),
                        json!(data),
                        json!(flags),
                        json!(deadline.is_some()),
                    ],
                    limit,
                )
                && let Some(bits) = updated.as_u64()
            {
                flags |= bits as u8;
            }
        }
        flags
    }

    fn refresh_surface_providers(&mut self, surface: &str, excluded_owner: Option<&str>, deadline: Option<Instant>) {
        let owners = crate::plugin_api::surface_classes::owners(surface);
        for index in 0..self.loaded.len() {
            let loaded = &self.loaded[index];
            if !loaded.running || Some(loaded.plugin.name) == excluded_owner || !owners.contains(loaded.plugin.name) {
                continue;
            }
            if deadline.is_some_and(|at| Instant::now() >= at) {
                break;
            }
            self.call_worker(index, "refreshSurface", &[json!(surface)], TASK_LIMIT);
        }
    }

    pub fn handle(&mut self, task: Task) {
        match task {
            #[cfg(windows)]
            Task::ToolboxClick { owner, label } => {
                if let Some(index) = self
                    .loaded
                    .iter()
                    .position(|loaded| loaded.running && std::ptr::eq(loaded.plugin, owner) && owner.enabled())
                {
                    self.call_worker(index, "toolboxClick", &[json!(label)], TASK_LIMIT);
                    self.refresh_toolbox(index);
                }
            }
            #[cfg(windows)]
            Task::ToolboxRefresh => {
                for index in 0..self.loaded.len() {
                    if self.loaded[index].running {
                        self.refresh_toolbox(index);
                    }
                }
            }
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
                    self.call_worker(
                        index,
                        "after",
                        &[Value::String(event.clone()), Value::String(data.clone())],
                        TASK_LIMIT,
                    );
                }
            }
            Task::Alive => {}
            #[cfg(any(
                all(any(windows, target_os = "linux"), target_arch = "x86_64"),
                all(target_os = "macos", target_arch = "aarch64")
            ))]
            Task::SurfaceFrame { window, elements } => {
                let owners = crate::plugin_api::surface_classes::ref_owners();
                for index in 0..self.loaded.len() {
                    let loaded = &self.loaded[index];
                    if loaded.running && owners.contains(loaded.plugin.name) {
                        self.call_worker(
                            index,
                            "surfaceFrame",
                            &[json!(window.to_string()), Value::String(elements.clone())],
                            TASK_LIMIT,
                        );
                    }
                }
            }
            #[cfg(any(
                all(any(windows, target_os = "linux"), target_arch = "x86_64"),
                all(target_os = "macos", target_arch = "aarch64")
            ))]
            Task::SurfacePointer {
                surface,
                element,
                event,
                input,
                targets,
                flags,
                deadline,
                reply,
            } => {
                if Instant::now() >= deadline {
                    return;
                }
                let [x, y] = input.position;
                let data = json!({
                    "target": targets.target.map(host::surface_target_json),
                    "relatedTarget": targets.related.map(host::surface_target_json),
                    "clientX": x, "clientY": y, "button": input.button, "buttons": input.buttons, "detail": input.detail,
                    "ctrlKey": input.modifiers & 1 != 0, "altKey": input.modifiers & 2 != 0,
                    "shiftKey": input.modifiers & 4 != 0, "metaKey": input.modifiers & 8 != 0,
                })
                .to_string();
                let flags = self.deliver_surface_event(surface, element, event, &data, flags, Some(deadline));
                let _ = reply.try_send(flags);
            }
            #[cfg(any(
                all(any(windows, target_os = "linux"), target_arch = "x86_64"),
                all(target_os = "macos", target_arch = "aarch64")
            ))]
            Task::SurfaceFocus {
                path,
                event,
                target,
                related,
            } => {
                let data = json!({
                    "focusVisible": target.focus_visible,
                    "target": host::focus_target_json(target),
                    "relatedTarget": related.map(host::focus_target_json),
                })
                .to_string();
                for (element, surface) in path {
                    let flags = self.deliver_surface_event(surface, element, event, &data, 0, None);
                    if flags & crate::plugin_api::surface_classes::STOP_PROPAGATION != 0 {
                        break;
                    }
                }
            }
            Task::RefreshSurface { owner, surface } => {
                self.refresh_surface_providers(&surface, Some(&owner), None);
                crate::plugin_api::surface_classes::redraw();
            }
            #[cfg(any(
                all(any(windows, target_os = "linux"), target_arch = "x86_64"),
                all(target_os = "macos", target_arch = "aarch64")
            ))]
            Task::RenderSurface {
                surface,
                deadline,
                reply,
            } => {
                self.refresh_surface_providers(surface, None, Some(deadline));
                let _ = reply.try_send(());
            }
            Task::Setting(key) => {
                let data = json!(key).to_string();
                for index in self.listeners("after", settings_api::CHANGE_EVENT) {
                    self.call_worker(
                        index,
                        "after",
                        &[
                            Value::String(settings_api::CHANGE_EVENT.to_owned()),
                            Value::String(data.clone()),
                        ],
                        TASK_LIMIT,
                    );
                }
                if let Some((name, _)) = key.strip_prefix("stardust.grants.").and_then(|k| k.split_once('.'))
                    && let Some(index) = self.loaded.iter().position(|loaded| loaded.plugin.name == name)
                    && self.loaded[index].running
                {
                    self.stop(index);
                    self.sync(index, &mut std::iter::empty());
                }
                for index in 0..self.loaded.len() {
                    let plugin = self.loaded[index].plugin;
                    if key == plugin.key() {
                        self.sync(index, &mut std::iter::empty());
                    } else if let Some(setting) = plugin.settings.iter().find(|setting| setting.key == key) {
                        let name = setting.key.rsplit('.').next().unwrap_or_default();
                        if self.loaded[index].running {
                            self.call_worker(index, "settingChanged", &[json!(name)], TASK_LIMIT);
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
                    self.loaded.remove(index).shutdown(&self.shared);
                    plugins::unregister(&name);
                }
                if let Some(host) = Image::host() {
                    let patches = source.as_ref().map_or(&[][..], |source| &source.patches[..]);
                    let enabled = source.as_ref().is_some_and(Source::enabled);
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
            Task::Image {
                plugin,
                id,
                result,
                slot,
            } => {
                drop(slot);
                if let Some(index) = self
                    .loaded
                    .iter()
                    .position(|loaded| loaded.running && loaded.plugin.name == plugin)
                {
                    let args = match result.and_then(crate::plugin_api::images::stardust::encode) {
                        Ok(value) => vec![json!(id), Value::Null, value],
                        Err(err) => vec![json!(id), Value::String(err), Value::Null],
                    };
                    self.call_worker(index, "imageDone", &args, TASK_LIMIT);
                }
            }
            Task::Settled { plugin, id, json } => {
                let is_file = serde_json::from_str::<Value>(&json)
                    .ok()
                    .is_some_and(|v| v["file"] == true);
                let ready = |loaded: &Loaded| loaded.plugin.name == plugin && (loaded.running || is_file);
                if let Some(index) = self.loaded.iter().position(ready) {
                    self.call_worker(index, "settled", &[json!(id), Value::String(json)], TASK_LIMIT);
                }
            }
            Task::CheckSettings {
                plugin,
                check,
                deadline,
                reply,
            } => {
                if Instant::now() > deadline {
                    let _ = reply.try_send(None);
                    return;
                }
                let answer = self
                    .loaded
                    .iter()
                    .position(|loaded| loaded.plugin.name == plugin && (loaded.checked || !loaded.settings_loaded))
                    .and_then(|index| {
                        if !self.ensure_live(index, &mut std::iter::empty()) || !self.loaded[index].checked {
                            return None;
                        }
                        let left = deadline.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            return None;
                        }
                        let value = match &check {
                            Some((key, value)) => {
                                self.call_worker(index, "checkSetting", &[json!(key), json!(value)], left)
                            }
                            None => self.call_worker(index, "settingStates", &[], left),
                        };
                        value.and_then(|v| v.as_str().map(str::to_owned))
                    });
                let _ = reply.try_send(answer);
            }
            Task::RenderUi {
                plugin,
                key,
                deadline,
                reply,
            } => {
                if Instant::now() > deadline {
                    let _ = reply.try_send(None);
                    return;
                }
                let rendered = self
                    .loaded
                    .iter()
                    .position(|loaded| loaded.plugin.name == plugin)
                    .and_then(|index| {
                        if !self.ensure_live(index, &mut std::iter::empty()) {
                            return None;
                        }
                        let left = deadline.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            return None;
                        }
                        self.call_worker(index, "renderUi", &[json!(key)], left)
                            .and_then(|v| v.as_str().map(str::to_owned))
                    });
                let _ = reply.try_send(rendered);
            }
            Task::UiAction {
                plugin,
                key,
                action,
                value,
                reply,
            } => {
                if let Some(index) = self.loaded.iter().position(|loaded| loaded.plugin.name == plugin)
                    && self.ensure_live(index, &mut std::iter::empty())
                {
                    let val = value.map_or(Value::Null, Value::String);
                    self.call_worker(index, "uiAction", &[json!(key), json!(action), val], TASK_LIMIT);
                }
                let _ = reply.try_send(());
            }
            Task::LocalWsEvent { plugin, id, kind, data } => {
                if let Some(index) = self
                    .loaded
                    .iter()
                    .position(|loaded| loaded.running && loaded.plugin.name == plugin)
                {
                    self.call_worker(
                        index,
                        "localWsEvent",
                        &[json!(id as f64), Value::String(kind), Value::String(data)],
                        TASK_LIMIT,
                    );
                }
            }
            Task::AudioEvent { plugin, id, kind, data } => {
                if let Some(index) = self
                    .loaded
                    .iter()
                    .position(|loaded| loaded.running && loaded.plugin.name == plugin)
                {
                    self.call_worker(
                        index,
                        "audioEvent",
                        &[json!(id), json!(kind), Value::String(data)],
                        TASK_LIMIT,
                    );
                }
            }
            Task::Wake => {}
        }
        self.run_audio();
    }

    fn run_audio(&mut self) {
        let waiting = self.shared.audio.lock().unwrap_or_else(|e| e.into_inner()).len();
        for _ in 0..waiting {
            let Some((owner, id, op)) = self.shared.audio.lock().unwrap_or_else(|e| e.into_inner()).pop_front() else {
                break;
            };
            if !self
                .loaded
                .iter()
                .any(|loaded| loaded.running && loaded.plugin.name == owner)
            {
                continue;
            }
            let mut processed = |sound: audio_player::Sound| {
                if self.listeners("before", audio_player::PROCESS).is_empty() {
                    return sound;
                }
                let deadline = Instant::now() + super::before_limit(audio_player::PROCESS);
                let verdict = self.before(audio_player::PROCESS, sound.describe().to_string(), deadline);
                let after = sound.clone().after(Some(verdict));
                if after != sound {
                    super::audio_event(&owner, id, "processed", after.describe());
                }
                after
            };
            let op = match op {
                audio_player::Op::Load(sound) => audio_player::Op::Load(processed(sound)),
                audio_player::Op::Analyze(sound) => audio_player::Op::Analyze(processed(sound)),
                audio_player::Op::Set(sound) => audio_player::Op::Set(processed(sound)),
                op => op,
            };
            audio_player::run(&owner, id, op);
        }
        if !self.shared.audio.lock().unwrap_or_else(|e| e.into_inner()).is_empty() {
            super::send_priority(Task::Alive);
        }
    }

    #[cfg(test)]
    pub fn fire_all_timers(&mut self) {
        let pending: Vec<_> = std::mem::take(&mut *self.shared.timers.lock().unwrap_or_else(|e| e.into_inner()))
            .into_iter()
            .collect();
        for ((_, id), name) in pending {
            if let Some(index) = self
                .loaded
                .iter()
                .position(|loaded| loaded.plugin.name == name && loaded.running)
            {
                self.call_worker(index, "timer", &[json!(id)], TASK_LIMIT);
            }
            self.run_audio();
        }
    }

    fn drain_high(&mut self, high: &Receiver<Task>) -> bool {
        let mut drained = false;
        while let Ok(task) = high.try_recv() {
            if matches!(task, Task::Wake) {
                continue;
            }
            self.handle(task);
            super::task_done();
            drained = true;
        }
        drained
    }

    pub fn run_prioritized(&mut self, high: &Receiver<Task>, tasks: &Receiver<Task>) {
        loop {
            self.drain_high(high);

            let now = Instant::now();
            let due: Vec<_> = {
                let mut timers = self.shared.timers.lock().unwrap_or_else(|e| e.into_inner());
                let later = timers.split_off(&(now, u32::MAX));
                std::mem::replace(&mut *timers, later).into_iter().collect()
            };
            for ((_, id), name) in due {
                self.drain_high(high);
                if let Some(index) = self
                    .loaded
                    .iter()
                    .position(|loaded| loaded.plugin.name == name && loaded.running)
                {
                    self.call_worker(index, "timer", &[json!(id)], TASK_LIMIT);
                }
                self.run_audio();
            }

            if self.drain_high(high) {
                continue;
            }

            match tasks.try_recv() {
                Ok(Task::Wake) => {
                    super::clear_wake();
                    continue;
                }
                Ok(task) => {
                    if matches!(task, Task::After { .. }) {
                        super::after_taken();
                    }
                    self.handle(task);
                    super::task_done();
                    continue;
                }
                Err(TryRecvError::Disconnected) => return,
                Err(TryRecvError::Empty) => {}
            }

            super::clear_wake();
            if self.drain_high(high) {
                continue;
            }

            let next = self
                .shared
                .timers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .keys()
                .next()
                .map(|(at, _)| *at);
            let task = match next {
                Some(at) => tasks.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => tasks.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match task {
                Ok(Task::Wake) => {
                    super::clear_wake();
                }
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

impl Drop for Engine {
    fn drop(&mut self) {
        trusted::shutdown();
        host::drop_shared(&self.shared, self.loaded.iter().map(|loaded| loaded.plugin.name));
        for loaded in &mut self.loaded {
            loaded.shutdown(&self.shared);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{gateway, settings_model};
    use crate::plugin_api::extensions;

    #[test]
    fn startup_preserves_order_across_failed_and_disabled_plugins() {
        let _home = settings_model::tests::Home::new("stardust");
        let mut engine = Engine::new().unwrap();
        let sources = (0..8)
            .map(|i| {
                let mut source = super::super::parse(
                    &format!(
                        "// @name Startup{i}\n// @enabled true\nequicord.definePlugin({{ gatewayBefore: {{ STARTUP(data) {{ data.order += '{i}'; return data; }} }} }});"
                    ),
                    false,
                )
                .unwrap();
                if i == 1 {
                    source.enabled = false;
                }
                if i == 2 {
                    source.code = "throw 'unavailable'".into();
                }
                source
            })
            .collect();
        let mut order = Vec::new();
        engine.load_all(sources, |source| order.push(source.name.clone()));
        assert_eq!(order, (0..8).map(|i| format!("Startup{i}")).collect::<Vec<_>>());
        assert_eq!(engine.active_count(), 6);
        let Verdict::Replace(data) = engine.before("STARTUP", r#"{"order":""}"#.into(), Instant::now() + TASK_LIMIT)
        else {
            panic!("startup handlers did not run");
        };
        assert_eq!(data, r#"{"order":"034567"}"#);
    }

    #[test]
    fn workers_handle_bundled_events_storage_ui_and_unsubscribe() {
        let _home = settings_model::tests::Home::new("stardust");
        let mut engine = Engine::new().unwrap();
        for name in ["AlwaysAnimate", "Experiments"] {
            let mut source = super::super::builtin(name).unwrap();
            source.enabled = true;
            if name == "AlwaysAnimate" {
                source.code = std::borrow::Cow::Borrowed(
                    r#"
                    equicord.definePlugin({
                        gatewayBefore: {
                            READY(data) {
                                data.user_settings.animate_emoji = true;
                                data.user_settings.animate_stickers = 0;
                                return data;
                            },
                            USER_SETTINGS_UPDATE() {}
                        }
                    });
                "#,
                );
            }
            engine.load(source);
        }
        assert_eq!(engine.active_count(), 2);
        assert!(gateway::has_before("USER_SETTINGS_UPDATE"));
        let data = json!({"user":{"flags":16},"user_settings":{"animate_emoji":false,"animate_stickers":2}});
        let Verdict::Replace(result) = engine.before("READY", data.to_string(), Instant::now() + TASK_LIMIT) else {
            panic!("expected a changed READY packet")
        };
        let result: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(result["user"]["flags"], 17);
        assert_eq!(result["user_settings"]["animate_emoji"], true);
        assert_eq!(result["user_settings"]["animate_stickers"], 0);
        assert!(matches!(
            engine.before("OTHER", "{}".into(), Instant::now() + TASK_LIMIT),
            Verdict::Pass
        ));
        for name in ["AlwaysAnimate", "Experiments"] {
            engine.handle(Task::Reload {
                name: name.into(),
                source: None,
            });
        }
        assert_eq!(engine.active_count(), 0);
        assert!(!gateway::has_before("USER_SETTINGS_UPDATE"));

        let storage = super::super::parse(
            r#"
            // @name StardustStorageTest
            // @enabled true
            const db = equicord.dataStore.createStore("test", "counter");
            equicord.definePlugin({
                async start() {
                    await db.set("value", 42);
                    equicord.storage.set("value", 7);
                },
                gatewayBefore: {
                    READ() { return [equicord.storage.get("value")]; }
                }
            });
        "#,
            false,
        )
        .unwrap();
        engine.load(storage);
        assert_eq!(engine.active_count(), 1);
        let Verdict::Replace(result) = engine.before("READ", "{}".into(), Instant::now() + TASK_LIMIT) else {
            panic!("missing storage response")
        };
        assert_eq!(result, "[7]");
        engine.handle(Task::Reload {
            name: "StardustStorageTest".into(),
            source: None,
        });

        let ui = super::super::parse(
            r#"
            // @name StardustUiTest
            // @enabled true
            let clicked = 0;
            equicord.definePlugin({
                start() {
                    equicord.ui.chatBox.add("button", { label: "Click", onClick() { clicked++; } });
                    equicord.ui.chatBox.openMenu("button", [{ id: "option", action() { clicked += 4; } }]);
                    equicord.ui.profileSections.addProfileSection("bio", ({ userId }) => {
                        if (userId === "456") clicked += 8;
                        return "profile";
                    });
                    equicord.ui.messageAccessories.addMessageAccessory("note", ({ message }) => {
                        if (message.content === "sample") clicked += 16;
                        return "accessory";
                    });
                    equicord.ui.contextMenus.add("message", { id: "menu", render(data) {
                        return { label: data.messageId, children: [{ id: "child", onClick() { clicked += 2; } }] };
                    } });
                },
                gatewayBefore: { READ() { return { clicked }; } }
            });
        "#,
            false,
        )
        .unwrap();
        engine.load(ui);
        assert_eq!(engine.active_count(), 1);
        assert!(
            extensions::all_entries()
                .iter()
                .any(|entry| entry.owner == "StardustUiTest" && entry.meta["label"] == "Click")
        );
        for owner in ["OtherPlugin", "StardustUiTest"] {
            let click = json!({"slot":"chat_button","id":"button","owner":owner});
            engine.handle(Task::After {
                event: "equicord:extension-click".into(),
                data: click.to_string(),
            });
        }
        let owner = "StardustUiTest";
        let selection = json!({"slot":"chat_button","id":"button","owner":owner,"item":"option"});
        engine.handle(Task::After {
            event: "equicord:extension-menu".into(),
            data: selection.to_string(),
        });
        let profile = json!({"userId":"456","isSideBar":false,"request":"1","factories":[[owner,"bio",false]]});
        engine.handle(Task::After {
            event: "equicord:render-profile-sections".into(),
            data: profile.to_string(),
        });
        let accessory = json!({"channelId":"123","messageId":"456","renderedContent":"sample","request":"1","factories":[[owner,"note"]]});
        engine.handle(Task::After {
            event: "equicord:render-message-accessories".into(),
            data: accessory.to_string(),
        });
        let open = json!({"answers": {}, "messageId":"123", "rows":[{"target":"message","owner":"StardustUiTest","id":"menu"}]});
        let Verdict::Replace(result) = engine.before(
            "equicord:context-menu-open",
            open.to_string(),
            Instant::now() + TASK_LIMIT,
        ) else {
            panic!("missing menu answer")
        };
        let answer: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(answer["answers"]["StardustUiTest"]["menu"]["label"], "123");
        let click = json!({"target":"message","owner":"StardustUiTest","id":"child"});
        engine.handle(Task::After {
            event: "equicord:context-menu-click".into(),
            data: click.to_string(),
        });
        let Verdict::Replace(result) = engine.before("READ", "{}".into(), Instant::now() + TASK_LIMIT) else {
            panic!("missing click result")
        };
        assert_eq!(result, r#"{"clicked":31}"#);
        engine.handle(Task::Reload {
            name: "StardustUiTest".into(),
            source: None,
        });
        assert!(!extensions::all_entries().iter().any(|e| e.owner == "StardustUiTest"));
    }

    #[test]
    fn dev_plugin_grants_and_stardust_settings_protection() {
        let _home = settings_model::tests::Home::new("stardust");
        let mut engine = Engine::new().unwrap();
        let dev = super::super::parse(
            r#"
            // @name DevGrantTest
            // @enabled true
            equicord.definePlugin({
                gatewayBefore: {
                    CHECK() {
                        const out = {};
                        try { equicord.gateway.send(1, null); out.gw = "ok"; } catch (e) { out.gw = String(e.message ?? e); }
                        try { equicord.Settings.stardust = { grants: { DevGrantTest: { "host.sendGateway": true } } }; } catch {}
                        try { equicord.Settings.stardust.grants.DevGrantTest["host.sendGateway"] = true; } catch {}
                        out.natives = Object.keys(equicord.native).length >= 0;
                        return out;
                    }
                }
            });
            "#,
            true,
        )
        .unwrap();
        engine.load(dev);
        let Verdict::Replace(result) = engine.before("CHECK", "{}".into(), Instant::now() + TASK_LIMIT) else {
            panic!("missing CHECK result")
        };
        let result: Value = serde_json::from_str(&result).unwrap();
        assert!(
            result["gw"].as_str().unwrap_or_default().contains("not granted"),
            "dev plugin should be blocked from sendGateway: {result}"
        );
        assert_eq!(result["natives"], true);
        assert_eq!(
            settings_model::value("stardust.grants.DevGrantTest.host.sendGateway"),
            None
        );

        settings_model::put("stardust.grants.DevGrantTest.host.sendGateway", Value::Bool(true));
        engine.handle(Task::Setting("stardust.grants.DevGrantTest.host.sendGateway".into()));
        let Verdict::Replace(result) = engine.before("CHECK", "{}".into(), Instant::now() + TASK_LIMIT) else {
            panic!("missing CHECK result after grant")
        };
        let result: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(result["gw"], "ok");
    }

    #[test]
    fn shared_apis_work_in_stardust() {
        let _home = settings_model::tests::Home::new("stardust");
        let mut engine = Engine::new().unwrap();
        let plugin = super::super::parse(
            r#"
            // @name SharedApiTest
            // @enabled true
            const settings = equicord.definePluginSettings({
                count: { type: "number", default: 1, onChange(value) { settings.store.changed = value; } },
            });
            let timerFired = false;
            equicord.definePlugin({
                settings,
                commands: [{
                    name: "ping",
                    description: "test command",
                    execute() { return { content: "pong" }; }
                }],
                start() {
                    settings.store.count = 4;
                    equicord.notices.show("hello", "ok");
                    setTimeout(() => { timerFired = true; }, 10);
                },
                gatewayBefore: {
                    PROBE() {
                        const zipped = equicord.files.zipSync({ "a.txt": new TextEncoder().encode("hi") });
                        return {
                            count: settings.store.count,
                            changed: settings.store.changed,
                            timerFired,
                            zipLen: zipped instanceof Uint8Array ? zipped.length : -1,
                            notice: equicord.notices.current()?.message ?? null,
                            commands: equicord.commands.list().map(c => c.name),
                        };
                    }
                }
            });
            "#,
            false,
        )
        .unwrap();
        engine.load(plugin);
        engine.fire_all_timers();
        let key = "plugins.SharedApiTest.count".to_owned();
        settings_model::put(&key, json!(7));
        engine.handle(Task::Setting(key));
        let Verdict::Replace(result) = engine.before("PROBE", "{}".into(), Instant::now() + TASK_LIMIT) else {
            panic!("missing PROBE result")
        };
        let result: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(result["count"], 7);
        assert_eq!(result["changed"], 7);
        assert_eq!(result["timerFired"], true);
        assert!(result["zipLen"].as_u64().unwrap_or(0) > 20);
        assert_eq!(result["notice"], "hello");
        assert!(result["commands"].as_array().unwrap().iter().any(|c| c == "ping"));
    }

    #[test]
    fn bundled_worker_lifecycles() {
        let _home = settings_model::tests::Home::new("stardust");
        let exe = executable().unwrap();
        let shared = Arc::new(Shared::default());
        let mut failures = Vec::new();
        for &(label, code) in super::super::BUILTIN {
            let source = super::super::parse_static(code).unwrap();
            let owner = source.name.clone();
            let registered = Box::leak(Box::new(Plugin {
                name: leak(&source.name),
                enabled_by_default: true,
                ..Plugin::DEFAULT
            }));
            plugins::register(registered);
            let shared_ref = Arc::clone(&shared);
            let result = PendingWorker::spawn(&exe)
                .and_then(|mut pending| {
                    let rej_owner = owner.clone();
                    pending.on_rejection = Some(Box::new(move |reason| {
                        log(&format!("{rej_owner}: unhandled rejection: {reason}"));
                    }));
                    pending.start_with_host(
                        &source.code,
                        &source.manifest,
                        TASK_LIMIT,
                        PRELUDE,
                        host::METHODS,
                        move |method, args| host::call_json(&shared_ref, &owner, method, args),
                    )
                })
                .and_then(|mut worker| {
                    if worker.call("ready", &[], TASK_LIMIT)? != Value::Bool(true) {
                        return Err(Error::Script("never called definePlugin".into()));
                    }
                    worker.call("begin", &[], TASK_LIMIT)?;
                    worker.stop(TASK_LIMIT)
                });
            host::release_owner(&shared, &source.name);
            plugins::unregister(&source.name);
            if let Err(error) = result {
                failures.push(format!("{label}: {error}"));
            }
        }
        assert!(!super::super::BUILTIN.is_empty());
        assert!(failures.is_empty(), "{} failures: {failures:#?}", failures.len());
    }
}
