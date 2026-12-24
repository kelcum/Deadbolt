use std::ffi::c_void;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use iced_x86::Mnemonic;
use serde_json::Value;

use super::locate::{read_u32, x86_code, x86_entry};
use super::{always_expand_profiles, open_channel};
use crate::api::{settings_model, state};
use crate::components::gpui::Gpui;
use crate::plugin_api::{extensions, notifications};
use crate::plugins::natives;
use crate::utils::arm64::{self, Ins};
use crate::utils::flow::{self, Holder};
use crate::utils::hook::Hook;
use crate::utils::image::{Image, Survivors, choose};
use crate::utils::ops::{Insn, Op, Operand};

const VIEW: &str = "discord_desktop_user_panel_view::view::UserPanelView";
const ABOVE: u8 = 2;
const MOST_ACTIONS: usize = 32;

static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static TARGETS: OnceLock<Targets> = OnceLock::new();
static PANEL: Mutex<Option<[u64; 4]>> = Mutex::new(None);

#[derive(Debug, Clone, Copy)]
struct Targets {
    handler: usize,
    toggle: Toggle,
    popout: usize,
    user: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Toggle {
    tag: u32,
    mask: u32,
}

#[repr(C, align(8))]
struct Action {
    tag: u32,
    trigger: [f32; 4],
    rest: [u32; 11],
}

type Handler = extern "C-unwind" fn(*mut c_void, *const Action, *mut c_void, *const [u64; 5]);

fn subtracted(image: &Image, at: usize, len: usize) -> Option<u32> {
    if image.arm64 {
        return match arm64::decode(read_u32(image, at)?, at) {
            Ins::Add { imm, .. } if imm < 0 => u32::try_from(-imm).ok(),
            _ => None,
        };
    }
    x86_code(image, at, at + len)
        .first()
        .filter(|insn| insn.mnemonic() == Mnemonic::Sub)
        .map(|insn| insn.immediate(1) as u32)
}

// The arm that toggles the popout is the one that copies the trigger's bounds out of the action.
fn locate_toggle(image: &Image, start: usize, end: usize) -> Result<Toggle, String> {
    let mut code: Vec<(Insn, bool)> = Vec::new();
    let mut arms: Option<Vec<usize>> = None;
    let mut entry = None;
    let _: Option<()> = flow::walk(image, start, end, |insn, state| {
        let action = matches!(insn.op, Op::Load { mem, .. }
            if mem.base.is_some_and(|base| state.value(base) == flow::Value::Argument(1)));
        code.push((*insn, action));
        match insn.op {
            Op::LoadIndexed {
                base: Some(base),
                index,
                shift,
                size,
                signed,
                ..
            } if state.value(index)
                == (flow::Value::Loaded {
                    from: Holder::Argument(1),
                    offset: 0,
                    size: 1,
                }) =>
            {
                entry = match state.value(base) {
                    flow::Value::Address(table) => Some((table, shift, size, signed)),
                    _ => None,
                };
            }
            Op::Index {
                base: Some(base),
                index,
                shift,
                ..
            } if arms.is_none() => {
                if let Some((table, scale, size, signed)) = entry.take() {
                    let from = [base, index].into_iter().find_map(|reg| match state.value(reg) {
                        flow::Value::Address(from) => Some(from),
                        _ => None,
                    });
                    arms = from.map(|from| {
                        (0..MOST_ACTIONS)
                            .map_while(|tag| image.read_uint(table + (tag << scale), size as usize))
                            .map(|entry| if signed { entry as u32 as i32 as usize } else { entry })
                            .map(|entry| from.wrapping_add(entry << shift))
                            .collect()
                    });
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    });
    let reads = |(insn, action): &(Insn, bool), offset: i64, bytes: u8| {
        *action && matches!(insn.op, Op::Load { mem, size, .. } if mem.offset == offset && size == bytes)
    };
    if let Some(arms) = arms {
        return choose(
            code.windows(5).filter(|window| reads(&window[4], 4, 16)),
            Survivors::Agree,
            |window| match (window[0].0.op, window[2].0.op) {
                (
                    Op::Compare {
                        rhs: Operand::Imm(first),
                        ..
                    },
                    Op::Compare {
                        rhs: Operand::Imm(second),
                        ..
                    },
                ) => (0..arms.len())
                    .filter(|&tag| ![first, second].contains(&(tag as i64)))
                    .find(|&tag| arms.get(first as usize) == arms.get(tag))
                    .map(|tag| Toggle {
                        tag: tag as u32,
                        mask: 0xff,
                    })
                    .ok_or_else(|| "no other action shares the arm".to_owned()),
                _ => Err("not the shared switch arm".to_owned()),
            },
        )
        .named("AccountPanelServerProfile: popout toggle");
    }
    let base = choose(
        code.windows(3).filter(|window| reads(&window[0], 0, 4)),
        Survivors::Agree,
        |window| {
            window[1..]
                .iter()
                .find_map(|(insn, _)| subtracted(image, insn.at, insn.len))
                .ok_or_else(|| "the tag is not rebased".to_owned())
        },
    )
    .named("AccountPanelServerProfile: action tag")?;
    let index = choose(
        code.windows(3).filter(|window| reads(&window[2], 4, 16)),
        Survivors::Agree,
        |window| match (window[0].0.op, window[1].0.op) {
            (
                Op::Compare {
                    rhs: Operand::Imm(index),
                    ..
                },
                Op::Branch(_),
            ) => u32::try_from(index).map_err(|err| err.to_string()),
            _ => Err("not a switch arm".to_owned()),
        },
    )
    .named("AccountPanelServerProfile: popout toggle")?;
    Ok(Toggle {
        tag: base + index,
        mask: u32::MAX,
    })
}

fn locate(image: &Image) -> Result<Targets, String> {
    let handlers = image.functions_at_column(b"discord-desktop-user-panel-view/src/view.rs", 17);
    let [(handler, end)] = handlers[..] else {
        return Err(format!(
            "AccountPanelServerProfile: account panel handler not unique ({} matches)",
            handlers.len()
        ));
    };
    let always_expand_profiles::Targets { popout, user, .. } = always_expand_profiles::targets(image)?;
    Ok(Targets {
        handler: x86_entry(image, handler, 4)?,
        toggle: locate_toggle(image, handler, end)?,
        popout,
        user,
    })
}

fn open_server_profile(app: *mut c_void, window: *mut c_void, guild: u64, bounds: [f32; 4]) -> bool {
    let (Some(targets), Some(user)) = (TARGETS.get(), Gpui::current_user(app)) else {
        return false;
    };
    let mut request = [0u64; 0x120 / 8];
    request[0] = 1;
    request[1] = guild;
    request[0x40 / 8] = u64::MAX;
    request[0x48 / 8] = u64::from(bounds[0].to_bits()) | u64::from(bounds[1].to_bits()) << 32;
    request[0x50 / 8] = u64::from(ABOVE);
    request[0x108 / 8] = 8;
    request[targets.user / 8] = user;
    // SAFETY: Phoenix's own opener for a user's profile popout, it takes the request by value behind a pointer.
    let popout: extern "C-unwind" fn(*mut c_void, *mut u64, *mut c_void, *mut c_void) =
        unsafe { std::mem::transmute(targets.popout) };
    open_channel::update_workspace(app, |workspace, cx| popout(workspace, request.as_mut_ptr(), window, cx));
    true
}

extern "C-unwind" fn handler_detour(
    view: *mut c_void,
    action: *const Action,
    window: *mut c_void,
    cx: *const [u64; 5],
) {
    // SAFETY: Phoenix passes the action by reference and its Context, the app and then the WeakEntity.
    let (tag, bounds, [app, handle @ ..]) = unsafe { ((*action).tag, (*action).trigger, cx.read()) };
    *PANEL.lock().unwrap_or_else(|err| err.into_inner()) = Some(handle);
    if TARGETS
        .get()
        .is_some_and(|targets| targets.toggle.tag == tag & targets.toggle.mask)
        && settings_model::get_or("plugins.AccountPanelServerProfile.enabled", false)
        && settings_model::get_or("plugins.AccountPanelServerProfile.prioritizeServerProfile", false)
        && let Some(guild) = state::channel_guild_id(extensions::live_context().channel_id)
        && open_server_profile(app as *mut c_void, window, guild, bounds)
    {
        return;
    }
    // SAFETY: set before the entry is patched.
    let original: Handler = unsafe { std::mem::transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    original(view, action, window, cx);
}

fn open_alternate(app: *mut c_void, guild: Option<u64>, trigger: [f32; 4]) {
    let window = Gpui::main_window() as *mut c_void;
    if window.is_null() {
        return crate::log("AccountPanelServerProfile: Phoenix has no main window yet");
    }
    if let Some(guild) = guild {
        open_server_profile(app, window, guild, trigger);
        return;
    }
    if settings_model::get_or("plugins.AlwaysExpandProfiles.enabled", false)
        && let Some(user) = Gpui::current_user(app)
    {
        open_channel::update_workspace(app, |workspace, cx| {
            always_expand_profiles::open_profile(workspace, user, [0; 2], window, cx);
        });
        return;
    }
    let Some(targets) = TARGETS.get() else { return };
    let Some(handle) = *PANEL.lock().unwrap_or_else(|err| err.into_inner()) else {
        return crate::log("AccountPanelServerProfile: Phoenix has not shown the account panel yet");
    };
    let action = Action {
        tag: targets.toggle.tag,
        trigger,
        rest: [0; 11],
    };
    // SAFETY: set before the entry is patched.
    let original: Handler = unsafe { std::mem::transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    open_channel::update(app, handle, VIEW, |view, cx| original(view, &action, window, cx.cast()));
}

pub fn install(image: &Image) -> String {
    let targets = match locate(image) {
        Ok(targets) => targets,
        Err(err) => return err,
    };
    if open_channel::update_entity().is_none() {
        return "AccountPanelServerProfile: the workspace is not located".to_owned();
    }
    let _ = TARGETS.set(targets);
    // SAFETY: the handler takes the four arguments the detour forwards and returns nothing.
    match unsafe { Hook::install(targets.handler, handler_detour as *const () as usize, &TRAMPOLINE) } {
        Ok(_) => {
            natives::register("openAccountPanelProfile", |args| {
                let guild = match &args[0] {
                    Value::Null => None,
                    value => Some(
                        value
                            .as_str()
                            .and_then(|id| id.parse().ok())
                            .filter(|&id| extensions::is_snowflake(id))
                            .ok_or("openAccountPanelProfile: argument 1 is not a Discord id")?,
                    ),
                };
                let mut trigger = [0.0; 4];
                for (side, name) in trigger.iter_mut().zip(["x", "y", "width", "height"]) {
                    *side = args[1][name]
                        .as_f64()
                        .ok_or("openAccountPanelProfile: argument 2 is not a rectangle")?
                        as f32;
                }
                Ok(Value::Bool(notifications::run_on_app(move |app| {
                    open_alternate(app, guild, trigger)
                })))
            });
            format!(
                "AccountPanelServerProfile: hooked the account panel at {:#x}",
                targets.handler - image.base
            )
        }
        Err(err) => format!("AccountPanelServerProfile: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::pins::{Count, Pins};

    #[test]
    fn locates_the_account_panel_handler() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let targets = super::locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "account_panel_server_profile");
            pins.address("handler", targets.handler);
            pins.pin("toggle_tag", Some(Count(targets.toggle.tag as usize)));
        }
    }
}
