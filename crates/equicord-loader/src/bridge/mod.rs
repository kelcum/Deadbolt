mod engine;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, sync_channel, Sender, SyncSender};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use serde_json::{json, Value};

use crate::api::gateway::Verdict;
use crate::api::message_render::{self, Click, Shown};
use crate::api::settings_model;
use crate::api::{channel_list, guild_badges};
use crate::api::{plugin_ui, profiles};
use crate::patches::declared;
use crate::plugins::{self, Dev};
use crate::utils::image::Image;
use crate::{home, log};

include!(concat!(env!("OUT_DIR"), "/builtin.rs"));

// How long a Phoenix thread may wait on plugins before its data goes through unchanged.
const BEFORE_LIMIT: Duration = Duration::from_millis(100);

pub enum Task {
    Before {
        event: String,
        data: String,
        deadline: Instant,
        reply: SyncSender<Verdict>,
    },
    After {
        event: String,
        data: String,
    },
    // Carries nothing. The engine taking it shows the JS thread runs again.
    Alive,
    Setting(String),
    Settled {
        plugin: String,
        id: u32,
        json: String,
    },
    // Asks the plugins that render messages about one message Phoenix shows.
    Render {
        shown: Shown,
        generation: u64,
        stamp: u64,
    },
    Click(Click),
    // Asks the plugins that render profiles or member rows about one user Phoenix shows.
    Profile {
        shown: profiles::Shown,
        generation: u64,
    },
    ProfileClick(profiles::Click),
    // Asks the plugins that badge the server list about one guild.
    Badge {
        guild: u64,
        generation: u64,
    },
    // Asks the plugins that render channel list rows about one channel.
    Channel {
        channel: u64,
        generation: u64,
    },
    Ui(plugin_ui::Ask),
    // Unloads the plugin with this name, then loads the source if there is one.
    Reload {
        name: String,
        source: Option<Source>,
    },
}

pub struct Source {
    name: String,
    manifest: Value,
    authors: &'static [Dev],
    tags: &'static [&'static str],
    enabled: bool,
    required: bool,
    userplugin: bool,
    patches: Vec<Value>,
    code: String,
}

impl Source {
    fn is_enabled(&self) -> bool {
        self.required || settings_model::get_or(&plugins::setting_key(&self.name, "enabled"), self.enabled)
    }
}

static TASKS: Mutex<Option<Sender<Task>>> = Mutex::new(None);

fn send(task: Task) -> bool {
    let sender = TASKS.lock().ok().and_then(|tasks| tasks.clone());
    sender.is_some_and(|sender| sender.send(task).is_ok())
}

const AFTER_QUEUE: usize = 4096;
static AFTER_QUEUED: AtomicUsize = AtomicUsize::new(0);
static AFTER_DROPPED: AtomicUsize = AtomicUsize::new(0);
static DROPS_REPORTED: Mutex<Option<Instant>> = Mutex::new(None);
const DROPS_REPORTED_EVERY: Duration = Duration::from_secs(10);

fn send_after(event: &str, data: &str) {
    if AFTER_QUEUED.load(Ordering::Relaxed) >= AFTER_QUEUE {
        AFTER_DROPPED.fetch_add(1, Ordering::Relaxed);
        return;
    }
    AFTER_QUEUED.fetch_add(1, Ordering::Relaxed);
    if !send(Task::After {
        event: event.to_owned(),
        data: data.to_owned(),
    }) {
        after_taken();
    }
}

fn after_taken() {
    let waiting = AFTER_QUEUED
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |queued| queued.checked_sub(1))
        .map_or(0, |before| before - 1);
    if AFTER_DROPPED.load(Ordering::Relaxed) == 0 {
        return;
    }
    let Ok(mut reported) = DROPS_REPORTED.lock() else {
        return;
    };
    if waiting > 0 && reported.is_some_and(|at| at.elapsed() < DROPS_REPORTED_EVERY) {
        return;
    }
    *reported = Some(Instant::now());
    drop(reported);
    log(&format!(
        "plugins: {} events never reached plugins, {AFTER_QUEUE} were already waiting",
        AFTER_DROPPED.swap(0, Ordering::Relaxed)
    ));
}

static STALLED: AtomicBool = AtomicBool::new(false);

fn task_done() {
    if STALLED.swap(false, Ordering::Relaxed) {
        log("plugins: the JS thread answers again, plugins see gateway data before Discord again");
    }
}

fn ask(event: &str, data: &str) -> Verdict {
    if STALLED.load(Ordering::Relaxed) {
        return Verdict::Pass;
    }
    let (reply, answer) = sync_channel(1);
    let deadline = Instant::now() + BEFORE_LIMIT;
    if !send(Task::Before {
        event: event.to_owned(),
        data: data.to_owned(),
        deadline,
        reply,
    }) {
        return Verdict::Pass;
    }
    answer.recv_timeout(BEFORE_LIMIT).unwrap_or_else(|_| {
        if !STALLED.swap(true, Ordering::Relaxed) {
            log(&format!(
                "gateway: plugins took too long on {event}, gateway data goes through unchanged until the JS thread answers"
            ));
            send(Task::Alive);
        }
        Verdict::Pass
    })
}

fn parse(code: &str, userplugin: bool) -> Result<Source, String> {
    let mut manifest = json!({ "name": "", "description": "", "authors": [] });
    let mut authors = Vec::new();
    let mut enabled = false;
    let mut required = false;
    let mut patches = Vec::new();
    let mut tags: Vec<&'static str> = Vec::new();
    for line in code
        .lines()
        .map(str::trim)
        .take_while(|line| line.is_empty() || line.starts_with("//"))
    {
        let Some((field, value)) = line
            .trim_start_matches('/')
            .trim()
            .strip_prefix('@')
            .and_then(|rest| rest.split_once(' '))
        else {
            continue;
        };
        let value = value.trim();
        match field {
            "name" | "description" => manifest[field] = Value::from(value),
            "enabled" => enabled = value == "true",
            "required" => required = value == "true",
            "patch" => patches.push(serde_json::from_str(value).map_err(|err| format!("a @patch is not JSON: {err}"))?),
            "tags" => {
                tags = value
                    .split(',')
                    .map(str::trim)
                    .filter(|tag| !tag.is_empty())
                    .map(|tag| &*Box::leak(tag.to_owned().into_boxed_str()))
                    .collect();
                manifest["tags"] = Value::from(tags.clone());
            }
            "author" => {
                let (name, id) = value.rsplit_once(' ').unwrap_or((value, ""));
                let (name, id) = id.parse().map_or((value, 0), |id| (name, id));
                authors.push(Dev {
                    name: Box::leak(name.to_owned().into_boxed_str()),
                    id,
                });
                manifest["authors"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({ "name": name, "id": id.to_string() }));
            }
            _ => {}
        }
    }
    let name = manifest["name"].as_str().unwrap_or_default().to_owned();
    if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Err("its @name must be letters and digits".to_owned());
    }
    Ok(Source {
        name,
        manifest,
        authors: Vec::leak(authors),
        tags: Vec::leak(tags),
        enabled,
        required,
        userplugin,
        patches,
        code: code.to_owned(),
    })
}

// A user plugin replaces a built-in one with the same name. Rust plugins are never replaced.
fn sources() -> Vec<Source> {
    let mut sources: Vec<Source> = Vec::new();
    let mut add = |label: &str, code: &str, userplugin: bool| match parse(code, userplugin) {
        Ok(source) if plugins::named(&source.name).is_some() => {
            log(&format!(
                "plugins: {label} uses the name of a native plugin, {}",
                source.name
            ));
        }
        Ok(source) => match sources.iter_mut().find(|other| other.name == source.name) {
            Some(slot) => *slot = source,
            None => sources.push(source),
        },
        Err(err) => log(&format!("plugins: {label} could not be read: {err}")),
    };
    for (label, code) in BUILTIN {
        add(label, code, false);
    }
    for path in plugin_files().into_keys() {
        match std::fs::read_to_string(&path) {
            Ok(code) => add(&path.display().to_string(), &code, true),
            Err(err) => log(&format!("plugins: {} could not be read: {err}", path.display())),
        }
    }
    sources
}

// Built-ins patch here, before Phoenix runs. User plugins patch when they load, which is too late for code that only runs at startup.
pub fn patch_builtins(image: &Image) -> Vec<String> {
    BUILTIN
        .iter()
        .filter_map(|(_, code)| parse(code, false).ok())
        .filter_map(|source| declared::load(image, &source.name, &source.patches, source.is_enabled()))
        .collect()
}

// Any file there runs as code, so only dev builds read it.
fn plugin_files() -> BTreeMap<PathBuf, SystemTime> {
    if !cfg!(feature = "dev") {
        return BTreeMap::new();
    }
    std::fs::read_dir(home().join("plugins"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|extension| extension == "js"))
        .filter_map(|entry| Some((entry.path(), entry.metadata().ok()?.modified().ok()?)))
        .collect()
}

// Reloads a user plugin when its file changes, and brings back the built-in it
// replaced when the file is removed.
fn watch() {
    let mut seen = plugin_files();
    let mut names: BTreeMap<PathBuf, String> = seen
        .keys()
        .filter_map(|path| {
            Some((
                path.clone(),
                parse(&std::fs::read_to_string(path).ok()?, true).ok()?.name,
            ))
        })
        .collect();
    let spawned = std::thread::Builder::new()
        .name("equicord-plugin-watch".to_owned())
        .spawn(move || loop {
            std::thread::sleep(Duration::from_secs(1));
            let now = plugin_files();
            for (path, modified) in &now {
                if seen.get(path) == Some(modified) {
                    continue;
                }
                let source = std::fs::read_to_string(path)
                    .map_err(|err| err.to_string())
                    .and_then(|code| parse(&code, true));
                match source {
                    Ok(source) => {
                        if let Some(old) = names
                            .insert(path.clone(), source.name.clone())
                            .filter(|old| *old != source.name)
                        {
                            send(Task::Reload {
                                name: old.clone(),
                                source: builtin(&old),
                            });
                        }
                        send(Task::Reload {
                            name: source.name.clone(),
                            source: Some(source),
                        });
                    }
                    Err(err) => log(&format!("plugins: {} could not be read: {err}", path.display())),
                }
            }
            for path in seen.keys().filter(|path| !now.contains_key(*path)) {
                if let Some(name) = names.remove(path) {
                    send(Task::Reload {
                        source: builtin(&name),
                        name,
                    });
                }
            }
            seen = now;
        });
    if let Err(err) = spawned {
        log(&format!("plugins: the plugin folder watch could not start: {err}"));
    }
}

fn builtin(name: &str) -> Option<Source> {
    BUILTIN
        .iter()
        .filter_map(|(_, code)| parse(code, false).ok())
        .find(|source| source.name == name)
}

pub fn start() {
    let (sender, tasks) = channel();
    if let Ok(mut slot) = TASKS.lock() {
        *slot = Some(sender);
    }
    message_render::connect(
        |shown, generation, stamp| {
            send(Task::Render {
                shown,
                generation,
                stamp,
            });
        },
        |click| {
            send(Task::Click(click));
        },
    );
    profiles::connect(
        |shown, generation| {
            send(Task::Profile { shown, generation });
        },
        |click| {
            send(Task::ProfileClick(click));
        },
    );
    guild_badges::connect(|guild, generation| {
        send(Task::Badge { guild, generation });
    });
    channel_list::connect(|channel, generation| {
        send(Task::Channel { channel, generation });
    });
    plugin_ui::connect(|ask| {
        send(Task::Ui(ask));
    });
    settings_model::on_change(|key| {
        if key.starts_with("plugins.") {
            send(Task::Setting(key.to_owned()));
        }
    });
    let spawned = std::thread::Builder::new()
        .name("equicord-js".to_owned())
        .stack_size(8 << 20)
        .spawn(move || {
            let mut engine = match engine::Engine::new() {
                Ok(engine) => engine,
                Err(err) => return log(&format!("plugins: the JS engine could not start: {err}")),
            };
            let host = Image::host();
            for source in sources() {
                if let (true, Some(host)) = (source.userplugin, &host) {
                    if let Some(status) = declared::load(host, &source.name, &source.patches, source.is_enabled()) {
                        log(&status);
                    }
                }
                engine.load(source);
            }
            log(&format!("plugins: {} loaded", plugins::all().len()));
            watch();
            engine.run(&tasks);
        });
    if let Err(err) = spawned {
        log(&format!("plugins: the JS thread could not start: {err}"));
    }
}

#[cfg(test)]
mod tests;
