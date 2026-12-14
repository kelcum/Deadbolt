use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::api::settings_model;
use crate::components::gpui::{self, Gpui, intern};
use crate::components::plugin_modal::parse_color;

pub const CLICK_EVENT: &str = "equicord:notification-click";
pub const CLOSE_EVENT: &str = "equicord:notification-close";

const WAITING: usize = 64;
const TICK: Duration = Duration::from_millis(50);
const DEFAULT_TIMEOUT: u64 = 5000;
const WIDTH: f32 = 380.0;

// An animated image keeps its view redrawing while Phoenix is idle.
const FRAMES: &[u8] = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\0\0\0!\xff\x0bNETSCAPE2.0\x03\x01\0\0\0\
!\xf9\x04\x01\x05\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0\
!\xf9\x04\x01\x05\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";

const SURFACE: [f32; 4] = [0.65, 0.05, 0.14, 1.0];
const TEXT: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const BODY: [f32; 4] = [0.0, 0.0, 0.86, 1.0];
const BRAND: [f32; 4] = [0.653, 0.85, 0.65, 1.0];

#[derive(Clone, Copy, PartialEq)]
pub enum Click {
    Plugin,
    Log,
}

#[derive(Clone)]
pub struct Card {
    pub id: u64,
    pub title: &'static str,
    pub body: &'static str,
    pub icon: Option<&'static str>,
    pub image: Option<(&'static str, f32)>,
    pub color: Option<&'static str>,
    pub permanent: bool,
    pub dismiss_on_click: bool,
    pub click: Click,
}

struct State {
    cards: VecDeque<Card>,
    elapsed: Duration,
    drawn: bool,
    missed: usize,
    ticking: bool,
}

static STATE: Mutex<State> = Mutex::new(State {
    cards: VecDeque::new(),
    elapsed: Duration::ZERO,
    drawn: false,
    missed: 0,
    ticking: false,
});
// The title bar is a cached view of its own, which a workspace redraw does not reach.
static TITLE_VIEW: AtomicU64 = AtomicU64::new(0);
static HOVERED: AtomicBool = AtomicBool::new(false);
static REDRAW_QUEUED: AtomicBool = AtomicBool::new(false);

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|err| err.into_inner())
}

#[cfg(windows)]
pub fn focused() -> bool {
    unsafe extern "system" {
        fn GetForegroundWindow() -> *mut c_void;
        fn GetWindowThreadProcessId(window: *mut c_void, process: *mut u32) -> u32;
    }
    let mut process = 0;
    // SAFETY: GetForegroundWindow may return null, which GetWindowThreadProcessId tolerates.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut process) };
    process == std::process::id()
}

#[cfg(not(windows))]
pub fn focused() -> bool {
    true
}

fn timeout() -> Duration {
    let millis = settings_model::value("notifications.timeout").and_then(|v| v.as_u64());
    Duration::from_millis(millis.unwrap_or(DEFAULT_TIMEOUT))
}

fn emit(event: &str, id: u64) {
    crate::bridge::dispatch_event(event, json!({ "id": id }));
}

pub fn push(card: Card) {
    let mut state = state();
    state.cards.push_back(card);
    let dropped = (state.cards.len() > WAITING).then(|| state.cards.remove(1)).flatten();
    tick(&mut state);
    drop(state);
    if let Some(card) = dropped {
        emit(CLOSE_EVENT, card.id);
    }
    redraw();
}

pub fn miss() {
    let mut state = state();
    state.missed += 1;
    tick(&mut state);
}

fn close(id: u64) -> Option<Card> {
    let mut state = state();
    if state.cards.front()?.id != id {
        return None;
    }
    let card = state.cards.pop_front()?;
    state.elapsed = Duration::ZERO;
    state.drawn = false;
    HOVERED.store(false, Ordering::Relaxed);
    if !focused() {
        state.missed += 1;
        tick(&mut state);
    }
    drop(state);
    emit(CLOSE_EVENT, card.id);
    redraw();
    Some(card)
}

fn redraw() {
    if REDRAW_QUEUED.swap(true, Ordering::AcqRel) {
        return;
    }
    let queued = super::on_app(|app| {
        REDRAW_QUEUED.store(false, Ordering::Release);
        Gpui::notify_current_view(app);
        Gpui::notify_view(app, TITLE_VIEW.load(Ordering::Relaxed));
    });
    if queued.is_err() {
        REDRAW_QUEUED.store(false, Ordering::Release);
    }
}

pub fn capture_title_view(window: usize) {
    // Only a pointer already known to be a Window is safe to read.
    if window != Gpui::main_window() {
        return;
    }
    let view = Gpui::rendered_view_id(window as *mut c_void);
    if view != 0 {
        TITLE_VIEW.store(view, Ordering::Relaxed);
    }
}

fn tick(state: &mut State) {
    if state.ticking || cfg!(test) {
        return;
    }
    state.ticking = true;
    std::thread::spawn(|| {
        let mut last = Instant::now();
        loop {
            std::thread::sleep(TICK);
            let passed = last.elapsed();
            last = Instant::now();
            let mut state = self::state();
            if state.missed > 0 && focused() {
                let missed = std::mem::take(&mut state.missed);
                drop(state);
                let style = settings_model::value("notifications.useNative");
                if settings_model::get_or("notifications.missed", true)
                    && !timeout().is_zero()
                    && style.as_ref().and_then(|v| v.as_str()) == Some("never")
                {
                    push(Card {
                        id: super::next_id(),
                        title: "WHILE YOU WERE AWAY",
                        body: intern(format!("{missed} notifications received")),
                        icon: None,
                        image: None,
                        color: None,
                        permanent: false,
                        dismiss_on_click: true,
                        click: Click::Log,
                    });
                }
                continue;
            }
            let Some(card) = state.cards.front() else {
                if state.missed == 0 {
                    state.ticking = false;
                    return;
                }
                continue;
            };
            let (id, permanent) = (card.id, card.permanent);
            let limit = timeout();
            if !state.drawn || permanent || limit.is_zero() || HOVERED.load(Ordering::Relaxed) {
                drop(state);
                redraw();
                continue;
            }
            state.elapsed += passed;
            let expired = state.elapsed >= limit;
            drop(state);
            if expired {
                close(id);
            } else {
                redraw();
            }
        }
    });
}

fn on_click(id: [u64; 2], _app: *mut c_void) {
    let Some(card) = state().cards.front().filter(|card| card.id == id[0]).cloned() else {
        return;
    };
    match card.click {
        Click::Plugin => emit(CLICK_EVENT, card.id),
        Click::Log => crate::components::settings::tabs::equicord::open_notification_log(),
    }
    if card.dismiss_on_click {
        close(card.id);
    }
}

fn on_dismiss(id: &'static str, _app: *mut c_void) {
    if let Ok(id) = id.parse() {
        close(id);
    }
}

fn on_hover(_hovered: bool, _app: *mut c_void) {
    redraw();
}

#[cfg(windows)]
fn window_height() -> Option<f32> {
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
        fn EnumThreadWindows(
            thread: u32,
            each: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32,
            height: *mut i32,
        ) -> i32;
        fn IsWindowVisible(window: *mut c_void) -> i32;
        fn GetClientRect(window: *mut c_void, rect: *mut [i32; 4]) -> i32;
        fn GetDpiForWindow(window: *mut c_void) -> u32;
    }
    unsafe extern "system" fn tallest(window: *mut c_void, height: *mut i32) -> i32 {
        let mut rect = [0; 4];
        // SAFETY: EnumThreadWindows passes a live window and the caller's i32.
        unsafe {
            if IsWindowVisible(window) != 0 && GetClientRect(window, &mut rect) != 0 {
                let dpi = GetDpiForWindow(window).max(96) as i32;
                *height = (*height).max(rect[3] * 96 / dpi);
            }
        }
        1
    }
    let mut height = 0;
    // SAFETY: the callback only writes the i32 for the length of this call.
    unsafe { EnumThreadWindows(GetCurrentThreadId(), tallest, &mut height) };
    (height > 0).then_some(height as f32)
}

#[cfg(not(windows))]
fn window_height() -> Option<f32> {
    None
}

pub fn overlay() -> Option<[u64; 4]> {
    if !gpui::is_ready() {
        return None;
    }
    let (card, elapsed) = {
        let mut state = state();
        let card = state.cards.front()?.clone();
        state.drawn = true;
        (card, state.elapsed)
    };
    let g = Gpui;

    let mut content = g.stack(8.0);
    let header = g.style(g.flex(g.div()), |style| {
        style.px::<2>(style.layout.gap, 8.0);
        style.put(style.layout.justify_content, 6u8);
    });
    let title = g.style(g.text(card.title, 16.0, 600.0, TEXT), |style| {
        style.flex_shrink(1.0);
        style.px::<1>(style.layout.min_size, 0.0);
    });
    let header = g.child(header, title);
    let cross = g.hover_icon("icons/XSmall.svg", 20.0, [0.0, 0.0, 0.7, 1.0], TEXT);
    let cross = g.attach_left_click_ids(cross, [card.id, 0], |id, _| {
        close(id[0]);
    });
    content = g.child(content, g.child(header, cross));
    if !card.body.is_empty() {
        content = g.child(content, g.text(card.body, 14.0, 0.0, BODY));
    }
    let content = g.style(content, |style| {
        style.flex_grow(1.0);
        style.flex_shrink(1.0);
        style.px::<1>(style.layout.min_size, 0.0);
    });

    let mut row = g.style(g.flex(g.div()), |style| {
        style.px::<4>(style.layout.padding, 20.0);
        style.px::<2>(style.layout.gap, 20.0);
    });
    if let Some(icon) = card.icon {
        row = g.child(row, g.raster_image(icon, 64.0, 6.0));
    }
    let mut body = g.child(g.stack(0.0), g.child(row, content));
    if let Some((image, aspect)) = card.image {
        body = g.child(body, g.wide_image(image, WIDTH, WIDTH * aspect));
    }
    let limit = timeout();
    if !card.permanent && !limit.is_zero() {
        let left = 1.0 - (elapsed.as_secs_f32() / limit.as_secs_f32()).min(1.0);
        let color = parse_color(card.color, BRAND);
        let bar = g.style(g.div(), |style| {
            style.width(left);
            style.px::<1>(style.layout.size + 8, 4.0);
            style.background(color);
        });
        body = g.child(body, bar);
    }
    // Left click listeners take any button, so the inner right click has to remove the card first.
    let body = g.attach_right_click(body, intern(card.id.to_string()), on_dismiss);
    static ANIMATE: std::sync::Once = std::sync::Once::new();
    ANIMATE.call_once(|| crate::components::artwork::add("equicord/notification/frames.gif", FRAMES));
    let frames = g.animated_cover_image("equicord/notification/frames.gif", 1.0, 0.0, card.id);

    let frame = g.style(g.stack(0.0), |style| {
        style.px::<1>(style.layout.size, WIDTH);
        style.px::<4>(style.layout.corner_radii, 6.0);
        style.border();
        style.background(SURFACE);
    });
    let frame = g.block_mouse(g.child(g.child(frame, body), frames));
    let frame = g.attach_hover_state(frame, &HOVERED, on_hover);
    let frame = g.attach_left_click_ids(frame, [card.id, 0], on_click);

    let bottom =
        settings_model::value("notifications.position").is_none_or(|position| position.as_str() != Some("top-right"));
    let height = window_height().filter(|_| bottom);
    // The title bar row ends where the caption buttons start.
    let captions = if cfg!(windows) { 117.0 } else { 0.0 };
    let column = g.style(g.stack(0.0), |style| {
        style.put(style.layout.position, 1u8);
        style.px::<1>(style.layout.inset, 0.0);
        style.px::<1>(style.layout.inset + 8, -captions);
        style.px::<1>(style.layout.size, WIDTH + 32.0);
        style.px::<4>(style.layout.padding, 16.0);
        if let Some(height) = height {
            style.px::<1>(style.layout.size + 8, height);
            style.put(style.layout.justify_content, 3u8);
        } else {
            style.px::<1>(style.layout.padding, 48.0);
        }
    });
    g.deferred(g.child(column, frame))
}

#[cfg(test)]
pub fn drain() -> Vec<Card> {
    state().cards.drain(..).collect()
}
