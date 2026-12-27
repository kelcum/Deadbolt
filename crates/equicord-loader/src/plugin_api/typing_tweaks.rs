//! Native TypingTweaks hook: renders user avatars and role colors directly inside
//! Phoenix's native typing indicator bar above the composer (`typing-text`), instead
//! of adding a duplicate pill to the chat bar.

use std::ops::ControlFlow;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

use crate::api::settings_model;
use crate::components::gpui::{self, Div, Gpui};
use crate::components::plugin_modal::hex_to_hsla;
use crate::plugin_api::message_decorations::{hosts_views, request_redraw, typing_bar_box};
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value as FlowValue};
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Image, Slots, Survivors, choose};
use crate::utils::ops::{Op, Target};
use crate::utils::sys::is_plausible_ptr;

const BRIGHT: [f32; 4] = [0.0, 0.0, 0.92, 1.0];
const MUTED: [f32; 4] = [2.0 / 3.0, 0.00943, 149.0 / 255.0, 1.0];
const RUN_STRIDE: usize = 0x20;
const RUN_BOLD_OFFSET: i64 = 0x18;
const MAX_RUNS: usize = 16;
const MAX_RUN_LEN: usize = 256;
const MAX_SITES: usize = 4;

type BuildRuns = extern "C-unwind" fn(*const u8, usize, usize, u8) -> usize;

static TARGETS: [AtomicUsize; MAX_SITES] = [const { AtomicUsize::new(0) }; MAX_SITES];
static STATE: Mutex<TypingState> = Mutex::new(TypingState {
    show_avatars: true,
    show_role_colors: true,
    alternative_formatting: true,
    users: Vec::new(),
});

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypingUser {
    pub id: u64,
    pub name: String,
    pub avatar_url: Option<String>,
    pub role_color: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TypingState {
    pub show_avatars: bool,
    pub show_role_colors: bool,
    pub alternative_formatting: bool,
    pub users: Vec<TypingUser>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum TypingSegment {
    Avatar {
        user_id: u64,
        name: String,
        src: Option<String>,
    },
    Text {
        text: String,
        bold: bool,
        color: Option<[f32; 4]>,
    },
}

pub fn set_state(val: &Value) {
    let next = if val.is_null() {
        TypingState::default()
    } else {
        let users = val["users"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| {
                let id = item["id"].as_str()?.parse::<u64>().ok()?;
                let name = item["name"].as_str()?.to_owned();
                let avatar_url = item["avatarUrl"]
                    .as_str()
                    .filter(|url| url.starts_with("https://"))
                    .map(str::to_owned);
                let role_color = item["color"].as_str().map(str::to_owned);
                Some(TypingUser {
                    id,
                    name,
                    avatar_url,
                    role_color,
                })
            })
            .collect();
        TypingState {
            show_avatars: val["showAvatars"].as_bool().unwrap_or(true),
            show_role_colors: val["showRoleColors"].as_bool().unwrap_or(true),
            alternative_formatting: val["alternativeFormatting"].as_bool().unwrap_or(true),
            users,
        }
    };
    let mut guard = STATE.lock().unwrap_or_else(|err| err.into_inner());
    if *guard == next {
        return;
    }
    *guard = next;
    drop(guard);
    request_redraw();
}

#[cfg(test)]
pub(crate) fn current_state() -> TypingState {
    STATE.lock().unwrap_or_else(|err| err.into_inner()).clone()
}

pub(crate) fn build_segments(native_runs: &[(String, bool)], state: &TypingState) -> Vec<TypingSegment> {
    if state.users.is_empty() {
        return Vec::new();
    }
    let has_matched_name = native_runs
        .iter()
        .any(|(text, bold)| *bold && state.users.iter().any(|user| user.name == *text));
    if state.alternative_formatting && state.users.len() > 3 && !has_matched_name {
        let mut out = Vec::new();
        for (index, user) in state.users.iter().take(2).enumerate() {
            if index > 0 {
                out.push(TypingSegment::Text {
                    text: ", ".to_owned(),
                    bold: false,
                    color: None,
                });
            }
            if state.show_avatars {
                out.push(TypingSegment::Avatar {
                    user_id: user.id,
                    name: user.name.clone(),
                    src: user.avatar_url.clone(),
                });
            }
            let color = state
                .show_role_colors
                .then(|| user.role_color.as_deref().and_then(hex_to_hsla))
                .flatten();
            out.push(TypingSegment::Text {
                text: user.name.clone(),
                bold: true,
                color,
            });
        }
        out.push(TypingSegment::Text {
            text: format!(" and {} others are typing...", state.users.len() - 2),
            bold: false,
            color: None,
        });
        return out;
    }

    let bold_count = native_runs.iter().filter(|(_, bold)| *bold).count();
    let mut used = vec![false; state.users.len()];
    let mut bold_seen = 0usize;
    let mut out = Vec::with_capacity(native_runs.len() * 2);
    for (text, bold) in native_runs {
        if !*bold {
            out.push(TypingSegment::Text {
                text: text.clone(),
                bold: false,
                color: None,
            });
            continue;
        }
        let matched = state
            .users
            .iter()
            .enumerate()
            .find(|(idx, user)| !used[*idx] && user.name == *text)
            .or_else(|| {
                (bold_count == state.users.len())
                    .then(|| {
                        state
                            .users
                            .get(bold_seen)
                            .filter(|_| !used[bold_seen])
                            .map(|u| (bold_seen, u))
                    })
                    .flatten()
            });
        bold_seen += 1;
        let Some((idx, user)) = matched else {
            out.push(TypingSegment::Text {
                text: text.clone(),
                bold: true,
                color: None,
            });
            continue;
        };
        used[idx] = true;
        if state.show_avatars {
            out.push(TypingSegment::Avatar {
                user_id: user.id,
                name: user.name.clone(),
                src: user.avatar_url.clone(),
            });
        }
        let color = state
            .show_role_colors
            .then(|| user.role_color.as_deref().and_then(hex_to_hsla))
            .flatten();
        out.push(TypingSegment::Text {
            text: text.clone(),
            bold: true,
            color,
        });
    }
    out
}

pub(crate) fn render(g: &Gpui, segments: &[TypingSegment]) -> Div {
    let mut row = g.style(g.flex(g.div()), |style| {
        style.put(style.layout.align_items, 4u8);
    });
    for (index, segment) in segments.iter().enumerate() {
        match segment {
            TypingSegment::Avatar { user_id, name, src } => {
                let avatar =
                    if let Some((asset, _)) = src.as_deref().and_then(crate::plugin_api::notifications::loaded_image) {
                        g.style(g.rounded_image_with_radius(asset, 16.0, 8.0), |style| {
                            style.flex_shrink(0.0);
                        })
                    } else if let Some(av) = (*user_id != 0).then(|| g.native_avatar(*user_id, name, 0)).flatten() {
                        g.style(av, |style| style.flex_shrink(0.0))
                    } else {
                        let initial = name
                            .chars()
                            .next()
                            .map(|c| c.to_uppercase().to_string())
                            .unwrap_or_else(|| "?".to_owned());
                        let circle = g.style(g.flex(g.div()), |style| {
                            style.put(style.layout.align_items, 4u8);
                            style.put(style.layout.justify_content, 4u8);
                            style.px::<2>(style.layout.size, 16.0);
                            style.px::<4>(style.layout.corner_radii, 8.0);
                            style.flex_shrink(0.0);
                            style.background([0.65, 0.86, 0.65, 1.0]);
                        });
                        g.child(circle, g.text(&initial, 10.0, 700.0, BRIGHT))
                    };
                let wrap = g.style(g.flex(g.div()), |style| {
                    style.flex_shrink(0.0);
                    style.px::<1>(style.layout.padding + 8, 4.0);
                    if index > 0 {
                        style.px::<1>(style.layout.padding + 24, 2.0);
                    }
                    style.put(style.layout.align_items, 4u8);
                });
                row = g.child(row, g.child(wrap, avatar));
            }
            TypingSegment::Text { text, bold, color } => {
                let weight = if *bold { 600.0 } else { 400.0 };
                let color = color.unwrap_or(if *bold { BRIGHT } else { MUTED });
                row = g.child(row, g.text(text, 12.0, weight, color));
            }
        }
    }
    row
}

unsafe fn read_native_runs(runs_ptr: *const u8, runs_len: usize) -> Option<Vec<(String, bool)>> {
    if runs_ptr.is_null() || runs_len == 0 || runs_len > MAX_RUNS || !is_plausible_ptr(runs_ptr as usize) {
        return None;
    }
    let mut runs = Vec::with_capacity(runs_len);
    for index in 0..runs_len {
        // SAFETY: Phoenix passes a valid slice of 32-byte `(String, bool)` runs for this call.
        let base = unsafe { runs_ptr.add(index * RUN_STRIDE) };
        let [cap, ptr, len] = unsafe { base.cast::<[usize; 3]>().read_unaligned() };
        let bold = unsafe { base.add(RUN_BOLD_OFFSET as usize).read() } != 0;
        if len > MAX_RUN_LEN || cap < len {
            return None;
        }
        let text = if len == 0 {
            String::new()
        } else {
            if !is_plausible_ptr(ptr) {
                return None;
            }
            // SAFETY: `ptr` and `len` come from a live Phoenix `String` inside the slice.
            let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
            std::str::from_utf8(bytes).ok()?.to_owned()
        };
        runs.push((text, bold));
    }
    Some(runs)
}

unsafe fn intercept(slot: usize, runs_ptr: *const u8, runs_len: usize, theme: usize, flag: u8) -> usize {
    let target = TARGETS[slot].load(Ordering::Acquire);
    let custom = std::panic::catch_unwind(|| {
        if !settings_model::get_or("plugins.TypingTweaks.enabled", false) || !gpui::is_ready() || !hosts_views() {
            return None;
        }
        let state = STATE.lock().ok()?.clone();
        if state.users.is_empty() || (!state.show_avatars && !state.show_role_colors && !state.alternative_formatting) {
            return None;
        }
        // SAFETY: `runs_ptr` and `runs_len` describe Phoenix's live typing runs slice.
        let native_runs = unsafe { read_native_runs(runs_ptr, runs_len) }?;
        let segments = build_segments(&native_runs, &state);
        if segments.is_empty() {
            return None;
        }
        typing_bar_box(segments)
    })
    .ok()
    .flatten();
    if let Some(node) = custom {
        return node;
    }
    // SAFETY: `target` is Phoenix's verified typing-runs Leyline builder taking `(ptr, len, theme, flag) -> usize`.
    let original: BuildRuns = unsafe { std::mem::transmute(target) };
    original(runs_ptr, runs_len, theme, flag)
}

extern "C-unwind" fn detour_0(runs: *const u8, len: usize, theme: usize, flag: u8) -> usize {
    // SAFETY: installed at verified site 0.
    unsafe { intercept(0, runs, len, theme, flag) }
}

extern "C-unwind" fn detour_1(runs: *const u8, len: usize, theme: usize, flag: u8) -> usize {
    // SAFETY: installed at verified site 1.
    unsafe { intercept(1, runs, len, theme, flag) }
}

extern "C-unwind" fn detour_2(runs: *const u8, len: usize, theme: usize, flag: u8) -> usize {
    // SAFETY: installed at verified site 2.
    unsafe { intercept(2, runs, len, theme, flag) }
}

extern "C-unwind" fn detour_3(runs: *const u8, len: usize, theme: usize, flag: u8) -> usize {
    // SAFETY: installed at verified site 3.
    unsafe { intercept(3, runs, len, theme, flag) }
}

const DETOURS: [BuildRuns; MAX_SITES] = [detour_0, detour_1, detour_2, detour_3];

fn called(image: &Image, target: Target) -> Option<usize> {
    match target {
        Target::Direct(at) => Some(at),
        Target::Slot(slot) => image.slot(slot, Slots::InImage),
        Target::Register(_) | Target::Memory(_) => None,
    }
}

fn reads_run_bold(image: &Image, callee: usize) -> bool {
    let Some((start, end)) = image.function_bounds(callee).filter(|&(s, _)| s == callee) else {
        return false;
    };
    if arguments::forwards(image, callee, 4).is_err() {
        return false;
    }
    loads_bold(image, start, end, 0)
        || flow::walk::<()>(image, start, end, |insn, state| {
            if let Op::Call(target) = insn.op
                && state.argument(1) == FlowValue::Argument(0)
                && state.argument(2) == FlowValue::Argument(1)
                && let Some(reader) = called(image, target)
                && let Some((from, to)) = image.function_bounds(reader).filter(|&(from, _)| from == reader)
                && loads_bold(image, from, to, 1)
            {
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        })
        .is_some()
}

fn loads_bold(image: &Image, start: usize, end: usize, runs: u8) -> bool {
    flow::walk::<()>(image, start, end, |insn, state| {
        let (Op::Load { size: 1, .. } | Op::Compare { .. }) = insn.op else {
            return ControlFlow::Continue(());
        };
        if let Some(mem) = insn.mem
            && matches!(
                state.load(mem, 0, 1),
                FlowValue::Loaded {
                    from: Holder::Argument(from),
                    offset: RUN_BOLD_OFFSET,
                    size: 1,
                } if from == runs
            )
        {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    })
    .is_some()
}

pub(crate) fn locate(image: &Image) -> Result<Vec<(usize, usize)>, String> {
    let text_fns = crate::patches::locate::functions_referencing(image, b"typing-text");
    let users_fns = crate::patches::locate::functions_referencing(image, b"typing-users-text");
    let mut sites = Vec::new();
    for &func in text_fns.intersection(&users_fns) {
        let Some((start, end)) = image.function_bounds(func) else {
            continue;
        };
        let formed = flow::addresses(image, start, end);
        let users_strings = image.find(b"typing-users-text");
        let Ok(users_at) = choose(
            formed
                .iter()
                .filter(|(_, target)| users_strings.contains(target))
                .map(|&(at, _)| at),
            Survivors::One,
            Ok,
        )
        .named("typing-users-text") else {
            continue;
        };
        flow::walk::<()>(image, start, end, |insn, state| {
            if insn.at <= users_at {
                return ControlFlow::Continue(());
            }
            let Op::Call(target) = insn.op else {
                return ControlFlow::Continue(());
            };
            if state.argument(3) != FlowValue::Constant(0) {
                return ControlFlow::Continue(());
            }
            if let Some(callee) = called(image, target)
                && reads_run_bold(image, callee)
            {
                sites.push((insn.at, callee));
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        });
    }
    sites.sort_unstable();
    sites.dedup();
    if sites.is_empty() {
        return Err("typing-users-text runs builder not found".to_owned());
    }
    if sites.len() > MAX_SITES {
        return Err(format!("too many typing-users-text runs builders ({})", sites.len()));
    }
    Ok(sites)
}

pub fn install(image: &Image) -> String {
    let sites = match locate(image) {
        Ok(sites) => sites,
        Err(err) => return format!("TypingTweaks: {err}"),
    };
    let mut hooked = Vec::new();
    for (index, (site, callee)) in sites.into_iter().enumerate() {
        if let Err(err) = replace_direct_call(image, site, callee, DETOURS[index] as *const () as usize, || {
            TARGETS[index].store(callee, Ordering::Release);
            Ok(())
        }) {
            return format!("TypingTweaks: failed at {:#x}: {err}", site - image.base);
        }
        hooked.push(format!("{:#x}", site - image.base));
    }
    format!("TypingTweaks: hooked typing bar at {}", hooked.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::pins::{Address, Pins};

    #[test]
    fn preserves_custom_typing_suffix_and_inserts_avatar_and_role_color() {
        let state = TypingState {
            show_avatars: true,
            show_role_colors: true,
            alternative_formatting: true,
            users: vec![TypingUser {
                id: 848339671629299742,
                name: "thororen".to_owned(),
                avatar_url: Some("https://cdn.discordapp.com/avatars/848339671629299742/abc.png?size=32".to_owned()),
                role_color: Some("#ff0000".to_owned()),
            }],
        };
        let native = vec![("thororen".to_owned(), true), (" is venting...".to_owned(), false)];
        let segments = build_segments(&native, &state);
        assert_eq!(segments.len(), 3);
        assert!(matches!(
            &segments[0],
            TypingSegment::Avatar { user_id: 848339671629299742, name, src: Some(url) }
                if name == "thororen" && url.contains("848339671629299742")
        ));
        assert!(matches!(
            &segments[1],
            TypingSegment::Text { text, bold: true, color: Some(_) } if text == "thororen"
        ));
        assert_eq!(
            segments[2],
            TypingSegment::Text {
                text: " is venting...".to_owned(),
                bold: false,
                color: None,
            }
        );
    }

    #[test]
    fn alternative_formatting_replaces_collapsed_several_people_run() {
        let user = |id: u64, name: &str| TypingUser {
            id,
            name: name.to_owned(),
            avatar_url: None,
            role_color: None,
        };
        let state = TypingState {
            show_avatars: true,
            show_role_colors: false,
            alternative_formatting: true,
            users: vec![user(1, "A"), user(2, "B"), user(3, "C"), user(4, "D")],
        };
        let native = vec![
            ("Several people".to_owned(), true),
            (" are typing...".to_owned(), false),
        ];
        let segments = build_segments(&native, &state);
        let text: String = segments
            .iter()
            .filter_map(|seg| match seg {
                TypingSegment::Text { text, .. } => Some(text.as_str()),
                TypingSegment::Avatar { .. } => None,
            })
            .collect();
        assert_eq!(text, "A, B and 2 others are typing...");
        assert_eq!(
            segments
                .iter()
                .filter(|seg| matches!(seg, TypingSegment::Avatar { .. }))
                .count(),
            2
        );
    }

    #[test]
    fn locates_the_native_typing_bar_run_builders() {
        for fixture in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(fixture) else {
                continue;
            };
            let sites = locate(&image).unwrap_or_else(|error| panic!("{fixture}: {error}"));
            let mut pins = Pins::open(&image, "typing_tweaks");
            pins.list("calls", sites.iter().map(|&(site, _)| Address(site - image.base)));
            pins.list(
                "builders",
                sites.iter().map(|&(_, callee)| Address(callee - image.base)),
            );
        }
    }
}
