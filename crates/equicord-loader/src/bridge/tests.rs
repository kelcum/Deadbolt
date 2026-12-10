use std::sync::mpsc::Receiver;

use discord_types::shared::channel::ChannelType;
use discord_types::shared::gateway;
use discord_types::shared::message::{MessageFlags, MessageType};
use discord_types::shared::relationship::RelationshipType;

use super::engine::Engine;
use super::*;

use crate::api::settings_model::tests::Home;

struct Rig {
    engine: Engine,
    tasks: Receiver<Task>,
    home: Home,
}

impl Rig {
    fn new() -> Rig {
        let home = Home::new("bridge");
        STALLED.store(false, Ordering::Relaxed);
        let (sender, tasks) = channel();
        *TASKS.lock().unwrap() = Some(sender);
        Rig {
            engine: Engine::new().unwrap(),
            tasks,
            home,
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

    fn log(&self) -> String {
        std::fs::read_to_string(self.home.join("equicord.log")).unwrap_or_default()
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
fn a_loop_among_many_listeners_is_still_stopped_after_three_strikes() {
    let mut rig = Rig::new();
    rig.load(
        "TestCrowdLoop",
        "equicord.definePlugin({ gatewayBefore: { CROWD: () => { for (;;); } } })",
    );
    for name in ["TestCrowdA", "TestCrowdB", "TestCrowdC", "TestCrowdD", "TestCrowdE"] {
        rig.load(name, "equicord.definePlugin({ gatewayBefore: { CROWD: () => {} } })");
    }
    for _ in 0..4 {
        rig.before("CROWD", "{}");
    }
    let log = rig.log();
    assert_eq!(
        log.matches("TestCrowdLoop: took too long and was interrupted").count(),
        3
    );
    assert_eq!(log.matches("TestCrowdLoop: stopped until the next restart").count(), 1);
    assert_eq!(log.matches("not counted against it").count(), 0);
}

#[test]
fn a_loop_starved_by_another_plugin_gets_no_strike_and_is_stopped_after_ten_in_a_row() {
    let mut rig = Rig::new();
    rig.load(
        "TestGreedy",
        "equicord.definePlugin({ gatewayBefore: { SHORT: () => { const end = Date.now() + 60; while (Date.now() < end); } } })",
    );
    rig.load(
        "TestStarved",
        "equicord.definePlugin({ gatewayBefore: { SHORT: () => { for (;;); } } })",
    );
    for _ in 0..9 {
        rig.before("SHORT", "{}");
    }
    let log = rig.log();
    assert_eq!(log.matches("TestStarved: stopped until the next restart").count(), 0);
    rig.before("SHORT", "{}");
    let started = Instant::now();
    rig.before("SHORT", "{}");
    assert!(started.elapsed() < Duration::from_millis(95));
    let log = rig.log();
    assert_eq!(log.matches("TestStarved: took too long and was interrupted").count(), 0);
    assert_eq!(
        log.matches("TestStarved: interrupted before it had run for 50 ms")
            .count(),
        1
    );
    assert_eq!(
        log.matches("TestStarved: stopped until the next restart, it was interrupted 10 times in a row")
            .count(),
        1
    );
    assert_eq!(log.matches("TestGreedy: stopped").count(), 0);
}

#[test]
fn after_events_past_the_queue_bound_are_dropped_and_counted() {
    let rig = Rig::new();
    *DROPS_REPORTED.lock().unwrap() = None;
    AFTER_DROPPED.store(0, Ordering::Relaxed);
    AFTER_QUEUED.store(AFTER_QUEUE, Ordering::Relaxed);
    send_after("TEST", "{}");
    send_after("TEST", "{}");
    assert!(rig.tasks.try_recv().is_err());
    assert_eq!(AFTER_DROPPED.load(Ordering::Relaxed), 2);

    after_taken();
    assert_eq!(AFTER_QUEUED.load(Ordering::Relaxed), AFTER_QUEUE - 1);
    assert_eq!(AFTER_DROPPED.load(Ordering::Relaxed), 0);
    send_after("TEST", "{}");
    assert!(matches!(rig.tasks.try_recv(), Ok(Task::After { .. })));
    assert_eq!(AFTER_QUEUED.load(Ordering::Relaxed), AFTER_QUEUE);

    send_after("TEST", "{}");
    after_taken();
    assert_eq!(AFTER_DROPPED.load(Ordering::Relaxed), 1);
    AFTER_QUEUED.store(1, Ordering::Relaxed);
    after_taken();
    assert_eq!(AFTER_QUEUED.load(Ordering::Relaxed), 0);
    assert_eq!(AFTER_DROPPED.load(Ordering::Relaxed), 0);
    let log = rig.log();
    assert_eq!(
        log.matches("plugins: 2 events never reached plugins, 4096 were already waiting")
            .count(),
        1
    );
    assert_eq!(
        log.matches("plugins: 1 events never reached plugins, 4096 were already waiting")
            .count(),
        1
    );
}

#[test]
fn a_thread_that_does_not_answer_stops_holding_gateway_data_until_it_runs_again() {
    let mut rig = Rig::new();
    let began = Instant::now();
    assert!(matches!(ask("TEST", "{}"), Verdict::Pass));
    assert!(began.elapsed() >= BEFORE_LIMIT);
    assert!(matches!(rig.tasks.try_recv(), Ok(Task::Before { .. })));
    assert!(matches!(rig.tasks.try_recv(), Ok(Task::Alive)));

    let began = Instant::now();
    assert!(matches!(ask("TEST", "{}"), Verdict::Pass));
    assert!(matches!(ask("TEST", "{}"), Verdict::Pass));
    assert!(began.elapsed() < BEFORE_LIMIT);
    assert!(rig.tasks.try_recv().is_err());

    send(Task::Alive);
    *TASKS.lock().unwrap() = None;
    rig.engine.run(&rig.tasks);
    assert!(!STALLED.load(Ordering::Relaxed));
    let log = rig.log();
    assert_eq!(log.matches("gateway: plugins took too long on TEST").count(), 1);
    assert_eq!(log.matches("plugins: the JS thread answers again").count(), 1);
}

#[test]
fn the_engine_gives_a_taken_after_event_its_queue_slot_back() {
    let mut rig = Rig::new();
    AFTER_QUEUED.store(0, Ordering::Relaxed);
    send_after("TEST", "{}");
    assert_eq!(AFTER_QUEUED.load(Ordering::Relaxed), 1);
    *TASKS.lock().unwrap() = None;
    rig.engine.run(&rig.tasks);
    assert_eq!(AFTER_QUEUED.load(Ordering::Relaxed), 0);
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
    let log = rig.log();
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
    let log = rig.log();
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
    let log = rig.log();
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
fn new_setting_types_keep_their_defaults_and_save_changes_inside_values() {
    use crate::api::settings_model::Kind;
    let mut rig = Rig::new();
    settings_model::put("plugins.TestTypes.big", json!("x"));
    rig.load(
        "TestTypes",
        r##"
        const { OptionType: T } = equicord;
        const settings = equicord.definePluginSettings({
            big: { type: T.BIGINT, default: 12345678901234567890n },
            data: { type: T.CUSTOM, default: { seen: [] } },
            words: { type: T.LIST, default: ["a"], placeholder: "Word" },
            pairs: { type: T.KEYVALUE, valuePlaceholder: "Value" },
            note: { type: T.STRING, multiline: true, displayName: "Long note" },
            tint: { type: T.COLOR, default: "#5865f2" },
            combo: { type: T.KEYBIND, default: "ctrl+k" },
            run: { type: T.BUTTON, label: "Run", danger: true, onClick() { equicord.storage.set("clicked", this.store.combo) } },
            hint: { type: T.INFO, description: "Careful.", color: "#f00" },
        });
        equicord.definePlugin({ settings, start() {
            const read = { ...settings.store };
            read.big = typeof read.big + " " + read.big;
            settings.store.big = 7n;
            settings.store.data.seen.push("x");
            settings.store.words.push("b");
            settings.store.pairs = [["k", "v"]];
            equicord.storage.set("read", read);
        } });
        "##,
    );
    let plugin = plugins::named("TestTypes").unwrap();
    let kinds: Vec<Kind> = plugin.settings.iter().map(|setting| setting.kind).collect();
    assert_eq!(
        kinds,
        [
            Kind::BigInt,
            Kind::Custom,
            Kind::List,
            Kind::KeyValue {
                value_placeholder: "Value"
            },
            Kind::Textarea,
            Kind::Color,
            Kind::Keybind,
            Kind::Button {
                label: "Run",
                danger: true
            },
            Kind::Info { color: Some("#f00") },
        ]
    );
    assert_eq!(
        (plugin.settings[2].placeholder, plugin.settings[4].label),
        ("Word", "Long note")
    );
    assert_eq!(
        rig.storage("TestTypes")["read"],
        json!({
            "big": "bigint 12345678901234567890", "data": { "seen": [] }, "words": ["a"], "pairs": [],
            "note": "", "tint": "#5865f2", "combo": "ctrl+k",
        })
    );
    let value = |key: &str| settings_model::value(&format!("plugins.TestTypes.{key}"));
    assert_eq!(value("big"), Some(json!("7")));
    assert_eq!(value("data"), Some(json!({ "seen": ["x"] })));
    assert_eq!(value("words"), Some(json!(["a", "b"])));
    assert_eq!(value("pairs"), Some(json!([["k", "v"]])));
    assert!(!plugins::setting_keys()
        .iter()
        .any(|(key, _)| key.ends_with(".run") || key.ends_with(".hint")));

    rig.engine.handle(Task::Ui(plugin_ui::Ask::Click {
        plugin: "TestTypes".to_owned(),
        key: "plugins.TestTypes.run".to_owned(),
    }));
    assert_eq!(rig.storage("TestTypes")["clicked"], "ctrl+k");
}

#[test]
fn hidden_and_disabled_functions_and_is_valid_answer_for_their_settings() {
    let mut rig = Rig::new();
    rig.load(
        "TestChecks",
        r#"
        const { OptionType: T } = equicord;
        const settings = equicord.definePluginSettings({
            on: { type: T.BOOLEAN, default: false },
            name: { type: T.STRING, hidden() { return !this.store.on }, isValid: v => v.length > 2 || "Too short." },
            size: { type: T.NUMBER, disabled() { return !this.store.on }, isValid: v => v > 0 },
        });
        equicord.definePlugin({ settings });
        "#,
    );
    let flags = |key: &str| plugin_ui::flags(&format!("plugins.TestChecks.{key}"));
    assert!(flags("name").hidden && !flags("name").disabled);
    assert!(flags("size").disabled && !flags("size").hidden);
    assert!(plugins::named("TestChecks").unwrap().settings[1].validated);

    settings_model::set("plugins.TestChecks.on", true);
    rig.engine.handle(Task::Setting("plugins.TestChecks.on".to_owned()));
    assert!(!flags("name").hidden && !flags("size").disabled);

    let validate = |key: &str, value: Value| {
        Task::Ui(plugin_ui::Ask::Validate {
            plugin: "TestChecks".to_owned(),
            key: format!("plugins.TestChecks.{key}"),
            value,
        })
    };
    rig.engine.handle(validate("name", json!("ab")));
    assert_eq!(flags("name").error.as_deref(), Some("Too short."));
    assert_eq!(settings_model::value("plugins.TestChecks.name"), None);
    rig.engine.handle(validate("size", json!(0)));
    assert_eq!(flags("size").error.as_deref(), Some("Invalid input provided"));
    rig.engine.handle(validate("name", json!("abc")));
    assert_eq!(flags("name").error, None);
    assert_eq!(settings_model::value("plugins.TestChecks.name"), Some(json!("abc")));
}

#[test]
fn a_plugin_modal_opens_updates_and_reports_changes_clicks_and_closing() {
    use plugin_ui::{Ask, Part};
    let mut rig = Rig::new();
    plugin_ui::connect(|ask| {
        send(Task::Ui(ask));
    });
    plugin_ui::connect_view(|_| Ok(()));
    rig.load(
        "TestModal",
        r#"equicord.definePlugin({ start() {
            const seen = [];
            const save = () => equicord.storage.set("seen", seen);
            const body = [
                { type: "list", displayName: "Words", value: ["a"], onChange: v => { seen.push(v); save() } },
                { type: "button", label: "Go", onClick: () => { seen.push("go"); save() } },
                { type: "log", lines: ["one"] },
            ];
            const modal = equicord.modal.open({
                title: "Log",
                body,
                buttons: [{ label: "Keep", onClick: () => false }, { label: "Done" }],
                onClose: () => { seen.push("closed"); save() },
            });
            modal.update({ body: [body[0], body[1], { type: "log", lines: ["one", "two"] }] });
            let error;
            try { equicord.modal.open({ title: "Bad", body: [{ type: "video" }] }) } catch (e) { error = e.message }
            equicord.storage.set("error", error);
        } })"#,
    );
    assert_eq!(
        rig.storage("TestModal")["error"],
        "a modal can't show a part of type \"video\""
    );
    let modal = plugin_ui::modal().unwrap();
    assert_eq!(
        (modal.title.as_str(), modal.parts.len(), modal.buttons.len()),
        ("Log", 3, 2)
    );
    assert_eq!(
        modal.parts[2],
        Part::Log {
            lines: vec!["one".to_owned(), "two".to_owned()],
            height: 300.0,
        }
    );

    let (plugin, id) = ("TestModal".to_owned(), modal.id);
    rig.engine.handle(Task::Ui(Ask::Part {
        plugin: plugin.clone(),
        id,
        index: 0,
        value: Some(json!(["b"])),
    }));
    rig.engine.handle(Task::Ui(Ask::Part {
        plugin: plugin.clone(),
        id,
        index: 1,
        value: None,
    }));
    rig.engine.handle(Task::Ui(Ask::Button {
        plugin: plugin.clone(),
        id,
        index: 0,
    }));
    assert!(plugin_ui::modal().is_some());
    rig.engine.handle(Task::Ui(Ask::Button { plugin, id, index: 1 }));
    rig.pump();
    assert!(plugin_ui::modal().is_none());
    assert_eq!(rig.storage("TestModal")["seen"], json!([["b"], "go", "closed"]));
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
fn actions_check_their_arguments_and_say_when_phoenix_is_missing() {
    let mut rig = Rig::new();
    rig.load(
        "TestActions",
        r#"equicord.definePlugin({ start() {
            const errors = [];
            for (const run of [() => equicord.actions.openChannel("general"), () => equicord.actions.toggleSelfMute()]) {
                try { run() } catch (e) { errors.push(e.message) }
            }
            equicord.storage.set("out", errors);
        } })"#,
    );
    let expected = if cfg!(windows) {
        json!([
            "openChannel: argument 1 is not a Discord id",
            "toggleSelfMute is not available, Phoenix was not searched"
        ])
    } else {
        json!([
            "openChannel is not available on this platform",
            "toggleSelfMute is not available on this platform"
        ])
    };
    assert_eq!(rig.storage("TestActions")["out"], expected);
}

#[test]
fn chat_input_calls_check_their_text_and_say_when_phoenix_is_missing() {
    let mut rig = Rig::new();
    rig.load(
        "TestComposer",
        r#"equicord.definePlugin({ start() {
            const errors = [];
            for (const run of [() => equicord.composer.insertText("x".repeat(40000)), () => equicord.composer.getText()]) {
                try { run() } catch (e) { errors.push(e.message) }
            }
            equicord.storage.set("out", errors);
        } })"#,
    );
    let expected = if cfg!(windows) {
        json!([
            "insertText: argument 1 is not a string of at most 32768 bytes",
            "getText is not available, Phoenix was not searched"
        ])
    } else {
        json!([
            "insertText is not available on this platform",
            "getText is not available on this platform"
        ])
    };
    assert_eq!(rig.storage("TestComposer")["out"], expected);
}

#[test]
fn channel_select_events_reach_their_handler_until_it_is_removed() {
    let mut rig = Rig::new();
    rig.load(
        "TestChannelSelect",
        r#"const seen = []; let remove; equicord.definePlugin({ start() {
            remove = equicord.actions.onChannelSelect((channelId, messageId) => {
                seen.push([channelId, messageId ?? null]);
                equicord.storage.set("seen", seen);
                if (seen.length === 2) remove();
            });
        } })"#,
    );
    rig.after("equicord:channelSelect", r#"{"channelId":"1","messageId":null}"#);
    rig.after("equicord:channelSelect", r#"{"channelId":"2","messageId":"3"}"#);
    rig.after("equicord:channelSelect", r#"{"channelId":"4","messageId":null}"#);
    assert_eq!(
        rig.storage("TestChannelSelect")["seen"],
        json!([["1", null], ["2", "3"]])
    );
}

#[test]
fn guild_select_events_reach_their_handler_with_undefined_for_home() {
    let mut rig = Rig::new();
    rig.load(
        "TestGuildSelect",
        r#"const seen = []; equicord.definePlugin({ start() {
            equicord.actions.onGuildSelect(guildId => {
                seen.push(guildId === undefined ? "home" : guildId);
                equicord.storage.set("seen", seen);
            });
        } })"#,
    );
    rig.after("equicord:guildSelect", r#"{"guildId":"5"}"#);
    rig.after("equicord:guildSelect", r#"{"guildId":null}"#);
    assert_eq!(rig.storage("TestGuildSelect")["seen"], json!(["5", "home"]));
}

#[test]
fn later_actions_settle_their_promise_with_a_value_or_an_error() {
    let mut rig = Rig::new();
    rig.load(
        "TestLater",
        r#"equicord.definePlugin({ start() {
            equicord.actions.readClipboard().then(text => equicord.storage.set("text", text));
            equicord.actions.playAudio("https://example.com/a.mp3").catch(error => equicord.storage.set("error", error.message));
        } })"#,
    );
    let mut ids = Vec::new();
    while let Ok(task) = rig.tasks.try_recv() {
        if let Task::Settled { id, .. } = task {
            ids.push(id);
        }
    }
    assert_eq!(ids.len(), 2);
    rig.engine.handle(Task::Settled {
        plugin: "TestLater".to_owned(),
        id: ids[0],
        json: json!({ "value": "copied" }).to_string(),
    });
    rig.engine.handle(Task::Settled {
        plugin: "TestLater".to_owned(),
        id: ids[1],
        json: json!({ "error": "playAudio is not available" }).to_string(),
    });
    assert_eq!(rig.storage("TestLater")["text"], "copied");
    assert_eq!(rig.storage("TestLater")["error"], "playAudio is not available");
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
fn menu_rows_reach_their_plugin_on_click_and_leave_when_it_stops() {
    use crate::api::context_menu::{self, Menu};
    let mut rig = Rig::new();
    rig.load(
        "TestMenus",
        r#"equicord.definePlugin({
            contextMenus: { message: [{ label: "Menu test quote", onClick(ctx) { equicord.storage.set("message", ctx) } }] },
            start() {
                equicord.contextMenu.add("user", { label: "Menu test profile", danger: true, onClick: ctx => equicord.storage.set("user", ctx) });
                equicord.contextMenu.add("user", { label: "Menu test removed", onClick() {} })();
                let error;
                try { equicord.contextMenu.add("textarea", { label: "x", onClick() {} }) } catch (e) { error = e.message }
                equicord.storage.set("error", error);
            },
        })"#,
    );
    let row = |menu, label: &str| context_menu::items(menu).into_iter().find(|item| item.label == label);
    let message = row(Menu::Message, "Menu test quote").unwrap();
    let user = row(Menu::User, "Menu test profile").unwrap();
    assert!(user.danger && !message.danger);
    assert!(row(Menu::User, "Menu test removed").is_none());
    assert_eq!(rig.storage("TestMenus")["error"], "unknown menu textarea");

    context_menu::clicked(message.id, json!({ "messageId": "2", "channelId": "1" }));
    context_menu::clicked(
        user.id,
        json!({ "userId": "848339671629299742", "guildId": null, "channelId": null }),
    );
    rig.pump();
    assert_eq!(
        rig.storage("TestMenus")["message"],
        json!({ "messageId": "2", "channelId": "1" })
    );
    assert_eq!(rig.storage("TestMenus")["user"]["userId"], "848339671629299742");

    settings_model::set("plugins.TestMenus.enabled", false);
    rig.engine.handle(Task::Setting("plugins.TestMenus.enabled".to_owned()));
    assert!(row(Menu::Message, "Menu test quote").is_none());
    assert!(row(Menu::User, "Menu test profile").is_none());
}

#[test]
fn chat_bar_buttons_reach_their_plugin_show_their_state_and_leave_when_it_stops() {
    use crate::api::chat_bar;
    let mut rig = Rig::new();
    rig.load(
        "TestChatBar",
        r#"let on = false;
        equicord.definePlugin({
            chatBarButton: {
                icon: "BellSlash",
                tooltip: "Chat bar test toggle",
                onClick(ctx) { on = !on; equicord.storage.set("clicked", ctx) },
                isActive: () => on,
            },
            start() {
                equicord.chatBar.add({ icon: "Star", tooltip: "Chat bar test removed", onClick() {} })();
                let error;
                try { equicord.chatBar.add({ icon: "../x", tooltip: "x", onClick() {} }) } catch (e) { error = e.message }
                equicord.storage.set("error", error);
            },
        })"#,
    );
    let button = |tooltip: &str| chat_bar::buttons().into_iter().find(|button| button.tooltip == tooltip);
    let toggle = button("Chat bar test toggle").unwrap();
    assert_eq!((toggle.icon.as_str(), toggle.active), ("icons/BellSlash.svg", false));
    assert!(button("Chat bar test removed").is_none());
    assert!(rig.storage("TestChatBar")["error"]
        .as_str()
        .unwrap()
        .contains("icon name"));

    chat_bar::clicked(toggle.key);
    rig.pump();
    assert!(rig.storage("TestChatBar")["clicked"].is_object());
    assert!(button("Chat bar test toggle").unwrap().active);

    settings_model::set("plugins.TestChatBar.enabled", false);
    rig.engine
        .handle(Task::Setting("plugins.TestChatBar.enabled".to_owned()));
    assert!(button("Chat bar test toggle").is_none());
}

#[test]
fn message_popover_buttons_get_the_clicked_message_and_leave_when_the_plugin_stops() {
    use crate::api::message_popover;
    let mut rig = Rig::new();
    rig.load(
        "TestPopover",
        r#"equicord.definePlugin({
            messagePopoverButton: {
                icon: "Quote",
                label: "Popover test quote",
                onClick(message, ctx) { equicord.storage.set("clicked", { id: message.id, ctx }) },
            },
            start() {
                equicord.messagePopover.add({ icon: "Copy", label: "Popover test removed", onClick() {} })();
            },
        })"#,
    );
    let button = |label: &str| {
        message_popover::buttons()
            .into_iter()
            .find(|button| button.label == label)
    };
    let quote = button("Popover test quote").unwrap();
    assert_eq!(quote.icon, "icons/Quote.svg");
    assert!(button("Popover test removed").is_none());

    message_popover::clicked(quote.slot, 1577163167673491518);
    rig.pump();
    let clicked = &rig.storage("TestPopover")["clicked"];
    assert_eq!(clicked["id"], "1577163167673491518");
    assert_eq!(clicked["ctx"]["messageId"], "1577163167673491518");

    settings_model::set("plugins.TestPopover.enabled", false);
    rig.engine
        .handle(Task::Setting("plugins.TestPopover.enabled".to_owned()));
    assert!(button("Popover test quote").is_none());
}

#[test]
fn keybinds_run_once_per_press_see_every_key_and_leave_when_the_plugin_stops() {
    use crate::api::keybinds::{self, Kind, Modifiers};
    let mut rig = Rig::new();
    rig.load(
        "TestKeybinds",
        r#"equicord.definePlugin({ start() {
            const seen = { presses: [], keys: [] };
            equicord.keybinds.add({ keys: "ctrl+shift+f14", preventDefault: true, onPress(e) {
                seen.presses.push(e);
                equicord.storage.set("seen", seen);
            } });
            equicord.keybinds.add({ keys: "f15", onPress() {} })();
            equicord.keybinds.onKey(e => {
                if (e.key.startsWith("f1")) seen.keys.push(`${e.type} ${e.key}`);
                equicord.storage.set("seen", seen);
            });
            const errors = [];
            for (const keys of ["ctrl+shift", "k+j"]) {
                try { equicord.keybinds.add({ keys, onPress() {} }) } catch (e) { errors.push(e.message) }
            }
            try { equicord.notifications.show({ title: "x" }) } catch (e) { errors.push(e.message) }
            equicord.storage.set("errors", errors);
        } })"#,
    );
    let held = Modifiers {
        ctrl: true,
        shift: true,
        ..Modifiers::default()
    };
    assert!(keybinds::key(Kind::Down { repeat: false }, "f14", held));
    assert!(keybinds::key(Kind::Down { repeat: true }, "f14", held));
    assert!(!keybinds::key(Kind::Up, "f14", held));
    assert!(!keybinds::key(
        Kind::Down { repeat: false },
        "f15",
        Modifiers::default()
    ));
    rig.pump();
    let seen = &rig.storage("TestKeybinds")["seen"];
    assert_eq!(
        seen["presses"],
        json!([{ "key": "f14", "ctrl": true, "alt": false, "shift": true, "meta": false }])
    );
    assert_eq!(seen["keys"], json!(["down f14", "down f14", "up f14", "down f15"]));
    assert_eq!(
        rig.storage("TestKeybinds")["errors"],
        json!([
            "\"ctrl+shift\" has no key besides its modifiers",
            "\"k+j\" names more than one key",
            "desktop notifications are not available on this build"
        ])
    );

    settings_model::set("plugins.TestKeybinds.enabled", false);
    rig.engine
        .handle(Task::Setting("plugins.TestKeybinds.enabled".to_owned()));
    assert!(!keybinds::key(Kind::Down { repeat: false }, "f14", held));
}

#[test]
fn menu_functions_are_asked_once_per_opening_and_checkboxes_report_their_state() {
    use crate::api::context_menu::{self, Kind, Menu};
    let mut rig = Rig::new();
    rig.load(
        "TestMenuRows",
        r#"equicord.definePlugin({
            contextMenus: {
                gdm: ctx => ctx.channelId === "5" ? [{ label: "Menu test five", onClick() { equicord.storage.set("five", "contextMenus" in this) } }] : undefined,
                thread: [
                    { label: "Menu test tools", children: [
                        { type: "separator" },
                        { label: "Menu test bold", checked: false, onClick(ctx, checked) { equicord.storage.set("bold", checked) } },
                    ] },
                    { label: "Menu test hidden", visible: ctx => ctx.channelId === "7", onClick() {} },
                ],
            },
        })"#,
    );
    let tools = context_menu::items(Menu::Thread)
        .into_iter()
        .find(|item| item.label == "Menu test tools")
        .unwrap();
    assert_eq!(
        tools.children.iter().map(|child| child.kind).collect::<Vec<_>>(),
        [Kind::Separator, Kind::Checkbox]
    );
    context_menu::clicked(tools.children[1].id, json!({ "channelId": "6" }));
    rig.pump();
    assert_eq!(rig.storage("TestMenuRows")["bold"], true);

    let serial = context_menu::open(Menu::GroupDm, json!({ "channelId": "5" }));
    rig.pump();
    let rows = context_menu::rows(Menu::GroupDm, serial);
    assert_eq!(rows.iter().map(|row| row.label).collect::<Vec<_>>(), ["Menu test five"]);
    context_menu::clicked(rows[0].id, json!({ "channelId": "5" }));
    rig.pump();
    assert_eq!(rig.storage("TestMenuRows")["five"], true);

    let hidden = |channel: &str, rig: &mut Rig| {
        let serial = context_menu::open(Menu::Thread, json!({ "channelId": channel }));
        rig.pump();
        !context_menu::rows(Menu::Thread, serial)
            .iter()
            .any(|row| row.label == "Menu test hidden")
    };
    assert!(hidden("8", &mut rig));
    assert!(!hidden("7", &mut rig));
}

#[test]
fn chrome_items_reach_their_plugin_and_leave_when_it_stops() {
    use crate::api::chrome::{self, Bar};
    let mut rig = Rig::new();
    rig.load(
        "TestChrome",
        r#"let on = false;
        equicord.definePlugin({
            headerBarButton: {
                icon: "Star",
                tooltip: "Chrome test header",
                onClick(ctx) { on = !on; equicord.storage.set("clicked", ctx) },
                isActive: () => on,
            },
            userAreaButton: { icon: "Bell", tooltip: "Chrome test user", onClick() {} },
            serverListItem: { position: "above", text: "EQ", tooltip: "Chrome test above" },
            start() {
                equicord.serverList.add({ icon: "Sparkles", tooltip: "Chrome test below", onClick() {} });
                equicord.headerBar.add({ icon: "Copy", tooltip: "Chrome test removed", onClick() {} })();
                let error;
                try { equicord.userArea.add({ text: "x", tooltip: "x", onClick() {} }) } catch (e) { error = e.message }
                equicord.storage.set("error", error);
            },
        })"#,
    );
    let item = |bar, tooltip: &str| chrome::buttons(bar).into_iter().find(|item| item.tooltip == tooltip);
    let header = item(Bar::Header, "Chrome test header").unwrap();
    assert!(!header.active);
    assert!(item(Bar::UserArea, "Chrome test user").is_some());
    assert_eq!(item(Bar::ServersAbove, "Chrome test above").unwrap().text, Some("EQ"));
    assert!(item(Bar::ServersBelow, "Chrome test below").is_some());
    assert!(item(Bar::Header, "Chrome test removed").is_none());
    assert_eq!(
        rig.storage("TestChrome")["error"],
        "a user area button shows an icon, not text"
    );

    chrome::clicked(header.key);
    rig.pump();
    assert!(rig.storage("TestChrome")["clicked"].is_object());
    assert!(item(Bar::Header, "Chrome test header").unwrap().active);

    settings_model::set("plugins.TestChrome.enabled", false);
    rig.engine
        .handle(Task::Setting("plugins.TestChrome.enabled".to_owned()));
    assert!(item(Bar::Header, "Chrome test header").is_none());
    assert!(item(Bar::ServersBelow, "Chrome test below").is_none());
}

#[test]
fn a_plugin_badges_the_guilds_of_the_server_list() {
    use crate::api::guild_badges;
    let _serial = guild_badges::SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guild_badges::connect(|_, _| {});
    let mut rig = Rig::new();
    rig.load(
        "TestBadges",
        r##"equicord.definePlugin({
            renderGuild(guild) {
                equicord.storage.set("guild", guild.id);
                return guild.id === "8" ? { badge: "3", badgeColor: "#ff0000" } : undefined;
            },
        })"##,
    );
    assert!(guild_badges::active());
    for guild in [8, 9] {
        assert_eq!(guild_badges::badge(guild), None);
        rig.engine.handle(Task::Badge {
            guild,
            generation: guild_badges::generation(),
        });
    }
    assert_eq!(rig.storage("TestBadges")["guild"], "9");
    let badged = guild_badges::badge(8).unwrap();
    assert_eq!(badged.as_ref().as_ref().map(|badge| badge.text.as_str()), Some("3"));
    assert_eq!(guild_badges::badge(9).as_deref(), Some(&None));

    settings_model::set("plugins.TestBadges.enabled", false);
    rig.engine
        .handle(Task::Setting("plugins.TestBadges.enabled".to_owned()));
    assert!(!guild_badges::active());
}

#[test]
fn a_plugin_renders_the_channel_list() {
    use crate::api::channel_list;
    let _serial = channel_list::SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    channel_list::connect(|_, _| {});
    let mut rig = Rig::new();
    rig.load(
        "TestChannels",
        r##"equicord.definePlugin({
            renderChannel(channel, context) {
                equicord.storage.set("channel", context.channelId);
                if (channel.id === "8") return { name: "renamed", hidden: true, decorations: [{ text: "3", color: "#ff0000" }] };
            },
        })"##,
    );
    assert!(channel_list::active(false));
    for channel in [8, 9] {
        assert_eq!(channel_list::rendered(channel, false), None);
        rig.engine.handle(Task::Channel {
            channel,
            generation: channel_list::generation(),
        });
    }
    assert_eq!(rig.storage("TestChannels")["channel"], "9");
    let rendered = channel_list::rendered(8, false).unwrap();
    assert!(rendered.hidden);
    assert_eq!(rendered.name("general").as_deref(), Some("renamed 3"));
    assert_eq!(channel_list::rendered(9, false).unwrap().name("general"), None);

    settings_model::set("plugins.TestChannels.enabled", false);
    rig.engine
        .handle(Task::Setting("plugins.TestChannels.enabled".to_owned()));
    assert!(!channel_list::active(false));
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

fn through_the_bus(code: &'static str, frame: &[u8]) -> (Value, std::thread::JoinHandle<()>) {
    let (sender, tasks) = channel();
    *TASKS.lock().unwrap() = Some(sender);
    let engine = std::thread::spawn(move || {
        let mut engine = Engine::new().unwrap();
        engine.load(parse(code, true).unwrap());
        engine.run(&tasks);
    });
    let mut out = None;
    for _ in 0..100 {
        out = crate::api::gateway::inbound(frame).and_then(|dispatch| dispatch.frame);
        if out.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    (serde_json::from_slice(&out.unwrap()).unwrap(), engine)
}

#[test]
fn a_frame_goes_through_the_bus_into_js_and_back() {
    let rig = Rig::new();
    let (out, engine) = through_the_bus(
        "// @name TestFrame\n// @enabled true\nequicord.definePlugin({ gatewayBefore: { TEST_FRAME: d => ({ ...d, seen: true }) } })",
        br#"{"t":"TEST_FRAME","s":1,"op":0,"d":{"a":1}}"#,
    );
    assert_eq!(out["d"], json!({ "a": 1, "seen": true }));
    *TASKS.lock().unwrap() = None;
    engine.join().unwrap();
    drop(rig);
}

#[test]
fn a_named_and_a_wildcard_handler_each_run_once_per_frame() {
    let rig = Rig::new();
    let (out, engine) = through_the_bus(
        "// @name TestOnce\n// @enabled true\nequicord.definePlugin({ gatewayBefore: { TEST_ONCE: d => ({ n: d.n + 1 }), '*': d => ({ n: d.n * 10 }) } })",
        br#"{"t":"TEST_ONCE","s":1,"op":0,"d":{"n":1}}"#,
    );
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
    rig.builtin("NoTypingIndicators");
    assert!(matches!(
        rig.before(gateway::TYPING_START, r#"{"guild_id":"1"}"#),
        Some(Verdict::Drop)
    ));
    assert!(matches!(rig.before(gateway::TYPING_START, "{}"), Some(Verdict::Drop)));
    settings_model::set("plugins.NoTypingIndicators.servers", false);
    assert!(matches!(
        rig.before(gateway::TYPING_START, r#"{"guild_id":"1"}"#),
        Some(Verdict::Pass)
    ));
    assert!(matches!(rig.before(gateway::TYPING_START, "{}"), Some(Verdict::Drop)));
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
    rig.builtin("SilentTyping");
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
fn a_reply_to_a_request_from_before_a_reload_settles_nothing() {
    let mut rig = Rig::new();
    let code = r#"// @name TestStale
// @enabled true
equicord.definePlugin({ start() {
    equicord.RestAPI.get("/users/@me").catch(error => equicord.storage.set("settled", error.message));
} })"#;
    rig.engine.load(parse(code, true).unwrap());
    rig.engine.handle(Task::Reload {
        name: "TestStale".to_owned(),
        source: Some(parse(code, true).unwrap()),
    });
    let Ok(Task::Settled { id: stale, json, .. }) = rig.tasks.try_recv() else {
        panic!("the first request did not settle");
    };
    let Ok(Task::Settled { id: fresh, .. }) = rig.tasks.try_recv() else {
        panic!("the second request did not settle");
    };
    assert_ne!(stale, fresh);
    rig.engine.handle(Task::Settled {
        plugin: "TestStale".to_owned(),
        id: stale,
        json: json.clone(),
    });
    assert_eq!(rig.storage("TestStale")["settled"], Value::Null);
    rig.engine.handle(Task::Settled {
        plugin: "TestStale".to_owned(),
        id: fresh,
        json,
    });
    assert!(rig.storage("TestStale")["settled"].is_string());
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
fn commands_take_their_send_and_answer_with_a_message_or_a_local_reply() {
    let mut rig = Rig::new();
    crate::api::stores::apply_now(
        gateway::READY,
        json!({
            "user": { "id": "1", "username": "me" },
            "guilds": [{ "id": "100", "properties": { "name": "Test Guild" }, "channels": [{ "id": "110", "type": 0 }] }],
        }),
    );
    crate::api::gateway::enable_local();
    crate::api::rest::SENT.lock().unwrap().clear();
    rig.load(
        "TestCommands",
        r#"const { ApplicationCommandOptionType: T, ApplicationCommandInputType, findOption, sendBotMessage, register } = equicord.commands;
        const show = (args, ctx) => ({ content: JSON.stringify([ctx.guild?.name ?? null, ...args.map(arg => [arg.name, arg.value])]) });
        equicord.definePlugin({
            commands: [
                {
                    name: "show",
                    description: "",
                    options: [
                        { name: "count", description: "", type: T.INTEGER, required: true },
                        { name: "loud", description: "", type: T.BOOLEAN },
                        { name: "who", description: "", type: T.USER },
                        { name: "size", description: "", type: T.STRING, choices: [{ name: "Big", value: "b" }] },
                        { name: "text", description: "", type: T.STRING },
                    ],
                    execute: show,
                },
                {
                    name: "tell",
                    description: "",
                    inputType: ApplicationCommandInputType.BUILT_IN,
                    options: [equicord.commands.RequiredMessageOption],
                    execute(args, ctx) {
                        sendBotMessage(ctx.channel.id, { content: findOption(args, "message"), author: { username: "Tester" } });
                        return { content: "not sent" };
                    },
                },
                {
                    name: "group",
                    description: "",
                    options: [{ name: "add", description: "", type: T.SUB_COMMAND, options: [{ name: "n", description: "", type: T.NUMBER }] }],
                    execute: show,
                },
                { name: "boom", description: "", execute() { throw new Error("it broke"); } },
                { name: "never", description: "", predicate: () => false, execute: show },
            ],
            start() {
                try { register({ name: "show", description: "", execute: show }); } catch (error) { equicord.storage.set("clash", error.message); }
                register({ name: "gone", description: "", execute: show })();
            },
        })"#,
    );
    let send = |content: &str| json!({ "channelId": "110", "content": content, "nonce": "9" }).to_string();
    for content in [
        r#"/show 3 yes <@!42> big a  "quoted"  text"#,
        "/show text:\"x y\" count:-2",
        "/SHOW 1",
        "/tell hi there",
        "/group add 1.5",
        "/boom",
        "/show",
        "/show 1 maybe",
        "/show 1 no 5 small",
        "/group",
    ] {
        assert!(
            matches!(rig.before("equicord:send", &send(content)), Some(Verdict::Drop)),
            "{content}"
        );
    }
    for content in ["/never", "/gone", "/unknown 1", "hello /show 1", "/show/x"] {
        assert!(
            matches!(rig.before("equicord:send", &send(content)), Some(Verdict::Pass)),
            "{content}"
        );
    }
    assert_eq!(rig.storage("TestCommands")["clash"], "Command 'show' already exists.");

    let (sender, tasks) = channel::<Task>();
    let close = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        drop(sender);
    });
    rig.engine.run(&tasks);
    close.join().unwrap();

    let sent: Vec<Value> = std::mem::take(&mut *crate::api::rest::SENT.lock().unwrap());
    let bodies: Vec<(&str, &str, &str)> = sent
        .iter()
        .map(|request| {
            (
                request["path"].as_str().unwrap(),
                request["body"]["content"].as_str().unwrap(),
                request["body"]["nonce"].as_str().unwrap(),
            )
        })
        .collect();
    let path = "/channels/110/messages";
    assert_eq!(
        bodies,
        [
            (
                path,
                r#"["Test Guild",["count",3],["loud",true],["who","42"],["size","b"],["text","a  \"quoted\"  text"]]"#,
                "9"
            ),
            (path, r#"["Test Guild",["count",-2],["text","x y"]]"#, "9"),
            (path, r#"["Test Guild",["count",1]]"#, "9"),
            (path, r#"["Test Guild",["n",1.5]]"#, "9"),
        ]
    );

    crate::api::gateway::inbound(br#"{"op":0,"s":7,"t":"OTHER","d":{}}"#);
    let frames: Vec<Value> = crate::api::gateway::local_frames()
        .iter()
        .map(|frame| serde_json::from_slice(frame).unwrap())
        .collect();
    let (deleted, created): (Vec<&Value>, Vec<&Value>) =
        frames.iter().partition(|frame| frame["t"] == "MESSAGE_DELETE");
    assert_eq!(deleted.len(), 10);
    for frame in deleted {
        assert_eq!(frame["d"], json!({ "id": "9", "channel_id": "110", "guild_id": "100" }));
    }
    let replies: Vec<(String, String)> = created
        .iter()
        .map(|frame| {
            let message = &frame["d"];
            assert_eq!(
                (&frame["t"], &message["flags"], &message["author"]["id"]),
                (&json!("MESSAGE_CREATE"), &json!(64), &json!("1"))
            );
            assert_eq!(
                (&message["channel_id"], &message["guild_id"]),
                (&json!("110"), &json!("100"))
            );
            let text = |value: &Value| value.as_str().unwrap().to_owned();
            (text(&message["author"]["username"]), text(&message["content"]))
        })
        .collect();
    let reply = |author: &str, content: &str| (author.to_owned(), content.to_owned());
    assert_eq!(
        replies,
        [
            reply("Tester", "hi there"),
            reply("Equicord", "An error occurred while running /boom:\n```\nit broke\n```"),
            reply("Equicord", "/show: count is required"),
            reply("Equicord", "/show: loud must be true or false"),
            reply("Equicord", "/show: size must be one of Big"),
            reply("Equicord", "/group: Pick one of add"),
        ]
    );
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
        rig.before(gateway::MESSAGE_CREATE, &message("1")),
        Some(Verdict::Pass)
    ));
    settings_model::put("plugins.SilenceUsers.mutedUserIds", json!("2, 1"));
    let Some(Verdict::Replace(json)) = rig.before(gateway::MESSAGE_CREATE, &message("1")) else {
        panic!("message was not rewritten");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&json).unwrap(),
        json!({ "author": { "id": "1" }, "content": "@everyone", "mention_everyone": false, "mention_roles": [], "mentions": [] })
    );
    assert!(matches!(
        rig.before(gateway::MESSAGE_UPDATE, &message("1")),
        Some(Verdict::Replace(_))
    ));
    assert!(matches!(
        rig.before(gateway::MESSAGE_CREATE, &message("3")),
        Some(Verdict::Pass)
    ));
    plugins::unregister("SilenceUsers");
}

#[test]
fn ignored_calls_do_not_ring() {
    let mut rig = Rig::new();
    rig.builtin("IgnoreCalls");
    rig.pump();
    rig.after(gateway::READY, r#"{"user":{"id":"5"}}"#);
    settings_model::put("plugins.IgnoreCalls.permanentlyIgnoredUsers", json!("10, 11"));
    let call = |channel: &str| json!({ "channel_id": channel, "message_id": "1", "ringing": ["5", "6"] }).to_string();
    for event in [gateway::CALL_CREATE, gateway::CALL_UPDATE] {
        assert!(matches!(
            rig.before(event, &call("11")),
            Some(Verdict::Replace(json)) if serde_json::from_str::<Value>(&json).unwrap() == json!({ "channel_id": "11", "message_id": "1", "ringing": ["6"] })
        ));
    }
    assert!(matches!(
        rig.before(gateway::CALL_CREATE, &call("12")),
        Some(Verdict::Pass)
    ));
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
    let message = |kind: MessageType, author: Value| json!({ "type": u8::from(kind), "author": author }).to_string();
    rig.after(
        gateway::MESSAGE_CREATE,
        &message(
            MessageType::Default,
            json!({ "id": "1", "username": "one", "global_name": "One" }),
        ),
    );
    rig.after(
        gateway::MESSAGE_CREATE,
        &message(
            MessageType::Default,
            json!({ "id": "2", "username": "two", "global_name": null }),
        ),
    );
    rig.after(
        gateway::MESSAGE_CREATE,
        &message(MessageType::Reply, json!({ "id": "1", "username": "one" })),
    );
    rig.after(
        gateway::MESSAGE_CREATE,
        &message(MessageType::Default, json!({ "id": "3", "username": "three" })),
    );
    assert_eq!(*TOASTS.lock().unwrap(), ["One sent a message", "two sent a message"]);
    plugins::unregister("MessageNotifier");
}

#[test]
fn fetch_takes_only_https_and_settles_like_the_web() {
    let mut rig = Rig::new();
    rig.load(
        "TestFetch",
        r#"equicord.definePlugin({
            async start() {
                const failed = [];
                for (const url of ["http://example.com", "/users/@me", "https://"]) {
                    try { await fetch(url) } catch (e) { failed.push(e.constructor.name) }
                }
                try { await fetch("https://example.com", { method: "POST", body: {} }) } catch (e) { failed.push(e.message) }
                equicord.storage.set("failed", failed);
                const response = await fetch(new URL("https://example.com/rules?x=1"));
                equicord.storage.set("got", [response.url, response.status, response.ok, response.headers.get("Content-Type"), await response.json()]);
                const missing = await fetch("https://example.com/missing");
                equicord.storage.set("missing", [missing.ok, await missing.text()]);
            },
        })"#,
    );
    assert_eq!(
        rig.storage("TestFetch")["failed"],
        json!(["TypeError", "TypeError", "TypeError", "body must be a string"])
    );
    rig.engine.handle(Task::Settled {
        plugin: "TestFetch".to_owned(),
        id: 1,
        json: json!({ "status": 200, "headers": { "content-type": "application/json" }, "text": r#"{"a":1}"# })
            .to_string(),
    });
    assert_eq!(
        rig.storage("TestFetch")["got"],
        json!(["https://example.com/rules?x=1", 200, true, "application/json", { "a": 1 }])
    );
    rig.engine.handle(Task::Settled {
        plugin: "TestFetch".to_owned(),
        id: 2,
        json: json!({ "status": 404, "headers": {}, "text": "gone" }).to_string(),
    });
    assert_eq!(rig.storage("TestFetch")["missing"], json!([false, "gone"]));
}

#[test]
fn fetch_without_phoenix_fails_with_a_reason() {
    let mut rig = Rig::new();
    rig.load(
        "TestFetchOffline",
        r#"equicord.definePlugin({
            async start() {
                try { await fetch("https://example.com") } catch (e) { equicord.storage.set("error", e.message) }
            },
        })"#,
    );
    rig.pump();
    assert!(rig.storage("TestFetchOffline")["error"].is_string());
}

fn expect(name: &str, cases: &[(&str, Value)]) {
    let mut rig = Rig::new();
    let runs: Vec<String> = cases.iter().map(|(case, _)| format!("() => {case}")).collect();
    rig.load(
        name,
        &format!(
            r#"equicord.definePlugin({{ start() {{
                const out = [];
                for (const run of [{}]) {{
                    try {{ out.push(run()) }} catch (e) {{ out.push(e.name) }}
                }}
                equicord.storage.set("out", out);
            }} }})"#,
            runs.join(",\n")
        ),
    );
    let out = rig.storage(name)["out"].as_array().cloned().unwrap_or_default();
    assert_eq!(out.len(), cases.len(), "the cases did not all run");
    for ((case, expected), got) in cases.iter().zip(&out) {
        assert_eq!(got, expected, "{case}");
    }
}

#[test]
fn urls_parse_resolve_and_serialize() {
    expect(
        "TestUrl",
        &[
            (
                r#"new URL("HTTPS://User:Pw@Example.COM:443/a/./b/../c?q=1#h").href"#,
                json!("https://User:Pw@example.com/a/c?q=1#h"),
            ),
            (r#"new URL("https://example.com").pathname"#, json!("/")),
            (
                r#"new URL("http://example.com:8080/x").host"#,
                json!("example.com:8080"),
            ),
            (
                r#"new URL("https://example.com/a b?c d#e f").href"#,
                json!("https://example.com/a%20b?c%20d#e%20f"),
            ),
            (r#"new URL("https://example.com/\u00fc").pathname"#, json!("/%C3%BC")),
            (
                r#"new URL("../d?x", "https://example.com/a/b/c").href"#,
                json!("https://example.com/a/d?x"),
            ),
            (
                r#"new URL("//cdn.example.com/x", "https://example.com/a").href"#,
                json!("https://cdn.example.com/x"),
            ),
            (
                r#"new URL("?y=2", "https://example.com/a?x=1#z").href"#,
                json!("https://example.com/a?y=2"),
            ),
            (
                r##"new URL("#top", "https://example.com/a?x=1").href"##,
                json!("https://example.com/a?x=1#top"),
            ),
            (
                r#"new URL("https:\\\\example.com\\a\\b").href"#,
                json!("https://example.com/a/b"),
            ),
            (
                r#"new URL("mailto:someone@example.com").pathname"#,
                json!("someone@example.com"),
            ),
            (r#"new URL("file:///C:/x/y.txt").href"#, json!("file:///C:/x/y.txt")),
            (r#"new URL("discord://-/channels/1").host"#, json!("-")),
            (
                r#"new URL("https://example.com/a").origin"#,
                json!("https://example.com"),
            ),
            (r#"new URL("https://[::1]:8000/").hostname"#, json!("[::1]")),
            (r#"new URL("not a url")"#, json!("TypeError")),
            (r#"new URL("https://")"#, json!("TypeError")),
            (r#"new URL("https://exa mple.com")"#, json!("TypeError")),
            (r#"new URL("https://example.com:99999")"#, json!("TypeError")),
            (r#"new URL("x", "nope")"#, json!("TypeError")),
            (
                r#"[URL.canParse("https://a.b"), URL.canParse("a"), URL.parse("a")]"#,
                json!([true, false, null]),
            ),
            (
                r#"JSON.stringify({ u: new URL("https://a.b/c") })"#,
                json!(r#"{"u":"https://a.b/c"}"#),
            ),
            (
                r#"(() => { const u = new URL("https://a.b/?utm_source=x&id=1&utm_medium=y"); for (const k of [...u.searchParams.keys()]) if (k.startsWith("utm_")) u.searchParams.delete(k); return u.href })()"#,
                json!("https://a.b/?id=1"),
            ),
            (
                r#"(() => { const u = new URL("https://a.b/?a=1"); const p = u.searchParams; u.search = "b=2"; p.append("c", "x y"); return [u.href, p === u.searchParams] })()"#,
                json!(["https://a.b/?b=2&c=x+y", true]),
            ),
            (
                r#"(() => { const u = new URL("https://a.b/p?x#h"); u.hostname = "C.D"; u.port = "443"; u.pathname = "q r"; u.hash = ""; u.protocol = "http"; return u.href })()"#,
                json!("http://c.d/q%20r?x"),
            ),
            (
                r#"(() => { new URL("https://a.b").href = "nope" })()"#,
                json!("TypeError"),
            ),
        ],
    );
}

#[test]
fn search_params_follow_the_form_encoding() {
    expect(
        "TestParams",
        &[
            (
                r#"new URLSearchParams("?a=1&b=x+y&d&a=2").getAll("a")"#,
                json!(["1", "2"]),
            ),
            (
                r#"[...new URLSearchParams("b=x+y&c=%E2%9C%93&d&e=%ZZ")]"#,
                json!([["b", "x y"], ["c", "\u{2713}"], ["d", ""], ["e", "%ZZ"]]),
            ),
            (
                r#"new URLSearchParams({ q: "a b&c=d", e: "!'()~*" }).toString()"#,
                json!("q=a+b%26c%3Dd&e=%21%27%28%29%7E*"),
            ),
            (
                r#"new URLSearchParams([["x", "1"], ["y", "2"]]).toString()"#,
                json!("x=1&y=2"),
            ),
            (
                r#"(() => { const p = new URLSearchParams("a=1&b=2&a=3"); p.set("a", "4"); p.delete("b", "9"); return [p.toString(), p.has("b"), p.has("a", "1"), p.size, p.get("z")] })()"#,
                json!(["a=4&b=2", true, false, 2, null]),
            ),
            (
                r#"(() => { const p = new URLSearchParams("b=1&a=2&a=1"); p.sort(); const seen = []; p.forEach((v, k) => seen.push(k + v)); return seen })()"#,
                json!(["a2", "a1", "b1"]),
            ),
        ],
    );
}

#[test]
fn text_codecs_and_base64_round_trip() {
    expect(
        "TestCodecs",
        &[
            (
                r#"[...new TextEncoder().encode("a\u00e9\u2713\u{1f600}")]"#,
                json!([97, 0xc3, 0xa9, 0xe2, 0x9c, 0x93, 0xf0, 0x9f, 0x98, 0x80]),
            ),
            (
                r#"new TextDecoder().decode(new TextEncoder().encode("a\u00e9\u2713\u{1f600}"))"#,
                json!("a\u{e9}\u{2713}\u{1f600}"),
            ),
            (
                r#"new TextDecoder().decode(new Uint8Array([0xef, 0xbb, 0xbf, 0x68, 0xff, 0x69, 0xe2, 0x9c]))"#,
                json!("h\u{fffd}i\u{fffd}"),
            ),
            (
                r#"new TextDecoder("utf-8", { fatal: true }).decode(new Uint8Array([0xc0, 0x80]))"#,
                json!("TypeError"),
            ),
            (
                r#"new TextDecoder().decode(new Uint8Array([0x61, 0x62]).buffer)"#,
                json!("ab"),
            ),
            (r#"new TextDecoder("latin1")"#, json!("RangeError")),
            (
                r#"[btoa(""), btoa("f"), btoa("fo"), btoa("foo"), btoa("\xff\xfe")]"#,
                json!(["", "Zg==", "Zm8=", "Zm9v", "//4="]),
            ),
            (
                r#"[atob("Zg=="), atob("Zm8"), atob(" Zm9v\n"), atob("//4=")]"#,
                json!(["f", "fo", "foo", "\u{ff}\u{fe}"]),
            ),
            (r#"btoa("\u2713")"#, json!("InvalidCharacterError")),
            (r#"atob("Z")"#, json!("InvalidCharacterError")),
        ],
    );
}

#[test]
fn send_handlers_can_add_flags() {
    let mut rig = Rig::new();
    rig.load(
        "TestFlags",
        r#"equicord.definePlugin({ onBeforeMessageSend(_, message) { message.flags |= 4096 } })"#,
    );
    let message = json!({ "channelId": "1", "content": "hi", "nonce": "2", "flags": 0 }).to_string();
    let Some(Verdict::Replace(json)) = rig.before("equicord:send", &message) else {
        panic!("send was not answered");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&json).unwrap(),
        json!({ "channelId": "1", "content": "hi", "nonce": "2", "flags": 4096 })
    );
}

#[test]
fn send_timestamps_turn_times_into_markdown() {
    let mut rig = Rig::new();
    rig.load(
        "TestTimes",
        r#"
        const at = (h, m) => {
            const date = new Date();
            date.setHours(h, m, 0, 0);
            if (Date.now() > date.getTime()) date.setDate(date.getDate() + 1);
            return `<t:${Math.round(date.getTime() / 1000)}:t>`;
        };
        equicord.definePlugin({ start() { equicord.storage.set("out", [at(12, 0), at(3, 51), at(17, 59), at(24, 0), at(0, 0), at(12, 13)].join(" ")) } });
        "#,
    );
    let expected = rig.storage("TestTimes")["out"].as_str().unwrap().to_owned();
    rig.builtin("SendTimestamps");
    assert_eq!(rig.send("`12:00` `3:51` `17:59` `24:00` `12:00 AM` `0:13PM`"), expected);
    assert_eq!(rig.send("12:00 `9:60` `1:2`"), "12:00 `9:60` `1:2`");
    settings_model::set("plugins.SendTimestamps.replaceMessageContents", false);
    assert_eq!(rig.send("`12:00`"), "`12:00`");
    settings_model::set("plugins.SendTimestamps.replaceMessageContents", true);
    plugins::unregister("SendTimestamps");
}

#[test]
fn silent_message_toggle_flags_the_next_send() {
    fn flags(rig: &mut Rig) -> Value {
        let message = json!({ "channelId": "1", "content": "hi", "nonce": "2", "flags": 0 }).to_string();
        let Some(Verdict::Replace(json)) = rig.before("equicord:send", &message) else {
            panic!("send was not answered");
        };
        serde_json::from_str::<Value>(&json).unwrap()["flags"].clone()
    }
    let silent = || settings_model::value("plugins.SilentMessageToggle.silent");
    let mut rig = Rig::new();
    settings_model::put("plugins.SilentMessageToggle.silent", json!(true));
    rig.builtin("SilentMessageToggle");
    assert_eq!(silent(), Some(json!(false)));
    assert_eq!(flags(&mut rig), 0);
    settings_model::put("plugins.SilentMessageToggle.silent", json!(true));
    assert_eq!(flags(&mut rig), MessageFlags::SUPPRESS_NOTIFICATIONS.bits());
    assert_eq!(silent(), Some(json!(false)));
    assert_eq!(flags(&mut rig), 0);
    settings_model::set("plugins.SilentMessageToggle.autoDisable", false);
    settings_model::put("plugins.SilentMessageToggle.silent", json!(true));
    assert_eq!(flags(&mut rig), MessageFlags::SUPPRESS_NOTIFICATIONS.bits());
    assert_eq!(flags(&mut rig), MessageFlags::SUPPRESS_NOTIFICATIONS.bits());
    settings_model::put("plugins.SilentMessageToggle.persistState", json!("restarts"));
    rig.builtin("SilentMessageToggle");
    assert_eq!(silent(), Some(json!(true)));
    settings_model::put("plugins.SilentMessageToggle.persistState", json!("none"));
    rig.engine
        .handle(Task::Setting("plugins.SilentMessageToggle.persistState".to_owned()));
    assert_eq!(silent(), Some(json!(false)));
    settings_model::set("plugins.SilentMessageToggle.autoDisable", true);
    plugins::unregister("SilentMessageToggle");
}

#[test]
fn clear_urls_cleans_with_cached_rules_then_fetched_ones() {
    let mut rig = Rig::new();
    let cached = json!({ "providers": {
        "example": {
            "urlPattern": r"^https?://(?:[a-z0-9-]+\.)*?example\.com",
            "rules": [r"utm_\w+", "ref"],
            "rawRules": ["/ref=[^/?]*"],
            "exceptions": [r"^https?://example\.com/keep"],
        },
        "broken": { "urlPattern": "(?<!x", "rules": ["a"] },
    } });
    std::fs::create_dir_all(rig.home.join("plugins-data")).unwrap();
    std::fs::write(
        rig.home.join("plugins-data/ClearURLs.json"),
        json!({ "rules": cached.to_string() }).to_string(),
    )
    .unwrap();
    rig.builtin("ClearURLs");
    assert_eq!(
        rig.send("see https://www.example.com/item/ref=abc?utm_source=x&id=1&ref=y."),
        "see https://www.example.com/item?id=1."
    );
    assert_eq!(
        rig.send("<https://example.com/x?utm_medium=y>"),
        "<https://example.com/x>"
    );
    for kept in [
        "https://example.com/keep?utm_source=x",
        "https://other.com/?utm_source=x",
        "https://www.example.com/ref=a",
        "no links",
    ] {
        assert_eq!(rig.send(kept), kept);
    }
    let edit =
        json!({ "channelId": "1", "messageId": "2", "content": "https://example.com/?utm_source=x&a=1" }).to_string();
    assert!(matches!(
        rig.before("equicord:edit", &edit),
        Some(Verdict::Replace(json)) if serde_json::from_str::<Value>(&json).unwrap()["content"] == "https://example.com/?a=1"
    ));

    let fetched =
        json!({ "providers": { "other": { "urlPattern": r"other\.com", "rules": ["utm_source"] } } }).to_string();
    rig.engine.handle(Task::Settled {
        plugin: "ClearURLs".to_owned(),
        id: 1,
        json: json!({ "status": 200, "headers": {}, "text": fetched }).to_string(),
    });
    assert_eq!(rig.storage("ClearURLs")["rules"], fetched);
    assert_eq!(
        rig.send("https://other.com/?utm_source=x&a=1"),
        "https://other.com/?a=1"
    );
    assert_eq!(
        rig.send("https://example.com/?utm_source=x"),
        "https://example.com/?utm_source=x"
    );
    plugins::unregister("ClearURLs");
}

#[test]
fn relationship_notifier_toasts_removals_offline_and_live() {
    static TOASTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut rig = Rig::new();
    plugins::natives::register("showToast", |args| {
        TOASTS
            .lock()
            .unwrap()
            .push(args[0].as_str().ok_or("expected a string")?.to_owned());
        Ok(Value::Null)
    });
    std::fs::create_dir_all(rig.home.join("plugins-data")).unwrap();
    std::fs::write(
        rig.home.join("plugins-data/RelationshipNotifier.json"),
        json!({ "5": {
            "guilds": { "10": "Old Server", "11": "Kept Server" },
            "groups": { "20": "Old Group" },
            "friends": { "30": "gone", "31": "kept" },
            "requests": { "40": "revoked", "41": "accepted" },
        } })
        .to_string(),
    )
    .unwrap();
    rig.builtin("RelationshipNotifier");
    rig.after(gateway::READY, r#"{"user":{"id":"5"}}"#);
    let group = u8::from(ChannelType::GroupDm);
    let friend = u8::from(RelationshipType::Friend);
    let incoming = u8::from(RelationshipType::IncomingRequest);
    let bodies = [
        json!({ "id": "5", "username": "me" }),
        json!([{ "id": "11", "name": "Kept Server" }, { "id": "12", "name": "New Server" }]),
        json!([
            { "id": "21", "type": group, "name": null, "recipients": [{ "username": "a" }, { "username": "b" }] },
            { "id": "22", "type": 1, "recipients": [{ "username": "c" }] },
        ]),
        json!([
            { "id": "31", "type": friend, "user": { "username": "kept" } },
            { "id": "41", "type": friend, "user": { "username": "accepted" } },
            { "id": "42", "type": incoming, "user": { "username": "asking" } },
        ]),
    ];
    for (id, body) in (1..).zip(bodies) {
        rig.engine.handle(Task::Settled {
            plugin: "RelationshipNotifier".to_owned(),
            id,
            json: json!({ "status": 200, "headers": {}, "text": body.to_string() }).to_string(),
        });
    }
    assert_eq!(
        std::mem::take(&mut *TOASTS.lock().unwrap()),
        [
            "You are no longer in the group Old Group.",
            "You are no longer in the server Old Server.",
            "You are no longer friends with gone.",
            "Friend request from revoked has been revoked.",
        ]
    );
    assert_eq!(
        rig.storage("RelationshipNotifier")["5"],
        json!({
            "guilds": { "11": "Kept Server", "12": "New Server" },
            "groups": { "21": "a, b" },
            "friends": { "31": "kept", "41": "accepted" },
            "requests": { "42": "asking" },
        })
    );

    rig.after(gateway::GUILD_DELETE, r#"{"id":"12","unavailable":true}"#);
    rig.after(gateway::GUILD_DELETE, r#"{"id":"11"}"#);
    rig.after(gateway::GUILD_CREATE, r#"{"id":"13","properties":{"name":"Joined"}}"#);
    rig.after(gateway::GUILD_DELETE, r#"{"id":"13"}"#);
    rig.after(
        gateway::RELATIONSHIP_REMOVE,
        &json!({ "id": "31", "type": friend }).to_string(),
    );
    rig.after(
        gateway::RELATIONSHIP_REMOVE,
        &json!({ "id": "42", "type": incoming }).to_string(),
    );
    rig.after(
        gateway::CHANNEL_RECIPIENT_REMOVE,
        r#"{"channel_id":"21","user":{"id":"6"}}"#,
    );
    rig.after(
        gateway::CHANNEL_RECIPIENT_REMOVE,
        r#"{"channel_id":"21","user":{"id":"5"}}"#,
    );
    rig.after(
        gateway::CHANNEL_DELETE,
        &json!({ "id": "21", "type": group }).to_string(),
    );
    settings_model::set("plugins.RelationshipNotifier.friends", false);
    rig.after(
        gateway::RELATIONSHIP_REMOVE,
        &json!({ "id": "41", "type": friend }).to_string(),
    );
    settings_model::set("plugins.RelationshipNotifier.friends", true);
    assert_eq!(
        std::mem::take(&mut *TOASTS.lock().unwrap()),
        [
            "You were removed from the server Kept Server.",
            "You were removed from the server Joined.",
            "kept removed you as a friend.",
            "A friend request from asking has been removed.",
            "You were removed from the group a, b.",
        ]
    );
    assert_eq!(
        rig.storage("RelationshipNotifier")["5"],
        json!({ "guilds": { "12": "New Server" }, "groups": {}, "friends": {}, "requests": {} })
    );
    plugins::unregister("RelationshipNotifier");
}

#[test]
fn stores_and_message_helpers_reach_rust() {
    let mut rig = Rig::new();
    crate::api::stores::apply_now(
        gateway::READY,
        json!({
            "user": { "id": "848339671629299742", "username": "thororen" },
            "guilds": [{
                "id": "100",
                "properties": { "name": "Test Guild", "owner_id": "1" },
                "channels": [{ "id": "110", "type": 0 }],
                "roles": [{ "id": "100", "position": 0, "permissions": "3072" }],
            }],
            "merged_members": [[{ "user_id": "848339671629299742", "roles": [] }]],
            "relationships": [{ "id": "1", "type": 2, "user": { "id": "1", "username": "nobody" } }],
        }),
    );
    crate::api::rest::SENT.lock().unwrap().clear();
    crate::api::gateway::enable_local();
    rig.load(
        "TestStores",
        r#"equicord.definePlugin({ async start() {
            const { stores, messages, gateway } = equicord;
            const thrown = fn => { try { fn() } catch (e) { return e.message } };
            equicord.storage.set("out", {
                me: stores.currentUser().username,
                guild: stores.guild("100").name,
                channels: stores.channels("100").map(channel => channel.id),
                blocked: stores.isBlocked("1"),
                friend: stores.isFriend("1"),
                user: equicord.users.get("1")?.username ?? null,
                missing: stores.channel("9") === undefined,
                can: [stores.can("SEND_MESSAGES", "110"), stores.can(2048n, "110"), stores.can("MANAGE_GUILD", "110")],
                permissions: stores.permissions("110"),
                errors: [
                    thrown(() => stores.member("x", "1")),
                    thrown(() => stores.can("NOPE", "110")),
                    thrown(() => gateway.dispatch("READY", {})),
                    thrown(() => gateway.dispatch("MESSAGE_CREATE", { id: "1" })) ?? null,
                ],
            });
            await Promise.allSettled([
                messages.send("110", "hi", { messageReference: { message_id: "5" }, flags: 4096, nonce: "7" }),
                messages.edit("110", "5", "edited"),
                messages.delete("110", "5"),
                messages.react("110", "5", "\u{1F44D}"),
                messages.unreact("110", "5", "name:6", "1"),
                messages.fetch("110", { limit: 10, before: "5" }),
                messages.send("110", "plain"),
            ]);
        } })"#,
    );
    rig.pump();
    assert_eq!(
        rig.storage("TestStores")["out"],
        json!({
            "me": "thororen",
            "guild": "Test Guild",
            "channels": ["110"],
            "blocked": true,
            "friend": false,
            "user": "nobody",
            "missing": true,
            "can": [true, true, false],
            "permissions": "3072",
            "errors": [
                "argument 1: the id is not decimal digits",
                "unknown permission NOPE",
                "READY cannot be dispatched locally",
                null,
            ],
        })
    );
    let sent: Vec<Value> = std::mem::take(&mut *crate::api::rest::SENT.lock().unwrap());
    let routes: Vec<String> = sent
        .iter()
        .map(|request| {
            format!(
                "{} {}",
                request["method"].as_str().unwrap(),
                request["path"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(
        routes,
        [
            "POST /channels/110/messages",
            "PATCH /channels/110/messages/5",
            "DELETE /channels/110/messages/5",
            "PUT /channels/110/messages/5/reactions/%F0%9F%91%8D/@me",
            "DELETE /channels/110/messages/5/reactions/name%3A6/1",
            "GET /channels/110/messages?limit=10&before=5",
            "POST /channels/110/messages",
        ]
    );
    let nonce: u64 = sent[6]["body"]["nonce"].as_str().unwrap().parse().unwrap();
    assert!(nonce >> 22 > 1 << 38, "{nonce} is not a snowflake from now");
    assert_eq!(
        sent[0]["body"],
        json!({
            "content": "hi",
            "nonce": "7",
            "tts": false,
            "flags": 4096,
            "message_reference": { "fail_if_not_exists": false, "message_id": "5" },
        })
    );
    assert_eq!(sent[1]["body"], json!({ "content": "edited" }));
}

#[test]
fn a_plugin_renders_a_message_and_gets_its_clicks() {
    let _serial = message_render::SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut rig = Rig::new();
    rig.load(
        "TestRender",
        r#"equicord.definePlugin({
            renderMessage(message, context) {
                equicord.storage.set("seen", { content: message.content, author: message.author.id, channelId: context.channelId });
                return {
                    content: "Hallo",
                    authorName: "thororen",
                    decorations: [
                        { text: "(she/her)", position: "header" },
                        { text: "Tip", tooltip: "Shown on hover", onClick() { equicord.storage.set("tipped", message.id); } },
                    ],
                    accessories: [{ text: "hi", buttons: [{ label: "Go", onClick() { equicord.storage.set("clicked", message.id); } }] }],
                };
            },
        })"#,
    );
    let shown = Shown {
        message: 4,
        channel: 3,
        author: 848339671629299742,
        content: "hello".to_owned(),
    };
    rig.engine.handle(Task::Render {
        shown,
        generation: u64::MAX,
        stamp: 0,
    });
    assert_eq!(
        rig.storage("TestRender")["seen"],
        json!({ "content": "hello", "author": "848339671629299742", "channelId": "3" })
    );
    rig.engine.handle(Task::Click(Click {
        plugin: "TestRender".to_owned(),
        message: 4,
        key: "a0.0".to_owned(),
    }));
    assert_eq!(rig.storage("TestRender")["clicked"], json!("4"));
    rig.engine.handle(Task::Click(Click {
        plugin: "TestRender".to_owned(),
        message: 4,
        key: "d1".to_owned(),
    }));
    assert_eq!(rig.storage("TestRender")["tipped"], json!("4"));
}

#[test]
fn a_plugin_renders_a_profile_and_a_member_row_and_gets_its_clicks() {
    let _serial = profiles::SERIAL.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut rig = Rig::new();
    rig.load(
        "TestProfile",
        r#"equicord.definePlugin({
            renderProfile(user, context) {
                equicord.storage.set("profile", { id: user.id, userId: context.userId, guildId: context.guildId });
                return {
                    badges: [{ text: "Donor", tooltip: "Thanks", onClick() { equicord.storage.set("badge", context.userId); } }],
                    sections: [{ title: "Time", lines: ["12:00"], buttons: [{ label: "Copy", onClick() { equicord.storage.set("copied", context.userId); } }] }],
                };
            },
            renderMember(user, context) {
                equicord.storage.set("member", { id: user.id, type: context.type });
                return { decorations: [{ text: "(she/her)" }] };
            },
        })"#,
    );
    let shown = profiles::Shown {
        surface: profiles::Surface::Profile,
        user: 848339671629299742,
        guild: 1,
    };
    rig.engine.handle(Task::Profile {
        shown,
        generation: u64::MAX,
    });
    assert_eq!(
        rig.storage("TestProfile")["profile"],
        json!({ "id": "848339671629299742", "userId": "848339671629299742", "guildId": "1" })
    );
    rig.engine.handle(Task::Profile {
        shown: profiles::Shown {
            surface: profiles::Surface::Member,
            guild: 0,
            ..shown
        },
        generation: u64::MAX,
    });
    assert_eq!(
        rig.storage("TestProfile")["member"],
        json!({ "id": "848339671629299742", "type": "dm" })
    );
    for (key, stored) in [("s0.0", "copied"), ("b0", "badge")] {
        rig.engine.handle(Task::ProfileClick(profiles::Click {
            plugin: "TestProfile".to_owned(),
            surface: profiles::Surface::Profile,
            user: 848339671629299742,
            key: key.to_owned(),
        }));
        assert_eq!(rig.storage("TestProfile")[stored], json!("848339671629299742"));
    }
}

#[test]
fn sed_enhanced_edits_or_deletes_the_last_own_message() {
    let mut rig = Rig::new();
    crate::api::stores::apply_now(
        gateway::READY,
        json!({ "user": { "id": "1", "username": "me" }, "guilds": [] }),
    );
    let message = |id: &str, author: &str, content: &str| json!({ "id": id, "channel_id": "120", "type": 0, "author": { "id": author, "username": author }, "content": content, "attachments": [] });
    crate::api::stores::apply_now(gateway::MESSAGE_CREATE, message("5", "1", "a cat and a cat"));
    crate::api::stores::apply_now(gateway::MESSAGE_CREATE, message("6", "2", "a cat"));
    crate::api::gateway::enable_local();
    crate::api::rest::SENT.lock().unwrap().clear();
    rig.builtin("SedEnhanced");
    let send = |content: &str| json!({ "channelId": "120", "content": content, "nonce": "9" }).to_string();
    for content in [
        "s/cat/dog/g",
        "s/c.t/cow/",
        "s/c.t/cow/r",
        "s|a cat and a cat||",
        "s/[/x/r",
    ] {
        assert!(
            matches!(rig.before("equicord:send", &send(content)), Some(Verdict::Drop)),
            "{content}"
        );
    }
    for content in ["hello", "s/x", "say s/a/b/"] {
        assert!(
            matches!(rig.before("equicord:send", &send(content)), Some(Verdict::Replace(_))),
            "{content}"
        );
    }

    let (sender, tasks) = channel::<Task>();
    let close = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        drop(sender);
    });
    rig.engine.run(&tasks);
    close.join().unwrap();

    let sent: Vec<Value> = std::mem::take(&mut *crate::api::rest::SENT.lock().unwrap());
    let requests: Vec<String> = sent
        .iter()
        .map(|request| {
            format!(
                "{} {} {}",
                request["method"].as_str().unwrap(),
                request["path"].as_str().unwrap(),
                request["body"]["content"]
            )
        })
        .collect();
    assert_eq!(
        requests,
        [
            r#"PATCH /channels/120/messages/5 "a dog and a dog""#,
            r#"PATCH /channels/120/messages/5 "a cow and a cat""#,
            "DELETE /channels/120/messages/5 null",
        ]
    );
    plugins::unregister("SedEnhanced");
}

#[test]
fn reply_ping_control_adds_or_removes_the_ping() {
    let mut rig = Rig::new();
    crate::api::stores::apply_now(
        gateway::READY,
        json!({ "user": { "id": "1", "username": "me" }, "guilds": [] }),
    );
    rig.builtin("ReplyPingControl");
    let reply = |author: &str, to: &str, mentions: Value| {
        json!({
            "id": "7",
            "channel_id": "120",
            "type": 19,
            "author": { "id": author, "username": author },
            "content": "hi",
            "mentions": mentions,
            "message_reference": { "channel_id": "120", "message_id": "5" },
            "referenced_message": { "author": { "id": to, "username": to } },
        })
        .to_string()
    };
    let mentions = |rig: &mut Rig, data: &str| match rig.before(gateway::MESSAGE_CREATE, data) {
        Some(Verdict::Replace(json)) => serde_json::from_str::<Value>(&json).unwrap()["mentions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|user| user["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>(),
        Some(Verdict::Pass) => vec!["pass".to_owned()],
        _ => panic!("message was not answered"),
    };
    assert_eq!(
        mentions(&mut rig, &reply("2", "1", json!([{ "id": "1" }, { "id": "3" }]))),
        ["3"]
    );
    assert_eq!(mentions(&mut rig, &reply("2", "3", json!([{ "id": "3" }]))), ["pass"]);
    assert_eq!(mentions(&mut rig, &reply("1", "1", json!([]))), ["pass"]);
    settings_model::put("plugins.ReplyPingControl.alwaysPingOnReply", json!(true));
    assert_eq!(mentions(&mut rig, &reply("2", "1", json!([]))), ["1"]);
    settings_model::put("plugins.ReplyPingControl.replyPingBlacklist", json!("4, 2"));
    assert_eq!(
        mentions(&mut rig, &reply("2", "1", json!([{ "id": "1" }]))),
        Vec::<String>::new()
    );
    settings_model::put("plugins.ReplyPingControl.alwaysPingOnReply", json!(false));
    settings_model::put("plugins.ReplyPingControl.replyPingBlacklist", json!(""));
    settings_model::put("plugins.ReplyPingControl.replyPingWhitelist", json!("2"));
    assert_eq!(mentions(&mut rig, &reply("2", "1", json!([]))), ["1"]);
    plugins::unregister("ReplyPingControl");
}
