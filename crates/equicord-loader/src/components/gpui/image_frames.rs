use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use iced_x86::{Instruction, Mnemonic, OpKind, Register};

use super::locate;
use super::surface_animation::FrameRequest;
use super::surface_resolver::x64_function;
use crate::utils::hook::{Hook, replace_direct_call};
use crate::utils::image::Image;

const OURS: u32 = 1 << 31;
const SEEN: Duration = Duration::from_secs(1);
const BEAT: Duration = Duration::from_millis(66);
const AWAY: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Pace {
    Badge,
    Picture,
    Native,
}

static REQUEST: AtomicUsize = AtomicUsize::new(0);
static FIRE: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static STARTED: Instant = Instant::now();
    static DRAWN: Cell<[Option<Instant>; 3]> = const { Cell::new([None; 3]) };
    static FOCUS: Cell<Option<(Instant, bool)>> = const { Cell::new(None) };
    static WAITING: RefCell<HashMap<(u32, u32), Instant>> = RefCell::new(HashMap::new());
}

pub(super) fn drawn(pace: Pace) {
    let mut drawn = DRAWN.get();
    drawn[pace as usize] = Some(Instant::now());
    DRAWN.set(drawn);
}

pub(super) fn pace(asset: &str) -> Pace {
    if asset.contains("/kelcum/Deadbolt/phoenix-badges/") {
        Pace::Badge
    } else {
        Pace::Picture
    }
}

fn beat(now: Instant) -> Duration {
    let focused = match FOCUS.get() {
        Some((at, focused)) if now.saturating_duration_since(at) < AWAY => focused,
        _ => {
            let focused = crate::patches::ctrl_q::is_discord_foreground();
            FOCUS.set(Some((now, focused)));
            focused
        }
    };
    if focused { BEAT } else { AWAY }
}

pub(crate) fn name_beat() -> Duration {
    beat(Instant::now())
}

fn step(drawn: [Option<Instant>; 3], now: Instant, beat: Duration) -> Duration {
    let seen = |pace: Pace| drawn[pace as usize].is_some_and(|at| now.saturating_duration_since(at) < SEEN);
    let away = beat == AWAY;
    let still = Duration::from_millis(if away { 100 } else { 33 });
    if seen(Pace::Native) {
        if away { still } else { Duration::from_millis(20) }
    } else if seen(Pace::Badge) && !seen(Pace::Picture) {
        beat
    } else {
        still
    }
}

fn due(started: Instant, asked: Instant, now: Instant, step: Duration) -> bool {
    let tick = |at: Instant| at.saturating_duration_since(started).as_millis() / step.as_millis();
    tick(now) > tick(asked)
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

pub(super) fn install(image: &Image, notify: usize) -> Result<usize, String> {
    if FIRE.load(Ordering::Acquire) != 0 {
        return Err("already installed".to_owned());
    }
    let targets = find(image, notify)?;
    REQUEST.store(targets.request, Ordering::Release);
    unsafe { Hook::install(targets.fire, fire as *const () as usize, &FIRE) }?;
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
        let badge = [Some(at(0)), None, None];
        let ms = Duration::from_millis;
        assert_eq!(step([None; 3], at(5), BEAT), ms(33));
        assert_eq!(step(badge, at(5), BEAT), BEAT);
        assert_eq!(step(badge, at(5), AWAY), AWAY);
        assert_eq!(step(badge, at(1500), BEAT), ms(33));
        assert_eq!(step([Some(at(0)), Some(at(0)), None], at(5), BEAT), ms(33));
        assert_eq!(step([Some(at(0)); 3], at(5), BEAT), ms(20));
        assert_eq!(step([Some(at(0)); 3], at(5), AWAY), ms(100));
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
        assert_eq!(
            pace("https://raw.githubusercontent.com/kelcum/Deadbolt/phoenix-badges/owner.gif"),
            Pace::Badge
        );
        assert_eq!(pace("https://example.com/badge.gif"), Pace::Picture);
    }

    #[test]
    fn locates_the_moving_image_frames() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let basics = locate::basics(&image).unwrap();
        let (_, _, _, notify) = super::super::prepare_dismiss(&image, basics.into_any).unwrap();
        let targets = find(&image, notify).unwrap_or_else(|error| panic!("{error}"));
        println!(
            "request {:#x}, fire {:#x}, sites {:x?}",
            targets.request - image.base,
            targets.fire - image.base,
            targets.sites.iter().map(|site| site - image.base).collect::<Vec<_>>()
        );
    }
}
