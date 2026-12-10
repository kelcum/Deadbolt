// Phoenix compiles its four themes (dark, light, midnight, darker) in from a JSON file and keeps
// them in one static table, one RGBA u32 per color token, from which every palette is built when a
// theme is set. Equicord checks that table against the JSON in the same image, writes the colors of
// the enabled theme files into it on Phoenix's main thread and sets the current theme again, so every
// window repaints with them. Turning every theme off writes the original colors back.

pub mod color;
pub mod css;
pub mod locate;
pub mod table;

use core::ffi::c_void;
use core::mem::transmute;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use serde_json::Value;

use crate::api::notifications::{self, AppRefusal};
use crate::api::rest::{self, Response, RestError};
use crate::api::settings_model::{self, ONLINE_THEMES, QUICK_CSS};
use crate::utils::image::Image;
use crate::utils::sync::lock;
use locate::Located;
use proof::{check_table, self_check, Expected, Proven};
use table::{Base, Colors, Difference, Overrides, Tokens};

pub const ENABLED_KEY: &str = "enabledThemes";
pub const LINKS_KEY: &str = "themeLinks";
pub const ENABLED_LINKS_KEY: &str = "enabledThemeLinks";
const QUICK_CSS_FILE: &str = "quickCss.css";
const MOST_FILES: usize = 256;
const MOST_FILE_NAME: usize = 255;
const MOST_LINK: usize = 2048;
const WATCH_EVERY: Duration = Duration::from_millis(750);

struct Engine {
    located: Located,
    tokens: Tokens,
    originals: Colors,
}

static ENGINE: OnceLock<Engine> = OnceLock::new();
static STATE: Mutex<State> = Mutex::new(State::new());
static DIRTY: AtomicBool = AtomicBool::new(true);
static TOO_MANY_FILES: crate::LogOnce = crate::LogOnce::new();
static QUEUE_FULL: crate::LogOnce = crate::LogOnce::new();

#[derive(Clone, Debug, PartialEq, Eq)]
enum Check {
    Unchecked,
    Passed,
    Refused,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fetch {
    Running,
    Failed,
}

struct State {
    listed: Vec<Listed>,
    layers: BTreeMap<String, Overrides>,
    online: BTreeMap<String, (Listed, Option<Overrides>)>,
    fetches: BTreeMap<String, Fetch>,
    quick_layer: Option<Overrides>,
    pending: Option<(Colors, usize)>,
    scheduled: Option<Colors>,
    written: Option<Colors>,
    ask_again: bool,
    check: Check,
    status: Status,
}

impl State {
    const fn new() -> State {
        State {
            listed: Vec::new(),
            layers: BTreeMap::new(),
            online: BTreeMap::new(),
            fetches: BTreeMap::new(),
            quick_layer: None,
            pending: None,
            scheduled: None,
            written: None,
            ask_again: false,
            check: Check::Unchecked,
            status: Status::Starting,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Starting,
    Off(String),
    Original,
    Applied { colors: usize, sources: usize },
    Waiting { colors: usize, sources: usize, why: Wait },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    NoThemeYet,
    ClientTheme,
    NotFromTable,
}

impl Status {
    pub fn describe(&self) -> String {
        let sources = |count: usize| {
            if count == 1 {
                "1 source".to_owned()
            } else {
                format!("{count} sources")
            }
        };
        match self {
            Status::Starting => "Themes are starting.".to_owned(),
            Status::Off(why) => format!("Themes are off: {why}"),
            Status::Original => "No theme is on, Discord has its own colors.".to_owned(),
            Status::Applied { colors, sources: count } => {
                format!("{colors} colors set from {}.", sources(*count))
            }
            Status::Waiting { colors, sources: count, why: Wait::NoThemeYet } => format!(
                "{colors} colors from {} are written and show once Discord sets its first theme.",
                sources(*count)
            ),
            Status::Waiting { colors, sources: count, why: Wait::ClientTheme } => format!(
                "{colors} colors from {} are written. A Nitro client theme is on, so they show after the next theme change.",
                sources(*count)
            ),
            Status::Waiting { colors, sources: count, why: Wait::NotFromTable } => format!(
                "{colors} colors from {} are written. Discord's current theme is not read straight from its table, so they show at Discord's next own theme change.",
                sources(*count)
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Local,
    Online,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub file: String,
    pub name: String,
    pub author: String,
    pub description: String,
    pub website: String,
    pub invite: String,
    pub summary: String,
    pub source: Source,
}

#[derive(Debug)]
enum Unread {
    Css(css::Refusal),
    Io(String),
}

impl Unread {
    fn describe(&self) -> String {
        match self {
            Unread::Css(refusal) => refusal.describe(),
            Unread::Io(err) => format!("This file could not be read: {err}."),
        }
    }
}

pub fn folder() -> PathBuf {
    crate::home().join("themes")
}

pub fn quick_css() -> PathBuf {
    crate::home().join("settings").join(QUICK_CSS_FILE)
}

pub fn listed() -> Vec<Listed> {
    let links = links();
    let state = lock(&STATE);
    links
        .iter()
        .filter_map(|link| state.online.get(link))
        .map(|(card, _)| card.clone())
        .chain(state.listed.iter().cloned())
        .collect()
}

pub fn status() -> Status {
    lock(&STATE).status.clone()
}

fn list(key: &str, fits: fn(&str) -> bool) -> Vec<String> {
    settings_model::value(key)
        .and_then(|value| match value {
            Value::Array(ids) => Some(
                ids.into_iter()
                    .filter_map(|id| id.as_str().map(str::to_owned))
                    .filter(|id| fits(id))
                    .take(MOST_FILES)
                    .collect(),
            ),
            _ => None,
        })
        .unwrap_or_default()
}

fn toggle(key: &str, fits: fn(&str) -> bool, id: &str, on: bool) {
    let mut ids = list(key, fits);
    ids.retain(|other| other != id);
    if on && fits(id) {
        ids.push(id.to_owned());
    }
    settings_model::put(key, Value::from(ids));
}

pub fn enabled() -> Vec<String> {
    list(ENABLED_KEY, file_name_fits)
}

fn links() -> Vec<String> {
    list(LINKS_KEY, link_fits)
}

pub fn enabled_links() -> Vec<String> {
    list(ENABLED_LINKS_KEY, link_fits)
}

pub fn set_enabled(file: &'static str, on: bool) {
    toggle(ENABLED_KEY, file_name_fits, file, on);
}

pub fn set_link_enabled(link: &'static str, on: bool) {
    toggle(ENABLED_LINKS_KEY, link_fits, link, on);
}

pub fn remove_link(link: &str) {
    lock(&STATE).online.remove(link);
    toggle(ENABLED_LINKS_KEY, link_fits, link, false);
    toggle(LINKS_KEY, link_fits, link, false);
}

pub fn add_link(link: String, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    if links().contains(&link) {
        return done(Ok(()));
    }
    fetch(link.clone(), move |result| {
        if result.is_ok() {
            toggle(LINKS_KEY, link_fits, &link, true);
        }
        done(result);
    });
}

pub fn reload() {
    lock(&STATE).fetches.retain(|_, fetch| *fetch == Fetch::Running);
    DIRTY.store(true, Ordering::Release);
}

fn chosen() -> Vec<String> {
    let mut chosen = if ONLINE_THEMES.get() {
        enabled_links()
    } else {
        Vec::new()
    };
    chosen.extend(enabled());
    chosen
}

fn link_fits(link: &str) -> bool {
    link.len() <= MOST_LINK && link.starts_with("https://") && !link.contains(char::is_control)
}

fn file_name_fits(file: &str) -> bool {
    file.len() <= MOST_FILE_NAME
        && !file.contains(['/', '\\'])
        && file.len() > 4
        && file.is_char_boundary(file.len() - 4)
        && file[file.len() - 4..].eq_ignore_ascii_case(".css")
}

fn summary(counts: &css::Counts) -> String {
    let plural = |count: usize, one: &str, many: &str| format!("{count} {}", if count == 1 { one } else { many });
    let mut parts = vec![
        plural(counts.applied, "color applied", "colors applied"),
        plural(
            counts.unknown,
            "name is not a Phoenix token",
            "names are not Phoenix tokens",
        ),
        plural(counts.ignored_rules, "rule ignored", "rules ignored"),
    ];
    for (count, one, many) in [
        (counts.not_colors, "value is not a color", "values are not colors"),
        (counts.missing, "var() points nowhere", "var() calls point nowhere"),
        (counts.cycles, "var() loops", "var() calls loop"),
        (counts.too_deep, "var() chain is too deep", "var() chains are too deep"),
        (
            counts.ignored_declarations,
            "declaration ignored",
            "declarations ignored",
        ),
    ] {
        if count > 0 {
            parts.push(plural(count, one, many));
        }
    }
    format!("{}.", parts.join(", "))
}

fn read_file(path: &Path) -> Result<Vec<u8>, Unread> {
    let file = std::fs::File::open(path).map_err(|err| Unread::Io(err.to_string()))?;
    let mut bytes = Vec::new();
    file.take(css::MOST_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| Unread::Io(err.to_string()))?;
    Ok(bytes)
}

fn card(id: &str, parsed: css::Parsed, source: Source) -> (Listed, Option<Overrides>) {
    (
        Listed {
            file: id.to_owned(),
            name: parsed.header.name,
            author: parsed.header.author,
            description: parsed.header.description,
            website: parsed.header.website,
            invite: parsed.header.invite,
            summary: summary(&parsed.counts),
            source,
        },
        Some(parsed.overrides),
    )
}

fn load(path: &Path, file: &str, tokens: &Tokens) -> (Listed, Option<Overrides>) {
    let parsed = read_file(path).and_then(|bytes| css::parse(&bytes, file, tokens).map_err(Unread::Css));
    match parsed {
        Ok(parsed) => card(file, parsed, Source::Local),
        Err(unread) => (
            Listed {
                file: file.to_owned(),
                name: file.to_owned(),
                author: String::new(),
                description: String::new(),
                website: String::new(),
                invite: String::new(),
                summary: unread.describe(),
                source: Source::Local,
            },
            None,
        ),
    }
}

fn online(link: &str, response: Response, tokens: &Tokens) -> Result<(Listed, Option<Overrides>), String> {
    if !(200..300).contains(&response.status) {
        return Err(response.status.to_string());
    }
    let kind = response.headers.get("content-type").map_or("", String::as_str);
    if !kind.starts_with("text/css") && !kind.starts_with("text/plain") {
        return Err("Not a CSS file. Remember to use the raw link!".to_owned());
    }
    let file = link.rsplit('/').next().unwrap_or(link);
    let parsed = css::parse(&response.bytes, file, tokens).map_err(|refusal| refusal.describe())?;
    Ok(card(link, parsed, Source::Online))
}

fn fetch(link: String, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    lock(&STATE).fetches.insert(link.clone(), Fetch::Running);
    let request = serde_json::json!({ "method": "GET", "path": link });
    rest::external(&request, move |result| {
        let Some(engine) = ENGINE.get() else {
            lock(&STATE).fetches.remove(&link);
            return done(Err(status().describe()));
        };
        let loaded = match result {
            Err(RestError::NotReady) => {
                lock(&STATE).fetches.remove(&link);
                return done(Err(RestError::NotReady.to_string()));
            }
            Ok(response) => online(&link, response, &engine.tokens),
            Err(err) => Err(err.to_string()),
        };
        let mut state = lock(&STATE);
        let answer = match loaded {
            Ok(loaded) => {
                state.fetches.remove(&link);
                state.online.insert(link, loaded);
                Ok(())
            }
            Err(why) => {
                crate::log(&format!("themes: {link} could not be loaded: {why}"));
                state.fetches.insert(link, Fetch::Failed);
                Err(why)
            }
        };
        let decided = rebuild(&mut state, &engine.originals, &chosen(), QUICK_CSS.get());
        drop(state);
        queue(decided);
        done(answer);
    });
}

fn theme_files() -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(folder())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|file| file_name_fits(file))
        .collect();
    files.sort_unstable();
    if files.len() > MOST_FILES {
        TOO_MANY_FILES.log(|| {
            format!(
                "themes: the themes folder holds {} theme files, only the first {MOST_FILES} by name are read",
                files.len()
            )
        });
        files.truncate(MOST_FILES);
    }
    files
}

fn signature() -> Vec<(String, u64, Option<SystemTime>)> {
    let stamp = |path: &Path| {
        std::fs::metadata(path)
            .ok()
            .map(|meta| (meta.len(), meta.modified().ok()))
    };
    let mut seen: Vec<(String, u64, Option<SystemTime>)> = theme_files()
        .into_iter()
        .filter_map(|file| {
            let (len, modified) = stamp(&folder().join(&file))?;
            Some((file, len, modified))
        })
        .collect();
    if let Some((len, modified)) = stamp(&quick_css()) {
        seen.push((QUICK_CSS_FILE.to_owned(), len, modified));
    }
    seen
}

fn refresh(engine: &Engine) {
    let files = theme_files();
    let mut listed = Vec::with_capacity(files.len());
    let mut layers: BTreeMap<String, Overrides> = BTreeMap::new();
    for file in files {
        let (card, overrides) = load(&folder().join(&file), &file, &engine.tokens);
        listed.push(card);
        if let Some(overrides) = overrides {
            layers.insert(file, overrides);
        }
    }
    let quick = quick_css()
        .is_file()
        .then(|| load(&quick_css(), QUICK_CSS_FILE, &engine.tokens));
    let mut state = lock(&STATE);
    state.listed = listed;
    state.layers = layers;
    state.quick_layer = quick.and_then(|(_, overrides)| overrides);
    let decided = rebuild(&mut state, &engine.originals, &chosen(), QUICK_CSS.get());
    drop(state);
    queue(decided);
}

fn rebuild(state: &mut State, originals: &Colors, enabled: &[String], quick_on: bool) -> Schedule {
    let mut chosen: Vec<&Overrides> = enabled
        .iter()
        .filter_map(|id| state.layers.get(id).or_else(|| state.online.get(id)?.1.as_ref()))
        .collect();
    if let (true, Some(overrides)) = (quick_on, &state.quick_layer) {
        chosen.push(overrides);
    }
    let sources = chosen.len();
    let built = table::build(originals, chosen.iter().copied());
    schedule(state, originals, built, sources)
}

fn queue(decided: Schedule) {
    if decided != Schedule::Queue {
        return;
    }
    if let Err(refused) = notifications::on_app(apply_on_main) {
        refuse_queue(&mut lock(&STATE), &refused);
        match refused {
            AppRefusal::Full => QUEUE_FULL.log(|| {
                format!("themes: Phoenix's main thread queue is full, the theme change waits and is asked again every {} ms", WATCH_EVERY.as_millis())
            }),
            AppRefusal::NotHooked => {}
        }
    }
}

fn refuse_queue(state: &mut State, refused: &AppRefusal) {
    match refused {
        AppRefusal::NotHooked => {
            state.pending = None;
            state.scheduled = None;
            state.status = Status::Off(format!("{}.", Refusal::NoMainThread.describe()));
        }
        AppRefusal::Full => state.ask_again = true,
    }
}

fn retry(state: &mut State) -> Schedule {
    match (std::mem::take(&mut state.ask_again), &state.pending) {
        (true, Some(_)) => Schedule::Queue,
        (true, None) | (false, _) => Schedule::Nothing,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Schedule {
    Nothing,
    Queue,
    AlreadyQueued,
}

fn schedule(state: &mut State, originals: &Colors, built: Colors, sources: usize) -> Schedule {
    if matches!(state.check, Check::Refused) {
        return Schedule::Nothing;
    }
    let showing = state.scheduled.as_ref().or(state.written.as_ref()).unwrap_or(originals);
    if *showing == built {
        if state.status == Status::Starting {
            state.status = Status::Original;
        }
        return match state.pending {
            Some(_) => Schedule::AlreadyQueued,
            None => Schedule::Nothing,
        };
    }
    state.scheduled = Some(built.clone());
    match state.pending.replace((built, sources)) {
        Some(_) => Schedule::AlreadyQueued,
        None => Schedule::Queue,
    }
}

fn take_pending(state: &mut State) -> Option<(Colors, usize)> {
    state.pending.take()
}

fn changed_colors(originals: &Colors, built: &Colors) -> usize {
    Base::ALL
        .iter()
        .map(|&base| {
            originals
                .of(base)
                .iter()
                .zip(built.of(base))
                .filter(|(was, now)| was != now)
                .count()
        })
        .sum()
}

fn watch(engine: &'static Engine) {
    let mut seen = None;
    loop {
        let now = signature();
        let dirty = DIRTY.swap(false, Ordering::AcqRel);
        if dirty || seen.as_ref() != Some(&now) {
            refresh(engine);
            seen = Some(now);
        }
        let links = links();
        let missing: Vec<String> = {
            let mut state = lock(&STATE);
            state.online.retain(|link, _| links.contains(link));
            links
                .into_iter()
                .filter(|link| !state.online.contains_key(link) && !state.fetches.contains_key(link))
                .collect()
        };
        for link in missing {
            fetch(link, |_| {});
        }
        let decided = retry(&mut lock(&STATE));
        queue(decided);
        std::thread::sleep(WATCH_EVERY);
    }
}

fn on_setting(key: &str) {
    if ![ENABLED_KEY, ENABLED_LINKS_KEY, ONLINE_THEMES.key, QUICK_CSS.key].contains(&key) {
        return;
    }
    let Some(engine) = ENGINE.get() else { return };
    queue(rebuild_from_settings(&STATE, &engine.originals, || {
        (chosen(), QUICK_CSS.get())
    }));
}

fn rebuild_from_settings(
    state: &Mutex<State>,
    originals: &Colors,
    read: impl FnOnce() -> (Vec<String>, bool),
) -> Schedule {
    let mut state = lock(state);
    let (enabled, quick_on) = read();
    rebuild(&mut state, originals, &enabled, quick_on)
}

#[derive(Debug, PartialEq, Eq)]
enum Refusal {
    Locate(locate::Refusal),
    Blob,
    Mana(table::ManaRefusal),
    Overrun {
        colors: usize,
        tokens: usize,
        stride: usize,
    },
    Outside(usize),
    NoMainThread,
    NotRunOn(&'static str),
}

impl Refusal {
    fn describe(&self) -> String {
        match self {
            Refusal::Locate(refusal) => refusal.describe(),
            Refusal::Blob => "the built-in theme file is not JSON in memory".to_owned(),
            Refusal::Mana(refusal) => refusal.describe(),
            Refusal::Overrun { colors, tokens, stride } => {
                format!("{tokens} colors at +{colors:#x} do not fit in a theme of {stride:#x} bytes")
            }
            Refusal::Outside(at) => format!("the theme table at {at:#x} is outside the image"),
            Refusal::NoMainThread => {
                "App::push_effect is not hooked, so nothing runs on Phoenix's main thread".to_owned()
            }
            Refusal::NotRunOn(platform) => {
                format!("themes have not been run live on {platform} yet, so Phoenix's theme table is left alone there")
            }
        }
    }
}

fn prepare(image: &Image) -> Result<Engine, Refusal> {
    if cfg!(target_os = "linux") {
        return Err(Refusal::NotRunOn("Linux"));
    }
    if !notifications::on_app_ready() {
        return Err(Refusal::NoMainThread);
    }
    let located = locate::locate(image).map_err(Refusal::Locate)?;
    let json: Value = image
        .read(located.blob.at, located.blob.len)
        .and_then(|text| serde_json::from_slice(text).ok())
        .ok_or(Refusal::Blob)?;
    let (tokens, originals) = table::parse_mana(&json).map_err(Refusal::Mana)?;
    let table = located.table;
    if table
        .colors_offset
        .checked_add(tokens.len() * 4)
        .is_none_or(|end| end > table.stride)
    {
        return Err(Refusal::Overrun {
            colors: table.colors_offset,
            tokens: tokens.len(),
            stride: table.stride,
        });
    }
    if image.read(table.at, table.stride * Base::ALL.len()).is_none() {
        return Err(Refusal::Outside(table.at));
    }
    Ok(Engine {
        located,
        tokens,
        originals,
    })
}

pub fn start(image: &Image) -> String {
    let engine = match prepare(image) {
        Ok(engine) => engine,
        Err(refusal) => {
            let why = refusal.describe();
            lock(&STATE).status = Status::Off(format!("{why}."));
            return format!("themes: off, {why}");
        }
    };
    let located = engine.located;
    let tokens = engine.tokens.len();
    if ENGINE.set(engine).is_err() {
        return "themes: already started".to_owned();
    }
    let Some(engine) = ENGINE.get() else {
        return "themes: already started".to_owned();
    };
    settings_model::on_change(on_setting);
    std::thread::spawn(move || watch(engine));
    format!(
        "themes: table at {:#x} ({} themes of {:#x} bytes, {tokens} colors at +{:#x}), set theme at {:#x}, current theme read through {:#x}",
        located.table.at,
        Base::ALL.len(),
        located.table.stride,
        located.table.colors_offset,
        located.set_theme,
        located.current.global
    )
}

type Getter = extern "C-unwind" fn(u8) -> *const u8;
type SetTheme = extern "C-unwind" fn(u8, *mut c_void);
type Global = extern "C-unwind" fn(*mut c_void) -> *const u8;

#[derive(Debug, PartialEq, Eq)]
enum Step {
    SelfCheck(Difference),
    Moved(Difference),
    WrongTable { base: Base, found: usize },
    UnknownTheme(u8),
}

impl Step {
    fn describe(&self, tokens: &Tokens) -> String {
        match self {
            Step::SelfCheck(difference) => format!(
                "the {} theme's {} is {:#010x} in memory and {:#010x} in the built-in theme file, so nothing is written",
                difference.base.id(),
                tokens.name(difference.token),
                difference.found,
                difference.expected.0
            ),
            Step::Moved(difference) => format!(
                "the {} theme's {} is {:#010x}, not the {:#010x} Equicord left there, so nothing is written",
                difference.base.id(),
                tokens.name(difference.token),
                difference.found,
                difference.expected.0
            ),
            Step::WrongTable { base, found } => format!(
                "the getter hands out {found:#x} for the {} theme, which is not in the located table, so nothing is written",
                base.id()
            ),
            Step::UnknownTheme(id) => format!("the current theme id {id} is not one of Phoenix's four"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Restore {
    Originals,
    Leave,
}

fn after_refusal(was: &Check, step: &Step) -> Restore {
    match (was, step) {
        (Check::Passed, Step::UnknownTheme(_)) => Restore::Originals,
        (Check::Unchecked | Check::Refused, Step::UnknownTheme(_))
        | (_, Step::SelfCheck(_) | Step::Moved(_) | Step::WrongTable { .. }) => Restore::Leave,
    }
}

struct OnMain(core::marker::PhantomData<*mut ()>);

impl OnMain {
    // SAFETY: the caller runs on Phoenix's main thread, inside a task on_app runs, after prepare passed.
    unsafe fn assume() -> OnMain {
        OnMain(core::marker::PhantomData)
    }
}

mod proof {
    use super::*;

    pub(super) struct Proven<'a>(core::marker::PhantomData<&'a OnMain>);

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) enum Expected {
        BuiltIn,
        Written,
    }

    fn read_colors(engine: &Engine, _: &OnMain, base: Base) -> Vec<u32> {
        let table = engine.located.table;
        let start = (table.at + base.index() * table.stride + table.colors_offset) as *const u32;
        // SAFETY: prepare checked that the colors of all four themes lie inside the image, and OnMain
        // says this runs on the main thread after the getter ran the table's init.
        (0..engine.tokens.len())
            .map(|at| unsafe { start.add(at).read_unaligned() })
            .collect()
    }

    pub(super) fn check_table<'a>(
        engine: &Engine,
        main: &'a OnMain,
        colors: &Colors,
        expected: Expected,
    ) -> Result<Proven<'a>, Step> {
        for base in Base::ALL {
            if let Some(difference) = table::first_difference(colors, base, &read_colors(engine, main, base)) {
                return Err(match expected {
                    Expected::BuiltIn => Step::SelfCheck(difference),
                    Expected::Written => Step::Moved(difference),
                });
            }
        }
        Ok(Proven(core::marker::PhantomData))
    }

    pub(super) fn self_check<'a>(engine: &Engine, main: &'a OnMain) -> Result<Proven<'a>, Step> {
        let table = engine.located.table;
        // SAFETY: the getter is Phoenix's fn(u8) -> &'static Theme, confirmed per platform by its
        // locator (it multiplies its byte argument by the stride and adds the table), and it runs
        // the table's Once on first use, here on the main thread.
        let getter: Getter = unsafe { transmute(engine.located.getter) };
        for base in Base::ALL {
            let found = getter(base.index() as u8) as usize;
            if found != table.at + base.index() * table.stride {
                return Err(Step::WrongTable { base, found });
            }
        }
        check_table(engine, main, &engine.originals, Expected::BuiltIn)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Showing {
    NoGlobal,
    Settable(Base),
    Gradient,
    Shared,
    Elsewhere { id: u8, found: usize },
}

// SAFETY: the caller passes a global with at least locate::GLOBAL_SPAN readable bytes, and the
// locator bounded both byte offsets below that span.
unsafe fn current_from(
    global: *const u8,
    current: locate::Current,
    theme_at: impl Fn(u8) -> usize,
) -> Result<Showing, Step> {
    // SAFETY: every read is inside the GLOBAL_SPAN bytes the caller promised.
    let (tag, pointer, id, gradient) = unsafe {
        (
            global.cast::<u32>().read_unaligned(),
            global.add(8).cast::<usize>().read_unaligned(),
            *global.add(current.id_offset),
            *global.add(current.gradient_offset),
        )
    };
    let Some(base) = Base::from_index(id) else {
        return Err(Step::UnknownTheme(id));
    };
    if tag != 0 {
        return Ok(Showing::Shared);
    }
    if pointer != theme_at(id) {
        return Ok(Showing::Elsewhere { id, found: pointer });
    }
    if gradient != current.no_gradient {
        return Ok(Showing::Gradient);
    }
    Ok(Showing::Settable(base))
}

fn current_theme(engine: &Engine, _: &OnMain, app: *mut c_void) -> Result<Showing, Step> {
    let current = engine.located.current;
    let table = engine.located.table;
    // SAFETY: the reader is the call the theme update makes with its context as the only
    // argument, which returns the theme global or null, and app is that context, on the main thread.
    let global = unsafe {
        let read: Global = transmute(current.global);
        read(app)
    };
    if global.is_null() {
        return Ok(Showing::NoGlobal);
    }
    // SAFETY: a non-null answer is the theme global the update reads, and the update itself reads
    // fields up to its gradient and id bytes, which the locator bounded below GLOBAL_SPAN.
    unsafe { current_from(global, current, |id| table.at + usize::from(id) * table.stride) }
}

fn write_colors(engine: &Engine, _: &Proven, colors: &Colors) {
    let table = engine.located.table;
    for base in Base::ALL {
        let start = (table.at + base.index() * table.stride + table.colors_offset) as *mut u32;
        for (at, color) in colors.of(base).iter().enumerate() {
            // SAFETY: prepare checked that every theme's colors lie inside the image and inside one
            // theme, and Proven says this runs on the main thread right after the table matched what
            // Equicord expected there. Another thread reading a palette now sees at worst one mixed frame.
            unsafe { start.add(at).write_unaligned(color.0) };
        }
    }
}

fn apply_on_main(app: *mut c_void) {
    let Some(engine) = ENGINE.get() else { return };
    let (pending, written, check) = {
        let mut state = lock(&STATE);
        (take_pending(&mut state), state.written.clone(), state.check.clone())
    };
    let Some((colors, sources)) = pending else { return };
    // SAFETY: on_app runs this task on Phoenix's main thread, and ENGINE is only set after prepare passed.
    let main = unsafe { OnMain::assume() };
    let proven = match check {
        Check::Refused => return,
        Check::Unchecked => self_check(engine, &main),
        Check::Passed => check_table(
            engine,
            &main,
            written.as_ref().unwrap_or(&engine.originals),
            Expected::Written,
        ),
    };
    let outcome = match proven {
        Ok(proven) => match current_theme(engine, &main, app) {
            Ok(current) => Ok((proven, current)),
            Err(step) => Err((step, Some(proven))),
        },
        Err(step) => Err((step, None)),
    };
    let (proven, current) = match outcome {
        Ok(found) => found,
        Err((step, proven)) => {
            let why = step.describe(&engine.tokens);
            let restore = match (after_refusal(&check, &step), proven) {
                (Restore::Originals, Some(proven)) => {
                    write_colors(engine, &proven, &engine.originals);
                    Restore::Originals
                }
                (Restore::Originals | Restore::Leave, _) => Restore::Leave,
            };
            let (line, status) = match restore {
                Restore::Originals => (
                    format!("themes: off, {why}, Discord's own colors are written back"),
                    format!("{why}. Discord's own colors come back after the next theme change."),
                ),
                Restore::Leave if check == Check::Passed => (
                    format!("themes: off, {why}"),
                    format!("{why}. The last theme colors stay until Discord restarts."),
                ),
                Restore::Leave => (format!("themes: off, {why}"), format!("{why}.")),
            };
            crate::log(&line);
            let mut state = lock(&STATE);
            if restore == Restore::Originals {
                state.written = Some(engine.originals.clone());
            }
            state.check = Check::Refused;
            state.status = Status::Off(status);
            return;
        }
    };
    let first = check == Check::Unchecked;
    write_colors(engine, &proven, &colors);
    let changed = changed_colors(&engine.originals, &colors);
    let status = match current {
        Showing::Settable(base) => {
            // SAFETY: set theme is Phoenix's fn(id: u8, cx: &mut App). Its locator confirmed on
            // this platform that it hands the id to the getter and the context, zero and the
            // getter's answer to the theme update, app is the main thread's App, and both ids are
            // bases of the checked table.
            let set: SetTheme = unsafe { transmute(engine.located.set_theme) };
            set(passing_base(base).index() as u8, app);
            set(base.index() as u8, app);
            if changed == 0 {
                Status::Original
            } else {
                Status::Applied {
                    colors: changed,
                    sources,
                }
            }
        }
        Showing::Gradient => Status::Waiting {
            colors: changed,
            sources,
            why: Wait::ClientTheme,
        },
        Showing::NoGlobal => Status::Waiting {
            colors: changed,
            sources,
            why: Wait::NoThemeYet,
        },
        Showing::Shared | Showing::Elsewhere { .. } => {
            crate::log(&match current {
                Showing::Elsewhere { id, found } => format!(
                    "themes: the current theme global points at {found:#x}, not the table's theme {id}, so set theme is not called"
                ),
                _ => "themes: the current theme is a shared copy, not the table's own, so set theme is not called".to_owned(),
            });
            Status::Waiting {
                colors: changed,
                sources,
                why: Wait::NotFromTable,
            }
        }
    };
    if first {
        crate::log(&format!(
            "themes: self-check passed, {} colors of {} themes match the built-in theme file",
            engine.tokens.len(),
            Base::ALL.len()
        ));
    }
    crate::log(&format!("themes: {}", status.describe()));
    let mut state = lock(&STATE);
    state.check = Check::Passed;
    state.written = Some(colors);
    state.status = status;
}

fn passing_base(base: Base) -> Base {
    match base {
        Base::Dark => Base::Midnight,
        Base::Midnight => Base::Darker,
        Base::Darker => Base::Dark,
        Base::Light => Base::Dark,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn global(pointer: usize) -> [u8; locate::GLOBAL_SPAN] {
        let mut bytes = [0u8; locate::GLOBAL_SPAN];
        bytes[8..16].copy_from_slice(&pointer.to_le_bytes());
        bytes[0xb8] = 1;
        bytes[0xa0] = 2;
        bytes
    }

    const CURRENT: locate::Current = locate::Current {
        global: 0,
        id_offset: 0xb8,
        gradient_offset: 0xa0,
        no_gradient: 2,
    };

    fn read(bytes: &[u8; locate::GLOBAL_SPAN]) -> Result<Showing, Step> {
        // SAFETY: bytes holds GLOBAL_SPAN bytes.
        unsafe { current_from(bytes.as_ptr(), CURRENT, |id| 0x1000 + usize::from(id) * 0xc20) }
    }

    #[test]
    fn a_dark_base_passes_through_another_dark_base_and_light_through_dark() {
        assert_eq!(passing_base(Base::Dark), Base::Midnight);
        assert_eq!(passing_base(Base::Midnight), Base::Darker);
        assert_eq!(passing_base(Base::Darker), Base::Dark);
        assert_eq!(passing_base(Base::Light), Base::Dark);
    }

    #[test]
    fn set_theme_is_called_only_when_the_global_holds_the_tables_own_theme() {
        assert_eq!(read(&global(0x1000 + 0xc20)), Ok(Showing::Settable(Base::Light)));
        assert_eq!(read(&global(0x1000)), Ok(Showing::Elsewhere { id: 1, found: 0x1000 }));
        let mut shared = global(0x1000 + 0xc20);
        shared[0] = 1;
        assert_eq!(read(&shared), Ok(Showing::Shared));
        let mut gradient = global(0x1000 + 0xc20);
        gradient[0xa0] = 0;
        assert_eq!(read(&gradient), Ok(Showing::Gradient));
        let mut unknown = global(0x1000 + 0xc20);
        unknown[0xb8] = 4;
        assert_eq!(read(&unknown), Err(Step::UnknownTheme(4)));
    }

    fn colors_with(low: u32) -> (Colors, Colors) {
        let (tokens, originals) = table::tests::sample();
        let mut changed = Overrides::default();
        changed.push(
            Base::Dark,
            tokens.find("background-base-low").unwrap(),
            color::Rgba(low),
        );
        let built = table::build(&originals, [&changed]);
        (originals, built)
    }

    #[test]
    fn a_switch_rebuilds_from_the_parsed_layers_in_switch_order_with_quick_css_last() {
        let (tokens, originals) = table::tests::sample();
        let low = tokens.find("background-base-low").unwrap();
        let layer = |rgba: u32| {
            let mut overrides = Overrides::default();
            overrides.push(Base::Dark, low, color::Rgba(rgba));
            overrides
        };
        let mut state = State::new();
        state.layers.insert("a.css".to_owned(), layer(0x111111ff));
        state.layers.insert("b.css".to_owned(), layer(0x222222ff));
        state.quick_layer = Some(layer(0x333333ff));
        let order = ["b.css".to_owned(), "a.css".to_owned(), "gone.css".to_owned()];
        assert_eq!(rebuild(&mut state, &originals, &order, false), Schedule::Queue);
        let (built, sources) = state.pending.take().unwrap();
        assert_eq!(
            (built.get(Base::Dark, low), sources),
            (Some(color::Rgba(0x111111ff)), 2)
        );
        state.scheduled = None;
        assert_eq!(rebuild(&mut state, &originals, &order, true), Schedule::Queue);
        let (built, sources) = state.pending.take().unwrap();
        assert_eq!(
            (built.get(Base::Dark, low), sources),
            (Some(color::Rgba(0x333333ff)), 3)
        );
    }

    #[test]
    fn a_switch_reads_the_settings_while_it_holds_the_state() {
        let (_, originals) = table::tests::sample();
        let state = Mutex::new(State::new());
        let decided = rebuild_from_settings(&state, &originals, || {
            assert!(state.try_lock().is_err());
            (Vec::new(), false)
        });
        assert_eq!(decided, Schedule::Nothing);
    }

    #[test]
    fn a_full_task_queue_keeps_the_scheduled_table_for_the_next_try() {
        let (originals, themed) = colors_with(0x111111ff);
        let mut state = State::new();
        assert_eq!(schedule(&mut state, &originals, themed.clone(), 1), Schedule::Queue);
        refuse_queue(&mut state, &AppRefusal::Full);
        assert_eq!(state.pending, Some((themed.clone(), 1)));
        assert_eq!(state.scheduled, Some(themed.clone()));
        assert_eq!(schedule(&mut state, &originals, themed, 1), Schedule::AlreadyQueued);
        assert_eq!(retry(&mut state), Schedule::Queue);
        assert_eq!(retry(&mut state), Schedule::Nothing);
        refuse_queue(&mut state, &AppRefusal::Full);
        state.pending = None;
        assert_eq!(retry(&mut state), Schedule::Nothing);
        refuse_queue(&mut state, &AppRefusal::NotHooked);
        assert_eq!((state.pending, state.scheduled), (None, None));
    }

    #[test]
    fn a_change_back_while_an_apply_runs_is_queued_again() {
        let (originals, themed) = colors_with(0x111111ff);
        let mut state = State::new();
        state.check = Check::Passed;
        state.written = Some(themed.clone());
        assert_eq!(schedule(&mut state, &originals, originals.clone(), 0), Schedule::Queue);
        assert_eq!(take_pending(&mut state), Some((originals.clone(), 0)));
        assert_eq!(schedule(&mut state, &originals, themed.clone(), 1), Schedule::Queue);
        assert_eq!(state.pending, Some((themed, 1)));
    }

    #[test]
    fn a_change_while_a_task_waits_replaces_its_colors_without_queueing_again() {
        let (originals, first) = colors_with(0x111111ff);
        let (_, second) = colors_with(0x222222ff);
        let mut state = State::new();
        assert_eq!(schedule(&mut state, &originals, first, 1), Schedule::Queue);
        assert_eq!(
            schedule(&mut state, &originals, second.clone(), 1),
            Schedule::AlreadyQueued
        );
        assert_eq!(state.pending, Some((second, 1)));
        assert_eq!(
            schedule(&mut state, &originals, originals.clone(), 0),
            Schedule::AlreadyQueued
        );
        assert_eq!(state.pending, Some((originals, 0)));
    }

    #[test]
    fn a_refusal_after_a_proven_write_restores_the_originals_and_nothing_else_does() {
        let difference = Difference {
            base: Base::Dark,
            token: table::TokenIndex(0),
            found: 0x0102_03ff,
            expected: color::Rgba(0x0405_06ff),
        };
        assert_eq!(
            after_refusal(&Check::Passed, &Step::UnknownTheme(4)),
            Restore::Originals
        );
        assert_eq!(after_refusal(&Check::Passed, &Step::Moved(difference)), Restore::Leave);
        assert_eq!(
            after_refusal(&Check::Unchecked, &Step::SelfCheck(difference)),
            Restore::Leave
        );
        assert_eq!(after_refusal(&Check::Unchecked, &Step::UnknownTheme(4)), Restore::Leave);
    }

    #[test]
    fn a_missing_main_thread_hook_is_named_without_blaming_the_platform() {
        assert_eq!(
            Refusal::NoMainThread.describe(),
            "App::push_effect is not hooked, so nothing runs on Phoenix's main thread"
        );
    }

    #[test]
    fn a_platform_never_run_live_is_refused_by_name() {
        assert_eq!(
            Refusal::NotRunOn("Linux").describe(),
            "themes have not been run live on Linux yet, so Phoenix's theme table is left alone there"
        );
    }

    #[test]
    fn only_plain_css_file_names_are_theme_files() {
        for file in ["midnight.css", "A.CSS", "rose petal.css"] {
            assert!(file_name_fits(file), "{file}");
        }
        for file in [
            ".css",
            "theme.txt",
            "../escape.css",
            "dir\\x.css",
            "x.css.bak",
            &format!("{}.css", "n".repeat(MOST_FILE_NAME)),
        ] {
            assert!(!file_name_fits(file), "{file}");
        }
    }

    #[test]
    fn a_summary_names_every_count_that_is_not_zero() {
        let counts = css::Counts {
            applied: 12,
            unknown: 1,
            ignored_rules: 40,
            missing: 2,
            ..css::Counts::default()
        };
        assert_eq!(
            summary(&counts),
            "12 colors applied, 1 name is not a Phoenix token, 40 rules ignored, 2 var() calls point nowhere."
        );
        assert_eq!(
            summary(&css::Counts::default()),
            "0 colors applied, 0 names are not Phoenix tokens, 0 rules ignored."
        );
    }

    #[test]
    fn a_switch_appends_its_theme_last_and_takes_it_out_again() {
        let _home = crate::api::settings_model::tests::Home::new("themes-switch");
        set_enabled("b.css", true);
        set_enabled("a.css", true);
        set_enabled("b.css", true);
        assert_eq!(enabled(), ["a.css", "b.css"]);
        set_enabled("a.css", false);
        set_enabled("../x.css", true);
        assert_eq!(enabled(), ["b.css"]);
    }

    #[test]
    fn only_https_links_are_kept_and_a_removed_link_is_turned_off_too() {
        let _home = crate::api::settings_model::tests::Home::new("themes-links");
        settings_model::put(
            LINKS_KEY,
            serde_json::json!([
                "https://a.invalid/x.css",
                "http://b.invalid/y.css",
                "file:///C:/z.css",
                3
            ]),
        );
        assert_eq!(links(), ["https://a.invalid/x.css"]);
        set_link_enabled("https://a.invalid/x.css", true);
        assert_eq!(enabled_links(), ["https://a.invalid/x.css"]);
        remove_link("https://a.invalid/x.css");
        assert_eq!((links(), enabled_links()), (Vec::new(), Vec::new()));
    }

    #[test]
    fn an_online_theme_needs_a_success_and_a_css_or_text_type_and_applies_once_enabled() {
        let (tokens, originals) = table::tests::sample();
        let response = |status: u16, kind: &str| {
            Response {
            status,
            headers: BTreeMap::from([("content-type".to_owned(), kind.to_owned())]),
            text: String::new(),
            bytes: b"/**\n * @name Rose\n * @website https://example.invalid\n */\n:root { --background-base-low: #111111; }"
                .to_vec(),
        }
        };
        let link = "https://example.invalid/themes/rose.theme.css";
        assert_eq!(online(link, response(404, "text/css"), &tokens).unwrap_err(), "404");
        assert_eq!(
            online(link, response(200, "text/html; charset=utf-8"), &tokens).unwrap_err(),
            "Not a CSS file. Remember to use the raw link!"
        );
        let (card, layer) = online(link, response(200, "text/plain; charset=utf-8"), &tokens).unwrap();
        assert_eq!(
            (
                card.file.as_str(),
                card.name.as_str(),
                card.website.as_str(),
                card.source
            ),
            (link, "Rose", "https://example.invalid", Source::Online)
        );
        let mut state = State::new();
        state.online.insert(link.to_owned(), (card, layer));
        assert_eq!(
            rebuild(&mut state, &originals, &[link.to_owned()], false),
            Schedule::Queue
        );
        let low = tokens.find("background-base-low").unwrap();
        let (built, sources) = state.pending.take().unwrap();
        assert_eq!(
            (built.get(Base::Dark, low), sources),
            (Some(color::Rgba(0x111111ff)), 1)
        );
    }

    #[test]
    fn only_a_list_of_plain_css_file_names_counts_as_enabled() {
        let _home = crate::api::settings_model::tests::Home::new("themes");
        settings_model::put(ENABLED_KEY, serde_json::json!(["b.css", "../x.css", 7, "a.css"]));
        assert_eq!(enabled(), ["b.css", "a.css"]);
        settings_model::put(ENABLED_KEY, Value::from("not a list"));
        assert_eq!(enabled(), Vec::<String>::new());
    }
}
