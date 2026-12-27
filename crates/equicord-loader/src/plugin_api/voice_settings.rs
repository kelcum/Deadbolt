use std::collections::BTreeSet;
use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use iced_x86::{Instruction, Mnemonic, OpKind, Register};
use serde_json::{Map, Value, json};

use crate::patches::locate::{functions_referencing, x86_code};
use crate::patches::volume_booster::locate_volume_booster;
use crate::patches::{alt_krisp_switch, gateway};
use crate::plugin_api::{notifications, self_voice};
use crate::plugins::natives;
use crate::utils::flow;
use crate::utils::image::{Callees, Image, Slots};

const OP: &[u8] = b"discord_desktop_voice::voice::op_runner::run<discord_desktop_voice::voice::op_runner::account_op_then<\
alloc::boxed::Box<dyn core::ops::function::FnOnce(&'_ libdiscord::client::inner::Client) -> \
core::result::Result<(), anyhow::Error> + core::marker::Send>, discord_desktop_voice::voice::op_runner::account_op<";
const LABEL: &str = "voice settings";
const DONE: u32 = u32::MAX;
const PUSH_TO_TALK: u64 = 1 << 40;
const MOST_USERS: usize = 100;
const LONGEST_DEVICE: usize = 1024;
const TASK_DROP_BYTES: usize = 0x15;

type Client = *const *const u8;
type Task = Box<dyn FnOnce(Client) + Send>;

static VOICE: OnceLock<Voice> = OnceLock::new();
static REQUESTS: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq)]
struct Users {
    get_volume: usize,
    set_volume: usize,
    get_mute: usize,
    set_mute: usize,
    to_perceptual: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Own {
    get_mode: usize,
    set_mode: usize,
    get_input: usize,
    set_input: usize,
    get_output: usize,
    set_output: usize,
    processing: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Devices {
    get: usize,
    set: usize,
    drop_task: usize,
}

#[derive(Clone, Copy, Debug)]
struct Voice {
    op: usize,
    users: Option<Users>,
    own: Option<Own>,
    devices: Option<Devices>,
}

fn only<T>(found: impl IntoIterator<Item = T>, what: &str) -> Result<T, String> {
    let mut found = found.into_iter();
    match (found.next(), found.next()) {
        (Some(one), None) => Ok(one),
        (None, _) => Err(format!("no {what}")),
        _ => Err(format!("more than one {what}")),
    }
}

fn calling(image: &Image, function: usize) -> BTreeSet<usize> {
    image
        .callers(function)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect()
}

fn calls(image: &Image, function: usize) -> Vec<(usize, usize)> {
    image
        .function_bounds(function)
        .map(|(start, end)| image.branches(start, end, Callees::CALLS))
        .unwrap_or_default()
}

fn called(image: &Image, function: usize) -> BTreeSet<usize> {
    calls(image, function).into_iter().map(|(_, callee)| callee).collect()
}

fn code(image: &Image, function: usize) -> Vec<Instruction> {
    image
        .function_bounds(function)
        .map(|(start, end)| x86_code(image, start, end))
        .unwrap_or_default()
}

fn forwards(image: &Image, target: usize, count: usize, what: &str) -> Result<(), String> {
    crate::utils::arguments::forwards(image, target, count).map_err(|refusal| refusal.describe(what))
}

fn constants_at(code: &[Instruction], callee: usize, register: Register) -> Vec<Option<u64>> {
    let (mut held, mut found) = (None, Vec::new());
    for ins in code {
        if ins.mnemonic() == Mnemonic::Call {
            if ins.is_call_near() && ins.near_branch_target() as usize == callee {
                found.push(held);
            }
            held = None;
        } else if ins.op0_kind() == OpKind::Register && ins.op0_register().full_register() == register {
            held = match ins.mnemonic() {
                Mnemonic::Xor if ins.op1_kind() == OpKind::Register && ins.op1_register() == ins.op0_register() => {
                    Some(0)
                }
                Mnemonic::Mov
                    if matches!(
                        ins.op1_kind(),
                        OpKind::Immediate8 | OpKind::Immediate32 | OpKind::Immediate32to64
                    ) =>
                {
                    Some(ins.immediate(1))
                }
                _ => None,
            };
        }
    }
    found
}

fn takes_float(image: &Image, function: usize, register: Register) -> bool {
    code(image, function)
        .iter()
        .take_while(|ins| ins.mnemonic() != Mnemonic::Call)
        .find(|ins| (0..ins.op_count()).any(|op| ins.op_register(op) == register))
        .is_some_and(|ins| {
            matches!(ins.mnemonic(), Mnemonic::Movaps | Mnemonic::Movss)
                && ins.op1_register() == register
                && ins.op0_register() != register
        })
}

fn locate_op(image: &Image) -> Result<usize, String> {
    let mut op = only(functions_referencing(image, OP), "voice op runner")?;
    for _ in 0..3 {
        op = only(calling(image, op), "caller of the voice op runner")?;
    }
    forwards(image, op, 5, "voice op")?;
    Ok(op)
}

fn locate_users(image: &Image) -> Result<Users, String> {
    let file: BTreeSet<usize> = image
        .functions_in_file(b"crates/client/src/ops/local_audio.rs")
        .into_iter()
        .map(|(start, _)| start)
        .collect();
    let inside = |function: usize| -> BTreeSet<usize> {
        called(image, function)
            .into_iter()
            .filter(|callee| *callee != function && file.contains(callee))
            .collect()
    };
    let shared = |function: usize| {
        let callers = calling(image, function);
        callers.len() == 2 && callers.is_subset(&file)
    };
    let set_volume = only(
        file.iter().copied().filter(|&function| {
            let inside = inside(function);
            inside.len() == 2 && inside.into_iter().all(shared)
        }),
        "user volume setter",
    )?;
    let partners: BTreeSet<usize> = inside(set_volume)
        .into_iter()
        .flat_map(|function| calling(image, function))
        .filter(|&function| function != set_volume)
        .collect();
    if partners.len() != 2 {
        return Err(format!("{} functions share the user volume's parts", partners.len()));
    }
    let outside: Vec<(usize, BTreeSet<usize>)> = calling(image, set_volume)
        .into_iter()
        .filter(|function| !file.contains(function))
        .map(|function| (function, inside(function)))
        .collect();
    let (outside, partners) = (&outside, &partners);
    let partnered = |count: usize| {
        outside
            .iter()
            .filter(move |(_, inside)| inside.len() >= 5 && inside.intersection(partners).count() == count)
    };
    let (command, from_command) = only(partnered(1), "user voice settings command")?;
    let (_, from_future) = only(partnered(2), "user volume future")?;
    let set_mute = only(from_command.intersection(partners).copied(), "user mute setter")?;
    let setters = BTreeSet::from([set_volume, set_mute]);
    let get_mute = only(
        from_command
            .intersection(from_future)
            .copied()
            .filter(|function| !setters.contains(function)),
        "user mute getter",
    )?;
    let get_volume = only(
        from_command
            .iter()
            .copied()
            .filter(|&function| function != get_mute && !setters.contains(&function))
            .filter(|&function| calling(image, function).len() > 1),
        "user volume getter",
    )?;
    let to_perceptual = locate_volume_booster(image)?.amp_to_perceptual_f32;
    let converts = calling(image, get_volume).into_iter().any(|function| {
        calls(image, function)
            .windows(2)
            .any(|pair| pair[0].1 == get_volume && pair[1].1 == to_perceptual)
    });
    if !converts {
        return Err("nothing converts the user volume's amplitude".to_owned());
    }
    if constants_at(&code(image, *command), set_volume, Register::RDX) != [Some(0)] {
        return Err("the user voice settings command does not set the plain user volume".to_owned());
    }
    if !takes_float(image, set_volume, Register::XMM3) {
        return Err("the user volume setter takes no amplitude".to_owned());
    }
    forwards(image, set_volume, 3, "user volume setter")?;
    forwards(image, set_mute, 3, "user mute setter")?;
    forwards(image, get_volume, 2, "user volume getter")?;
    forwards(image, get_mute, 2, "user mute getter")?;
    Ok(Users {
        get_volume,
        set_volume,
        get_mute,
        set_mute,
        to_perceptual,
    })
}

fn locate_command(image: &Image) -> Result<usize, String> {
    only(
        functions_referencing(image, b"rpc: SET_VOICE_SETTINGS kept the push-to-talk keys"),
        "voice settings command",
    )
}

fn locate_readers(image: &Image) -> Result<Vec<usize>, String> {
    let readers: Vec<usize> = functions_referencing(image, b"VOICE_ACTIVITYPUSH_TO_TALKautomatic_gain_control")
        .into_iter()
        .collect();
    match readers.len() {
        2 => Ok(readers),
        found => Err(format!("{found} functions describe the voice settings, expected 2")),
    }
}

fn locate_setting(image: &Image, name: &str, command: usize, readers: &[usize]) -> Result<[usize; 2], String> {
    let from_command = called(image, command);
    let setter = only(
        functions_referencing(image, name.as_bytes())
            .into_iter()
            .filter(|function| from_command.contains(function)),
        &format!("setter of {name}"),
    )?;
    let texts = image.find(name.as_bytes());
    let (start, end) = image.function_bounds(setter).ok_or("the setter has no bounds")?;
    let keys: BTreeSet<usize> = flow::addresses(image, start, end)
        .into_iter()
        .map(|(_, at)| at)
        .filter(|&at| {
            image.slot(at, Slots::InImage).is_some_and(|text| texts.contains(&text))
                && image.read_uint(at + 8, 8) == Some(name.len())
        })
        .collect();
    let key = only(keys, &format!("key of {name}"))?;
    let read: Vec<BTreeSet<usize>> = readers.iter().map(|&reader| called(image, reader)).collect();
    let getters: BTreeSet<usize> = image
        .lea_refs(key)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .filter(|&function| function != setter && read.iter().all(|read| read.contains(&function)))
        .collect();
    let getter = only(getters, &format!("getter of {name}"))?;
    forwards(image, getter, 1, name)?;
    Ok([getter, setter])
}

fn reads_push_to_talk(code: &[Instruction]) -> bool {
    code.windows(2).any(|pair| {
        pair[0].mnemonic() == Mnemonic::Shr
            && pair[0].op1_kind() == OpKind::Immediate8
            && pair[0].immediate8() == 40
            && pair[1].mnemonic() == Mnemonic::And
            && pair[1].op0_register().full_register() == pair[0].op0_register()
            && pair[1].immediate(1) == 1
    })
}

fn processing_offset(image: &Image, code: &[Instruction]) -> Option<usize> {
    let constant = |ins: &Instruction| {
        ins.is_ip_rel_memory_operand()
            .then(|| image.read(ins.ip_rel_memory_address() as usize, 4))
            .flatten()
    };
    let defaults = code
        .iter()
        .any(|ins| ins.mnemonic() == Mnemonic::Pand && constant(ins) == Some(&[0, 1, 1, 1][..]));
    let unset = code
        .iter()
        .any(|ins| ins.mnemonic() == Mnemonic::Movdqa && constant(ins) == Some(&[2, 2, 2, 2][..]));
    let swapped = code
        .iter()
        .any(|ins| ins.mnemonic() == Mnemonic::Pshuflw && ins.immediate(2) == 0xe1);
    if !(defaults && unset && swapped) {
        return None;
    }
    only(
        code.iter()
            .filter(|ins| {
                ins.mnemonic() == Mnemonic::Movd
                    && ins.op1_kind() == OpKind::Memory
                    && !matches!(ins.memory_base(), Register::RBP | Register::RSP | Register::RIP)
                    && ins.memory_displacement64() < 0x1_0000
            })
            .map(|ins| ins.memory_displacement64() as usize),
        "load of the processing state",
    )
    .ok()
}

fn locate_own(image: &Image) -> Result<Own, String> {
    let (command, readers) = (locate_command(image)?, locate_readers(image)?);
    let [get_mode, set_mode] = locate_setting(image, "libdiscord.voice.input_mode", command, &readers)?;
    let [get_input, set_input] = locate_setting(image, "libdiscord.voice.input_volume", command, &readers)?;
    let [get_output, set_output] = locate_setting(image, "libdiscord.voice.output_volume", command, &readers)?;
    forwards(image, set_mode, 3, "input mode setter")?;
    for (setter, what) in [(set_input, "input volume setter"), (set_output, "output volume setter")] {
        forwards(image, setter, 2, what)?;
        if !takes_float(image, setter, Register::XMM2) {
            return Err(format!("the {what} takes no amplitude"));
        }
    }
    let mut offsets = BTreeSet::new();
    for &reader in &readers {
        let code = code(image, reader);
        if !reads_push_to_talk(&code) {
            return Err("a voice settings reader does not test push to talk".to_owned());
        }
        offsets.insert(processing_offset(image, &code).ok_or("a voice settings reader loads no processing state")?);
    }
    Ok(Own {
        get_mode,
        set_mode,
        get_input,
        set_input,
        get_output,
        set_output,
        processing: only(offsets, "processing state offset")?,
    })
}

fn drops_task(code: &[Instruction]) -> bool {
    let [load, dropped, untouched, swap, ..] = code else {
        return false;
    };
    let constant = |ins: &Instruction, register: Register, value: u32| {
        ins.mnemonic() == Mnemonic::Mov
            && ins.op0_register() == register
            && ins.op1_kind() == OpKind::Immediate32
            && ins.immediate32() == value
    };
    load.mnemonic() == Mnemonic::Mov
        && load.op0_register() == Register::RCX
        && load.op1_kind() == OpKind::Memory
        && load.memory_base() == Register::RCX
        && load.memory_displacement64() == 0
        && constant(dropped, Register::EDX, 0x84)
        && constant(untouched, Register::EAX, 0xcc)
        && swap.mnemonic() == Mnemonic::Cmpxchg
        && swap.has_lock_prefix()
        && swap.memory_base() == Register::RCX
        && swap.op1_register() == Register::RDX
}

fn locate_devices(image: &Image) -> Result<Devices, String> {
    let (command, readers) = (locate_command(image)?, locate_readers(image)?);
    let both = |code: &[Instruction], callee: usize, register: Register| {
        let mut kinds = constants_at(code, callee, register);
        kinds.sort_unstable();
        kinds == [Some(0), Some(1)]
    };
    let gets: BTreeSet<usize> = readers
        .iter()
        .flat_map(|&reader| {
            let code = code(image, reader);
            called(image, reader)
                .into_iter()
                .filter(|&callee| both(&code, callee, Register::R8))
                .collect::<Vec<_>>()
        })
        .collect();
    let get = only(gets, "device getter")?;
    let (code, calls) = (code(image, command), calls(image, command));
    let sets = called(image, command)
        .into_iter()
        .filter(|&callee| both(&code, callee, Register::RDX))
        .filter_map(|callee| {
            let next: BTreeSet<usize> = calls
                .windows(2)
                .filter(|pair| pair[0].1 == callee)
                .map(|pair| pair[1].1)
                .collect();
            only(next, "task drop").ok().map(|drop_task| (callee, drop_task))
        });
    let (set, drop_task) = only(sets, "device setter")?;
    forwards(image, get, 3, "device getter")?;
    forwards(image, set, 4, "device setter")?;
    if !drops_task(&x86_code(image, drop_task, drop_task + TASK_DROP_BYTES)) {
        return Err("the device setter's result is not dropped as a task".to_owned());
    }
    Ok(Devices { get, set, drop_task })
}

extern "C-unwind" fn run_task(task: *mut Task, client: Client) -> usize {
    // SAFETY: `task` came from Box::into_raw in `with_client`, and the runner calls or drops it once.
    let task = unsafe { Box::from_raw(task) };
    task(client);
    0
}

extern "C-unwind" fn drop_task(task: *mut Task) {
    // SAFETY: as in `run_task`, for an op the runner gives up before it ran.
    drop(unsafe { Box::from_raw(task) });
}

#[repr(C)]
struct TaskTable {
    drop: extern "C-unwind" fn(*mut Task),
    size: usize,
    align: usize,
    call: extern "C-unwind" fn(*mut Task, Client) -> usize,
}

static TASK_TABLE: TaskTable = TaskTable {
    drop: drop_task,
    size: 0,
    align: 1,
    call: run_task,
};

fn with_client(task: impl FnOnce(Client) + Send + 'static) -> bool {
    let Some(voice) = VOICE.get() else { return false };
    let queued = notifications::run_on_app(move |app| {
        if !self_voice::ready(app) {
            return;
        }
        let task: Task = Box::new(task);
        // SAFETY: `op` is the voice op entry, which takes the app, a static label and a boxed closure.
        unsafe {
            let op: extern "C-unwind" fn(*mut c_void, *const u8, usize, *mut Task, *const TaskTable) =
                std::mem::transmute(voice.op);
            op(app, LABEL.as_ptr(), LABEL.len(), Box::into_raw(Box::new(task)), &TASK_TABLE);
        }
    });
    if queued {
        notifications::wake();
    }
    queued
}

fn perceptual(users: &Users, amplitude: f32) -> f32 {
    // SAFETY: a pure conversion from f32 to f32.
    let convert: extern "C" fn(f32) -> f32 = unsafe { std::mem::transmute(users.to_perceptual) };
    convert(amplitude)
}

fn amplitude(volume: f32) -> f32 {
    let part = volume / 100.0;
    if part <= 1.0 {
        100.0 * part.max(0.0).powf(2.8)
    } else {
        100.0 * 10f32.powf((part - 1.0) * 6.0 / 20.0)
    }
}

fn checked_amplitude(users: &Users, volume: f32) -> Option<f32> {
    let value = amplitude(volume);
    ((perceptual(users, value) - volume).abs() < 0.5).then_some(value)
}

fn store<T>(target: usize, client: Client, value: T, what: &str) {
    let mut out = [0u32; 256];
    // SAFETY: `target` is one of the client's setting setters, which write their result to the first argument.
    unsafe {
        let set: extern "C-unwind" fn(*mut u32, Client, T) = std::mem::transmute(target);
        set(out.as_mut_ptr(), client, value);
    }
    if out[0] != DONE {
        crate::log(&format!("voice settings: Discord did not save the {what}"));
    }
}

fn device(devices: &Devices, client: Client, kind: u8) -> Option<String> {
    let mut text = [0usize; 3];
    // SAFETY: the getter writes a String, laid out as capacity, pointer and length, that is freed as it was made.
    unsafe {
        let get: extern "C-unwind" fn(*mut usize, Client, u8) = std::mem::transmute(devices.get);
        get(text.as_mut_ptr(), client, kind);
        let [capacity, at, len] = text;
        let id = (at != 0 && len <= capacity.min(LONGEST_DEVICE))
            .then(|| String::from_utf8(std::slice::from_raw_parts(at as *const u8, len).to_vec()).ok())
            .flatten();
        if capacity != 0 && at != 0 {
            gateway::free(at, capacity);
        }
        id
    }
}

fn snapshot(voice: &Voice, client: Client, users: &[u64]) -> Value {
    let mut found = Map::new();
    // SAFETY: every target was located as a getter of the client, and the processing bytes sit in its state.
    unsafe {
        if let Some(own) = &voice.own {
            let mode: extern "C-unwind" fn(Client) -> u64 = std::mem::transmute(own.get_mode);
            let push_to_talk = mode(client) & PUSH_TO_TALK != 0;
            found.insert(
                "inputMode".to_owned(),
                json!(if push_to_talk { "PUSH_TO_TALK" } else { "VOICE_ACTIVITY" }),
            );
            let state = (*client).add(own.processing).cast::<[u8; 4]>().read_unaligned();
            for (name, value, default) in [
                ("noiseSuppression", state[0], false),
                ("echoCancellation", state[1], true),
                ("noiseCancellation", state[2], true),
                ("automaticGainControl", state[3], true),
            ] {
                let on = match value {
                    0 => false,
                    1 => true,
                    _ => default,
                };
                found.insert(name.to_owned(), json!(on));
            }
            if let Some(convert) = &voice.users {
                for (name, target) in [("inputVolume", own.get_input), ("outputVolume", own.get_output)] {
                    let get: extern "C-unwind" fn(Client) -> f32 = std::mem::transmute(target);
                    found.insert(name.to_owned(), json!(perceptual(convert, get(client)).round()));
                }
            }
        }
        if let Some(located) = &voice.users {
            let volume: extern "C-unwind" fn(Client, u64) -> f32 = std::mem::transmute(located.get_volume);
            let muted: extern "C-unwind" fn(Client, u64) -> u8 = std::mem::transmute(located.get_mute);
            let users: Map<String, Value> = users
                .iter()
                .map(|&user| {
                    let volume = perceptual(located, volume(client, user)).round();
                    (
                        user.to_string(),
                        json!({ "volume": volume, "muted": muted(client, user) & 1 != 0 }),
                    )
                })
                .collect();
            found.insert("users".to_owned(), Value::Object(users));
        }
    }
    if let Some(devices) = &voice.devices {
        for (name, kind) in [("inputDevice", 0), ("outputDevice", 1)] {
            if let Some(id) = device(devices, client, kind) {
                found.insert(name.to_owned(), json!(id));
            }
        }
    }
    Value::Object(found)
}

fn user(value: &Value) -> Option<u64> {
    value.as_str()?.parse().ok().filter(|&id| id != 0)
}

fn volume(value: &Value) -> Option<f32> {
    value
        .as_f64()
        .filter(|volume| (0.0..=200.0).contains(volume))
        .map(|volume| volume as f32)
}

fn set_user_volume(args: &Value) -> Result<Value, String> {
    let (Some(user), Some(volume)) = (user(&args[0]), volume(&args[1])) else {
        return Err("setUserVolume expects a user id and a volume from 0 to 200".to_owned());
    };
    let Some(users) = VOICE.get().and_then(|voice| voice.users) else {
        return Ok(Value::Bool(false));
    };
    let Some(amplitude) = checked_amplitude(&users, volume) else {
        return Ok(Value::Bool(false));
    };
    Ok(Value::Bool(with_client(move |client| {
        // SAFETY: the setter takes the client, no stream, the user id and the amplitude.
        let set: extern "C-unwind" fn(Client, u8, u64, f32) = unsafe { std::mem::transmute(users.set_volume) };
        set(client, 0, user, amplitude);
    })))
}

fn set_user_mute(args: &Value) -> Result<Value, String> {
    let (Some(user), Some(muted)) = (user(&args[0]), args[1].as_bool()) else {
        return Err("setUserMute expects a user id and a boolean".to_owned());
    };
    let Some(users) = VOICE.get().and_then(|voice| voice.users) else {
        return Ok(Value::Bool(false));
    };
    Ok(Value::Bool(with_client(move |client| {
        // SAFETY: the setter takes the client, the user id and the mute.
        let set: extern "C-unwind" fn(Client, u64, u8) = unsafe { std::mem::transmute(users.set_mute) };
        set(client, user, u8::from(muted));
    })))
}

fn set_input_mode(args: &Value) -> Result<Value, String> {
    let push_to_talk = match args[0].as_str() {
        Some("PUSH_TO_TALK") => true,
        Some("VOICE_ACTIVITY") => false,
        _ => return Err("setInputMode expects VOICE_ACTIVITY or PUSH_TO_TALK".to_owned()),
    };
    let Some(own) = VOICE.get().and_then(|voice| voice.own) else {
        return Ok(Value::Bool(false));
    };
    Ok(Value::Bool(with_client(move |client| {
        // SAFETY: the getter takes the client and returns the mode as one word.
        let get: extern "C-unwind" fn(Client) -> u64 = unsafe { std::mem::transmute(own.get_mode) };
        let before = get(client);
        let after = if push_to_talk {
            before | PUSH_TO_TALK
        } else {
            before & !PUSH_TO_TALK
        };
        if after != before {
            store(own.set_mode, client, after, "input mode");
        }
    })))
}

fn set_volume(args: &Value, pick: fn(&Own) -> usize, most: f32, what: &'static str) -> Result<Value, String> {
    let Some(volume) = volume(&args[0]).filter(|&volume| volume <= most) else {
        return Err(format!("the {what} is a number from 0 to {most}"));
    };
    let Some((users, target)) = VOICE
        .get()
        .and_then(|voice| Some((voice.users?, pick(voice.own.as_ref()?))))
    else {
        return Ok(Value::Bool(false));
    };
    let Some(amplitude) = checked_amplitude(&users, volume) else {
        return Ok(Value::Bool(false));
    };
    Ok(Value::Bool(with_client(move |client| {
        store(target, client, amplitude, what)
    })))
}

fn set_device(args: &Value, kind: u8) -> Result<Value, String> {
    let Some(id) = args[0]
        .as_str()
        .filter(|id| (1..=LONGEST_DEVICE).contains(&id.len()))
        .map(str::to_owned)
    else {
        return Err("a device is set by its id".to_owned());
    };
    let Some(devices) = VOICE.get().and_then(|voice| voice.devices) else {
        return Ok(Value::Bool(false));
    };
    Ok(Value::Bool(with_client(move |client| {
        // SAFETY: the setter copies the id and returns a task handle that its drop takes by address.
        unsafe {
            let set: extern "C-unwind" fn(Client, u8, *const u8, usize) -> usize = std::mem::transmute(devices.set);
            let drop_task: extern "C-unwind" fn(*mut usize) = std::mem::transmute(devices.drop_task);
            let mut task = set(client, kind, id.as_ptr(), id.len());
            drop_task(&mut task);
        }
    })))
}

pub fn install(image: &Image) -> String {
    if image.arm64 {
        return "voice settings: only located on x86-64".to_owned();
    }
    let op = match locate_op(image) {
        Ok(op) => op,
        Err(error) => return format!("voice settings: {error}"),
    };
    let mut missing = Vec::new();
    let users = locate_users(image).map_err(|error| missing.push(error)).ok();
    let own = locate_own(image).map_err(|error| missing.push(error)).ok();
    let devices = locate_devices(image).map_err(|error| missing.push(error)).ok();
    let _ = VOICE.set(Voice {
        op,
        users,
        own,
        devices,
    });
    natives::register("requestVoiceSettings", |args| {
        let users: Vec<u64> = args[0]
            .as_array()
            .map(|ids| ids.iter().filter_map(user).take(MOST_USERS).collect())
            .unwrap_or_default();
        let request = REQUESTS.fetch_add(1, Ordering::Relaxed) + 1;
        let queued = with_client(move |client| {
            let Some(voice) = VOICE.get() else { return };
            crate::bridge::dispatch_event(
                "equicord:voice-settings",
                json!({ "request": request, "settings": snapshot(voice, client, &users) }),
            );
        });
        Ok(if queued { json!(request) } else { Value::Null })
    });
    if users.is_some() {
        natives::register("setUserVolume", set_user_volume);
        natives::register("setUserMute", set_user_mute);
    }
    if own.is_some() {
        natives::register("setInputMode", set_input_mode);
        alt_krisp_switch::register_processing();
    }
    if own.is_some() && users.is_some() {
        natives::register("setInputVolume", |args| {
            set_volume(args, |own| own.set_input, 100.0, "input volume")
        });
        natives::register("setOutputVolume", |args| {
            set_volume(args, |own| own.set_output, 200.0, "output volume")
        });
    }
    if devices.is_some() {
        natives::register("setInputDevice", |args| set_device(args, 0));
        natives::register("setOutputDevice", |args| set_device(args, 1));
    }
    if missing.is_empty() {
        format!("voice settings: running on the client through {:#x}", op - image.base)
    } else {
        format!("voice settings: {}", missing.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volumes_convert_like_the_slider() {
        assert_eq!(amplitude(0.0), 0.0);
        assert_eq!(amplitude(100.0), 100.0);
        assert!((amplitude(50.0) - 14.359).abs() < 0.01);
        assert!((amplitude(200.0) - 199.526).abs() < 0.01);
    }

    #[test]
    fn a_task_runs_or_drops_once() {
        let count = std::sync::Arc::new(());
        let make = || {
            let held = count.clone();
            let task: Task = Box::new(move |_| drop(held));
            Box::into_raw(Box::new(task))
        };
        assert_eq!((TASK_TABLE.call)(make(), std::ptr::null()), 0);
        (TASK_TABLE.drop)(make());
        assert_eq!(std::sync::Arc::strong_count(&count), 1);
    }

    #[test]
    fn locates_voice_settings() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        if image.arm64 {
            return;
        }
        let op = locate_op(&image).unwrap_or_else(|error| panic!("op: {error}"));
        let users = locate_users(&image).unwrap_or_else(|error| panic!("users: {error}"));
        let own = locate_own(&image).unwrap_or_else(|error| panic!("own: {error}"));
        let devices = locate_devices(&image).unwrap_or_else(|error| panic!("devices: {error}"));
        for (name, target) in [
            ("op", op),
            ("get_user_volume", users.get_volume),
            ("set_user_volume", users.set_volume),
            ("get_user_mute", users.get_mute),
            ("set_user_mute", users.set_mute),
            ("to_perceptual", users.to_perceptual),
            ("get_input_mode", own.get_mode),
            ("set_input_mode", own.set_mode),
            ("get_input_volume", own.get_input),
            ("set_input_volume", own.set_input),
            ("get_output_volume", own.get_output),
            ("set_output_volume", own.set_output),
            ("get_device", devices.get),
            ("set_device", devices.set),
            ("drop_device_task", devices.drop_task),
        ] {
            println!("{name} {:#x}", target - image.base);
        }
        println!("processing_offset {:#x}", own.processing);
    }
}
