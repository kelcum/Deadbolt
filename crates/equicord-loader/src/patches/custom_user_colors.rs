use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::sync::RwLock;
use std::sync::atomic::{AtomicUsize, Ordering};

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
        flow::walk::<()>(image, start, end, |insn, state| {
            if let Op::Store { src, mem, size, .. } = insn.op {
                if mem.offset == color && size == 4 && state.operand(src) == Value::Constant(1) {
                    style = mem.base;
                } else if mem.offset == color + 4
                    && size == 16
                    && style.is_some()
                    && style == mem.base
                    && matches!(
                        state.operand(src),
                        Value::Loaded {
                            from: Holder::Argument(1),
                            offset: 0,
                            size: 16
                        }
                    )
                {
                    sites.push((site, setter));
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
    None
}

extern "C-unwind" fn set_color(node: usize, color: *const [f32; 4]) -> usize {
    let (channel, message) = RENDERING_ROW.get();
    let custom = if channel != 0
        && message != 0
        && (!COLORS.read().unwrap_or_else(|err| err.into_inner()).is_empty()
            || !EDIT_COLORS.read().unwrap_or_else(|err| err.into_inner()).is_empty())
        && let Some(author) = state::message_author(&channel.to_string(), &message.to_string())
    {
        let in_guild = state::channel_guild_id(channel).is_some();
        // SAFETY: Phoenix passes a borrowed HSLA color pointer to the author color setter.
        let saturation = if color.is_null() { 0.0 } else { unsafe { (*color)[1] } };
        resolve_color(&author, in_guild, saturation)
    } else {
        None
    };
    // SAFETY: the verified setter copies one borrowed HSLA before returning the node.
    let original: extern "C-unwind" fn(usize, *const [f32; 4]) -> usize =
        unsafe { std::mem::transmute(SET_COLOR.load(Ordering::Acquire)) };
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
