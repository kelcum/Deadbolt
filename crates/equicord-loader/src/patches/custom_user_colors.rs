use std::collections::BTreeMap;
use std::hash::Hasher;
use std::ops::ControlFlow;
use std::sync::RwLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use twox_hash::XxHash64;

use crate::api::state;
use crate::components::{gpui, plugin_modal};
use crate::plugin_api::message_decorations::RENDERING_ROW;
use crate::plugins::natives;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Callees, Image, Slots};
use crate::utils::ops::{Op, Target};

static SET_COLOR: AtomicUsize = AtomicUsize::new(0);
static COLORS: RwLock<BTreeMap<String, [f32; 4]>> = RwLock::new(BTreeMap::new());
static EDIT_COLORS: RwLock<BTreeMap<String, EditUserColor>> = RwLock::new(BTreeMap::new());
static IRC: RwLock<Option<IrcColors>> = RwLock::new(None);
static CONTRAST: RwLock<Option<(f32, [f32; 3])>> = RwLock::new(None);

fn luminance(rgb: [f32; 3]) -> f32 {
    let [r, g, b] = rgb.map(|v| {
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn contrast(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn readable([h, s, l, a]: [f32; 4], min: f32, background: [f32; 3]) -> Option<[f32; 4]> {
    let spread = s * l.min(1.0 - l);
    let rgb = [0.0, 8.0, 4.0].map(|n: f32| {
        let k = (n + h * 12.0) % 12.0;
        l - spread * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    });
    if contrast(rgb, background) >= min {
        return None;
    }
    let target = if luminance(background) > 0.5 { 0.0 } else { 1.0 };
    let mixed = (1..=20)
        .map(|step| rgb.map(|v| ((v + (target - v) * step as f32 * 0.05) * 255.0).round() / 255.0))
        .find(|&mixed| contrast(mixed, background) >= min)
        .unwrap_or([target; 3]);
    let [r, g, b] = mixed.map(|v| (v * 255.0).round() as u8);
    let [h, s, l, _] = plugin_modal::hex_to_hsla(&format!("#{r:02x}{g:02x}{b:02x}"))?;
    Some([h, s, l, a])
}

struct IrcColors {
    seed: String,
    saturation: f32,
    lightness: f32,
    dms_only: bool,
    keep_roles: bool,
    members: bool,
    me: String,
}

impl IrcColors {
    fn color(&self, author: &str, in_guild: bool, original_saturation: f32) -> Option<[f32; 4]> {
        if author.is_empty() || in_guild && (self.dms_only || self.keep_roles && original_saturation > 0.03) {
            return None;
        }
        if !in_guild && !self.me.is_empty() && author != self.me {
            let mine = XxHash64::oneshot(0, self.me.as_bytes()) % 360;
            let other = XxHash64::oneshot(0, author.as_bytes()) % 360;
            let difference = mine.abs_diff(other);
            if difference.min(360 - difference) < 70 {
                return Some([((other + 180) % 360) as f32 / 360.0, 1.0, self.lightness, 1.0]);
            }
        }
        let mut hash = XxHash64::with_seed(0);
        hash.write(author.as_bytes());
        hash.write(self.seed.as_bytes());
        Some([
            (hash.finish() % 360) as f32 / 360.0,
            self.saturation,
            self.lightness,
            1.0,
        ])
    }
}

#[derive(Clone, Copy)]
struct EditUserColor {
    color: [f32; 4],
    override_role_color: bool,
}

fn locate(image: &Image) -> Result<(usize, usize), String> {
    let mut names = Vec::new();
    for header in super::locate::functions_referencing(image, b"message-time-text") {
        let (start, end) = image.function_bounds(header).ok_or("missing message header bounds")?;
        flow::walk::<()>(image, start, end, |insn, state| {
            if let Op::Call(target) = insn.op
                && [0, 2, 3, 4]
                    .into_iter()
                    .enumerate()
                    .all(|(i, arg)| state.argument(i) == Value::Argument(arg))
            {
                let callee = match target {
                    Target::Direct(at) => Some(at),
                    Target::Slot(slot) => image.slot(slot, Slots::InImage),
                    _ => None,
                };
                if let Some(at) = callee {
                    names.push((header, at));
                }
            }
            ControlFlow::Continue(())
        });
    }
    let &[(cozy, name), (compact, other)] = names.as_slice() else {
        return Err(format!("expected two author name calls, found {}", names.len()));
    };
    if cozy == compact || name != other {
        return Err("message headers do not share the author name builder".into());
    }
    let color = gpui::locate::Layout::resolve(image)?.text_color as i64;
    let mut sites = Vec::new();
    for (site, setter) in image.branches_of(name, Callees::DIRECT_AND_SLOT_CALLS) {
        let Some((start, end)) = image
            .function_bounds(setter)
            .filter(|&(start, end)| start == setter && end - start <= 256)
        else {
            continue;
        };
        let mut style = None;
        let mut halves = [false; 2];
        flow::walk::<()>(image, start, end, |insn, state| {
            if let Op::Store { src, mem, size, .. } = insn.op {
                if mem.offset == color && size == 4 && state.operand(src) == Value::Constant(1) {
                    style = mem.base;
                    halves = [false; 2];
                } else if style.is_some()
                    && style == mem.base
                    && let Value::Loaded {
                        from: Holder::Argument(1),
                        offset,
                        size: read,
                    } = state.operand(src)
                    && size == read
                    && mem.offset == color + 4 + offset
                {
                    match (offset, size) {
                        (0, 16) => halves = [true; 2],
                        (0, 8) => halves[0] = true,
                        (8, 8) => halves[1] = true,
                        _ => {}
                    }
                    if halves == [true; 2] {
                        sites.push((site, setter));
                        return ControlFlow::Break(());
                    }
                }
            }
            ControlFlow::Continue(())
        });
    }
    let &[target] = sites.as_slice() else {
        return Err(format!("expected one author color setter, found {}", sites.len()));
    };
    arguments::forwards(image, target.1, 2).map_err(|err| err.describe("author color setter"))?;
    Ok(target)
}

pub(crate) fn member_color(user: u64, plain: bool) -> Option<[f32; 4]> {
    if user == 0 {
        return None;
    }
    if IRC
        .read()
        .unwrap_or_else(|err| err.into_inner())
        .as_ref()
        .is_some_and(|palette| palette.members && !palette.dms_only && (!palette.keep_roles || plain))
    {
        return resolve_color(&user.to_string(), true, 0.0);
    }
    let colors = COLORS.read().unwrap_or_else(|err| err.into_inner());
    if colors.is_empty() {
        return None;
    }
    let color = colors.get(&user.to_string()).copied()?;
    crate::api::settings_model::get_or("plugins.CustomUserColors.colorInServers", true).then_some(color)
}

fn resolve_color(author: &str, in_guild: bool, original_saturation: f32) -> Option<[f32; 4]> {
    if let Some(value) = COLORS
        .read()
        .unwrap_or_else(|err| err.into_inner())
        .get(author)
        .copied()
        && (!in_guild || crate::api::settings_model::get_or("plugins.CustomUserColors.colorInServers", true))
    {
        return Some(value);
    }
    if crate::api::settings_model::get_or("plugins.EditUsers.enabled", false)
        && let Some(entry) = EDIT_COLORS
            .read()
            .unwrap_or_else(|err| err.into_inner())
            .get(author)
            .copied()
        && (entry.override_role_color || !in_guild || original_saturation <= 0.03)
    {
        return Some(entry.color);
    }
    IRC.read()
        .unwrap_or_else(|err| err.into_inner())
        .as_ref()?
        .color(author, in_guild, original_saturation)
}

extern "C-unwind" fn set_color(node: usize, color: *const [f32; 4]) -> usize {
    let (channel, message) = RENDERING_ROW.get();
    let custom = if channel != 0
        && message != 0
        && (!COLORS.read().unwrap_or_else(|err| err.into_inner()).is_empty()
            || !EDIT_COLORS.read().unwrap_or_else(|err| err.into_inner()).is_empty()
            || IRC.read().unwrap_or_else(|err| err.into_inner()).is_some())
        && let Some(author) = state::message_author(&channel.to_string(), &message.to_string())
    {
        let in_guild = state::channel_guild_id(channel).is_some();
        // SAFETY: Phoenix passes a borrowed HSLA color pointer to the author color setter.
        let saturation = if color.is_null() { 0.0 } else { unsafe { (*color)[1] } };
        if channel == 1337 && author == "313337" {
            None
        } else {
            resolve_color(&author, in_guild, saturation)
        }
    } else {
        None
    };
    // SAFETY: the verified setter copies one borrowed HSLA before returning the node.
    let original: extern "C-unwind" fn(usize, *const [f32; 4]) -> usize =
        unsafe { std::mem::transmute(SET_COLOR.load(Ordering::Acquire)) };
    let custom = custom.or_else(|| {
        let (min, background) = (*CONTRAST.read().unwrap_or_else(|err| err.into_inner()))?;
        let color = (!color.is_null()).then(|| unsafe { *color })?;
        readable(color, min, background)
    });
    original(node, custom.as_ref().map_or(color, std::ptr::from_ref))
}

pub fn install(image: &Image) -> String {
    let (site, setter) = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("CustomUserColors: {err}"),
    };
    if let Err(err) = replace_direct_call(image, site, setter, set_color as *const () as usize, || {
        SET_COLOR.store(setter, Ordering::Release);
        Ok(())
    }) {
        return format!("CustomUserColors: {err}");
    }
    natives::register("setNameContrast", |args| {
        let config = args[0].as_object().and_then(|config| {
            let min = config.get("min")?.as_f64()?.clamp(1.0, 21.0) as f32;
            let hex = config.get("background")?.as_str()?;
            let value = u32::from_str_radix(hex.strip_prefix('#')?, 16).ok()?;
            let [_, r, g, b] = value.to_be_bytes().map(|v| f32::from(v) / 255.0);
            Some((min, [r, g, b]))
        });
        *CONTRAST.write().unwrap_or_else(|err| err.into_inner()) = config;
        gpui::redraw_workspace();
        Ok(serde_json::Value::Bool(true))
    });
    natives::register("setIrcColors", |args| {
        let config = args[0].as_object().map(|config| {
            let percent = |key: &str, default| {
                config
                    .get(key)
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(default)
                    .clamp(0.0, 100.0) as f32
                    / 100.0
            };
            IrcColors {
                seed: config
                    .get("seed")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                saturation: percent("saturation", 100.0),
                lightness: percent("lightness", 70.0),
                dms_only: config.get("dmsOnly").is_some_and(|v| v == true),
                keep_roles: config.get("keepRoles").is_some_and(|v| v == true),
                members: config.get("members").is_some_and(|v| v == true),
                me: config
                    .get("me")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
            }
        });
        *IRC.write().unwrap_or_else(|err| err.into_inner()) = config;
        gpui::redraw_workspace();
        Ok(serde_json::Value::Bool(true))
    });
    natives::register("setCustomUserColors", |args| {
        let colors = args[0].as_object().ok_or("setCustomUserColors expects an object")?;
        let colors = colors
            .iter()
            .filter_map(|(user, value)| {
                let hex = value.as_str().filter(|s| s.len() == 6)?;
                Some((user.clone(), plugin_modal::hex_to_hsla(&format!("#{hex}"))?))
            })
            .collect();
        *COLORS.write().unwrap_or_else(|err| err.into_inner()) = colors;
        gpui::redraw_workspace();
        Ok(serde_json::Value::Bool(true))
    });
    natives::register("setEditUserColors", |args| {
        let entries = if args[0].is_null() {
            BTreeMap::new()
        } else {
            let map = args[0]
                .as_object()
                .ok_or("setEditUserColors expects an object or null")?;
            map.iter()
                .filter_map(|(user, value)| {
                    let obj = value.as_object()?;
                    let hex = obj.get("color")?.as_str().filter(|s| s.len() == 6)?;
                    let color = plugin_modal::hex_to_hsla(&format!("#{hex}"))?;
                    let override_role_color = obj
                        .get("overrideRoleColor")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false);
                    Some((
                        user.clone(),
                        EditUserColor {
                            color,
                            override_role_color,
                        },
                    ))
                })
                .collect()
        };
        *EDIT_COLORS.write().unwrap_or_else(|err| err.into_inner()) = entries;
        gpui::redraw_workspace();
        Ok(serde_json::Value::Bool(true))
    });
    format!(
        "CustomUserColors: hooked message author color at {:#x}",
        site - image.base
    )
}

#[test]
fn irc_hues_match_seeded_names_and_keep_dm_participants_apart() {
    let mut palette = IrcColors {
        seed: "blue".into(),
        saturation: 0.6,
        lightness: 0.7,
        dms_only: false,
        keep_roles: true,
        members: true,
        me: "100".into(),
    };
    assert_eq!(palette.color("100", false, 0.0), Some([68.0 / 360.0, 0.6, 0.7, 1.0]));
    assert_eq!(palette.color("200", false, 0.0), Some([120.0 / 360.0, 1.0, 0.7, 1.0]));
    assert_eq!(palette.color("300", false, 0.0), Some([201.0 / 360.0, 1.0, 0.7, 1.0]));
    assert_eq!(palette.color("848339671629299742", true, 0.8), None);
    assert_eq!(
        palette.color("848339671629299742", true, 0.0),
        Some([4.0 / 360.0, 0.6, 0.7, 1.0])
    );
    palette.seed.clear();
    palette.keep_roles = false;
    assert_eq!(
        palette.color("848339671629299742", true, 0.8),
        Some([101.0 / 360.0, 0.6, 0.7, 1.0])
    );
    palette.dms_only = true;
    assert_eq!(palette.color("100", true, 0.0), None);
}

#[test]
fn edit_user_color_respects_override_role_color_and_does_not_overwrite_custom_user_colors() {
    let _lock = crate::api::settings_model::tests::LOCK
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let edit_red = plugin_modal::hex_to_hsla("#ff0000").unwrap();
    let cuc_blue = plugin_modal::hex_to_hsla("#0000ff").unwrap();

    crate::api::settings_model::set("plugins.EditUsers.enabled", true);
    crate::api::settings_model::set("plugins.CustomUserColors.colorInServers", true);

    COLORS.write().unwrap_or_else(|e| e.into_inner()).clear();
    EDIT_COLORS.write().unwrap_or_else(|e| e.into_inner()).insert(
        "848339671629299742".into(),
        EditUserColor {
            color: edit_red,
            override_role_color: false,
        },
    );

    assert_eq!(resolve_color("848339671629299742", false, 0.8), Some(edit_red));
    assert_eq!(resolve_color("848339671629299742", true, 0.0), Some(edit_red));
    assert_eq!(resolve_color("848339671629299742", true, 0.75), None);

    EDIT_COLORS.write().unwrap_or_else(|e| e.into_inner()).insert(
        "848339671629299742".into(),
        EditUserColor {
            color: edit_red,
            override_role_color: true,
        },
    );
    assert_eq!(resolve_color("848339671629299742", true, 0.75), Some(edit_red));

    COLORS
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .insert("848339671629299742".into(), cuc_blue);
    assert_eq!(resolve_color("848339671629299742", true, 0.75), Some(cuc_blue));
    *IRC.write().unwrap() = Some(IrcColors {
        seed: String::new(),
        saturation: 1.0,
        lightness: 0.7,
        dms_only: false,
        keep_roles: false,
        members: true,
        me: String::new(),
    });
    assert_eq!(member_color(848339671629299742, false), Some(cuc_blue));
    assert_eq!(member_color(100, false), Some([350.0 / 360.0, 1.0, 0.7, 1.0]));
    IRC.write().unwrap().as_mut().unwrap().keep_roles = true;
    assert_eq!(member_color(100, false), None);
    assert_eq!(member_color(100, true), Some([350.0 / 360.0, 1.0, 0.7, 1.0]));
    assert_eq!(member_color(848339671629299742, false), Some(cuc_blue));
    IRC.write().unwrap().as_mut().unwrap().members = false;
    assert_eq!(member_color(100, true), None);
    assert_eq!(member_color(848339671629299742, false), Some(cuc_blue));
    *IRC.write().unwrap() = None;
    assert_eq!(member_color(848339671629299742, false), Some(cuc_blue));
    crate::api::settings_model::set("plugins.CustomUserColors.colorInServers", false);
    assert_eq!(member_color(848339671629299742, false), None);
    crate::api::settings_model::set("plugins.CustomUserColors.colorInServers", true);

    COLORS.write().unwrap_or_else(|e| e.into_inner()).clear();
    EDIT_COLORS.write().unwrap_or_else(|e| e.into_inner()).clear();
    crate::api::settings_model::set("plugins.EditUsers.enabled", false);
}

#[test]
fn locates_the_message_author_color() {
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
        let Some((_memory, image)) = load(variable) else {
            continue;
        };
        let (site, setter) = locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
        let mut pins = Pins::open(&image, "custom_user_colors");
        pins.address("site", site);
        pins.address("setter", setter);
    }
}
