use std::sync::mpsc::Receiver;

use super::engine::Engine;
use super::*;

use crate::api::settings_model::tests::LOCK;

struct Rig {
    engine: Engine,
    tasks: Receiver<Task>,
    home: std::path::PathBuf,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl Rig {
    fn new() -> Rig {
        let lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let home = std::env::temp_dir().join(format!("eq-bridge-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::env::set_var("EQUICORD_HOME", &home);
        let (sender, tasks) = channel();
        *TASKS.lock().unwrap() = Some(sender);
        Rig {
            engine: Engine::new().unwrap(),
            tasks,
            home,
            _lock: lock,
        }
    }

    fn load(&mut self, name: &str, body: &str) {
        self.engine
            .load(parse(&format!("// @name {name}\n// @enabled true\n{body}"), true).unwrap());
    }

    fn pump(&mut self) {
        while let Ok(task) = self.tasks.try_recv() {
            self.engine.handle(task);
        }
    }

    fn before(&mut self, event: &str, data: &str) -> Option<Verdict> {
        let (reply, answer) = sync_channel(1);
        let deadline = Instant::now() + BEFORE_LIMIT;
        self.engine.handle(Task::Before {
            event: event.to_owned(),
            data: data.to_owned(),
            deadline,
            reply,
        });
        answer.try_recv().ok()
    }

    fn after(&mut self, event: &str, data: &str) {
        self.engine.handle(Task::After {
            event: event.to_owned(),
            data: data.to_owned(),
        });
    }

    fn builtin(&mut self, name: &str) {
        let (_, code) = BUILTIN
            .iter()
            .find(|(_, code)| code.starts_with(&format!("// @name {name}\n")))
            .unwrap();
        settings_model::set(&format!("plugins.{name}.enabled"), true);
        self.engine.load(parse(code, false).unwrap());
    }

    fn send(&mut self, content: &str) -> String {
        let message = json!({ "channelId": "1", "content": content, "nonce": "2" }).to_string();
        let Some(Verdict::Replace(json)) = self.before("equicord:send", &message) else {
            panic!("send was not answered");
        };
        serde_json::from_str::<Value>(&json).unwrap()["content"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn storage(&self, name: &str) -> Value {
        let path = self.home.join("plugins-data").join(format!("{name}.json"));
        std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        *TASKS.lock().unwrap() = None;
        for plugin in plugins::all() {
            if plugin.name.starts_with("Test") {
                plugins::unregister(plugin.name);
            }
        }
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

#[test]
fn header_fields_are_parsed_and_bad_names_rejected() {
    let code = "// @name TestHeader\n// @description Does it.\n// @author some one 123\n// @author anon\n// @tags Chat, Fun ,\n// @enabled true\n\n(() => {})(); // @description Late";
    let source = parse(code, false).unwrap();
    assert_eq!(source.name, "TestHeader");
    assert_eq!(source.manifest["description"], "Does it.");
    assert_eq!((source.authors[0].name, source.authors[0].id), ("some one", 123));
    assert_eq!((source.authors[1].name, source.authors[1].id), ("anon", 0));
    assert!(source.enabled);
    assert_eq!(source.tags, ["Chat", "Fun"]);
    for bad in ["", "// @name ../x", "// @name a b", "(() => {})()"] {
        assert!(parse(bad, true).is_err());
    }
}

#[test]
fn before_handlers_chain_across_plugins_and_stop_when_disabled() {
    let mut rig = Rig::new();
    rig.load(
        "TestFirst",
        "equicord.definePlugin({ gatewayBefore: { TEST: d => ({ ...d, n: d.n + 1 }) } })",
    );
    rig.load(
        "TestSecond",
        "equicord.definePlugin({ gatewayBefore: { TEST: d => ({ ...d, n: d.n * 10 }) } })",
    );
    assert!(matches!(rig.before("TEST", r#"{"n":1}"#), Some(Verdict::Replace(json)) if json == r#"{"n":20}"#));
    assert!(matches!(rig.before("OTHER", "{}"), Some(Verdict::Pass)));

    settings_model::set("plugins.TestFirst.enabled", false);
    rig.engine.handle(Task::Setting("plugins.TestFirst.enabled".to_owned()));
    assert!(matches!(rig.before("TEST", r#"{"n":1}"#), Some(Verdict::Replace(json)) if json == r#"{"n":10}"#));
    settings_model::set("plugins.TestFirst.enabled", true);
    rig.engine.handle(Task::Setting("plugins.TestFirst.enabled".to_owned()));
    assert!(matches!(rig.before("TEST", r#"{"n":1}"#), Some(Verdict::Replace(json)) if json == r#"{"n":20}"#));
}

#[test]
fn a_plugin_that_is_off_gets_no_events_and_no_replies() {
    let mut rig = Rig::new();
    let off = "// @name TestOff
equicord.gateway.before('TEST_OFF', () => false); equicord.definePlugin({})";
    rig.engine.load(parse(off, true).unwrap());
    assert!(matches!(rig.before("TEST_OFF", "{}"), Some(Verdict::Pass)));

    rig.load(
        "TestReply",
        r#"equicord.definePlugin({ start() {
            equicord.RestAPI.get("/users/@me").catch(() => equicord.gateway.before("TEST_OFF", () => false));
        } })"#,
    );
    settings_model::set("plugins.TestReply.enabled", false);
    rig.engine.handle(Task::Setting("plugins.TestReply.enabled".to_owned()));
    rig.pump();
    assert!(matches!(rig.before("TEST_OFF", "{}"), Some(Verdict::Pass)));

    assert_eq!(crate::api::gateway::registered("TEST_OFF"), 1);
    rig.engine.handle(Task::Reload {
        name: "TestOff".to_owned(),
        source: None,
    });
    assert_eq!(crate::api::gateway::registered("TEST_OFF"), 0);
}

#[test]
fn returning_nothing_passes_and_false_drops() {
    let mut rig = Rig::new();
    rig.load("TestDrop", "equicord.definePlugin({ gatewayBefore: { A: d => { d.x = 1 }, B: () => false, C: () => { throw new Error('no') } } })");
    assert!(matches!(
        rig.before("A", r#"{"big":12345678901234567890}"#),
        Some(Verdict::Pass)
    ));
    assert!(matches!(rig.before("B", "{}"), Some(Verdict::Drop)));
    assert!(matches!(rig.before("C", "{}"), Some(Verdict::Pass)));
}

#[test]
fn plugins_cannot_see_each_other() {
    let mut rig = Rig::new();
    rig.load(
        "TestLeakA",
        "globalThis.secret = 1; Array.prototype.evil = 1; equicord.definePlugin({})",
    );
    rig.load(
        "TestLeakB",
        "equicord.definePlugin({ start() { equicord.storage.set('seen', [typeof secret, typeof [].evil, typeof host, equicord.name]) } })",
    );
    assert_eq!(
        rig.storage("TestLeakB")["seen"],
        json!(["undefined", "undefined", "undefined", "TestLeakB"])
    );
}

#[test]
fn a_plugin_that_fails_to_load_is_removed() {
    let mut rig = Rig::new();
    rig.load(
        "TestThrows",
        "equicord.gateway.on('TEST', () => {}); throw new Error('boom')",
    );
    rig.load("TestNever", "1");
    rig.load("TestSyntax", "equicord.definePlugin({");
    assert!(!plugins::all().iter().any(|plugin| plugin.name.starts_with("Test")));
    rig.load("TestFine", "equicord.definePlugin({})");
    assert!(plugins::all().iter().any(|plugin| plugin.name == "TestFine"));
}

#[test]
fn an_endless_loop_is_interrupted_and_stopped_after_three_strikes() {
    let mut rig = Rig::new();
    rig.load(
        "TestLoop",
        "equicord.definePlugin({ gatewayBefore: { TEST: () => { for (;;); } } })",
    );
    rig.load(
        "TestAfterLoop",
        "equicord.definePlugin({ gatewayBefore: { OTHER: () => false } })",
    );
    for _ in 0..3 {
        let started = Instant::now();
        assert!(matches!(rig.before("TEST", "{}"), Some(Verdict::Pass)));
        assert!(started.elapsed() < Duration::from_secs(1));
    }
    let started = Instant::now();
    assert!(matches!(rig.before("TEST", "{}"), Some(Verdict::Pass)));
    assert!(started.elapsed() < Duration::from_millis(50));
    assert!(matches!(rig.before("OTHER", "{}"), Some(Verdict::Drop)));
}

#[test]
fn work_left_in_promise_jobs_counts_against_the_time_limit() {
    let mut rig = Rig::new();
    rig.load(
        "TestJobs",
        "equicord.definePlugin({ gatewayBefore: { TEST: async () => { await null; for (;;); } } })",
    );
    for _ in 0..3 {
        let started = Instant::now();
        assert!(matches!(rig.before("TEST", "{}"), Some(Verdict::Pass)));
        assert!(started.elapsed() < Duration::from_secs(1));
    }
    let started = Instant::now();
    assert!(matches!(rig.before("TEST", "{}"), Some(Verdict::Pass)));
    assert!(started.elapsed() < Duration::from_millis(50));
    let log = std::fs::read_to_string(rig.home.join("equicord.log")).unwrap_or_default();
    assert_eq!(log.matches("a before handler returned a promise").count(), 1);
    assert_eq!(log.matches("TestJobs: stopped until the next restart").count(), 1);
}

#[test]
fn jobs_that_queue_themselves_again_end_with_the_time_limit() {
    let mut rig = Rig::new();
    rig.load(
        "TestChain",
        "equicord.definePlugin({ gatewayBefore: { TEST: () => { const again = () => Promise.resolve().then(again); again(); } } })",
    );
    let started = Instant::now();
    assert!(matches!(rig.before("TEST", "{}"), Some(Verdict::Pass)));
    assert!(started.elapsed() < Duration::from_secs(1));
    let log = std::fs::read_to_string(rig.home.join("equicord.log")).unwrap_or_default();
    assert_eq!(log.matches("TestChain: took too long and was interrupted").count(), 1);
}

#[test]
fn jobs_a_plugin_queues_while_loading_run_inside_its_own_load() {
    let mut rig = Rig::new();
    rig.load(
        "TestTop",
        "for (const _ of [1, 2, 3]) Promise.resolve().then(() => { for (;;); }); equicord.definePlugin({})",
    );
    rig.load(
        "TestNext",
        "equicord.definePlugin({ gatewayBefore: { TEST: () => false } })",
    );
    let started = Instant::now();
    assert!(matches!(rig.before("TEST", "{}"), Some(Verdict::Drop)));
    assert!(started.elapsed() < Duration::from_millis(50));
    let log = std::fs::read_to_string(rig.home.join("equicord.log")).unwrap_or_default();
    assert_eq!(
        log.matches("TestTop: failed to load: the work it queued while loading took too long")
            .count(),
        1
    );
    assert_eq!(log.matches("TestNext: took too long").count(), 0);
}

#[test]
fn a_late_request_is_skipped() {
    let mut rig = Rig::new();
    rig.load(
        "TestLate",
        "equicord.definePlugin({ gatewayBefore: { TEST: () => false } })",
    );
    let (reply, answer) = sync_channel(1);
    let deadline = Instant::now() - Duration::from_millis(1);
    rig.engine.handle(Task::Before {
        event: "TEST".to_owned(),
        data: "{}".to_owned(),
        deadline,
        reply,
    });
    assert!(answer.try_recv().is_err());
}

#[test]
fn settings_have_types_defaults_and_change_handlers() {
    let mut rig = Rig::new();
    rig.load(
        "TestSettings",
        r#"
        const { OptionType: T } = equicord;
        const settings = equicord.definePluginSettings({
            someFlag: { type: T.BOOLEAN, description: "Flag.", default: true, onChange: v => equicord.storage.set("changed", v) },
            size: { type: T.NUMBER, default: 4 },
            mode: { type: T.SELECT, options: [{ label: "A", value: "a" }, { label: "B", value: "b", default: true }] },
            note: { type: T.STRING, hidden: true },
        });
        equicord.definePlugin({ settings, start() { equicord.storage.set("store", { ...settings.store }); settings.store.size = 9 } });
        "#,
    );
    let plugin = plugins::all()
        .into_iter()
        .find(|plugin| plugin.name == "TestSettings")
        .unwrap();
    assert_eq!(plugin.settings[0].label, "Some Flag");
    assert_eq!(plugin.settings[0].key, "plugins.TestSettings.someFlag");
    assert_eq!(plugin.settings[2].choices.list().len(), 2);
    assert!(plugin.settings[3].hidden);
    assert_eq!(
        rig.storage("TestSettings")["store"],
        json!({ "someFlag": true, "size": 4, "mode": "b", "note": "" })
    );
    assert_eq!(plugin.settings[1].value(), 9);

    settings_model::set("plugins.TestSettings.someFlag", false);
    rig.engine
        .handle(Task::Setting("plugins.TestSettings.someFlag".to_owned()));
    assert_eq!(rig.storage("TestSettings")["changed"], false);
}

#[test]
fn a_plugin_reads_and_writes_only_values_its_setting_accepts() {
    let mut rig = Rig::new();
    settings_model::put("plugins.TestValid.flag", json!(0));
    settings_model::put("plugins.TestValid.mode", json!("gone"));
    settings_model::put("plugins.TestValid.odd", json!(0.3));
    rig.load(
        "TestValid",
        r#"
        const { OptionType: T } = equicord;
        const settings = equicord.definePluginSettings({
            flag: { type: T.BOOLEAN, default: true },
            mode: { type: T.SELECT, options: [{ label: "A", value: "a", default: true }, { label: "B", value: "b" }] },
            level: { type: T.SLIDER, markers: [0, 50, 100], default: 50 },
            size: { type: T.SELECT, options: [{ label: "Small", value: 16, default: true }, { label: "Large", value: 32 }] },
            odd: { type: T.SLIDER, markers: [0, 1], default: 0.8 },
        });
        equicord.definePlugin({ settings, start() {
            const read = { ...settings.store };
            let refused = 0;
            try { settings.store.mode = "c" } catch { refused++ }
            try { settings.store.size = 20 } catch { refused++ }
            settings.store.size = 32;
            settings.store.flag = false;
            settings.store.level = 30;
            equicord.storage.set("out", { read, refused, after: { ...settings.store } });
        } });
        "#,
    );
    assert_eq!(
        rig.storage("TestValid")["out"],
        json!({
            "read": { "flag": true, "mode": "a", "level": 50, "size": 16, "odd": 0.3 },
            "refused": 2,
            "after": { "flag": false, "mode": "a", "level": 30, "size": 32, "odd": 0.3 },
        })
    );
}

#[test]
fn promises_timers_and_requests_settle() {
    let mut rig = Rig::new();
    rig.load(
        "TestAsync",
        r#"equicord.definePlugin({
            async start() {
                await null;
                equicord.storage.set("micro", true);
                try { await equicord.RestAPI.get({ url: "/users/@me", query: { a: "b c" } }) } catch (e) { equicord.storage.set("error", e.message) }
                await new Promise(resolve => setTimeout(resolve, 1));
                equicord.storage.set("timer", true);
            },
        })"#,
    );
    assert_eq!(rig.storage("TestAsync")["micro"], true);
    rig.pump();
    assert!(rig.storage("TestAsync")["error"].is_string());
    let (sender, tasks) = channel::<Task>();
    let close = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        drop(sender);
    });
    rig.engine.run(&tasks);
    close.join().unwrap();
    assert_eq!(rig.storage("TestAsync")["timer"], true);
}

#[test]
fn absolute_urls_are_rejected() {
    let mut rig = Rig::new();
    rig.load(
        "TestUrls",
        r#"equicord.definePlugin({
            async start() {
                const failed = [];
                for (const url of ["https://example.com", "//example.com", "users"]) {
                    try { await equicord.RestAPI.get(url) } catch (e) { failed.push(e.constructor.name) }
                }
                equicord.storage.set("failed", failed);
            },
        })"#,
    );
    assert_eq!(
        rig.storage("TestUrls")["failed"],
        json!(["TypeError", "TypeError", "TypeError"])
    );
}

#[test]
fn natives_return_values_and_throw_errors() {
    let mut rig = Rig::new();
    plugins::natives::register("testAdd", |args| {
        let sum = args
            .as_array()
            .ok_or("no arguments")?
            .iter()
            .map(|n| n.as_i64().ok_or("not a number"))
            .sum::<Result<i64, _>>()?;
        Ok(json!(sum))
    });
    rig.load(
        "TestNative",
        r#"equicord.definePlugin({ start() {
            let error;
            try { equicord.native.testAdd("x") } catch (e) { error = e.message }
            equicord.storage.set("out", [equicord.native.testAdd(1, 2), error]);
        } })"#,
    );
    assert_eq!(rig.storage("TestNative")["out"], json!([3, "not a number"]));
}

#[test]
fn after_handlers_see_every_event_they_asked_for() {
    let mut rig = Rig::new();
    rig.load(
        "TestAfter",
        r#"let n = 0; equicord.definePlugin({ gateway: {
            A() { equicord.storage.set("a", ++n) },
            "*"(d, event) { equicord.storage.set("last", event) },
        } })"#,
    );
    rig.after("A", "{}");
    rig.after("B", "{}");
    assert_eq!(rig.storage("TestAfter"), json!({ "a": 1, "last": "B" }));
}

#[test]
fn a_dropped_engine_takes_its_gateway_handlers_with_it() {
    const FRAME: &[u8] = br#"{"t":"TEST_LEFTOVER","s":1,"op":0,"d":{}}"#;
    let mut rig = Rig::new();
    rig.load("TestLeftover", r#"equicord.definePlugin({ gateway: { "*"() {} } })"#);
    assert!(crate::api::gateway::inbound(FRAME).is_some());
    drop(std::mem::replace(&mut rig.engine, Engine::new().unwrap()));
    assert!(crate::api::gateway::inbound(FRAME).is_none());
}

#[test]
fn a_frame_goes_through_the_bus_into_js_and_back() {
    let rig = Rig::new();
    let (sender, tasks) = channel();
    *TASKS.lock().unwrap() = Some(sender);
    let engine = std::thread::spawn(move || {
        let mut engine = Engine::new().unwrap();
        engine.load(parse("// @name TestFrame\n// @enabled true\nequicord.definePlugin({ gatewayBefore: { TEST_FRAME: d => ({ ...d, seen: true }) } })", true).unwrap());
        engine.run(&tasks);
    });
    let frame = br#"{"t":"TEST_FRAME","s":1,"op":0,"d":{"a":1}}"#;
    let mut out = None;
    for _ in 0..100 {
        out = crate::api::gateway::inbound(frame).and_then(|dispatch| dispatch.frame);
        if out.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let out: Value = serde_json::from_slice(&out.unwrap()).unwrap();
    assert_eq!(out["d"], json!({ "a": 1, "seen": true }));
    *TASKS.lock().unwrap() = None;
    engine.join().unwrap();
    drop(rig);
}

#[test]
fn a_named_and_a_wildcard_handler_each_run_once_per_frame() {
    let rig = Rig::new();
    let (sender, tasks) = channel();
    *TASKS.lock().unwrap() = Some(sender);
    let engine = std::thread::spawn(move || {
        let mut engine = Engine::new().unwrap();
        engine.load(parse("// @name TestOnce\n// @enabled true\nequicord.definePlugin({ gatewayBefore: { TEST_ONCE: d => ({ n: d.n + 1 }), '*': d => ({ n: d.n * 10 }) } })", true).unwrap());
        engine.run(&tasks);
    });
    let frame = br#"{"t":"TEST_ONCE","s":1,"op":0,"d":{"n":1}}"#;
    let mut out = None;
    for _ in 0..100 {
        out = crate::api::gateway::inbound(frame).and_then(|dispatch| dispatch.frame);
        if out.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let out: Value = serde_json::from_slice(&out.unwrap()).unwrap();
    assert_eq!(out["d"], json!({ "n": 20 }));
    send(Task::Reload {
        name: "TestOnce".to_owned(),
        source: None,
    });
    *TASKS.lock().unwrap() = None;
    engine.join().unwrap();
    drop(rig);
}

#[test]
fn bundled_plugins_load_and_start() {
    let mut rig = Rig::new();
    for (label, code) in BUILTIN {
        let source = parse(code, false).unwrap();
        let (name, key) = (source.name.clone(), format!("plugins.{}.enabled", source.name));
        rig.engine.load(source);
        assert!(
            plugins::all().iter().any(|plugin| plugin.name == name),
            "{label} did not load"
        );
        settings_model::set(&key, true);
        rig.engine.handle(Task::Setting(key));
        plugins::unregister(&name);
    }
}

#[test]
fn typing_is_hidden_per_place() {
    let mut rig = Rig::new();
    let (_, code) = BUILTIN
        .iter()
        .find(|(label, _)| label.starts_with("noTypingIndicators"))
        .unwrap();
    settings_model::set("plugins.NoTypingIndicators.enabled", true);
    rig.engine.load(parse(code, false).unwrap());
    assert!(matches!(
        rig.before("TYPING_START", r#"{"guild_id":"1"}"#),
        Some(Verdict::Drop)
    ));
    assert!(matches!(rig.before("TYPING_START", "{}"), Some(Verdict::Drop)));
    settings_model::set("plugins.NoTypingIndicators.servers", false);
    assert!(matches!(
        rig.before("TYPING_START", r#"{"guild_id":"1"}"#),
        Some(Verdict::Pass)
    ));
    assert!(matches!(rig.before("TYPING_START", "{}"), Some(Verdict::Drop)));
    plugins::unregister("NoTypingIndicators");
}

#[test]
fn silent_typing_follows_its_setting_and_the_plugin_switch() {
    static CALLS: Mutex<Vec<bool>> = Mutex::new(Vec::new());
    let mut rig = Rig::new();
    plugins::natives::register("setSilentTyping", |args| {
        CALLS
            .lock()
            .unwrap()
            .push(args[0].as_bool().ok_or("expected a boolean")?);
        Ok(Value::Null)
    });
    let (_, code) = BUILTIN
        .iter()
        .find(|(label, _)| label.starts_with("silentTyping"))
        .unwrap();
    settings_model::set("plugins.SilentTyping.enabled", true);
    rig.engine.load(parse(code, false).unwrap());
    settings_model::set("plugins.SilentTyping.isEnabled", false);
    rig.engine
        .handle(Task::Setting("plugins.SilentTyping.isEnabled".to_owned()));
    settings_model::set("plugins.SilentTyping.isEnabled", true);
    rig.engine
        .handle(Task::Setting("plugins.SilentTyping.isEnabled".to_owned()));
    settings_model::set("plugins.SilentTyping.enabled", false);
    rig.engine
        .handle(Task::Setting("plugins.SilentTyping.enabled".to_owned()));
    assert_eq!(*CALLS.lock().unwrap(), [true, false, true, false]);
    plugins::unregister("SilentTyping");
}

#[test]
fn reload_replaces_a_plugin_and_unload_removes_it() {
    let mut rig = Rig::new();
    rig.load(
        "TestReload",
        "equicord.definePlugin({ gatewayBefore: { TEST: () => false } })",
    );
    assert!(matches!(rig.before("TEST", "{}"), Some(Verdict::Drop)));
    let code =
        "// @name TestReload\n// @enabled true\nequicord.definePlugin({ gatewayBefore: { OTHER: () => false } })";
    rig.engine.handle(Task::Reload {
        name: "TestReload".to_owned(),
        source: Some(parse(code, true).unwrap()),
    });
    assert!(matches!(rig.before("TEST", "{}"), Some(Verdict::Pass)));
    assert!(matches!(rig.before("OTHER", "{}"), Some(Verdict::Drop)));
    rig.engine.handle(Task::Reload {
        name: "TestReload".to_owned(),
        source: None,
    });
    assert!(matches!(rig.before("OTHER", "{}"), Some(Verdict::Pass)));
    assert!(!plugins::all().iter().any(|plugin| plugin.name == "TestReload"));
}

#[test]
fn message_handlers_rewrite_and_cancel() {
    let mut rig = Rig::new();
    rig.load(
        "TestMessages",
        r#"equicord.definePlugin({
            onBeforeMessageSend: (channelId, message) => message.content === "stop" ? { cancel: true } : void (message.content += channelId),
            onBeforeMessageEdit: (channelId, messageId, message) => message.content === "stop" ? { cancel: true } : void (message.content += messageId),
        })"#,
    );
    let send = |content: &str| json!({ "channelId": "1", "content": content, "nonce": "3" }).to_string();
    let edit = |content: &str| json!({ "channelId": "1", "messageId": "2", "content": content }).to_string();
    assert!(matches!(rig.before("equicord:send", &send("hi")), Some(Verdict::Replace(json)) if json == send("hi1")));
    assert!(matches!(
        rig.before("equicord:send", &send("stop")),
        Some(Verdict::Drop)
    ));
    assert!(matches!(rig.before("equicord:edit", &edit("hi")), Some(Verdict::Replace(json)) if json == edit("hi2")));
    assert!(matches!(
        rig.before("equicord:edit", &edit("stop")),
        Some(Verdict::Drop)
    ));
}

#[test]
fn signature_is_appended_while_enabled() {
    let mut rig = Rig::new();
    rig.builtin("Signature");
    assert_eq!(rig.send("hi"), "hi\n> a chronic discord user");
    settings_model::put("plugins.Signature.textHeader", json!(""));
    assert_eq!(rig.send("hi"), "hi\na chronic discord user");
    settings_model::set("plugins.Signature.isEnabled", false);
    assert_eq!(rig.send("hi"), "hi");
    plugins::unregister("Signature");
}

#[test]
fn talk_in_reverse_reverses_messages() {
    let mut rig = Rig::new();
    rig.builtin("TalkInReverse");
    assert_eq!(rig.send("hello there"), "ereht olleh");
    plugins::unregister("TalkInReverse");
}

#[test]
fn write_upper_case_skips_blocked_words() {
    let mut rig = Rig::new();
    rig.builtin("WriteUpperCase");
    assert_eq!(
        rig.send("hi. ok sure! yes?  https://x.com"),
        "Hi. ok sure! Yes?  https://x.com"
    );
    plugins::unregister("WriteUpperCase");
}

#[test]
fn unindent_trims_code_blocks_on_send_and_edit() {
    let mut rig = Rig::new();
    rig.builtin("Unindent");
    assert_eq!(
        rig.send("see ```js\n    a();\n      b();\n```"),
        "see ```js\na();\n  b();\n```"
    );
    assert_eq!(rig.send("`  x`"), "`  x`");
    let edit = json!({ "channelId": "1", "messageId": "2", "content": "```\n\tx\n```" }).to_string();
    assert!(matches!(
        rig.before("equicord:edit", &edit),
        Some(Verdict::Replace(json)) if serde_json::from_str::<Value>(&json).unwrap() == json!({ "channelId": "1", "messageId": "2", "content": "```\nx\n```" })
    ));
    plugins::unregister("Unindent");
}

#[test]
fn ingtoninator_suffixes_the_only_legal_word() {
    let mut rig = Rig::new();
    rig.builtin("Ingtoninator");
    assert_eq!(rig.send("hello world"), "hello worldington");
    assert_eq!(rig.send("SING a"), "SINGTON a");
    assert_eq!(rig.send("i https://example.com/path"), "i https://example.com/path");
    settings_model::set("plugins.Ingtoninator.isEnabled", false);
    assert_eq!(rig.send("world"), "world");
    plugins::unregister("Ingtoninator");
}

#[test]
fn polish_wording_follows_its_settings() {
    let mut rig = Rig::new();
    rig.builtin("PolishWording");
    assert_eq!(rig.send("Dont do that, `dont`"), "Don't do that, `dont`");
    settings_model::set("plugins.PolishWording.fixCapitalization", true);
    settings_model::set("plugins.PolishWording.fixPunctuation", true);
    settings_model::set("plugins.PolishWording.expandContractions", true);
    assert_eq!(
        rig.send("i think im fine? yes\nsee https://x.com"),
        "I think I am fine? Yes.\nSee https://x.com"
    );
    settings_model::set("plugins.PolishWording.quickDisable", true);
    assert_eq!(rig.send("dont"), "dont");
    plugins::unregister("PolishWording");
}

#[test]
fn silenced_users_lose_their_mentions() {
    let mut rig = Rig::new();
    rig.builtin("SilenceUsers");
    let message = |author: &str| {
        json!({ "author": { "id": author }, "content": "@everyone", "mention_everyone": true, "mention_roles": ["3"], "mentions": [{ "id": "4" }] }).to_string()
    };
    assert!(matches!(
        rig.before("MESSAGE_CREATE", &message("1")),
        Some(Verdict::Pass)
    ));
    settings_model::put("plugins.SilenceUsers.mutedUserIds", json!("2, 1"));
    let Some(Verdict::Replace(json)) = rig.before("MESSAGE_CREATE", &message("1")) else {
        panic!("message was not rewritten");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&json).unwrap(),
        json!({ "author": { "id": "1" }, "content": "@everyone", "mention_everyone": false, "mention_roles": [], "mentions": [] })
    );
    assert!(matches!(
        rig.before("MESSAGE_UPDATE", &message("1")),
        Some(Verdict::Replace(_))
    ));
    assert!(matches!(
        rig.before("MESSAGE_CREATE", &message("3")),
        Some(Verdict::Pass)
    ));
    plugins::unregister("SilenceUsers");
}

#[test]
fn ignored_calls_do_not_ring() {
    let mut rig = Rig::new();
    rig.builtin("IgnoreCalls");
    rig.pump();
    rig.after("READY", r#"{"user":{"id":"5"}}"#);
    settings_model::put("plugins.IgnoreCalls.permanentlyIgnoredUsers", json!("10, 11"));
    let call = |channel: &str| json!({ "channel_id": channel, "message_id": "1", "ringing": ["5", "6"] }).to_string();
    for event in ["CALL_CREATE", "CALL_UPDATE"] {
        assert!(matches!(
            rig.before(event, &call("11")),
            Some(Verdict::Replace(json)) if serde_json::from_str::<Value>(&json).unwrap() == json!({ "channel_id": "11", "message_id": "1", "ringing": ["6"] })
        ));
    }
    assert!(matches!(rig.before("CALL_CREATE", &call("12")), Some(Verdict::Pass)));
    plugins::unregister("IgnoreCalls");
}

#[test]
fn message_notifier_toasts_chosen_users() {
    static TOASTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut rig = Rig::new();
    plugins::natives::register("showToast", |args| {
        TOASTS
            .lock()
            .unwrap()
            .push(args[0].as_str().ok_or("expected a string")?.to_owned());
        Ok(Value::Null)
    });
    settings_model::put("plugins.MessageNotifier.users", json!("1, 2"));
    rig.builtin("MessageNotifier");
    let message = |kind: u8, author: Value| json!({ "type": kind, "author": author }).to_string();
    rig.after(
        "MESSAGE_CREATE",
        &message(0, json!({ "id": "1", "username": "one", "global_name": "One" })),
    );
    rig.after(
        "MESSAGE_CREATE",
        &message(0, json!({ "id": "2", "username": "two", "global_name": null })),
    );
    rig.after("MESSAGE_CREATE", &message(19, json!({ "id": "1", "username": "one" })));
    rig.after("MESSAGE_CREATE", &message(0, json!({ "id": "3", "username": "three" })));
    assert_eq!(*TOASTS.lock().unwrap(), ["One sent a message", "two sent a message"]);
    plugins::unregister("MessageNotifier");
}
