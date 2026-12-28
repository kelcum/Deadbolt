use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use iced_x86::{Instruction, Mnemonic, OpKind, Register};

use super::locate;
use super::surface_animation::FrameRequest;
use super::surface_resolver::x64_function;
use crate::patches::locate::functions_referencing;
use crate::utils::hook::{Hook, replace_direct_call};
use crate::utils::image::Image;

const OURS: u32 = 1 << 31;
const SEEN: Duration = Duration::from_secs(1);
const BEAT: Duration = Duration::from_millis(66);
const AWAY: Duration = Duration::from_millis(250);
const NAMES: Duration = Duration::from_millis(132);
const NAMES_AWAY: Duration = Duration::from_secs(1);

static REQUEST: AtomicUsize = AtomicUsize::new(0);
static FIRE: AtomicUsize = AtomicUsize::new(0);
static WAKE: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static STARTED: Instant = grid();
    static DRAWN: Cell<Option<Instant>> = const { Cell::new(None) };
    static FOCUS: Cell<Option<(Instant, bool)>> = const { Cell::new(None) };
    static WAITING: RefCell<HashMap<(u32, u32), Instant>> = RefCell::new(HashMap::new());
}

pub(super) fn drawn() {
    DRAWN.set(Some(Instant::now()));
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn QueryPerformanceCounter(ticks: *mut i64) -> i32;
    fn QueryPerformanceFrequency(rate: *mut i64) -> i32;
}

fn grid() -> Instant {
    let (mut ticks, mut rate) = (0, 0);
    // SAFETY: both only write the integer they are given.
    unsafe {
        QueryPerformanceCounter(&mut ticks);
        QueryPerformanceFrequency(&mut rate);
    }
    let round = (BEAT * AWAY.as_millis() as u32).as_nanos();
    let since = ticks as u128 * 1_000_000_000 / rate.max(1) as u128 % round;
    let now = Instant::now();
    now.checked_sub(Duration::from_nanos(since as u64)).unwrap_or(now)
}

fn focused(now: Instant) -> bool {
    match FOCUS.get() {
        Some((at, focused)) if now.saturating_duration_since(at) < AWAY => focused,
        _ => {
            let focused = crate::patches::ctrl_q::is_discord_foreground();
            FOCUS.set(Some((now, focused)));
            focused
        }
    }
}

fn beat(now: Instant) -> Duration {
    if focused(now) { BEAT } else { AWAY }
}

pub(crate) fn name_beat() -> Duration {
    if focused(Instant::now()) { NAMES } else { NAMES_AWAY }
}

fn step(drawn: Option<Instant>, now: Instant, beat: Duration) -> Duration {
    if drawn.is_some_and(|at| now.saturating_duration_since(at) < SEEN) {
        beat
    } else {
        beat / 2
    }
}

fn due(started: Instant, asked: Instant, now: Instant, step: Duration) -> bool {
    let tick = |at: Instant| at.saturating_duration_since(started).as_millis() / step.as_millis();
    tick(now) > tick(asked)
}

fn next_step(due: Duration, step: Duration) -> Duration {
    Duration::from_nanos((due.as_nanos().div_ceil(step.as_nanos()) * step.as_nanos()) as u64)
}

type Wake = extern "C-unwind" fn(u32, u32, u64, u32, usize, usize);

extern "C-unwind" fn wake(low: u32, high: u32, secs: u64, nanos: u32, window: usize, app: usize) {
    // SAFETY: the trampoline is stored before the entry is patched.
    let original: Wake = unsafe { std::mem::transmute(WAKE.load(Ordering::Acquire)) };
    let now = Instant::now();
    let due = next_step(Duration::new(secs, nanos), step(DRAWN.get(), now, beat(now)));
    original(low, high, due.as_secs(), due.subsec_nanos(), window, app);
}

type Request = extern "C-unwind" fn(usize, u32, u32);
type Fire = extern "C-unwind" fn(*mut [u32; 2], usize, usize);

extern "C-unwind" fn request(window: usize, low: u32, high: u32) {
    let original: Request = unsafe { std::mem::transmute(REQUEST.load(Ordering::Acquire)) };
    let now = Instant::now();
    let first = WAITING.with_borrow_mut(|waiting| {
        waiting.retain(|_, asked| now.saturating_duration_since(*asked) < SEEN);
        let first = !waiting.contains_key(&(low, high));
        waiting.entry((low, high)).or_insert(now);
        first
    });
    if first {
        original(window, low, high | OURS);
    }
}

extern "C-unwind" fn fire(view: *mut [u32; 2], window: usize, app: usize) {
    let original: Fire = unsafe { std::mem::transmute(FIRE.load(Ordering::Acquire)) };
    let [low, high] = unsafe { view.read() };
    if high & OURS != 0 {
        let key = (low, high & !OURS);
        let now = Instant::now();
        let asked = WAITING.with_borrow(|waiting| waiting.get(&key).copied());
        if let Some(asked) = asked
            && !due(
                STARTED.with(|started| *started),
                asked,
                now,
                step(DRAWN.get(), now, beat(now)),
            )
        {
            let again: Request = unsafe { std::mem::transmute(REQUEST.load(Ordering::Acquire)) };
            return again(window, low, high);
        }
        WAITING.with_borrow_mut(|waiting| waiting.remove(&key));
        unsafe { view.write([key.0, key.1]) };
    }
    original(view, window, app);
}

struct Targets {
    request: usize,
    fire: usize,
    sites: Vec<usize>,
}

fn half(ins: &Instruction, register: Register, offset: u64) -> bool {
    ins.mnemonic() == Mnemonic::Mov
        && ins.op0_register() == register
        && ins.op1_kind() == OpKind::Memory
        && ins.memory_index() == Register::None
        && ins.memory_displacement64() == offset
}

fn notifies_view(image: &Image, function: usize, notify: usize) -> bool {
    let Some(code) = x64_function(image, function) else {
        return false;
    };
    let Some(call) = code
        .iter()
        .position(|ins| locate::call_target(image, ins) == Some(notify))
    else {
        return false;
    };
    let low = code[..call].iter().find(|ins| half(ins, Register::EDX, 0));
    let high = code[..call].iter().find(|ins| half(ins, Register::R8D, 4));
    matches!((low, high), (Some(low), Some(high)) if low.memory_base() == high.memory_base())
}

fn find(image: &Image, notify: usize) -> Result<Targets, String> {
    let entry = FrameRequest::locate(image)?.entry;
    let code = x64_function(image, entry).ok_or("frame request has no bounds")?;
    let request = code
        .iter()
        .filter(|ins| ins.mnemonic() == Mnemonic::Jmp)
        .filter_map(|ins| locate::branch_target(image, ins))
        .find(|&to| to != entry && image.function_start(to) == Some(to))
        .ok_or("frame request queues nothing")?;
    let word = |at: usize| Some(usize::from_le_bytes(image.read(at, 8)?.try_into().ok()?));
    let mut fires: Vec<usize> = x64_function(image, request)
        .ok_or("frame queue has no bounds")?
        .iter()
        .filter(|ins| ins.mnemonic() == Mnemonic::Lea && ins.is_ip_rel_memory_operand())
        .map(|ins| ins.ip_rel_memory_address() as usize)
        .filter(|&table| word(table + 8) == Some(12) && word(table + 16) == Some(4))
        .filter_map(|table| word(table + 24))
        .filter(|&function| notifies_view(image, function, notify))
        .collect();
    fires.dedup();
    let [fire] = fires[..] else {
        return Err(format!("{} frame callbacks, expected 1", fires.len()));
    };
    let images = image.functions_in_file(b"elements/img.rs");
    let sites: Vec<usize> = image
        .callers(request)
        .into_iter()
        .filter(|site| images.iter().any(|&(start, end)| (start..end).contains(site)))
        .collect();
    if sites.is_empty() || sites.len() > 4 {
        return Err(format!("{} moving images ask for frames, expected 1 to 4", sites.len()));
    }
    Ok(Targets { request, fire, sites })
}

fn find_wake(image: &Image) -> Result<usize, String> {
    let owners = functions_referencing(image, b"animated imageno frames decoded");
    let mut found = BTreeSet::new();
    for code in owners.into_iter().filter_map(|owner| x64_function(image, owner)) {
        for (at, ins) in code.iter().enumerate() {
            let args = &code[at.saturating_sub(6)..at];
            let sets = |register| {
                args.iter().any(|arg| {
                    arg.mnemonic() == Mnemonic::Mov
                        && arg.op0_register() == register
                        && arg.op1_kind() == OpKind::Register
                })
            };
            if let Some(target) = locate::call_target(image, ins)
                && [Register::ECX, Register::EDX, Register::R8, Register::R9D]
                    .into_iter()
                    .all(sets)
                && keeps_time(image, target)
            {
                found.insert(target);
            }
        }
    }
    match Vec::from_iter(found)[..] {
        [wake] => Ok(wake),
        ref found => Err(format!("{} clocks for moving images, expected 1", found.len())),
    }
}

fn keeps_time(image: &Image, function: usize) -> bool {
    let Some(code) = x64_function(image, function) else {
        return false;
    };
    let saved = |register| {
        code.iter()
            .take_while(|ins| ins.mnemonic() != Mnemonic::Call)
            .find(|ins| {
                ins.mnemonic() == Mnemonic::Mov && ins.op0_kind() == OpKind::Memory && ins.op1_register() == register
            })
            .map(|ins| (ins.memory_base(), ins.memory_displacement64()))
    };
    matches!(
        (saved(Register::R8), saved(Register::R9D)),
        (Some((base, secs)), Some((other, nanos))) if base == other && nanos == secs.wrapping_add(8)
    )
}

pub(super) fn install(image: &Image, notify: usize) -> Result<usize, String> {
    if FIRE.load(Ordering::Acquire) != 0 {
        return Err("already installed".to_owned());
    }
    let targets = find(image, notify)?;
    let clock = find_wake(image)?;
    REQUEST.store(targets.request, Ordering::Release);
    unsafe { Hook::install(targets.fire, fire as *const () as usize, &FIRE) }?;
    // SAFETY: the locator matched the clock's arguments, a view, the time it is due, the window and the app.
    unsafe { Hook::install(clock, wake as *const () as usize, &WAKE) }?;
    for &site in &targets.sites {
        replace_direct_call(image, site, targets.request, request as *const () as usize, || Ok(()))?;
    }
    Ok(targets.sites.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_images_wait_for_their_next_picture() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let ms = Duration::from_millis;
        assert_eq!(step(None, at(5), BEAT), ms(33));
        assert_eq!(step(None, at(5), AWAY), ms(125));
        assert_eq!(step(Some(at(0)), at(5), BEAT), BEAT);
        assert_eq!(step(Some(at(0)), at(5), AWAY), AWAY);
        assert_eq!(step(Some(at(0)), at(1500), BEAT), ms(33));
        assert_eq!(next_step(ms(1000), AWAY), ms(1000));
        assert_eq!(next_step(ms(1001), AWAY), ms(1250));
        let sixty = Duration::from_millis(60);
        assert!(!due(start, at(61), at(119), sixty));
        assert!(due(start, at(61), at(120), sixty));
        let redraws = (0..1000).step_by(7).fold((0, at(0)), |(count, asked), ms| {
            if due(start, asked, at(ms), sixty) {
                (count + 1, at(ms))
            } else {
                (count, asked)
            }
        });
        assert_eq!(redraws.0, 16);
    }

    #[test]
    fn locates_the_moving_image_frames() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let basics = locate::basics(&image).unwrap();
        let (_, _, _, notify) = super::super::prepare_dismiss(&image, basics.into_any).unwrap();
        let targets = find(&image, notify).unwrap_or_else(|error| panic!("{error}"));
        let clock = find_wake(&image).unwrap_or_else(|error| panic!("{error}"));
        println!(
            "clock {:#x}, request {:#x}, fire {:#x}, sites {:x?}",
            clock - image.base,
            targets.request - image.base,
            targets.fire - image.base,
            targets.sites.iter().map(|site| site - image.base).collect::<Vec<_>>()
        );
    }
}
