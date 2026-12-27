use std::cell::Cell;
use std::ffi::c_void;
use std::hash::{BuildHasher, RandomState};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::api::settings_model;
use crate::components::gpui::{self, Gpui};

pub(crate) const CREST: &str = "equicord/deadbolt/splash-crest.gif";
pub(crate) const BACKGROUND: &str = "equicord/deadbolt/splash-background.png";

const QUOTES: [&str; 15] = [
    "Deadbolt engaged.",
    "Locking every door...",
    "Every fugitive thinks they're the exception. None of them are.",
    "Chrome polished. Bolt thrown.",
    "Reinforcing the hinges...",
    "No handshake without a key.",
    "Sealing the vault...",
    "Silver on the outside, steel underneath.",
    "Turning the tumblers...",
    "Loading the good stuff, hold tight.",
    "Deadbolt: quiet, cold, and locked down.",
    "Sharpening the edges...",
    "Bolts aligned. Almost there.",
    "You're behind the lock now.",
    "Warming up the chrome...",
];

const TIPS: [&str; 3] = [
    "Press Ctrl+Shift+F in any chat to search it instantly, DMs included.",
    "Type /deadbolt to check that Deadbolt survived Discord's last update.",
    "Deadbolt puts itself back after Discord updates, so you never reinstall it.",
];

const ROTATE: Duration = Duration::from_millis(3800);
const SWAP: f32 = 0.26;
const HOLD: Duration = Duration::from_millis(500);
const GAP: Duration = Duration::from_secs(5);
const LIMIT: Duration = Duration::from_secs(20);
const TITLE_BAR: f32 = 32.0;

#[derive(Clone, Copy)]
struct Screen {
    window: usize,
    since: Instant,
    seen: Instant,
}

impl Screen {
    fn next(last: Option<Self>, window: usize, now: Instant) -> Self {
        let since = last
            .filter(|last| last.window == window && now.duration_since(last.seen) < GAP)
            .map_or(now, |last| last.since);
        Self {
            window,
            since,
            seen: now,
        }
    }

    fn age(self, window: usize, now: Instant) -> Option<Duration> {
        let age = now.duration_since(self.since);
        (self.window == window && now.duration_since(self.seen) < HOLD && age < LIMIT).then_some(age)
    }
}

static SCREEN: Mutex<Option<Screen>> = Mutex::new(None);
static ROOT: AtomicU64 = AtomicU64::new(0);
static TICKING: AtomicBool = AtomicBool::new(false);
static CAN_REDRAW: AtomicBool = AtomicBool::new(false);
static RANDOM: OnceLock<RandomState> = OnceLock::new();

thread_local! {
    static DRAWING: Cell<usize> = const { Cell::new(0) };
}

fn screen() -> Option<Screen> {
    *SCREEN.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn enabled() -> bool {
    settings_model::get("plugins.DeadboltLoading.enabled")
}

fn covering() -> bool {
    enabled() && settings_model::get_or("plugins.DeadboltLoading.replaceScreen", true)
}

fn extra_quotes() -> String {
    settings_model::value("plugins.DeadboltLoading.extraQuotes")
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn quotes(extra: &str) -> impl Iterator<Item = &str> {
    QUOTES
        .into_iter()
        .chain(extra.lines().map(str::trim).filter(|line| !line.is_empty()))
}

fn pick(seed: usize, extra: &str, discord: usize) -> Option<&str> {
    let count = quotes(extra).count();
    quotes(extra).nth(seed % (count + discord))
}

pub(crate) fn tip(index: usize, discord_tips: usize) -> Option<String> {
    let keep = settings_model::get("plugins.DeadboltLoading.keepDiscordQuotes");
    let seed = RANDOM.get_or_init(RandomState::new).hash_one(index) as usize;
    pick(seed, &extra_quotes(), if keep { discord_tips } else { 0 }).map(str::to_owned)
}

pub(crate) fn connecting_screen_drawn() {
    let window = DRAWING.get();
    if window == 0 || !covering() {
        return;
    }
    let now = Instant::now();
    let next = {
        let mut last = SCREEN.lock().unwrap_or_else(|e| e.into_inner());
        let next = Screen::next(*last, window, now);
        *last = Some(next);
        next
    };
    if next.age(window, now).is_some() && !TICKING.swap(true, Ordering::AcqRel) {
        std::thread::spawn(tick);
    }
}

fn redraw() {
    if super::notifications::on_app(|app| Gpui::notify_view(app, ROOT.load(Ordering::Acquire))).is_ok() {
        CAN_REDRAW.store(true, Ordering::Release);
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    gpui::surface_hooks::redraw_surfaces();
}

fn tick() {
    while screen().is_some_and(|s| s.age(s.window, Instant::now()).is_some()) {
        redraw();
        std::thread::sleep(Duration::from_millis(33));
    }
    TICKING.store(false, Ordering::Release);
    std::thread::sleep(HOLD);
    redraw();
}

fn lines(extra: &str, tips: bool, seed: u64) -> Vec<(&'static str, &str)> {
    let tips = TIPS.into_iter().filter(|_| tips).map(|text| ("DID YOU KNOW", text));
    let mut lines: Vec<_> = tips.chain(quotes(extra).map(|text| ("DEADBOLT", text))).collect();
    let random = RANDOM.get_or_init(RandomState::new);
    lines.sort_by_cached_key(|line| random.hash_one((seed, line.1)));
    lines
}

fn swap_opacity(age: Duration) -> f32 {
    let into = age.as_secs_f32() % ROTATE.as_secs_f32();
    let left = ROTATE.as_secs_f32() - into;
    let fade_in = if age < ROTATE { 1.0 } else { into / SWAP };
    fade_in.min(left / SWAP).min(1.0)
}

pub(crate) fn cover(element: *mut [u64; 4], window: *const u8, app: *mut c_void, size_at: usize, root: u64) {
    DRAWING.set(window as usize);
    if window.is_null() || size_at == 0 || !gpui::is_ready() {
        return;
    }
    let Some(screen) = screen().filter(|s| s.window == window as usize) else {
        return;
    };
    ROOT.store(root, Ordering::Release);
    let Some(age) = screen.age(window as usize, Instant::now()) else {
        return;
    };
    if !covering() || !CAN_REDRAW.load(Ordering::Acquire) {
        return;
    }
    let [width, height] = unsafe { window.add(size_at).cast::<[f32; 2]>().read_unaligned() };
    let [width, height] = [width / gpui::zoom(), height / gpui::zoom() - TITLE_BAR];
    let extra = extra_quotes();
    let lines = lines(
        &extra,
        settings_model::get_or("plugins.DeadboltLoading.showTips", true),
        RANDOM.get_or_init(RandomState::new).hash_one(screen.since),
    );
    let (label, text) = lines[(age.as_millis() / ROTATE.as_millis()) as usize % lines.len()];
    gpui::render_with_app(app, || {
        let Some(layer) = splash([width, height], age, label, text) else {
            return;
        };
        let g = Gpui;
        let full = [(u64::from(1.0f32.to_bits()) << 32) | 2; 2];
        let stack = g.style(g.stack(0.0), |style| style.put(style.layout.size, full));
        let stack = g.push_any(stack, unsafe { element.read() });
        g.into_any(g.push_any(stack, layer), element.cast());
    });
}

fn splash([width, height]: [f32; 2], age: Duration, label: &str, text: &str) -> Option<[u64; 4]> {
    let g = Gpui;
    let seconds = age.as_secs_f32();
    let fade = (seconds / 0.15).min(1.0);
    let at = |style: &gpui::locate::Style, x: f32, y: f32| {
        style.put(style.layout.position, 1u8);
        style.px::<1>(style.layout.inset, y);
        style.px::<1>(style.layout.inset + 24, x);
    };
    let sized = |style: &gpui::locate::Style, w: f32, h: f32| {
        style.px::<1>(style.layout.size, w);
        style.px::<1>(style.layout.size + 8, h);
    };

    let mut layer = g.style(g.div(), |style| {
        sized(&style, width, height);
        at(&style, 0.0, TITLE_BAR);
        style.put(style.layout.overflow, [2u8; 2]);
        style.put(style.layout.opacity, 1u32);
        style.put(style.layout.opacity + 4, fade);
        style.background([0.62, 0.17, 0.05, 1.0]);
    });
    let backdrop = g.style(g.cover_image(BACKGROUND, width, height), |style| at(&style, 0.0, 0.0));
    layer = g.child(layer, backdrop);

    let mut column = g.style(g.stack(24.0), |style| {
        sized(&style, width, height);
        at(&style, 0.0, 0.0);
        style.put(style.layout.align_items, 4u8);
        style.put(style.layout.justify_content, 4u8);
    });
    column = g.child(
        column,
        g.animated_cover(CREST, 108.0, 108.0, 26.0, 0x4445_4144_424f_4c54),
    );
    let shine = 0.78 + 0.22 * (seconds * std::f32::consts::TAU / 3.4).sin().abs();
    column = g.child(column, g.text("D E A D B O L T", 22.0, 800.0, [0.59, 0.18, shine, 1.0]));

    let mut track = g.style(g.div(), |style| {
        sized(&style, 132.0, 2.0);
        style.put(style.layout.overflow, [2u8; 2]);
        style.background([0.0, 0.0, 1.0, 0.08]);
    });
    let phase = (seconds % 1.5) / 1.5;
    let eased = phase * phase * (3.0 - 2.0 * phase);
    let segment = g.style(g.div(), |style| {
        sized(&style, 53.0, 2.0);
        at(&style, -58.0 + 196.0 * eased, 0.0);
        style.background([0.59, 0.14, 0.82, 1.0]);
        style.px::<4>(style.layout.corner_radii, 1.0);
    });
    track = g.child(track, segment);
    column = g.child(column, track);

    let mut line = g.style(g.stack(6.0), |style| {
        style.put(style.layout.align_items, 4u8);
        style.px::<1>(style.layout.size + 8, 48.0);
        style.put(style.layout.opacity, 1u32);
        style.put(style.layout.opacity + 4, swap_opacity(age));
    });
    line = g.child(line, g.text(label, 12.0, 0.0, [0.61, 0.14, 0.89, 0.55]));
    line = g.child(line, g.text(text, 15.0, 0.0, [0.61, 0.15, 0.92, 0.88]));
    column = g.child(column, line);
    layer = g.child(layer, column);

    let build = g.style(g.stack(0.0), |style| {
        sized(&style, width, 16.0);
        at(&style, 0.0, height - 34.0);
        style.put(style.layout.align_items, 4u8);
    });
    let hash = concat!("build ", env!("EQUICORD_GIT_HASH"));
    let build = g.child(build, g.text(hash, 11.0, 0.0, [0.61, 0.15, 0.89, 0.28]));
    g.deferred(g.child(layer, build))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_only_while_the_connecting_screen_keeps_drawing() {
        let start = Instant::now();
        let ms = Duration::from_millis;
        let screen = Screen::next(None, 7, start);
        assert_eq!(screen.age(7, start + ms(100)), Some(ms(100)));
        assert_eq!(screen.age(8, start + ms(100)), None);
        assert_eq!(screen.age(7, start + HOLD), None);
        let later = Screen::next(Some(screen), 7, start + ms(3000));
        assert_eq!(later.since, start);
        assert_eq!(Screen::next(Some(screen), 7, start + GAP).since, start + GAP);
        let mut long = screen;
        for step in 1..=80 {
            long = Screen::next(Some(long), 7, start + ms(250 * step));
        }
        assert_eq!(long.age(7, start + LIMIT), None);
    }

    #[test]
    fn picks_deadbolt_extra_or_discord_lines() {
        assert_eq!(pick(0, "", 0), Some("Deadbolt engaged."));
        assert_eq!(pick(15, "  mine \n\n", 0), Some("mine"));
        assert_eq!(pick(15, "", 0), Some("Deadbolt engaged."));
        assert_eq!(pick(15, "", 58), None);
        assert_eq!(lines("", true, 1).len(), 18);
        assert_eq!(lines("a\nb", false, 1).len(), 17);
    }

    #[test]
    fn quote_fades_out_and_back_in_at_each_swap() {
        assert_eq!(swap_opacity(Duration::ZERO), 1.0);
        assert!(swap_opacity(ROTATE - Duration::from_millis(10)) < 0.1);
        assert!(swap_opacity(ROTATE + Duration::from_millis(10)) < 0.1);
        assert_eq!(swap_opacity(ROTATE + Duration::from_secs(1)), 1.0);
    }
}
