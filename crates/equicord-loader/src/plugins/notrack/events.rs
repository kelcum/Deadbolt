use std::cell::Cell;

use iced_x86::{Code, Instruction, Mnemonic, Register};

use super::BADGES;
use crate::api::settings_model::{self, ANALYTICS};
use crate::utils::arguments::{self, Abi, Holding};
use crate::utils::hook::{Hook, Planned, Trampoline};
use crate::utils::image::{choose, unique, Image, Survivors};

const LAUNCH_GAME: &[u8] = b"launch_game";

static GATE_TRAMP: Trampoline<Gate> = Trampoline::new();
static TRACK_TRAMP: Trampoline<Track> = Trampoline::new();
static TRACK_WITH_SOURCE_TRAMP: Trampoline<TrackWithSource> = Trampoline::new();
static TRACK_THIRTEEN_TRAMP: Trampoline<TrackThirteen> = Trampoline::new();

thread_local! {
    static SKIP_NEXT: Cell<bool> = const { Cell::new(false) };
}

type Gate = extern "C-unwind" fn(usize, *const u8, usize) -> bool;
type Track = extern "C-unwind" fn(usize, usize, usize, *const u8, usize, *const u64, usize, usize, usize) -> usize;
type TrackWithSource =
    extern "C-unwind" fn(usize, usize, usize, *const u8, usize, *const u64, usize, usize, usize, usize, usize) -> usize;
type TrackThirteen = extern "C-unwind" fn(
    usize,
    usize,
    usize,
    *const u8,
    usize,
    *const u64,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
) -> usize;
const GATE_ARGUMENTS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
enum Tracker {
    Nine = 9,
    WithSource = 11,
    Thirteen = 13,
}

impl Tracker {
    fn reading(arguments: usize) -> Option<Self> {
        match arguments {
            9 => Some(Self::Nine),
            11 => Some(Self::WithSource),
            13 => Some(Self::Thirteen),
            _ => None,
        }
    }

    fn arguments(self) -> usize {
        self as usize
    }

    fn planned(self, target: usize) -> Planned<'static> {
        match self {
            Self::Nine => Planned::new(target, &TRACK_TRAMP, track_detour),
            Self::WithSource => Planned::new(target, &TRACK_WITH_SOURCE_TRAMP, track_with_source_detour),
            Self::Thirteen => Planned::new(target, &TRACK_THIRTEEN_TRAMP, track_thirteen_detour),
        }
    }
}

fn skip_if_blocked(name: *const u8, len: usize, properties: *const u64) {
    // The tracker asks the gate before anything else, so it reads this skip.
    // SAFETY: the event name is a &str.
    SKIP_NEXT.set(blocked(
        unsafe { std::slice::from_raw_parts(name, len) },
        Some(properties),
    ));
}

// The properties are a serde_json Value with preserve_order. An Object keeps its entries
// Vec at +0, the other variants store 1 << 63 | variant there. An entry is 0x68 bytes:
// the key String, the Value at +0x18, then the hash.
unsafe fn property<'a>(value: *const u64, key: &[u8]) -> Option<&'a [u8]> {
    if (*value as i64) < 0 {
        return None;
    }
    let text = |ptr: u64, len: u64| std::slice::from_raw_parts(ptr as *const u8, len as usize);
    let (entries, len) = (*value.add(1) as *const u64, *value.add(2) as usize);
    let entry = (0..len)
        .map(|i| entries.add(i * 13))
        .find(|&entry| text(*entry.add(1), *entry.add(2)) == key)?;
    let value = entry.add(3);
    (*value == 1 << 63 | 3).then(|| text(*value.add(2), *value.add(3)))
}

fn blocked(name: &[u8], properties: Option<*const u64>) -> bool {
    if !ANALYTICS.get() {
        return false;
    }
    if !settings_model::get_or(BADGES, true) {
        return true;
    }
    match name {
        LAUNCH_GAME | b"running_game_heartbeat" => false,
        b"media_session_joined" | b"video_stream_started" | b"video_stream_ended" => {
            // SAFETY: the tracker's properties argument is a live Value.
            properties.is_some_and(|properties| unsafe {
                property(properties, b"context") != Some(b"stream")
                    || property(properties, b"participant_type") == Some(b"receiver")
            })
        }
        _ => true,
    }
}

extern "C-unwind" fn gate_detour(analytics: usize, name: *const u8, len: usize) -> bool {
    // SAFETY: the event name is a &str.
    if SKIP_NEXT.take() || blocked(unsafe { std::slice::from_raw_parts(name, len) }, None) {
        return true;
    }
    // SAFETY: set before the entry is patched.
    let original = unsafe { GATE_TRAMP.original() };
    original(analytics, name, len)
}

#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn track_detour(
    out: usize,
    analytics: usize,
    flag: usize,
    name: *const u8,
    len: usize,
    properties: *const u64,
    a: usize,
    b: usize,
    c: usize,
) -> usize {
    skip_if_blocked(name, len, properties);
    // SAFETY: set before the entry is patched.
    let original = unsafe { TRACK_TRAMP.original() };
    original(out, analytics, flag, name, len, properties, a, b, c)
}

#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn track_with_source_detour(
    out: usize,
    analytics: usize,
    flag: usize,
    name: *const u8,
    len: usize,
    properties: *const u64,
    a: usize,
    b: usize,
    c: usize,
    source: usize,
    source_len: usize,
) -> usize {
    skip_if_blocked(name, len, properties);
    // SAFETY: set before the entry is patched.
    let original = unsafe { TRACK_WITH_SOURCE_TRAMP.original() };
    original(out, analytics, flag, name, len, properties, a, b, c, source, source_len)
}

#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn track_thirteen_detour(
    out: usize,
    analytics: usize,
    flag: usize,
    name: *const u8,
    len: usize,
    properties: *const u64,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
    g: usize,
) -> usize {
    skip_if_blocked(name, len, properties);
    // SAFETY: set before the entry is patched.
    let original = unsafe { TRACK_THIRTEEN_TRAMP.original() };
    original(out, analytics, flag, name, len, properties, a, b, c, d, e, f, g)
}

struct Hooks {
    gate: usize,
    track: usize,
    tracker: Tracker,
}

fn locate(image: &Image) -> Result<Hooks, String> {
    let lists = image
        .find(b"session_start_client")
        .into_iter()
        .flat_map(|name| image.pointer_refs(name))
        .filter(|&entry| image.read(entry + 8, 8) == Some(&20usize.to_le_bytes()[..]));
    let gate = unique(
        lists
            .flat_map(|list| image.lea_refs(list))
            .filter_map(|site| image.function_start(site))
            .collect(),
        "notrack: event gate",
    )?;
    // The Linux build calls through GOT slots as well as directly.
    let calls = |function: usize| {
        let Some((start, end)) = image.function_bounds(function) else {
            return Vec::new();
        };
        image
            .decoder(start, end - start)
            .into_iter()
            .flatten()
            .filter_map(|ins| branch_target(image, &ins))
            .collect::<Vec<_>>()
    };
    let launch = unique(
        image
            .string_refs(LAUNCH_GAME)
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .filter(|&function| calls(function).contains(&gate))
            .collect(),
        "notrack: launch_game tracking",
    )?;
    let asks_gate = |target: usize| -> Result<usize, String> {
        let called = calls(target);
        if called.contains(&gate) {
            return Ok(target);
        }
        let [inner] = called[..] else {
            return Err(format!("{target:#x} does not call the gate"));
        };
        if !calls(inner).contains(&gate) {
            return Err(format!("{target:#x} does not reach the gate"));
        }
        match arguments::count(image, target) {
            Ok(read) if read == Tracker::Nine.arguments() => Ok(inner),
            Ok(read) => Err(format!("wrapper {target:#x} takes {read} arguments")),
            Err(refusal) => Err(refusal.describe(&format!("wrapper {target:#x}"))),
        }
    };
    let candidates = calls(launch)
        .into_iter()
        .filter(|&target| target != gate && image.function_at(target).is_some());
    let track = choose(candidates, Survivors::Agree, asks_gate).named("notrack: event tracker")?;
    passes_name_to_gate(image, track, gate)?;
    arguments::forwards(image, gate, GATE_ARGUMENTS).map_err(|refusal| refusal.describe("notrack: event gate"))?;
    let read = arguments::count(image, track).map_err(|refusal| refusal.describe("notrack: event tracker"))?;
    let tracker = Tracker::reading(read).ok_or(format!(
        "notrack: event tracker takes {read} arguments, not 9, 11 or 13"
    ))?;
    Ok(Hooks { gate, track, tracker })
}

fn passes_name_to_gate(image: &Image, tracker: usize, gate: usize) -> Result<(), String> {
    let abi = arguments::abi(image).map_err(|refusal| refusal.describe("notrack: event tracker"))?;
    let (start, end) = image
        .function_bounds(tracker)
        .ok_or("notrack: event tracker has no unwind info")?;
    let code = image
        .instructions(start, end - start)
        .ok_or("notrack: event tracker outside image")?;
    let probe = arguments::stack_probe(image, abi);
    let probing = |ins: &Instruction| ins.code() == Code::Call_rel32_64 && probe(ins.near_branch_target() as usize);
    name_reaches_gate(&code, abi, probing, |ins| branch_target(image, ins) == Some(gate))
}

fn branch_target(image: &Image, ins: &Instruction) -> Option<usize> {
    match ins.code() {
        Code::Call_rel32_64 | Code::Jmp_rel32_64 => Some(ins.near_branch_target() as usize),
        Code::Call_rm64 if ins.is_ip_rel_memory_operand() => image.read_usize(ins.ip_rel_memory_address() as usize),
        _ => None,
    }
}

fn name_reaches_gate(
    code: &[Instruction],
    abi: Abi,
    probing: impl Fn(&Instruction) -> bool,
    is_gate: impl Fn(&Instruction) -> bool,
) -> Result<(), String> {
    let (name, gate_name) = match abi {
        Abi::Win64 => (Register::R9, Register::RDX),
        Abi::SysV => (Register::RCX, Register::RSI),
    };
    let mut holding = Holding::new(name, abi);
    for ins in code {
        if ins.mnemonic() == Mnemonic::Call && is_gate(ins) {
            return match holding.holds(gate_name) {
                true => Ok(()),
                false => Err("notrack: the event tracker does not pass its event name to the gate".to_owned()),
            };
        }
        if !probing(ins) {
            holding.step(ins);
        }
    }
    Err("notrack: the event tracker never calls the gate".to_owned())
}

pub fn install(image: &Image) -> String {
    let Hooks { gate, track, tracker } = match locate(image) {
        Ok(found) => found,
        Err(err) => return err,
    };
    // SAFETY: both start functions with the ABIs above. The tracker's detour matches its argument count and it hands
    // its fourth argument, the event name, to the gate. Phoenix has not started yet.
    match unsafe { Hook::install_all(&[Planned::new(gate, &GATE_TRAMP, gate_detour), tracker.planned(track)]) } {
        Ok(()) => format!(
            "notrack: event gate hooked at {gate:#x}, tracker at {track:#x} with {} arguments",
            tracker.arguments()
        ),
        Err((_, err)) => format!("notrack: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::Tracker;
    use crate::utils::arguments::Abi;
    use crate::utils::hook::Planned;
    use crate::utils::image::testing::{decoded, load};
    use crate::utils::pins::{Count, Pins};

    #[test]
    fn locates_the_event_gate() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let super::Hooks { gate, track, tracker } =
                super::locate(&image).unwrap_or_else(|refusal| panic!("{variable}: {refusal}"));
            assert_ne!(gate, track, "{variable}");
            let mut pins = Pins::open(&image, "notrack");
            pins.address("gate", gate);
            pins.address("tracker", track);
            pins.pin("tracker_arguments", Count(tracker.arguments()));
        }
    }

    const GATE: u64 = 0x2000;
    const PROBE: u64 = 0x3000;

    fn gate_call(at: u64) -> [u8; 5] {
        let rel = (GATE as i64 - (at as i64 + 5)) as i32;
        let [a, b, c, d] = rel.to_le_bytes();
        [0xE8, a, b, c, d]
    }

    fn reaches(abi: Abi, code: &[u8]) -> Result<(), String> {
        super::name_reaches_gate(
            &decoded(0x1000, code),
            abi,
            |ins| ins.near_branch_target() == PROBE,
            |ins| ins.near_branch_target() == GATE,
        )
    }

    #[test]
    fn accepts_a_name_moved_from_the_fourth_argument_to_the_gate() {
        let mut win64 = vec![0x4C, 0x89, 0xCA];
        win64.extend(gate_call(0x1003));
        assert_eq!(reaches(Abi::Win64, &win64), Ok(()));
        let mut sysv = vec![0x48, 0x89, 0xCB, 0x48, 0x89, 0xDE];
        sysv.extend(gate_call(0x1006));
        assert_eq!(reaches(Abi::SysV, &sysv), Ok(()));
    }

    #[test]
    fn refuses_a_gate_name_from_another_argument() {
        let mut win64 = vec![0x4C, 0x89, 0xC2];
        win64.extend(gate_call(0x1003));
        assert_eq!(
            reaches(Abi::Win64, &win64),
            Err("notrack: the event tracker does not pass its event name to the gate".to_owned())
        );
    }

    #[test]
    fn refuses_a_name_lost_to_a_call_before_the_gate() {
        let mut sysv = vec![0x48, 0x89, 0xCE, 0xE8, 0, 0, 0, 0];
        sysv.extend(gate_call(0x1008));
        assert_eq!(
            reaches(Abi::SysV, &sysv),
            Err("notrack: the event tracker does not pass its event name to the gate".to_owned())
        );
    }

    #[test]
    fn keeps_the_name_across_the_stack_probe() {
        let rel = (PROBE as i64 - 0x1005) as i32;
        let [a, b, c, d] = rel.to_le_bytes();
        let mut win64 = vec![0xE8, a, b, c, d, 0x4C, 0x89, 0xCA];
        win64.extend(gate_call(0x1008));
        assert_eq!(reaches(Abi::Win64, &win64), Ok(()));
    }

    #[test]
    fn refuses_a_tracker_that_never_calls_the_gate() {
        assert_eq!(
            reaches(Abi::Win64, &[0x4C, 0x89, 0xCA, 0xC3]),
            Err("notrack: the event tracker never calls the gate".to_owned())
        );
    }

    #[test]
    fn picks_the_tracker_detour_by_its_argument_count() {
        assert_eq!(Tracker::reading(9), Some(Tracker::Nine));
        assert_eq!(Tracker::reading(11), Some(Tracker::WithSource));
        assert_eq!(Tracker::reading(13), Some(Tracker::Thirteen));
        assert_eq!(Tracker::reading(10), None);
        assert_eq!(Tracker::reading(12), None);
        assert_eq!(Tracker::reading(4), None);
        assert_eq!(Tracker::Nine.arguments(), 9);
        assert_eq!(Tracker::WithSource.arguments(), 11);
        assert_eq!(Tracker::Thirteen.arguments(), 13);
        assert_eq!(
            Tracker::Nine.planned(0x1000),
            Planned::new(0x1000, &super::TRACK_TRAMP, super::track_detour)
        );
        assert_eq!(
            Tracker::WithSource.planned(0x1000),
            Planned::new(0x1000, &super::TRACK_WITH_SOURCE_TRAMP, super::track_with_source_detour)
        );
        assert_eq!(
            Tracker::Thirteen.planned(0x1000),
            Planned::new(0x1000, &super::TRACK_THIRTEEN_TRAMP, super::track_thirteen_detour)
        );
    }
}
