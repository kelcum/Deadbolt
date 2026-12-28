use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use rquickjs::context::EvalOptions;
use rquickjs::{CatchResultExt, Context, Ctx, Function, Object, Persistent, Runtime, TypedArray, Value as JsValue};
use serde_json::{Value, json};

use super::host::{self, Shared};
use super::prelude_bytecode::PreludeBytecode;
use super::{MetaEntry, Source, Task};
use crate::api::gateway::Verdict;
#[path = "plugin_settings.rs"]
mod plugin_settings;
use crate::log;
use crate::patches::declared;
use crate::plugin_api::audio_player;
use crate::plugin_api::images::{Job, Output};
use crate::plugin_api::settings as settings_api;
use crate::plugins::{self, Plugin};
use crate::utils::fnv::{FNV1A_64_OFFSET, fnv1a_64};
use crate::utils::image::Image;
use plugin_settings::{leak, settings};

const PRELUDE: &str = include_str!(concat!(env!("OUT_DIR"), "/prelude.min.js"));
static PRELUDE_HASH: LazyLock<u64> = LazyLock::new(|| fnv1a_64(FNV1A_64_OFFSET, PRELUDE.as_bytes()));
const TASK_LIMIT: Duration = Duration::from_secs(2);
// How long past a time limit the jobs still queued keep being run. Each one is
// interrupted at its next check, so this only has to outlast a long queue.
const FLUSH_LIMIT: Duration = TASK_LIMIT;
const MEMORY_LIMIT: usize = 512 << 20;
const STACK_LIMIT: usize = 1 << 20;
// A plugin that keeps hitting the time limit is stopped.
const MAX_STRIKES: u32 = 3;
const OWN_TIME: Duration = Duration::from_millis(50);
const MAX_EXCUSED: u32 = 10;

#[derive(Default)]
struct Guard {
    deadline: Cell<Option<Instant>>,
    interrupted: Cell<bool>,
}

struct LiveContext {
    // Declared before `context` so the persistent value drops while its context is still alive.
    bridge: Persistent<Object<'static>>,
    context: Context,
}

struct Loaded {
    plugin: &'static Plugin,
    source: Source,
    live: Option<LiveContext>,
    running: bool,
    strikes: u32,
    excused: u32,
    // Whether the settings page has anything to ask it.
    checked: bool,
}

pub struct Engine {
    // Declared before the runtime so the persistent values drop first.
    loaded: Vec<Loaded>,
    shared: Arc<Shared>,
    guard: Rc<Guard>,
    runtime: Runtime,
    prelude_bytecode: Option<PreludeBytecode>,
}

fn meta_hash(code: &str) -> u64 {
    fnv1a_64(*PRELUDE_HASH, code.as_bytes())
}

fn host_object<'js>(ctx: &Ctx<'js>, shared: &Arc<Shared>, name: &str) -> rquickjs::Result<Object<'js>> {
    let host = Object::new(ctx.clone())?;
    host.set(
        "surfaceClassesAvailable",
        Function::new(ctx.clone(), host::surface_classes_available)?,
    )?;
    host.set(
        "surfaceData",
        Function::new(ctx.clone(), |surface: String| host::surface_data(&surface))?,
    )?;
    let owner = name.to_owned();
    host.set(
        "publishSurfaceProps",
        Function::new(ctx.clone(), move |surface: String, provider: u32, json: String| {
            host::publish_surface_props(&owner, &surface, provider, &json)
        })?,
    )?;
    let owner = name.to_owned();
    host.set(
        "removeSurfaceProvider",
        Function::new(ctx.clone(), move |surface: String, provider: u32| {
            host::remove_surface_provider(&owner, &surface, provider);
        })?,
    )?;
    let owner = name.to_owned();
    host.set(
        "requestSurfaceRefresh",
        Function::new(ctx.clone(), move |surface: String| {
            host::request_surface_refresh(&owner, surface);
        })?,
    )?;
    let owner = name.to_owned();
    host.set(
        "log",
        Function::new(ctx.clone(), move |level: String, message: String| {
            host::log_message(&owner, &level, &message);
        })?,
    )?;
    let (owner, state) = (name.to_owned(), shared.clone());
    host.set(
        "getSetting",
        Function::new(ctx.clone(), move |key: String| host::get_setting(&state, &owner, &key))?,
    )?;
    let (owner, state) = (name.to_owned(), shared.clone());
    host.set(
        "setSetting",
        Function::new(ctx.clone(), move |key: String, json: String, quiet: bool| {
            host::set_setting(&state, &owner, &key, &json, quiet)
        })?,
    )?;
    let (owner, state) = (name.to_owned(), shared.clone());
    host.set(
        "defineSettings",
        Function::new(ctx.clone(), move |json: String| {
            host::define_settings(&state, &owner, &json);
        })?,
    )?;
    let (owner, state) = (name.to_owned(), shared.clone());
    host.set(
        "subscribe",
        Function::new(ctx.clone(), move |kind: String, event: String| {
            host::subscribe(&state, &owner, &kind, &event);
        })?,
    )?;
    let (owner, state) = (name.to_owned(), shared.clone());
    host.set(
        "unsubscribe",
        Function::new(ctx.clone(), move |kind: String, event: String| {
            host::unsubscribe(&state, &owner, &kind, &event);
        })?,
    )?;
    let (owner, state) = (name.to_owned(), shared.clone());
    host.set(
        "setTimer",
        Function::new(ctx.clone(), move |wait: f64| host::set_timer(&state, &owner, wait))?,
    )?;
    let (owner, state) = (name.to_owned(), shared.clone());
    host.set(
        "restartTimer",
        Function::new(ctx.clone(), move |id: u32, wait: f64| {
            host::restart_timer(&state, &owner, id, wait);
        })?,
    )?;
    let (owner, state) = (name.to_owned(), shared.clone());
    host.set(
        "clearTimer",
        Function::new(ctx.clone(), move |id: u32| host::clear_timer(&state, &owner, id))?,
    )?;
    let (state, owner) = (shared.clone(), name.to_owned());
    host.set(
        "readStorage",
        Function::new(ctx.clone(), move || host::read_storage(&state, &owner))?,
    )?;
    let (state, owner) = (shared.clone(), name.to_owned());
    host.set(
        "writeStorage",
        Function::new(ctx.clone(), move |json: String| {
            host::write_storage(&state, &owner, &json)
        })?,
    )?;
    let state = shared.clone();
    host.set(
        "requestId",
        Function::new(ctx.clone(), move || host::request_id(&state))?,
    )?;
    let (owner, state) = (name.to_owned(), shared.clone());
    host.set(
        "request",
        Function::new(ctx.clone(), move |id: u32, json: String| {
            host::request(&state, &owner, id, &json);
        })?,
    )?;
    let (owner, state) = (name.to_owned(), shared.clone());
    host.set(
        "fetch",
        Function::new(ctx.clone(), move |id: u32, json: String| {
            host::fetch(&state, &owner, id, &json);
        })?,
    )?;
    host.set("getUser", Function::new(ctx.clone(), |id: String| host::get_user(&id))?)?;
    let owner = name.to_owned();
    host.set(
        "pickFile",
        Function::new(ctx.clone(), move |id: u32| host::pick_file(&owner, id))?,
    )?;
    let owner = name.to_owned();
    host.set(
        "pickFiles",
        Function::new(ctx.clone(), move |id: u32, accept: String, multiple: bool| {
            host::pick_files(&owner, id, &accept, multiple);
        })?,
    )?;
    let owner = name.to_owned();
    host.set(
        "readUpload",
        Function::new(ctx.clone(), move |id: u32, upload: u32, offset: f64| {
            host::read_upload(&owner, id, upload, offset);
        })?,
    )?;
    let owner = name.to_owned();
    host.set(
        "takeUploadChunk",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, id: u32| {
            TypedArray::<u8>::new(ctx, host::take_upload_chunk(&owner, id))
        })?,
    )?;
    let owner = name.to_owned();
    host.set(
        "saveFile",
        Function::new(ctx.clone(), move |id: u32, default_name: String, content: String| {
            host::save_file(&owner, id, default_name, content);
        })?,
    )?;
    let owner = name.to_owned();
    host.set(
        "attachImage",
        Function::new(
            ctx.clone(),
            move |id: u32, channel: String, bytes: rquickjs::TypedArray<'js, u8>| {
                let plugin = owner.clone();
                // SAFETY: copy the typed array before returning to JS.
                let bytes = unsafe { bytes.as_bytes() }
                    .filter(|b| b.len() <= 25 << 20)
                    .map(<[u8]>::to_vec);
                std::thread::spawn(move || {
                    let result = bytes
                        .ok_or_else(|| "Image exceeds 25 MiB".to_string())
                        .and_then(|bytes| {
                            crate::plugin_api::composer::attach_image(channel.parse().unwrap_or_default(), &bytes)
                        });
                    let payload = match result {
                        Ok(()) => json!({"file":true,"saved":true}),
                        Err(error) => json!({"file":true,"error":error}),
                    };
                    super::send(Task::Settled {
                        plugin,
                        id,
                        json: payload.to_string(),
                    });
                });
            },
        )?,
    )?;
    let owner = name.to_owned();
    host.set(
        "draftUploads",
        Function::new(
            ctx.clone(),
            move |id: u32, channel: String, op: String, args: String| {
                host::draft_uploads(&owner, id, &channel, op, &args);
            },
        )?,
    )?;
    let owner = name.to_owned();
    host.set(
        "saveBytes",
        Function::new(
            ctx.clone(),
            move |id: u32,
                  default_name: String,
                  bytes: rquickjs::TypedArray<'js, u8>,
                  open_text: bool,
                  reveal: bool| {
                // SAFETY: the bytes are copied out before any JS runs again.
                let bytes = unsafe { bytes.as_bytes() }.unwrap_or_default().to_vec();
                host::save_bytes(&owner, id, default_name, bytes, open_text, reveal);
            },
        )?,
    )?;
    let owner = name.to_owned();
    host.set(
        "image",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, id: u32, op: String, args: rquickjs::Array<'js>, width: u32, height: u32| {
                let (slot, job) = Job::read(&ctx, &op, args, width, height)?;
                let plugin = owner.clone();
                std::thread::Builder::new()
                    .name("equicord-image".into())
                    .spawn(move || {
                        let result = job.run().map_err(|err| err.to_string());
                        super::send(Task::Image {
                            plugin,
                            id,
                            result,
                            slot,
                        });
                    })
                    .map_err(|err| rquickjs::Exception::throw_message(&ctx, &err.to_string()))?;
                Ok::<_, rquickjs::Error>(())
            },
        )?,
    )?;
    host.set(
        "zip",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, names: Vec<String>, files: Vec<rquickjs::TypedArray<'js, u8>>, level: u8| {
                let entries: Vec<(String, Vec<u8>)> = names
                    .into_iter()
                    .zip(&files)
                    // SAFETY: every entry is copied out before any JS runs again.
                    .map(|(name, file)| (name, unsafe { file.as_bytes() }.unwrap_or_default().to_vec()))
                    .collect();
                rquickjs::TypedArray::<u8>::new(ctx, host::zip(&entries, level))
            },
        )?,
    )?;
    host.set(
        "storeQuery",
        Function::new(ctx.clone(), |op: String, arg1: String, arg2: String| {
            host::store_query(&op, &arg1, &arg2)
        })?,
    )?;
    host.set(
        "frecencyOp",
        Function::new(ctx.clone(), |op: String, proto: String| host::frecency_op(&op, &proto))?,
    )?;
    let owner = name.to_owned();
    host.set(
        "registerCommand",
        Function::new(ctx.clone(), move |cmd: String, definition: String| {
            host::register_command(&owner, &cmd, &definition)
        })?,
    )?;
    let owner = name.to_owned();
    host.set(
        "unregisterCommand",
        Function::new(ctx.clone(), move |cmd: String| host::unregister_command(&owner, &cmd))?,
    )?;
    host.set(
        "dispatchLocal",
        Function::new(ctx.clone(), |event: String, data: String| {
            host::dispatch_local(&event, &data)
        })?,
    )?;
    host.set(
        "sendBotMessage",
        Function::new(ctx.clone(), |channel_id: String, message: String| {
            host::send_bot_message(&channel_id, &message)
        })?,
    )?;
    host.set("generateId", Function::new(ctx.clone(), host::generate_id)?)?;
    host.set(
        "takeCommandArgs",
        Function::new(ctx.clone(), |content: String| host::take_command_args(&content))?,
    )?;
    host.set("listCommands", Function::new(ctx.clone(), host::list_commands)?)?;
    host.set(
        "dataStoreOp",
        Function::new(ctx.clone(), |store: Option<String>, op: String, payload: String| {
            host::data_store_op(store.as_deref(), &op, &payload)
        })?,
    )?;
    host.set(
        "notificationOp",
        Function::new(ctx.clone(), |op: String, payload: String| {
            host::notification_op(&op, &payload)
        })?,
    )?;
    let owner = name.to_owned();
    host.set(
        "memberDecoratorOp",
        Function::new(ctx.clone(), move |op: String, payload: String| {
            host::member_decorator_op(&owner, &op, &payload)
        })?,
    )?;
    let owner = name.to_owned();
    host.set(
        "badgeOp",
        Function::new(ctx.clone(), move |op: String, payload: String| {
            host::badge_op(&owner, &op, &payload)
        })?,
    )?;
    let owner = name.to_owned();
    host.set(
        "settingsTab",
        Function::new(ctx.clone(), move |op: String| host::settings_tab(&owner, &op))?,
    )?;
    host.set("iconNames", Function::new(ctx.clone(), host::icon_names)?)?;
    host.set(
        "settingsOp",
        Function::new(ctx.clone(), |op: String, payload: String| {
            host::settings_op(&op, &payload)
        })?,
    )?;
    let state = shared.clone();
    host.set(
        "pluginInfo",
        Function::new(ctx.clone(), move |name: Option<String>| {
            host::plugin_info(&state, name.as_deref())
        })?,
    )?;
    let owner = name.to_owned();
    host.set(
        "cloudRequest",
        Function::new(ctx.clone(), move |op: String, id: u32, payload: String| {
            host::cloud_request(&owner, &op, id, &payload);
        })?,
    )?;
    host.set(
        "syncOp",
        Function::new(ctx.clone(), |op: String, payload: String| host::sync_op(&op, &payload))?,
    )?;
    host.set("gatewayOpName", Function::new(ctx.clone(), host::gateway_op_name)?)?;
    host.set(
        "sendGateway",
        Function::new(ctx.clone(), |op: u8, d_json: String| host::send_gateway(op, &d_json))?,
    )?;
    host.set(
        "updateMessage",
        Function::new(
            ctx.clone(),
            |channel_id: String, message_id: String, patch_json: String| {
                host::update_message(&channel_id, &message_id, &patch_json)
            },
        )?,
    )?;
    let owner = name.to_owned();
    host.set(
        "overlay",
        Function::new(ctx.clone(), move |frame: String| host::overlay(&owner, &frame))?,
    )?;
    let owner = name.to_owned();
    host.set(
        "extensionOp",
        Function::new(ctx.clone(), move |op: String, payload: String| {
            host::extension_op(&owner, &op, &payload)
        })?,
    )?;
    let owner = name.to_owned();
    host.set(
        "noticeOp",
        Function::new(ctx.clone(), move |op: String, payload: String| {
            host::notice_op(&owner, &op, &payload)
        })?,
    )?;
    let (owner, state) = (name.to_owned(), shared.clone());
    host.set(
        "styleOp",
        Function::new(ctx.clone(), move |op: String, payload: String| {
            host::style_op(&state, &owner, &op, &payload)
        })?,
    )?;
    host.set(
        "userSettingsOp",
        Function::new(ctx.clone(), |op: String, payload: String| {
            host::user_settings_op(&op, &payload)
        })?,
    )?;
    let (owner, state) = (name.to_owned(), shared.clone());
    host.set(
        "audioOp",
        Function::new(ctx.clone(), move |op: String, id: u32, value: String| {
            host::audio_op(&state, &owner, &op, id, &value);
        })?,
    )?;
    host.set(
        "audioType",
        Function::new(ctx.clone(), |audio: String| host::audio_type(&audio))?,
    )?;
    host.set("audioNames", Function::new(ctx.clone(), host::audio_names)?)?;
    host.set("soundpacks", Function::new(ctx.clone(), host::soundpacks)?)?;
    host.set("soundpackMap", Function::new(ctx.clone(), host::soundpack_map)?)?;
    let owner = name.to_owned();
    host.set(
        "localSocketOp",
        Function::new(ctx.clone(), move |op: String, payload: String| {
            host::local_socket_op(&owner, &op, &payload)
        })?,
    )?;
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    {
        let owner = name.to_owned();
        host.set(
            "modalPreview",
            Function::new(ctx.clone(), move |id: u64, png: TypedArray<'js, u8>| {
                // SAFETY: set_preview copies the buffer without re-entering QuickJS.
                let bytes = unsafe { png.as_bytes() }?;
                crate::components::plugin_modal::set_preview(id, &owner, bytes)
            })?,
        )?;
    }
    let owner = name.to_owned();
    host.set(
        "modalOp",
        Function::new(ctx.clone(), move |op: String, payload: String| {
            host::modal_op(&owner, &op, &payload)
        })?,
    )?;
    host.set("natives", Function::new(ctx.clone(), host::natives)?)?;
    host.set(
        "callNative",
        Function::new(ctx.clone(), |name: String, args: String| {
            host::call_native(&name, &args)
        })?,
    )?;
    Ok(host)
}

impl Drop for Engine {
    fn drop(&mut self) {
        host::drop_shared(&self.shared, self.loaded.iter().map(|loaded| loaded.plugin.name));
    }
}

impl Engine {
    pub fn new() -> Result<Engine, String> {
        let shared = Arc::new(Shared::default());
        let guard = Rc::new(Guard::default());
        let runtime = Engine::new_runtime(&guard)?;
        let prelude_bytecode = Context::full(&runtime)
            .and_then(|context| context.with(|ctx| PreludeBytecode::compile(&ctx, PRELUDE)))
            .map_err(|err| log(&format!("plugins: could not compile the prelude: {err}")))
            .ok();
        Ok(Engine {
            loaded: Vec::new(),
            runtime,
            prelude_bytecode,
            shared,
            guard,
        })
    }

    fn new_runtime(guard: &Rc<Guard>) -> Result<Runtime, String> {
        let runtime = Runtime::new().map_err(|err| err.to_string())?;
        runtime.set_memory_limit(MEMORY_LIMIT);
        runtime.set_max_stack_size(STACK_LIMIT);
        runtime.set_gc_threshold(4 << 20);
        let state = guard.clone();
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
        Ok(runtime)
    }

    // A job chain can outlive every interrupt and the queue is shared, so only a
    // new runtime drops it. Every other plugin restarts in it.
    fn rebuild(&mut self, name: &str) {
        log(&format!(
            "{name}: left work queued that could not be stopped, stopped until the next restart"
        ));
        if let Some(loaded) = self.loaded.iter_mut().find(|loaded| loaded.plugin.name == name) {
            loaded.strikes = MAX_STRIKES;
        }
        let running: Vec<usize> = (0..self.loaded.len())
            .filter(|&index| self.loaded[index].running)
            .collect();
        for &index in &running {
            let name = self.loaded[index].plugin.name;
            self.loaded[index].running = false;
            self.shared
                .running
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(name);
            self.release(name);
        }
        for loaded in &mut self.loaded {
            loaded.live = None;
        }
        match Engine::new_runtime(&self.guard) {
            Ok(runtime) => self.runtime = runtime,
            Err(err) => return log(&format!("plugins: the JS engine could not restart: {err}")),
        }
        for index in running {
            self.sync(index);
        }
    }

    pub fn active_count(&self) -> usize {
        self.loaded.iter().filter(|l| l.live.is_some()).count()
    }

    pub fn trim_memory(&self) {
        self.runtime.run_gc();
        crate::utils::sys::release_memory_pressure();
    }

    pub fn load(&mut self, source: Source) {
        let name = source.name.clone();
        if let Err(err) = self.try_load(source, None, None) {
            self.release(&name);
            plugins::unregister(&name);
            log(&format!("{name}: failed to load: {err}"));
            if self.runtime.is_job_pending() {
                self.rebuild(&name);
            }
        }
        self.run_audio();
    }

    pub fn load_with_cache(
        &mut self,
        source: Source,
        meta_cache: &mut BTreeMap<String, MetaEntry>,
        cache_dirty: &mut bool,
    ) {
        let name = source.name.clone();
        if let Err(err) = self.try_load(source, Some(meta_cache), Some(cache_dirty)) {
            self.release(&name);
            plugins::unregister(&name);
            log(&format!("{name}: failed to load: {err}"));
            if self.runtime.is_job_pending() {
                self.rebuild(&name);
            }
        }
    }

    fn prelude<'js>(&self, ctx: &Ctx<'js>) -> rquickjs::Result<Function<'js>> {
        if let Some(bytecode) = &self.prelude_bytecode
            && let Ok(setup) = bytecode.evaluate(ctx).catch(ctx)
        {
            return Ok(setup);
        }
        ctx.eval(PRELUDE)
    }

    fn materialize(&self, source: &Source) -> Result<LiveContext, String> {
        let context = Context::full(&self.runtime).map_err(|err| err.to_string())?;
        let deadline = self.arm(TASK_LIMIT);
        let bridge = context.with(|ctx| {
            let run = || -> rquickjs::Result<(bool, Persistent<Object<'static>>)> {
                let setup = self.prelude(&ctx)?;
                let manifest = ctx.json_parse(source.manifest.to_string())?;
                let bridge: Object = setup.call((host_object(&ctx, &self.shared, &source.name)?, manifest))?;
                let mut options = EvalOptions::default();
                options.filename = Some(format!("{}.js", source.name));
                ctx.eval_with_options::<(), _>(source.code.as_ref(), options)?;
                let ready = bridge.get::<_, Function>("ready")?.call(())?;
                Ok((ready, Persistent::save(&ctx, bridge)))
            };
            run().catch(&ctx).map_err(|err| err.to_string())
        });
        self.drain(&context, deadline);
        self.disarm();
        let (ready, bridge) = bridge?;
        if self.guard.interrupted.get() {
            return Err("the work it queued while loading took too long".to_owned());
        }
        if !ready {
            return Err("it never called definePlugin".to_owned());
        }
        Ok(LiveContext { bridge, context })
    }

    fn ensure_live(&mut self, index: usize) -> bool {
        if self.loaded[index].live.is_some() {
            return true;
        }
        let name = self.loaded[index].plugin.name;
        match self.materialize(&self.loaded[index].source) {
            Ok(live) => {
                self.shared
                    .settings
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(name);
                self.loaded[index].live = Some(live);
                true
            }
            Err(err) => {
                self.shared
                    .settings
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(name);
                self.release(name);
                log(&format!("{name}: failed to start: {err}"));
                if self.runtime.is_job_pending() {
                    self.rebuild(name);
                }
                false
            }
        }
    }

    fn try_load(
        &mut self,
        source: Source,
        meta_cache: Option<&mut BTreeMap<String, MetaEntry>>,
        cache_dirty: Option<&mut bool>,
    ) -> Result<(), String> {
        let wanted = source.enabled();
        // A plugin that migrates settings has to run on every start, so its probe is not cached.
        let migrates = source.migrates();
        let code_hash = (!source.userplugin && meta_cache.is_some() && !migrates).then(|| meta_hash(&source.code));
        let cached = meta_cache
            .as_deref()
            .and_then(|cache| cache.get(&source.name))
            .filter(|entry| Some(entry.code_hash) == code_hash);

        let (defined, live) = if !wanted && !source.userplugin {
            if let Some(entry) = cached {
                (entry.settings.clone(), None)
            } else {
                // Probe once in an ephemeral Context to validate + extract settings, then drop immediately.
                let ephemeral = self.materialize(&source)?;
                drop(ephemeral);
                let defined = self
                    .shared
                    .settings
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&source.name)
                    .unwrap_or(Value::Array(Vec::new()));
                self.release(&source.name);
                (defined, None)
            }
        } else if !wanted {
            let ephemeral = self.materialize(&source)?;
            drop(ephemeral);
            let defined = self
                .shared
                .settings
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&source.name)
                .unwrap_or(Value::Array(Vec::new()));
            self.release(&source.name);
            (defined, None)
        } else {
            let live = self.materialize(&source)?;
            let defined = self
                .shared
                .settings
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&source.name)
                .unwrap_or(Value::Array(Vec::new()));
            (defined, Some(live))
        };
        let checked = defined
            .as_array()
            .into_iter()
            .flatten()
            .any(|def| def["checked"] == true);
        let stale = cached.is_none_or(|entry| entry.settings != defined);
        if let (Some(cache), Some(dirty), Some(code_hash)) = (meta_cache, cache_dirty, code_hash)
            && stale
        {
            cache.insert(
                source.name.clone(),
                MetaEntry {
                    code_hash,
                    settings: defined.clone(),
                },
            );
            *dirty = true;
        }

        let plugin: &'static Plugin = Box::leak(Box::new(Plugin {
            name: leak(&source.name),
            description: leak(source.manifest["description"].as_str().unwrap_or("")),
            authors: source.authors,
            tags: source.tags,
            search_terms: source.search_terms,
            restart_needed: source.manifest["requiresRestart"] == true,
            required: source.required,
            vencord: source.vencord,
            deadbolt: source.deadbolt,
            modified: source.modified,
            enabled_by_default: source.enabled,
            userplugin: source.userplugin,
            settings: settings(&source.name, &defined),
            header_bar_button: None,
            #[cfg(windows)]
            toolbox_actions: &[],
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
            live,
            running: false,
            strikes: 0,
            excused: 0,
            checked,
        });
        self.sync(self.loaded.len() - 1);
        Ok(())
    }

    fn arm(&self, limit: Duration) -> Instant {
        let deadline = Instant::now() + limit;
        self.guard.interrupted.set(false);
        self.guard.deadline.set(Some(deadline));
        deadline
    }

    fn disarm(&self) {
        self.guard.deadline.set(None);
    }

    // Runs the queued promise jobs under the armed time limit. A job that throws
    // does not stop the rest. Past the limit a job runs until an interrupt check
    // lands in it, short ones finish. The run goes on past the limit to get
    // through the jobs still waiting, since all plugins share one runtime and
    // one job queue, and what is left runs in the next call.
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
        let live = self.loaded[index].live.as_ref()?;
        let began = Instant::now();
        let deadline = self.arm(limit);
        let result = live.context.with(|ctx| {
            let run = || run(&ctx, &live.bridge.clone().restore(&ctx)?);
            run().catch(&ctx).map_err(|err| err.to_string())
        });
        let stopped = self.guard.interrupted.get();
        self.drain(&live.context, deadline);
        let interrupted = self.guard.interrupted.get();
        self.disarm();
        let leftover = self.runtime.is_job_pending();
        let mut retire = false;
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
            if loaded.excused >= MAX_EXCUSED {
                loaded.strikes = MAX_STRIKES;
                log(&format!(
                    "{}: stopped until the next restart, it was interrupted {MAX_EXCUSED} times in a row",
                    loaded.plugin.name
                ));
                retire = true;
            }
        } else if interrupted {
            loaded.strikes += 1;
            log(&format!("{}: took too long and was interrupted", loaded.plugin.name));
            if loaded.strikes >= MAX_STRIKES {
                log(&format!("{}: stopped until the next restart", loaded.plugin.name));
                retire = true;
            }
        } else {
            loaded.excused = 0;
        }
        if leftover {
            self.rebuild(self.loaded[index].plugin.name);
        } else if retire {
            if self.loaded[index].running {
                self.stop(index);
            } else {
                let name = self.loaded[index].plugin.name;
                self.release(name);
                if self.loaded[index].live.take().is_some() {
                    self.trim_memory();
                }
            }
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
        host::release_owner(&self.shared, name);
    }

    fn stop(&mut self, index: usize) {
        self.loaded[index].running = false;
        self.shared
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(self.loaded[index].plugin.name);
        if self.loaded[index].live.is_some() {
            self.call(index, TASK_LIMIT, |_, bridge| {
                bridge.get::<_, Function>("stop")?.call::<_, ()>(())
            });
        }
        self.release(self.loaded[index].plugin.name);
        if self.loaded[index].live.take().is_some() {
            self.trim_memory();
        }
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
        if !self.ensure_live(index) {
            return;
        }
        self.loaded[index].running = true;
        self.shared
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(self.loaded[index].plugin.name.to_owned());
        let started = self.call(index, TASK_LIMIT, |_, bridge| {
            bridge.get::<_, Function>("start")?.call::<_, bool>(())
        });
        if !self.loaded[index].running {
            return;
        }
        let Some(has_tab) = started else {
            return self.stop(index);
        };
        if has_tab {
            crate::components::settings::set_tab(self.loaded[index].plugin.name, true);
        }
        #[cfg(any(windows, test))]
        self.refresh_toolbox(index);
    }

    #[cfg(any(windows, test))]
    fn refresh_toolbox(&mut self, index: usize) {
        let rows = self.call(index, TASK_LIMIT, |_, bridge| {
            bridge.get::<_, Function>("toolboxRows")?.call::<_, String>(())
        });
        let loaded = &self.loaded[index];
        if loaded.running
            && let Some(data) = rows
        {
            super::update_toolbox(loaded.plugin, &data);
        }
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

    fn before(&mut self, event: &str, data: String, deadline: Instant) -> Verdict {
        let mut data = data;
        let mut changed = false;
        let mut listeners = self.listeners("before", event);
        if event == "equicord:send" {
            let last = self.listeners("before", "equicord:send-last");
            listeners.sort_by_key(|index| {
                let guard = matches!(self.loaded[*index].plugin.name, "TokenGuard" | "WrongChannelGuard");
                (!guard, last.contains(index))
            });
        }
        for index in listeners {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            let shared = Arc::clone(&self.shared);
            let owner = self.loaded[index].plugin.name;
            let result = self.call(index, left, |_, bridge| {
                let started = Instant::now();
                let existing = (started < deadline && matches!(event, "equicord:send" | "equicord:edit")).then(|| {
                    shared
                        .timers
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .range((started, 0)..(deadline, 0))
                        .filter_map(|(&key, name)| (name == owner).then_some(key))
                        .collect::<std::collections::BTreeSet<_>>()
                });
                let replies = existing.as_ref().map(|_| {
                    let (sender, receiver) = std::sync::mpsc::channel();
                    *shared.message_replies.lock().unwrap_or_else(|e| e.into_inner()) = Some(sender);
                    receiver
                });
                let value: JsValue = bridge.get::<_, Function>("before")?.call((event, data.as_str()))?;
                let value = match value.as_promise() {
                    Some(promise) => loop {
                        match promise.finish::<JsValue>() {
                            Err(rquickjs::Error::WouldBlock)
                                if let (Some(existing), Some(replies)) = (&existing, &replies) =>
                            {
                                let timer = shared
                                    .timers
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .range((started, 0)..)
                                    .take_while(|((at, _), _)| *at < deadline)
                                    .find_map(|(&key, name)| {
                                        (name == owner && !existing.contains(&key)).then_some(key)
                                    });
                                let until = timer.map_or(deadline, |(at, _)| at);
                                let reply = replies.recv_timeout(until.saturating_duration_since(Instant::now()));
                                if Instant::now() >= deadline {
                                    return Ok(Verdict::Pass);
                                }
                                if let Ok(mut reply) = reply
                                    && let Some(Task::Settled { id, json, .. }) = reply.0.take()
                                {
                                    bridge
                                        .get::<_, Function>("settled")?
                                        .call::<_, ()>((id, json.as_str()))?;
                                    continue;
                                }
                                let Some((at, id)) = timer else {
                                    return Ok(Verdict::Pass);
                                };
                                shared
                                    .timers
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .remove(&(at, id));
                                bridge.get::<_, Function>("timer")?.call::<_, ()>((id,))?;
                            }
                            result => break result?,
                        }
                    },
                    None => value,
                };
                if value.as_bool() == Some(false) {
                    return Ok(Verdict::Drop);
                }
                match value.as_string() {
                    Some(text) => Ok(Verdict::Replace(text.to_string()?)),
                    None => Ok(Verdict::Pass),
                }
            });
            shared.message_replies.lock().unwrap_or_else(|e| e.into_inner()).take();
            match result {
                Some(Verdict::Drop) => return Verdict::Drop,
                Some(Verdict::Replace(next)) => {
                    data = next;
                    changed = true;
                }
                Some(Verdict::Pass) | None => {}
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
                && let Some(updated) = self.call(index, limit, |_, bridge| {
                    bridge.get::<_, Function>("surfaceEvent")?.call::<_, u8>((
                        provider,
                        event.property(),
                        event.name(),
                        element.as_str(),
                        data,
                        flags,
                        deadline.is_some(),
                    ))
                })
            {
                flags |= updated;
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
            self.call(index, TASK_LIMIT, |_, bridge| {
                bridge.get::<_, Function>("refreshSurface")?.call::<_, ()>((surface,))
            });
        }
    }

    pub fn handle(&mut self, task: Task) {
        match task {
            #[cfg(any(windows, test))]
            Task::ToolboxClick { owner, label } => {
                if let Some(index) = self
                    .loaded
                    .iter()
                    .position(|loaded| loaded.running && std::ptr::eq(loaded.plugin, owner) && owner.enabled())
                {
                    self.call(index, TASK_LIMIT, |_, bridge| {
                        bridge.get::<_, Function>("toolboxClick")?.call::<_, ()>((label,))
                    });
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
                    self.call(index, TASK_LIMIT, |_, bridge| {
                        bridge
                            .get::<_, Function>("after")?
                            .call::<_, ()>((event.as_str(), data.as_str()))
                    });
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
                        self.call(index, TASK_LIMIT, |_, bridge| {
                            bridge
                                .get::<_, Function>("surfaceFrame")?
                                .call::<_, ()>((window.to_string(), elements.as_str()))
                        });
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
                let data = serde_json::json!({
                    "target": targets.target.map(host::surface_target_json), "relatedTarget": targets.related.map(host::surface_target_json),
                    "clientX": x, "clientY": y, "button": input.button, "buttons": input.buttons, "detail": input.detail,
                    "ctrlKey": input.modifiers & 1 != 0, "altKey": input.modifiers & 2 != 0,
                    "shiftKey": input.modifiers & 4 != 0, "metaKey": input.modifiers & 8 != 0,
                }).to_string();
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
                let data = serde_json::json!({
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
                    self.call(index, TASK_LIMIT, |_, bridge| {
                        bridge
                            .get::<_, Function>("after")?
                            .call::<_, ()>((settings_api::CHANGE_EVENT, data.as_str()))
                    });
                }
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
                    self.call(index, TASK_LIMIT, |ctx, bridge| {
                        let done = bridge.get::<_, Function>("imageDone")?;
                        match result {
                            Err(err) => done.call::<_, ()>((id, err)),
                            Ok(Output::Bytes(bytes)) => done.call((id, (), TypedArray::new(ctx.clone(), bytes)?)),
                            Ok(Output::Frames(frames)) => {
                                let items = rquickjs::Array::new(ctx.clone())?;
                                for (i, frame) in frames.into_iter().enumerate() {
                                    let item = Object::new(ctx.clone())?;
                                    let (ms, divisor) = frame.delay().numer_denom_ms();
                                    item.set("delay", ms / divisor)?;
                                    let image = frame.into_buffer();
                                    item.set("width", image.width())?;
                                    item.set("height", image.height())?;
                                    item.set("data", TypedArray::new(ctx.clone(), image.into_raw())?)?;
                                    items.set(i, item)?;
                                }
                                done.call((id, (), items))
                            }
                        }
                    });
                }
            }
            Task::Settled { plugin, id, json } => {
                let is_file = serde_json::from_str::<Value>(&json)
                    .ok()
                    .is_some_and(|v| v["file"] == true);
                let ready = |loaded: &Loaded| loaded.plugin.name == plugin && (loaded.running || is_file);
                if let Some(index) = self.loaded.iter().position(ready) {
                    self.call(index, TASK_LIMIT, |_, bridge| {
                        bridge.get::<_, Function>("settled")?.call::<_, ()>((id, json.as_str()))
                    });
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
                    .position(|loaded| loaded.plugin.name == plugin && loaded.checked)
                    .and_then(|index| {
                        if !self.ensure_live(index) {
                            return None;
                        }
                        self.call(index, TASK_LIMIT, |_, bridge| {
                            let value: JsValue = match &check {
                                Some((key, value)) => bridge
                                    .get::<_, Function>("checkSetting")?
                                    .call((key.as_str(), value.as_str()))?,
                                None => bridge.get::<_, Function>("settingStates")?.call(())?,
                            };
                            Ok(value.as_string().and_then(|s| s.to_string().ok()))
                        })
                        .flatten()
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
                        if !self.ensure_live(index) {
                            return None;
                        }
                        self.call(index, TASK_LIMIT, |_, bridge| {
                            let value: JsValue = bridge.get::<_, Function>("renderUi")?.call((key.as_str(),))?;
                            Ok(value.as_string().and_then(|s| s.to_string().ok()))
                        })
                        .flatten()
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
                    && self.ensure_live(index)
                {
                    self.call(index, TASK_LIMIT, |_, bridge| {
                        bridge.get::<_, Function>("uiAction")?.call::<_, ()>((
                            key.as_str(),
                            action.as_str(),
                            value.as_deref(),
                        ))
                    });
                }
                let _ = reply.try_send(());
            }
            Task::LocalWsEvent { plugin, id, kind, data } => {
                if let Some(index) = self
                    .loaded
                    .iter()
                    .position(|loaded| loaded.plugin.name == plugin && loaded.running)
                {
                    self.call(index, TASK_LIMIT, |_, bridge| {
                        bridge.get::<_, Function>("localWsEvent")?.call::<_, ()>((
                            id as f64,
                            kind.as_str(),
                            data.as_str(),
                        ))
                    });
                }
            }
            Task::AudioEvent { plugin, id, kind, data } => {
                if let Some(index) = self
                    .loaded
                    .iter()
                    .position(|loaded| loaded.plugin.name == plugin && loaded.running)
                {
                    self.call(index, TASK_LIMIT, |_, bridge| {
                        bridge
                            .get::<_, Function>("audioEvent")?
                            .call::<_, ()>((id, kind, data.as_str()))
                    });
                }
            }
            Task::Wake => {}
        }
        self.run_audio();
    }

    // Processors of any plugin see a sound here, after the plugin that asked for it is done running.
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
                self.call(index, TASK_LIMIT, |_, bridge| {
                    bridge.get::<_, Function>("timer")?.call::<_, ()>((id,))
                });
            }
            self.run_audio();
        }
    }

    #[allow(dead_code)]
    pub fn run(&mut self, tasks: &Receiver<Task>) {
        self.run_inner(None, tasks);
    }

    pub fn run_prioritized(&mut self, high: &Receiver<Task>, tasks: &Receiver<Task>) {
        self.run_inner(Some(high), tasks);
    }

    fn drain_high(&mut self, high: Option<&Receiver<Task>>) -> bool {
        let Some(high) = high else {
            return false;
        };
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

    fn run_inner(&mut self, high: Option<&Receiver<Task>>, tasks: &Receiver<Task>) {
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
                    self.call(index, TASK_LIMIT, |_, bridge| {
                        bridge.get::<_, Function>("timer")?.call::<_, ()>((id,))
                    });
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

            if high.is_some() {
                super::clear_wake();
                if self.drain_high(high) {
                    continue;
                }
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
