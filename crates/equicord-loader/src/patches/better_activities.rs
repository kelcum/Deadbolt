use std::collections::HashMap;
use std::mem::{MaybeUninit, transmute};
use std::ops::ControlFlow;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use super::force_owner_crown;
use super::locate::{follow_tail_branches, functions_referencing};
use crate::api::{SharedString, settings_model, state};
use crate::components::gpui::{self, Div, Gpui};
use crate::plugin_api::member_list_decorators::rows;
use crate::utils::flow;
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{self, Op, Operand};

const IMAGE_LIMIT: usize = 0x200;
const URL_LIMIT: usize = 512;
const ROUND: u8 = 8;
const NO_CHILD: u32 = u32::MAX;
const TWITCH: (&str, u32) = ("icons/TwitchNeutral.svg", 0x5a3e_85ff);
const DEFAULT: (&str, u32) = ("icons/UnknownGame.svg", 0x949b_a4ff);
const XBOX: &str = "https://discord.com/assets/9a15d086141be29d9fcd.png";

static NATIVE: OnceLock<Vec<Targets>> = OnceLock::new();
static APPLICATIONS: Mutex<Option<HashMap<u64, Option<String>>>> = Mutex::new(None);
static SELECTED: Mutex<[Option<(u64, String)>; 2]> = Mutex::new([None, None]);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Targets {
    pub status: usize,
    pub user_id: usize,
    pub element: usize,
    pub flex: usize,
    pub style: usize,
    pub push: usize,
    pub push_element: usize,
    pub push_icon: usize,
    pub push_image: usize,
    pub image: usize,
    pub radius: usize,
    pub image_size: usize,
    pub scale: usize,
    pub scale_key: usize,
}

#[repr(C, align(8))]
#[derive(Clone, Copy)]
pub struct Child([u32; 8]);

impl Child {
    fn element(item: usize) -> Self {
        Self([0, 0, item as u32, (item >> 32) as u32, 0, 0, 0, 0])
    }

    pub fn text(text: SharedString) -> Child {
        let mut child = Child([1, 0, 0, 0, 0, 0, 0, 0]);
        // SAFETY: a text child is its tag, then the string eight bytes in, which ends the 32 bytes.
        unsafe { child.0.as_mut_ptr().add(2).cast::<SharedString>().write(text) };
        child
    }
}

#[repr(C)]
struct Picture([MaybeUninit<u64>; IMAGE_LIMIT / 8]);

// Every function, offset and size was read out of the member rows and the activity art, which call them with
// these arguments. An element is an owned leyline `Rc`, taken and handed back by each builder.
impl Targets {
    pub unsafe fn line(&self, gap: f32) -> usize {
        let element: extern "C-unwind" fn() -> usize = transmute(self.element);
        let flex: extern "C-unwind" fn(usize) -> usize = transmute(self.flex);
        self.styled(flex(element()), |style| {
            style.put(style.layout.align_items, 4u8);
            style.px::<2>(style.layout.gap, gap);
        })
    }

    pub unsafe fn styled(&self, mut element: usize, apply: impl FnOnce(gpui::locate::Style)) -> usize {
        let style: extern "C-unwind" fn(*mut usize) -> *mut u8 = transmute(self.style);
        if let Some(style) = Gpui::style_at(style(&mut element)) {
            apply(style);
        }
        element
    }

    pub unsafe fn push(&self, parent: usize, child: &Child) -> usize {
        let push: extern "C-unwind" fn(usize, *const Child) -> usize = transmute(self.push);
        push(parent, child)
    }

    pub unsafe fn push_element(&self, parent: usize, child: usize) -> usize {
        let push: extern "C-unwind" fn(usize, usize) -> usize = transmute(self.push_element);
        push(parent, child)
    }

    pub unsafe fn push_icon(&self, parent: usize, icon: u16, color: u32, size: f32) -> usize {
        let push: extern "C-unwind" fn(usize, *const [u32; 7]) -> usize = transmute(self.push_icon);
        push(
            parent,
            &[6, size.to_bits(), color, 0, 0, 0, 0x0100_0000 | u32::from(icon)],
        )
    }

    pub unsafe fn push_picture(&self, parent: usize, url: SharedString, size: f32, round: bool) -> usize {
        let image: extern "C-unwind" fn(*const SharedString, f32, u8) -> Picture = transmute(self.image);
        let radius: extern "C-unwind" fn(*mut Picture, u8) -> Picture = transmute(self.radius);
        let push: extern "C-unwind" fn(usize, *mut Picture) -> usize = transmute(self.push_image);
        push(parent, &mut radius(&mut image(&url, size, u8::from(round)), ROUND))
    }

    pub unsafe fn scale(&self) -> f32 {
        let scale: extern "C-unwind" fn(usize) -> f32 = transmute(self.scale);
        scale(self.scale_key)
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Icon {
    Picture(String),
    Native(&'static str, u32),
}

// The places where a frame slot that was filled from the props is compared with -1, with the slot's props offset.
// The slot is filled with a vector copy, or two word copies on macOS x64, so it holds a load through a pointer.
fn options(image: &Image, start: usize, end: usize) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    flow::walk::<()>(image, start, end, |insn, state| {
        if let Op::Compare {
            lhs,
            rhs: Operand::Imm(-1 | 0xffff_ffff),
        } = insn.op
            && let flow::Value::Loaded {
                offset: offset @ 0..,
                size: 8 | 16,
                ..
            } = state.operand(lhs)
        {
            found.push((insn.at, offset as usize));
        }
        ControlFlow::Continue(())
    });
    found
}

fn status_line(image: &Image, row: usize) -> Result<Targets, String> {
    let what = |text: &str| format!("member row {:#x}: {text}", row - image.base);
    let (start, end) = image.function_bounds(row).ok_or_else(|| what("no bounds"))?;
    let mut found = Vec::new();
    for (site, status) in options(image, start, end) {
        let after = image.branches(site, end.min(site + 0x300), Callees::CALLS);
        let Some(
            &[
                (_, element),
                _,
                (_, width),
                (_, flex),
                _,
                (_, line),
                (_, push_element),
                (_, again),
                (_, width2),
                (overflow, _),
                (scaled, scale),
                _,
                (_, inner),
                (_, push),
                (_, line2),
                (_, outer),
                (_, outer2),
            ],
        ) = after.first_chunk::<17>()
        else {
            continue;
        };
        if [again, inner] != [element; 2]
            || [outer, outer2] != [push_element; 2]
            || width != width2
            || line != line2
            || push == push_element
        {
            continue;
        }
        let keys = flow::addresses(image, overflow, scaled);
        let [(_, scale_key)] = keys[..] else {
            continue;
        };
        let style = image.callees(flex, Callees::CALLS).first().copied();
        let Some(style) = style.filter(|_| image.callees(width, Callees::CALLS).first().copied() == style) else {
            continue;
        };
        found.push(Targets {
            status,
            user_id: 0,
            element,
            flex,
            style,
            push,
            push_element,
            push_icon: 0,
            push_image: 0,
            image: 0,
            radius: 0,
            image_size: 0,
            scale: follow_tail_branches(image, scale),
            scale_key,
        });
    }
    match found[..] {
        [one] => Ok(one),
        _ => Err(what(&format!("status line not unique ({} matches)", found.len()))),
    }
}

fn artwork(image: &Image, targets: &mut Targets, unknown_game: u16) -> Result<(), String> {
    let pushes = image.callees(targets.push, Callees::CALLS);
    let pushes = pushes.first_chunk::<2>().ok_or("child push has no callees")?;
    // Newer builds may turn the argument into a child in a call of its own first.
    let pushes_child = |callees: &[usize]| callees.windows(2).take(2).any(|pair| pair == pushes);
    if !pushes_child(&image.callees(targets.push_element, Callees::CALLS)) {
        return Err("the element push does not match the child push".to_owned());
    }
    let word = u64::from(0x0100_0000 | u32::from(unknown_game));
    let mut found = Vec::new();
    for art in functions_referencing(image, b"member-activity-popout-art") {
        let Some((start, end)) = image.function_bounds(art) else {
            continue;
        };
        let sites = image.branches(start, end, Callees::CALLS);
        let is_word = |value| value == word || value == word << 32;
        let mut icon_at = None;
        let mut takes_value = Vec::new();
        flow::walk::<()>(image, start, end, |insn, state| {
            let made = match insn.op {
                Op::Call(_) => {
                    if let flow::Value::Constant(_) = state.argument(1) {
                        takes_value.push(insn.at);
                    }
                    // Newer builds pass the icon id and its kind to a constructor.
                    state.argument(0) == flow::Value::Constant(u64::from(unknown_game))
                        && state.argument(1) == flow::Value::Constant(6)
                }
                Op::Immediate { dst, .. } | Op::Insert { dst, .. } => {
                    let mut after = state.clone();
                    after.step(image, insn);
                    matches!(after.value(dst), flow::Value::Constant(value) if is_word(value))
                }
                Op::Store {
                    src: Operand::Imm(value),
                    ..
                } => is_word(value as u64),
                _ => false,
            };
            if made {
                icon_at.get_or_insert(insn.at);
            }
            ControlFlow::Continue(())
        });
        let Some(push_icon) = icon_at.and_then(|at| {
            let mut after = sites.iter().filter(|(site, _)| *site >= at).take(4).map(|&(_, f)| f);
            after.find(|&f| pushes_child(&image.callees(f, Callees::CALLS)))
        }) else {
            continue;
        };
        for (i, &(_, push_image)) in sites.iter().enumerate() {
            let [boxed, rest @ ..] = &image.callees(push_image, Callees::CALLS)[..] else {
                continue;
            };
            if pushes.contains(boxed) || !pushes_child(rest) {
                continue;
            }
            let copies = image.callees(*boxed, Callees::CALLS);
            // Both take a value in w1, a setter that takes only the picture can follow them.
            let mut before = sites[..i]
                .windows(2)
                .rev()
                .filter(|pair| !image.arm64 || takes_value.contains(&pair[1].0))
                .map(|pair| pair[1].1)
                .filter(|f| !copies.contains(f));
            let (Some(radius), Some(new)) = (before.next(), before.next()) else {
                continue;
            };
            let Some((start, end)) = image.function_bounds(*boxed) else {
                continue;
            };
            let allocated = ops::code(image, start, end)
                .into_iter()
                .filter_map(|insn| match insn.op {
                    Op::Immediate { dst, value } if dst.0 < 32 && value < 0x1000 => Some(value as usize),
                    _ => None,
                })
                .max();
            let Some(size) = allocated.and_then(|size| size.checked_sub(0x10)) else {
                continue;
            };
            if size <= IMAGE_LIMIT && image.callees(radius, Callees::CALLS).iter().all(|f| copies.contains(f)) {
                found.push((push_icon, push_image, new, radius, size));
            }
        }
    }
    found.sort_unstable();
    found.dedup();
    let [(push_icon, push_image, new, radius, size)] = found[..] else {
        return Err(format!("activity art not unique ({} matches)", found.len()));
    };
    targets.push_icon = push_icon;
    targets.push_image = push_image;
    targets.image = new;
    targets.radius = radius;
    targets.image_size = size;
    Ok(())
}

// One per member row builder, in the order `force_owner_crown` hooks them.
pub(crate) fn locate_element_builders(image: &Image) -> Result<(usize, usize), String> {
    let builders: Vec<_> = force_owner_crown::member_row_calls(image)?
        .into_iter()
        .filter_map(|(row, _)| status_line(image, row).ok())
        .collect();
    let first = builders.first().ok_or("Leyline Box constructor missing")?;
    // The compiler can emit a separate constructor at each member row.
    // Every row must still pass its boxes to the same child builder.
    if builders.iter().any(|line| line.push != first.push) {
        return Err("the member rows disagree on the Leyline child builder".to_owned());
    }
    use crate::utils::arguments::forwards_leaf;
    forwards_leaf(image, first.push, 2).map_err(|error| error.describe("Leyline child builder"))?;
    let element = builders
        .iter()
        .map(|line| line.element)
        .find(|&target| forwards_leaf(image, target, 0).is_ok())
        .ok_or("Leyline Box constructor ABI could not be verified")?;
    Ok((element, first.push))
}

pub fn locate(image: &Image) -> Result<Vec<Targets>, String> {
    let rows = force_owner_crown::locate(image)?.rows;
    let mut lines = Vec::new();
    for row in &rows {
        lines.push(Targets {
            user_id: row.user_id,
            ..status_line(image, row.at)?
        });
    }
    let mut targets = *lines.first().ok_or("no member rows")?;
    for &line in &lines {
        let same = Targets {
            status: targets.status,
            user_id: targets.user_id,
            element: targets.element,
            scale_key: targets.scale_key,
            ..line
        };
        if same != targets {
            return Err("the member rows disagree on the status line".to_owned());
        }
    }
    let unknown_game = gpui::locate::icon_names(image, "icons/Settings.svg")?
        .into_iter()
        .find(|(name, _)| name == DEFAULT.0)
        .ok_or("no icon for an unknown game")?
        .1;
    artwork(image, &mut targets, unknown_game)?;
    Ok(lines
        .into_iter()
        .map(|line| Targets {
            status: line.status,
            user_id: line.user_id,
            ..targets
        })
        .collect())
}

fn application_icon(id: u64) -> Option<String> {
    let mut known = APPLICATIONS.lock().unwrap_or_else(|err| err.into_inner());
    let known = known.get_or_insert_default();
    if let Some(icon) = known.get(&id) {
        return icon.clone();
    }
    known.insert(id, None);
    let request = json!({ "method": "GET", "path": format!("/applications/{id}/rpc") });
    std::thread::spawn(move || {
        crate::api::rest::send(&request.to_string(), move |response| {
            let icon = response
                .ok()
                .filter(|response| response.status == 200)
                .and_then(|response| serde_json::from_str::<Value>(&response.text).ok())
                .and_then(|application| application["icon"].as_str().map(str::to_owned));
            if icon.is_none() {
                return;
            }
            if let Some(known) = APPLICATIONS.lock().unwrap_or_else(|err| err.into_inner()).as_mut() {
                known.insert(id, icon);
            }
            #[cfg(any(windows, target_os = "macos"))]
            let _ = crate::plugin_api::notifications::on_app(Gpui::notify_current_view);
        });
    });
    None
}

fn picture(activity: &Value, gifs: bool, lookup: impl Fn(u64) -> Option<String>) -> Option<String> {
    let application = activity["application_id"]
        .as_str()
        .and_then(|id| id.parse::<u64>().ok());
    let xbox = activity["platform"].as_str() == Some("xbox");
    if application.is_none()
        && activity["platform"].as_str().is_none_or(str::is_empty)
        && !activity["id"].as_str().is_some_and(|id| id.starts_with("spotify:"))
    {
        return None;
    }
    if !activity["assets"].is_object() {
        let icon = application.and_then(|id| Some((id, lookup(id)?)));
        return match icon {
            Some((id, icon)) => Some(format!("https://cdn.discordapp.com/app-icons/{id}/{icon}.png")),
            None => xbox.then(|| XBOX.to_owned()),
        };
    }
    let image = ["large_image", "small_image"]
        .iter()
        .find_map(|key| activity["assets"][key].as_str().filter(|image| !image.is_empty()))?;
    if image.starts_with("mp:") {
        let url = format!("https://media.discordapp.net/{}", image.replacen("mp:", "", 1));
        return (gifs || !url.ends_with(".gif")).then_some(url);
    }
    if image.starts_with("spotify:") {
        return Some(format!("https://i.scdn.co/image/{}", image.split(':').nth(1)?));
    }
    Some(format!(
        "https://cdn.discordapp.com/app-assets/{}/{image}.png",
        application?
    ))
}

fn activity_lines(activity: &Value) -> impl Iterator<Item = &str> {
    ["name", "details", "state"]
        .into_iter()
        .filter_map(|key| activity[key].as_str().filter(|line| !line.is_empty()))
}

fn playback_times(activity: &Value) -> Option<(u64, u64)> {
    let times = &activity["timestamps"];
    let start = times["start"].as_u64()?;
    let end = times["end"].as_u64()?;
    (start < end).then_some((start, end))
}

fn playback((start, end): (u64, u64), now: u64) -> (String, f32) {
    let elapsed = now.clamp(start, end) - start;
    let duration = end - start;
    let clock = |ms: u64| format!("{}:{:02}", ms / 60000, ms / 1000 % 60);
    (
        format!("{} / {}", clock(elapsed), clock(duration)),
        elapsed as f32 / duration as f32,
    )
}

fn playback_bar(style: gpui::locate::Style, fraction: f32, alpha: f32) {
    style.width(fraction);
    style.px::<1>(style.layout.size + 8, 3.0);
    style.px::<4>(style.layout.corner_radii, 1.5);
    style.background([0.0, 0.0, 0.6, alpha]);
}

fn icons(
    activities: &[Value],
    gifs: bool,
    special_first: bool,
    lookup: impl Fn(u64) -> Option<String>,
) -> Vec<(Icon, &Value)> {
    let mut icons = Vec::new();
    for activity in activities {
        if let Some(url) = picture(activity, gifs, &lookup).filter(|url| url.len() <= URL_LIMIT) {
            let icon = Icon::Picture(url);
            if !icons.iter().any(|(shown, _)| *shown == icon) {
                icons.push((icon, activity));
            }
        }
    }
    if let Some(index) = activities.iter().position(|a| a["name"].as_str() == Some("Twitch")) {
        let at = if special_first { 0 } else { index.min(icons.len()) };
        icons.insert(at, (Icon::Native(TWITCH.0, TWITCH.1), &activities[index]));
    }
    if icons.is_empty() && activities.iter().any(|a| a["type"].as_u64() != Some(4)) {
        icons.push((Icon::Native(DEFAULT.0, DEFAULT.1), &Value::Null));
    }
    icons
}

fn spotify_title(activities: &[Value]) -> Option<&str> {
    let activity = activities.first()?;
    if activity["type"] != 2
        || (activity["name"] != "Spotify" && activity["id"] != "spotify:1")
        || activities.iter().any(|other| other["type"] == 4)
    {
        return None;
    }
    activity["details"].as_str().filter(|title| !title.trim().is_empty())
}

unsafe fn draw(
    native: &Targets,
    status: *mut Child,
    icons: &[(Icon, &Value)],
    hide_text: bool,
    size: f32,
    title: Option<&str>,
) {
    // SAFETY: the caller checked that `status` holds a child, which the new line takes over.
    unsafe {
        let element: extern "C-unwind" fn() -> usize = transmute(native.element);
        let scale = native.scale();

        let mut list = native.styled(native.line(3.0), |style| style.flex_shrink(0.0));
        for (icon, activity) in icons {
            let item = match icon {
                Icon::Picture(url) => {
                    native.push_picture(native.line(0.0), SharedString::owned(url), size * scale, true)
                }
                Icon::Native(name, color) => {
                    let Some(id) = Gpui::icon_id(name) else {
                        continue;
                    };
                    let size = if *name == DEFAULT.0 { 16.0 } else { size } * scale;
                    native.push_icon(native.line(0.0), id, *color, size)
                }
            };
            let mut text = activity_lines(activity).collect::<Vec<_>>().join("\n");

            if let Icon::Picture(url) = icon {
                if activity["name"] == "Spotify" {
                    text.insert_str(0, "Listening to ");
                }
                tooltip::remember(&mut text, url, activity);
            }
            list = native.push_element(list, rows::with_tooltip(item, &text));
        }

        let mut content = native.push(element(), &*status);
        if let Some(title) = title {
            let original = native.styled(content, |style| style.put(style.layout.display, 3u8));
            content = native.push_element(element(), original);
            content = native.push(content, &Child::text(SharedString::owned(title)));
        }
        let text = native.styled(content, |style| {
            style.px::<1>(style.layout.min_size, 0.0);
            style.put(style.layout.overflow, [2u8; 2]);
            if hide_text {
                style.px::<1>(style.layout.max_size, 0.0);
            }
        });
        let gap = if hide_text || icons.is_empty() { 0.0 } else { 5.0 };
        let line = native.styled(native.line(gap), |style| style.px::<1>(style.layout.min_size, 0.0));
        let line = native.push_element(native.push_element(line, text), list);
        status.write(Child::element(line));
    }
}

pub(super) unsafe fn decorate(props: *mut u8, row: usize) {
    let Some(native) = NATIVE.get().and_then(|rows| rows.get(row)).filter(|_| !props.is_null()) else {
        return;
    };
    let on = |name: &str, default| settings_model::get_or(&format!("plugins.BetterActivities.{name}"), default);
    let show_icons = on("enabled", false) && on("memberList", true);
    let show_song = settings_model::get_or("plugins.ShowSongName.enabled", false);
    if !(show_icons || show_song)
        || !gpui::is_ready()
        || ((!show_icons || on("hideTooltip", true))
            && self::native().is_some_and(|first| first.user_id != native.user_id))
    {
        return;
    }
    // SAFETY: the status option and the user id offsets were read out of the row builders.
    let (status, user) = unsafe {
        (
            props.add(native.status).cast::<Child>(),
            props.add(native.user_id).cast::<u64>().read_unaligned(),
        )
    };
    // SAFETY: as above, the option's tag comes first.
    if unsafe { (*status).0[0] } == NO_CHILD {
        return;
    }
    let activities = state::activities(user);
    let title = show_song.then(|| spotify_title(&activities)).flatten();
    let icons = if show_icons {
        icons(
            &activities,
            on("renderGifs", true),
            on("specialFirst", true),
            application_icon,
        )
    } else {
        Vec::new()
    };
    if icons.is_empty() && title.is_none() {
        return;
    }
    let hide_text = show_icons
        && on("removeGameActivityStatus", false)
        && !activities.iter().any(|a| a["type"].as_u64() == Some(4));
    let size = settings_model::value("plugins.BetterActivities.iconSize")
        .and_then(|size| size.as_f64())
        .unwrap_or(15.0)
        .clamp(1.0, 64.0) as f32;
    // SAFETY: `status` is a live child in the caller's props, which the row builder takes over.
    unsafe { draw(native, status, &icons, hide_text, size, title) };
}

fn activity_id(activity: &Value) -> &str {
    ["id", "application_id", "name"]
        .iter()
        .find_map(|key| activity[key].as_str().filter(|s| !s.is_empty()))
        .unwrap_or_default()
}

fn select_activity(arg: &str) {
    let mut parts = arg.splitn(3, ':');
    let (Some(user), Some(side), Some(id)) = (parts.next().and_then(|s| s.parse().ok()), parts.next(), parts.next())
    else {
        return;
    };
    SELECTED.lock().unwrap_or_else(|err| err.into_inner())[usize::from(side == "true")] = Some((user, id.to_owned()));
    gpui::redraw_workspace();
}

fn pages(activities: &mut Vec<Value>, selected: Option<&str>, native: bool) -> Option<[usize; 3]> {
    activities.retain(|a| a["type"] != 4 && a["name"].as_str().is_some_and(|name| !name.is_empty()));
    if activities.len() < 2 {
        return None;
    }
    if !native {
        activities.remove(0);
    }
    let current = selected
        .and_then(|id| activities.iter().position(|a| activity_id(a) == id))
        .unwrap_or(0);
    let count = activities.len();
    Some([(current + count - 1) % count, current, (current + 1) % count])
}

pub(crate) fn profile(
    g: &Gpui,
    user: u64,
    side: bool,
    original: Option<[u64; 4]>,
    light: impl FnOnce() -> bool,
) -> Option<Div> {
    if !settings_model::get_or("plugins.BetterActivities.enabled", false)
        || !settings_model::get_or("plugins.BetterActivities.userPopout", true)
    {
        return None;
    }
    let mut activities = state::activities(user);
    let list =
        settings_model::value("plugins.BetterActivities.allActivitiesStyle").is_some_and(|style| style == "list");
    let [previous, current, next] = {
        let selected = SELECTED.lock().unwrap_or_else(|err| err.into_inner());
        let id = selected[usize::from(side)]
            .as_ref()
            .filter(|(owner, _)| *owner == user)
            .map(|(_, id)| id.as_str());
        pages(&mut activities, id, original.is_some())?
    };
    let light = light();
    let mut column = g.stack(6.0);
    if let Some(native) = original {
        if list || current == 0 {
            column = g.push_any(column, native);
        } else {
            let hidden = g.style(g.div(), |style| style.put(style.layout.display, 3u8));
            column = g.child(column, g.push_any(hidden, native));
        }
    }
    let gifs = settings_model::get_or("plugins.BetterActivities.renderGifs", true);
    for (index, activity) in activities.iter().enumerate().skip(usize::from(original.is_some())) {
        if !list && index != current {
            continue;
        }
        let mut card = g.style(g.flex(g.div()), |style| {
            style.width(1.0);
            style.put(style.layout.align_items, 4u8);
            style.px::<2>(style.layout.gap, 10.0);
            style.px::<4>(style.layout.padding, 10.0);
            style.px::<4>(style.layout.corner_radii, 8.0);
            style.background([0.0, 0.0, 0.0, if light { 0.06 } else { 0.2 }]);
        });
        if let Some(url) = picture(activity, gifs, application_icon).filter(|url| url.len() <= URL_LIMIT) {
            let image = if gifs && url.ends_with(".gif") {
                g.animated_cover_image(&url, 42.0, 6.0, user.wrapping_add(index as u64))
            } else {
                g.rounded_image_with_radius(&url, 42.0, 6.0)
            };
            card = g.child(card, image);
        }
        let mut lines = g.style(g.stack(2.0), |style| style.px::<1>(style.layout.min_size, 0.0));
        for (i, line) in activity_lines(activity).enumerate() {
            lines = g.child(
                lines,
                g.card_text(line, if i == 0 { 14.0 } else { 12.0 }, i == 0, light),
            );
        }
        if let Some(times) = playback_times(activity) {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            let (clock, fraction) = playback(times, now);
            let track = g.style(g.div(), |style| playback_bar(style, 1.0, 0.3));
            let fill = g.style(g.div(), |style| playback_bar(style, fraction, 1.0));
            lines = g.child(lines, g.child(track, fill));
            lines = g.child(lines, g.card_text(&clock, 12.0, false, light));
        }
        column = g.child(column, g.child(card, lines));
    }
    if !list && activities.len() > 1 {
        let mut controls = g.style(g.flex(g.div()), |style| {
            style.put(style.layout.align_items, 4u8);
            style.put(style.layout.justify_content, 4u8);
            style.px::<2>(style.layout.gap, 8.0);
        });
        for (target, key, label) in [(previous, "activity-prev", "‹"), (next, "activity-next", "›")] {
            let arg = format!("{user}:{side}:{}", activity_id(&activities[target]));
            controls = g.button_for_icon_owned(controls, key, &arg, label, 1, 0, None, select_activity);
            if key == "activity-prev" {
                let count = format!("{} / {}", current + 1, activities.len());
                controls = g.child(
                    controls,
                    g.text(&count, 12.0, 500.0, [0.0, 0.0, if light { 0.1 } else { 1.0 }, 0.85]),
                );
            }
        }
        column = g.child(column, controls);
    }
    Some(column)
}

pub fn native() -> Option<&'static Targets> {
    NATIVE.get()?.first()
}

pub fn install(image: &Image) -> String {
    match locate(image) {
        Ok(targets) => {
            let status = targets[0].status;
            let _ = NATIVE.set(targets);

            if let Err(err) = tooltip::install(image) {
                return format!("BetterActivities: icons on, text tooltips only ({err})");
            }
            format!("BetterActivities: icons on, member status at {status:#x}")
        }
        Err(err) => format!("BetterActivities: {err}"),
    }
}

mod tooltip {
    use std::cell::RefCell;
    use std::ops::ControlFlow;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::api::ARC_TAG;
    use crate::utils::{arguments, hook};

    static BODY: AtomicUsize = AtomicUsize::new(0);

    const MARKER: char = '\u{2063}';

    #[derive(Clone)]
    struct Art {
        url: String,
        times: Option<(u64, u64)>,
    }

    thread_local! {
        static ART: RefCell<HashMap<String, Art>> = RefCell::new(HashMap::new());
    }

    pub(super) fn remember(text: &mut String, url: &str, activity: &Value) {
        if text.is_empty() {
            return;
        }
        if let Some(album) = activity["assets"]["large_text"].as_str()
            && !album.is_empty()
            && !text.lines().any(|line| line == album)
        {
            text.push('\n');
            text.push_str(album);
        }
        if text.len() + MARKER.len_utf8() > 1024 {
            return;
        }
        let times = playback_times(activity);
        ART.with_borrow_mut(|art| {
            if art.get(text.as_str()).is_some_and(|a| a.url == url && a.times == times) {
                return;
            }
            if art.len() >= 256 {
                art.clear();
            }
            art.insert(
                text.clone(),
                Art {
                    url: url.to_owned(),
                    times,
                },
            );
        });
        text.push(MARKER);
    }

    fn details(text: &str, now: u64) -> Option<(String, String, Option<f32>)> {
        let text = text.strip_suffix(MARKER)?;
        let art = ART.with_borrow(|a| a.get(text).cloned())?;
        let mut info = text.to_owned();
        let fraction = art.times.map(|times| {
            let (clock, fraction) = playback(times, now);
            info.push('\n');
            info.push_str(&clock);
            fraction
        });
        Some((art.url, info, fraction))
    }

    extern "C-unwind" fn body(out: *mut Child, id: usize, len: usize, tip: *const u8, flag: u8) -> *mut Child {
        type Body = extern "C-unwind" fn(*mut Child, usize, usize, *const u8, u8) -> *mut Child;
        // SAFETY: locate checks the title argument and the hook publishes the trampoline first.
        let original: Body = unsafe { transmute(BODY.load(Ordering::Acquire)) };
        // SAFETY: the builder borrows this SharedString for the duration of the call.
        let text = unsafe { SharedString::bytes_at(tip, 1024) }
            .ok()
            .and_then(|bytes| std::str::from_utf8(bytes).ok());
        let Some((url, info, fraction)) = text.and_then(|text| {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            details(text, now)
        }) else {
            return original(out, id, len, tip, flag);
        };
        let Some(native) = native().filter(|_| settings_model::get_or("plugins.BetterActivities.enabled", false))
        else {
            return original(out, id, len, tip, flag);
        };
        // SAFETY: the builder writes one owned Leyline child into the caller's result slot.
        unsafe {
            let element: extern "C-unwind" fn() -> usize = transmute(native.element);
            let (title, details) = info.split_once('\n').unwrap_or((&info, ""));
            let card = native.push(element(), &Child::text(SharedString::owned(title)));
            let line = native.push_picture(
                native.line(6.0),
                SharedString::owned(&url),
                56.0 * native.scale(),
                false,
            );
            let text = native.styled(element(), |style| {
                style.px::<1>(style.layout.size, 128.0);
                style.put(style.layout.overflow, [2u8; 2]);
            });
            let mut text = native.push(text, &Child::text(SharedString::owned(details)));
            if let Some(fraction) = fraction {
                let track = native.styled(element(), |style| playback_bar(style, 1.0, 0.3));
                let fill = native.styled(element(), |style| playback_bar(style, fraction, 1.0));
                text = native.push_element(text, native.push_element(track, fill));
            }
            let line = native.push_element(line, text);
            out.write(Child::element(native.push_element(card, line)));
        }
        out
    }

    #[cfg(test)]
    #[test]
    fn only_activity_tooltips_show_the_album_and_clamped_playback_time() {
        let mut text = "Spotify\nSong".to_owned();
        let activity = json!({"assets":{"large_text":"Album"}, "timestamps":{"start":1000,"end":124000}});
        remember(&mut text, "cover", &activity);
        assert_eq!(details("Spotify\nSong\nAlbum", 1000), None);
        for (now, time, progress) in [(0, "0:00", 0.0), (64000, "1:03", 63.0 / 123.0), (130000, "2:03", 1.0)] {
            assert_eq!(
                details(&text, now),
                Some((
                    "cover".to_owned(),
                    format!("Spotify\nSong\nAlbum\n{time} / 2:03"),
                    Some(progress)
                ))
            );
        }
        for end in [0, 1000] {
            assert_eq!(playback_times(&json!({"timestamps":{"start":1000,"end":end}})), None);
        }
        assert_eq!(playback((1000, 2000), 1250), ("0:00 / 0:01".into(), 0.25));
    }

    pub(super) fn locate(image: &Image) -> Result<usize, String> {
        let candidates = image.functions_at_column(b"leyline/src/tooltip.rs", 18);
        let [(target, end)] = candidates[..] else {
            return Err(format!("expected one tooltip text builder, found {}", candidates.len()));
        };
        arguments::forwards(image, target, 5).map_err(|err| err.describe("activity tooltip"))?;
        flow::walk(image, target, end, |insn, state| {
            if let Op::Compare {
                lhs,
                rhs: Operand::Imm(tag),
            } = insn.op
                && tag == i64::from(ARC_TAG)
                && matches!(
                    state.operand(lhs),
                    flow::Value::Loaded {
                        from: flow::Holder::Argument(3),
                        offset: 0,
                        ..
                    }
                )
            {
                return ControlFlow::Break(target);
            }
            ControlFlow::Continue(())
        })
        .ok_or_else(|| "tooltip text argument missing".to_owned())
    }

    pub(super) fn install(image: &Image) -> Result<(), String> {
        let target = locate(image)?;
        // SAFETY: locate checks the five arguments including the output slot.
        unsafe { hook::Hook::install_all(&[(target, body as *const () as usize, &BODY)]) }.map_err(|(_, err)| err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spotify_titles_leave_custom_status_and_other_activities_alone() {
        let song = json!({"type":2,"name":"Spotify","details":"Track","state":"Artist"});
        assert_eq!(spotify_title(std::slice::from_ref(&song)), Some("Track"));
        assert_eq!(song["state"], "Artist");
        assert_eq!(spotify_title(&[song.clone(), json!({"type":4})]), None);
        assert_eq!(spotify_title(&[json!({"type":0}), song]), None);
        assert_eq!(spotify_title(&[json!({"type":2,"name":"Spotify","details":" "})]), None);
    }

    #[test]
    fn locates_the_status_line_and_the_activity_art() {
        use crate::utils::pins::{Address, Offset, Pins, Size};
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let rows = locate(&image).expect(variable);
            let targets = rows[0];
            let mut pins = Pins::open(&image, "better_activities");
            pins.address("tooltip", tooltip::locate(&image).expect(variable));
            if let Some(popout) = rows.iter().find(|row| row.status != targets.status) {
                pins.pin("popout.status_offset", Offset(popout.status));
            }
            pins.pin("status_offset", Offset(targets.status));
            pins.pin("image_size", Size(targets.image_size));
            for (name, address) in [
                ("element", targets.element),
                ("flex", targets.flex),
                ("style", targets.style),
                ("push", targets.push),
                ("push_element", targets.push_element),
                ("push_icon", targets.push_icon),
                ("push_image", targets.push_image),
                ("image", targets.image),
                ("radius", targets.radius),
                ("scale", targets.scale),
                ("scale_key", targets.scale_key),
            ] {
                pins.pin(name, Address(address - image.base));
            }
        }
    }

    fn drawn(activities: Value, gifs: bool, special_first: bool) -> Vec<Icon> {
        icons(activities.as_array().unwrap(), gifs, special_first, |id| {
            (id == 7).then(|| "hash".to_owned())
        })
        .into_iter()
        .map(|(icon, _)| icon)
        .collect()
    }

    #[test]
    fn activity_pages_wrap_and_follow_the_selection_when_the_order_changes() {
        let mut activities = vec![
            json!({ "name": "Game" }),
            json!({ "name": "Spotify", "id": "spotify:1" }),
            json!({ "name": "Stream" }),
        ];
        assert_eq!(pages(&mut activities, None, true), Some([2, 0, 1]));
        assert_eq!(pages(&mut activities, Some("spotify:1"), true), Some([0, 1, 2]));
        activities.swap(1, 2);
        assert_eq!(pages(&mut activities, Some("spotify:1"), true), Some([1, 2, 0]));
        assert_eq!(pages(&mut activities, Some("gone"), true), Some([2, 0, 1]));
    }

    #[test]
    fn extra_cards_skip_custom_status_and_the_game_already_on_the_profile() {
        let mut activities = vec![
            json!({ "type": 4, "name": "Custom Status" }),
            json!({ "name": "Game" }),
            json!({ "name": "Spotify" }),
        ];
        assert_eq!(pages(&mut activities, None, false), Some([0, 0, 0]));
        assert_eq!(activities, [json!({ "name": "Spotify" })]);
        assert_eq!(pages(&mut activities, None, true), None);
    }

    #[test]
    fn shared_art_keeps_the_first_activity_tooltip() {
        let activities = [
            json!({ "application_id": "5", "name": "Game", "details": "Playing", "state": "Lobby" }),
            json!({ "application_id": "5", "name": "Other" }),
        ];
        let shown = icons(&activities, true, true, |_| Some("art".into()));
        assert_eq!(shown.len(), 1);
        assert_eq!(
            activity_lines(shown[0].1).collect::<Vec<_>>(),
            ["Game", "Playing", "Lobby"]
        );
    }

    #[test]
    fn each_activity_shows_its_own_art_once() {
        let game = json!({ "name": "Game", "type": 0, "application_id": "5", "assets": { "large_image": "art", "small_image": "small" } });
        let shown = drawn(
            json!([
                { "name": "Custom Status", "type": 4, "state": "hi" },
                game,
                game,
                { "name": "Spotify", "type": 2, "id": "spotify:1", "assets": { "large_image": "spotify:cover" } },
                { "name": "Proxied", "type": 0, "application_id": "6", "assets": { "small_image": "mp:external/a.gif" } },
                { "name": "Icon", "type": 0, "application_id": "7" },
                { "name": "Xbox game", "type": 0, "platform": "xbox" },
            ]),
            true,
            true,
        );
        let expected = [
            "https://cdn.discordapp.com/app-assets/5/art.png",
            "https://i.scdn.co/image/cover",
            "https://media.discordapp.net/external/a.gif",
            "https://cdn.discordapp.com/app-icons/7/hash.png",
            XBOX,
        ];
        assert_eq!(shown, expected.map(|url| Icon::Picture(url.to_owned())));
    }

    #[test]
    fn activities_without_art_show_the_default_icon_and_a_custom_status_shows_none() {
        let default = [Icon::Native(DEFAULT.0, DEFAULT.1)];
        assert_eq!(drawn(json!([{ "name": "Game", "type": 0 }]), true, true), default);
        let unknown = json!([{ "name": "Game", "type": 0, "application_id": "8" }]);
        assert_eq!(drawn(unknown, true, true), default);
        let gif =
            json!([{ "name": "Game", "type": 0, "application_id": "8", "assets": { "large_image": "mp:a.gif" } }]);
        assert_eq!(drawn(gif, false, true), default);
        assert_eq!(drawn(json!([{ "name": "Custom Status", "type": 4 }]), true, true), []);
        assert_eq!(drawn(json!([]), true, true), []);
    }

    #[test]
    fn twitch_comes_first_only_when_asked() {
        let activities = json!([
            { "name": "Game", "type": 0, "application_id": "5", "assets": { "large_image": "art" } },
            { "name": "Twitch", "type": 1 },
        ]);
        let twitch = Icon::Native(TWITCH.0, TWITCH.1);
        assert_eq!(drawn(activities.clone(), true, true)[0], twitch);
        assert_eq!(drawn(activities, true, false)[1], twitch);
    }
}
