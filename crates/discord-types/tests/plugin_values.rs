use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::iter::Enumerate;
use std::path::{Path, PathBuf};
use std::str::Lines;

use discord_types::shared::channel::ChannelType;
use discord_types::shared::message::{MessageType, TimestampStyle};
use discord_types::shared::relationship::RelationshipType;

const PLUGIN_ROOT: &str = "plugins/shared/discord";
const SHARED_FOLDER: &str = "plugins/shared/discord/shared";
const STORES_FOLDER: &str = "plugins/shared/discord/stores";
const CRATE_FOLDER: &str = "crates/discord-types/src/shared";
const GATEWAY_RS: &str = "gateway.rs";
const JS_SHIFT_LIMIT: u32 = 31;
const JS_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const JS_INT_MAX: u64 = 2_147_483_647;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Value {
    Number(u64),
    Text(String),
}

#[derive(Debug, PartialEq, Eq)]
struct Member {
    name: String,
    value: Value,
}

#[derive(Debug, PartialEq, Eq)]
struct TsEnum {
    name: String,
    members: Vec<Member>,
}

#[derive(Clone, Copy)]
enum Presence {
    Required,
    Optional,
}

const PLUGIN_FOLDERS: [(&str, Presence); 2] =
    [(SHARED_FOLDER, Presence::Required), (STORES_FOLDER, Presence::Optional)];

#[derive(Clone, Copy)]
enum Counterpart {
    Variant(fn(&Value) -> Option<String>),
    Constant {
        file: &'static str,
        newtype: Option<&'static str>,
    },
}

const COUNTERPARTS: [(&str, Counterpart); 6] = [
    ("ChannelType", Counterpart::Variant(numbered::<ChannelType>)),
    ("MessageType", Counterpart::Variant(numbered::<MessageType>)),
    ("RelationshipType", Counterpart::Variant(numbered::<RelationshipType>)),
    ("TimestampStyle", Counterpart::Variant(lettered)),
    (
        "MessageFlags",
        Counterpart::Constant {
            file: "message.rs",
            newtype: Some("MessageFlags"),
        },
    ),
    (
        "Route",
        Counterpart::Constant {
            file: "routes.rs",
            newtype: None,
        },
    ),
];

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Number(number) => write!(f, "{number}"),
            Value::Text(text) => write!(f, "\"{text}\""),
        }
    }
}

fn numbered<E: TryFrom<u8> + fmt::Debug>(value: &Value) -> Option<String> {
    let number = match value {
        Value::Number(number) => *number,
        Value::Text(_) => return None,
    };
    let variant = E::try_from(u8::try_from(number).ok()?).ok()?;
    Some(format!("{variant:?}"))
}

fn lettered(value: &Value) -> Option<String> {
    let text = match value {
        Value::Number(_) => return None,
        Value::Text(text) => text,
    };
    let style = TimestampStyle::try_from(text.as_str()).ok()?;
    Some(format!("{style:?}"))
}

fn parse_value(text: &str) -> Option<Value> {
    let text = text.trim();
    if let Some(inner) = text.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')) {
        return (!inner.contains(['"', '\\'])).then(|| Value::Text(inner.to_owned()));
    }
    if let Some((base, shift)) = text.split_once("<<") {
        let base: u64 = base.trim().parse().ok()?;
        let bit = 1u64.checked_shl(shift.trim().parse().ok()?)?;
        return base.checked_mul(bit).map(Value::Number);
    }
    text.parse().ok().map(Value::Number)
}

fn ts_value(text: &str) -> Result<Value, String> {
    let text = text.trim();
    let value = parse_value(text);
    let wide_shift = text.split_once("<<").is_some_and(|(_, shift)| {
        shift.trim().parse::<u32>().is_ok_and(|shift| shift >= JS_SHIFT_LIMIT)
            || matches!(value, Some(Value::Number(number)) if number > JS_INT_MAX)
    });
    if wide_shift {
        return Err(format!(
            "{text} is another number in JavaScript, which shifts within 32 bits"
        ));
    }
    match value {
        Some(Value::Number(number)) if number > JS_SAFE_INTEGER => Err(format!(
            "{text} is above {JS_SAFE_INTEGER}, the largest whole number JavaScript holds exactly"
        )),
        Some(value) => Ok(value),
        None => Err(format!("cannot read {text:?}")),
    }
}

fn unwrap_newtype<'a>(text: &'a str, newtype: Option<&str>) -> Option<&'a str> {
    match newtype {
        Some(name) => text.strip_prefix(name)?.strip_prefix('(')?.strip_suffix(')'),
        None => Some(text),
    }
}

fn screaming_snake(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    let mut after_lower = false;
    for c in name.chars() {
        if c.is_ascii_uppercase() && after_lower {
            out.push('_');
        }
        after_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        out.push(c.to_ascii_uppercase());
    }
    out
}

fn block<'a>(lines: &mut Enumerate<Lines<'a>>) -> Result<Vec<&'a str>, String> {
    let mut body = Vec::new();
    for (_, line) in lines.by_ref() {
        match line.trim() {
            "}" => return Ok(body),
            "" => {}
            line => body.push(line),
        }
    }
    Err("a block is not closed".to_owned())
}

fn ts_enums(source: &str) -> Result<Vec<TsEnum>, String> {
    let mut enums = Vec::new();
    let mut lines = source.lines().enumerate();
    while let Some((index, line)) = lines.next() {
        let line = line.trim();
        let name = match line
            .strip_prefix("export const enum ")
            .and_then(|rest| rest.strip_suffix(" {"))
        {
            Some(name) => name,
            None if line
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$'))
                .any(|word| word == "enum") =>
            {
                return Err(format!("line {}: cannot read the enum head {line:?}", index + 1));
            }
            None => continue,
        };
        let members = block(&mut lines)
            .map_err(|err| format!("{name}: {err}"))?
            .into_iter()
            .map(|line| {
                let (member, value) = line
                    .trim_end_matches(',')
                    .split_once(" = ")
                    .ok_or_else(|| format!("{name}: a member line cannot be read"))?;
                Ok(Member {
                    name: member.to_owned(),
                    value: ts_value(value).map_err(|err| format!("{name}.{member}: {err}"))?,
                })
            })
            .collect::<Result<Vec<Member>, String>>()?;
        enums.push(TsEnum {
            name: name.to_owned(),
            members,
        });
    }
    Ok(enums)
}

fn gateway_events(source: &str) -> Result<Vec<Vec<String>>, String> {
    let mut lines = source.lines().enumerate();
    let mut blocks = Vec::new();
    while lines
        .by_ref()
        .any(|(_, line)| line.trim() == "interface GatewayEvents {")
    {
        let keys = block(&mut lines)?
            .into_iter()
            .map(|line| {
                line.split_once(':')
                    .map(|(key, _)| {
                        let key = key.trim();
                        key.strip_suffix('?').unwrap_or(key).to_owned()
                    })
                    .ok_or_else(|| format!("GatewayEvents: cannot read {line:?}"))
            })
            .collect::<Result<Vec<String>, String>>()?;
        blocks.push(keys);
    }
    Ok(blocks)
}

fn rust_constants(source: &str) -> Result<BTreeMap<String, String>, String> {
    let mut constants = BTreeMap::new();
    let mut lines = source.lines();
    while let Some(line) = lines.next() {
        let Some(rest) = line.trim().strip_prefix("pub const ") else {
            continue;
        };
        if rest.starts_with("fn ") {
            continue;
        }
        let mut declaration = rest.to_owned();
        while !declaration.ends_with(';') {
            let Some(next) = lines.next() else {
                break;
            };
            declaration.push(' ');
            declaration.push_str(next.trim());
        }
        let (name, value) = declaration
            .split_once(": ")
            .and_then(|(name, rest)| Some((name, rest.split_once(" = ")?.1.strip_suffix(';')?)))
            .ok_or_else(|| format!("cannot read {line:?}"))?;
        if constants.insert(name.to_owned(), value.to_owned()).is_some() {
            return Err(format!("{name} is declared twice"));
        }
    }
    Ok(constants)
}

fn repository() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(folder: &str, file: &str) -> Result<String, String> {
    fs::read_to_string(repository().join(folder).join(file))
        .map_err(|err| format!("{folder}/{file}: cannot read it ({err})"))
}

fn ts_files(root: &Path) -> Result<Vec<(&'static str, String)>, String> {
    let mut files = Vec::new();
    for (folder, presence) in PLUGIN_FOLDERS {
        let entries = match (fs::read_dir(root.join(folder)), presence) {
            (Ok(entries), _) => entries,
            (Err(err), Presence::Optional) if err.kind() == io::ErrorKind::NotFound => continue,
            (Err(err), Presence::Required | Presence::Optional) => {
                return Err(format!("{folder}: cannot list it ({err})"));
            }
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|err| format!("{folder}: cannot list it ({err})"))?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry
                .file_type()
                .map_err(|err| format!("{folder}/{name}: cannot read its type ({err})"))?
                .is_dir()
            {
                return Err(format!("{folder}/{name}: a subfolder is not read"));
            }
            if name.ends_with(".ts") {
                names.push(name);
            }
        }
        names.sort();
        files.extend(names.into_iter().map(|name| (folder, name)));
    }
    Ok(files)
}

fn check_enum(at: &str, ts_enum: &TsEnum, counterpart: Counterpart, problems: &mut Vec<String>) -> Result<(), String> {
    let TsEnum {
        name: enum_name,
        members,
    } = ts_enum;
    match counterpart {
        Counterpart::Variant(variant_with) => {
            for Member { name, value } in members {
                match variant_with(value) {
                    Some(variant) if variant == *name => {}
                    Some(variant) => problems.push(format!(
                        "{at}.{name} = {value}, but that value is {enum_name}::{variant} in the crate"
                    )),
                    None => problems.push(format!(
                        "{at}.{name} = {value}, but the crate's {enum_name} has no variant with that value"
                    )),
                }
            }
        }
        Counterpart::Constant { file, newtype } => {
            let constants =
                rust_constants(&read(CRATE_FOLDER, file)?).map_err(|err| format!("{CRATE_FOLDER}/{file}: {err}"))?;
            if constants.is_empty() {
                problems.push(format!("{CRATE_FOLDER}/{file}: no pub const found"));
            }
            for Member { name, value } in members {
                let constant = screaming_snake(name);
                let Some(text) = constants.get(&constant) else {
                    problems.push(format!(
                        "{at}.{name} has no constant {constant} in {CRATE_FOLDER}/{file}"
                    ));
                    continue;
                };
                match unwrap_newtype(text, newtype).and_then(parse_value) {
                    Some(crate_value) if crate_value == *value => {}
                    Some(crate_value) => problems.push(format!(
                        "{at}.{name} = {value}, but {CRATE_FOLDER}/{file} has {constant} = {crate_value}"
                    )),
                    None => problems.push(format!(
                        "{CRATE_FOLDER}/{file}: cannot read the value of {constant}: {text}"
                    )),
                }
            }
        }
    }
    Ok(())
}

fn check_events(blocks: &[(String, Vec<String>)], constants: &BTreeMap<String, String>, problems: &mut Vec<String>) {
    if blocks.is_empty() {
        problems.push(format!("{PLUGIN_ROOT}: no interface GatewayEvents found"));
    } else if blocks.iter().all(|(_, events)| events.is_empty()) {
        problems.push(format!("{PLUGIN_ROOT}: GatewayEvents has no members"));
    }
    for (at, events) in blocks {
        for event in events {
            if constants.get(event) != Some(&format!("\"{event}\"")) {
                problems.push(format!(
                    "{at}: GatewayEvents.{event} has no constant {event} = \"{event}\" in {CRATE_FOLDER}/{GATEWAY_RS}"
                ));
            }
        }
    }
}

fn compare() -> Result<Vec<String>, String> {
    let counterparts: BTreeMap<&str, Counterpart> = COUNTERPARTS.into_iter().collect();
    let mut problems = Vec::new();
    let mut found = BTreeSet::new();
    let mut event_blocks = Vec::new();
    for (folder, file) in ts_files(&repository())? {
        let source = read(folder, &file)?;
        for events in gateway_events(&source).map_err(|err| format!("{folder}/{file}: {err}"))? {
            event_blocks.push((format!("{folder}/{file}"), events));
        }
        for ts_enum in ts_enums(&source).map_err(|err| format!("{folder}/{file}: {err}"))? {
            let at = format!("{folder}/{file}: {}", ts_enum.name);
            if !found.insert(ts_enum.name.clone()) {
                problems.push(format!("{at} is declared a second time"));
            }
            if ts_enum.members.is_empty() {
                problems.push(format!("{at} has no members"));
            }
            match counterparts.get(ts_enum.name.as_str()) {
                Some(counterpart) => check_enum(&at, &ts_enum, *counterpart, &mut problems)?,
                None => problems.push(format!("{at} has no counterpart in the crate")),
            }
        }
    }
    for name in counterparts.keys() {
        if !found.contains(*name) {
            problems.push(format!("{PLUGIN_ROOT}: no const enum {name} found"));
        }
    }

    let constants = rust_constants(&read(CRATE_FOLDER, GATEWAY_RS)?)
        .map_err(|err| format!("{CRATE_FOLDER}/{GATEWAY_RS}: {err}"))?;
    check_events(&event_blocks, &constants, &mut problems);
    Ok(problems)
}

#[test]
fn every_discord_value_of_the_plugins_has_the_same_value_in_the_crate() {
    let problems = compare().unwrap_or_else(|err| vec![err]);
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

const TS_SAMPLE: &str = r#"
export const enum Shape {
    Round = 1,
    Flag = 1 << 12,

    Letter = "t",
}

declare global {
    namespace Equicord {
        interface GatewayEvents {
            READY: Ready;
            CALL_CREATE: PrivateCall;
        }
    }
}
"#;

const RUST_SAMPLE: &str = r#"
pub const CURRENT_USER: &str = "/users/@me";
const CHANNELS: &str = "/channels/";
impl MessageFlags {
    pub const SUPPRESS_NOTIFICATIONS: MessageFlags = MessageFlags(1 << 12);
    pub const fn empty() -> MessageFlags {
"#;

fn member(name: &str, value: Value) -> Member {
    Member {
        name: name.to_owned(),
        value,
    }
}

#[test]
fn an_enum_member_takes_a_number_a_shift_or_a_text() {
    assert_eq!(
        ts_enums(TS_SAMPLE),
        Ok(vec![TsEnum {
            name: "Shape".to_owned(),
            members: vec![
                member("Round", Value::Number(1)),
                member("Flag", Value::Number(4096)),
                member("Letter", Value::Text("t".to_owned())),
            ],
        }])
    );
}

#[test]
fn gateway_keys_are_read_from_the_gateway_events_interface() {
    assert_eq!(
        gateway_events(TS_SAMPLE),
        Ok(vec![vec!["READY".to_owned(), "CALL_CREATE".to_owned()]])
    );
}

#[test]
fn gateway_keys_are_read_from_every_gateway_events_interface_of_a_file() {
    assert_eq!(
        gateway_events("interface GatewayEvents {\n    A: X;\n}\ninterface GatewayEvents {\n    B: Y;\n}\n"),
        Ok(vec![vec!["A".to_owned()], vec!["B".to_owned()]])
    );
}

#[test]
fn a_gateway_key_of_any_file_is_checked() {
    let constants = BTreeMap::from([("READY".to_owned(), "\"READY\"".to_owned())]);
    let mut problems = Vec::new();
    check_events(
        &[
            ("a.ts".to_owned(), vec!["READY".to_owned()]),
            ("b.ts".to_owned(), vec!["NOBODY".to_owned()]),
        ],
        &constants,
        &mut problems,
    );
    assert_eq!(
        problems,
        vec!["b.ts: GatewayEvents.NOBODY has no constant NOBODY = \"NOBODY\" in crates/discord-types/src/shared/gateway.rs"]
    );
}

#[test]
fn a_gateway_key_is_not_matched_by_the_text_of_a_constant_with_another_name() {
    let constants = BTreeMap::from([("EVENT_FIELD".to_owned(), "\"t\"".to_owned())]);
    let mut problems = Vec::new();
    check_events(&[("a.ts".to_owned(), vec!["t".to_owned()])], &constants, &mut problems);
    assert_eq!(
        problems,
        vec!["a.ts: GatewayEvents.t has no constant t = \"t\" in crates/discord-types/src/shared/gateway.rs"]
    );
}

#[test]
fn a_gateway_key_whose_constant_holds_another_text_is_a_problem() {
    let constants = BTreeMap::from([("READY".to_owned(), "\"RESUMED\"".to_owned())]);
    let mut problems = Vec::new();
    check_events(
        &[("a.ts".to_owned(), vec!["READY".to_owned()])],
        &constants,
        &mut problems,
    );
    assert_eq!(
        problems,
        vec![
            "a.ts: GatewayEvents.READY has no constant READY = \"READY\" in crates/discord-types/src/shared/gateway.rs"
        ]
    );
}

#[test]
fn gateway_events_without_a_key_in_any_file_is_a_problem() {
    let constants = BTreeMap::from([("READY".to_owned(), "\"READY\"".to_owned())]);
    let mut problems = Vec::new();
    check_events(&[("a.ts".to_owned(), Vec::new())], &constants, &mut problems);
    assert_eq!(problems, vec!["plugins/shared/discord: GatewayEvents has no members"]);
}

#[test]
fn no_gateway_events_interface_in_any_file_is_a_problem() {
    let constants = BTreeMap::from([("READY".to_owned(), "\"READY\"".to_owned())]);
    let mut problems = Vec::new();
    check_events(&[], &constants, &mut problems);
    assert_eq!(
        problems,
        vec!["plugins/shared/discord: no interface GatewayEvents found"]
    );
}

#[test]
fn only_public_constants_are_read_and_const_fns_are_skipped() {
    assert_eq!(
        rust_constants(RUST_SAMPLE),
        Ok(BTreeMap::from([
            ("CURRENT_USER".to_owned(), "\"/users/@me\"".to_owned()),
            ("SUPPRESS_NOTIFICATIONS".to_owned(), "MessageFlags(1 << 12)".to_owned()),
        ]))
    );
}

#[test]
fn a_constant_rustfmt_wrapped_onto_a_second_line_is_read() {
    assert_eq!(
        rust_constants("pub const LONG: &str =\n    \"/users/@me\";\npub const READY: &str = \"READY\";\n"),
        Ok(BTreeMap::from([
            ("LONG".to_owned(), "\"/users/@me\"".to_owned()),
            ("READY".to_owned(), "\"READY\"".to_owned()),
        ]))
    );
}

#[test]
fn a_constant_never_ended_is_refused() {
    assert_eq!(
        rust_constants("pub const LONG: &str =\n"),
        Err("cannot read \"pub const LONG: &str =\"".to_owned())
    );
}

#[test]
fn an_optional_gateway_key_is_read_by_its_name() {
    assert_eq!(
        gateway_events("interface GatewayEvents {\n    A?: X;\n}\n"),
        Ok(vec![vec!["A".to_owned()]])
    );
}

#[test]
fn a_newtype_constant_is_read_through_its_wrapper() {
    assert_eq!(
        unwrap_newtype("MessageFlags(1 << 12)", Some("MessageFlags")).and_then(parse_value),
        Some(Value::Number(4096))
    );
}

#[test]
fn a_plain_constant_is_not_taken_for_a_newtype() {
    assert_eq!(unwrap_newtype("\"/users/@me\"", Some("MessageFlags")), None);
}

#[test]
fn a_camel_case_member_becomes_its_screaming_snake_constant() {
    assert_eq!(screaming_snake("CurrentUserGuilds"), "CURRENT_USER_GUILDS");
    assert_eq!(screaming_snake("SuppressNotifications"), "SUPPRESS_NOTIFICATIONS");
}

#[test]
fn an_enum_member_without_a_value_is_refused() {
    assert_eq!(
        ts_enums("export const enum Shape {\n    Round,\n}\n"),
        Err("Shape: a member line cannot be read".to_owned())
    );
}

#[test]
fn an_enum_that_is_not_closed_is_refused() {
    assert_eq!(
        ts_enums("export const enum Shape {\n    Round = 1,\n"),
        Err("Shape: a block is not closed".to_owned())
    );
}

#[test]
fn an_enum_head_in_another_form_is_refused_with_its_line() {
    assert_eq!(
        ts_enums("export enum S {\n    A = 1,\n}\n"),
        Err("line 1: cannot read the enum head \"export enum S {\"".to_owned())
    );
    assert_eq!(
        ts_enums("export const enum S {\n    A = 1,\n}\nexport const enum T{\n    B = 2,\n}\n"),
        Err("line 4: cannot read the enum head \"export const enum T{\"".to_owned())
    );
}

#[test]
fn a_source_without_gateway_events_has_no_gateway_keys() {
    assert_eq!(gateway_events("interface Other {\n}\n"), Ok(Vec::new()));
}

#[test]
fn a_constant_declared_twice_is_refused() {
    assert_eq!(
        rust_constants("pub const READY: &str = \"READY\";\npub const READY: &str = \"READY\";\n"),
        Err("READY is declared twice".to_owned())
    );
}

#[test]
fn a_shift_of_31_or_more_is_refused_on_the_typescript_side() {
    assert_eq!(
        ts_enums("export const enum S {\n    A = 1 << 31,\n}\n"),
        Err("S.A: 1 << 31 is another number in JavaScript, which shifts within 32 bits".to_owned())
    );
    assert_eq!(
        ts_enums("export const enum S {\n    A = 1 << 40,\n}\n"),
        Err("S.A: 1 << 40 is another number in JavaScript, which shifts within 32 bits".to_owned())
    );
}

#[test]
fn a_shift_above_the_32_bit_range_is_refused_on_the_typescript_side() {
    assert_eq!(
        ts_enums("export const enum S {\n    A = 3 << 30,\n}\n"),
        Err("S.A: 3 << 30 is another number in JavaScript, which shifts within 32 bits".to_owned())
    );
}

#[test]
fn the_highest_shift_javascript_keeps_is_read_on_the_typescript_side() {
    assert_eq!(ts_value("1 << 30"), Ok(Value::Number(1_073_741_824)));
}

#[test]
fn a_decimal_above_the_javascript_safe_integer_is_refused_on_the_typescript_side() {
    assert_eq!(
        ts_enums("export const enum S {\n    A = 9007199254740992,\n}\n"),
        Err(
            "S.A: 9007199254740992 is above 9007199254740991, the largest whole number JavaScript holds exactly"
                .to_owned()
        )
    );
    assert_eq!(ts_value("9007199254740991"), Ok(Value::Number(9_007_199_254_740_991)));
}

#[test]
fn a_shift_past_64_bits_is_refused() {
    assert_eq!(parse_value("1 << 64"), None);
}

#[test]
fn a_text_with_a_quote_inside_is_refused() {
    assert_eq!(parse_value("\"a\\\"b\""), None);
}

#[test]
fn a_reference_to_another_member_is_refused() {
    assert_eq!(parse_value("Shape.Round"), None);
}

fn plugin_tree(test: &str, entries: &[&str]) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("plugin_values").join(test);
    if root.exists() {
        fs::remove_dir_all(&root).expect("the old fixture tree can be removed");
    }
    for entry in entries {
        let path = root.join(PLUGIN_ROOT).join(entry);
        if entry.ends_with('/') {
            fs::create_dir_all(&path).expect("a fixture folder can be made");
        } else {
            fs::create_dir_all(path.parent().expect("a fixture file has a folder"))
                .expect("a fixture folder can be made");
            fs::write(&path, "").expect("a fixture file can be written");
        }
    }
    root
}

#[test]
fn the_stores_folder_is_read_after_the_shared_folder_when_it_is_there() {
    let root = plugin_tree(
        "stores",
        &["shared/b.ts", "shared/a.ts", "shared/notes.txt", "stores/c.ts"],
    );
    assert_eq!(
        ts_files(&root),
        Ok(vec![
            (SHARED_FOLDER, "a.ts".to_owned()),
            (SHARED_FOLDER, "b.ts".to_owned()),
            (STORES_FOLDER, "c.ts".to_owned()),
        ])
    );
}

#[test]
fn a_missing_stores_folder_is_skipped() {
    let root = plugin_tree("no_stores", &["shared/a.ts"]);
    assert_eq!(ts_files(&root), Ok(vec![(SHARED_FOLDER, "a.ts".to_owned())]));
}

#[test]
fn a_missing_shared_folder_is_refused() {
    let root = plugin_tree("no_shared", &["stores/c.ts"]);
    let err = ts_files(&root).expect_err("the shared folder is required");
    assert!(
        err.starts_with("plugins/shared/discord/shared: cannot list it ("),
        "{err}"
    );
}

#[test]
fn a_subfolder_of_a_plugin_folder_is_refused() {
    let root = plugin_tree("subfolder", &["shared/a.ts", "shared/sub/"]);
    assert_eq!(
        ts_files(&root),
        Err("plugins/shared/discord/shared/sub: a subfolder is not read".to_owned())
    );
}

#[test]
fn a_subfolder_of_the_stores_folder_is_refused() {
    let root = plugin_tree("stores_subfolder", &["shared/a.ts", "stores/sub/"]);
    assert_eq!(
        ts_files(&root),
        Err("plugins/shared/discord/stores/sub: a subfolder is not read".to_owned())
    );
}

fn checked(ts_enum: &TsEnum, counterpart: Counterpart) -> Vec<String> {
    let mut problems = Vec::new();
    check_enum("a.ts: Sample", ts_enum, counterpart, &mut problems).expect("the crate files can be read");
    problems
}

fn sample(name: &str, members: Vec<Member>) -> TsEnum {
    TsEnum {
        name: name.to_owned(),
        members,
    }
}

#[test]
fn a_value_that_is_another_variant_in_the_crate_is_a_problem() {
    assert_eq!(
        checked(
            &sample("ChannelType", vec![member("Nobody", Value::Number(3))]),
            Counterpart::Variant(numbered::<ChannelType>)
        ),
        vec!["a.ts: Sample.Nobody = 3, but that value is ChannelType::GroupDm in the crate"]
    );
}

#[test]
fn a_value_with_no_variant_in_the_crate_is_a_problem() {
    assert_eq!(
        checked(
            &sample("ChannelType", vec![member("GroupDm", Value::Number(0))]),
            Counterpart::Variant(numbered::<ChannelType>)
        ),
        vec!["a.ts: Sample.GroupDm = 0, but the crate's ChannelType has no variant with that value"]
    );
}

#[test]
fn a_member_with_no_constant_in_the_crate_is_a_problem() {
    assert_eq!(
        checked(
            &sample("Route", vec![member("Nobody", Value::Text("/users/1".to_owned()))]),
            Counterpart::Constant {
                file: "routes.rs",
                newtype: None,
            }
        ),
        vec!["a.ts: Sample.Nobody has no constant NOBODY in crates/discord-types/src/shared/routes.rs"]
    );
}

#[test]
fn a_member_whose_constant_holds_another_value_is_a_problem() {
    assert_eq!(
        checked(
            &sample("Route", vec![member("CurrentUser", Value::Text("/users/1".to_owned()))]),
            Counterpart::Constant {
                file: "routes.rs",
                newtype: None,
            }
        ),
        vec!["a.ts: Sample.CurrentUser = \"/users/1\", but crates/discord-types/src/shared/routes.rs has CURRENT_USER = \"/users/@me\""]
    );
}

#[test]
fn a_constant_that_is_not_its_newtype_is_a_problem() {
    assert_eq!(
        checked(
            &sample(
                "Route",
                vec![member("CurrentUser", Value::Text("/users/@me".to_owned()))]
            ),
            Counterpart::Constant {
                file: "routes.rs",
                newtype: Some("MessageFlags"),
            }
        ),
        vec!["crates/discord-types/src/shared/routes.rs: cannot read the value of CURRENT_USER: \"/users/@me\""]
    );
}

#[test]
fn a_matching_member_is_no_problem() {
    assert_eq!(
        checked(
            &sample(
                "MessageFlags",
                vec![member("SuppressNotifications", Value::Number(4096))]
            ),
            Counterpart::Constant {
                file: "message.rs",
                newtype: Some("MessageFlags"),
            }
        ),
        Vec::<String>::new()
    );
}
