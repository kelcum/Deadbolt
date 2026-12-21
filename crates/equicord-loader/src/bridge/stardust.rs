use super::{Source, Task};
use crate::api::{
    gateway::{self, Verdict},
    settings_model,
};
use crate::{home, log, plugins};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

#[path = "stardust/host.rs"]
mod host;
mod client {
    include!(concat!(env!("STARDUST_DIR"), "/src/worker.rs"));
}
use client::Worker;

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
    source: Source,
    worker: Option<Worker>,
}

pub struct Engine {
    executable: PathBuf,
    loaded: Vec<Loaded>,
    owner: gateway::Owner,
    subscriptions: Vec<u64>,
}

impl Engine {
    pub fn new() -> Result<Self, String> {
        let executable = home().join(format!("stardust-worker{}", std::env::consts::EXE_SUFFIX));
        if !executable.is_file() {
            return Err(format!("missing {}", executable.display()));
        }
        Ok(Self {
            executable,
            loaded: Vec::new(),
            owner: gateway::Owner::new(),
            subscriptions: Vec::new(),
        })
    }

    pub fn active_count(&self) -> usize {
        self.loaded.iter().filter(|p| p.worker.is_some()).count()
    }

    pub fn load(&mut self, source: Source) {
        let plugin = Box::leak(Box::new(plugins::Plugin {
            name: source.name.clone().leak(),
            description: source.manifest["description"].as_str().unwrap_or("").to_string().leak(),
            authors: source.authors,
            tags: source.tags,
            required: source.required,
            vencord: source.vencord,
            modified: source.modified,
            enabled_by_default: source.enabled,
            userplugin: source.userplugin,
            ..plugins::Plugin::DEFAULT
        }));
        plugins::register(plugin);
        self.loaded.push(Loaded { source, worker: None });
        self.sync(self.loaded.len() - 1);
    }

    fn sync(&mut self, index: usize) {
        let loaded = &mut self.loaded[index];
        let source = &loaded.source;
        if let Some(worker) = loaded.worker.take()
            && let Err(err) = worker.stop(TASK_LIMIT)
        {
            log(&format!("{}: stop failed: {err}", source.name));
        }
        host::release(&source.name);
        if !source.enabled() {
            return;
        }
        let prefix = format!("plugins.{}.", source.name);
        let settings = settings_model::with_read(|all| {
            Value::Object(
                all.iter()
                    .filter_map(|(k, v)| {
                        let key = k.strip_prefix(&prefix)?;
                        (key != "enabled").then(|| (key.to_owned(), v.clone()))
                    })
                    .collect(),
            )
        });
        let owner = source.name.clone();
        let grants: Vec<_> = host::METHODS
            .iter()
            .copied()
            .filter(|method| {
                let builtin = !source.userplugin
                    && matches!(
                        *method,
                        "host.log"
                            | "host.styleOp"
                            | "equicord.audio.soundpacks"
                            | "host.readStorage"
                            | "host.writeStorage"
                            | "host.readDataStore"
                            | "host.writeDataStore"
                    );
                settings_model::get_or(&format!("stardust.grants.{owner}.{method}"), builtin)
            })
            .collect();
        match Worker::start_with_host(
            &self.executable,
            &source.code,
            &settings,
            TASK_LIMIT,
            include_str!("stardust/prelude.js"),
            &grants,
            move |method, args| host::call(&owner, method, args),
        ) {
            Ok(worker) => loaded.worker = Some(worker),
            Err(e) => {
                host::release(&source.name);
                log(&format!("{}: Stardust could not start the plugin: {e}", source.name))
            }
        }
    }

    fn subscribe(&mut self) {
        for id in self.subscriptions.drain(..) {
            gateway::remove(id)
        }
        let mut hooks = BTreeSet::new();
        for worker in self.loaded.iter().filter_map(|p| p.worker.as_ref()) {
            for event in &worker.before_events {
                hooks.insert((true, event));
            }
            for event in &worker.after_events {
                hooks.insert((false, event));
            }
        }
        for (before, event) in hooks {
            let id = if before {
                gateway::before(self.owner, event, super::ask)
            } else {
                gateway::after(self.owner, event, |event, data| {
                    super::send_after(event, data);
                })
            };
            self.subscriptions.push(id);
        }
    }

    fn dispatch(&mut self, event: &str, data: &str, deadline: Option<Instant>) -> Verdict {
        let Ok(mut payload) = serde_json::from_str::<Value>(data) else {
            return Verdict::Pass;
        };
        let wildcard = if event.starts_with("equicord:out:") {
            Some("equicord:out:*")
        } else if event.starts_with("equicord:") {
            None
        } else {
            Some("*")
        };
        let mut changed = false;
        let mut dropped = false;
        let mut refresh = false;
        for loaded in &mut self.loaded {
            let Some(worker) = loaded.worker.as_mut() else { continue };
            let events = if deadline.is_some() {
                &worker.before_events
            } else {
                &worker.after_events
            };
            if !events.iter().any(|k| k == event || Some(k.as_str()) == wildcard) {
                continue;
            }
            let result = if let Some(end) = deadline {
                let left = end.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    break;
                }
                worker.before(event, &payload, left)
            } else {
                worker.after(event, &payload, TASK_LIMIT).map(|_| None)
            };
            refresh |= worker.subscriptions_changed;
            match result {
                Ok(None) => {}
                Ok(Some(Value::Bool(false))) => {
                    dropped = true;
                    break;
                }
                Ok(Some(v)) => {
                    payload = v;
                    changed = true;
                }
                Err(e) => {
                    log(&format!("{}: Stardust stopped the plugin: {e}", loaded.source.name));
                    loaded.worker = None;
                    host::release(&loaded.source.name);
                    refresh = true;
                }
            }
        }
        if refresh {
            self.subscribe()
        }
        if dropped {
            Verdict::Drop
        } else if changed {
            Verdict::Replace(payload.to_string())
        } else {
            Verdict::Pass
        }
    }

    fn handle(&mut self, task: Task) {
        match task {
            Task::Before {
                event,
                data,
                deadline,
                reply,
            } => {
                let _ = reply.send(self.dispatch(&event, &data, Some(deadline)));
            }
            Task::After { event, data } => {
                super::after_taken();
                self.dispatch(&event, &data, None);
            }
            Task::Setting(key) => {
                if let Some((name, _)) = key
                    .strip_prefix("plugins.")
                    .or_else(|| key.strip_prefix("stardust.grants."))
                    .and_then(|k| k.split_once('.'))
                    && let Some(i) = self.loaded.iter().position(|p| p.source.name == name)
                {
                    self.sync(i);
                    self.subscribe();
                }
            }
            Task::Reload { name, source } => {
                if let Some(i) = self.loaded.iter().position(|p| p.source.name == name) {
                    if let Some(worker) = self.loaded.remove(i).worker {
                        let _ = worker.stop(TASK_LIMIT);
                    }
                    host::release(&name);
                    plugins::unregister(&name);
                }
                if let Some(source) = source {
                    self.load(source)
                }
                self.subscribe();
            }
            Task::CheckSettings { reply, .. } | Task::RenderUi { reply, .. } => {
                let _ = reply.send(None);
            }
            Task::UiAction { reply, .. } => {
                let _ = reply.send(());
            }
            #[cfg(any(
                all(any(windows, target_os = "linux"), target_arch = "x86_64"),
                all(target_os = "macos", target_arch = "aarch64")
            ))]
            Task::RenderSurface { reply, .. } => {
                let _ = reply.send(());
            }
            #[cfg(any(
                all(any(windows, target_os = "linux"), target_arch = "x86_64"),
                all(target_os = "macos", target_arch = "aarch64")
            ))]
            Task::SurfacePointer { reply, .. } => {
                let _ = reply.send(0);
            }
            Task::Wake => super::clear_wake(),
            _ => {}
        }
        super::task_done();
    }

    pub fn run_prioritized(&mut self, high: &Receiver<Task>, normal: &Receiver<Task>) {
        self.subscribe();
        loop {
            while let Ok(task) = high.try_recv() {
                self.handle(task)
            }
            let Ok(task) = normal.recv() else { break };
            self.handle(task);
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        for id in self.subscriptions.drain(..) {
            gateway::remove(id)
        }
        for loaded in &mut self.loaded {
            if let Some(worker) = loaded.worker.take() {
                let _ = worker.stop(TASK_LIMIT);
            }
            host::release(&loaded.source.name);
        }
    }
}

#[cfg(test)]
#[test]
fn workers_handle_bundled_events_and_unsubscribe() {
    use serde_json::json;
    let exe = std::env::var_os("STARDUST_TEST_WORKER").expect("set STARDUST_TEST_WORKER to the built worker");
    let mut engine = Engine {
        executable: exe.into(),
        loaded: Vec::new(),
        owner: gateway::Owner::new(),
        subscriptions: Vec::new(),
    };
    for name in ["AlwaysAnimate", "Experiments"] {
        let mut source = super::builtin(name).unwrap();
        source.enabled = true;
        engine.load(source);
    }
    assert_eq!(engine.active_count(), 2);
    engine.subscribe();
    assert!(gateway::has_before("USER_SETTINGS_UPDATE"));
    let data = json!({"user":{"flags":16},"user_settings":{"animate_emoji":false,"animate_stickers":2}});
    let Verdict::Replace(result) = engine.dispatch("READY", &data.to_string(), Some(Instant::now() + TASK_LIMIT))
    else {
        panic!("expected a changed READY packet")
    };
    let result: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(result["user"]["flags"], 17);
    assert_eq!(result["user_settings"]["animate_emoji"], true);
    assert_eq!(result["user_settings"]["animate_stickers"], 0);
    assert!(matches!(
        engine.dispatch("OTHER", "{}", Some(Instant::now() + TASK_LIMIT)),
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
    let mut storage = super::builtin("AlwaysAnimate").unwrap();
    storage.name = "StardustStorageTest".to_owned();
    storage.enabled = true;
    storage.code = std::borrow::Cow::Borrowed(
        r#"
        const db=equicord.dataStore.createStore("test","counter");
        definePlugin({
            async start(){
                await db.set("value",42);
                equicord.storage.set("value",7);
            },
            gatewayBefore:{async READ(){return [await db.get("value"),equicord.storage.get("value")]}}
        });
    "#,
    );
    engine.load(storage);
    assert_eq!(engine.active_count(), 1);
    let Verdict::Replace(result) = engine.dispatch("READ", "{}", Some(Instant::now() + TASK_LIMIT)) else {
        panic!("missing storage response")
    };
    assert_eq!(result, "[42,7]");
    assert_eq!(host::call("AnotherPlugin", "host.readDataStore", &[]).unwrap(), "{}");
    assert!(host::call("StardustStorageTest", "host.writeStorage", &[json!("[]")]).is_err());
    engine.handle(Task::Reload {
        name: "StardustStorageTest".into(),
        source: None,
    });
}
