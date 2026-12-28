use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::components::gpui::{Div, Gpui};
use crate::utils::fnv::{FNV1A_64_OFFSET, fnv1a_64};

const WIDTH: f32 = 280.0;
const GAP: f32 = 8.0;
const CLIPPED_ABOVE: f32 = 200.0;
const BACKGROUND: [f32; 4] = [0.633, 0.08, 0.07, 1.0];
const LINE: [f32; 4] = [0.0, 0.0, 0.72, 1.0];
const DARKEST: f32 = 0.42;

const TURN: f32 = 3.0;
const STEP: Duration = Duration::from_millis(60);

static HOVERED: AtomicU64 = AtomicU64::new(0);
static MOVING: AtomicBool = AtomicBool::new(false);
static DRAWN: Mutex<Option<Instant>> = Mutex::new(None);

fn turn() -> f32 {
    static STARTED: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    STARTED.get_or_init(Instant::now).elapsed().as_secs_f32() / TURN % 1.0
}

fn keep_moving() {
    *DRAWN.lock().unwrap_or_else(|err| err.into_inner()) = Some(Instant::now());
    if MOVING.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        while HOVERED.load(Ordering::Relaxed) != 0
            && DRAWN
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .is_some_and(|at| at.elapsed() < STEP * 10)
        {
            crate::plugin_api::message_decorations::request_redraw();
            std::thread::sleep(STEP);
        }
        MOVING.store(false, Ordering::Release);
    });
}

fn channels([hue, saturation, light, _]: [f32; 4]) -> [f32; 3] {
    let spread = saturation * light.min(1.0 - light);
    [0.0, 8.0, 4.0].map(|offset| {
        let place = (offset + hue * 12.0) % 12.0;
        light - spread * (place - 3.0).min(9.0 - place).clamp(-1.0, 1.0)
    })
}

fn letter_colors(count: usize, stops: &[[f32; 4]], turn: f32) -> Vec<[f32; 4]> {
    let stops: Vec<_> = stops.iter().map(|&stop| channels(stop)).collect();
    if stops.is_empty() {
        return Vec::new();
    }
    (0..count)
        .map(|letter| {
            let across = letter as f32 / (count - 1).max(1) as f32 / 2.0;
            let along = (across + turn).fract() * stops.len() as f32;
            let from = along as usize % stops.len();
            let to = (from + 1) % stops.len();
            let part = along.fract();
            let hex = [0, 1, 2]
                .map(|channel| stops[from][channel] + (stops[to][channel] - stops[from][channel]) * part)
                .map(|value| format!("{:02x}", (value * 255.0).round() as u8))
                .concat();
            let mut color =
                crate::components::plugin_modal::hex_to_hsla(&format!("#{hex}")).unwrap_or([0.0, 0.0, 1.0, 1.0]);
            color[2] = color[2].max(DARKEST);
            color
        })
        .collect()
}

pub(crate) fn wrap(g: &Gpui, place: &str, image: Div, size: f32, text: &str, stops: &[[f32; 4]]) -> Div {
    let key = fnv1a_64(FNV1A_64_OFFSET, place.as_bytes()).max(1);
    let cell = g.child(g.div(), image);
    let cell = g.attach_hover_id(cell, key, &HOVERED, |_, _, _| {
        crate::plugin_api::message_decorations::request_redraw();
    });
    if HOVERED.load(Ordering::Relaxed) != key {
        return cell;
    }
    let (name, line) = text.split_once('\n').unwrap_or((text, ""));
    let title = g.flex(g.div());
    let colors = letter_colors(name.chars().count(), stops, turn());
    if stops.len() > 1 {
        keep_moving();
    }
    let title = name.chars().zip(colors).fold(title, |title, (letter, color)| {
        let letter = if letter == ' ' { '\u{a0}' } else { letter };
        g.child(title, g.text(letter.encode_utf8(&mut [0; 4]), 14.0, 700.0, color))
    });
    let card = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.put(style.layout.align_items, 4u8);
        style.px::<2>(style.layout.gap, 3.0);
        style.px::<4>(style.layout.padding, 8.0);
        style.px::<4>(style.layout.corner_radii, 8.0);
        style.background(BACKGROUND);
        style.border();
    });
    let mut card = g.child(card, title);
    if !line.is_empty() {
        card = g.child(card, g.text(line, 12.0, 500.0, LINE));
    }
    let layer = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.put(style.layout.position, 1u8);
        let below = crate::components::gpui::hover_top() < CLIPPED_ABOVE;
        style.px::<1>(style.layout.inset + if below { 0 } else { 16 }, size + GAP);
        style.px::<1>(style.layout.inset + 24, (size - WIDTH) / 2.0);
        style.px::<1>(style.layout.size, WIDTH);
        style.put(style.layout.align_items, 4u8);
    });
    g.deferred_overlay(cell, g.child(layer, card), None)
}

#[cfg(test)]
#[test]
fn letters_run_through_the_badge_colors_and_stay_readable() {
    let stops = ["#ff0000", "#00ff00"].map(|hex| crate::components::plugin_modal::hex_to_hsla(hex).unwrap());
    let near = |color: [f32; 4], hex: &str| {
        let wanted = channels(crate::components::plugin_modal::hex_to_hsla(hex).unwrap());
        channels(color)
            .into_iter()
            .zip(wanted)
            .all(|(a, b)| (a - b).abs() < 0.01)
    };
    let shown = letter_colors(3, &stops, 0.0);
    assert!(near(shown[0], "#ff0000") && near(shown[2], "#00ff00"), "{shown:?}");
    let later = letter_colors(3, &stops, 0.5);
    assert!(near(later[0], "#00ff00") && near(later[2], "#ff0000"), "{later:?}");
    assert_eq!(letter_colors(1, &stops, 0.0).len(), 1);
    assert!(letter_colors(4, &[], 0.0).is_empty());
    assert_eq!(
        letter_colors(2, &[[0.0, 0.0, 0.0, 1.0]; 2], 0.3),
        [[0.0, 0.0, DARKEST, 1.0]; 2]
    );
}
