use std::ffi::c_void;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};

use iced_x86::{FlowControl, Mnemonic, OpKind, Register};
use serde_json::Value;

use super::locate::{functions_referencing, pe_guard_dispatch_slot, x86_code};
use crate::plugin_api::{extensions, notifications};
use crate::plugins::natives;
use crate::utils::flow;
use crate::utils::image::{Image, Slots, Survivors, choose};
use crate::utils::ops::{Op, Target};

const WORKSPACE: &[u8] = b"discord_desktop_workspace::workspace::Workspace";

static SET_CHAT_OPEN: AtomicUsize = AtomicUsize::new(0);

fn closure_body(image: &Image, table: usize) -> Option<usize> {
    (image.read_uint(table + 16, 8)? == 8 && (8..=0x100).contains(&image.read_uint(table + 8, 8)?))
        .then(|| image.slot(table + 32, Slots::InCode))
        .flatten()
        .filter(|&body| image.function_start(body) == Some(body))
}

fn click_handlers(image: &Image) -> Result<Vec<usize>, String> {
    let [row] = functions_referencing(image, b"ch-chat-ix")
        .into_iter()
        .collect::<Vec<_>>()[..]
    else {
        return Err("the channel row with the Open Chat button is not unique".to_owned());
    };
    let (start, end) = image.function_bounds(row).ok_or("the channel row has no bounds")?;
    let texts = image.find(b"ch-chat-ix");
    let addresses = flow::addresses(image, start, end);
    addresses
        .windows(2)
        .filter(|pair| texts.contains(&pair[0].1))
        .map(|pair| closure_body(image, pair[1].1).ok_or_else(|| "an Open Chat button has no click handler".to_owned()))
        .collect()
}

fn workspace_update(image: &Image, click: usize) -> Result<usize, String> {
    let (start, end) = image.function_bounds(click).ok_or("a click handler has no bounds")?;
    let names = image.find(WORKSPACE);
    let addresses = flow::addresses(image, start, end);
    if !addresses.iter().any(|(_, at)| names.contains(at)) {
        return Err("an Open Chat click does not update the workspace".to_owned());
    }
    choose(addresses.into_iter().map(|(_, at)| at), Survivors::One, |table| {
        closure_body(image, table).ok_or_else(|| format!("{:#x} is no closure", table - image.base))
    })
    .named("Open Chat workspace update")
}

fn opens_chat(image: &Image, body: usize) -> Option<usize> {
    let (start, end) = image.function_bounds(body)?;
    let mut found = Vec::new();
    flow::walk::<()>(image, start, end, |ins, state| {
        if let Op::Call(Target::Direct(target)) = ins.op
            && matches!(state.argument(0), flow::Value::Loaded { offset: 0, size: 8, .. })
            && state.argument(1) == flow::Value::Constant(1)
            && state.argument(2) == flow::Value::Argument(3)
        {
            found.push(target);
        }
        ControlFlow::Continue(())
    });
    let [target] = found[..] else { return None };
    Some(target)
}

fn keeps_the_flag(image: &Image, start: usize, end: usize) -> bool {
    let code: Vec<_> = x86_code(image, start, end)
        .into_iter()
        .take_while(|ins| ins.flow_control() != FlowControl::IndirectBranch)
        .collect();
    let moves: Vec<_> = code
        .iter()
        .filter(|ins| ins.mnemonic() == Mnemonic::Mov && ins.op1_kind() == OpKind::Register)
        .map(|ins| (ins.op0_register(), ins.op1_register()))
        .collect();
    let saves: Vec<_> = moves.iter().filter(|(_, from)| *from == Register::EDX).collect();
    let restores: Vec<_> = moves
        .iter()
        .filter(|(to, _)| to.full_register() == Register::RDX)
        .collect();
    let ([(saved, _)], [(Register::EDX, restored)]) = (&saves[..], &restores[..]) else {
        return false;
    };
    saved == restored
        && moves
            .iter()
            .filter(|(to, _)| to.full_register() == saved.full_register())
            .count()
            == 1
}

fn forwards_to_the_voice_host(image: &Image, setter: usize) -> Result<usize, String> {
    let (start, end) = image.function_bounds(setter).ok_or("the chat setter has no bounds")?;
    let hosts = functions_referencing(
        image,
        b"channel_list_calls before the app registered its workspace host",
    );
    let dispatch = pe_guard_dispatch_slot(image);
    let mut asked = false;
    let forwarded = flow::walk(image, start, end, |ins, state| match ins.op {
        Op::Call(Target::Direct(host)) if !asked && hosts.contains(&host) => {
            asked = state.argument(0) == flow::Value::Argument(2);
            ControlFlow::Continue(())
        }
        Op::Call(_) => ControlFlow::Break(false),
        Op::Jump(Target::Slot(slot)) => ControlFlow::Break(
            asked
                && Some(slot) == dispatch
                && [0, 2]
                    .into_iter()
                    .all(|index| state.argument(index as usize) == flow::Value::Argument(index)),
        ),
        _ => ControlFlow::Continue(()),
    });
    let on_stack = x86_code(image, start, end)
        .iter()
        .any(|ins| matches!(ins.memory_base(), Register::RSP | Register::RBP));
    if forwarded != Some(true) || on_stack || !keeps_the_flag(image, start, end) {
        return Err(format!("{:#x} does not forward to the voice host", setter - image.base));
    }
    Ok(setter)
}

fn locate(image: &Image) -> Result<usize, String> {
    let bodies = click_handlers(image)?
        .into_iter()
        .map(|click| workspace_update(image, click))
        .collect::<Result<Vec<_>, _>>()?;
    let setter = choose(bodies, Survivors::One, |body| {
        opens_chat(image, body).ok_or_else(|| format!("{:#x} opens no call chat", body - image.base))
    })
    .named("call chat setter")?;
    forwards_to_the_voice_host(image, setter)
}

pub fn install(image: &Image) -> String {
    let target = match locate(image) {
        Ok(target) => target,
        Err(error) => return format!("voice_chat: {error}"),
    };
    SET_CHAT_OPEN.store(target, Ordering::Release);
    natives::register("setVoiceChatOpen", |args| {
        let channel = args[0]
            .as_str()
            .and_then(|id| id.parse().ok())
            .filter(|&id| extensions::is_snowflake(id))
            .ok_or("setVoiceChatOpen: argument 1 is not a Discord id")?;
        let open = args[1]
            .as_bool()
            .ok_or("setVoiceChatOpen: argument 2 is not a boolean")?;
        Ok(Value::Bool(notifications::run_on_app(move |app| {
            let set: extern "C-unwind" fn(u64, bool, *mut c_void) =
                unsafe { std::mem::transmute(SET_CHAT_OPEN.load(Ordering::Acquire)) };
            set(channel, open, app);
        })))
    });
    format!("voice_chat: call chat setter at {:#x}", target - image.base)
}

#[test]
fn locates_the_call_chat_setter() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let target = locate(&image).unwrap_or_else(|error| panic!("{error}"));
    println!("{:#x}", target - image.base);
}
