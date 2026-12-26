use std::sync::Arc;
use std::sync::mpsc::Receiver;

use super::engine::Engine;
use super::*;

use crate::api::settings_model::tests::LOCK;
use crate::utils::fnv::{FNV1A_64_OFFSET, fnv1a_64};

struct Rig {
    engine: Engine,
    tasks: Receiver<Task>,
    home: std::path::PathBuf,
    loaded: Vec<String>,
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl Rig {
    fn new() -> Rig {
        let lock = LOCK.lock().unwrap_or_else(|err| err.into_inner());
        static HOMES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = HOMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let home = std::env::temp_dir().join(format!("eq-bridge-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        // SAFETY: the test holds LOCK, so no other test uses the variable.
        unsafe { std::env::set_var("EQUICORD_HOME", &home) };
        let (sender, tasks) = channel();
        *TASKS.lock().unwrap() = Some(sender);
        Rig {
            engine: Engine::new().unwrap(),
            tasks,
            home,
            loaded: Vec::new(),
            _lock: lock,
        }
    }

    fn load(&mut self, name: &str, body: &str) {
        self.loaded.push(name.to_owned());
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
        let deadline = Instant::now() + before_limit(event);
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

    fn message_accessory(&mut self, owner: &str, channel: u64, id: u64, mut message: Value) -> Value {
        message["channel_id"] = json!(channel.to_string());
        message["id"] = json!(id.to_string());
        crate::api::state::ingest("MESSAGE_CREATE", &message.to_string());
        let render = || {
            let entries = crate::plugin_api::extensions::visible_for_slot("message_accessory");
            crate::plugin_api::message_accessories::resolve(channel, id, entries, || None)
        };
        render();
        self.pump();
        render()
            .into_iter()
            .filter_map(|child| child.entry)
            .find(|entry| entry.owner == owner)
            .unwrap_or_else(|| panic!("missing {owner} accessory"))
            .meta["node"]
            .clone()
    }

    fn builtin(&mut self, name: &str) {
        let (_, code) = BUILTIN
            .iter()
            .find(|(_, code)| code.starts_with(&format!("// @name {name}\n")))
            .unwrap();
        self.loaded.push(name.to_owned());
        settings_model::set(&format!("plugins.{name}.enabled"), true);
        self.engine.load(parse(code, false).unwrap());
    }

    fn disable(&mut self, name: &str) {
        let key = format!("plugins.{name}.enabled");
        settings_model::set(&key, false);
        self.engine.handle(Task::Setting(key));
        plugins::unregister(name);
    }

    fn click(&mut self, slot: &str, owner: &str, id: &str, extra: Value) {
        let mut event = json!({ "slot": slot, "owner": owner, "id": id });
        event
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let name = if slot == "context_menu" {
            "equicord:context-menu-click"
        } else {
            "equicord:extension-click"
        };
        self.after(name, &event.to_string());
        self.pump();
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

    fn render_ui(&mut self, plugin: &str, key: &str) -> Option<Value> {
        let (reply, rx) = sync_channel(1);
        self.engine.handle(Task::RenderUi {
            plugin: plugin.to_owned(),
            key: key.to_owned(),
            deadline: std::time::Instant::now() + BEFORE_LIMIT,
            reply,
        });
        rx.recv()
            .ok()
            .flatten()
            .map(|json| serde_json::from_str(&json).expect("valid UiNode JSON"))
    }

    fn ui_action(&mut self, plugin: &str, key: &str, action: &str, value: Option<&str>) {
        let (reply, rx) = sync_channel(1);
        self.engine.handle(Task::UiAction {
            plugin: plugin.to_owned(),
            key: key.to_owned(),
            action: action.to_owned(),
            value: value.map(str::to_owned),
            reply,
        });
        let _ = rx.recv();
    }

    fn record_rest(&self) -> std::sync::Arc<Mutex<Vec<Value>>> {
        let recorded = std::sync::Arc::new(Mutex::new(Vec::new()));
        let sink = recorded.clone();
        crate::api::rest::set_test_mock(Some(move |req: &Value| {
            sink.lock().unwrap().push(req.clone());
            Ok(crate::api::rest::Response {
                status: 200,
                headers: std::collections::BTreeMap::new(),
                text: "{}".to_owned(),
                bytes: b"{}".to_vec(),
            })
        }));
        recorded
    }
}

fn assert_valid_ui_node(node: &Value, ctx: &str) {
    let kind = node["type"]
        .as_str()
        .unwrap_or_else(|| panic!("{ctx}: UiNode missing string `type`: {node}"));
    match kind {
        "stack" | "row" | "card" => {
            let children = node["children"]
                .as_array()
                .unwrap_or_else(|| panic!("{ctx}: `{kind}` missing `children` array"));
            for (i, child) in children.iter().enumerate() {
                assert_valid_ui_node(child, &format!("{ctx}.{kind}[{i}]"));
            }
        }
        "scroll" => {
            for (i, child) in node["children"].as_array().into_iter().flatten().enumerate() {
                assert_valid_ui_node(child, &format!("{ctx}.scroll[{i}]"));
            }
        }
        "icon_grid" => assert!(node["icons"].is_array(), "{ctx}: `icon_grid` missing `icons`: {node}"),
        "divider" | "heading" | "text" | "notice" | "icon" | "info_icon" | "tabs" | "avatar" | "user_mention" => {}
        "image" => assert!(node["src"].as_str().is_some(), "{ctx}: `image` missing `src`: {node}"),
        "badge" | "code" | "markdown" => assert!(
            node["text"].as_str().is_some(),
            "{ctx}: `{kind}` missing `text`: {node}"
        ),
        "input" | "select" | "switch" | "button" | "slider" | "color" => {
            assert!(
                node["action"].as_str().is_some_and(|a| !a.is_empty()),
                "{ctx}: `{kind}` missing non-empty `action`: {node}"
            );
            if kind == "select" {
                assert!(
                    node["options"].as_array().is_some(),
                    "{ctx}: `select` missing `options` array: {node}"
                );
            }
            if kind == "slider" {
                assert!(
                    node["markers"].as_array().is_some(),
                    "{ctx}: `slider` missing `markers` array: {node}"
                );
            }
        }
        other => panic!("{ctx}: unknown UiNode type `{other}`"),
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        for name in std::mem::take(&mut self.loaded) {
            let key = format!("plugins.{name}.enabled");
            settings_model::set(&key, false);
            self.engine.handle(Task::Setting(key));
            plugins::unregister(&name);
        }
        crate::api::rest::clear_test_mock();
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
    let code = "// @name TestHeader\n// @description Does it.\n// @author some one 123\n// @author anon\n// @tags Chat, Fun ,\n// @enabled true\n// @vencord true\n// @modified true\n\n(() => {})(); // @description Late";
    let source = parse(code, false).unwrap();
    assert_eq!(source.name, "TestHeader");
    assert_eq!(source.manifest["description"], "Does it.");
    let restart = parse("// @name TestRestart\n// @requiresRestart true", false).unwrap();
    assert_eq!(restart.manifest["requiresRestart"], true);
    assert_eq!((source.authors[0].name, source.authors[0].id), ("some one", 123));
    assert_eq!((source.authors[1].name, source.authors[1].id), ("anon", 0));
    assert!(source.enabled && source.vencord && source.modified);
    assert_eq!(source.tags, ["Chat", "Fun"]);
    for bad in ["", "// @name ../x", "// @name a b", "(() => {})()"] {
        assert!(parse(bad, true).is_err());
    }
}

#[test]
fn a_source_follows_its_header_and_stored_switch() {
    let _home = crate::api::settings_model::tests::Home::new("source-enabled");
    let required = parse("// @name TestRequiredSource\n// @required true", false).unwrap();
    let default_on = parse("// @name TestDefaultOnSource\n// @enabled true", false).unwrap();
    let default_off = parse("// @name TestDefaultOffSource", false).unwrap();
    assert!(required.enabled());
    assert!(default_on.enabled());
    assert!(!default_off.enabled());
    settings_model::set("plugins.TestRequiredSource.enabled", false);
    settings_model::set("plugins.TestDefaultOnSource.enabled", false);
    settings_model::set("plugins.TestDefaultOffSource.enabled", true);
    assert!(required.enabled());
    assert!(!default_on.enabled());
    assert!(default_off.enabled());
}

#[test]
fn gif_maker_offers_supported_images_and_respects_the_selected_attachment() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    rig.builtin("GifMaker");
    for (id, filename, mime, offered) in [
        ("1", "test.png", "", true),
        ("2", "test.txt", "", false),
        ("5", "no-extension", "image/gif", true),
        ("6", "test.png", "text/plain", false),
    ] {
        crate::api::state::ingest(
            "MESSAGE_CREATE",
            &json!({
                "id": id, "channel_id": "3", "author": { "id": "1", "username": "nobody" },
                "attachments": [{ "filename": filename, "content_type": mime, "url": "https://example.invalid/test.png" }]
            })
            .to_string(),
        );
        let menu = json!({
            "navId": "message", "navIds": ["message"], "messageId": id,
            "channelId": "3", "children": []
        });
        let verdict = rig.before(crate::plugin_api::context_menu::PATCH_EVENT, &menu.to_string());
        assert_eq!(
            matches!(verdict, Some(Verdict::Replace(json)) if json.contains("Make GIF")),
            offered
        );
    }
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        r#"{"id":"4","channel_id":"3","embeds":[{"image":{"url":"https://example.invalid/cover.png"}}]}"#,
    );
    let mut menu =
        json!({"navId":"image-context","navIds":["image-context"],"channelId":"3","messageId":"4","children":[]});
    let event = crate::plugin_api::context_menu::PATCH_EVENT;
    assert!(matches!(rig.before(event, &menu.to_string()), Some(Verdict::Replace(json)) if json.contains("Make GIF")));
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        r#"{"id":"7","channel_id":"3","content":"look <https://example.invalid/clip.gif?size=2>"}"#,
    );
    menu["messageId"] = json!("7");
    assert!(matches!(rig.before(event, &menu.to_string()), Some(Verdict::Replace(json)) if json.contains("Make GIF")));
    menu["emojiId"] = json!("88");
    assert!(!matches!(rig.before(event, &menu.to_string()), Some(Verdict::Replace(json)) if json.contains("Make GIF")));
    menu.as_object_mut().unwrap().remove("emojiId");
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        r#"{"id":"8","channel_id":"3","content":"https://example.invalid/clip.gif.txt"}"#,
    );
    menu["messageId"] = json!("8");
    assert!(!matches!(rig.before(event, &menu.to_string()), Some(Verdict::Replace(json)) if json.contains("Make GIF")));
    menu["messageId"] = json!("4");
    menu["attachmentId"] = json!("999");
    assert!(!matches!(rig.before(event, &menu.to_string()), Some(Verdict::Replace(json)) if json.contains("Make GIF")));
    crate::api::state::reset();
}

#[test]
fn more_stickers_pages_packs_and_preserves_drafts() {
    let mut rig = Rig::new();
    let plugin = "MoreStickers";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name MoreStickers\n"))
        .unwrap();
    settings_model::set("plugins.MoreStickers.enabled", true);
    settings_model::set("plugins.MoreStickers.promptToUpload", false);
    rig.load(plugin,&[
        "((equicord,fetch) => {\n",code,r#"
        })({
            ...equicord,
            stores: {...equicord.stores,activeChannelId: () => "41"},
            composer: {getDraft: () => equicord.storage.get("inserted") ? "" : "typed",
                insertText: text => equicord.storage.set("inserted",text)},
            dataStore: {...equicord.dataStore,
                get: async key => {
                    if (key === "MoreStickers:Packs") return [{id:"p",title:"Test"}];
                    if (key === "p") return {stickers:Array.from({length:21},(_,i) => ({
                        id:String(i),title:String(i),image:"https://example.com/"+i+".png",stickerPackId:"p"
                    }))};
                    return [];
                },
                update: async (key,fn) => equicord.storage.set("recent",fn(equicord.storage.get("recent")))
            },
            images: {
                decode: async () => [{width:20,height:10,delay:40},{width:20,height:10,delay:70}],
                canvas: async (width,height,layers) => {
                    equicord.storage.set("size",[width,height,layers[0].width,layers[0].height]);
                    return {width,height};
                },
                encodeGif: async frames => new Uint8Array(frames.map(f => f.delay))
            },
            RestAPI: {post: async ({url,body}) => {
                if (url.endsWith("/attachments")) return {ok:true,body:{attachments:[{upload_url:"https://example.com/local",upload_filename:"file"}]}};
                equicord.storage.set("upload",[url,body.attachments[0].filename]);
                return {ok:true};
            }},
            ui: {...equicord.ui,modals:{...equicord.ui.modals,open(options) {
                Promise.resolve().then(async () => {
                    await options.onAction("next");
                    await options.onAction("sticker-20");
                });
                return {close:options.onClose,update:patch=>equicord.storage.set("page",patch.body)};
            }}}
        },async (url,opts) => {
            if (opts?.method === "PUT") equicord.storage.set("bytes",[...opts.body]);
            return {ok:true,bytes:async () => new Uint8Array([0])};
        });
        "#,
    ].concat());
    rig.pump();
    rig.click("chat_button", plugin, "more-stickers", json!({"channelId":"41"}));
    rig.pump();
    let data = rig.storage(plugin);
    assert_eq!(data["page"]["children"][1]["children"][0]["action"], "sticker-20");
    assert_eq!(data["inserted"], " https://example.com/20.png");
    assert!(data["upload"].is_null());
    rig.click("chat_button", plugin, "more-stickers", json!({"channelId":"41"}));
    rig.pump();
    let data = rig.storage(plugin);
    assert_eq!(data["size"], json!([160, 160, 160, 80]));
    assert_eq!(data["bytes"], json!([40, 70]));
    assert_eq!(data["upload"], json!(["/channels/41/messages", "sticker.gif"]));
    assert_eq!(data["recent"].as_array().unwrap().len(), 1);
    rig.disable(plugin);
    settings_model::remove("plugins.MoreStickers.promptToUpload");
}

#[test]
fn quick_reactions_use_session_counts_favorites_and_grid_limits() {
    let mut rig = Rig::new();
    let plugin = "MoreQuickReactions";
    settings_model::set("plugins.SuperReactionTweaks.enabled", false);
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name MoreQuickReactions\n"))
        .unwrap();
    for (key, value) in [
        ("enabled", json!(true)),
        ("reactionCount", json!(5)),
        ("rows", json!(1)),
        ("columns", json!(2)),
        ("compactMode", json!(true)),
        ("scroll", json!(true)),
        ("frequentEmojis", json!(true)),
    ] {
        settings_model::put(&format!("plugins.{plugin}.{key}"), value);
    }
    rig.load(
        plugin,
        &[
            "((equicord) => {\n",
            code,
            r#"
        })({
            ...equicord,
            stores: {...equicord.stores,me: () => ({id:"100", premium_type:1}),channel: () => ({type:1}),
                message: () => ({reactions:[{me:true,emoji:{name:"⭐"}}]}),
                loadFrecency: async () => ({favoriteEmojis:{emojis:["🍏"]}})
            },
            RestAPI: {
                del: path => equicord.storage.set("removed",decodeURIComponent(path)),
                put: path => equicord.storage.set("added",decodeURIComponent(path))
            },
            ui: {...equicord.ui, modals: {...equicord.ui.modals, open(options) {
                equicord.storage.set("grid",options.body);
                Promise.resolve().then(() => {
                    if (equicord.storage.get("added")?.includes("?type=1")) options.onAction("burst","false");
                    options.onAction("pick-0");
                });
                return {close: () => {}};
            }}}
        });
        "#,
        ]
        .concat(),
    );
    rig.after("MESSAGE_REACTION_ADD", r#"{"user_id":"200","emoji":{"name":"☀️"}}"#);
    rig.after("MESSAGE_REACTION_ADD", r#"{"user_id":"100","emoji":{"name":"⭐"}}"#);
    let click = r#"{"slot":"context_menu","target":"message","owner":"MoreQuickReactions","id":"quick-reactions","messageId":"22","channelId":"11"}"#;
    rig.after("equicord:context-menu-click", click);
    rig.pump();
    let data = rig.storage(plugin);
    let grid = &data["grid"];
    assert_valid_ui_node(grid, plugin);
    assert_eq!(grid["type"], "scroll");
    assert_eq!(grid["children"].as_array().unwrap().len(), 3);
    assert_eq!(grid["children"][2]["children"].as_array().unwrap().len(), 1);
    assert_eq!(grid["children"][0]["children"][0]["size"], "small");
    assert_eq!(data["removed"], "/channels/11/messages/22/reactions/⭐/@me");
    for setting in ["scroll", "frequentEmojis"] {
        let key = format!("plugins.{plugin}.{setting}");
        settings_model::set(&key, false);
        rig.engine.handle(Task::Setting(key));
    }
    rig.after("equicord:context-menu-click", click);
    rig.pump();
    let data = rig.storage(plugin);
    assert_eq!(data["grid"]["type"], "stack");
    assert_eq!(data["grid"]["children"].as_array().unwrap().len(), 1);
    assert_eq!(data["added"], "/channels/11/messages/22/reactions/🍏/@me");
    settings_model::set("plugins.SuperReactionTweaks.superReactByDefault", true);
    rig.builtin("SuperReactionTweaks");
    rig.after("equicord:context-menu-click", click);
    rig.pump();
    let data = rig.storage(plugin);
    assert_valid_ui_node(&data["grid"], plugin);
    assert_eq!(data["grid"]["children"][0]["value"], true);
    assert_eq!(data["added"], "/channels/11/messages/22/reactions/🍏/@me?type=1");
    rig.after("equicord:context-menu-click", click);
    rig.pump();
    assert_eq!(
        rig.storage(plugin)["added"],
        "/channels/11/messages/22/reactions/🍏/@me"
    );
    rig.disable("SuperReactionTweaks");
    settings_model::remove("plugins.SuperReactionTweaks.superReactByDefault");
    settings_model::remove("plugins.SuperReactionTweaks.enabled");
    rig.disable(plugin);
    for key in [
        "enabled",
        "reactionCount",
        "rows",
        "columns",
        "compactMode",
        "scroll",
        "frequentEmojis",
    ] {
        settings_model::remove(&format!("plugins.{plugin}.{key}"));
    }
}

#[test]
fn support_debug_reports_client_and_loader_builds() {
    let mut rig = Rig::new();
    settings_model::set("plugins.SupportHelper.enabled", true);
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name SupportHelper\n"))
        .unwrap();
    rig.load(
        "SupportHelper",
        &[
            "((equicord) => {\n",
            code,
            r#"
        })({
            ...equicord,
            stores: {...equicord.stores, me: () => ({id:"343383572805058560"})},
            userSettings: {...equicord.userSettings, getSetting: () => false},
            native: {...equicord.native, getDebugInfo: () => ({
                equicordVersion:"2", buildTimestamp:1704067200, debugBuild:true,
                buildChannel:"canary", clientVersion:"1.2", buildId:"123", userplugins:[]
            })}
        });
        "#,
        ]
        .concat(),
    );
    let info = rig.send("/equicord-debug");
    for expected in [
        "Discord Phoenix canary 1.2 123",
        "2024-01-01",
        "Debug Build",
        "Over Two Weeks Old",
        "Activity Sharing Disabled",
        "Link Embeds Disabled",
    ] {
        assert!(info.contains(expected), "{info}");
    }
    assert!(!info.contains("/commit/"));
}

#[test]
fn super_reaction_limit_keeps_burst_counts_intact() {
    let mut rig = Rig::new();
    let limit = "plugins.SuperReactionTweaks.superReactionPlayingLimit";
    settings_model::put(limit, json!(0));
    rig.builtin("SuperReactionTweaks");
    let event = r##"{"type":1,"burst":true,"burst_colors":["#ffffff"],"user_id":"100"}"##;
    let Some(Verdict::Replace(value)) = rig.before("MESSAGE_REACTION_ADD", event) else {
        panic!("expected filtered colors");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&value).unwrap(),
        json!({"type":1,"burst":true,"user_id":"100"})
    );
    settings_model::remove(limit);
}

#[test]
fn more_commands_resizes_gifs_and_builds_an_avatar_cloud() {
    use crate::api::{rest, state};
    let mut rig = Rig::new();
    state::reset();
    state::ingest(
        "READY",
        r#"{"user":{"id":"100"},"users":[{"id":"101","username":"A"},{"id":"102","username":"B"}],"guilds":[]}"#,
    );
    rest::set_test_mock(Some(|req: &Value| {
        assert_eq!(req["path"], "/users/@me/affinities/users");
        let text =
            json!({"user_affinities":[{"user_id":"101","dm_probability":0.1},{"user_id":"102","dm_probability":0.9}]})
                .to_string();
        Ok(rest::Response {
            status: 200,
            headers: Default::default(),
            bytes: text.as_bytes().to_vec(),
            text,
        })
    }));
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name MoreCommands\n"))
        .unwrap();
    settings_model::set("plugins.MoreCommands.enabled", true);
    rig.load("MoreCommands",&[
        "((equicord, fetch) => {\n",code,r#"
        })({
            ...equicord,
            commands: {...equicord.commands, uploads: {...equicord.commands.uploads,
                getUpload: () => ({filename:"sample.png",isImage:true,item:{file:{bytes: async () => new Uint8Array([1])}}})
            }},
            images: {
                decode: async () => [40,70].map(delay => ({width:8,height:4,delay,data:new Uint8Array(128).fill(255)})),
                canvas: async (width,height,layers) => {
                    if (layers.length === 2) equicord.storage.set("cloud",layers.map(l => [l.width,l.image.data[3],l.image.data[83]]));
                    return {width,height};
                },
                encodeGif: async frames => new Uint8Array(frames.flatMap(f => [f.width,f.height,f.delay])),
                encodePng: async () => new Uint8Array([42])
            },
            files: {...equicord.files,saveBytes: (name,bytes) => equicord.storage.set("export",[name,...bytes])}
        },async () => ({ok:true,bytes:async () => new Uint8Array([1])}));
        "#,
    ].concat());
    rig.pump();
    crate::plugin_api::commands::set_native_args(
        "/imgtogif sample.png 12".to_owned(),
        json!([
            {"name":"image","value":"sample.png","upload":{"id":7,"filename":"sample.png","size":1}},
            {"name":"width","value":12}
        ]),
    );
    for (command, expected) in [
        ("/imgtogif sample.png 12", json!(["sample.gif", 12, 6, 40, 12, 6, 70])),
        ("/friendcloud", json!(["affinities-cloud.png", 42])),
    ] {
        let payload = json!({"channelId":"1","content":command,"nonce":"1"}).to_string();
        assert!(matches!(rig.before("equicord:send", &payload), Some(Verdict::Drop)));
        let (sender, tasks) = channel::<Task>();
        let close = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            drop(sender);
        });
        rig.engine.run(&tasks);
        close.join().unwrap();
        rig.pump();
        assert_eq!(rig.storage("MoreCommands")["export"], expected);
    }
    assert_eq!(
        rig.storage("MoreCommands")["cloud"],
        json!([[240, 0, 255], [120, 0, 255]])
    );
    rig.disable("MoreCommands");
    rest::clear_test_mock();
    state::reset();
}

#[test]
fn sekai_stickers_switch_poses_and_save_captioned_pngs() {
    let mut rig = Rig::new();
    let plugin = "SekaiStickers";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name SekaiStickers\n"))
        .unwrap();
    settings_model::set("plugins.SekaiStickers.enabled", true);
    settings_model::set("plugins.SekaiStickers.AutoCloseModal", true);
    rig.load(
        plugin,
        &[
            "((equicord,fetch) => {\n",
            code,
            r#"
        })({...equicord,
            images:{
                decode:async () => [{width:300,height:300}],
                text:async (width,caption,{size,color}) => {
                    equicord.storage.set("caption",[caption,size,color]);
                    return {width,height:1,data:new Uint8Array(width*4).fill(255)};
                },
                canvas:async (w,h,layers) => {
                    equicord.storage.set("frame",[w,h,layers[0].x,layers.length,layers.at(-1).image.data?.some(x=>x)]);
                    return {};
                },
                encodePng:async () => new Uint8Array([1,2])
            },
            files:{...equicord.files,saveBytes:async (name,bytes) => {
                equicord.storage.set("saved",[name,...bytes]);
                return true;
            }},
            ui:{...equicord.ui,modals:{...equicord.ui.modals,open(opts) {
                let started = false;
                return {
                    close() {equicord.storage.set("closed",true);opts.onClose();},
                    update({body}) {
                        if (started || body.children[1].type!=="image") return;
                        started = true;
                        opts.onAction("character","0");
                        opts.onAction("pose","2");
                        opts.onAction("caption","Test");
                        opts.onAction("curve");
                        opts.onAction("save");
                    }
                };
            }}}
        },async url=>{
            equicord.storage.set("url",url);
            return {ok:true,bytes:async()=>new Uint8Array([1])};
        });
    "#,
        ]
        .concat(),
    );
    rig.click("chat_button", plugin, "sekai-stickers", json!({"channelId":"41"}));
    rig.pump();
    let data = rig.storage(plugin);
    assert_eq!(data["url"], "https://st.ayaka.one/img/airi/Airi_02.png");
    assert_eq!(data["caption"], json!(["Test", 28, 0xfb8aacff_u32]));
    assert_eq!(data["frame"], json!([296, 256, 20, 3, true]));
    assert_eq!(data["saved"], json!(["Airi_02.png", 1, 2]));
    assert_eq!(data["closed"], true);
}

#[test]
fn remix_opens_the_selected_attachment_and_exports_the_rotated_crop() {
    let mut rig = Rig::new();
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name RemixRevived\n"))
        .unwrap();
    settings_model::set("plugins.RemixRevived.enabled", true);
    rig.load(
        "RemixRevived",
        &[
            "((equicord,fetch) => {\n",
            code,
            r#"
        })({...equicord,
            stores:{...equicord.stores,message:() => ({attachments:["a","b"].map(id => ({
                id,filename:id+".png",url:"https://cdn.discordapp.com/"+id+".png"
            }))})},
            images:{
                decode:async () => [{width:800,height:600}],
                text:async (width,caption) => ({width,height:60,caption}),
                canvas:async (width,height,layers) => ({width,height,layers}),
                encodePng:async frame => {
                    if (frame.width===600) equicord.storage.set("result",frame);
                    return new Uint8Array([1]);
                }
            },
            files:{...equicord.files,saveBytes:async name => equicord.storage.set("filename",name)},
            ui:{...equicord.ui,modals:{...equicord.ui.modals,open(opts) {
                return {update({body}) {
                    equicord.storage.set("preview",body.children[0]);
                    Promise.resolve().then(async () => {
                        await opts.onAction("rotate");
                        await opts.onAction("zoom","150");
                        await opts.onAction("mirror");
                        await opts.onAction("caption","Example");
                        await opts.onAction("save");
                        opts.onClose();
                    });
                }};
            }}}
        },async url => {
            equicord.storage.set("url",url);
            return {ok:true,bytes:async () => new Uint8Array([1])};
        });
        "#,
        ]
        .concat(),
    );
    rig.before(
        "equicord:context-menu-patch",
        r#"{"navId":"message","navIds":["message"],"channelId":"2","messageId":"1","attachmentId":"b","children":[]}"#,
    );
    rig.click(
        "context_menu",
        "RemixRevived",
        "vc-remix",
        json!({"target":"message","channelId":"2","messageId":"1"}),
    );
    rig.pump();
    let saved = rig.storage("RemixRevived");
    assert_eq!(saved["url"], "https://cdn.discordapp.com/b.png");
    assert_eq!(saved["preview"]["height"], 240);
    assert_eq!(saved["filename"], "remix.png");
    let result = &saved["result"];
    assert_eq!(result["height"], 800);
    let image = &result["layers"][0];
    assert_eq!(image["rotate"], 90);
    assert_eq!(image["flipX"], true);
    assert_eq!(image["x"], -150);
    assert_eq!(result["layers"][1]["image"]["caption"], "Example");
}

#[test]
fn gif_maker_previews_the_bubble_and_preserves_frame_delays() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name GifMaker\n"))
        .unwrap();
    settings_model::set("plugins.GifMaker.enabled", true);
    rig.load(
        "GifMaker",
        &[
            "((equicord, fetch) => {\n",
            code,
            r#"
        })({
            ...equicord,
            images: {
                decode: async () => [40,70].map(delay => ({width:100,height:100,delay})),
                canvas: async (width,height,layers) => {
                    const mask = layers[1]?.image.data;
                    if (mask) equicord.storage.set("alpha", [mask[3],mask[4*(100*20+24)+3],mask[mask.length-1]]);
                    return {width,height};
                },
                encodePng: async () => new Uint8Array([1]),
                encodeGif: async frames => new Uint8Array(frames.map(f => f.delay))
            },
            files: {...equicord.files, saveBytes: (_, bytes) => equicord.storage.set("delays",[...bytes])},
            ui: {...equicord.ui, modals: {...equicord.ui.modals, open(options) {
                if (options.title === "First Frame") equicord.storage.set("preview",options.body.src);
                else Promise.resolve().then(async () => {
                    await options.onAction("mode","speechbubble");
                    await options.onAction("preview");
                    await options.onAction("export");
                });
                return { update() {}, close() {} };
            }}}
        }, async () => ({ok:true,bytes:()=>new Uint8Array()}));"#,
        ]
        .concat(),
    );
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        r#"{"id":"1","channel_id":"2","embeds":[{"image":{"url":"https://example.invalid/a.png"}}]}"#,
    );
    rig.before(
        crate::plugin_api::context_menu::PATCH_EVENT,
        r#"{"navId":"message","navIds":["message"],"channelId":"2","messageId":"1","children":[]}"#,
    );
    rig.click(
        "context_menu",
        "GifMaker",
        "vc-gifmaker",
        json!({"target":"message","channelId":"2","messageId":"1"}),
    );
    let saved = rig.storage("GifMaker");
    assert_eq!(saved["alpha"], json!([255, 255, 0]));
    assert_eq!(saved["preview"], "data:image/png;base64,AQ==");
    assert_eq!(saved["delays"], json!([40, 70]));
    rig.disable("GifMaker");
    crate::api::state::reset();
}

#[test]
fn image_layers_clip_and_round_trip_through_png_and_animated_gif() {
    let mut rig = Rig::new();
    rig.load("ImageTest", r#"
        let result = {};
        equicord.definePlugin({
            gatewayBefore: { TEST: () => result },
            async start() {
                const { canvas, decode, encodeGif, encodePng } = equicord.images;
                const red = { width: 1, height: 1, data: new Uint8Array([255, 0, 0, 255]), delay: 30 };
                const blue = { ...red, data: new Uint8Array([0, 0, 255, 255]) };
                const frame = await canvas(3, 1, [
                    { image: red, x: -1, y: 0, width: 3, height: 1 },
                    { image: blue, x: 1, y: 0, width: 1, height: 1 },
                ]);
                const [png] = await decode(await encodePng(frame));
                const gif = await decode(await encodeGif([{ ...png, delay: 27 }, { ...frame, delay: 50 }]));
                result = { pixels: [...png.data], delays: gif.map(f => f.delay), blue: gif[1].data[6], alpha: gif[0].data[11] };
            },
        });
    "#);
    for _ in 0..5 {
        let task = rig.tasks.recv_timeout(Duration::from_secs(3)).unwrap();
        rig.engine.handle(task);
    }
    let Some(Verdict::Replace(json)) = rig.before("TEST", "{}") else {
        panic!()
    };
    assert_eq!(
        serde_json::from_str::<Value>(&json).unwrap(),
        json!({
            "pixels":[255,0,0,255,0,0,255,255,0,0,0,0], "delays":[30,50], "blue":255, "alpha":0
        })
    );
}

#[test]
fn image_text_wraps_above_transformed_gif_frames() {
    let mut rig = Rig::new();
    rig.load(
        "CaptionTest",
        r#"
        let result = {};
        equicord.definePlugin({
            gatewayBefore: { TEST: () => result },
            async start() {
                const { canvas, text, encodeGif, decode } = equicord.images;
                const strip = await text(80, "hello hello", { size: 20, padding: 10, background: 0xffffffff });
                const word = await text(80, "hellohello", { size: 20, padding: 10 });
                const pair = { width: 2, height: 1, data: new Uint8Array([255,0,0,255, 0,0,255,255]) };
                const image = await canvas(80, strip.height + 2, [
                    { image: strip, x: 0, y: 0, width: 80, height: strip.height },
                    { image: pair, x: 0, y: strip.height, width: 80, height: 2, flipX: true, rotate: 90 },
                ]);
                const frames = await decode(await encodeGif([{ ...image, delay: 30 }, { ...image, delay: 70 }]));
                const { data, height } = frames[1];
                result = {
                    height, wrapped: word.height === strip.height, delays: frames.map(f => f.delay), white: data[0],
                    ink: data.subarray(0, 80 * 68 * 4).some(v => v < 64),
                    bottom: [data.at(-638), data.at(-4)],
                };
            },
        });
    "#,
    );
    for _ in 0..5 {
        let task = rig.tasks.recv_timeout(Duration::from_secs(3)).unwrap();
        rig.engine.handle(task);
    }
    let Some(Verdict::Replace(json)) = rig.before("TEST", "{}") else {
        panic!()
    };
    assert_eq!(
        serde_json::from_str::<Value>(&json).unwrap(),
        json!({"height":70, "wrapped":true, "delays":[30,70], "white":255, "ink":true, "bottom":[255,255]})
    );
}

#[test]
fn image_jobs_reject_bad_input_before_allocating_a_canvas() {
    let mut rig = Rig::new();
    rig.load(
        "ImageLimits",
        r#"
        let failures = 0;
        equicord.definePlugin({
            gatewayBefore: { TEST: () => ({ failures }) },
            async start() {
                const { canvas, encodeGif, decode } = equicord.images;
                const frame = { width: 1, height: 1, data: new Uint8Array(4), delay: 0 };
                for (const job of [
                    () => canvas(4097, 1),
                    () => canvas(1, 0),
                    () => canvas(1, 1, [{ image: frame, width: 1, height: 1, x: 0, y: 0, rotate: 45 }]),
                    () => equicord.images.text(100, "x".repeat(2049)),
                    () => equicord.images.text(100, "x", { font: "../file" }),
                    () => equicord.images.text(100, "x", { size: 129 }),
                    () => equicord.images.text(20, "x", { padding: 10 }),
                    () => encodeGif([]),
                    () => encodeGif(Array(121).fill(frame)),
                    () => encodeGif([frame, { ...frame, width: 2, data: new Uint8Array(8) }]),
                    () => encodeGif([{ ...frame, data: new Uint8Array(3) }]),
                    () => decode(new Uint8Array(8388609)),
                    () => decode(new Uint8Array([1, 2, 3])),
                ]) {
                    try { await job(); } catch { failures++; }
                }
            },
        });
    "#,
    );
    let task = rig.tasks.recv_timeout(Duration::from_secs(3)).unwrap();
    rig.engine.handle(task);
    assert!(matches!(rig.before("TEST", "{}"), Some(Verdict::Replace(json)) if json == r#"{"failures":13}"#));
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

    // Disabled plugin ephemeral probe must release its Rust gateway subscription immediately.
    assert_eq!(crate::api::gateway::registered("TEST_OFF"), 0);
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
fn icon_viewer_previews_and_copies_the_selected_icon() {
    let mut rig = Rig::new();
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name IconViewer\n"))
        .unwrap();
    settings_model::set("plugins.IconViewer.enabled", true);
    rig.load(
        "IconViewer",
        &[
            "((equicord) => {\n",
            code,
            r##"
        })({
            ...equicord,
            iconNames: () => ["icons/Clock.svg", "icons/ClockPlus.svg"],
            native: {...equicord.native, copyToClipboard(text) {
                equicord.storage.set("copies", [...equicord.storage.get("copies", []), text]);
                return true;
            }},
            ui: {...equicord.ui, modals: {...equicord.ui.modals, open(options) {
                Promise.resolve().then(() => {
                    const palette = options.body.children.find(row => row.id === "icon-palette");
                    options.onAction(palette.action, palette.options.find(option => option.label === "active").value);
                    options.onAction("copy-color");
                    options.onAction("color", "#aabbcc");
                    options.onAction("next");
                    options.onAction("copy-color");
                    options.onAction("prev");
                    options.onAction("copy-color");
                    options.onAction("color", "#112233");
                    options.onAction("copy-name");
                    options.onAction("copy-path");
                    options.onAction("copy-color");
                });
                return {update({body}) { equicord.storage.set("preview", body.children[0].children); }};
            }}}
        });
        "##,
        ]
        .concat(),
    );
    rig.ui_action("IconViewer", "$tab", "search", Some("plus clock"));
    let grid = rig.render_ui("IconViewer", "$tab").unwrap();
    assert_eq!(grid["children"][1]["icons"], json!(["icons/ClockPlus.svg"]));
    rig.ui_action("IconViewer", "$tab", "icons/ClockPlus.svg", None);
    rig.pump();
    let state = rig.storage("IconViewer");
    assert_eq!(
        state["copies"],
        json!([
            "active",
            "default",
            "link",
            "ClockPlus",
            "icons/ClockPlus.svg",
            "#112233"
        ])
    );
    let preview = state["preview"].as_array().unwrap();
    assert_eq!(preview.len(), 6);
    assert!(
        preview
            .iter()
            .all(|node| node["icon"] == "icons/ClockPlus.svg" && node["color"] == "#112233")
    );
}

#[test]
fn irc_colors_publish_settings_and_clear_them_on_stop() {
    static CONFIG: Mutex<Value> = Mutex::new(Value::Null);
    let mut rig = Rig::new();
    plugins::natives::register("setIrcColors", |args| {
        *CONFIG.lock().unwrap() = args[0].clone();
        Ok(Value::Bool(true))
    });
    rig.builtin("IrcColors");
    assert_eq!(CONFIG.lock().unwrap()["members"], true);
    let key = "plugins.IrcColors.seed";
    settings_model::put(key, json!("blue"));
    rig.engine.handle(Task::Setting(key.into()));
    assert_eq!(CONFIG.lock().unwrap()["seed"], "blue");
    rig.disable("IrcColors");
    assert!(CONFIG.lock().unwrap().is_null());
    settings_model::put(key, json!(""));
}

#[test]
fn implicit_relationships_exclude_known_relationships_and_sort_by_rank() {
    use crate::api::{rest, state};
    use crate::components::settings::tab_title;

    let mut rig = Rig::new();
    state::reset();
    state::ingest(
        "READY",
        r#"{"user":{"id":"1"},"users":[{"id":"2","username":"amy"},{"id":"3","username":"zoe"}],"guilds":[{"id":"123","name":"Shared"}],"relationships":[{"id":"4","type":1},{"id":"5","type":2},{"id":"6","type":3}]}"#,
    );
    rest::set_test_mock(Some(|req: &Value| {
        assert_eq!(req["path"], "/users/@me/affinities/users");
        let text = json!({"user_affinities":[
            {"user_id":"1"},{"user_id":"2","communication_rank":5},{"otherUserId":"3","communicationRank":2},
            {"user_id":"4"},{"user_id":"5"},{"user_id":"6"},{"user_id":"7","communication_rank":7}
        ]})
        .to_string();
        Ok(rest::Response {
            status: 200,
            headers: Default::default(),
            bytes: text.as_bytes().to_vec(),
            text,
        })
    }));
    let plugin = "ImplicitRelationships";
    rig.builtin(plugin);
    assert_eq!(tab_title(plugin), Some("Implicit Relationships"));
    rig.render_ui(plugin, "$tab").unwrap();
    rig.pump();
    let list = rig.render_ui(plugin, "$tab").unwrap();
    assert_eq!(list["children"][0]["title"], "Implicit Relationships (3)");
    assert!(list.to_string().contains("load-names"));
    crate::api::gateway::drain_queued_sends();
    rig.ui_action(plugin, "$tab", "load-names", None);
    rig.ui_action(plugin, "$tab", "load-names", None);
    let frames = crate::api::gateway::drain_queued_sends();
    assert_eq!(frames.len(), 1);
    let request: Value = serde_json::from_str(&frames[0]).unwrap();
    assert_eq!(request["op"], 8);
    assert_eq!(request["d"]["guild_id"], "123");
    assert_eq!(request["d"]["user_ids"], json!(["7"]));
    let chunk = r#"{"guild_id":"123","members":[{"user":{"id":"7","username":"max"}}]}"#;
    state::ingest("GUILD_MEMBERS_CHUNK", chunk);
    rig.after("GUILD_MEMBERS_CHUNK", chunk);
    let list = rig.render_ui(plugin, "$tab").unwrap();
    assert!(!list.to_string().contains("load-names"));
    assert_eq!(list["children"][4]["children"][1]["text"], "max");
    assert_eq!(list["children"][2]["children"][1]["text"], "zoe");
    settings_model::set("plugins.ImplicitRelationships.sortByAffinity", false);
    let list = rig.render_ui(plugin, "$tab").unwrap();
    assert_eq!(list["children"][2]["children"][1]["text"], "amy");
    rig.ui_action(plugin, "$tab", "search", Some("Zo"));
    let list = rig.render_ui(plugin, "$tab").unwrap();
    assert_eq!(list["children"].as_array().unwrap().len(), 3);
    assert_eq!(list["children"][2]["children"][0]["userId"], "3");
    rig.disable(plugin);
    assert_eq!(tab_title(plugin), None);
    settings_model::set("plugins.ImplicitRelationships.sortByAffinity", true);
    rest::clear_test_mock();
    state::reset();
}

#[test]
fn theme_library_filters_previews_and_toggles_only_the_selected_link() {
    let mut rig = Rig::new();
    let name = "ThemeLibrary";
    settings_model::set("plugins.ThemeLibrary.enabled", true);
    settings_model::set("plugins.ThemeLibrary.hideWarningCard", true);
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name ThemeLibrary\n"))
        .unwrap();
    rig.load(
        name,
        &[
            r#"
        const local = {themeLinks:["keep"],enabledThemeLinks:["keep"]};
        equicord.gateway.on("test:links", () => equicord.storage.set("links",local));
        const rows = Array.from({length:14},(_,i)=>({
            id:String(i+1), name:"Theme " + i, description:"Description", release_date:"2024-01-01",
            author:[{discord_name:"Creator " + i}], tags:[i === 13 ? "dark" : "light"], likes:i,
            thumbnail_url:"https://example.invalid/thumb.png"
        }));
        ((equicord,fetch) => {
        "#,
            code,
            r#"
        })({...equicord,Settings:local,ui:{...equicord.ui,modals:{...equicord.ui.modals,
            open(options) { equicord.storage.set("details",options.body.text); return {}; }
        }}},async () => ({ok:true,json:async () => rows}));
        "#,
        ]
        .concat(),
    );
    rig.render_ui(name, "$tab");
    rig.pump();
    let tree = rig.render_ui(name, "$tab").unwrap();
    assert_valid_ui_node(&tree, name);
    assert!(tree.to_string().contains("1 / 2"));
    rig.ui_action(name, "$tab", "next", None);
    assert!(rig.render_ui(name, "$tab").unwrap().to_string().contains("2 / 2"));
    rig.ui_action(name, "$tab", "filter", Some("Most Liked"));
    let tree = rig.render_ui(name, "$tab").unwrap();
    assert_eq!(tree["children"][2]["children"][0]["title"], "Theme 13");
    assert_eq!(tree["children"][2]["children"][1]["type"], "image");
    rig.ui_action(name, "$tab", "filter", Some("Dark"));
    rig.ui_action(name, "$tab", "search", Some("CREATOR 13"));
    assert_eq!(
        rig.render_ui(name, "$tab").unwrap()["children"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    rig.ui_action(name, "$tab", "info:13", None);
    assert!(rig.storage(name)["details"].as_str().unwrap().contains("Creator 13"));
    rig.ui_action(name, "$tab", "toggle:13", None);
    rig.after("test:links", "{}");
    assert_eq!(
        rig.storage(name)["links"]["themeLinks"],
        json!(["keep", "https://themes.equicord.org/api/14"])
    );
    rig.ui_action(name, "$tab", "filter", Some("Installed"));
    assert!(
        rig.render_ui(name, "$tab")
            .unwrap()
            .to_string()
            .contains("Remove Theme")
    );
    rig.ui_action(name, "$tab", "toggle:13", None);
    rig.after("test:links", "{}");
    assert_eq!(rig.storage(name)["links"]["themeLinks"], json!(["keep"]));
    settings_model::remove("plugins.ThemeLibrary.hideWarningCard");
}

#[test]
fn settings_tabs_follow_plugin_lifetimes_and_route_actions() {
    use crate::components::settings::tab_title;

    let mut rig = Rig::new();
    for (name, title, labels) in [
        ("IconViewer", "Icon Finder", &["Open Icons Tab"][..]),
        ("ThemeLibrary", "Theme Library", &["Open Theme Library"][..]),
        ("StartupTimings", "Startup Timings", &[][..]),
    ] {
        assert_eq!(tab_title(name), None);
        rig.builtin(name);
        assert_eq!(tab_title(name), Some(title));
        #[cfg(windows)]
        {
            let plugin = plugins::all().into_iter().find(|plugin| plugin.name == name).unwrap();
            assert_eq!(toolbox_rows(plugin).iter().map(|row| row.0).collect::<Vec<_>>(), labels);
        }
        #[cfg(not(windows))]
        let _ = labels;
    }
    rig.ui_action("IconViewer", "$tab", "search", Some("Clock"));
    let icons = rig.render_ui("IconViewer", "$tab").unwrap();
    assert_eq!(icons["children"][0]["value"], "Clock");
    assert_eq!(icons["children"][1]["type"], "icon_grid");
    let themes = rig.render_ui("ThemeLibrary", "$tab").unwrap();
    assert_eq!(themes["children"][1]["type"], "card");
    rig.engine.handle(Task::Settled {
        plugin: "ThemeLibrary".to_owned(),
        id: 1,
        json: json!({"status": 200, "headers": {}, "text": r#"[{"name":"Night","description":"Dark"}]"#}).to_string(),
    });
    rig.ui_action("ThemeLibrary", "$tab", "hide", None);
    let themes = rig.render_ui("ThemeLibrary", "$tab").unwrap();
    assert_eq!(themes["children"][2]["children"][0]["title"], "Night");
    rig.disable("IconViewer");
    assert_eq!(tab_title("IconViewer"), None);
    assert_eq!(tab_title("ThemeLibrary"), Some("Theme Library"));
    rig.disable("StartupTimings");
    assert_eq!(tab_title("StartupTimings"), None);
}

#[cfg(windows)]
#[test]
fn toolbox_labels_from_a_function_are_read_again_after_a_click_and_on_refresh() {
    let mut rig = Rig::new();
    rig.load(
        "TestToolbox",
        r#"let on = true;
        equicord.definePlugin({
            toolboxActions() {
                return { [on ? "Disable" : "Enable"]() { on = !on; } };
            },
            start() { equicord.gateway.on("TEST_TOOLBOX_FLIP", () => { on = !on; }); },
        })"#,
    );
    let plugin = plugins::all()
        .into_iter()
        .find(|plugin| plugin.name == "TestToolbox")
        .unwrap();
    assert_eq!(&*toolbox_rows(plugin), [("Disable", None)]);

    toolbox_click(plugin, "Disable");
    rig.pump();
    assert_eq!(&*toolbox_rows(plugin), [("Enable", None)]);

    toolbox_click(plugin, "Disable");
    rig.pump();
    assert_eq!(&*toolbox_rows(plugin), [("Enable", None)]);

    rig.after("TEST_TOOLBOX_FLIP", "{}");
    assert_eq!(&*toolbox_rows(plugin), [("Enable", None)]);
    rig.engine.handle(Task::ToolboxRefresh);
    assert_eq!(&*toolbox_rows(plugin), [("Disable", None)]);

    rig.load(
        "TestToolboxStatic",
        r#"equicord.definePlugin({ toolboxActions: { Run() {} } })"#,
    );
    let fixed = plugins::all()
        .into_iter()
        .find(|plugin| plugin.name == "TestToolboxStatic")
        .unwrap();
    assert_eq!(&*toolbox_rows(fixed), [("Run", None)]);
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
    assert!(started.elapsed() < Duration::from_secs(3));
    let log = std::fs::read_to_string(rig.home.join("equicord.log")).unwrap_or_default();
    assert_eq!(log.matches("TestChain: took too long and was interrupted").count(), 1);
}

#[test]
fn jobs_left_queued_do_not_count_against_the_next_plugin() {
    let mut rig = Rig::new();
    rig.load(
        "TestLeaver",
        "equicord.definePlugin({ gatewayBefore: { TEST: () => { for (let n = 0; n < 5000; n++) Promise.resolve().then(() => { for (let i = 0; i < 1e6; i++); }); } } })",
    );
    rig.load(
        "TestVictim",
        "equicord.definePlugin({ gatewayBefore: { OTHER: () => false } })",
    );
    rig.before("TEST", "{}");
    for _ in 0..4 {
        let started = Instant::now();
        assert!(matches!(rig.before("OTHER", "{}"), Some(Verdict::Drop)));
        assert!(started.elapsed() < Duration::from_millis(50));
    }
    let log = std::fs::read_to_string(rig.home.join("equicord.log")).unwrap_or_default();
    assert_eq!(log.matches("TestLeaver: took too long and was interrupted").count(), 1);
    assert!(!log.contains("TestVictim"));
}

#[test]
fn jobs_that_outlive_the_flush_stop_their_plugin_and_restart_the_rest() {
    let mut rig = Rig::new();
    rig.load(
        "TestChains",
        "equicord.definePlugin({ gatewayBefore: { TEST: () => { const again = () => Promise.resolve().then(again); for (let n = 0; n < 5000; n++) again(); } } })",
    );
    rig.load(
        "TestKept",
        "equicord.definePlugin({ start() { equicord.storage.set('starts', equicord.storage.get('starts', 0) + 1) }, gatewayBefore: { OTHER: () => false } })",
    );
    rig.before("TEST", "{}");
    for _ in 0..4 {
        let started = Instant::now();
        assert!(matches!(rig.before("OTHER", "{}"), Some(Verdict::Drop)));
        assert!(started.elapsed() < Duration::from_millis(50));
    }
    let started = Instant::now();
    assert!(matches!(rig.before("TEST", "{}"), Some(Verdict::Pass)));
    assert!(started.elapsed() < Duration::from_millis(50));
    assert_eq!(rig.storage("TestKept")["starts"], json!(2));
    let log = std::fs::read_to_string(rig.home.join("equicord.log")).unwrap_or_default();
    assert_eq!(
        log.matches("TestChains: left work queued that could not be stopped")
            .count(),
        1
    );
    assert!(!log.contains("TestKept"));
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

fn meta_code(size: u32) -> String {
    format!(
        "// @name TestMeta\nequicord.storage.set('runs', equicord.storage.get('runs', 0) + 1);\nequicord.definePlugin({{ settings: equicord.definePluginSettings({{ size: {{ type: equicord.OptionType.NUMBER, default: {size} }} }}) }});"
    )
}

fn load_meta_cached(rig: &mut Rig, size: u32, cache: &mut BTreeMap<String, MetaEntry>, dirty: &mut bool) {
    plugins::unregister("TestMeta");
    rig.engine
        .load_with_cache(parse(&meta_code(size), false).unwrap(), cache, dirty);
}

fn meta_default(name: &str) -> Option<f64> {
    let plugin = plugins::all().into_iter().find(|plugin| plugin.name == name)?;
    match plugin.settings.first()?.default {
        crate::api::settings_model::Literal::Number(value) => Some(value),
        _ => None,
    }
}

#[test]
fn plugin_meta_is_read_again_only_when_its_own_code_changes() {
    let mut rig = Rig::new();
    rig.loaded.push("TestMeta".to_owned());
    let mut cache = BTreeMap::new();
    let mut dirty = false;

    load_meta_cached(&mut rig, 4, &mut cache, &mut dirty);
    assert_eq!((rig.storage("TestMeta")["runs"].clone(), dirty), (json!(1), true));
    assert_eq!(meta_default("TestMeta"), Some(4.0));

    dirty = false;
    load_meta_cached(&mut rig, 4, &mut cache, &mut dirty);
    assert_eq!((rig.storage("TestMeta")["runs"].clone(), dirty), (json!(1), false));
    assert_eq!(meta_default("TestMeta"), Some(4.0));

    load_meta_cached(&mut rig, 5, &mut cache, &mut dirty);
    assert_eq!((rig.storage("TestMeta")["runs"].clone(), dirty), (json!(2), true));
    assert_eq!(meta_default("TestMeta"), Some(5.0));

    let path = rig.home.join("cache").join("plugin-meta.json");
    save_meta_cache(&path, &cache);
    let mut reread = load_meta_cache(&path);
    dirty = false;
    load_meta_cached(&mut rig, 5, &mut reread, &mut dirty);
    assert_eq!((rig.storage("TestMeta")["runs"].clone(), dirty), (json!(2), false));
    assert_eq!(meta_default("TestMeta"), Some(5.0));
}

#[test]
fn disabled_plugin_metadata_probes_have_separate_contexts() {
    let mut rig = Rig::new();
    settings_model::set("plugins.FirstContext.enabled", false);
    settings_model::set("plugins.SecondContext.enabled", false);
    rig.load(
        "FirstContext",
        "globalThis.contextMarker = 123; equicord.definePlugin({});",
    );
    rig.load(
        "SecondContext",
        "equicord.storage.set('separate', typeof globalThis.contextMarker === 'undefined'); equicord.definePlugin({});",
    );
    assert_eq!(rig.storage("SecondContext")["separate"], true);
    assert_eq!(rig.engine.active_count(), 0);
}

#[test]
fn voice_and_hotkey_migrate_once_and_keep_explicit_defaults() {
    let mut rig = Rig::new();
    let dir = rig.home.join("plugins-data");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, old, key, value, default) in [
        ("VcNarrator", "selectedVoice", "voice", json!("Alex"), json!("")),
        (
            "KeyboardNavigation",
            "hotkey",
            "hotkey",
            json!(["Alt", "K"]),
            json!(["Control", "Shift", "P"]),
        ),
    ] {
        let path = format!("plugins.{name}.{key}");
        settings_model::remove(&path);
        let file = dir.join(format!("{name}.json"));
        let legacy = json!({ (old): value, "other": 42 }).to_string();
        std::fs::write(&file, &legacy).unwrap();
        rig.builtin(name);
        assert_eq!(settings_model::value(&path), Some(value));
        assert_eq!(rig.storage(name), json!({ "other": 42 }));

        settings_model::put(&path, default.clone());
        let enabled = format!("plugins.{name}.enabled");
        for restart in 0..2 {
            settings_model::set(&enabled, false);
            rig.engine.handle(Task::Setting(enabled.clone()));
            if restart == 0 {
                std::fs::write(&file, &legacy).unwrap();
            }
            settings_model::set(&enabled, true);
            rig.engine.handle(Task::Setting(enabled.clone()));
            assert_eq!(settings_model::value(&path), Some(default.clone()));
            assert_eq!(rig.storage(name), json!({ "other": 42 }));
        }
        settings_model::remove(&path);
    }
}

#[test]
fn bundled_plugins_cache_unused_migrations_and_execute_real_ones() {
    let mut rig = Rig::new();
    let existing_cursor_settings = settings_model::with_read(|values| {
        values
            .keys()
            .filter(|key| key.starts_with("plugins.CursorBuddy."))
            .cloned()
            .collect::<Vec<_>>()
    });
    for key in existing_cursor_settings {
        settings_model::remove(&key);
    }
    settings_model::set("plugins.MemberCount.enabled", false);
    settings_model::put("plugins.Oneko.speed", json!(3));
    settings_model::remove("plugins.HideChatButtons.open");
    settings_model::put("plugins.HideChatButtons.Open", json!(false));
    settings_model::remove("plugins.VcNarrator.enabled");
    settings_model::set("plugins.VcNarratorCustom.enabled", false);
    let mut cache = BTreeMap::new();
    let mut dirty = false;

    for name in ["MemberCount", "CursorBuddy", "HideChatButtons", "VcNarrator"] {
        let source = builtin(name).unwrap();
        rig.loaded.push(name.to_owned());
        rig.engine.load_with_cache(source, &mut cache, &mut dirty);
    }

    assert_eq!(cache.keys().map(String::as_str).collect::<Vec<_>>(), ["MemberCount"]);
    assert_eq!(settings_model::value("plugins.CursorBuddy.speed"), Some(json!(3)));
    assert_eq!(
        settings_model::value("plugins.HideChatButtons.open"),
        Some(json!(false))
    );
    assert_eq!(settings_model::value("plugins.VcNarrator.enabled"), Some(json!(false)));
    assert_eq!(rig.engine.active_count(), 0);
}

#[test]
fn a_meta_entry_keyed_by_the_plugin_code_alone_is_not_used() {
    let mut rig = Rig::new();
    rig.loaded.push("TestMeta".to_owned());
    let code_only = fnv1a_64(FNV1A_64_OFFSET, meta_code(4).as_bytes());
    let mut cache = BTreeMap::from([(
        "TestMeta".to_owned(),
        MetaEntry {
            code_hash: code_only,
            settings: json!([]),
        },
    )]);
    let mut dirty = false;
    load_meta_cached(&mut rig, 4, &mut cache, &mut dirty);
    assert_eq!((rig.storage("TestMeta")["runs"].clone(), dirty), (json!(1), true));
    assert_eq!(meta_default("TestMeta"), Some(4.0));
}

#[test]
fn meta_entries_of_plugins_that_are_gone_are_dropped() {
    let entry = || MetaEntry {
        code_hash: 1,
        settings: json!([]),
    };
    let mut cache = BTreeMap::from([("TestMeta".to_owned(), entry()), ("TestGone".to_owned(), entry())]);
    let sources = [parse(&meta_code(4), false).unwrap()];
    assert!(prune_meta_cache(&mut cache, &sources));
    assert_eq!(cache.keys().collect::<Vec<_>>(), ["TestMeta"]);
    assert!(!prune_meta_cache(&mut cache, &sources));
    assert_eq!(cache.keys().collect::<Vec<_>>(), ["TestMeta"]);
}

#[test]
fn a_meta_entry_without_a_numeric_hash_is_dropped_on_read() {
    let rig = Rig::new();
    let path = rig.home.join("cache").join("plugin-meta.json");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        r#"{"TestMeta":{"settings":[]},"Other":{"hash":1,"settings":[]}}"#,
    )
    .unwrap();
    assert_eq!(load_meta_cache(&path).keys().collect::<Vec<_>>(), ["Other"]);
}

#[test]
fn the_meta_cache_reads_back_what_it_saved() {
    let rig = Rig::new();
    let path = rig.home.join("cache").join("plugin-meta.json");
    let cache = BTreeMap::from([
        (
            "Test\"Quoted".to_owned(),
            MetaEntry {
                code_hash: u64::MAX,
                settings: json!([{ "key": "a\nb" }]),
            },
        ),
        (
            "TestPlain".to_owned(),
            MetaEntry {
                code_hash: 7,
                settings: json!([]),
            },
        ),
    ]);
    save_meta_cache(&path, &cache);
    let read: Vec<_> = load_meta_cache(&path)
        .into_iter()
        .map(|(name, entry)| (name, entry.code_hash, entry.settings))
        .collect();
    assert_eq!(
        read,
        [
            ("Test\"Quoted".to_owned(), u64::MAX, json!([{ "key": "a\nb" }])),
            ("TestPlain".to_owned(), 7, json!([])),
        ]
    );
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
fn sliders_stick_to_their_markers_unless_told_not_to_and_slider_nodes_send_their_value() {
    let mut rig = Rig::new();
    rig.load(
        "TestSliders",
        r##"
        const { OptionType: T } = equicord;
        const settings = equicord.definePluginSettings({
            sticky: { type: T.SLIDER, markers: [0, 50, 100], default: 50 },
            free: { type: T.SLIDER, markers: [0, 1], default: 0.5, stickToMarkers: false },
            volume: {
                type: T.COMPONENT,
                render: () => ({ type: "stack", children: [
                    { type: "slider", id: "v", value: settings.store.free, markers: [0, 0.5, 1], stickToMarkers: false, action: "volume" },
                    { type: "color", id: "c", value: "#ff0000", action: "color" },
                ] }),
                onAction(action, value) { equicord.storage.set(action, value) },
            },
        });
        equicord.definePlugin({ settings });
        "##,
    );
    let plugin = plugins::all()
        .into_iter()
        .find(|plugin| plugin.name == "TestSliders")
        .unwrap();
    assert!(matches!(plugin.settings[0].choices, settings_model::Choices::Steps(list) if list.len() == 3));
    assert!(matches!(plugin.settings[1].choices, settings_model::Choices::Marks(list) if list.len() == 2));
    let tree = rig.render_ui("TestSliders", "volume").unwrap();
    assert_valid_ui_node(&tree, "TestSliders.volume");
    assert_eq!(tree["children"][0]["value"], 0.5);
    rig.ui_action("TestSliders", "volume", "volume", Some("0.75"));
    rig.ui_action("TestSliders", "volume", "color", Some("#00ff00"));
    assert_eq!(
        (
            rig.storage("TestSliders")["volume"].clone(),
            rig.storage("TestSliders")["color"].clone()
        ),
        (json!("0.75"), json!("#00ff00"))
    );
}

#[test]
fn component_settings_with_a_default_keep_a_value_and_the_about_slot_renders_and_acts() {
    let mut rig = Rig::new();
    rig.load(
        "TestTypedComponent",
        r##"
        const { OptionType: T } = equicord;
        const settings = equicord.definePluginSettings({
            keys: {
                type: T.COMPONENT,
                default: ["Control", "P"],
                render: () => ({ type: "input", id: "k", value: settings.store.keys.join("+"), action: "set" }),
                onAction(_, value) { settings.store.keys = value.split("+"); },
            },
            plain: { type: T.COMPONENT, render: () => null },
        });
        equicord.definePlugin({
            settings,
            settingsAboutComponent: () => ({ type: "text", text: `${settings.store.keys.length} keys` }),
            onAboutAction(action) { settings.store.keys = [action]; },
        });
        "##,
    );
    assert_eq!(
        rig.render_ui("TestTypedComponent", "keys").unwrap()["value"],
        "Control+P"
    );
    rig.ui_action("TestTypedComponent", "keys", "set", Some("Alt+Shift+K"));
    assert_eq!(
        settings_model::value("plugins.TestTypedComponent.keys"),
        Some(json!(["Alt", "Shift", "K"]))
    );
    assert_eq!(rig.render_ui("TestTypedComponent", "").unwrap()["text"], "3 keys");
    rig.ui_action("TestTypedComponent", "", "F1", None);
    assert_eq!(rig.render_ui("TestTypedComponent", "").unwrap()["text"], "1 keys");
    assert_eq!(settings_model::value("plugins.TestTypedComponent.plain"), None);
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
        let plugin = plugins::all()
            .into_iter()
            .find(|plugin| plugin.name == name)
            .unwrap_or_else(|| panic!("{label} did not load"));
        settings_model::set(&key, true);
        rig.engine.handle(Task::Setting(key.clone()));
        rig.pump();

        // Exercise standard Discord events while enabled to catch any unhandled exceptions.
        rig.after("READY", r#"{"user":{"id":"100","username":"tester"}}"#);
        let _ = rig.before(
            "equicord:send",
            r#"{"channelId":"1","content":"hello world","nonce":"1","flags":0}"#,
        );
        let _ = rig.before(
            "equicord:edit",
            r#"{"channelId":"1","messageId":"2","content":"edited world"}"#,
        );
        let _ = rig.before(
            "MESSAGE_CREATE",
            r#"{"id":"3","channel_id":"1","guild_id":"10","author":{"id":"200","username":"other"},"content":"hi","mentions":[]}"#,
        );
        rig.after(
            "MESSAGE_CREATE",
            r#"{"id":"3","channel_id":"1","guild_id":"10","author":{"id":"200","username":"other"},"content":"hi","mentions":[]}"#,
        );
        let _ = rig.before(
            "MESSAGE_UPDATE",
            r#"{"id":"3","channel_id":"1","guild_id":"10","author":{"id":"200","username":"other"},"content":"hi edited","mentions":[]}"#,
        );
        rig.after("MESSAGE_DELETE", r#"{"id":"3","channel_id":"1","guild_id":"10"}"#);
        let _ = rig.before(
            "GUILD_CREATE",
            r#"{"id":"10","name":"Test Guild","channels":[{"id":"1","type":0,"name":"general"}],"roles":[],"emojis":[],"stickers":[]}"#,
        );
        rig.after(
            "GUILD_CREATE",
            r#"{"id":"10","name":"Test Guild","channels":[{"id":"1","type":0,"name":"general"}],"roles":[],"emojis":[],"stickers":[]}"#,
        );
        let _ = rig.before(
            "PRESENCE_UPDATE",
            r#"{"user":{"id":"200"},"status":"online","activities":[]}"#,
        );
        let _ = rig.before("TYPING_START", r#"{"channel_id":"1","guild_id":"10","user_id":"200"}"#);
        let _ = rig.before(
            "VOICE_STATE_UPDATE",
            r#"{"guild_id":"10","channel_id":"20","user_id":"200"}"#,
        );
        rig.pump();

        // Validate every OptionType.COMPONENT renders a well-formed UiNode tree (or null when conditionally hidden).
        for setting in plugin.settings {
            if matches!(setting.default, crate::api::settings_model::Literal::Component(_)) {
                let short_key = setting.key.rsplit('.').next().unwrap_or(setting.key);
                if let Some(tree) = rig.render_ui(&name, short_key) {
                    assert_valid_ui_node(&tree, &format!("{name}.{short_key}"));
                }
            }
        }

        if plugin.required {
            rig.engine.handle(Task::Reload {
                name: name.clone(),
                source: None,
            });
        } else {
            settings_model::set(&key, false);
            rig.engine.handle(Task::Setting(key));
        }
        rig.pump();
        let leaked_ui: Vec<_> = crate::plugin_api::extensions::all_entries()
            .into_iter()
            .filter(|e| e.owner == name)
            .collect();
        assert!(
            leaked_ui.is_empty(),
            "{name} leaked UI extensions after stop(): {leaked_ui:?}"
        );
        plugins::unregister(&name);
    }
    let log = std::fs::read_to_string(rig.home.join("equicord.log")).unwrap_or_default();
    assert!(
        !log.contains("failed to load")
            && !log.contains("took too long")
            && !log.contains("stopped until")
            && !log.contains("TypeError")
            && !log.contains("ReferenceError")
            && !log.contains("SyntaxError"),
        "unexpected plugin errors in equicord.log:\n{log}"
    );
}

#[test]
fn unread_count_badge_tracks_live_messages_and_partial_acks() {
    use crate::api::state;
    use crate::plugin_api::extensions;
    let mut rig = Rig::new();
    state::reset();
    let plugin = "UnreadCountBadge";
    let key = "plugins.UnreadCountBadge.notificationCountLimit";
    settings_model::put(key, json!(true));
    let ready = json!({
        "user":{"id":"100"},
        "user_guild_settings":{"entries":[{"guild_id":"10","channel_overrides":[{"channel_id":"12","muted":true}]}]},
        "guilds":[{"id":"10","channels":[{"id":"11","guild_id":"10","name":"here","type":0},{"id":"12","guild_id":"10","name":"muted","type":0},{"id":"13","guild_id":"10","name":"chat","type":0}]}]
    }).to_string();
    state::ingest("READY", &ready);
    rig.builtin(plugin);
    rig.after("READY", &ready);
    rig.after("equicord:channel-select", r#"{"channelId":"11"}"#);
    let node = || {
        extensions::all_entries()
            .into_iter()
            .find(|entry| entry.owner == plugin)
            .map(|entry| entry.meta["node"].clone())
    };
    rig.after(
        "MESSAGE_CREATE",
        r#"{"guild_id":"10","channel_id":"12","id":"6","author":{"id":"201"}}"#,
    );
    assert!(node().is_none());
    for id in 1..=100 {
        rig.after(
            "MESSAGE_CREATE",
            &json!({"guild_id":"10","channel_id":"13","id":id.to_string(),"author":{"id":"201"}}).to_string(),
        );
    }
    let row = node().unwrap();
    assert_valid_ui_node(&row, plugin);
    assert_eq!(row["children"][0]["text"], "#chat");
    assert_eq!(row["children"][1]["text"], "+99");
    rig.after("MESSAGE_ACK", r#"{"channel_id":"13","message_id":"97"}"#);
    rig.after(
        "MESSAGE_CREATE",
        r#"{"guild_id":"10","channel_id":"13","id":"100","author":{"id":"201"}}"#,
    );
    assert_eq!(node().unwrap()["children"][1]["text"], "3");
    rig.after("MESSAGE_DELETE_BULK", r#"{"channel_id":"13","ids":["99","100"]}"#);
    assert_eq!(node().unwrap()["children"][1]["text"], "1");
    rig.after(
        "MESSAGE_CREATE",
        r#"{"guild_id":"10","channel_id":"13","id":"101","author":{"id":"100"}}"#,
    );
    assert!(node().is_none());
    rig.disable(plugin);
    settings_model::remove(key);
    state::reset();
}

#[test]
fn typing_indicator_filters_channels_and_expires_each_user() {
    use crate::api::state;
    use crate::plugin_api::extensions;
    let mut rig = Rig::new();
    state::reset();
    let plugin = "TypingIndicator";
    let ready = json!({
        "user":{"id":"100"},
        "relationships":[{"id":"201","type":2},{"id":"202","type":0,"user_ignored":true}],
        "user_guild_settings":{"entries":[{"guild_id":"10","channel_overrides":[{"channel_id":"12","muted":true}]}]},
        "guilds":[{"id":"10","channels":[{"id":"11","guild_id":"10","name":"here","type":0},{"id":"12","guild_id":"10","name":"muted","type":0},{"id":"13","guild_id":"10","name":"chat","type":0}]}]
    }).to_string();
    state::ingest("READY", &ready);
    rig.builtin(plugin);
    rig.after("READY", &ready);
    rig.after("equicord:channel-select", r#"{"channelId":"11"}"#);
    let node = || {
        extensions::all_entries()
            .into_iter()
            .find(|entry| entry.owner == plugin)
            .map(|entry| entry.meta["node"].clone())
    };
    for (channel, user) in [("11", "100"), ("11", "201"), ("13", "202"), ("12", "203")] {
        rig.after(
            "TYPING_START",
            &json!({"channel_id":channel,"user_id":user}).to_string(),
        );
    }
    assert!(node().is_none(), "{:?}", node());
    for (id, nick) in [("204", "A"), ("205", "B"), ("205", "B")] {
        rig.after(
            "TYPING_START",
            &json!({"channel_id":"13","user_id":id,"member":{"nick":nick}}).to_string(),
        );
    }
    let row = node().unwrap();
    assert_valid_ui_node(&row, plugin);
    assert_eq!(row["children"][0]["text"], "#chat");
    assert_eq!(row["children"][0]["tooltip"], "A, B are typing...");
    assert_eq!(row["children"][1]["userId"], "204");
    rig.after("MESSAGE_CREATE", r#"{"channel_id":"13","author":{"id":"204"}}"#);
    assert_eq!(node().unwrap()["children"][0]["tooltip"], "B is typing...");
    rig.engine.fire_all_timers();
    assert!(node().is_none());
    state::reset();
}

#[test]
fn typing_tweaks_group_names_and_follow_the_active_composer() {
    use crate::api::state;
    use crate::plugin_api::{extensions, typing_tweaks};
    plugins::natives::register_os();
    let mut rig = Rig::new();
    state::reset();
    state::ingest(
        "READY",
        r#"{"user":{"id":"100"},"guilds":[{"id":"10","roles":[{"id":"2","position":1,"color":1},{"id":"3","position":2,"colors":{"primary_color":255}}],"channels":[{"id":"11","guild_id":"10","type":0}]}]}"#,
    );
    rig.builtin("TypingTweaks");
    rig.after("equicord:channel-select", r#"{"channelId":"11"}"#);
    for user in ["100", "101", "102", "103", "104"] {
        rig.after(
            "TYPING_START",
            &json!({"user_id":user,"channel_id":"11","member":{"nick":user,"avatar":"hash","roles":["2","3"]}})
                .to_string(),
        );
    }
    assert!(
        !extensions::visible_for_slot("chat_button")
            .into_iter()
            .any(|e| e.owner == "TypingTweaks")
    );
    let current = typing_tweaks::current_state();
    assert_eq!(current.users.len(), 4);
    assert_eq!(current.users[0].id, 101);
    assert_eq!(current.users[0].role_color.as_deref(), Some("#0000ff"));
    assert!(
        current.users[0]
            .avatar_url
            .as_deref()
            .is_some_and(|url| url.contains("/guilds/10/users/101/avatars/hash.png"))
    );
    let key = "plugins.TypingTweaks.amITyping";
    settings_model::set(key, true);
    rig.engine.handle(Task::Setting(key.into()));
    assert_eq!(typing_tweaks::current_state().users[0].id, 100);
    rig.after("equicord:channel-select", r#"{"channelId":"12"}"#);
    assert!(typing_tweaks::current_state().users.is_empty());
    rig.after("equicord:channel-select", r#"{"channelId":"11"}"#);
    assert!(!typing_tweaks::current_state().users.is_empty());
    rig.disable("TypingTweaks");
    assert!(typing_tweaks::current_state().users.is_empty());
    settings_model::remove(key);
    state::reset();
}

#[test]
fn silent_typing_preserves_the_visible_list_or_composer() {
    use crate::plugin_api::member_list_decorators::{Row, for_row};
    let mut rig = Rig::new();
    crate::api::state::reset();
    crate::api::state::ingest(
        "READY",
        r#"{"user":{"id":"1"},"private_channels":[{"id":"77","type":1,"recipient_ids":["2"]}]}"#,
    );
    rig.builtin("SilentTyping");
    rig.after("equicord:channel-select", r#"{"channelId":"41"}"#);
    let guild = r#"{"channel_id":"41","guild_id":"55","user_id":"2","member":{"nick":"Alex"}}"#;
    let dm = r#"{"channel_id":"77","user_id":"2"}"#;
    let rows = json!({"rows":[
        {"type":"guild","guildId":"55","userId":"2","channelId":"","isOwner":false},
        {"type":"dm","guildId":"","userId":"","channelId":"77","isOwner":false}
    ]})
    .to_string();
    let member = Row::Member {
        guild: 55,
        user: 2,
        owner: false,
    };
    let direct = Row::Dm { channel: 77 };
    assert!(for_row(member).is_empty());
    assert!(for_row(direct).is_empty());
    let label = || {
        crate::plugin_api::extensions::visible_for_slot("chat_button")
            .into_iter()
            .find(|e| e.id == "silent-typing-users")
            .map(|e| e.meta["node"]["text"].clone())
    };
    assert!(!matches!(rig.before("TYPING_START", guild), Some(Verdict::Drop)));
    let result = rig.before(
        "equicord:send",
        r#"{"channelId":"41","content":"/silent-typing chat-bar-indicators: true","nonce":"2"}"#,
    );
    rig.engine.fire_all_timers();
    rig.pump();
    assert!(matches!(result, Some(Verdict::Drop)));
    assert!(settings_model::get_or(
        "plugins.SilentTyping.hideChatBoxTypingIndicators",
        false
    ));
    for event in [guild, dm] {
        assert!(matches!(rig.before("TYPING_START", event), Some(Verdict::Drop)));
    }
    rig.after("equicord:member-decorators", &rows);
    assert_eq!(for_row(member).len(), 1);
    assert_eq!(for_row(direct).len(), 1);
    assert_eq!(label(), None);
    rig.after("READY", "{}");
    settings_model::set("plugins.SilentTyping.hideChatBoxTypingIndicators", false);
    settings_model::set("plugins.SilentTyping.hideMembersListTypingIndicators", true);
    assert!(!matches!(rig.before("TYPING_START", dm), Some(Verdict::Drop)));
    assert!(matches!(rig.before("TYPING_START", guild), Some(Verdict::Drop)));
    rig.after("equicord:member-decorators", &rows);
    assert!(for_row(member).is_empty());
    assert_eq!(label(), Some(json!("Alex is typing...")));
    rig.after("MESSAGE_CREATE", r#"{"channel_id":"41","author":{"id":"2"}}"#);
    assert_eq!(label(), None);
    settings_model::set("plugins.SilentTyping.hideMembersListTypingIndicators", false);
    settings_model::set("plugins.SilentTyping.hideDmListTypingIndicators", true);
    rig.after("equicord:channel-select", r#"{"channelId":"77"}"#);
    assert!(matches!(rig.before("TYPING_START", dm), Some(Verdict::Drop)));
    assert!(label().is_some());
    rig.after("equicord:member-decorators", &rows);
    assert!(for_row(direct).is_empty());
    rig.disable("SilentTyping");
    assert_eq!(label(), None);
    crate::api::state::reset();
}

#[test]
fn silent_typing_follows_its_setting_and_the_plugin_switch() {
    static CALLS: Mutex<Vec<(bool, bool)>> = Mutex::new(Vec::new());
    let mut rig = Rig::new();
    plugins::natives::register("setSilentTyping", |args| {
        CALLS.lock().unwrap().push((
            args[0].as_bool().ok_or("expected a boolean")?,
            args[1].as_bool().unwrap_or(false),
        ));
        Ok(Value::Null)
    });
    let (_, code) = BUILTIN
        .iter()
        .find(|(label, _)| label.starts_with("silentTyping"))
        .unwrap();
    settings_model::set("plugins.SilentTyping.enabled", true);
    rig.engine.load(parse(code, false).unwrap());
    crate::components::plugin_modal::OPENED.lock().unwrap().clear();
    rig.after(
        "equicord:extension-aux",
        r#"{"slot":"chat_button","owner":"SilentTyping","id":"silent-typing","channelId":"41"}"#,
    );
    assert_eq!(
        crate::components::plugin_modal::OPENED.lock().unwrap().last(),
        Some(&json!({ "type": "plugin_settings", "name": "SilentTyping" }))
    );
    settings_model::set("plugins.SilentTyping.enabledGlobally", false);
    rig.engine
        .handle(Task::Setting("plugins.SilentTyping.enabledGlobally".to_owned()));
    settings_model::set("plugins.SilentTyping.enabledGlobally", true);
    rig.engine
        .handle(Task::Setting("plugins.SilentTyping.enabledGlobally".to_owned()));
    settings_model::put("plugins.SilentTyping.disabledLocations", json!("42"));
    rig.engine
        .handle(Task::Setting("plugins.SilentTyping.disabledLocations".to_owned()));
    assert!(matches!(
        rig.before("equicord:typing-before", r#"{"channel_id":"41"}"#),
        Some(Verdict::Drop)
    ));
    assert!(matches!(
        rig.before("equicord:typing-before", r#"{"channel_id":"42"}"#),
        Some(Verdict::Replace(decision))
            if serde_json::from_str::<Value>(&decision).unwrap() == json!({ "allow": true })
    ));
    settings_model::set("plugins.SilentTyping.enabled", false);
    rig.engine
        .handle(Task::Setting("plugins.SilentTyping.enabled".to_owned()));
    assert_eq!(
        *CALLS.lock().unwrap(),
        [
            (true, false),
            (false, false),
            (true, false),
            (false, true),
            (false, false)
        ]
    );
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
fn message_listeners_await_changes_and_cancellation() {
    let mut rig = Rig::new();
    rig.load("TestAsyncMessages", r#"equicord.definePlugin({
        async onBeforeMessageSend(_, message, options, props) {
            await new Promise(resolve => setTimeout(resolve, 1));
            try { await equicord.RestAPI.get("/users/@me") } catch { message.content = "rejected" }
            message.content = [message.content, message.validNonShortcutEmojis[0].id, message.tts, options.messageReference.message_id, options.stickerIds[0], props.hasStickers].join(":");
        },
        async onBeforeMessageEdit(_, __, message) { return { cancel: message.validNonShortcutEmojis[0].animated && !message.invalidEmojis.length }; },
    })"#);
    let send = json!({"channelId":"1","content":"<:test:42>","tts":true,"messageReference":{"message_id":"2"},"stickerIds":["3"]});
    let Some(Verdict::Replace(data)) = rig.before("equicord:send", &send.to_string()) else {
        panic!()
    };
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&data).unwrap()["content"],
        "rejected:42:true:2:3:true"
    );
    assert!(matches!(
        rig.before("equicord:edit", r#"{"content":"<a:test:42>"}"#),
        Some(Verdict::Drop)
    ));
}

#[test]
fn message_events_classify_unavailable_restricted_and_external_emojis() {
    let mut rig = Rig::new();
    crate::api::state::ingest(
        "READY",
        &json!({
            "user": {"id":"91","premium_type":2},
            "guilds": [
                {"id":"92","members":[{"user":{"id":"91"},"roles":[]}],
                 "roles":[{"id":"92","permissions":"262144"}],
                 "channels":[{"id":"93","type":0,"permission_overwrites":[{"id":"91","deny":"262144"}]}],
                 "emojis":[{"id":"94","name":"yes"},{"id":"95","name":"no","available":false},
                           {"id":"96","name":"role","roles":["99"]}]},
                {"id":"97","emojis":[{"id":"98","name":"away"}]}
            ]
        })
        .to_string(),
    );
    rig.load(
        "TestMessageEmojis",
        r#"equicord.definePlugin({
        onBeforeMessageSend(_, message) {
            equicord.storage.set("invalid", message.invalidEmojis.map(emoji => emoji.id));
            equicord.storage.set("valid", message.validNonShortcutEmojis.map(emoji => emoji.id));
        }
    })"#,
    );
    rig.before(
        "equicord:send",
        r#"{"channelId":"93","content":"<:yes:94> <:no:95> <:role:96> <:away:98>"}"#,
    );
    let saved = rig.storage("TestMessageEmojis");
    assert_eq!(saved["invalid"], json!(["95", "96", "98"]));
    assert_eq!(saved["valid"], json!(["94"]));
    crate::api::state::ingest(
        "GUILD_EMOJIS_UPDATE",
        r#"{"guild_id":"92","emojis":[{"id":"94","available":false},{"id":"95","available":true}]}"#,
    );
    rig.before(
        "equicord:send",
        r#"{"channelId":"93","content":"<:yes:94> <:no:95> <:missing:99> `<:code:95>` \\<:escaped:95>"}"#,
    );
    let saved = rig.storage("TestMessageEmojis");
    assert_eq!(saved["invalid"], json!(["94", "99"]));
    assert_eq!(saved["valid"], json!(["95"]));
    rig.before(
        "equicord:send",
        r#"{"channelId":"93","content":"<:yes:94>","invalidEmojis":[],"validNonShortcutEmojis":[{"id":"94"}]}"#,
    );
    let saved = rig.storage("TestMessageEmojis");
    assert_eq!(saved["invalid"], json!([]));
    assert_eq!(saved["valid"], json!(["94"]));
    rig.before(
        "equicord:send",
        r#"{"channelId":"93","content":"<:yes:94> <:no:95>","invalidEmojis":[{"id":"95"}]}"#,
    );
    let saved = rig.storage("TestMessageEmojis");
    assert_eq!(saved["invalid"], json!(["95"]));
    assert_eq!(saved["valid"], json!(["94"]));
    crate::api::state::ingest("USER_UPDATE", r#"{"id":"91","premium_type":0}"#);
    crate::api::state::ingest(
        "GUILD_EMOJIS_UPDATE",
        r#"{"guild_id":"92","emojis":[{"id":"94","animated":true},{"id":"95","animated":false}]}"#,
    );
    rig.before("equicord:send", r#"{"channelId":"93","content":"<:yes:94> <:no:95>"}"#);
    let saved = rig.storage("TestMessageEmojis");
    assert_eq!(saved["invalid"], json!(["94"]));
    assert_eq!(saved["valid"], json!(["95"]));
}

#[test]
fn message_colors_render_hex_rgb_and_hsl_in_all_three_modes() {
    let mut rig = Rig::new();
    let plugin = "MessageColors";
    rig.builtin(plugin);
    let message = json!({"content":"#39F #FAFAFA rgb(0, 100, 255) rgba(100 255 0 / .5) HSL(120° 100% 50%) rgb(400,5,2) https://example.org/#fff `#000` #ffffff0"});
    let view = rig.message_accessory(plugin, 52, 501, message.clone());
    let colors = view["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|node| node["color"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(colors, ["#3399ff", "#fafafa", "#0064ff", "#64ff0080", "#00ff00"]);
    for (key, value) in [("renderType", json!(2)), ("enableShortHexCodes", json!(false))] {
        let key = format!("plugins.MessageColors.{key}");
        settings_model::put(&key, value);
        rig.engine.handle(Task::Setting(key));
    }
    let view = rig.message_accessory(plugin, 52, 502, message.clone());
    let nodes = view["children"].as_array().unwrap();
    assert_eq!(nodes.len(), 4);
    assert_eq!(nodes[0]["bg"], "#fafafa");
    assert_eq!(nodes[0]["color"], "#000000");
    assert_eq!(nodes[1]["color"], "#ffffff");
    let contrast = rig.message_accessory(
        plugin,
        52,
        504,
        json!({"content":"#737373 rgb(114,114,114) hsl(240,100%,50%)"}),
    );
    assert_eq!(contrast["children"][0]["color"], "#000000");
    assert_eq!(contrast["children"][1]["color"], "#ffffff");
    assert_eq!(contrast["children"][2]["color"], "#000000");
    for (key, value) in [("renderType", 0), ("blockView", 2)] {
        let key = format!("plugins.MessageColors.{key}");
        settings_model::put(&key, json!(value));
        rig.engine.handle(Task::Setting(key));
    }
    let view = rig.message_accessory(plugin, 52, 503, message);
    let row = &view["children"][0]["children"];
    assert_eq!(row[0]["color"], "#fafafa");
    assert_eq!(row[1]["text"], "#FAFAFA");
    assert_eq!(row[2], row[0]);
}

#[test]
fn message_click_actions_choose_reactions_and_open_existing_threads() {
    let mut rig = Rig::new();
    plugins::natives::register("searchEmoji", |args| {
        assert_eq!(args[0], "fire");
        Ok(json!(["🔥"]))
    });
    static OPENED: Mutex<Value> = Mutex::new(Value::Null);
    plugins::natives::register("openChannel", |args| {
        *OPENED.lock().unwrap() = args.clone();
        Ok(json!(true))
    });
    let plugin = "MessageClickActions";
    settings_model::put(
        "plugins.MessageClickActions.singleClickOthersAction",
        json!("OPEN_THREAD"),
    );
    settings_model::put("plugins.MessageClickActions.singleClickOthersModifier", json!("SHIFT"));
    settings_model::set("plugins.MessageClickActions.addAdditionalReacts", true);
    crate::api::state::ingest(
        "READY",
        r#"{"user":{"id":"10"},"guilds":[{"id":"30","name":"Test","emojis":[{"id":"60","name":"firecat"}],"channels":[{"id":"20","guild_id":"30","type":0}]}]}"#,
    );
    rig.builtin(plugin);
    let picker = rig.render_ui(plugin, "reactEmoji").unwrap();
    assert_valid_ui_node(&picker, plugin);
    let choice = &picker["children"][0]["children"][0];
    let action = choice["action"].as_str().unwrap();
    rig.ui_action(plugin, "reactEmoji", action, None);
    assert_eq!(
        rig.render_ui(plugin, "reactEmoji").unwrap()["children"][1]["value"],
        choice["label"]
    );
    rig.ui_action(plugin, "additionalReactEmojis", action, None);
    assert_eq!(
        rig.render_ui(plugin, "additionalReactEmojis").unwrap()["children"][1]["value"],
        choice["label"]
    );
    rig.ui_action(plugin, "additionalReactEmojis", action, None);
    assert_eq!(
        rig.render_ui(plugin, "additionalReactEmojis").unwrap()["children"][1]["value"],
        ""
    );
    rig.ui_action(plugin, "reactEmoji", "search", Some(":Fire:"));
    let results = rig.render_ui(plugin, "reactEmoji").unwrap();
    let choices = &results["children"][0]["children"];
    assert_eq!(choices[0]["label"], "🔥");
    assert_eq!(choices[1]["action"], "pick:firecat:60");
    rig.ui_action(plugin, "reactEmoji", choices[1]["action"].as_str().unwrap(), None);
    assert_eq!(
        rig.render_ui(plugin, "reactEmoji").unwrap()["children"][1]["value"],
        "firecat:60"
    );
    assert_eq!(
        rig.render_ui(plugin, "additionalReactEmojis").unwrap()["children"][2]["value"],
        ""
    );
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        r#"{"id":"40","channel_id":"20","author":{"id":"50"},"flags":32}"#,
    );
    for shift in [false, true] {
        let click = json!({"messageId":"40","channelId":"20","event":{"type":"click","detail":1,"shiftKey":shift}});
        rig.before("equicord:message-click", &click.to_string());
        if !shift {
            assert_eq!(*OPENED.lock().unwrap(), Value::Null);
        }
    }
    assert_eq!(*OPENED.lock().unwrap(), json!(["40", "30"]));
}

#[test]
fn message_events_pass_options_and_clicks() {
    let mut rig = Rig::new();
    rig.load(
        "TestMessageEvents",
        r#"let clicks = 0;
        equicord.definePlugin({
            onBeforeMessageSend(channelId, message, options, props) {
                equicord.storage.set("uploads", options.uploads === props.uploads ? options.uploads : null);
                equicord.storage.set("send", `${options.channelId}:${options.content}:${props.channel.id}:${props.content}`);
            },
            onMessageClick(message, channel, event) {
                event.preventDefault();
                if (event.defaultPrevented && event.target.messageId === message.id) event.stopPropagation();
                equicord.storage.set("click", `${message.id}:${message.channel_id}:${channel.id}:${event.detail}:${event.shiftKey}`);
            },
            start() {
                const off = equicord.messages.onClick(() => equicord.storage.set("extra", ++clicks));
                equicord.messages.onClick(() => {
                    off();
                    equicord.storage.set("removed", clicks);
                });
            },
        });"#,
    );
    rig.before(
        "equicord:send",
        &json!({ "channelId": "1", "content": "hi", "nonce": "3", "uploads": [{"id":"0","filename":"sample.png"}] })
            .to_string(),
    );
    assert_eq!(rig.storage("TestMessageEvents")["uploads"][0]["filename"], "sample.png");
    assert_eq!(rig.storage("TestMessageEvents")["send"], json!("1:hi:1:hi"));
    assert!(crate::api::gateway::has_before("equicord:message-click"));
    let click = json!({
        "messageId": "2",
        "channelId": "1",
        "event": { "type": "click", "button": 0, "detail": 2, "shiftKey": true }
    })
    .to_string();
    let Some(Verdict::Replace(data)) = rig.before("equicord:message-click", &click) else {
        panic!()
    };
    assert_eq!(serde_json::from_str::<serde_json::Value>(&data).unwrap()["flags"], 3);
    assert_eq!(rig.storage("TestMessageEvents")["click"], json!("2:1:1:2:true"));
    rig.before("equicord:message-click", &click);
    assert_eq!(rig.storage("TestMessageEvents")["extra"], json!(1));
    assert_eq!(rig.storage("TestMessageEvents")["removed"], json!(1));
    rig.disable("TestMessageEvents");
    assert!(!crate::api::gateway::has_before("equicord:message-click"));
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
    assert_eq!(rig.send("hello there"), "hello there");
    rig.click("chat_button", "TalkInReverse", "talk-in-reverse-toggle", json!({}));
    assert_eq!(rig.send("hello there"), "ereht olleh");
    assert_eq!(rig.send("x😄y"), "y😄x");
    assert_eq!(rig.send("/help"), "/help");
    rig.click("chat_button", "TalkInReverse", "talk-in-reverse-toggle", json!({}));
    assert_eq!(rig.send("hello there"), "hello there");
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
    use crate::api::{gateway, state};
    use crate::plugin_api::{extensions, message_accessories};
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
    state::reset();
    gateway::enable_local();
    let channel = 100000000000000010u64;
    let id = 111111111111111123u64;
    let original = "example\n```rs\n\tlet a = 1;\n\t  b();\n```";
    state::ingest(
        "MESSAGE_CREATE",
        &json!({"id":id.to_string(),"channel_id":channel.to_string(),"content":original}).to_string(),
    );
    let content = || {
        let frame = gateway::next_local_frame().unwrap();
        let event: Value = serde_json::from_slice(&frame.bytes).unwrap();
        event["d"]["content"].clone()
    };
    message_accessories::resolve(channel, id, extensions::visible_for_slot("message_accessory"), || None);
    rig.pump();
    assert_eq!(content(), "example\n```rs\nlet a = 1;\n  b();\n```");
    assert_eq!(
        state::query("message", &channel.to_string(), &id.to_string())["content"],
        original
    );
    rig.disable("Unindent");
    assert_eq!(content(), original);
    gateway::disable_local();
    state::reset();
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
fn ignoring_one_call_only_stops_the_current_local_ring() {
    use crate::api::{gateway, state};

    let mut rig = Rig::new();
    state::reset();
    state::ingest("CHANNEL_CREATE", r#"{"id":"12","type":3}"#);
    rig.builtin("IgnoreCalls");
    rig.after("READY", r#"{"user":{"id":"5"}}"#);
    let call =
        json!({"channel_id":"12","message_id":"1","region":"us-east","ringing":["5","6"],"ongoing_rings":["5","7"]});
    assert!(matches!(
        rig.before("CALL_CREATE", &call.to_string()),
        Some(Verdict::Pass)
    ));
    let menu = json!({"navId":"gdm-context","navIds":["gdm-context"],"channelId":"12","children":[]}).to_string();
    assert!(
        matches!(rig.before("equicord:context-menu-patch", &menu),Some(Verdict::Replace(rows)) if rows.contains("vc-ignore-current-call"))
    );
    gateway::enable_local();
    rig.click(
        "context_menu",
        "IgnoreCalls",
        "vc-ignore-current-call",
        json!({"target":"gdm-context","channelId":"12"}),
    );
    let frame = gateway::next_local_frame();
    gateway::disable_local();
    let event: Value = serde_json::from_slice(&frame.unwrap().bytes).unwrap();
    assert_eq!(event["t"], "CALL_UPDATE");
    assert_eq!(
        event["d"],
        json!({"channel_id":"12","message_id":"1","region":"us-east","ringing":["6"],"ongoing_rings":["7"]})
    );
    assert!(matches!(
        rig.before("CALL_UPDATE", &call.to_string()),
        Some(Verdict::Replace(_))
    ));
    assert!(matches!(
        rig.before("CALL_UPDATE", r#"{"channel_id":"12","ongoing_rings":["5","7"]}"#),
        Some(Verdict::Replace(data)) if serde_json::from_str::<Value>(&data).unwrap()["ongoing_rings"] == json!(["7"])
    ));
    assert!(matches!(
        rig.before("CALL_CREATE", r#"{"channel_id":"12","message_id":"2","ringing":["5"]}"#),
        Some(Verdict::Pass)
    ));
    rig.after("CALL_DELETE", r#"{"channel_id":"12"}"#);
    assert!(
        matches!(rig.before("equicord:context-menu-patch", &menu),Some(Verdict::Replace(rows)) if !rows.contains("vc-ignore-current-call"))
    );
    state::reset();
}

#[test]
fn ignoring_future_calls_also_dismisses_the_current_ring() {
    use crate::api::{gateway, state};
    let mut rig = Rig::new();
    state::reset();
    rig.builtin("IgnoreCalls");
    rig.after("READY", r#"{"user":{"id":"5"}}"#);
    for (channel, action) in [("12", "vc-ignore-calls-temp"), ("13", "vc-ignore-calls-perm")] {
        state::ingest("CHANNEL_CREATE", &json!({"id":channel,"type":3}).to_string());
        let call = json!({"channel_id":channel,"message_id":"1","ringing":["5","6"]}).to_string();
        assert!(matches!(rig.before("CALL_CREATE", &call), Some(Verdict::Pass)));
        let menu =
            json!({"navId":"gdm-context","navIds":["gdm-context"],"channelId":channel,"children":[]}).to_string();
        rig.before("equicord:context-menu-patch", &menu);
        gateway::enable_local();
        rig.click(
            "context_menu",
            "IgnoreCalls",
            action,
            json!({"target":"gdm-context","channelId":channel}),
        );
        let frame = gateway::next_local_frame();
        gateway::disable_local();
        let event: Value = serde_json::from_slice(&frame.unwrap().bytes).unwrap();
        assert_eq!(
            event["d"],
            json!({"channel_id":channel,"message_id":"1","ringing":["6"]})
        );
        rig.after("CALL_DELETE", &json!({"channel_id":channel}).to_string());
        assert!(matches!(rig.before("CALL_CREATE", &call), Some(Verdict::Replace(_))));
    }
    state::reset();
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
    crate::plugin_api::notifications::clear_log();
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
    let notifs = crate::plugin_api::notifications::log_entries();
    let titles: Vec<&str> = notifs
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .filter_map(|n| n["title"].as_str())
        .collect();
    assert_eq!(titles, ["One sent a message", "two sent a message"]);
    crate::plugin_api::notifications::clear_log();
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
fn fetch_takes_plain_http_only_for_loopback_hosts() {
    let cases = crate::api::local_net::LOOPBACK_HTTP_CASES;
    let urls: Vec<&str> = cases.iter().map(|&(url, _)| url).collect();
    let mut rig = Rig::new();
    rig.load(
        "TestFetchLoopback",
        &format!(
            r#"equicord.definePlugin({{
            async start() {{
                const refused = [];
                for (const url of {urls}) {{
                    const request = fetch(url);
                    request.catch(() => {{}});
                    try {{ await Promise.race([request, Promise.resolve()]) }} catch (e) {{ if (e instanceof TypeError) refused.push(url) }}
                }}
                equicord.storage.set("refused", refused);
            }},
        }})"#,
            urls = json!(urls)
        ),
    );
    let expected: Vec<&str> = cases
        .iter()
        .filter(|&&(_, allowed)| !allowed)
        .map(|&(url, _)| url)
        .collect();
    assert_eq!(rig.storage("TestFetchLoopback")["refused"], json!(expected));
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
fn timestamp_picker_clamps_leap_days_and_keeps_local_time() {
    let mut rig = Rig::new();
    let plugin = "SendTimestamps";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name SendTimestamps\n"))
        .unwrap();
    settings_model::set("plugins.SendTimestamps.enabled", true);
    rig.load(plugin, &["((equicord) => {\n",code,r#"
        })({...equicord,ui:{...equicord.ui,modals:{...equicord.ui.modals,open(opts) {
            Promise.resolve().then(() => {
                for(const [action,value] of [["year","2028"],["month","1"],["day","31"],["month","2"],["hour","14"],["minute","5"],["format:R"],["year","2029"]]) opts.onAction(action,value);
            });
            return {update({body}) {
                const [date,time] = body.children;
                const [year,month,day] = date.children;
                const stamp = body.children.at(-1).children[1].text;
                equicord.storage.set(year.value,[month.value,day.value,day.options.length,time.children[0].value,time.children[2].value,stamp]);
                equicord.storage.set("expected"+year.value,"<t:"+ new Date(Number(year.value),1,year.value==="2028"?29:28,14,5).getTime()/1000 +":R>");
            }};
        }}}});
    "#].concat());
    rig.click("chat_button", plugin, "send-timestamp", json!({}));
    rig.pump();
    let data = rig.storage(plugin);
    assert_eq!(data["2028"], json!(["2", "29", 29, "14", "5", data["expected2028"]]));
    assert_eq!(data["2029"], json!(["2", "28", 28, "14", "5", data["expected2029"]]));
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
    settings_model::set("uiElements.chatBarButtons.SilentMessageToggle.enabled", false);
    assert_eq!(flags(&mut rig), 0);
    assert_eq!(silent(), Some(json!(true)));
    settings_model::set("uiElements.chatBarButtons.SilentMessageToggle.enabled", true);
    assert_eq!(flags(&mut rig), 4096);
    assert_eq!(silent(), Some(json!(false)));
    assert_eq!(flags(&mut rig), 0);
    settings_model::set("plugins.SilentMessageToggle.autoDisable", false);
    settings_model::put("plugins.SilentMessageToggle.silent", json!(true));
    assert_eq!(flags(&mut rig), 4096);
    assert_eq!(flags(&mut rig), 4096);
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
    use crate::plugin_api::notifications::{CARDS, card};

    let mut rig = Rig::new();
    plugins::natives::register("openUserProfile", |args| {
        settings_model::put("test.relationshipProfile", args[0].clone());
        Ok(json!(true))
    });
    crate::plugin_api::notifications::clear_log();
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
    rig.after(
        "READY",
        r#"{"user":{"id":"5"},"guilds":[{"id":"11"}],"merged_members":[[{"user_id":"5","roles":["61","62"]}]]}"#,
    );
    let bodies = [
        json!({ "id": "5", "username": "me" }),
        json!([{ "id": "11", "name": "Kept Server" }, { "id": "12", "name": "New Server" }]),
        json!([
            { "id": "21", "type": 3, "name": null, "recipients": [{ "username": "a" }, { "username": "b" }] },
            { "id": "22", "type": 1, "recipients": [{ "username": "c" }] },
        ]),
        json!([
            { "id": "31", "type": 1, "user": { "username": "kept" } },
            { "id": "41", "type": 1, "user": { "username": "accepted" } },
            { "id": "42", "type": 3, "user": { "username": "asking" } },
        ]),
    ];
    for (id, body) in (1..).zip(bodies) {
        rig.engine.handle(Task::Settled {
            plugin: "RelationshipNotifier".to_owned(),
            id,
            json: json!({ "status": 200, "headers": {}, "text": body.to_string() }).to_string(),
        });
    }
    let drain_bodies = || -> Vec<String> {
        let entries = crate::plugin_api::notifications::log_entries();
        crate::plugin_api::notifications::clear_log();
        entries
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .filter_map(|e| e["body"].as_str().map(str::to_owned))
            .collect()
    };
    assert_eq!(
        drain_bodies(),
        [
            "You are no longer in the group Old Group.",
            "You are no longer in the server Old Server.",
            "You are no longer friends with gone.",
            "Friend request from revoked has been revoked.",
        ]
    );
    let stored = |key: &str| crate::api::datastore::get(None, &format!("relationship-notifier-{key}-5")).unwrap();
    let names = |key| {
        stored(key)["equicord:Map"]
            .as_array()
            .unwrap()
            .iter()
            .map(|pair| {
                assert_eq!(pair[0], pair[1]["id"]);
                (pair[0].as_str().unwrap().to_owned(), pair[1]["name"].clone())
            })
            .collect::<Value>()
    };
    assert_eq!(names("guilds"), json!({"11":"Kept Server","12":"New Server"}));
    assert_eq!(names("groups"), json!({"21":"a, b"}));
    assert_eq!(stored("friends"), json!({"friends":["31","41"],"requests":["42"]}));

    rig.after(
        "GUILD_MEMBER_UPDATE",
        r#"{"guild_id":"11","user":{"id":"6"},"roles":[]}"#,
    );
    rig.after(
        "GUILD_MEMBER_UPDATE",
        r#"{"guild_id":"11","user":{"id":"5"},"roles":["62"]}"#,
    );
    assert_eq!(drain_bodies(), [r#"You lost the role(s) "61" in Kept Server"#]);

    rig.after("GUILD_DELETE", r#"{"id":"12","unavailable":true}"#);
    rig.after("GUILD_DELETE", r#"{"id":"11"}"#);
    rig.after("GUILD_CREATE", r#"{"id":"13","properties":{"name":"Joined"}}"#);
    rig.after("GUILD_DELETE", r#"{"id":"13"}"#);
    card::drain();
    CARDS.store(true, std::sync::atomic::Ordering::Relaxed);
    rig.after("RELATIONSHIP_REMOVE", r#"{"id":"31","type":1}"#);
    CARDS.store(false, std::sync::atomic::Ordering::Relaxed);
    let cards = card::drain();
    assert_eq!(cards.len(), 1);
    rig.after(card::CLICK_EVENT, &json!({"id":cards[0].id}).to_string());
    assert_eq!(settings_model::value("test.relationshipProfile"), Some(json!("31")));
    settings_model::remove("test.relationshipProfile");
    rig.after("RELATIONSHIP_REMOVE", r#"{"id":"42","type":3}"#);
    rig.after("CHANNEL_RECIPIENT_REMOVE", r#"{"channel_id":"21","user":{"id":"6"}}"#);
    rig.after("CHANNEL_RECIPIENT_REMOVE", r#"{"channel_id":"21","user":{"id":"5"}}"#);
    rig.after("CHANNEL_DELETE", r#"{"id":"21","type":3}"#);
    settings_model::set("plugins.RelationshipNotifier.friends", false);
    rig.after("RELATIONSHIP_REMOVE", r#"{"id":"41","type":1}"#);
    settings_model::set("plugins.RelationshipNotifier.friends", true);
    assert_eq!(
        drain_bodies(),
        [
            "You were removed from the server Kept Server.",
            "You were removed from the server Joined.",
            "kept removed you as a friend.",
            "A friend request from asking has been removed.",
            "You were removed from the group a, b.",
        ]
    );
    assert_eq!(names("guilds"), json!({"12":"New Server"}));
    assert_eq!(names("groups"), json!({}));
    assert_eq!(stored("friends"), json!({"friends":[],"requests":[]}));
    plugins::unregister("RelationshipNotifier");
}

#[test]
fn reply_ping_control_follows_always_whitelist_and_blacklist() {
    let mut rig = Rig::new();
    settings_model::set("plugins.ReplyPingControl.alwaysPingOnReply", false);
    settings_model::put("plugins.ReplyPingControl.replyPingWhitelist", json!("200"));
    settings_model::put("plugins.ReplyPingControl.replyPingBlacklist", json!("300"));
    rig.builtin("ReplyPingControl");
    rig.after("READY", r#"{"user":{"id":"100","username":"me","discriminator":"0"}}"#);

    let replaced = |rig: &mut Rig, payload: &Value| -> Option<Value> {
        match rig.before("MESSAGE_CREATE", &payload.to_string()) {
            Some(Verdict::Replace(json)) => Some(serde_json::from_str(&json).unwrap()),
            _ => None,
        }
    };

    // Default (off): strips mention on reply to self from non-whitelisted user.
    let parsed = replaced(
        &mut rig,
        &json!({
            "id": "m1",
            "author": { "id": "400" },
            "mentions": [{ "id": "100", "username": "me" }, { "id": "999", "username": "other" }],
            "referenced_message": { "author": { "id": "100" } }
        }),
    )
    .unwrap();
    assert_eq!(parsed["mentions"], json!([{ "id": "999", "username": "other" }]));

    // Whitelisted user: adds self to mentions even when reply didn't ping.
    let parsed = replaced(
        &mut rig,
        &json!({
            "id": "m2",
            "author": { "id": "200" },
            "mentions": [],
            "referenced_message": { "author": { "id": "100" } }
        }),
    )
    .unwrap();
    assert_eq!(parsed["mentions"][0]["id"], "100");

    // alwaysPingOnReply: pings for non-whitelisted user, but blacklist still overrides.
    settings_model::set("plugins.ReplyPingControl.alwaysPingOnReply", true);
    let parsed = replaced(
        &mut rig,
        &json!({
            "id": "m3",
            "author": { "id": "400" },
            "mentions": [],
            "referenced_message": { "author": { "id": "100" } }
        }),
    )
    .unwrap();
    assert_eq!(parsed["mentions"][0]["id"], "100");

    let parsed = replaced(
        &mut rig,
        &json!({
            "id": "m4",
            "author": { "id": "300" },
            "mentions": [{ "id": "100", "username": "me" }],
            "referenced_message": { "author": { "id": "100" } }
        }),
    )
    .unwrap();
    assert_eq!(parsed["mentions"], json!([]));

    // Reply to someone else is untouched.
    assert!(
        replaced(
            &mut rig,
            &json!({
                "id": "m5",
                "author": { "id": "400" },
                "mentions": [],
                "referenced_message": { "author": { "id": "999" } }
            })
        )
        .is_none()
    );

    // Fallback when referenced_message is absent: matches cached own message id.
    rig.after("MESSAGE_CREATE", r#"{"id":"own-1","author":{"id":"100"}}"#);
    let parsed = replaced(
        &mut rig,
        &json!({
            "id": "m6",
            "author": { "id": "400" },
            "mentions": [],
            "message_reference": { "message_id": "own-1" }
        }),
    )
    .unwrap();
    assert_eq!(parsed["mentions"][0]["id"], "100");

    settings_model::set("plugins.ReplyPingControl.alwaysPingOnReply", false);
    settings_model::put("plugins.ReplyPingControl.replyPingWhitelist", json!(""));
    settings_model::put("plugins.ReplyPingControl.replyPingBlacklist", json!(""));
    plugins::unregister("ReplyPingControl");
}

#[test]
fn text_replace_applies_string_regex_scopes_and_exempt_channels() {
    use crate::api::{gateway, state};
    use crate::plugin_api::{extensions, message_accessories};
    let mut rig = Rig::new();
    state::reset();
    gateway::enable_local();
    let string_rules = json!([
        { "id": "r1", "find": " brb ", "replace": " be right back ", "onlyIfIncludes": "", "onlyIfNotIncludes": "", "scope": "myMessages" },
        { "id": "r2", "find": "secret", "replace": "redacted", "onlyIfIncludes": "allow", "onlyIfNotIncludes": "skip", "scope": "myMessages" },
        { "id": "r3", "find": "hi", "replace": "hello", "onlyIfIncludes": "", "onlyIfNotIncludes": "", "scope": "othersMessages" },
        { "id": "r4", "find": "nl", "replace": "a\\nb", "onlyIfIncludes": "", "onlyIfNotIncludes": "", "scope": "allMessages" }
    ]);
    let regex_rules = json!([
        { "id": "rx1", "find": r"/\b(\d+)k\b/gi", "replace": "$1,000", "onlyIfIncludes": "", "onlyIfNotIncludes": "", "scope": "myMessages" }
    ]);
    settings_model::put("plugins.TextReplace.stringRules", string_rules);
    settings_model::put("plugins.TextReplace.regexRules", regex_rules);
    rig.builtin("TextReplace");
    rig.after("READY", r#"{"user":{"id":"100"}}"#);

    // Outgoing myMessages + space-padded matching + regex + \n unescaping.
    assert_eq!(rig.send("brb 5k"), "be right back 5,000");
    assert_eq!(rig.send("allow secret"), "allow redacted");
    assert_eq!(rig.send("allow skip secret"), "allow skip secret");
    assert_eq!(rig.send("hi"), "hi"); // othersMessages rule must not touch outgoing
    assert_eq!(rig.send("nl"), "a\nb");

    // Exempt channel leaves outgoing message untouched.
    let exempt =
        json!({ "channelId": "1102784112584040479", "content": "brb 5k", "nonce": "1", "flags": 0 }).to_string();
    let Some(Verdict::Replace(out)) = rig.before("equicord:send", &exempt) else {
        panic!("send was not answered");
    };
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["content"], "brb 5k");

    let channel = 100000000000000010u64;
    let id = 111111111111111123u64;
    let render = |rig: &mut Rig, id: u64| {
        let entries = extensions::visible_for_slot("message_accessory");
        message_accessories::resolve(channel, id, entries, || None);
        rig.pump();
    };
    let content = || {
        let frame = gateway::next_local_frame().unwrap();
        let event: Value = serde_json::from_slice(&frame.bytes).unwrap();
        assert_eq!(event["t"], "MESSAGE_UPDATE");
        assert_eq!(event["d"]["id"], id.to_string());
        event["d"]["content"].clone()
    };
    for (mid, author) in [(id, "200"), (id + 1, "100")] {
        state::ingest(
            "MESSAGE_CREATE",
            &json!({"id":mid.to_string(), "channel_id":channel.to_string(),"author":{"id":author},"content":"hi nl"})
                .to_string(),
        );
        render(&mut rig, mid);
    }
    assert_eq!(content(), "hello a\nb");
    assert_eq!(
        state::query("message", &channel.to_string(), &id.to_string())["content"],
        "hi nl"
    );
    render(&mut rig, id);
    assert!(!gateway::has_local_frames());
    state::ingest(
        "MESSAGE_UPDATE",
        &json!({"id":id.to_string(),"channel_id":channel.to_string(),"content":"hi again"}).to_string(),
    );
    render(&mut rig, id);
    assert_eq!(content(), "hello again");

    // OptionType.COMPONENT renders UI tree and handles interactive actions (Rule Tester + Add Rule + Edit).
    let (reply, rx) = std::sync::mpsc::sync_channel(1);
    rig.engine.handle(Task::UiAction {
        plugin: "TextReplace".to_owned(),
        key: "replace".to_owned(),
        action: "test".to_owned(),
        value: Some("brb 5k".to_owned()),
        reply,
    });
    rx.recv().unwrap();

    let (reply, rx) = std::sync::mpsc::sync_channel(1);
    rig.engine.handle(Task::RenderUi {
        plugin: "TextReplace".to_owned(),
        key: "replace".to_owned(),
        deadline: std::time::Instant::now() + BEFORE_LIMIT,
        reply,
    });
    let tree_json = rx.recv().unwrap().expect("rendered UI tree");
    assert!(tree_json.contains("be right back 5,000"), "{tree_json}");
    assert!(tree_json.contains("Simple Replacements"));
    assert!(tree_json.contains("Regex Replacements"));
    assert!(tree_json.contains("Export JSON"));

    rig.disable("TextReplace");
    assert_eq!(content(), "hi again");
    gateway::disable_local();
    state::reset();
    settings_model::put("plugins.TextReplace.stringRules", json!([]));
    settings_model::put("plugins.TextReplace.regexRules", json!([]));
    plugins::unregister("TextReplace");
}

#[test]
fn blur_nsfw_uses_the_destination_thread_for_forwarded_media() {
    use crate::api::state;
    let mut rig = Rig::new();
    state::reset();
    state::ingest("CHANNEL_CREATE", r#"{"id":"100","nsfw":true,"type":0}"#);
    state::ingest("CHANNEL_CREATE", r#"{"id":"101","parent_id":"100","type":11}"#);
    rig.builtin("BlurNSFW");
    let message = json!({"channel_id":"101","content":"forward","message_snapshots":[{"message":{
        "attachments":[{"filename":"a.jpg"},{"filename":"notes.txt"},{"filename":"SPOILER_clip.mp4"}]
    }}]})
    .to_string();
    let Some(Verdict::Replace(data)) = rig.before("MESSAGE_CREATE", &message) else {
        panic!("missing media patch")
    };
    let parsed: Value = serde_json::from_str(&data).unwrap();
    let files = &parsed["message_snapshots"][0]["message"]["attachments"];
    assert_eq!(files[0]["filename"], "SPOILER_a.jpg");
    assert_eq!(files[1]["filename"], "notes.txt");
    assert_eq!(files[2]["filename"], "SPOILER_clip.mp4");
    assert_eq!(parsed["content"], "forward");
    assert!(matches!(rig.before("MESSAGE_UPDATE", &data), Some(Verdict::Pass)));
    let ignored = "plugins.BlurNSFW.ignoredChannels";
    settings_model::put(ignored, json!("100, 222"));
    rig.engine.handle(Task::Setting(ignored.to_owned()));
    assert!(matches!(rig.before("MESSAGE_CREATE", &message), Some(Verdict::Pass)));
    settings_model::remove(ignored);
    rig.disable("BlurNSFW");
    state::reset();
}

#[test]
fn block_keywords_drops_matching_messages_and_renders_regex_helper() {
    let mut rig = Rig::new();
    settings_model::put("plugins.BlockKeywords.blockedWords", json!("spoiler, leak"));
    settings_model::set("plugins.BlockKeywords.useRegex", false);
    settings_model::set("plugins.BlockKeywords.caseSensitive", false);
    rig.builtin("BlockKeywords");
    rig.after("READY", r#"{"user":{"id":"100"}}"#);

    let msg = |author: &str, content: &str| {
        json!({ "author": { "id": author }, "content": content, "embeds": [] }).to_string()
    };
    assert!(matches!(
        rig.before("MESSAGE_CREATE", &msg("200", "huge SPOILER here")),
        Some(Verdict::Drop)
    ));
    assert!(matches!(
        rig.before("MESSAGE_CREATE", &msg("200", "spoilers are fine")),
        Some(Verdict::Pass)
    ));
    assert!(matches!(
        rig.before("MESSAGE_CREATE", &msg("100", "spoiler")),
        Some(Verdict::Pass)
    ));
    let embed_msg =
        json!({ "author": { "id": "200" }, "content": "ok", "embeds": [{ "title": "fresh leak" }] }).to_string();
    assert!(matches!(rig.before("MESSAGE_CREATE", &embed_msg), Some(Verdict::Drop)));

    use crate::plugin_api::{extensions, message_accessories};
    for (id, author, hidden) in [(201, "200", true), (202, "100", false)] {
        let row = json!({ "channel_id": "10", "id": id.to_string(), "author": { "id": author }, "content": "spoiler" });
        crate::api::state::ingest("MESSAGE_CREATE", &row.to_string());
        let entries = extensions::visible_for_slot("message_accessory");
        message_accessories::resolve(10, id, entries, || None);
        rig.pump();
        assert_eq!(message_accessories::hides_message(10, id), hidden);
    }

    let ignore = "plugins.BlockKeywords.ignoreBlockedMessages";
    settings_model::set(ignore, false);
    rig.engine.handle(Task::Setting(ignore.to_owned()));
    for event in ["MESSAGE_CREATE", "MESSAGE_UPDATE"] {
        assert!(matches!(rig.before(event, &embed_msg), Some(Verdict::Pass)));
    }
    rig.load(
        "HoverWarning",
        r#"equicord.definePlugin({
        renderMessageAccessory: () => ({type:"content_warning",onClick:false})
    })"#,
    );
    for (id, content, click) in [(203, "spoiler", true), (204, "clean", false)] {
        let row = json!({"channel_id":"10","id":id.to_string(),"author":{"id":"200"},"content":content});
        crate::api::state::ingest("MESSAGE_CREATE", &row.to_string());
        let entries = extensions::visible_for_slot("message_accessory");
        message_accessories::resolve(10, id, entries, || None);
        rig.pump();
        assert!(!message_accessories::hides_message(10, id));
        assert_eq!(message_accessories::content_warning(10, id), Some(click));
    }
    settings_model::set(ignore, true);
    rig.disable("HoverWarning");
    settings_model::set("plugins.BlockKeywords.useRegex", true);
    rig.ui_action("BlockKeywords", "regexHelper", "test", Some("a spoiler"));
    let tree = rig.render_ui("BlockKeywords", "regexHelper").expect("regexHelper UI");
    assert_valid_ui_node(&tree, "BlockKeywords.regexHelper");
    assert!(tree.to_string().contains("Matched"), "{tree}");
    settings_model::set("plugins.BlockKeywords.useRegex", false);

    settings_model::put("plugins.BlockKeywords.blockedWords", json!(""));
    rig.disable("BlockKeywords");
    assert!(!message_accessories::hides_message(10, 201));
}

#[test]
fn no_blocked_messages_filters_blocked_ignored_replies_and_overrides() {
    let mut rig = Rig::new();
    settings_model::set("plugins.NoBlockedMessages.alsoHideIgnoredUsers", true);
    settings_model::set("plugins.NoBlockedMessages.hideBlockedUserReplies", true);
    settings_model::set("plugins.NoBlockedMessages.allowAutoModMessages", true);
    settings_model::set("plugins.NoBlockedMessages.defaultHideUsers", true);
    settings_model::put("plugins.NoBlockedMessages.overrideUsers", json!("300"));
    rig.builtin("NoBlockedMessages");
    rig.after(
        "READY",
        &json!({
            "relationships": [
                { "id": "200", "type": 2 },
                { "id": "201", "type": 0, "user_ignored": true },
                { "id": "300", "type": 2 }
            ]
        })
        .to_string(),
    );

    assert!(matches!(
        rig.before(
            "MESSAGE_CREATE",
            r#"{"id":"m1","author":{"id":"200"},"content":"blocked"}"#
        ),
        Some(Verdict::Drop)
    ));
    assert!(matches!(
        rig.before(
            "MESSAGE_CREATE",
            r#"{"id":"m2","author":{"id":"201"},"content":"ignored"}"#
        ),
        Some(Verdict::Drop)
    ));
    // Override user is kept (collapsed instead of hidden)
    assert!(matches!(
        rig.before(
            "MESSAGE_CREATE",
            r#"{"id":"m3","author":{"id":"300"},"content":"overridden"}"#
        ),
        Some(Verdict::Pass)
    ));
    // AutoMod message (type 24) bypasses filtering
    assert!(matches!(
        rig.before(
            "MESSAGE_CREATE",
            r#"{"id":"m4","type":24,"author":{"id":"200"},"content":"automod"}"#
        ),
        Some(Verdict::Pass)
    ));
    // Reply to blocked user is dropped when hideBlockedUserReplies is true
    assert!(matches!(
        rig.before(
            "MESSAGE_CREATE",
            r#"{"id":"m5","author":{"id":"400"},"content":"reply","referenced_message":{"author":{"id":"200"}}}"#
        ),
        Some(Verdict::Drop)
    ));

    use crate::plugin_api::{extensions, message_accessories};
    settings_model::set("plugins.BlockKeywords.enabled", true);
    settings_model::set("plugins.BlockKeywords.ignoreBlockedMessages", true);
    settings_model::put("plugins.BlockKeywords.blockedWords", json!("spoiler"));
    for (id, author, hidden) in [
        (301, "200", true),
        (302, "201", true),
        (303, "300", false),
        (304, "400", false),
    ] {
        let row = json!({"channel_id":"10", "id":id.to_string(), "author":{"id":author}, "content":"history"});
        crate::api::state::ingest("MESSAGE_CREATE", &row.to_string());
        let entries = extensions::visible_for_slot("message_accessory");
        message_accessories::resolve(10, id, entries, || None);
        rig.pump();
        assert_eq!(message_accessories::hides_message(10, id), hidden, "{author}");
    }
    let reply = json!({
        "id":"305","author":{"id":"400"},
        "referenced_message":{"author":{"id":"500"},"embeds":[{"title":"Spoiler"}]}
    })
    .to_string();
    assert!(matches!(rig.before("MESSAGE_CREATE", &reply), Some(Verdict::Drop)));
    settings_model::set("plugins.BlockKeywords.ignoreBlockedMessages", false);
    assert!(matches!(rig.before("MESSAGE_CREATE", &reply), Some(Verdict::Pass)));
    settings_model::set("plugins.BlockKeywords.enabled", false);
    settings_model::put("plugins.BlockKeywords.blockedWords", json!(""));
    settings_model::set("plugins.BlockKeywords.ignoreBlockedMessages", true);
    settings_model::put("plugins.NoBlockedMessages.overrideUsers", json!(""));
    settings_model::set("plugins.NoBlockedMessages.hideBlockedUserReplies", false);
    plugins::unregister("NoBlockedMessages");
}

#[test]
fn split_large_messages_keeps_emoji_whole_and_restores_failed_parts() {
    let mut rig = Rig::new();
    let plugin = "SplitLargeMessages";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name SplitLargeMessages\n"))
        .unwrap();
    settings_model::set("plugins.SplitLargeMessages.enabled", true);
    settings_model::put("plugins.SplitLargeMessages.splitMode", json!("characters"));
    rig.load(plugin,&["((equicord)=>{\n",code,r#"
        })({...equicord,
            stores:{...equicord.stores,activeChannelId:()=>"1",me:()=>({premium_type:0})},
            composer:{getDraft:()=>equicord.storage.get("restored")||"",insertText:text=>equicord.storage.set("restored",text)},
            native:{...equicord.native,copyToClipboard:text=>equicord.storage.set("copied",text)},
            RestAPI:{...equicord.RestAPI,post:async()=>{throw new Error("offline")}},
        });
    "#].concat());
    let prefix = "x".repeat(1999);
    let suffix = format!("🌿{}", "y".repeat(2090));
    assert_eq!(rig.send(&format!("{prefix}{suffix}")), prefix);
    rig.engine.fire_all_timers();
    rig.pump();
    assert_eq!(rig.storage(plugin)["restored"], suffix);
    let second = format!("{prefix}🌿another");
    assert_eq!(rig.send(&second), prefix);
    rig.engine.fire_all_timers();
    rig.pump();
    assert_eq!(rig.storage(plugin)["restored"], suffix);
    assert_eq!(rig.storage(plugin)["copied"], "🌿another");
    assert_eq!(rig.send(&format!("{prefix}z   ")), format!("{prefix}z"));
    rig.engine.fire_all_timers();
    rig.pump();
    assert_eq!(rig.storage(plugin)["copied"], "🌿another");
    settings_model::write_quiet("plugins.SplitLargeMessages.splitMode", None);
}

#[test]
fn split_large_messages_splits_on_boundaries_and_respects_slowmode() {
    let mut rig = Rig::new();
    let rest = rig.record_rest();
    settings_model::put("plugins.SplitLargeMessages.splitMode", json!("newlines"));
    settings_model::set("plugins.SplitLargeMessages.splitInSlowmode", false);
    rig.builtin("SplitLargeMessages");
    rig.after(
        "READY",
        &json!({
            "user": { "id": "100", "premium_type": 0 },
            "guilds": [{ "channels": [{ "id": "slow", "rate_limit_per_user": 10 }] }]
        })
        .to_string(),
    );

    // Short message passes unchanged and fires no REST calls
    assert_eq!(rig.send("hello"), "hello");
    assert!(rest.lock().unwrap().is_empty());

    // Oversized message splits on newline boundary: chunk 1 goes inline, chunk 2+ via RestAPI.post
    let part2 = "b".repeat(800);
    let long_msg = format!("{}\n{}", "a".repeat(1500), part2);
    let first_chunk = rig.send(&long_msg);
    assert_eq!(first_chunk.len(), 1501);
    assert!(first_chunk.ends_with('\n'));
    rig.engine.fire_all_timers();
    rig.pump();
    let calls = rest.lock().unwrap().clone();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["method"], "POST");
    assert_eq!(calls[0]["path"], "/channels/1/messages");
    assert_eq!(calls[0]["body"]["content"], part2);

    // Slowmode channel cancels when splitInSlowmode is false
    let slow_payload =
        json!({ "channelId": "slow", "content": "x".repeat(2500), "nonce": "9", "flags": 0 }).to_string();
    assert!(matches!(
        rig.before("equicord:send", &slow_payload),
        Some(Verdict::Drop)
    ));

    plugins::unregister("SplitLargeMessages");
}

#[test]
fn muted_server_badges_follow_voice_and_mute_changes() {
    use crate::api::state;
    use crate::plugin_api::extensions;

    let mut rig = Rig::new();
    state::reset();
    state::ingest(
        "READY",
        &json!({
            "user":{"id":"100"},
            "user_guild_settings":{"entries":[
                {"guild_id":"1","muted":true},
                {"guild_id":"2","muted":true,"mute_config":{"end_time":"2020-01-01T00:00:00Z"}}
            ]},
            "guilds":[
                {"id":"1","voice_states":[{"user_id":"11","channel_id":"111"},{"user_id":"12","channel_id":"111"}]},
                {"id":"2","voice_states":[{"user_id":"22","channel_id":"222"}]}
            ]
        })
        .to_string(),
    );
    state::ingest("USER_GUILD_SETTINGS_UPDATE", r#"{"guild_id":"1","flags":32}"#);
    rig.builtin("MutedServersActivityBadge");
    let badges = || {
        extensions::visible_for_slot("server_list")
            .into_iter()
            .filter(|entry| entry.owner == "MutedServersActivityBadge" && entry.meta["position"] == "guild")
            .map(|entry| entry.target)
            .collect::<Vec<_>>()
    };
    assert_eq!(badges(), ["1"]);
    rig.after(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"11","channel_id":null,"guild_id":"1"}"#,
    );
    assert_eq!(badges(), ["1"]);
    rig.after(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"12","channel_id":"222","guild_id":"2"}"#,
    );
    assert!(badges().is_empty());
    rig.after("USER_GUILD_SETTINGS_UPDATE", r#"{"guild_id":"2","muted":true}"#);
    assert_eq!(badges(), ["2"]);
    rig.after("USER_GUILD_SETTINGS_UPDATE", r#"{"guild_id":"2","muted":false}"#);
    assert!(badges().is_empty());
    rig.disable("MutedServersActivityBadge");
    state::reset();
}

#[test]
fn new_guild_settings_applies_once_per_joined_folder_member() {
    use crate::api::state;
    use crate::plugin_api::user_settings;
    let mut rig = Rig::new();
    let rest = rig.record_rest();
    state::reset();
    let ready = json!({
        "user":{"id":"123"},
        "guilds":[{"id":"9001","features":["COMMUNITY"]},{"id":"9002"},{"id":"9003"}],
        "user_guild_settings":[{"guild_id":"9001","flags":8224}],
        "user_settings":{"guild_folders":[{"id":42,"guild_ids":["9001","9002","9001","9004"]},{"guild_ids":["9003"]}]}
    });
    user_settings::ingest("READY", &ready);
    state::ingest("READY", &ready.to_string());
    let name = "NewGuildSettings";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name NewGuildSettings\n"))
        .unwrap();
    settings_model::set("plugins.NewGuildSettings.enabled", true);
    rig.load(
        name,
        &[
            "((setTimeout) => {\n",
            code,
            r#"
        })((fn, delay) => { equicord.storage.set("delay", delay); fn(); });
    "#,
        ]
        .concat(),
    );
    let action = "vc-newguildsettings-apply-folder";
    for guild in ["9003", "9001"] {
        let menu = json!({"navId":"guild-context","navIds":["guild-context"],"guildId":guild,"children":[[]]});
        let result = rig.before("equicord:context-menu-patch", &menu.to_string());
        assert_eq!(
            matches!(result, Some(Verdict::Replace(ref rows)) if rows.contains(action)),
            guild == "9001"
        );
    }
    rig.click(
        "context_menu",
        name,
        action,
        json!({"target":"guild-context","guildId":"9001"}),
    );
    rig.pump();
    let calls = rest.lock().unwrap().clone();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0]["path"], "/users/@me/guilds/9001/settings");
    assert_eq!(calls[0]["body"]["flags"], 16416);
    assert_eq!(calls[1]["path"], "/users/@me/guilds/9002/settings");
    assert_eq!(rig.storage(name)["delay"], 250);
    rig.disable(name);
    user_settings::ingest("READY", &json!({}));
    state::reset();
}

#[test]
fn new_guild_settings_ignores_existing_guilds_and_handles_new_join() {
    let mut rig = Rig::new();
    let rest = rig.record_rest();
    rig.builtin("NewGuildSettings");
    rig.after("READY", r#"{"user":{"id":"100"},"guilds":[{"id":"existing"}]}"#);
    // Existing guild from READY triggers NO REST calls
    rig.after("GUILD_CREATE", r#"{"id":"existing"}"#);
    assert!(rest.lock().unwrap().is_empty());

    // Newly joined community guild triggers PATCH /users/@me/guilds/<id>/settings with configured flags
    rig.after("GUILD_CREATE", r#"{"id":"brand-new","features":["COMMUNITY"]}"#);
    rig.after(
        "GUILD_JOIN_REQUEST_UPDATE",
        r#"{"guild_id":"approved-guild","status":"APPROVED","request":{"user_id":"100"}}"#,
    );
    rig.pump();

    let calls = rest.lock().unwrap().clone();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0]["method"], "PATCH");
    assert_eq!(calls[0]["path"], "/users/@me/guilds/brand-new/settings");
    assert_eq!(calls[0]["body"]["muted"], true);
    assert_eq!(calls[0]["body"]["mobile_push"], false);
    assert_eq!(calls[0]["body"]["suppress_everyone"], true);
    assert_eq!(calls[0]["body"]["suppress_roles"], true);
    assert_eq!(calls[0]["body"]["mute_scheduled_events"], true);
    assert_eq!(calls[0]["body"]["notify_highlights"], 1);
    assert_eq!(calls[0]["body"]["flags"], 1 << 14);
    assert_eq!(calls[1]["method"], "PATCH");
    assert_eq!(calls[1]["path"], "/users/@me/guilds/approved-guild/settings");

    plugins::unregister("NewGuildSettings");
}

#[test]
fn tone_indicators_render_cached_rows_and_refresh_custom_meanings() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    let plugin = "ToneIndicators";
    let custom = "plugins.ToneIndicators.customIndicators";
    settings_model::put(custom, json!("jk=Kidding; srs=Really"));
    rig.builtin(plugin);
    let row = rig.message_accessory(
        plugin,
        101,
        102,
        json!({"content":"Hi /SRS! /srs /jk. /g `/s` || /j || /s/foo/bar/"}),
    );
    assert_valid_ui_node(&row, plugin);
    let nodes = row["children"].as_array().unwrap();
    assert_eq!(nodes.len(), 3);
    assert_eq!(nodes[0]["text"], "/SRS");
    assert_eq!(nodes[0]["tooltip"], "Really");
    assert_eq!(nodes[1]["tooltip"], "Kidding");
    assert_eq!(nodes[2]["tooltip"], "Genuine");
    settings_model::put(custom, json!("jk=Just kidding"));
    rig.engine.handle(Task::Setting(custom.to_owned()));
    let edit = rig.message_accessory(plugin, 101, 102, json!({"content":"Edited /jk"}));
    assert_eq!(edit["children"][0]["tooltip"], "Just kidding");
    settings_model::remove(custom);
    crate::api::state::reset();
}

#[test]
fn toggle_video_bind_matches_right_modifiers_and_numpad_codes() {
    let mut rig = Rig::new();
    let plugin = "ToggleVideoBind";
    settings_model::set("plugins.ToggleVideoBind.enabled", true);
    let key = "plugins.ToggleVideoBind.keyBind";
    settings_model::put(key, json!("ShiftRight"));
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name ToggleVideoBind\n"))
        .unwrap();
    rig.load(
        plugin,
        &[
            "((equicord) => {\n",
            code,
            r#"
        })({...equicord,native:{...equicord.native,toggleSelfVideo() {
            equicord.storage.set("count",(equicord.storage.get("count") ?? 0) + 1);
        }}});
        "#,
        ]
        .concat(),
    );
    rig.after(
        "equicord:modifiers",
        r#"{"ctrl":true,"shift":true,"meta":false,"alt":false}"#,
    );
    assert_eq!(rig.storage(plugin)["count"], Value::Null);
    rig.after(
        "equicord:modifiers",
        r#"{"ctrl":true,"shift":false,"meta":false,"alt":false}"#,
    );
    rig.after(
        "equicord:modifiers",
        r#"{"ctrl":true,"shift":true,"meta":false,"alt":false,"right":{"shift":true}}"#,
    );
    assert_eq!(rig.storage(plugin)["count"], 1);
    settings_model::put(key, json!("Numpad7"));
    rig.engine.handle(Task::Setting(key.to_owned()));
    rig.after(
        "equicord:keydown",
        r#"{"key":"7","ctrl":true,"shift":true,"alt":false}"#,
    );
    assert_eq!(rig.storage(plugin)["count"], 1);
    rig.after(
        "equicord:keydown",
        r#"{"key":"7","code":"Numpad7","ctrl":true,"shift":true,"alt":false}"#,
    );
    assert_eq!(rig.storage(plugin)["count"], 2);
    settings_model::remove(key);
}

#[test]
fn toast_context_menu_acknowledges_only_the_clicked_unread_message() {
    use crate::api::state;
    use crate::plugin_api::notifications::{CARDS, card};
    use std::sync::atomic::Ordering;
    let mut rig = Rig::new();
    let calls = rig.record_rest();
    state::reset();
    let ready = r#"{"user":{"id":"100"},"private_channels":[{"id":"11","type":3,"name":"Friends","icon":"abc"}]}"#;
    state::ingest("READY", ready);
    rig.builtin("ToastNotifications");
    rig.after("READY", ready);
    CARDS.store(true, Ordering::Relaxed);
    for id in ["12", "13", "14"] {
        let msg = json!({"id":id,"channel_id":"11","author":{"id":"200","username":"T"},"content":"Hey <@300> ||secret|| <:smile:100>","mentions":[{"id":"300","username":"Bob"}]}).to_string();
        state::ingest("MESSAGE_CREATE", &msg);
        rig.after("MESSAGE_CREATE", &msg);
    }
    CARDS.store(false, Ordering::Relaxed);
    let cards = card::drain();
    assert_eq!(cards.len(), 3);
    assert_eq!(cards[0].title, "Friends");
    assert_eq!(cards[0].body, "T: Hey @Bob [spoiler] :smile:");
    let dismiss = |rig: &mut Rig, index: usize, right: bool| {
        rig.after(
            card::CLOSE_EVENT,
            &json!({"id":cards[index].id,"contextMenu":right}).to_string(),
        );
        rig.pump();
    };
    dismiss(&mut rig, 0, false);
    dismiss(&mut rig, 0, true);
    assert!(calls.lock().unwrap().is_empty());
    dismiss(&mut rig, 1, true);
    dismiss(&mut rig, 1, true);
    state::ingest(
        "READY",
        r#"{"user":{"id":"999"},"private_channels":[{"id":"11","type":3,"last_message_id":"14"}]}"#,
    );
    dismiss(&mut rig, 2, true);
    let requests = calls.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["path"], "/read-states/ack-bulk");
    assert_eq!(
        requests[0]["body"]["read_states"],
        json!([{"channel_id":"11","message_id":"13","read_state_type":0}])
    );
    state::reset();
}

#[test]
fn toast_notifications_read_both_guild_settings_formats() {
    use crate::plugin_api::notifications::{CARDS, card};
    use std::sync::atomic::Ordering;

    let mut rig = Rig::new();
    rig.builtin("ToastNotifications");
    CARDS.store(true, Ordering::Relaxed);
    for (guild, settings) in [
        ("a", json!([{"guild_id":"a","message_notifications":0}])),
        ("b", json!({"entries":[{"guild_id":"b","message_notifications":0}]})),
    ] {
        rig.after(
            "READY",
            &json!({"user":{"id":"848339671629299742"},"user_guild_settings":settings}).to_string(),
        );
        rig.after(
            "MESSAGE_CREATE",
            &json!({"guild_id":guild,"channel_id":guild,"author":{"id":"1","username":"nobody"},"content":guild})
                .to_string(),
        );
    }
    CARDS.store(false, Ordering::Relaxed);
    assert_eq!(
        card::drain().into_iter().map(|card| card.body).collect::<Vec<_>>(),
        ["a", "b"]
    );
}

#[test]
fn ping_notifications_bypass_status_and_toast_notifications_route_toasts() {
    static TOASTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut rig = Rig::new();
    TOASTS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    plugins::natives::register("showToast", |args| {
        TOASTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(args[0].as_str().ok_or("expected string")?.to_owned());
        Ok(Value::Null)
    });

    // PingNotifications
    rig.builtin("PingNotifications");
    rig.after(
        "READY",
        &json!({
            "user": { "id": "100" },
            "sessions": [{ "status": "online" }],
            "private_channels": [{ "id": "dm1", "type": 1, "recipients": [{ "id": "200" }] }],
            "guilds": [{ "id": "g1", "channels": [{ "id": "c1", "name": "general", "type": 0 }] }]
        })
        .to_string(),
    );
    rig.after(
        "MESSAGE_CREATE",
        &json!({
            "id": "m1",
            "channel_id": "c1",
            "guild_id": "g1",
            "author": { "id": "200", "username": "alice" },
            "content": "hey <@100>",
            "mentions": [{ "id": "100", "username": "me" }]
        })
        .to_string(),
    );
    for (channel, state) in [("c1", "SENDING"), ("unknown", "SENT")] {
        rig.after(
            "MESSAGE_CREATE",
            &json!({
                "channel_id": channel, "state": state, "author": {"id": "200"}, "mentions": [{"id": "100"}]
            })
            .to_string(),
        );
    }
    let pings = crate::plugin_api::notifications::log_entries();
    assert_eq!(pings.as_array().unwrap().len(), 1);
    assert_eq!(pings[0]["title"], "alice in general", "{pings}");
    assert_eq!(pings[0]["body"], "hey @me");
    plugins::unregister("PingNotifications");

    // BypassStatus (DND bypass for whitelisted user DM)
    crate::plugin_api::notifications::clear_log();
    TOASTS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    settings_model::put("plugins.BypassStatus.users", json!("200"));
    settings_model::put("plugins.BypassStatus.statusToUse", json!("dnd"));
    rig.builtin("BypassStatus");
    rig.after(
        "READY",
        &json!({
            "user": { "id": "100" },
            "sessions": [{ "status": "dnd" }],
            "private_channels": [{ "id": "dm1", "type": 1 }]
        })
        .to_string(),
    );
    rig.after(
        "MESSAGE_CREATE",
        &json!({
            "id": "m2",
            "channel_id": "dm1",
            "author": { "id": "200", "global_name": "Alice" },
            "content": "urgent",
            "flags": 0
        })
        .to_string(),
    );
    // Silent ping (flag 4096) must be respected
    rig.after(
        "MESSAGE_CREATE",
        &json!({
            "id": "m3",
            "channel_id": "dm1",
            "author": { "id": "200", "global_name": "Alice" },
            "content": "quiet",
            "flags": 4096
        })
        .to_string(),
    );
    let bypass_notifs = crate::plugin_api::notifications::log_entries();
    let bypass_arr = bypass_notifs.as_array().unwrap();
    assert_eq!(bypass_arr.len(), 1, "{bypass_notifs}");
    assert_eq!(bypass_arr[0]["title"], "Alice");
    assert_eq!(bypass_arr[0]["body"], "urgent");
    crate::plugin_api::notifications::clear_log();
    settings_model::put("plugins.BypassStatus.users", json!(""));
    plugins::unregister("BypassStatus");

    // ToastNotifications (DM + example button)
    crate::plugin_api::notifications::CARDS.store(true, std::sync::atomic::Ordering::Relaxed);
    rig.builtin("ToastNotifications");
    rig.after(
        "READY",
        r#"{"user":{"id":"100"},"private_channels":[{"id":"dm2","type":1}]}"#,
    );
    rig.after(
        "MESSAGE_CREATE",
        r#"{"id":"m4","channel_id":"dm2","author":{"id":"300","username":"bob"},"content":"hello"}"#,
    );
    rig.ui_action("ToastNotifications", "exampleButton", "example", None);
    crate::plugin_api::notifications::CARDS.store(false, std::sync::atomic::Ordering::Relaxed);
    let toasts: Vec<(String, String)> = crate::plugin_api::notifications::card::drain()
        .into_iter()
        .map(|card| (card.title, card.body))
        .collect();
    assert_eq!(
        toasts,
        [
            ("bob".to_owned(), "hello".to_owned()),
            (
                "Example Notification".to_owned(),
                "This is an example toast notification!".to_owned()
            )
        ]
    );
    assert_eq!(crate::plugin_api::notifications::log_entries(), json!([]));
    plugins::unregister("ToastNotifications");
}

#[test]
fn desktop_message_notifications_fall_back_to_cards_and_skip_muted_dms() {
    use crate::plugin_api::notifications::{CARDS, card};
    use std::sync::atomic::Ordering;

    let mut rig = Rig::new();
    settings_model::set("plugins.ToastNotifications.useDesktopSettings", true);
    settings_model::put("notifications.useNative", json!("always"));
    rig.builtin("ToastNotifications");
    rig.after("READY", r#"{"user":{"id":"848339671629299742"}}"#);
    CARDS.store(true, Ordering::Relaxed);
    let message = r#"{"channel_id":"dm","author":{"id":"1","username":"nobody"},"content":"hello"}"#;
    rig.after("MESSAGE_CREATE", message);
    rig.after(
        "USER_GUILD_SETTINGS_UPDATE",
        r#"{"guild_id":null,"channel_overrides":[{"channel_id":"dm","muted":true}]}"#,
    );
    rig.after("MESSAGE_CREATE", message);
    CARDS.store(false, Ordering::Relaxed);
    settings_model::remove("plugins.ToastNotifications.useDesktopSettings");
    settings_model::remove("notifications.useNative");
    let cards = card::drain();
    assert_eq!(cards.len(), 1);
    assert!(cards[0].toast.is_none());
    assert_eq!(cards[0].body, "hello");
}

#[test]
fn i_love_spam_preserves_high_flags_and_scrubs_cached_replies() {
    use crate::api::state;

    let mut rig = Rig::new();
    state::reset();
    rig.builtin("ILoveSpam");
    let flags = (1u64 << 36) | 8;
    let entry = json!({"user":{"id":"200","flags":flags | (1 << 20)}});
    let merged = json!({"merged_members":[[entry]], "merged_presences":{"friends":[entry],"guilds":[[entry]]}});
    for event in ["READY", "READY_SUPPLEMENTAL"] {
        let Some(Verdict::Replace(out)) = rig.before(event, &merged.to_string()) else {
            panic!("expected merged users in {event}");
        };
        let data: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(data["merged_members"][0][0]["user"]["flags"], flags);
        assert_eq!(data["merged_presences"]["friends"][0]["user"]["flags"], flags);
        assert_eq!(data["merged_presences"]["guilds"][0][0]["user"]["flags"], flags);
        assert!(matches!(rig.before(event, &out), Some(Verdict::Pass)));
    }
    let guild = json!({"members":[entry], "presences":[entry], "voice_states":[{"member":entry}]});
    let Some(Verdict::Replace(out)) = rig.before("GUILD_CREATE", &guild.to_string()) else {
        panic!("expected guild users");
    };
    let data: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(data["presences"][0]["user"]["flags"], flags);
    assert_eq!(data["voice_states"][0]["member"]["user"]["flags"], flags);
    for id in ["11", "12"] {
        state::ingest(
            "MESSAGE_CREATE",
            &json!({
                "id":"300", "channel_id":id, "content":"test",
                "author":{"id":"200","public_flags":flags | (1 << 20)},
                "referenced_message":{"author":{"id":"201","flags":1048577}},
                "mentions":[{"id":"202","public_flags":1048576}]
            })
            .to_string(),
        );
    }
    rig.after("equicord:messages-loaded", r#"{"channelId":"11"}"#);
    let message = state::query("message", "11", "300");
    assert_eq!(message["author"]["public_flags"], flags);
    assert_eq!(message["referenced_message"]["author"]["flags"], 1);
    assert_eq!(message["mentions"][0]["public_flags"], 0);
    assert_eq!(message["content"], "test");
    assert_eq!(
        state::query("message", "12", "300")["author"]["public_flags"],
        flags | (1 << 20)
    );
    state::reset();
}

#[test]
fn disable_cameras_keeps_our_video_and_screen_shares_in_call_snapshots() {
    let mut rig = Rig::new();
    rig.builtin("DisableCameras");
    let call = json!({
        "channel_id":"10",
        "voice_states":[
            {"user_id":"1","self_video":true},
            {"user_id":"2","self_video":true,"self_stream":true},
            {"self_video":true}
        ]
    });
    let mut expected = call.clone();
    expected["voice_states"][1]["self_video"] = json!(false);
    for (event, data, result) in [
        (
            "READY",
            json!({"user":{"id":"1"},"guilds":[call]}),
            json!({"user":{"id":"1"},"guilds":[expected]}),
        ),
        (
            "READY_SUPPLEMENTAL",
            json!({"calls":[call]}),
            json!({"calls":[expected]}),
        ),
        ("CALL_CREATE", call.clone(), expected.clone()),
        ("CALL_UPDATE", call.clone(), expected.clone()),
        ("GUILD_CREATE", call, expected),
    ] {
        let Some(Verdict::Replace(out)) = rig.before(event, &data.to_string()) else {
            panic!("missing camera rewrite for {event}");
        };
        assert_eq!(serde_json::from_str::<Value>(&out).unwrap(), result, "{event}");
    }
    for data in [
        r#"{"user_id":"1","self_video":true}"#,
        r#"{"user_id":"2","self_video":false}"#,
    ] {
        assert!(matches!(rig.before("VOICE_STATE_UPDATE", data), Some(Verdict::Pass)));
    }
}

#[test]
fn gateway_rewriters_ilovespam_disable_cameras_show_song_name_and_no_nitro_upsell() {
    let mut rig = Rig::new();
    rig.builtin("ILoveSpam");
    rig.builtin("DisableCameras");
    rig.builtin("ShowSongName");
    rig.builtin("NoNitroUpsell");

    // ILoveSpam clears 1 << 20 (1048576)
    let spam =
        json!({ "author": { "id": "2", "flags": 1048577, "public_flags": 1048576 }, "content": "hi" }).to_string();
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_CREATE", &spam) else {
        panic!("expected ILoveSpam rewrite");
    };
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["author"]["flags"], 1);
    assert_eq!(parsed["author"]["public_flags"], 0);

    // DisableCameras forces self_video = false for others
    let vs = json!({ "user_id": "2", "self_video": true }).to_string();
    let Some(Verdict::Replace(out)) = rig.before("VOICE_STATE_UPDATE", &vs) else {
        panic!("expected DisableCameras rewrite");
    };
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["self_video"], false);

    let pres = json!({
        "activities": [{ "type": 2, "name": "Spotify", "details": "Bohemian Rhapsody", "state": "Queen" }]
    })
    .to_string();
    assert!(!matches!(
        rig.before("PRESENCE_UPDATE", &pres),
        Some(Verdict::Replace(_))
    ));

    // NoNitroUpsell sets user.premium_type = 2 in READY
    let ready = json!({ "user": { "id": "100", "premium_type": 0 } }).to_string();
    let Some(Verdict::Replace(out)) = rig.before("READY", &ready) else {
        panic!("expected NoNitroUpsell rewrite");
    };
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["user"]["premium_type"], 2);

    for name in ["ILoveSpam", "DisableCameras", "ShowSongName", "NoNitroUpsell"] {
        plugins::unregister(name);
    }
}

#[test]
fn keyword_notify_matches_entries_injects_mention_and_manages_ui() {
    let mut rig = Rig::new();
    static JUMP: Mutex<Value> = Mutex::new(Value::Null);
    plugins::natives::register("openChannel", |args| {
        *JUMP.lock().unwrap() = args.clone();
        Ok(json!(true))
    });
    rig.builtin("KeywordNotify");
    rig.after("READY", r#"{"user":{"id":"100"}}"#);

    // Add entry via OptionType.COMPONENT UI actions
    rig.ui_action("KeywordNotify", "keywords", "add", None);
    rig.ui_action("KeywordNotify", "keywords", "regex:0", Some("phoenix"));
    rig.ui_action("KeywordNotify", "keywords", "ignoreCase:0", Some("true"));

    let msg = json!({
        "id": "k1",
        "channel_id": "c1",
        "author": { "id": "200", "username": "dev", "bot": false },
        "content": "Discord PHOENIX is fast",
        "mentions": []
    })
    .to_string();
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_CREATE", &msg) else {
        panic!("expected KeywordNotify mention injection");
    };
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["mentions"][0]["id"], "100");

    let tree = rig.render_ui("KeywordNotify", "keywords").expect("keywords UI");
    assert_valid_ui_node(&tree, "KeywordNotify.keywords");
    assert!(tree.to_string().contains("Recent Matches (1)"), "{tree}");
    rig.ui_action("KeywordNotify", "keywords", "jumpLog:k1", None);
    assert_eq!(*JUMP.lock().unwrap(), json!(["c1", null, "k1"]));

    for day in (1..=10).rev() {
        let message = json!({
            "id": format!("m{day}"),
            "channel_id": "c1",
            "author": {"id":"200","username":"dev"},
            "timestamp": format!("2024-01-{day:02}T10:00:00Z"),
            "embeds": [{"fields":[{"name":"build","value":format!("Phoenix build {day:02}")}]}]
        });
        rig.before("MESSAGE_CREATE", &message.to_string());
    }
    let recent = rig.render_ui("KeywordNotify", "keywords").unwrap();
    assert_valid_ui_node(&recent, "KeywordNotify.keywords");
    assert!(recent["children"].as_array().unwrap().iter().any(|card| {
        let preview = &card["children"][1];
        preview["type"] == "markdown" && preview["text"] == "Phoenix build 10"
    }));
    assert!(!recent.to_string().contains("Phoenix build 01"));
    rig.ui_action("KeywordNotify", "keywords", "older", None);
    let older = rig.render_ui("KeywordNotify", "keywords").unwrap().to_string();
    assert!(older.contains("Phoenix build 01"));
    assert!(!older.contains("Phoenix build 10"));
    rig.ui_action("KeywordNotify", "keywords", "deleteLog:m1", None);
    let remaining = rig.render_ui("KeywordNotify", "keywords").unwrap().to_string();
    assert!(remaining.contains("Phoenix build 10"));
    assert!(!remaining.contains("kw-older"));

    rig.ui_action("KeywordNotify", "keywords", "clearLog", None);
    let cleared = rig.render_ui("KeywordNotify", "keywords").expect("cleared UI");
    assert!(!cleared.to_string().contains("Recent Matches"), "{cleared}");

    plugins::unregister("KeywordNotify");
}

#[test]
fn message_logger_clears_only_the_selected_dm() {
    use crate::api::state;
    let mut rig = Rig::new();
    rig.builtin("MessageLogger");
    rig.after("READY", r#"{"user":{"id":"100"}}"#);
    state::ingest("CHANNEL_CREATE", r#"{"id":"10","type":1,"recipient_ids":["200"]}"#);
    state::ingest("CHANNEL_CREATE", r#"{"id":"11","type":0,"guild_id":"20"}"#);
    for (id, channel, author) in [(51, 10, 200), (52, 10, 100), (53, 11, 200)] {
        let msg = json!({"id":id.to_string(),"channel_id":channel.to_string(),"author":{"id":author.to_string()},"content":"old"});
        rig.before("MESSAGE_CREATE", &msg.to_string());
        let edit = json!({"id":id.to_string(),"channel_id":channel.to_string(),"content":"new"});
        rig.before("MESSAGE_UPDATE", &edit.to_string());
        assert!(state::message_override(id).is_some_and(|row| row.has_history));
    }
    rig.click(
        "context_menu",
        "MessageLogger",
        "vc-ml-clear-user",
        json!({"target":"user-context","userId":"200"}),
    );
    assert!(state::message_override(51).is_none_or(|row| !row.has_history));
    assert!(state::message_override(52).is_none_or(|row| !row.has_history));
    assert!(state::message_override(53).is_some_and(|row| row.has_history));
    state::reset();
}

#[test]
fn message_logger_keeps_deletes_records_inline_edits_and_normalizes_nonces() {
    let mut rig = Rig::new();
    settings_model::set("plugins.MessageLogger.logDeletes", true);
    settings_model::set("plugins.MessageLogger.logEdits", true);
    settings_model::set("plugins.MessageLogger.inlineEdits", true);
    settings_model::set("plugins.MessageLogger.showEditDiffs", true);
    settings_model::set("plugins.MessageLogger.ignoreBots", true);
    settings_model::set("plugins.MessageLogger.ignoreSelf", false);
    rig.builtin("MessageLogger");
    rig.after("READY", r#"{"user":{"id":"100"}}"#);

    let msg_id_u64: u64 = 111_111_111_111_111_111;
    let msg_id = msg_id_u64.to_string();
    let self_msg_id_u64: u64 = 222_222_222_222_222_222;
    let self_msg_id = self_msg_id_u64.to_string();

    // Cache normal message and self message
    let m1 = json!({
        "id": msg_id,
        "channel_id": "1001",
        "author": { "id": "200", "bot": false },
        "content": "the last word in this sentence will be",
        "nonce": "n1",
        "attachments": [{ "id": "att1", "filename": "pic.png" }]
    })
    .to_string();
    let _ = rig.before("MESSAGE_CREATE", &m1);

    let m_self = json!({
        "id": self_msg_id,
        "channel_id": "1001",
        "author": { "id": "100", "bot": false },
        "content": "my own message"
    })
    .to_string();
    let _ = rig.before("MESSAGE_CREATE", &m_self);

    // Duplicate nonce from another user gets stripped to prevent replacement bypass
    let dup = json!({
        "id": "333333333333333333",
        "channel_id": "1001",
        "author": { "id": "200", "bot": false },
        "content": "",
        "nonce": "n1"
    })
    .to_string();
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_CREATE", &dup) else {
        panic!("expected nonce normalization");
    };
    assert!(serde_json::from_str::<Value>(&out).unwrap().get("nonce").is_none());

    // Edit preserves deleted attachment AND records native GPUI colored diff segments without mutating markdown content
    let edit = json!({
        "id": msg_id,
        "channel_id": "1001",
        "content": "the last word in this sentence will be added",
        "attachments": []
    })
    .to_string();
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_UPDATE", &edit) else {
        panic!("expected deleted attachment retention");
    };
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["content"], "the last word in this sentence will be added");
    assert_eq!(parsed["attachments"][0]["id"], "att1");
    let ov = crate::api::state::message_override(msg_id_u64).expect("native MessageLogger edit override");
    assert_eq!(ov.edit_lines.len(), 1);
    assert!(
        ov.edit_lines[0]
            .segments
            .iter()
            .any(|s| s.kind == "added" && s.text.contains("added")),
        "expected green added segment, got {:?}",
        ov.edit_lines[0].segments
    );

    let key = "plugins.MessageLogger.inlineEdits";
    settings_model::set(key, false);
    rig.engine.handle(Task::Setting(key.to_owned()));
    let ov = crate::api::state::message_override(msg_id_u64).unwrap();
    assert_eq!(ov.edit_lines.len(), 1);
    assert!(ov.edit_lines[0].segments.is_empty());
    assert_eq!(ov.edit_lines[0].suffix, "(edited)");
    settings_model::set(key, true);
    rig.engine.handle(Task::Setting(key.to_owned()));
    assert!(
        !crate::api::state::message_override(msg_id_u64).unwrap().edit_lines[0]
            .segments
            .is_empty()
    );

    // Delete of m1 is dropped so message stays visible and turns red natively
    assert!(matches!(
        rig.before(
            "MESSAGE_DELETE",
            &json!({ "id": msg_id, "channel_id": "1001" }).to_string()
        ),
        Some(Verdict::Drop)
    ));
    let del_ov = crate::api::state::message_override(msg_id_u64).expect("deleted override");
    assert!(del_ov.deleted);
    assert_eq!(del_ov.delete_style, "text");
    assert!(!del_ov.highlight_hidden);

    // Local self-delete (Phoenix's Client::delete_message_locally) is also dropped when ignoreSelf is false
    assert!(matches!(
        rig.before(
            "equicord:local-message-delete",
            &json!({ "id": self_msg_id, "channelId": "1001" }).to_string()
        ),
        Some(Verdict::Drop)
    ));
    let self_ov = crate::api::state::message_override(self_msg_id_u64).expect("self deleted override");
    assert!(self_ov.deleted);

    // Bot message delete is NOT logged (ignored)
    let bot_msg = json!({ "id": "444444444444444444", "channel_id": "1001", "author": { "id": "999", "bot": true }, "content": "beep" }).to_string();
    let _ = rig.before("MESSAGE_CREATE", &bot_msg);
    assert!(matches!(
        rig.before("MESSAGE_DELETE", r#"{"id":"444444444444444444","channel_id":"1001"}"#),
        Some(Verdict::Pass)
    ));

    // Bulk delete strips m1 and lets a cached bot message delete through
    let bot_msg2 = json!({ "id": "555555555555555555", "channel_id": "1001", "author": { "id": "999", "bot": true }, "content": "boop" }).to_string();
    let _ = rig.before("MESSAGE_CREATE", &bot_msg2);
    let bulk = json!({ "ids": [msg_id, "555555555555555555"], "channel_id": "1001" }).to_string();
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_DELETE_BULK", &bulk) else {
        panic!("expected selective bulk delete");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap()["ids"],
        json!(["555555555555555555"])
    );

    plugins::unregister("MessageLogger");
}

#[test]
fn sticker_paste_previews_and_removes_only_the_selected_channels_sticker() {
    let mut rig = Rig::new();
    rig.builtin("StickerPaste");
    let select =
        |rig: &mut Rig, channel: &str| rig.after("equicord:channel-select", &json!({"channelId":channel}).to_string());
    let preview = || {
        crate::plugin_api::extensions::visible_for_slot("chat_button")
            .iter()
            .any(|e| e.id == "staged-sticker")
    };
    let pick = r#"{"method":"POST","url":"/channels/1/messages","body":{"sticker_ids":["77"]}}"#;
    let event = "equicord:rest-before";
    select(&mut rig, "1");
    assert!(matches!(rig.before(event, pick), Some(Verdict::Drop)));
    assert!(preview());
    select(&mut rig, "2");
    assert!(!preview());
    select(&mut rig, "1");
    assert!(preview());
    rig.click(
        "chat_button",
        "StickerPaste",
        "staged-sticker",
        json!({"channelId":"1"}),
    );
    assert!(!preview());
    assert!(matches!(rig.before(event, pick), Some(Verdict::Drop)));
    let Some(Verdict::Replace(msg)) = rig.before(
        event,
        r#"{"method":"POST","url":"/channels/1/messages","body":{"content":"test"}}"#,
    ) else {
        panic!("missing sticker")
    };
    assert_eq!(
        serde_json::from_str::<Value>(&msg).unwrap()["body"]["sticker_ids"],
        json!(["77"])
    );
    assert!(!preview());
}

#[test]
fn sticker_blocker_targets_the_selected_sticker_and_restores_history() {
    use crate::api::state;
    let mut rig = Rig::new();
    state::reset();
    let plugin = "StickerBlocker";
    settings_model::put("plugins.StickerBlocker.blockedStickers", json!("777"));
    rig.builtin(plugin);
    let msg = json!({"id":"55","channel_id":"22","sticker_items":[{"id":"777","name":"First"},{"id":"888","name":"Second"},{"id":"999","format_type":3}]});
    state::ingest("MESSAGE_CREATE", &msg.to_string());
    rig.after("equicord:messages-loaded", r#"{"channelId":"22"}"#);
    let visible = || {
        state::query("message", "22", "55")["sticker_items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(visible(), ["888", "999"]);
    for (id, label) in [("888", "Block Sticker"), ("777", "Unblock Sticker")] {
        let menu = json!({"navId":"message","navIds":["message"],"channelId":"22","messageId":"55","stickerId":id,"children":[]});
        let Some(Verdict::Replace(rows)) = rig.before("equicord:context-menu-patch", &menu.to_string()) else {
            panic!("missing sticker menu")
        };
        assert!(rows.contains(label), "{rows}");
        rig.click(
            "context_menu",
            plugin,
            "add-sticker-block",
            json!({"target":"message","channelId":"22","messageId":"55"}),
        );
    }
    assert_eq!(visible(), ["999", "777"]);
    rig.disable(plugin);
    assert_eq!(visible(), ["999", "777", "888"]);
    settings_model::put("plugins.StickerBlocker.blockedStickers", json!(""));
    state::reset();
}

#[test]
fn message_burst_keeps_queued_text_when_an_earlier_edit_arrives() {
    let mut rig = Rig::new();
    let plugin = "MessageBurst";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name MessageBurst\n"))
        .unwrap();
    settings_model::set("plugins.MessageBurst.enabled", true);
    settings_model::set("plugins.MessageBurst.useSpace", true);
    rig.load(
        plugin,
        &[
            r#"
            const requests = [], edits = [];
            equicord.gateway.on("test:finish", ({fail}) => {
                const {resolve, reject} = requests.shift();
                if (fail) reject(new Error("failed"));
                else resolve({});
            });
            ((equicord) => {
            "#,
            code,
            r#"
            })({...equicord,
                native: {...equicord.native, showToast(text) { equicord.storage.set("toast", text); }},
                RestAPI: {patch({body}) {
                    edits.push(body.content);
                    equicord.storage.set("edits", edits);
                    return new Promise((resolve, reject) => requests.push({resolve, reject}));
                }}
            });
            "#,
        ]
        .concat(),
    );
    rig.pump();
    rig.after("READY", r#"{"user":{"id":"100"}}"#);
    rig.after(
        "MESSAGE_CREATE",
        r#"{"id":"10","channel_id":"1","author":{"id":"100"},"content":"one"}"#,
    );
    for part in ["two", "three", "four"] {
        if part == "four" {
            rig.after("MESSAGE_UPDATE", r#"{"id":"10","channel_id":"1","content":"one two"}"#);
        }
        let message = json!({"channelId":"1","content":part}).to_string();
        assert!(matches!(rig.before("equicord:send", &message), Some(Verdict::Drop)));
        rig.pump();
    }
    assert_eq!(rig.storage(plugin)["edits"], json!(["one two"]));
    rig.after("test:finish", "{}");
    rig.pump();
    assert_eq!(rig.storage(plugin)["edits"], json!(["one two", "one two three four"]));
    rig.after("test:finish", r#"{"fail":true}"#);
    rig.pump();
    assert_eq!(rig.storage(plugin)["toast"], "Could not merge the messages.");
    for part in ["five", "six"] {
        let message = json!({"channelId":"1","content":part}).to_string();
        assert!(matches!(rig.before("equicord:send", &message), Some(Verdict::Drop)));
    }
    rig.after("READY", r#"{"user":{"id":"200"}}"#);
    rig.after("test:finish", "{}");
    rig.pump();
    assert_eq!(
        rig.storage(plugin)["edits"],
        json!(["one two", "one two three four", "one two five"])
    );
}

#[test]
fn sticker_blocker_at_someone_sed_enhanced_and_message_burst() {
    let mut rig = Rig::new();

    // StickerBlocker
    settings_model::put("plugins.StickerBlocker.blockedStickers", json!("777"));
    settings_model::set("plugins.StickerBlocker.showMessage", true);
    rig.builtin("StickerBlocker");
    let st = json!({
        "id": "m_sticker",
        "channel_id": "c1",
        "content": "",
        "sticker_items": [{ "id": "777", "name": "Annoying" }, { "id": "888", "name": "Ok" }]
    })
    .to_string();
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_CREATE", &st) else {
        panic!("expected StickerBlocker rewrite");
    };
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["sticker_items"].as_array().unwrap().len(), 1);
    assert_eq!(parsed["sticker_items"][0]["id"], "888");
    assert_eq!(parsed["content"], "");
    let accessories = crate::plugin_api::extensions::list(None, None).to_string();
    assert!(accessories.contains("Blocked Sticker. ID: 777, NAME: Annoying"));
    settings_model::put("plugins.StickerBlocker.blockedStickers", json!(""));
    settings_model::set("plugins.StickerBlocker.showMessage", false);
    plugins::unregister("StickerBlocker");

    // AtSomeone
    rig.builtin("AtSomeone");
    rig.after(
        "READY",
        r#"{"user":{"id":"100"},"private_channels":[{"id":"1","type":1,"recipients":[{"id":"555"}]}]}"#,
    );
    assert_eq!(rig.send("hello @someone!"), "hello <@555>!");
    plugins::unregister("AtSomeone");

    // SedEnhanced (assert exact PATCH and DELETE REST payloads)
    let rest = rig.record_rest();
    rig.builtin("SedEnhanced");
    rig.after("READY", r#"{"user":{"id":"100"}}"#);
    rig.after(
        "MESSAGE_CREATE",
        r#"{"id":"own1","channel_id":"1","author":{"id":"100"},"content":"hello wrld","attachments":[]}"#,
    );
    let sed_msg = json!({ "channelId": "1", "content": "s/wrld/world/", "nonce": "1", "flags": 0 }).to_string();
    assert!(matches!(rig.before("equicord:send", &sed_msg), Some(Verdict::Drop)));
    rig.pump();
    let del_msg = json!({ "channelId": "1", "content": "s/hello world//", "nonce": "2", "flags": 0 }).to_string();
    assert!(matches!(rig.before("equicord:send", &del_msg), Some(Verdict::Drop)));
    rig.pump();
    {
        let calls = rest.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0]["method"], "PATCH");
        assert_eq!(calls[0]["path"], "/channels/1/messages/own1");
        assert_eq!(calls[0]["body"]["content"], "hello world");
        assert_eq!(calls[1]["method"], "DELETE");
        assert_eq!(calls[1]["path"], "/channels/1/messages/own1");
    }
    rig.after(
        "MESSAGE_CREATE",
        r#"{"id":"39","channel_id":"1","author":{"id":"100"},"content":"old"}"#,
    );
    for (id, author) in [("40", "100"), ("41", "200")] {
        crate::api::state::ingest(
            "MESSAGE_CREATE",
            &json!({"id": id, "channel_id": "1", "author": {"id": author}, "content": "old"}).to_string(),
        );
        let reply = json!({"channelId": "1", "content": "s/old/new/", "messageReference": {"channel_id": "1", "message_id": id}});
        assert!(matches!(
            rig.before("equicord:send", &reply.to_string()),
            Some(Verdict::Drop)
        ));
        rig.pump();
    }
    for reference in [json!({"channel_id":"1"}), json!({"channel_id":"2","message_id":"40"})] {
        let reply = json!({"channelId":"1","content":"s/old/new/","messageReference":reference});
        assert!(matches!(
            rig.before("equicord:send", &reply.to_string()),
            Some(Verdict::Drop)
        ));
    }
    rig.after("READY", r#"{"user":{"id":"200"}}"#);
    assert!(matches!(
        rig.before("equicord:send", r#"{"channelId":"1","content":"s/old/new/"}"#),
        Some(Verdict::Drop)
    ));
    rig.pump();
    {
        let calls = rest.lock().unwrap();
        assert!(calls.iter().all(|call| call["path"] != "/channels/1/messages/39"));
        assert_eq!(calls[2]["path"], "/channels/1/messages/40");
        assert_eq!(calls[2]["body"]["content"], "new");
    }
    assert_eq!(rig.send("normal text"), "normal text");
    plugins::unregister("SedEnhanced");

    // MessageBurst (assert exact PATCH merge payload)
    rest.lock().unwrap().clear();
    settings_model::put("plugins.MessageBurst.timePeriod", json!(10));
    settings_model::set("plugins.MessageBurst.useSpace", false);
    rig.builtin("MessageBurst");
    rig.after("READY", r#"{"user":{"id":"100"}}"#);
    rig.after(
        "MESSAGE_CREATE",
        r#"{"id":"own2","channel_id":"1","author":{"id":"100"},"content":"part one","attachments":[]}"#,
    );
    for mut message in [
        json!({"messageReference":{"channel_id":"1","message_id":"parent"}}),
        json!({"uploads":[{"id":"0","filename":"file.txt"}]}),
        json!({"attachments":[{"id":"0","filename":"file.txt"}]}),
        json!({"stickerIds":["123"]}),
        json!({"tts":true}),
    ] {
        message["channelId"] = json!("1");
        message["content"] = json!("keep separate");
        assert!(!matches!(
            rig.before("equicord:send", &message.to_string()),
            Some(Verdict::Drop)
        ));
    }
    rig.pump();
    assert!(rest.lock().unwrap().is_empty());
    let burst_msg = json!({ "channelId": "1", "content": "part two", "nonce": "2", "flags": 0 }).to_string();
    assert!(matches!(rig.before("equicord:send", &burst_msg), Some(Verdict::Drop)));
    rig.pump();
    {
        let calls = rest.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["method"], "PATCH");
        assert_eq!(calls[0]["path"], "/channels/1/messages/own2");
        assert_eq!(calls[0]["body"]["content"], "part one\npart two");
    }
    // Message from someone else breaks burst
    rig.after(
        "MESSAGE_CREATE",
        r#"{"id":"other1","channel_id":"1","author":{"id":"200"},"content":"hi","attachments":[]}"#,
    );
    assert_eq!(rig.send("fresh message"), "fresh message");
    plugins::unregister("MessageBurst");
}

#[test]
fn gateway_before_ready_stays_under_budget_with_all_plugins_enabled() {
    let mut rig = Rig::new();
    let _rest = rig.record_rest();
    let mut names = Vec::new();
    for (_, code) in BUILTIN {
        let source = parse(code, false).unwrap();
        let name = source.name.clone();
        settings_model::set(&format!("plugins.{name}.enabled"), true);
        rig.engine.load(source);
        names.push(name);
    }

    // Build a realistic ~1 MB READY payload (80 guilds, channels, members, presences, voice states, users).
    let users: Vec<Value> = (0..1000)
        .map(|i| json!({ "id": format!("u{i}"), "username": format!("user_{i}_longname"), "avatar": "a1b2c3d4e5f6a1b2c3d4e5f6", "flags": if i == 0 { 1 << 20 } else { 0 } }))
        .collect();
    let guilds: Vec<Value> = (0..80)
        .map(|g| {
            let channels: Vec<Value> = (0..40)
                .map(|c| json!({ "id": format!("c{g}_{c}"), "name": format!("general-discussion-channel-{c}"), "topic": "Channel topic text for realistic READY payload size", "type": 0, "rate_limit_per_user": 0 }))
                .collect();
            let members: Vec<Value> = (0..25)
                .map(|m| json!({ "user": { "id": format!("m{g}_{m}"), "username": format!("member_{m}") }, "roles": ["111111111111111111"] }))
                .collect();
            let presences: Vec<Value> = (0..10)
                .map(|p| {
                    if g == 0 && p == 0 {
                        json!({ "user": { "id": "m0_0" }, "activities": [{ "type": 2, "name": "Spotify", "details": "Track Title", "state": "Artist" }] })
                    } else {
                        json!({ "user": { "id": format!("m{g}_{p}") }, "activities": [] })
                    }
                })
                .collect();
            let voice_states = if g == 0 {
                json!([{ "user_id": "m0_0", "self_video": true }])
            } else {
                json!([])
            };
            json!({ "id": format!("g{g}"), "name": format!("Server Number {g}"), "channels": channels, "members": members, "presences": presences, "voice_states": voice_states })
        })
        .collect();
    let huge_ready = json!({
        "user": { "id": "100", "username": "me", "premium_type": 0 },
        "users": users,
        "guilds": guilds,
        "private_channels": [],
        "relationships": []
    })
    .to_string();

    let started = Instant::now();
    let verdict = rig.before("READY", &huge_ready);
    let elapsed = started.elapsed();
    eprintln!(
        "READY benchmark: payload={} KB, plugins={}, elapsed={} ms",
        huge_ready.len() / 1024,
        names.len(),
        elapsed.as_millis()
    );

    let Some(Verdict::Replace(out)) = verdict else {
        panic!("expected rewritten READY payload, elapsed={elapsed:?}");
    };
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["user"]["premium_type"], 2);
    assert_eq!(parsed["users"][0]["flags"], 0);
    assert_eq!(parsed["guilds"][0]["voice_states"][0]["self_video"], false);
    assert_eq!(parsed["guilds"][0]["presences"][0]["activities"][0]["state"], "Artist");

    // Guard against hitting the 100ms BEFORE_LIMIT in release builds (debug builds are slower, so warn if > 80ms).
    let log = std::fs::read_to_string(rig.home.join("equicord.log")).unwrap_or_default();
    assert!(
        !log.contains("took too long"),
        "plugin timed out on large READY:\n{log}"
    );

    rig.loaded = names;
}

#[test]
fn on_before_rest_request_hooks_mutate_and_cancel_requests() {
    let mut rig = Rig::new();
    rig.load(
        "TestRestHook",
        r#"equicord.definePlugin({
            onBeforeRestRequest(req) {
                if (req.url === "/channels/1/blocked") return { cancel: true };
                if (req.method === "POST" && req.url === "/channels/1/messages" && req.body) {
                    req.body.flags = (req.body.flags || 0) | 4096;
                }
            }
        })"#,
    );

    assert!(crate::api::gateway::has_before("equicord:rest-before"));

    let blocked = json!({ "method": "POST", "url": "/channels/1/blocked", "body": { "x": 1 } }).to_string();
    assert!(matches!(
        rig.before("equicord:rest-before", &blocked),
        Some(Verdict::Drop)
    ));

    let post = json!({ "method": "POST", "url": "/channels/1/messages", "body": { "content": "hi" } }).to_string();
    let Some(Verdict::Replace(out)) = rig.before("equicord:rest-before", &post) else {
        panic!("expected mutated REST request");
    };
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["body"]["flags"], 4096);
    assert_eq!(parsed["body"]["content"], "hi");

    // Disabling removes the hook cleanly
    settings_model::set("plugins.TestRestHook.enabled", false);
    rig.engine
        .handle(Task::Setting("plugins.TestRestHook.enabled".to_owned()));
    assert!(!crate::api::gateway::has_before("equicord:rest-before"));
}

#[test]
fn no_reply_mention_and_invite_defaults_mutate_rest_requests() {
    let mut rig = Rig::new();

    // NoReplyMention
    settings_model::put("plugins.NoReplyMention.userList", json!("200"));
    settings_model::put("plugins.NoReplyMention.roleList", json!("900"));
    settings_model::put("plugins.NoReplyMention.shouldPingListed", json!(true));
    rig.builtin("NoReplyMention");
    rig.after(
        "READY",
        &json!({
            "guilds": [{ "id": "g1", "members": [{ "user": { "id": "300" }, "roles": ["900"] }] }],
            "merged_members": [[{ "user_id": "500", "roles": ["900"] }]]
        })
        .to_string(),
    );
    rig.after("MESSAGE_CREATE", r#"{"id":"m1","guild_id":"g1","author":{"id":"200"}}"#);
    rig.after("MESSAGE_CREATE", r#"{"id":"m2","guild_id":"g1","author":{"id":"300"}}"#);
    rig.after("MESSAGE_CREATE", r#"{"id":"m3","guild_id":"g1","author":{"id":"400"}}"#);

    let reply_to = |rig: &mut Rig, msg_id: &str| -> Value {
        let req = json!({
            "method": "POST",
            "url": "/channels/10/messages",
            "body": { "content": "yo", "message_reference": { "message_id": msg_id } }
        })
        .to_string();
        let Some(Verdict::Replace(out)) = rig.before("equicord:rest-before", &req) else {
            panic!("expected NoReplyMention to set allowed_mentions for {msg_id}");
        };
        serde_json::from_str(&out).unwrap()
    };

    // Listed user (200) -> pinged; listed role (300) -> pinged; unlisted (400) -> NOT pinged
    assert_eq!(
        reply_to(&mut rig, "m1")["body"]["allowed_mentions"]["replied_user"],
        true
    );
    assert_eq!(
        reply_to(&mut rig, "m2")["body"]["allowed_mentions"]["replied_user"],
        true
    );
    assert_eq!(
        reply_to(&mut rig, "m3")["body"]["allowed_mentions"]["replied_user"],
        false
    );

    rig.after("MESSAGE_CREATE", r#"{"id":"m4","guild_id":"g1","author":{"id":"500"}}"#);
    assert_eq!(
        reply_to(&mut rig, "m4")["body"]["allowed_mentions"]["replied_user"],
        true
    );
    rig.after("MESSAGE_UPDATE", r#"{"id":"m4","member":{"roles":[]}}"#);
    assert_eq!(
        reply_to(&mut rig, "m4")["body"]["allowed_mentions"]["replied_user"],
        false
    );
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        r#"{"channel_id":"10","id":"m5","guild_id":"g1","author":{"id":"600"},"member":{"roles":["900"]}}"#,
    );
    assert_eq!(
        reply_to(&mut rig, "m5")["body"]["allowed_mentions"]["replied_user"],
        true
    );
    rig.after("GUILD_MEMBER_REMOVE", r#"{"guild_id":"g1","user":{"id":"600"}}"#);
    assert_eq!(
        reply_to(&mut rig, "m5")["body"]["allowed_mentions"]["replied_user"],
        false
    );

    // Flip mode to "Do not ping listed"
    settings_model::put("plugins.NoReplyMention.shouldPingListed", json!(false));
    assert_eq!(
        reply_to(&mut rig, "m1")["body"]["allowed_mentions"]["replied_user"],
        false
    );
    assert_eq!(
        reply_to(&mut rig, "m3")["body"]["allowed_mentions"]["replied_user"],
        true
    );

    settings_model::put(
        "plugins.NoReplyMention.userList",
        json!("1234567890123445,1234567890123445"),
    );
    settings_model::put(
        "plugins.NoReplyMention.roleList",
        json!("1234567890123445,1234567890123445"),
    );
    settings_model::put("plugins.NoReplyMention.shouldPingListed", json!(true));
    plugins::unregister("NoReplyMention");

    // InviteDefaults
    settings_model::put("plugins.InviteDefaults.inviteDuration", json!(3600));
    settings_model::put("plugins.InviteDefaults.maxUses", json!(5));
    settings_model::set("plugins.InviteDefaults.temporaryMembership", true);
    rig.builtin("InviteDefaults");

    let inv_req = json!({
        "method": "POST",
        "url": "/channels/10/invites",
        "body": { "max_age": 604800, "max_uses": 0, "temporary": false }
    })
    .to_string();
    let Some(Verdict::Replace(out)) = rig.before("equicord:rest-before", &inv_req) else {
        panic!("expected InviteDefaults rewrite");
    };
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["body"]["max_age"], 3600);
    assert_eq!(parsed["body"]["max_uses"], 5);
    assert_eq!(parsed["body"]["temporary"], true);

    for body in [
        json!({"max_age":0,"max_uses":1,"temporary":false}),
        json!({"target_type":2,"target_application_id":"123"}),
        json!({"target_application_id":"123"}),
        json!({"guild_scheduled_event_id":"44"}),
        json!({"flags":1,"max_age":604800,"max_uses":0,"temporary":false}),
    ] {
        let request = json!({"method":"POST","url":"/channels/10/invites","body":body});
        match rig.before("equicord:rest-before", &request.to_string()) {
            Some(Verdict::Pass) => {}
            Some(Verdict::Replace(out)) => assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["body"], body),
            _ => panic!("invite should pass"),
        }
    }
    let request = json!({"method":"POST","url":"/channels/10/invites","body":{"max_age":0}});
    let Some(Verdict::Replace(out)) = rig.before("equicord:rest-before", &request.to_string()) else {
        panic!("missing invite defaults");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap()["body"],
        json!({"max_age":0,"max_uses":5,"temporary":true})
    );

    settings_model::put("plugins.InviteDefaults.inviteDuration", json!(604800));
    settings_model::put("plugins.InviteDefaults.maxUses", json!(0));
    settings_model::set("plugins.InviteDefaults.temporaryMembership", false);
    plugins::unregister("InviteDefaults");
}

#[test]
fn crash_handler_reports_failed_dialogs_once_and_respects_opt_out() {
    use crate::plugin_api::notifications;
    let mut rig = Rig::new();
    notifications::clear_log();
    rig.builtin("CrashHandler");
    rig.after("equicord:modal-failed", r#"{"owner":"Example"}"#);
    let key = "plugins.CrashHandler.attemptToPreventCrashes";
    settings_model::set(key, false);
    rig.engine.handle(Task::Setting(key.to_owned()));
    rig.after("equicord:modal-failed", r#"{"owner":"Skipped"}"#);
    rig.pump();
    let log = notifications::log_entries();
    assert_eq!(log.as_array().unwrap().len(), 1);
    assert_eq!(log[0]["title"], "Example");
    notifications::clear_log();
}

#[test]
fn crash_handler_limits_repeated_notices_per_plugin_and_opens_home_on_click() {
    let mut rig = Rig::new();
    let plugin = "CrashHandler";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name CrashHandler\n"))
        .unwrap();
    settings_model::set("plugins.CrashHandler.enabled", true);
    settings_model::set("plugins.CrashHandler.attemptToNavigateToHome", true);
    rig.load(
        plugin,
        &[
            r#"
            const timers = [], notices = [];
            equicord.gateway.on("test:expire", () => timers.shift()());
            equicord.gateway.on("test:click", () => notices[0].onClick());
            ((equicord, setTimeout) => {
            "#,
            code,
            r#"
            })({...equicord,
                native: {...equicord.native, openExternal: url => equicord.storage.set("opened", url)},
                notifications: {...equicord.notifications, show(data) {
                    notices.push(data);
                    equicord.storage.set("owners", notices.map(n => n.title));
                }},
            }, (fn, ms) => {
                equicord.storage.set("delay", ms);
                return timers.push(fn);
            });
            "#,
        ]
        .concat(),
    );
    for owner in ["A", "A", "B"] {
        rig.after("equicord:modal-failed", &json!({ "owner": owner }).to_string());
    }
    rig.pump();
    assert_eq!(rig.storage(plugin)["owners"], json!(["A", "B"]));
    assert_eq!(rig.storage(plugin)["delay"], 1000);
    assert!(rig.storage(plugin)["opened"].is_null());
    rig.after("test:click", "{}");
    rig.after("test:expire", "{}");
    rig.after("equicord:modal-failed", r#"{"owner":"A"}"#);
    rig.after("equicord:modal-failed", r#"{"owner":"B"}"#);
    rig.pump();
    assert_eq!(rig.storage(plugin)["owners"], json!(["A", "B", "A"]));
    assert_eq!(rig.storage(plugin)["opened"], "discord://-/channels/@me");
}

#[test]
fn anonymise_file_names_and_fix_file_extensions_rewrite_uploads() {
    let mut rig = Rig::new();

    // FixFileExtensions
    rig.builtin("FixFileExtensions");
    let att_req = json!({
        "method": "POST",
        "url": "/channels/123/attachments",
        "body": {
            "files": [
                { "filename": "clip.mkv" },
                { "filename": "photo.bmp" },
                { "filename": "audio.ogv" },
                { "filename": "icon.ico" },
                { "filename": "keep.png" }
            ]
        }
    })
    .to_string();
    let Some(Verdict::Replace(out)) = rig.before("equicord:rest-before", &att_req) else {
        panic!("expected FixFileExtensions rewrite");
    };
    let files = &serde_json::from_str::<Value>(&out).unwrap()["body"]["files"];
    assert_eq!(files[0]["filename"], "clip.mp4");
    assert_eq!(files[1]["filename"], "photo.jpg");
    assert_eq!(files[2]["filename"], "audio.ogg");
    assert_eq!(files[3]["filename"], "icon.png");
    assert_eq!(files[4]["filename"], "keep.png");
    plugins::unregister("FixFileExtensions");

    // AnonymiseFileNames renames the message's attachments (Consistent + .tar.gz + SPOILER_ + /spoiler command)
    settings_model::set("plugins.AnonymiseFileNames.anonymiseByDefault", true);
    settings_model::put("plugins.AnonymiseFileNames.method", json!(1)); // Consistent
    settings_model::put("plugins.AnonymiseFileNames.consistent", json!("anon"));
    rig.builtin("AnonymiseFileNames");
    let message = |rig: &mut Rig, nonce: &str, names: &[&str]| {
        let attachments: Vec<Value> = names.iter().map(|name| json!({ "filename": name })).collect();
        let request = json!({
            "method": "POST",
            "url": "/channels/123/messages",
            "body": { "nonce": nonce, "attachments": attachments }
        });
        let Some(Verdict::Replace(out)) = rig.before("equicord:rest-before", &request.to_string()) else {
            panic!("expected AnonymiseFileNames rewrite");
        };
        let sent = serde_json::from_str::<Value>(&out).unwrap()["body"]["attachments"].clone();
        sent.as_array()
            .unwrap()
            .iter()
            .map(|a| a["filename"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        message(&mut rig, "1", &["secret_archive.tar.gz", "SPOILER_leak.png"]),
        ["anon.tar.gz", "SPOILER_anon.png"]
    );

    // Random length mode, and a retried send keeps its names
    settings_model::put("plugins.AnonymiseFileNames.method", json!(0));
    settings_model::put("plugins.AnonymiseFileNames.randomisedLength", json!(8));
    let first = message(&mut rig, "2", &["report.pdf"]);
    assert!(first[0].ends_with(".pdf") && first[0].len() == 8 + 4, "got {first:?}");
    assert_eq!(message(&mut rig, "2", &["report.pdf"]), first);

    // /spoiler toggles spoilerMessages on subsequent uploads
    let toggle_cmd = json!({ "channelId": "1", "content": "/spoiler true", "nonce": "1" }).to_string();
    assert!(matches!(rig.before("equicord:send", &toggle_cmd), Some(Verdict::Drop)));
    rig.engine.fire_all_timers();
    let spoiler_name = message(&mut rig, "3", &["plain.png"]).remove(0);
    assert!(
        spoiler_name.starts_with("SPOILER_") && spoiler_name.ends_with(".png"),
        "got {spoiler_name}"
    );

    settings_model::set("plugins.AnonymiseFileNames.spoilerMessages", false);
    settings_model::put("plugins.AnonymiseFileNames.method", json!(0));
    settings_model::put("plugins.AnonymiseFileNames.randomisedLength", json!(7));
    plugins::unregister("AnonymiseFileNames");
}

#[test]
fn custom_commands_imports_message_tags_even_when_already_enabled() {
    let mut rig = Rig::new();
    let tags = json!({"greet": {"name":"greet", "message":"Hello"}});
    settings_model::remove("plugins.CustomCommands.tagsList");
    settings_model::put("plugins.MessageTags.tagsList", tags.clone());
    settings_model::set("plugins.CustomCommands.enabled", true);
    rig.builtin("CustomCommands");
    assert_eq!(settings_model::value("plugins.CustomCommands.tagsList"), Some(tags));
    assert_eq!(settings_model::value("plugins.MessageTags.tagsList"), None);
}

#[test]
fn command_plugins_google_that_friend_invites_custom_commands_more_commands_and_spotify_share() {
    let mut rig = Rig::new();

    // GoogleThat
    settings_model::put("plugins.GoogleThat.defaultEngine", json!("Google"));
    settings_model::set("plugins.GoogleThat.hyperlink", false);
    settings_model::set("plugins.GoogleThat.embed", false);
    rig.builtin("GoogleThat");
    assert_eq!(
        rig.send("/googlethat rust gpui"),
        "<https://www.google.com/search?q=rust%20gpui>"
    );
    settings_model::set("plugins.GoogleThat.hyperlink", true);
    assert_eq!(
        rig.send("/googlethat rust gpui"),
        "[rust gpui](<https://www.google.com/search?q=rust%20gpui>)"
    );
    settings_model::set("plugins.GoogleThat.hyperlink", false);
    plugins::unregister("GoogleThat");

    // FriendInvites (mocked POST/GET/DELETE /users/@me/invites)
    let recorded = std::sync::Arc::new(Mutex::new(Vec::<Value>::new()));
    let sink = recorded.clone();
    crate::api::rest::set_test_mock(Some(move |req: &Value| {
        sink.lock().unwrap().push(req.clone());
        let text = match (req["method"].as_str().unwrap_or(""), req["path"].as_str().unwrap_or("")) {
            ("POST", "/users/@me/invites") => r#"{"code":"abc123","max_uses":5,"uses":0}"#.to_owned(),
            ("GET", "/users/@me/invites") => r#"[{"code":"abc123","max_uses":5,"uses":1}]"#.to_owned(),
            _ => "{}".to_owned(),
        };
        Ok(crate::api::rest::Response {
            status: 200,
            headers: std::collections::BTreeMap::new(),
            bytes: text.as_bytes().to_vec(),
            text,
        })
    }));
    rig.builtin("FriendInvites");
    for cmd in [
        "/create friend invite",
        "/view friend invites",
        "/revoke friend invites",
    ] {
        let payload = json!({ "channelId": "1", "content": cmd, "nonce": "1" }).to_string();
        assert!(matches!(rig.before("equicord:send", &payload), Some(Verdict::Drop)));
    }
    rig.pump();
    {
        let calls = recorded.lock().unwrap();
        assert_eq!(calls.len(), 3);
        assert_eq!(
            (calls[0]["method"].as_str(), calls[0]["path"].as_str()),
            (Some("POST"), Some("/users/@me/invites"))
        );
        assert_eq!(
            (calls[1]["method"].as_str(), calls[1]["path"].as_str()),
            (Some("GET"), Some("/users/@me/invites"))
        );
        assert_eq!(
            (calls[2]["method"].as_str(), calls[2]["path"].as_str()),
            (Some("DELETE"), Some("/users/@me/invites"))
        );
    }
    plugins::unregister("FriendInvites");
    crate::api::rest::clear_test_mock();

    // CustomCommands (UI component + /tags create/list/delete + template arg expansion)
    rig.builtin("CustomCommands");
    rig.ui_action("CustomCommands", "tagComponent", "draftName", Some("greet"));
    rig.ui_action(
        "CustomCommands",
        "tagComponent",
        "draftMessage",
        Some("Hello {{who=world}}!\\nWelcome."),
    );
    rig.ui_action("CustomCommands", "tagComponent", "add", None);
    let tree = rig
        .render_ui("CustomCommands", "tagComponent")
        .expect("CustomCommands UI");
    assert_valid_ui_node(&tree, "CustomCommands.tagComponent");
    assert!(tree.to_string().contains("/greet"), "{tree}");
    assert_eq!(rig.send("/greet"), "Hello world!\nWelcome.");
    let send_reply = |rig: &mut Rig, command: &str, expected: &str| {
        let mut message = json!({
            "channelId": "1", "content": command, "nonce": "2",
            "messageReference": { "channel_id": "1", "message_id": "3" }
        });
        let Some(Verdict::Replace(result)) = rig.before("equicord:send", &message.to_string()) else {
            panic!("{command} did not replace the original send");
        };
        message["content"] = json!(expected);
        assert_eq!(serde_json::from_str::<Value>(&result).unwrap(), message);
    };
    send_reply(&mut rig, "/greet Alice", "Hello Alice!\nWelcome.");
    rig.ui_action("CustomCommands", "tagComponent", "delete:greet", None);
    assert_eq!(rig.send("/greet"), "/greet");
    settings_model::put("plugins.CustomCommands.tagsList", json!({}));
    plugins::unregister("CustomCommands");

    // MoreCommands
    settings_model::set("plugins.MoreCommands.uwuEveryMessage", false);
    rig.builtin("MoreCommands");
    assert_eq!(rig.send("/mock hello"), "hElLo");
    assert_eq!(rig.send("/morse sos"), "... --- ...");
    assert_eq!(rig.send("/lenny"), " ( ͡° ͜ʖ ͡°)");
    assert!(rig.send("/slap Bob").contains("slaps Bob around"));
    let echo_payload = json!({ "channelId": "1", "content": "/echo hi there", "nonce": "1" }).to_string();
    assert!(matches!(
        rig.before("equicord:send", &echo_payload),
        Some(Verdict::Drop)
    ));
    let wc_payload = json!({ "channelId": "1", "content": "/wordcount one two three", "nonce": "1" }).to_string();
    assert!(matches!(rig.before("equicord:send", &wc_payload), Some(Verdict::Drop)));
    settings_model::set("plugins.MoreCommands.uwuEveryMessage", true);
    let uwued = rig.send("hello world");
    assert!(uwued.contains("hewwo") || uwued.contains("wowwd"), "got {uwued}");
    settings_model::set("plugins.MoreCommands.uwuEveryMessage", false);
    plugins::unregister("MoreCommands");

    // SpotifyShareCommands
    rig.builtin("SpotifyShareCommands");
    rig.after(
        "READY",
        &json!({
            "user": { "id": "100" },
            "sessions": [{
                "activities": [{
                    "type": 2,
                    "name": "Spotify",
                    "sync_id": "4cOdK2wGLETKBW3PvgPWqT",
                    "details": "Never Gonna Give You Up",
                    "state": "Rick Astley",
                    "assets": { "large_text": "Whenever You Need Somebody" }
                }]
            }]
        })
        .to_string(),
    );
    send_reply(
        &mut rig,
        "/track",
        "https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT",
    );
    assert_eq!(
        rig.send("/album"),
        "https://open.spotify.com/search/Whenever%20You%20Need%20Somebody"
    );
    assert_eq!(rig.send("/artist"), "https://open.spotify.com/search/Rick%20Astley");
    plugins::unregister("SpotifyShareCommands");
}

#[test]
fn scheduled_messages_keep_phantom_reactions_local() {
    use crate::api::gateway;
    let mut rig = Rig::new();
    let rest = rig.record_rest();
    crate::api::state::ingest("READY", r#"{"user":{"id":"100","username":"Alice"},"guilds":[]}"#);
    let data = rig.home.join("plugins-data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(
        data.join("ScheduledMessages.json"),
        json!({"scheduledQueue":[
            {"id":"s1","channelId":"55","content":"later","sendAt":4102444800000_u64}
        ]})
        .to_string(),
    )
    .unwrap();
    gateway::enable_local();
    rig.builtin("ScheduledMessages");
    rig.pump();
    let frame = gateway::next_local_frame();
    gateway::disable_local();
    let event: Value = serde_json::from_slice(&frame.unwrap().bytes).unwrap();
    assert_eq!(event["t"], "MESSAGE_CREATE");
    assert_eq!(event["d"]["content"], "later");
    let id = event["d"]["id"].as_str().unwrap();
    for (method, emoji, count) in [
        ("PUT", "ok%3A789", 1),
        ("PUT", "ok%3A789", 1),
        ("PUT", "%FF", 1),
        ("DELETE", "ok%3A789", 0),
    ] {
        let req = json!({"method":method,"url":format!("/channels/55/messages/{id}/reactions/{emoji}/@me")});
        assert!(matches!(
            rig.before("equicord:rest-before", &req.to_string()),
            Some(Verdict::Drop)
        ));
        let queue = rig.storage("ScheduledMessages");
        let reactions = queue["scheduledQueue"][0]["reactions"].as_array().unwrap();
        assert_eq!(reactions.len(), count);
        if count > 0 {
            assert_eq!(reactions[0]["count"], 1);
        }
    }
    assert!(rest.lock().unwrap().is_empty());
}

#[test]
fn scheduled_messages_better_sessions_and_status_while_active_drive_rest_and_timers() {
    static TOASTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut rig = Rig::new();
    TOASTS.lock().unwrap().clear();
    plugins::natives::register("showToast", |args| {
        TOASTS
            .lock()
            .unwrap()
            .push(args[0].as_str().unwrap_or_default().to_owned());
        Ok(Value::Null)
    });

    // ScheduledMessages: a due message is sent on start, verify exact POST + queue cleared
    let rest = rig.record_rest();
    let data = rig.home.join("plugins-data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(
        data.join("ScheduledMessages.json"),
        json!({ "scheduledQueue": [{ "id": "s1", "channelId": "55", "content": "ping soon", "sendAt": 1 }] })
            .to_string(),
    )
    .unwrap();
    rig.builtin("ScheduledMessages");
    rig.pump();
    {
        let calls = rest.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["method"], "POST");
        assert_eq!(calls[0]["path"], "/channels/55/messages");
        assert_eq!(calls[0]["body"]["content"], "ping soon");
    }
    assert!(
        rig.storage("ScheduledMessages")["scheduledQueue"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    plugins::unregister("ScheduledMessages");

    // BetterSessions: mock GET /auth/sessions and verify new-session notification + datastore persistence
    crate::plugin_api::notifications::clear_log();
    TOASTS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    crate::api::rest::set_test_mock(Some(|req: &Value| {
        let text = if req["path"] == "/auth/sessions" {
            json!({
                "user_sessions": [{
                    "id_hash": "hash-1",
                    "approx_last_used_time":"2025-05-02T10:00:00Z",
                    "client_info": { "os": "macOS", "platform": "Discord Phoenix", "location": "San Francisco" }
                },{
                    "id_hash":"hash-2",
                    "client_info":{"os":"Android","platform":"Discord Android","location":"Seattle"}
                },{
                    "id_hash":"hash-3",
                    "client_info":{"os":"Windows","platform":"Firefox","location":"New York"}
                }]
            })
            .to_string()
        } else {
            "{}".to_owned()
        };
        Ok(crate::api::rest::Response {
            status: 200,
            headers: std::collections::BTreeMap::new(),
            bytes: text.as_bytes().to_vec(),
            text,
        })
    }));
    settings_model::set("plugins.BetterSessions.backgroundCheck", true);
    crate::api::state::ingest("USER_UPDATE", r#"{"id":"100"}"#);
    rig.builtin("BetterSessions");
    rig.pump();
    let bs_notifs = crate::plugin_api::notifications::log_entries();
    assert!(
        bs_notifs.as_array().unwrap().iter().any(|n| {
            let b = n["body"].as_str().unwrap_or("");
            b.contains("macOS") && b.contains("San Francisco")
        }),
        "{bs_notifs}"
    );
    rig.ui_action("BetterSessions", "", "devices", None);
    let dialog = crate::components::plugin_modal::OPENED
        .lock()
        .unwrap()
        .last()
        .cloned()
        .unwrap();
    assert_valid_ui_node(&dialog, "BetterSessions");
    for (i, icon) in ["Laptop", "MobilePhone", "Browser"].iter().enumerate() {
        assert_eq!(
            dialog["children"][i]["children"][0]["children"][0]["icon"],
            format!("icons/{icon}.svg")
        );
    }
    assert!(
        dialog["children"][0]["children"][1]["tooltip"]
            .as_str()
            .unwrap()
            .contains("2025")
    );
    crate::plugin_api::notifications::clear_log();
    settings_model::set("plugins.BetterSessions.backgroundCheck", false);
    rig.disable("BetterSessions");

    // StatusWhileActive: join VC -> PATCH status=dnd, leave VC -> PATCH status=online
    let rest = rig.record_rest();
    settings_model::put("plugins.StatusWhileActive.statusToSet", json!("dnd"));
    rig.builtin("StatusWhileActive");
    crate::plugin_api::user_settings::ingest("READY", &json!({ "user_settings_proto": "WgoKCAoGb25saW5l" }));
    rig.after("READY", r#"{"user":{"id":"100"},"sessions":[{"status":"online"}]}"#);
    rig.after("VOICE_STATE_UPDATE", r#"{"user_id":"100","channel_id":"vc1"}"#);
    rig.after("VOICE_STATE_UPDATE", r#"{"user_id":"100","channel_id":null}"#);
    rig.pump();
    {
        let calls = rest.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0]["method"], "PATCH");
        assert_eq!(calls[0]["path"], "/users/@me/settings-proto/1");
        assert_eq!(calls[0]["body"]["settings"], "WgcKBQoDZG5k");
        assert_eq!(calls[1]["method"], "PATCH");
        assert_eq!(calls[1]["path"], "/users/@me/settings-proto/1");
        assert_eq!(calls[1]["body"]["settings"], "WgoKCAoGb25saW5l");
    }
    plugins::unregister("StatusWhileActive");
}

#[test]
fn clean_channel_name_one_ping_per_dm_and_voice_join_messages() {
    static TOASTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut rig = Rig::new();
    TOASTS.lock().unwrap().clear();
    plugins::natives::register("showToast", |args| {
        TOASTS
            .lock()
            .unwrap()
            .push(args[0].as_str().unwrap_or_default().to_owned());
        Ok(Value::Null)
    });

    // CleanChannelName
    settings_model::put("plugins.CleanChannelName.ignoredChannels", json!("keep-ch"));
    rig.builtin("CleanChannelName");
    let ch = json!({ "id": "111", "name": "🔥│ɢᴇɴᴇʀᴀʟ-ᴄʜᴀᴛ", "type": 0 }).to_string();
    let Some(Verdict::Replace(out)) = rig.before("CHANNEL_CREATE", &ch) else {
        panic!("expected CleanChannelName rewrite");
    };
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["name"], "general-chat");
    let save = json!({ "method": "PATCH", "url": "/channels/111", "body": { "name": "general-chat", "topic": "t" } });
    let Some(Verdict::Replace(out)) = rig.before("equicord:rest-before", &save.to_string()) else {
        panic!("expected the original name in the channel save");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap()["body"]["name"],
        "🔥│ɢᴇɴᴇʀᴀʟ-ᴄʜᴀᴛ"
    );
    let rename = json!({ "method": "PATCH", "url": "/channels/111", "body": { "name": "renamed" } });
    match rig.before("equicord:rest-before", &rename.to_string()) {
        Some(Verdict::Pass) => {}
        Some(Verdict::Replace(out)) => {
            assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["body"]["name"], "renamed");
        }
        _ => panic!("a real rename must go through"),
    }
    settings_model::put("plugins.CleanChannelName.ignoredChannels", json!("keep-ch,222"));
    let kept = json!({ "id": "222", "name": "🔥│ɢᴇɴᴇʀᴀʟ", "type": 0 }).to_string();
    assert!(matches!(rig.before("CHANNEL_CREATE", &kept), Some(Verdict::Pass)));
    let rename = json!({ "method": "PATCH", "url": "/channels/222", "body": { "name": "general" } });
    match rig.before("equicord:rest-before", &rename.to_string()) {
        Some(Verdict::Pass) => {}
        Some(Verdict::Replace(out)) => {
            assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["body"]["name"], "general")
        }
        _ => panic!("an ignored channel must allow renames to the cleaned name"),
    }
    crate::api::gateway::enable_local();
    let mut set_ignored = |ids: &str| -> Vec<Value> {
        let key = "plugins.CleanChannelName.ignoredChannels";
        settings_model::put(key, json!(ids));
        rig.engine.handle(Task::Setting(key.to_owned()));
        std::iter::from_fn(crate::api::gateway::next_local_frame)
            .map(|frame| serde_json::from_slice(&frame.bytes).unwrap())
            .collect()
    };
    for ids in ["keep-ch,111", "keep-ch"] {
        let frames = set_ignored(ids);
        assert_eq!(frames.len(), 1, "one live update after ignoredChannels became {ids}");
        assert_eq!(frames[0]["t"], "CHANNEL_UPDATE");
        assert_eq!(frames[0]["d"]["id"], "111");
        assert_eq!(frames[0]["d"]["name"], "🔥│ɢᴇɴᴇʀᴀʟ-ᴄʜᴀᴛ");
    }
    crate::api::gateway::disable_local();
    settings_model::put("plugins.CleanChannelName.ignoredChannels", json!(""));
    plugins::unregister("CleanChannelName");

    // OnePingPerDM
    rig.builtin("OnePingPerDM");
    rig.after(
        "READY",
        r#"{"user":{"id":"100"},"private_channels":[{"id":"dm1","type":1}]}"#,
    );
    let dm_msg = |id: &str| {
        json!({ "id": id, "channel_id": "dm1", "author": { "id": "200" }, "content": "hey", "flags": 0 }).to_string()
    };
    // 1st unread DM passes normally
    assert!(matches!(
        rig.before("MESSAGE_CREATE", &dm_msg("m1")),
        Some(Verdict::Pass)
    ));
    // 2nd unread DM gets SILENT_FLAG (4096)
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_CREATE", &dm_msg("m2")) else {
        panic!("expected OnePingPerDM silent flag");
    };
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap()["flags"], 4096);
    // MESSAGE_ACK resets unread state -> next DM passes normally again
    rig.after("MESSAGE_ACK", r#"{"channel_id":"dm1"}"#);
    assert!(matches!(
        rig.before("MESSAGE_CREATE", &dm_msg("m3")),
        Some(Verdict::Pass)
    ));
    // Another repeat gets silenced, then REST ack resets it
    assert!(matches!(
        rig.before("MESSAGE_CREATE", &dm_msg("m4")),
        Some(Verdict::Replace(_))
    ));
    let ack = json!({ "method": "POST", "url": "/channels/dm1/messages/m4/ack", "body": {} }).to_string();
    let _ = rig.before("equicord:rest-before", &ack);
    // Numeric channel IDs match REST ack regex; verify numeric channel too
    rig.after("CHANNEL_CREATE", r#"{"id":"999","type":1}"#);
    let num_dm = |id: &str| {
        json!({ "id": id, "channel_id": "999", "author": { "id": "200" }, "content": "hi", "flags": 0 }).to_string()
    };
    assert!(matches!(
        rig.before("MESSAGE_CREATE", &num_dm("10")),
        Some(Verdict::Pass)
    ));
    assert!(matches!(
        rig.before("MESSAGE_CREATE", &num_dm("11")),
        Some(Verdict::Replace(_))
    ));
    let num_ack = json!({ "method": "POST", "url": "/channels/999/messages/11/ack", "body": {} }).to_string();
    let _ = rig.before("equicord:rest-before", &num_ack);
    assert!(matches!(
        rig.before("MESSAGE_CREATE", &num_dm("12")),
        Some(Verdict::Pass)
    ));
    let ready = r#"{"user":{"id":"100"},"private_channels":[{"id":"999","type":1,"last_message_id":"15"}],"read_state":{"entries":[{"id":"999","last_message_id":"12"},{"id":"888","last_message_id":"17"}]}}"#;
    crate::api::state::ingest("READY", ready);
    rig.after("READY", ready);
    assert!(matches!(
        rig.before("MESSAGE_CREATE", &num_dm("16")),
        Some(Verdict::Replace(_))
    ));
    let more = r#"{"lazy_private_channels":[{"id":"888","type":3,"last_message_id":"18"}]}"#;
    crate::api::state::ingest("READY_SUPPLEMENTAL", more);
    rig.after("READY_SUPPLEMENTAL", more);
    assert!(matches!(
        rig.before("MESSAGE_CREATE", &num_dm("19").replace("999", "888")),
        Some(Verdict::Replace(_))
    ));
    rig.after("MESSAGE_ACK", r#"{"channel_id":"999"}"#);
    settings_model::put("plugins.OnePingPerDM.allowEveryone", json!(true));
    assert!(matches!(
        rig.before(
            "MESSAGE_CREATE",
            r#"{"id":"20","channel_id":"999","author":{"id":"200"},"mention_everyone":true}"#
        ),
        Some(Verdict::Pass)
    ));
    assert!(matches!(
        rig.before("MESSAGE_CREATE", &num_dm("21")),
        Some(Verdict::Replace(_))
    ));
    settings_model::remove("plugins.OnePingPerDM.allowEveryone");
    plugins::unregister("OnePingPerDM");

    // VoiceJoinMessages
    TOASTS.lock().unwrap().clear();
    crate::api::state::ingest("CHANNEL_CREATE", r#"{"id":"dm200","type":1,"recipient_ids":["200"]}"#);
    crate::api::state::ingest("USER_UPDATE", r#"{"id":"100"}"#);
    crate::api::state::ingest(
        "GUILD_CREATE",
        r#"{"id":"g1","owner_id":"100","channels":[{"id":"vc1","type":2}]}"#,
    );
    rig.builtin("VoiceJoinMessages");
    rig.after(
        "READY",
        &json!({
            "user": { "id": "100" },
            "relationships": [{ "id": "200", "type": 1 }, { "id": "300", "type": 2 }],
            "guilds": [{
                "id": "g1",
                "channels": [{ "id": "vc1", "name": "Lounge", "type": 2 }],
                "members": [
                    { "user": { "id": "200", "username": "Alice" } },
                    { "user": { "id": "400", "username": "Bob" } }
                ],
                "voice_states": [{ "user_id": "400", "channel_id": "vc1" }]
            }]
        })
        .to_string(),
    );
    // Friend Alice joins Lounge where Bob is already sitting -> bot message in her DM mentions Lounge and Bob
    rig.after("VOICE_STATE_UPDATE", r#"{"user_id":"200","channel_id":"vc1"}"#);
    // Blocked user 300 joins -> suppressed
    rig.after("VOICE_STATE_UPDATE", r#"{"user_id":"300","channel_id":"vc1"}"#);
    let toasts = TOASTS.lock().unwrap().clone();
    assert_eq!(toasts, ["Joined voice channel <#vc1> with <@400>"]);
    plugins::unregister("VoiceJoinMessages");
}

#[test]
fn dearrow_restores_the_latest_embed_without_reverting_unrelated_fields() {
    let mut rig = Rig::new();
    let plugin = "Dearrow";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name Dearrow\n"))
        .unwrap();
    settings_model::set("plugins.Dearrow.enabled", true);
    rig.load(
        plugin,
        &[
            "((equicord, fetch) => {\n",
            code,
            r#"
            })({...equicord, messages: {...equicord.messages, updateMessage(channel, id, data) {
                equicord.storage.set(id, data.embeds[0]);
            }}}, async () => ({ok:true, json: async () => ({
                titles:[{title:"Clean",votes:2}], thumbnails:[{timestamp:10,votes:1}]
            })}));
            "#,
        ]
        .concat(),
    );
    let video = json!({
        "provider":{"name":"YouTube"}, "url":"https://youtu.be/12345678901",
        "title":"Original", "thumbnail":{"url":"first","proxy_url":"first-proxy","width":100}
    });
    rig.before("MESSAGE_CREATE", &json!({"embeds":[video]}).to_string());
    rig.pump();
    let key = "plugins.Dearrow.replaceElements";
    for mode in 0..3 {
        settings_model::put(key, json!(mode));
        let id = (880 + mode).to_string();
        let mut msg = json!({"id":id,"channel_id":"33","embeds":[video]});
        assert!(matches!(
            rig.before("MESSAGE_CREATE", &msg.to_string()),
            Some(Verdict::Replace(_))
        ));
        msg["embeds"][0]["title"] = json!("Updated");
        msg["embeds"][0]["thumbnail"] = json!({"url":"new","proxy_url":"new-proxy","width":200});
        let Some(Verdict::Replace(out)) = rig.before("MESSAGE_UPDATE", &msg.to_string()) else {
            panic!("missing updated branding");
        };
        let mut changed: Value = serde_json::from_str(&out).unwrap();
        let embed = &mut changed["embeds"][0];
        assert_eq!(embed["title"], if mode == 2 { "Updated" } else { "Clean" });
        assert_eq!(embed["thumbnail"]["url"] == "new", mode == 1);
        embed["thumbnail"]["width"] = json!(300);
        let row = rig.message_accessory(plugin, 33, 880 + mode, changed.clone());
        let button = &row["children"][0];
        assert_eq!(button["label"], "Restore original");
        let click =
            json!({"slot":"message_accessory","owner":plugin,"id":plugin,"action":button["action"]}).to_string();
        rig.after("equicord:extension-action", &click);
        rig.pump();
        msg["embeds"][0]["thumbnail"]["width"] = json!(300);
        assert_eq!(rig.storage(plugin)[&id], msg["embeds"][0]);
        crate::api::state::ingest("MESSAGE_UPDATE", &msg.to_string());
        rig.after("equicord:extension-action", &click);
        rig.pump();
        assert_eq!(rig.storage(plugin)[&id], changed["embeds"][0]);
    }
    settings_model::remove(key);
    crate::api::state::reset();
}

#[test]
fn fix_images_quality_updates_history_once_and_keeps_frozen_gifs() {
    use crate::plugin_api::{extensions, message_accessories};

    let mut rig = Rig::new();
    let plugin = "FixImagesQuality";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name FixImagesQuality\n"))
        .unwrap();
    settings_model::set("plugins.FixImagesQuality.enabled", true);
    settings_model::set("plugins.FixImagesQuality.originalImagesInChat", false);
    rig.load(
        plugin,
        &[
            "((equicord) => {\n",
            code,
            r#"
        })({...equicord, messages: {...equicord.messages, updateMessage(channel, id, patch) {
            equicord.storage.set(id, patch);
            return true;
        }}});"#,
        ]
        .concat(),
    );
    let image = json!({
        "proxy_url":"https://media.discordapp.net/attachments/1/2/pic.gif?width=32&animated=false&hm=abc",
        "width":640,"height":360,"content_type":"image/gif"
    });
    let video = json!({"content_type":"video/mp4","proxy_url":image["proxy_url"],"width":320,"height":180});
    let mut message = json!({
        "attachments":[image, video],
        "embeds":[{"image":image, "thumbnail":image}],
        "message_snapshots":[{"message":{"content":"forward","attachments":[image]}}],
        "referenced_message":{"embeds":[{"image":image}]}
    });
    for id in [701, 702] {
        message["id"] = json!(id.to_string());
        message["channel_id"] = json!("70");
        crate::api::state::ingest("MESSAGE_CREATE", &message.to_string());
        let entries = extensions::visible_for_slot("message_accessory");
        message_accessories::resolve(70, id, entries, || None);
        rig.pump();
        let patch = &rig.storage(plugin)[&id.to_string()];
        if id == 702 {
            assert!(patch.is_null());
            break;
        }
        let url = &patch["attachments"][0]["proxy_url"];
        assert_eq!(
            url,
            "https://media.discordapp.net/attachments/1/2/pic.gif?animated=false&hm=abc&format=webp&quality=lossless"
        );
        assert_eq!(patch["attachments"][1], video);
        assert_eq!(patch["embeds"][0]["thumbnail"]["proxy_url"], *url);
        assert_eq!(patch["embeds"][0]["image"]["proxy_url"], *url);
        assert_eq!(patch["referenced_message"]["embeds"][0]["image"]["proxy_url"], *url);
        assert_eq!(
            patch["message_snapshots"][0]["message"]["attachments"][0]["proxy_url"],
            *url
        );
        message = patch.clone();
    }
    settings_model::remove("plugins.FixImagesQuality.originalImagesInChat");
    crate::api::state::reset();
}

#[test]
fn fix_images_quality_dearrow_translate_i_remember_you_and_voice_stats() {
    let mut rig = Rig::new();

    // FixImagesQuality
    settings_model::set("plugins.FixImagesQuality.originalImagesInChat", true);
    rig.builtin("FixImagesQuality");
    let img_msg = json!({
        "attachments": [{
            "url": "https://cdn.discordapp.com/attachments/1/2/pic.png",
            "proxy_url": "https://media.discordapp.net/attachments/1/2/pic.png?width=300&height=200",
            "width": 1920,
            "height": 1080
        }],
        "embeds": [{
            "image": {
                "url": "https://cdn.discordapp.com/attachments/1/2/e.png",
                "proxy_url": "https://media.discordapp.net/attachments/1/2/e.png?width=400&height=300",
                "width": 1200,
                "height": 900
            }
        }]
    })
    .to_string();
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_CREATE", &img_msg) else {
        panic!("expected FixImagesQuality rewrite");
    };
    let parsed: Value = serde_json::from_str(&out).unwrap();
    let att_proxy = parsed["attachments"][0]["proxy_url"].as_str().unwrap();
    assert!(
        !att_proxy.contains("width=300") && att_proxy.contains("animated=true"),
        "{att_proxy}"
    );
    let emb_proxy = parsed["embeds"][0]["image"]["proxy_url"].as_str().unwrap();
    assert!(
        !emb_proxy.contains("width=400") && emb_proxy.contains("animated=true"),
        "{emb_proxy}"
    );

    // Default mode (originalImagesInChat = false) uses lossless quality under pixel limit
    settings_model::set("plugins.FixImagesQuality.originalImagesInChat", false);
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_CREATE", &img_msg) else {
        panic!("expected FixImagesQuality lossless rewrite");
    };
    let parsed: Value = serde_json::from_str(&out).unwrap();
    let att_proxy = parsed["attachments"][0]["proxy_url"].as_str().unwrap();
    assert!(
        att_proxy.contains("quality=lossless") && !att_proxy.contains("width=300"),
        "{att_proxy}"
    );
    plugins::unregister("FixImagesQuality");

    // Dearrow (mock sponsor.ajay.app fetch -> 1st message prefetches, 2nd message rewrites title & thumbnail)
    crate::api::rest::set_test_mock(Some(|req: &Value| {
        let text = if req["path"].as_str().unwrap_or("").contains("sponsor.ajay.app") {
            json!({
                "titles": [{ "title": "Actual >Clean Video Title", "votes": 5 }],
                "thumbnails": [{ "timestamp": 42.5, "votes": 3 }]
            })
            .to_string()
        } else {
            "{}".to_owned()
        };
        Ok(crate::api::rest::Response {
            status: 200,
            headers: std::collections::BTreeMap::new(),
            bytes: text.as_bytes().to_vec(),
            text,
        })
    }));
    rig.builtin("Dearrow");
    let yt_msg = json!({
        "embeds": [{
            "provider": { "name": "YouTube" },
            "url": "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "title": "CLICKBAIT TITLE!!!",
            "thumbnail": { "url": "https://i.ytimg.com/old.jpg", "proxy_url": "https://images-ext.discordapp.net/old.jpg" }
        }]
    })
    .to_string();
    let _ = rig.before("MESSAGE_CREATE", &yt_msg); // triggers prefetch
    rig.pump(); // resolves mocked fetch and populates cache
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_CREATE", &yt_msg) else {
        panic!("expected Dearrow cached rewrite");
    };
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["embeds"][0]["title"], "Actual Clean Video Title");
    assert!(
        parsed["embeds"][0]["thumbnail"]["url"]
            .as_str()
            .unwrap()
            .contains("time=42.5")
    );
    plugins::unregister("Dearrow");

    // Translate (UI component + /translate via mocked Google Translate fetch -> RestAPI.post)
    let posted = std::sync::Arc::new(Mutex::new(Vec::<Value>::new()));
    let post_sink = posted.clone();
    crate::api::rest::set_test_mock(Some(move |req: &Value| {
        let path = req["path"].as_str().unwrap_or("");
        if path.starts_with("https://translate.googleapis.com/") {
            if path.contains("q=selected") {
                post_sink.lock().unwrap().push(req.clone());
            }
            let text = json!({ "sentences": [{ "trans": "Hola mundo", "orig": "Hello world" }] }).to_string();
            return Ok(crate::api::rest::Response {
                status: 200,
                headers: std::collections::BTreeMap::new(),
                bytes: text.as_bytes().to_vec(),
                text,
            });
        }
        post_sink.lock().unwrap().push(req.clone());
        Ok(crate::api::rest::Response {
            status: 200,
            headers: std::collections::BTreeMap::new(),
            bytes: b"{}".to_vec(),
            text: "{}".to_owned(),
        })
    }));
    rig.builtin("Translate");
    rig.ui_action("Translate", "manageTranslateSettings", "sentOutput", Some("es"));
    let tree = rig
        .render_ui("Translate", "manageTranslateSettings")
        .expect("Translate UI");
    assert_valid_ui_node(&tree, "Translate.manageTranslateSettings");
    settings_model::set("plugins.Translate.autoTranslate", true);
    let tr_msg = json!({ "channelId": "77", "content": "Hello world", "nonce": "1" }).to_string();
    assert!(matches!(rig.before("equicord:send", &tr_msg), Some(Verdict::Drop)));
    rig.pump();
    {
        let calls = posted.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["method"], "POST");
        assert_eq!(calls[0]["path"], "/channels/77/messages");
        assert_eq!(calls[0]["body"]["content"], "Hola mundo");
    }
    settings_model::set("plugins.Translate.autoTranslate", false);
    let menu = json!({"navId":"message","navIds":["message"],"channelId":"77","messageId":"88","selectedText":"selected","children":[{"id":"copy-text"}]});
    rig.before("equicord:context-menu-patch", &menu.to_string());
    rig.click(
        "context_menu",
        "Translate",
        "vc-trans",
        json!({"target":"message","channelId":"77","messageId":"88"}),
    );
    let calls = posted.lock().unwrap();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert!(calls[1]["path"].as_str().unwrap().contains("q=selected"));
    drop(calls);
    settings_model::put("plugins.Translate.sentOutput", json!("en"));
    plugins::unregister("Translate");
    crate::api::rest::clear_test_mock();

    static VIEWED: Mutex<Option<String>> = Mutex::new(None);
    plugins::natives::register("openUserProfile", |args| {
        *VIEWED.lock().unwrap() = args[0].as_str().map(str::to_owned);
        Ok(Value::Bool(true))
    });
    rig.builtin("IRememberYou");
    rig.pump();
    let ready = json!({
        "user": { "id": "100" },
        "users": [{ "id": "20000000000000000", "username": "alice" }],
        "private_channels": [{ "id": "dm1", "type": 1, "recipient_ids": ["20000000000000000"] }]
    })
    .to_string();
    crate::api::state::ingest("READY", &ready);
    rig.after("READY", &ready);
    rig.after(
        "MESSAGE_CREATE",
        r#"{"channel_id":"dm1","author":{"id":"30000000000000000","username":"bob"},"content":"hello"}"#,
    );
    let _ = rig.before(
        "equicord:send",
        r#"{"channelId":"dm1","content":"<@20000000000000000>","nonce":"2","flags":0}"#,
    );
    let plugin = "IRememberYou";
    let key = "rememberedUsers";
    for (id, name, kind) in [("40", "reply", 0), ("41", "forward", 1)] {
        crate::api::state::ingest(
            "MESSAGE_CREATE",
            &json!({"id":id,"channel_id":"10","author":{"id":id,"username":name}}).to_string(),
        );
        rig.before("equicord:rest-before",&json!({"method":"POST","url":"/channels/10/messages","body":{"message_reference":{"message_id":id,"type":kind}}}).to_string());
    }
    let all = rig.render_ui(plugin, key).unwrap().to_string();
    assert!(all.contains("reply") && !all.contains("forward"), "{all}");
    rig.ui_action(plugin, key, "filter", Some("ALIce"));
    let results = rig.render_ui(plugin, key).unwrap();
    let rows = results["children"][1]["children"][0]["children"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1]["children"][1]["name"], "alice");
    let action = rows[1]["children"][3]["action"].as_str().unwrap();
    rig.ui_action(plugin, key, action, None);
    assert_eq!(VIEWED.lock().unwrap().as_deref(), Some("20000000000000000"));
    rig.ui_action(plugin, key, "filter", Some("unknown"));
    assert!(rig.render_ui(plugin, key).unwrap().to_string().contains("No matches"));
    settings_model::set("plugins.IRememberYou.enabled", false);
    rig.engine
        .handle(Task::Setting("plugins.IRememberYou.enabled".to_owned()));
    rig.pump();
    let remembered = crate::api::datastore::get(None, "irememberyou.data").unwrap();
    let users = &remembered["dm"]["users"];
    assert_eq!(users["20000000000000000"]["username"], "alice");
    assert!(users.get("30000000000000000").is_none());
    plugins::unregister("IRememberYou");

    // VoiceStats (tracks shared VC duration with self and persists under "totals")
    rig.builtin("VoiceStats");
    rig.after("READY", r#"{"user":{"id":"100"}}"#);
    rig.after("VOICE_STATE_UPDATE", r#"{"user_id":"200","channel_id":"vc1"}"#);
    rig.after("VOICE_STATE_UPDATE", r#"{"user_id":"100","channel_id":"vc1"}"#);
    std::thread::sleep(std::time::Duration::from_millis(1050));
    rig.after("VOICE_STATE_UPDATE", r#"{"user_id":"100","channel_id":null}"#);
    assert!(rig.storage("VoiceStats")["totals"]["200"].as_u64().unwrap_or(0) >= 1);
    plugins::unregister("VoiceStats");
}

#[test]
fn vc_narrator_groups_installed_voices_and_warns_when_english_is_missing() {
    let mut rig = Rig::new();
    let plugin = "VcNarrator";
    plugins::natives::register("requestSpeechVoices", |_| Ok(Value::Null));
    rig.builtin(plugin);
    rig.after("equicord:speech-voices", r#"{"voices":[]}"#);
    let empty = rig.render_ui(plugin, "voice").unwrap();
    assert_eq!(empty["children"][1]["text"], "No speech voices installed.");
    let voices: Vec<_> = (0..21)
        .map(|n| json!({"name":format!("Voice {n}"),"language":if n == 0 {"fr-FR"} else {"de-DE"}}))
        .collect();
    rig.after("equicord:speech-voices", &json!({"voices":voices}).to_string());
    let grouped = rig.render_ui(plugin, "voice").unwrap();
    assert_valid_ui_node(&grouped, plugin);
    assert_eq!(grouped["children"][1]["text"], "No English speech voices installed.");
    assert_eq!(grouped["children"][2]["options"].as_array().unwrap().len(), 2);
    rig.ui_action(plugin, "voice", "setLanguage", Some("fr-FR"));
    rig.ui_action(plugin, "voice", "setVoice", Some("Voice 0"));
    let selected = rig.render_ui(plugin, "voice").unwrap();
    assert_eq!(selected["children"][3]["options"].as_array().unwrap().len(), 2);
    assert_eq!(selected["children"][3]["value"], "Voice 0");
    rig.after(
        "equicord:speech-voices",
        r#"{"voices":[{"name":"English","language":"en-US"}]}"#,
    );
    let single = rig.render_ui(plugin, "voice").unwrap();
    assert_eq!(single["children"][1]["type"], "select");
    assert_eq!(single["children"][1]["options"][1]["value"], "English");
    settings_model::remove("plugins.VcNarrator.voice");
}

#[test]
fn moyai_vc_narrator_exit_sounds_and_hop_on_drive_os_natives() {
    let mut rig = Rig::new();
    static SPOKEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static OPENED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    played();
    SPOKEN.lock().unwrap().clear();
    OPENED.lock().unwrap().clear();
    plugins::natives::register("speak", |args| {
        SPOKEN
            .lock()
            .unwrap()
            .push(args[0].as_str().unwrap_or_default().to_owned());
        Ok(Value::Null)
    });
    plugins::natives::register("openExternal", |args| {
        OPENED
            .lock()
            .unwrap()
            .push(args[0].as_str().unwrap_or_default().to_owned());
        Ok(Value::Null)
    });

    // Moyai: normal + HD in the selected channel, ignores other channels, bots & blocked
    settings_model::put("plugins.Moyai.quality", json!("HD"));
    crate::plugin_api::extensions::record_active_channel(300000000000000001);
    rig.builtin("Moyai");
    rig.after("READY", r#"{"relationships":[{"id":"999","type":2}]}"#);
    rig.after(
        "MESSAGE_CREATE",
        r#"{"channel_id":"300000000000000001","author":{"id":"200","bot":false},"content":"bro 🗿"}"#,
    );
    rig.after(
        "MESSAGE_CREATE",
        r#"{"channel_id":"300000000000000002","author":{"id":"200","bot":false},"content":"🗿"}"#,
    );
    rig.after(
        "MESSAGE_CREATE",
        r#"{"channel_id":"300000000000000001","author":{"id":"201","bot":true},"content":"🗿"}"#,
    );
    rig.after(
        "MESSAGE_CREATE",
        r#"{"channel_id":"300000000000000001","author":{"id":"999","bot":false},"content":"🗿"}"#,
    );
    rig.after(
        "MESSAGE_REACTION_ADD",
        r#"{"channel_id":"300000000000000001","user_id":"200","emoji":{"name":"🗿"}}"#,
    );
    let booms = played();
    crate::plugin_api::extensions::clear_active_channel();
    assert_eq!(booms.len(), 2);
    assert!(booms[0].audio.ends_with("moyai.wav"));
    settings_model::put("plugins.Moyai.quality", json!("Normal"));
    plugins::unregister("Moyai");

    // VcNarrator: join/leave/move/mute + UI test button
    rig.builtin("VcNarrator");
    rig.after(
        "READY",
        r#"{"user":{"id":"100","username":"Me"},"guilds":[{"channels":[{"id":"vc1","name":"General"},{"id":"vc2","name":"Gaming"}],"members":[{"user":{"id":"200","username":"Alice"}}]}]}"#,
    );
    rig.after(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"100","channel_id":"vc1","self_mute":false,"self_deaf":false}"#,
    );
    rig.after(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"200","channel_id":"vc1","self_mute":false,"self_deaf":false}"#,
    );
    rig.after(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"200","channel_id":"vc2","self_mute":false,"self_deaf":false}"#,
    );
    rig.after(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"100","channel_id":"vc1","self_mute":true,"self_deaf":false}"#,
    );
    let tree = rig.render_ui("VcNarrator", "voice").expect("VcNarrator UI");
    assert_valid_ui_node(&tree, "VcNarrator.voice");
    crate::api::state::ingest("READY", r#"{"user":{"id":"100","username":"Me"}}"#);
    rig.ui_action("VcNarrator", "voice", "sample:join", None);
    let lines = SPOKEN.lock().unwrap().clone();
    assert!(lines.contains(&"joined".to_owned()), "{lines:?}");
    assert!(lines.contains(&"Alice joined".to_owned()), "{lines:?}");
    assert!(lines.contains(&"Alice moved to Gaming".to_owned()), "{lines:?}");
    assert!(lines.contains(&"muted".to_owned()), "{lines:?}");
    assert!(lines.contains(&"Me joined".to_owned()), "{lines:?}");
    plugins::unregister("VcNarrator");

    // ExitSounds: leaving VC triggers POST /channels/*/send-soundboard-sound + playAudio
    played();
    let rest = rig.record_rest();
    rig.builtin("ExitSounds");
    let menu = json!({
        "navId":"sound-button-context","navIds":["sound-button-context"],
        "soundId":"444444444444444444","guildId":"777777777777777777","children":[]
    });
    rig.before("equicord:context-menu-patch", &menu.to_string());
    rig.click(
        "context_menu",
        "ExitSounds",
        "set-global-exit-sound",
        json!({"target":"sound-button-context"}),
    );
    rig.pump();
    assert_eq!(
        settings_model::value("plugins.ExitSounds.soundId"),
        Some(json!("444444444444444444"))
    );
    assert_eq!(
        settings_model::value("plugins.ExitSounds.soundGuildId"),
        Some(json!("777777777777777777"))
    );
    rig.ui_action("ExitSounds", "soundGuildId", "setGuild", Some("g1"));
    rig.ui_action("ExitSounds", "soundId", "setSound", Some("55555"));
    assert_valid_ui_node(
        &rig.render_ui("ExitSounds", "soundGuildId").unwrap(),
        "ExitSounds.soundGuildId",
    );
    assert_valid_ui_node(&rig.render_ui("ExitSounds", "soundId").unwrap(), "ExitSounds.soundId");
    rig.after("READY", r#"{"user":{"id":"100"}}"#);
    let leave = r#"{"op":4,"name":"VOICE_STATE_UPDATE","d":{"channel_id":null,"self_deaf":false}}"#;
    rig.after(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"100","channel_id":"vc2","deaf":true}"#,
    );
    assert!(matches!(
        rig.before("equicord:out:VOICE_STATE_UPDATE", leave),
        Some(Verdict::Replace(frame)) if frame == leave
    ));
    rig.after("VOICE_STATE_UPDATE", r#"{"user_id":"100","channel_id":null}"#);
    settings_model::put("plugins.ExitSounds.soundGuildId", json!(""));
    rig.after("VOICE_STATE_UPDATE", r#"{"user_id":"100","channel_id":"vc3"}"#);
    assert!(matches!(
        rig.before("equicord:out:VOICE_STATE_UPDATE", leave),
        Some(Verdict::Replace(frame)) if frame == leave
    ));
    rig.after("VOICE_STATE_UPDATE", r#"{"user_id":"100","channel_id":null}"#);
    rig.pump();
    assert!(rest.lock().unwrap().is_empty());
    settings_model::put("plugins.ExitSounds.soundGuildId", json!("g1"));
    rig.after("VOICE_STATE_UPDATE", r#"{"user_id":"100","channel_id":"vc1"}"#);
    rig.after("VOICE_STATE_UPDATE", r#"{"user_id":"100","channel_id":null}"#);
    rig.pump();
    {
        let calls = rest.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["method"], "POST");
        assert_eq!(calls[0]["path"], "/channels/vc1/send-soundboard-sound");
        assert_eq!(calls[0]["body"]["sound_id"], "55555");
        assert_eq!(calls[0]["body"]["source_guild_id"], "g1");
    }
    rig.ui_action("ExitSounds", "soundId", "preview", None);
    assert!(
        played()
            .iter()
            .any(|sound| sound.audio.ends_with("/55555") && sound.volume == 50.0)
    );
    plugins::unregister("ExitSounds");

    // HopOn: matching messages in the active channel call openExternal, own messages too; other channels ignored
    settings_model::put("plugins.HopOn.regex", json!("hop on (?:val|fn)"));
    settings_model::put("plugins.HopOn.url", json!("https://example.com/launch"));
    rig.builtin("HopOn");
    rig.after("READY", r#"{"user":{"id":"100"}}"#);
    crate::plugin_api::extensions::record_active_channel(300000000000000001);
    rig.after(
        "MESSAGE_CREATE",
        r#"{"channel_id":"other","author":{"id":"200"},"content":"yo hop on fn!"}"#,
    );
    rig.after(
        "MESSAGE_CREATE",
        r#"{"channel_id":"300000000000000001","author":{"id":"100"},"content":"hop on fn","optimistic":true}"#,
    );
    rig.after(
        "MESSAGE_CREATE",
        r#"{"channel_id":"300000000000000001","author":{"id":"100"},"content":"hop on fn","state":"SENDING"}"#,
    );
    assert!(OPENED.lock().unwrap().is_empty());
    rig.after(
        "MESSAGE_CREATE",
        r#"{"channel_id":"300000000000000001","author":{"id":"100"},"content":"hop on fn"}"#,
    );
    rig.after(
        "MESSAGE_CREATE",
        r#"{"channel_id":"300000000000000001","author":{"id":"200"},"content":"yo hop on fn!"}"#,
    );
    crate::plugin_api::extensions::clear_active_channel();
    rig.after("CHANNEL_SELECT", r#"{"channel_id":"300000000000000001"}"#);
    rig.after(
        "MESSAGE_CREATE",
        r#"{"channel_id":"300000000000000001","author":{"id":"200"},"content":"hop on fn"}"#,
    );
    assert_eq!(
        OPENED.lock().unwrap().as_slice(),
        ["https://example.com/launch", "https://example.com/launch"]
    );
    settings_model::put("plugins.HopOn.regex", json!("hop on (?:fortnite|fn)"));
    plugins::unregister("HopOn");
}

#[test]
fn whos_watching_tracks_only_the_current_users_stream() {
    use crate::api::state;
    use crate::plugin_api::extensions::all_entries;
    let mut rig = Rig::new();
    state::reset();
    state::ingest(
        "READY",
        r#"{"user":{"id":"100","username":"me"},"users":[{"id":"200","username":"alice"}]}"#,
    );
    let plugin = "WhosWatching";
    rig.builtin(plugin);
    let panel = || {
        all_entries()
            .into_iter()
            .find(|e| e.owner == plugin && e.slot == "header_bar")
            .map(|e| e.meta)
    };
    rig.after(
        "STREAM_CREATE",
        r#"{"stream_key":"guild:g1:v:999","viewer_ids":["200"]}"#,
    );
    assert!(panel().is_none());
    rig.after(
        "STREAM_CREATE",
        r#"{"stream_key":"guild:g1:v:100","viewer_ids":["200","300","100","200"]}"#,
    );
    assert_eq!(panel().unwrap()["tooltip"], "Spectators (2)\nalice\n+1");
    rig.click("header_bar", plugin, plugin, json!({}));
    let node = panel().unwrap()["popout"].clone();
    assert_valid_ui_node(&node, plugin);
    assert_eq!(node["children"][1]["action"], "200");
    rig.after("STREAM_UPDATE", r#"{"stream_key":"guild:g1:v:100","viewer_ids":[]}"#);
    assert_eq!(panel().unwrap()["tooltip"], "No spectators");
    rig.after("STREAM_DELETE", r#"{"stream_key":"guild:g1:v:100"}"#);
    assert!(panel().is_none());
    rig.disable(plugin);
    state::reset();
}

#[test]
fn who_reacted_renders_profiles_and_caches_history() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    let plugin = "WhoReacted";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name WhoReacted\n"))
        .unwrap();
    settings_model::set("plugins.WhoReacted.enabled", true);
    rig.load(
        plugin,
        &[
            "((equicord)=>{\n",
            code,
            r#"
    })({...equicord,
        RestAPI:{...equicord.RestAPI,get:async req=>{
            equicord.storage.set("request",req);
            equicord.storage.set("calls",equicord.storage.get("calls",0)+1);
            return {body:[{id:"77",username:"reactor",avatar:"test"}]};
        }},
        native:{...equicord.native,openUserProfile:id=>equicord.storage.set("profile",id)}
    });"#,
        ]
        .concat(),
    );
    let message = json!({"reactions":[{"emoji":{"name":"party","id":"345"},"count":2}]});
    let node = rig.message_accessory(plugin, 71, 72, message.clone());
    assert_valid_ui_node(&node, plugin);
    let row = &node["children"][0]["children"];
    assert_eq!(row[1]["action"], "77");
    assert_eq!(row[1]["children"][0]["name"], "reactor");
    assert_eq!(row[2]["text"], "+1");
    assert_eq!(
        rig.storage(plugin)["request"]["url"],
        "/channels/71/messages/72/reactions/party%3A345"
    );
    rig.after(
        "equicord:extension-action",
        &json!({"slot":"message_accessory","owner":plugin,"id":plugin,"action":"77","messageId":"72","channelId":"71"})
            .to_string(),
    );
    assert_eq!(rig.storage(plugin)["profile"], "77");
    rig.message_accessory(plugin, 71, 72, message);
    assert_eq!(rig.storage(plugin)["calls"], 1);
    rig.disable(plugin);
    crate::api::state::reset();
}

#[test]
fn voice_message_transcriber_shows_full_cached_history_and_clears_it() {
    let mut rig = Rig::new();
    let plugin = "VoiceMessageTranscriber";
    let text = "long transcript ".repeat(30);
    let dir = rig.home.join("plugins-data");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("VoiceMessageTranscriber.json"),
        json!({"whisperCache":{"123456789012345678":text}}).to_string(),
    )
    .unwrap();
    settings_model::set("plugins.VoiceMessageTranscriber.embed", true);
    settings_model::set("plugins.VoiceMessageTranscriber.maintainHorizontal", true);
    rig.builtin(plugin);
    let node = rig.message_accessory(
        plugin,
        234567890123456789,
        123456789012345678,
        json!({"flags":8192,"attachments":[{"url":"https://example.org/audio.ogg","content_type":"audio/ogg"}]}),
    );
    assert_valid_ui_node(&node, plugin);
    assert_eq!(node["width"], 300);
    assert_eq!(node["children"][0]["text"], text);
    rig.ui_action(plugin, "deleteModalFiles", "clear", None);
    assert_eq!(rig.storage(plugin)["whisperCache"], json!({}));
    settings_model::remove("plugins.VoiceMessageTranscriber.embed");
    settings_model::remove("plugins.VoiceMessageTranscriber.maintainHorizontal");
    crate::api::state::reset();
}

#[test]
fn background_voice_player_seeks_changes_speed_and_releases_the_player() {
    use crate::plugin_api::extensions::{all_entries, visible_for_slot};
    use crate::plugin_api::message_accessories::{POPOVER, resolve_nodes};
    let mut rig = Rig::new();
    crate::api::state::reset();
    let plugin = "VoiceMessagesInBackground";
    settings_model::set("plugins.VoiceMessagesInBackground.enabled", true);
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name VoiceMessagesInBackground\n"))
        .unwrap();
    rig.load(
        plugin,
        &[
            "((equicord)=>{\n",
            code,
            r#"
        })({...equicord, native:{...equicord.native,showToast:()=>{}},audio:{...equicord.audio,createAudioPlayer:()=>({
            play(){equicord.storage.set("paused",false)},pause(){equicord.storage.set("paused",true)},
            duration:Promise.resolve(15),time:Promise.resolve(3),
            seek(time){equicord.storage.set("position",time)},
            set speed(value){equicord.storage.set("speed",value)},
            delete(){equicord.storage.set("deleted",true)}
        })}});
    "#,
        ]
        .concat(),
    );
    let channel = 234567890123456789;
    let id = 123456789012345678;
    let message = json!({"channel_id":channel.to_string(),"id":id.to_string(),"flags":8192,"author":{"id":"100"},"attachments":[{"url":"https://example.org/test.ogg","duration_secs":10}]});
    crate::api::state::ingest("MESSAGE_CREATE", &message.to_string());
    resolve_nodes(POPOVER, channel, id, visible_for_slot(POPOVER));
    rig.pump();
    rig.click(
        "message_popover",
        plugin,
        plugin,
        json!({"channelId":channel.to_string(),"messageId":id.to_string()}),
    );
    let panel = || {
        all_entries()
            .into_iter()
            .find(|e| e.owner == plugin && e.slot == "header_bar")
            .map(|e| e.meta["popout"].clone())
    };
    let node = panel().unwrap();
    assert_valid_ui_node(&node, plugin);
    assert_eq!(node["children"][2]["markers"], json!([0, 15]));
    rig.click("header_bar", plugin, plugin, json!({"action":"toggle"}));
    assert_eq!(rig.storage(plugin)["paused"], true);
    rig.click("header_bar", plugin, plugin, json!({"action":"seek","value":"9.5"}));
    assert_eq!(rig.storage(plugin)["position"], 9.5);
    rig.click("header_bar", plugin, plugin, json!({"action":"speed"}));
    assert_eq!(rig.storage(plugin)["speed"], 1.25);
    rig.click("header_bar", plugin, plugin, json!({"action":"stop"}));
    assert!(panel().is_none());
    assert_eq!(rig.storage(plugin)["deleted"], true);
    crate::api::state::reset();
}

#[test]
fn voice_messages_validate_files_and_only_upload_to_the_confirmed_channel() {
    let mut rig = Rig::new();
    let plugin = "VoiceMessages";
    settings_model::set("plugins.VoiceMessages.enabled", true);
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name VoiceMessages\n"))
        .unwrap();
    rig.load(plugin,&["((equicord,fetch)=>{\n",code,r#"
    })((()=>{
        const store = equicord.storage;
        let channel = "44", step = 0;
        return {...equicord,
            native:{...equicord.native,readClipboard:()=>"",showToast:message=>store.set("toast",message)},
            stores:{...equicord.stores,activeChannelId:()=>channel,me:()=>({id:"10"}),channel:()=>({type:1})},
            files:{...equicord.files,pickFiles:async()=>{
                const bytes = new Uint8Array(76);
                const view = new DataView(bytes.buffer);
                bytes.set(new TextEncoder().encode("OggS"));
                bytes[5]=2; bytes[26]=1; bytes[27]=19;
                bytes.set(new TextEncoder().encode("OpusHead"),28);
                view.setUint16(38,312,true);
                bytes.set(new TextEncoder().encode("OggS"),47);
                bytes[52]=4; bytes[73]=1; bytes[74]=step===1?10:1;
                view.setUint32(53,72312,true);
                return [{name:"sample.ogg",bytes}];
            }},
            RestAPI:{post:async({url,body})=>{
                if(url.endsWith("/attachments")){
                    store.set("reserved",step);
                    return {ok:true,body:{attachments:[{upload_url:"https://example.org/mock",upload_filename:"uploaded"}]}};
                }
                store.set("result",{url,body});
                return {ok:true};
            }},
            ui:{...equicord.ui,modals:{...equicord.ui.modals,open(options){
                channel="44";
                step++;
                Promise.resolve().then(async()=>{
                    await options.onAction("choose");
                    if(step===2) channel="45";
                    await options.onAction("send");
                });
                return {native:true,update:next=>store.set("view",next),close:options.onClose};
            }}}
        };
    })(),async(url,options)=>{
        equicord.storage.set("put",[options.method,options.body.length]);
        return {ok:true};
    });
    "#].concat());
    for _ in 0..2 {
        rig.click(
            "context_menu",
            plugin,
            "vc-send-vmsg",
            json!({"target":"channel-attach","channelId":"44"}),
        );
        assert!(rig.storage(plugin)["reserved"].is_null());
    }
    rig.click(
        "context_menu",
        plugin,
        "vc-send-vmsg",
        json!({"target":"channel-attach","channelId":"44"}),
    );
    let data = rig.storage(plugin);
    assert_eq!(data["reserved"], 3, "{data}");
    assert_eq!(data["put"], json!(["PUT", 76]));
    assert_eq!(data["result"]["url"], "/channels/44/messages");
    let body = &data["result"]["body"];
    assert_eq!(body["flags"], 8192);
    assert_eq!(body["content"], "");
    assert_eq!(body["attachments"][0]["duration_secs"], 1.5);
    assert_eq!(body["attachments"][0]["uploaded_filename"], "uploaded");
}

#[test]
fn voice_channel_log_updates_open_pages_and_uses_soundboard_settings() {
    let mut rig = Rig::new();
    let plugin = "VoiceChannelLog";
    settings_model::set("plugins.VoiceChannelLog.enabled", true);
    settings_model::put("plugins.VoiceChannelLog.soundboardVolume", json!(0.3));
    settings_model::put("plugins.VoiceChannelLog.soundboardFileType", json!(".wav"));
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name VoiceChannelLog\n"))
        .unwrap();
    rig.load(
        plugin,
        &[
            "((equicord)=>{\n",
            code,
            r#"
    })({...equicord,stores:{...equicord.stores,me:()=>({id:"100"}),voiceState:()=>({channel_id:"22"})},
        audio:{...equicord.audio,playAudio:(url,opts)=>equicord.storage.set("volume",opts.volume)},
        native:{...equicord.native,downloadToDownloads:(url,name)=>equicord.storage.set("save",name)},
        ui:{...equicord.ui,modals:{...equicord.ui.modals,open(opts){
            let page = 0;
            return {native:true,close:opts.onClose,update(view){
                const row = view.body.children.find(item=>item.type==="row");
                equicord.storage.set("entry",row);
                if (page===0 && view.footer.some(b=>b.action==="older")) {
                    page++;
                    opts.onAction("older");
                    opts.onAction("play:1");
                    opts.onAction("save:1");
                }
            }};
        }}}});
    "#,
        ]
        .concat(),
    );
    for id in 1..=80 {
        rig.after(
            "VOICE_CHANNEL_EFFECT_SEND",
            &json!({"user_id":"101","channel_id":"22","sound_id":id.to_string(),"emoji":{"id":"888"}}).to_string(),
        );
    }
    assert_eq!(rig.storage(plugin)["entries"].as_array().unwrap().len(), 80);
    rig.after("equicord:render-header-bar", "{}");
    rig.click("header_bar", plugin, plugin, json!({}));
    rig.after(
        "VOICE_CHANNEL_EFFECT_SEND",
        r#"{"user_id":"101","channel_id":"22","sound_id":"81"}"#,
    );
    let data = rig.storage(plugin);
    assert_eq!(data["volume"], 30);
    assert_eq!(data["save"], "1.wav");
    let row = &data["entry"];
    assert_valid_ui_node(row, plugin);
    assert_eq!(
        row["children"][2]["src"],
        "https://cdn.discordapp.com/emojis/888.png?size=32"
    );
    assert_eq!(row["children"][3]["action"], "play:1");
    settings_model::remove("plugins.VoiceChannelLog.soundboardVolume");
    settings_model::remove("plugins.VoiceChannelLog.soundboardFileType");
}

#[test]
fn voice_channel_log_voice_rejoin_auto_dnd_and_streamer_mode() {
    let mut rig = Rig::new();
    static TOASTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    TOASTS.lock().unwrap().clear();
    plugins::natives::register("showToast", |args| {
        TOASTS
            .lock()
            .unwrap()
            .push(args[0].as_str().unwrap_or_default().to_owned());
        Ok(Value::Null)
    });

    // VoiceChannelLog
    rig.builtin("VoiceChannelLog");
    rig.after("READY", r#"{"guilds":[{"channels":[{"id":"vc1","name":"Lounge"}],"members":[{"user":{"id":"200","username":"Alice"}}]}]}"#);
    rig.after(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"200","channel_id":"vc1","self_video":false,"self_stream":false}"#,
    );
    rig.after(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"200","channel_id":"vc1","self_video":true,"self_stream":true}"#,
    );
    let entries = rig.storage("VoiceChannelLog")["entries"].as_array().unwrap().clone();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0]["kind"], "join");
    assert_eq!(entries[1]["kind"], "video");
    assert_eq!(entries[2]["kind"], "stream");
    plugins::unregister("VoiceChannelLog");

    // VoiceRejoin: saves active session and rejoins on next READY if channel occupied
    let _ = crate::api::gateway::drain_queued_sends();
    rig.builtin("VoiceRejoin");
    rig.after("READY", r#"{"user":{"id":"100"}}"#);
    rig.after(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"100","channel_id":"vc1","guild_id":"g1"}"#,
    );
    assert_eq!(rig.storage("VoiceRejoin")["lastVoiceSession"]["channelId"], "vc1");
    assert_eq!(rig.storage("VoiceRejoin")["lastVoiceSession"]["userId"], "100");
    crate::api::state::ingest("CHANNEL_CREATE", r#"{"id":"vc1","guild_id":"g1","type":2}"#);
    rig.after(
        "READY",
        r#"{"user":{"id":"999"},"guilds":[{"voice_states":[{"user_id":"200","channel_id":"vc1"}]}]}"#,
    );
    rig.engine.fire_all_timers();
    assert!(crate::api::gateway::drain_queued_sends().is_empty());
    rig.after(
        "READY",
        r#"{"user":{"id":"100"},"guilds":[{"voice_states":[{"user_id":"200","channel_id":"vc1"}]}]}"#,
    );
    rig.engine.fire_all_timers();
    assert!(crate::api::gateway::drain_queued_sends().iter().any(|s| {
        let v: Value = serde_json::from_str(s).unwrap();
        v["op"] == 4 && v["d"]["channel_id"] == "vc1" && v["d"]["guild_id"] == "g1"
    }));
    crate::api::state::ingest("CHANNEL_CREATE", r#"{"id":"dm1","type":1}"#);
    rig.after("VOICE_STATE_UPDATE", r#"{"user_id":"100","channel_id":"dm1"}"#);
    rig.after("READY", r#"{"user":{"id":"100"},"private_channels":[{"id":"dm1"}]}"#);
    let call = r#"{"channel_id":"dm1","voice_states":[{"user_id":"200","channel_id":"dm1"}]}"#;
    rig.after("CALL_CREATE", call);
    crate::api::state::ingest("VOICE_STATE_UPDATE", r#"{"user_id":"200","channel_id":"dm1"}"#);
    rig.after("CALL_DELETE", r#"{"channel_id":"dm1"}"#);
    rig.engine.fire_all_timers();
    assert!(crate::api::gateway::drain_queued_sends().is_empty());
    assert!(rig.storage("VoiceRejoin")["lastVoiceSession"].is_null());
    plugins::unregister("VoiceRejoin");
    crate::api::state::reset();

    // AutoDNDWhilePlaying: game activity sets DND, stopping restores online
    let rest = rig.record_rest();
    settings_model::put("plugins.AutoDNDWhilePlaying.statusToSet", json!("dnd"));
    rig.builtin("AutoDNDWhilePlaying");
    crate::plugin_api::user_settings::ingest("READY", &json!({ "user_settings_proto": "WgoKCAoGb25saW5l" }));
    rig.after(
        "READY",
        r#"{"user":{"id":"100"},"sessions":[{"status":"online","activities":[]}]}"#,
    );
    rig.after(
        "PRESENCE_UPDATE",
        r#"{"user":{"id":"100"},"status":"online","activities":[{"type":0,"name":"Elden Ring"}]}"#,
    );
    rig.after(
        "PRESENCE_UPDATE",
        r#"{"user":{"id":"100"},"status":"dnd","activities":[]}"#,
    );
    rig.pump();
    {
        let calls = rest.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0]["body"]["settings"], "WgcKBQoDZG5k");
        assert_eq!(calls[1]["body"]["settings"], "WgoKCAoGb25saW5l");
    }
    plugins::unregister("AutoDNDWhilePlaying");
}

#[test]
fn friend_tags_searches_friends_and_dms_in_the_frequent_switcher() {
    let mut rig = Rig::new();
    let plugin = "FrequentQuickSwitcher";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name FrequentQuickSwitcher\n"))
        .unwrap();
    settings_model::set("plugins.FrequentQuickSwitcher.enabled", true);
    rig.load(
        plugin,
        &[
            "((equicord) => {\n",
            code,
            r#"
        })({...equicord,
            PluginManager: {...equicord.PluginManager, isPluginEnabled: name => name === "FriendTags"},
            dataStore: {...equicord.dataStore, get: async key => key === "vc-friendtags-tags"
                ? JSON.stringify([{tagName:"Game", userIds:["1", "2", "3"]},{tagName:"Team", userIds:["1","4"]},
                    {tagName:"Gamers", userIds:["5"]}]) : {}},
            stores: {...equicord.stores,
                friends: () => [{id:"1"},{id:"4"},{id:"5"}],
                channels: () => [{id:"12",type:1,recipient_ids:["2"]}],
                user: id => ({username:"User " + id}),
                frecency: () => ({})
            },
            RestAPI: {post: async () => {throw new Error("unexpected DM creation");}},
            native: {...equicord.native, openChannel: id => equicord.storage.set("opened",id)},
            ui: {...equicord.ui, modals:{...equicord.ui.modals, open(opts) {
                Promise.resolve().then(() => opts.onAction("query", "&game &TEAM"));
                return {close:opts.onClose,update({body}) {
                    const rows = body.children[1].children.map(row => row.action);
                    if (!rows.includes("dm:2")) return;
                    equicord.storage.set("results",rows);
                    opts.onAction("dm:2");
                }};
            }}}
        });"#,
        ]
        .concat(),
    );
    rig.pump();
    rig.click("header_bar", plugin, plugin, json!({}));
    let saved = rig.storage(plugin);
    assert_eq!(saved["results"], json!(["dm:1", "dm:2", "dm:4"]));
    assert_eq!(saved["opened"], "12");
}

#[test]
fn frequent_quick_switcher_ranks_synced_visits_and_keeps_the_active_filter() {
    let mut rig = Rig::new();
    let plugin = "FrequentQuickSwitcher";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name FrequentQuickSwitcher\n"))
        .unwrap();
    settings_model::set("plugins.FrequentQuickSwitcher.enabled", true);
    rig.load(
        plugin,
        &[
            "((equicord) => {\n",
            code,
            r#"
        })({...equicord,
            dataStore: {...equicord.dataStore, get: async () => ({"100000000000000001":10,"100000000000000002":2})},
            stores: {...equicord.stores,
                channel: id => id === "missing" ? undefined : {name:id === "other" ? "Other" : "Test " + id},
                frecency: () => undefined,
                loadFrecency: async () => ({guildAndChannelFrecency:{guildAndChannels:{
                    "100000000000000001":{totalUses:1}, "100000000000000003":{totalUses:40},
                    missing:{totalUses:90}, other:{totalUses:50}
                }}})
            },
            ui: {...equicord.ui, modals:{...equicord.ui.modals, open(opts) {
                equicord.storage.set("initial", opts.body.children[1].children[0].action);
                Promise.resolve().then(() => opts.onAction("query", "TeST"));
                return {update({body}) {
                    equicord.storage.set("rows",body.children[1].children.map(row => row.action));
                }};
            }}}
        });"#,
        ]
        .concat(),
    );
    rig.pump();
    let key = r#"{"key":"k","code":"KeyK","ctrl":true,"textInputFocused":false}"#;
    assert!(matches!(rig.before("equicord:keydown", key), Some(Verdict::Drop)));
    rig.pump();
    let saved = rig.storage(plugin);
    assert_eq!(saved["initial"], "open:100000000000000001");
    assert_eq!(
        saved["rows"],
        json!([
            "open:100000000000000003",
            "open:100000000000000002",
            "open:100000000000000001"
        ])
    );
}

#[test]
fn message_fetch_timer_in_role_save_favorite_gifs_and_song_link() {
    let mut rig = Rig::new();
    static TOASTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    TOASTS.lock().unwrap().clear();
    plugins::natives::register("showToast", |args| {
        TOASTS
            .lock()
            .unwrap()
            .push(args[0].as_str().unwrap_or_default().to_owned());
        Ok(Value::Null)
    });

    // InRole
    TOASTS.lock().unwrap().clear();
    rig.builtin("InRole");
    let in_role_guild = json!({
        "id": "g_inrole",
        "name": "InRole",
        "channels": [{ "id": "c_inrole", "guild_id": "g_inrole", "name": "general", "type": 0 }],
        "roles": [{ "id": "500", "name": "Moderators" }],
        "members": [
            { "user": { "id": "200", "username": "Alice" }, "roles": ["500"] },
            { "user": { "id": "300", "username": "Bob" }, "roles": [] }
        ]
    });
    crate::api::state::ingest("GUILD_CREATE", &in_role_guild.to_string());
    rig.after(
        "READY",
        &json!({
            "guilds": [in_role_guild, {"id":"other"}],
            "merged_members": [
                [{"user_id":"400","nick":"Carol","roles":["500"]}],
                [{"user_id":"600","nick":"Dave","roles":["500"]}]
            ]
        })
        .to_string(),
    );
    rig.after(
        "GUILD_MEMBER_UPDATE",
        r#"{"guild_id":"g_inrole","user_id":"400","nick":"Caroline"}"#,
    );
    let cmd = json!({ "channelId": "c_inrole", "content": "/inrole <@&500>", "nonce": "1" }).to_string();
    rig.after(
        "MESSAGE_CREATE",
        r#"{"guild_id":"g_inrole","author":{"id":"400","username":"Carol"},"member":{"roles":["500"]}}"#,
    );
    rig.after(
        "GUILD_MEMBER_UPDATE",
        r#"{"guild_id":"g_inrole","user_id":"200","nick":"Temporary"}"#,
    );
    rig.after(
        "GUILD_MEMBER_UPDATE",
        r#"{"guild_id":"g_inrole","user_id":"200","nick":null}"#,
    );
    assert!(matches!(rig.before("equicord:send", &cmd), Some(Verdict::Drop)));
    let (sender, tasks) = channel::<Task>();
    let close = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(30));
        drop(sender);
    });
    rig.engine.run(&tasks);
    close.join().unwrap();
    let body = crate::components::plugin_modal::OPENED
        .lock()
        .unwrap()
        .iter()
        .map(Value::to_string)
        .find(|body| body.contains("inrole-members"))
        .expect("InRole should open the members modal");
    assert!(
        body.contains("Alice") && body.contains("Caroline") && body.contains("user_mention"),
        "{body}"
    );
    assert!(!body.contains("Bob") && !body.contains("Dave"), "{body}");
    plugins::unregister("InRole");

    // SaveFavoriteGIFs
    let fetched = std::sync::Arc::new(Mutex::new(Vec::<Value>::new()));
    let sink = fetched.clone();
    crate::api::rest::set_test_mock(Some(move |req: &Value| {
        sink.lock().unwrap().push(req.clone());
        let text = json!({ "settings": "EiYKJAoPaHR0cHM6Ly9hLmdpZi9iEhEIAhILaHR0cHM6Ly9hLmIoAQ==" }).to_string();
        Ok(crate::api::rest::Response {
            status: 200,
            headers: std::collections::BTreeMap::new(),
            bytes: text.as_bytes().to_vec(),
            text,
        })
    }));
    rig.builtin("SaveFavoriteGIFs");
    rig.load(
        "TestFrecency",
        r#"equicord.definePlugin({
            async start() {
                equicord.storage.set("before", equicord.stores.frecency() ?? null);
                await equicord.stores.loadFrecency();
                const value = await equicord.stores.loadFrecency();
                equicord.storage.set("gifs", value.favoriteGifs.gifs);
            },
        })"#,
    );
    rig.pump();
    assert_eq!(rig.storage("TestFrecency")["before"], Value::Null);
    assert_eq!(
        rig.storage("TestFrecency")["gifs"],
        json!({ "https://a.gif/b": { "format": 2, "src": "https://a.b", "width": 0, "height": 0, "order": 1 } })
    );
    assert_eq!(fetched.lock().unwrap().len(), 1);
    assert_eq!(fetched.lock().unwrap()[0]["path"], "/users/@me/settings-proto/2");
    crate::api::state::ingest(
        "USER_SETTINGS_PROTO_UPDATE",
        &json!({ "settings": { "type": 2, "proto": "EgA=" }, "partial": true }).to_string(),
    );
    assert_eq!(
        crate::plugin_api::frecency::current(),
        r#"{"favoriteGifs":{"gifs":{},"hideTooltip":false},"favoriteEmojis":{"emojis":[]},"guildAndChannelFrecency":{"guildAndChannels":{}}}"#
    );
    plugins::unregister("TestFrecency");
    plugins::unregister("SaveFavoriteGIFs");

    // SongLink (mocked api.song.link -> /songlink REST post + UI toggle + incoming embed)
    let posted = std::sync::Arc::new(Mutex::new(Vec::<Value>::new()));
    let sink = posted.clone();
    crate::api::rest::set_test_mock(Some(move |req: &Value| {
        let path = req["path"].as_str().unwrap_or("");
        if path.starts_with("https://api.song.link/") {
            let text = json!({
                "entityUniqueId": "SPOTIFY::1",
                "pageUrl": "https://song.link/s/1",
                "entitiesByUniqueId": { "SPOTIFY::1": { "title": "Track One", "artistName": "Artist" } },
                "linksByPlatform": {
                    "spotify": { "url": "https://open.spotify.com/track/1" },
                    "appleMusic": { "url": "https://music.apple.com/song/1" }
                }
            })
            .to_string();
            return Ok(crate::api::rest::Response {
                status: 200,
                headers: std::collections::BTreeMap::new(),
                bytes: text.as_bytes().to_vec(),
                text,
            });
        }
        sink.lock().unwrap().push(req.clone());
        Ok(crate::api::rest::Response {
            status: 200,
            headers: std::collections::BTreeMap::new(),
            bytes: b"{}".to_vec(),
            text: "{}".to_owned(),
        })
    }));
    rig.builtin("SongLink");
    let song = || {
        let entries = crate::plugin_api::extensions::visible_for_slot("message_accessory");
        crate::plugin_api::message_accessories::resolve(88, 99, entries, || {
            Some("https://open.spotify.com/track/2".to_owned())
        })
        .into_iter()
        .filter_map(|child| child.entry)
        .find(|entry| entry.owner == "SongLink")
    };
    assert!(song().is_none());
    rig.pump();
    let card = song().expect("resolved song accessory");
    let buttons = &card.meta["node"]["children"][0]["children"][1]["children"];
    let buttons = buttons.as_array().unwrap();
    assert_eq!(buttons.len(), 2);
    for provider in ["spotify", "appleMusic"] {
        let image = format!("equicord/songlink/{provider}.png");
        assert!(crate::components::artwork::has(&image));
        assert!(buttons.iter().any(|button| button["image"] == image
            && button["action"] == format!("{provider} https://open.spotify.com/track/2")));
    }
    let sl_tree = rig.render_ui("SongLink", "servicesComponent").expect("SongLink UI");
    assert_valid_ui_node(&sl_tree, "SongLink.servicesComponent");
    let sl_cmd = json!({ "channelId": "88", "content": "/musiclink https://open.spotify.com/track/1", "nonce": "1" })
        .to_string();
    assert!(matches!(rig.before("equicord:send", &sl_cmd), Some(Verdict::Drop)));
    rig.engine.fire_all_timers();
    rig.pump();
    {
        let calls = posted.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["path"], "/channels/88/messages");
        let content = calls[0]["body"]["content"].as_str().unwrap();
        assert!(
            content.contains("Track One") && content.contains("Apple Music"),
            "{content}"
        );
    }
    plugins::unregister("SongLink");
    crate::api::rest::clear_test_mock();
}

#[test]
fn fake_nitro_marks_local_media_and_preserves_unrelated_images() {
    let mut rig = Rig::new();
    let plugin = "FakeNitro";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name FakeNitro\n"))
        .unwrap();
    settings_model::set("plugins.FakeNitro.enabled", true);
    rig.load(
        plugin,
        &[
            "((equicord) => {\n",
            code,
            r#"
            })({...equicord, messages: {...equicord.messages, updateMessage(channel, id, patch) {
                equicord.storage.set(id, patch);
                return true;
            }}});"#,
        ]
        .concat(),
    );
    let url = "https://cdn.discordapp.com/emojis/123.gif?name=wave";
    let other = json!({"type":"image","url":"https://cdn.discordapp.com/emojis/456.png"});
    let message = json!({"content":url,"embeds":[{"type":"image","url":url},other]});
    let notice = rig.message_accessory(plugin, 51, 52, message);
    assert!(notice["text"].as_str().unwrap().contains("FakeNitro"));
    assert_eq!(
        rig.storage(plugin)["52"],
        json!({"content":"<a:wave:123>","embeds":[other]})
    );
    let sticker = "https://media.discordapp.net/stickers/789.png?name=wave";
    let data = json!({"id":"53","channel_id":"51","content":sticker});
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_CREATE", &data.to_string()) else {
        panic!("missing sticker");
    };
    let converted: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(converted["sticker_items"][0]["id"], "789");
    assert_eq!(rig.message_accessory(plugin, 51, 53, converted), notice);
    assert!(rig.storage(plugin)["53"].is_null());
    let edit = json!({"id":"53","channel_id":"51","content":"https://example.invalid/emojis/123.png"});
    assert!(matches!(
        rig.before("MESSAGE_UPDATE", &edit.to_string()),
        Some(Verdict::Pass)
    ));
}

#[test]
fn invisible_chat_fake_nitro_message_link_embeds_valid_user_valid_reply_and_show_me_your_name() {
    let mut rig = Rig::new();

    // InvisibleChat: a hidden message is decrypted by gatewayBefore.MESSAGE_CREATE
    rig.builtin("InvisibleChat");
    let bits: String = "IC1:top secret"
        .bytes()
        .enumerate()
        .map(|(i, byte)| byte ^ b"password"[i % 8] ^ (i * 31) as u8)
        .flat_map(|byte| {
            (0..8)
                .rev()
                .map(move |bit| if byte >> bit & 1 == 1 { '\u{200d}' } else { '\u{200c}' })
        })
        .collect();
    let encrypted = format!("hello\u{2060}{bits}\u{2061} world");
    let inc = json!({ "content": encrypted, "embeds": [] }).to_string();
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_CREATE", &inc) else {
        panic!("expected InvisibleChat decryption embed");
    };
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["embeds"][0]["title"], "Decrypted Message");
    assert_eq!(parsed["embeds"][0]["description"], "top secret");
    plugins::unregister("InvisibleChat");

    // FakeNitro: rewrites external & animated emojis on send, stickers on REST POST
    rig.builtin("FakeNitro");
    rig.after(
        "READY",
        r#"{"user":{"id":"100","premium_type":0},"guilds":[{"id":"g1","channels":[{"id":"1"}],"emojis":[{"id":"111","name":"local"}],"stickers":[{"id":"999","name":"Wave"}]},{"id":"g2","stickers":[{"id":"888","name":"External"}]}]}"#,
    );
    let sent = rig.send("hi <:local:111> <:ext:222> <a:spin:333>");
    assert!(sent.contains("<:local:111>"), "local static emoji kept: {sent}");
    assert!(
        sent.contains("[ext](https://cdn.discordapp.com/emojis/222.webp?size=48"),
        "{sent}"
    );
    assert!(
        sent.contains("[spin](https://cdn.discordapp.com/emojis/333.gif?size=48"),
        "{sent}"
    );
    // Same-guild sticker ("999") and uncached/standard free sticker ("777") stay untouched;
    // known cross-guild sticker ("888") is rewritten to a CDN URL.
    let local_sticker_req =
        json!({ "method": "POST", "url": "/channels/1/messages", "body": { "content": "", "sticker_ids": ["999"] } })
            .to_string();
    match rig.before("equicord:rest-before", &local_sticker_req) {
        Some(Verdict::Pass) => {}
        Some(Verdict::Replace(out)) => {
            let parsed: Value = serde_json::from_str(&out).unwrap();
            assert_eq!(parsed["body"]["sticker_ids"], json!(["999"]));
            assert_eq!(parsed["body"]["content"], "");
        }
        _ => panic!("expected local sticker to stay untouched"),
    }
    let free_sticker_req =
        json!({ "method": "POST", "url": "/channels/1/messages", "body": { "content": "", "sticker_ids": ["777"] } })
            .to_string();
    match rig.before("equicord:rest-before", &free_sticker_req) {
        Some(Verdict::Pass) => {}
        Some(Verdict::Replace(out)) => {
            let parsed: Value = serde_json::from_str(&out).unwrap();
            assert_eq!(parsed["body"]["sticker_ids"], json!(["777"]));
            assert_eq!(parsed["body"]["content"], "");
        }
        _ => panic!("expected uncached/free sticker to stay untouched"),
    }
    let sticker_req =
        json!({ "method": "POST", "url": "/channels/1/messages", "body": { "content": "", "sticker_ids": ["888"] } })
            .to_string();
    let Some(Verdict::Replace(out)) = rig.before("equicord:rest-before", &sticker_req) else {
        panic!("expected FakeNitro sticker rewrite");
    };
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert!(parsed["body"].get("sticker_ids").is_none());
    assert!(
        parsed["body"]["content"]
            .as_str()
            .unwrap()
            .contains("stickers/888.png?size=160")
    );
    plugins::unregister("FakeNitro");

    // MessageLinkEmbeds + ValidUser + ValidReply
    crate::api::rest::set_test_mock(Some(|req: &Value| {
        let path = req["path"].as_str().unwrap_or("");
        let text = if path == "/users/777777777777777777" {
            json!({ "id": "777777777777777777", "username": "resolved_user" }).to_string()
        } else if path.contains("/channels/100000000000000010/messages") {
            json!([{ "id": "100000000000000099", "channel_id": "100000000000000010", "author": { "id": "200", "username": "Alice" }, "content": "original linked msg" }]).to_string()
        } else {
            "{}".to_owned()
        };
        Ok(crate::api::rest::Response {
            status: 200,
            headers: std::collections::BTreeMap::new(),
            bytes: text.as_bytes().to_vec(),
            text,
        })
    }));
    crate::api::state::ingest("USER_UPDATE", r#"{"id":"100"}"#);
    crate::api::state::ingest(
        "GUILD_CREATE",
        r#"{"id":"100000000000000001","owner_id":"100","channels":[{"id":"100000000000000010","type":0}]}"#,
    );
    rig.builtin("MessageLinkEmbeds");
    rig.builtin("ValidUser");
    rig.builtin("ValidReply");
    // 1st message triggers prefetches; pump resolves them; 2nd message gets hydrated immediately
    let linked_msg = json!({
        "id": "100000000000000100",
        "channel_id": "100000000000000010",
        "author": { "id": "300", "username": "Bob" },
        "content": "look https://discord.com/channels/100000000000000001/100000000000000010/100000000000000099 and <@777777777777777777>",
        "mentions": [],
        "embeds": [],
        "message_reference": { "channel_id": "100000000000000010", "message_id": "100000000000000099" }
    })
    .to_string();
    let _ = rig.before("MESSAGE_CREATE", &linked_msg);
    rig.pump();
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_CREATE", &linked_msg) else {
        panic!("expected hydrated user mention and reply");
    };
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["embeds"], json!([]));
    assert_eq!(parsed["mentions"][0]["username"], "resolved_user");
    assert_eq!(parsed["referenced_message"]["content"], "original linked msg");
    let preview = rig.message_accessory("MessageLinkEmbeds", 100000000000000010, 100000000000000100, parsed);
    assert_eq!(preview["children"][0]["children"][1]["text"], "original linked msg");
    let message = crate::api::state::query("message", "100000000000000010", "100000000000000100");
    assert_eq!(message["embeds"], json!([]));
    assert_valid_ui_node(
        &rig.render_ui("MessageLinkEmbeds", "clearMessageCache").unwrap(),
        "MessageLinkEmbeds.clearMessageCache",
    );
    for p in ["MessageLinkEmbeds", "ValidUser", "ValidReply"] {
        plugins::unregister(p);
    }
    crate::api::rest::clear_test_mock();

    // ShowMeYourName
    rig.builtin("ShowMeYourName");
    let msg = json!({
        "author": { "id": "200", "username": "jdoe", "global_name": "John" },
        "member": { "nick": "Johnny" }
    })
    .to_string();
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_CREATE", &msg) else {
        panic!("expected ShowMeYourName rewrite");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap()["member"]["nick"],
        "Johnny [John] (@jdoe)"
    );
    plugins::unregister("ShowMeYourName");
}

#[test]
fn show_me_your_name_formats_history_once_and_respects_changed_nicknames() {
    use crate::api::state;
    let mut rig = Rig::new();
    state::reset();
    rig.builtin("ShowMeYourName");
    let alice = json!({"id":"11","username":"ali","global_name":"Alice"});
    let msg = json!({"id":"444","channel_id":"22","author":alice,"member":{"nick":"Al"},"content":"untouched",
        "mentions":[{"id":"12","username":"bob","global_name":"Robert"}],"referenced_message":{"author":alice}});
    state::ingest("MESSAGE_CREATE", &msg.to_string());
    let mut live = msg.clone();
    live["id"] = json!("445");
    let Some(Verdict::Replace(live)) = rig.before("MESSAGE_CREATE", &live.to_string()) else {
        panic!("unformatted message")
    };
    state::ingest("MESSAGE_CREATE", &live);
    for _ in 0..2 {
        rig.after("equicord:messages-loaded", r#"{"channelId":"22"}"#);
    }
    for id in ["444", "445"] {
        let result = state::query("message", "22", id);
        assert_eq!(result["member"]["nick"], "Al [Alice] (@ali)");
        assert_eq!(result["mentions"][0]["global_name"], "Robert (@bob)");
        assert_eq!(result["referenced_message"]["author"]["global_name"], "Alice (@ali)");
        assert_eq!(result["content"], "untouched");
    }
    state::ingest(
        "MESSAGE_UPDATE",
        r#"{"id":"444","channel_id":"22","member":{"nick":"A"}}"#,
    );
    rig.after("equicord:messages-loaded", r#"{"channelId":"22"}"#);
    assert_eq!(
        state::query("message", "22", "444")["member"]["nick"],
        "A [Alice] (@ali)"
    );
    state::reset();
}

#[test]
fn message_translate_switches_display_modes_without_rewriting_history() {
    use crate::api::{gateway, rest, state};
    use crate::plugin_api::{extensions, message_accessories};
    use std::sync::atomic::{AtomicUsize, Ordering};
    static REQUESTS: AtomicUsize = AtomicUsize::new(0);
    let mut rig = Rig::new();
    let plugin = "MessageTranslate";
    let channel = 100000000000000010u64;
    let id = 111111111111111123u64;
    let mode = "plugins.MessageTranslate.showOriginal";
    settings_model::put(mode, json!("no-orig"));
    gateway::enable_local();
    rest::set_test_mock(Some(|req: &Value| {
        REQUESTS.fetch_add(1, Ordering::Relaxed);
        assert!(req["path"].as_str().unwrap().contains("q=bonjour"));
        let text = json!({"src":"fr","sentences":[{"trans":"hello"}]}).to_string();
        Ok(rest::Response {
            status: 200,
            headers: Default::default(),
            bytes: text.as_bytes().to_vec(),
            text,
        })
    }));
    state::ingest(
        "MESSAGE_CREATE",
        &json!({"id":id.to_string(),"channel_id":channel.to_string(),"author":{"id":"200"},"content":" bonjour "})
            .to_string(),
    );
    rig.builtin(plugin);
    let render = |rig: &mut Rig| {
        let entries = extensions::visible_for_slot("message_accessory");
        let rows = message_accessories::resolve(channel, id, entries, || None);
        rig.pump();
        rows.into_iter()
            .filter_map(|row| row.entry)
            .find(|entry| entry.owner == plugin)
            .map(|entry| entry.meta["node"].clone())
    };
    let content = || {
        let frame = gateway::next_local_frame().unwrap();
        let event: Value = serde_json::from_slice(&frame.bytes).unwrap();
        assert_eq!(event["t"], "MESSAGE_UPDATE");
        event["d"]["content"].clone()
    };
    render(&mut rig);
    render(&mut rig);
    let indicator = render(&mut rig).unwrap();
    assert_eq!(indicator["children"][0]["text"], "translated from fr");
    assert_eq!(content(), "hello");
    assert_eq!(
        state::query("message", &channel.to_string(), &id.to_string())["content"],
        " bonjour "
    );
    for (choice, expected) in [("orig-in-subtext", " bonjour "), ("trans-in-subtext", "hello")] {
        settings_model::put(mode, json!(choice));
        rig.engine.handle(Task::Setting(mode.to_owned()));
        render(&mut rig);
        let node = render(&mut rig).unwrap();
        assert_eq!(node["children"][0]["children"][1]["text"], expected);
    }
    assert_eq!(content(), " bonjour ");
    settings_model::put(mode, json!("no-orig"));
    rig.engine.handle(Task::Setting(mode.to_owned()));
    assert_eq!(content(), "hello");
    rig.disable(plugin);
    assert_eq!(content(), " bonjour ");
    assert_eq!(REQUESTS.load(Ordering::Relaxed), 1);
    assert!(!state::patch_message(
        &channel.to_string(),
        &id.to_string(),
        &json!({"__equicordDisplayContent":{"original":"prior edit","text":"stale"}})
    ));
    assert!(!gateway::has_local_frames());
    gateway::disable_local();
    settings_model::remove(mode);
    rest::clear_test_mock();
    state::reset();
}

#[test]
fn valid_user_resolves_one_mention_across_history_and_skips_edited_messages() {
    use crate::api::state;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let mut rig = Rig::new();
    state::reset();
    let plugin = "ValidUser";
    let channel = 100000000000000010;
    let id = 100000000000000101;
    let user = "777777777777777773";
    crate::api::rest::set_test_mock(Some(|request: &Value| {
        assert_eq!(request["path"], "/users/777777777777777773");
        CALLS.fetch_add(1, Ordering::Relaxed);
        let text = json!({"id":"777777777777777773","username":"resolved"}).to_string();
        Ok(crate::api::rest::Response {
            status: 200,
            headers: Default::default(),
            bytes: text.as_bytes().to_vec(),
            text,
        })
    }));
    rig.builtin(plugin);
    let message = json!({"content":format!("<@{user}> <@!{user}>"),"mentions":[{"id":user}]});
    for parent in [id, id + 1] {
        let node = rig.message_accessory(plugin, channel, parent, message.clone());
        assert_valid_ui_node(&node, plugin);
        assert_eq!(node["children"].as_array().unwrap().len(), 1);
        assert_eq!(node["children"][0]["children"][0]["hoverMessageId"], user);
    }
    assert_eq!(CALLS.load(Ordering::Relaxed), 0);
    state::ingest(
        "MESSAGE_UPDATE",
        &json!({"channel_id":channel.to_string(),"id":(id+1).to_string(),"content":"edited","mentions":[]}).to_string(),
    );
    rig.after("equicord:mention-hover", &json!({"userId":user}).to_string());
    rig.pump();
    assert_eq!(CALLS.load(Ordering::Relaxed), 1);
    assert_eq!(
        state::query("message", &channel.to_string(), &id.to_string())["mentions"],
        json!([{"id":user,"username":"resolved"}])
    );
    assert_eq!(
        state::query("message", &channel.to_string(), &(id + 1).to_string())["mentions"],
        json!([])
    );
    state::reset();
}

#[test]
fn valid_reply_fetches_history_on_hover_and_remembers_deleted_targets() {
    use crate::api::state;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let mut rig = Rig::new();
    state::reset();
    let channel = 100000000000000010;
    let parent = 100000000000000100;
    let plugin = "ValidReply";
    crate::api::rest::set_test_mock(Some(|request: &Value| {
        assert!(
            request["path"]
                .as_str()
                .unwrap()
                .contains("/channels/100000000000000010/messages")
        );
        CALLS.fetch_add(1, Ordering::Relaxed);
        let text =
            json!([{"id":"100000000000000099","channel_id":"100000000000000010","content":"original"}]).to_string();
        Ok(crate::api::rest::Response {
            status: 200,
            headers: Default::default(),
            bytes: text.as_bytes().to_vec(),
            text,
        })
    }));
    rig.builtin(plugin);
    let message = json!({"message_reference":{"message_id":"100000000000000099"}});
    let node = rig.message_accessory(plugin, channel, parent, message.clone());
    assert_valid_ui_node(&node, plugin);
    assert_eq!(node["children"][0]["hoverMessageId"], parent.to_string());
    assert_eq!(CALLS.load(Ordering::Relaxed), 0);
    for _ in 0..2 {
        rig.after(
            "equicord:reply-hover",
            &json!({"messageId":parent.to_string()}).to_string(),
        );
    }
    rig.pump();
    let loaded = state::query("message", &channel.to_string(), &parent.to_string());
    assert_eq!(loaded["referenced_message"]["content"], "original");
    assert_eq!(CALLS.load(Ordering::Relaxed), 1);
    rig.after(
        "MESSAGE_DELETE",
        r#"{"channel_id":"100000000000000010","id":"100000000000000099"}"#,
    );
    let deleted = rig.message_accessory(plugin, channel, parent + 1, message);
    assert_eq!(deleted["text"], "Original message deleted");
    state::reset();
}

#[test]
fn message_link_tooltips_load_on_hover_and_use_reply_and_forward_content() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let mut rig = Rig::new();
    let plugin = "MessageLinkTooltip";
    let channel = 100000000000000010;
    crate::api::state::ingest("CHANNEL_CREATE", r#"{"id":"100000000000000010","type":1}"#);
    crate::api::rest::set_test_mock(Some(|_: &Value| {
        CALLS.fetch_add(1, Ordering::Relaxed);
        let text = json!([{"id":"100000000000000098","channel_id":"100000000000000010","author":{"username":"Bob"},"content":"hello ||hidden||"}]).to_string();
        Ok(crate::api::rest::Response {
            status: 200,
            headers: Default::default(),
            bytes: text.as_bytes().to_vec(),
            text,
        })
    }));
    let key = "plugins.MessageLinkTooltip.display";
    settings_model::put(key, json!("cozy"));
    rig.builtin(plugin);
    let message = json!({
        "author":{"id":"1"},
        "content":"https://discord.com/channels/@me/100000000000000010/100000000000000098 https://discord.com/channels/@me/100000000000000011/100000000000000097",
        "message_reference":{"message_id":"200"},
        "referenced_message":{"id":"200","author":{"username":"Alice"},"content":"reply"}
    });
    let node = rig.message_accessory(plugin, channel, 201, message.clone());
    assert_valid_ui_node(&node, plugin);
    assert_eq!(node["children"].as_array().unwrap().len(), 2);
    assert_eq!(node["children"][0]["hoverMessageId"], "100000000000000098");
    assert_eq!(node["children"][1]["tooltip"], "Alice\nreply");
    assert_eq!(CALLS.load(Ordering::Relaxed), 0);
    for _ in 0..2 {
        rig.after("equicord:message-link-hover", r#"{"messageId":"100000000000000098"}"#);
    }
    rig.pump();
    let node = rig.message_accessory(plugin, channel, 202, message);
    assert_eq!(node["children"][0]["tooltip"], "Bob\nhello [spoiler]");
    assert_eq!(CALLS.load(Ordering::Relaxed), 1);
    settings_model::put(key, json!("compact"));
    rig.engine.handle(Task::Setting(key.to_owned()));
    let forward = rig.message_accessory(
        plugin,
        channel,
        203,
        json!({
            "author":{"id":"1"},"message_reference":{"type":1,"message_id":"204"},
            "message_snapshots":[{"message":{"content":"some\ntext"}}]
        }),
    );
    assert_eq!(forward["children"][0]["tooltip"], "Forwarded message: some text");
    settings_model::remove(key);
    crate::api::rest::clear_test_mock();
}

#[test]
fn message_link_tooltips_retry_server_errors_and_follow_compact_mode() {
    use crate::plugin_api::{extensions, message_accessories};
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let mut rig = Rig::new();
    let plugin = "MessageLinkTooltip";
    let channel = 100000000000000010;
    crate::api::state::ingest("CHANNEL_CREATE", r#"{"id":"100000000000000010","type":1}"#);
    crate::api::rest::set_test_mock(Some(|_: &Value| {
        let status = match CALLS.fetch_add(1, Ordering::Relaxed) {
            0 | 1 => 503,
            2 => 200,
            _ => 403,
        };
        let text = json!([{"id":"100000000000000098","channel_id":"100000000000000010","author":{"username":"Bob"},"content":"hello"}]).to_string();
        Ok(crate::api::rest::Response {
            status,
            headers: Default::default(),
            bytes: text.as_bytes().to_vec(),
            text,
        })
    }));
    rig.builtin(plugin);
    let message = json!({
        "author":{"id":"1"},
        "content":"https://discord.com/channels/@me/100000000000000010/100000000000000098 https://discord.com/channels/@me/100000000000000010/100000000000000097"
    });
    rig.message_accessory(plugin, channel, 201, message);
    for id in ["100000000000000098", "100000000000000097"] {
        rig.after("equicord:message-link-hover", &json!({"messageId":id}).to_string());
        rig.pump();
    }
    assert_eq!(CALLS.load(Ordering::Relaxed), 4);
    let render = || {
        let entries = extensions::visible_for_slot("message_accessory");
        message_accessories::resolve(channel, 201, entries, || None)
            .into_iter()
            .filter_map(|child| child.entry)
            .find(|entry| entry.owner == plugin)
            .map(|entry| entry.meta["node"]["children"].clone())
    };
    render();
    rig.pump();
    let icons = render().unwrap();
    assert_eq!(icons[0]["tooltip"], "Bob\nhello");
    assert_eq!(icons[1]["tooltip"], "Preview message");
    let compact = crate::api::local_net::base64_encode(&[0x32, 5, 0x8a, 1, 2, 8, 1]);
    let data = json!({"settings":{"type":1,"proto":compact}}).to_string();
    crate::api::state::ingest("USER_SETTINGS_PROTO_UPDATE", &data);
    rig.after("USER_SETTINGS_PROTO_UPDATE", &data);
    render();
    rig.pump();
    assert_eq!(render().unwrap()[0]["tooltip"], "Bob: hello");
    assert_eq!(CALLS.load(Ordering::Relaxed), 4);
    crate::api::rest::clear_test_mock();
    crate::api::state::reset();
}

#[test]
fn linked_previews_share_requests_and_respect_source_edits() {
    use crate::plugin_api::{extensions, message_accessories};
    use std::sync::atomic::{AtomicUsize, Ordering};
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    let mut rig = Rig::new();
    const CHANNEL: u64 = 100000000000000010;
    crate::api::state::ingest("CHANNEL_CREATE", r#"{"id":"100000000000000010","type":1}"#);
    crate::api::rest::set_test_mock(Some(|_: &Value| {
        CALLS.fetch_add(1, Ordering::Relaxed);
        let text = json!([{
            "id":"100000000000000099","channel_id":"100000000000000010",
            "author":{"id":"200","username":"Alice"},"content":"hello ||hidden||",
            "attachments":[
                {"filename":"SPOILER_hidden.png","content_type":"image/png","proxy_url":"https://media.discordapp.net/hidden.png"},
                {"filename":"first.png","content_type":"image/png","proxy_url":"https://media.discordapp.net/first.png"},
                {"filename":"second.jpg","content_type":"image/jpeg","url":"https://cdn.discordapp.com/attachments/1/2/second.jpg"}
            ],
            "embeds":[
                {"type":"image","image":{"proxy_url":"https://media.discordapp.net/first.png"}},
                {"type":"image","thumbnail":{"proxy_url":"https://media.discordapp.net/third.jpg"}},
                {"type":"image","image":{"url":"https://example.org/external.png"}},
                {"type":"gifv","url":"https://example.org/gif","thumbnail":{"proxy_url":"https://media.discordapp.net/fourth.gif"}}
            ]
        }]).to_string();
        Ok(crate::api::rest::Response {
            status: 200,
            headers: Default::default(),
            bytes: text.as_bytes().to_vec(),
            text,
        })
    }));
    let plugin = "MessageLinkEmbeds";
    settings_model::set("plugins.MessageLinkEmbeds.messageBackgroundColor", true);
    rig.builtin(plugin);
    let link = "https://discord.com/channels/@me/100000000000000010/100000000000000099";
    let render = |id| {
        let entries = extensions::visible_for_slot("message_accessory");
        message_accessories::resolve(CHANNEL, id, entries, || None)
            .into_iter()
            .filter_map(|child| child.entry)
            .find(|e| e.owner == plugin)
            .map(|e| e.meta["node"].clone())
    };
    for id in 100..=102 {
        crate::api::state::ingest("MESSAGE_CREATE",&json!({"id":id.to_string(),"channel_id":CHANNEL.to_string(),"content":format!("{link} {link}"),"author":{"id":"300"}}).to_string());
        render(id);
    }
    crate::api::state::ingest(
        "MESSAGE_UPDATE",
        r#"{"id":"102","channel_id":"100000000000000010","content":"removed"}"#,
    );
    rig.pump();
    for id in [100, 101] {
        let preview = render(id).unwrap();
        assert_valid_ui_node(&preview, plugin);
        assert_eq!(preview["children"].as_array().unwrap().len(), 1);
        assert_eq!(preview["children"][0]["type"], "card");
        assert_eq!(preview["children"][0]["children"][1]["text"], "hello [spoiler]");
        let children = preview["children"][0]["children"].as_array().unwrap();
        let images: Vec<_> = children.iter().filter(|child| child["type"] == "image").collect();
        assert_eq!(images.len(), 4);
        assert_eq!(images[0]["src"], "https://media.discordapp.net/first.png");
        assert_eq!(
            images[1]["src"],
            "https://cdn.discordapp.com/attachments/1/2/second.jpg"
        );
        assert_eq!(images[2]["src"], "https://media.discordapp.net/third.jpg");
        assert_eq!(images[3]["src"], "https://media.discordapp.net/fourth.gif");
        assert!(images.iter().all(|image| image["width"] == 300));
    }
    assert!(render(102).is_none());
    assert_eq!(CALLS.load(Ordering::Relaxed), 1);
    let key = "plugins.MessageLinkEmbeds.automodEmbeds";
    settings_model::put(key, json!("prefer"));
    rig.engine.handle(Task::Setting(key.to_owned()));
    render(100);
    rig.pump();
    let preview = render(100).unwrap();
    assert_eq!(preview["children"][0]["type"], "stack");
    assert_eq!(preview["children"][0]["children"][0]["children"][0]["text"], "Alice");
    assert_eq!(preview["children"][0]["children"][5]["width"], 180);
    let key = "plugins.MessageLinkEmbeds.idList";
    settings_model::put(key, json!("other\n100000000000000010"));
    rig.engine.handle(Task::Setting(key.to_owned()));
    render(100);
    rig.pump();
    assert!(render(100).is_none());
    assert_eq!(CALLS.load(Ordering::Relaxed), 1);
    for option in ["idList", "automodEmbeds", "messageBackgroundColor"] {
        settings_model::remove(&format!("plugins.MessageLinkEmbeds.{option}"));
    }
    crate::api::rest::clear_test_mock();
}

#[test]
fn better_time_mention_offers_formats_for_the_last_expression() {
    use crate::plugin_api::extensions;

    const CHANNEL: &str = "300000000000000001";
    const DRAFT: &str = "📅 @time 3h and @time 24m later";
    let mut rig = Rig::new();
    extensions::record_active_channel(CHANNEL.parse().unwrap());
    plugins::natives::register("getDraft", |_| Ok(json!(DRAFT)));
    plugins::natives::register("replaceLastInDraft", |_| Ok(Value::Null));
    rig.builtin("BetterTimeMention");
    rig.pump();
    rig.click(
        "chat_button",
        "BetterTimeMention",
        "time-format",
        json!({ "channelId": CHANNEL }),
    );
    rig.pump();
    let body = crate::components::plugin_modal::OPENED
        .lock()
        .unwrap()
        .last()
        .cloned()
        .unwrap();
    assert_valid_ui_node(&body, "time picker");
    let rows = body["children"].as_array().unwrap();
    assert_eq!(rows.len(), 9);
    let label = rows[0]["text"].as_str().unwrap();
    assert!(label.starts_with("Today") || label.starts_with("Tomorrow"));
    for (row, style) in rows[1..].iter().zip(["s", "t", "T", "d", "D", "f", "F", "R"]) {
        assert!(row["action"].as_str().unwrap().ends_with(&format!(":{style}>")));
    }
    plugins::natives::register("getDraft", |_| Ok(json!("@time 2m 5s")));
    rig.click(
        "chat_button",
        "BetterTimeMention",
        "time-format",
        json!({"channelId":CHANNEL}),
    );
    let body = crate::components::plugin_modal::OPENED
        .lock()
        .unwrap()
        .last()
        .cloned()
        .unwrap();
    assert!(body["children"][1]["action"].as_str().unwrap().ends_with(":S>"));
    rig.after(
        "equicord:draft-change",
        &json!({ "channelId": CHANNEL, "draft": "@time UTC 29:99" }).to_string(),
    );
    rig.pump();
    assert!(
        !extensions::list(Some("chat_button"), None)
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["owner"] == "BetterTimeMention")
    );
    extensions::clear_active_channel();
}

#[test]
fn better_time_mention_client_side_block_hide_servers_whitelisted_emojis_and_url_cleaners() {
    let mut rig = Rig::new();

    // BetterTimeMention
    rig.builtin("BetterTimeMention");
    let dur = rig.send("meeting in @time 24m and @time UTC 02:45");
    assert!(
        dur.contains("<t:") && dur.contains(":R>") && dur.contains(":t>"),
        "{dur}"
    );
    plugins::unregister("BetterTimeMention");

    // ClientSideBlock
    settings_model::put("plugins.ClientSideBlock.usersToBlock", json!("555"));
    settings_model::set("plugins.ClientSideBlock.hideBlockedMessages", true);
    settings_model::put("plugins.ClientSideBlock.blockedReplyDisplay", json!("hideReply"));
    rig.builtin("ClientSideBlock");
    for dm in [
        json!({"type":1,"recipient_ids":["555"]}),
        json!({"type":1,"recipients":["555"]}),
        json!({"type":1,"recipients":[{"id":"555"}]}),
    ] {
        assert!(matches!(
            rig.before("CHANNEL_CREATE", &dm.to_string()),
            Some(Verdict::Drop)
        ));
    }
    let group = json!({"type":3,"recipient_ids":["555","200"]});
    let ready = json!({"private_channels":[{"type":1,"recipient_ids":["555"]},group]});
    let Some(Verdict::Replace(out)) = rig.before("READY", &ready.to_string()) else {
        panic!("expected blocked DM to be removed");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap()["private_channels"],
        json!([group])
    );
    let extra = json!({"merged_presences":{"friends":[{"user_id":"555"},{"user_id":"200"}]}});
    let Some(Verdict::Replace(out)) = rig.before("READY_SUPPLEMENTAL", &extra.to_string()) else {
        panic!("expected blocked presence to be removed");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap()["merged_presences"]["friends"],
        json!([{"user_id":"200"}])
    );
    assert!(matches!(
        rig.before("MESSAGE_CREATE", r#"{"author":{"id":"555"},"content":"annoying"}"#),
        Some(Verdict::Drop)
    ));
    assert!(matches!(
        rig.before("TYPING_START", r#"{"user_id":"555"}"#),
        Some(Verdict::Drop)
    ));
    let reply = json!({
        "author": { "id": "200" },
        "content": "replying",
        "message_reference": { "message_id": "1" },
        "referenced_message": { "author": { "id": "555" }, "content": "hidden" }
    })
    .to_string();
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_CREATE", &reply) else {
        panic!("expected ClientSideBlock reply scrub");
    };
    assert!(
        serde_json::from_str::<Value>(&out)
            .unwrap()
            .get("referenced_message")
            .is_none()
    );
    settings_model::put("plugins.ClientSideBlock.blockedReplyDisplay", json!("displayText"));
    rig.engine
        .handle(Task::Setting("plugins.ClientSideBlock.blockedReplyDisplay".to_owned()));
    let rich = json!({"author":{"id":"200"},"referenced_message":{
        "id":"1","author":{"id":"555"},"content":"hidden","poll":{"question":{"text":"hidden"}},
        "sticker_items":[{"name":"hidden"}],"message_snapshots":[{"message":{"content":"hidden"}}]
    }});
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_UPDATE", &rich.to_string()) else {
        panic!("expected blocked reply placeholder");
    };
    let preview = &serde_json::from_str::<Value>(&out).unwrap()["referenced_message"];
    assert_eq!(preview["id"], "1");
    assert_eq!(preview["content"], "↓ Replying to blocked message");
    assert!(!preview.to_string().contains("hidden"));
    settings_model::put("plugins.ClientSideBlock.usersToBlock", json!(""));
    plugins::unregister("ClientSideBlock");

    use crate::plugin_api::{extensions, server_list::guild_entry};
    extensions::register(
        "Badge",
        "server_list",
        "234",
        "voice",
        json!({"position":"guild","icon":"voice"}),
    )
    .unwrap();
    rig.builtin("HideServers");
    let _ = rig.before(
        "equicord:context-menu-patch",
        &json!({
            "navId": "guild-context",
            "navIds": ["guild-context"],
            "guildId": "234",
            "children": [[{ "id": "privacy", "native": true }]],
        })
        .to_string(),
    );
    rig.click(
        "context_menu",
        "HideServers",
        "vc-hide-server",
        json!({ "target": "guild-context", "guildId": "234" }),
    );
    assert_valid_ui_node(
        &rig.render_ui("HideServers", "guildsList").unwrap(),
        "HideServers.guildsList",
    );
    assert_valid_ui_node(
        &rig.render_ui("HideServers", "resetHidden").unwrap(),
        "HideServers.resetHidden",
    );
    assert_eq!(guild_entry(234).unwrap().meta["hideGuild"], true);
    assert!(guild_entry(235).is_none());
    for (event, payload) in [
        ("READY", r#"{"guilds":[{"id":"235"},{"id":"234"}]}"#),
        ("GUILD_CREATE", r#"{"id":"234","name":"Hide"}"#),
    ] {
        assert!(!matches!(
            rig.before(event, payload),
            Some(Verdict::Drop | Verdict::Replace(_))
        ));
    }
    rig.ui_action("HideServers", "guildsList", "unhide:234", None);
    assert_eq!(guild_entry(234).unwrap().owner, "Badge");
    extensions::unregister("Badge", "server_list", "234", "voice");
    rig.click(
        "context_menu",
        "HideServers",
        "vc-hide-server",
        json!({ "target": "guild-context", "guildId": "234" }),
    );
    assert_eq!(guild_entry(234).unwrap().owner, "HideServers");
    rig.ui_action("HideServers", "resetHidden", "reset", None);
    assert!(guild_entry(234).is_none());
    plugins::unregister("HideServers");
    rig.builtin("WhitelistedEmojis");
    rig.ui_action("WhitelistedEmojis", "whiteListedEmojis", "draft", Some("111"));
    rig.ui_action("WhitelistedEmojis", "whiteListedEmojis", "add", None);
    let owner = "WhitelistedEmojis";
    let list = "whiteListedEmojis";
    let expanded = rig.render_ui(owner, list).unwrap().to_string();
    assert!(expanded.contains("Default (1)") && expanded.contains("/emojis/111.webp"));
    rig.ui_action(owner, list, "toggle:default", None);
    assert!(!rig.render_ui(owner, list).unwrap().to_string().contains("we-del-111"));
    rig.ui_action(owner, list, "toggle:default", None);
    assert_eq!(rig.render_ui(owner, list).unwrap().to_string(), expanded);
    assert_valid_ui_node(
        &rig.render_ui("WhitelistedEmojis", "whiteListedEmojis").unwrap(),
        "WhitelistedEmojis.list",
    );
    assert_valid_ui_node(
        &rig.render_ui("WhitelistedEmojis", "exportEmojis").unwrap(),
        "WhitelistedEmojis.export",
    );
    assert_valid_ui_node(
        &rig.render_ui("WhitelistedEmojis", "importEmojis").unwrap(),
        "WhitelistedEmojis.import",
    );
    assert_valid_ui_node(
        &rig.render_ui("WhitelistedEmojis", "resetEmojis").unwrap(),
        "WhitelistedEmojis.reset",
    );
    assert!(
        rig.render_ui("WhitelistedEmojis", "whiteListedEmojis")
            .unwrap()
            .to_string()
            .contains("we-del-111")
    );
    let em = json!({ "content": "ok <:keep:111> <:drop:222> 🔥" }).to_string();
    assert!(!matches!(rig.before("MESSAGE_CREATE", &em), Some(Verdict::Replace(_))));
    rig.ui_action("WhitelistedEmojis", "resetEmojis", "reset", None);
    assert!(
        !rig.render_ui("WhitelistedEmojis", "whiteListedEmojis")
            .unwrap()
            .to_string()
            .contains("we-del-111")
    );
    plugins::unregister("WhitelistedEmojis");

    rig.builtin("NoMaskedUrlPaste");
    let authored = "[https://example.org](https://example.org)";
    assert_eq!(rig.send(authored), authored);
    plugins::unregister("NoMaskedUrlPaste");
}

#[test]
fn custom_status_timeouts_merge_presets_and_apply_them_only_to_the_same_account() {
    let mut rig = Rig::new();
    let plugin = "CustomStatusTimeouts";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name CustomStatusTimeouts\n"))
        .unwrap();
    settings_model::set("plugins.CustomStatusTimeouts.enabled", true);
    let fields = ["extraSeconds", "extraMinutes", "extraHours", "extraDays"];
    for (key, value) in fields.into_iter().zip(["60,0,-2", "1,15,30", "", ""]) {
        settings_model::put(&format!("plugins.{plugin}.{key}"), json!(value));
    }
    rig.load(
        plugin,
        &[
            r#"
            let user = "1", now = 1000;
            equicord.gateway.on("test:clock", data => {now = data.now; user = data.user;});
            ((equicord, Date) => {
            "#,
            code,
            r#"
            })({...equicord, stores: {...equicord.stores, me: () => ({id:user})},
                userSettings: {...equicord.userSettings, updateSetting: async (group, key, value) =>
                    equicord.storage.set("change", [group, key, value])}
            }, {now: () => now});
            "#,
        ]
        .concat(),
    );
    let menu = r#"{"navId":"account","navIds":["account"],"children":[[{"label":"Idle","native":0}]]}"#;
    let top = "plugins.CustomStatusTimeouts.showForeverOnTop";
    for first in [true, false] {
        settings_model::set(top, first);
        let Some(Verdict::Replace(rows)) = rig.before("equicord:context-menu-patch", menu) else {
            panic!("missing status durations")
        };
        let rows: Value = serde_json::from_str(&rows).unwrap();
        assert_eq!(rows["children"][0][0]["native"], 0);
        let mut items = rows["children"][1][0]["children"].as_array().unwrap().clone();
        assert_eq!(
            items.remove(if first { 0 } else { items.len() - 1 })["label"],
            "Forever"
        );
        let ids: Vec<_> = items.iter().map(|row| row["id"].as_str().unwrap()).collect();
        assert_eq!(
            &ids[..7],
            [
                "status-duration-60000",
                "status-duration-900000",
                "status-duration-1800000",
                "status-duration-3600000",
                "status-duration-28800000",
                "status-duration-86400000",
                "status-duration-259200000",
            ]
        );
    }
    for (user, duration, expected) in [("1", 900000, "905000"), ("2", 0, "905000"), ("1", 0, "0")] {
        rig.after("test:clock", &json!({"user":user,"now":5000}).to_string());
        rig.click(
            "context_menu",
            plugin,
            &format!("status-duration-{duration}"),
            json!({"target":"account"}),
        );
        assert_eq!(
            rig.storage(plugin)["change"],
            json!(["status", "statusExpiresAtMs", expected])
        );
    }
    settings_model::remove(top);
    for key in fields {
        settings_model::remove(&format!("plugins.{plugin}.{key}"));
    }
}

#[test]
fn status_presets_can_keep_apply_and_remove_a_status_in_the_account_menu() {
    let mut rig = Rig::new();
    let plugin = "StatusPresets";
    let key = "plugins.StatusPresets.StatusPresets";
    settings_model::put(key, json!({}));
    settings_model::set("plugins.StatusPresets.enabled", true);
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name StatusPresets\n"))
        .unwrap();
    rig.load(
        plugin,
        &[
            "((equicord)=>{\n",
            code,
            r#"
        })({...equicord,userSettings:{...equicord.userSettings,
            getSetting:()=>({text:"Focus",emojiId:"0",emojiName:"📚",createdAtMs:"5000",expiresAtMs:"65000"}),
            updateSetting:async(group,key,value)=>equicord.storage.set("applied",value)
        }});
    "#,
        ]
        .concat(),
    );
    let menu=json!({"navId":"account","navIds":["account"],"children":[[{"id":"edit","label":"Edit Custom Status","native":0}]]}).to_string();
    for action in [
        "status-presets-keep",
        "status-presets-apply-0",
        "status-presets-delete-0",
    ] {
        let Some(Verdict::Replace(rows)) = rig.before("equicord:context-menu-patch", &menu) else {
            panic!("missing preset menu")
        };
        assert!(rows.contains(action), "{rows}");
        assert_eq!(
            serde_json::from_str::<Value>(&rows).unwrap()["children"][0][0]["native"],
            0
        );
        rig.click("context_menu", plugin, action, json!({"target":"account"}));
        if action == "status-presets-keep" {
            assert_eq!(settings_model::value(key).unwrap()["Focus"]["clearAfter"], 60000);
        }
    }
    assert_eq!(rig.storage(plugin)["applied"]["emojiName"], "📚");
    assert_eq!(rig.storage(plugin)["applied"]["text"], "Focus");
    assert_eq!(settings_model::value(key), Some(json!({})));
}

#[test]
fn rest_and_command_batch3_stop_auto_unread_status_presets_read_all_unsuppress_pause_invites_and_export() {
    let mut rig = Rig::new();
    let rest = rig.record_rest();

    // StopAutoUnread: drops pure message_notifications=0 channel override PATCH
    rig.builtin("StopAutoUnread");
    let bump = json!({
        "method": "PATCH",
        "url": "/users/@me/guilds/123/settings",
        "body": { "channel_overrides": { "456": { "message_notifications": 0 } } }
    })
    .to_string();
    assert!(matches!(rig.before("equicord:rest-before", &bump), Some(Verdict::Drop)));
    plugins::unregister("StopAutoUnread");

    // StatusPresets: save via UI, apply it there
    rig.builtin("StatusPresets");
    crate::plugin_api::user_settings::ingest("READY", &json!({ "user_settings_proto": "WgoKCAoGb25saW5l" }));
    rig.ui_action("StatusPresets", "StatusPresets", "draftText", Some("Deep work"));
    rig.ui_action("StatusPresets", "StatusPresets", "save", None);
    assert_eq!(
        settings_model::value("plugins.StatusPresets.StatusPresets").unwrap()["Deep work"]["text"],
        "Deep work"
    );
    assert_valid_ui_node(
        &rig.render_ui("StatusPresets", "StatusPresets").unwrap(),
        "StatusPresets.ui",
    );
    rig.ui_action("StatusPresets", "StatusPresets", "apply:Deep work", None);
    rig.pump();
    {
        let calls = rest.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["method"], "PATCH");
        assert_eq!(calls[0]["path"], "/users/@me/settings-proto/1");
        assert_eq!(
            crate::plugin_api::user_settings::get_setting("status", "customStatus")["text"],
            "Deep work"
        );
    }
    plugins::unregister("StatusPresets");

    // ReadAllNotificationsButton: the button -> POST /read-states/ack-bulk
    rest.lock().unwrap().clear();
    rig.builtin("ReadAllNotificationsButton");
    crate::api::state::ingest(
        "READY",
        r#"{"read_state":{"entries":[{"id":"11","last_message_id":"10"},{"id":"12","last_message_id":"10"}]},"guilds":[{"id":"90","channels":[{"id":"11","type":0,"last_message_id":"15"}]}],"private_channels":[{"id":"12","type":1,"last_message_id":"16"}]}"#,
    );
    rig.click("server_list", "ReadAllNotificationsButton", "read-all", json!({}));
    {
        let calls = rest.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["method"], "POST");
        assert_eq!(calls[0]["path"], "/read-states/ack-bulk");
        assert_eq!(calls[0]["body"]["read_states"].as_array().unwrap().len(), 1);
        assert_eq!(calls[0]["body"]["read_states"][0]["channel_id"], "11");
        assert_eq!(calls[0]["body"]["read_states"][0]["message_id"], "15");
    }
    plugins::unregister("ReadAllNotificationsButton");

    // UnsuppressEmbeds: the menu item clears SUPPRESS_EMBEDS (4)
    rest.lock().unwrap().clear();
    rig.builtin("UnsuppressEmbeds");
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        r#"{"channel_id":"1","id":"999","flags":4,"author":{"id":"200"}}"#,
    );
    rig.click(
        "context_menu",
        "UnsuppressEmbeds",
        "unsuppress-embeds",
        json!({ "target": "message", "channelId": "1", "messageId": "999" }),
    );
    {
        let calls = rest.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["method"], "PATCH");
        assert_eq!(calls[0]["path"], "/channels/1/messages/999");
        assert_eq!(calls[0]["body"]["flags"], 0);
    }
    plugins::unregister("UnsuppressEmbeds");

    // PauseInvitesForever: the menu item -> PATCH /guilds/g1 with INVITES_DISABLED
    rest.lock().unwrap().clear();
    rig.builtin("PauseInvitesForever");
    crate::api::state::ingest("USER_UPDATE", r#"{"id":"100"}"#);
    crate::api::state::ingest("GUILD_CREATE", r#"{"id":"g1","owner_id":"100"}"#);
    rig.after(
        "READY",
        r#"{"guilds":[{"id":"g1","features":["COMMUNITY"],"channels":[{"id":"1"}]}]}"#,
    );
    rig.click(
        "context_menu",
        "PauseInvitesForever",
        "vc-pause-invites-forever",
        json!({ "target": "guild-context", "guildId": "g1" }),
    );
    {
        let calls = rest.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["method"], "PATCH");
        assert_eq!(calls[0]["path"], "/guilds/g1");
        assert!(
            calls[0]["body"]["features"]
                .as_array()
                .unwrap()
                .contains(&json!("INVITES_DISABLED"))
        );
    }
    plugins::unregister("PauseInvitesForever");

    // BetterForwards: converts NSFW -> non-NSFW message_reference.type == 1 forward to quoted resend
    crate::api::state::ingest(
        "CHANNEL_CREATE",
        r#"{"id":"9001","guild_id":"g1","type":0,"name":"nsfw","nsfw":true}"#,
    );
    crate::api::state::ingest(
        "CHANNEL_CREATE",
        r#"{"id":"2","guild_id":"g1","type":0,"name":"general","nsfw":false}"#,
    );
    rig.builtin("BetterForwards");
    rig.after(
        "MESSAGE_CREATE",
        r#"{"id":"orig1","channel_id":"9001","content":"nsfw hello","attachments":[]}"#,
    );
    let fwd = json!({
        "method": "POST",
        "url": "/channels/2/messages",
        "body": { "content": "", "message_reference": { "type": 1, "channel_id": "9001", "message_id": "orig1" } }
    })
    .to_string();
    let Some(Verdict::Replace(out)) = rig.before("equicord:rest-before", &fwd) else {
        panic!("expected BetterForwards rewrite");
    };
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert!(parsed["body"].get("message_reference").is_none());
    let fwd_content = parsed["body"]["content"].as_str().unwrap();
    assert!(
        fwd_content.contains("*Forwarded from <#9001>*") && fwd_content.contains("> nsfw hello"),
        "{fwd_content}"
    );
    crate::api::state::ingest(
        "GUILD_CREATE",
        r#"{"id":"101","name":"Source","icon":"a_test","description":"Source server","member_count":17}"#,
    );
    let forwarded = json!({
        "message_reference": { "type": 1, "guild_id": "101", "channel_id": "9001", "message_id": "1200000000000000000" }
    });
    let footer = rig.message_accessory("BetterForwards", 2, 8, forwarded.clone());
    let server = &footer["children"][0];
    assert_eq!(server["action"], "server:101");
    assert_eq!(server["label"], "Source");
    assert!(server["image"].as_str().unwrap().contains("a_test.gif"));
    let source = &footer["children"][1];
    assert_eq!(source["action"], "101:9001:1200000000000000000");
    assert_eq!(source["children"][0]["text"], "#nsfw");
    assert!(source["children"][1]["text"].as_str().unwrap().contains("2024"));
    rig.after(
        "equicord:extension-action",
        &json!({"owner":"BetterForwards","slot":"message_accessory","id":"BetterForwards","action":server["action"]})
            .to_string(),
    );
    let preview = crate::components::plugin_modal::OPENED
        .lock()
        .unwrap()
        .last()
        .cloned()
        .unwrap();
    assert_eq!(preview["children"][1]["text"], "Source server");
    assert_eq!(preview["children"][2]["text"], "17 members");
    crate::api::state::ingest(
        "CHANNEL_CREATE",
        r#"{"id":"3","guild_id":"101","type":0,"name":"other"}"#,
    );
    let footer = rig.message_accessory("BetterForwards", 3, 9, forwarded);
    assert_eq!(footer["children"].as_array().unwrap().len(), 1);
    assert_eq!(footer["children"][0]["children"][0]["text"], "#nsfw");
    rig.disable("BetterForwards");
    crate::api::state::reset();
}

#[test]
fn image_zoom_clips_the_selected_attachment_and_respects_session_settings() {
    use crate::api::state;

    let mut rig = Rig::new();
    state::reset();
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name ImageZoom\n"))
        .unwrap();
    settings_model::set("plugins.ImageZoom.enabled", true);
    settings_model::set("plugins.ImageZoom.saveZoomValues", false);
    settings_model::put("plugins.ImageZoom.zoom", json!(2));
    rig.load(
        "ImageZoom",
        &[
            "((equicord) => {\n",
            code,
            r#"
        })({
            ...equicord,
            ui: {...equicord.ui, modals: {...equicord.ui.modals, open(options) {
                Promise.resolve().then(() => {
                    options.onAction("zoom", "3");
                    options.onAction("size", "150");
                    options.onAction("right");
                });
                equicord.gateway.on("close-preview", options.onClose);
                return {native:true, update({body}) { equicord.storage.set("lens", body.children[0].children[0]); }};
            }}}
        });"#,
        ]
        .concat(),
    );
    state::ingest(
        "MESSAGE_CREATE",
        r#"{"id":"1","channel_id":"2","attachments":[{"id":"3","filename":"a.png","url":"https://example.invalid/a.png"},{"id":"4","filename":"b.png","url":"https://example.invalid/b.png","width":400,"height":200}]}"#,
    );
    rig.before(
        crate::plugin_api::context_menu::PATCH_EVENT,
        r#"{"navId":"image-context","navIds":["image-context"],"channelId":"2","attachmentId":"4","children":[]}"#,
    );
    rig.click(
        "context_menu",
        "ImageZoom",
        "vc-zoom",
        json!({"target":"image-context","channelId":"2","attachmentId":"4"}),
    );
    rig.pump();
    let lens = &rig.storage("ImageZoom")["lens"];
    assert_eq!(lens["overflowHidden"], true);
    assert_eq!(lens["align"], "end");
    assert_eq!(lens["width"], 150);
    let image = &lens["children"][0]["children"][0];
    assert_eq!(image["src"], "https://example.invalid/b.png");
    assert_eq!(image["width"], 900);
    assert_eq!(image["height"], 450);
    rig.after("equicord:wheel", r#"{"deltaY":-100,"deltaMode":0}"#);
    assert_eq!(rig.storage("ImageZoom")["lens"]["children"][0]["width"], 1050);
    rig.after("equicord:wheel", r#"{"deltaY":-3,"deltaMode":1,"shift":true}"#);
    assert_eq!(rig.storage("ImageZoom")["lens"]["width"], 200);
    settings_model::set("plugins.ImageZoom.invertScroll", false);
    rig.after("equicord:wheel", r#"{"deltaY":-100,"deltaMode":0}"#);
    let resized = rig.storage("ImageZoom")["lens"].clone();
    assert_eq!(resized["children"][0]["width"], 1200);
    rig.after("close-preview", "{}");
    rig.after("equicord:wheel", r#"{"deltaY":-100,"deltaMode":0}"#);
    assert_eq!(rig.storage("ImageZoom")["lens"], resized);
    settings_model::set("plugins.ImageZoom.invertScroll", true);
    assert_eq!(settings_model::value("plugins.ImageZoom.zoom"), Some(json!(2)));
    settings_model::set("plugins.ImageZoom.saveZoomValues", true);
    state::reset();
}

#[test]
fn image_link_applies_once_to_cached_media_links() {
    use crate::api::state;

    let mut rig = Rig::new();
    state::reset();
    rig.builtin("ImageLink");
    for (id, content) in [("1", "https://example.org/one"), ("2", "See https://example.org/two")] {
        state::ingest(
            "MESSAGE_CREATE",
            &json!({
                "id":id, "channel_id":"11", "content":content, "embeds":[{"type":"image","url":content}]
            })
            .to_string(),
        );
    }
    for _ in 0..2 {
        rig.after("equicord:messages-loaded", r#"{"channelId":"11"}"#);
    }
    let message = state::query("message", "11", "1");
    assert_eq!(message["content"], "https://example.org/one\u{200b}");
    assert_eq!(message["embeds"][0]["url"], "https://example.org/one");
    for (fields, visible) in [
        (json!({"content":"https://example.org/one"}), true),
        (json!({"content":"https://example.org/new.png"}), false),
        (json!({"content":"https://example.org/one","embeds":[]}), false),
        (json!({"pinned":true}), false),
    ] {
        let mut edit = json!({"channel_id":"11","id":"1"});
        edit.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let result = rig.before("MESSAGE_UPDATE", &edit.to_string());
        if visible {
            assert!(
                matches!(result,Some(Verdict::Replace(data)) if serde_json::from_str::<Value>(&data).unwrap()["content"] == message["content"])
            );
        } else {
            assert!(matches!(result, Some(Verdict::Pass)));
        }
    }
    assert_eq!(
        state::query("message", "11", "2")["content"],
        "See https://example.org/two"
    );
    state::reset();
}

#[test]
fn rich_magnet_links_open_only_the_selected_topic() {
    let mut rig = Rig::new();
    plugins::natives::register("openExternal", |args| {
        settings_model::put("test.magnet", args[0].clone());
        Ok(Value::Null)
    });
    rig.builtin("RichMagnetLinks");
    let expected = "magnet:?dn=C%2B%2B+100%25&xt=urn:btih:abc&tr=udp://example.org";
    let frame = rig.message_accessory(
        "RichMagnetLinks",
        88,
        99,
        json!({
            "content":format!("magnet:?dn=invalid magnet:?xt=urn:btih:def <{expected}>")
        }),
    );
    let links = frame["children"].as_array().unwrap();
    assert_eq!(links.len(), 2);
    assert_eq!(links[1]["children"][1]["text"], "C++ 100%");
    assert_eq!(settings_model::value("test.magnet"), None);
    rig.after(
        "equicord:extension-action",
        &json!({
            "slot":"message_accessory","owner":"RichMagnetLinks","id":"RichMagnetLinks",
            "action":links[1]["action"],"channelId":"88","messageId":"99"
        })
        .to_string(),
    );
    assert_eq!(settings_model::value("test.magnet"), Some(json!(expected)));
    settings_model::remove("test.magnet");
}

#[test]
fn url_highlighter_colors_cached_hosts_and_skips_spoilers_and_code() {
    use crate::api::{gateway, state};
    let mut rig = Rig::new();
    state::reset();
    gateway::enable_local();
    let key = "plugins.UrlHighlighter.patterns";
    settings_model::put(key, json!([{"pattern":"*.example.org*","color":"#12ab34"}]));
    rig.builtin("UrlHighlighter");
    let original = "See https://one.example.org/test `https://two.example.org` ||https://three.example.org||";
    let node = rig.message_accessory(
        "UrlHighlighter",
        100000000000000010,
        111111111111111123,
        json!({"content":original}),
    );
    assert_valid_ui_node(&node, "UrlHighlighter");
    assert_eq!(node["children"].as_array().unwrap().len(), 1);
    assert_eq!(node["children"][0]["text"], "one.example.org");
    assert_eq!(node["children"][0]["color"], "#12ab34");
    let frame = gateway::next_local_frame().unwrap();
    let event: Value = serde_json::from_slice(&frame.bytes).unwrap();
    assert_eq!(
        event["d"]["content"],
        original.replace("https://one.example.org/test", "__https://one.example.org/test__")
    );
    let wrapped = json!({"content":"See __https://one.example.org/test__"}).to_string();
    assert!(!matches!(
        rig.before("MESSAGE_CREATE", &wrapped),
        Some(Verdict::Replace(_))
    ));
    rig.disable("UrlHighlighter");
    gateway::disable_local();
    settings_model::remove(key);
    state::reset();
}

#[test]
fn universal_mention_suggests_dm_users_and_checks_the_draft_before_inserting() {
    use crate::plugin_api::extensions;
    let mut rig = Rig::new();
    let plugin = "UniversalMention";
    let key = "plugins.UniversalMention.onlyDMUsers";
    settings_model::set(key, true);
    settings_model::set("plugins.UniversalMention.enabled", true);
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name UniversalMention\n"))
        .unwrap();
    rig.load(
        plugin,
        &[
            "((equicord) => {\n",
            code,
            r#"
        })({...equicord,
            stores:{...equicord.stores,activeChannelId:() => "11",user:() => null},
            composer:{...equicord.composer,getDraft:() => "hello @al"},
            native:{...equicord.native,replaceLastInDraft:(...args) => equicord.storage.set("edit",args)}
        });
        "#,
        ]
        .concat(),
    );
    rig.after("READY",r#"{"users":[{"id":"200","username":"alex"},{"id":"201","username":"ali"}],"private_channels":[{"id":"22","recipient_ids":["200"]}]}"#);
    let node = || {
        extensions::visible_for_slot("chat_button")
            .into_iter()
            .find(|e| e.owner == plugin)
            .map(|e| e.meta["node"].clone())
    };
    let draft = |rig: &mut Rig, value: &str| {
        rig.after(
            "equicord:draft-change",
            &json!({"channelId":"11","draft":value}).to_string(),
        );
        rig.engine.fire_all_timers();
    };
    let click = r#"{"slot":"chat_button","owner":"UniversalMention","id":"mention-suggestions","action":"200"}"#;
    draft(&mut rig, "`example @al");
    assert!(node().is_none());
    draft(&mut rig, "old @al");
    let row = node().unwrap();
    assert_valid_ui_node(&row, plugin);
    assert_eq!(row["children"].as_array().unwrap().len(), 1);
    assert_eq!(row["children"][0]["label"], "@alex");
    rig.after("equicord:extension-action", click);
    assert_eq!(rig.storage(plugin)["edit"], Value::Null);
    draft(&mut rig, "hello @al");
    rig.after("equicord:extension-action", click);
    assert_eq!(
        rig.storage(plugin)["edit"],
        json!(["<@200> ", "11", "hello @al", "@al"])
    );
    assert!(node().is_none());
    rig.after("READY", "{}");
    draft(&mut rig, "hello @al");
    assert!(node().is_none());
    settings_model::remove(key);
}

#[test]
fn message_latency_refreshes_cached_messages_when_settings_change() {
    let mut rig = Rig::new();
    use crate::plugin_api::extensions::visible_for_slot;
    use crate::plugin_api::message_accessories::{DECORATION, resolve_nodes};
    let nonce = (1_700_000_000_000u64 - 1_420_070_400_000u64) << 22;
    let id = nonce + (5250 << 22);
    crate::api::state::ingest("READY", r#"{"user":{"id":"200"}}"#);
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        &json!({"id":id.to_string(), "channel_id":"20", "nonce":nonce.to_string(), "author":{"id":"200"}}).to_string(),
    );
    let render = || {
        resolve_nodes(DECORATION, 20, id, visible_for_slot(DECORATION))
            .into_iter()
            .find(|entry| entry.owner == "MessageLatency")
            .map(|entry| entry.meta["node"].clone())
    };
    rig.builtin("MessageLatency");
    render();
    rig.pump();
    let indicator = render().unwrap();
    assert_eq!(indicator["icon"], "icons/ConnectionBad.svg");
    assert_eq!(indicator["tooltip"], "This message was sent with a delay of 5 seconds.");
    for key in ["plugins.MessageLatency.showMillis", "plugins.MessageLatency.ignoreSelf"] {
        settings_model::set(key, true);
        rig.engine.handle(Task::Setting(key.to_owned()));
        render();
        rig.pump();
        if key.ends_with("showMillis") {
            assert_eq!(
                render().unwrap()["tooltip"],
                "This message was sent with a delay of 5 seconds and 250 milliseconds."
            );
        } else {
            assert!(render().is_none());
        }
    }
    plugins::unregister("MessageLatency");
    crate::api::state::reset();
}

#[test]
fn gateway_enrichment_batch3_tidal_magnet_highlighter_universal_mention_image_link_and_better_invites() {
    let mut rig = Rig::new();
    static OPENED: std::sync::Mutex<Vec<Value>> = std::sync::Mutex::new(Vec::new());
    crate::plugins::natives::register("openUserProfile", |args| {
        OPENED.lock().unwrap().push(args.clone());
        Ok(json!(true))
    });

    // RichMagnetLinks + ImageLink + UrlHighlighter
    rig.builtin("RichMagnetLinks");
    rig.builtin("ImageLink");
    rig.builtin("UrlHighlighter");
    rig.ui_action("UrlHighlighter", "patterns", "draftPattern", Some("*github.com*"));
    rig.ui_action("UrlHighlighter", "patterns", "add", None);
    assert_eq!(
        settings_model::value("plugins.UrlHighlighter.patterns").unwrap()[0]["pattern"],
        "*github.com*"
    );
    assert_valid_ui_node(
        &rig.render_ui("UrlHighlighter", "patterns").unwrap(),
        "UrlHighlighter.patterns",
    );

    let magnet = rig.message_accessory(
        "RichMagnetLinks",
        88,
        98,
        json!({ "content": "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Ubuntu+ISO&tr=udp://t1" }),
    );
    assert_eq!(magnet["children"][0]["children"][1]["text"], "Ubuntu ISO");

    let img_only = json!({ "content": "https://cdn.example.com/cat.png", "embeds": [{ "type": "image" }] }).to_string();
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_CREATE", &img_only) else {
        panic!("expected ImageLink zero-width space");
    };
    assert!(
        serde_json::from_str::<Value>(&out).unwrap()["content"]
            .as_str()
            .unwrap()
            .ends_with('\u{200b}')
    );

    let gh = json!({ "content": "see https://github.com/Equicord/Equicord-2" }).to_string();
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_CREATE", &gh) else {
        panic!("expected UrlHighlighter underline");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap()["content"],
        "see __https://github.com/Equicord/Equicord-2__"
    );
    for p in ["RichMagnetLinks", "ImageLink", "UrlHighlighter"] {
        plugins::unregister(p);
    }

    // UniversalMention (globalMention resolves user from another guild)
    settings_model::set("plugins.UniversalMention.globalMention", true);
    rig.builtin("UniversalMention");
    rig.after(
        "READY",
        r#"{"guilds":[{"id":"g1","channels":[{"id":"1"}],"members":[]},{"id":"g2","channels":[],"members":[{"user":{"id":"888","username":"jake"}}]}]}"#,
    );
    assert_eq!(rig.send("hey @jake check this"), "hey <@888> check this");
    settings_model::set("plugins.UniversalMention.globalMention", false);
    plugins::unregister("UniversalMention");

    // TidalEmbeds + BetterInvites (mocked HTTPS + REST)
    crate::api::rest::set_test_mock(Some(|req: &Value| {
        let path = req["path"].as_str().unwrap_or("");
        let text = if path.starts_with("https://oembed.tidal.com/") {
            json!({ "title": "Midnight City", "author_name": "M83", "thumbnail_url": "https://resources.tidal.com/img.jpg" }).to_string()
        } else if path.starts_with("/invites/equicord") {
            json!({
                "code": "equicord", "guild": { "id": "777", "name": "Equicord", "description": "Test server" },
                "approximate_member_count": 50, "approximate_presence_count": 12, "channel": {"name": "welcome"},
                "inviter": { "id": "100000000000000200", "username": "thororen" },
                "expires_at": "2030-02-01T00:00:00Z"
            })
            .to_string()
        } else {
            "{}".to_owned()
        };
        Ok(crate::api::rest::Response {
            status: 200,
            headers: std::collections::BTreeMap::new(),
            bytes: text.as_bytes().to_vec(),
            text,
        })
    }));
    rig.builtin("TidalEmbeds");
    crate::api::state::ingest("READY", &json!({
        "user":{"id":"100","username":"me"},
        "guilds":[{"id":"777","name":"Equicord","roles":[{"id":"777","permissions":"1024"}],
            "members":[{"user":{"id":"100"},"roles":[]}],
            "channels":[
                {"id":"1001","type":0,"name":"general"},
                {"id":"1002","type":0,"name":"staff","permission_overwrites":[{"type":1,"id":"100","deny":"1024","allow":"0"}]},
                {"id":"1003","type":2,"name":"voice"}
            ]
        }]
    }).to_string());
    rig.builtin("BetterInvites");
    let m = json!({ "content": "https://tidal.com/browse/track/12345 and https://DISCORD.GG/equicord", "embeds": [] })
        .to_string();
    let _ = rig.before("MESSAGE_CREATE", &m);
    rig.pump();
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_CREATE", &m) else {
        panic!("expected TidalEmbeds embed");
    };
    let embeds = serde_json::from_str::<Value>(&out).unwrap()["embeds"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0]["title"], "Midnight City");
    let album = rig.message_accessory(
        "TidalEmbeds",
        101,
        105,
        json!({
            "content":"https://tidal.com/album/2468",
            "embeds":[{"url":"https://tidal.com/album/2468?share=1"},{"url":"https://example.invalid/"}]
        }),
    );
    assert_eq!(
        album["action"],
        "https://embed.tidal.com/albums/2468?disableAnalytics=true"
    );
    rig.pump();
    let history = crate::api::state::query("message", "101", "105");
    assert_eq!(history["embeds"].as_array().unwrap().len(), 2);
    assert_eq!(history["embeds"][0]["url"], "https://example.invalid/");
    assert_eq!(history["embeds"][1]["title"], "Midnight City");
    let invite = rig.message_accessory("BetterInvites", 101, 102, serde_json::from_str(&m).unwrap());
    assert_eq!(
        invite["children"][0]["children"][1]["text"],
        "thororen invited you to Equicord"
    );
    let row = &invite["children"][0];
    assert_eq!(row["action"], "100000000000000200");
    assert_eq!(row["children"][0]["userId"], row["action"]);
    assert!(invite["children"][1]["text"].as_str().unwrap().contains("2030"));
    assert!(invite["children"][1]["tooltip"].as_str().unwrap().starts_with("Expire"));
    assert!(OPENED.lock().unwrap().is_empty());
    rig.after(
        "equicord:extension-action",
        &json!({ "slot": "message_accessory", "owner": "BetterInvites", "id": "BetterInvites", "action": row["action"] }).to_string(),
    );
    assert_eq!(*OPENED.lock().unwrap(), [json!(["100000000000000200"])]);
    let action = &invite["children"][2]["action"];
    rig.after(
        "equicord:extension-action",
        &json!({ "slot": "message_accessory", "owner": "BetterInvites", "id": "BetterInvites", "action": action })
            .to_string(),
    );
    let preview = crate::components::plugin_modal::OPENED
        .lock()
        .unwrap()
        .last()
        .cloned()
        .unwrap();
    assert_eq!(preview["children"][0]["text"], "Test server");
    assert_eq!(preview["children"][1]["text"], "50 members · 12 online");
    assert_eq!(preview["children"][2]["text"], "#welcome");
    let channels = preview["children"][3]["children"].as_array().unwrap();
    assert_eq!(channels.len(), 1);
    assert_eq!(channels[0]["label"], "#general");
    crate::api::state::reset();
    assert_eq!(OPENED.lock().unwrap().len(), 1);
    plugins::unregister("TidalEmbeds");
    plugins::unregister("BetterInvites");
    crate::api::rest::clear_test_mock();
}

#[test]
fn no_pending_count_preserves_request_rows() {
    let mut rig = Rig::new();
    rig.builtin("NoPendingCount");
    let request = json!({"id":"100","type":3,"user":{"id":"100"}});
    let dm = json!({"id":"200","type":1,"is_message_request":true,"is_spam":false});
    let ready = json!({"relationships":[request], "private_channels":[dm], "user_trial_offer":{"id":"300"}});
    let Some(Verdict::Replace(out)) = rig.before("READY", &ready.to_string()) else {
        panic!("expected the premium offer to be filtered");
    };
    let result: Value = serde_json::from_str(&out).unwrap();
    assert!(result.get("user_trial_offer").is_none());
    assert_eq!(result["relationships"][0], request);
    assert_eq!(result["private_channels"][0], dm);
    for (event, data) in [("RELATIONSHIP_ADD", request), ("CHANNEL_CREATE", dm)] {
        assert!(!matches!(
            rig.before(event, &data.to_string()),
            Some(Verdict::Drop | Verdict::Replace(_))
        ));
    }
    rig.disable("NoPendingCount");
}

#[test]
fn show_roles_in_chat_can_restore_roles_even_after_hiding_every_role() {
    use crate::plugin_api::{extensions, message_accessories};
    let mut rig = Rig::new();
    let plugin = "ShowRolesInChat";
    crate::api::state::reset();
    rig.builtin(plugin);
    let guild = json!({"id":"222","roles":[{"id":"1","position":1,"name":"Reader"},{"id":"2","position":5,"name":"Writer","colors":{"primary_color":255}}]});
    crate::api::state::ingest("GUILD_CREATE", &guild.to_string());
    let message =
        json!({"id":"42","channel_id":"23","guild_id":"222","author":{"id":"111"},"member":{"roles":["1","2"]}});
    crate::api::state::ingest("MESSAGE_CREATE", &message.to_string());
    let slot = "message_decoration";
    let render = || message_accessories::resolve_nodes(slot, 23, 42, extensions::visible_for_slot(slot));
    let menu =
        json!({"navId":"message","navIds":["message"],"channelId":"23","messageId":"42","guildId":"222","children":[]});
    for (name, action) in [
        ("Writer", "vc-hide-role-chat"),
        ("Reader", "vc-hide-role-chat"),
        ("", "vc-unhide-2"),
        ("Writer", ""),
    ] {
        render();
        rig.pump();
        let nodes = render();
        if name.is_empty() {
            assert!(nodes.is_empty());
        } else {
            let icon = &nodes[0].meta["node"]["children"][0];
            assert_eq!(icon["tooltip"], name);
            if name == "Writer" {
                assert_eq!(icon["color"], "#0000ff");
            }
        }
        if action.is_empty() {
            break;
        }
        let Some(Verdict::Replace(rows)) = rig.before("equicord:context-menu-patch", &menu.to_string()) else {
            panic!("missing role menu")
        };
        assert!(rows.contains(action), "{rows}");
        rig.click(
            "context_menu",
            plugin,
            action,
            json!({"target":"message","channelId":"23","messageId":"42","guildId":"222"}),
        );
    }
    crate::api::state::reset();
}

#[test]
fn show_hidden_things_displays_cached_details_without_changing_roles() {
    use crate::plugin_api::{extensions, message_accessories};
    let mut rig = Rig::new();
    let plugin = "ShowHiddenThings";
    crate::api::state::reset();
    settings_model::set("plugins.ShowTimeoutDuration.enabled", false);
    rig.builtin(plugin);
    let guild = json!({"id":"222","features":["INVITES_DISABLED"],"roles":[{"id":"333","position":1,"name":"Reader","permissions":"0"}],
        "members":[{"user":{"id":"111","username":"Test"},"roles":["333"],"communication_disabled_until":"2099-01-01T00:00:00Z"}]});
    assert!(!matches!(
        rig.before("GUILD_CREATE", &guild.to_string()),
        Some(Verdict::Replace(_))
    ));
    crate::api::state::ingest("GUILD_CREATE", &guild.to_string());
    rig.after("GUILD_CREATE", &guild.to_string());
    let badges = || extensions::visible_for_slot("server_list");
    assert_eq!(badges()[0].meta["tooltip"], "Invites paused");
    let menu = json!({"navId":"user-context","navIds":["user-context"],"guildId":"222","userId":"111","children":[]});
    let Some(Verdict::Replace(rows)) = rig.before("equicord:context-menu-patch", &menu.to_string()) else {
        panic!("missing menu")
    };
    assert!(rows.contains("member-details"));
    rig.click(
        "context_menu",
        plugin,
        "member-details",
        json!({"target":"user-context","guildId":"222","userId":"111"}),
    );
    rig.pump();
    assert!(
        crate::components::plugin_modal::OPENED
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .to_string()
            .contains("Reader")
    );
    let slot = "message_decoration";
    let render = |id| message_accessories::resolve_nodes(slot, 23, id, extensions::visible_for_slot(slot));
    for (id, active) in [(50, true), (51, false)] {
        crate::api::state::ingest(
            "MESSAGE_CREATE",
            &json!({"id":id.to_string(),"channel_id":"23","guild_id":"222","author":{"id":"111"}}).to_string(),
        );
        render(id);
        rig.pump();
        assert_eq!(!render(id).is_empty(), active);
        rig.after(
            "GUILD_MEMBER_UPDATE",
            r#"{"guild_id":"222","user":{"id":"111"},"communication_disabled_until":null}"#,
        );
    }
    rig.after("GUILD_UPDATE", r#"{"id":"222","features":[]}"#);
    assert!(badges().is_empty());
}

#[test]
fn batch4_gateway_rewriters_permissions_polls_pronouns_platforms_and_media() {
    let mut rig = Rig::new();

    // NoPushToTalk + ShowHiddenChannels + ShowResourceChannels + ShowHiddenThings + OverrideForumDefaults + NoPendingCount + NoServerEmojis + NoProfileThemes
    rig.builtin("NoPushToTalk");
    rig.builtin("ShowHiddenChannels");
    rig.builtin("ShowResourceChannels");
    rig.builtin("ShowHiddenThings");
    rig.builtin("OverrideForumDefaults");
    rig.builtin("NoPendingCount");
    rig.builtin("NoServerEmojis");
    rig.builtin("NoProfileThemes");
    settings_model::put("plugins.OverrideForumDefaults.defaultLayout", json!(2));
    settings_model::put("plugins.OverrideForumDefaults.defaultSortOrder", json!(1));

    let ready = json!({
        "user": { "id": "100", "theme_colors": [1, 2] },
        "users": [{ "id": "200", "theme_colors": [3, 4], "banner_color": "#ff0000" }],
        "relationships": [{ "id": "300", "type": 3 }, { "id": "200", "type": 1 }],
        "guilds": [{
            "id": "g1",
            "owner_id": "1",
            "roles": [{ "id": "r1", "permissions": "0" }, { "id": "g1", "permissions": "0" }],
            "emojis": [{ "id": "e1", "name": "pepe" }],
            "channels": [
                { "id": "c_hidden", "name": "mods", "type": 0, "permission_overwrites": [{ "id": "g1", "deny": "33555456" }] },
                { "id": "c_res", "name": "rules", "type": 0, "flags": 128 },
                { "id": "c_forum", "name": "help", "type": 15, "default_forum_layout": 1, "default_sort_order": 0 }
            ]
        }],
        "merged_members": [[{ "user_id": "100", "roles": [] }]]
    })
    .to_string();
    let Some(Verdict::Replace(out)) = rig.before("READY", &ready) else {
        panic!("expected combined Batch 4 READY rewrite");
    };
    let v: Value = serde_json::from_str(&out).unwrap();
    // Self theme preserved, other user theme stripped
    assert_eq!(v["user"]["theme_colors"], json!([1, 2]));
    assert!(v["users"][0].get("theme_colors").is_none());
    assert_eq!(v["relationships"].as_array().unwrap().len(), 2);
    // Server emojis cleared
    assert!(v["guilds"][0]["emojis"].as_array().unwrap().is_empty());
    // Hidden channel revealed + VAD deny cleared
    let hidden_ch = &v["guilds"][0]["channels"][0];
    assert_eq!(hidden_ch["name"], "🔒-mods");
    assert_eq!(hidden_ch["permission_overwrites"][0]["deny"], "0");
    // Resource channel flag (128) cleared
    assert_eq!(v["guilds"][0]["channels"][1]["flags"], 0);
    // Forum defaults overridden
    assert_eq!(v["guilds"][0]["channels"][2]["default_forum_layout"], 2);
    assert_eq!(v["guilds"][0]["channels"][2]["default_sort_order"], 1);
    let perms: u64 = v["guilds"][0]["roles"][0]["permissions"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_ne!(perms & (1 << 25), 0);
    assert_eq!(perms & ((1 << 40) | (1 << 5)), 0);

    settings_model::put("plugins.OverrideForumDefaults.defaultLayout", json!(1));
    settings_model::put("plugins.OverrideForumDefaults.defaultSortOrder", json!(0));
    for p in [
        "NoPushToTalk",
        "ShowHiddenChannels",
        "ShowResourceChannels",
        "ShowHiddenThings",
        "OverrideForumDefaults",
        "NoPendingCount",
        "NoServerEmojis",
        "NoProfileThemes",
    ] {
        plugins::unregister(p);
    }

    // BetterPollDetails + AlwaysTrust + BetterGifAltText + ShowTimeoutDuration + PlatformIndicators + UserMessagesPronouns
    rig.builtin("BetterPollDetails");
    rig.builtin("AlwaysTrust");
    rig.builtin("BetterGifAltText");
    rig.builtin("ShowTimeoutDuration");
    rig.builtin("PlatformIndicators");
    rig.builtin("UserMessagesPronouns");

    let future_iso = "2099-01-01T00:00:00.000Z";
    rig.after(
        "READY",
        &json!({
            "user": { "id": "100" },
            "guilds": [{
                "id": "g1",
                "members": [{ "user": { "id": "200" }, "communication_disabled_until": future_iso }],
                "presences": [{ "user": { "id": "200" }, "client_status": { "desktop": "online", "mobile": "online" } }]
            }]
        })
        .to_string(),
    );

    let msg = json!({
        "id": "m_batch4",
        "guild_id": "g1",
        "author": { "id": "200", "username": "alex" },
        "member": { "nick": "Alex", "pronouns": "They/Them" },
        "attachments": [{ "filename": "happy_cat_dance.gif", "content_type": "image/gif", "flags": 8 }],
        "poll": {
            "answers": [{ "answer_id": 1, "poll_media": { "text": "Yes" } }, { "answer_id": 2, "poll_media": { "text": "No" } }],
            "results": { "answer_counts": [{ "id": 1, "count": 3 }, { "id": 2, "count": 1 }] }
        }
    })
    .to_string();
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_CREATE", &msg) else {
        panic!("expected enriched Batch 4 message");
    };
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["poll"]["answers"][0]["poll_media"]["text"], "Yes");
    let poll = rig.message_accessory("BetterPollDetails", 103, 104, parsed.clone());
    assert_eq!(poll["children"][0]["children"][1]["text"], "3 votes, 75%");
    let snapshot = json!({"message_snapshots":[{"message":{"poll":{
        "answers":[
            {"answer_id":1,"poll_media":{"emoji":{"name":"👍"}}},
            {"answer_id":2,"poll_media":{"emoji":{"id":"456","name":"wave","animated":true},"text":"Wave"}}
        ],
        "results":{"answer_counts":[{"id":2,"count":1},{"id":9,"count":3}]}
    }}}]});
    let forwarded = rig.message_accessory("BetterPollDetails", 103, 107, snapshot);
    assert_valid_ui_node(&forwarded, "BetterPollDetails");
    assert_eq!(forwarded["children"][0]["children"][0]["text"], "👍");
    assert_eq!(forwarded["children"][0]["children"][1]["text"], "0 votes, 0%");
    assert_eq!(
        forwarded["children"][1]["children"][0]["src"],
        "https://cdn.discordapp.com/emojis/456.gif?size=64"
    );
    assert_eq!(forwarded["children"][1]["children"][2]["text"], "1 vote, 100%");
    assert_eq!(parsed["attachments"][0]["flags"], 8);
    assert_eq!(parsed["attachments"][0]["description"], "GIF - happy cat dance");
    assert_eq!(parsed["member"]["nick"], "Alex");

    let history = json!({
        "id": "106", "channel_id": "103", "content": "keep",
        "attachments": [
            {"filename": "happy%20cat_12.gif", "description": "GIF"},
            {"filename": "happy.gif", "description": "A dancing cat"},
            {"filename": "still.gif", "content_type": "image/png"}
        ],
        "message_snapshots": [{"message": {"embeds": [{"type": "gifv", "video": {"url":"https://example.com/cat-jump2.mp4?size=10"}}]}}]
    });
    crate::api::state::ingest("MESSAGE_CREATE", &history.to_string());
    let entries = crate::plugin_api::extensions::visible_for_slot("message_accessory");
    crate::plugin_api::message_accessories::resolve(103, 106, entries, || None);
    rig.pump();
    let updated = crate::api::state::query("message", "103", "106");
    assert_eq!(updated["content"], "keep");
    assert_eq!(updated["attachments"][0]["description"], "GIF - happy cat");
    assert_eq!(updated["attachments"][1]["description"], "A dancing cat");
    assert!(updated["attachments"][2].get("description").is_none());
    assert_eq!(
        updated["message_snapshots"][0]["message"]["embeds"][0]["title"],
        "GIF - cat jump"
    );
    rig.after("MESSAGE_CREATE", &out);
    let decorations = || {
        let entries = crate::plugin_api::extensions::visible_for_slot("message_decoration");
        crate::plugin_api::message_accessories::resolve_nodes("message_decoration", 103, 104, entries)
    };
    decorations();
    crate::plugin_api::nickname_icons::test_icons(200);
    rig.pump();
    let pronouns = decorations()
        .into_iter()
        .find(|e| e.owner == "UserMessagesPronouns")
        .unwrap();
    assert_eq!(pronouns.meta["node"]["text"], "they/them");
    let clock = decorations()
        .into_iter()
        .find(|e| e.owner == "ShowTimeoutDuration")
        .unwrap();
    let parts = &clock.meta["node"]["children"];
    assert_eq!(parts[0]["tooltip"], parts[1]["text"]);
    assert!(parts[1]["text"].as_str().unwrap().ends_with(" timeout remaining"));
    settings_model::put("plugins.ShowTimeoutDuration.displayStyle", json!("tooltip"));
    crate::plugin_api::message_accessories::refresh_decorations(None);
    decorations();
    rig.pump();
    let clock = decorations()
        .into_iter()
        .find(|e| e.owner == "ShowTimeoutDuration")
        .unwrap();
    assert_eq!(clock.meta["node"]["type"], "icon");
    rig.after(
        "GUILD_MEMBER_UPDATE",
        r#"{"guild_id":"g1","user":{"id":"200"},"communication_disabled_until":null}"#,
    );
    decorations();
    rig.pump();
    assert!(!decorations().iter().any(|e| e.owner == "ShowTimeoutDuration"));
    settings_model::write_quiet("plugins.ShowTimeoutDuration.displayStyle", None);
    let decoration = decorations()
        .into_iter()
        .find(|e| e.owner == "PlatformIndicators")
        .unwrap();
    let profiles = crate::plugin_api::nickname_icons::test_icons(200);
    let mut icons = profiles.iter().filter(|(owner, _, _)| owner == "PlatformIndicators");
    let (_, _, profile) = icons.next().expect("PlatformIndicators profile icons");
    assert!(icons.next().is_none());
    for (node, size) in [(&decoration.meta["node"], 20), (profile, 17)] {
        let children = node["children"].as_array().unwrap();
        assert_eq!(children.len(), 2);
        assert!(
            children
                .iter()
                .any(|child| child["icon"] == "equicord/platform/desktop.svg"
                    && child["size"] == size
                    && child["tooltip"] == "Desktop")
        );
        assert!(
            children
                .iter()
                .any(|child| child["icon"] == "equicord/platform/mobile.svg"
                    && child["size"] == size - 3
                    && child["tooltip"] == "Mobile")
        );
    }

    for p in [
        "BetterPollDetails",
        "AlwaysTrust",
        "BetterGifAltText",
        "ShowTimeoutDuration",
        "PlatformIndicators",
        "UserMessagesPronouns",
    ] {
        plugins::unregister(p);
    }
    crate::api::rest::clear_test_mock();
}

const SHC_SELF: &str = "390884143749136386";
const SHC_OTHER: &str = "1";
const SHC_GUILD: &str = "5000";
const SHC_STAFF: &str = "6000";
const SHC_VIEW: &str = "1024";
const SHC_ROLE: u8 = 0;
const SHC_MEMBER: u8 = 1;

fn shc_overwrite(id: &str, kind: u8, allow: &str, deny: &str) -> Value {
    json!({ "id": id, "type": kind, "allow": allow, "deny": deny })
}

fn shc_channel(id: &str, overwrites: Vec<Value>) -> Value {
    json!({ "id": id, "guild_id": SHC_GUILD, "name": "ticket", "type": 0, "permission_overwrites": overwrites })
}

fn shc_everyone_denied() -> Value {
    shc_overwrite(SHC_GUILD, SHC_ROLE, "0", SHC_VIEW)
}

fn shc_guild(owner: &str, channels: Vec<Value>) -> Value {
    json!({
        "id": SHC_GUILD,
        "properties": { "name": "Tickets", "owner_id": owner },
        "roles": [{ "id": SHC_GUILD, "permissions": SHC_VIEW }, { "id": SHC_STAFF, "permissions": "0" }],
        "channels": channels,
    })
}

fn shc_ready(guild: Value, self_roles: Option<&[&str]>) -> Value {
    let mut ready = json!({ "user": { "id": SHC_SELF, "username": "prism" }, "guilds": [guild] });
    if let Some(roles) = self_roles {
        ready["merged_members"] = json!([[{ "user_id": SHC_SELF, "roles": roles }]]);
    }
    ready
}

fn shc_dispatch(rig: &mut Rig, event: &str, data: &Value) -> Value {
    let raw = data.to_string();
    let delivered = match rig.before(event, &raw) {
        Some(Verdict::Replace(out)) => out,
        _ => raw,
    };
    crate::api::state::ingest(event, &delivered);
    serde_json::from_str(&delivered).unwrap()
}

fn shc_fetch_cancelled(rig: &mut Rig, channel: &str) -> bool {
    let request = json!({ "method": "GET", "url": format!("/channels/{channel}/messages?limit=50") }).to_string();
    matches!(rig.before("equicord:rest-before", &request), Some(Verdict::Drop))
}

fn shc_rig() -> Rig {
    let mut rig = Rig::new();
    crate::api::state::reset();
    rig.builtin("ShowHiddenChannels");
    rig
}

fn shc_done() {
    plugins::unregister("ShowHiddenChannels");
    crate::api::state::reset();
}

#[test]
fn show_hidden_channels_leaves_a_channel_a_self_role_may_view_from_ready() {
    let mut rig = shc_rig();
    let ticket = shc_channel(
        "7000",
        vec![shc_everyone_denied(), shc_overwrite(SHC_STAFF, SHC_ROLE, SHC_VIEW, "0")],
    );
    let secret = shc_channel("7001", vec![shc_everyone_denied()]);
    let ready = shc_ready(shc_guild(SHC_OTHER, vec![ticket, secret]), Some(&[SHC_STAFF]));
    let out = shc_dispatch(&mut rig, "READY", &ready);
    assert_eq!(out["guilds"][0]["channels"][0]["name"], "ticket");
    assert_eq!(out["guilds"][0]["channels"][1]["name"], "🔒-ticket");
    assert!(!shc_fetch_cancelled(&mut rig, "7000"));
    assert!(shc_fetch_cancelled(&mut rig, "7001"));
    shc_done();
}

#[test]
fn show_hidden_channels_leaves_a_created_ticket_with_a_member_overwrite_for_self() {
    let mut rig = shc_rig();
    shc_dispatch(&mut rig, "READY", &shc_ready(shc_guild(SHC_OTHER, vec![]), Some(&[])));
    let ticket = shc_channel(
        "7000",
        vec![
            shc_everyone_denied(),
            shc_overwrite(SHC_SELF, SHC_MEMBER, SHC_VIEW, "0"),
        ],
    );
    let out = shc_dispatch(&mut rig, "CHANNEL_CREATE", &ticket);
    assert_eq!(out["name"], "ticket");
    assert!(!shc_fetch_cancelled(&mut rig, "7000"));
    shc_done();
}

#[test]
fn show_hidden_channels_unhides_a_ticket_once_an_update_adds_self() {
    let mut rig = shc_rig();
    shc_dispatch(&mut rig, "READY", &shc_ready(shc_guild(SHC_OTHER, vec![]), Some(&[])));
    let created = shc_dispatch(
        &mut rig,
        "CHANNEL_CREATE",
        &shc_channel("7000", vec![shc_everyone_denied()]),
    );
    assert_eq!(created["name"], "🔒-ticket");
    assert!(shc_fetch_cancelled(&mut rig, "7000"));
    let updated = shc_channel(
        "7000",
        vec![
            shc_everyone_denied(),
            shc_overwrite(SHC_SELF, SHC_MEMBER, SHC_VIEW, "0"),
        ],
    );
    let out = shc_dispatch(&mut rig, "CHANNEL_UPDATE", &updated);
    assert_eq!(out["name"], "ticket");
    assert!(!shc_fetch_cancelled(&mut rig, "7000"));
    shc_done();
}

#[test]
fn show_hidden_channels_counts_the_owner_from_guild_properties() {
    let mut rig = shc_rig();
    let ticket = shc_channel("7000", vec![shc_everyone_denied()]);
    let out = shc_dispatch(
        &mut rig,
        "READY",
        &shc_ready(shc_guild(SHC_SELF, vec![ticket]), Some(&[])),
    );
    assert_eq!(out["guilds"][0]["channels"][0]["name"], "ticket");
    assert!(!shc_fetch_cancelled(&mut rig, "7000"));
    shc_done();
}

#[test]
fn show_hidden_channels_fails_open_when_the_guild_roles_are_unknown() {
    let mut rig = shc_rig();
    let partial = json!({ "id": SHC_GUILD, "data_mode": "partial", "partial_updates": {} });
    shc_dispatch(&mut rig, "READY", &shc_ready(partial, Some(&[SHC_STAFF])));
    let out = shc_dispatch(
        &mut rig,
        "CHANNEL_CREATE",
        &shc_channel("7000", vec![shc_everyone_denied()]),
    );
    assert_eq!(out["name"], "ticket");
    assert!(!shc_fetch_cancelled(&mut rig, "7000"));
    shc_done();
}

#[test]
fn show_hidden_channels_fails_open_when_the_self_roles_are_unknown() {
    let mut rig = shc_rig();
    shc_dispatch(&mut rig, "READY", &shc_ready(shc_guild(SHC_OTHER, vec![]), None));
    let ticket = shc_channel(
        "7000",
        vec![shc_everyone_denied(), shc_overwrite(SHC_STAFF, SHC_ROLE, SHC_VIEW, "0")],
    );
    let out = shc_dispatch(&mut rig, "CHANNEL_CREATE", &ticket);
    assert_eq!(out["name"], "ticket");
    assert!(!shc_fetch_cancelled(&mut rig, "7000"));
    shc_done();
}

fn shc_after(rig: &mut Rig, event: &str, data: &Value) {
    let raw = data.to_string();
    crate::api::state::ingest(event, &raw);
    rig.after(event, &raw);
}

fn shc_self_roles(roles: &[&str]) -> Value {
    json!({ "guild_id": SHC_GUILD, "user": { "id": SHC_SELF, "username": "prism" }, "roles": roles })
}

#[test]
fn show_hidden_channels_blocks_interactions_until_access_is_granted() {
    let mut rig = shc_rig();
    let channel = shc_channel(
        "7000",
        vec![shc_everyone_denied(), shc_overwrite(SHC_STAFF, SHC_ROLE, SHC_VIEW, "0")],
    );
    shc_dispatch(
        &mut rig,
        "READY",
        &shc_ready(shc_guild(SHC_OTHER, vec![channel]), Some(&[])),
    );
    for (roles, blocked) in [(vec![], true), (vec![SHC_STAFF], false)] {
        shc_after(&mut rig, "GUILD_MEMBER_UPDATE", &shc_self_roles(&roles));
        for (method, path) in [
            ("GET", "pins"),
            ("POST", "typing"),
            ("POST", "messages"),
            ("PUT", "messages/123/reactions/test/@me"),
        ] {
            let req = json!({"method":method,"url":format!("/channels/7000/{path}")});
            assert_eq!(
                matches!(
                    rig.before("equicord:rest-before", &req.to_string()),
                    Some(Verdict::Drop)
                ),
                blocked,
                "{path}"
            );
        }
        assert_eq!(
            matches!(
                rig.before("equicord:send", r#"{"channelId":"7000","content":"example"}"#),
                Some(Verdict::Drop)
            ),
            blocked
        );
        assert!(!shc_fetch_cancelled(&mut rig, "7001"));
    }
    shc_done();
}

#[test]
fn show_hidden_channels_follows_a_self_role_granted_and_taken_after_ready() {
    let mut rig = shc_rig();
    let general = shc_channel(
        "7000",
        vec![shc_everyone_denied(), shc_overwrite(SHC_STAFF, SHC_ROLE, SHC_VIEW, "0")],
    );
    let ready = shc_ready(shc_guild(SHC_OTHER, vec![general]), Some(&[]));
    assert_eq!(
        shc_dispatch(&mut rig, "READY", &ready)["guilds"][0]["channels"][0]["name"],
        "🔒-ticket"
    );
    assert!(shc_fetch_cancelled(&mut rig, "7000"));
    shc_after(&mut rig, "GUILD_MEMBER_UPDATE", &shc_self_roles(&[SHC_STAFF]));
    assert!(!shc_fetch_cancelled(&mut rig, "7000"));
    shc_after(&mut rig, "GUILD_MEMBER_UPDATE", &shc_self_roles(&[]));
    assert!(shc_fetch_cancelled(&mut rig, "7000"));
    shc_done();
}

#[test]
fn show_hidden_channels_follows_a_held_role_gaining_and_losing_administrator() {
    let mut rig = shc_rig();
    let ticket = shc_channel("7000", vec![shc_everyone_denied()]);
    let ready = shc_ready(shc_guild(SHC_OTHER, vec![ticket]), Some(&[SHC_STAFF]));
    shc_dispatch(&mut rig, "READY", &ready);
    assert!(shc_fetch_cancelled(&mut rig, "7000"));
    let role =
        |permissions: &str| json!({ "guild_id": SHC_GUILD, "role": { "id": SHC_STAFF, "permissions": permissions } });
    shc_after(&mut rig, "GUILD_ROLE_UPDATE", &role("8"));
    assert!(!shc_fetch_cancelled(&mut rig, "7000"));
    shc_after(&mut rig, "GUILD_ROLE_UPDATE", &role("0"));
    assert!(shc_fetch_cancelled(&mut rig, "7000"));
    shc_done();
}

#[test]
fn show_hidden_channels_forgets_a_voice_channel_the_filter_skips_on_update() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    settings_model::put("plugins.ShowHiddenChannels.channelFilter", json!(2));
    rig.builtin("ShowHiddenChannels");
    let mut voice = shc_channel("7000", vec![shc_everyone_denied()]);
    voice["type"] = json!(2);
    let mut guild = shc_guild(SHC_OTHER, vec![voice.clone()]);
    guild["voice_states"] = json!([{ "user_id": SHC_OTHER, "channel_id": "7000" }]);
    let ready = shc_ready(guild, Some(&[SHC_STAFF]));
    assert_eq!(
        shc_dispatch(&mut rig, "READY", &ready)["guilds"][0]["channels"][0]["name"],
        "🔒-ticket"
    );
    assert!(shc_fetch_cancelled(&mut rig, "7000"));
    shc_after(
        &mut rig,
        "VOICE_STATE_UPDATE",
        &json!({ "guild_id": SHC_GUILD, "user_id": SHC_OTHER, "channel_id": null }),
    );
    voice["permission_overwrites"] = json!([shc_everyone_denied(), shc_overwrite(SHC_STAFF, SHC_ROLE, SHC_VIEW, "0")]);
    assert_eq!(shc_dispatch(&mut rig, "CHANNEL_UPDATE", &voice)["name"], "ticket");
    assert!(!shc_fetch_cancelled(&mut rig, "7000"));
    settings_model::put("plugins.ShowHiddenChannels.channelFilter", json!(0));
    shc_done();
}

#[test]
fn copy_status_urls_matches_the_activity_and_original_button_index() {
    use crate::api::state;

    let mut rig = Rig::new();
    let plugin = "CopyStatusUrls";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name CopyStatusUrls\n"))
        .unwrap();
    settings_model::set("plugins.CopyStatusUrls.enabled", true);
    state::reset();
    state::ingest(
        "PRESENCE_UPDATE",
        &json!({
            "user":{"id":"848339671629299742"},
            "activities":[
                {"name":"Other","id":"other","metadata":{"button_urls":["https://example.org/other"]}},
                {"name":"Test","id":"test-app","session_id":"s1","buttons":["First","Second"],
                    "metadata":{"button_urls":["https://example.org/first"]}}
            ]
        })
        .to_string(),
    );
    rig.load(
        plugin,
        &[
            "((equicord) => {\n",
            code,
            r#"
            })({...equicord,
                native:{...equicord.native, showToast(){}, copyToClipboard(url) {
                    equicord.storage.set("copies",[...(equicord.storage.get("copies") ?? []),url]);
                    return true;
                }},
                RestAPI:{async get({url}) {
                    equicord.storage.set("request",url);
                    return {body:{button_urls:["https://example.org/wrong","https://example.org/second"]}};
                }},
                SurfaceClasses:{...equicord.SurfaceClasses, addSurfacePropsProvider(surface,get) {
                    const {onMouseDownCapture} = get();
                    return equicord.gateway.on("test:press", ({nativeId,button=2,x=5}) => {
                        const target = {nativeId,getBoundingClientRect:()=>({left:0,top:0,right:10,bottom:10})};
                        let handled = false;
                        onMouseDownCapture({button,clientX:x,clientY:2,composedPath:()=>[target],
                            preventDefault(){ handled = true; },stopPropagation(){}});
                        equicord.storage.set("handled",handled);
                    });
                }}
            });
            "#,
        ]
        .concat(),
    );
    for event in [
        json!({"nativeId":"activity-button-test-app-0","button":0}),
        json!({"nativeId":"activity-button-test-app-0","x":10}),
        json!({"nativeId":"activity-button-test-app-2"}),
        json!({"nativeId":"activity-button-stale-0"}),
        json!({"nativeId":"activity-button"}),
    ] {
        rig.after("test:press", &event.to_string());
        assert_eq!(rig.storage(plugin)["handled"], false);
    }
    rig.after("test:press", r#"{"nativeId":"activity-button-test-app-0"}"#);
    rig.pump();
    assert_eq!(rig.storage(plugin)["handled"], true);
    assert_eq!(rig.storage(plugin)["copies"], json!(["https://example.org/first"]));
    assert!(rig.storage(plugin)["request"].is_null());
    rig.after("test:press", r#"{"nativeId":"mh.kactivity-button-test-app-1.0"}"#);
    rig.pump();
    assert_eq!(
        rig.storage(plugin)["request"],
        "/users/848339671629299742/sessions/s1/activities/test-app/metadata"
    );
    assert_eq!(
        rig.storage(plugin)["copies"],
        json!(["https://example.org/first", "https://example.org/second"])
    );
    state::ingest(
        "PRESENCE_UPDATE",
        r#"{"user":{"id":"1"},"activities":[{"id":"test-app"}]}"#,
    );
    rig.after("test:press", r#"{"nativeId":"activity-button-test-app-0"}"#);
    rig.pump();
    assert_eq!(rig.storage(plugin)["handled"], false);
    assert_eq!(rig.storage(plugin)["copies"].as_array().unwrap().len(), 2);
    let menu = json!({
        "navId":"activity-context","navIds":["activity-context"],"activityId":"other",
        "children":[[{"id":"copy-activity-id","native":0}]]
    });
    let Some(Verdict::Replace(data)) = rig.before("equicord:context-menu-patch", &menu.to_string()) else {
        panic!("missing activity menu");
    };
    assert!(data.contains("copy-status-url"));
    rig.click(
        "context_menu",
        plugin,
        "copy-status-url",
        json!({"target":"activity-context"}),
    );
    assert_eq!(rig.storage(plugin)["copies"][2], "https://example.org/other");
    rig.disable(plugin);
    state::reset();
}

#[test]
fn copy_file_contents_tracks_each_attachment_until_its_own_timer_expires() {
    let mut rig = Rig::new();
    let plugin = "CopyFileContents";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name CopyFileContents\n"))
        .unwrap();
    settings_model::set("plugins.CopyFileContents.enabled", true);
    rig.load(
        plugin,
        &[
            r#"
            const timers = [];
            equicord.gateway.on("test:expire", () => timers.shift()());
            ((equicord, fetch, setTimeout, clearTimeout) => {
            "#,
            code,
            r#"
            })({...equicord, native:{...equicord.native, showToast(){},
                copyToClipboard(text) {
                    equicord.storage.set("copies",(equicord.storage.get("copies") ?? "") + text);
                    return true;
                }
            }}, async url => ({ok:true,bytes:()=>new Uint8Array([url.endsWith("a.txt") ? 65 : 66])}),
            (callback, ms) => {
                equicord.storage.set("delay",ms);
                return timers.push(callback);
            }, () => {});
            "#,
        ]
        .concat(),
    );
    let message = json!({"attachments":[
        {"id":"11","filename":"a.txt","url":"https://example.org/a.txt"},
        {"id":"12","filename":"b.txt","url":"https://example.org/b.txt"},
        {"id":"13","filename":"big.txt","url":"https://example.org/big.txt","size":6000000}
    ]});
    let row = rig.message_accessory(plugin, 1, 2, message.clone());
    assert_eq!(row["children"][2]["disabled"], true);
    for index in [0, 0, 1, 2] {
        let action = &row["children"][index]["action"];
        rig.after(
            "equicord:extension-action",
            &json!({"owner":plugin,"slot":"message_accessory","id":plugin,"action":action}).to_string(),
        );
        rig.pump();
    }
    assert_eq!(rig.storage(plugin)["copies"], "AB");
    assert_eq!(rig.storage(plugin)["delay"], 2000);
    let row = rig.message_accessory(plugin, 1, 2, message.clone());
    assert_eq!(row["children"][0]["icon"], "icons/CheckmarkSmall.svg");
    assert_eq!(row["children"][1]["tooltip"], "Copied!");
    rig.after("test:expire", "{}");
    rig.pump();
    let row = rig.message_accessory(plugin, 1, 2, message);
    assert_eq!(row["children"][0]["icon"], "icons/Copy.svg");
    assert_eq!(row["children"][1]["icon"], "icons/CheckmarkSmall.svg");
    rig.disable(plugin);
    crate::api::state::reset();
}

#[test]
fn copy_emoji_markdown_resolves_only_unambiguous_custom_selections() {
    let mut rig = Rig::new();
    let plugin = "CopyEmojiMarkdown";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name CopyEmojiMarkdown\n"))
        .unwrap();
    settings_model::set("plugins.CopyEmojiMarkdown.enabled", true);
    rig.load(
        plugin,
        &[
            "((equicord) => {\n",
            code,
            r#"
            })({...equicord, native: {
                ...equicord.native, showToast() {},
                emojiForShortcode: name => name === "wave" ? "👋" : null,
                shortcodeForEmoji: emoji => emoji === "👋" ? "wave" : null,
                copyToClipboard(text) { equicord.storage.set("copied",text); return true; }
            }});
            "#,
        ]
        .concat(),
    );
    crate::api::state::reset();
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        r#"{"id":"20","channel_id":"10","content":"<a:Cat:11> <a:Cat:11> <:Same:22> <:Same:33> <:wave:44>"}"#,
    );
    let mut menu = json!({
        "navId":"message","navIds":["message"],"channelId":"10","messageId":"20",
        "children":[[{"id":"search-google","native":0}]]
    });
    for (selection, expected) in [
        (":Cat:", Some("<a:Cat:11>")),
        ("<:Other~2:55>", Some("<:Other:55>")),
        ("<a:Spin~1:66>", Some("<a:Spin:66>")),
        (":wave:", Some("👋")),
        (":Same:", None),
        (":Unknown:", None),
        ("<:Other:55> extra", None),
    ] {
        menu["selectedText"] = json!(selection);
        let result = rig.before("equicord:context-menu-patch", &menu.to_string());
        let offered = matches!(result, Some(Verdict::Replace(ref data)) if data.contains("copy-selected-emoji"));
        assert_eq!(offered, expected.is_some(), "{selection}");
        if let Some(markdown) = expected {
            rig.click(
                "context_menu",
                plugin,
                "copy-selected-emoji",
                json!({"target":"message","channelId":"10","messageId":"20"}),
            );
            assert_eq!(rig.storage(plugin)["copied"], markdown);
        }
    }
    rig.disable(plugin);
    crate::api::state::reset();
}

#[test]
fn message_searches_open_only_the_clicked_image_or_selection() {
    let mut rig = Rig::new();
    static OPENED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    OPENED.lock().unwrap().clear();
    plugins::natives::register("openExternal", |args| {
        OPENED
            .lock()
            .unwrap()
            .push(args[0].as_str().unwrap_or_default().to_owned());
        Ok(Value::Null)
    });

    rig.builtin("ReverseImageSearch");
    settings_model::put("plugins.ReplaceGoogleSearch.replacementEngine", json!("DuckDuckGo"));
    rig.builtin("ReplaceGoogleSearch");
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        r#"{"id":"m3","channel_id":"1","content":"equicord rust","attachments":[{"id":"2","filename":"pic.png","content_type":"image/png","url":"https://cdn.discordapp.com/attachments/1/2/pic.png"},{"id":"3","filename":"second.png","content_type":"image/png","url":"https://cdn.discordapp.com/attachments/1/3/second.png"}]}"#,
    );
    let on_message = json!({ "target": "message", "channelId": "1", "messageId": "m3" });
    let mut menu = json!({
        "navId": "message", "navIds": ["message"], "channelId": "1", "messageId": "m3", "attachmentId": "3",
        "children": [[{ "id": "search-google", "native": 0 }, { "id": "copy-link", "native": 1 }]],
    });
    for (selection, id) in [
        (None, "search-google"),
        (Some("  rust & 🦀  "), "vc-search-custom-engine"),
    ] {
        menu["selectedText"] = json!(selection);
        let Some(Verdict::Replace(data)) = rig.before("equicord:context-menu-patch", &menu.to_string()) else {
            panic!("missing menu patch");
        };
        assert_eq!(
            serde_json::from_str::<Value>(&data).unwrap()["children"][0][0]["id"],
            id
        );
    }
    assert!(OPENED.lock().unwrap().is_empty());
    rig.click(
        "context_menu",
        "ReverseImageSearch",
        "search-image-Google",
        on_message.clone(),
    );
    rig.click(
        "context_menu",
        "ReplaceGoogleSearch",
        "vc-search-custom-engine",
        on_message,
    );
    {
        let urls = OPENED.lock().unwrap();
        assert_eq!(urls.len(), 2);
        assert!(urls[0].starts_with("https://lens.google.com/"), "{}", urls[0]);
        assert!(urls[0].ends_with("second.png"), "{}", urls[0]);
        assert_eq!(urls[1], "https://duckduckgo.com/?q=rust%20%26%20%F0%9F%A6%80");
    }
    let key = "plugins.ReplaceGoogleSearch.replacementEngine";
    settings_model::put(key, json!("off"));
    rig.engine.handle(Task::Setting(key.to_owned()));
    menu["selectedText"] = json!("new selection");
    let Some(Verdict::Replace(data)) = rig.before("equicord:context-menu-patch", &menu.to_string()) else {
        panic!("missing search submenu");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&data).unwrap()["children"][0][0]["id"],
        "vc-search-text"
    );
    rig.click(
        "context_menu",
        "ReplaceGoogleSearch",
        "vc-search-content-Brave",
        json!({ "target": "message" }),
    );
    assert_eq!(
        OPENED.lock().unwrap()[2],
        "https://search.brave.com/search?q=new%20selection"
    );
    settings_model::put(key, json!("custom"));
    settings_model::put("plugins.ReplaceGoogleSearch.customEngineName", json!("Lab"));
    for (base, valid) in [("file:///tmp/", false), ("https://search.example/?q=", true)] {
        settings_model::put("plugins.ReplaceGoogleSearch.customEngineURL", json!(base));
        let Some(Verdict::Replace(data)) = rig.before("equicord:context-menu-patch", &menu.to_string()) else {
            panic!("missing custom engine menu");
        };
        let patched: Value = serde_json::from_str(&data).unwrap();
        let row = &patched["children"][0][0];
        if valid {
            assert_eq!(row["label"], "Search with Lab");
            rig.click(
                "context_menu",
                "ReplaceGoogleSearch",
                "vc-search-custom-engine",
                json!({"target":"message"}),
            );
            assert_eq!(OPENED.lock().unwrap()[3], "https://search.example/?q=new%20selection");
        } else {
            let engines = row["children"].as_array().unwrap();
            assert!(!engines.iter().any(|e| e["label"] == "Lab"));
            assert!(engines.iter().any(|e| e["icon"] == "icons/GoogleNeutral.svg"));
            assert!(engines.iter().any(|e| e["icon"] == "icons/RedditNeutral.svg"));
        }
    }
    for option in ["customEngineURL", "customEngineName", "replacementEngine"] {
        settings_model::remove(&format!("plugins.ReplaceGoogleSearch.{option}"));
    }
    let mut image = json!({
        "navId":"attachment-link-context", "navIds":["image-context","attachment-link-context"],
        "channelId":"1", "children":[[{"id":"copy-native-link","native":0}]],
    });
    for (id, available) in [("missing", false), ("2", true)] {
        image["attachmentId"] = json!(id);
        let Some(Verdict::Replace(data)) = rig.before("equicord:context-menu-patch", &image.to_string()) else {
            panic!("missing image patch");
        };
        let data: Value = serde_json::from_str(&data).unwrap();
        let search = &data["children"][0][1];
        assert_eq!(search["id"] == "search-image", available);
        if available {
            assert_eq!(search["icon"], "icons/MagnifyingGlass.svg");
            assert_eq!(search["children"][0]["icon"], "icons/GoogleNeutral.svg");
        }
    }
    rig.click(
        "context_menu",
        "ReverseImageSearch",
        "search-image-all",
        json!({"target":"attachment-link-context"}),
    );
    let urls = OPENED.lock().unwrap();
    assert_eq!(urls.len(), 11);
    assert!(urls[4..].iter().all(|url| url.ends_with("pic.png")));
    drop(urls);
    plugins::unregister("ReverseImageSearch");
    plugins::unregister("ReplaceGoogleSearch");
}

#[test]
fn batch4_plus_reacts_cancel_friend_and_voice_chat_utils() {
    crate::plugins::natives::register("emojiForShortcode", |args| {
        Ok(if args[0] == "smile" { json!("😄") } else { Value::Null })
    });
    let mut rig = Rig::new();
    let rest = rig.record_rest();

    // BetterPlusReacts: ++🔥 reacts to 2nd-to-last message
    rig.builtin("BetterPlusReacts");
    rig.after("MESSAGE_CREATE", r#"{"channel_id":"1","id":"m1"}"#);
    rig.after("MESSAGE_CREATE", r#"{"channel_id":"1","id":"m2"}"#);
    let react = json!({ "channelId": "1", "content": "++🔥", "nonce": "1" }).to_string();
    assert!(matches!(rig.before("equicord:send", &react), Some(Verdict::Drop)));
    rig.pump();
    {
        let calls = rest.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["method"], "PUT");
        assert!(
            calls[0]["path"]
                .as_str()
                .unwrap()
                .starts_with("/channels/1/messages/m1/reactions/")
        );
    }
    let shortcode = json!({ "channelId":"1", "content":"++:Smile:", "nonce":"2" }).to_string();
    assert!(matches!(rig.before("equicord:send", &shortcode), Some(Verdict::Drop)));
    rig.pump();
    assert_eq!(
        rest.lock().unwrap()[1]["path"],
        "/channels/1/messages/m1/reactions/%F0%9F%98%84/@me"
    );
    let unknown = json!({ "channelId":"1", "content":"+:unknown_code:", "nonce":"3" }).to_string();
    assert!(!matches!(rig.before("equicord:send", &unknown), Some(Verdict::Drop)));
    assert_eq!(rest.lock().unwrap().len(), 2);
    plugins::unregister("BetterPlusReacts");

    // CancelFriendRequest + VoiceChatUtilities
    rest.lock().unwrap().clear();
    rig.builtin("CancelFriendRequest");
    rig.builtin("VoiceChatUtilities");
    rig.after(
        "READY",
        &json!({
            "user": { "id": "100" },
            "relationships": [{ "id": "404", "type": 4, "user": { "username": "pending_pal" } }],
            "guilds": [{ "id": "g1", "voice_states": [{ "user_id": "100", "channel_id": "vc1" }, { "user_id": "200", "channel_id": "vc1" }] }]
        })
        .to_string(),
    );
    crate::api::state::ingest("CHANNEL_CREATE", r#"{"id":"vc1","type":2,"guild_id":"g1"}"#);
    let profile = json!({
        "navId": "user-profile-overflow-menu", "navIds": ["user-profile-overflow-menu"],
        "userId": "404", "children": []
    });
    rig.before("equicord:context-menu-patch", &profile.to_string());
    rig.click(
        "context_menu",
        "CancelFriendRequest",
        "vc-cancel-outgoing-friend-request",
        json!({ "target": "user-profile-overflow-menu", "userId": "404" }),
    );
    let channel = json!({
        "navId": "channel-context", "navIds": ["channel-context"],
        "channelId": "vc1", "guildId": "g1", "children": []
    });
    rig.before("equicord:context-menu-patch", &channel.to_string());
    rig.click(
        "context_menu",
        "VoiceChatUtilities",
        "voice-tools-mute-all",
        json!({ "target": "channel-context", "channelId": "vc1", "guildId": "g1" }),
    );
    {
        let calls = rest.lock().unwrap();
        assert!(
            calls
                .iter()
                .any(|c| c["method"] == "DELETE" && c["path"] == "/users/@me/relationships/404")
        );
        assert!(
            calls
                .iter()
                .any(|c| c["method"] == "PATCH" && c["path"] == "/guilds/g1/members/200" && c["body"]["mute"] == true)
        );
    }
    for p in ["CancelFriendRequest", "VoiceChatUtilities"] {
        plugins::unregister(p);
    }
}

#[test]
fn shared_stores_commands_registry_and_send_bot_message_work_end_to_end() {
    let mut rig = Rig::new();
    static TOASTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    TOASTS.lock().unwrap().clear();
    plugins::natives::register("showToast", |args| {
        TOASTS
            .lock()
            .unwrap()
            .push(args[0].as_str().unwrap_or_default().to_owned());
        Ok(Value::Null)
    });

    crate::api::state::reset();

    // Hydrate the shared Rust client state via real wire-level gateway::inbound() frames.
    let feed = |event: &str, data: Value| {
        let frame = json!({ "op": 0, "s": 1, "t": event, "d": data }).to_string();
        if let Some(dispatch) = crate::api::gateway::inbound(frame.as_bytes()) {
            dispatch.finish();
        }
    };
    feed(
        "READY",
        json!({
            "user": { "id": "100", "username": "jake" },
            "sessions": [{ "status": "dnd", "activities": [{ "type": 0, "name": "RustRover" }] }],
            "relationships": [{ "id": "200", "type": 1 }, { "id": "300", "type": 2 }],
            "private_channels": [{ "id": "dm1", "type": 1, "recipients": [{ "id": "200", "username": "alice" }] }],
            "guilds": [{
                "id": "g1",
                "name": "Equicord Lab",
                "channels": [{ "id": "c1", "name": "general", "type": 0 }],
                "voice_states": [{ "user_id": "200", "channel_id": "vc1", "self_mute": true }],
                "presences": [{ "user": { "id": "200" }, "status": "online", "client_status": { "desktop": "online" } }]
            }]
        }),
    );
    feed(
        "MESSAGE_CREATE",
        json!({ "id": "m1", "channel_id": "c1", "author": { "id": "200", "username": "alice" }, "content": "hello store" }),
    );
    feed(
        "MESSAGE_UPDATE",
        json!({ "id": "m1", "channel_id": "c1", "content": "hello updated store" }),
    );

    // Plugin queries `equicord.stores` directly AND declares declarative `commands`!
    rig.load(
        "TestBackendStoresAndCmds",
        r#"equicord.definePlugin({
            commands: [
                {
                    name: "whoami",
                    description: "Print current user and guild count",
                    execute() {
                        const me = equicord.stores.me();
                        const st = equicord.stores.status();
                        const guilds = equicord.stores.guilds();
                        const friends = equicord.stores.friends();
                        const blocked = equicord.stores.blocked();
                        const vc = equicord.stores.voiceChannelUsers("vc1");
                        const msg = equicord.stores.message("c1", "m1");
                        return {
                            content: `${me.username}:${st.status}:g=${guilds.length}:f=${friends.length}:b=${blocked.length}:vc=${vc.length}:${msg.content}`
                        };
                    }
                },
                {
                    name: "cmds",
                    description: "List all commands via local bot reply",
                    usage: "/cmds [args]",
                    execute(ctx) {
                        const names = equicord.commands.list().map(c => c.name).join(",");
                        return { reply: `args=${ctx.args.join("|")} list=${names}` };
                    }
                }
            ]
        })"#,
    );

    assert_eq!(rig.send("/whoami"), "jake:dnd:g=1:f=1:b=1:vc=1:hello updated store");

    let cmd_payload = json!({ "channelId": "c1", "content": "/cmds alpha beta", "nonce": "2" }).to_string();
    assert!(matches!(rig.before("equicord:send", &cmd_payload), Some(Verdict::Drop)));
    assert!(
        TOASTS
            .lock()
            .unwrap()
            .iter()
            .any(|t| t.contains("args=alpha|beta") && t.contains("cmds") && t.contains("whoami")),
        "toasts={:?}",
        *TOASTS.lock().unwrap()
    );

    // Disabling the plugin removes its commands from the Rust registry automatically.
    settings_model::set("plugins.TestBackendStoresAndCmds.enabled", false);
    rig.engine
        .handle(Task::Setting("plugins.TestBackendStoresAndCmds.enabled".to_owned()));
    assert_eq!(crate::plugin_api::commands::list(), json!([]));
    crate::api::state::reset();
}

#[test]
fn commands_see_only_the_current_sends_reply_target() {
    let mut rig = Rig::new();
    rig.load(
        "ReplyTarget",
        r#"equicord.definePlugin({
            commands: [{
                name: "target",
                execute(_, { messageReference }) {
                    return { content: messageReference?.message_id ?? "none" };
                },
            }],
        });"#,
    );
    let message = json!({
        "channelId": "1", "content": "/target", "nonce": "2",
        "messageReference": { "channel_id": "1", "message_id": "3" }
    });
    let Some(Verdict::Replace(result)) = rig.before("equicord:send", &message.to_string()) else {
        panic!("missing command result");
    };
    assert_eq!(serde_json::from_str::<Value>(&result).unwrap()["content"], "3");
    assert_eq!(rig.send("/target"), "none");
}

#[test]
fn vencord_commands_parse_options_run_sub_commands_and_report_errors() {
    let mut rig = Rig::new();
    static TOASTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    TOASTS.lock().unwrap().clear();
    plugins::natives::register("showToast", |args| {
        TOASTS
            .lock()
            .unwrap()
            .push(args[0].as_str().unwrap_or_default().to_owned());
        Ok(Value::Null)
    });
    rig.load(
        "TestVencordCommands",
        r#"const { ApplicationCommandOptionType: T, ApplicationCommandInputType, findOption, sendBotMessage } = equicord.commands;
        equicord.definePlugin({
            commands: [
                {
                    name: "repeat",
                    description: "Repeat text",
                    options: [
                        { name: "count", description: "How often", type: T.INTEGER, required: true },
                        { name: "loud", description: "Shout", type: T.BOOLEAN },
                        { name: "text", description: "What", type: T.STRING, required: true },
                    ],
                    execute(args) {
                        const text = findOption(args, "text");
                        const out = Array(findOption(args, "count")).fill(text).join(" ");
                        return { content: findOption(args, "loud", false) ? out.toUpperCase() : out };
                    },
                },
                {
                    name: "pick",
                    description: "Sub commands",
                    options: [
                        { name: "user", description: "A user", type: T.SUB_COMMAND, options: [{ name: "who", description: "Who", type: T.USER, required: true }] },
                        { name: "size", description: "A size", type: T.SUB_COMMAND, options: [{ name: "value", description: "Size", type: T.STRING, required: true, choices: [{ name: "Small", value: "s" }, { name: "Large", value: "l" }] }] },
                    ],
                    inputType: ApplicationCommandInputType.BUILT_IN,
                    execute(args, ctx) {
                        sendBotMessage(ctx.channel.id, { content: `${args[0].name}=${args[0].value}` });
                    },
                },
                {
                    name: "petfile",
                    description: "Reads an attachment",
                    options: [{ name: "image", description: "Image", type: T.ATTACHMENT, required: true }],
                    inputType: ApplicationCommandInputType.BUILT_IN,
                    execute(args, ctx) {
                        const upload = equicord.commands.uploads.getUpload(ctx.channel.id, "image", equicord.commands.DraftType.SlashCommand);
                        sendBotMessage(ctx.channel.id, { content: `${findOption(args, "image")} ${upload.item.file.name} ${upload.size} ${upload.isImage}` });
                    },
                },
                {
                    name: "broken",
                    description: "Throws",
                    execute() {
                        throw new Error("nope");
                    },
                },
            ],
        })"#,
    );
    assert_eq!(rig.send("/repeat 2 two words"), "two words two words");
    assert_eq!(rig.send("/repeat text:\"a b\" count:3 loud:yes"), "A B A B A B");
    assert_eq!(
        rig.send("/repeat count:2 text:spaced out text"),
        "spaced out text spaced out text"
    );
    crate::plugin_api::commands::set_native_args(
        "/repeat 3 true a b".to_owned(),
        json!([{ "name": "count", "value": 3 }, { "name": "loud", "value": true }, { "name": "text", "value": "a b" }]),
    );
    assert_eq!(rig.send("/repeat 3 true a b"), "A B A B A B");
    assert_eq!(rig.send("/repeat 3 true a b"), "true a b true a b true a b");
    crate::plugin_api::commands::set_native_args(
        "/petfile cat.png".to_owned(),
        json!([{ "name": "image", "value": "cat.png", "upload": { "id": 7, "filename": "cat.png", "size": 3 } }]),
    );
    let send = |content: &str| json!({ "channelId": "1", "content": content, "nonce": "2" }).to_string();
    for (content, reply) in [
        ("/petfile cat.png", "cat.png cat.png 3 true"),
        ("/repeat many words", "count must be a whole number"),
        ("/repeat 2", "text is required"),
        ("/pick size Large", "value=l"),
        ("/pick user <@!123>", "who=123"),
        ("/pick other", "Pick one of user, size"),
        ("/broken", "An Error occurred while executing command \"broken\""),
    ] {
        assert!(
            matches!(rig.before("equicord:send", &send(content)), Some(Verdict::Drop)),
            "{content}"
        );
        let (sender, tasks) = channel::<Task>();
        let close = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            drop(sender);
        });
        rig.engine.run(&tasks);
        close.join().unwrap();
        assert!(
            TOASTS.lock().unwrap().iter().any(|toast| toast.contains(reply)),
            "{content}: {:?}",
            *TOASTS.lock().unwrap()
        );
    }
    let usage: Vec<Value> = crate::plugin_api::commands::list()
        .as_array()
        .unwrap()
        .iter()
        .map(|command| command["usage"].clone())
        .collect();
    assert_eq!(
        usage,
        [
            json!("/broken"),
            json!("/petfile <image>"),
            json!("/pick <user> <size>"),
            json!("/repeat <count> [loud] <text>")
        ]
    );
    rig.disable("TestVencordCommands");
    assert_eq!(crate::plugin_api::commands::list(), json!([]));
}

#[test]
fn datastore_notifications_badges_and_cloud_apis_work_end_to_end() {
    let mut rig = Rig::new();

    crate::plugin_api::badges::ingest_equicord_donors(
        br#"{"100":[{"tooltip":"Equicord Donor","badge":"https://example.com/donor.png"}]}"#,
    );

    rig.load(
        "TestBackendMilestone2",
        r#"equicord.definePlugin({
            async start() {
                await equicord.dataStore.set("greeting", { hi: "rust" });
                await equicord.dataStore.update("counter", n => (n ?? 0) + 5);
                const custom = equicord.dataStore.createStore("MyDB", "Cache");
                await custom.set("isolated", true);

                equicord.notifications.clear();
                equicord.notifications.show({ title: "Alert", body: "Persisted body", icon: "https://example.com/i.png" });
                equicord.notifications.show({ title: "Ephemeral", body: "Do not persist", noPersist: true });

                equicord.badges.addProfileBadge({
                    id: "vip-badge",
                    description: "VIP",
                    iconSrc: "https://example.com/vip.png",
                    position: equicord.badges.BadgePosition.END,
                });

                const g = await equicord.dataStore.get("greeting");
                const c = await equicord.dataStore.get("counter");
                const iso = await custom.get("isolated");
                const leaked = await equicord.dataStore.get("isolated");
                const log = equicord.notifications.getLog();
                const badges = equicord.badges.get("100");
                const cloud = equicord.settingsSync.status();

                equicord.storage.set("snapshot", {
                    greeting: g,
                    counter: c,
                    iso,
                    leaked: leaked === undefined,
                    logLen: log.length,
                    logTitle: log[0]?.title,
                    badgeIds: badges.map(b => b.id),
                    cloudDir: cloud.direction,
                });

                if (log[0]?.id) {
                    equicord.notifications.delete(log[0].id);
                }
                equicord.storage.set("afterDeleteLen", equicord.notifications.getLog().length);
            }
        })"#,
    );

    let snap = rig.storage("TestBackendMilestone2")["snapshot"].clone();
    assert_eq!(snap["greeting"], json!({ "hi": "rust" }));
    assert_eq!(snap["counter"], json!(5));
    assert_eq!(snap["iso"], json!(true));
    assert_eq!(snap["leaked"], json!(true));
    assert_eq!(snap["logLen"], json!(1));
    assert_eq!(snap["logTitle"], json!("Alert"));
    let badge_ids = snap["badgeIds"].as_array().unwrap();
    assert_eq!(badge_ids[0], "equicord_donor_badge_0");
    assert!(badge_ids.iter().any(|v| v == "vip-badge"));
    assert_eq!(snap["cloudDir"], json!("both"));
    assert_eq!(rig.storage("TestBackendMilestone2")["afterDeleteLen"], json!(0));

    // Disabling the plugin removes its registered badges automatically.
    settings_model::set("plugins.TestBackendMilestone2.enabled", false);
    rig.engine
        .handle(Task::Setting("plugins.TestBackendMilestone2.enabled".to_owned()));
    let remaining = crate::plugin_api::badges::list_plugin_badges();
    assert!(
        remaining
            .as_array()
            .unwrap()
            .iter()
            .all(|b| b["owner"] != "TestBackendMilestone2")
    );
}

#[test]
fn voice_double_click_stops_the_first_join_and_never_drops_voice_updates() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    crate::api::state::ingest(
        "READY",
        &json!({
            "user": { "id": "848339671629299742", "username": "thororen" },
            "guilds": [{ "id": "10", "channels": [
                { "id": "11", "type": 2 },
                { "id": "12", "type": 13 },
                { "id": "13", "type": 2 }
            ], "voice_states": [{ "user_id": "848339671629299742", "channel_id": "13" }] }],
            "private_channels": [{ "id": "14", "type": 1 }, { "id": "15", "type": 3 }]
        })
        .to_string(),
    );
    rig.builtin("VoiceChatDoubleClick");
    let join = "equicord:voice-join";
    for id in ["13", "14", "15", "16"] {
        assert!(matches!(
            rig.before(join, &json!({ "channel_id": id }).to_string()),
            Some(Verdict::Pass)
        ));
    }
    let voice = r#"{"channel_id":"11"}"#;
    let stage = r#"{"channel_id":"12"}"#;
    assert!(matches!(rig.before(join, voice), Some(Verdict::Drop)));
    assert!(matches!(rig.before(join, stage), Some(Verdict::Drop)));
    assert!(matches!(rig.before(join, stage), Some(Verdict::Pass)));
    assert!(matches!(rig.before(join, voice), Some(Verdict::Pass)));
    assert!(matches!(rig.before(join, voice), Some(Verdict::Drop)));
    rig.engine.fire_all_timers();
    assert!(matches!(rig.before(join, voice), Some(Verdict::Drop)));
    rig.after("READY", "{}");
    assert!(matches!(rig.before(join, voice), Some(Verdict::Drop)));
    assert!(matches!(rig.before(join, voice), Some(Verdict::Pass)));
    let frame = r#"{"op":4,"name":"VOICE_STATE_UPDATE","d":{"guild_id":"10","channel_id":"11"}}"#;
    assert!(matches!(
        rig.before("equicord:out:VOICE_STATE_UPDATE", frame),
        Some(Verdict::Pass)
    ));
    crate::api::state::reset();
}

#[test]
fn outbound_gateway_intercept_rewrites_drops_and_observes_frames() {
    let mut rig = Rig::new();

    rig.load(
        "TestOutboundGateway",
        r#"equicord.definePlugin({
            gatewaySendBefore: {
                IDENTIFY(d) {
                    d.properties.browser = "Discord iOS";
                    return d;
                },
                PRESENCE_UPDATE(d) {
                    if (d.status === "invisible") return false;
                    d.activities = [{ name: "Equicord Rust", type: 0 }];
                    return d;
                },
                4(d) {
                    d.self_deaf = true;
                    return d;
                },
            },
            gatewaySend: {
                "*"(d, frame) {
                    const seen = equicord.storage.get("seen", []);
                    seen.push(`${frame.op}:${frame.name}`);
                    equicord.storage.set("seen", seen);
                }
            }
        })"#,
    );

    // 1. IDENTIFY (op 2) rewrite (PlatformSpoofer style)
    let id_wire =
        json!({ "op": 2, "d": { "token": "redacted", "properties": { "browser": "Discord Client" } } }).to_string();
    let id_key = "equicord:out:IDENTIFY";
    let Some(Verdict::Replace(rewritten)) = rig.before(id_key, &json!({ "op": 2, "name": "IDENTIFY", "d": { "token": "redacted", "properties": { "browser": "Discord Client" } } }).to_string()) else {
        panic!("expected IDENTIFY rewrite");
    };
    let parsed: Value = serde_json::from_str(&rewritten).unwrap();
    assert_eq!(parsed["d"]["properties"]["browser"], "Discord iOS");

    // 2. PRESENCE_UPDATE (op 3) rewrite & drop
    let pres = json!({ "op": 3, "name": "PRESENCE_UPDATE", "d": { "status": "online", "activities": [] } }).to_string();
    let Some(Verdict::Replace(pres_out)) = rig.before("equicord:out:PRESENCE_UPDATE", &pres) else {
        panic!("expected PRESENCE_UPDATE rewrite");
    };
    let pres_val: Value = serde_json::from_str(&pres_out).unwrap();
    assert_eq!(pres_val["d"]["activities"][0]["name"], "Equicord Rust");

    let drop_pres =
        json!({ "op": 3, "name": "PRESENCE_UPDATE", "d": { "status": "invisible", "activities": [] } }).to_string();
    assert!(matches!(
        rig.before("equicord:out:PRESENCE_UPDATE", &drop_pres),
        Some(Verdict::Drop)
    ));

    // 3. VOICE_STATE_UPDATE (op 4 registered by numeric opcode!)
    let voice = json!({ "op": 4, "name": "VOICE_STATE_UPDATE", "d": { "guild_id": "g1", "channel_id": "c1", "self_deaf": false } }).to_string();
    let Some(Verdict::Replace(voice_out)) = rig.before("equicord:out:VOICE_STATE_UPDATE", &voice) else {
        panic!("expected VOICE_STATE_UPDATE rewrite");
    };
    let voice_val: Value = serde_json::from_str(&voice_out).unwrap();
    assert_eq!(voice_val["d"]["self_deaf"], true);

    // 4. Wildcard onSend observer
    rig.after(
        "equicord:out:IDENTIFY",
        &json!({ "op": 2, "name": "IDENTIFY", "d": {} }).to_string(),
    );
    rig.after("equicord:out:VOICE_STATE_UPDATE", &voice);
    assert_eq!(
        rig.storage("TestOutboundGateway")["seen"],
        json!(["2:IDENTIFY", "4:VOICE_STATE_UPDATE"])
    );
    let _ = id_wire;
}

#[test]
fn message_updater_keeps_unpatched_fields_and_only_publishes_a_real_patch() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        &json!({ "id": "m50", "channel_id": "c9", "content": "before", "pinned": true }).to_string(),
    );
    rig.load(
        "TestMessageUpdater",
        r#"equicord.definePlugin({
            start() {
                const { messages, stores, storage } = equicord;
                storage.set("results", [
                    messages.updateMessage("c9", "m50"),
                    messages.updateMessage("c9", "m50", { content: "after" }),
                    messages.updateMessage("other", "m50", { content: "wrong channel" }),
                    messages.updateMessage("c9", "123456789012345678"),
                    messages.updateMessage("c9", "123456789012345678", { content: "missing" }),
                ]);
                storage.set("message", stores.message("c9", "m50"));
            },
            gateway: {
                MESSAGE_UPDATE(m) {
                    const updates = equicord.storage.get("updates", []);
                    equicord.storage.set("updates", [...updates, m]);
                },
            },
        })"#,
    );
    rig.pump();
    let data = rig.storage("TestMessageUpdater");
    assert_eq!(data["results"], json!([true, true, false, false, false]));
    assert_eq!(data["message"]["pinned"], true);
    assert_eq!(data["message"]["content"], "after");
    assert_eq!(
        data["updates"],
        json!([{ "id": "m50", "channel_id": "c9", "content": "after" }])
    );
}

const HYDRATE_CHANNEL: &str = "345678901234567890";

fn mock_channel_loads(mut first: Option<Result<crate::api::rest::Response, String>>) -> Arc<Mutex<Vec<String>>> {
    let loads = Arc::new(Mutex::new(Vec::new()));
    let sink = loads.clone();
    crate::api::rest::set_test_mock(Some(move |req: &Value| {
        let path = req["path"].as_str().unwrap_or_default();
        let text = if path.ends_with("/messages?limit=50") {
            sink.lock().unwrap().push(path.to_owned());
            if let Some(answer) = first.take() {
                return answer;
            }
            json!([{ "id": "456789012345678901", "channel_id": HYDRATE_CHANNEL, "content": "loaded" }]).to_string()
        } else {
            json!({ "id": HYDRATE_CHANNEL, "type": 1 }).to_string()
        };
        Ok(crate::api::rest::Response {
            status: 200,
            headers: std::collections::BTreeMap::new(),
            bytes: text.clone().into_bytes(),
            text,
        })
    }));
    loads
}

fn stored_content(rig: &mut Rig, name: &str) -> Value {
    rig.load(
        name,
        &format!(
            r#"equicord.definePlugin({{
                start() {{
                    equicord.storage.set("content", equicord.stores.message("{HYDRATE_CHANNEL}", "456789012345678901")?.content ?? null);
                }},
            }})"#
        ),
    );
    rig.pump();
    rig.storage(name)["content"].clone()
}

#[test]
fn a_failed_channel_load_is_retried_on_the_next_open_and_a_loaded_one_is_not_asked_again() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    let channel = HYDRATE_CHANNEL.parse().unwrap();
    let loads = mock_channel_loads(Some(Ok(crate::api::rest::Response {
        status: 500,
        headers: std::collections::BTreeMap::new(),
        text: String::new(),
        bytes: Vec::new(),
    })));

    crate::plugin_api::extensions::record_active_channel(channel);
    assert_eq!(crate::api::state::query("messages", HYDRATE_CHANNEL, ""), json!([]));
    crate::plugin_api::extensions::record_active_channel(channel);
    crate::plugin_api::extensions::record_active_channel(channel);
    crate::plugin_api::extensions::clear_active_channel();

    assert_eq!(loads.lock().unwrap().len(), 2);
    assert_eq!(stored_content(&mut rig, "TestHydratedAfterFailure"), "loaded");
}

#[test]
fn a_channel_load_refused_before_discord_is_ready_runs_again_once_it_is() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    let loads = mock_channel_loads(Some(Err("Discord is not ready yet".to_owned())));

    crate::plugin_api::extensions::record_active_channel(HYDRATE_CHANNEL.parse().unwrap());
    crate::plugin_api::extensions::clear_active_channel();
    assert_eq!(loads.lock().unwrap().len(), 1);
    crate::api::state::retry_pending_hydrate();
    let deadline = Instant::now() + Duration::from_secs(5);
    while loads.lock().unwrap().len() < 2 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }

    assert_eq!(loads.lock().unwrap().len(), 2);
    assert_eq!(stored_content(&mut rig, "TestHydratedWhenReady"), "loaded");
    crate::api::state::retry_pending_hydrate();
    assert_eq!(loads.lock().unwrap().len(), 2);
}

#[test]
fn incoming_message_updates_replace_the_matching_local_visual_fields() {
    use crate::api::state::{ingest, message_override, patch_message, query, reset};

    const CHANNEL: &str = "234567890123456789";
    const MESSAGE: &str = "123456789012345678";
    let _rig = Rig::new();
    reset();
    let incoming = |payload: Value| {
        let mut fields = payload;
        fields["id"] = json!(MESSAGE);
        fields["channel_id"] = json!(CHANNEL);
        ingest("MESSAGE_UPDATE", &fields.to_string());
    };
    ingest(
        "MESSAGE_CREATE",
        &json!({ "id": MESSAGE, "channel_id": CHANNEL, "content": "original" }).to_string(),
    );
    let row = || message_override(MESSAGE.parse().unwrap()).expect("local row override");
    assert!(patch_message(
        CHANNEL,
        MESSAGE,
        &json!({
            "content": "local text",
            "embeds": [{ "title": "local embed", "description": "local body", "url": "https://example.test" }],
            "__equicordHideMedia": true
        }),
    ));

    incoming(json!({ "pinned": true }));
    assert_eq!(row().content.as_deref(), Some("local text"));
    assert_eq!(row().embed_title.as_deref(), Some("local embed"));
    incoming(json!({ "content": "remote edit" }));
    assert!(row().content.is_none());
    assert_eq!(row().embed_title.as_deref(), Some("local embed"));
    assert_eq!(query("message", CHANNEL, MESSAGE)["content"], "remote edit");

    incoming(json!({ "embeds": [] }));
    let rendered = row();
    assert!(rendered.embed_title.is_none());
    assert!(rendered.embed_description.is_none());
    assert!(rendered.embed_url.is_none());
    assert!(rendered.hide_media);

    assert!(patch_message(
        CHANNEL,
        MESSAGE,
        &json!({ "__equicordHideMedia": false })
    ));
    assert!(patch_message(
        CHANNEL,
        MESSAGE,
        &json!({ "attachments": [], "embeds": [] })
    ));
    assert!(row().media_removed);
    incoming(json!({ "attachments": [{ "id": "1", "filename": "plot.png" }] }));
    assert!(message_override(MESSAGE.parse().unwrap()).is_none());
}

#[test]
fn role_color_everywhere_shares_mention_colors_with_avatars() {
    use crate::plugin_api::{extensions, message_accessories};
    let mut rig = Rig::new();
    crate::api::state::ingest(
        "GUILD_CREATE",
        r#"{"id":"300","roles":[
        {"id":"101","position":7,"color":0},
        {"id":"102","position":4,"name":"Admin","color":255},
        {"id":"103","position":5,"color":123,"colors":{"primary_color":65536}}]}"#,
    );
    let plugin = "RoleColorEverywhere";
    let key = "plugins.RoleColorEverywhere.chatMentions";
    settings_model::set(key, true);
    settings_model::set("plugins.MentionAvatars.enabled", false);
    rig.builtin(plugin);
    let message = json!({
        "guild_id":"300","content":"<@111> <@&102> <@222> <@111> `<@&103>`",
        "mentions":[{"id":"111","username":"Alice","member":{"roles":["101","102","103"]}}]
    });
    let view = rig.message_accessory(plugin, 31, 441, message.clone());
    assert_valid_ui_node(&view, plugin);
    let rows = view["children"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["children"][0]["color"], "#010000");
    assert_eq!(rows[1]["children"][0]["text"], "@Admin");
    assert_eq!(rows[1]["children"][0]["color"], "#0000ff");
    rig.builtin("MentionAvatars");
    let view = rig.message_accessory("MentionAvatars", 31, 442, message.clone());
    assert_eq!(view["children"][0]["children"][1]["color"], "#010000");
    let entries = extensions::visible_for_slot("message_accessory");
    let rows = message_accessories::resolve(31, 442, entries, || None);
    assert_eq!(rows.iter().filter(|child| child.entry.is_some()).count(), 1);
    settings_model::set(key, false);
    rig.engine.handle(Task::Setting(key.to_owned()));
    let view = rig.message_accessory("MentionAvatars", 31, 443, message);
    assert!(view["children"][0]["children"][1]["color"].is_null());
}

#[test]
fn mention_avatars_show_guild_profiles_and_skip_escaped_mentions() {
    let mut rig = Rig::new();
    let plugin = "MentionAvatars";
    crate::api::state::ingest(
        "GUILD_CREATE",
        r#"{"id":"300","roles":[{"id":"102","name":"Admin","icon":"shield"}],
            "members":[{"user":{"id":"101","username":"A"},"nick":"Server name","avatar":"guild_avatar"}]}"#,
    );
    rig.builtin(plugin);
    let message = json!({
        "guild_id":"300",
        "content":"Hi <@!101> <@101> <@&102> <@&103> `<@104>` \\<@105>",
        "mentions":[{"id":"101","username":"A","member":{"nick":"Alice","avatar":"a_custom"}}]
    });
    let view = rig.message_accessory(plugin, 31, 441, message.clone());
    assert_valid_ui_node(&view, plugin);
    let rows = view["children"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["children"][1]["text"], "@Alice");
    assert_eq!(
        rows[0]["children"][0]["src"],
        "https://cdn.discordapp.com/guilds/300/users/101/avatars/a_custom.gif?size=256"
    );
    assert_eq!(rows[1]["children"][1]["text"], "@Admin");
    assert!(
        rows[1]["children"][0]["src"]
            .as_str()
            .unwrap()
            .contains("/role-icons/102/shield.webp")
    );
    assert_eq!(rows[2]["children"][0]["icon"], "icons/ShieldUser.svg");
    let key = "plugins.MentionAvatars.showAtSymbol";
    settings_model::set(key, false);
    rig.engine.handle(Task::Setting(key.to_owned()));
    let view = rig.message_accessory(plugin, 31, 442, message);
    assert_eq!(view["children"][0]["children"][1]["text"], "Alice");
    assert_eq!(view["children"][1]["children"][1]["text"], "@Admin");
    let view = rig.message_accessory(
        plugin,
        31,
        443,
        json!({"guild_id":"300","content":"<@101>","mentions":[{"id":"101","username":"A","avatar":"global"}]}),
    );
    assert_eq!(view["children"][0]["children"][1]["text"], "Server name");
    assert_eq!(
        view["children"][0]["children"][0]["src"],
        "https://cdn.discordapp.com/guilds/300/users/101/avatars/guild_avatar.png?size=256"
    );
}

#[test]
fn markdown_tables_render_and_toggle_independently() {
    use crate::plugin_api::{extensions, message_accessories};
    let mut rig = Rig::new();
    let plugin = "MarkdownTables";
    settings_model::set("plugins.MarkdownTables.hideToggle", false);
    rig.builtin(plugin);
    let content = "before\r\n| Name | Type | Count |\r\n| :--- | :---: | ---: |\r\n| A\\|B | Letter | 4 |\r\nshort | row\r\n\r\nAfter\r\n\r\n| x | y | z |\r\n| a | b | c |";
    let view = rig.message_accessory(plugin, 42, 5001, json!({"content":content}));
    rig.message_accessory(plugin, 42, 5006, json!({"content":content}));
    assert_valid_ui_node(&view, plugin);
    let nodes = &view["children"];
    assert_eq!(nodes.as_array().unwrap().len(), 4);
    assert_eq!(nodes[0]["label"], "Raw");
    let rows = &nodes[1]["children"];
    assert_eq!(rows[0]["children"][0]["children"][0]["weight"], 600);
    let cells = &rows[2]["children"];
    assert_eq!(cells[0]["children"][0]["text"], "A|B");
    assert_eq!(cells[1]["justify"], "center");
    assert_eq!(cells[2]["justify"], "end");
    assert_eq!(rows[4]["children"][2]["children"][0]["text"], "");
    assert_eq!(nodes[3]["children"][0]["children"][0]["children"][0]["weight"], 400);
    let render = |id| {
        let entries = extensions::visible_for_slot("message_accessory");
        message_accessories::resolve(42, id, entries, || None)
            .into_iter()
            .filter_map(|child| child.entry)
            .find(|entry| entry.owner == plugin)
            .map(|entry| entry.meta["node"].clone())
    };
    let action = json!({"slot":"message_accessory","owner":plugin,"id":plugin,"messageId":"5001","channelId":"42","action":nodes[0]["action"]});
    for expected in ["Table", "Raw"] {
        rig.after("equicord:extension-action", &action.to_string());
        let entries = extensions::visible_for_slot("message_accessory");
        message_accessories::resolve(42, 5006, entries, || panic!("unrelated table refreshed"));
        render(5001);
        rig.pump();
        let result = render(5001).unwrap();
        assert_eq!(result["children"][0]["label"], expected);
        assert_eq!(result["children"].as_array().unwrap().last().unwrap(), &nodes[3]);
    }
    let key = "plugins.MarkdownTables.hideToggle";
    settings_model::set(key, true);
    rig.engine.handle(Task::Setting(key.to_owned()));
    render(5001);
    rig.pump();
    assert_eq!(render(5001).unwrap()["children"][0]["type"], "card");
    let formatted = rig.message_accessory(
        plugin,
        42,
        5007,
        json!({"content":"Item | Time\n--- | ---\n**First** | <t:1798000000:R>\nNext | Later"}),
    );
    let card = &formatted["children"][0];
    let cells = &card["children"][2]["children"];
    assert_eq!(cells[0]["children"][0]["text"], "First");
    assert_eq!(cells[0]["children"][0]["weight"], 600);
    assert_eq!(cells[1]["children"][0]["type"], "markdown");
    assert_eq!(
        card["scrollWidth"].as_u64().unwrap(),
        cells[0]["width"].as_u64().unwrap() + cells[1]["width"].as_u64().unwrap() + 28
    );
    for (id, text) in [
        (5002, "~~~md\na|b\n---|---\n1|2\n~~~"),
        (5003, "    a|b\n    ---|---\n    1|2"),
        (5004, "a|b\n---|---\n||secret|| | x"),
        (5005, "a|b\n---|---"),
    ] {
        crate::api::state::ingest(
            "MESSAGE_CREATE",
            &json!({"id":id.to_string(),"channel_id":"42","content":text}).to_string(),
        );
        render(id);
        rig.pump();
        assert!(render(id).is_none());
    }
}

#[test]
fn replacing_a_message_accessory_keeps_its_registration_order() {
    let mut rig = Rig::new();
    rig.load(
        "TestMessageAccessoryOrder",
        r#"equicord.definePlugin({
            start() {
                const slot = equicord.ui.messageAccessories;
                slot.add("first", { label: "original" }, "123456789012345678");
                slot.add("second", { label: "second" }, "123456789012345678");
                slot.add("first", { label: "replacement", position: -1 }, "123456789012345678");
                equicord.storage.set("entries", slot.list("123456789012345678").map(e => [e.id, e.meta.label, e.meta.position ?? null]));
                equicord.storage.set("removed", slot.remove("second", "123456789012345678"));
                equicord.storage.set("remaining", slot.list("123456789012345678").map(e => e.id));
            },
        })"#,
    );
    let result = rig.storage("TestMessageAccessoryOrder");
    assert_eq!(
        result["entries"],
        json!([["first", "replacement", -1], ["second", "second", null]])
    );
    assert_eq!(result["removed"], true);
    assert_eq!(result["remaining"], json!(["first"]));
}

#[test]
fn message_accessory_factory_keys_preserve_whitespace_and_empty_strings() {
    let mut rig = Rig::new();
    rig.load(
        "TestAccessoryExactKeys",
        r#"equicord.definePlugin({
            start() {
                const slot = equicord.ui.messageAccessories;
                const ids = ["name", " name ", "", "\u001e\u001f"];
                for (const id of ids) {
                    slot.addMessageAccessory(id, () => id, undefined,
                        () => equicord.storage.set("clicked", id));
                }
                slot.addMessageAccessory(" name ", () => "replacement");
                equicord.storage.set("registered", slot.list().map(entry => entry.id));
                slot.removeMessageAccessory("name");
                equicord.storage.set("remaining", slot.list().map(entry => entry.id));
            },
        })"#,
    );
    let control_key = "\u{1e}\u{1f}";
    let result = rig.storage("TestAccessoryExactKeys");
    assert_eq!(result["registered"], json!(["name", " name ", "", control_key]));
    assert_eq!(result["remaining"], json!([" name ", "", control_key]));
    rig.after(
        "equicord:extension-action",
        &json!({
            "slot": "message_accessory",
            "owner": "TestAccessoryExactKeys",
            "id": control_key,
            "action": "open",
        })
        .to_string(),
    );
    assert_eq!(rig.storage("TestAccessoryExactKeys")["clicked"], control_key);
}

#[test]
fn message_accessory_factory_ids_are_shared_and_replacements_keep_position() {
    use crate::plugin_api::extensions::visible_for_slot;
    use crate::plugin_api::message_accessories::resolve;

    const CHANNEL: u64 = 234567890123456789;
    const MESSAGE: u64 = 123456789012345678;
    let mut rig = Rig::new();
    rig.load(
        "TestAccessoryFirstOwner",
        r#"equicord.definePlugin({
            start() {
                const slot = equicord.ui.messageAccessories;
                slot.addMessageAccessory("shared", () => "original", undefined,
                    () => equicord.storage.set("oldAction", true));
                slot.addMessageAccessory("next", () => "next");
                slot.add("shared", { label: "targeted" }, "123456789012345678");
            },
        })"#,
    );
    let render = || {
        resolve(CHANNEL, MESSAGE, visible_for_slot("message_accessory"), || None)
            .into_iter()
            .filter_map(|child| child.entry)
            .collect::<Vec<_>>()
    };
    render();
    rig.pump();
    assert_eq!(render()[0].meta["node"]["text"], "original");

    rig.load(
        "TestAccessorySecondOwner",
        r#"equicord.definePlugin({
            start() {
                equicord.ui.messageAccessories.addMessageAccessory("shared", () => "replacement", 1,
                    ({ action, messageId }) => equicord.storage.set("action", [action, messageId]));
            },
        })"#,
    );
    render();
    rig.pump();

    let entries = render();
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].owner, "TestAccessorySecondOwner");
    assert_eq!(entries[0].meta["position"], 1);
    assert_eq!(entries[0].meta["node"]["text"], "replacement");
    assert_eq!(entries[1].meta["node"]["text"], "next");
    assert_eq!(entries[2].meta["label"], "targeted");
    rig.after(
        "equicord:extension-action",
        &json!({
            "slot": "message_accessory", "owner": "TestAccessorySecondOwner", "id": "shared",
            "channelId": CHANNEL.to_string(), "messageId": MESSAGE.to_string(), "action": "open"
        })
        .to_string(),
    );
    assert_eq!(
        rig.storage("TestAccessorySecondOwner")["action"],
        json!(["open", MESSAGE.to_string()])
    );
    rig.after(
        "equicord:extension-action",
        &json!({
            "slot": "message_accessory", "owner": "TestAccessoryFirstOwner", "id": "shared",
            "channelId": CHANNEL.to_string(), "messageId": MESSAGE.to_string(), "action": "open"
        })
        .to_string(),
    );
    assert!(rig.storage("TestAccessoryFirstOwner")["oldAction"].is_null());

    rig.load(
        "TestAccessoryThirdOwner",
        r#"equicord.definePlugin({
            start() {
                equicord.ui.messageAccessories.removeMessageAccessory("shared");
            },
        })"#,
    );
    render();
    rig.pump();
    let entries = render();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].meta["node"]["text"], "next");
    assert_eq!(entries[1].meta["label"], "targeted");
}

#[test]
fn an_async_message_accessory_ignores_a_superseded_result_and_clears_a_failed_one() {
    use crate::plugin_api::extensions::visible_for_slot;
    use crate::plugin_api::message_accessories::{invalidate, resolve};

    let mut rig = Rig::new();
    rig.load(
        "AsyncAccessory",
        r#"equicord.definePlugin({
            start() { this.jobs = []; },
            renderMessageAccessory(_, show) {
                show("loading " + this.jobs.length);
                return new Promise((resolve, reject) => this.jobs.push({ resolve, reject }));
            },
            gateway: {
                FINISH({ index, fail }) {
                    const job = this.jobs[index];
                    if (fail) job.reject(new Error("failed"));
                    else job.resolve("ready " + index);
                },
            },
        })"#,
    );
    let text = || {
        resolve(88, 99, visible_for_slot("message_accessory"), || None)
            .into_iter()
            .find_map(|child| child.entry)
            .map(|entry| entry.meta["node"]["text"].clone())
    };
    assert_eq!(text(), None);
    rig.pump();
    assert_eq!(text(), Some(json!("loading 0")));
    assert!(invalidate("88", "99"));
    text();
    rig.pump();
    rig.after("FINISH", r#"{"index":0}"#);
    assert_eq!(text(), Some(json!("loading 1")));
    rig.after("FINISH", r#"{"index":1}"#);
    assert_eq!(text(), Some(json!("ready 1")));
    assert!(invalidate("88", "99"));
    text();
    rig.pump();
    rig.after("FINISH", r#"{"index":2,"fail":true}"#);
    assert_eq!(text(), None);
}

#[test]
fn message_accessory_factories_render_per_message_and_refresh_on_updater_calls() {
    use crate::plugin_api::extensions::visible_for_slot;
    use crate::plugin_api::message_accessories::resolve;

    const CHANNEL: u64 = 234567890123456789;
    const MESSAGE: u64 = 123456789012345678;
    const OTHER: u64 = 345678901234567890;
    const HISTORICAL: u64 = 456789012345678901;
    let children = |message| {
        resolve(CHANNEL, message, visible_for_slot("message_accessory"), || {
            (message == HISTORICAL).then(|| "uncached history".to_owned())
        })
    };
    let render = |message| {
        children(message)
            .into_iter()
            .filter_map(|child| child.entry)
            .collect::<Vec<_>>()
    };
    let node_text = |entries: &[crate::plugin_api::extensions::ExtensionEntry]| {
        entries
            .iter()
            .map(|entry| entry.meta["node"]["text"].clone())
            .collect::<Vec<_>>()
    };
    let mut rig = Rig::new();
    crate::api::state::reset();
    for (id, content) in [(MESSAGE, "one"), (OTHER, "two")] {
        crate::api::state::ingest(
            "MESSAGE_CREATE",
            &json!({ "id": id.to_string(), "channel_id": CHANNEL.to_string(), "content": content }).to_string(),
        );
    }
    rig.load(
        "TestMessageAccessoryFactory",
        r#"equicord.definePlugin({
            renderMessageAccessory({ message }) {
                return this.prefix + message.content + (message.badge ? " " + message.badge : "");
            },
            start() {
                this.prefix = "Initial ";
                const api = equicord.ui.messageAccessories;
                api.addMessageAccessory("numeric", ({ message }) => message.content === "one" ? 42 : null, -1,
                    ({ channelId, messageId, action }) => equicord.storage.set("action", [channelId, messageId, action]));
                api.addMessageAccessory("failed", () => { throw new Error("fixture error"); }, -Infinity);
                api.addMessageAccessory("empty", () => null, NaN);
            },
            gateway: {
                QA_RERENDER({ channelId, messageId }) {
                    this.prefix = "Refreshed ";
                    equicord.messages.updateMessage(channelId, messageId);
                },
                QA_PATCH({ channelId, messageId }) {
                    equicord.messages.updateMessage(channelId, messageId, { content: "patched" });
                },
                QA_HISTORICAL_PATCH({ channelId, messageId }) {
                    equicord.storage.set("historicalPatchAccepted", equicord.messages.updateMessage(channelId, messageId, { badge: "local badge" }));
                    equicord.storage.set("historicalStoreFields", [
                        equicord.stores.message(channelId, messageId)?.badge,
                        equicord.stores.message("876543210123456789", messageId),
                    ]);
                },
                QA_REMOVE() {
                    equicord.ui.messageAccessories.removeMessageAccessory("numeric");
                },
            },
        })"#,
    );
    assert!(render(MESSAGE).is_empty());
    assert!(render(OTHER).is_empty());
    assert!(render(HISTORICAL).is_empty());
    rig.pump();
    let first = render(MESSAGE);
    assert_eq!(node_text(&first), vec![json!("Initial one"), json!("42")]);
    assert_eq!(first[1].meta["position"], -1);
    let first_children = children(MESSAGE);
    assert_eq!(first_children.len(), 4);
    assert_eq!(first_children[2].position, Some(0.0));
    assert!(first_children[2].entry.is_none());
    assert_eq!(first_children[3].position, Some(0.0));
    assert!(first_children[3].entry.is_none());
    assert_eq!(node_text(&render(OTHER)), vec![json!("Initial two")]);
    assert_eq!(node_text(&render(HISTORICAL)), vec![json!("Initial uncached history")]);
    crate::plugin_api::message_decorations::remember_rendered(CHANNEL, HISTORICAL);
    let historical_args = json!({ "channelId": CHANNEL.to_string(), "messageId": HISTORICAL.to_string() }).to_string();
    rig.after("QA_HISTORICAL_PATCH", &historical_args);
    assert_eq!(
        rig.storage("TestMessageAccessoryFactory")["historicalPatchAccepted"],
        true
    );
    assert_eq!(
        rig.storage("TestMessageAccessoryFactory")["historicalStoreFields"],
        json!(["local badge", null])
    );
    render(HISTORICAL);
    rig.pump();
    assert_eq!(
        node_text(&render(HISTORICAL)),
        vec![json!("Initial uncached history local badge")]
    );
    crate::api::state::ingest(
        "MESSAGE_UPDATE",
        &json!({ "id": HISTORICAL.to_string(), "channel_id": CHANNEL.to_string(), "badge": "newer badge" }).to_string(),
    );
    render(HISTORICAL);
    rig.pump();
    assert_eq!(
        node_text(&render(HISTORICAL)),
        vec![json!("Initial uncached history newer badge")]
    );
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        &json!({ "id": HISTORICAL.to_string(), "channel_id": CHANNEL.to_string(), "content": "hydrated history" })
            .to_string(),
    );
    assert_eq!(
        node_text(&render(HISTORICAL)),
        vec![json!("Initial uncached history newer badge")]
    );
    rig.pump();
    assert_eq!(
        node_text(&render(HISTORICAL)),
        vec![json!("Initial hydrated history newer badge")]
    );
    crate::api::state::ingest(
        "MESSAGE_UPDATE",
        &json!({ "id": HISTORICAL.to_string(), "channel_id": CHANNEL.to_string(), "badge": "server badge" })
            .to_string(),
    );
    render(HISTORICAL);
    rig.pump();
    assert_eq!(
        node_text(&render(HISTORICAL)),
        vec![json!("Initial hydrated history server badge")]
    );
    rig.after(
        "equicord:extension-action",
        &json!({
            "slot": "message_accessory",
            "owner": "TestMessageAccessoryFactory",
            "id": "numeric",
            "channelId": CHANNEL.to_string(),
            "messageId": MESSAGE.to_string(),
            "action": "open",
        })
        .to_string(),
    );
    assert_eq!(
        rig.storage("TestMessageAccessoryFactory")["action"],
        json!([CHANNEL.to_string(), MESSAGE.to_string(), "open"])
    );

    let args = json!({ "channelId": CHANNEL.to_string(), "messageId": MESSAGE.to_string() }).to_string();
    rig.after("QA_RERENDER", &args);
    assert_eq!(node_text(&render(MESSAGE)), vec![json!("Initial one"), json!("42")]);
    rig.pump();
    assert_eq!(node_text(&render(MESSAGE)), vec![json!("Refreshed one"), json!("42")]);
    rig.after("QA_PATCH", &args);
    assert_eq!(node_text(&render(MESSAGE)), vec![json!("Refreshed one"), json!("42")]);
    rig.pump();
    assert_eq!(node_text(&render(MESSAGE)), vec![json!("Refreshed patched")]);
    rig.after("QA_REMOVE", "{}");
    render(OTHER);
    rig.pump();
    assert_eq!(node_text(&render(OTHER)), vec![json!("Refreshed two")]);
    crate::api::state::ingest(
        "MESSAGE_UPDATE",
        &json!({ "id": OTHER.to_string(), "channel_id": CHANNEL.to_string(), "content": "received edit" }).to_string(),
    );
    render(OTHER);
    rig.pump();
    assert_eq!(node_text(&render(OTHER)), vec![json!("Refreshed received edit")]);
    rig.disable("TestMessageAccessoryFactory");
    assert!(render(MESSAGE).is_empty());
}

#[test]
fn user_voice_show_updates_other_participants_when_someone_leaves() {
    use crate::api::state;
    use crate::plugin_api::extensions;
    let mut rig = Rig::new();
    state::reset();
    state::ingest(
        "READY",
        r#"{"user":{"id":"100"},"private_channels":[{"id":"21","type":3,"name":"Group"}]}"#,
    );
    for (id, name) in [("200", "Alice"), ("201", "Bob")] {
        state::ingest(
            "VOICE_STATE_UPDATE",
            &json!({"user_id":id,"channel_id":"21","member":{"nick":name,"user":{"id":id,"username":name}}})
                .to_string(),
        );
    }
    rig.builtin("UserVoiceShow");
    let tooltip = || {
        extensions::all_entries()
            .into_iter()
            .find(|e| e.id == "user-voice-show-msg-200")
            .unwrap()
            .meta["tooltip"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let initial = tooltip();
    assert!(
        initial.contains("Participants (2)") && initial.contains("Alice") && initial.contains("Bob"),
        "{initial}"
    );
    let leave = r#"{"user_id":"201","channel_id":null}"#;
    state::ingest("VOICE_STATE_UPDATE", leave);
    rig.after("VOICE_STATE_UPDATE", leave);
    let remaining = tooltip();
    assert!(
        remaining.contains("Participants (1): Alice") && !remaining.contains("Bob"),
        "{remaining}"
    );
    state::reset();
}

#[test]
fn usrbg_loads_profile_banners_without_banners_everywhere_and_prefers_nitro() {
    use crate::plugin_api::profile_sections::{test_modal_sections, test_sections};
    let mut rig = Rig::new();
    settings_model::set("plugins.USRBG.enabled", true);
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name USRBG\n"))
        .unwrap();
    rig.load("USRBG", &["((equicord,fetch)=>{\n",code,r#"
    })({...equicord,stores:{...equicord.stores,profile:id=>id==="200000000000000001"?{user_profile:{banner:"nitro"}}:null},
       native:{...equicord.native,setUsrbgBanners:data=>equicord.storage.set("banners",data===null?"removed":JSON.parse(data).bucket)}},
       async()=>({ok:true,json:async()=>({endpoint:"https://example.org",bucket:"banners",prefix:"u/",users:{
          "200000000000000000":"etag","200000000000000001":"other"
       }})}));
    "#].concat());
    let user = 200000000000000000;
    test_sections(user, false);
    test_modal_sections(user);
    test_sections(user + 1, false);
    test_sections(user + 2, false);
    rig.pump();
    assert_eq!(rig.storage("USRBG")["banners"], "banners");
    let node = test_sections(user, false)[0].2.clone();
    assert_eq!(node["src"], "https://example.org/banners/u/200000000000000000?etag");
    assert_eq!(test_modal_sections(user)[0].2, node);
    assert!(test_sections(user + 1, false).is_empty());
    assert!(test_sections(user + 2, false).is_empty());
    rig.disable("USRBG");
    assert_eq!(rig.storage("USRBG")["banners"], "removed");
}

#[test]
fn user_pfp_prefers_local_avatars_and_respects_nitro_and_server_settings() {
    use crate::plugin_api::extensions::visible_for_slot;
    use crate::plugin_api::message_accessories::{DECORATION, resolve_nodes};
    use crate::plugin_api::profile_sections::test_sections;
    let mut rig = Rig::new();
    let key = "plugins.UserPFP.overrideServerAvatars";
    settings_model::set("plugins.UserPFP.enabled", true);
    settings_model::put(key, json!(false));
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name UserPFP\n"))
        .unwrap();
    rig.load(
        "UserPFP",
        &[
            "((equicord,fetch)=>{\n",
            code,
            r#"
    })({...equicord,dataStore:{...equicord.dataStore,get:async()=>({"200":"https://example.org/local.png"})}},
       async()=>({ok:true,json:async()=>({avatars:{
          "200":"https://raw.githubusercontent.com/UserPFP/img/main/200.png",
          "201000000000000000":"https://raw.githubusercontent.com/UserPFP/img/main/201.gif",
          "202":"https://example.org/untrusted.png"
       }})}));
    "#,
        ]
        .concat(),
    );
    let render = |id| resolve_nodes(DECORATION, 721, id, visible_for_slot(DECORATION));
    for (id, user, avatar, member) in [
        (722, "200", None, None),
        (723, "201000000000000000", None, None),
        (724, "202", None, None),
        (725, "200", Some("a_nitro"), None),
        (726, "201000000000000000", None, Some("server")),
    ] {
        crate::api::state::ingest("MESSAGE_CREATE", &json!({"id":id.to_string(),"channel_id":"721","author":{"id":user,"avatar":avatar},"member":{"avatar":member}}).to_string());
        render(id);
    }
    test_sections(201000000000000000, false);
    rig.pump();
    assert_eq!(render(722)[0].meta["node"]["src"], "https://example.org/local.png");
    assert_eq!(
        render(723)[0].meta["node"]["src"],
        "https://raw.githubusercontent.com/UserPFP/img/main/201.gif"
    );
    assert_eq!(
        test_sections(201000000000000000, false)[0].2["src"],
        render(723)[0].meta["node"]["src"]
    );
    for id in 724..=726 {
        assert!(render(id).is_empty());
    }
    settings_model::remove(key);
    crate::api::state::reset();
}

#[test]
fn pronouns_use_cached_guild_profiles_for_history_and_skip_bots_and_self() {
    use crate::plugin_api::extensions::visible_for_slot;
    use crate::plugin_api::message_accessories::{DECORATION, resolve_nodes};
    let mut rig = Rig::new();
    let plugin = "UserMessagesPronouns";
    let key = "plugins.UserMessagesPronouns.showSelf";
    settings_model::set("plugins.UserMessagesPronouns.enabled", true);
    settings_model::put(key, json!(false));
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name UserMessagesPronouns\n"))
        .unwrap();
    rig.load(plugin, &["((equicord)=>{\n", code, r#"
        })({...equicord,stores:{...equicord.stores,profilePronouns:()=>({"10:200":"She/Her","200":"They/Them","100":"Me"})}});
    "#].concat());
    rig.after("READY", r#"{"user":{"id":"100"}}"#);
    let render = |id| resolve_nodes(DECORATION, 901, id, visible_for_slot(DECORATION));
    for (id, user, guild, bot) in [
        (902, "200", "10", false),
        (903, "200", "11", false),
        (904, "200", "10", true),
        (905, "100", "10", false),
    ] {
        crate::api::state::ingest(
            "MESSAGE_CREATE",
            &json!({"id":id.to_string(),"channel_id":"901","guild_id":guild,"author":{"id":user,"bot":bot}})
                .to_string(),
        );
        render(id);
    }
    rig.pump();
    assert_eq!(render(902)[0].meta["node"]["text"], "she/her");
    assert_eq!(render(903)[0].meta["node"]["text"], "they/them");
    assert!(render(904).is_empty());
    assert!(render(905).is_empty());
    settings_model::remove(key);
    crate::api::state::reset();
}

#[test]
fn message_decoration_factories_get_author_props_and_stop_after_removal() {
    use crate::plugin_api::extensions::visible_for_slot;
    use crate::plugin_api::message_accessories::{DECORATION, resolve_nodes, resolve_nodes_with};

    const CHANNEL: u64 = 234567890123456789;
    const MESSAGE: u64 = 123456789012345678;
    const OTHER: u64 = 345678901234567890;
    let render = |message| {
        resolve_nodes(DECORATION, CHANNEL, message, visible_for_slot(DECORATION))
            .into_iter()
            .map(|entry| (entry.id, entry.meta["node"].clone()))
            .collect::<Vec<_>>()
    };
    let mut rig = Rig::new();
    crate::api::state::reset();
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        &json!({
            "id": MESSAGE.to_string(), "channel_id": CHANNEL.to_string(), "content": "one",
            "author": { "id": "848339671629299742", "username": "thororen" }, "member": { "nick": "thor" },
        })
        .to_string(),
    );
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        &json!({
            "id": OTHER.to_string(), "channel_id": CHANNEL.to_string(), "content": "two",
            "author": { "id": "1", "username": "nobody" },
        })
        .to_string(),
    );
    rig.load(
        "TestMessageDecorationFactory",
        r#"equicord.definePlugin({
            renderMessageDecoration({ author, message, compact }) {
                return message.content === "one" ? [author.nick, String(compact)] : null;
            },
            start() {
                equicord.ui.messageDecorations.addMessageDecoration("extra", ({ author }) => {
                    equicord.storage.set("extraCalls", (equicord.storage.get("extraCalls") ?? 0) + 1);
                    return author.nick;
                });
            },
            gateway: {
                QA_REMOVE() {
                    equicord.storage.set("removed", equicord.ui.messageDecorations.removeMessageDecoration("extra"));
                },
            },
        })"#,
    );
    assert!(render(MESSAGE).is_empty());
    render(OTHER);
    rig.pump();
    let first = render(MESSAGE);
    assert_eq!(first.len(), 2);
    assert_eq!(first[0].0, "TestMessageDecorationFactory");
    assert_eq!(first[0].1["type"], "row");
    assert_eq!(
        first[0].1["children"],
        json!([{ "type": "text", "text": "thor" }, { "type": "text", "text": "false" }])
    );
    assert_eq!(first[1].1, json!({ "type": "text", "text": "thor" }));
    assert_eq!(
        render(OTHER),
        vec![("extra".to_owned(), json!({ "type": "text", "text": "nobody" }))]
    );
    assert_eq!(rig.storage("TestMessageDecorationFactory")["extraCalls"], 2);

    rig.after("QA_REMOVE", "{}");
    assert_eq!(rig.storage("TestMessageDecorationFactory")["removed"], true);
    crate::plugin_api::message_accessories::invalidate(&CHANNEL.to_string(), &MESSAGE.to_string());
    render(MESSAGE);
    rig.pump();
    assert_eq!(
        render(MESSAGE).iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
        ["TestMessageDecorationFactory"]
    );
    assert_eq!(rig.storage("TestMessageDecorationFactory")["extraCalls"], 2);
    let compact = || {
        let props = json!({ "compact": true });
        resolve_nodes_with(DECORATION, CHANNEL, MESSAGE, visible_for_slot(DECORATION), &props)
            .into_iter()
            .map(|entry| entry.meta["node"]["children"][1].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(compact(), [json!({ "type": "text", "text": "false" })]);
    rig.pump();
    assert_eq!(compact(), [json!({ "type": "text", "text": "true" })]);
    rig.disable("TestMessageDecorationFactory");
    assert!(render(MESSAGE).is_empty());
}

#[test]
fn invisible_chat_only_marks_messages_with_hidden_content() {
    use crate::api::state;
    use crate::plugin_api::extensions::visible_for_slot;
    use crate::plugin_api::message_accessories::{POPOVER, resolve_nodes};

    let mut rig = Rig::new();
    state::reset();
    rig.builtin("InvisibleChat");
    let indicator = rig.message_accessory(
        "InvisibleChat",
        11,
        21,
        json!({"content":"hello\u{2060}\u{200c}\u{2061} world"}),
    );
    assert_eq!(indicator["children"][0]["icon"], "icons/Lock.svg");
    state::ingest(
        "MESSAGE_CREATE",
        r#"{"id":"22","channel_id":"11","content":"plain text"}"#,
    );
    for (id, visible) in [(21, true), (22, false), (23, false)] {
        resolve_nodes(POPOVER, 11, id, visible_for_slot(POPOVER));
        rig.pump();
        let buttons = resolve_nodes(POPOVER, 11, id, visible_for_slot(POPOVER));
        assert_eq!(buttons.iter().any(|b| b.owner == "InvisibleChat"), visible);
    }
    state::reset();
}

#[test]
fn image_filename_hover_uses_gif_links_and_optional_full_urls() {
    use crate::api::state;
    use crate::plugin_api::extensions::visible_for_slot;
    use crate::plugin_api::message_accessories::{POPOVER, resolve_nodes};

    let mut rig = Rig::new();
    state::reset();
    rig.builtin("ImageFilename");
    let path = "https://cdn.example.org/images/view.PNG?size=256";
    for (id, full) in [(501, false), (502, true)] {
        settings_model::set("plugins.ImageFilename.showFullUrl", full);
        state::ingest(
            "MESSAGE_CREATE",
            &json!({
                "id":id.to_string(), "channel_id":"81",
                "attachments":[{"id":"90","url":"https://cdn.example.org/file.txt"},{"id":id.to_string(),"url":path}],
                "embeds":[{"type":"gifv","url":"https://media.tenor.com/a"},{"url":"https://nottenor.com/a"}]
            })
            .to_string(),
        );
        resolve_nodes(POPOVER, 81, id, visible_for_slot(POPOVER));
        rig.pump();
        let shown = resolve_nodes(POPOVER, 81, id, visible_for_slot(POPOVER));
        let name = if full { path } else { "view.PNG" };
        assert_eq!(shown[0].meta["label"], format!("{name}\nhttps://media.tenor.com/a"));
        for attachment in [id.to_string(), "90".to_owned(), "99".to_owned()] {
            let menu = json!({"navId":"image-context","navIds":["image-context"],"channelId":"81","attachmentId":attachment,"children":[]});
            let shown = matches!(rig.before("equicord:context-menu-patch", &menu.to_string()),
                Some(Verdict::Replace(rows)) if rows.contains("image-filename") && rows.contains(name) && !rows.contains("tenor.com"));
            assert_eq!(shown, attachment == id.to_string());
        }
    }
    settings_model::set("plugins.ImageFilename.showFullUrl", false);
    state::reset();
}

#[test]
fn show_all_buttons_checks_channel_pin_permissions() {
    use crate::api::state;
    use crate::plugin_api::extensions::visible_for_slot;
    use crate::plugin_api::message_accessories::{POPOVER, resolve_nodes};
    let mut rig = Rig::new();
    state::reset();
    state::ingest(
        "READY",
        r#"{"user":{"id":"1"},"guilds":[],"private_channels":[{"type":1,"id":"10"}]}"#,
    );
    state::ingest("GUILD_CREATE",&json!({"id":"2","roles":[{"id":"2","permissions":"0"}],
        "members":[{"user":{"id":"1"},"roles":[]}],"channels":[{"id":"11","type":0,"guild_id":"2"},
        {"id":"12","type":0,"guild_id":"2","permission_overwrites":[{"id":"1","type":1,"allow":(1u64<<51).to_string()}]}]}).to_string());
    rig.builtin("ShowAllMessageButtons");
    for (channel, expected) in [(10, 1), (11, 0), (12, 1), (13, 0)] {
        let id = channel + 100;
        state::ingest(
            "MESSAGE_CREATE",
            &json!({"id":id.to_string(),"channel_id":channel.to_string(),"content":"example"}).to_string(),
        );
        let render = || resolve_nodes(POPOVER, channel, id, visible_for_slot(POPOVER));
        render();
        rig.pump();
        assert_eq!(render().len(), expected, "channel {channel}");
    }
}

#[test]
fn download_all_attachments_only_offers_original_urls_when_enabled() {
    use crate::plugin_api::extensions::visible_for_slot;
    use crate::plugin_api::message_accessories::{POPOVER, resolve_nodes};

    const OWNER: &str = "DownloadAllAttachments";
    static REQUEST: std::sync::Mutex<Value> = std::sync::Mutex::new(Value::Null);
    let mut rig = Rig::new();
    crate::api::state::reset();
    plugins::natives::register("downloadAttachments", |args| {
        *REQUEST.lock().unwrap() = args.clone();
        Ok(Value::Bool(true))
    });
    rig.builtin(OWNER);
    let proxy = "https://media.discordapp.net/attachments/1/2/img.png";
    let original = "https://cdn.discordapp.com/attachments/1/2/img.png";
    let key = "plugins.DownloadAllAttachments.downloadAllFileTypes";
    for (id, all, size) in [(11, false, 40 << 20), (12, true, 40 << 20), (13, true, (1 << 30) + 1)] {
        settings_model::set(key, all);
        let message = id.to_string();
        crate::api::state::ingest(
            "MESSAGE_CREATE",
            &json!({
                "id":message, "channel_id":"10", "attachments":[
                    {"filename":"img.png", "size":size, "proxy_url":proxy, "url":original}
                ]
            })
            .to_string(),
        );
        resolve_nodes(POPOVER, 10, id, visible_for_slot(POPOVER));
        rig.pump();
        rig.click(POPOVER, OWNER, OWNER, json!({"channelId":"10", "messageId":message}));
        let request = REQUEST.lock().unwrap().take();
        if size > 1 << 30 {
            assert!(request.is_null());
        } else {
            let urls = if all { json!([proxy, original]) } else { json!([proxy]) };
            assert_eq!(request, json!([message, [{"name":"img.png", "urls":urls}]]));
        }
    }
    settings_model::set(key, false);
    crate::api::state::reset();
}

#[test]
fn find_reply_checks_uncached_targets_and_discards_late_jumps() {
    use crate::plugin_api::extensions::visible_for_slot;
    use crate::plugin_api::message_accessories::{POPOVER, resolve_nodes};

    let mut rig = Rig::new();
    crate::api::state::reset();
    let plugin = "FindReply";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name FindReply\n"))
        .unwrap();
    settings_model::set("plugins.FindReply.enabled", true);
    rig.load(
        plugin,
        &[
            r#"
        let finish;
        equicord.gateway.on("test:reply", data => finish({body:[data]}));
        ((equicord) => {
        "#,
            code,
            r#"
        })({...equicord,
            native: {...equicord.native, openChannel: (...args) => equicord.storage.set("jump", args)},
            RestAPI: {get({query}) {
                equicord.storage.set("after", query.after);
                return new Promise(resolve => {finish = resolve;});
            }}
        });
        "#,
        ]
        .concat(),
    );
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        r#"{"id":"14","channel_id":"50","message_reference":{"message_id":"10"}}"#,
    );
    let render = |id| resolve_nodes(POPOVER, 50, id, visible_for_slot(POPOVER));
    render(10);
    render(11);
    rig.pump();
    assert_eq!(render(10)[0].meta["label"], "Jump to Reply");
    assert!(render(11).is_empty());
    rig.click(
        POPOVER,
        plugin,
        plugin,
        json!({"channelId":"50","messageId":"10","guildId":"9"}),
    );
    assert_eq!(rig.storage(plugin)["jump"], json!(["50", "9", "14"]));
    let key = "plugins.FindReply.hideButtonIfNoReply";
    settings_model::set(key, false);
    rig.engine.handle(Task::Setting(key.to_owned()));
    render(12);
    rig.pump();
    rig.click(
        POPOVER,
        plugin,
        plugin,
        json!({"channelId":"50","messageId":"12","guildId":"9"}),
    );
    assert_eq!(rig.storage(plugin)["after"], "12");
    rig.after("equicord:channel-select", r#"{"channelId":"51"}"#);
    rig.after(
        "test:reply",
        r#"{"id":"15","channel_id":"50","message_reference":{"message_id":"12"}}"#,
    );
    rig.pump();
    assert_eq!(rig.storage(plugin)["jump"], json!(["50", "9", "14"]));
    settings_model::remove(key);
    crate::api::state::reset();
}

#[test]
fn message_popover_factories_click_the_latest_item_of_their_message_and_follow_the_ui_switch() {
    use crate::plugin_api::extensions::visible_for_slot;
    use crate::plugin_api::message_accessories::{POPOVER, invalidate_slot, resolve_nodes};

    const CHANNEL: u64 = 234567890123456789;
    const MESSAGE: u64 = 123456789012345678;
    const OTHER: u64 = 345678901234567890;
    const OWNER: &str = "TestMessagePopoverFactory";
    let render = |message| resolve_nodes(POPOVER, CHANNEL, message, visible_for_slot(POPOVER));
    let mut rig = Rig::new();
    crate::api::state::reset();
    for (id, content) in [(MESSAGE, "one"), (OTHER, "two")] {
        crate::api::state::ingest(
            "MESSAGE_CREATE",
            &json!({ "id": id.to_string(), "channel_id": CHANNEL.to_string(), "content": content }).to_string(),
        );
    }
    rig.load(
        OWNER,
        r#"equicord.definePlugin({
            messagePopoverButton: {
                icon: "icons/Settings.svg",
                render(message) {
                    if (message.content !== "one") return null;
                    const round = this.round = (this.round ?? 0) + 1;
                    return {
                        label: "Copy",
                        icon: "icons/Copy.svg",
                        dangerous: true,
                        onClick: event => equicord.storage.set("clicked", [message.id, event.messageId, round]),
                        onContextMenu: () => equicord.storage.set("context", message.id),
                    };
                },
            },
        })"#,
    );
    let listed = visible_for_slot(POPOVER);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].meta["icon"], "icons/Settings.svg");
    assert!(render(MESSAGE).is_empty());
    render(OTHER);
    rig.pump();
    let shown = render(MESSAGE);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].meta["label"], "Copy");
    assert_eq!(shown[0].meta["icon"], "icons/Copy.svg");
    assert_eq!(shown[0].meta["color"], "danger");
    assert!(render(OTHER).is_empty());

    assert!(invalidate_slot(POPOVER, CHANNEL, MESSAGE));
    render(MESSAGE);
    rig.pump();
    let click = json!({ "channelId": CHANNEL.to_string(), "messageId": MESSAGE.to_string() });
    rig.click("message_popover", OWNER, OWNER, click.clone());
    assert_eq!(
        rig.storage(OWNER)["clicked"],
        json!([MESSAGE.to_string(), MESSAGE.to_string(), 2])
    );
    rig.after(
        "equicord:extension-context",
        &json!({ "slot": "message_popover", "owner": OWNER, "id": OWNER, "messageId": MESSAGE.to_string() })
            .to_string(),
    );
    assert_eq!(rig.storage(OWNER)["context"], MESSAGE.to_string());
    rig.click(
        "message_popover",
        OWNER,
        OWNER,
        json!({ "channelId": CHANNEL.to_string(), "messageId": OTHER.to_string(), }),
    );
    assert_eq!(rig.storage(OWNER)["clicked"][2], 2);

    let key = format!("uiElements.messagePopoverButtons.{OWNER}.enabled");
    settings_model::set(&key, false);
    crate::plugin_api::extensions::on_setting_changed(&key);
    assert!(visible_for_slot(POPOVER).is_empty());
    settings_model::set(&key, true);
    crate::plugin_api::extensions::on_setting_changed(&key);
    assert_eq!(render(MESSAGE).len(), 1);
}

#[test]
fn message_popover_items_keep_separator_disabled_tooltip_and_aria_fields_and_hear_tooltip_events() {
    use crate::plugin_api::extensions::visible_for_slot;
    use crate::plugin_api::message_accessories::{POPOVER, resolve_nodes};

    const CHANNEL: u64 = 234567890123456789;
    const MESSAGE: u64 = 123456789012345678;
    const OTHER: u64 = 345678901234567890;
    const OWNER: &str = "TestMessagePopoverFields";
    let render = |message| resolve_nodes(POPOVER, CHANNEL, message, visible_for_slot(POPOVER));
    let mut rig = Rig::new();
    crate::api::state::reset();
    for (id, content) in [(MESSAGE, "one"), (OTHER, "two")] {
        crate::api::state::ingest(
            "MESSAGE_CREATE",
            &json!({ "id": id.to_string(), "channel_id": CHANNEL.to_string(), "content": content }).to_string(),
        );
    }
    rig.load(
        OWNER,
        r#"equicord.definePlugin({
            messagePopoverButton: {
                icon: "icons/Language.svg",
                render(message) {
                    return {
                        label: "Translate",
                        icon: "icons/Language.svg",
                        separator: true,
                        disabled: message.content === "two",
                        ariaLabel: "Translate message",
                        tooltipText: "Translate to English",
                        onTooltipShow: () => equicord.storage.set("tooltip", ["shown", message.id]),
                        onTooltipHide: () => equicord.storage.set("tooltip", ["hidden", message.id]),
                    };
                },
            },
        })"#,
    );
    render(MESSAGE);
    render(OTHER);
    rig.pump();
    let shown = render(MESSAGE);
    assert_eq!(shown.len(), 1);
    let meta = &shown[0].meta;
    assert_eq!(meta["separator"], true);
    assert_eq!(meta["ariaLabel"], "Translate message");
    assert_eq!(meta["tooltipText"], "Translate to English");
    assert_eq!(meta["tooltipEvents"], true);
    assert_eq!(meta.get("disabled"), None);
    assert_eq!(meta.get("tooltip"), None);
    let disabled = render(OTHER);
    assert_eq!(disabled[0].meta["disabled"], true);
    assert_eq!(disabled[0].meta["color"], "muted");

    let tooltip = |shown: bool| {
        json!({ "slot": "message_popover", "owner": OWNER, "id": OWNER, "messageId": MESSAGE.to_string(), "shown": shown })
            .to_string()
    };
    rig.after("equicord:extension-tooltip", &tooltip(true));
    assert_eq!(rig.storage(OWNER)["tooltip"], json!(["shown", MESSAGE.to_string()]));
    rig.after("equicord:extension-tooltip", &tooltip(false));
    assert_eq!(rig.storage(OWNER)["tooltip"], json!(["hidden", MESSAGE.to_string()]));
}

#[test]
fn gateway_send_ui_extensions_notices_styles_and_message_updater_work_end_to_end() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    let _ = crate::api::gateway::drain_queued_sends();

    // Seed one message in the shared Rust client store.
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        &json!({ "id": "m50", "channel_id": "c9", "content": "before patch" }).to_string(),
    );

    rig.load(
        "TestBackendMilestone4",
        r#"equicord.definePlugin({
            start() {
                equicord.gateway.send(4, { guild_id: "g1", channel_id: "vc9", self_mute: false, self_deaf: false });
                equicord.ui.contextMenus.add("message", { id: "copy-id", label: "Copy ID" });
                equicord.ui.chatButtons.add("silent-toggle", { label: "Silent" });
                equicord.ui.userArea.add("fake-deafen", { label: "Fake Deafen" });
                const noticeId = equicord.notices.show({ color: "INFO", message: "Backend ready", buttonText: "Nice" });
                equicord.styles.setQuickCss("/* quick */ .a { color: #fff; }");
                equicord.styles.writeTheme("neon", "/* neon */");
                equicord.styles.register("main-css", ".btn { opacity: 1; }");
                const updated = equicord.messages.updateMessage("c9", "m50", { content: "after patch" });

                equicord.storage.set("out", {
                    menus: equicord.ui.contextMenus.list("message").map(x => x.id),
                    counts: equicord.ui.counts(),
                    noticeId,
                    currentNotice: equicord.notices.current()?.message,
                    quickCss: equicord.styles.getQuickCss(),
                    themes: equicord.styles.listThemes(),
                    stylesCount: equicord.styles.list().filter(s => s.owner === "TestBackendMilestone4").length,
                    updated,
                    patchedContent: equicord.stores.message("c9", "m50")?.content,
                });
            },
            gateway: {
                MESSAGE_UPDATE(m) {
                    if (m.id === "m50") equicord.storage.set("sawUpdate", m.content);
                }
            }
        })"#,
    );
    rig.pump();

    let out = rig.storage("TestBackendMilestone4")["out"].clone();
    assert_eq!(out["menus"], json!(["copy-id"]));
    assert_eq!(out["counts"]["context_menu"], json!(1));
    assert_eq!(out["counts"]["chat_button"], json!(1));
    assert_eq!(out["counts"]["user_area"], json!(1));
    assert_eq!(out["currentNotice"], json!("Backend ready"));
    assert_eq!(out["quickCss"], json!("/* quick */ .a { color: #fff; }"));
    assert_eq!(
        out["themes"],
        json!([
            "amoled-dark.theme.css",
            "catppuccin-mocha.theme.css",
            "dracula.theme.css",
            "midnight.theme.css",
            "neon.theme.css",
            "nord.theme.css",
            "rose-pine.theme.css"
        ])
    );
    assert_eq!(out["stylesCount"], json!(1));
    assert_eq!(out["updated"], json!(true));
    assert_eq!(out["patchedContent"], json!("after patch"));
    assert_eq!(rig.storage("TestBackendMilestone4")["sawUpdate"], json!("after patch"));

    // Verify outbound gateway frame queued cleanly.
    let queued = crate::api::gateway::drain_queued_sends();
    assert_eq!(queued.len(), 1);
    let wire: Value = serde_json::from_str(&queued[0]).unwrap();
    assert_eq!(wire["op"], 4);
    assert_eq!(wire["d"]["channel_id"], "vc9");

    // Disabling the plugin auto-cleans its UI extensions, notices, and plugin stylesheets.
    settings_model::set("plugins.TestBackendMilestone4.enabled", false);
    rig.engine
        .handle(Task::Setting("plugins.TestBackendMilestone4.enabled".to_owned()));
    assert!(
        crate::plugin_api::extensions::list(None, None)
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["owner"] != "TestBackendMilestone4")
    );
    assert!(
        crate::plugin_api::notices::list()
            .as_array()
            .unwrap()
            .iter()
            .all(|n| n["owner"] != "TestBackendMilestone4")
    );
    assert!(
        crate::api::styles::list_styles()
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["owner"] != "TestBackendMilestone4")
    );
    crate::api::state::reset();
}

#[test]
fn ignore_activities_toggles_current_apps_and_keeps_the_restore_action() {
    let mut rig = Rig::new();
    let plugin = "IgnoreActivities";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name IgnoreActivities\n"))
        .unwrap();
    settings_model::set("plugins.IgnoreActivities.enabled", true);
    rig.load(
        plugin,
        &[
            "((equicord)=>{\n",
            code,
            r#"
    })({...equicord,
        stores: {...equicord.stores, status: () => ({status:"online", activities:equicord.storage.get("visible", [
            {application_id:"111",name:"Puzzle"}, {application_id:"111",name:"Puzzle"}, {type:4,name:"Custom Status"}
        ])})},
        gateway: {...equicord.gateway, send(_op, data) {equicord.storage.set("visible",data.activities);}}
    });
    "#,
        ]
        .concat(),
    );
    let menu = rig.render_ui(plugin, "idsList").unwrap();
    assert_valid_ui_node(&menu, "IgnoreActivities.idsList");
    assert_eq!(menu.to_string().matches("ignore:111").count(), 1);
    rig.ui_action(plugin, "idsList", "ignore:111", None);
    assert_eq!(
        rig.storage(plugin)["visible"],
        json!([{"type":4,"name":"Custom Status"}])
    );
    let menu = rig.render_ui(plugin, "idsList").unwrap().to_string();
    assert!(menu.contains("unignore:111") && menu.contains("Puzzle"));
    rig.ui_action(plugin, "idsList", "unignore:111", None);
    assert!(!rig.render_ui(plugin, "idsList").unwrap().to_string().contains("Puzzle"));
}

#[test]
fn ignore_activities_imports_the_selected_custom_rpc_profile() {
    let mut rig = Rig::new();
    rig.builtin("IgnoreActivities");
    let profiles = "plugins.CustomRPC.profiles";
    let selected = "plugins.CustomRPC.selectedProfileId";
    settings_model::put(
        profiles,
        json!([
            {"id":"a","appID":"100000000000000000"},
            {"id":"b","appID":"200000000000000000"},
            {"id":"c","appID":""}
        ]),
    );
    for id in ["b", "b", "c", "missing"] {
        settings_model::put(selected, json!(id));
        rig.ui_action("IgnoreActivities", "importCustomRPC", "import", None);
    }
    assert_eq!(
        rig.storage("IgnoreActivities")["idsList"],
        "200000000000000000, 100000000000000000"
    );
    settings_model::put(profiles, json!([]));
    settings_model::put(selected, Value::Null);
    crate::api::gateway::drain_queued_sends();
}

#[test]
fn custom_rpc_ignores_disabled_edits_and_late_assets_for_another_profile() {
    let mut rig = Rig::new();
    let plugin = "CustomRPC";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name CustomRPC\n"))
        .unwrap();
    let enabled = "plugins.CustomRPC.enablePresence";
    settings_model::set("plugins.CustomRPC.enabled", true);
    settings_model::set(enabled, false);
    settings_model::put(
        "plugins.CustomRPC.profiles",
        json!([
            {"id":"a","appID":"100000000000000000","appName":"Alpha","imageBig":"logo"},
            {"id":"b","appID":"200000000000000000","appName":"Beta","imageSmall":"logo"}
        ]),
    );
    rig.load(
        plugin,
        &[
            r#"
            const requests = [], frames = [];
            equicord.gateway.on("test:asset", ({id}) => requests.shift()({body:[{name:"logo",id}]}));
            ((equicord) => {
            "#,
            code,
            r#"
            })({...equicord,
                gateway: {...equicord.gateway, send(op, data) {
                    frames.push(data.activities);
                    equicord.storage.set("frames", frames);
                }},
                RestAPI: {get: () => new Promise(resolve => requests.push(resolve))}
            });
            "#,
        ]
        .concat(),
    );
    rig.pump();
    rig.ui_action(plugin, "config", "select-profile", Some("a"));
    rig.ui_action(plugin, "config", "field:details", Some("Offline"));
    assert!(rig.storage(plugin)["frames"].is_null());
    settings_model::set(enabled, true);
    rig.engine.handle(Task::Setting(enabled.to_owned()));
    rig.ui_action(plugin, "config", "select-profile", Some("b"));
    rig.after("test:asset", r#"{"id":"111"}"#);
    rig.pump();
    let saved = rig.storage(plugin);
    assert_eq!(saved["frames"][0][0]["details"], "Offline");
    assert_eq!(saved["frames"][1][0]["name"], "Beta");
    assert_eq!(saved["frames"].as_array().unwrap().len(), 2);
    rig.after("test:asset", r#"{"id":"222"}"#);
    rig.pump();
    assert_eq!(rig.storage(plugin)["frames"][2][0]["assets"]["small_image"], "222");
    settings_model::set(enabled, false);
    rig.engine.handle(Task::Setting(enabled.to_owned()));
    rig.ui_action(plugin, "config", "select-profile", Some("add"));
    let saved = rig.storage(plugin);
    assert_eq!(saved["frames"][3], json!([]));
    assert_eq!(saved["frames"].as_array().unwrap().len(), 4);
    for key in [
        enabled,
        "plugins.CustomRPC.profiles",
        "plugins.CustomRPC.selectedProfileId",
    ] {
        settings_model::remove(key);
    }
}

#[test]
fn custom_idle_disabled_preserves_manual_status_and_phone_notifications() {
    let mut rig = Rig::new();
    settings_model::put("plugins.CustomIdle.idleTimeout", json!(0));
    rig.builtin("CustomIdle");
    for (status, afk) in [("dnd", true), ("invisible", true), ("online", true), ("idle", false)] {
        let frame = json!({"op":3,"name":"PRESENCE_UPDATE","d":{"status":status,"afk":afk,"since":null}});
        let Some(Verdict::Replace(result)) = rig.before("equicord:out:PRESENCE_UPDATE", &frame.to_string()) else {
            panic!("missing presence frame for {status}");
        };
        assert_eq!(serde_json::from_str::<Value>(&result).unwrap(), frame);
    }
    for afk in [true, false] {
        let frame = json!({"op":3,"name":"PRESENCE_UPDATE","d":{"status":"idle","afk":afk,"since":1000}});
        let Some(Verdict::Replace(result)) = rig.before("equicord:out:PRESENCE_UPDATE", &frame.to_string()) else {
            panic!("expected auto-idle suppression");
        };
        let result: Value = serde_json::from_str(&result).unwrap();
        assert_eq!(result["d"]["status"], "online");
        assert_eq!(result["d"]["afk"], afk);
        assert!(result["d"]["since"].is_null());
    }
    settings_model::remove("plugins.CustomIdle.idleTimeout");
}

#[test]
fn batch5_presence_and_rpc_plugins_intercept_and_send_outbound_frames() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    let _ = crate::api::gateway::drain_queued_sends();

    // 1. CustomRPC: profile fields + PRESENCE_UPDATE injection + config UiNode render/actions
    rig.builtin("CustomRPC");
    let tree = rig.render_ui("CustomRPC", "config").expect("CustomRPC config UI");
    assert_valid_ui_node(&tree, "CustomRPC.config");
    rig.ui_action("CustomRPC", "config", "select-profile", Some("add"));
    rig.ui_action("CustomRPC", "config", "field:appName", Some("Equicord"));
    let _ = crate::api::gateway::drain_queued_sends();
    rig.ui_action("CustomRPC", "config", "field:details", Some("Rust Port"));
    let queued = crate::api::gateway::drain_queued_sends();
    assert!(
        !queued.is_empty(),
        "CustomRPC should queue op 3 presence when a field changes"
    );
    let wire: Value = serde_json::from_str(&queued[0]).unwrap();
    assert_eq!(wire["op"], 3);
    assert_eq!(wire["d"]["activities"][0]["name"], "Equicord");
    assert_eq!(wire["d"]["activities"][0]["details"], "Rust Port");

    let pres_in =
        json!({ "op": 3, "name": "PRESENCE_UPDATE", "d": { "status": "online", "activities": [] } }).to_string();
    let Some(Verdict::Replace(pres_out)) = rig.before("equicord:out:PRESENCE_UPDATE", &pres_in) else {
        panic!("CustomRPC should inject activity into PRESENCE_UPDATE");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&pres_out).unwrap()["d"]["activities"][0]["name"],
        "Equicord"
    );
    rig.ui_action("CustomRPC", "config", "clear", None);
    let _ = crate::api::gateway::drain_queued_sends();
    rig.disable("CustomRPC");

    // 2. IgnoreActivities: filters playing activities + UiNode components valid
    settings_model::set("plugins.IgnoreActivities.ignorePlaying", true);
    rig.builtin("IgnoreActivities");
    assert_valid_ui_node(
        &rig.render_ui("IgnoreActivities", "importCustomRPC").unwrap(),
        "IgnoreActivities.importCustomRPC",
    );
    assert_valid_ui_node(
        &rig.render_ui("IgnoreActivities", "idsList").unwrap(),
        "IgnoreActivities.idsList",
    );
    let mixed = json!({
        "op": 3, "name": "PRESENCE_UPDATE",
        "d": { "status": "online", "activities": [
            { "name": "Game", "type": 0, "application_id": "111" },
            { "name": "Spotify", "type": 2, "application_id": "222" }
        ] }
    })
    .to_string();
    let Some(Verdict::Replace(filtered)) = rig.before("equicord:out:PRESENCE_UPDATE", &mixed) else {
        panic!("IgnoreActivities should strip playing activity");
    };
    let acts = serde_json::from_str::<Value>(&filtered).unwrap()["d"]["activities"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(acts.len(), 1);
    assert_eq!(acts[0]["name"], "Spotify");
    settings_model::set("plugins.IgnoreActivities.ignorePlaying", false);
    rig.disable("IgnoreActivities");

    // 3. CustomIdle: idleTimeout=0 suppresses auto-idle; remainInIdle holds idle + posts Notice until /backonline
    settings_model::put("plugins.CustomIdle.idleTimeout", json!(0));
    rig.builtin("CustomIdle");
    let go_idle = json!({ "op": 3, "name": "PRESENCE_UPDATE", "d": { "status": "idle", "afk": true, "since": 1000, "activities": [] } }).to_string();
    let Some(Verdict::Replace(stay_online)) = rig.before("equicord:out:PRESENCE_UPDATE", &go_idle) else {
        panic!("CustomIdle(0) should suppress auto-idle");
    };
    let stay_val: Value = serde_json::from_str(&stay_online).unwrap();
    assert_eq!(stay_val["d"]["status"], "online");
    assert_eq!(stay_val["d"]["afk"], true);

    settings_model::put("plugins.CustomIdle.idleTimeout", json!(10));
    settings_model::set("plugins.CustomIdle.remainInIdle", true);
    let old_idle = json!({ "op": 3, "name": "PRESENCE_UPDATE", "d": { "status": "idle", "afk": true, "since": 1, "activities": [] } }).to_string();
    let _ = rig.before("equicord:out:PRESENCE_UPDATE", &old_idle);
    let back_online = json!({ "op": 3, "name": "PRESENCE_UPDATE", "d": { "status": "online", "afk": false, "since": null, "activities": [] } }).to_string();
    let Some(Verdict::Replace(held_idle)) = rig.before("equicord:out:PRESENCE_UPDATE", &back_online) else {
        panic!("CustomIdle(remainInIdle) should keep user idle until confirmed");
    };
    let held: Value = serde_json::from_str(&held_idle).unwrap();
    assert_eq!(held["d"]["status"], "idle");
    assert_eq!(held["d"]["afk"], false);
    let notice = crate::plugin_api::notices::current().unwrap();
    rig.after("equicord:notice-action", &json!({ "id": notice["id"] }).to_string());
    let _ = crate::api::gateway::drain_queued_sends();
    rig.disable("CustomIdle");

    // 4. GameActivityToggle: registers user_area extension and turns off the showCurrentGame user setting
    let rest = rig.record_rest();
    crate::plugin_api::user_settings::ingest("READY", &json!({ "user_settings_proto": "WgoKCAoGb25saW5l" }));
    rig.builtin("GameActivityToggle");
    let slots = crate::plugin_api::extensions::list(Some("user_area"), None);
    assert!(
        slots
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["id"] == "game-activity-toggle")
    );
    rig.click("user_area", "GameActivityToggle", "game-activity-toggle", json!({}));
    assert!(
        rest.lock()
            .unwrap()
            .iter()
            .any(|r| r["method"] == "PATCH" && r["path"] == "/users/@me/settings-proto/1")
    );
    assert_eq!(
        crate::plugin_api::user_settings::get_setting("status", "showCurrentGame"),
        false
    );
    #[cfg(windows)]
    {
        let activity = plugins::all()
            .into_iter()
            .find(|p| p.name == "GameActivityToggle")
            .unwrap();
        assert!(toolbox_rows(activity).is_empty());
        let key = "plugins.GameActivityToggle.location";
        settings_model::put(key, json!("TOOLBOX"));
        rig.engine.handle(Task::Setting(key.to_owned()));
        rig.engine.handle(Task::ToolboxRefresh);
        assert_eq!(&*toolbox_rows(activity), [("Enable Game Activity", Some(false))]);
        assert!(
            !crate::plugin_api::extensions::list(Some("user_area"), None)
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["id"] == "game-activity-toggle")
        );
        toolbox_click(activity, "Enable Game Activity");
        rig.pump();
        assert_eq!(
            crate::plugin_api::user_settings::get_setting("status", "showCurrentGame"),
            true
        );
        rig.engine.handle(Task::ToolboxRefresh);
        assert_eq!(&*toolbox_rows(activity), [("Enable Game Activity", Some(true))]);
        settings_model::put(key, json!("PANEL"));
    }
    rig.disable("GameActivityToggle");
    crate::api::state::reset();
}

#[test]
fn batch5_voice_automation_plugins_follow_wait_rejoin_and_screenshare() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    let _ = crate::api::gateway::drain_queued_sends();

    let ready = json!({
        "user": { "id": "100", "username": "me" },
        "relationships": [{ "id": "200000000000000000", "type": 1 }],
        "guilds": [{
            "id": "g1",
            "channels": [{ "id": "300000000000000000", "name": "Lounge", "type": 2, "user_limit": 2 }],
            "voice_states": [
                { "user_id": "100", "channel_id": "vc-me", "guild_id": "g1", "self_mute": false, "self_deaf": false },
                { "user_id": "201", "channel_id": "300000000000000000", "guild_id": "g1" },
                { "user_id": "202", "channel_id": "300000000000000000", "guild_id": "g1" }
            ]
        }]
    })
    .to_string();
    crate::api::state::ingest("READY", &ready);

    rig.builtin("DisableCallIdle");
    let afk_pres =
        json!({ "op": 3, "name": "PRESENCE_UPDATE", "d": { "status": "idle", "afk": true, "since": 123 } }).to_string();
    assert!(matches!(
        rig.before("equicord:out:PRESENCE_UPDATE", &afk_pres),
        Some(Verdict::Pass)
    ));
    rig.disable("DisableCallIdle");

    // 2. FollowVoiceUser: follows friend into new voice channel via op 4
    rig.builtin("FollowVoiceUser");
    let user = json!({
        "navId": "user-context", "navIds": ["user-context"], "userId": "200000000000000000", "children": []
    });
    rig.before("equicord:context-menu-patch", &user.to_string());
    rig.click(
        "context_menu",
        "FollowVoiceUser",
        "fvu-follow-user",
        json!({ "target": "user-context", "userId": "200000000000000000" }),
    );
    rig.after(
        "VOICE_STATE_UPDATE",
        &json!({ "user_id": "200000000000000000", "guild_id": "g1", "channel_id": "vc-dest" }).to_string(),
    );
    let sent = crate::api::gateway::drain_queued_sends();
    assert_eq!(sent.len(), 1);
    let wire: Value = serde_json::from_str(&sent[0]).unwrap();
    assert_eq!(wire["op"], 4);
    assert_eq!(wire["d"]["channel_id"], "vc-dest");
    let leave = "plugins.FollowVoiceUser.leaveWhenUserLeaves";
    settings_model::set(leave, true);
    let friend = "200000000000000000";
    for channel in [json!("vc-dest"), Value::Null, json!("vc-me")] {
        rig.after(
            "VOICE_STATE_UPDATE",
            &json!({"user_id":friend,"channel_id":channel}).to_string(),
        );
    }
    assert!(crate::api::gateway::drain_queued_sends().is_empty());
    for _ in 0..2 {
        rig.after(
            "VOICE_STATE_UPDATE",
            &json!({"user_id":friend,"channel_id":null}).to_string(),
        );
    }
    let sent = crate::api::gateway::drain_queued_sends();
    assert_eq!(sent.len(), 1);
    let wire: Value = serde_json::from_str(&sent[0]).unwrap();
    assert_eq!(wire["d"]["guild_id"], "g1");
    assert!(wire["d"]["channel_id"].is_null());
    rig.after("RELATIONSHIP_UPDATE", &json!({"id":friend,"type":2}).to_string());
    rig.after(
        "VOICE_STATE_UPDATE",
        &json!({"user_id":friend,"channel_id":"vc-other"}).to_string(),
    );
    assert!(crate::api::gateway::drain_queued_sends().is_empty());
    settings_model::remove(leave);
    rig.disable("FollowVoiceUser");

    // 3. WaitForSlot: queues op 4 when a user leaves a full voice channel
    settings_model::set("plugins.WaitForSlot.autoJoin", true);
    settings_model::set("plugins.WaitForSlot.notificationSound", false);
    rig.builtin("WaitForSlot");
    let voice = "equicord:out:VOICE_STATE_UPDATE";
    let join =
        json!({"op":4,"name":"VOICE_STATE_UPDATE","d":{"guild_id":"g1","channel_id":"300000000000000000"}}).to_string();
    assert!(matches!(rig.before(voice, &join), Some(Verdict::Drop)));
    let wait = crate::plugin_api::notices::current().unwrap();
    assert_eq!(wait["buttonText"], "Wait");
    rig.after("equicord:notice-action", &json!({"id":wait["id"]}).to_string());
    assert!(matches!(rig.before(voice, &join), Some(Verdict::Drop)));
    assert!(crate::plugin_api::notices::current().is_none());
    let leave = json!({"op":4,"name":"VOICE_STATE_UPDATE","d":{"guild_id":"g1","channel_id":null}});
    assert!(!matches!(rig.before(voice, &leave.to_string()), Some(Verdict::Drop)));
    rig.after("READY", &ready);
    let channel_menu = json!({
        "navId": "channel-context", "navIds": ["channel-context"], "channelId": "300000000000000000", "children": []
    });
    rig.before("equicord:context-menu-patch", &channel_menu.to_string());
    rig.click(
        "context_menu",
        "WaitForSlot",
        "vc-wait-for-slot",
        json!({ "target": "channel-context", "channelId": "300000000000000000" }),
    );
    // User 202 leaves the full channel -> occupant count drops from 2 to 1 (< limit 2)
    let leave_ev = json!({ "user_id": "202", "guild_id": "g1", "channel_id": null }).to_string();
    crate::api::state::ingest("VOICE_STATE_UPDATE", &leave_ev);
    rig.after("VOICE_STATE_UPDATE", &leave_ev);
    let sent = crate::api::gateway::drain_queued_sends();
    assert_eq!(sent.len(), 1);
    let wire: Value = serde_json::from_str(&sent[0]).unwrap();
    assert_eq!(wire["op"], 4);
    assert_eq!(wire["d"]["channel_id"], "300000000000000000");
    assert!(!matches!(rig.before(voice, &join), Some(Verdict::Drop)));
    settings_model::set("plugins.WaitForSlot.autoJoin", false);
    settings_model::set("plugins.WaitForSlot.notificationSound", true);
    rig.disable("WaitForSlot");

    static TOGGLES: Mutex<Vec<&str>> = Mutex::new(Vec::new());
    plugins::natives::register("selfVoiceState", |_| Ok(json!({"mute":false,"deaf":false})));
    plugins::natives::register("toggleSelfMute", |_| {
        TOGGLES.lock().unwrap().push("mute");
        Ok(Value::Bool(true))
    });
    plugins::natives::register("toggleSelfDeaf", |_| {
        TOGGLES.lock().unwrap().push("deafen");
        Ok(Value::Bool(true))
    });
    crate::api::state::ingest("CHANNEL_CREATE", r#"{"id":"vc-stream","type":3}"#);
    settings_model::set("plugins.InstantScreenshare.autoMute", true);
    rig.builtin("InstantScreenshare");
    assert_valid_ui_node(
        &rig.render_ui("InstantScreenshare", "streamMedia").unwrap(),
        "InstantScreenshare.streamMedia",
    );
    rig.after("VOICE_STATE_UPDATE", r#"{"user_id":"100","channel_id":"unknown"}"#);
    for (deafen, already_muted) in [(false, false), (true, false), (false, true)] {
        settings_model::set("plugins.InstantScreenshare.autoDeafen", deafen);
        let join =
            json!({"user_id":"100","channel_id":"vc-stream","self_mute":already_muted,"self_deaf":false}).to_string();
        rig.after("VOICE_STATE_UPDATE", &join);
        rig.after("VOICE_STATE_UPDATE", &join);
        let sent = crate::api::gateway::drain_queued_sends();
        assert_eq!(sent.len(), 1);
        let stream_msg: Value = serde_json::from_str(&sent[0]).unwrap();
        assert_eq!(stream_msg["op"], 18);
        assert_eq!(stream_msg["d"]["channel_id"], "vc-stream");
        rig.after("VOICE_STATE_UPDATE", r#"{"user_id":"100","channel_id":null}"#);
    }
    assert_eq!(*TOGGLES.lock().unwrap(), ["mute", "deafen"]);
    settings_model::set("plugins.InstantScreenshare.instantScreenshare", false);
    settings_model::set("plugins.InstantScreenshare.keybindScreenshare", true);
    settings_model::set("plugins.InstantScreenshare.focusDiscord", false);
    settings_model::put("plugins.InstantScreenshare.shortcut", json!("Ctrl + Shift + S"));
    let shortcut = r#"{"key":"s","ctrl":true,"shift":true}"#;
    rig.after("VOICE_STATE_UPDATE", r#"{"user_id":"100","channel_id":"vc-stream"}"#);
    rig.after("equicord:keydown", r#"{"key":"s","ctrl":true}"#);
    rig.after(
        "equicord:keydown",
        r#"{"key":"s","ctrl":true,"shift":true,"repeat":true}"#,
    );
    rig.after("STREAM_CREATE", r#"{"stream_key":"call:vc-stream:200"}"#);
    rig.after("equicord:keydown", shortcut);
    rig.after("STREAM_CREATE", r#"{"stream_key":"call:vc-stream:100"}"#);
    rig.after("STREAM_DELETE", r#"{"stream_key":"call:old:100"}"#);
    rig.after("equicord:keydown", shortcut);
    let sent = crate::api::gateway::drain_queued_sends();
    assert_eq!(sent.len(), 2);
    assert_eq!(serde_json::from_str::<Value>(&sent[0]).unwrap()["op"], 18);
    let stop: Value = serde_json::from_str(&sent[1]).unwrap();
    assert_eq!(stop["op"], 19);
    assert_eq!(stop["d"]["stream_key"], "call:vc-stream:100");
    assert_eq!(*TOGGLES.lock().unwrap(), ["mute", "deafen"]);
    settings_model::set("plugins.InstantScreenshare.instantScreenshare", true);
    settings_model::set("plugins.InstantScreenshare.keybindScreenshare", false);
    settings_model::set("plugins.InstantScreenshare.focusDiscord", true);
    settings_model::put("plugins.InstantScreenshare.shortcut", json!(""));
    settings_model::set("plugins.InstantScreenshare.autoMute", false);
    rig.disable("InstantScreenshare");

    // 5. Upgraded VoiceRejoin: reconnects via real gateway.send(4, ...) on READY
    crate::api::state::reset();
    settings_model::put("plugins.VoiceRejoin.rejoinDelay", json!(0));
    settings_model::put("plugins.VoiceRejoin.preventReconnectIfCallEnded", json!("none"));
    rig.builtin("VoiceRejoin");
    rig.after("READY", r#"{"user":{"id":"100"},"guilds":[]}"#);
    rig.after(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"100","guild_id":"g1","channel_id":"vc-saved"}"#,
    );
    rig.after("READY", r#"{"user":{"id":"100"},"guilds":[]}"#);
    rig.engine.fire_all_timers();
    assert!(crate::api::gateway::drain_queued_sends().is_empty());
    crate::api::state::ingest("CHANNEL_CREATE", r#"{"id":"vc-saved","guild_id":"g1","type":2}"#);
    rig.engine.fire_all_timers();
    let (tx, rx) = channel::<Task>();
    let close = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(60));
        drop(tx);
    });
    rig.engine.run(&rx);
    close.join().unwrap();
    let sent = crate::api::gateway::drain_queued_sends();
    assert_eq!(sent.len(), 1, "VoiceRejoin should queue real op 4 gateway frame");
    let rejoin_wire: Value = serde_json::from_str(&sent[0]).unwrap();
    assert_eq!(rejoin_wire["op"], 4);
    assert_eq!(rejoin_wire["d"]["channel_id"], "vc-saved");
    settings_model::put("plugins.VoiceRejoin.rejoinDelay", json!(2));
    settings_model::put("plugins.VoiceRejoin.preventReconnectIfCallEnded", json!("both"));
    rig.disable("VoiceRejoin");
    crate::api::state::reset();
}

#[test]
fn command_attachments_larger_than_one_chunk_are_read_whole() {
    let mut rig = Rig::new();
    static TOASTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    TOASTS.lock().unwrap().clear();
    plugins::natives::register("showToast", |args| {
        TOASTS
            .lock()
            .unwrap()
            .push(args[0].as_str().unwrap_or_default().to_owned());
        Ok(Value::Null)
    });
    rig.load(
        "TestBigUpload",
        r#"const { ApplicationCommandOptionType: T, ApplicationCommandInputType, sendBotMessage } = equicord.commands;
        equicord.definePlugin({
            commands: [{
                name: "bigfile",
                description: "Reads an attachment",
                options: [{ name: "file", description: "File", type: T.ATTACHMENT, required: true }],
                inputType: ApplicationCommandInputType.BUILT_IN,
                async execute(args, ctx) {
                    const upload = equicord.commands.uploads.getUpload(ctx.channel.id, "file", equicord.commands.DraftType.SlashCommand);
                    const bytes = new Uint8Array(await upload.item.file.arrayBuffer());
                    let sum = 0;
                    for (let i = 0; i < bytes.length; i += 4099) sum = (sum + bytes[i] * (i % 251)) % 1000003;
                    sendBotMessage(ctx.channel.id, { content: `read ${bytes.length} ${sum}` });
                },
            }],
        })"#,
    );
    std::fs::create_dir_all(&rig.home).unwrap();
    let path = rig.home.join("big.bin");
    let size = 20 * 1024 * 1024 + 5;
    let bytes: Vec<u8> = (0..size).map(|i| (i % 253) as u8).collect();
    std::fs::write(&path, &bytes).unwrap();
    let sum = (0..size)
        .step_by(4099)
        .fold(0, |sum, i| (sum + usize::from(bytes[i]) * (i % 251)) % 1000003);
    crate::plugin_api::commands::UPLOADS
        .lock()
        .unwrap()
        .push((900, "TestBigUpload".to_owned(), path));
    crate::plugin_api::commands::set_native_args(
        "/bigfile big.bin".to_owned(),
        json!([{ "name": "file", "value": "big.bin", "upload": { "id": 900, "filename": "big.bin", "size": size } }]),
    );
    let message = json!({ "channelId": "1", "content": "/bigfile big.bin", "nonce": "2" }).to_string();
    assert!(matches!(rig.before("equicord:send", &message), Some(Verdict::Drop)));
    let (sender, tasks) = channel();
    *TASKS.lock().unwrap() = Some(sender);
    let started = Instant::now();
    let close = std::thread::spawn(move || {
        while started.elapsed() < Duration::from_secs(30)
            && !TOASTS.lock().unwrap().iter().any(|toast| toast.contains("read "))
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        *TASKS.lock().unwrap() = None;
    });
    rig.engine.run(&tasks);
    close.join().unwrap();
    let expected = format!("read {size} {sum}");
    assert!(
        TOASTS.lock().unwrap().iter().any(|toast| toast.contains(&expected)),
        "{:?}",
        *TOASTS.lock().unwrap()
    );
}

#[test]
fn better_commands_refresh_requests_the_selected_index_without_sending() {
    let mut rig = Rig::new();
    let rest = rig.record_rest();
    crate::api::state::reset();
    crate::api::state::ingest(
        "READY",
        &json!({
            "user": { "id": "100" },
            "users": [{ "id": "200", "bot": true }, { "id": "300" }],
            "guilds": [{ "id": "10", "channels": [{ "id": "20", "guild_id": "10", "type": 0 }] }]
        })
        .to_string(),
    );
    rig.builtin("BetterCommands");
    rig.pump();
    for (content, extra) in [
        ("/refresh", None),
        ("/refresh <@200>", Some("/applications/200/application-command-index")),
        ("/refresh 300", Some("/users/@me/application-command-index")),
    ] {
        let refresh = json!({ "channelId": "20", "content": content, "nonce": "1" }).to_string();
        assert!(matches!(rig.before("equicord:send", &refresh), Some(Verdict::Drop)));
        rig.pump();
        let calls = std::mem::take(&mut *rest.lock().unwrap());
        assert!(calls.iter().all(|call| call["method"] == "GET"));
        let mut paths: Vec<_> = calls.iter().map(|call| call["path"].as_str().unwrap()).collect();
        paths.sort_unstable();
        let mut expected = vec![
            "/channels/20/application-command-index",
            "/guilds/10/application-command-index",
        ];
        expected.extend(extra);
        expected.sort_unstable();
        assert_eq!(paths, expected, "{content}");
    }

    static TOASTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    crate::api::rest::set_test_mock(Some(|_: &Value| Err("index unavailable".to_owned())));
    TOASTS.lock().unwrap().clear();
    plugins::natives::register("showToast", |args| {
        TOASTS
            .lock()
            .unwrap()
            .push(args[0].as_str().unwrap_or_default().to_owned());
        Ok(Value::Null)
    });
    let refresh = json!({ "channelId": "c1", "content": "/refresh", "nonce": "2" }).to_string();
    assert!(matches!(rig.before("equicord:send", &refresh), Some(Verdict::Drop)));
    rig.pump();
    crate::api::state::reset();
    let toasts = std::mem::take(&mut *TOASTS.lock().unwrap());
    assert!(toasts.iter().any(|toast| toast.contains("Failed to refresh commands")));
    assert!(
        !toasts
            .iter()
            .any(|toast| toast.contains("Commands refreshed successfully"))
    );
}

#[test]
fn batch5_context_menu_and_inspection_utility_plugins() {
    let mut rig = Rig::new();
    crate::api::state::reset();

    crate::api::state::ingest(
        "READY",
        &json!({
            "user": { "id": "100", "username": "me" },
            "guilds": [{
                "id": "g1",
                "name": "Test Lab",
                "owner_id": "100",
                "member_count": 42,
                "channels": [{ "id": "c1", "guild_id": "g1", "name": "general", "type": 0 }],
                "roles": [{ "id": "r1", "name": "Admin", "position": 5, "permissions": "8" }],
                "emojis": [{ "id": "e1", "name": "blobcat", "animated": false }],
                "stickers": [{ "id": "s1", "name": "wave", "format_type": 1 }]
            }]
        })
        .to_string(),
    );
    crate::api::state::ingest("MESSAGE_CREATE", &json!({
        "id": "m99",
        "channel_id": "c1",
        "content": "files",
        "attachments": [
            { "id": "a1", "url": "https://cdn.discordapp.com/pic.png", "proxy_url": "https://media.discordapp.net/pic.png", "content_type": "image/png" },
            { "id": "a2", "url": "https://cdn.discordapp.com/doc.pdf", "proxy_url": "https://media.discordapp.net/doc.pdf", "content_type": "application/pdf" }
        ]
    }).to_string());

    for p in [
        "GuildPickerDumper",
        "DownloadAllAttachments",
        "JumpTo",
        "CopyEmojiMarkdown",
        "CopyUserURLs",
        "ServerInfo",
        "PermissionsViewer",
    ] {
        rig.builtin(p);
    }

    let sections = crate::plugin_api::extensions::visible_for_slot("profile_section");
    let shield = sections
        .iter()
        .find(|entry| entry.id == "vc-profile-view-perms")
        .unwrap();
    assert_eq!(shield.meta["location"], "roles");
    assert_eq!(shield.meta["iconOnly"], true);
    assert_eq!(shield.meta["icon"], "equicord/permissions.svg");

    for (nav, expected) in [
        (
            "guild-context",
            &[
                "emoji.download",
                "sticker.download",
                "vc-server-info",
                "perm-viewer-permissions",
            ][..],
        ),
        ("channel-context", &["vc-jump-to-first"][..]),
    ] {
        let menu = json!({
            "navId": nav, "navIds": [nav], "guildId": "g1", "channelId": "c1",
            "children": [[{ "id": "privacy", "native": 0 }]]
        });
        let Some(Verdict::Replace(data)) = rig.before(crate::plugin_api::context_menu::PATCH_EVENT, &menu.to_string())
        else {
            panic!("missing {nav} patch");
        };
        let patched: Value = serde_json::from_str(&data).unwrap();
        let groups = patched["children"].as_array().unwrap();
        for &id in expected {
            assert!(
                groups
                    .iter()
                    .filter_map(Value::as_array)
                    .flatten()
                    .any(|row| row["id"] == id),
                "missing {id} in {data}"
            );
        }
    }
    let menus = crate::plugin_api::extensions::list(Some("context_menu"), None);
    let menu_ids: Vec<&str> = menus
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["id"].as_str())
        .collect();
    for expected in ["vc-copy-emoji-markdown", "vc-copy-user-url"] {
        assert!(
            menu_ids.contains(&expected),
            "missing context menu {expected} in {menu_ids:?}"
        );
    }
    let popovers = crate::plugin_api::extensions::list(Some("message_popover"), None);
    assert!(
        popovers
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["id"] == "DownloadAllAttachments")
    );

    for p in [
        "GuildPickerDumper",
        "DownloadAllAttachments",
        "JumpTo",
        "CopyEmojiMarkdown",
        "CopyUserURLs",
        "ServerInfo",
        "PermissionsViewer",
    ] {
        plugins::unregister(p);
    }
    crate::api::state::reset();
}

#[test]
fn home_typing_tracks_other_users_across_private_channels() {
    use crate::api::state;
    use crate::plugin_api::extensions;

    let mut rig = Rig::new();
    state::reset();
    state::ingest("READY", r#"{"user":{"id":"100","username":"me"}}"#);
    for (id, kind) in [("10", 0), ("20", 1), ("30", 3)] {
        state::ingest("CHANNEL_CREATE", &json!({"id":id,"type":kind}).to_string());
    }
    rig.builtin("HomeTyping");
    rig.pump();
    let dots = || {
        let [entries] = extensions::visible_matching(["server_list"], |entry| entry.owner == "HomeTyping");
        assert!(entries.len() <= 1);
        entries.first().map(|entry| {
            assert_eq!(entry.meta["position"], "home");
            entry.meta["node"]["children"].as_array().unwrap().len()
        })
    };
    rig.after("TYPING_START", r#"{"channel_id":"20","user_id":"100"}"#);
    rig.after("TYPING_START", r#"{"channel_id":"10","user_id":"200"}"#);
    assert_eq!(dots(), None);
    rig.after("TYPING_START", r#"{"channel_id":"20","user_id":"200"}"#);
    assert_eq!(dots(), Some(3));
    rig.after("TYPING_START", r#"{"channel_id":"30","user_id":"200"}"#);
    rig.after("MESSAGE_CREATE", r#"{"channel_id":"20","author":{"id":"200"}}"#);
    assert_eq!(dots(), Some(3));
    rig.after("CHANNEL_DELETE", r#"{"id":"30"}"#);
    assert_eq!(dots(), None);
    rig.after("TYPING_START", r#"{"channel_id":"20","user_id":"300"}"#);
    assert_eq!(dots(), Some(3));
    rig.disable("HomeTyping");
    assert_eq!(dots(), None);
    state::reset();
}

#[test]
fn hide_messages_skips_dms_pinned_by_the_current_user() {
    use crate::api::state;

    let mut rig = Rig::new();
    state::reset();
    state::ingest("READY", r#"{"user":{"id":"100","username":"me"}}"#);
    state::ingest("CHANNEL_CREATE", r#"{"id":"20","type":1,"recipient_ids":["200"]}"#);
    rig.builtin("PinDMs");
    rig.builtin("HideMessages");
    rig.pump();
    let menu = json!({
        "navId":"user-context", "navIds":["user-context"], "channelId":"20", "userId":"200",
        "children":[[{"id":"close-dm","native":0}]]
    })
    .to_string();
    for (account, enabled, visible) in [("100", true, false), ("300", true, true), ("100", false, true)] {
        settings_model::put(
            "plugins.PinDMs.userBasedCategoryList",
            json!({(account):[{"id":"cat","name":"Pinned","channels":["20"]}]}),
        );
        if !enabled {
            rig.disable("PinDMs");
        }
        let shown = matches!(rig.before("equicord:context-menu-patch", &menu), Some(Verdict::Replace(rows)) if rows.contains("vc-hidemessages-dm"));
        assert_eq!(shown, visible, "{account} enabled={enabled}");
    }
    let plugin = "HideMessages";
    let click = json!({"target":"user-context","channelId":"20","userId":"200"});
    rig.click("context_menu", plugin, "vc-hidemessages-dm", click.clone());
    let style = || {
        crate::api::styles::list_styles()
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["owner"] == plugin)
            .map(|s| s["css"].as_str().unwrap().to_owned())
    };
    let css = style().unwrap();
    assert!(css.contains(r#"#dm-row-frame[data-native-key="20"]"#));
    assert!(crate::components::gpui::surface_css::diagnostics(&css).is_empty());
    for event in ["MESSAGE_CREATE", "TYPING_START"] {
        assert!(!matches!(
            rig.before(event, r#"{"channel_id":"20","id":"33"}"#),
            Some(Verdict::Drop)
        ));
    }
    rig.click("header_bar", plugin, "hidden-dms", json!({}));
    assert!(style().is_none());
    rig.click("header_bar", plugin, "hidden-dms", json!({}));
    assert_eq!(style(), Some(css));
    rig.click("context_menu", plugin, "vc-hidemessages-dm", click.clone());
    assert!(style().is_none());
    assert!(
        !crate::plugin_api::extensions::visible_for_slot("header_bar")
            .iter()
            .any(|e| e.owner == plugin)
    );
    rig.click("context_menu", plugin, "vc-hidemessages-dm", click);
    rig.disable(plugin);
    assert!(style().is_none());
    state::reset();
}

#[test]
fn hide_media_restores_saved_choices_on_history_pages() {
    use crate::api::state;

    let mut rig = Rig::new();
    state::reset();
    crate::api::datastore::set(None, "HideMedia_HiddenIds".into(), json!(["55", "56"])).unwrap();
    rig.builtin("HideMedia");
    rig.pump();
    for (channel, id) in [("11", "55"), ("12", "56"), ("11", "57")] {
        state::ingest(
            "MESSAGE_CREATE",
            &json!({
                "channel_id":channel, "id":id, "author":{"id":"100"}, "attachments":[{"id":"original"}]
            })
            .to_string(),
        );
    }
    rig.after("equicord:messages-loaded", r#"{"channelId":"11"}"#);
    rig.pump();
    assert_eq!(state::query("message", "11", "55")["attachments"], json!([]));
    assert_eq!(state::query("message", "11", "57")["attachments"][0]["id"], "original");
    assert_eq!(state::query("message", "12", "56")["attachments"][0]["id"], "original");
    rig.after("equicord:messages-loaded", r#"{"channelId":"11"}"#);
    rig.pump();
    rig.disable("HideMedia");
    assert_eq!(state::query("message", "11", "55")["attachments"][0]["id"], "original");
    state::reset();
}

#[test]
fn hide_media_uses_saved_media_after_cache_eviction() {
    use crate::api::state;

    let mut rig = Rig::new();
    state::reset();
    crate::api::datastore::set(None, "HideMedia_HiddenIds".into(), json!(["55"])).unwrap();
    rig.builtin("HideMedia");
    rig.pump();
    let message = r#"{"channel_id":"11","id":"55","attachments":[{"id":"original"}]}"#;
    assert!(matches!(
        rig.before("MESSAGE_CREATE", message),
        Some(Verdict::Replace(_))
    ));
    let rest = rig.record_rest();
    state::reset();
    rig.click(
        "message_accessory",
        "HideMedia",
        "hide-media-55",
        json!({"channelId":"11","messageId":"55"}),
    );
    assert!(rest.lock().unwrap().is_empty());
    assert!(!matches!(
        rig.before(
            "MESSAGE_CREATE",
            r#"{"channel_id":"11","id":"55","attachments":[{"id":"new"}]}"#
        ),
        Some(Verdict::Replace(_))
    ));
    state::ingest(
        "MESSAGE_CREATE",
        r#"{"channel_id":"11","id":"55","attachments":[{"id":"new"}]}"#,
    );
    rig.after("equicord:messages-loaded", r#"{"channelId":"11"}"#);
    rig.pump();
    rig.disable("HideMedia");
    assert_eq!(state::query("message", "11", "55")["attachments"][0]["id"], "new");
    state::reset();
}

#[test]
fn batch6_message_mutator_and_decoder_plugins() {
    let mut rig = Rig::new();
    crate::api::state::reset();

    crate::api::state::ingest(
        "READY",
        &json!({
            "user": { "id": "100", "username": "me", "email": "secret@example.com" },
            "guilds": [{
                "id": "g1",
                "name": "Lab",
                "channels": [{ "id": "c1", "guild_id": "g1", "name": "general", "type": 0 }]
            }]
        })
        .to_string(),
    );
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        &json!({
            "id": "100000000000000001",
            "channel_id": "c1",
            "author": { "id": "200", "username": "bob" },
            "content": "SGVsbG8gV29ybGQ="
        })
        .to_string(),
    );
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        &json!({
            "id": "100000000000000002",
            "channel_id": "c1",
            "author": { "id": "300", "username": "carol" },
            "content": "reply here",
            "message_reference": { "message_id": "100000000000000001" }
        })
        .to_string(),
    );

    for p in [
        "HideMessages",
        "HideMedia",
        "EditUsers",
        "DecodeBase64",
        "UnitConverter",
        "ViewRaw",
        "CopyUserMention",
        "QuickMention",
        "FindReply",
    ] {
        rig.builtin(p);
    }
    rig.pump();

    use crate::plugin_api::extensions::visible_for_slot;
    use crate::plugin_api::message_accessories::{POPOVER, resolve_nodes};
    let hidden = r#"{"id":"50","channel_id":"10","content":"bye"}"#;
    let media = r#"{"id":"51","channel_id":"10","content":"pic","attachments":[{"id":"a1"}],"embeds":[{"title":"e"}]}"#;
    for (owner, id, message) in [("HideMessages", 50, hidden), ("HideMedia", 51, media)] {
        crate::api::state::ingest("MESSAGE_CREATE", message);
        resolve_nodes(POPOVER, 10, id, visible_for_slot(POPOVER));
        rig.pump();
        rig.click(
            POPOVER,
            owner,
            owner,
            json!({ "channelId": "10", "messageId": id.to_string() }),
        );
    }
    assert!(matches!(rig.before("MESSAGE_CREATE", hidden), Some(Verdict::Drop)));
    let Some(Verdict::Replace(stripped)) = rig.before("MESSAGE_CREATE", media) else {
        panic!("HideMedia should strip attachments/embeds");
    };
    let sv: Value = serde_json::from_str(&stripped).unwrap();
    assert_eq!(sv["attachments"], json!([]));
    assert_eq!(sv["embeds"], json!([]));

    // EditUsers rewrites incoming MESSAGE_CREATE author name & member nick
    settings_model::put("plugins.EditUsers.users", json!({"200": {"username": "CustomBob"}}));
    let Some(Verdict::Replace(renamed)) = rig.before(
        "MESSAGE_CREATE",
        r#"{"id":"m-bob","channel_id":"c1","author":{"id":"200","username":"bob","global_name":"Bob"},"member":{"nick":"OldNick"},"content":"hi"}"#,
    ) else {
        panic!("EditUsers should rewrite author username and member nick");
    };
    let rv: Value = serde_json::from_str(&renamed).unwrap();
    assert_eq!(rv["author"]["global_name"], "CustomBob");
    assert_eq!(rv["member"]["nick"], "CustomBob");

    crate::api::state::reset();
}

#[test]
fn last_active_skips_search_context_and_stays_in_the_selected_dm() {
    use crate::api::{rest, state};

    let mut rig = Rig::new();
    state::reset();
    state::ingest("CHANNEL_CREATE", r#"{"id":"30","type":3,"recipient_ids":["5"]}"#);
    static JUMP: Mutex<Value> = Mutex::new(Value::Null);
    plugins::natives::register("openChannel", |args| {
        *JUMP.lock().unwrap() = args.clone();
        Ok(json!(true))
    });
    rest::set_test_mock(Some(|request: &Value| {
        let path = request["path"].as_str().unwrap();
        assert!(path.starts_with("/channels/30/messages/search"), "{path}");
        assert!(path.contains("sort_order=desc"), "{path}");
        let text = json!({"messages":[[
            {"id":"1","author":{"id":"5"},"hit":false},
            {"id":"2","author":{"id":"5"},"channel_id":"31","hit":true},
            {"id":"3","author":{"id":"5"},"channel_id":"30"},
            {"id":"4","author":{"id":"5"},"channel_id":"30","hit":true}
        ]]})
        .to_string();
        Ok(rest::Response {
            status: 200,
            headers: Default::default(),
            bytes: text.as_bytes().to_vec(),
            text,
        })
    }));
    rig.builtin("LastActive");
    rig.click(
        "context_menu",
        "LastActive",
        "vc-last-active-user",
        json!({"channelId":"30","guildId":"80","userId":"5"}),
    );
    rig.pump();
    assert_eq!(*JUMP.lock().unwrap(), json!(["30", null, "4"]));
    rest::clear_test_mock();
    state::reset();
}

#[test]
fn batch6_rest_action_plugins_repeat_embeds_and_last_active() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    let rest_log = rig.record_rest();

    crate::api::state::ingest(
        "READY",
        &json!({
            "user": { "id": "100", "username": "me" },
            "guilds": [{
                "id": "g1",
                "name": "Lab",
                "channels": [
                    { "id": "cat1", "guild_id": "g1", "name": "Ops", "type": 4, "permission_overwrites": [] },
                    { "id": "c1", "guild_id": "g1", "parent_id": "cat1", "name": "general", "type": 0 },
                    { "id": "900000000000000009", "guild_id": "g1", "parent_id": "cat1", "name": "temp", "type": 0 }
                ]
            }]
        })
        .to_string(),
    );
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        &json!({
            "id": "100000000000000001",
            "channel_id": "c1",
            "author": { "id": "200", "username": "bob" },
            "content": "hello world https://example.com",
            "flags": 4
        })
        .to_string(),
    );

    for p in ["RepeatMessages", "ShowMessageEmbeds", "LastActive"] {
        rig.builtin(p);
    }

    let on_message = json!({ "target": "message", "channelId": "c1", "messageId": "100000000000000001" });
    rig.click("context_menu", "RepeatMessages", "vc-repeat", on_message.clone());
    let mut shift_click = on_message.clone();
    shift_click["shiftKey"] = json!(true);
    rig.click("context_menu", "RepeatMessages", "vc-repeat", shift_click);
    let _ = rig.before(
        "equicord:context-menu-patch",
        &json!({
            "navId": "message",
            "navIds": ["message"],
            "channelId": "c1",
            "messageId": "100000000000000001",
            "children": [[{ "id": "copy-native-link", "native": true }]],
        })
        .to_string(),
    );
    rig.click("context_menu", "ShowMessageEmbeds", "vc-sme-show", on_message);
    rig.click(
        "context_menu",
        "LastActive",
        "vc-last-active-user",
        json!({ "channelId": "c1", "guildId": "g1", "userId": "999" }),
    );

    let calls = rest_log.lock().unwrap();
    assert!(
        calls.iter().any(|r| r["method"] == "POST"
            && r["path"] == "/channels/c1/messages"
            && r["body"]["content"] == "hello world https://example.com"
            && r["body"]["message_reference"].is_null()),
        "{calls:?}"
    );
    assert!(
        calls.iter().any(|r| r["method"] == "POST"
            && r["path"] == "/channels/c1/messages"
            && r["body"]["message_reference"]["message_id"] == "100000000000000001"),
        "{calls:?}"
    );
    assert!(
        calls
            .iter()
            .any(|r| r["method"] == "POST" && r["path"] == "/unfurler/embed-urls"),
        "{calls:?}"
    );
    assert!(
        calls.iter().any(|r| r["method"] == "GET"
            && r["path"]
                .as_str()
                .is_some_and(|p| p.starts_with("/guilds/g1/messages/search"))),
        "{calls:?}"
    );
    crate::api::state::reset();
}

#[test]
fn global_badges_filter_cached_clients_and_keep_endpoints_separate() {
    let mut rig = Rig::new();
    let plugin = "GlobalBadges";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name GlobalBadges\n"))
        .unwrap();
    settings_model::set("plugins.GlobalBadges.enabled", true);
    crate::api::datastore::set(
        None,
        "global-badges-cache".into(),
        json!({"700":[
            {"badge":"https://example.invalid/blocked.png","mod":"Equicord"},
            {"badge":"https://example.invalid/missing.png"},
            {"badge":"https://example.invalid/aero.png","mod":"aero","tooltip":"Saved"}
        ]}),
    )
    .unwrap();
    rig.load(
        plugin,
        &[
            "((fetch) => {\n",
            code,
            r#"
        })(async url => {
            equicord.storage.set("url", url);
            if (!url.includes("other.invalid")) throw Error("offline");
            return {ok:true, json:async () => ({users:{"700":[
                {mod:"vencord", badge:"https://example.invalid/no.png"},
                {mod:"reviewdb", badge:"https://example.invalid/r.png", tooltip:"Fresh"}
            ]}})};
        });"#,
        ]
        .concat(),
    );
    let key = "plugins.GlobalBadges.apiUrl";
    for (base, endpoint, description) in [
        (
            "https://badges.equicord.org/",
            "https://badges.equicord.org/users",
            Some("Saved"),
        ),
        (
            "https://other.invalid/api?lang=en",
            "https://other.invalid/api/users?lang=en",
            Some("Fresh"),
        ),
        ("https://offline.invalid", "https://offline.invalid/users", None),
        (
            "https://badges.equicord.org",
            "https://badges.equicord.org/users",
            Some("Saved"),
        ),
    ] {
        settings_model::put(key, json!(base));
        rig.engine.handle(Task::Setting(key.to_owned()));
        rig.pump();
        assert_eq!(rig.storage(plugin)["url"], endpoint);
        rig.after("equicord:badges", r#"{"userId":"700","guildId":""}"#);
        let badges = crate::plugin_api::badges::get_for_user("700", "");
        let rows = badges.as_array().unwrap();
        assert_eq!(rows.len(), usize::from(description.is_some()), "{base} {badges}");
        assert_eq!(rows.first().and_then(|b| b["description"].as_str()), description);
    }
    settings_model::remove(key);
    rig.disable(plugin);
}

#[test]
fn batch6_badges_timezones_voice_and_profile_plugins() {
    let mut rig = Rig::new();
    crate::api::state::reset();

    crate::api::datastore::set(
        None,
        "global-badges-cache".to_owned(),
        json!({ "200": [{ "tooltip": "Aero Contributor", "badge": "https://cdn.example/b.png", "mod": "aero" }] }),
    )
    .unwrap();
    crate::api::state::ingest(
        "READY",
        &json!({
            "user": { "id": "100", "username": "me", "accent_color": 0x5865f2 },
            "relationships": [{ "id": "200", "type": 1, "since": "2020-01-01T00:00:00.000Z" }],
            "guilds": [{
                "id": "g1",
                "name": "Lab",
                "channels": [{ "id": "vc1", "guild_id": "g1", "name": "Voice 1", "type": 2 }],
                "voice_states": [{ "user_id": "200", "guild_id": "g1", "channel_id": "vc1" }]
            }]
        })
        .to_string(),
    );

    for p in [
        "GlobalBadges",
        "FriendshipRanks",
        "Timezones",
        "UserVoiceShow",
        "CopyProfileColors",
        "KeepCurrentChannel",
    ] {
        rig.builtin(p);
    }
    rig.pump();

    // Validate UiNode components on GlobalBadges & Timezones
    assert_valid_ui_node(
        &rig.render_ui("GlobalBadges", "apiUrlPermission").unwrap(),
        "GlobalBadges.apiUrlPermission",
    );
    assert_valid_ui_node(
        &rig.render_ui("GlobalBadges", "showClientMods").unwrap(),
        "GlobalBadges.showClientMods",
    );
    assert_valid_ui_node(
        &rig.render_ui("Timezones", "databaseUrlPermission").unwrap(),
        "Timezones.databaseUrlPermission",
    );
    assert_valid_ui_node(
        &rig.render_ui("Timezones", "setDatabaseTimezone").unwrap(),
        "Timezones.setDatabaseTimezone",
    );
    assert_valid_ui_node(
        &rig.render_ui("Timezones", "resetDatabaseTimezone").unwrap(),
        "Timezones.resetDatabaseTimezone",
    );

    // GlobalBadges and FriendshipRanks answer for user 200 once asked.
    crate::plugin_api::badges::get_for_user("200", "");
    rig.after(
        "equicord:badges",
        &json!({ "userId": "200", "guildId": "" }).to_string(),
    );
    let badges = crate::plugin_api::badges::get_for_user("200", "");
    let ids: Vec<&str> = badges
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|b| b["id"].as_str())
        .collect();
    assert!(
        ids.contains(&"global_badges_badge_0"),
        "missing global badge in {ids:?}"
    );
    assert!(
        ids.contains(&"friendship_ranks_badge_6"),
        "missing friendship rank badge in {ids:?}"
    );

    crate::api::state::reset();
}

#[test]
fn batch7_profile_badges_roles_tags_and_mutuals_plugins() {
    static DETAILS: std::sync::Mutex<Value> = std::sync::Mutex::new(Value::Null);
    crate::plugins::natives::register("setMutualServerDetails", |args| {
        *DETAILS.lock().unwrap() = args.clone();
        Ok(json!(true))
    });
    let mut rig = Rig::new();
    crate::api::state::reset();

    crate::api::datastore::set(None, "Decor_usersCache".to_owned(), json!({ "200": "hash_abc" })).unwrap();
    crate::api::state::ingest("READY", &json!({
        "user": { "id": "100", "username": "me" },
        "guilds": [{
            "id": "g1",
            "name": "Lab",
            "owner_id": "100",
            "channels": [{ "id": "c1", "guild_id": "g1", "name": "general", "type": 0 }],
            "roles": [
                { "id": "r1", "name": "Admin", "position": 10, "permissions": "8" },
                { "id": "r2", "name": "Member", "position": 1 },
                { "id": "r3", "name": "Mod", "position": 5 }
            ],
            "members": [{ "user": { "id": "200", "username": "bob" }, "roles": ["r2", "r3", "r1"], "joined_at": "2024-01-15T00:00:00Z" }]
        }]
    }).to_string());

    for p in [
        "ReviewDB",
        "CustomUserColors",
        "PinDMs",
        "ShowBadgesInChat",
        "MoreUserTags",
        "ShowRolesInChat",
        "BetterMutualServers",
        "Decor",
    ] {
        rig.builtin(p);
    }
    rig.pump();

    crate::api::gateway::drain_queued_sends();
    for _ in 0..2 {
        rig.after("equicord:mutual-servers", r#"{"userId":"200","guildIds":["g1","g2"]}"#);
    }
    let requests = crate::api::gateway::drain_queued_sends();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        serde_json::from_str::<Value>(&requests[0]).unwrap(),
        json!({"op":8,"d":{"guild_id":"g2","user_ids":["200"],"presences":false}})
    );
    assert_eq!(
        *DETAILS.lock().unwrap(),
        json!(["200", {"g1":"Joined 2024-01-15 · Admin · Mod · +1", "g2":""}])
    );
    rig.after(
        "GUILD_MEMBERS_CHUNK",
        r#"{"guild_id":"g2","members":[{"user":{"id":"200"},"joined_at":"2025-04-05T00:00:00Z"}]}"#,
    );
    assert_eq!(*DETAILS.lock().unwrap(), json!(["200", {"g2":"Joined 2025-04-05"}]));
    rig.after("GUILD_MEMBER_LIST_UPDATE", r#"{"guild_id":"g1","ops":[{"item":{"member":{"user":{"id":"200"},"roles":[],"joined_at":"2023-02-03T00:00:00Z"}}}]}"#);
    assert_eq!(*DETAILS.lock().unwrap(), json!(["200", {"g1":"Joined 2023-02-03"}]));
    rig.after("equicord:mutual-servers", r#"{"userId":"300","guildIds":["g1"]}"#);
    rig.after(
        "GUILD_MEMBER_UPDATE",
        r#"{"guild_id":"g1","user":{"id":"200"},"roles":["r1"]}"#,
    );
    assert_eq!(*DETAILS.lock().unwrap(), json!(["300", {"g1":""}]));

    for (plugin, key) in [
        ("ReviewDB", "buttons"),
        ("ShowBadgesInChat", "badgeSettings"),
        ("MoreUserTags", "tagSettings"),
        ("Decor", "changeDecoration"),
    ] {
        let tree = rig.render_ui(plugin, key).expect("expected UiNode");
        assert_valid_ui_node(&tree, &format!("{plugin}.{key}"));
    }

    crate::api::state::reset();
}

#[test]
fn favorite_emoji_first_targets_the_clicked_emoji_and_orders_alias_choices() {
    use crate::plugin_api::frecency;

    let mut rig = Rig::new();
    crate::api::state::reset();
    let plugin = "FavoriteEmojiFirst";
    let favorite = "123456789012345678";
    frecency::set(&frecency::emoji_order(&[favorite.to_owned()]));
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        &json!({
            "id":"200", "channel_id":"100",
            "message_snapshots":[{"message":{"content":"<:plain:223456789012345678> <a:happy:123456789012345678> 👍🏽 👍🏽"}}]
        })
        .to_string(),
    );
    rig.builtin(plugin);
    rig.pump();
    rig.ui_action(plugin, "aliases", "draftAlias", Some("yay"));
    rig.ui_action(plugin, "aliases", "draftEmoji", Some("<a:old:123456789012345678>"));
    rig.ui_action(plugin, "aliases", "add", None);
    let editor = rig.render_ui(plugin, "aliases").unwrap();
    assert_eq!(editor["children"][0]["children"][1]["action"], "edit:yay");
    let id = "vc-emoji-alias-set";
    for (nav, emoji) in [
        ("message", None),
        ("image-context", Some(favorite)),
        ("image-context", Some("333")),
    ] {
        let menu = json!({
            "navId":nav, "channelId":"100", "messageId":"200", "emojiId":emoji,
            "rows":[{"owner":plugin,"target":nav,"id":id}], "answers":{}
        });
        let Some(Verdict::Replace(data)) = rig.before(crate::plugin_api::context_menu::OPEN_EVENT, &menu.to_string())
        else {
            panic!("missing alias menu");
        };
        let answer = &serde_json::from_str::<Value>(&data).unwrap()["answers"][plugin][id];
        if emoji.is_none() {
            let rows = answer["children"].as_array().unwrap();
            assert_eq!(rows.len(), 3);
            assert_eq!(rows[0]["label"], "Edit alias :yay:");
            assert_eq!(rows[1]["label"], "Set alias for :plain:");
            assert_eq!(rows[2]["label"], "Set alias for 👍🏽");
        } else if emoji == Some(favorite) {
            assert_eq!(answer["label"], "Edit alias :yay:");
        } else {
            assert!(answer.is_null());
        }
    }
    frecency::reset();
    crate::api::state::reset();
}

#[test]
fn batch7_chat_commands_aliases_translate_and_media_plugins() {
    let mut rig = Rig::new();
    crate::api::state::reset();

    crate::api::state::ingest(
        "READY",
        &json!({
            "user": { "id": "100", "username": "me" },
            "users": [{ "id": "200", "username": "bob", "avatar": "abc123" }]
        })
        .to_string(),
    );

    for p in [
        "FavoriteEmojiFirst",
        "TranslatePlus",
        "PetPet",
        "PreviewMessage",
        "TriviaAI",
        "OpenInMpv",
        "CustomFolderIcons",
    ] {
        rig.builtin(p);
    }
    rig.pump();

    for (plugin, key) in [("FavoriteEmojiFirst", "aliases"), ("FavoriteEmojiFirst", "clearAll")] {
        let tree = rig.render_ui(plugin, key).expect("expected UiNode");
        assert_valid_ui_node(&tree, &format!("{plugin}.{key}"));
    }

    // FavoriteEmojiFirst: define alias :cat: -> <:blobcat:123> and verify expansion on send
    rig.ui_action("FavoriteEmojiFirst", "aliases", "draftAlias", Some("cat"));
    rig.ui_action("FavoriteEmojiFirst", "aliases", "draftEmoji", Some("<:blobcat:123>"));
    rig.ui_action("FavoriteEmojiFirst", "aliases", "add", None);
    assert_eq!(rig.send("look :cat: here"), "look <:blobcat:123> here");
    crate::api::state::reset();
}

#[test]
fn new_plugins_manager_tracks_disabled_plugins_and_setting_keys() {
    use crate::api::datastore;
    use crate::components::plugin_modal::OPENED;

    let mut rig = Rig::new();
    plugins::natives::register("listPluginSettings", plugins::natives::list_plugin_settings);
    datastore::set(None, "NewPluginsManager_knownPlugins".into(), json!(["TestRemoved"])).unwrap();
    rig.engine.load(
        parse(
            r#"// @name TestExisting
        const settings = equicord.definePluginSettings({
            flag: { type: equicord.OptionType.BOOLEAN, default: false },
            note: { type: equicord.OptionType.STRING, hidden: true },
        });
        equicord.definePlugin({ settings });
    "#,
            false,
        )
        .unwrap(),
    );
    rig.builtin("NewPluginsManager");
    OPENED.lock().unwrap().clear();
    rig.after("READY", "{}");
    rig.pump();
    assert!(OPENED.lock().unwrap().is_empty());
    let key = "NewPluginsManager_knownSettings";
    let mut known = datastore::get(None, key).unwrap();
    assert_eq!(known["TestRemoved"], json!([]));
    assert_eq!(known["TestExisting"], json!(["flag", "note"]));
    known["TestExisting"] = json!(["flag"]);
    datastore::set(None, key.into(), known).unwrap();

    rig.engine
        .load(parse("// @name TestNew\nequicord.definePlugin({});", false).unwrap());
    rig.engine
        .load(parse("// @name TestCore\n// @required true\nequicord.definePlugin({});", true).unwrap());
    for name in ["TestExisting", "TestNew"] {
        assert!(!plugins::all().into_iter().find(|p| p.name == name).unwrap().enabled());
    }
    for enabled in [false, true] {
        let key = "plugins.NewPluginsManager.enabled";
        settings_model::set(key, enabled);
        rig.engine.handle(Task::Setting(key.into()));
    }
    rig.after("READY", "{}");
    rig.pump();
    let opened = OPENED.lock().unwrap();
    assert_eq!(opened.len(), 1);
    assert_eq!(
        opened[0]["children"][1]["children"],
        json!([
            { "type": "plugin_card", "name": "TestNew", "isNew": true },
            { "type": "plugin_card", "name": "TestExisting", "isNew": false },
            { "type": "text", "text": "Required Plugins", "weight": 600 },
            { "type": "plugin_card", "name": "TestCore", "isNew": true }
        ])
    );
}

#[test]
fn batch7_rest_and_navigation_plugins_husk_dms_and_newplugins() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    let rest_log = rig.record_rest();

    crate::api::datastore::set(None, "NewPluginsManager_knownPlugins".to_owned(), json!(["OldPlugin"])).unwrap();
    crate::api::state::ingest(
        "READY",
        &json!({
            "user": { "id": "100", "username": "me" },
            "relationships": [{ "id": "999", "type": 2 }],
            "private_channels": [{ "id": "dm1", "type": 1, "recipients": [{ "id": "200", "username": "alice" }] }],
            "guilds": [{
                "id": "g1",
                "name": "Lab",
                "channels": [{ "id": "c1", "guild_id": "g1", "name": "general", "type": 0 }],
                "emojis": [{ "id": "e99", "name": "husk", "animated": false }]
            }]
        })
        .to_string(),
    );
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        &json!({
            "id": "m10",
            "channel_id": "c1",
            "author": { "id": "200", "username": "alice" },
            "content": "ping"
        })
        .to_string(),
    );
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        &json!({
            "id": "m11",
            "channel_id": "c1",
            "author": { "id": "999", "username": "blocked_user" },
            "content": "ignored"
        })
        .to_string(),
    );

    for p in ["Husk", "RecentDMSwitcher", "NewPluginsManager"] {
        rig.builtin(p);
    }
    rig.after("READY", r#"{"user":{"id":"100"}}"#);
    rig.pump();

    // RecentDMSwitcher tracks incoming DM message
    assert_valid_ui_node(
        &rig.render_ui("RecentDMSwitcher", "clearRdms").unwrap(),
        "RecentDMSwitcher.clearRdms",
    );
    rig.after(
        "MESSAGE_CREATE",
        r#"{"id":"m-dm","channel_id":"dm1","author":{"id":"200"},"content":"hey"}"#,
    );

    rig.click(
        "message_popover",
        "Husk",
        "husk-react",
        json!({ "channelId": "c1", "messageId": "m10" }),
    );

    let calls = rest_log.lock().unwrap();
    assert!(
        calls
            .iter()
            .any(|r| r["method"] == "PUT" && r["path"] == "/channels/c1/messages/m10/reactions/husk%3Ae99/@me"),
        "{calls:?}"
    );
    crate::api::state::reset();
}

#[test]
fn mpv_menu_only_offers_the_selected_video() {
    let mut rig = Rig::new();
    rig.builtin("OpenInMpv");
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        r#"{"id":"59","channel_id":"20","attachments":[{"id":"1","url":"https://cdn.discordapp.com/video.mp4"},{"id":"2","url":"https://cdn.discordapp.com/photo.png"}],"embeds":[{"video":{"url":"https://media.discordapp.net/clip.mp4"}}]}"#,
    );
    for (id, expected) in [("1", true), ("2", false), ("3", false)] {
        let menu = json!({"navId":"attachment-link-context","navIds":["attachment-link-context"],"channelId":"20","messageId":"59","attachmentId":id,"children":[[{"id":"copy-native-link","native":0}]]});
        let shown = matches!(rig.before("equicord:context-menu-patch",&menu.to_string()),Some(Verdict::Replace(rows)) if rows.contains("open-in-mpv"));
        assert_eq!(shown, expected);
    }
}

#[test]
fn notification_titles_skip_focused_muted_and_disabled_alerts() {
    use crate::api::state;
    use crate::plugin_api::notifications::{CARDS, card};

    let mut rig = Rig::new();
    state::reset();
    state::ingest(
        "READY",
        r#"{"user":{"id":"100"},"guilds":[{"id":"12","name":"Club","channels":[{"id":"34","name":"chat","type":0}]}]}"#,
    );
    state::ingest(
        "MESSAGE_CREATE",
        r#"{"id":"56","channel_id":"34","guild_id":"12","content":"hi","author":{"id":"78","username":"Amy"}}"#,
    );
    rig.builtin("NotificationTitle");
    settings_model::put("notifications.useNative", json!("never"));
    CARDS.store(true, std::sync::atomic::Ordering::Relaxed);
    card::drain();
    for (focused, mut entry) in [
        (true, json!({})),
        (false, json!({"muted":true})),
        (false, json!({"message_notifications":2})),
        (
            false,
            json!({"muted":true,"mute_config":{"end_time":"2000-01-01T00:00:00Z"}}),
        ),
    ] {
        entry["channel_id"] = json!("34");
        state::ingest(
            "USER_GUILD_SETTINGS_UPDATE",
            &json!({"guild_id":"12","channel_overrides":[entry]}).to_string(),
        );
        rig.after(
            "equicord:notification",
            &json!({"channelId":"34","messageId":"56","focused":focused}).to_string(),
        );
    }
    CARDS.store(false, std::sync::atomic::Ordering::Relaxed);
    settings_model::remove("notifications.useNative");
    state::reset();
    let cards = card::drain();
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].title, "AMY\n(#CHAT, CLUB)");
}

#[test]
fn auto_jump_opens_the_channel_of_a_notification_unless_focused_or_muted() {
    let mut rig = Rig::new();
    static OPENED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    crate::plugins::natives::register("openChannel", |args| {
        OPENED.lock().unwrap().push(args.to_string());
        Ok(json!(true))
    });
    crate::api::state::reset();
    crate::api::state::ingest(
        "READY",
        &json!({
            "user": { "id": "100", "username": "me" },
            "guilds": [{ "id": "g1", "channels": [{ "id": "c1", "name": "a" }, { "id": "c2", "name": "b" }] }]
        })
        .to_string(),
    );
    rig.builtin("AutoJumpToMessage");
    rig.after(
        "USER_GUILD_SETTINGS_UPDATE",
        r#"{"guild_id":"g1","channel_overrides":[{"channel_id":"c2","muted":true}]}"#,
    );
    for (channel, focused) in [("c1", true), ("c2", false), ("c1", false)] {
        rig.after(
            "equicord:notification",
            &json!({ "channelId": channel, "messageId": "m1", "focused": focused }).to_string(),
        );
    }
    rig.pump();
    assert_eq!(*OPENED.lock().unwrap(), [r#"["c1","g1"]"#]);
    crate::api::state::reset();
}

#[test]
fn greet_sticker_picker_limits_selection_and_keeps_the_reply_target() {
    let mut rig = Rig::new();
    let rest = rig.record_rest();
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name GreetStickerPicker\n"))
        .unwrap();
    settings_model::set("plugins.GreetStickerPicker.enabled", true);
    rig.load(
        "GreetStickerPicker",
        &[
            "((equicord) => {\n",
            code,
            r#"
        })({
            ...equicord,
            ui: {...equicord.ui, modals: {...equicord.ui.modals, open(options) {
                const ids = options.body.children.slice(2).map(row => row.children[1].action);
                equicord.storage.set("count", ids.length);
                Promise.resolve().then(async () => {
                    for (const action of [ids[0],"multi",ids[1],ids[2],ids[3],ids[4],"multi",ids[5],"multi","send"])
                        await options.onAction(action);
                });
                return { update({footer}) {
                    if (footer[0].disabled) equicord.storage.set("disabled", true);
                }, close() {} };
            }}}
        });"#,
        ]
        .concat(),
    );
    rig.pump();
    rig.click(
        "context_menu",
        "GreetStickerPicker",
        "greet-with-sticker",
        json!({"target":"message","channelId":"123","messageId":"456"}),
    );
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        r#"{"id":"457","channel_id":"123","deleted":true,"author":{"id":"99"}}"#,
    );
    rig.click(
        "context_menu",
        "GreetStickerPicker",
        "greet-with-sticker",
        json!({"target":"message","channelId":"123","messageId":"457"}),
    );
    crate::api::state::reset();
    assert_eq!(rig.storage("GreetStickerPicker")["count"], 6);
    assert_eq!(rig.storage("GreetStickerPicker")["disabled"], true);
    let calls = rest.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0]["path"], "/channels/123/messages");
    assert_eq!(calls[0]["body"]["message_reference"]["message_id"], "456");
    assert_eq!(
        calls[0]["body"]["sticker_ids"],
        json!(["751606379340365864", "754108890559283200", "781291131828699156"])
    );
    rig.disable("GreetStickerPicker");
}

#[test]
fn tenor_command_interleaves_providers_and_only_inserts_in_the_original_channel() {
    let mut rig = Rig::new();
    let rest = rig.record_rest();
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name GifProviderSwitcher\n"))
        .unwrap();
    settings_model::set("plugins.GifProviderSwitcher.enabled", true);
    rig.load("GifProviderSwitcher", &[
        "((equicord,fetch) => {equicord.storage.set('provider',['tenor','giphy']);\n", code,
        r#"
        })({
            ...equicord,
            stores: {...equicord.stores, activeChannelId: () => "123"},
            composer: { insertText(text) { equicord.storage.set("draft", text); } },
            ui: {...equicord.ui, modals: {...equicord.ui.modals, open(options) {
                return { close() {}, update({body}) {
                    equicord.storage.set("ids", body.children.map(row => row.action));
                    options.onAction(body.children[1].action);
                }};
            }}}
        }, async url => {
            const {searchParams,hostname} = new URL(url);
            if (searchParams.get("q") !== "sleepy cat" || searchParams.get("limit") !== "20") throw Error("wrong query");
            return {ok:true, json: async () => hostname === "api.tenor.com"
                ? {results:[{id:"a",itemurl:"https://example.invalid/a"},{id:"c",itemurl:"https://example.invalid/c"}]}
                : {data:[{id:"b",url:"https://example.invalid/b"}]}};
        });"#,
    ].concat());
    for channel in ["456", "123"] {
        let message = json!({"channelId":channel,"content":"/tenor sleepy cat","nonce":"1"});
        assert!(matches!(
            rig.before("equicord:send", &message.to_string()),
            Some(Verdict::Drop)
        ));
        rig.engine.fire_all_timers();
        rig.pump();
        let state = rig.storage("GifProviderSwitcher");
        assert_eq!(state["ids"], json!(["tenor:a", "giphy:b", "tenor:c"]));
        assert_eq!(
            state["draft"].as_str(),
            (channel == "123").then_some("https://example.invalid/b")
        );
    }
    assert!(rest.lock().unwrap().is_empty());
    rig.disable("GifProviderSwitcher");
}

#[test]
fn gif_provider_picks_follow_gif_paste_and_shift_in_the_active_channel() {
    let mut rig = Rig::new();
    let rest = rig.record_rest();
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name GifProviderSwitcher\n"))
        .unwrap();
    settings_model::set("plugins.GifProviderSwitcher.enabled", true);
    rig.load(
        "GifProviderSwitcher",
        &[
            "((equicord, fetch, setTimeout) => {\n",
            code,
            r#"
        })({
            ...equicord,
            stores: {...equicord.stores, activeChannelId: () => "123"},
            composer: {insertText(text) {
                equicord.storage.set("draft", (equicord.storage.get("draft") ?? "") + text);
            }}
        }, async () => ({ok:true, json:async () => ({results:[{id:"abc",itemurl:"https://example.org/a.gif"}]})}),
        fn => {Promise.resolve().then(fn);return 1;});"#,
        ]
        .concat(),
    );
    let mut event =
        json!({"slot":"gif_picker","owner":"GifProviderSwitcher","id":"gif-provider-search","action":"trending"});
    rig.after("equicord:extension-action", &event.to_string());
    rig.pump();
    event["action"] = json!("pick");
    event["value"] = json!("tenor:abc");
    for (paste, shift, channel) in [
        (true, false, "123"),
        (true, true, "123"),
        (false, false, "123"),
        (false, true, "123"),
        (false, false, "456"),
    ] {
        settings_model::set("plugins.GifPaste.enabled", paste);
        event["shiftKey"] = json!(shift);
        event["channelId"] = json!(channel);
        rig.after("equicord:extension-action", &event.to_string());
        rig.pump();
    }
    assert_eq!(
        rig.storage("GifProviderSwitcher")["draft"],
        "https://example.org/a.gif".repeat(3)
    );
    let sent = rest.lock().unwrap();
    assert_eq!(sent.len(), 1);
    assert!(
        sent.iter()
            .all(|r| r["path"] == "/channels/123/messages" && r["body"]["content"] == "https://example.org/a.gif")
    );
    rig.disable("GifProviderSwitcher");
}

#[test]
fn gif_collections_move_and_send_the_selected_gif_from_the_picker() {
    let mut rig = Rig::new();
    let rest = rig.record_rest();
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name GifCollections\n"))
        .unwrap();
    settings_model::set("plugins.GifCollections.enabled", true);
    settings_model::set("plugins.GifCollections.onlyShowCollections", true);
    settings_model::set("plugins.GifPaste.enabled", false);
    rig.load(
        "GifCollections",
        &[
            "((equicord) => {\n",
            code,
            r#"
        })({
            ...equicord,
            stores: {...equicord.stores, activeChannelId: () => "123"},
            composer: {insertText(text) { equicord.storage.set("draft", text); }},
            dataStore: {
                ...equicord.dataStore,
                get: async () => [{name:"gc:A",gifs:[{src:"https://example.org/a.mp4",thumbnail:"https://example.org/poster.png",url:"https://example.org/share"}]},{name:"gc:B",gifs:[]}],
                set: async (_, cols) => equicord.storage.set("collections", cols)
            },
            ui: {...equicord.ui, modals: {...equicord.ui.modals, open(options) {
                equicord.storage.set("cover", options.body.children[0].children[0].src);
                Promise.resolve().then(async () => {
                    const actions = equicord.storage.get("collections") ? ["open:1","send:0"]
                        : ["open:0","move:0","open:0","back","open:1","send:0"];
                    for (const action of actions)
                        await options.onAction(action);
                });
                return { update({body}) {
                    if (body?.children[0]?.children?.[0]?.width === 96)
                        equicord.storage.set("preview", body.children[0].children[0].src);
                }, close() {} };
            }}}
        });"#,
        ]
        .concat(),
    );
    rig.pump();
    let entries = crate::plugin_api::extensions::list(Some("gif_picker"), None);
    let picker = entries
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["owner"] == "GifCollections")
        .unwrap();
    assert_eq!(picker["meta"]["onlyCollections"], true);
    rig.after(
        "equicord:extension-action",
        r#"{"slot":"gif_picker","owner":"GifCollections","id":"gif-collections","action":"collections"}"#,
    );
    rig.pump();
    let stored = rig.storage("GifCollections");
    assert_eq!(stored["cover"], "https://example.org/poster.png");
    assert_eq!(stored["preview"], stored["cover"]);
    assert_eq!(stored["collections"][0]["gifs"], json!([]));
    assert_eq!(stored["collections"][1]["gifs"][0]["src"], "https://example.org/a.mp4");
    settings_model::set("plugins.GifPaste.enabled", true);
    rig.after(
        "equicord:extension-action",
        r#"{"slot":"gif_picker","owner":"GifCollections","id":"gif-collections","action":"collections"}"#,
    );
    rig.pump();
    assert_eq!(rig.storage("GifCollections")["draft"], "https://example.org/share");
    settings_model::set("plugins.GifPaste.enabled", false);
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        r#"{"id":"1","channel_id":"2","attachments":[{"id":"3","url":"https://example.org/a.gif"},{"id":"4","url":"https://example.org/b.gif"}]}"#,
    );
    rig.before(crate::plugin_api::context_menu::PATCH_EVENT, r#"{"navId":"image-context","navIds":["image-context"],"channelId":"2","messageId":"1","attachmentId":"4","children":[]}"#);
    rig.click(
        "context_menu",
        "GifCollections",
        "gc:A",
        json!({"target":"image-context","channelId":"2","messageId":"1","attachmentId":"4"}),
    );
    assert_eq!(
        rig.storage("GifCollections")["collections"][0]["gifs"][0]["url"],
        "https://example.org/b.gif"
    );
    crate::api::state::reset();
    let requests = rest.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["path"], "/channels/123/messages");
    assert_eq!(requests[0]["body"]["content"], "https://example.org/share");
    settings_model::set("plugins.GifCollections.onlyShowCollections", false);
    rig.disable("GifCollections");
}

#[test]
fn ghosted_tracks_edits_and_deletions_of_the_last_dm() {
    use crate::api::state;
    use crate::plugin_api::member_list_decorators::{Row, for_row};

    let mut rig = Rig::new();
    state::reset();
    state::ingest(
        "READY",
        r#"{"user":{"id":"1"},"private_channels":[{"id":"77","type":1,"recipient_ids":["2"]}]}"#,
    );
    rig.builtin("Ghosted");
    rig.pump();
    let dm = Row::Dm { channel: 77 };
    for (event, data, question) in [
        (
            "MESSAGE_CREATE",
            r#"{"id":"10","channel_id":"77","author":{"id":"2"},"content":"hi?"}"#,
            Some(true),
        ),
        (
            "MESSAGE_CREATE",
            r#"{"id":"11","channel_id":"77","author":{"id":"2"},"content":"hello"}"#,
            Some(false),
        ),
        (
            "MESSAGE_UPDATE",
            r#"{"id":"11","channel_id":"77","content":"here?"}"#,
            Some(true),
        ),
        (
            "MESSAGE_UPDATE",
            r#"{"id":"11","channel_id":"77","embeds":[]}"#,
            Some(true),
        ),
        (
            "MESSAGE_UPDATE",
            r#"{"id":"10","channel_id":"77","content":"hi"}"#,
            Some(true),
        ),
        ("MESSAGE_DELETE", r#"{"id":"11","channel_id":"77"}"#, Some(false)),
        (
            "MESSAGE_CREATE",
            r#"{"id":"12","channel_id":"77","author":{"id":"1"},"content":"hey"}"#,
            None,
        ),
        ("MESSAGE_DELETE", r#"{"id":"12","channel_id":"77"}"#, Some(false)),
        ("MESSAGE_DELETE_BULK", r#"{"ids":["10"],"channel_id":"77"}"#, None),
    ] {
        state::ingest(event, data);
        rig.after(event, data);
        rig.pump();
        for_row(dm);
        rig.after(
            "equicord:member-decorators",
            r#"{"rows":[{"type":"dm","channelId":"77","userId":"2"}]}"#,
        );
        let shown = for_row(dm);
        let tooltip = shown.first().and_then(|icon| icon.tooltip.as_deref());
        assert_eq!(
            tooltip.map(|text| text.contains("asked a question")),
            question,
            "{event} {data}"
        );
    }
    rig.disable("Ghosted");
    state::reset();
}

#[test]
fn ghosted_rechecks_filtered_dms_without_waiting_for_another_message() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    let key = "plugins.Ghosted.ignoreGroupDms";
    settings_model::set(key, true);
    crate::api::state::ingest("CHANNEL_CREATE", r#"{"id":"456","type":3,"name":"Group"}"#);
    rig.builtin("Ghosted");
    rig.pump();
    rig.after(
        "MESSAGE_CREATE",
        r#"{"id":"123","channel_id":"456","author":{"id":"200"},"content":"hello?"}"#,
    );
    let counter = || {
        crate::plugin_api::extensions::list(Some("server_list"), None)
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == "ghosted-counter")
            .unwrap()
            .clone()
    };
    assert_eq!(counter()["hidden"], true);
    settings_model::set(key, false);
    rig.engine.handle(Task::Setting(key.into()));
    assert_eq!(counter()["meta"]["badge"], 1);
    assert_eq!(counter()["meta"]["tooltip"], "Group");
    rig.before("equicord:send", r#"{"channelId":"456","content":"hello"}"#);
    assert_eq!(counter()["hidden"], true);
    rig.disable("Ghosted");
    crate::api::state::reset();
}

#[test]
fn favorite_anything_stars_only_the_selected_forwarded_embed() {
    let mut rig = Rig::new();
    let plugin = "FavoriteAnything";
    rig.builtin(plugin);
    rig.pump();
    let rest = rig.record_rest();
    let message = json!({"message_snapshots":[{"message":{"embeds":[
        {"image":{"url":"https://example.invalid/a.png"}},
        {"video":{"url":"https://example.invalid/b.mp4"}},
        {"image":{"url":"https://example.invalid/a.png"}},
        {"thumbnail":{"url":"file:///ignore"}}
    ]}}]});
    let node = rig.message_accessory(plugin, 31, 32, message.clone());
    assert_valid_ui_node(&node, plugin);
    assert_eq!(node["children"].as_array().unwrap().len(), 2);
    for selected in [true, false] {
        let row = rig.message_accessory(plugin, 31, 32, message.clone());
        rig.after(
            "equicord:extension-action",
            &json!({
                "slot":"message_accessory","owner":plugin,"id":plugin,"messageId":"32","channelId":"31",
                "action":row["children"][1]["action"]
            })
            .to_string(),
        );
        rig.pump();
        let entries = crate::plugin_api::extensions::visible_for_slot("expression_picker");
        let picker = entries.iter().find(|entry| entry.owner == plugin).unwrap();
        let items = picker.meta["items"].as_array().unwrap();
        assert_eq!(items.len(), usize::from(selected));
        if selected {
            assert_eq!(items[0]["id"], "https://example.invalid/b.mp4");
        }
    }
    assert!(rest.lock().unwrap().is_empty());
    crate::api::state::reset();
}

#[test]
fn batch8_content_warning_ghosted_drafts_and_collections_plugins() {
    let mut rig = Rig::new();
    crate::api::state::reset();

    crate::api::state::ingest(
        "READY",
        &json!({
            "user": { "id": "100", "username": "me" },
            "users": [{ "id": "200", "username": "alice" }],
            "private_channels": [{ "id": "dm1", "type": 1, "recipients": [{ "id": "200", "username": "alice" }] }]
        })
        .to_string(),
    );

    for p in [
        "ContentWarning",
        "Ghosted",
        "DraftNavigator",
        "GifCollections",
        "FavoriteAnything",
        "FriendTags",
        "BetterBanReasons",
    ] {
        rig.builtin(p);
    }
    rig.pump();

    for (plugin, key) in [
        ("ContentWarning", "flagged"),
        ("GifCollections", "collectionsSort"),
        ("GifCollections", "importGifs"),
        ("GifCollections", "exportGifs"),
        ("GifCollections", "resetCollections"),
        ("FriendTags", "tagConfiguration"),
        ("BetterBanReasons", "reasons"),
    ] {
        assert_valid_ui_node(&rig.render_ui(plugin, key).unwrap(), &format!("{plugin}.{key}"));
    }

    rig.ui_action("ContentWarning", "flagged", "word:0", Some("spider"));
    use crate::plugin_api::{extensions, message_accessories};
    for (id, click, text, mut row) in [
        (31, false, "huge spider ahead", json!({})),
        (32, true, "", json!({"attachments":[{"filename":"spider.png"}]})),
        (33, true, "", json!({"referenced_message":{"content":"spider"}})),
        (
            34,
            false,
            "",
            json!({"poll":{"answers":[{"poll_media":{"text":"spider"}}]}}),
        ),
        (
            35,
            true,
            "",
            json!({"message_snapshots":[{"message":{"embeds":[{"fields":[{"value":"spider"}]}]}}]}),
        ),
    ] {
        let key = "plugins.ContentWarning.onClick";
        settings_model::set(key, click);
        rig.engine.handle(Task::Setting(key.to_owned()));
        row["id"] = json!(id.to_string());
        row["channel_id"] = json!("30");
        row["content"] = json!(text);
        crate::api::state::ingest("MESSAGE_CREATE", &row.to_string());
        let entries = extensions::visible_for_slot("message_accessory");
        message_accessories::resolve(30, id, entries, || None);
        rig.pump();
        assert_eq!(message_accessories::content_warning(30, id), Some(click));
        assert_eq!(
            crate::api::state::query("message", "30", &id.to_string())["content"],
            text
        );
    }

    // Ghosted tracks unanswered DM and clears once user replies in that DM
    rig.after(
        "MESSAGE_CREATE",
        r#"{"id":"m2","channel_id":"dm1","author":{"id":"200","bot":false},"content":"hello?"}"#,
    );
    let reply = json!({ "channelId": "dm1", "content": "hey sorry!", "nonce": "3" }).to_string();
    let _ = rig.before("equicord:send", &reply);

    crate::api::state::reset();
}

#[test]
fn saved_ban_reasons_respect_the_selected_delete_duration() {
    let mut rig = Rig::new();
    settings_model::put(
        "plugins.BetterBanReasons.reasons",
        json!([{"text":"Spam", "deleteSeconds":3600}]),
    );
    rig.builtin("BetterBanReasons");
    let mut request = json!({"method":"PUT","url":"/guilds/100/bans/200","body":{"reason":" Spam "}});
    let Some(Verdict::Replace(out)) = rig.before("equicord:rest-before", &request.to_string()) else {
        panic!("missing preset duration");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap()["body"]["delete_message_seconds"],
        3600
    );
    request["body"]["delete_message_seconds"] = json!(7200);
    let Some(Verdict::Replace(out)) = rig.before("equicord:rest-before", &request.to_string()) else {
        panic!("missing ban request");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap()["body"]["delete_message_seconds"],
        7200
    );
}

#[test]
fn no_f1_only_consumes_plain_help_while_enabled() {
    let mut rig = Rig::new();
    rig.builtin("NoF1");
    for key in ["f1", "F1"] {
        let event = json!({"key":key,"keyChar":null,"ctrl":false,"alt":false,"shift":false,"meta":false});
        assert!(matches!(
            rig.before("equicord:keydown", &event.to_string()),
            Some(Verdict::Drop)
        ));
        for modifier in ["ctrl", "alt", "shift", "meta"] {
            let mut modified = event.clone();
            modified[modifier] = json!(true);
            assert!(matches!(
                rig.before("equicord:keydown", &modified.to_string()),
                Some(Verdict::Pass)
            ));
        }
    }
    assert!(matches!(
        rig.before("equicord:keydown", r#"{"key":"f10"}"#),
        Some(Verdict::Pass)
    ));
    rig.disable("NoF1");
    assert!(!matches!(
        rig.before("equicord:keydown", r#"{"key":"f1"}"#),
        Some(Verdict::Drop)
    ));
}

#[test]
fn keyboard_navigation_reopens_after_settings_commands_and_selects_servers_by_id() {
    let mut rig = Rig::new();
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name KeyboardNavigation\n"))
        .unwrap();
    settings_model::set("plugins.KeyboardNavigation.enabled", true);
    rig.load(
        "KeyboardNavigation",
        &[
            "((equicord) => {\n",
            code,
            r#"
        })({
            ...equicord,
            stores: {...equicord.stores, guilds: () => [
                {name:"Other", id:"10"}, {name:"Same", id:"20"}, {name:"Same", id:"30"}
            ]},
            native: {...equicord.native,
                openEquicordSettings(title) {
                    equicord.storage.set("page", title);
                    return true;
                },
                checkForUpdates() { equicord.storage.set("checked", true); },
                openSettingsFolder() { equicord.storage.set("folder", true); },
                openExternal(url) { equicord.storage.set("url", url); }
            },
            ui: {...equicord.ui, modals: {...equicord.ui.modals, open(options) {
                const next = equicord.storage.get("next") ?? 0;
                equicord.storage.set("next", next + 1);
                const query = ["backup", "settings folder", "check for updates", "navigate to server"][next];
                Promise.resolve().then(() => options.onAction("search", query));
                return { native: true, close() {}, update({title}) {
                    if (title === "Multiple Choice") Promise.resolve().then(() => options.onAction("search", "same"));
                }};
            }}}
        });"#,
        ]
        .concat(),
    );
    rig.pump();
    let shortcut = r#"{"key":"p","ctrl":true,"shift":true}"#;
    let enter = r#"{"key":"Enter"}"#;
    for (key, expected) in [
        ("page", json!("Backup & Restore")),
        ("folder", json!(true)),
        ("checked", json!(true)),
    ] {
        assert!(matches!(rig.before("equicord:keydown", shortcut), Some(Verdict::Drop)));
        rig.pump();
        assert!(matches!(rig.before("equicord:keydown", enter), Some(Verdict::Drop)));
        rig.pump();
        assert_eq!(rig.storage("KeyboardNavigation")[key], expected);
    }
    assert_eq!(rig.storage("KeyboardNavigation")["page"], "Updater");
    rig.before("equicord:keydown", shortcut);
    rig.pump();
    rig.before("equicord:keydown", enter);
    rig.pump();
    rig.before("equicord:keydown", r#"{"key":"ArrowDown"}"#);
    rig.before("equicord:keydown", enter);
    assert_eq!(rig.storage("KeyboardNavigation")["url"], "discord://-/channels/30");
    rig.disable("KeyboardNavigation");
    assert!(!matches!(rig.before("equicord:keydown", shortcut), Some(Verdict::Drop)));
}

#[test]
fn command_palette_runs_settings_shortcuts_and_releases_them_on_stop() {
    let mut rig = Rig::new();
    plugins::natives::register("openEquicordSettings", |args| {
        settings_model::set("test.openedUpdater", args[0] == "Updater");
        Ok(json!(true))
    });
    crate::api::datastore::set(
        None,
        "CommandPalette_hotkeys".into(),
        json!({"equicord.updater": ["ctrl", "shift", "u"], "discord.setStatus":["ctrl","shift","s"]}),
    )
    .unwrap();
    rig.builtin("CommandPalette");
    rig.pump();
    let shortcut = r#"{"key":"u","ctrl":true,"shift":true}"#;
    assert!(matches!(rig.before("equicord:keydown", shortcut), Some(Verdict::Drop)));
    rig.pump();
    assert!(settings_model::get("test.openedUpdater"));
    crate::api::state::ingest(
        "READY",
        &json!({
            "user_settings_proto": crate::api::local_net::base64_encode(b"\x5a\x08\x0a\x06\x0a\x04idle")
        })
        .to_string(),
    );
    assert!(matches!(
        rig.before("equicord:keydown", r#"{"key":"s","ctrl":true,"shift":true}"#),
        Some(Verdict::Drop)
    ));
    rig.pump();
    let body = crate::components::plugin_modal::OPENED
        .lock()
        .unwrap()
        .last()
        .cloned()
        .unwrap();
    assert_valid_ui_node(&body, "status options");
    let rows = body["children"][1]["children"].as_array().unwrap();
    assert_eq!(rows[1]["children"][0]["label"], "Idle");
    assert_eq!(rows[1]["children"][1]["text"], "Current");
    crate::api::state::reset();
    rig.disable("CommandPalette");
    assert!(!matches!(rig.before("equicord:keydown", shortcut), Some(Verdict::Drop)));
}

#[test]
fn better_blocked_users_searches_only_blocks_and_opens_the_selected_profile() {
    let mut rig = Rig::new();
    plugins::natives::register("openUserProfile", |args| {
        settings_model::set("test.openedBlock", args[0] == "200");
        Ok(Value::Null)
    });
    crate::api::state::ingest(
        "READY",
        &json!({
            "user": {"id":"100","username":"me"},
            "users": [{"id":"200","username":"alice","global_name":"Allie"}, {"id":"300","username":"bob"}],
            "relationships": [{"id":"200","type":2},{"id":"300","type":1}]
        })
        .to_string(),
    );
    let owner = "BetterBlockedUsers";
    let key = "blockedUsers";
    rig.builtin(owner);
    rig.ui_action(owner, key, "search", Some("ALICE"));
    let rows = rig.render_ui(owner, key).unwrap();
    assert_valid_ui_node(&rows, owner);
    assert!(rows.to_string().contains("profile:200"));
    rig.ui_action(owner, key, "search", Some("bob"));
    assert!(!rig.render_ui(owner, key).unwrap().to_string().contains("profile:"));
    rig.ui_action(owner, key, "profile:200", None);
    assert!(settings_model::get("test.openedBlock"));
}

#[test]
fn file_upload_uses_the_selected_host_and_shares_only_the_uploaded_path() {
    let mut rig = Rig::new();
    plugins::natives::register("randomHex", plugins::natives::random_hex);
    assert!(plugins::natives::random_hex(&json!([257])).is_err());
    let plugin = "FileUpload";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name FileUpload\n"))
        .unwrap();
    settings_model::set("plugins.FileUpload.enabled", true);
    rig.load(
        plugin,
        &[
            "((equicord, fetch) => {\n",
            code,
            r#"
            })({
                ...equicord,
                files:{...equicord.files, async pickFiles() {
                    equicord.storage.set("calls", []);
                    equicord.storage.set("copied", "");
                    return [{name:"a b.png",bytes:new Uint8Array([65,66,67])}];
                }},
                native: {...equicord.native, showToast(text) { equicord.storage.set("toast", text); },
                    copyToClipboard(text) { equicord.storage.set("copied",text); return true; }},
                composer:{insertText() {throw new Error("unexpected insert");}}
            }, async (url, {method, headers, body}) => {
                const text = typeof body === "string" ? body : new TextDecoder().decode(body);
                const calls = equicord.storage.get("calls");
                calls.push({url, method, headers, text});
                equicord.storage.set("calls", calls);
                return {ok:!(url.includes("fail.invalid") && method === "POST"),status:200,
                    text:async () => JSON.stringify({resource:"https://media.invalid/item"}),
                    json:async () => ({ocs:{data:{token:"link", url:"https://cloud.invalid/apps/s/link"}}})};
            });"#,
        ]
        .concat(),
    );
    let upload = |rig: &mut Rig| {
        rig.before(
            "equicord:context-menu-patch",
            r#"{"navId":"channel-attach","navIds":["channel-attach"],"children":[]}"#,
        );
        rig.click(
            "context_menu",
            plugin,
            "file-upload-manual",
            json!({"target":"channel-attach"}),
        );
        rig.pump();
        rig.storage(plugin)
    };
    settings_model::put("plugins.FileUpload.serviceType", json!("pixelvault"));
    settings_model::put("plugins.FileUpload.pixelVaultKey", json!("example"));
    let pixel = upload(&mut rig);
    let request = &pixel["calls"][0];
    assert_eq!(request["url"], "https://pixelvault.co/");
    assert_eq!(request["headers"]["Authorization"], "example");
    assert!(request["text"].as_str().unwrap().contains("filename=\"a b.png\""));
    assert_eq!(pixel["copied"], "https://media.invalid/item");
    settings_model::put("plugins.FileUpload.serviceType", json!("encryptinghost"));
    settings_model::put("plugins.FileUpload.encryptingHostKey", json!("example"));
    let encrypted = upload(&mut rig);
    assert_eq!(encrypted["calls"][0]["url"], "https://encrypting.host/upload");
    let body = encrypted["calls"][0]["text"].as_str().unwrap();
    let password = body
        .split_once("name=\"password\"\r\n\r\n")
        .unwrap()
        .1
        .lines()
        .next()
        .unwrap();
    assert_eq!(password.len(), 32);
    assert!(password.bytes().all(|c| c.is_ascii_hexdigit()));
    assert!(body.contains("name=\"userKey\"\r\n\r\nexample"));
    settings_model::put("plugins.FileUpload.serviceType", json!("webdav"));
    settings_model::put(
        "plugins.FileUpload.webdavUrl",
        json!("https://cloud.invalid/apps/remote.php/dav/files/test/"),
    );
    settings_model::put("plugins.FileUpload.webdavUsername", json!("user"));
    settings_model::put("plugins.FileUpload.webdavPassword", json!("test"));
    settings_model::put("plugins.FileUpload.webdavDirectory", json!("/foo bar/baz/"));
    let next = upload(&mut rig);
    let put = &next["calls"][0];
    assert_eq!(put["method"], "PUT");
    assert_eq!(put["text"], "ABC");
    assert_eq!(put["headers"]["Authorization"], "Basic dXNlcjp0ZXN0");
    assert_eq!(
        put["url"],
        "https://cloud.invalid/apps/remote.php/dav/files/test/foo%20bar/baz/a%20b.png"
    );
    assert_eq!(
        next["calls"][1]["text"],
        "path=%2Ffoo+bar%2Fbaz%2Fa+b.png&shareType=3&permissions=1"
    );
    assert!(next["calls"][1]["url"].as_str().unwrap().contains("/apps/ocs/v2.php/"));
    assert_eq!(next["copied"], "https://cloud.invalid/apps/s/link");
    settings_model::put("plugins.FileUpload.webdavServerType", json!("owncloud"));
    settings_model::put("plugins.FileUpload.webdavShareType", json!("markdown"));
    let own = upload(&mut rig);
    assert!(own["calls"][1]["url"].as_str().unwrap().contains("/apps/ocs/v1.php/"));
    assert_eq!(
        own["copied"],
        "[a b.png](https://cloud.invalid/apps/remote.php/dav/public-files/link)"
    );
    settings_model::put("plugins.FileUpload.webdavServerType", json!("generic"));
    let generic = upload(&mut rig);
    assert_eq!(generic["calls"].as_array().unwrap().len(), 1);
    assert_eq!(generic["copied"], put["url"]);
    settings_model::put("plugins.FileUpload.webdavServerType", json!("nextcloud"));
    settings_model::put("plugins.FileUpload.webdavUrl", json!("https://fail.invalid/dav/"));
    let failed = upload(&mut rig);
    assert_eq!(failed["calls"].as_array().unwrap().len(), 2);
    assert_eq!(failed["copied"], "");
    assert!(failed["toast"].as_str().unwrap().contains("no public link"));
    settings_model::put("plugins.FileUpload.webdavDirectory", json!("../private"));
    let invalid = upload(&mut rig);
    assert_eq!(invalid["calls"], json!([]));
    assert_eq!(invalid["copied"], "");
    for key in [
        "serviceType",
        "pixelVaultKey",
        "encryptingHostKey",
        "webdavUrl",
        "webdavUsername",
        "webdavPassword",
        "webdavDirectory",
        "webdavServerType",
        "webdavShareType",
    ] {
        settings_model::remove(&format!("plugins.FileUpload.{key}"));
    }
}

#[test]
fn batch8_tools_palette_themes_search_and_media_plugins() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    let _rest = rig.record_rest();

    crate::api::state::ingest("READY", &json!({
        "user": { "id": "100", "username": "me" },
        "users": [{ "id": "200", "username": "alice" }, { "id": "999", "username": "evil_bot" }],
        "relationships": [{ "id": "999", "type": 2 }],
        "guilds": [{
            "id": "g1",
            "name": "Lab",
            "channels": [{ "id": "c1", "guild_id": "g1", "name": "general", "type": 0 }],
            "roles": [{ "id": "r1", "name": "Admin", "color": 0xff5500, "icon": "ico1" }],
            "presences": [{ "user": { "id": "200" }, "status": "online", "activities": [{ "name": "Custom", "state": "check https://equicord.org" }] }],
            "voice_states": [{ "user_id": "200", "guild_id": "g1", "channel_id": "vc1", "self_stream": true }]
        }]
    }).to_string());

    for p in [
        "CommandPalette",
        "FakeProfileThemes",
        "BetterSearch",
        "BetterBlockedUsers",
        "BetterRoleContext",
        "CopyStatusUrls",
        "CopyFileContents",
        "CharacterCounter",
        "BiggerStreamPreview",
        "FullSearchContext",
        "FileUpload",
        "VoiceMessagesInBackground",
    ] {
        rig.builtin(p);
    }
    rig.pump();

    assert_valid_ui_node(
        &rig.render_ui("CommandPalette", "hotkey").unwrap(),
        "CommandPalette.hotkey",
    );
    let shortcut = json!({ "key": "p", "ctrl": true, "shift": true, "alt": false, "meta": false });
    assert!(matches!(
        rig.before("equicord:keydown", &shortcut.to_string()),
        Some(Verdict::Drop)
    ));
    rig.pump();
    let palette = crate::components::plugin_modal::OPENED
        .lock()
        .unwrap()
        .last()
        .cloned()
        .unwrap();
    assert_valid_ui_node(&palette, "CommandPalette");
    assert_eq!(palette["children"][0]["placeholder"], "Search for commands...");
    assert_eq!(palette["children"].as_array().unwrap().len(), 1);
    assert_valid_ui_node(
        &rig.render_ui("FileUpload", "settingsComponent").unwrap(),
        "FileUpload.settingsComponent",
    );

    // Track voice message in VoiceMessagesInBackground
    rig.after("MESSAGE_CREATE", r#"{"id":"mv1","channel_id":"c1","flags":8192,"attachments":[{"url":"https://cdn.discordapp.com/voice.ogg","content_type":"audio/ogg"}]}"#);

    rig.pump();

    crate::api::state::reset();
}

#[test]
fn batch9_server_profile_tone_color_and_quote_plugins() {
    let mut rig = Rig::new();
    crate::api::state::reset();

    crate::api::state::ingest("READY", &json!({
        "user": { "id": "100", "username": "me", "avatar": "av1" },
        "users": [{ "id": "200", "username": "alice", "avatar": "a_gif1" }],
        "relationships": [{ "id": "200", "type": 1 }],
        "private_channels": [{ "id": "gdm1", "type": 3, "name": "Squad", "recipients": [{ "id": "200", "username": "alice" }] }],
        "guilds": [{
            "id": "g1",
            "name": "Equicord Lab",
            "icon": "ico1",
            "member_count": 128,
            "channels": [
                { "id": "c1", "guild_id": "g1", "name": "general", "type": 0 },
                { "id": "vc1", "guild_id": "g1", "name": "voice", "type": 2 }
            ],
            "voice_states": [{ "user_id": "200", "guild_id": "g1", "channel_id": "vc1" }],
            "presences": [{ "user": { "id": "200" }, "status": "online" }]
        }]
    }).to_string());
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        &json!({
            "id": "1200000000000000000",
            "channel_id": "c1",
            "author": { "id": "200", "username": "alice" },
            "content": "be excellent to each other",
            "timestamp": "2026-01-01T00:00:00Z",
            "attachments": [{ "url": "https://cdn.discordapp.com/voice.ogg", "content_type": "audio/ogg" }]
        })
        .to_string(),
    );

    for p in [
        "MemberCount",
        "MutualGroupDMs",
        "MessageColors",
        "MessageTranslate",
        "ToneIndicators",
        "Quoter",
        "ViewIcons",
        "VoiceDownload",
        "ServerListIndicators",
        "ServerSearch",
        "OpenInApp",
        "ReplyTimestamp",
        "WigglyText",
        "TypingTweaks",
    ] {
        rig.builtin(p);
    }
    rig.pump();

    let examples = rig.render_ui("WigglyText", "examples").unwrap();
    assert_valid_ui_node(&examples, "WigglyText");
    for (i, text) in ["<~left and right~>", "^~up and down~^", ")~in a circle~("]
        .iter()
        .enumerate()
    {
        assert_eq!(examples["children"][i]["label"], *text);
        assert_eq!(examples["children"][i]["action"], *text);
    }
    assert!(
        crate::api::styles::list_styles()
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == "wiggly-text-keyframes")
    );

    crate::api::state::reset();
}

#[test]
fn batch9_gateway_and_rest_plugins_watching_typing_unreads_friends_connections_and_profilesets() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    let _rest = rig.record_rest();
    static OPENED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    OPENED.lock().unwrap().clear();
    plugins::natives::register("openExternal", |args| {
        OPENED.lock().unwrap().push(args[0].as_str().unwrap().to_owned());
        Ok(Value::Null)
    });

    crate::api::state::ingest(
        "READY",
        &json!({
            "user": { "id": "100", "username": "me", "global_name": "Jake" },
            "users": [{ "id": "200", "username": "alice" }],
            "guilds": [{
                "id": "g1",
                "name": "Lab",
                "channels": [{ "id": "c1", "guild_id": "g1", "name": "general", "type": 0 }]
            }]
        })
        .to_string(),
    );

    for p in [
        "WhosWatching",
        "TypingIndicator",
        "UnreadCountBadge",
        "SortFriends",
        "ShowConnections",
        "ProfileSets",
    ] {
        rig.builtin(p);
    }
    rig.pump();

    // Feed live gateway events to WhosWatching, TypingIndicator, UnreadCountBadge, SortFriends
    rig.after(
        "STREAM_CREATE",
        r#"{"stream_key":"guild:g1:vc1:100","viewer_ids":["200"]}"#,
    );
    rig.after("TYPING_START", r#"{"channel_id":"c1","user_id":"200"}"#);
    rig.after(
        "MESSAGE_CREATE",
        r#"{"id":"m1","channel_id":"c1","author":{"id":"200"},"content":"hi"}"#,
    );
    rig.after("RELATIONSHIP_ADD", r#"{"id":"200","type":3}"#);

    rig.click(
        "profile_section",
        "ShowConnections",
        "ShowConnections",
        json!({ "userId": "200", "action": "https://github.com/alice" }),
    );
    rig.after("MESSAGE_ACK", r#"{"channel_id":"c1"}"#);
    rig.pump();

    assert_eq!(*OPENED.lock().unwrap(), ["https://github.com/alice"]);
    crate::api::state::reset();
}

#[test]
fn sort_friends_orders_pending_requests_and_dates_profiles() {
    use crate::api::state;
    use crate::plugin_api::profile_sections::test_sections;
    let mut rig = Rig::new();
    state::reset();
    let key = "plugins.SortFriends.showDates";
    settings_model::set(key, true);
    rig.builtin("SortFriends");
    rig.pump();
    let ready = json!({"user":{"id":"1"},"relationships":[
        {"id":"222222222222222222","user":{"username":"Older"},"type":3,"since":"2024-01-10T12:00:00Z"},
        {"id":"333333333333333333","type":1},
        {"id":"4","user":{"username":"Newer"},"type":4,"since":"2025-02-12T12:00:00Z"}
    ]});
    let Some(Verdict::Replace(data)) = rig.before("READY", &ready.to_string()) else {
        panic!("expected sorted requests")
    };
    let sorted: Value = serde_json::from_str(&data).unwrap();
    assert_eq!(sorted["relationships"][0]["id"], "4");
    assert_eq!(sorted["relationships"][1]["id"], "333333333333333333");
    assert_eq!(sorted["relationships"][2]["id"], "222222222222222222");
    state::ingest("READY", &data);
    rig.after("READY", &data);
    let ui = rig.render_ui("SortFriends", "").unwrap();
    let rows = &ui["children"];
    assert_eq!(rows[1]["children"][0]["text"], "Newer");
    assert!(rows[1]["children"][1]["text"].as_str().unwrap().contains("2025"));
    assert_eq!(rows[2]["children"][0]["text"], "Older");
    let pending = 222222222222222222;
    let friend = 333333333333333333;
    test_sections(pending, false);
    test_sections(friend, false);
    rig.pump();
    assert!(
        test_sections(pending, false)[0].2["text"]
            .as_str()
            .unwrap()
            .contains("2024")
    );
    assert!(test_sections(friend, false).is_empty());
    settings_model::set(key, false);
    state::ingest("RELATIONSHIP_REMOVE", r#"{"id":"4"}"#);
    rig.after("RELATIONSHIP_REMOVE", r#"{"id":"4"}"#);
    let ui = rig.render_ui("SortFriends", "").unwrap();
    assert_eq!(ui["children"].as_array().unwrap().len(), 2);
    assert_eq!(ui["children"][1]["children"][1]["text"], "Incoming");
    state::reset();
}

#[test]
fn mutual_group_collection_lists_and_opens_each_shared_channel() {
    use crate::api::state;
    use crate::plugin_api::profile_sections::test_sections;
    let mut rig = Rig::new();
    state::reset();
    state::ingest(
        "READY",
        r#"{"user":{"id":"100"},"users":[{"id":"848339671629299742","username":"Alice"}],"guilds":[],"private_channels":[{"id":"77","type":3,"name":"Old","icon":"abc","recipient_ids":["848339671629299742","201"],"last_message_id":"111"},{"id":"78","type":3,"name":"New","recipient_ids":["848339671629299742"],"last_message_id":"222"},{"id":"79","type":3,"recipient_ids":["201"]}]}"#,
    );
    let plugin = "MutualGroupDMs";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name MutualGroupDMs\n"))
        .unwrap();
    settings_model::set("plugins.MutualGroupDMs.enabled", true);
    rig.load(
        plugin,
        &[
            "((equicord) => {\n",
            code,
            r#"
    })({...equicord,native:{...equicord.native,openChannel: id=>equicord.storage.set("opened",id)},
        ui:{...equicord.ui,modals:{...equicord.ui.modals,open(options){
            equicord.storage.set("rows",options.body.children);
            Promise.resolve().then(()=>{options.onAction("79");options.onAction("77");});
            return {close:options.onClose};
        }}}});
    "#,
        ]
        .concat(),
    );
    test_sections(848339671629299742, false);
    rig.pump();
    let entries = test_sections(848339671629299742, false);
    let (_, _, node, collection) = entries.iter().find(|(owner, _, _, _)| owner == plugin).unwrap();
    assert!(*collection);
    assert_eq!(node["count"], 2);
    assert_eq!(
        node["previews"][1]["src"],
        "https://cdn.discordapp.com/channel-icons/77/abc.png?size=64"
    );
    rig.after(
        "equicord:extension-click",
        r#"{"slot":"profile_collection","owner":"MutualGroupDMs","action":"848339671629299742"}"#,
    );
    rig.pump();
    let data = rig.storage(plugin);
    assert_eq!(data["rows"][0]["action"], "78");
    assert_eq!(data["opened"], "77");
    use crate::components::settings::tabs::plugins::dispatch_ext_action;
    use crate::plugin_api::profile_sections::{select_tab, test_age_tabs, test_tabs};
    let user = 848339671629299742;
    test_tabs(user);
    test_tabs(user + 1);
    rig.pump();
    let tabs = test_tabs(user).0;
    assert_eq!(tabs[0].0, "2 Mutual Groups");
    assert_eq!(test_tabs(user + 1).0[0].0, "No Mutual Groups");
    assert_eq!(tabs[0].1["children"][0]["action"], "78");
    assert_eq!(tabs[0].1["children"][0]["padding"], 6);
    assert_eq!(tabs[0].1["children"][0]["hover"], true);
    for (channel, expected) in [("79", "77"), ("78", "78")] {
        rig.after(
            "equicord:extension-click",
            &json!({"slot":"profile_tab","owner":plugin,"userId":"848339671629299742","action":channel}).to_string(),
        );
        assert_eq!(rig.storage(plugin)["opened"], expected);
    }
    for n in 1..=65 {
        state::ingest(
            "CHANNEL_CREATE",
            &json!({"id":(1000+n).to_string(),"type":3,"recipient_ids":[(user+1).to_string()]}).to_string(),
        );
        if matches!(n, 1 | 64 | 65) {
            test_age_tabs(user + 1);
            test_tabs(user + 1);
            rig.pump();
            let tabs = test_tabs(user + 1).0;
            let rows = tabs[0].1["children"].as_array().unwrap();
            assert_eq!(rows.len(), n);
            if n == 1 {
                assert_eq!(tabs[0].0, "1 Mutual Group");
            } else {
                assert_eq!(tabs[0].0, format!("{n} Mutual Groups"));
                assert_eq!(rows[n - 1]["action"], "1001");
            }
        }
    }
    let other = user + 1;
    select_tab(other, Some((plugin, plugin)));
    rig.pump();
    let tabs = test_tabs(other).0;
    let last = &tabs[0].1["children"][64];
    assert_eq!(last["children"][0]["size"], 40);
    assert_eq!(last["children"][0]["name"], "Group DM");
    let id = json!([other, plugin]).to_string();
    dispatch_ext_action("profile_tab", plugin, &id, last["action"].as_str().unwrap(), None);
    rig.pump();
    assert_eq!(rig.storage(plugin)["opened"], "1001");
    state::ingest("CHANNEL_DELETE", r#"{"id":"1065","type":3}"#);
    dispatch_ext_action("profile_tab", plugin, &id, "1065", None);
    rig.pump();
    assert_eq!(rig.storage(plugin)["opened"], "1001");
    rig.disable(plugin);
    state::reset();
}

#[test]
fn music_controls_copy_full_track_details_and_adjust_tidal_volume() {
    let mut rig = Rig::new();
    let plugin = "MusicControls";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name MusicControls\n"))
        .unwrap();
    for (key, value) in [
        ("enabled", true),
        ("showTidalControls", true),
        ("showTidalLyrics", false),
        ("showSpotifyLyrics", false),
    ] {
        settings_model::set(&format!("plugins.{plugin}.{key}"), value);
    }
    rig.load(
        plugin,
        &[
            "((equicord) => {\n",
            code,
            r#"
        })({
            ...equicord,
            native: {...equicord.native,showToast(){},setExternalMusicState(){},setMusicLyrics(){},
                getSpotifyState: () => null,
                copyToClipboard: text => {equicord.storage.set("copied",text);return true;}
            },
            localSocket: {...equicord.localSocket,connectWs: (_,events) => {
                Promise.resolve().then(() => {
                    events.onOpen();
                    events.onMessage(JSON.stringify({type:"update",all:true,fields:{volume:35}}));
                    events.onMessage(JSON.stringify({type:"update",field:"volume",value:72}));
                });
                return {close(){},send: action => equicord.storage.set("action",action)};
            }},
            ui: {...equicord.ui,modals:{...equicord.ui.modals,open(options) {
                equicord.storage.set("body",options.body);
                Promise.resolve().then(() => {
                    options.onAction("Track");
                    options.onAction("volume","55");
                    options.onAction("volume","101");
                });
                return {close:options.onClose};
            }}}
        });
        "#,
        ]
        .concat(),
    );
    rig.pump();
    rig.after("equicord:music-info",r#"{"service":"Tidal","title":"A title longer than the label in the player","artist":"Example Artist","album":"Album","link":"https://example.com/test"}"#);
    rig.pump();
    let data = rig.storage(plugin);
    assert_eq!(data["copied"], "A title longer than the label in the player");
    assert_valid_ui_node(&data["body"], plugin);
    assert_eq!(data["body"]["children"][5]["value"], 72);
    assert_eq!(data["action"], json!({"action":"volume","volume":55}));
    rig.disable(plugin);
    for key in ["enabled", "showTidalControls", "showTidalLyrics", "showSpotifyLyrics"] {
        settings_model::remove(&format!("plugins.{plugin}.{key}"));
    }
}

#[test]
fn more_user_tags_combines_bot_and_role_badges_and_clears_the_header_rule() {
    use crate::api::{state, styles};
    use crate::plugin_api::{extensions, message_accessories};
    let mut rig = Rig::new();
    state::reset();
    state::ingest(
        "GUILD_CREATE",
        r#"{"id":"55","owner_id":"1","roles":[{"id":"55","permissions":"0"},{"id":"77","permissions":"8192"}],"channels":[{"id":"123","type":0,"guild_id":"55"}]}"#,
    );
    state::ingest(
        "MESSAGE_CREATE",
        r#"{"id":"321","channel_id":"123","author":{"id":"200","bot":true},"member":{"roles":["77"]}}"#,
    );
    let bot = "plugins.MoreUserTags.noAppsAllowed";
    let hide = "plugins.MoreUserTags.dontShowBotTag";
    let tags = "plugins.MoreUserTags.tagSettings";
    settings_model::set(bot, true);
    settings_model::put(tags, json!({"MODERATOR":{"text":"Helper"}}));
    rig.builtin("MoreUserTags");
    let rule = || {
        styles::list_styles()
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == "more-user-tags-app" && s["css"].as_str().unwrap().contains("#header-app-tag-*"))
    };
    let badges = |rig: &mut Rig| {
        let slot = "message_decoration";
        let render = || {
            message_accessories::resolve_nodes_with(
                slot,
                123,
                321,
                extensions::visible_for_slot(slot),
                &json!({"compact":false}),
            )
        };
        render();
        rig.pump();
        let entry = render().into_iter().find(|e| e.owner == "MoreUserTags").unwrap();
        entry.meta["node"]["children"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["text"].clone())
            .collect::<Vec<_>>()
    };
    assert!(rule());
    assert_eq!(badges(&mut rig), [json!("BOT"), json!("Helper")]);
    settings_model::set(hide, true);
    rig.engine.handle(Task::Setting(hide.to_owned()));
    assert_eq!(badges(&mut rig), [json!("Helper")]);
    rig.ui_action("MoreUserTags", "tagSettings", "text:MODERATOR", Some("Guide"));
    assert_eq!(badges(&mut rig), [json!("Guide")]);
    for key in [bot, hide] {
        settings_model::set(key, false);
        rig.engine.handle(Task::Setting(key.to_owned()));
    }
    assert!(!rule());
    rig.disable("MoreUserTags");
    for key in [bot, hide, tags] {
        settings_model::remove(key);
    }
    state::reset();
}

#[test]
fn chat_badges_name_donors_profile_flags_and_nitro_tiers() {
    use crate::plugin_api::{badges, extensions, message_accessories};
    let mut rig = Rig::new();
    crate::api::state::reset();
    badges::ingest_equicord_donors(
        br#"{"123456789012345678":[{"tooltip":"Duck","badge":"https://example.com/duck.png"}]}"#,
    );
    rig.builtin("ShowBadgesInChat");
    let slot = "message_decoration";
    for (id, tier, label) in [
        (1, 1, "Discord Nitro Classic"),
        (2, 2, "Discord Nitro"),
        (3, 3, "Discord Nitro Basic"),
    ] {
        let message = json!({"id":id.to_string(),"channel_id":"23","author":{"id":"123456789012345678","public_flags":513,"premium_type":tier}});
        crate::api::state::ingest("MESSAGE_CREATE", &message.to_string());
        let render = || message_accessories::resolve_nodes(slot, 23, id, extensions::visible_for_slot(slot));
        render();
        rig.pump();
        let entries = render();
        let icons = entries[0].meta["node"]["children"].as_array().unwrap();
        let tips: Vec<_> = icons.iter().map(|node| node["tooltip"].as_str().unwrap()).collect();
        assert_eq!(tips, ["Duck", "Discord Staff", "Early Supporter", label]);
        assert_eq!(icons[0]["src"], "https://example.com/duck.png");
    }
    crate::api::state::reset();
}

#[test]
fn reply_timestamp_uses_the_original_message_and_skips_deleted_targets() {
    use crate::plugin_api::{extensions, message_accessories};
    let mut rig = Rig::new();
    crate::api::state::reset();
    rig.builtin("ReplyTimestamp");
    let original = json!({"id":"90","channel_id":"23","timestamp":"2026-01-01T11:12:13"});
    crate::api::state::ingest("MESSAGE_CREATE", &original.to_string());
    for (id, source, time) in [
        (91, Some(original), "[11:12]"),
        (92, None, "[11:12]"),
        (93, Some(Value::Null), ""),
    ] {
        let mut message = json!({"id":id.to_string(),"channel_id":"23","type":19,"timestamp":"2026-01-01T12:00:00","message_reference":{"message_id":"90"}});
        if let Some(source) = source {
            message["referenced_message"] = source;
        }
        crate::api::state::ingest("MESSAGE_CREATE", &message.to_string());
        let slot = "message_decoration";
        message_accessories::resolve_nodes(slot, 23, id, extensions::visible_for_slot(slot));
        rig.pump();
        let nodes = message_accessories::resolve_nodes(slot, 23, id, extensions::visible_for_slot(slot));
        if time.is_empty() {
            assert!(nodes.is_empty());
        } else {
            assert_eq!(nodes[0].meta["node"]["children"][1]["text"], time);
        }
    }
    crate::api::state::reset();
}

#[test]
fn custom_timestamps_match_iso_week_boundaries_and_fractional_seconds() {
    use crate::plugin_api::{extensions, message_accessories};
    let mut rig = Rig::new();
    let key = "plugins.CustomTimestamps.formats";
    settings_model::put(
        key,
        json!({"cozyFormat": r"GGGG-[W]WW-E W Wo Q Qo Mo DDD DDDD DDDo d do e S SS SSS SSSSSSSSS [S] \M"}),
    );
    rig.builtin("CustomTimestamps");
    for (id, timestamp, expected) in [
        (
            322,
            "2024-12-31T12:34:56.078",
            "2025-W01-2 1 1st 4 4th 12th 366 366 366th 2 2nd 2 0 07 078 078000000 S M",
        ),
        (
            323,
            "2024-03-01T12:34:56.906",
            "2024-W09-5 9 9th 1 1st 3rd 61 061 61st 5 5th 5 9 90 906 906000000 S M",
        ),
        (
            324,
            "2023-01-01T12:34:56.015",
            "2022-W52-7 52 52nd 1 1st 1st 1 001 1st 0 0th 0 0 01 015 015000000 S M",
        ),
    ] {
        let data = json!({"id":id.to_string(),"channel_id":"123","timestamp":timestamp});
        crate::api::state::ingest("MESSAGE_CREATE", &data.to_string());
        let slot = "message_decoration";
        let entries = extensions::visible_for_slot(slot);
        message_accessories::resolve_nodes_with(slot, 123, id, entries, &json!({"compact":false}));
        rig.pump();
        assert_eq!(
            message_accessories::custom_timestamp(123, id).as_deref(),
            Some(expected)
        );
    }
    settings_model::remove(key);
}

#[test]
fn custom_timestamps_refresh_the_label_when_layout_changes() {
    use crate::plugin_api::{extensions, message_accessories};
    let mut rig = Rig::new();
    settings_model::put(
        "plugins.CustomTimestamps.formats",
        json!({"cozyFormat":"[Wide]", "compactFormat":"[Short]"}),
    );
    rig.builtin("CustomTimestamps");
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        r#"{"id":"321","channel_id":"123","timestamp":"2026-01-02T03:04:05Z"}"#,
    );
    for (compact, label) in [(false, "Wide"), (true, "Short")] {
        let slot = "message_decoration";
        let entries = extensions::visible_for_slot(slot);
        message_accessories::resolve_nodes_with(slot, 123, 321, entries, &json!({ "compact": compact }));
        rig.pump();
        assert_eq!(message_accessories::custom_timestamp(123, 321).as_deref(), Some(label));
    }
    rig.disable("CustomTimestamps");
    assert!(message_accessories::custom_timestamp(123, 321).is_none());
}

#[test]
fn spotify_idle_activity_expires_and_never_crosses_accounts() {
    let mut rig = Rig::new();
    let key = "plugins.SpotifyCrack.keepSpotifyActivityOnIdle";
    settings_model::set(key, true);
    rig.builtin("SpotifyCrack");
    let event = "equicord:out:PRESENCE_UPDATE";
    let presence =
        |status| json!({"op":3,"name":"PRESENCE_UPDATE","d":{"status":status,"afk":true,"activities":[]}}).to_string();
    let idle = presence("idle");
    let ready = r#"{"user":{"id":"1"},"sessions":[{"activities":[{"type":2,"name":"Spotify"}]},{"activities":[]}]}"#;
    let visible = |rig: &mut Rig, data: &str| matches!(rig.before(event,data),Some(Verdict::Replace(out)) if out.contains("Spotify"));
    rig.after("READY", ready);
    assert!(visible(&mut rig, &idle));
    assert!(!visible(&mut rig, &presence("invisible")));
    rig.after("READY", ready);
    rig.after("READY", r#"{"user":{"id":"2"}}"#);
    assert!(!visible(&mut rig, &idle));
    rig.after(
        "SESSIONS_REPLACE",
        r#"[{"activities":[{"type":2,"name":"Spotify","timestamps":{"end":1}}]}]"#,
    );
    assert!(!visible(&mut rig, &idle));
    rig.after("READY", ready);
    rig.after(
        "PRESENCE_UPDATE",
        r#"{"user":{"id":"1"},"status":"online","activities":[]}"#,
    );
    assert!(!visible(&mut rig, &idle));
    settings_model::set(key, false);
}

#[test]
fn experiments_preview_plain_developer_links_without_applying_treatments() {
    let mut rig = Rig::new();
    rig.builtin("Experiments");
    let card = rig.message_accessory(
        "Experiments",
        31,
        32,
        json!({"content": "dev://experiment/example_a/-1 dev://experiment/example_a/-1 dev://experiment/example_b/Blue-Button\n\
            dev://playground/virtual-currency ||dev://experiment/private|| \x60dev://experiment/code\x60\n\
            dev://experiment/__proto__ dev://playground/unknown dev://experiment/bad/path/extra <dev://experiment/hidden>"}),
    );
    assert_valid_ui_node(&card, "Experiments");
    let cards = card["children"].as_array().unwrap();
    assert_eq!(cards.len(), 3);
    assert_eq!(cards[0]["children"][0]["children"][2]["text"], "Treatment -1");
    assert_eq!(cards[1]["children"][0]["children"][2]["text"], "Treatment Blue-Button");
    assert_eq!(cards[2]["children"][0]["children"][1]["text"], "virtual-currency");
}

#[test]
fn batch10_experiments_spotifycrack_tables_blur_and_quickreact_plugins() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    let _rest = rig.record_rest();

    crate::api::state::ingest("READY", &json!({
        "user": { "id": "100", "username": "me" },
        "guilds": [{
            "id": "g1",
            "name": "Lab",
            "channels": [{
                "id": "c1", "guild_id": "g1", "name": "general", "type": 0, "nsfw": true,
                "permission_overwrites": [{ "id": "r1", "type": 0, "allow": "1024", "deny": "0" }]
            }],
            "roles": [{ "id": "r1", "name": "Dev", "position": 1 }],
            "members": [{ "user": { "id": "200", "username": "alice" }, "roles": ["r1"] }],
            "presences": [{ "user": { "id": "200" }, "status": "online", "activities": [{ "name": "Rust", "details": "Coding" }] }]
        }]
    }).to_string());

    settings_model::set("plugins.SpotifyCrack.keepSpotifyActivityOnIdle", true);
    for p in [
        "AccountPanelServerProfile",
        "AddAttachments",
        "AdvancedPermissions",
        "AlwaysAnimate",
        "AlwaysExpandRoles",
        "BannersEverywhere",
        "BetterActivities",
        "BetterRoleDot",
        "BlurNSFW",
        "ChannelBadges",
        "ClickableRoles",
        "CustomTimestamps",
        "Experiments",
        "MarkdownTables",
        "MentionAvatars",
        "MessageLinkTooltip",
        "MessagePeek",
        "MoreQuickReactions",
        "RoleColorEverywhere",
        "SpotifyCrack",
    ] {
        rig.builtin(p);
    }
    rig.pump();

    // Validate ComponentOption UiNode trees
    assert_valid_ui_node(
        &rig.render_ui("BetterActivities", "divider").unwrap(),
        "BetterActivities.divider",
    );
    assert_valid_ui_node(
        &rig.render_ui("CustomTimestamps", "formats").unwrap(),
        "CustomTimestamps.formats",
    );

    // Experiments injects staff/dev bit on READY
    let Some(Verdict::Replace(ready_out)) = rig.before("READY", r#"{"user":{"id":"100","flags":0}}"#) else {
        panic!("Experiments should set user.flags |= 1 on READY");
    };
    assert_eq!(serde_json::from_str::<Value>(&ready_out).unwrap()["user"]["flags"], 1);

    // SpotifyCrack remembers Spotify activity and keeps it when going idle
    let spot = json!({
        "op": 3, "name": "PRESENCE_UPDATE",
        "d": { "status": "online", "afk": false, "activities": [{ "name": "Spotify", "type": 2 }] }
    })
    .to_string();
    let _ = rig.before("equicord:out:PRESENCE_UPDATE", &spot);
    let idle = json!({
        "op": 3, "name": "PRESENCE_UPDATE",
        "d": { "status": "idle", "afk": true, "activities": [] }
    })
    .to_string();
    let Some(Verdict::Replace(kept)) = rig.before("equicord:out:PRESENCE_UPDATE", &idle) else {
        panic!("SpotifyCrack should retain Spotify activity when idle");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&kept).unwrap()["d"]["activities"][0]["name"],
        "Spotify"
    );

    let media =
        json!({ "channel_id": "c1", "attachments": [{ "filename": "photo.png" }, { "filename": "notes.txt" }] });
    let Some(Verdict::Replace(out)) = rig.before("MESSAGE_CREATE", &media.to_string()) else {
        panic!("expected blurred media");
    };
    let attachments = &serde_json::from_str::<Value>(&out).unwrap()["attachments"];
    assert_eq!(attachments[0]["filename"], "SPOILER_photo.png");
    assert_eq!(attachments[1]["filename"], "notes.txt");

    rig.pump();

    settings_model::set("plugins.SpotifyCrack.keepSpotifyActivityOnIdle", false);
    crate::api::state::reset();
}

#[test]
fn equicord_helper_only_offers_plugin_cards_from_support_members_or_equibot() {
    use crate::plugin_api::{extensions, message_accessories};

    let mut rig = Rig::new();
    crate::api::state::reset();
    rig.builtin("EquicordHelper");
    let link = "https://equicord.org/plugins/BetterActivities";
    let bot = "1243063117852835941";
    let components = json!([{"components":[{},{},{},{"components":[{"url":link}]}]}]);
    for (id, author, member, buttons, expected) in [
        (111, "456", Value::Null, Value::Null, false),
        (112, "456", json!({"roles":["1509542478905213088"]}), Value::Null, true),
        (113, "456", json!({"roles":[]}), components.clone(), false),
        (114, bot, Value::Null, Value::Null, false),
        (115, bot, Value::Null, components, true),
    ] {
        let message = json!({
            "id":id.to_string(),"channel_id":"123","guild_id":"1173279886065029291",
            "author":{"id":author},"member":member,"embeds":[{"url":link}],"components":buttons
        });
        crate::api::state::ingest("MESSAGE_CREATE", &message.to_string());
        let render =
            || message_accessories::resolve(123, id, extensions::visible_for_slot("message_accessory"), || None);
        render();
        rig.pump();
        assert_eq!(
            render()
                .iter()
                .any(|row| row.entry.as_ref().is_some_and(|entry| entry.owner == "EquicordHelper")),
            expected,
            "message {id}"
        );
    }
    let message = json!({
        "id":"116", "channel_id":"123", "guild_id":"1173279886065029291",
        "author":{"id":"456"}, "member":{"roles":["1509542478905213088"]},
        "embeds":[
            {"url":"https://equicord.org/plugins/EquicordHelper"},
            {"url":"https://equicord.org/plugins/AbsentPlugin", "description":"Example description"}
        ]
    });
    crate::api::state::ingest("MESSAGE_CREATE", &message.to_string());
    let cards = || message_accessories::resolve(123, 116, extensions::visible_for_slot("message_accessory"), || None);
    cards();
    rig.pump();
    let row = cards()
        .into_iter()
        .filter_map(|row| row.entry)
        .find(|entry| entry.owner == "EquicordHelper")
        .unwrap();
    let node = row.meta["node"].to_string();
    assert!(node.contains("Equicord requires this plugin."), "{node}");
    assert!(node.contains("This plugin is unavailable in this build of Equicord."));
    assert!(node.contains("Example description"));
    assert_eq!(node.matches("\"disabled\":true").count(), 2);
    rig.click(
        "message_accessory",
        "EquicordHelper",
        "EquicordHelper",
        json!({"action":"card:EquicordHelper"}),
    );
    assert_eq!(
        settings_model::value("plugins.EquicordHelper.enabled"),
        Some(json!(true))
    );
    rig.disable("EquicordHelper");
    crate::api::state::reset();
}

#[test]
fn export_messages_reads_all_contact_groups_when_enabled_after_ready() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    crate::api::state::ingest(
        "READY",
        &json!({
            "user":{"id":"1"},
            "users":[{"id":"2","username":"friend","discriminator":"0"}],
            "relationships":[
                {"id":"2","type":1},
                {"id":"3","type":2,"user":{"id":"3","username":"blocked"}},
                {"id":"4","type":3,"user":{"id":"4","username":"in","discriminator":"1234"}},
                {"id":"5","type":4,"user":{"id":"5","username":"out"}}
            ]
        })
        .to_string(),
    );
    let plugin = "ExportMessages";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name ExportMessages\n"))
        .unwrap();
    settings_model::set("plugins.ExportMessages.exportContacts", true);
    settings_model::set("plugins.ExportMessages.enabled", true);
    rig.load(
        plugin,
        &[
            "((equicord) => {\n",
            code,
            r#"
            })({...equicord, native:{...equicord.native, showToast(){}, copyToClipboard(text) {
                equicord.storage.set("contacts", JSON.parse(text));
                return true;
            }}});"#,
        ]
        .concat(),
    );
    rig.pump();
    rig.click("header_bar", plugin, "export-contacts", json!({}));
    assert_eq!(
        rig.storage(plugin)["contacts"],
        json!({"friendsAdded":["friend"],"blockedUsers":["blocked"],
            "incomingFriendRequests":["in#1234"],"outgoingFriendRequests":["out"]})
    );
    crate::api::state::ingest("RELATIONSHIP_REMOVE", r#"{"id":"5"}"#);
    rig.click("header_bar", plugin, "export-contacts", json!({}));
    assert_eq!(rig.storage(plugin)["contacts"]["outgoingFriendRequests"], json!([]));
    rig.disable(plugin);
    settings_model::remove("plugins.ExportMessages.exportContacts");
    crate::api::state::reset();
}

#[test]
fn export_messages_respects_the_open_text_setting() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        r#"{"id":"123","channel_id":"456","content":"héllo","author":{"id":"100","username":"test"}}"#,
    );
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name ExportMessages\n"))
        .unwrap();
    settings_model::set("plugins.ExportMessages.enabled", true);
    rig.load("ExportMessages", &[
        "((equicord) => {\n", code,
        r#"
        })({
            ...equicord,
            files: {...equicord.files, saveBytes(name, bytes, options) {
                equicord.storage.set("saved", [name.endsWith(".txt"), new TextDecoder().decode(bytes).includes("héllo"), options.openText]);
                return false;
            }}
        });"#,
    ].concat());
    rig.pump();
    for open in [true, false] {
        settings_model::set("plugins.ExportMessages.openFileAfterExport", open);
        let menu = json!({"navId":"message","navIds":["message"],"channelId":"456","messageId":"123","children":[]});
        rig.before("equicord:context-menu-patch", &menu.to_string());
        rig.click(
            "context_menu",
            "ExportMessages",
            "export-message",
            json!({"target":"message","channelId":"456","messageId":"123"}),
        );
        rig.pump();
        assert_eq!(rig.storage("ExportMessages")["saved"], json!([true, true, open]));
    }
    rig.disable("ExportMessages");
    crate::api::state::reset();
}

#[test]
fn favorite_emotes_accept_row_drops_and_slider_moves_before_saving() {
    let mut rig = Rig::new();
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name DragFavoriteEmotes\n"))
        .unwrap();
    settings_model::set("plugins.DragFavoriteEmotes.enabled", true);
    rig.load(
        "DragFavoriteEmotes",
        &[
            "((equicord) => {\n",
            code,
            r#"
        })({
            ...equicord,
            stores: {
                ...equicord.stores,
                loadFrecency: async () => ({favoriteEmojis:{emojis:["wave","heart","fire"]}}),
                reorderFavoriteEmojis: order => equicord.storage.set("order",order)
            },
            native: {...equicord.native, emojiForShortcode: () => undefined},
            ui: {...equicord.ui, modals: {...equicord.ui.modals, open(options) {
                Promise.resolve().then(async () => {
                    const rows = options.body.children[2].children;
                    await options.onAction(rows[2].action);
                    await options.onAction(rows[0].pressAction);
                    await options.onAction(rows[2].action);
                    equicord.storage.set("forward", equicord.storage.get("labels"));
                    await options.onAction(rows[2].pressAction);
                    await options.onAction(rows[0].action);
                    equicord.storage.set("backward", equicord.storage.get("labels"));
                    await options.onAction("pick-1");
                    await options.onAction("move","3");
                    await options.onAction("save");
                });
                return { update({body}) {
                    equicord.storage.set("labels", body.children[2].children.map(row => row.children[1].label));
                }, close: options.onClose };
            }}}
        });"#,
        ]
        .concat(),
    );
    rig.pump();
    rig.ui_action("DragFavoriteEmotes", "", "reorder", None);
    rig.pump();
    let saved = rig.storage("DragFavoriteEmotes");
    assert_eq!(saved["forward"], json!([":heart:", ":wave:", ":fire:"]));
    assert_eq!(saved["backward"], json!([":fire:", ":heart:", ":wave:"]));
    assert_eq!(saved["order"], json!(["fire", "wave", "heart"]));
    rig.disable("DragFavoriteEmotes");
}

#[test]
fn favorite_emotes_only_save_a_permutation_of_the_stored_list() {
    use crate::plugin_api::frecency;
    let mut rig = Rig::new();
    let rest = rig.record_rest();
    frecency::set(&frecency::emoji_order(&["wave".into(), "heart".into()]));
    rig.load(
        "TestEmoteOrder",
        r#"equicord.definePlugin({
        async start() {
            try {
                await equicord.stores.reorderFavoriteEmojis(["heart","heart"]);
            } catch {
                equicord.storage.set("rejected",true);
            }
            await equicord.stores.reorderFavoriteEmojis(["heart","wave"]);
            await equicord.stores.reorderFavoriteEmojis(["heart","wave"]);
            equicord.storage.set("saved",equicord.stores.frecency().favoriteEmojis.emojis);
        }
    });"#,
    );
    rig.pump();
    assert_eq!(
        rig.storage("TestEmoteOrder"),
        json!({"rejected":true, "saved":["heart","wave"]})
    );
    let requests = rest.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["method"], "PATCH");
    assert_eq!(requests[0]["path"], "/users/@me/settings-proto/2");
    assert_eq!(
        requests[0]["body"]["settings"],
        frecency::emoji_order(&["heart".into(), "wave".into()])
    );
    frecency::reset();
}

#[test]
fn fast_delete_channels_requires_the_visible_trash_on_the_same_row() {
    let mut rig = Rig::new();
    let plugin = "FastDeleteChannels";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name FastDeleteChannels\n"))
        .unwrap();
    settings_model::set("plugins.FastDeleteChannels.enabled", true);
    rig.load(
        plugin,
        &[
            "((equicord) => {\n",
            code,
            r#"
            })({
                ...equicord,
                stores: {...equicord.stores,
                    me: () => ({id:"me"}),
                    channel: id => ({id,type:0,guild_id:"10"}),
                    guild: () => ({id:"10",owner_id:"me"}),
                },
                ui: {...equicord.ui, overlay: {
                    viewport: () => ({width:500,height:500}),
                    draw(items) { equicord.storage.set("frame",items); return true; },
                }},
                native: {...equicord.native,showToast(){}},
                RestAPI: {async del(url) { equicord.storage.set("requested",url); }},
                SurfaceClasses: {...equicord.SurfaceClasses, addSurfacePropsProvider(_, get) {
                    const props = get();
                    return equicord.gateway.on("test-pointer", ({down, x, id, shift = true}) => {
                        const row = {nativeId:"ch", nativeKey:id, getBoundingClientRect:()=>({left:0,top:10,right:200,bottom:42})};
                        props[down ? "onMouseDownCapture" : "onMouseMoveCapture"]({
                            button:0,buttons:0,ctrlKey:true,shiftKey:shift,clientX:x,clientY:26,composedPath:()=>[row],
                            preventDefault(){},stopPropagation(){},
                        });
                    });
                }},
            });"#,
        ]
        .concat(),
    );
    let key = r#"{"key":"z","ctrl":true,"shift":true}"#;
    let hover = r#"{"id":"123456789012345678","x":50}"#;
    let click = r#"{"id":"123456789012345678","x":180,"down":true}"#;
    rig.after("equicord:keydown", key);
    rig.after("test-pointer", click);
    rig.after("test-pointer", hover);
    let frame = rig.storage(plugin)["frame"][0].clone();
    assert_eq!(frame["icon"], "icons/Trash.svg");
    assert_eq!((frame["x"].as_f64(), frame["y"].as_f64()), (Some(176.0), Some(18.0)));
    for miss in [
        r#"{"id":"123456789012345678","x":50,"down":true}"#,
        r#"{"id":"223456789012345678","x":180,"down":true}"#,
        r#"{"id":"123456789012345678","x":180,"down":true,"shift":false}"#,
    ] {
        rig.after("test-pointer", hover);
        rig.after("test-pointer", miss);
    }
    rig.after("test-pointer", hover);
    rig.after("equicord:keyup", key);
    rig.after("test-pointer", click);
    assert_eq!(rig.storage(plugin)["frame"], json!([]));
    assert!(rig.storage(plugin)["requested"].is_null());
    rig.after("equicord:keydown", key);
    rig.after("test-pointer", hover);
    rig.after("test-pointer", click);
    rig.pump();
    assert_eq!(rig.storage(plugin)["requested"], "/channels/123456789012345678");
    assert_eq!(rig.storage(plugin)["frame"], json!([]));
}

#[test]
fn dragify_inserts_only_on_a_drop_in_the_same_chat() {
    let mut rig = Rig::new();
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name Dragify\n"))
        .unwrap();
    settings_model::set("plugins.Dragify.enabled", true);
    rig.load("Dragify", &[
        "((equicord) => {\n", code,
        r#"
        })({
            ...equicord,
            stores: {
                ...equicord.stores,
                activeChannelId: () => equicord.storage.get("channel") || "123",
                channel: id => ({ id, guild_id: "123" }),
                me: () => ({id:"me"}),
                guild: id => ({id, owner_id:"me", system_channel_id:"category", rules_channel_id:"rules"}),
                channels: () => [
                    {id:"general",guild_id:"123456789012345678",type:0},
                    {id:"category",guild_id:"123456789012345678",type:4},
                    {id:"rules",guild_id:"123456789012345678",type:5},
                ],
                user: id => ({ id }),
            },
            RestAPI: {
                async get({url}) {
                    equicord.storage.set("requested",url);
                    return {body:[{}, {code:"expired",expires_at:"2000-01-01"}, {code:"used",max_uses:1,uses:1}, {code:"valid",max_uses:2}]};
                },
                async post() { equicord.storage.set("created",true); return {body:{}}; },
            },
            composer: { insertText: text => equicord.storage.set("inserted", text) },
            SurfaceClasses: {
                ...equicord.SurfaceClasses,
                addSurfacePropsProvider(_, get) {
                    const {onMouseDownCapture, onMouseMoveCapture} = get();
                    const rect = () => ({left:0,top:0,right:200,bottom:200});
                    equicord.gateway.on("test-drag", ({kind}) => {
                        const row = {nativeId:kind, nativeKey:"123456789012345678", getBoundingClientRect:rect};
                        onMouseDownCapture({button:0, clientX:5, clientY:5, composedPath:()=>[row,{nativeId:"member-list"}]});
                        onMouseMoveCapture({buttons:1,composedPath:()=>[{nativeId:"composer-area", getBoundingClientRect:rect}]});
                    });
                    equicord.gateway.on("test-switch", () => equicord.storage.set("channel","456"));
                    return () => {};
                }
            }
        });"#,
    ].concat());
    rig.pump();
    rig.after("test-drag", r#"{"kind":"member"}"#);
    rig.after("equicord:mouseup", r#"{"button":0,"clientX":300,"clientY":15}"#);
    assert!(rig.storage("Dragify")["inserted"].is_null());
    rig.after("test-drag", r#"{"kind":"ch"}"#);
    rig.after("equicord:mouseup", r#"{"button":0,"clientX":80,"clientY":15}"#);
    assert_eq!(rig.storage("Dragify")["inserted"], "<#123456789012345678>");
    rig.after("test-drag", r#"{"kind":"member"}"#);
    rig.after("test-switch", "{}");
    rig.after("equicord:mouseup", r#"{"button":0,"clientX":80,"clientY":15}"#);
    assert_eq!(rig.storage("Dragify")["inserted"], "<#123456789012345678>");
    settings_model::set("plugins.Dragify.reuseExistingInvites", true);
    rig.after("test-drag", r#"{"kind":"guild"}"#);
    rig.after("equicord:mouseup", r#"{"button":0,"clientX":80,"clientY":15}"#);
    rig.pump();
    assert_eq!(rig.storage("Dragify")["requested"], "/channels/rules/invites");
    assert_eq!(rig.storage("Dragify")["inserted"], "https://discord.gg/valid");
    assert!(rig.storage("Dragify")["created"].is_null());
    settings_model::set("plugins.Dragify.reuseExistingInvites", false);
    rig.disable("Dragify");
}

#[test]
fn direct_file_download_uses_the_selected_discord_attachment() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name DirectFileDownload\n"))
        .unwrap();
    settings_model::set("plugins.DirectFileDownload.enabled", true);
    rig.load(
        "DirectFileDownload",
        &[
            "((equicord, fetch) => {\n",
            code,
            r#"
        })({
            ...equicord,
            files: { ...equicord.files, saveBytes: (name, bytes) => equicord.storage.set("saved", [name, ...bytes]) }
        }, async url => ({ ok: true, bytes: () => new Uint8Array([url.endsWith("/b.txt") ? 2 : 1]) }));"#,
        ]
        .concat(),
    );
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        r#"{"id":"m","channel_id":"1","attachments":[
        {"id":"1","filename":"a.txt","url":"https://cdn.discordapp.com/attachments/1/1/a.txt"},
        {"id":"2","filename":"b.txt","url":"https://media.discordapp.net/attachments/1/2/b.txt"},
        {"id":"3","filename":"c.txt","url":"https://cdn.discordapp.com.example.org/c.txt"}
    ]}"#,
    );
    let mut menu = json!({
        "navId":"message","navIds":["message"],"channelId":"1","messageId":"m","attachmentId":"3",
        "children":[[{"id":"download","native":0}]]
    });
    if let Some(Verdict::Replace(data)) = rig.before("equicord:context-menu-patch", &menu.to_string()) {
        assert_eq!(
            serde_json::from_str::<Value>(&data).unwrap()["children"],
            menu["children"]
        );
    }
    menu["attachmentId"] = json!("2");
    let Some(Verdict::Replace(data)) = rig.before("equicord:context-menu-patch", &menu.to_string()) else {
        panic!("missing download action");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&data).unwrap()["children"][0][0]["id"],
        "download-file-2"
    );
    rig.click(
        "context_menu",
        "DirectFileDownload",
        "download-file-2",
        json!({"target":"message","channelId":"1","messageId":"m"}),
    );
    rig.pump();
    assert_eq!(rig.storage("DirectFileDownload")["saved"], json!(["b.txt", 2]));
    menu["attachmentId"] = Value::Null;
    menu["children"] = json!([[
        {"id":"save-attachment-2","label":"Save second","native":0},
        {"id":"save-attachment-3","native":1},
        {"id":"save-attachment-1","label":"Save first","native":2}
    ]]);
    let Some(Verdict::Replace(data)) = rig.before("equicord:context-menu-patch", &menu.to_string()) else {
        panic!("missing per-file downloads");
    };
    let groups = &serde_json::from_str::<Value>(&data).unwrap()["children"];
    assert_eq!(groups.as_array().unwrap().len(), 1);
    assert_eq!(groups[0][0]["id"], "download-file-2");
    assert_eq!(groups[0][0]["label"], "Save second");
    assert_eq!(groups[0][1], menu["children"][0][1]);
    assert_eq!(groups[0][2]["id"], "download-file-1");
    rig.click(
        "context_menu",
        "DirectFileDownload",
        "download-file-1",
        json!({"target":"message"}),
    );
    rig.pump();
    assert_eq!(rig.storage("DirectFileDownload")["saved"], json!(["a.txt", 1]));
    rig.disable("DirectFileDownload");
    crate::api::state::reset();
}

#[test]
fn channel_tabs_keep_bookmarks_without_a_second_tab_bar() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    crate::api::state::ingest("READY", r#"{"user":{"id":"100"}}"#);
    settings_model::put(
        "plugins.ChannelTabs.bookmarks",
        json!({"100": [{"channelId":"123","name":"general"}]}),
    );
    plugins::natives::register("hasNativeChannelTabs", |_| Ok(Value::Bool(true)));
    rig.builtin("ChannelTabs");
    plugins::natives::register("hasNativeChannelTabs", |_| Ok(Value::Bool(false)));
    rig.pump();
    rig.after("equicord:render-header-bar", "{}");
    let entries = crate::plugin_api::extensions::all_entries();
    assert!(!entries.iter().any(|entry| entry.id == "channel-tabs"));
    let bar = entries.iter().find(|entry| entry.id == "channel-bookmarks").unwrap();
    assert!(bar.meta["node"].to_string().contains("visitbm:123"));
    crate::api::state::ingest("CHANNEL_CREATE", r#"{"id":"123","type":0,"last_message_id":"1000"}"#);
    for (last, mentions, label) in [
        ("999", 2, "general [@2]"),
        ("999", 0, "general [2+]"),
        ("1000", 0, "general"),
    ] {
        rig.after(
            "READY",
            &json!({"read_state":{"entries":[{"id":"123","last_message_id":last,"mention_count":mentions}]}})
                .to_string(),
        );
        rig.after("equicord:render-header-bar", "{}");
        let bar = crate::plugin_api::extensions::all_entries()
            .into_iter()
            .find(|e| e.id == "channel-bookmarks")
            .unwrap();
        assert_eq!(bar.meta["node"]["children"][1]["label"], label);
    }
    rig.disable("ChannelTabs");
    crate::api::state::reset();
}

#[test]
fn channel_tabs_show_typing_until_the_last_author_sends() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    crate::api::state::ingest("READY", r#"{"user":{"id":"100"}}"#);
    crate::api::state::ingest("CHANNEL_CREATE", r#"{"id":"123","type":1,"recipient_ids":["200"]}"#);
    crate::api::state::ingest(
        "PRESENCE_UPDATE",
        r#"{"user":{"id":"200"},"status":"online","client_status":{"mobile":"online"}}"#,
    );
    rig.builtin("ChannelTabs");
    rig.pump();
    rig.after("equicord:channel-select", r#"{"channelId":"123"}"#);
    let tab = |rig: &mut Rig| {
        rig.after("equicord:render-header-bar", "{}");
        crate::plugin_api::extensions::all_entries()
            .into_iter()
            .find(|entry| entry.owner == "ChannelTabs" && entry.id == "channel-tabs")
            .unwrap()
            .meta["node"]["children"]
            .to_string()
    };
    assert!(tab(&mut rig).contains("123"));
    crate::api::state::ingest(
        "CHANNEL_UPDATE",
        r#"{"id":"123","type":1,"recipients":[{"id":"200","username":"jules"}]}"#,
    );
    assert!(tab(&mut rig).contains("jules"));
    rig.after("TYPING_START", r#"{"channel_id":"123","user_id":"100"}"#);
    assert!(tab(&mut rig).contains("(mobile)"));
    for id in ["200", "300"] {
        rig.after("TYPING_START", &json!({"channel_id":"123","user_id":id}).to_string());
    }
    rig.after("MESSAGE_CREATE", r#"{"channel_id":"123","author":{"id":"200"}}"#);
    assert!(tab(&mut rig).contains("(typing)"));
    rig.after("MESSAGE_CREATE", r#"{"channel_id":"123","author":{"id":"300"}}"#);
    assert!(tab(&mut rig).contains("(mobile)"));
    rig.disable("ChannelTabs");
    crate::api::state::reset();
}

#[test]
fn quick_reply_navigates_eligible_messages_and_only_edits_our_own() {
    let mut rig = Rig::new();
    settings_model::set("plugins.QuickReply.enabled", true);
    settings_model::put("plugins.QuickReply.shouldMention", json!(0));
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name QuickReply\n"))
        .unwrap();
    rig.load(
        "QuickReply",
        &[
            r#"
        let active;
        const messages = ["Me","Other","Blocked","Ignored","Ephemeral"].map((username,i) => ({
            id:String(i+1), author:{username,id:String(i+11)}, type:0, content:username, flags:i===4?64:0
        }));
        equicord.gateway.on("test:action", ({action,value}) => active?.onAction(action,value));
        ((equicord) => {
        "#,
            code,
            r#"
        })({
            ...equicord,
            native:{...equicord.native,getDebugInfo: () => ({os:"windows"})},
            stores:{...equicord.stores,activeChannelId:() => "100",channel:() => ({type:1}),
                me:() => ({id:"11"}), messages:() => messages, message:(_,id) => messages.find(m => m.id===id),
                relationship:id => ({type:id==="13"?2:0,user_ignored:id==="14"})},
            ui:{...equicord.ui,modals:{...equicord.ui.modals,open(options) {
                active = options;
                equicord.storage.set("title",options.title);
                return {
                    update:opts => equicord.storage.set("title",opts.title),
                    close:() => equicord.storage.set("title","closed")
                };
            }}},
            RestAPI:{
                post:async req => equicord.storage.set("reply",req),
                patch:async req => equicord.storage.set("edit",req)
            }
        });
        "#,
        ]
        .concat(),
    );
    let up = r#"{"ctrl":true,"shift":false,"key":"up"}"#;
    assert!(matches!(rig.before("equicord:keydown", up), Some(Verdict::Drop)));
    assert_eq!(rig.storage("QuickReply")["title"], "Reply to Other");
    rig.before("equicord:keydown", up);
    assert_eq!(rig.storage("QuickReply")["title"], "Reply to Me");
    rig.before("equicord:keydown", r#"{"ctrl":true,"shift":false,"key":"down"}"#);
    assert!(rig.storage("QuickReply")["reply"].is_null());
    rig.after("test:action", r#"{"action":"draft","value":"example"}"#);
    rig.after("test:action", r#"{"action":"submit"}"#);
    let saved = rig.storage("QuickReply");
    assert_eq!(saved["reply"]["body"]["message_reference"]["message_id"], "2");
    assert_eq!(saved["reply"]["body"]["allowed_mentions"]["replied_user"], false);
    let edit = r#"{"ctrl":true,"shift":true,"key":"up"}"#;
    rig.before("equicord:keydown", edit);
    assert_eq!(rig.storage("QuickReply")["title"], "Edit Message");
    rig.after("test:action", r#"{"action":"draft","value":"updated"}"#);
    rig.after("test:action", r#"{"action":"submit"}"#);
    assert_eq!(
        rig.storage("QuickReply")["edit"],
        json!({"url":"/channels/100/messages/1","body":{"content":"updated"}})
    );
    rig.before("equicord:keydown", up);
    rig.after("MESSAGE_DELETE", r#"{"id":"2"}"#);
    assert_eq!(rig.storage("QuickReply")["title"], "closed");
    settings_model::remove("plugins.QuickReply.shouldMention");
}

#[test]
fn quick_theme_switcher_refreshes_renamed_files_and_leaves_edit_keys_alone() {
    let mut rig = Rig::new();
    settings_model::set("plugins.QuickThemeSwitcher.enabled", true);
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name QuickThemeSwitcher\n"))
        .unwrap();
    rig.load(
        "QuickThemeSwitcher",
        &[
            r#"
        let files = ["a.css","b.css","source.theme.css"];
        const local = {
            plugins: {QuickReply:{enabled:true}},
            enabledThemes:["a.css"],enabledThemeLinks:[],themeLinks:[],themeNames:{}
        };
        equicord.gateway.on("test:rename",() => { files = ["a.css","c.css","source.theme.css"]; });
        equicord.gateway.on("test:read",() => {
            equicord.storage.set("enabled",local.enabledThemes);
            local.plugins.QuickReply.enabled = false;
        });
        ((equicord) => {
        "#,
            code,
            r#"
        })({...equicord, Settings:local,styles:{...equicord.styles,listThemes:() => files},
            native:{...equicord.native,getDebugInfo:() => ({os:"windows"}),showToast(){}}
        });
        "#,
        ]
        .concat(),
    );
    rig.after("test:rename", "{}");
    rig.engine.fire_all_timers();
    let down = r#"{"key":"down","ctrl":true,"shift":true}"#;
    assert!(!matches!(rig.before("equicord:keydown", down), Some(Verdict::Drop)));
    rig.after("test:read", "{}");
    assert_eq!(rig.storage("QuickThemeSwitcher")["enabled"], json!(["a.css"]));
    assert!(matches!(rig.before("equicord:keydown", down), Some(Verdict::Drop)));
    rig.after("test:read", "{}");
    assert_eq!(rig.storage("QuickThemeSwitcher")["enabled"], json!([]));
    rig.before("equicord:keydown", r#"{"key":"right","ctrl":true,"shift":true}"#);
    rig.after("test:read", "{}");
    assert_eq!(rig.storage("QuickThemeSwitcher")["enabled"], json!(["c.css"]));
}

#[test]
fn streaks_refreshes_cached_flames_and_clears_them_on_account_change() {
    use crate::plugin_api::{extensions, message_accessories};
    let mut rig = Rig::new();
    crate::api::state::reset();
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name Streaks\n"))
        .unwrap();
    settings_model::set("plugins.Streaks.enabled", true);
    rig.load(
        "Streaks",
        &[
            "((equicord,fetch)=>{\n",
            code,
            r#"
        })({...equicord,
            stores:{...equicord.stores,me:()=>({id:"1"}),channels:()=>[]},
            dataStore:{...equicord.dataStore,get:async key=>{
                if(key!=="vc-streaks-auth") return;
                const count=equicord.storage.get("loads",0);
                equicord.storage.set("loads",count+1);
                if(count<2)return JSON.stringify({state:{tokens:{"1":"fixture"}}});
            }}
        },async()=>({ok:true,json:async()=>[{user_a_id:"1",user_b_id:"2",count:equicord.storage.get("loads")+6}]}));
    "#,
        ]
        .concat(),
    );
    let slot = "message_decoration";
    let render = || message_accessories::resolve_nodes(slot, 23, 42, extensions::visible_for_slot(slot));
    crate::api::state::ingest("MESSAGE_CREATE", r#"{"id":"42","channel_id":"23","author":{"id":"2"}}"#);
    for days in [7, 8] {
        rig.pump();
        render();
        rig.pump();
        let nodes = render();
        assert_eq!(
            nodes[0].meta["node"]["children"][0]["tooltip"],
            format!("{days} day streak")
        );
        rig.after("READY", "{}");
    }
    rig.pump();
    render();
    rig.pump();
    assert!(render().is_empty());
    crate::api::state::reset();
}

#[test]
fn reaction_timestamps_only_show_observed_reactions_still_on_the_message() {
    let mut rig = Rig::new();
    settings_model::set("plugins.ReactionTimestamps.enabled", true);
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name ReactionTimestamps\n"))
        .unwrap();
    rig.load("ReactionTimestamps",&[
        "((equicord) => {\n",code,
        r#"
        })({...equicord,stores:{...equicord.stores,user:id => ({username:"user"+id})},
            ui:{...equicord.ui,modals:{...equicord.ui.modals,open:opts => equicord.storage.set("rows",opts.body.children)}}});
        "#,
    ].concat());
    let event = json!({"channel_id":"7","message_id":"8","user_id":"3","emoji":{"name":"star","id":"45"}});
    rig.after("MESSAGE_REACTION_ADD", &event.to_string());
    rig.after("MESSAGE_REACTION_ADD", &event.to_string());
    rig.after(
        "MESSAGE_REACTION_ADD",
        r#"{"channel_id":"7","message_id":"8","user_id":"4","emoji":{"name":"a"},"optimistic":true}"#,
    );
    rig.after(
        "MESSAGE_REACTION_ADD",
        r#"{"channel_id":"7","message_id":"9","user_id":"5","emoji":{"name":"b"}}"#,
    );
    let menu = r#"{"navId":"message","navIds":["message"],"channelId":"7","messageId":"8","children":[]}"#;
    rig.before("equicord:context-menu-patch", menu);
    rig.click(
        "context_menu",
        "ReactionTimestamps",
        "reaction-times",
        json!({"target":"message"}),
    );
    let saved = rig.storage("ReactionTimestamps");
    let rows = saved["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["children"][1]["text"], ":star:  user3");
    assert!(!rows[0]["children"][2]["text"].as_str().unwrap().is_empty());
    for removal in [
        "MESSAGE_REACTION_REMOVE",
        "MESSAGE_REACTION_REMOVE_EMOJI",
        "MESSAGE_REACTION_REMOVE_ALL",
    ] {
        rig.after("MESSAGE_REACTION_ADD", &event.to_string());
        rig.after(removal, &event.to_string());
        let Some(Verdict::Replace(data)) = rig.before("equicord:context-menu-patch", menu) else {
            panic!("missing menu")
        };
        assert_eq!(serde_json::from_str::<Value>(&data).unwrap()["children"], json!([]));
    }
}

#[test]
fn reveal_all_spoilers_scopes_text_to_the_clicked_message_or_channel_snapshot() {
    use crate::plugin_api::{extensions, message_accessories};
    let mut rig = Rig::new();
    crate::api::state::reset();
    rig.builtin("RevealAllSpoilers");
    for (id, content) in [
        ("1", "||one|| and ||two||"),
        ("2", "||three||"),
        ("3", r#"`||code||` \||escaped||"#),
    ] {
        crate::api::state::ingest(
            "MESSAGE_CREATE",
            &json!({"channel_id":"12","id":id,"content":content}).to_string(),
        );
    }
    let render = |rig: &mut Rig, id| {
        let nodes = || message_accessories::resolve(12, id, extensions::visible_for_slot("message_accessory"), || None);
        nodes();
        rig.pump();
        nodes()
            .into_iter()
            .filter_map(|node| node.entry)
            .find(|e| e.owner == "RevealAllSpoilers")
            .map(|e| e.meta["node"].clone())
    };
    let click = |id, shift| {
        json!({"channelId":"12","messageId":id,"event":{"button":0,"ctrlKey":true,"shiftKey":shift}}).to_string()
    };
    assert!(render(&mut rig, 1).is_none());
    rig.before("equicord:message-click", &click("1", false));
    assert_eq!(render(&mut rig, 1).unwrap()["children"][1]["text"], "two");
    assert!(render(&mut rig, 2).is_none());
    rig.before("equicord:message-click", &click("1", true));
    assert_eq!(render(&mut rig, 2).unwrap()["children"][0]["text"], "three");
    assert!(render(&mut rig, 3).is_none());
    rig.after("MESSAGE_UPDATE", r#"{"id":"2","content":"||changed||"}"#);
    assert!(render(&mut rig, 2).is_none());
    rig.after("equicord:channel-select", r#"{"channelId":"99"}"#);
    assert!(render(&mut rig, 1).is_none());
    crate::api::state::reset();
}

#[test]
fn rich_presence_migrates_legacy_options_without_mixing_accounts() {
    let mut rig = Rig::new();
    let inputs = [
        ("RichPresence.servicesEnabled", json!(false)),
        ("RichPresence.sfm_statusName", json!("Custom")),
        ("RichPresence.abs_serverUrl", json!("https://new.example")),
        ("StatsfmPresence.statusName", json!("Old")),
        ("StatsfmPresence.username", json!("example")),
        ("StatsfmPresence.showStatsFmLogo", json!(false)),
        ("AudioBookShelfRichPresence.serverUrl", json!("https://old.example")),
        ("AudioBookShelfRichPresence.username", json!("different")),
        ("JellyfinRichPresence.overrideRichPresenceType", json!("3")),
        ("GensokyoRadioRPC.refreshInterval", json!(2.5)),
    ];
    for (key, value) in &inputs {
        settings_model::put(&format!("plugins.{key}"), value.clone());
    }
    settings_model::remove("plugins.RichPresence._migrated");
    rig.builtin("RichPresence");
    for (key, expected) in [
        ("sfm_statusName", json!("Custom")),
        ("sfm_username", json!("example")),
        ("sfm_showLogo", json!(false)),
        ("abs_serverUrl", json!("https://new.example")),
        ("jf_overrideType", json!("3")),
        ("gr_refreshInterval", json!(2.5)),
        ("_migrated", json!(true)),
    ] {
        let path = format!("plugins.RichPresence.{key}");
        assert_eq!(settings_model::value(&path), Some(expected), "{key}");
        settings_model::remove(&path);
    }
    assert_ne!(
        settings_model::value("plugins.RichPresence.abs_username"),
        Some(json!("different"))
    );
    for (key, _) in inputs {
        settings_model::remove(&format!("plugins.{key}"));
    }
}

#[test]
fn batch11_tabs_rpc_spoilers_voicebuttons_and_friendcodes_plugins() {
    static VOICE_ACTIONS: Mutex<Vec<&str>> = Mutex::new(Vec::new());
    let mut rig = Rig::new();
    plugins::natives::register("toggleSelfMute", |_| {
        VOICE_ACTIONS.lock().unwrap().push("mute");
        Ok(Value::Bool(true))
    });
    plugins::natives::register("toggleSelfDeaf", |_| {
        VOICE_ACTIONS.lock().unwrap().push("deafen");
        Ok(Value::Bool(true))
    });
    crate::api::state::reset();
    let _ = crate::api::gateway::drain_queued_sends();

    crate::api::state::ingest("READY", &json!({
        "user": { "id": "100", "username": "me" },
        "guilds": [{
            "id": "g1",
            "name": "Lab",
            "owner_id": "100",
            "channels": [{ "id": "c1", "guild_id": "g1", "name": "general", "type": 0 }],
            "stickers": [{ "id": "s1", "name": "wave" }],
            "voice_states": [{ "user_id": "100", "guild_id": "g1", "channel_id": "vc1", "self_mute": false, "self_deaf": false }]
        }]
    }).to_string());
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        &json!({
            "id": "ms1",
            "channel_id": "c1",
            "content": "secret ||spoiler text|| here"
        })
        .to_string(),
    );

    for p in [
        "BetterFolders",
        "ChannelTabs",
        "ExpressionManager",
        "MusicRichPresence",
        "RichPresence",
        "RPCEditor",
        "SteamStatusSync",
        "PartyMode",
        "PermissionFreeWill",
        "SuperReactionTweaks",
        "VoiceChatDoubleClick",
        "VolumeBooster",
        "ZipPreview",
        "FriendCodes",
        "JumpToTop",
        "RevealAllSpoilers",
        "ShowAllMessageButtons",
        "ForceOwnerCrown",
        "PinIcon",
        "VoiceButtons",
    ] {
        rig.builtin(p);
    }
    rig.pump();

    for (plugin, key) in [
        ("ChannelTabs", "tabSet"),
        ("ChannelTabs", "keybindsSection"),
        ("ChannelTabs", "animations"),
        ("RichPresence", "serviceSettings"),
        ("RPCEditor", "replacedAppIds"),
    ] {
        assert_valid_ui_node(&rig.render_ui(plugin, key).unwrap(), &format!("{plugin}.{key}"));
    }

    rig.ui_action("RPCEditor", "replacedAppIds", "add", None);
    rig.ui_action("RPCEditor", "replacedAppIds", "set:0:appId", Some("555"));
    rig.ui_action("RPCEditor", "replacedAppIds", "set:0:newName", Some("CustomApp"));
    rig.ui_action("RPCEditor", "replacedAppIds", "type:0", Some("3"));
    let rpc_in = json!({ "op": 3, "name": "PRESENCE_UPDATE", "d": { "status": "online", "activities": [{ "application_id": "555", "name": "Old", "type": 0 }] } }).to_string();
    let Some(Verdict::Replace(rpc_out)) = rig.before("equicord:out:PRESENCE_UPDATE", &rpc_in) else {
        panic!("RPCEditor should rewrite matching activity");
    };
    let rv: Value = serde_json::from_str(&rpc_out).unwrap();
    assert_eq!(rv["d"]["activities"][0]["name"], "CustomApp");
    assert_eq!(rv["d"]["activities"][0]["type"], 3);
    rig.ui_action(
        "RPCEditor",
        "replacedAppIds",
        "set:0:newName",
        Some(":name: / :large_text:"),
    );
    let initial = json!({"op":2,"name":"IDENTIFY","d":{"presence":{"status":"idle","activities":[
        {"application_id":"555","name":"$&:state:","state":"Playing","assets":{"large_text":"Map"}},
        {"application_id":"556","name":"Other"}
    ]}}});
    let Some(Verdict::Replace(out)) = rig.before("equicord:out:IDENTIFY", &initial.to_string()) else {
        panic!("missing initial activity edits");
    };
    let value: Value = serde_json::from_str(&out).unwrap();
    let presence = &value["d"]["presence"];
    assert_eq!(presence["status"], "idle");
    assert_eq!(presence["activities"][0]["name"], "$&:state: / Map");
    assert_eq!(presence["activities"][1], initial["d"]["presence"]["activities"][1]);

    use crate::plugin_api::member_list_decorators::{Row, for_row};
    crate::api::state::ingest(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"100","channel_id":"77","guild_id":"55"}"#,
    );
    let row = Row::Member {
        guild: 55,
        user: 100,
        owner: false,
    };
    let payload =
        json!({"rows":[{"type":"guild","guildId":"55","userId":"100","channelId":"","isOwner":false}]}).to_string();
    assert!(for_row(row).is_empty());
    rig.after("equicord:member-decorators", &payload);
    let buttons = for_row(row);
    assert_eq!(buttons.len(), 3);
    for button in &buttons[1..] {
        rig.after("equicord:member-decorator-click", button.click.as_deref().unwrap());
    }
    assert_eq!(*VOICE_ACTIONS.lock().unwrap(), ["mute", "deafen"]);
    for (mode, count) in [("disable", 3), ("hide", 0)] {
        let key = "plugins.VoiceButtons.showButtonsSelf";
        settings_model::put(key, json!(mode));
        rig.engine.handle(Task::Setting(key.to_owned()));
        rig.after("equicord:member-decorators", &payload);
        let buttons = for_row(row);
        assert_eq!(buttons.len(), count);
        assert!(buttons.iter().all(|button| button.click.is_none()));
    }
    settings_model::remove("plugins.VoiceButtons.showButtonsSelf");
    assert!(crate::api::gateway::drain_queued_sends().is_empty());
    crate::api::state::reset();
}

#[test]
fn questify_filters_new_excluded_quests_and_plays_the_selected_alert_once() {
    let mut rig = Rig::new();
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name Questify\n"))
        .unwrap();
    settings_model::set("plugins.Questify.enabled", true);
    settings_model::put("plugins.Questify.notifyOnNewExcludedQuests", json!(true));
    settings_model::put("plugins.Questify.preventNotificationTerms", json!("muted"));
    rig.load(
        "Questify",
        &[
            r#"
        let poll = 0;
        const ids = ["123456789012345678","223456789012345678","323456789012345678"];
        const reads = [], alerts = [], sounds = [];
        ((equicord) => {
    "#,
            code,
            r#"
        })({
            ...equicord,
            RestAPI: {async get(url) {
                if (url === "/quests/@me") {
                    return {body: {quests: [], excluded_quests: ids.slice(0, ++poll).map(id => ({id}))}};
                }
                reads.push(url);
                equicord.storage.set("reads", reads);
                return {body:{messages:{quest_name: url.endsWith(ids[1]) ? "Muted Quest" : "Sample Quest"}}};
            }},
            notifications: {...equicord.notifications, show(item) {
                alerts.push(item.body);
                equicord.storage.set("alerts", alerts);
            }},
            audio: {...equicord.audio, defaultAudioNames: () => ["ping"], playAudio(name, options) {
                sounds.push([name,options.volume]);
                equicord.storage.set("sounds", sounds);
            }},
        });"#,
        ]
        .concat(),
    );
    rig.ui_action("Questify", "questNotifications", "excluded-sound", Some("ping"));
    rig.ui_action("Questify", "questNotifications", "excluded-volume", Some("35"));
    for _ in 0..4 {
        rig.after("QUESTS_USER_STATUS_UPDATE", "{}");
        rig.pump();
    }
    let saved = rig.storage("Questify");
    assert_eq!(
        saved["reads"],
        json!(["/quests/223456789012345678", "/quests/323456789012345678"])
    );
    assert_eq!(saved["alerts"], json!(["Sample"]));
    assert_eq!(saved["sounds"], json!([["ping", 35]]));
    for key in [
        "notifyOnNewExcludedQuests",
        "preventNotificationTerms",
        "newExcludedQuestAlertSound",
        "newExcludedQuestAlertVolume",
    ] {
        settings_model::remove(&format!("plugins.Questify.{key}"));
    }
}

#[test]
fn random_voice_menu_pages_servers_and_updates_filters_without_joining() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    let _ = crate::api::gateway::drain_queued_sends();
    let guilds: Vec<_> = (1..=9)
        .map(|i| json!({"id":i.to_string(),"name":format!("Lab {i}")}))
        .collect();
    crate::api::state::ingest("READY", &json!({"user":{"id":"100"},"guilds":guilds}).to_string());
    rig.builtin("RandomVoice");
    let mut event = json!({"slot":"user_area","owner":"RandomVoice","id":"random-voice","open":true});
    rig.after("equicord:extension-context", &event.to_string());
    for item in [
        "servers",
        "none",
        "next",
        "server-9",
        "main",
        "states",
        "video",
        "avoidStates",
        "main",
        "join",
        "avoidAfk",
        "main",
        "spacesLeft",
        "more",
        "==",
    ] {
        let entry = crate::plugin_api::extensions::visible_for_slot("user_area")
            .into_iter()
            .find(|e| e.owner == "RandomVoice")
            .unwrap();
        let menu = entry.meta["menu"].as_array().unwrap();
        assert!(
            menu.iter().any(|row| row["id"] == item && row["disabled"] != true),
            "{item}: {menu:?}"
        );
        event["item"] = json!(item);
        rig.after("equicord:extension-menu", &event.to_string());
    }
    for (key, expected) in [
        ("Servers", json!("/9")),
        ("video", json!(true)),
        ("avoidStates", json!(true)),
        ("avoidAfk", json!(true)),
        ("spacesLeft", json!(4)),
        ("spacesLeftOperation", json!("==")),
    ] {
        let path = format!("plugins.RandomVoice.{key}");
        assert_eq!(settings_model::value(&path), Some(expected), "{key}");
        settings_model::remove(&path);
    }
    assert!(crate::api::gateway::drain_queued_sends().is_empty());
    crate::api::state::reset();
}

#[test]
fn draft_navigator_refreshes_channel_names_and_closes_on_account_switch() {
    let mut rig = Rig::new();
    let plugin = "DraftNavigator";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name DraftNavigator\n"))
        .unwrap();
    settings_model::set("plugins.DraftNavigator.enabled", true);
    rig.load(
        plugin,
        &[
            r#"
        let account = "1", name = "before";
        equicord.gateway.on("test:switch", data => { account = data.id; name = data.name; });
        (equicord => {
        "#,
            code,
            r#"
        })({...equicord,
            composer: {...equicord.composer, getDrafts: () => [{channelId:"42", draft:"private",timestamp:1}]},
            stores: {...equicord.stores, me: () => ({id:account}), channel: () => ({name, type:0, guild_id:"20"})},
            ui: {...equicord.ui, modals: {...equicord.ui.modals, open(options) {
                equicord.storage.set("body", options.body);
                return {
                    update: data => equicord.storage.set("body", data.body),
                    close() { equicord.storage.set("body", "closed"); options.onClose(); },
                };
            }}}
        });
        "#,
        ]
        .concat(),
    );
    rig.ui_action(plugin, "", "open", None);
    rig.pump();
    assert!(rig.storage(plugin)["body"].to_string().contains("#before"));
    rig.after("test:switch", r#"{"id":"1","name":"after"}"#);
    rig.after("CHANNEL_UPDATE", r#"{"id":"42","name":"after"}"#);
    rig.pump();
    assert!(rig.storage(plugin)["body"].to_string().contains("#after"));
    rig.after("test:switch", r#"{"id":"2","name":"other"}"#);
    rig.after("READY", r#"{"user":{"id":"2"}}"#);
    rig.pump();
    assert_eq!(rig.storage(plugin)["body"], "closed");
}

#[test]
fn edit_users_passes_avatar_preferences_and_both_decoration_formats_to_member_rows() {
    let mut rig = Rig::new();
    let plugin = "EditUsers";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name EditUsers\n"))
        .unwrap();
    settings_model::set("plugins.EditUsers.enabled", true);
    settings_model::put(
        "plugins.EditUsers.users",
        json!({
            "42":{"avatarUrl":" https://example.test/me.png ", "decoration":"old hash"},
            "43":{"avatarUrl":"https://example.test/other.png","flags":4,"decoration":{"asset":"blue","skuId":"9"}},
            "44":{"avatarUrl":"https://example.test/other.png","flags":128},
            "45":{"avatarUrl":"http://example.test/insecure"}
        }),
    );
    rig.load(
        plugin,
        &[
            "((equicord) => {\n",
            code,
            r#"
        })({...equicord,native:{...equicord.native,
            setEditUserImages: images => equicord.storage.set("images", images),
            setEditUserColors() {}, setEditUserBanners() {}
        }});
        "#,
        ]
        .concat(),
    );
    rig.pump();
    let data = rig.storage(plugin);
    let images = &data["images"];
    assert_eq!(images["42"]["avatar"], "https://example.test/me.png");
    assert!(images["42"]["decoration"].as_str().unwrap().contains("old%20hash.png"));
    assert!(images["43"]["avatar"].is_null());
    assert!(images["43"]["decoration"].as_str().unwrap().contains("blue.png"));
    assert_eq!(images["44"]["avatar"], "https://cdn.discordapp.com/embed/avatars/0.png");
    assert!(images["45"].is_null());
    rig.disable(plugin);
    settings_model::put("plugins.EditUsers.users", json!({}));
}

#[test]
fn decor_previews_the_selected_frame_on_the_avatar_without_applying_it() {
    let mut rig = Rig::new();
    let plugin = "Decor";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name Decor\n"))
        .unwrap();
    settings_model::set("plugins.Decor.enabled", true);
    rig.load(
        plugin,
        &[
            r#"
            let modal;
            equicord.gateway.on("test:try", data => modal.onAction("try:" + data.hash));
            ((equicord, fetch) => {
            "#,
            code,
            r#"
            })({...equicord,
                native: {...equicord.native, setMemberDecorations() {}, openExternal() {}},
                stores: {...equicord.stores, me: () => ({id:"42",username:"Test",avatar:"face"})},
                dataStore: {...equicord.dataStore, get: async () => ({state:{tokens:{"42":"fixture"}}})},
                ui: {...equicord.ui, modals: {...equicord.ui.modals, open(options) {
                    modal = options;
                    return {update: data => equicord.storage.set("preview", data.body)};
                }}}
            }, async (url, options) => {
                if (options?.method && options.method !== "GET") equicord.storage.set("write", true);
                return {ok:true, json:async () => {
                    if (url.endsWith("/config")) return {CDN_URL:"https://example.org/assets/"};
                    if (url.endsWith("/presets")) return [{id:"1",name:"Nature",decorations:[
                        {hash:"leaves",animated:true,reviewed:true}, {hash:"pending",reviewed:false}
                    ]}];
                    return url.endsWith("/decorations") ? [] : null;
                }};
            });
            "#,
        ]
        .concat(),
    );
    rig.pump();
    rig.ui_action(plugin, "changeDecoration", "change", None);
    rig.pump();
    for hash in ["leaves", "pending", "none"] {
        rig.after("test:try", &json!({"hash":hash}).to_string());
        rig.pump();
        let data = rig.storage(plugin);
        let frame = &data["preview"]["children"][1]["children"][0]["children"];
        assert_eq!(frame.as_array().unwrap().len(), 1);
        assert_eq!(frame[0]["type"], "avatar");
        assert_eq!(
            frame[0]["src"],
            "https://cdn.discordapp.com/avatars/42/face.png?size=256"
        );
        if hash == "none" {
            assert!(frame[0]["decorationSrc"].is_null());
        } else {
            assert_eq!(frame[0]["decorationSrc"], "https://example.org/assets/a_leaves.png");
        }
        assert!(data["write"].is_null());
    }
}

#[test]
fn declutter_updates_boost_and_account_rows_independently() {
    let mut rig = Rig::new();
    let badges = "plugins.Declutter.removeAccountPopoutBadges";
    let orbs = "plugins.Declutter.removeAccountPopoutOrbs";
    let boost = "plugins.Declutter.removeServerBoostInfo";
    let css = || {
        crate::api::styles::list_styles()
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["owner"] == "Declutter")
            .filter_map(|s| s["css"].as_str())
            .collect::<String>()
    };
    settings_model::set(badges, true);
    settings_model::set(orbs, false);
    settings_model::set(boost, true);
    rig.builtin("Declutter");
    let first = css();
    for selector in [
        "#boost-goal-row",
        "#account-badges-list-item",
        "#acct-badges-item",
        "#acct-badges-row",
    ] {
        assert!(first.contains(selector), "{selector}");
    }
    assert!(!first.contains("#account-inventory-menu") && !first.contains("#acct-orbs-row"));
    settings_model::set(orbs, true);
    rig.engine.handle(Task::Setting(orbs.to_owned()));
    assert!(css().contains("#account-inventory-menu"));
    for key in [badges, boost] {
        settings_model::set(key, false);
        rig.engine.handle(Task::Setting(key.to_owned()));
    }
    let second = css();
    for selector in ["#account-orbs-list-item", "#acct-orbs-item", "#acct-orbs-row"] {
        assert!(second.contains(selector), "{selector}");
    }
    assert!(!second.contains("#boost-goal-row") && !second.contains("#acct-badges-row"));
    assert!(!second.contains("#account-inventory-menu"));
    rig.disable("Declutter");
    assert!(css().is_empty());
    for key in [badges, orbs, boost] {
        settings_model::remove(key);
    }
}

#[test]
fn equi_tweaks_hides_activity_tag_prompts_and_favorites_suggestions_independently() {
    let mut rig = Rig::new();
    let activity = "plugins.EquiTweaks.removeActivitySection";
    let tag = "plugins.EquiTweaks.disableAdoptTagPrompt";
    let suggestions = "plugins.EquiTweaks.removeChannelSuggestions";
    let css = || {
        crate::api::styles::list_styles()
            .as_array()
            .unwrap()
            .iter()
            .filter(|style| style["owner"] == "EquiTweaks")
            .filter_map(|style| style["css"].as_str())
            .collect::<String>()
    };
    settings_model::set(activity, true);
    settings_model::set(tag, true);
    settings_model::set(suggestions, false);
    rig.builtin("EquiTweaks");
    let first = css();
    assert!(first.contains("#member-activity-section"));
    assert!(first.contains("#guild-tag-available-coachmark-card"));
    assert!(!first.contains("updated-coachmark") && !first.contains("favorites-suggestions"));
    for (key, enabled) in [(tag, false), (activity, false), (suggestions, true)] {
        settings_model::set(key, enabled);
        rig.engine.handle(Task::Setting(key.to_owned()));
    }
    assert_eq!(css(), "#favorites-suggestions { display: none; }");
    rig.disable("EquiTweaks");
    assert!(css().is_empty());
    for key in [activity, tag, suggestions] {
        settings_model::remove(key);
    }
}

#[test]
fn batch12_questify_randomvoice_equitweaks_irc_affinity_and_declutter_plugins() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    let _ = crate::api::gateway::drain_queued_sends();
    let rest_log = rig.record_rest();

    crate::api::state::ingest(
        "READY",
        &json!({
            "user": { "id": "100", "username": "me" },
            "guilds": [{
                "id": "g1",
                "name": "Lab",
                "owner_id": "100",
                "channels": [
                    { "id": "c1", "guild_id": "g1", "name": "general", "type": 0 },
                    { "id": "vc1", "guild_id": "g1", "name": "Voice 1", "type": 2, "user_limit": 5 }
                ],
                "voice_states": [{ "user_id": "400", "channel_id": "vc1" }]
            }]
        })
        .to_string(),
    );

    settings_model::set("plugins.EquiTweaks.noBulletPoints", true);
    settings_model::put("plugins.RandomVoice.UserAmount", json!(0));
    settings_model::put("plugins.RandomVoice.vcLimit", json!(4));
    for p in [
        "GitHubRepos",
        "IrcColors",
        "LoadingQuotes",
        "NoUnblockToJump",
        "NotificationVolume",
        "NotificationTitle",
        "SecretRingToneEnabler",
        "ImplicitRelationships",
        "IdleAutoRestart",
        "ImageFilename",
        "ImageZoom",
        "PictureInPicture",
        "EquicordHelper",
        "EquiTweaks",
        "HideChatButtons",
        "GreetStickerPicker",
        "Questify",
        "RandomVoice",
        "MessageClickActions",
        "Declutter",
    ] {
        rig.builtin(p);
    }
    rig.pump();

    for (plugin, key) in [
        ("Questify", "settingsSearch"),
        ("Questify", "questFeatures"),
        ("RandomVoice", "keybind"),
        ("MessageClickActions", "reactEmoji"),
        ("Declutter", "userProfileHeader"),
        ("Declutter", "accessibilityNotice"),
    ] {
        assert_valid_ui_node(&rig.render_ui(plugin, key).unwrap(), &format!("{plugin}.{key}"));
    }

    // EquiTweaks noBulletPoints escapes leading markdown list dashes
    assert_eq!(rig.send("- item one"), "\\- item one");

    assert!(crate::api::gateway::has_after("equicord:wheel"));

    rig.click("user_area", "RandomVoice", "random-voice", json!({}));
    rig.click("server_list", "Questify", "questify-button", json!({}));

    // RandomVoice should queue op 4 joining vc1; Questify should query GET /quests/@me
    let sent = crate::api::gateway::drain_queued_sends();
    assert!(
        sent.iter().any(|s| {
            let v: Value = serde_json::from_str(s).unwrap();
            v["op"] == 4 && v["d"]["channel_id"] == "vc1"
        }),
        "RandomVoice should queue op 4 for vc1"
    );
    let calls = rest_log.lock().unwrap();
    assert!(
        calls.iter().any(|r| r["method"] == "GET" && r["path"] == "/quests/@me"),
        "{calls:?}"
    );

    settings_model::set("plugins.EquiTweaks.noBulletPoints", false);
    crate::api::state::reset();
}

#[test]
fn full_vc_pfp_registers_native_tile_styles() {
    let mut rig = Rig::new();
    rig.builtin("FullVCPFP");
    let styles = crate::api::styles::list_styles();
    let style = styles
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["owner"] == "FullVCPFP")
        .unwrap();
    let css = style["css"].as_str().unwrap();
    assert!(css.contains("#call-tile-avatar-*") && css.contains("#tile-avatar-leaf::image"));
    let issues = crate::components::gpui::surface_css::diagnostics(css);
    assert!(issues.is_empty(), "{issues:?}");
    rig.disable("FullVCPFP");
    assert!(!crate::api::styles::list_styles().to_string().contains("full-vc-pfp"));
}

#[test]
fn batch13_dev_banner_quickswitcher_home_typing_and_client_tweaks() {
    plugins::natives::register_os();
    let mut rig = Rig::new();
    crate::api::state::reset();
    plugins::natives::register("getDebugInfo", |_| {
        Ok(json!({
            "clientVersion":"2.0.123456", "buildChannel":"stable", "buildId":"abc12345-6789",
            "equicordVersion":"1.2.3", "gitHash":"0123456789"
        }))
    });

    crate::api::state::ingest(
        "READY",
        &json!({
            "user": { "id": "100", "username": "me" },
            "private_channels": [
                { "id": "dm1", "type": 1, "recipients": [{ "id": "200", "username": "alice" }] }
            ],
            "guilds": [{
                "id": "g1",
                "name": "Lab",
                "channels": [
                    { "id": "c1", "guild_id": "g1", "name": "general", "type": 0 }
                ]
            }]
        })
        .to_string(),
    );

    for p in [
        "AltKrispSwitch",
        "AlwaysExpandProfiles",
        "BetterGifPicker",
        "BetterUploadButton",
        "BlockKrisp",
        "BypassPinPrompt",
        "CleanerChannelGroups",
        "ColorSighted",
        "DirectFileDownload",
        "DiscordDevBanner",
        "DontRoundMyTimestamps",
        "F8Break",
        "FixCodeblockGap",
        "FixSpotifyEmbeds",
        "FrequentQuickSwitcher",
        "FullVCPFP",
        "GifPaste",
        "HomeTyping",
        "MutedServersActivityBadge",
        "NeverPausePreviews",
        "NoDevtoolsWarning",
        "NoF1",
    ] {
        rig.builtin(p);
    }
    rig.pump();

    // DiscordDevBanner UiNode
    let dev_ui = rig
        .render_ui("DiscordDevBanner", "format")
        .expect("DiscordDevBanner.format");
    assert_valid_ui_node(&dev_ui, "DiscordDevBanner.format");
    let banner = || crate::plugin_api::user_area::dev_banner_text().unwrap_or_default();
    assert_eq!(banner(), "{equicordIcon} Equicord 1.2.3 (012345678)");
    assert!(
        !crate::plugin_api::extensions::all_entries()
            .into_iter()
            .any(|entry| entry.owner == "DiscordDevBanner")
    );
    rig.ui_action(
        "DiscordDevBanner",
        "format",
        "set-format",
        Some("{buildChannel} {buildNumber} ({buildHash}){newline}{clientName} {clientVersion}"),
    );
    assert_eq!(banner(), "Stable 123456 (abc12345)\nDiscord Phoenix v2.0.123456");
    rig.disable("DiscordDevBanner");
    assert_eq!(crate::plugin_api::user_area::dev_banner_text(), None);
    plugins::natives::register("getDebugInfo", plugins::natives::get_debug_info);

    crate::api::state::reset();
}

#[test]
fn better_search_extracts_typed_filters_and_keeps_literal_search_text() {
    let mut rig = Rig::new();
    rig.builtin("BetterSearch");
    let content = concat!(
        "find \"slop:5\" slop:101 commandId:12 includeNsfw: FALSE ",
        "repliedToMessageId:111111111111111111 repliedToUserId:222222222222222222 ",
        "mentionsRoleId:333333333333333333 mentionEveryone:true embedType:image ",
        "embedProvider:Example commandId:444444444444444444 commandName:play slop:100"
    );
    let event = "equicord:search-filters";
    let Some(Verdict::Replace(out)) = rig.before(event, &json!({ "content": content }).to_string()) else {
        panic!("missing search filters");
    };
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["content"], r#"find "slop:5" slop:101 commandId:12"#);
    assert_eq!(
        parsed["filters"],
        json!([
            ["include_nsfw", "false"],
            ["replied_to_message_id", "111111111111111111"],
            ["replied_to_user_id", "222222222222222222"],
            ["mentions_role_id", "333333333333333333"],
            ["mention_everyone", "true"],
            ["embed_type", "image"],
            ["embed_provider", "Example"],
            ["command_id", "444444444444444444"],
            ["command_name", "play"],
            ["slop", "100"]
        ])
    );
    for text in [
        "ordinary search",
        "includeNsfw:maybe",
        "slop:-1",
        "from:abc",
        "\"commandName:play\"",
    ] {
        assert!(!matches!(
            rig.before(event, &json!({ "content": text }).to_string()),
            Some(Verdict::Replace(_))
        ));
    }
}

#[test]
fn batch14_search_fix_toggle_video_theme_library_equissant_and_client_tweaks() {
    let mut rig = Rig::new();
    played();

    crate::api::state::reset();
    let _ = crate::api::gateway::drain_queued_sends();

    crate::api::state::ingest(
        "READY",
        &json!({
            "user": { "id": "100", "username": "me" },
            "guilds": [{
                "id": "g1",
                "name": "Lab",
                "channels": [
                    { "id": "c1", "guild_id": "g1", "name": "general", "type": 0 },
                    { "id": "vc1", "guild_id": "g1", "name": "Voice 1", "type": 2 }
                ]
            }]
        })
        .to_string(),
    );

    for p in [
        #[cfg(target_os = "linux")]
        "NoMiddleClickPaste",
        "NoMosaic",
        "NoOnboardingDelay",
        "NoRoleHeaders",
        "NoRPC",
        "NoSystemBadge",
        "NoTypingAnimation",
        "PlainFolderIcon",
        "ReactErrorDecoder",
        "SearchFix",
        "StartupTimings",
        "StickerPaste",
        "StreamingCodecDisabler",
        "ThemeAttributes",
        "ThemeLibrary",
        "Title",
        "ToggleVideoBind",
        "UnlimitedAccounts",
        "UnlockedAvatarZoom",
        "Equissant",
        "IconViewer",
        "SekaiStickers",
    ] {
        rig.builtin(p);
    }
    rig.pump();

    // ThemeLibrary UiNode validation
    let tl_ui = rig.render_ui("ThemeLibrary", "buttons").expect("ThemeLibrary.buttons");
    assert_valid_ui_node(&tl_ui, "ThemeLibrary.buttons");

    let middle_up = json!({ "button": 1, "buttons": 0, "clientX": 10.0, "clientY": 20.0, "detail": 1 }).to_string();
    assert_eq!(
        BUILTIN.iter().any(|(file, _)| *file == "noMiddleClickPaste.js"),
        cfg!(target_os = "linux")
    );
    assert_eq!(
        matches!(rig.before("equicord:mouseup", &middle_up), Some(Verdict::Drop)),
        cfg!(target_os = "linux")
    );
    let left_up = json!({ "button": 0, "buttons": 0, "clientX": 10.0, "clientY": 20.0, "detail": 1 }).to_string();
    assert!(!matches!(rig.before("equicord:mouseup", &left_up), Some(Verdict::Drop)));

    for (order, expected) in [("asc", "desc"), ("desc", "asc")] {
        let page = json!({"offset":5001,"sort_order":order});
        let Some(Verdict::Replace(out)) = rig.before("equicord:search-page", &page.to_string()) else {
            panic!("missing search page");
        };
        assert_eq!(
            serde_json::from_str::<Value>(&out).unwrap(),
            json!({"offset":0,"sort_order":expected})
        );
    }
    assert!(!matches!(
        rig.before("equicord:search-page", r#"{"offset":5000}"#),
        Some(Verdict::Replace(_))
    ));
    let bad_search =
        json!({ "method": "GET", "url": "/guilds/g1/messages/search?offset=5500", "body": null }).to_string();
    assert!(matches!(
        rig.before("equicord:rest-before", &bad_search),
        Some(Verdict::Drop)
    ));
    let ok_search =
        json!({ "method": "GET", "url": "/guilds/g1/messages/search?offset=100", "body": null }).to_string();
    assert!(matches!(
        rig.before("equicord:rest-before", &ok_search),
        Some(Verdict::Replace(_))
    ));

    crate::api::state::reset();
}

#[test]
fn better_youtube_embeds_updates_history_and_keeps_each_description() {
    let mut rig = Rig::new();
    settings_model::set("plugins.BetterYouTubeEmbeds.youtubeDescription", true);
    rig.builtin("BetterYouTubeEmbeds");
    crate::api::state::ingest("MESSAGE_CREATE", &json!({
        "id": "92", "channel_id": "91", "embeds": [{"type":"video","video":{"url":"https://youtube.com/embed/123456789ab?start=8"}}]
    }).to_string());
    let entries = crate::plugin_api::extensions::visible_for_slot("message_accessory");
    crate::plugin_api::message_accessories::resolve(91, 92, entries, || None);
    rig.pump();
    let node = rig.message_accessory(
        "BetterYouTubeEmbeds",
        91,
        93,
        json!({"embeds": [
            {"type":"video","description":"Short"},
            {"type":"video","rawDescription":"Long enough to need a separate button"},
            {"type":"image","description":"Not a video"}
        ]}),
    );
    assert_eq!(node["children"].as_array().unwrap().len(), 2);
    assert_eq!(node["children"][0]["text"], "Short");
    assert_eq!(node["children"][1]["action"], "91:93:1");
    assert_eq!(
        crate::api::state::query("message", "91", "92")["embeds"][0]["video"]["url"],
        "https://www.youtube-nocookie.com/embed/123456789ab?start=8"
    );
}

#[test]
fn call_timer_tracks_the_active_voice_session() {
    let mut rig = Rig::new();
    use crate::api::state;
    state::reset();
    state::ingest("READY", r#"{"user":{"id":"10","username":"me"}}"#);
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 3665;
    state::ingest(
        "VOICE_STATE_UPDATE",
        &json!({"user_id":"10","guild_id":"1","channel_id":"20","connected_at":since,"member":{"roles":["33"]}})
            .to_string(),
    );
    state::ingest(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"10","guild_id":"1","channel_id":"20","self_mute":true}"#,
    );
    assert_eq!(state::query("voiceState", "10", "")["member"]["roles"], json!(["33"]));
    rig.builtin("CallTimer");
    let timer = || {
        crate::plugin_api::extensions::all_entries()
            .into_iter()
            .find(|e| e.owner == "CallTimer" && e.slot == "user_area")
            .map(|e| e.meta["node"]["text"].clone())
    };
    assert!(timer().unwrap().as_str().unwrap().starts_with("01:01:"));
    rig.after("READY", r#"{"user":{"id":"10"}}"#);
    rig.after(
        "CALL_CREATE",
        &json!({"channel_id":"21","voice_states":[{"user_id":"10","connected_at":since*1000}]}).to_string(),
    );
    assert!(timer().unwrap().as_str().unwrap().starts_with("01:01:"));
    rig.after("CALL_DELETE", r#"{"channel_id":"22"}"#);
    assert!(timer().is_some());
    rig.after("CALL_DELETE", r#"{"channel_id":"21"}"#);
    assert!(timer().is_none());
    rig.after("VOICE_STATE_UPDATE", r#"{"user_id":"11","channel_id":"20"}"#);
    assert!(timer().is_none());
    rig.after("VOICE_STATE_UPDATE", r#"{"user_id":"10","channel_id":"20"}"#);
    assert!(timer().is_some_and(|text| text.is_string()));
    rig.after("VOICE_STATE_UPDATE", r#"{"user_id":"10","channel_id":null}"#);
    assert!(timer().is_none());
    state::reset();
}

#[test]
fn better_settings_groups_native_rows_and_keeps_other_actions() {
    let mut rig = Rig::new();
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name BetterSettings\n"))
        .unwrap();
    settings_model::set("plugins.BetterSettings.enabled", true);
    rig.load("BetterSettings",&["((equicord)=>{\n",code,r#"
    })({...equicord,
        PluginManager:{...equicord.PluginManager,plugins:{MusicControls:{started:true},HiddenAPI:{started:true},Inactive:{started:false}}},
        styles:{...equicord.styles,listThemes:()=>["source.theme.css","Night.theme.css","notes.txt"]}
    });"#].concat());
    let menu = json!({
        "navId": "user-settings-cog",
        "navIds": ["user-settings-cog"],
        "children": [
            [{"native": 0, "label": "Appearance"}, {"native": 1, "label": "Log Out"}],
            [{"native": 2, "label": "Profiles"}, {"native": 3, "label": "Voice & Video"}],
            [{"owner": "Other", "label": "Profiles", "id": "other"}, {"native": 4, "label": "Unknown"}]
        ]
    });
    let Some(Verdict::Replace(data)) = rig.before("equicord:context-menu-patch", &menu.to_string()) else {
        panic!("missing settings menu");
    };
    let rows = &menu["children"];
    let result: Value = serde_json::from_str(&data).unwrap();
    let shortcuts = &result["children"][3];
    assert_eq!(shortcuts[0]["children"].as_array().unwrap().len(), 1);
    assert_eq!(shortcuts[0]["children"][0]["label"], "MusicControls");
    let themes = shortcuts.as_array().unwrap().last().unwrap();
    assert_eq!(themes["id"], "better-settings-themes");
    assert_eq!(themes["children"].as_array().unwrap().len(), 2);
    assert_eq!(themes["children"][1]["label"], "Night");
    let quick = &themes["children"][0];
    assert_eq!(quick["id"], "quick-css");
    let before = settings_model::get("useQuickCss");
    assert_eq!(quick["checked"], before);
    rig.click(
        "context_menu",
        "BetterSettings",
        "quick-css",
        json!({"target":"user-settings-cog"}),
    );
    assert_eq!(settings_model::get("useQuickCss"), !before);
    settings_model::set("useQuickCss", before);
    assert_eq!(
        result["children"],
        json!([[rows[1][0]], [rows[0][0], rows[1][1]], rows[2], shortcuts, [rows[0][1]]])
    );
    let key = "plugins.BetterSettings.organizeMenu";
    settings_model::put(key, json!(false));
    rig.engine.handle(Task::Setting(key.to_owned()));
    if let Some(Verdict::Replace(data)) = rig.before("equicord:context-menu-patch", &menu.to_string()) {
        assert_eq!(&serde_json::from_str::<Value>(&data).unwrap()["children"], rows);
    }
}

#[test]
fn limitless_screenshare_validates_and_sorts_presets() {
    let mut rig = Rig::new();
    let plugin = "LimitlessScreenshare";
    rig.builtin(plugin);
    for (component, invalid, valid, label) in [
        ("resolutionComponent", "2", "900", "900p"),
        ("fpsComponent", "0", "45", "45fps"),
    ] {
        let initial = rig.render_ui(plugin, component).unwrap();
        for value in [invalid, "-5", "1.5", "9007199254740993", valid] {
            rig.ui_action(plugin, component, "input", Some(value));
            let ui = rig.render_ui(plugin, component).unwrap();
            assert_eq!(
                ui["children"].as_array().unwrap().last().unwrap()["children"][1]["disabled"],
                value != valid
            );
            rig.ui_action(plugin, component, "add", None);
        }
        let added = rig.render_ui(plugin, component).unwrap();
        assert_eq!(added["children"][2]["children"][0]["text"], label);
        rig.ui_action(plugin, component, "del:0", None);
        assert_eq!(rig.render_ui(plugin, component).unwrap(), added);
        for _ in 0..2 {
            rig.ui_action(plugin, component, &format!("del:{valid}"), None);
        }
        assert_eq!(rig.render_ui(plugin, component).unwrap(), initial);
    }
}

#[test]
fn clips_enhancements_matches_the_last_word_without_the_video_extension() {
    let mut rig = Rig::new();
    let plugin = "ClipsEnhancements";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name ClipsEnhancements\n"))
        .unwrap();
    settings_model::set("plugins.ClipsEnhancements.enabled", true);
    rig.load(
        plugin,
        &[
            "((equicord)=>{\n",
            code,
            r#"
        })({...equicord, stores:{...equicord.stores,me:()=>({id:"10"}),presence:()=>({activities:[
            {name:"Other Game",type:0,application_id:"11"},
            {name:"Space Quest",type:0,application_id:"22"}
        ]})}});
    "#,
        ]
        .concat(),
    );
    let request = json!({"method":"POST","url":"/channels/1/attachments","body":{"files":[
        {"is_clip":true,"filename":"Replay Quest.MP4","title":" "},
        {"is_clip":true,"filename":"Replay Quest.m4v","application_id":"33"},
        {"filename":"Replay Quest.mp4"},
        {"is_clip":true,"title":"Unrelated","filename":"Replay Quest.mp4"}
    ]}});
    let Some(Verdict::Replace(out)) = rig.before("equicord:rest-before", &request.to_string()) else {
        panic!("missing clip game");
    };
    let files = &serde_json::from_str::<Value>(&out).unwrap()["body"]["files"];
    assert_eq!(files[0]["application_id"], "22");
    assert_eq!(files[1]["application_id"], "33");
    assert!(files[2]["application_id"].is_null());
    assert!(files[3]["application_id"].is_null());
    rig.disable(plugin);
}

#[test]
fn clip_upload_imports_unique_participants_and_preserves_manual_ids() {
    let mut rig = Rig::new();
    let plugin = "ClipUpload";
    settings_model::set("plugins.ClipUpload.enabled", true);
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name ClipUpload\n"))
        .unwrap();
    rig.load(plugin, &["((equicord)=>{\n", code, r#"
    })((store=>({...equicord,
        stores:{...equicord.stores,activeChannelId:()=>"44",me:()=>({id:"10"}),channel:()=>({type:1})},
        files:{...equicord.files,pickFiles:async()=>{
            const footer = "75756964a1c8529933464db888f083f57a75a5ef".match(/../g).map(x=>parseInt(x,16));
            const data = new TextEncoder().encode(JSON.stringify([{applicationName:"Game",applicationId:"11111111111111111",
                users:["22222222222222222",{id:"33333333333333333"},"22222222222222222",null,"bad"]}]));
            return [{name:"test.mp4",bytes:new Uint8Array([1,...footer,...data])}];
        }},
        ui:{...equicord.ui,modals:{...equicord.ui.modals,open(options){
            let count = 0;
            Promise.resolve().then(async()=>{
                await options.onAction("Application ID","44444444444444444");
                await options.onAction("metadata");
                await options.onAction("Participant IDs","55555555555555555");
                await options.onAction("metadata");
            });
            return {update:({body})=>store.set("fields"+count++,
                Object.fromEntries(body.children.filter(x=>x.type==="input").map(x=>[x.id,x.value])))};
        }}}
    }))(equicord.storage));
    "#].concat());
    rig.before(
        "equicord:context-menu-patch",
        r#"{"navId":"channel-attach","navIds":["channel-attach"],"channelId":"44","children":[]}"#,
    );
    rig.click(
        "context_menu",
        plugin,
        "upload-clip",
        json!({"target":"channel-attach","channelId":"44"}),
    );
    rig.pump();
    let data = rig.storage(plugin);
    assert_eq!(data["fields0"]["Title"], "Game", "{data}");
    assert_eq!(data["fields0"]["Application ID"], "44444444444444444");
    assert_eq!(
        data["fields0"]["Participant IDs"],
        "22222222222222222, 33333333333333333"
    );
    assert_eq!(data["fields1"]["Participant IDs"], "55555555555555555");
    rig.disable(plugin);
}

#[test]
fn batch15_animalese_client_theme_font_loader_keyboard_sounds_and_media_plugins() {
    let mut rig = Rig::new();
    played();

    crate::api::state::reset();

    for p in [
        "Animalese",
        "AutoZipper",
        "BetterAudioPlayer",
        "BetterSettings",
        "BetterYouTubeEmbeds",
        "ClientTheme",
        "ClipsEnhancements",
        "ClipUpload",
        "ConsoleJanitor",
        "ConsoleShortcuts",
        "CrashHandler",
        "CursorBuddy",
        "DragFavoriteEmotes",
        "FontLoader",
        "GifProviderSwitcher",
        "KeyboardNavigation",
        "KeyboardSounds",
        "LimitlessScreenshare",
        "LoginWithQR",
        "MediaPlaybackSpeed",
        "MicLoopbackTester",
    ] {
        rig.builtin(p);
    }
    rig.pump();

    for (plugin, key) in [
        ("ClientTheme", "color"),
        ("ClientTheme", "resetColor"),
        ("ConsoleJanitor", "allowLevel"),
        ("CursorBuddy", "onekoSection"),
        ("CursorBuddy", "onekoColorSettings"),
        ("CursorBuddy", "fathorseSection"),
        ("FontLoader", "fontSearch"),
        ("GifProviderSwitcher", "provider"),
        ("KeyboardNavigation", "hotkey"),
        ("LimitlessScreenshare", "fpsComponent"),
        ("LimitlessScreenshare", "resolutionComponent"),
        ("LoginWithQR", "scanQr"),
    ] {
        assert_valid_ui_node(&rig.render_ui(plugin, key).unwrap(), &format!("{plugin}.{key}"));
    }

    // ClientTheme + FontLoader style registration (picking a search result applies the font)
    rig.ui_action("FontLoader", "fontSearch", "select-font:Inter", None);
    let styles_list = crate::api::styles::list_styles();
    let arr = styles_list.as_array().unwrap();
    assert!(
        arr.iter().any(|s| s["owner"] == "ClientTheme"),
        "ClientTheme should register style"
    );
    assert!(
        arr.iter().any(|s| s["owner"] == "FontLoader"),
        "FontLoader should register style"
    );
    rig.ui_action("FontLoader", "fontSearch", "clear-font", None);

    // MicLoopbackTester user area
    assert!(
        crate::plugin_api::extensions::list(Some("user_area"), None)
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["owner"] == "MicLoopbackTester")
    );

    // Animalese plays wav on incoming message in the active channel; KeyboardSounds plays click on a key going down
    let _ = rig.before(
        "equicord:rest-before",
        r#"{"method":"GET","url":"/channels/c1/messages?limit=50","body":null}"#,
    );
    rig.after(
        "MESSAGE_CREATE",
        r#"{"id":"m0","channel_id":"other","author":{"id":"200","bot":false},"content":"ignored"}"#,
    );
    crate::plugin_api::audio_player::take_ops();
    rig.after(
        "MESSAGE_CREATE",
        r#"{"id":"m1","channel_id":"c1","author":{"id":"200","bot":false},"content":"abcdefghi?"}"#,
    );
    assert_eq!(rig.send("typing test"), "typing test");
    rig.after(
        "equicord:keydown",
        r#"{"key":"a","keyChar":"a","ctrl":false,"alt":false,"shift":false,"meta":false,"repeat":false}"#,
    );
    let ops = crate::plugin_api::audio_player::take_ops();
    let mixes: Vec<_> = ops
        .iter()
        .filter_map(|(owner, _, op)| match op {
            crate::plugin_api::audio_player::Op::Load(sound) if owner == "Animalese" => Some(sound),
            _ => None,
        })
        .collect();
    assert_eq!(mixes.len(), 1);
    let mix: serde_json::Value = serde_json::from_str(mixes[0].audio.strip_prefix("pcm:").unwrap()).unwrap();
    assert_eq!(mix["duration"], 1);
    assert_eq!(mix["clips"].as_array().unwrap().len(), 10);
    assert_eq!(mix["clips"][1]["offset"], 0.09);
    assert!((2.8..2.95).contains(&mix["clips"][0]["pitch"].as_f64().unwrap()));
    assert!((2.95..3.10).contains(&mix["clips"][9]["pitch"].as_f64().unwrap()));
    assert!(mix["clips"][9]["audio"].as_str().unwrap().ends_with("/sound30.wav"));
    assert!(
        ops.iter()
            .any(|(owner, _, op)| owner == "KeyboardSounds" && *op == crate::plugin_api::audio_player::Op::Restart),
        "{ops:?}"
    );

    crate::api::state::reset();
}

#[test]
fn better_backreading_selects_the_opening_mode_and_limits_only_history_requests() {
    let mut rig = Rig::new();
    let plugin = "BetterBackreading";
    settings_model::set("plugins.BetterBackreading.addChatbarButton", true);
    settings_model::set("plugins.BetterBackreading.useDiscordMessageCount", false);
    settings_model::put("plugins.BetterBackreading.messageCount", json!("65"));
    rig.builtin(plugin);
    let id = "better-backreading";
    rig.click("chat_button", plugin, id, json!({}));
    let button = crate::plugin_api::extensions::visible_for_slot("chat_button")
        .into_iter()
        .find(|entry| entry.owner == plugin)
        .unwrap();
    assert_eq!(button.meta["menu"].as_array().unwrap().len(), 5);
    rig.after(
        "equicord:extension-menu",
        &json!({"slot":"chat_button","owner":plugin,"id":id,"item":"bottom"}).to_string(),
    );
    assert_eq!(
        settings_model::value("plugins.BetterBackreading.channelOpenScrollMode"),
        Some(json!("bottom"))
    );
    for (method, url, expected) in [
        (
            "GET",
            "/channels/100/messages?before=20&limit=50&after=1",
            "/channels/100/messages?before=20&limit=65&after=1",
        ),
        (
            "GET",
            "/channels/100/messages?limit=30",
            "/channels/100/messages?limit=65",
        ),
        (
            "POST",
            "/channels/100/messages?limit=50",
            "/channels/100/messages?limit=50",
        ),
        (
            "GET",
            "/channels/100/messages/23/reactions/a?limit=50",
            "/channels/100/messages/23/reactions/a?limit=50",
        ),
    ] {
        let payload = json!({"method":method,"url":url,"body":null});
        let actual = match rig.before("equicord:rest-before", &payload.to_string()) {
            Some(Verdict::Replace(text)) => serde_json::from_str(&text).unwrap(),
            Some(Verdict::Drop) => panic!("cancelled request"),
            _ => payload,
        };
        assert_eq!(actual["url"], expected);
    }
    rig.disable(plugin);
    for key in [
        "addChatbarButton",
        "useDiscordMessageCount",
        "messageCount",
        "channelOpenScrollMode",
    ] {
        settings_model::remove(&format!("plugins.BetterBackreading.{key}"));
    }
}

#[test]
fn batch16_mle_dragify_xsoverlay_music_controls_and_final_desktop_parity() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    let _rest = rig.record_rest();

    crate::api::state::ingest(
        "READY",
        &json!({
            "user": { "id": "100", "username": "me" },
            "private_channels": [
                { "id": "dm1", "type": 1, "recipients": [{ "id": "200", "username": "alice" }] }
            ],
            "guilds": [{
                "id": "g1",
                "name": "Lab",
                "channels": [
                    { "id": "c1", "guild_id": "g1", "name": "general", "type": 0 }
                ]
            }]
        })
        .to_string(),
    );

    for p in [
        "BetterBackreading",
        "BetterImageEditor",
        "CollapsibleUI",
        "CustomSounds",
        "Dragify",
        "GifMaker",
        "MessageLoggerEnhanced",
        "MiddleClickTweaks",
        "MoreStickers",
        "MusicControls",
        "OrbolayBridge",
        "QuickThemeSwitcher",
        "RemixRevived",
        "ShikiCodeblocks",
        "SidebarChat",
        "Snowfall",
        "SongSpotlight",
        "VCPanelSettings",
        "VoiceMessages",
        "VoiceMessageTranscriber",
        "XSOverlay",
    ] {
        rig.builtin(p);
    }
    rig.pump();

    for (plugin, key) in [
        ("BetterBackreading", "clearSavedHistory"),
        ("BetterImageEditor", "forgetFraming"),
        ("BetterImageEditor", "transfer"),
        ("BetterImageEditor", "clearLibrary"),
        ("CustomSounds", "overrides"),
        ("MessageLoggerEnhanced", "imageCacheDir"),
        ("MessageLoggerEnhanced", "logsDir"),
        ("MessageLoggerEnhanced", "importLogs"),
        ("MessageLoggerEnhanced", "exportLogs"),
        ("MessageLoggerEnhanced", "openLogs"),
        ("MessageLoggerEnhanced", "openImageCacheFolder"),
        ("MessageLoggerEnhanced", "clearLogs"),
        ("MoreStickers", "packs"),
        ("MusicControls", "purgeLyricsCache"),
        ("MusicControls", "spotifySectionTitle"),
        ("MusicControls", "tdalSectionTitle"),
        ("MusicControls", "installTidalWithWS"),
        ("OrbolayBridge", "openConfig"),
        ("SongSpotlight", "manager"),
        ("VCPanelSettings", "title1"),
        ("VCPanelSettings", "title2"),
        ("VCPanelSettings", "title3"),
        ("VoiceMessageTranscriber", "deleteModalFiles"),
    ] {
        assert_valid_ui_node(&rig.render_ui(plugin, key).unwrap(), &format!("{plugin}.{key}"));
    }

    // Enable optional BetterBackreading chatbar button before verifying slot registrations
    settings_model::set("plugins.BetterBackreading.addChatbarButton", true);
    rig.disable("BetterBackreading");
    rig.builtin("BetterBackreading");

    // Verify UI extension slots across Batch 16
    for (slot, owner) in [
        ("chat_button", "BetterBackreading"),
        ("header_bar", "CollapsibleUI"),
        ("header_bar", "SidebarChat"),
        ("context_menu", "VoiceMessages"),
    ] {
        assert!(
            crate::plugin_api::extensions::list(Some(slot), None)
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["owner"] == owner),
            "{owner} should register {slot}"
        );
    }
    settings_model::set("plugins.BetterBackreading.addChatbarButton", false);

    // MessageLoggerEnhanced logs edited + deleted messages
    crate::plugin_api::notifications::clear_log();
    rig.after(
        "MESSAGE_CREATE",
        r#"{"id":"m1","channel_id":"dm1","author":{"id":"200","username":"alice","bot":false},"content":"before","embeds":[{"thumbnail":{}}]}"#,
    );
    rig.after(
        "MESSAGE_UPDATE",
        r#"{"id":"m1","channel_id":"dm1","content":"-# note (edited)\nafter"}"#,
    );
    rig.after(
        "MESSAGE_UPDATE",
        r#"{"id":"m1","channel_id":"dm1","embeds":[{"video":{}}]}"#,
    );
    rig.after("MESSAGE_DELETE", r#"{"id":"m1","channel_id":"dm1"}"#);
    rig.after("CALL_UPDATE", r#"{"channel_id":"dm1","ringing":["100"]}"#);

    let mle_logs = rig.storage("MessageLoggerEnhanced")["loggedMessages"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(mle_logs.len(), 2, "expected edit + delete entries: {mle_logs:?}");
    assert_eq!(mle_logs[0]["kind"], "edited");
    assert_eq!(mle_logs[0]["hasEmbedImage"], true);
    assert_eq!(mle_logs[1]["hasEmbedVideo"], true);
    assert!(mle_logs[1]["hasEmbedImage"].is_null());
    assert_eq!(mle_logs[0]["content"], "before -> -# note (edited)\nafter");
    assert_eq!(mle_logs[1]["content"], "-# note (edited)\nafter");
    assert_eq!(mle_logs[1]["kind"], "deleted");
    let remove = r#"{"owner":"MessageLogger","target":"message","id":"ml-remove-history","messageId":"m1"}"#;
    rig.after("equicord:context-menu-click", remove);
    assert_eq!(rig.storage("MessageLoggerEnhanced")["loggedMessages"], json!(mle_logs));
    settings_model::set("plugins.MessageLoggerEnhanced.permanentlyRemoveLogByDefault", true);
    rig.after("equicord:context-menu-click", remove);
    assert_eq!(rig.storage("MessageLoggerEnhanced")["loggedMessages"], json!([]));
    settings_model::set("plugins.MessageLoggerEnhanced.permanentlyRemoveLogByDefault", false);

    crate::plugin_api::notifications::clear_log();
    crate::api::state::reset();
}

#[test]
fn user_settings_proto_get_update_and_ingest() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    let rest_log = rig.record_rest();
    let b64 = crate::api::local_net::base64_encode;
    let status = |text: &str| {
        [
            &[
                0x5a,
                text.len() as u8 + 4,
                0x0a,
                text.len() as u8 + 2,
                0x0a,
                text.len() as u8,
            ],
            text.as_bytes(),
        ]
        .concat()
    };
    crate::api::state::ingest(
        "READY",
        &json!({ "user_settings_proto": b64(&[status("online"), vec![0x6a, 2, 0x10, 1], vec![0xf8, 6, 7]].concat()) })
            .to_string(),
    );

    rig.load(
        "UserSettingsTester",
        r#"
        const { definePlugin, userSettings, storage } = equicord;
        definePlugin({
            name: "UserSettingsTester",
            description: "Tests proto user settings",
            start() {
                storage.set("status", userSettings.getSetting("status", "status"));
                storage.set("dev", userSettings.getSetting("appearance", "developerMode"));
                storage.set("compact", userSettings.getSetting("textAndImages", "messageDisplayCompact"));
                storage.set("unknown", userSettings.getSetting("status", "nope") === undefined);
                storage.set("listed", userSettings.definitions().some(d => d.group === "voiceAndVideo" && d.name === "disableStreamPreviews"));
                void userSettings.updateSetting("status", "status", old => old === "online" ? "dnd" : "idle");
                storage.set("after", userSettings.getSetting("status", "status"));
                userSettings.updateSetting("status", "nope", 1).catch(e => storage.set("error", e.message));
            }
        });
        "#,
    );
    rig.pump();

    let st = rig.storage("UserSettingsTester");
    assert_eq!(st["status"], "online");
    assert_eq!(st["dev"], true);
    assert_eq!(st["compact"], false);
    assert_eq!(st["unknown"], true);
    assert_eq!(st["listed"], true);
    assert_eq!(st["after"], "dnd");
    assert_eq!(st["error"], "Unknown user setting status.nope");
    {
        let calls = rest_log.lock().unwrap();
        assert!(
            calls.iter().any(|r| r["method"] == "PATCH"
                && r["path"] == "/users/@me/settings-proto/1"
                && r["body"]["settings"] == b64(&status("dnd"))),
            "{calls:?}"
        );
    }
    let proto = crate::plugin_api::user_settings::get_proto();
    assert_eq!(
        crate::bridge::b64_decode(proto.as_str().unwrap()),
        [status("dnd"), vec![0x6a, 2, 0x10, 1], vec![0xf8, 6, 7]].concat()
    );

    crate::api::state::ingest(
        "USER_SETTINGS_PROTO_UPDATE",
        &json!({ "settings": { "type": 1, "proto": b64(&[0x6a, 0]) }, "partial": true }).to_string(),
    );
    crate::api::state::ingest(
        "USER_SETTINGS_PROTO_UPDATE",
        &json!({ "settings": { "type": 2, "proto": b64(&[0x0a, 0]) }, "partial": false }).to_string(),
    );
    assert_eq!(
        crate::plugin_api::user_settings::get_setting("appearance", "developerMode"),
        false
    );
    assert_eq!(crate::plugin_api::user_settings::get_setting("status", "status"), "dnd");

    crate::api::rest::set_test_mock(Some(|_: &Value| {
        Ok(crate::api::rest::Response {
            status: 429,
            headers: std::collections::BTreeMap::new(),
            text: "{}".to_owned(),
            bytes: b"{}".to_vec(),
        })
    }));
    rig.load(
        "UserSettingsFailure",
        r#"
        const { definePlugin, userSettings, storage } = equicord;
        definePlugin({
            name: "UserSettingsFailure",
            description: "Tests a refused update",
            start() {
                userSettings.updateSetting("appearance", "developerMode", true).catch(e => storage.set("error", e.message));
                storage.set("during", userSettings.getSetting("appearance", "developerMode"));
            }
        });
        "#,
    );
    rig.pump();
    let st = rig.storage("UserSettingsFailure");
    assert_eq!(st["during"], true);
    assert_eq!(st["error"], "request failed with status 429");
    assert_eq!(
        crate::plugin_api::user_settings::get_setting("appearance", "developerMode"),
        false
    );

    crate::api::rest::set_test_mock(None::<fn(&Value) -> Result<crate::api::rest::Response, String>>);
    crate::api::state::reset();
}

#[test]
fn backend_user_settings_local_socket_and_debug_info() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    let _ = crate::api::gateway::drain_queued_sends();
    let rest_log = rig.record_rest();

    // 1. userSettings: READY + USER_SETTINGS_UPDATE + update() PATCH
    crate::api::state::ingest(
        "READY",
        &json!({
            "user": { "id": "100", "username": "me" },
            "user_settings": { "theme": "dark", "status": "online", "animate_emoji": true },
            "user_settings_proto": "CgIIAQ==",
            "private_channels": [{ "id": "dm1", "type": 1, "recipients": [{ "id": "200", "username": "alice" }] }]
        })
        .to_string(),
    );
    crate::api::state::ingest("USER_SETTINGS_UPDATE", r#"{"status":"dnd"}"#);

    rig.load(
        "BackendApiTester",
        r#"
        const { definePlugin, userSettings, localSocket, storage } = equicord;
        definePlugin({
            name: "BackendApiTester",
            description: "Tests Phase 1 backend APIs",
            start() {
                storage.set("theme", userSettings.get("theme"));
                storage.set("status", userSettings.get("status"));
                storage.set("proto", userSettings.getProto());
                storage.set("fallback", userSettings.get("missing_key", "def"));
                void userSettings.update({ status: "idle" });
                storage.set("afterPatch", userSettings.get("status"));

                // Non-localhost WS must be rejected
                let rejected = false;
                try { localSocket.connectWs("ws://8.8.8.8:8080/"); } catch { rejected = true; }
                storage.set("rejectedExternal", rejected);
            }
        });
        "#,
    );

    let st = rig.storage("BackendApiTester");
    assert_eq!(st["theme"], "dark");
    assert_eq!(st["status"], "dnd");
    assert_eq!(st["proto"], "CgIIAQ==");
    assert_eq!(st["fallback"], "def");
    assert_eq!(st["afterPatch"], "idle");
    assert_eq!(st["rejectedExternal"], true);
    {
        let calls = rest_log.lock().unwrap();
        assert!(
            calls
                .iter()
                .any(|r| r["method"] == "PATCH" && r["path"] == "/users/@me/settings" && r["body"]["status"] == "idle"),
            "{calls:?}"
        );
    }
    // 2. Localhost UDP test via localSocket.sendUdp + XSOverlay WebSocket forwarding test
    let udp = std::net::UdpSocket::bind("127.0.0.1:0").expect("bind loopback udp");
    let udp_port = udp.local_addr().unwrap().port();
    udp.set_read_timeout(Some(std::time::Duration::from_secs(2))).unwrap();
    rig.load(
        "UdpSmokeTester",
        &format!(
            r#"
            const {{ definePlugin, localSocket }} = equicord;
            definePlugin({{
                name: "UdpSmokeTester",
                description: "Tests localSocket.sendUdp",
                start() {{
                    localSocket.sendUdp({udp_port}, {{ sourceApp: "Equicord", content: "hello VR!" }});
                }}
            }});
            "#
        ),
    );
    let mut buf = [0u8; 4096];
    let (n, _) = udp
        .recv_from(&mut buf)
        .expect("localSocket should send localhost UDP datagram");
    let pkt: Value = serde_json::from_slice(&buf[..n]).expect("valid UDP JSON");
    assert_eq!(pkt["sourceApp"], "Equicord");
    assert_eq!(pkt["content"], "hello VR!");

    let xso_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind xsoverlay ws");
    let xso_port = xso_listener.local_addr().unwrap().port();
    let xso_got = std::sync::Arc::new(Mutex::new(String::new()));
    let xso_got_srv = xso_got.clone();
    let xso_server = std::thread::spawn(move || {
        use std::io::{Read, Write};
        let (mut stream, _) = xso_listener.accept().expect("accept xso ws");
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(3)))
            .unwrap();
        let mut req = vec![0u8; 1024];
        let _ = stream.read(&mut req);
        let resp = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: dummy\r\n\r\n";
        stream.write_all(resp.as_bytes()).unwrap();
        let mut h = [0u8; 2];
        if stream.read_exact(&mut h).is_ok() {
            let mut plen = (h[1] & 0x7f) as usize;
            if plen == 126 {
                let mut ext = [0u8; 2];
                stream.read_exact(&mut ext).unwrap();
                plen = u16::from_be_bytes(ext) as usize;
            }
            let mut mask = [0u8; 4];
            stream.read_exact(&mut mask).unwrap();
            let mut body = vec![0u8; plen];
            stream.read_exact(&mut body).unwrap();
            for (i, b) in body.iter_mut().enumerate() {
                *b ^= mask[i & 3];
            }
            *xso_got_srv.lock().unwrap() = String::from_utf8_lossy(&body).into_owned();
        }
    });
    settings_model::set("plugins.XSOverlay.preferUDP", false);
    settings_model::put("plugins.XSOverlay.webSocketPort", json!(xso_port));
    rig.builtin("XSOverlay");
    rig.after(
        "MESSAGE_CREATE",
        r#"{"id":"m99","channel_id":"dm1","author":{"id":"200","username":"alice","bot":false},"content":"hello VR!"}"#,
    );
    for _ in 0..40 {
        rig.pump();
        if !xso_got.lock().unwrap().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let _ = xso_server.join();
    let xso_payload = xso_got.lock().unwrap().clone();
    let xso_pkt: Value = serde_json::from_str(&xso_payload).expect("valid XSOverlay WS JSON");
    assert_eq!(xso_pkt["command"], "SendNotification");
    let xso_inner: Value = serde_json::from_str(xso_pkt["jsonData"].as_str().unwrap()).expect("valid jsonData");
    assert_eq!(xso_inner["sourceApp"], "Equicord");
    assert_eq!(xso_inner["content"], "hello VR!");
    rig.disable("XSOverlay");
    settings_model::put("plugins.XSOverlay.webSocketPort", json!(42070));

    // 3. Localhost RFC 6455 WebSocket test via real OrbolayBridge plugin
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind loopback tcp");
    let ws_port = listener.local_addr().unwrap().port();
    crate::api::state::ingest(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"100","channel_id":"30","guild_id":"40","member":{"nick":"Ace","user":{"id":"100","username":"me"}}}"#,
    );
    crate::api::state::ingest(
        "VOICE_STATE_UPDATE",
        r#"{"user_id":"300","channel_id":"30","guild_id":"40"}"#,
    );
    let server_thread = std::thread::spawn(move || {
        use std::io::{Read, Write};
        let (mut stream, _) = listener.accept().expect("accept ws");
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(3)))
            .unwrap();
        let mut req = vec![0u8; 1024];
        let _ = stream.read(&mut req);
        let resp = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: dummy\r\n\r\n";
        stream.write_all(resp.as_bytes()).unwrap();
        let mut frames = Vec::new();
        for _ in 0..3 {
            let mut h = [0u8; 2];
            stream.read_exact(&mut h).unwrap();
            let mut len = (h[1] & 0x7f) as usize;
            if len == 126 {
                stream.read_exact(&mut h).unwrap();
                len = u16::from_be_bytes(h) as usize;
            }
            let mut mask = [0u8; 4];
            stream.read_exact(&mut mask).unwrap();
            let mut body = vec![0u8; len];
            stream.read_exact(&mut body).unwrap();
            for (i, b) in body.iter_mut().enumerate() {
                *b ^= mask[i & 3];
            }
            frames.push(serde_json::from_slice::<Value>(&body).unwrap());
        }
        // Send unmasked server text frame instructing OrbolayBridge to DISCONNECT
        let cmd = br#"{"cmd":"DISCONNECT"}"#;
        let mut frame = vec![0x81u8, cmd.len() as u8];
        frame.extend_from_slice(cmd);
        stream.write_all(&frame).unwrap();
        stream.flush().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(120));
        frames
    });

    settings_model::put("plugins.OrbolayBridge.port", json!(ws_port));
    rig.builtin("OrbolayBridge");
    // Pump incoming LocalWsEvent tasks until server finishes
    for i in 0..60 {
        rig.pump();
        if i == 6 {
            crate::api::state::ingest(
                "VOICE_STATE_UPDATE",
                r#"{"user_id":"300","channel_id":"30","guild_id":"40","member":{"user":{"id":"300","username":"Sam","avatar":"av"}}}"#,
            );
        }
        if i >= 6 {
            rig.engine.fire_all_timers();
        }
        if server_thread.is_finished() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    let frames = server_thread.join().unwrap();
    assert_eq!(frames[0]["cmd"], "REGISTER_CONFIG");
    assert_eq!(frames[0]["userId"], "100");
    assert_eq!(frames[2]["cmd"], "CHANNEL_JOINED");
    let members = frames[2]["states"].as_array().unwrap();
    assert!(members.iter().any(|m| m["userId"] == "100" && m["username"] == "Ace"));
    assert!(
        members
            .iter()
            .any(|m| m["userId"] == "300" && m["username"] == "Sam" && m["avatarUrl"] == "av")
    );
    let gw_sent = crate::api::gateway::drain_queued_sends();
    assert!(
        gw_sent.iter().any(|s| {
            let v: Value = serde_json::from_str(s).unwrap();
            v["op"] == 4 && v["d"]["channel_id"].is_null()
        }),
        "OrbolayBridge DISCONNECT should queue gateway op 4 disconnect: {gw_sent:?}"
    );
    rig.disable("OrbolayBridge");
    assert_eq!(crate::api::local_net::active_count(), 0);
    settings_model::put("plugins.OrbolayBridge.port", json!(6888));

    // 4. native.getDebugInfo()
    plugins::natives::register("getDebugInfo", plugins::natives::get_debug_info);
    let dbg = plugins::natives::call("getDebugInfo", &json!([])).expect("getDebugInfo");
    assert!(dbg["summary"].as_str().unwrap().contains("Equicord"));
    assert!(dbg["os"].is_string() && dbg["arch"].is_string());

    crate::api::state::reset();
}

fn played() -> Vec<crate::plugin_api::audio_player::Sound> {
    crate::plugin_api::audio_player::take_ops()
        .into_iter()
        .filter_map(|(_, _, op)| match op {
            crate::plugin_api::audio_player::Op::Load(sound) => Some(sound),
            _ => None,
        })
        .collect()
}

fn sound(audio: &str, volume: f64, speed: f64) -> crate::plugin_api::audio_player::Sound {
    crate::plugin_api::audio_player::Sound {
        audio: audio.to_owned(),
        volume,
        speed,
    }
}

fn ask_off_thread(rig: &mut Rig, name: &'static str, volume: f64) -> Option<crate::plugin_api::audio_player::Sound> {
    let asked = std::thread::spawn(move || crate::plugin_api::audio_player::process_bundled(name, volume));
    while !asked.is_finished() {
        rig.pump();
    }
    asked.join().unwrap()
}

#[test]
fn better_audio_analyzes_only_the_selected_attachment_and_stops_on_disable() {
    use crate::plugin_api::audio_player::{Op, take_ops};
    let mut rig = Rig::new();
    rig.builtin("BetterAudioPlayer");
    take_ops();
    let row = rig.message_accessory(
        "BetterAudioPlayer",
        100,
        200,
        json!({
            "attachments": [
                {"id": "201", "filename": "image.png", "url": "https://example.com/image.png"},
                {"id": "202", "filename": "clip.wav", "url": "https://example.com/clip.wav"}
            ]
        }),
    );
    assert_eq!(row["children"].as_array().unwrap().len(), 1);
    assert!(take_ops().is_empty());
    let action = &row["children"][0]["action"];
    rig.after(
        "equicord:extension-action",
        &json!({"slot":"message_accessory", "owner":"BetterAudioPlayer", "id":"BetterAudioPlayer", "action":action})
            .to_string(),
    );
    rig.pump();
    let ops = take_ops();
    assert!(
        matches!(ops.as_slice(), [(_, _, Op::Analyze(sound)), (_, _, Op::Play { .. })] if sound.audio == "https://example.com/clip.wav"),
        "{ops:?}, action {action}"
    );
    rig.disable("BetterAudioPlayer");
    assert!(take_ops().iter().any(|(_, _, op)| *op == Op::Clear));
}

#[test]
fn media_playback_speed_controls_only_start_on_play() {
    use crate::plugin_api::audio_player::{Op, take_ops};
    let mut rig = Rig::new();
    let plugin = "MediaPlaybackSpeed";
    settings_model::put("plugins.MediaPlaybackSpeed.defaultVoiceMessageSpeed", json!(1.5));
    settings_model::put("plugins.MediaPlaybackSpeed.defaultAudioSpeed", json!(0.75));
    rig.builtin(plugin);
    take_ops();
    let url = "https://cdn.discordapp.com/attachments/42/101/voice-message.ogg?ex=123";
    let audio = "https://media.discordapp.net/attachments/42/102/song.mp3";
    let view = rig.message_accessory(
        plugin,
        42,
        55,
        json!({"attachments":[
            {"id":"101","filename":"voice-message.ogg","url":url},
            {"id":"102","filename":"song.mp3","url":audio},
            {"id":"103","filename":"image.png","url":"https://cdn.discordapp.com/attachments/42/103/image.png"},
            {"id":"104","filename":"bad.mp3","url":"https://example.com/bad.mp3"}
        ]}),
    );
    assert_valid_ui_node(&view, plugin);
    let rows = view["children"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["children"][3]["label"], "1.5x");
    assert_eq!(rows[1]["children"][3]["label"], "0.75x");
    rig.after(
        "equicord:extension-action",
        &json!({
            "slot":"message_accessory","owner":plugin,"id":plugin,"messageId":"55","channelId":"42",
            "action":rows[0]["children"][3]["action"]
        })
        .to_string(),
    );
    rig.pump();
    let picker = rig.message_accessory(
        plugin,
        42,
        55,
        json!({"attachments":[{"id":"101","url":url},{"id":"102","url":audio}]}),
    );
    let options = picker["children"][1]["children"].as_array().unwrap();
    assert_eq!(options.len(), 14);
    assert_eq!(options[5]["active"], true);
    assert_eq!(options[13]["action"], "rate:101:3.5");
    let mut click =
        |action: &str| {
            rig.after("equicord:extension-action",&json!({
            "slot":"message_accessory","owner":plugin,"id":plugin,"messageId":"55","channelId":"42","action":action
        }).to_string());
            rig.pump();
            take_ops().into_iter().map(|(_, _, op)| op).collect::<Vec<_>>()
        };
    assert!(take_ops().is_empty());
    assert!(click("play:104").is_empty());
    assert!(click("faster:101").is_empty());
    assert_eq!(
        click("play:101"),
        [Op::Load(sound(url, 100.0, 1.75)), Op::Play { looping: false }]
    );
    assert_eq!(click("slower:101"), [Op::Set(sound(url, 100.0, 1.5))]);
    assert!(click("rate:101:4.5").is_empty());
    assert_eq!(click("rate:101:3.5"), [Op::Set(sound(url, 100.0, 3.5))]);
    assert_eq!(click("play:101"), [Op::Pause]);
    assert_eq!(click("play:101"), [Op::Play { looping: false }]);
    assert_eq!(
        click("play:102"),
        [
            Op::Delete,
            Op::Load(sound(audio, 100.0, 0.75)),
            Op::Play { looping: false }
        ]
    );
    rig.disable(plugin);
    assert!(take_ops().contains(&(plugin.to_owned(), 0, Op::Clear)));
}

#[test]
fn audio_processors_of_every_plugin_see_a_sound_and_its_events_reach_the_player() {
    use crate::plugin_api::audio_player::Op;
    let mut rig = Rig::new();
    played();
    assert_eq!(ask_off_thread(&mut rig, "message1", 0.4), None);
    rig.load(
        "HalfVolume",
        r#"
        const { definePlugin } = equicord;
        definePlugin({
            name: "HalfVolume",
            description: "Halves every sound",
            audioProcessor(data) { data.volume /= 2; },
        });
        "#,
    );
    rig.load(
        "AudioPlayTester",
        r#"
        const { definePlugin, audio, storage } = equicord;
        definePlugin({
            name: "AudioPlayTester",
            description: "Plays audio",
            start() {
                audio.addAudioProcessor("swap", data => {
                    if (data.audio !== "old") return;
                    data.audio = "https://example.com/new.wav";
                    data.speed = 1.5;
                });
                const player = audio.createAudioPlayer("old", {
                    volume: 80,
                    onEnded() { storage.set("ended", true); },
                });
                storage.set("idle", player.time === null && player.type === audio.AudioType.OTHER);
                player.play();
                player.time.then(time => storage.set("time", time));
                audio.playAudio("data:audio/wav;base64,AAAA", { onError: error => storage.set("error", error.message) });
            },
        });
        "#,
    );
    let ops = crate::plugin_api::audio_player::take_ops();
    let ops: Vec<_> = ops
        .iter()
        .map(|(owner, id, op)| (owner.as_str(), *id, op.clone()))
        .collect();
    assert_eq!(
        ops,
        [
            (
                "AudioPlayTester",
                1,
                Op::Load(sound("https://example.com/new.wav", 40.0, 1.5))
            ),
            ("AudioPlayTester", 1, Op::Play { looping: false }),
            (
                "AudioPlayTester",
                2,
                Op::Load(sound("data:audio/wav;base64,AAAA", 50.0, 1.0))
            ),
            ("AudioPlayTester", 2, Op::Play { looping: false }),
        ]
    );
    rig.pump();
    assert_eq!(rig.storage("AudioPlayTester")["idle"], true);

    let event = |id, kind, data: &str| Task::AudioEvent {
        plugin: "AudioPlayTester".to_owned(),
        id,
        kind,
        data: data.to_owned(),
    };
    rig.engine.handle(event(1, "loaded", "null"));
    assert_eq!(
        crate::plugin_api::audio_player::take_ops()[0].2,
        Op::State { request: 1 }
    );
    rig.engine.handle(event(
        1,
        "state",
        r#"{"time":0.25,"duration":2,"paused":false,"muted":false}"#,
    ));
    rig.engine.handle(event(1, "ended", "null"));
    rig.engine.handle(event(2, "error", r#""the audio is empty""#));
    let st = rig.storage("AudioPlayTester");
    assert_eq!(
        (&st["time"], &st["ended"], &st["error"]),
        (&json!(0.25), &json!(true), &json!("the audio is empty"))
    );
    assert_eq!(
        crate::plugin_api::audio_player::take_ops(),
        [("AudioPlayTester".to_owned(), 1, Op::Delete)]
    );

    assert_eq!(
        ask_off_thread(&mut rig, "message1", 0.4),
        Some(sound("message1", 20.0, 1.0))
    );
    rig.disable("AudioPlayTester");
    rig.disable("HalfVolume");
    assert!(crate::plugin_api::audio_player::take_ops().contains(&("AudioPlayTester".to_owned(), 0, Op::Clear)));
    assert_eq!(ask_off_thread(&mut rig, "message1", 0.4), None);
}

#[test]
fn custom_sounds_and_notification_volume_change_the_sounds_of_discord_and_of_plugins() {
    let mut rig = Rig::new();
    played();
    settings_model::put("plugins.NotificationVolume.notificationVolume", json!(50));
    crate::api::datastore::set(
        None,
        "ScattrdCustomSounds".to_owned(),
        json!({ "f1": { "id": "f1", "name": "boom.wav", "type": "audio/wav", "dataUri": "data:audio/wav;base64,AAAA" } }),
    )
    .unwrap();
    rig.builtin("NotificationVolume");
    rig.builtin("CustomSounds");
    for (action, value) in [
        ("enabled:message1", "true"),
        ("source:message1", "custom"),
        ("file:message1", "f1"),
        ("volume:message1", "80"),
    ] {
        rig.ui_action("CustomSounds", "overrides", action, Some(value));
    }
    assert_eq!(
        ask_off_thread(&mut rig, "message1", 0.4),
        Some(sound("data:audio/wav;base64,AAAA", 16.0, 1.0))
    );
    rig.load(
        "Pinger",
        r#"
        equicord.definePlugin({ name: "Pinger", description: "Pings", start() { equicord.audio.playAudio("message1"); } });
        "#,
    );
    assert_eq!(played(), [sound("data:audio/wav;base64,AAAA", 40.0, 1.0)]);
    rig.disable("NotificationVolume");
    rig.disable("CustomSounds");
    assert_eq!(ask_off_thread(&mut rig, "message1", 0.4), None);
    settings_model::put("plugins.NotificationVolume.notificationVolume", json!(100));
}

#[test]
fn a_shift_click_on_the_translate_button_toggles_auto_translate() {
    let mut rig = Rig::new();
    settings_model::put("plugins.Translate.dismissedAutoTranslateAlert", json!(true));
    settings_model::put("plugins.Translate.autoTranslate", json!(false));
    rig.builtin("Translate");
    rig.click("chat_button", "Translate", "translate", json!({ "shiftKey": true }));
    assert_eq!(
        settings_model::value("plugins.Translate.autoTranslate"),
        Some(json!(true))
    );
    rig.click("chat_button", "Translate", "translate", json!({ "shiftKey": false }));
    assert_eq!(
        settings_model::value("plugins.Translate.autoTranslate"),
        Some(json!(true))
    );
    settings_model::put("plugins.Translate.autoTranslate", json!(false));
    settings_model::put("plugins.Translate.dismissedAutoTranslateAlert", json!(false));
    plugins::unregister("Translate");
}

#[test]
fn expression_manager_only_offers_the_selected_image_or_emoji() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        &json!({
            "id":"222", "channel_id":"111", "message_snapshots":[{"message":{"attachments":[
                {"id":"33","url":"https://example.invalid/image.png","filename":"image.png"},
                {"id":"44","url":"https://example.invalid/log.txt","content_type":"text/plain"}
            ]}}]
        })
        .to_string(),
    );
    let plugin = "ExpressionManager";
    rig.builtin(plugin);
    let rest = rig.record_rest();
    let upload = "vc-em-upload-as-emoji";
    let clone = "vc-em-clone";
    for (nav, id, field, value, message, visible) in [
        ("image-context", upload, "attachmentId", "33", None, true),
        ("image-context", upload, "attachmentId", "44", None, false),
        ("image-context", upload, "attachmentId", "55", None, false),
        ("message", upload, "attachmentId", "44", Some("222"), false),
        ("message", upload, "attachmentId", "33", Some("222"), true),
        ("image-context", clone, "emojiId", "66", None, true),
        ("image-context", clone, "attachmentId", "33", None, false),
        ("expression-picker", clone, "emojiId", "66", None, true),
    ] {
        let menu = json!({
            "navId":nav, "channelId":"111", "messageId":message, (field):value,
            "rows":[{"owner":plugin,"target":nav,"id":id}], "answers":{}
        });
        let Some(Verdict::Replace(data)) = rig.before(crate::plugin_api::context_menu::OPEN_EVENT, &menu.to_string())
        else {
            panic!("missing menu response");
        };
        let answer = &serde_json::from_str::<Value>(&data).unwrap()["answers"][plugin][id];
        assert_eq!(answer.is_object(), visible, "{menu} {data}");
    }
    assert!(rest.lock().unwrap().is_empty());
    crate::api::state::reset();
}

#[test]
fn full_search_context_uses_the_result_ids_and_preserves_native_rows() {
    let mut rig = Rig::new();
    let plugin = "FullSearchContext";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name FullSearchContext\n"))
        .unwrap();
    settings_model::set("plugins.FullSearchContext.enabled", true);
    rig.load(
        plugin,
        &[
            "((equicord) => {\n",
            code,
            r#"
        })({...equicord,
            stores:{...equicord.stores, message:()=>undefined},
            RestAPI: {async get(req) {
                equicord.storage.set("request",req);
                return {body:[{id:"20",content:"wrong"},{id:"21",content:"found",author:{id:"31"}}]};
            }},
            native: {...equicord.native,
                copyToClipboard: text => equicord.storage.set("copy",text),
                openChannel: (...args) => equicord.storage.set("jump",args),
                openUserProfile: id => equicord.storage.set("profile",id)
            }
        });"#,
        ]
        .concat(),
    );
    let mut menu = json!({
        "navId":"message","navIds":["message","message-actions"],"channelId":"11","guildId":"10","messageId":"21",
        "children":[[{"native":0,"label":"Copy Author ID"},{"native":1,"label":"Mark Unread"}]]
    });
    let event = "equicord:context-menu-patch";
    if let Some(Verdict::Replace(out)) = rig.before(event, &menu.to_string()) {
        assert!(!out.contains("vc-full-search"));
    }
    menu["isSearchResult"] = json!(true);
    let Some(Verdict::Replace(out)) = rig.before(event, &menu.to_string()) else {
        panic!("missing search menu")
    };
    assert!(out.contains("vc-full-search-jump"));
    assert!(!out.contains("vc-full-search-copy-author-id"));
    assert!(out.contains("Mark Unread"));
    for action in ["jump", "copy-text", "profile"] {
        rig.click(
            "context_menu",
            plugin,
            &format!("vc-full-search-{action}"),
            json!({"target":"message","messageId":"999"}),
        );
    }
    let saved = rig.storage(plugin);
    assert_eq!(saved["jump"], json!(["11", "10", "21"]));
    assert_eq!(saved["request"]["query"]["around"], "21");
    assert_eq!(saved["request"]["url"], "/channels/11/messages");
    assert_eq!(saved["copy"], "found");
    assert_eq!(saved["profile"], "31");
}

#[test]
fn menu_rows_use_only_the_current_role_or_expression() {
    let mut rig = Rig::new();
    crate::api::state::reset();
    crate::api::state::ingest(
        "READY",
        &json!({
            "user": {"id":"1","username":"nobody"},
            "guilds": [{"id":"g", "roles":[{"id":"r","color":123}],
                "emojis":[{"id":"e","name":"example","animated":true}],
                "stickers":[{"id":"s","name":"wave","format_type":1}]}]
        })
        .to_string(),
    );
    for (owner, nav, row, field, id) in [
        (
            "CopyEmojiMarkdown",
            "expression-picker",
            "vc-copy-emoji-markdown",
            "emojiId",
            "e",
        ),
        (
            "ExpressionManager",
            "expression-picker",
            "vc-copy-sticker-link",
            "stickerId",
            "s",
        ),
        ("BetterRoleContext", "dev-context", "vc-copy-role-color", "roleId", "r"),
        ("ShowRolesInChat", "dev-context", "vc-toggle-role-chat", "roleId", "r"),
    ] {
        rig.builtin(owner);
        for value in [json!(id), Value::Null] {
            let menu = json!({
                "navId":nav, "guildId":"g", (field): value,
                "rows":[{"owner":owner,"target":nav,"id":row}], "answers":{}
            });
            let Some(Verdict::Replace(data)) =
                rig.before(crate::plugin_api::context_menu::OPEN_EVENT, &menu.to_string())
            else {
                panic!("{owner} did not answer");
            };
            let answer = &serde_json::from_str::<Value>(&data).unwrap()["answers"][owner][row];
            assert_eq!(answer.is_object(), !value.is_null(), "{owner} {data}");
        }
        rig.disable(owner);
    }
    crate::api::state::reset();
}

#[test]
fn stores_tell_whether_a_phoenix_window_is_in_the_foreground() {
    let mut rig = Rig::new();
    rig.load(
        "FocusProbe",
        "equicord.definePlugin({ start() { equicord.storage.set('focused', equicord.stores.windowFocused()) } })",
    );
    // The test process owns no window, so on Windows it is never in the foreground.
    assert_eq!(rig.storage("FocusProbe")["focused"], json!(!cfg!(windows)));
}

#[test]
fn context_menu_onclick_fires_and_cleans_up() {
    let mut rig = Rig::new();
    let body = r#"
const settings = equicord.definePluginSettings({
    lastClick: { type: equicord.OptionType.STRING, description: "last", default: "" },
});
equicord.definePlugin({
    name: "CtxMenuClickTest",
    description: "Tests ui.contextMenus.add onClick dispatch and cleanup",
    settings,
    start() {
        this._clicks = [];
        this._dispose = equicord.ui.contextMenus.add("message", {
            id: "copy-raw",
            label: "Copy Raw",
            onClick: payload => {
                this._clicks.push(payload.id + ":" + payload.target);
                settings.store.lastClick = this._clicks.join(",");
            },
        });
    },
    stop() {
        this._dispose?.();
    },
});
"#;
    settings_model::put("plugins.CtxMenuClickTest.lastClick", json!(""));
    rig.load("CtxMenuClickTest", body);
    rig.after(
        "equicord:context-menu-click",
        &json!({
            "slot": "context_menu",
            "target": "message",
            "owner": "CtxMenuClickTest",
            "id": "copy-raw",
            "label": "Copy Raw",
        })
        .to_string(),
    );
    assert_eq!(
        settings_model::value("plugins.CtxMenuClickTest.lastClick"),
        Some(json!("copy-raw:message"))
    );

    // Mismatched owner or target must not trigger the handler.
    rig.after(
        "equicord:context-menu-click",
        &json!({
            "slot": "context_menu",
            "target": "user-context",
            "owner": "CtxMenuClickTest",
            "id": "copy-raw",
            "label": "Copy Raw",
        })
        .to_string(),
    );
    assert_eq!(
        settings_model::value("plugins.CtxMenuClickTest.lastClick"),
        Some(json!("copy-raw:message"))
    );

    // Stopping the plugin unregisters the context menu entry and handler.
    rig.disable("CtxMenuClickTest");
    assert!(
        crate::plugin_api::extensions::all_entries()
            .into_iter()
            .all(|e| e.owner != "CtxMenuClickTest")
    );
    settings_model::put("plugins.CtxMenuClickTest.lastClick", json!(""));
    plugins::unregister("CtxMenuClickTest");
}

#[test]
fn a_context_menu_row_is_rendered_for_each_opening_and_its_nested_rows_get_their_clicks() {
    let mut rig = Rig::new();
    rig.load(
        "CtxMenuRenderTest",
        r#"equicord.definePlugin({
            start() {
                equicord.ui.contextMenus.add("channel-context", {
                    id: "follow",
                    label: "Follow",
                    render: ({ navId, channelId }) => channelId === "1" ? null : {
                        label: `Follow in ${navId}`,
                        checked: channelId === "2",
                        children: [{ id: "more", label: "More", children: [{ id: "deep", label: "Deep", onClick: e => equicord.storage.set("deep", e.channelId) }] }],
                    },
                });
            },
        })"#,
    );
    let open = |channel: &str| {
        json!({
            "navId": "channel-context",
            "channelId": channel,
            "rows": [{ "owner": "CtxMenuRenderTest", "target": "channel-context", "id": "follow" }],
            "answers": {},
        })
        .to_string()
    };
    let Some(Verdict::Replace(json)) = rig.before(crate::plugin_api::context_menu::OPEN_EVENT, &open("2")) else {
        panic!("the opening was not answered");
    };
    let answer = &serde_json::from_str::<Value>(&json).unwrap()["answers"]["CtxMenuRenderTest"]["follow"];
    assert_eq!(answer["label"], json!("Follow in channel-context"));
    assert_eq!(answer["checked"], json!(true));
    assert_eq!(answer["children"][0]["children"][0]["id"], json!("deep"));
    let Some(Verdict::Replace(json)) = rig.before(crate::plugin_api::context_menu::OPEN_EVENT, &open("1")) else {
        panic!("the opening was not answered");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&json).unwrap()["answers"]["CtxMenuRenderTest"]["follow"],
        Value::Null
    );
    rig.click(
        "context_menu",
        "CtxMenuRenderTest",
        "deep",
        json!({ "target": "channel-context", "channelId": "2" }),
    );
    assert_eq!(rig.storage("CtxMenuRenderTest")["deep"], json!("2"));
    rig.disable("CtxMenuRenderTest");
}

#[test]
fn a_profile_badge_shows_when_its_plugin_answers_and_gets_its_clicks() {
    let mut rig = Rig::new();
    rig.load(
        "BadgeAnswerTest",
        r#"equicord.definePlugin({
            userProfileBadges: [{
                id: "answered",
                style: "round",
                iconSrc: "https://example.com/a.png",
                shouldShow: ({ userId }) => userId === "848339671629299742",
                onClick: (_, badge) => equicord.storage.set("clicked", `${badge.id}:${badge.userId}`),
                onContextMenu: (event, badge) => {
                    event.preventDefault();
                    equicord.storage.set("context", `${badge.id}:${badge.guildId}:${event.type}:${event.clientX}:${event.shiftKey}`);
                },
            }],
        })"#,
    );
    let shown = |user: &str, guild: &str| -> Vec<String> {
        crate::plugin_api::badges::for_profile(user, guild)
            .into_iter()
            .filter(|badge| badge.value["owner"] == "BadgeAnswerTest")
            .map(|badge| {
                assert_eq!(badge.text("style"), Some("round"));
                badge.text("id").unwrap().to_owned()
            })
            .collect()
    };
    assert!(shown("848339671629299742", "55").is_empty());
    assert!(shown("1", "55").is_empty());
    for user in ["848339671629299742", "1"] {
        rig.after(
            "equicord:badges",
            &json!({ "userId": user, "guildId": "55" }).to_string(),
        );
    }
    assert_eq!(shown("848339671629299742", "55"), ["answered"]);
    assert!(shown("1", "55").is_empty());

    let click = json!({
        "owner": "BadgeAnswerTest",
        "key": 1,
        "index": 0,
        "userId": "848339671629299742",
        "guildId": "55",
        "context": false
    });
    rig.after(
        "equicord:badge-click",
        &json!({ "owner": "nobody", "key": 1, "index": 0 }).to_string(),
    );
    assert_eq!(rig.storage("BadgeAnswerTest")["clicked"], Value::Null);
    rig.after("equicord:badge-click", &click.to_string());
    assert_eq!(
        rig.storage("BadgeAnswerTest")["clicked"],
        json!("answered:848339671629299742")
    );
    let context = json!({
        "owner": "BadgeAnswerTest",
        "key": 1,
        "index": 0,
        "userId": "848339671629299742",
        "guildId": "55",
        "context": true,
        "event": { "type": "contextmenu", "clientX": 12.5, "shiftKey": true }
    });
    rig.after("equicord:badge-click", &context.to_string());
    assert_eq!(
        rig.storage("BadgeAnswerTest")["context"],
        json!("answered:55:contextmenu:12.5:true")
    );

    rig.disable("BadgeAnswerTest");
    assert!(shown("848339671629299742", "55").is_empty());
    plugins::unregister("BadgeAnswerTest");
}

#[test]
fn better_role_dot_follows_the_highest_colored_role_in_the_current_guild() {
    use crate::plugin_api::member_list_decorators::{Row, for_row};
    let mut rig = Rig::new();
    crate::api::state::reset();
    crate::api::state::ingest(
        "GUILD_CREATE",
        &json!({ "id": "55", "roles": [
            { "id": "10", "position": 3, "color": 0 },
            { "id": "11", "position": 2, "colors": { "primary_color": 255 } },
            { "id": "12", "position": 1, "color": 256 }
        ] })
        .to_string(),
    );
    settings_model::set("plugins.BetterRoleDot.bothStyles", true);
    rig.builtin("BetterRoleDot");
    let row = Row::Member {
        guild: 55,
        user: 1,
        owner: false,
    };
    let request =
        json!({ "rows": [{ "type": "guild", "guildId": "55", "userId": "1", "isOwner": false }] }).to_string();
    rig.after(
        "GUILD_MEMBER_LIST_UPDATE",
        r#"{"guild_id":"55","ops":[{"items":[{"member":{"user":{"id":"1"},"roles":["10","11","12"]}}]}]}"#,
    );
    for_row(row);
    rig.after("equicord:member-decorators", &request);
    let shown = for_row(row);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].tooltip.as_deref(), Some("#0000ff"));
    assert!(shown[0].click.is_some());
    rig.after(
        "GUILD_MEMBER_UPDATE",
        r#"{"guild_id":"55","user":{"id":"1"},"roles":[]}"#,
    );
    for_row(row);
    rig.after("equicord:member-decorators", &request);
    assert!(for_row(row).is_empty());
    rig.disable("BetterRoleDot");
    settings_model::remove("plugins.BetterRoleDot.bothStyles");
    crate::api::state::reset();
}

#[test]
fn member_count_follows_the_selected_channel_without_overwriting_guild_counts() {
    let mut rig = Rig::new();
    rig.builtin("MemberCount");
    let label = || {
        crate::plugin_api::extensions::visible_for_slot("member_list")
            .into_iter()
            .find(|item| item.id == "member-count-123")
            .unwrap()
            .meta["tooltip"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    rig.after(
        "GUILD_CREATE",
        r#"{"id":"123","member_count":100,"approximate_presence_count":42}"#,
    );
    rig.after("equicord:channel-select", r#"{"guildId":"123","channelId":"456"}"#);
    rig.after("GUILD_MEMBER_LIST_UPDATE",r#"{"guild_id":"123","channel_id":"456","groups":[{"id":"online","count":3},{"id":"staff","count":2},{"id":"offline","count":5}],"member_count":10}"#);
    assert_eq!(label(), "5 online · 100 members");
    rig.after("ONLINE_GUILD_MEMBER_COUNT_UPDATE", r#"{"guildId":"123","count":44}"#);
    rig.after(
        "GUILD_MEMBER_LIST_UPDATE",
        r#"{"guildId":"123","channelId":"789","groups":[{"id":"offline","count":4}]}"#,
    );
    assert_eq!(label(), "5 online · 100 members");
    rig.after("equicord:channel-select", r#"{"guildId":"123","channelId":"789"}"#);
    assert_eq!(label(), "0 online · 100 members");
    rig.after(
        "GUILD_MEMBER_LIST_UPDATE",
        r#"{"guild_id":"123","channel_id":"789","groups":[{"id":"unknown","count":4}]}"#,
    );
    assert_eq!(label(), "44 online · 100 members");
    rig.after(
        "THREAD_MEMBER_LIST_UPDATE",
        r#"{"guild_id":"123","thread_id":"789","members":[
            {"user_id":"1","presence":{"status":"idle"}},
            {"user_id":"2","presence":{"status":"offline"}},
            {"user_id":"3","presence":{"status":"dnd"}}
        ]}"#,
    );
    assert_eq!(label(), "2 online · 100 members");
    rig.after("PRESENCE_UPDATE", r#"{"user":{"id":"2"},"status":"online"}"#);
    assert_eq!(label(), "3 online · 100 members");
    rig.after(
        "THREAD_MEMBERS_UPDATE",
        r#"{"id":"789","removed_member_ids":["1","2"],"added_members":[{"user_id":"4","presence":null}]}"#,
    );
    assert_eq!(label(), "1 online · 100 members");
    rig.after("THREAD_DELETE", r#"{"id":"789","guild_id":"123"}"#);
    assert_eq!(label(), "44 online · 100 members");
    rig.after("equicord:channel-select", r#"{"guildId":"123","channelId":"456"}"#);
    assert_eq!(label(), "5 online · 100 members");
}

#[test]
fn message_peek_shows_the_latest_dm_below_the_name_and_honors_mutes() {
    use crate::plugin_api::member_list_decorators::{Row, for_row};
    let mut rig = Rig::new();
    let key = "plugins.MessagePeek.hideMuted";
    settings_model::set(key, true);
    let ready = json!({
        "user": {"id":"100","username":"me"},
        "private_channels":[{"id":"77","type":1,"recipient_ids":["200"]}],
        "user_guild_settings":{"entries":[{"guild_id":null,"channel_overrides":[{"channel_id":"77","muted":true}]}]},
        "guilds":[]
    })
    .to_string();
    crate::api::state::ingest("READY", &ready);
    rig.builtin("MessagePeek");
    let row = Row::Dm { channel: 77 };
    let render = |rig: &mut Rig| {
        for_row(row);
        rig.after(
            "equicord:member-decorators",
            r#"{"rows":[{"type":"dm","guildId":"","userId":"","channelId":"77","isOwner":false}]}"#,
        );
        for_row(row)
    };
    let text = r#"{"id":"111111111111111111","channel_id":"77","author":{"id":"100","username":"me"},"content":"hello\n||secret||"}"#;
    crate::api::state::ingest("MESSAGE_CREATE", text);
    rig.after("MESSAGE_CREATE", text);
    assert!(render(&mut rig).is_empty());
    rig.after(
        "USER_GUILD_SETTINGS_UPDATE",
        r#"{"channel_overrides":[{"channel_id":"77","muted":false}]}"#,
    );
    let items = render(&mut rig);
    assert_eq!(items.len(), 2);
    assert!(!items[0].below_name);
    assert!(items[1].below_name);
    assert_eq!(items[1].text.as_deref(), Some("You: hello [spoiler]"));
    let images = r#"{"id":"211111111111111111","channel_id":"77","author":{"id":"200","username":"alice"},"attachments":[{"content_type":"image/png"},{"content_type":"image/jpeg"}]}"#;
    crate::api::state::ingest("MESSAGE_CREATE", images);
    rig.after("MESSAGE_CREATE", images);
    assert_eq!(render(&mut rig)[1].text.as_deref(), Some("alice: 2 images"));
    rig.after(
        "USER_GUILD_SETTINGS_UPDATE",
        r#"{"channel_overrides":[{"channel_id":"77","muted":true}]}"#,
    );
    assert!(render(&mut rig).is_empty());
    rig.after(
        "USER_GUILD_SETTINGS_UPDATE",
        r#"{"channel_overrides":[{"channel_id":"77","muted":true,"mute_config":{"end_time":"2000-01-01T00:00:00Z"}}]}"#,
    );
    assert_eq!(render(&mut rig).len(), 2);
    let presence = r#"{"user":{"id":"200"},"status":"online","activities":[{"name":"Chess","type":0}]}"#;
    crate::api::state::ingest("PRESENCE_UPDATE", presence);
    assert_eq!(render(&mut rig)[1].text.as_deref(), Some("Chess"));
    rig.disable("MessagePeek");
    settings_model::remove(key);
    crate::api::state::reset();
}

#[test]
fn a_member_list_decorator_shows_in_the_lists_it_is_for_and_gets_its_clicks() {
    use crate::plugin_api::member_list_decorators::{Row, clicked, for_row};
    let mut rig = Rig::new();
    crate::api::state::reset();
    crate::api::state::ingest(
        "READY",
        &json!({
            "user": { "id": "1", "username": "nobody" },
            "users": [{ "id": "848339671629299742", "username": "thororen" }],
            "private_channels": [{ "id": "77", "type": 1, "recipient_ids": ["848339671629299742"] }],
            "guilds": [],
        })
        .to_string(),
    );
    rig.load(
        "DecoratorTest",
        r##"equicord.definePlugin({
            renderMemberListDecorator: ({ type, user, channel, isOwner, guildId }) => [
                null,
                {
                    text: [type, user?.id, channel?.id, isOwner, guildId].join(),
                    background: "#ffffff",
                    onClick: () => equicord.storage.set("clicked", user.id),
                },
            ],
            start() {
                equicord.memberListDecorators.addMemberListDecorator("dms", () => ({ text: "dm only" }), "dms");
                equicord.memberListDecorators.addMemberListDecorator("guilds", () => ({ text: "guild only" }), "guilds");
                equicord.memberListDecorators.addMemberListDecorator("nothing", () => ({ tooltip: "no icon or text" }));
                equicord.memberListDecorators.addMemberListDecorator("broken", () => { throw new Error("broken"); });
            },
        })"##,
    );
    let member = Row::Member {
        guild: 55,
        user: 1,
        owner: true,
    };
    let dm = Row::Dm { channel: 77 };
    let texts = |row: Row| -> Vec<String> { for_row(row).into_iter().filter_map(|shown| shown.text).collect() };
    assert!(texts(member).is_empty());
    assert!(texts(dm).is_empty());
    let rows = json!({ "rows": [
        { "type": "guild", "guildId": "55", "userId": "1", "channelId": "", "isOwner": true },
        { "type": "dm", "guildId": "", "userId": "", "channelId": "77", "isOwner": false },
        { "type": "guild", "guildId": "55", "userId": "2", "channelId": "", "isOwner": false },
    ] });
    rig.after("equicord:member-decorators", &rows.to_string());
    assert_eq!(texts(member), ["guild,1,,true,55", "guild only"]);
    assert_eq!(texts(dm), ["dm,848339671629299742,77,,", "dm only"]);
    assert_eq!(for_row(member)[0].background, Some([0.0, 0.0, 1.0, 1.0]));

    let click = for_row(dm)[0].click.clone().unwrap();
    assert_eq!(for_row(dm)[1].click, None);
    clicked(&click);
    rig.after("equicord:member-decorator-click", &click);
    assert_eq!(rig.storage("DecoratorTest")["clicked"], json!("848339671629299742"));

    rig.disable("DecoratorTest");
    assert!(for_row(member).is_empty());
    plugins::unregister("DecoratorTest");
    crate::api::state::reset();
}

#[test]
fn plugin_modals_alert_confirm_and_native_badges() {
    let mut rig = Rig::new();
    let body = r##"
const settings = equicord.definePluginSettings({
    confirmed: { type: equicord.OptionType.STRING, description: "confirmed", default: "" },
});
equicord.definePlugin({
    name: "ModalBadgeTest",
    description: "Tests ui.modals.alert/confirm and native badge ordering",
    settings,
    start() {
        equicord.ui.modals.alert("Heads up", "Modal alert fallback works");
        const res = equicord.ui.modals.confirm({
            title: "Confirm Action",
            body: "Proceed?",
            confirmText: "Yes",
            onConfirm: payload => {
                settings.store.confirmed = payload.owner + "#" + payload.id;
            },
        });
        this._modalId = res.id;
        const dynamic = {
            id: "dynamic-badge",
            description: "Dynamic Badge",
            iconSrc: "https://equicord.org/assets/favicon.png",
            position: 0,
            shouldShow: ({ userId }) => userId === "999000111222333444",
        };
        this._dynamic = dynamic;
        equicord.badges.addProfileBadge({
            id: "start-badge",
            description: "Start Badge",
            iconSrc: "https://equicord.org/assets/favicon.png",
            position: 0,
        });
        equicord.badges.addProfileBadge(dynamic);
        equicord.badges.addProfileBadge({
            id: "end-badge",
            description: "End Badge",
            iconSrc: "https://equicord.org/assets/favicon.png",
            position: 1,
        });
    },
    stop() {
        equicord.badges.removeProfileBadge(this._dynamic);
    },
});
"##;
    settings_model::put("plugins.ModalBadgeTest.confirmed", json!(""));
    rig.load("ModalBadgeTest", body);

    // Mismatched modal id must not fire.
    rig.after(
        "equicord:modal-confirm",
        &json!({ "id": 999, "owner": "ModalBadgeTest" }).to_string(),
    );
    assert_eq!(
        settings_model::value("plugins.ModalBadgeTest.confirmed"),
        Some(json!(""))
    );

    // Without a live GPUI window, `ui.modals.confirm` returns `{ native: false }`
    // and immediately cleans up its confirm listener so it never leaks.
    rig.after(
        "equicord:modal-confirm",
        &json!({ "id": 1, "owner": "ModalBadgeTest" }).to_string(),
    );
    assert_eq!(
        settings_model::value("plugins.ModalBadgeTest.confirmed"),
        Some(json!(""))
    );

    rig.after(
        "equicord:badges",
        &json!({ "userId": "999000111222333444", "guildId": "" }).to_string(),
    );
    let own = |user: &str| -> Vec<(String, u64)> {
        crate::plugin_api::badges::for_profile(user, "")
            .into_iter()
            .filter(|badge| badge.value["owner"] == "ModalBadgeTest")
            .map(|badge| {
                (
                    badge.text("description").unwrap().to_owned(),
                    badge.value["position"].as_u64().unwrap(),
                )
            })
            .collect()
    };
    assert_eq!(
        own("999000111222333444"),
        [
            ("Dynamic Badge".to_owned(), 0),
            ("Start Badge".to_owned(), 0),
            ("End Badge".to_owned(), 1),
        ]
    );
    assert_eq!(
        own("111000111222333444"),
        [("Start Badge".to_owned(), 0), ("End Badge".to_owned(), 1),]
    );

    rig.disable("ModalBadgeTest");
    assert!(own("999000111222333444").is_empty());
    settings_model::put("plugins.ModalBadgeTest.confirmed", json!(""));
    plugins::unregister("ModalBadgeTest");
}

#[test]
fn chat_bar_and_notice_banner_callbacks_round_trip() {
    let mut rig = Rig::new();
    let body = r##"
const settings = equicord.definePluginSettings({
    clicked: { type: equicord.OptionType.STRING, description: "last clicked", default: "" },
    noticeAck: { type: equicord.OptionType.STRING, description: "notice ack", default: "" },
});
equicord.definePlugin({
    name: "BannerChatBarTest",
    description: "Tests live chat bar onClick and global notice banner callback",
    settings,
    start() {
        this._rm = equicord.ui.chatButtons.add("quick-ping", {
            label: "Quick Ping",
            onClick: payload => {
                settings.store.clicked = payload.slot + ":" + payload.owner + ":" + payload.id;
            },
        });
        equicord.notices.show({
            color: "WARNING",
            message: "Banner test message",
            buttonText: "Acknowledge",
            callback: ({ event }) => {
                settings.store.noticeAck = event.owner + ":" + event.color;
            },
        });
    },
    stop() {
        this._rm?.();
    },
});
"##;
    settings_model::put("plugins.BannerChatBarTest.clicked", json!(""));
    settings_model::put("plugins.BannerChatBarTest.noticeAck", json!(""));
    rig.load("BannerChatBarTest", body);

    let visible = crate::plugin_api::extensions::visible_for_slot("chat_button");
    assert!(
        visible
            .iter()
            .any(|e| e.owner == "BannerChatBarTest" && e.id == "quick-ping")
    );

    // Simulate clicking the live chat bar button.
    rig.after(
        "equicord:extension-click",
        &json!({ "slot": "chat_button", "owner": "BannerChatBarTest", "id": "quick-ping" }).to_string(),
    );
    assert_eq!(
        settings_model::value("plugins.BannerChatBarTest.clicked"),
        Some(json!("chat_button:BannerChatBarTest:quick-ping"))
    );

    // Verify queued notice and simulate clicking its native action button.
    let notice = crate::plugin_api::notices::current_notice().expect("queued notice");
    assert_eq!(notice.owner, "BannerChatBarTest");
    assert_eq!(notice.button_text, "Acknowledge");
    rig.after(
        "equicord:notice-action",
        &json!({ "id": notice.id, "owner": notice.owner, "color": notice.color }).to_string(),
    );
    assert_eq!(
        settings_model::value("plugins.BannerChatBarTest.noticeAck"),
        Some(json!("BannerChatBarTest:WARNING"))
    );
    assert!(crate::plugin_api::notices::dismiss(&notice.id));

    rig.disable("BannerChatBarTest");
    assert!(
        crate::plugin_api::extensions::visible_for_slot("chat_button")
            .iter()
            .all(|e| e.owner != "BannerChatBarTest")
    );
    settings_model::put("plugins.BannerChatBarTest.clicked", json!(""));
    settings_model::put("plugins.BannerChatBarTest.noticeAck", json!(""));
    plugins::unregister("BannerChatBarTest");
}

#[test]
fn header_user_area_and_popover_onclick_dispatch() {
    let mut rig = Rig::new();
    let body = r##"
const settings = equicord.definePluginSettings({
    events: { type: equicord.OptionType.STRING, description: "recorded clicks", default: "" },
});
equicord.definePlugin({
    name: "MultiSlotUiTest",
    description: "Tests headerBar, userArea, and messagePopover onClick callbacks",
    settings,
    start() {
        const record = payload => {
            const prev = settings.store.events;
            const item = payload.slot + ":" + payload.id;
            settings.store.events = prev ? prev + "," + item : item;
        };
        this._cleanups = [
            equicord.ui.headerBar.add("hdr-btn", { label: "Hdr", onClick: record }),
            equicord.ui.userArea.add("ua-btn", { label: "UA", onClick: record }),
            equicord.ui.messagePopover.add("pop-btn", { label: "Pop", onClick: record }),
        ];
    },
    stop() {
        for (const fn of this._cleanups || []) fn();
    },
});
"##;
    settings_model::put("plugins.MultiSlotUiTest.events", json!(""));
    rig.load("MultiSlotUiTest", body);

    assert!(
        crate::plugin_api::extensions::visible_for_slot("header_bar")
            .iter()
            .any(|e| e.owner == "MultiSlotUiTest" && e.id == "hdr-btn")
    );
    assert!(
        crate::plugin_api::extensions::visible_for_slot("user_area")
            .iter()
            .any(|e| e.owner == "MultiSlotUiTest" && e.id == "ua-btn")
    );
    assert!(
        crate::plugin_api::extensions::visible_for_slot("message_popover")
            .iter()
            .any(|e| e.owner == "MultiSlotUiTest" && e.id == "pop-btn")
    );

    for (slot, id) in [
        ("header_bar", "hdr-btn"),
        ("user_area", "ua-btn"),
        ("message_popover", "pop-btn"),
    ] {
        rig.after(
            "equicord:extension-click",
            &json!({ "slot": slot, "owner": "MultiSlotUiTest", "id": id }).to_string(),
        );
    }
    assert_eq!(
        settings_model::value("plugins.MultiSlotUiTest.events"),
        Some(json!("header_bar:hdr-btn,user_area:ua-btn,message_popover:pop-btn"))
    );

    rig.disable("MultiSlotUiTest");
    for slot in ["header_bar", "user_area", "message_popover"] {
        assert!(
            crate::plugin_api::extensions::visible_for_slot(slot)
                .iter()
                .all(|e| e.owner != "MultiSlotUiTest")
        );
    }
    settings_model::put("plugins.MultiSlotUiTest.events", json!(""));
    plugins::unregister("MultiSlotUiTest");
}

#[test]
fn message_fetch_timer_keeps_the_first_load_and_discards_stale_events() {
    let mut rig = Rig::new();
    let plugin = "MessageFetchTimer";
    rig.builtin(plugin);
    let timer = || {
        crate::plugin_api::extensions::visible_for_slot("chat_button")
            .into_iter()
            .find(|entry| entry.owner == plugin)
            .map(|entry| entry.meta)
    };
    rig.after("equicord:channel-select", r#"{"channelId":"501"}"#);
    rig.after("equicord:messages-loaded", r#"{"channelId":"502"}"#);
    assert!(timer().is_none());
    rig.after("equicord:messages-loaded", r#"{"channelId":"501"}"#);
    let button = timer().unwrap();
    let display = button["node"]["children"][1]["text"].as_str().unwrap();
    assert!(display.ends_with("ms"));
    assert_eq!(button["tooltip"], format!("Messages loaded in {display} (just now)"));
    rig.after("equicord:channel-select", r#"{"channelId":"502"}"#);
    assert!(timer().is_none());
    rig.after("equicord:channel-select", r#"{"channelId":"501"}"#);
    rig.after("MESSAGE_CREATE", r#"{"channel_id":"501"}"#);
    assert_eq!(timer().unwrap(), button);
    rig.after("READY", r#"{"user":{"id":"600"}}"#);
    assert!(timer().is_none());
}

#[test]
fn hide_chat_buttons_toggles_the_wrapper_without_changing_other_buttons() {
    let mut rig = Rig::new();
    settings_model::put("plugins.HideChatButtons.open", json!(false));
    settings_model::put("plugins.HideChatButtons.color", json!(true));
    rig.builtin("TalkInReverse");
    rig.builtin("HideChatButtons");
    let visible = || crate::plugin_api::extensions::visible_for_slot("chat_button");
    let toggle = || visible().into_iter().find(|e| e.owner == "HideChatButtons");
    assert_eq!(toggle().unwrap().meta["chatBarButtonWrapper"]["open"], false);
    assert!(visible().iter().any(|e| e.owner == "TalkInReverse"));
    rig.click("chat_button", "HideChatButtons", "hide-chat-buttons", json!({}));
    let open = toggle().unwrap();
    assert_eq!(open.meta["chatBarButtonWrapper"]["open"], true);
    assert_eq!(open.meta["chatBarButtonWrapper"]["hideWhenDisabled"], true);
    assert_eq!(open.meta["color"], "danger");
    rig.disable("HideChatButtons");
    assert!(toggle().is_none());
    assert!(visible().iter().any(|e| e.owner == "TalkInReverse"));
    settings_model::remove("plugins.HideChatButtons.color");
    settings_model::remove("plugins.HideChatButtons.open");
}

#[test]
fn a_slot_button_with_on_context_menu_is_registered_as_right_clickable() {
    let mut rig = Rig::new();
    let body = r##"
equicord.definePlugin({
    name: "SlotContextMenuTest",
    description: "Registers a button with a right-click handler",
    start() {
        this._remove = equicord.ui.chatBox.add("ctx-btn", { label: "Ctx", onContextMenu() {} });
    },
    stop() {
        this._remove?.();
    },
});
"##;
    rig.load("SlotContextMenuTest", body);
    let entry = crate::plugin_api::extensions::visible_for_slot("chat_button")
        .into_iter()
        .find(|e| e.owner == "SlotContextMenuTest");
    rig.disable("SlotContextMenuTest");
    plugins::unregister("SlotContextMenuTest");
    assert_eq!(entry.map(|e| e.meta["contextMenu"].clone()), Some(json!(true)));
}

#[test]
fn a_slot_button_with_on_aux_click_is_registered_as_middle_clickable() {
    let mut rig = Rig::new();
    let body = r##"
equicord.definePlugin({
    name: "SlotAuxClickTest",
    description: "Registers a button with a middle-click handler",
    start() {
        this._remove = equicord.ui.chatBox.add("aux-btn", { label: "Aux", onAuxClick() {} });
    },
    stop() {
        this._remove?.();
    },
});
"##;
    rig.load("SlotAuxClickTest", body);
    let entry = crate::plugin_api::extensions::visible_for_slot("chat_button")
        .into_iter()
        .find(|e| e.owner == "SlotAuxClickTest");
    rig.disable("SlotAuxClickTest");
    plugins::unregister("SlotAuxClickTest");
    let meta = entry.map(|e| (e.meta["auxClick"].clone(), e.meta["contextMenu"].clone()));
    assert_eq!(meta, Some((json!(true), serde_json::Value::Null)));
}

#[test]
fn final_five_ui_slots_onclick_dispatch_and_cleanup() {
    let mut rig = Rig::new();
    let body = r##"
const settings = equicord.definePluginSettings({
    events: { type: equicord.OptionType.STRING, description: "recorded clicks", default: "" },
});
equicord.definePlugin({
    name: "FinalFiveSlotsTest",
    description: "Tests profileSections, serverList, memberList, messageDecorations, and messageAccessories",
    settings,
    start() {
        const record = payload => {
            const prev = settings.store.events;
            const item = payload.slot + ":" + payload.id;
            settings.store.events = prev ? prev + "," + item : item;
        };
        this._cleanups = [
            equicord.ui.profileSections.add("prof-sec", { title: "Info", onClick: record }),
            equicord.ui.serverList.add("srv-btn", { label: "ReadAll", onClick: record }),
            equicord.ui.memberList.add("mem-btn", { label: "Count", onClick: record }),
            equicord.ui.messageDecorations.add("msg-dec", { label: "Role", onClick: record }),
            equicord.ui.messageAccessories.add("msg-acc", { label: "Card", onClick: record }),
        ];
    },
    stop() {
        for (const fn of this._cleanups || []) fn();
    },
});
"##;
    settings_model::put("plugins.FinalFiveSlotsTest.events", json!(""));
    rig.load("FinalFiveSlotsTest", body);

    let pairs = [
        ("profile_section", "prof-sec"),
        ("server_list", "srv-btn"),
        ("member_list", "mem-btn"),
        ("message_decoration", "msg-dec"),
        ("message_accessory", "msg-acc"),
    ];
    for (slot, id) in pairs {
        assert!(
            crate::plugin_api::extensions::visible_for_slot(slot)
                .iter()
                .any(|e| e.owner == "FinalFiveSlotsTest" && e.id == id)
        );
        rig.after(
            "equicord:extension-click",
            &json!({ "slot": slot, "owner": "FinalFiveSlotsTest", "id": id }).to_string(),
        );
    }
    assert_eq!(
        settings_model::value("plugins.FinalFiveSlotsTest.events"),
        Some(json!(
            "profile_section:prof-sec,server_list:srv-btn,member_list:mem-btn,message_decoration:msg-dec,message_accessory:msg-acc"
        ))
    );

    rig.disable("FinalFiveSlotsTest");
    for (slot, _) in pairs {
        assert!(
            crate::plugin_api::extensions::visible_for_slot(slot)
                .iter()
                .all(|e| e.owner != "FinalFiveSlotsTest")
        );
    }
    settings_model::put("plugins.FinalFiveSlotsTest.events", json!(""));
    plugins::unregister("FinalFiveSlotsTest");
}

#[test]
fn plugins_see_the_outbound_opcode_names_they_always_saw() {
    const NAMED: [(u8, &str); 23] = [
        (1, "HEARTBEAT"),
        (2, "IDENTIFY"),
        (3, "PRESENCE_UPDATE"),
        (4, "VOICE_STATE_UPDATE"),
        (5, "VOICE_SERVER_PING"),
        (6, "RESUME"),
        (8, "REQUEST_GUILD_MEMBERS"),
        (13, "CALL_CONNECT"),
        (14, "LAZY_REQUEST"),
        (18, "STREAM_CREATE"),
        (19, "STREAM_DELETE"),
        (20, "STREAM_WATCH"),
        (21, "STREAM_PING"),
        (22, "STREAM_SET_PAUSED"),
        (28, "REQUEST_FORUM_UNREADS"),
        (30, "REMOTE_COMMAND"),
        (31, "REQUEST_SOUNDBOARD_SOUNDS"),
        (34, "REQUEST_LAST_MESSAGES"),
        (35, "SEARCH_RECENT_MEMBERS"),
        (37, "GUILD_SUBSCRIPTIONS_BULK"),
        (38, "GUILD_CHANNELS_RESYNC"),
        (39, "REQUEST_CHANNEL_MEMBER_COUNT"),
        (41, "UPDATE_TIME_SPENT_SESSION_ID"),
    ];
    let mut rig = Rig::new();
    let _ = crate::api::gateway::drain_queued_sends();
    rig.load(
        "TestOpcodeNames",
        r#"const seen = [];
        const note = tag => (d, frame) => {
            seen.push(`${tag}>${frame.op}:${frame.name}`);
            equicord.storage.set("seen", seen);
        };
        equicord.definePlugin({ start() {
            for (let code = 0; code <= 255; code++) {
                equicord.gateway.onSend(code, note(code));
                equicord.gateway.onSend(` ${code} `, note(`'${code}'`));
            }
            equicord.gateway.onSend(1.5, note("1.5"));
            equicord.gateway.onSend(256, note("256"));
            equicord.gateway.onSend("presence_update", note("lower"));
        } })"#,
    );
    let mut expected = Vec::new();
    for (code, name) in NAMED {
        let wire = json!({ "op": code, "d": null }).to_string();
        crate::api::gateway::outbound(wire.as_bytes()).unwrap().finish();
        rig.pump();
        expected.push(format!("{code}>{code}:{name}"));
        expected.push(format!("'{code}'>{code}:{name}"));
        if name == "PRESENCE_UPDATE" {
            expected.push(format!("lower>{code}:{name}"));
        }
    }
    crate::api::gateway::outbound(br#"{"op":7,"d":null}"#).unwrap().finish();
    rig.pump();
    for code in (0..=u8::MAX).filter(|code| NAMED.iter().all(|(named, _)| named != code)) {
        expected.push(format!("{code}>7:UNKNOWN"));
        expected.push(format!("'{code}'>7:UNKNOWN"));
    }
    expected.push("1.5>7:UNKNOWN".to_owned());
    expected.push("256>7:UNKNOWN".to_owned());
    assert_eq!(rig.storage("TestOpcodeNames")["seen"], json!(expected));
}

#[test]
fn notification_toasts_parse_their_options_and_route_clicks() {
    use crate::plugin_api::notifications::{CARDS, card};
    use std::time::Duration;

    let mut rig = Rig::new();
    CARDS.store(true, std::sync::atomic::Ordering::Relaxed);
    settings_model::put("plugins.ToastTest.seen", json!(""));
    rig.load(
        "ToastTest",
        r#"
const settings = equicord.definePluginSettings({
    seen: { type: equicord.OptionType.STRING, description: "seen", default: "" },
});
equicord.definePlugin({
    settings,
    start() {
        equicord.notifications.show({
            title: "Author in #general",
            body: "hi",
            noPersist: true,
            toast: { position: "top-right", opacity: 0.4, timeout: 2000, limit: 2 },
            onClick: () => settings.store.seen += "click ",
        });
        equicord.notifications.show({ title: "Plain", noPersist: true, toast: { opacity: 7, limit: 0 } });
    },
});
"#,
    );
    CARDS.store(false, std::sync::atomic::Ordering::Relaxed);

    let [first, second] = &card::drain()[..] else {
        panic!("two toasts queued");
    };
    assert_eq!(first.title, "Author in #general");
    assert_eq!(
        first.toast,
        Some(card::Toast {
            corner: card::Corner::TopRight,
            opacity: 0.4,
            timeout: Some(Duration::from_millis(2000)),
            limit: 2,
        })
    );
    assert_eq!(
        second.toast,
        Some(card::Toast {
            corner: card::Corner::BottomLeft,
            opacity: 1.0,
            timeout: None,
            limit: 1,
        })
    );
    rig.after(card::CLICK_EVENT, &json!({ "id": first.id }).to_string());
    assert_eq!(settings_model::value("plugins.ToastTest.seen"), Some(json!("click ")));
}

#[test]
fn notification_callbacks_round_trip() {
    use crate::plugin_api::notifications::{CARDS, card};

    let mut rig = Rig::new();
    CARDS.store(true, std::sync::atomic::Ordering::Relaxed);
    settings_model::put("plugins.NotificationTest.seen", json!(""));
    rig.load(
        "NotificationTest",
        r#"
const settings = equicord.definePluginSettings({
    seen: { type: equicord.OptionType.STRING, description: "seen", default: "" },
});
equicord.definePlugin({
    settings,
    start() {
        equicord.notifications.show({
            title: "Title",
            body: "Body",
            permanent: true,
            dismissOnClick: false,
            noPersist: true,
            onClick: () => settings.store.seen += "click ",
            onClose: () => settings.store.seen += "close ",
        });
    },
});
"#,
    );
    CARDS.store(false, std::sync::atomic::Ordering::Relaxed);

    let [card] = &card::drain()[..] else {
        panic!("one card queued");
    };
    assert_eq!((card.title.as_str(), card.body.as_str()), ("TITLE", "Body"));
    assert!(card.permanent && !card.dismiss_on_click);
    let id = json!({ "id": card.id }).to_string();
    rig.after(card::CLICK_EVENT, &id);
    rig.after(card::CLOSE_EVENT, &id);
    rig.after(card::CLICK_EVENT, &id);
    assert_eq!(
        settings_model::value("plugins.NotificationTest.seen"),
        Some(json!("click close "))
    );
}

#[test]
fn a_settings_move_the_target_refuses_keeps_the_old_value() {
    let _rig = Rig::new();
    settings_model::put("plugins.TestMove.word", json!("text"));
    let moved = json!({ "path": "plugins.TestMove.word", "value": "useQuickCss" });
    assert!(crate::plugin_api::settings::dispatch("move", &moved).is_ok());
    assert_eq!(settings_model::value("plugins.TestMove.word"), Some(json!("text")));
    assert_ne!(settings_model::value("useQuickCss"), Some(json!("text")));
}

#[test]
fn settings_api_reads_writes_watches_and_migrates_like_equicord() {
    let mut rig = Rig::new();
    settings_model::put("plugins.TestOldName.enabled", json!(true));
    settings_model::put("plugins.TestOldName.word", json!("kept"));
    settings_model::put("plugins.TestNewName.old", json!(3));
    settings_model::set("useQuickCss", true);
    rig.load(
        "TestNewName",
        r#"
        const { OptionType: T, Settings, SettingsStore } = equicord;
        equicord.migratePluginSettings("TestMissing", "TestNothing");
        equicord.migratePluginSetting("TestNewName", "count", "old");
        equicord.migratePluginSettings("TestMoved", "TestOldName");
        const settings = equicord.definePluginSettings({
            count: { type: T.NUMBER, default: 1 },
            words: { type: T.CUSTOM, default: [] },
        });
        const seen = [];
        equicord.definePlugin({ settings, start() {
            SettingsStore.addChangeListener("plugins.TestNewName.count", value => {
                seen.push(value);
                equicord.storage.set("seen", seen);
            });
            SettingsStore.addPrefixChangeListener("plugins.TestNewName", (_, path) => equicord.storage.set("path", path));
            settings.store.count = 5;
            const heard = seen.slice();
            settings.store.private = { a: [1] };
            settings.store.words.push("x");
            const words = settings.store.words;
            words.push("y");
            Settings.plugins.TestNewName.words.push("z");
            Settings.plugins.TestOther ??= { enabled: false };
            Settings.plugins.TestOther.note = "hi";
            let refused = 0;
            try { Settings.plugins.TestNewName.count = "no" } catch { refused++ }
            equicord.storage.set("out", {
                count: settings.store.count,
                private: settings.store.private,
                words: settings.store.words,
                same: settings.store.words === settings.store.words,
                plain: settings.plain.count,
                name: settings.pluginName,
                quickCss: Settings.useQuickCss,
                moved: Settings.plugins.TestMoved.word,
                old: Object.keys(Settings.plugins).includes("TestOldName"),
                other: equicord.PlainSettings.plugins.TestOther,
                refused,
                heard,
            });
        } });
        "#,
    );
    assert_eq!(
        rig.storage("TestNewName")["out"],
        json!({
            "count": 5, "private": { "a": [1] }, "words": ["x", "y", "z"], "same": true, "plain": 5, "name": "TestNewName",
            "quickCss": true, "moved": "kept", "old": false, "other": { "enabled": false, "note": "hi" },
            "refused": 1, "heard": [5],
        })
    );
    settings_model::put("plugins.TestNewName.count", json!(7));
    rig.engine.handle(Task::Setting("plugins.TestNewName.count".to_owned()));
    assert_eq!(rig.storage("TestNewName")["seen"], json!([5, 7]));
    assert_eq!(rig.storage("TestNewName")["path"], json!("plugins.TestNewName.count"));
    assert_eq!(
        settings_model::value("plugins.TestNewName.words"),
        Some(json!(["x", "y", "z"]))
    );
}

#[test]
fn data_store_and_settings_sync_round_trip_like_equicord() {
    let mut rig = Rig::new();
    rig.load(
        "TestSync",
        r#"
        const { dataStore, settingsSync, Settings } = equicord;
        equicord.definePlugin({ async start() {
            await dataStore.set("map", new Map([["a", new Set([1])]]));
            await dataStore.set("when", new Date(5));
            await dataStore.set("nothing", null);
            const map = await dataStore.get("map");
            const [when, nothing, missing] = await dataStore.getMany(["when", "nothing", "missing"]);
            await dataStore.set(7, "seven");
            await dataStore.set(["a", 1], "pair");
            const backup = await settingsSync.exportSettings({ type: "datastore", minify: true });
            await dataStore.clear();
            await dataStore.set("own", 1);
            await settingsSync.importSettings(backup, "datastore");
            await settingsSync.importSettings(JSON.stringify({ settings: { plugins: { TestUnknown: { kept: "yes" } } } }));
            const plugins = JSON.parse(await settingsSync.exportSettings({ type: "plugins" })).settings.plugins;
            let css = "";
            await settingsSync.importSettings("{}", "css").catch(err => css = err.message);
            equicord.storage.set("out", {
                map: [...map.get("a")],
                when: when.getTime(),
                nothing,
                missing: missing === undefined,
                keys: await dataStore.keys(),
                typed: [await dataStore.get(7), await dataStore.get(["a", 1]), await dataStore.get("7") ?? "none"],
                exported: JSON.parse(backup).dataStore.map(([key]) => key),
                unknown: [Settings.plugins.TestUnknown.kept, plugins.TestUnknown.kept],
                css,
                direction: settingsSync.getCloudSyncDirection(),
                url: settingsSync.getCloudUrl(),
            });
        } });
        "#,
    );
    rig.pump();
    assert_eq!(
        rig.storage("TestSync")["out"],
        json!({
            "map": [1], "when": 5, "nothing": null, "missing": true,
            "keys": [7, "map", "nothing", "own", "when", ["a", 1]],
            "typed": ["seven", "pair", "none"], "exported": [7, ["a", 1], "map", "nothing", "when"], "unknown": ["yes", "yes"], "css": "CSS missing",
            "direction": "both", "url": "https://cloud.equicord.org/",
        })
    );
}

#[test]
fn data_store_behaves_like_indexed_db() {
    let mut rig = Rig::new();
    rig.load(
        "TestIdb",
        r#"
        const { dataStore } = equicord;
        equicord.definePlugin({ async start() {
            const store = dataStore.createStore("TestIdb", "values");
            await store.clear();
            await dataStore.set("n", 0, store);
            await Promise.all([store.update("n", n => n + 1), dataStore.update("n", n => n + 1, store)]);
            await store.set("undefined", undefined);
            await store.set("values", [NaN, -Infinity, -0, 5n, /a/g, new Uint8Array([1, 2]), undefined, { gone: undefined }]);
            const [nan, inf, zero, big, regex, bytes, hole, object] = await store.get("values");
            const order = dataStore.createStore("TestIdb", "order");
            await order.clear();
            await order.setMany([["b", 1], [[2], 2], [10, 3], [new Date(1), 4], [2, 5], [[1, "a"], 6]]);
            equicord.storage.set("out", {
                n: await dataStore.get("n", store),
                undefined: [await store.get("undefined") === undefined, (await store.keys()).includes("undefined")],
                values: [
                    Number.isNaN(nan), inf === -Infinity, Object.is(zero, -0), big === 5n, String(regex),
                    bytes instanceof Uint8Array && [...bytes], hole === undefined,
                    "gone" in object && object.gone === undefined,
                ],
                keys: (await order.keys()).map(key => key instanceof Date ? "date" : key),
                order: await dataStore.values(order),
            });
        } });
        "#,
    );
    rig.pump();
    assert_eq!(
        rig.storage("TestIdb")["out"],
        json!({
            "n": 2,
            "undefined": [true, true],
            "values": [true, true, true, true, "/a/g", [1, 2], true, true],
            "keys": [2, 10, "date", "b", [1, "a"], [2]],
            "order": [5, 3, 4, 1, 6, 2],
        })
    );
}

#[test]
fn zip_preview_opens_a_deflated_text_entry() {
    let mut rig = Rig::new();
    settings_model::set("plugins.ZipPreview.enabled", true);
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name ZipPreview\n"))
        .unwrap();
    rig.load(
        "ZipPreview",
        &[
            "((equicord, fetch) => {\n",
            code,
            r#"
            })({
                ...equicord,
                native: { copyToClipboard: text => equicord.storage.set("copied", text) },
                files: {
                    ...equicord.files,
                    saveBytes: (name, data) => equicord.storage.set("saved", [name, ...data])
                },
                ui: {
                    ...equicord.ui,
                    modals: {
                        ...equicord.ui.modals,
                        confirm: options => options.onConfirm(),
                        open(options) {
                            equicord.storage.set("preview", options.body.children[0].text);
                            options.onAction("copy");
                            options.onAction("download");
                        }
                    }
                }
            }, async () => ({
                ok: true,
                bytes: () => equicord.files.zipSync({ "/notes/a.txt": new Uint8Array([104, 105]) })
            }));
            "#,
        ]
        .concat(),
    );
    let message = json!({
        "attachments": [{ "filename": "test.zip", "url": "https://cdn.discordapp.com/attachments/1/2/test.zip" }]
    });
    rig.message_accessory("ZipPreview", 1, 2, message);
    for action in ["1:2:0:toggle", "1:2:0:nav:notes", "1:2:0:file:0"] {
        rig.after(
            "equicord:extension-action",
            &json!({ "owner": "ZipPreview", "slot": "message_accessory", "id": "ZipPreview", "action": action })
                .to_string(),
        );
        rig.pump();
    }
    let result = rig.storage("ZipPreview");
    assert_eq!(result["preview"], "hi");
    assert_eq!(result["copied"], "hi");
    assert_eq!(result["saved"], json!(["a.txt", 104, 105]));
}

#[test]
fn guild_picker_dumper_zips_proxy_assets_and_skips_failed_downloads() {
    let mut rig = Rig::new();
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name GuildPickerDumper\n"))
        .unwrap();
    settings_model::set("plugins.GuildPickerDumper.enabled", true);
    rig.load("GuildPickerDumper", &[
        "((equicord, fetch) => {\n", code,
        r#"
        })({
            ...equicord,
            stores: {...equicord.stores, guild: () => ({
                name: "Lab/Test",
                emojis: [{id:"4",name:"wave",animated:true}],
                stickers: [{id:"1",name:"a",format_type:2},{id:"2",name:"b",format_type:3},{id:"3",name:"c",format_type:1}]
            })},
            files: {...equicord.files, saveBytes: (name,bytes) => equicord.storage.set(name,[...bytes])}
        }, async url => ({
            ok: url.startsWith("https://media.discordapp.net/") && !url.includes("3.png"),
            headers: {get: () => url.includes("1.png") ? "text/plain" : "application/octet-stream"},
            bytes: () => new Uint8Array([1,2])
        }));"#,
    ].concat());
    rig.pump();
    for (kind, names) in [("sticker", vec!["a_1.gif", "b_2.json"]), ("emoji", vec!["wave_4.gif"])] {
        rig.before(
            crate::plugin_api::context_menu::PATCH_EVENT,
            r#"{"navId":"guild-context","navIds":["guild-context"],"guildId":"123","children":[]}"#,
        );
        rig.click(
            "context_menu",
            "GuildPickerDumper",
            &format!("{kind}.download"),
            json!({"target":"guild-context","guildId":"123"}),
        );
        let zip: Vec<u8> =
            serde_json::from_value(rig.storage("GuildPickerDumper")[format!("Lab_Test-{kind}s.zip")].clone()).unwrap();
        assert!(zip.starts_with(b"PK\x03\x04"));
        assert_eq!(
            u16::from_le_bytes([zip[zip.len() - 12], zip[zip.len() - 11]]) as usize,
            names.len()
        );
        for name in names {
            assert!(zip.windows(name.len()).any(|bytes| bytes == name.as_bytes()));
        }
    }
    rig.disable("GuildPickerDumper");
}

#[test]
fn zip_sync_builds_a_zip_from_named_bytes() {
    let mut rig = Rig::new();
    rig.load(
        "TestZip",
        r#"
        equicord.definePlugin({ start() {
            const zip = equicord.files.zipSync({ "a.txt": new Uint8Array([104, 105]), "b.bin": new Uint8Array(0) }, { level: 0 });
            equicord.storage.set("out", [...zip]);
        } });
        "#,
    );
    rig.pump();
    let zip: Vec<u8> = serde_json::from_value(rig.storage("TestZip")["out"].clone()).unwrap();
    assert!(zip.starts_with(b"PK\x03\x04"));
    assert_eq!(&zip[zip.len() - 22..zip.len() - 18], b"PK\x05\x06");
    assert_eq!(u16::from_le_bytes([zip[zip.len() - 12], zip[zip.len() - 11]]), 2);
    assert!(zip.windows(5).any(|name| name == b"a.txt"));
}

#[test]
fn settings_imports_and_exports_carry_what_equicord_would() {
    let mut rig = Rig::new();
    crate::api::styles::set_quick_css("a {}").unwrap();
    rig.load(
        "TestBackup",
        r#"
        const { settingsSync } = equicord;
        equicord.definePlugin({ async start() {
            const empty = await settingsSync.importSettings("{}").catch(err => err.message);
            const plugins = await settingsSync.importSettings("{}", "plugins").catch(err => err.message);
            const cloud = await settingsSync.importSettings('{"dataStore":[]}', "all", true).then(() => "ok", err => err.message);
            const unsafe = await settingsSync.importSettings('{"settings":{"a":{"constructor":1}}}').catch(err => err.message);
            const full = Object.keys(JSON.parse(await settingsSync.exportSettings()));
            await settingsSync.importSettings(JSON.stringify({ quickCss: "", settings: { someFutureKey: { a: 1 }, useQuickCss: "yes" } }));
            const exported = JSON.parse(await settingsSync.exportSettings({ type: "plugins" })).settings;
            const before = settingsSync.areLocalSettingsDirty();
            settingsSync.markLocalSettingsDirty();
            const marked = settingsSync.areLocalSettingsDirty();
            settingsSync.markLocalSettingsClean();
            equicord.storage.set("out", {
                empty, plugins, cloud, unsafe, full,
                csp: await settingsSync.checkCloudUrlCsp(),
                kept: [exported.someFutureKey, exported.useQuickCss],
                dirty: [before, marked, settingsSync.areLocalSettingsDirty()],
                origin: settingsSync.getCloudUrl().origin,
            });
        } });
        "#,
    );
    rig.pump();
    assert_eq!(
        rig.storage("TestBackup")["out"],
        json!({
            "empty": "Invalid Settings. Plugin settings is required for this import try a different one.",
            "plugins": "Plugin settings missing",
            "cloud": "ok",
            "unsafe": "Unsafe Settings",
            "csp": true,
            "full": ["dataStore", "quickCss", "settings"],
            "kept": [{ "a": 1 }, "yes"],
            "dirty": [false, true, false],
            "origin": "https://cloud.equicord.org",
        })
    );
    assert_eq!(crate::api::styles::get_quick_css(), "a {}");
}

#[test]
fn a_push_takes_what_is_newer_and_sends_only_what_changed() {
    // A server that refuses an upload over a value the client has not seen, like Equicloud.
    static STORED: std::sync::Mutex<Vec<(Value, Value)>> = std::sync::Mutex::new(Vec::new());
    static SENT: std::sync::Mutex<Vec<Vec<String>>> = std::sync::Mutex::new(Vec::new());
    let mut rig = Rig::new();
    let cloud = br#"{"plugins":{"TestPushed":{"from":"cloud"}}}"#;
    let value = crate::components::settings::tabs::cloud::encode(cloud);
    STORED.lock().unwrap().push((
        json!({ "key": "settings", "version": 1, "checksum": "from desktop" }),
        json!(value),
    ));
    crate::api::rest::set_test_mock(Some(|request: &Value| {
        let mut text = r#"{"id":"45"}"#.to_owned();
        if request["path"] != "/users/@me" {
            let mut stored = STORED.lock().unwrap();
            let seen = request["body"]["client_manifest"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            let known = |entry: &Value| {
                seen.iter()
                    .any(|old| old["key"] == entry["key"] && old["version"] == entry["version"])
            };
            let downloads: Vec<Value> = stored
                .iter()
                .filter(|(entry, _)| !known(entry))
                .map(|(entry, value)| {
                    let mut download = entry.clone();
                    download["value"] = value.clone();
                    download
                })
                .collect();
            let mut errors = Vec::new();
            let mut sent = Vec::new();
            for upload in request["body"]["uploads"].as_array().into_iter().flatten() {
                sent.push(upload["key"].as_str().unwrap().to_owned());
                let at = stored.iter().position(|(entry, _)| entry["key"] == upload["key"]);
                if at.is_some_and(|at| !known(&stored[at].0)) {
                    errors.push(json!({ "key": upload["key"], "error": "Server has newer version" }));
                    continue;
                }
                let version = at.map_or(1, |at| stored[at].0["version"].as_i64().unwrap() + 1);
                let entry = json!({ "key": upload["key"], "version": version, "checksum": upload["checksum"] });
                match at {
                    Some(at) => stored[at] = (entry, upload["value"].clone()),
                    None => stored.push((entry, upload["value"].clone())),
                }
            }
            SENT.lock().unwrap().push(sent);
            let manifest: Vec<&Value> = stored.iter().map(|(entry, _)| entry).collect();
            text = json!({ "downloads": downloads, "server_manifest": manifest, "errors": errors }).to_string();
        }
        Ok(crate::api::rest::Response {
            status: 200,
            text,
            bytes: Vec::new(),
            headers: Default::default(),
        })
    }));
    std::fs::create_dir_all(rig.home.join("settings")).unwrap();
    std::fs::write(
        rig.home.join("settings").join("cloud.json"),
        r#"{"secrets":{"https://cloud.equicord.org:45":"hush"}}"#,
    )
    .unwrap();
    rig.load(
        "TestPush",
        r#"
        const { settingsSync, Settings } = equicord;
        equicord.definePlugin({ async start() {
            await Promise.all([settingsSync.putCloudSettings(true), settingsSync.putCloudSettings(true)]);
            const got = Settings.plugins.TestPushed.from;
            await settingsSync.putCloudSettings();
            equicord.storage.set("out", { got });
        } });
        "#,
    );
    for _ in 0..8 {
        rig.pump();
    }
    crate::api::rest::clear_test_mock();
    assert_eq!(rig.storage("TestPush")["out"], json!({ "got": "cloud" }));
    let sent = SENT.lock().unwrap();
    assert_eq!(*sent, [vec!["settings", "dataStore"], vec!["settings"]]);
    let log = std::fs::read_to_string(rig.home.join("equicord.log")).unwrap();
    assert!(!log.contains("Sync failed"), "{log}");
}

#[test]
fn a_backend_that_only_answers_v1_is_used_as_v1() {
    let mut rig = Rig::new();
    crate::api::rest::set_test_mock(Some(|request: &Value| {
        let path = request["path"].as_str().unwrap_or_default();
        if path.ends_with("/v2/sync") {
            return Err("reset".to_owned());
        }
        Ok(crate::api::rest::Response {
            status: if path == "/users/@me" { 200 } else { 404 },
            text: r#"{"id":"46"}"#.to_owned(),
            bytes: Vec::new(),
            headers: Default::default(),
        })
    }));
    std::fs::create_dir_all(rig.home.join("settings")).unwrap();
    std::fs::write(
        rig.home.join("settings").join("cloud.json"),
        r#"{"secrets":{"https://cloud.equicord.org:46":"hush"}}"#,
    )
    .unwrap();
    rig.load(
        "TestFallback",
        r#"
        equicord.definePlugin({ async start() {
            equicord.storage.set("out", await equicord.settingsSync.getCloudSettings());
        } });
        "#,
    );
    for _ in 0..8 {
        rig.pump();
    }
    crate::api::rest::clear_test_mock();
    assert_eq!(rig.storage("TestFallback")["out"], json!(false));
    let state = std::fs::read_to_string(rig.home.join("settings").join("cloud.json")).unwrap();
    assert!(state.contains(r#""https://cloud.equicord.org":"v1""#), "{state}");
}

#[test]
fn cloud_calls_answer_the_plugin_when_they_end() {
    let mut rig = Rig::new();
    crate::api::rest::set_test_mock(Some(|request: &Value| {
        let status = if request["path"] == "/users/@me" { 200 } else { 404 };
        Ok(crate::api::rest::Response {
            status,
            text: r#"{"id":"42"}"#.to_owned(),
            bytes: Vec::new(),
            headers: Default::default(),
        })
    }));
    std::fs::create_dir_all(rig.home.join("settings")).unwrap();
    std::fs::write(
        rig.home.join("settings").join("cloud.json"),
        r#"{"secrets":{"https://cloud.equicord.org:42":"hush"}}"#,
    )
    .unwrap();
    rig.load(
        "TestCloud",
        r#"
        const { settingsSync } = equicord;
        equicord.definePlugin({ async start() {
            const secret = await settingsSync.getAuthorization();
            const auth = await settingsSync.getCloudAuth();
            const pulled = await settingsSync.getCloudSettings();
            await settingsSync.deauthorizeCloud();
            const after = await settingsSync.getAuthorization() ?? "none";
            equicord.storage.set("out", { secret, auth, pulled, after, integrated: settingsSync.status().authenticated });
        } });
        "#,
    );
    for _ in 0..8 {
        rig.pump();
    }
    crate::api::rest::clear_test_mock();
    assert_eq!(
        rig.storage("TestCloud")["out"],
        json!({ "secret": "hush", "auth": "aHVzaDo0Mg==", "pulled": false, "after": "none", "integrated": true })
    );
}

#[test]
fn a_pull_without_force_takes_only_what_is_new() {
    let mut rig = Rig::new();
    settings_model::set("cloud.authenticated", true);
    crate::api::rest::set_test_mock(Some(|request: &Value| {
        let sync = request["path"] != "/users/@me";
        let new = request["body"]["client_manifest"].as_array().is_some_and(Vec::is_empty);
        let text = if sync {
            let downloads = if new {
                json!([{ "key": "settings", "value": "e30=" }])
            } else {
                json!([])
            };
            json!({ "downloads": downloads, "server_manifest": [{ "key": "settings", "version": 1 }] }).to_string()
        } else {
            r#"{"id":"43"}"#.to_owned()
        };
        Ok(crate::api::rest::Response {
            status: 200,
            text,
            bytes: Vec::new(),
            headers: Default::default(),
        })
    }));
    std::fs::create_dir_all(rig.home.join("settings")).unwrap();
    std::fs::write(
        rig.home.join("settings").join("cloud.json"),
        r#"{"secrets":{"https://cloud.equicord.org:43":"hush"}}"#,
    )
    .unwrap();
    rig.load(
        "TestPull",
        r#"
        const { settingsSync } = equicord;
        equicord.definePlugin({ async start() {
            const first = await settingsSync.getCloudSettings(false);
            const again = await settingsSync.getCloudSettings();
            const forced = await settingsSync.getCloudSettings(false, true);
            equicord.storage.set("out", { first, again, forced });
        } });
        "#,
    );
    for _ in 0..8 {
        rig.pump();
    }
    crate::api::rest::clear_test_mock();
    assert_eq!(
        rig.storage("TestPull")["out"],
        json!({ "first": true, "again": false, "forced": true })
    );
    let log = std::fs::read_to_string(rig.home.join("equicord.log")).unwrap();
    let toasts: Vec<&str> = log.lines().filter(|line| line.contains("notification[")).collect();
    assert_eq!(toasts.len(), 1, "{toasts:?}");
    assert!(toasts[0].contains("up to date"), "{toasts:?}");
}

#[test]
fn an_old_backend_older_than_the_last_sync_needs_force() {
    let mut rig = Rig::new();
    crate::api::rest::set_test_mock(Some(|request: &Value| {
        Ok(crate::api::rest::Response {
            status: 200,
            text: r#"{"id":"44"}"#.to_owned(),
            bytes: miniz_oxide::deflate::compress_to_vec(br#"{"settings":{}}"#, 6),
            headers: [("etag".to_owned(), "1".to_owned())]
                .into_iter()
                .filter(|_| request["path"] != "/users/@me")
                .collect(),
        })
    }));
    std::fs::create_dir_all(rig.home.join("settings")).unwrap();
    std::fs::write(
        rig.home.join("settings").join("cloud.json"),
        r#"{"secrets":{"https://cloud.equicord.org:44":"hush"},"versions":{"https://cloud.equicord.org":"v1"},"seenVersion":5}"#,
    )
    .unwrap();
    rig.load(
        "TestOldPull",
        r#"
        const { settingsSync } = equicord;
        equicord.definePlugin({ async start() {
            const kept = await settingsSync.getCloudSettings(false);
            const forced = await settingsSync.getCloudSettings(false, true);
            equicord.storage.set("out", { kept, forced });
        } });
        "#,
    );
    for _ in 0..8 {
        rig.pump();
    }
    crate::api::rest::clear_test_mock();
    assert_eq!(
        rig.storage("TestOldPull")["out"],
        json!({ "kept": false, "forced": true })
    );
}

#[test]
fn plain_writes_are_quiet_and_bigint_and_ui_elements_read_like_equicord() {
    let mut rig = Rig::new();
    rig.load(
        "TestPlain",
        r#"
        const { OptionType: T, Settings, SettingsStore, settingsSync } = equicord;
        const changed = [];
        const settings = equicord.definePluginSettings({
            big: { type: T.BIGINT, default: "5" },
            word: { type: T.STRING, default: "a" },
        });
        equicord.definePlugin({ settings, async start() {
            const heard = [];
            SettingsStore.addGlobalChangeListener((_, path) => heard.push(path));
            settings.plain.word = "b";
            equicord.PlainSettings.plugins.TestPlain.extra = "c";
            const unknown = Settings.uiElements.chatBarButtons.TestNobody?.enabled ?? "none";
            Settings.plugins.TestGone = { a: 1, b: 2 };
            Settings.plugins.TestGone = { b: 3 };
            const quiet = heard.filter(path => path.startsWith("plugins.TestPlain")).length;
            await settingsSync.importSettings(JSON.stringify({ settings: { uiElements: { messagePopoverButtons: { TestHidden: { enabled: false } } } } }));
            const exported = JSON.parse(await settingsSync.exportSettings()).settings;
            settings.store.big += 1n;
            equicord.storage.set("out", {
                word: settings.store.word,
                extra: settings.store.extra,
                quiet,
                unknown,
                gone: Object.keys(Settings.plugins.TestGone),
                imported: Settings.uiElements.messagePopoverButtons.TestHidden.enabled,
                exported: exported.uiElements.messagePopoverButtons.TestHidden.enabled,
                online: exported.enableOnlineThemes,
                big: [typeof settings.store.big, String(settings.store.big)],
            });
        } });
        "#,
    );
    rig.pump();
    assert_eq!(
        rig.storage("TestPlain")["out"],
        json!({
            "word": "b", "extra": "c", "quiet": 0, "unknown": "none", "gone": ["b"],
            "imported": false, "exported": false, "online": true, "big": ["bigint", "6"],
        })
    );
}

#[test]
fn the_plugin_manager_reads_other_plugins_and_setting_checks_like_equicord() {
    let mut rig = Rig::new();
    rig.load("TestManaged", "equicord.definePlugin({});");
    rig.load(
        "TestManager",
        r#"
        const { PluginManager: pm, OptionType: T } = equicord;
        const settings = equicord.definePluginSettings({
            shown: { type: T.BOOLEAN, default: false },
            secret: { type: T.BOOLEAN, default: false, hidden() { return !this.store.shown; } },
        });
        const hiddenOnly = equicord.definePluginSettings({ a: { type: T.BOOLEAN, hidden: true } });
        equicord.definePlugin({ settings, start() {
            const other = pm.plugins.TestManaged;
            equicord.Settings.plugins.TestManaged.enabled = false;
            equicord.storage.set("out", {
                listed: Object.keys(pm.plugins).includes("TestManaged"),
                has: ["TestManaged" in pm.plugins, "TestNobody" in pm.plugins],
                other: [other.started, other.required, pm.isPluginEnabled("TestManaged"), pm.isPluginRequired("TestManaged")],
                self: [pm.plugins.TestManager.started, pm.isPluginEnabled("TestManager")],
                missing: [pm.plugins.TestNobody ?? null, pm.isPluginEnabled("TestNobody")],
                checks: [pm.isSettingHidden(settings, settings.def.secret), pm.isSettingDisabled(settings, settings.def.shown)],
                visible: [pm.hasAnyVisibleSettings({ settings }), pm.hasAnyVisibleSettings({ settings: hiddenOnly }), pm.hasAnyVisibleSettings({})],
                restart: pm.pluginRequiresRestart(other),
            });
        } });
        "#,
    );
    assert_eq!(
        rig.storage("TestManager")["out"],
        json!({
            "listed": true,
            "has": [true, false],
            "other": [true, false, false, false],
            "self": [true, true],
            "missing": [null, false],
            "checks": [true, false],
            "visible": [true, false, false],
            "restart": false,
        })
    );
}

#[test]
fn the_plugin_manager_starts_and_stops_plugins_through_their_enabled_setting() {
    let mut rig = Rig::new();
    rig.load("TestToggled", "equicord.definePlugin({});");
    rig.load(
        "TestToggler",
        r#"
        const { PluginManager: pm, SettingsStore } = equicord;
        equicord.definePlugin({ start() {
            const heard = [];
            SettingsStore.addGlobalChangeListener((root, path) => heard.push([typeof root, path]));
            SettingsStore.markAsChanged();
            equicord.storage.set("out", {
                start: pm.startPlugin("TestToggled"),
                stop: [pm.stopPlugin(pm.plugins.TestToggled), equicord.Settings.plugins.TestToggled.enabled],
                missing: pm.stopPlugin("TestNobody"),
                deps: pm.startDependenciesRecursive(pm.plugins.TestToggled),
                heard: heard[0],
            });
        } });
        "#,
    );
    assert_eq!(
        rig.storage("TestToggler")["out"],
        json!({
            "start": false,
            "stop": [true, false],
            "missing": false,
            "deps": { "restartNeeded": false, "failures": [] },
            "heard": ["object", ""],
        })
    );
}

#[test]
fn settings_answer_for_hidden_disabled_placeholder_and_is_valid() {
    let mut rig = Rig::new();
    rig.load(
        "TestChecks",
        r#"
        const { OptionType: T } = equicord;
        const settings = equicord.definePluginSettings({
            word: { type: T.STRING, default: "a", displayName: "The Word", placeholder: "type", isValid: v => v !== "no" || "Not that one" },
            plain: { type: T.STRING, default: "" },
            count: { type: T.NUMBER, default: 1, min: 1, max: 5 },
            big: { type: T.BIGINT, default: "1", isValid: v => typeof v === "bigint" },
            off: { type: T.BOOLEAN, default: false, disabled() { return this.store.word === "a"; } },
            secret: { type: T.BOOLEAN, default: false, hidden() { return this.store.word === "a"; } },
        }, { plain: { isValid: () => false } });
        equicord.definePlugin({ settings });
        "#,
    );
    let mut ask = |check: Option<(&str, &str)>| {
        let (reply, answer) = sync_channel(1);
        rig.engine.handle(Task::CheckSettings {
            plugin: "TestChecks".to_owned(),
            check: check.map(|(key, value)| (key.to_owned(), value.to_owned())),
            deadline: Instant::now() + BEFORE_LIMIT,
            reply,
        });
        answer.recv().unwrap()
    };
    let states: Value = serde_json::from_str(&ask(None).unwrap()).unwrap();
    assert_eq!(
        states["word"],
        json!({ "hidden": false, "disabled": false, "placeholder": "type" })
    );
    assert_eq!(states["off"], json!({ "hidden": false, "disabled": true }));
    assert_eq!(states["secret"], json!({ "hidden": true, "disabled": false }));
    for (key, value, error) in [
        ("word", r#""yes""#, None),
        ("word", r#""no""#, Some("Not that one")),
        ("plain", r#""x""#, Some("Invalid input provided")),
        ("count", "3", None),
        ("count", "9", Some("Value must be between 1 and 5")),
        ("big", r#""12""#, None),
        ("big", r#""twelve""#, Some("Invalid input provided")),
        ("off", "true", Some("")),
    ] {
        assert_eq!(ask(Some((key, value))).as_deref(), error, "{key} {value}");
    }
    let word = plugins::all()
        .into_iter()
        .find(|plugin| plugin.name == "TestChecks")
        .and_then(|plugin| plugin.settings.iter().find(|setting| setting.key.ends_with(".word")))
        .unwrap();
    assert_eq!(word.label, "The Word");
}

#[test]
fn nickname_icons_use_profile_identity_and_keep_priority_order_after_replacement() {
    use crate::plugin_api::nickname_icons::{test_age_profile, test_icons};

    let mut rig = Rig::new();
    rig.load(
        "TestNicknameIcons",
        r#"
            const { definePlugin, ui } = equicord;
            const { addNicknameIcon, removeNicknameIcon } = ui.nicknameIcons;
            let finishSlow;
            let slowCalls = 0;
            definePlugin({
                renderNicknameIcon: ({ userId }) => "declarative:" + userId,
                start() {
                    addNicknameIcon("first", () => "original", 10);
                    addNicknameIcon("second", async () => "async", 10);
                    addNicknameIcon("first", () => "replacement", 10);
                    addNicknameIcon("broken", () => { throw Error("fixture"); }, 30);
                    addNicknameIcon("absent", () => null, 20);
                    addNicknameIcon("inline", () => ["first inline", [null, "second inline"]], Infinity);
                    addNicknameIcon("last", () => "last", -Infinity);
                    addNicknameIcon("slow", () => new Promise(resolve => {
                        const call = ++slowCalls;
                        finishSlow = () => resolve("slow:" + call);
                    }));
                },
                gateway: {
                    REMOVE_TEST_NICKNAME_ICON: () => removeNicknameIcon("first"),
                    FINISH_TEST_NICKNAME_ICON: () => finishSlow(),
                },
            });
        "#,
    );

    let user = 848339671629299742;
    assert!(test_icons(user).is_empty());
    rig.pump();
    let icons = test_icons(user);
    let labels = |icons: &[(String, String, Value)]| {
        icons
            .iter()
            .map(|(_, _, node)| node["text"].as_str().unwrap_or_default().to_owned())
            .collect::<Vec<_>>()
    };
    let (_, id, inline) = &icons[0];
    assert_eq!(id, "inline");
    assert_eq!(inline["type"], "row");
    assert_eq!(inline["children"][0]["text"], "first inline");
    assert_eq!(inline["children"][1]["type"], "row");
    assert_eq!(inline["children"][1]["children"][0]["text"], "second inline");
    assert_eq!(
        labels(&icons[1..]),
        ["replacement", "async", "declarative:848339671629299742", "last"]
    );

    test_age_profile(user, std::time::Duration::from_secs(3));
    test_icons(user);
    rig.pump();
    rig.after("FINISH_TEST_NICKNAME_ICON", "{}");
    rig.pump();
    assert_eq!(
        labels(&test_icons(user)[1..]),
        [
            "replacement",
            "async",
            "declarative:848339671629299742",
            "slow:1",
            "last"
        ]
    );

    rig.after("REMOVE_TEST_NICKNAME_ICON", "{}");
    assert!(test_icons(user).is_empty());
    rig.pump();
    assert_eq!(
        labels(&test_icons(user)[1..]),
        ["async", "declarative:848339671629299742", "last"]
    );

    rig.disable("TestNicknameIcons");
    assert!(test_icons(user).is_empty());
}

#[test]
fn unmodified_keybinds_require_known_non_text_focus() {
    let mut rig = Rig::new();
    plugins::natives::register("openExternal", |_| Ok(Value::Null));
    plugins::natives::register("showToast", |_| Ok(Value::Null));
    settings_model::set("plugins.RandomVoice.keybindEnabled", true);
    rig.builtin("RandomVoice");
    rig.ui_action("RandomVoice", "keybind", "record-keybind", None);
    rig.before("equicord:keydown", r#"{"key":"r"}"#);
    assert_eq!(rig.storage("RandomVoice")["keybind"], json!(["R"]));
    rig.builtin("ChannelTabs");
    rig.pump();
    rig.before(
        "equicord:context-menu-patch",
        r#"{"navId":"channel-context","navIds":["channel-context"],"channelId":"123","children":[]}"#,
    );
    rig.click(
        "context_menu",
        "ChannelTabs",
        "open-link-in-tab",
        json!({"target":"channel-context","channelId":"123"}),
    );
    for key in ["r", "1"] {
        for focus in [Value::Null, json!(true), json!(false)] {
            let data =
                json!({"key": key, "textInputFocused": focus, "ctrl":false,"alt":false,"meta":false,"shift":false});
            assert_eq!(
                matches!(rig.before("equicord:keydown", &data.to_string()), Some(Verdict::Drop)),
                focus == false,
                "{key} {focus}"
            );
        }
    }
    for key in ["0", "2"] {
        let data = json!({"key":key,"textInputFocused":false});
        assert!(matches!(
            rig.before("equicord:keydown", &data.to_string()),
            Some(Verdict::Pass)
        ));
    }
}

#[test]
fn timezones_picker_searches_saves_and_clears_a_local_zone() {
    use crate::api::state;
    use crate::plugin_api::{extensions, message_accessories};
    let mut rig = Rig::new();
    state::reset();
    plugins::natives::register("resolveTimeZone", plugins::natives::resolve_time_zone);
    settings_model::set("plugins.Timezones.enabled", true);
    settings_model::set("plugins.Timezones.useDatabase", false);
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name Timezones\n"))
        .unwrap();
    rig.load("Timezones",&[
        "((equicord) => {\n",code,r#"
        })({...equicord,
            dataStore:{...equicord.dataStore,get:async () => ({}),set:async (key,value) => equicord.storage.set(key,value)},
            ui:{...equicord.ui,modals:{...equicord.ui.modals,open(options) {
                Promise.resolve().then(() => {
                    if (options.footer?.length) options.onAction("clear");
                    else {
                        options.onAction("search","new york");
                        options.onAction(equicord.storage.get("picker").children[1].children[0].action);
                    }
                });
                return {close:options.onClose,update:next => equicord.storage.set("picker",next.body)};
            }}}
        });
        "#,
    ].concat());
    rig.pump();
    let user = "200000000000000000";
    let menu = json!({"navId":"user-context","navIds":["user-context"],"userId":user,"children":[]});
    let click = |rig: &mut Rig| {
        rig.before("equicord:context-menu-patch", &menu.to_string());
        rig.click(
            "context_menu",
            "Timezones",
            "set-timezone",
            json!({"target":"user-context","userId":user}),
        );
    };
    click(&mut rig);
    let data = rig.storage("Timezones");
    assert_valid_ui_node(&data["picker"], "Timezones");
    assert_eq!(data["timezones-local-map"][user], "America/New_York");
    state::ingest(
        "MESSAGE_CREATE",
        &json!({"id":"42","channel_id":"23","author":{"id":user},"timestamp":"2024-01-01T01:00:00Z"}).to_string(),
    );
    let slot = "message_decoration";
    let render = || message_accessories::resolve_nodes(slot, 23, 42, extensions::visible_for_slot(slot));
    render();
    rig.pump();
    let nodes = render();
    let tooltip = &nodes[0].meta["node"]["tooltip"];
    assert!(tooltip.as_str().unwrap().contains("2023"), "{tooltip}");
    click(&mut rig);
    assert_eq!(rig.storage("Timezones")["timezones-local-map"], json!({}));
    settings_model::remove("plugins.Timezones.useDatabase");
    state::reset();
}

#[test]
fn timezones_shows_local_or_the_remote_time_and_offset_for_known_profiles() {
    use crate::plugin_api::profile_sections::test_sections;

    let mut rig = Rig::new();
    plugins::natives::register("resolveTimeZone", plugins::natives::resolve_time_zone);
    settings_model::set("plugins.Timezones.enabled", true);
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name Timezones\n"))
        .unwrap();
    rig.load(
        "Timezones",
        &[
            "((fetch) => {\n",
            code,
            r#"
            })(async () => ({ ok: true, json: async () => ({
                "848339671629299742": { timezone: Intl.DateTimeFormat().resolvedOptions().timeZone },
                "2251799813685248": { timezone: Intl.DateTimeFormat().resolvedOptions().timeZone === "Etc/GMT+3" ? "Etc/GMT+4" : "Etc/GMT+3" }
            }) }));
            "#,
        ]
        .concat(),
    );
    let user = 848339671629299742;
    assert!(test_sections(user, false).is_empty());
    rig.pump();
    let rows = test_sections(user, false);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1, "timezones-profile");
    let node = &rows[0].2;
    assert!(node.get("action").is_none());
    assert_eq!(node["text"], "local");
    assert!(node["tooltip"].as_str().unwrap().contains(" at "));
    let remote = 1 << 51;
    assert!(test_sections(remote, false).is_empty());
    rig.pump();
    let rows = test_sections(remote, false);
    let label = rows[0].2["text"].as_str().unwrap();
    let tooltip = rows[0].2["tooltip"].as_str().unwrap();
    assert!(
        tooltip.contains(", ") && tooltip.ends_with(label.split(" GMT").next().unwrap()),
        "{tooltip}"
    );
    assert!(
        label.contains(':') && (label.ends_with(" GMT-3") || label.ends_with(" GMT-4")),
        "{label}"
    );
    let unknown = 1 << 50;
    assert!(test_sections(unknown, false).is_empty());
    rig.pump();
    assert!(test_sections(unknown, false).is_empty());
}

#[test]
fn reviewdb_checks_moderation_actions_and_unblocks_from_settings() {
    let mut rig = Rig::new();
    settings_model::set("plugins.ReviewDB.enabled", true);
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name ReviewDB\n"))
        .unwrap();
    rig.load("ReviewDB", &[
        r#"
        let viewer = "10";
        const writes = [];
        equicord.storage.set("reviewdbTokensByUser", {"10":"mock"});
        ((equicord,fetch) => {
        "#,
        code,
        r#"
        })({
            ...equicord,
            native: {...equicord.native, showToast() {}},
            stores: {...equicord.stores, me: () => ({id:viewer}), blocked: () => []},
            ui: {...equicord.ui, modals: {...equicord.ui.modals, open(options) {
                const blocks = options.title === "Blocked Users";
                const name = blocks ? "blocks" : "reviews";
                equicord.storage.set(name,options.body);
                Promise.resolve().then(async () => {
                    if (blocks) {
                        await options.onAction("98");
                        await options.onAction("20");
                        return;
                    }
                    for (const action of ["Delete:3","confirm","Report:4","confirm","Report:1","cancel","confirm","Report:1","confirm",
                        "Delete:4","confirm","Block:1","confirm","Delete:2"]) await options.onAction(action);
                    viewer = "99";
                    await options.onAction("confirm");
                    viewer = "10";
                });
                return {update: ({body}) => equicord.storage.set(name+"Updated",body)};
            }}}
        }, async (url,options = {}) => {
            const path = String(url).split("/reviewdb")[1].split("?")[0];
            let body = {};
            if (options.method && options.method !== "GET") {
                writes.push([options.method,path,JSON.parse(options.body)]);
                equicord.storage.set("writes",writes);
            } else if (path === "/blocks") {
                body = [{discordID:"20",username:"Blocked"}];
            } else if (path.endsWith("/reviews")) {
                body = {reviewCount:3,reviews:[
                    {id:1,comment:"other",sender:{discordID:"20",username:"Other"}},
                    {id:2,comment:"remaining",sender:{discordID:"21",username:"Visible"}},
                    {id:3,type:3,comment:"warning",sender:{discordID:"22",username:"System"}},
                    {id:4,comment:"mine",sender:{discordID:"10",username:"Me"}}
                ]};
            }
            return {ok:true,json:async () => body};
        });
        "#,
    ].concat());
    rig.after(
        "equicord:extension-click",
        r#"{"slot":"profile_collection","owner":"ReviewDB","action":"10"}"#,
    );
    rig.pump();
    let saved = rig.storage("ReviewDB");
    assert_eq!(
        saved["writes"],
        json!([
            ["PUT","/reports",{"reviewid":1}],
            ["DELETE","/users/4/reviews",{"reviewid":4}],
            ["PATCH","/blocks",{"action":"block","discordId":"20"}]
        ])
    );
    let updated = saved["reviewsUpdated"].to_string();
    assert!(
        updated.contains("remaining")
            && updated.contains("confirm")
            && !updated.contains("other")
            && !updated.contains("mine")
    );
    assert_eq!(
        crate::api::datastore::get(None, "ReviewDB_blockedUsers_10"),
        Some(json!(["20"]))
    );
    rig.ui_action("ReviewDB", "buttons", "blocks", None);
    rig.pump();
    let saved = rig.storage("ReviewDB");
    assert_eq!(saved["writes"].as_array().unwrap().len(), 4);
    assert_eq!(
        saved["writes"][3],
        json!(["PATCH","/blocks",{"action":"unblock","discordId":"20"}])
    );
    assert_eq!(saved["blocksUpdated"]["text"], "No blocked users.");
    assert_eq!(
        crate::api::datastore::get(None, "ReviewDB_blockedUsers_10"),
        Some(json!([]))
    );
}

#[test]
fn reviewdb_shows_photos_and_keeps_the_viewers_review_outside_the_scroll() {
    let mut rig = Rig::new();
    settings_model::set("plugins.ReviewDB.enabled", true);
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name ReviewDB\n"))
        .unwrap();
    rig.load(
        "ReviewDB",
        &[
            "((equicord, fetch) => {\n",
            code,
            r#"
            })({
                ...equicord,
                stores: { ...equicord.stores, me: () => ({ id: "848339671629299742", username: "thororen" }) },
                ui: {
                    ...equicord.ui,
                    modals: {
                        ...equicord.ui.modals,
                        open(options) {
                            equicord.storage.set("body", options.body);
                            Promise.resolve().then(async () => {
                                await options.onAction("draft", "hello");
                                await options.onAction("emojis");
                                await options.onAction("emoji:🔥");
                            });
                            return { update: ({ body }) => equicord.storage.set("updated", body) };
                        }
                    }
                }
            }, async () => ({
                ok: true,
                json: async () => ({ reviewCount: 2, reviews: [
                    { id: 2, score: -4, comment: "hello", sender: { username: "nobody", discordID: "1", profilePhoto: "https://example.com/photo.png" } },
                    { id: 3, score: 1, comment: "mine", sender: { username: "thororen", discordID: "848339671629299742" } }
                ] })
            }));
            "#,
        ]
        .concat(),
    );
    rig.after(
        "equicord:extension-click",
        r#"{"slot":"profile_collection","owner":"ReviewDB","action":"1"}"#,
    );
    rig.pump();
    let result = rig.storage("ReviewDB");
    let body = &result["body"]["children"];
    let rows = body[0]["children"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["children"][0]["src"], "https://example.com/photo.png");
    assert_eq!(rows[0]["children"][2]["text"], "-4");
    assert_eq!(rows[0]["children"][3]["children"][0]["action"], "up:2");
    assert_eq!(body[1]["children"][0]["children"][1]["children"][1]["text"], "mine");
    assert_eq!(body[1]["children"][1]["children"][1]["action"], "emojis");
    assert_eq!(body[1]["children"][1]["children"][2]["label"], "Update");
    let editor = &result["updated"]["children"][1]["children"][1]["children"][0];
    assert_eq!(editor["children"][0]["value"], "hello🔥");
}

#[test]
fn profile_collections_hide_empty_songs_and_system_only_reviews() {
    use crate::plugin_api::profile_sections::test_sections;

    let mut rig = Rig::new();
    for name in ["SongSpotlight", "ReviewDB"] {
        settings_model::set(&format!("plugins.{name}.enabled"), true);
        let (_, code) = BUILTIN
            .iter()
            .find(|(_, code)| code.starts_with(&format!("// @name {name}\n")))
            .unwrap();
        rig.load(
            name,
            &[
                "((equicord, fetch) => {\n",
                code,
                r#"
            })({
                ...equicord,
                stores: { ...equicord.stores, me: () => ({ id: "848339671629299742", username: "thororen" }) }
            }, async () => ({ ok: true, json: async () => ({ reviewCount: 0, reviews: [{ type: 3 }] }) }));
            "#,
            ]
            .concat(),
        );
    }
    let user = 848339671629299742;
    assert!(test_sections(user, false).is_empty());
    rig.pump();
    assert!(test_sections(user, false).is_empty());
}

#[test]
fn song_spotlight_limits_popout_cards_and_shows_the_full_profile_list() {
    use crate::components::settings::tabs::plugins::dispatch_ext_action;
    use crate::plugin_api::profile_sections::{select_tab, test_modal_sections, test_sections, test_tabs};
    let mut rig = Rig::new();
    let plugin = "SongSpotlight";
    settings_model::set("plugins.SongSpotlight.enabled", true);
    settings_model::set("plugins.SongSpotlight.collapseSongList", false);
    settings_model::put("plugins.SongSpotlight.profileSongsLimit", json!(1));
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name SongSpotlight\n"))
        .unwrap();
    rig.load(plugin,&[r#"
        const players = [];
        equicord.gateway.on("test:end", ({index}) => players[index].onEnded());
        equicord.gateway.on("test:error", () => players.at(-1).onError(new Error("offline")));
        ((equicord, fetch) => {
    "#,code,r#"
        })({
            ...equicord,
            native:{...equicord.native,
                showToast:message => equicord.storage.set("toast",message),
                openExternal:url => equicord.storage.set("opened",url)
            },
            audio:{...equicord.audio, playAudio(url, options) {
                players.push(options);
                return {stop(){},delete(){}};
            }}
        },async url => ({ok:true,headers:{get:()=>null},json:async()=>url.includes("/api/data/")
            ? ["https://music.apple.com/song/12","https://music.apple.com/song/34","invalid"]
            : {results:[{trackName:"Test",artistName:"Example",artworkUrl100:"https://example.org/art.png",previewUrl:"https://example.org/preview"}]}}));
    "#].concat());
    let user = 123456789012345678;
    test_sections(user, false);
    rig.pump();
    let rows = test_sections(user, false);
    let children = &rows[0].2["children"];
    assert_eq!(children[1]["children"][0]["src"], "https://example.org/art.png");
    assert_eq!(children[1]["children"][1]["children"][0]["text"], "Test");
    assert_eq!(
        children[1]["children"][2]["action"],
        "preview:https://music.apple.com/song/12"
    );
    assert_eq!(children[2]["action"], user.to_string());
    test_tabs(user);
    rig.pump();
    assert!(test_modal_sections(user).is_empty());
    select_tab(user, Some((plugin, plugin)));
    rig.pump();
    let full = test_tabs(user).0;
    assert_eq!(full[0].0, "Song Spotlight");
    let cover = &full[0].1["children"][0]["children"][0];
    assert_eq!(
        cover["children"][0],
        json!({"type":"image","src":"https://example.org/art.png","size":40,"radius":5})
    );
    assert_eq!(
        full[0].1["children"][1]["children"][3]["action"],
        "open:https://music.apple.com/song/34"
    );
    let id = json!([user, plugin]).to_string();
    dispatch_ext_action("profile_tab", plugin, &id, cover["action"].as_str().unwrap(), None);
    rig.pump();
    assert_eq!(rig.storage(plugin)["opened"], "https://music.apple.com/song/12");
    for index in [0, 1] {
        let action = full[0].1["children"][index]["children"][2]["action"].as_str().unwrap();
        dispatch_ext_action("profile_tab", plugin, &id, action, None);
        rig.pump();
        let tabs = test_tabs(user).0;
        assert_eq!(tabs[0].1["children"][index]["children"][2]["icon"], "icons/Stop.svg");
    }
    for (index, icon) in [(0, "icons/Stop.svg"), (1, "icons/Play.svg")] {
        rig.after("test:end", &json!({"index":index}).to_string());
        rig.pump();
        assert_eq!(test_tabs(user).0[0].1["children"][1]["children"][2]["icon"], icon);
    }
    let action = full[0].1["children"][0]["children"][2]["action"].as_str().unwrap();
    for tooltip in ["Stop preview", "Play preview", "Stop preview"] {
        dispatch_ext_action("profile_tab", plugin, &id, action, None);
        rig.pump();
        assert_eq!(test_tabs(user).0[0].1["children"][0]["children"][2]["tooltip"], tooltip);
    }
    rig.after("test:error", "{}");
    rig.pump();
    assert_eq!(
        test_tabs(user).0[0].1["children"][0]["children"][2]["icon"],
        "icons/Play.svg"
    );
    assert_eq!(rig.storage(plugin)["toast"], "Failed to play song preview!");
    settings_model::write_quiet("plugins.SongSpotlight.profileSongsLimit", None);
}

#[test]
fn song_spotlight_menus_stage_additions_and_confirm_removals() {
    use crate::plugin_api::extensions::visible_for_slot;
    use crate::plugin_api::profile_sections::{dispatch_tab_action, select_tab, test_tabs};

    let mut rig = Rig::new();
    let plugin = "SongSpotlight";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name SongSpotlight\n"))
        .unwrap();
    settings_model::set("plugins.SongSpotlight.enabled", true);
    rig.load(
        plugin,
        &[
            r#"
            let confirm;
            equicord.gateway.on("test:confirm", () => confirm());
            ((equicord, fetch) => {
            "#,
            code,
            r#"
            })({
                ...equicord,
                stores: { ...equicord.stores, me: () => ({id:"848339671629299742"}) },
                native: { ...equicord.native,
                    copyToClipboard(text) { equicord.storage.set("copy",text); return true; },
                    showToast(message) { equicord.storage.set("toast",message); }
                },
                ui: { ...equicord.ui,
                    modals: { ...equicord.ui.modals,
                        open({body}) { equicord.storage.set("opened",body); },
                        confirm({onConfirm}) { confirm = onConfirm; }
                    }
                }
            }, async () => ({ok:true,headers:{get:()=>null},json:async()=>["https://example.org/a.mp3"]}));
            "#,
        ]
        .concat(),
    );
    let me = 848339671629299742;
    let other = 1 << 50;
    let url = "https://example.org/a.mp3";
    for user in [other, me] {
        test_tabs(user);
        rig.pump();
        select_tab(user, Some((plugin, plugin)));
        rig.pump();
    }
    let other_id = json!([other, plugin]).to_string();
    let tabs = test_tabs(other).0;
    let action = tabs[0].1["children"][0]["contextAction"].as_str().unwrap();
    dispatch_tab_action(plugin, &other_id, action, None, None);
    dispatch_tab_action(
        plugin,
        &other_id,
        "menu:https://example.org/stale.mp3",
        None,
        Some([1.0, 2.0]),
    );
    rig.pump();
    assert!(visible_for_slot("window_menu").is_empty());
    dispatch_tab_action(plugin, &other_id, action, None, Some([11.0, 22.0]));
    rig.pump();
    let menu = visible_for_slot("window_menu").pop().unwrap();
    assert_eq!(menu.meta["x"], 11);
    assert_eq!(menu.meta["y"], 22);
    assert_eq!(menu.meta["menu"][0]["id"], "copy-link");
    assert_eq!(menu.meta["menu"][1]["id"], "add-song");
    let click = |rig: &mut Rig, item: &str| {
        let event = json!({"slot":"window_menu","owner":plugin,"id":menu.id,"item":item});
        rig.after("equicord:extension-menu", &event.to_string());
        rig.pump();
    };
    click(&mut rig, "copy-link");
    assert_eq!(rig.storage(plugin)["copy"], url);
    assert_eq!(rig.storage(plugin)["toast"], "Copied song link.");
    click(&mut rig, "add-song");
    assert_eq!(
        rig.storage(plugin)["opened"],
        json!({"type":"plugin_settings","name":plugin})
    );
    assert!(rig.storage(plugin)["songs"].is_null());
    assert_eq!(rig.render_ui(plugin, "manager").unwrap()["children"][2]["value"], url);
    rig.ui_action(plugin, "manager", "add-song", None);
    rig.pump();
    assert_eq!(rig.storage(plugin)["songs"], json!([url]));
    click(&mut rig, "add-song");
    assert_eq!(rig.storage(plugin)["toast"], "Song is already in your Spotlight.");
    let own_id = json!([me, plugin]).to_string();
    let own = test_tabs(me).0;
    let remove = own[0].1["children"][0]["contextAction"].as_str().unwrap();
    dispatch_tab_action(plugin, &own_id, remove, None, Some([33.0, 44.0]));
    rig.pump();
    let personal = visible_for_slot("window_menu").pop().unwrap();
    assert_eq!(personal.meta["menu"][1]["id"], "remove-song");
    assert_eq!(personal.meta["x"], 33);
    assert_eq!(personal.meta["y"], 44);
    click(&mut rig, "remove-song");
    assert_eq!(rig.storage(plugin)["songs"], json!([url]));
    rig.ui_action(plugin, "manager", "add-song", Some("https://example.org/b.mp3"));
    rig.ui_action(plugin, "manager", "up:1", None);
    rig.after("test:confirm", "{}");
    rig.pump();
    assert_eq!(rig.storage(plugin)["songs"], json!(["https://example.org/b.mp3"]));
    for index in 1..6 {
        let track = format!("https://example.org/{index}.mp3");
        rig.ui_action(plugin, "manager", "add-song", Some(&track));
    }
    dispatch_tab_action(plugin, &other_id, action, None, Some([11.0, 22.0]));
    rig.pump();
    click(&mut rig, "add-song");
    assert_eq!(rig.storage(plugin)["toast"], "You can save at most 6 songs.");
    assert_eq!(rig.render_ui(plugin, "manager").unwrap()["children"][7]["value"], "");
    rig.disable(plugin);
}

#[test]
fn song_spotlight_defers_tab_requests_and_offers_editing_only_on_our_profile() {
    use crate::components::plugin_modal::OPENED;
    use crate::components::settings::tabs::plugins::dispatch_ext_action;
    use crate::plugin_api::profile_sections::{select_tab, test_tabs};
    let mut rig = Rig::new();
    let plugin = "SongSpotlight";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name SongSpotlight\n"))
        .unwrap();
    settings_model::set("plugins.SongSpotlight.enabled", true);
    rig.load(
        plugin,
        &[
            "((equicord, fetch) => {\n",
            code,
            r#"
        })({
            ...equicord,
            native: { ...equicord.native, showToast() {} },
            stores: { ...equicord.stores, me: () => ({id:"848339671629299742"}) }
        }, async () => {
            if (!equicord.storage.get("attempted")) {
                equicord.storage.set("attempted",true);
                throw Error("offline");
            }
            return {ok:true,headers:{get:()=>null},json:async()=>[]};
        });
        "#,
        ]
        .concat(),
    );
    let me = 848339671629299742;
    let other = me + 1;
    test_tabs(me);
    test_tabs(other);
    rig.pump();
    select_tab(me, Some((plugin, plugin)));
    rig.pump();
    assert!(rig.storage(plugin)["attempted"].is_null());
    assert_eq!(test_tabs(me).0[0].1["children"][1]["action"], "edit");
    select_tab(other, Some((plugin, plugin)));
    rig.pump();
    assert_eq!(test_tabs(other).0[0].1["children"][1]["action"], "retry");
    let other_id = json!([other, plugin]).to_string();
    dispatch_ext_action("profile_tab", plugin, &other_id, "retry", None);
    rig.pump();
    assert_eq!(test_tabs(other).0[0].1["text"], "No spotlight songs.");
    OPENED.lock().unwrap().clear();
    dispatch_ext_action("profile_tab", plugin, &other_id, "edit", None);
    rig.pump();
    assert!(OPENED.lock().unwrap().is_empty());
    dispatch_ext_action("profile_tab", plugin, &json!([me, plugin]).to_string(), "edit", None);
    rig.pump();
    assert_eq!(
        OPENED.lock().unwrap().pop(),
        Some(json!({"type":"plugin_settings","name":plugin}))
    );
    rig.ui_action(plugin, "manager", "add-song", Some("https://example.org/preview.ogg"));
    rig.pump();
    assert_eq!(
        test_tabs(me).0[0].1["children"][0]["children"][1]["action"],
        "preview:https://example.org/preview.ogg"
    );
    rig.ui_action(plugin, "manager", "clear", None);
    rig.pump();
    assert_eq!(test_tabs(me).0[0].1["children"][1]["action"], "edit");
    rig.disable(plugin);
}

#[test]
fn profile_collections_show_four_icons_when_no_overflow_tile_is_needed() {
    use crate::plugin_api::profile_sections::test_sections;

    let mut rig = Rig::new();
    settings_model::set("plugins.SongSpotlight.collapseSongList", true);
    for name in ["SongSpotlight", "GitHubRepos", "ReviewDB"] {
        settings_model::set(&format!("plugins.{name}.enabled"), true);
        let (_, code) = BUILTIN
            .iter()
            .find(|(_, code)| code.starts_with(&format!("// @name {name}\n")))
            .unwrap();
        rig.load(name, &[
            "((equicord, fetch) => {\n",
            code,
            r#"
            })({
                ...equicord,
                stores: {
                    ...equicord.stores,
                    profile: id => ({ connected_accounts: [{ type: "github", name: id === "123456789012345678" ? "orgonly" : "thororen" }] }),
                },
            }, async url => {
                const path = String(url);
                let data = [];
                if (path.includes("reviewdb")) data = { reviewCount: 28, reviews: [3, 0, 0, 0].map(type => ({ type, sender: { username: "nobody", discordID: "1" } })) };
                else if (path.endsWith("/orgonly/orgs")) data = [{login:"team"}];
                else if (path.includes("/users/orgonly/repos?")) data = [];
                else if (path.includes("/orgs/team/repos?")) data = [{language:"Lua",name:"example",html_url:"https://github.com/team/example"}];
                else if (path.includes("/repos?")) data = ["TypeScript", "Markdown", "TypeScript", "Rust"].map(language => ({ language }));
                else if (path.endsWith("/thororen")) data = { login: "thororen", public_repos: 4 };
                else if (path.includes("/api/data/")) data = Array(6).fill("https://open.spotify.com/track/example");
                else if (path.includes("/oembed?")) data = { thumbnail_url: "https://example.com/art.jpg" };
                return { ok: true, headers: { get: () => null }, json: async () => data };
            });
            "#,
        ].concat());
    }
    let user = 848339671629299742;
    assert!(test_sections(user, false).is_empty());
    rig.pump();
    let rows = test_sections(user, false);
    let summaries: Vec<_> = rows
        .iter()
        .map(|(_, _, node, collection)| {
            assert!(*collection);
            assert_eq!(node["type"], "profile_collection");
            let expected = if node["count"] == 4 { 4 } else { 3 };
            assert_eq!(node["previews"].as_array().unwrap().len(), expected);
            (node["label"].as_str().unwrap(), node["count"].as_u64().unwrap())
        })
        .collect();
    assert_eq!(
        summaries,
        [("User Reviews", 28), ("GitHub Repositories", 4), ("Song Spotlight", 6)]
    );
    assert_eq!(rows[0].2["previews"][0]["userId"], "1");
    assert_eq!(rows[1].2["previews"][0]["text"], "TS");
    assert_eq!(rows[1].2["previews"][3]["text"], "R");
    assert_eq!(
        rows[1].2["previews"][1]["src"],
        "https://raw.githubusercontent.com/github/explore/main/topics/markdown/markdown.png"
    );
    assert_eq!(rows[2].2["previews"][0]["src"], "https://example.com/art.jpg");
    let org_user = 123456789012345678;
    test_sections(org_user, false);
    rig.pump();
    let rows = test_sections(org_user, false);
    let (_, _, github, _) = rows
        .iter()
        .find(|(_, _, node, _)| node["label"] == "GitHub Repositories")
        .unwrap();
    assert_eq!(github["count"], 1);
    assert_eq!(github["previews"][0]["text"], "L");
    use crate::plugin_api::profile_sections::{select_tab, test_tabs};
    test_tabs(org_user);
    rig.pump();
    select_tab(org_user, Some(("GitHubRepos", "GitHubRepos")));
    rig.pump();
    let tabs = test_tabs(org_user).0;
    let github = &tabs.iter().find(|(label, _)| label == "GitHub").unwrap().1;
    assert_eq!(
        github["children"][0]["children"][1]["children"][0]["text"],
        "team/example"
    );
    assert_eq!(github["children"][0]["action"], "open:https://github.com/team/example");
    assert_eq!(
        github["children"][1]["action"],
        "open:https://github.com/team?tab=repositories"
    );
    settings_model::write_quiet("plugins.SongSpotlight.collapseSongList", None);
}

#[test]
fn github_repos_switches_and_sorts_groups_inside_each_profile() {
    use crate::components::settings::tabs::plugins::dispatch_ext_action;
    use crate::plugin_api::profile_sections::{select_tab, test_age_tabs, test_tabs};

    let mut rig = Rig::new();
    let plugin = "GitHubRepos";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name GitHubRepos\n"))
        .unwrap();
    settings_model::set("plugins.GitHubRepos.enabled", true);
    rig.load(
        plugin,
        &[
            "((equicord, fetch) => {\n",
            code,
            r#"
        })({
            ...equicord,
            native: { ...equicord.native, openExternal: url => equicord.storage.set("opened",url) },
            stores: { ...equicord.stores, profile: id => ({ connected_accounts: id.endsWith("4") ? [] : [{ type:"github", name:"person" }] }) },
        }, async url => {
            equicord.storage.set("requested", true);
            const group = url.split("/")[4];
            const count = group === "person" ? 30 : group === "zeta" ? 3 : 1;
            const data = url.endsWith("/orgs") ? [
                {login:"alpha"}, {login:"zeta",avatar_url:"https://example.org/team.png"},
                ...Array.from({length:28}, (_, i) => ({login:"zz" + i}))
            ] :
                url.includes("/repos?") ? Array.from({length:count}, (_, i) => ({
                    name:"repo"+i, description:"Project "+i, html_url:"https://github.com/"+group+"/repo"+i,
                    language:"Rust", stargazers_count:i
                })) : {login:"person",public_repos:30,avatar_url:"https://example.org/person.png"};
            return {ok:true, json:async()=>data};
        });
        "#,
        ]
        .concat(),
    );
    let user = 848339671629299742;
    test_tabs(user);
    test_tabs(user + 1);
    test_tabs(user + 2);
    rig.pump();
    assert!(test_tabs(user + 2).0.is_empty());
    assert_eq!(test_tabs(user).0[0].0, "GitHub");
    assert!(rig.storage(plugin)["requested"].is_null());
    select_tab(user, Some((plugin, plugin)));
    rig.pump();
    let tabs = test_tabs(user).0;
    let rows = &tabs[0].1["children"];
    let selector = &rows[0]["children"];
    let groups = selector[0]["children"].as_array().unwrap();
    assert_eq!(groups.len(), 31);
    assert_eq!(groups[0]["active"], true);
    assert_eq!(groups[0]["children"][0]["src"], "https://example.org/person.png");
    assert_eq!(groups[1]["children"][0]["src"], "https://example.org/team.png");
    assert_eq!(groups[1]["children"][1]["text"], "zeta");
    assert_eq!(groups[1]["children"][2]["text"], "3");
    assert_eq!(selector[1]["label"], "Most repos");
    assert_eq!(groups.last().unwrap()["action"], "group:zz27");
    let card = &rows[1]["children"];
    assert_eq!(
        card[0]["children"][0]["src"],
        "https://cdn.jsdelivr.net/gh/devicons/devicon@develop/icons/rust/rust-original.svg"
    );
    let details = &card[1]["children"];
    assert_eq!(details[0]["text"], "person/repo29");
    assert_eq!(details[1]["text"], "Project 29");
    assert_eq!(details[2]["children"][1]["text"], "Rust");
    assert_eq!(details[2]["children"][3]["text"], "29");
    assert_eq!(card[2]["icon"], "icons/LinkExternalSmall.svg");
    assert_eq!(rows[30]["action"], "open:https://github.com/person/repo0");
    assert_eq!(rows[31]["action"], "open:https://github.com/person?tab=repositories");
    let id = json!([user, plugin]).to_string();
    for action in [
        groups[1]["action"].as_str().unwrap(),
        selector[1]["action"].as_str().unwrap(),
    ] {
        dispatch_ext_action("profile_tab", plugin, &id, action, None);
        rig.pump();
    }
    let tabs = test_tabs(user).0;
    let rows = &tabs[0].1["children"];
    let groups = &rows[0]["children"][0]["children"];
    assert_eq!(groups[1]["children"][0]["text"], "alpha");
    assert_eq!(groups[1]["children"][1]["text"], "1");
    assert_eq!(groups[2]["active"], true);
    assert_eq!(rows[0]["children"][1]["label"], "A-Z");
    assert_eq!(rows[1]["action"], "open:https://github.com/zeta/repo2");
    dispatch_ext_action("profile_tab", plugin, &id, rows[1]["action"].as_str().unwrap(), None);
    rig.pump();
    assert_eq!(rig.storage(plugin)["opened"], "https://github.com/zeta/repo2");
    let metadata = ["plugins.GitHubRepos.showLanguage", "plugins.GitHubRepos.showStars"];
    for key in metadata {
        settings_model::set(key, false);
    }
    select_tab(user + 1, Some((plugin, plugin)));
    test_age_tabs(user + 1);
    test_tabs(user + 1);
    rig.pump();
    let tabs = test_tabs(user + 1).0;
    let row = &tabs[0].1["children"][1];
    assert_eq!(row["action"], "open:https://github.com/person/repo29");
    assert_eq!(row["children"][1]["children"].as_array().unwrap().len(), 2);
    for key in metadata {
        settings_model::write_quiet(key, None);
    }
    rig.disable(plugin);
}

#[test]
fn github_repos_retries_a_failed_tab_without_reloading_on_each_render() {
    use crate::components::settings::tabs::plugins::dispatch_ext_action;
    use crate::plugin_api::profile_sections::{select_tab, test_age_tabs, test_tabs};
    let mut rig = Rig::new();
    let plugin = "GitHubRepos";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name GitHubRepos\n"))
        .unwrap();
    settings_model::set("plugins.GitHubRepos.enabled", true);
    rig.load(
        plugin,
        &[
            "((equicord, fetch) => {\n",
            code,
            r#"
        })({
            ...equicord,
            stores: { ...equicord.stores, profile: () => ({ connected_accounts: [{ type:"github", name:"person" }] }) },
        }, async url => {
            if (url.includes("/repos?") && !equicord.storage.get("failed")) {
                equicord.storage.set("failed", true);
                throw Error("offline");
            }
            return {ok:true,json:async()=>[]};
        });
        "#,
        ]
        .concat(),
    );
    let user = 848339671629299742;
    test_tabs(user);
    rig.pump();
    select_tab(user, Some((plugin, plugin)));
    rig.pump();
    let retry = test_tabs(user).0[0].1["children"][1]["action"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(retry, "retry::person");
    test_age_tabs(user);
    test_tabs(user);
    rig.pump();
    assert_eq!(test_tabs(user).0[0].1["children"][1]["action"], retry);
    dispatch_ext_action("profile_tab", plugin, &json!([user, plugin]).to_string(), &retry, None);
    rig.pump();
    assert_eq!(test_tabs(user).0[0].1["text"], "No public repositories.");
    rig.disable(plugin);
}

#[test]
fn show_connections_keeps_modal_visibility_separate_from_popouts() {
    use crate::plugin_api::profile_sections::{test_modal_sections, test_sections};
    let mut rig = Rig::new();
    let plugin = "ShowConnections";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name ShowConnections\n"))
        .unwrap();
    let key = "plugins.ShowConnections.showOnModal";
    settings_model::set("plugins.ShowConnections.enabled", true);
    settings_model::set(key, false);
    rig.load(
        plugin,
        &[
            "((equicord)=>{\n",
            code,
            r#"
        })({...equicord,stores:{...equicord.stores,profile:()=>({
            connected_accounts:[{type:"twitch",name:"example",verified:true}]
        })}});
    "#,
        ]
        .concat(),
    );
    rig.load(
        "PopoutOnly",
        r#"equicord.definePlugin({renderProfileSection:{render:()=>"popout"}});"#,
    );
    let user = 848339671629299742;
    test_sections(user, false);
    test_sections(user, true);
    test_modal_sections(user);
    rig.pump();
    assert!(test_modal_sections(user).is_empty());
    assert_eq!(test_sections(user, false).len(), 2);
    assert_eq!(test_sections(user, true).len(), 2);
    settings_model::set(key, true);
    rig.engine.handle(Task::Setting(key.to_owned()));
    test_modal_sections(user + 1);
    rig.pump();
    let modal = test_modal_sections(user + 1);
    assert_eq!(modal.len(), 1);
    assert_eq!(modal[0].2["children"][0]["action"], "https://www.twitch.tv/example");
}

#[test]
fn profile_tabs_keep_the_builtin_order_when_plugins_are_toggled() {
    use crate::plugin_api::profile_sections::{select_tab, test_tabs};

    let mut rig = Rig::new();
    crate::api::state::reset();
    rig.builtin("MutualGroupDMs");
    for plugin in ["GitHubRepos", "SongSpotlight"] {
        let (_, code) = BUILTIN
            .iter()
            .find(|(_, code)| code.starts_with(&format!("// @name {plugin}\n")))
            .unwrap();
        settings_model::set(&format!("plugins.{plugin}.enabled"), true);
        rig.load(
            plugin,
            &[
                "((equicord, fetch) => {\n",
                code,
                r#"
            })({
                ...equicord,
                stores: { ...equicord.stores, profile: () => ({connected_accounts:[{type:"github",name:"person"}]}) }
            }, async () => { throw Error("offline"); });
            "#,
            ]
            .concat(),
        );
    }
    let user = 848339671629299742;
    test_tabs(user);
    rig.pump();
    let (tabs, selected) = test_tabs(user);
    assert_eq!(selected, None);
    assert_eq!(
        tabs.iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(),
        ["Song Spotlight", "GitHub", "No Mutual Groups"]
    );
    select_tab(user, Some(("MutualGroupDMs", "MutualGroupDMs")));
    rig.pump();
    assert_eq!(test_tabs(user).1, Some(2));
    rig.disable("GitHubRepos");
    rig.pump();
    let (tabs, selected) = test_tabs(user);
    assert_eq!(selected, Some(1));
    assert_eq!(tabs[1].0, "No Mutual Groups");
}

#[test]
fn profile_tabs_are_modal_only_and_keep_each_users_selection() {
    use crate::plugin_api::profile_sections::{select_tab, test_modal_sections, test_sections, test_tabs};
    let mut rig = Rig::new();
    rig.load(
        "TestTabs",
        r#"
        equicord.definePlugin({
            renderProfileSection: { includeModal:true, render:()=>"section" },
            renderProfileTab: { label:"First", priority:10, async render({user, isModal}) {
                return isModal && user.id === "848339671629299742" ? "first body" : null;
            }},
            start() {
                const {addProfileTab} = equicord.ui.profileTabs;
                addProfileTab("same","Second",({userId})=>["second body",userId],5);
                addProfileTab("broken","Broken",()=>{throw Error("fixture")});
            },
            gateway: { REMOVE_TAB:()=>equicord.ui.profileTabs.removeProfileTab("same") }
        });
    "#,
    );
    rig.load(
        "OtherTabs",
        r#"
        equicord.definePlugin({start() {
            equicord.ui.profileTabs.addProfileTab("same","Third",()=>"third body");
        }});
    "#,
    );
    let user = 848339671629299742;
    test_sections(user, false);
    test_sections(user, true);
    assert!(test_tabs(user).0.is_empty());
    test_tabs(user + 1);
    rig.pump();
    assert_eq!(test_sections(user, false).len(), 1);
    assert_eq!(test_sections(user, true).len(), 1);
    assert!(test_modal_sections(user).is_empty());
    rig.pump();
    assert_eq!(test_modal_sections(user)[0].2["text"], "section");
    let (tabs, selected) = test_tabs(user);
    assert_eq!(
        tabs.iter().map(|(label, _)| label.as_str()).collect::<Vec<_>>(),
        ["First", "Second", "Third"]
    );
    assert_eq!(selected, None);
    assert_eq!(tabs[0].1["text"], "first body");
    select_tab(user, Some(("TestTabs", "same")));
    let (tabs, selected) = test_tabs(user);
    assert_eq!(selected, Some(1));
    assert_eq!(tabs[1].1["children"][1]["text"], user.to_string());
    assert_eq!(test_tabs(user + 1).0[0].0, "Second");
    assert_eq!(test_tabs(user + 1).1, None);
    select_tab(user, None);
    assert_eq!(test_tabs(user).1, None);
    select_tab(user, Some(("TestTabs", "same")));
    rig.after("REMOVE_TAB", "{}");
    test_tabs(user);
    rig.pump();
    let (tabs, selected) = test_tabs(user);
    assert_eq!(selected, None);
    assert_eq!(tabs.len(), 2);
    assert_eq!(tabs[1].1["text"], "third body");
    select_tab(user, Some(("TestTabs", "TestTabs")));
    assert_eq!(test_tabs(user).1, Some(0));
    rig.disable("OtherTabs");
    assert_eq!(test_tabs(user).1, Some(0));
    rig.pump();
    assert_eq!(test_tabs(user).0.len(), 1);
    assert_eq!(test_tabs(user).1, Some(0));
    rig.disable("TestTabs");
    assert!(test_tabs(user).0.is_empty());
}

#[test]
fn reopening_a_profile_resets_only_its_tabs_and_discards_old_results() {
    use crate::plugin_api::profile_sections::{reset_tabs, select_tab, test_tabs};
    let mut rig = Rig::new();
    rig.load(
        "ReopenTab",
        r#"
        let finish;
        equicord.definePlugin({
            renderProfileTab: {
                label: "Details",
                render({ userId, isSelected }) {
                    if (!isSelected) return "Ready";
                    if (userId !== "848339671629299742") return "Other profile";
                    return new Promise(resolve => {
                        finish = () => resolve({ label: "Previous", content: "Old body" });
                    });
                }
            },
            gateway: { FINISH_OLD_TAB: () => finish() }
        });
        "#,
    );
    let user = 848339671629299742;
    let other = user + 1;
    test_tabs(user);
    test_tabs(other);
    rig.pump();
    for id in [user, other] {
        select_tab(id, Some(("ReopenTab", "ReopenTab")));
    }
    rig.pump();
    assert_eq!(test_tabs(user).1, Some(0));
    reset_tabs(user);
    assert_eq!(test_tabs(user), (Vec::new(), None));
    rig.pump();
    rig.after("FINISH_OLD_TAB", "{}");
    rig.pump();
    let (tabs, selected) = test_tabs(user);
    assert_eq!(selected, None);
    assert_eq!(tabs[0].0, "Details");
    assert_eq!(tabs[0].1["text"], "Ready");
    let (tabs, selected) = test_tabs(other);
    assert_eq!(selected, Some(0));
    assert_eq!(tabs[0].1["text"], "Other profile");
    rig.disable("ReopenTab");
}

#[test]
fn profile_tabs_ignore_late_results_after_switching() {
    use crate::plugin_api::profile_sections::{select_tab, test_tabs};
    let mut rig = Rig::new();
    rig.load(
        "SwitchTabs",
        r#"
        let finish;
        equicord.definePlugin({
            renderProfileTab: {
                label: "First",
                render({ isSelected }) {
                    if (!isSelected) return "Inactive";
                    return new Promise(resolve => {
                        finish = () => resolve({ label: "Late", content: "Old body" });
                    });
                }
            },
            start() {
                equicord.ui.profileTabs.addProfileTab("other", "Second", () => ({
                    label: "Selected", content: "Second body"
                }), -1, () => true);
            },
            gateway: { FINISH_TAB: () => finish() }
        });
        "#,
    );
    let user = 848339671629299742;
    test_tabs(user);
    rig.pump();
    select_tab(user, Some(("SwitchTabs", "SwitchTabs")));
    rig.pump();
    select_tab(user, Some(("SwitchTabs", "other")));
    rig.pump();
    rig.after("FINISH_TAB", "{}");
    rig.pump();
    let (tabs, selected) = test_tabs(user);
    assert_eq!(selected, Some(1));
    assert_eq!(tabs[0].0, "First");
    assert_eq!(tabs[0].1["text"], "Inactive");
    assert_eq!(tabs[1].0, "Selected");
    select_tab(user, None);
    rig.pump();
    let (tabs, selected) = test_tabs(user);
    assert_eq!(selected, None);
    assert_eq!(tabs[1].0, "Second");
    rig.disable("SwitchTabs");
}

#[test]
fn profile_tabs_skip_deferred_content_after_selection_changes() {
    use crate::plugin_api::profile_sections::{select_tab, test_tabs};
    let mut rig = Rig::new();
    rig.load(
        "SlowVisibility",
        r#"
        const waiting = [];
        equicord.definePlugin({
            renderProfileTab: {
                label: "Details",
                isVisible({ isSelected }) {
                    return !isSelected || new Promise(resolve => waiting.push(resolve));
                },
                render({ userId }) {
                    equicord.storage.set(userId, true);
                    return "Loaded";
                }
            },
            gateway: { FINISH_VISIBILITY: () => waiting.splice(0).forEach(resolve => resolve(true)) }
        });
        "#,
    );
    let user = 848339671629299742;
    let other = user + 1;
    test_tabs(user);
    test_tabs(other);
    rig.pump();
    for id in [user, other] {
        select_tab(id, Some(("SlowVisibility", "SlowVisibility")));
    }
    rig.pump();
    select_tab(user, None);
    rig.pump();
    rig.after("FINISH_VISIBILITY", "{}");
    rig.pump();
    let loaded = rig.storage("SlowVisibility");
    assert!(loaded[user.to_string()].is_null());
    assert_eq!(loaded[other.to_string()], true);
    assert_eq!(test_tabs(other).0[0].1["text"], "Loaded");
    rig.disable("SlowVisibility");
}

#[test]
fn profile_tabs_with_visibility_checks_wait_for_selection() {
    use crate::plugin_api::profile_sections::{select_tab, test_age_tabs, test_tabs};
    let mut rig = Rig::new();
    rig.load(
        "DeferredTabs",
        r#"
        equicord.definePlugin({
            renderProfileTab: {
                label: "Details",
                async isVisible({user}) { return user.id === "848339671629299742"; },
                render({userId, isSelected}) {
                    equicord.storage.set("loaded", userId);
                    return isSelected ? "Details loaded" : "Wrong tab";
                }
            },
            start() {
                equicord.ui.profileTabs.addProfileTab("extra", "Extra", () => {
                    equicord.storage.set("extra", true);
                    return "Extra loaded";
                }, -1, ({user}) => !user.bot);
            }
        });
        "#,
    );
    let user = 848339671629299742;
    test_tabs(user);
    test_tabs(user + 1);
    rig.pump();
    let (tabs, selected) = test_tabs(user);
    assert_eq!(selected, None);
    assert_eq!(tabs.len(), 2);
    assert_eq!(tabs[0].0, "Details");
    assert_eq!(test_tabs(user + 1).0.len(), 1);
    assert!(rig.storage("DeferredTabs")["loaded"].is_null());
    select_tab(user, Some(("DeferredTabs", "DeferredTabs")));
    rig.pump();
    assert_eq!(rig.storage("DeferredTabs")["loaded"], user.to_string());
    assert_eq!(test_tabs(user).0[0].1["text"], "Details loaded");
    test_age_tabs(user);
    test_tabs(user);
    rig.pump();
    assert_eq!(test_tabs(user).0[0].1["text"], "Details loaded");
    assert!(rig.storage("DeferredTabs")["extra"].is_null());
    select_tab(user, Some(("DeferredTabs", "extra")));
    rig.pump();
    assert_eq!(test_tabs(user).0[1].1["text"], "Extra loaded");
    rig.disable("DeferredTabs");
}

#[test]
fn profile_tab_refresh_targets_only_the_selected_plugin_and_user() {
    use crate::plugin_api::profile_sections::{select_tab, test_tabs};
    let mut rig = Rig::new();
    rig.load(
        "Refresh",
        r#"
        let text = "before";
        equicord.definePlugin({
            renderProfileTab: { label:"Main", render:()=>text },
            start() {
                equicord.ui.profileTabs.addProfileTab("extra", "Extra", () => text);
            },
            gateway: {
                "test:update"({userId,id,value}) {
                    text = value;
                    equicord.ui.profileTabs.refresh(userId, id);
                },
                "equicord:extension-action"() { equicord.storage.set("action",true); },
                "equicord:extension-click"() { equicord.storage.set("click",true); }
            }
        });
        "#,
    );
    rig.load(
        "Other",
        r#"equicord.definePlugin({
            gateway: { "test:other"({userId}) {
                equicord.ui.profileTabs.refresh(userId, "Refresh");
                equicord.storage.set("attempted", true);
            }}
        });"#,
    );
    let user = 848339671629299742;
    for id in [user, user + 1] {
        test_tabs(id);
        rig.pump();
        select_tab(id, Some(("Refresh", "Refresh")));
        rig.pump();
    }
    rig.after(
        "test:update",
        r#"{"userId":"848339671629299742","id":"extra","value":"inactive"}"#,
    );
    rig.after("test:other", r#"{"userId":"848339671629299742"}"#);
    rig.pump();
    assert_eq!(rig.storage("Other")["attempted"], true);
    let tabs = test_tabs(user).0;
    assert_eq!(tabs[0].1["text"], "before");
    assert_eq!(tabs[1].1["text"], "before");
    rig.after("test:update", r#"{"userId":"848339671629299742","value":"after"}"#);
    rig.pump();
    assert_eq!(test_tabs(user).0[0].1["text"], "after");
    assert_eq!(test_tabs(user + 1).0[0].1["text"], "before");
    select_tab(user, Some(("Refresh", "extra")));
    rig.pump();
    rig.after(
        "test:update",
        r#"{"userId":"848339671629299742","id":"extra","value":"custom"}"#,
    );
    rig.pump();
    assert_eq!(test_tabs(user).0[1].1["text"], "custom");
    assert!(rig.storage("Refresh")["action"].is_null());
    assert!(rig.storage("Refresh")["click"].is_null());
}

#[test]
fn profile_tab_scroll_lists_share_the_panel_and_keep_row_actions() {
    use crate::plugin_api::profile_sections::test_tabs;

    let mut rig = Rig::new();
    rig.load(
        "TabLists",
        r#"
        const list = Object.freeze({
            type:"scroll", id:"repos", height:600, maxHeight:800, reservedHeight:90, padding:8,
            children:[{type:"row", action:"open", children:[{type:"text",text:"Repo"}]}]
        });
        equicord.definePlugin({
            renderProfileTab: {label:"Repos", render:() => ({type:"scroll",gap:10,children:[list]})}
        });
        "#,
    );
    let user = 848339671629299742;
    test_tabs(user);
    rig.pump();
    let tabs = test_tabs(user).0;
    let panel = &tabs[0].1;
    assert_eq!(panel["type"], "stack");
    assert_eq!(panel["gap"], 10);
    assert_eq!(
        panel["children"][0],
        json!({"type":"stack","gap":4,"padding":8,
            "children":[{"type":"row","action":"open","children":[{"type":"text","text":"Repo"}]}]})
    );
}

#[test]
fn profile_tab_actions_require_the_selected_tab() {
    use crate::components::settings::tabs::plugins::dispatch_ext_action;
    use crate::plugin_api::profile_sections::{dispatch_tab_action, select_tab, test_tabs};

    let mut rig = Rig::new();
    let plugin = "TabControls";
    rig.load(
        plugin,
        r#"
        equicord.definePlugin({
            renderProfileTab: { label:"Controls", render:()=>({type:"row",action:"open",contextAction:"menu",children:[]}) },
            gateway: {
                "equicord:extension-action"({action}) { equicord.storage.set("action", action); },
                "equicord:extension-click"({action,pointer}) {
                    equicord.storage.set("click", action);
                    equicord.storage.set("point", pointer ?? null);
                }
            }
        });
        "#,
    );
    let user = 848339671629299742;
    let id = json!([user, plugin]).to_string();
    test_tabs(user);
    rig.pump();
    select_tab(user, Some((plugin, plugin)));
    rig.pump();
    assert_eq!(test_tabs(user).0[0].1["contextAction"], "menu");
    dispatch_tab_action(plugin, &id, "menu", None, Some([12.5, 25.5]));
    rig.pump();
    assert_eq!(rig.storage(plugin)["click"], "menu");
    assert_eq!(rig.storage(plugin)["point"], json!({"clientX":12.5,"clientY":25.5}));
    dispatch_ext_action("profile_tab", plugin, &id, "open", None);
    rig.pump();
    assert!(rig.storage(plugin)["point"].is_null());
    select_tab(user, None);
    dispatch_tab_action(plugin, &id, "menu", None, Some([40.0, 20.0]));
    dispatch_ext_action("profile_tab", plugin, &id, "stale", None);
    rig.pump();
    assert_eq!(rig.storage(plugin)["click"], "open");
    dispatch_ext_action("profile_tab", plugin, "broken", "malformed", None);
    rig.pump();
    let stored = rig.storage(plugin);
    assert_eq!(stored["action"], "open");
    assert_eq!(stored["click"], "open");
}

#[test]
fn profile_tab_labels_follow_the_render_for_each_user() {
    use crate::components::settings::tabs::plugins::dispatch_ext_action;
    use crate::plugin_api::profile_sections::{select_tab, test_tabs};
    let mut rig = Rig::new();
    rig.load(
        "TabNames",
        r#"
        let mode = 0;
        equicord.definePlugin({
            renderProfileTab: { label:"Default", async render({ userId }) {
                const content = { type:"button", label:"Open", action:"open" };
                if (mode === 1) return content;
                if (mode === 2) return { label:"Hidden", content:null };
                return { label:"  Profile " + userId + "  ", content };
            }},
            start() {
                equicord.ui.profileTabs.addProfileTab("empty", "Empty", () => ({ label:" ", content:"bad" }));
            },
            gateway: { "equicord:extension-click"({ owner, userId, id, action }) {
                if (owner === "TabNames" && id === owner && userId === "848339671629299742" && action === "open") mode++;
            }}
        });
        "#,
    );
    let user = 848339671629299742;
    test_tabs(user);
    test_tabs(user + 1);
    rig.pump();
    let (tabs, _) = test_tabs(user);
    assert_eq!(tabs.len(), 1);
    assert_eq!(tabs[0].0, format!("Profile {user}"));
    assert_eq!(tabs[0].1["label"], "Open");
    select_tab(user, Some(("TabNames", "TabNames")));
    let id = json!([user, "TabNames"]).to_string();
    dispatch_ext_action("profile_tab", "TabNames", &id, "open", None);
    rig.pump();
    let (tabs, selected) = test_tabs(user);
    assert_eq!(tabs[0].0, "Default");
    assert_eq!(selected, Some(0));
    assert_eq!(test_tabs(user + 1).0[0].0, format!("Profile {}", user + 1));
    dispatch_ext_action("profile_tab", "TabNames", &id, "open", None);
    rig.pump();
    assert_eq!(test_tabs(user), (Vec::new(), None));
    rig.disable("TabNames");
}

#[test]
fn fake_profile_themes_copy_the_colors_shown_on_each_card() {
    use crate::plugin_api::profile_sections::test_sections;

    let mut rig = Rig::new();
    let plugin = "FakeProfileThemes";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name FakeProfileThemes\n"))
        .unwrap();
    settings_model::set("plugins.FakeProfileThemes.enabled", true);
    rig.load(
        plugin,
        &[
            "((equicord) => {\n",
            code,
            r#"
            })({...equicord,
                stores: {...equicord.stores,
                    activeChannelId: () => "11",
                    profile() {
                        const tags = value => Array.from(value, c => String.fromCodePoint(0xe0000 + c.charCodeAt(0))).join("");
                        return {
                            user_profile:{bio:tags("[#112233,#445566]")},
                            guild_member_profile:{bio:tags("[#abcdef,#000000]")}
                        };
                    }
                },
                native:{...equicord.native, showToast(){}, copyToClipboard(value) {
                    equicord.storage.set("copied",Array.from(value.trim(), c => String.fromCodePoint(c.codePointAt(0) - 0xe0000)).join(""));
                    return true;
                }}
            });"#,
        ]
        .concat(),
    );
    let user = 848339671629299742;
    test_sections(user, false);
    rig.pump();
    let global = test_sections(user, false)[0].2.clone();
    assert_eq!(global["children"][1]["children"][1]["text"], "#112233");
    crate::api::state::ingest("CHANNEL_CREATE", r#"{"id":"11","guild_id":"22","type":0}"#);
    test_sections(user, true);
    rig.pump();
    let server = test_sections(user, true)[0].2.clone();
    assert_eq!(server["children"][1]["children"][1]["text"], "#abcdef");
    for (card, expected) in [(global, "[#112233,#445566]"), (server, "[#abcdef,#000000]")] {
        let action = &card["children"][1]["children"][4]["action"];
        rig.click("profile_section", plugin, plugin, json!({"action":action}));
        assert_eq!(rig.storage(plugin)["copied"], expected);
    }
    crate::api::state::reset();
}

#[test]
fn profile_sections_render_per_user_and_side_in_priority_order() {
    use crate::plugin_api::profile_sections::{test_age_sections, test_sections};

    let mut rig = Rig::new();
    rig.load(
        "TestProfileSections",
        r#"
            const { definePlugin, ui } = equicord;
            const { addProfileSection, removeProfileSection } = ui.profileSections;
            definePlugin({
                renderProfileSection: {
                    render: ({ userId, isSideBar }) => (isSideBar ? "side:" : "full:") + userId,
                    priority: 5,
                },
                start() {
                    addProfileSection("low", async () => "low", -1);
                    addProfileSection("high", () => ["high", "second"], 10);
                    addProfileSection("broken", () => { throw Error("fixture"); }, 20);
                    addProfileSection("absent", () => null);
                    addProfileSection("button", { label: "Legacy" });
                    ui.profileCollections.addProfileCollection("high", ({ user, isSideBar }) => `collection:${user.id}:${isSideBar}`, 50);
                },
                gateway: {
                    REMOVE_TEST_PROFILE_SECTION: () => removeProfileSection("high"),
                },
            });
        "#,
    );

    let user = 848339671629299742;
    let texts = |sections: &[(String, String, Value, bool)]| {
        sections
            .iter()
            .map(|(_, id, node, _)| {
                format!(
                    "{id}={}",
                    node["text"]
                        .as_str()
                        .unwrap_or(node["type"].as_str().unwrap_or_default())
                )
            })
            .collect::<Vec<_>>()
    };
    assert!(test_sections(user, true).is_empty());
    rig.pump();
    assert_eq!(
        texts(&test_sections(user, true)),
        [
            "high=stack",
            "TestProfileSections=side:848339671629299742",
            "low=low",
            "high=collection:848339671629299742:true"
        ]
    );
    assert!(test_sections(user, false).is_empty());
    rig.pump();
    assert_eq!(
        texts(&test_sections(user, false))[1],
        "TestProfileSections=full:848339671629299742"
    );
    assert!(
        crate::plugin_api::extensions::visible_for_slot("profile_section")
            .iter()
            .any(|entry| entry.id == "button")
    );

    rig.after("REMOVE_TEST_PROFILE_SECTION", "{}");
    assert!(test_sections(user, true).is_empty());
    rig.pump();
    test_age_sections(user, true, std::time::Duration::from_secs(1));
    assert_eq!(
        texts(&test_sections(user, true)),
        [
            "TestProfileSections=side:848339671629299742",
            "low=low",
            "high=collection:848339671629299742:true"
        ]
    );

    rig.disable("TestProfileSections");
    assert!(test_sections(user, true).is_empty());
}

#[test]
fn a_keybind_takes_its_key_from_phoenix_with_dom_key_names() {
    static TOASTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut rig = Rig::new();
    plugins::natives::register("showToast", |args| {
        TOASTS
            .lock()
            .unwrap()
            .push(args[0].as_str().ok_or("expected a string")?.to_owned());
        Ok(Value::Null)
    });
    settings_model::set("plugins.RandomVoice.keybindEnabled", true);
    rig.builtin("RandomVoice");
    let key = |key: &str, ctrl: bool, shift: bool| {
        json!({ "key": key, "keyChar": null, "ctrl": ctrl, "alt": false, "shift": shift, "meta": false, "repeat": false })
            .to_string()
    };
    assert!(matches!(
        rig.before("equicord:keydown", &key("r", true, false)),
        Some(Verdict::Pass)
    ));
    assert!(TOASTS.lock().unwrap().is_empty());
    assert!(matches!(
        rig.before("equicord:keydown", &key("r", true, true)),
        Some(Verdict::Drop)
    ));
    assert_eq!(*TOASTS.lock().unwrap(), ["Failed to find a voice channel."]);
    rig.ui_action("RandomVoice", "keybind", "record-keybind", None);
    assert!(matches!(
        rig.before("equicord:keydown", &key("f9", false, true)),
        Some(Verdict::Drop)
    ));
    assert_eq!(rig.storage("RandomVoice")["keybind"], json!(["Shift", "F9"]));
    assert!(matches!(
        rig.before("equicord:keydown", &key("r", true, true)),
        Some(Verdict::Pass)
    ));
    rig.disable("RandomVoice");
}

#[test]
fn a_key_going_up_keeps_the_key_it_went_down_with() {
    static TOASTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut rig = Rig::new();
    plugins::natives::register("showToast", |args| {
        TOASTS
            .lock()
            .unwrap()
            .push(args[0].as_str().ok_or("expected a string")?.to_owned());
        Ok(Value::Null)
    });
    let (_, code) = BUILTIN
        .iter()
        .find(|(label, _)| label.starts_with("keyboardSounds"))
        .unwrap();
    let mut code = code.to_string();
    for handler in ["var keydown = (e) => {", "var keyup = (e) => {"] {
        assert!(code.contains(handler));
        code = code.replace(
            handler,
            &format!("{handler} equicord.native.showToast(`${{e.type}} ${{e.key}} ${{e.code}}`);"),
        );
    }
    settings_model::set("plugins.KeyboardSounds.enabled", true);
    rig.engine.load(parse(&code, false).unwrap());
    let key = |key_char: Option<&str>, shift: bool| {
        json!({ "key": "a", "keyChar": key_char, "ctrl": false, "alt": false, "shift": shift, "meta": false, "repeat": false })
            .to_string()
    };
    rig.after("equicord:keydown", &key(Some("A"), true));
    rig.after("equicord:keyup", &key(None, true));
    rig.after("equicord:keyup", &key(None, false));
    assert_eq!(
        *TOASTS.lock().unwrap(),
        ["keydown A KeyA", "keyup A KeyA", "keyup a KeyA"]
    );
    plugins::unregister("KeyboardSounds");
}

#[test]
fn client_theme_applies_only_a_full_hex_and_only_while_running() {
    static TOASTS: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let mut rig = Rig::new();
    plugins::natives::register("showToast", |args| {
        TOASTS
            .lock()
            .unwrap()
            .push(args[0].as_str().ok_or("expected a string")?.to_owned());
        Ok(Value::Null)
    });
    rig.builtin("ClientTheme");
    let theme = || {
        crate::api::styles::list_styles()
            .as_array()
            .unwrap()
            .iter()
            .filter(|style| style["owner"] == "ClientTheme")
            .map(|style| style["css"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
            .join("\n")
    };
    assert!(theme().contains("--equicord-client-theme: #313338;"));
    for partial in ["#3", "#31", "#313", "#3131", "#31313"] {
        rig.ui_action("ClientTheme", "color", "set-color", Some(partial));
    }
    assert!(TOASTS.lock().unwrap().is_empty());
    assert!(theme().contains("--equicord-client-theme: #313338;"));
    assert_eq!(settings_model::value("plugins.ClientTheme.color"), None);
    rig.ui_action("ClientTheme", "color", "set-color", Some("#313131"));
    assert!(theme().contains("--equicord-client-theme: #313131;"));
    assert_eq!(
        settings_model::value("plugins.ClientTheme.color"),
        Some(json!("313131"))
    );

    settings_model::set("plugins.ClientTheme.enabled", false);
    rig.engine
        .handle(Task::Setting("plugins.ClientTheme.enabled".to_owned()));
    assert_eq!(theme(), "");
    rig.ui_action("ClientTheme", "color", "set-color", Some("#414141"));
    rig.ui_action("ClientTheme", "color", "preset:1E1514", None);
    rig.ui_action("ClientTheme", "resetColor", "reset-color", None);
    assert_eq!(theme(), "");
    assert_eq!(
        settings_model::value("plugins.ClientTheme.color"),
        Some(json!("313338"))
    );
    plugins::unregister("ClientTheme");
}

#[test]
fn a_context_menu_patch_moves_and_removes_rows_and_gets_the_clicks_of_rows_it_adds() {
    let mut rig = Rig::new();
    rig.load(
        "CtxMenuPatchTest",
        r#"equicord.definePlugin({
            contextMenus: {
                "channel-context": children => {
                    const group = equicord.ui.contextMenus.findGroupChildrenByChildId("copy", children, true);
                    group.splice(group.findIndex(row => row.id === "copy-link"), 1);
                    group.push({ id: "mark", label: "Mark", onClick: e => equicord.storage.set("mark", e.channelId) });
                    children.unshift(children.pop());
                },
            },
        })"#,
    );
    let open = |nav: &str| {
        json!({
            "navId": nav,
            "navIds": [nav],
            "channelId": "2",
            "children": [
                [{ "id": "mute", "label": "Mute", "native": 0 }],
                [{ "id": "copy-link", "label": "Copy Link", "native": 2 }, { "id": "copy-id", "label": "Copy ID", "native": 3 }],
            ],
        })
        .to_string()
    };
    assert!(!matches!(
        rig.before(crate::plugin_api::context_menu::PATCH_EVENT, &open("user-context")),
        Some(Verdict::Replace(_))
    ));
    let Some(Verdict::Replace(json)) =
        rig.before(crate::plugin_api::context_menu::PATCH_EVENT, &open("channel-context"))
    else {
        panic!("the patch did not answer");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&json).unwrap()["children"],
        json!([
            [{ "id": "copy-id", "label": "Copy ID", "native": 3 }, { "id": "mark", "label": "Mark", "owner": "CtxMenuPatchTest" }],
            [{ "id": "mute", "label": "Mute", "native": 0 }],
        ])
    );
    rig.click(
        "context_menu",
        "CtxMenuPatchTest",
        "mark",
        json!({ "target": "channel-context", "channelId": "2" }),
    );
    assert_eq!(rig.storage("CtxMenuPatchTest")["mark"], json!("2"));
    rig.disable("CtxMenuPatchTest");
}

#[test]
fn keep_current_channel_restores_on_switch_and_waits_for_the_guild() {
    use crate::api::state;

    let mut rig = Rig::new();
    static CHANNELS: Mutex<Vec<Value>> = Mutex::new(Vec::new());
    plugins::natives::register("openChannel", |args| {
        CHANNELS.lock().unwrap().push(args.clone());
        Ok(json!(true))
    });
    state::reset();
    state::ingest("READY", r#"{"user":{"id":"100"}}"#);
    rig.builtin("KeepCurrentChannel");
    rig.pump();
    rig.after("equicord:channel-select", r#"{"channelId":"21","guildId":"20"}"#);
    let guild = r#"{"id":"20","channels":[{"id":"21","guild_id":"20","type":0}]}"#;
    for account in ["100", "200", "200"] {
        let ready = json!({"user":{"id":account},"guilds":[]}).to_string();
        state::ingest("READY", &ready);
        rig.after("READY", &ready);
        state::ingest("GUILD_CREATE", guild);
        rig.after("GUILD_CREATE", guild);
    }
    assert_eq!(CHANNELS.lock().unwrap().as_slice(), [json!(["21", "20"])]);
    let ready = r#"{"user":{"id":"300"},"guilds":[]}"#;
    state::ingest("READY", ready);
    rig.after("READY", ready);
    rig.after("equicord:channel-select", r#"{"channelId":"33","guildId":null}"#);
    state::ingest("GUILD_CREATE", guild);
    rig.after("GUILD_CREATE", guild);
    assert_eq!(CHANNELS.lock().unwrap().len(), 1);
    let ready = r#"{"user":{"id":"400"},"guilds":[]}"#;
    state::ingest("READY", ready);
    rig.after("READY", ready);
    let dm = r#"{"id":"33","type":1,"recipient_ids":["5"]}"#;
    state::ingest("CHANNEL_CREATE", dm);
    rig.after("CHANNEL_CREATE", dm);
    rig.after("CHANNEL_CREATE", dm);
    rig.after("equicord:channel-select", r#"{"channelId":"45","guildId":"20"}"#);
    let ready = r#"{"user":{"id":"500"},"guilds":[]}"#;
    state::ingest("READY", ready);
    rig.after("READY", ready);
    let thread = r#"{"id":"45","guild_id":"20","type":11,"parent_id":"21"}"#;
    state::ingest("THREAD_CREATE", thread);
    rig.after("THREAD_CREATE", thread);
    assert_eq!(
        CHANNELS.lock().unwrap().as_slice(),
        [json!(["21", "20"]), json!(["33", null]), json!(["45", "20"])]
    );
    state::reset();
}

#[test]
fn jump_to_uses_search_hits_and_keeps_the_group_dm_target() {
    use crate::api::{rest, state};
    static JUMPS: Mutex<Vec<Value>> = Mutex::new(Vec::new());
    let mut rig = Rig::new();
    state::reset();
    state::ingest("CHANNEL_CREATE", r#"{"id":"30","type":3,"recipient_ids":["5"]}"#);
    state::ingest("CHANNEL_CREATE", r#"{"id":"40","type":1,"recipient_ids":["5"]}"#);
    state::ingest(
        "MESSAGE_CREATE",
        r#"{"id":"20","channel_id":"10","author":{"id":"5","username":"test"}}"#,
    );
    plugins::natives::register("openChannel", |args| {
        JUMPS.lock().unwrap().push(args.clone());
        Ok(Value::Bool(true))
    });
    rest::set_test_mock(Some(|request: &Value| {
        let path = request["path"].as_str().unwrap();
        let text = if path.starts_with("/guilds/80/messages/search") {
            json!({"messages":[[
                {"id":"1","author":{"id":"5"},"hit":false},
                {"id":"2","author":{"id":"6"},"hit":true},
                {"id":"3","channel_id":"90","author":{"id":"5"},"hit":true},
                {"id":"4","channel_id":"10","author":{"id":"5"},"hit":true}
            ]]})
            .to_string()
        } else {
            assert!(path.starts_with("/channels/30/messages"), "{path}");
            r#"[{"id":"60"}]"#.to_owned()
        };
        Ok(rest::Response {
            status: 200,
            headers: Default::default(),
            bytes: text.as_bytes().to_vec(),
            text,
        })
    }));
    rig.builtin("JumpTo");
    for (nav, item, mut menu) in [
        (
            "message",
            "vc-jump-to-first-user",
            json!({"channelId":"10","messageId":"20","guildId":"80"}),
        ),
        (
            "user-context",
            "vc-jump-to-last",
            json!({"channelId":"30","userId":"5"}),
        ),
    ] {
        menu["navId"] = json!(nav);
        menu["navIds"] = json!([nav]);
        menu["children"] = json!([]);
        rig.before("equicord:context-menu-patch", &menu.to_string());
        rig.click("context_menu", "JumpTo", item, json!({"target":nav,"channelId":"40"}));
        rig.pump();
    }
    assert_eq!(
        JUMPS.lock().unwrap().as_slice(),
        [json!(["10", "80", "4"]), json!(["30", null, "60"])]
    );
    rest::clear_test_mock();
    state::reset();
}

#[test]
fn jump_to_top_skips_forum_posts_and_ignores_late_responses() {
    use crate::api::{rest, state};
    use crate::plugin_api::extensions;

    let mut rig = Rig::new();
    const CHANNEL: u64 = 100000000000000100;
    const POST: u64 = 100000000000000101;
    static JUMPS: Mutex<Vec<Value>> = Mutex::new(Vec::new());
    plugins::natives::register("openChannel", |args| {
        JUMPS.lock().unwrap().push(args.clone());
        Ok(Value::Bool(true))
    });
    state::reset();
    state::ingest(
        "CHANNEL_CREATE",
        r#"{"id":"100000000000000100","type":0,"guild_id":"300"}"#,
    );
    state::ingest(
        "CHANNEL_CREATE",
        r#"{"id":"100000000000000101","type":11,"parent_id":"400"}"#,
    );
    state::ingest("CHANNEL_CREATE", r#"{"id":"400","type":15}"#);
    extensions::record_hovered_message(0, CHANNEL, 0);
    rig.builtin("JumpToTop");
    let mut count = 0;
    rest::set_test_mock(Some(move |_: &Value| {
        count += 1;
        if count == 2 {
            extensions::record_hovered_message(0, POST, 0);
        }
        let text = r#"[{"id":"900"}]"#.to_owned();
        Ok(rest::Response {
            status: 200,
            headers: Default::default(),
            bytes: text.as_bytes().to_vec(),
            text,
        })
    }));
    for _ in 0..2 {
        rig.click("header_bar", "JumpToTop", "jump-to-top", json!({}));
        rig.pump();
    }
    assert_eq!(
        JUMPS.lock().unwrap().as_slice(),
        [json!([CHANNEL.to_string(), "300", "900"])]
    );
    rig.after(
        "equicord:channel-select",
        &json!({"channelId":POST.to_string()}).to_string(),
    );
    assert!(
        extensions::all_entries()
            .iter()
            .any(|entry| entry.owner == "JumpToTop" && entry.meta["visible"] == false)
    );
    extensions::clear_active_channel();
    rest::clear_test_mock();
    state::reset();
}

#[test]
fn view_icons_opens_animated_profile_banners_and_group_icons_in_image_modals() {
    use crate::plugin_api::profile_sections::test_sections;
    let mut rig = Rig::new();
    let plugin = "ViewIcons";
    settings_model::set("plugins.ViewIcons.enabled", true);
    settings_model::put("plugins.ViewIcons.format", json!("png"));
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name ViewIcons\n"))
        .unwrap();
    rig.load(
        plugin,
        &[
            "((equicord)=>{\n",
            code,
            r#"
    })({...equicord,stores:{...equicord.stores,activeChannelId:()=>"123",
        channel:()=>({type:3,icon:"group"}),profile:()=>({user:{avatar:"photo"},user_profile:{banner:"a_banner"}})},
        ui:{...equicord.ui,modals:{...equicord.ui.modals,open:opts=>equicord.storage.set("image",opts.body)}}});
    "#,
        ]
        .concat(),
    );
    let user = 248339671629299742;
    test_sections(user, false);
    rig.pump();
    let section = test_sections(user, false)[0].2.clone();
    assert_valid_ui_node(&section, plugin);
    assert!(
        section["children"][0]["action"]
            .as_str()
            .unwrap()
            .contains("/photo.png?")
    );
    rig.after(
        "equicord:extension-click",
        &json!({"owner":plugin,"slot":"profile_section","action":section["children"][1]["action"]}).to_string(),
    );
    let banner = rig.storage(plugin)["image"].clone();
    assert_eq!(banner["height"], 288);
    assert_eq!(
        banner["src"],
        "https://cdn.discordapp.com/banners/248339671629299742/a_banner.webp?size=1024&animated=true"
    );
    rig.click("header_bar", plugin, plugin, json!({}));
    let icon = rig.storage(plugin)["image"].clone();
    assert_eq!(icon["height"], 720);
    assert_eq!(
        icon["src"],
        "https://cdn.discordapp.com/channel-icons/123/group.png?size=1024"
    );
    settings_model::remove("plugins.ViewIcons.format");
}

#[test]
fn a_header_bar_factory_is_asked_again_and_its_newest_click_handler_runs() {
    let mut rig = Rig::new();
    rig.load(
        "HeaderFactoryTest",
        r#"let count = 0;
        equicord.definePlugin({
            headerBarButton: {
                location: "channeltoolbar",
                priority: 3,
                render: () => count === 1 ? null : { icon: "icons/Pin.svg", tooltip: `Count ${count}`, onClick: () => equicord.storage.set("clicked", ++count) },
            },
        })"#,
    );
    let meta = || {
        crate::plugin_api::extensions::all_entries()
            .into_iter()
            .find(|entry| entry.owner == "HeaderFactoryTest" && entry.slot == "header_bar")
            .map(|entry| entry.meta)
    };
    let shown = meta().expect("the button was not added");
    assert_eq!(shown["tooltip"], json!("Count 0"));
    assert_eq!(shown["location"], json!("channeltoolbar"));
    assert_eq!(shown["priority"], json!(3));
    rig.click("header_bar", "HeaderFactoryTest", "HeaderFactoryTest", json!({}));
    assert_eq!(rig.storage("HeaderFactoryTest")["clicked"], json!(1));
    rig.after("equicord:render-header-bar", "{}");
    assert_eq!(meta().expect("the hidden button was removed")["visible"], json!(false));
    rig.disable("HeaderFactoryTest");
    assert_eq!(meta(), None);
}

#[test]
fn sidebar_chat_opens_under_its_header_bar_button_and_its_button_closes_it() {
    let mut rig = Rig::new();
    rig.builtin("SidebarChat");
    let meta = || {
        crate::plugin_api::extensions::all_entries()
            .into_iter()
            .find(|entry| entry.owner == "SidebarChat" && entry.slot == "header_bar")
            .expect("the button was not added")
            .meta
    };
    rig.click(
        "header_bar",
        "SidebarChat",
        "sidebar-chat",
        json!({ "channelId": "154" }),
    );
    let open = meta();
    assert_eq!(open["popout"]["type"], json!("stack"), "{open}");
    assert!(open["node"].is_null(), "the panel replaced the button: {open}");
    rig.click("header_bar", "SidebarChat", "sidebar-chat", json!({}));
    assert!(meta()["popout"].is_null(), "the panel stayed open");
    rig.disable("SidebarChat");
}

#[test]
fn prepare_option_fills_display_names_down_to_the_choices() {
    let mut rig = Rig::new();
    rig.load(
        "PrepareOptionTest",
        r#"equicord.definePlugin({
            start() {
                const { prepareOption, OptionalMessageOption } = equicord.commands;
                equicord.storage.set("command", prepareOption({
                    name: "pick",
                    description: "Pick one",
                    options: [{ name: "kind", description: "Kind", type: 3, choices: [{ name: "fast", value: 1 }] }, OptionalMessageOption],
                }));
            },
        })"#,
    );
    let command = &rig.storage("PrepareOptionTest")["command"];
    assert_eq!(command["displayName"], json!("pick"));
    assert_eq!(command["displayDescription"], json!("Pick one"));
    assert_eq!(command["options"][0]["displayName"], json!("kind"));
    assert_eq!(command["options"][0]["choices"][0]["displayName"], json!("fast"));
    assert_eq!(command["options"][1]["displayName"], json!("message"));
    rig.disable("PrepareOptionTest");
}

#[test]
fn channel_badges_read_the_current_thread_state() {
    use crate::plugin_api::extensions;
    let mut rig = Rig::new();
    let id = "300000000000000001";
    crate::api::state::ingest("CHANNEL_CREATE", r#"{"id":"321","guild_id":"20","type":0,"nsfw":true}"#);
    let thread = json!({ "id": id, "guild_id": "20", "type": 11, "parent_id":"321", "name": "Test", "thread_metadata": {"locked": true} });
    crate::api::state::ingest("THREAD_CREATE", &thread.to_string());
    extensions::record_active_channel(id.parse().unwrap());
    settings_model::set("plugins.ChannelBadges.oneBadgePerChannel", true);
    rig.builtin("ChannelBadges");
    rig.after("equicord:render-header-bar", "{}");
    rig.pump();
    let badge = extensions::all_entries()
        .into_iter()
        .find(|entry| entry.owner == "ChannelBadges")
        .unwrap();
    assert_eq!(badge.meta["node"]["type"], "badge");
    assert_eq!(badge.meta["node"]["text"], "Locked");
    assert_eq!(badge.meta["tooltip"], "This channel is locked.");
    for option in ["showLockedBadge", "showPublicThreadBadge"] {
        let key = format!("plugins.ChannelBadges.{option}");
        settings_model::set(&key, false);
        rig.engine.handle(Task::Setting(key));
        rig.after("equicord:render-header-bar", "{}");
        rig.pump();
        let badge = extensions::all_entries()
            .into_iter()
            .find(|entry| entry.owner == "ChannelBadges");
        if option == "showLockedBadge" {
            assert_eq!(badge.unwrap().meta["node"]["text"], "NSFW");
        } else {
            assert_eq!(badge.unwrap().meta["visible"], false);
        }
    }
    for option in ["oneBadgePerChannel", "showLockedBadge", "showPublicThreadBadge"] {
        settings_model::remove(&format!("plugins.ChannelBadges.{option}"));
    }
    rig.disable("ChannelBadges");
    extensions::clear_active_channel();
    crate::api::state::reset();
}

#[test]
fn character_counter_keeps_selection_on_refresh_and_clears_it_on_switch() {
    use crate::plugin_api::extensions;
    let mut rig = Rig::new();
    plugins::natives::register("getDraft", |_| Ok(json!("a🔥")));
    extensions::record_active_channel(300000000000000001);
    rig.builtin("CharacterCounter");
    let text = || {
        extensions::visible_for_slot("chat_button")
            .into_iter()
            .find(|entry| entry.owner == "CharacterCounter")
            .unwrap()
            .meta["node"]["text"]
            .clone()
    };
    rig.after(
        "equicord:draft-selection",
        r#"{"channelId":"300000000000000001","length":3,"selected":2}"#,
    );
    assert_eq!(text(), "2/3/2000");
    rig.after("USER_UPDATE", "{}");
    assert_eq!(text(), "2/3/2000");
    rig.after("equicord:channel-select", r#"{"channelId":"456"}"#);
    assert_eq!(text(), "3/2000");
    rig.disable("CharacterCounter");
    extensions::clear_active_channel();
}

#[test]
fn preview_message_shows_its_button_only_while_the_draft_has_text() {
    let mut rig = Rig::new();
    plugins::natives::register("getDraft", |args| Ok(json!(if args[0] == "3" { "saved" } else { "" })));
    rig.builtin("PreviewMessage");
    rig.builtin("DraftNavigator");
    rig.pump();
    let shown = |owner: &str| {
        crate::plugin_api::extensions::list(Some("chat_button"), None)
            .as_array()
            .is_some_and(|entries| entries.iter().any(|entry| entry["owner"] == owner))
    };
    assert!(!shown("PreviewMessage"));
    assert!(shown("DraftNavigator"));
    rig.after("equicord:channel-select", r#"{"channelId":"1"}"#);
    rig.after("equicord:draft-change", r#"{"channelId":"1","draft":"hello"}"#);
    rig.pump();
    assert!(shown("PreviewMessage"));
    rig.after("equicord:draft-change", r#"{"channelId":"2","draft":""}"#);
    rig.pump();
    assert!(shown("PreviewMessage"));
    rig.after("equicord:channel-select", r#"{"channelId":"2"}"#);
    rig.pump();
    assert!(!shown("PreviewMessage"));
    rig.after("equicord:channel-select", r#"{"channelId":"3"}"#);
    rig.pump();
    assert!(shown("PreviewMessage"));
    rig.after("equicord:draft-change", r#"{"channelId":"3","draft":""}"#);
    rig.pump();
    assert!(!shown("PreviewMessage"));
    rig.disable("PreviewMessage");
    rig.disable("DraftNavigator");
}

#[test]
fn composer_edits_pass_a_string_to_their_natives() {
    let mut rig = Rig::new();
    plugins::natives::register("insertText", |args| Ok(json!(["insert", args[0]])));
    plugins::natives::register("setDraft", |args| Ok(json!(["set", args[0]])));
    rig.load(
        "TestComposerEdit",
        r#"equicord.definePlugin({ start() {
            equicord.storage.set("out", [equicord.composer.insertText("hi"), equicord.composer.setDraft(42)]);
        } })"#,
    );
    assert_eq!(
        rig.storage("TestComposerEdit")["out"],
        json!([["insert", "hi"], ["set", "42"]])
    );
    rig.disable("TestComposerEdit");
}

#[test]
fn server_search_filters_guilds_and_direct_messages_before_navigating() {
    let mut rig = Rig::new();
    let plugin = "ServerSearch";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name ServerSearch\n"))
        .unwrap();
    settings_model::set("plugins.ServerSearch.enabled", true);
    rig.load(plugin,&["((equicord)=>{\n",code,r#"
        })({...equicord,
            stores:{...equicord.stores,guilds:()=>[{id:"1",name:"Test Guild"}],
                channels:()=>[{id:"2",type:0,guild_id:"1",name:"chat"},{id:"3",type:2,guild_id:"1",name:"chat"},
                    {id:"4",type:1,recipients:[{id:"5",username:"Alice"}]}]},
            native:{...equicord.native,openChannel:(id,guild)=>{equicord.storage.set("opened",[id,guild]);return true;}},
            ui:{...equicord.ui,modals:{...equicord.ui.modals,open(opts) {
                Promise.resolve().then(()=>{
                    opts.onAction("query","GUILD cha");
                    opts.onAction("query","@alice");
                    opts.onAction("open:4");
                });
                return {update({body}) {
                    equicord.storage.set(body.children[0].value,body.children[1].children.map(x=>x.action));
                },close(){opts.onClose();}};
            }}}
        });
    "#].concat());
    rig.click("server_list", plugin, "server-search", json!({}));
    rig.pump();
    let data = rig.storage(plugin);
    assert_eq!(data["GUILD cha"], json!(["open:2"]));
    assert_eq!(data["@alice"], json!(["open:4"]));
    assert_eq!(data["opened"], json!(["4", null]));
    rig.disable(plugin);
    assert!(
        !crate::plugin_api::extensions::visible_for_slot("server_list")
            .iter()
            .any(|entry| entry.owner == plugin)
    );
}

#[test]
fn server_info_opens_profiles_and_lists_shared_guild_icons() {
    let mut rig = Rig::new();
    let plugin = "ServerInfo";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name ServerInfo\n"))
        .unwrap();
    settings_model::set("plugins.ServerInfo.enabled", true);
    rig.load(plugin,&["((equicord)=>{\n",code,r#"
        })({...equicord,
            stores:{...equicord.stores,guilds:()=>Array.from({length:4},(_,i)=>({
                id:String(i+1),name:"Guild "+i,icon:i===0?"a_one":null,members:[{user_id:"42"}]
            })),guild:()=>({id:"1",members:[{user_id:"42"}]})},
            native:{...equicord.native,openUserProfile:id=>equicord.storage.set("user",id)},
            RestAPI:{...equicord.RestAPI,get:async()=>({body:{id:"1",name:"Guild",icon:"a_one",banner:"two",owner_id:"42"}})},
            ui:{...equicord.ui,modals:{...equicord.ui.modals,open(opts) {
                if(opts.body.type==="image") {
                    equicord.storage.set("large"+opts.body.height,opts.body.src);
                    return {};
                }
                Promise.resolve().then(()=>{
                    opts.onAction("icon");
                    opts.onAction("banner");
                    opts.onAction("tab:mutual");
                });
                return {update({body}) {
                    const row=body.children.at(-1).children[0];
                    equicord.storage.set("row",row);
                    opts.onAction(row.action);
                }};
            }}}
        });
    "#].concat());
    let menu = json!({"navId":"guild-header-popout","navIds":["guild-header-popout"],"guildId":"1","children":[[{"id":"privacy","native":true}]]});
    let Some(Verdict::Replace(out)) = rig.before("equicord:context-menu-patch", &menu.to_string()) else {
        panic!("missing menu")
    };
    assert!(out.contains("CircleInformation.svg"), "{out}");
    rig.click(
        "context_menu",
        plugin,
        "vc-server-info",
        json!({"target":"guild-header-popout","guildId":"1"}),
    );
    rig.pump();
    let data = rig.storage(plugin);
    assert_eq!(
        data["large512"],
        "https://cdn.discordapp.com/icons/1/a_one.gif?size=2048"
    );
    assert_eq!(
        data["large384"],
        "https://cdn.discordapp.com/banners/1/two.webp?size=2048"
    );
    assert_eq!(data["user"], "42");
    assert_eq!(data["row"]["children"][2]["name"], "Guild 0");
    assert_eq!(data["row"]["children"][5]["text"], "+1");
}

#[test]
fn modal_plugins_open_code_image_and_markdown_nodes() {
    fn nodes<'a>(node: &'a Value, kind: &str, found: &mut Vec<&'a Value>) {
        if node["type"] == kind {
            found.push(node);
        }
        for child in node["children"].as_array().into_iter().flatten() {
            nodes(child, kind, found);
        }
    }
    fn last_opened() -> Value {
        let opened = crate::components::plugin_modal::OPENED.lock().unwrap();
        let body = opened.last().cloned().expect("a modal was opened");
        assert_valid_ui_node(&body, "opened");
        body
    }
    let mut rig = Rig::new();
    let guild = "1000000000000000001";
    crate::api::rest::set_test_mock(Some(move |req: &Value| {
        let text = match req["path"].as_str().unwrap_or_default() {
            path if path.starts_with("/guilds/") => {
                json!({ "id": guild, "name": "Test Guild", "icon": "a_1f", "banner": "2e", "description": "About", "owner_id": "1000000000000000003" })
                    .to_string()
            }
            "/users/1000000000000000003/profile" => json!({ "user": { "global_name": "Alice" } }).to_string(),
            path if path.starts_with("/streams/") => json!({ "url": "https://media.example/preview.jpg" }).to_string(),
            _ => "{}".to_owned(),
        };
        Ok(crate::api::rest::Response {
            status: 200,
            headers: std::collections::BTreeMap::new(),
            bytes: text.as_bytes().to_vec(),
            text,
        })
    }));
    crate::api::state::ingest(
        "GUILD_CREATE",
        &json!({ "id": guild, "name": "Test Guild" }).to_string(),
    );
    for p in ["ViewRaw", "ServerInfo", "SendTimestamps", "BiggerStreamPreview"] {
        rig.builtin(p);
    }
    rig.pump();

    rig.click(
        "context_menu",
        "ViewRaw",
        "vc-view-guild-raw",
        json!({ "target": "guild-context", "guildId": guild }),
    );
    let mut code = Vec::new();
    let body = last_opened();
    nodes(&body, "code", &mut code);
    assert_eq!(code[0]["language"], "json");
    assert!(
        matches!(code[..], [node] if node["text"].as_str().unwrap().contains("\"name\": \"Test Guild\"")),
        "{body}"
    );

    let _ = rig.before(
        "equicord:context-menu-patch",
        &json!({
            "navId": "guild-context",
            "navIds": ["guild-context"],
            "guildId": guild,
            "children": [[{ "id": "privacy", "native": true }]],
        })
        .to_string(),
    );
    rig.click(
        "context_menu",
        "ServerInfo",
        "vc-server-info",
        json!({ "target": "guild-context", "guildId": guild }),
    );
    rig.pump();
    let mut images = Vec::new();
    let body = last_opened();
    let mut mentions = Vec::new();
    nodes(&body, "user_mention", &mut mentions);
    assert_eq!(
        mentions,
        [&json!({ "type": "user_mention", "userId": "1000000000000000003", "name": "Alice" })]
    );
    nodes(&body, "image", &mut images);
    let images: Vec<_> = images
        .iter()
        .map(|image| (image["src"].clone(), image["height"].clone()))
        .collect();
    assert_eq!(
        images,
        [
            (
                json!(format!("https://cdn.discordapp.com/icons/{guild}/a_1f.gif?size=512")),
                Value::Null
            ),
            (
                json!(format!("https://cdn.discordapp.com/banners/{guild}/2e.webp?size=1024")),
                json!(334)
            ),
        ]
    );

    rig.click("chat_button", "SendTimestamps", "send-timestamp", json!({}));
    let (mut markdown, mut code) = (Vec::new(), Vec::new());
    let body = last_opened();
    nodes(&body, "markdown", &mut markdown);
    nodes(&body, "code", &mut code);
    let styles: String = markdown
        .iter()
        .map(|node| {
            let text = node["text"].as_str().unwrap();
            assert!(text.starts_with("<t:") && text.ends_with('>'), "{text}");
            &text[text.len() - 2..text.len() - 1]
        })
        .collect();
    assert_eq!(styles, "RtTdsSDfF");
    assert!(
        matches!(code[..], [node] if node["text"].as_str().unwrap().ends_with(":f>")),
        "{body}"
    );

    rig.after(
        "STREAM_CREATE",
        &json!({ "stream_key": format!("guild:{guild}:20:848339671629299742") }).to_string(),
    );
    rig.after(
        "STREAM_DELETE",
        &json!({ "stream_key": format!("guild:{guild}:19:848339671629299742") }).to_string(),
    );
    rig.click(
        "context_menu",
        "BiggerStreamPreview",
        "view-stream-preview",
        json!({ "target": "user-context", "userId": "848339671629299742" }),
    );
    rig.pump();
    assert_eq!(
        last_opened(),
        json!({ "type": "image", "src": "https://media.example/preview.jpg", "width": 912, "height": 513 })
    );

    for p in ["ViewRaw", "ServerInfo", "SendTimestamps", "BiggerStreamPreview"] {
        plugins::unregister(p);
    }
    crate::api::rest::clear_test_mock();
    crate::api::state::reset();
}

#[test]
fn permission_rows_copy_the_clicked_role_or_member_id() {
    use crate::api::state;
    let mut rig = Rig::new();
    state::reset();
    state::ingest(
        "GUILD_CREATE",
        r#"{"id":"10","roles":[{"id":"11","name":"Mod","position":1,"permissions":"8"}],"channels":[{"id":"20","type":0,"name":"chat","permission_overwrites":[{"id":"11","type":0,"allow":"8","deny":"0"},{"id":"12","type":1,"allow":"4","deny":"0"}]}]}"#,
    );
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name PermissionsViewer\n"))
        .unwrap();
    settings_model::set("plugins.PermissionsViewer.enabled", true);
    rig.load(
        "PermissionsViewer",
        &[
            "((equicord) => {\n",
            code,
            r#"
    })({
        ...equicord,
        native: {...equicord.native, copyToClipboard(text) { equicord.storage.set("copied", text); }},
        ui: {...equicord.ui,
            modals: {...equicord.ui.modals, open(options) {
                for (const row of options.body.children[0].children) {
                    options.onAction(row.contextAction, undefined, {clientX:30,clientY:40});
                }
                return { update() {}, close() {} };
            }},
            contextMenus: {...equicord.ui.contextMenus, open(pointer, id, items) {
                items[0].action();
                equicord.storage.set(items[0].id, [pointer, equicord.storage.get("copied")]);
            }},
        },
    });"#,
        ]
        .concat(),
    );
    let menu = json!({"navId":"channel-context","navIds":["channel-context"],"channelId":"20","guildId":"10","children":[[{"id":"mute-channel","native":0}]]});
    rig.before("equicord:context-menu-patch", &menu.to_string());
    rig.click(
        "context_menu",
        "PermissionsViewer",
        "perm-viewer-permissions",
        json!({"target":"channel-context","channelId":"20","guildId":"10"}),
    );
    rig.pump();
    let modal = rig.storage("PermissionsViewer");
    let point = json!({"clientX":30,"clientY":40});
    assert_eq!(modal["copy-role-id"], json!([point, "11"]));
    assert_eq!(modal["copy-user-id"], json!([point, "12"]));
    state::reset();
}

#[test]
fn cursor_buddy_fades_near_the_pointer_and_stops_roaming_when_it_moves() {
    let mut rig = Rig::new();
    let plugin = "CursorBuddy";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name CursorBuddy\n"))
        .unwrap();
    settings_model::set("plugins.CursorBuddy.enabled", true);
    settings_model::put("plugins.CursorBuddy.buddy", json!("fathorse"));
    settings_model::put("plugins.CursorBuddy.speed", json!(30));
    rig.load(
        plugin,
        &[
            r#"
            let view;
            equicord.gateway.on("test:pointer", data => view = data);
            ((equicord, Date, Math) => {
            "#,
            code,
            r#"
            })({...equicord, ui: {...equicord.ui, overlay: {
                viewport: () => ({width:900, height:600, ...view}),
                draw: items => equicord.storage.set("sprite", items[0])
            }}}, {now: () => view.time}, Object.assign(Object.create(Math), {random: () => 0}));
            "#,
        ]
        .concat(),
    );
    let mut frame = |time, x, y| {
        rig.after("test:pointer", &json!({ "time":time, "x":x, "y":y }).to_string());
        rig.engine.fire_all_timers();
        rig.storage(plugin)["sprite"].clone()
    };
    let idle = frame(100, 60, 60);
    assert_eq!(idle["opacity"], 0.15);
    assert_eq!(idle["sprite"]["row"], 2);
    assert_eq!(frame(200, 96, 60)["opacity"], 0.575);
    assert_eq!(frame(9100, 96, 60)["x"], 0);
    let roaming = frame(9300, 96, 60);
    assert_eq!(roaming["opacity"], 0.8);
    assert_eq!(roaming["sprite"]["row"], 2);
    assert!((11.0..12.0).contains(&roaming["y"].as_f64().unwrap()));
    let following = frame(9400, 680, 350);
    assert_eq!(following["opacity"], 1);
    assert_eq!(following["sprite"]["row"], 0);
    assert!(following["x"].as_f64().unwrap() > 26.0);
    settings_model::remove("plugins.CursorBuddy.speed");
    settings_model::remove("plugins.CursorBuddy.buddy");
}

#[test]
fn recent_dm_switcher_pages_in_reverse_and_respects_toast_duration() {
    let mut rig = Rig::new();
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name RecentDMSwitcher\n"))
        .unwrap();
    settings_model::set("plugins.RecentDMSwitcher.enabled", true);
    settings_model::put("plugins.RecentDMSwitcher.overlayRowLength", json!(3));
    rig.load(
        "RecentDMSwitcher",
        &[
            "((equicord) => {\n",
            code,
            r#"
        })({...equicord,
            stores: {...equicord.stores, activeChannelId: () => "1", channel: id => ({id, name:"Group " + id, type:3})},
            native: {...equicord.native, openChannel: id => equicord.storage.set("opened",id)},
            notifications: {...equicord.notifications, show: data => equicord.storage.set("notice",data)},
            ui: {...equicord.ui, overlay: {
                viewport: () => ({width:900,height:600}),
                draw: frame => equicord.storage.set("frame",frame)
            }}
        });
        "#,
        ]
        .concat(),
    );
    rig.pump();
    for id in ["4", "3", "2", "1"] {
        rig.after("equicord:channel-select", &json!({"channelId":id}).to_string());
    }
    let reverse = r#"{"key":"tab","ctrl":true,"shift":true}"#;
    assert!(matches!(rig.before("equicord:keydown", reverse), Some(Verdict::Drop)));
    let saved = rig.storage("RecentDMSwitcher");
    let frame = saved["frame"].as_array().unwrap();
    assert_eq!(frame[2]["text"], "Group 4");
    assert_eq!(frame[4]["color"], "#5865f2");
    assert!(saved["opened"].is_null());
    rig.after("CHANNEL_DELETE", r#"{"id":"3"}"#);
    let frame = rig.storage("RecentDMSwitcher");
    assert!(
        frame["frame"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["text"] == "Group 4")
    );
    rig.after("equicord:modifiers", r#"{"ctrl":false,"shift":false}"#);
    let saved = rig.storage("RecentDMSwitcher");
    assert_eq!(saved["frame"], json!([]));
    assert_eq!(saved["opened"], "4");
    settings_model::put("plugins.RecentDMSwitcher.visualStyle", json!("toast"));
    settings_model::put("plugins.RecentDMSwitcher.toastDurationMs", json!(800));
    rig.before("equicord:keydown", r#"{"key":"tab","ctrl":true}"#);
    let saved = rig.storage("RecentDMSwitcher");
    assert_eq!(saved["notice"]["toast"]["timeout"], 800);
    assert_eq!(saved["notice"]["noPersist"], true);
    for key in ["overlayRowLength", "visualStyle", "toastDurationMs"] {
        settings_model::remove(&format!("plugins.RecentDMSwitcher.{key}"));
    }
}

#[test]
fn party_mode_shows_combos_for_typing_at_each_intensity() {
    let mut rig = Rig::new();
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name PartyMode\n"))
        .unwrap();
    settings_model::set("plugins.PartyMode.enabled", true);
    rig.load(
        "PartyMode",
        &[
            "((equicord) => {\n",
            code,
            r#"
    })({...equicord, ui: {...equicord.ui, overlay: {
        viewport: () => ({ width: 900, height: 600 }),
        draw: frame => equicord.storage.set("frame", frame)
    }}});
    "#,
        ]
        .concat(),
    );
    rig.after("equicord:keydown", r#"{"key":"a","textInputFocused":false}"#);
    for _ in 0..4 {
        rig.after("equicord:keydown", r#"{"key":"a","textInputFocused":true}"#);
    }
    rig.engine.fire_all_timers();
    assert!(rig.storage("PartyMode")["frame"].is_null());
    for (level, count, label, size) in [(0, 6, "5x", 16), (1, 14, "6x", 12), (2, 29, "7x", 25)] {
        settings_model::put("plugins.PartyMode.superIntensePartyMode", json!(level));
        rig.after("equicord:keydown", r#"{"key":"b","textInputFocused":true}"#);
        rig.engine.fire_all_timers();
        let stored = rig.storage("PartyMode");
        let items = stored["frame"].as_array().unwrap();
        assert_eq!(items.len(), count);
        assert_eq!(items[count - 2]["size"], size);
        assert_eq!(items[count - 1]["text"], label);
    }
    settings_model::remove("plugins.PartyMode.superIntensePartyMode");
}

#[test]
fn disabling_a_plugin_clears_only_its_overlay() {
    use crate::plugin_api::overlay::has_frame;
    let mut rig = Rig::new();
    for owner in ["TestOverlayA", "TestOverlayB"] {
        rig.load(
            owner,
            r#"equicord.definePlugin({
            start() {
                equicord.ui.overlay.draw([{ x: 1, y: 2, size: 10, text: "❄" }]);
            }
        })"#,
        );
        assert!(has_frame(owner));
    }
    settings_model::set("plugins.TestOverlayA.enabled", false);
    rig.engine
        .handle(Task::Setting("plugins.TestOverlayA.enabled".to_owned()));
    assert!(!has_frame("TestOverlayA"));
    assert!(has_frame("TestOverlayB"));
    drop(rig);
    assert!(!has_frame("TestOverlayB"));
}

#[test]
fn pin_icon_tracks_uncached_rows_until_history_arrives() {
    use crate::api::state;
    use crate::plugin_api::extensions::visible_for_slot;
    use crate::plugin_api::message_accessories::{DECORATION, resolve_nodes};

    const CHANNEL: u64 = 234567890123456789;
    const MESSAGE: u64 = 123456789012345678;
    let mut rig = Rig::new();
    state::reset();
    rig.builtin("PinIcon");
    crate::plugin_api::message_decorations::remember_rendered(CHANNEL, MESSAGE);
    let icons = || resolve_nodes(DECORATION, CHANNEL, MESSAGE, visible_for_slot(DECORATION));
    icons();
    rig.pump();
    assert!(icons().is_empty());
    for (event, pinned) in [
        ("MESSAGE_UPDATE", true),
        ("MESSAGE_UPDATE", false),
        ("MESSAGE_UPDATE", true),
        ("MESSAGE_CREATE", false),
        ("MESSAGE_UPDATE", true),
    ] {
        let data = json!({"channel_id":CHANNEL.to_string(),"id":MESSAGE.to_string(),"pinned":pinned}).to_string();
        state::ingest(event, &data);
        rig.after(event, &data);
        icons();
        rig.pump();
        let rows = icons();
        assert_eq!(rows.len(), usize::from(pinned), "{event} pinned={pinned}");
        if pinned {
            assert_eq!(rows[0].meta["node"]["icon"], "icons/Pin.svg");
        }
    }
    state::reset();
}

#[test]
fn platform_indicators_appear_in_chat_once_the_presence_arrives() {
    use crate::plugin_api::extensions::visible_for_slot;
    use crate::plugin_api::message_accessories::{DECORATION, resolve_nodes};

    const CHANNEL: u64 = 234567890123456789;
    const FRIEND: (u64, &str) = (123456789012345678, "200000000000000001");
    const OWN: (u64, &str) = (345678901234567890, "200000000000000002");
    const MEMBER: (u64, &str) = (456789012345678901, "200000000000000003");
    let icons = |(message, _): (u64, &str)| {
        resolve_nodes(DECORATION, CHANNEL, message, visible_for_slot(DECORATION))
            .into_iter()
            .map(|entry| entry.meta["node"]["children"][0]["icon"].clone())
            .collect::<Vec<_>>()
    };
    let mut rig = Rig::new();
    crate::api::state::reset();
    let ready = json!({ "user": { "id": OWN.1, "username": "own" } }).to_string();
    crate::api::state::ingest("READY", &ready);
    for (message, author) in [FRIEND, OWN, MEMBER] {
        crate::api::state::ingest(
            "MESSAGE_CREATE",
            &json!({
                "id": message.to_string(), "channel_id": CHANNEL.to_string(), "content": "hi",
                "author": { "id": author, "username": "someone" },
            })
            .to_string(),
        );
    }
    rig.builtin("PlatformIndicators");
    for row in [FRIEND, OWN, MEMBER] {
        icons(row);
        rig.pump();
        assert!(icons(row).is_empty());
    }
    let status = json!({ "mobile": "online" });
    let member = json!({
        "user": { "id": MEMBER.1 },
        "presence": { "user": { "id": MEMBER.1 }, "status": "idle", "client_status": { "web": "idle" } },
    });
    let sessions = json!([{ "status": "online", "client_info": { "client": "desktop" } }]);
    for (event, data) in [
        (
            "PRESENCE_UPDATE",
            json!({ "user": { "id": FRIEND.1 }, "status": "online", "client_status": status }),
        ),
        ("SESSIONS_REPLACE", sessions),
        (
            "GUILD_MEMBER_LIST_UPDATE",
            json!({ "ops": [{ "op": "UPDATE", "item": { "member": member } }] }),
        ),
    ] {
        crate::api::state::ingest(event, &data.to_string());
        rig.after(event, &data.to_string());
    }
    for (row, icon) in [
        (FRIEND, "equicord/platform/mobile.svg"),
        (OWN, "equicord/platform/desktop.svg"),
        (MEMBER, "equicord/platform/web.svg"),
    ] {
        icons(row);
        rig.pump();
        assert_eq!(icons(row), [json!(icon)]);
    }
    let offline = json!({"user":{"id":FRIEND.1},"status":"offline"}).to_string();
    crate::api::state::ingest("PRESENCE_UPDATE", &offline);
    rig.after("PRESENCE_UPDATE", &offline);
    icons(FRIEND);
    rig.pump();
    assert!(icons(FRIEND).is_empty());
    let ready = json!({
        "user":{"id":OWN.1},
        "sessions":[{"status":"idle","client_info":{"client":"mobile"}}],
        "presences":[{"user":{"id":OWN.1},"client_status":{"web":"online"}}]
    })
    .to_string();
    crate::api::state::ingest("READY", &ready);
    rig.after("READY", &ready);
    crate::api::state::ingest(
        "MESSAGE_CREATE",
        &json!({"id":OWN.0.to_string(),"channel_id":CHANNEL.to_string(),"author":{"id":OWN.1}}).to_string(),
    );
    icons(OWN);
    rig.pump();
    assert_eq!(icons(OWN), [json!("equicord/platform/mobile.svg")]);
    rig.after("SESSIONS_REPLACE", "[]");
    icons(OWN);
    rig.pump();
    assert!(icons(OWN).is_empty());
    plugins::unregister("PlatformIndicators");
}

#[test]
fn the_edit_box_button_is_only_for_your_own_messages() {
    let mut rig = Rig::new();
    crate::api::state::ingest("READY", r#"{"user":{"id":"848339671629299742","username":"thororen"}}"#);
    rig.builtin("AddAttachments");
    rig.pump();
    for (id, author) in [("7101", "848339671629299742"), ("7102", "1")] {
        crate::api::state::ingest(
            "MESSAGE_CREATE",
            &json!({ "id": id, "channel_id": "7100", "type": 0, "flags": 0, "author": { "id": author }, "attachments": [] })
                .to_string(),
        );
        rig.after(
            "equicord:message-edit",
            &json!({ "channelId": "7100", "messageId": id }).to_string(),
        );
    }
    rig.pump();
    let entries = crate::plugin_api::extensions::visible_for_slot("chat_button");
    let button = entries.iter().find(|entry| entry.owner == "AddAttachments").unwrap();
    assert_eq!(button.meta["chat"], "edit");
    assert_eq!(button.meta["messageIds"], json!(["7101"]));
    plugins::unregister("AddAttachments");
}

#[test]
fn friend_codes_retries_on_refresh_and_marks_only_the_copied_link() {
    let mut rig = Rig::new();
    let plugin = "FriendCodes";
    let (_, code) = BUILTIN
        .iter()
        .find(|(_, code)| code.starts_with("// @name FriendCodes\n"))
        .unwrap();
    settings_model::set("plugins.FriendCodes.enabled", true);
    rig.load(
        plugin,
        &[
            "let calls = 0; ((equicord) => {\n",
            code,
            r#"
        })({...equicord,
            RestAPI: {async get() {
                equicord.storage.set("calls", ++calls);
                if (calls === 1) throw new Error("offline");
                return {body:[{code:"alpha"},{code:"beta"}]};
            }},
            native: {...equicord.native, copyToClipboard(text) {
                equicord.storage.set("copied",text);
                return true;
            }}
        });"#,
        ]
        .concat(),
    );
    rig.render_ui(plugin, "");
    rig.pump();
    let error = rig.render_ui(plugin, "").unwrap();
    assert!(error.to_string().contains("Failed to load friend codes"));
    assert_eq!(rig.storage(plugin)["calls"], 1);
    rig.ui_action(plugin, "", "refresh", None);
    rig.pump();
    rig.ui_action(plugin, "", "copy:beta", None);
    assert_eq!(rig.storage(plugin)["copied"], "https://discord.gg/beta");
    let panel = rig.render_ui(plugin, "").unwrap();
    assert_eq!(panel["children"][1]["children"][0]["children"][1]["label"], "Copy");
    assert_eq!(panel["children"][2]["children"][0]["children"][1]["label"], "Copied!");
    rig.ui_action(plugin, "", "copy:missing", None);
    assert_eq!(rig.storage(plugin)["copied"], "https://discord.gg/beta");
    rig.disable(plugin);
}

#[test]
fn parity_e_and_f_plugins_run_their_core_paths() {
    let mut rig = Rig::new();
    let rest = rig.record_rest();
    crate::api::state::reset();

    // FakeProfileThemes decodes 3y3 colors from bio on USER_UPDATE and respects nitroFirst.
    let encoded_3y3: String = "[#112233,#445566]"
        .chars()
        .map(|c| char::from_u32(c as u32 + 0xe0000).unwrap())
        .collect();
    settings_model::set("plugins.FakeProfileThemes.nitroFirst", true);
    rig.builtin("FakeProfileThemes");
    let with_bio = json!({ "id": "848339671629299742", "bio": format!("hi {encoded_3y3}") }).to_string();
    let Some(Verdict::Replace(out)) = rig.before("USER_UPDATE", &with_bio) else {
        panic!("expected FakeProfileThemes to inject decoded theme_colors");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap()["theme_colors"],
        json!([0x112233, 0x445566])
    );
    let with_nitro = json!({
        "id": "848339671629299742",
        "bio": format!("hi {encoded_3y3}"),
        "theme_colors": [0xabcdef, 0x123456]
    })
    .to_string();
    assert!(matches!(rig.before("USER_UPDATE", &with_nitro), Some(Verdict::Pass)));
    settings_model::set("plugins.FakeProfileThemes.nitroFirst", false);
    let Some(Verdict::Replace(out)) = rig.before("USER_UPDATE", &with_nitro) else {
        panic!("expected FakeProfileThemes to prefer fake colors when nitroFirst is false");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap()["theme_colors"],
        json!([0x112233, 0x445566])
    );
    settings_model::set("plugins.FakeProfileThemes.nitroFirst", true);
    plugins::unregister("FakeProfileThemes");

    // FlattenCopyServerInfo flattens a copy-server-info submenu inline into guild-context.
    rig.builtin("FlattenCopyServerInfo");
    let menu = json!({
        "navId": "guild-context",
        "navIds": ["guild-context"],
        "guildId": "9001",
        "children": [[{
            "id": "copy-server-info",
            "label": "Copy Server Info",
            "children": [
                { "id": "copy-id", "label": "Copy Server ID" },
                { "id": "copy-link", "label": "Copy Server Link" }
            ]
        }]]
    })
    .to_string();
    let Some(Verdict::Replace(out)) = rig.before("equicord:context-menu-patch", &menu) else {
        panic!("expected FlattenCopyServerInfo to flatten submenu");
    };
    let parsed: Value = serde_json::from_str(&out).unwrap();
    let group = parsed["children"][0].as_array().unwrap();
    assert_eq!(group.len(), 2);
    assert_eq!(group[0]["id"], "copy-id");
    assert_eq!(group[1]["id"], "copy-link");
    plugins::unregister("FlattenCopyServerInfo");

    // FolderNotificationSettings adds Mute Folder for a server inside a folder.
    crate::plugin_api::user_settings::ingest(
        "READY",
        &json!({ "user_settings": { "guild_folders": [{ "id": 42, "name": "Dev", "guild_ids": ["9001", "9002"] }] } }),
    );
    crate::api::state::ingest(
        "READY",
        r#"{"user_guild_settings":{"entries":[{"guild_id":"9001","muted":true,"message_notifications":2}]}}"#,
    );
    rig.builtin("FolderNotificationSettings");
    let guild_menu = json!({
        "navId": "guild-context",
        "navIds": ["guild-context"],
        "guildId": "9001",
        "children": [[]]
    })
    .to_string();
    let Some(Verdict::Replace(out)) = rig.before("equicord:context-menu-patch", &guild_menu) else {
        panic!("expected FolderNotificationSettings context menu");
    };
    assert!(out.contains("vc-folderNotifications-muteFolder"));
    assert!(out.contains("vc-folderNotifications-unmuteFolder"));
    assert!(out.contains("Folder Notifications (Mixed)"));
    assert!(out.contains("vc-folderNotifications-notificationSettings"));
    rig.after(
        "READY",
        r#"{"user_guild_settings":[{"guild_id":"9001","muted":true},{"guild_id":"9002","muted":true}]}"#,
    );
    let Some(Verdict::Replace(out)) = rig.before("equicord:context-menu-patch", &guild_menu) else {
        panic!("missing folder menu after reconnect");
    };
    assert!(!out.contains("vc-folderNotifications-muteFolder"));
    assert!(out.contains("vc-folderNotifications-unmuteFolder"));
    crate::api::state::reset();
    plugins::unregister("FolderNotificationSettings");

    // EquiTweaks strips ONBOARDING on GUILD_UPDATE when noOnboarding is enabled.
    settings_model::set("plugins.EquiTweaks.noOnboarding", true);
    rig.builtin("EquiTweaks");
    let update = json!({ "id": "9001", "features": ["COMMUNITY", "ONBOARDING"] }).to_string();
    let Some(Verdict::Replace(out)) = rig.before("GUILD_UPDATE", &update) else {
        panic!("expected EquiTweaks to strip ONBOARDING on GUILD_UPDATE");
    };
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap()["features"],
        json!(["COMMUNITY"])
    );
    settings_model::set("plugins.EquiTweaks.noOnboarding", false);
    plugins::unregister("EquiTweaks");

    // FriendCodes loads /users/@me/invites when rendering settingsAboutComponent.
    rest.lock().unwrap().clear();
    rig.builtin("FriendCodes");
    let _ = rig.render_ui("FriendCodes", "");
    rig.pump();
    assert!(
        rest.lock()
            .unwrap()
            .iter()
            .any(|call| call["method"] == "GET" && call["path"] == "/users/@me/invites")
    );
    plugins::unregister("FriendCodes");
}
