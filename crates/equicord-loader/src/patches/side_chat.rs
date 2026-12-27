use std::ffi::c_void;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};

use iced_x86::{Mnemonic, OpKind, Register};
use serde_json::Value;

use super::locate::{functions_referencing, x86_code, x86_entry};
use crate::components::gpui::Gpui;
use crate::plugin_api::{extensions, notifications};
use crate::plugins::natives;
use crate::utils::flow;
use crate::utils::image::{Image, Survivors, choose};
use crate::utils::ops::{Op, Target};

const THREAD_PANE: &[u8] = b"chat/thread_pane.rs";

static OPEN: AtomicUsize = AtomicUsize::new(0);

fn at_column(image: &Image, column: u32, name: &str) -> Result<(usize, usize), String> {
    let [bounds] = image.functions_at_column(THREAD_PANE, column)[..] else {
        return Err(format!("{name} is not unique"));
    };
    Ok(bounds)
}

fn shows_a_chat(image: &Image, opener: (usize, usize)) -> Result<(), String> {
    let (pane, _) = at_column(image, 19, "the side pane")?;
    if !functions_referencing(image, b"discord_desktop_chat::chat::pane::ChatPaneView").contains(&pane) {
        return Err("the side pane holds no chat".to_owned());
    }
    let mut calls = 0;
    let forwarded = flow::walk(image, opener.0, opener.1, |ins, state| {
        if ins.op == Op::Call(Target::Direct(pane)) {
            calls += 1;
            if state.argument(0) != flow::Value::Argument(0)
                || state.argument(1) != flow::Value::Argument(1)
                || state.argument(3) != flow::Value::Argument(4)
                || state.argument(4) != flow::Value::Argument(5)
            {
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    })
    .is_none();
    (calls == 1 && forwarded)
        .then_some(())
        .ok_or_else(|| "the side pane is not opened with the channel, window and context".to_owned())
}

fn focuses(image: &Image, wrapper: (usize, usize)) -> bool {
    let writes: Vec<_> = x86_code(image, wrapper.0, wrapper.1)
        .into_iter()
        .filter(|ins| {
            ins.op0_kind() == OpKind::Register
                && ins.op0_register().full_register() == Register::R8
                && ins.mnemonic() != Mnemonic::Cmp
        })
        .collect();
    matches!(&writes[..], [write] if write.mnemonic() == Mnemonic::Mov
        && write.op0_register() == Register::R8L
        && write.op1_kind() == OpKind::Immediate8
        && write.immediate8() == 1)
}

fn locate(image: &Image) -> Result<usize, String> {
    let opener = at_column(image, 37, "the side pane opener")?;
    x86_entry(image, opener.0, 6)?;
    shows_a_chat(image, opener)?;
    let wrappers = image.callers(opener.0).into_iter().filter_map(|site| image.function_bounds(site));
    let open = choose(wrappers, Survivors::One, |wrapper| {
        let mut calls = 0;
        let forwards = flow::walk(image, wrapper.0, wrapper.1, |ins, state| match ins.op {
            Op::Call(target) => {
                calls += 1;
                if target == Target::Direct(opener.0)
                    && state.argument(0) == flow::Value::Argument(0)
                    && state.argument(1) == flow::Value::Argument(1)
                    && state.argument(3) == flow::Value::Constant(0)
                    && state.argument(4) == flow::Value::Argument(2)
                    && state.argument(5) == flow::Value::Argument(3)
                {
                    ControlFlow::Continue(())
                } else {
                    ControlFlow::Break(())
                }
            }
            _ => ControlFlow::Continue(()),
        })
        .is_none();
        (calls == 1
            && forwards
            && focuses(image, wrapper)
            && image.callers(wrapper.0).is_empty()
            && image.pointer_refs(wrapper.0).len() == 1)
            .then_some(wrapper.0)
            .ok_or_else(|| format!("{:#x} is not the pane hook", wrapper.0 - image.base))
    })
    .named("side pane hook")?;
    x86_entry(image, open, 4)
}

fn open(app: *mut c_void, channel: u64) {
    let window = Gpui::main_window() as *mut c_void;
    if window.is_null() {
        return;
    }
    super::open_channel::update_workspace(app, |workspace, cx| {
        // SAFETY: locate checked that Phoenix's side pane hook takes the workspace, channel, window and context.
        let open: extern "C-unwind" fn(*mut c_void, u64, *mut c_void, *mut c_void) =
            unsafe { std::mem::transmute(OPEN.load(Ordering::Acquire)) };
        open(workspace, channel, window, cx);
    });
}

pub fn install(image: &Image) -> String {
    let target = match locate(image) {
        Ok(target) => target,
        Err(error) => return format!("side_chat: {error}"),
    };
    OPEN.store(target, Ordering::Release);
    natives::register("openSideChat", |args| {
        let channel = args[0]
            .as_str()
            .and_then(|id| id.parse().ok())
            .filter(|&id| extensions::is_snowflake(id))
            .ok_or("openSideChat: argument 1 is not a Discord id")?;
        Ok(Value::Bool(notifications::run_on_app(move |app| open(app, channel))))
    });
    format!("side_chat: side pane hook at {:#x}", target - image.base)
}

#[test]
fn locates_the_side_pane_hook() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let target = locate(&image).unwrap_or_else(|error| panic!("{error}"));
    println!("{:#x}", target - image.base);
}
