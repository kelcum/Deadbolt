//! Live native User Area / Account Panel (`equicord.ui.userArea`) injection hook,
//! plus native 1:1 above-panel `MusicControls` player card & `GameActivityToggle` right-click popover.
//!
//! Locates Phoenix's bottom-left account panel voice controls builder via the
//! call graph from `"user-panel-mute"` ∩ `"user-panel-deafen"` (zero hex byte
//! patterns). That function returns `(AnyElement, AnyElement)` (the Mute and
//! Deafen buttons) in `x8`. When visible `user_area` extensions exist in
//! `crate::plugin_api::extensions`, wraps the first `AnyElement` in a horizontal `flex` row
//! with compact native Mana buttons placed directly beside Mute/Deafen/Settings.

use core::ffi::c_void;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Condvar, OnceLock};
#[cfg(target_os = "macos")]
use std::time::Duration;
use std::time::Instant;

use iced_x86::{Decoder, DecoderOptions, Mnemonic, OpKind, Register};
use serde_json::{Value, json};

use crate::api::settings_model;
use crate::components::gpui::{self, Div, Gpui};
use crate::utils::arm64::{self, Ins};
#[cfg(target_os = "macos")]
use crate::utils::fnv::{FNV1A_64_OFFSET, fnv1a_64};
use crate::utils::image::{Callees, Image};

static USER_AREA_TRAMP: AtomicUsize = AtomicUsize::new(0);
static CONTROL_TRAMP: AtomicUsize = AtomicUsize::new(0);
static CHILD_TRAMP: AtomicUsize = AtomicUsize::new(0);
static MUTE: AtomicUsize = AtomicUsize::new(0);
static INLINE: OnceLock<Inline> = OnceLock::new();
static DANGER_OFFSET: AtomicUsize = AtomicUsize::new(0);
static DANGER: AtomicU32 = AtomicU32::new(0);
#[cfg(target_arch = "x86_64")]
static RENDER_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "x86_64")]
static RENDER_WINDOW: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "x86_64")]
static PANELS_CHILD_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "x86_64")]
static PANELS_CHILD_CALLS: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "x86_64")]
static PANELS_CHILD_LEFT: AtomicUsize = AtomicUsize::new(0);

const MAX_USER_AREA_BUTTONS: usize = 4;
const HOST: &[u8] = b"user-panels-host";
#[cfg(target_arch = "x86_64")]
const HOST_ARGUMENTS: usize = 3;
#[cfg(target_arch = "x86_64")]
const CONTROLS_ARGUMENTS: usize = 8;
#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
const RENDER_ARGUMENTS: usize = 7;

static INTERNED: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
static GAME_ACTIVITY_MENU_OPEN: AtomicBool = AtomicBool::new(false);
static MUSIC_CARD_HOVERED: AtomicBool = AtomicBool::new(false);
static MUSIC_ANIMATING: AtomicBool = AtomicBool::new(false);
static MUSIC_PLAYING: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "macos")]
static MUSIC_TICKER_STARTED: AtomicBool = AtomicBool::new(false);
static LAST_USER_PANELS_APP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_os = "macos")]
static REDRAW_QUEUED: AtomicBool = AtomicBool::new(false);
static MUSIC_TICKER_WAKE: OnceLock<(Mutex<u64>, Condvar)> = OnceLock::new();
static MUSIC_ICONS_REGISTERED: OnceLock<()> = OnceLock::new();
static MUSIC_HOVER_ANIM: Mutex<Option<HoverAnimState>> = Mutex::new(None);
static SPOTIFY_SHARE_ENABLED: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "macos")]
static SPOTIFY_POLLER_STARTED: AtomicBool = AtomicBool::new(false);
static SPOTIFY_STATE: Mutex<Option<MusicPlayerState>> = Mutex::new(None);
static EXTERNAL_MUSIC_STATE: Mutex<Option<MusicPlayerState>> = Mutex::new(None);
static LYRICS_STATE: Mutex<Option<MusicLyricsState>> = Mutex::new(None);
static MM_SS_CACHE: Mutex<Option<HashMap<u64, &'static str>>> = Mutex::new(None);
#[cfg(target_os = "macos")]
static ARTWORK_CACHE: Mutex<Option<HashMap<String, &'static str>>> = Mutex::new(None);

const HOVER_ANIM_SECS: f32 = 0.20;
const MAX_TIME_LABEL_SECS: u64 = 10 * 60 * 60 - 1;

const ICON_SHUFFLE: &str = "equicord/music/shuffle.svg";
const ICON_PREV: &str = "equicord/music/prev.svg";
const ICON_NEXT: &str = "equicord/music/next.svg";
const ICON_REPEAT: &str = "equicord/music/repeat.svg";

const SVG_SHUFFLE: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M10.59 9.17 5.41 4 4 5.41l5.17 5.17 1.42-1.41zM14.5 4l2.04 2.04L4 18.59 5.41 20 17.96 7.46 20 9.5V4h-5.5zm.33 9.41-1.41 1.41 3.13 3.13L14.5 20H20v-5.5l-2.04 2.04-3.13-3.13z"/></svg>"#;
const SVG_PREV: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M6 6h2v12H6V6zm3.5 6 8.5 6V6l-8.5 6z"/></svg>"#;
const SVG_NEXT: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M6 18l8.5-6L6 6v12zM16 6v12h2V6h-2z"/></svg>"#;
const SVG_REPEAT: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M7 7h10v3l4-4-4-4v3H5v6h2V7zm10 10H7v-3l-4 4 4 4v-3h12v-6h-2v4z"/></svg>"#;

fn ensure_music_icons() {
    MUSIC_ICONS_REGISTERED.get_or_init(|| {
        crate::components::artwork::add(ICON_SHUFFLE, SVG_SHUFFLE);
        crate::components::artwork::add(ICON_PREV, SVG_PREV);
        crate::components::artwork::add(ICON_NEXT, SVG_NEXT);
        crate::components::artwork::add(ICON_REPEAT, SVG_REPEAT);
    });
}

fn wake_music_ticker() {
    if let Some((lock, cvar)) = MUSIC_TICKER_WAKE.get()
        && let Ok(mut seq) = lock.lock()
    {
        *seq = seq.wrapping_add(1);
        cvar.notify_one();
    }
}

#[derive(Clone, Copy, Debug)]
struct HoverAnimState {
    from: f32,
    to: f32,
    started: Instant,
}

impl HoverAnimState {
    fn sample(&self) -> (f32, bool) {
        let raw_t = (self.started.elapsed().as_secs_f32() / HOVER_ANIM_SECS).clamp(0.0, 1.0);
        // Smooth ease-out cubic matching Stable's `hoverOnly.css` slide transition.
        let eased = 1.0 - (1.0 - raw_t).powi(3);
        let value = (self.from + (self.to - self.from) * eased).clamp(0.0, 1.0);
        (value, raw_t < 1.0)
    }
}

#[cfg(target_os = "macos")]
extern "C" fn on_main_queue_music_redraw(_ctx: *mut c_void) {
    REDRAW_QUEUED.store(false, Ordering::Release);
    let app = LAST_USER_PANELS_APP.load(Ordering::Acquire) as *mut c_void;
    if !app.is_null() {
        Gpui::trigger_user_panels_redraw(app);
    }
}

#[cfg(target_os = "macos")]
fn dispatch_main_async(work: extern "C" fn(*mut c_void)) -> bool {
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, name: *const core::ffi::c_char) -> *mut c_void;
    }
    const RTLD_DEFAULT: *mut c_void = (-2isize) as *mut c_void;
    static DISPATCH_FNS: std::sync::OnceLock<Option<(usize, usize)>> = std::sync::OnceLock::new();
    let Some(&(main_q, async_f)) = DISPATCH_FNS
        .get_or_init(|| {
            // SAFETY: resolve libSystem's GCD symbols dynamically to avoid adding odd Mach-O
            // indirect symbol table entries that misalign __LINKEDIT's string pool on macOS.
            unsafe {
                let q = dlsym(RTLD_DEFAULT, c"_dispatch_main_q".as_ptr());
                let f = dlsym(RTLD_DEFAULT, c"dispatch_async_f".as_ptr());
                if q.is_null() || f.is_null() {
                    None
                } else {
                    Some((q as usize, f as usize))
                }
            }
        })
        .as_ref()
    else {
        return false;
    };
    // SAFETY: `main_q` is `_dispatch_main_q` and `async_f` is `dispatch_async_f`.
    unsafe {
        let f: extern "C" fn(*const c_void, *mut c_void, extern "C" fn(*mut c_void)) = core::mem::transmute(async_f);
        f(main_q as *const c_void, core::ptr::null_mut(), work);
    }
    true
}

fn request_main_thread_redraw() {
    #[cfg(target_os = "macos")]
    {
        if LAST_USER_PANELS_APP.load(Ordering::Acquire) == 0 {
            return;
        }
        if REDRAW_QUEUED.swap(true, Ordering::AcqRel) {
            return;
        }
        if !dispatch_main_async(on_main_queue_music_redraw) {
            REDRAW_QUEUED.store(false, Ordering::Release);
        }
    }
}

fn ensure_music_ticker() {
    #[cfg(target_os = "macos")]
    {
        if MUSIC_TICKER_STARTED.swap(true, Ordering::AcqRel) {
            return;
        }
        let pair = MUSIC_TICKER_WAKE.get_or_init(|| (Mutex::new(0u64), Condvar::new()));
        std::thread::spawn(move || {
            let (lock, cvar) = pair;
            let mut last_seq = 0u64;
            loop {
                let wait_dur = if MUSIC_ANIMATING.load(Ordering::Acquire) {
                    request_main_thread_redraw();
                    Duration::from_millis(8)
                } else if MUSIC_PLAYING.load(Ordering::Acquire) {
                    request_main_thread_redraw();
                    Duration::from_millis(500)
                } else {
                    Duration::from_millis(500)
                };
                if let Ok(guard) = lock.lock() {
                    if *guard == last_seq {
                        let (g, _) = cvar.wait_timeout(guard, wait_dur).unwrap_or_else(|e| e.into_inner());
                        last_seq = *g;
                    } else {
                        last_seq = *guard;
                    }
                } else {
                    std::thread::sleep(wait_dur);
                }
            }
        });
    }
}

fn on_music_card_hover(inside: bool, app: *mut c_void) {
    if let Ok(mut guard) = MUSIC_HOVER_ANIM.lock() {
        let cur = guard.map(|a| a.sample().0).unwrap_or(if inside { 0.0 } else { 1.0 });
        *guard = Some(HoverAnimState {
            from: cur,
            to: if inside { 1.0 } else { 0.0 },
            started: Instant::now(),
        });
    }
    MUSIC_ANIMATING.store(true, Ordering::Release);
    ensure_music_ticker();
    wake_music_ticker();
    Gpui::notify_current_view(app);
}

#[derive(Clone, Debug)]
struct MusicPlayerState {
    service: String,
    track_id: String,
    title: String,
    artist: String,
    album: String,
    title_label: &'static str,
    artist_label: &'static str,
    album_label: &'static str,
    dur_label: &'static str,
    link: String,
    artwork_asset: Option<&'static str>,
    playing: bool,
    position_ms: u64,
    duration_ms: u64,
    updated_at: Instant,
    shuffling: bool,
    repeating: bool,
}

type ActiveTrack = (MusicPlayerState, bool, bool);

#[derive(Clone, Debug)]
struct MusicLyricsState {
    track_id: String,
    line_label: &'static str,
}

fn intern(s: &str) -> &'static str {
    let mut guard = INTERNED.lock().unwrap_or_else(|e| e.into_inner());
    let set = guard.get_or_insert_with(HashSet::new);
    if let Some(&existing) = set.get(s) {
        return existing;
    }
    let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
    set.insert(leaked);
    leaked
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_owned()
    } else {
        let mut out: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn mm_ss_label(ms: u64) -> &'static str {
    let total_secs = (ms / 1000).min(MAX_TIME_LABEL_SECS);
    let mut guard = MM_SS_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if let Some(&cached) = map.get(&total_secs) {
        return cached;
    }
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    let leaked: &'static str = Box::leak(format!("{mins:02}:{secs:02}").into_boxed_str());
    map.insert(total_secs, leaked);
    leaked
}

fn functions_referencing(image: &Image, needle: &[u8]) -> BTreeSet<usize> {
    image
        .find(needle)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect()
}

/// Locate the account panel Mute+Deafen controls builder:
/// 1. Find the unique single-control builder referencing `"user-panel-mute"` and `"user-panel-deafen"`.
/// 2. Find its unique caller (the `(AnyElement, AnyElement)` pair builder with zero stack args).
pub fn locate_user_area_controls(image: &Image) -> Result<(usize, usize), String> {
    let mute = functions_referencing(image, b"user-panel-mute");
    let deafen = functions_referencing(image, b"user-panel-deafen");
    let shared: Vec<usize> = mute.intersection(&deafen).copied().collect();
    let [control_fn] = shared[..] else {
        return Err(format!(
            "user_area single control builder not unique ({} matches; mute={}, deafen={})",
            shared.len(),
            mute.len(),
            deafen.len()
        ));
    };

    let mut callers: Vec<usize> = image
        .callers(control_fn)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    callers.sort_unstable();
    callers.dedup();
    match callers[..] {
        [pair_builder] => Ok((control_fn, pair_builder)),
        _ => Err(format!(
            "user_area pair builder caller not unique ({} matches for {control_fn:#x})",
            callers.len()
        )),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Site {
    Controls(usize),
    LastChild(usize, usize),
}

// Builds that stack the user area as leyline cards in a "user-panels-host" Div get the row as that Div's last child.
fn locate(image: &Image) -> Result<Site, String> {
    let hosts = image.find(HOST);
    if hosts.is_empty() {
        return locate_user_area_controls(image).map(|(_, pair)| Site::Controls(pair));
    }
    let sites: Vec<usize> = hosts.into_iter().flat_map(|at| image.lea_refs(at)).collect();
    let [site] = sites[..] else {
        return Err(format!(
            "user-panels-host reference not unique ({} matches)",
            sites.len()
        ));
    };
    let (render, end) = image
        .function_bounds(site)
        .ok_or_else(|| format!("no function around the user-panels-host reference at {site:#x}"))?;
    image
        .calls_in(site, end)
        .into_iter()
        .rev()
        .find(|&(call, target)| image.function_start(target) == Some(target) && image.only_caller(target) == Some(call))
        .map(|(_, target)| Site::LastChild(target, render))
        .ok_or_else(|| "no call after the user-panels-host reference has a caller of its own".to_owned())
}

// Without the host Div the overlays go on UserPanels' own element, which its render finishes with the last
// `child` call. Returns that `child`, the render and how many times the render calls it.
#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
fn locate_panels(image: &Image) -> Result<(usize, usize, usize), String> {
    let mut renders: Vec<(usize, usize)> = image
        .find(b"user-panels")
        .into_iter()
        .filter(|&at| image.read(at + 11, 1) != Some(b"-"))
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_bounds(site))
        .collect();
    renders.sort_unstable();
    renders.dedup();
    let [(render, end)] = renders[..] else {
        return Err(format!("UserPanels render not unique ({} matches)", renders.len()));
    };
    image
        .read(render, end - render)
        .ok_or("UserPanels render outside the image")?;
    let calls: Vec<usize> = image
        .branches(render, end, Callees::CODE_CALLS)
        .into_iter()
        .map(|(_, target)| target)
        .collect();
    let mut latest: Vec<usize> = Vec::new();
    for &target in calls.iter().rev() {
        if !latest.contains(&target) {
            latest.push(target);
        }
    }
    latest
        .iter()
        .filter(|&&target| image.call_refs(target).iter().all(|site| (render..end).contains(site)))
        .find_map(|&target| {
            let callers = image.callers(target);
            (!callers.is_empty() && callers.iter().all(|site| (render..end).contains(site))).then_some((
                target,
                render,
                callers.len(),
            ))
        })
        .ok_or_else(|| "no call in the UserPanels render has callers only there".to_owned())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Inline {
    control: usize,
    child: usize,
    make_mut: usize,
    push: usize,
}

fn locate_inline(image: &Image) -> Result<Inline, String> {
    let (control, row) = locate_user_area_controls(image)?;
    let (start, end) = image
        .function_bounds(row)
        .ok_or_else(|| format!("no function around the account row at {row:#x}"))?;
    let children: BTreeSet<usize> = image
        .branches(start, end, Callees::CODE_CALLS)
        .windows(2)
        .filter(|pair| pair[0].1 == control)
        .map(|pair| pair[1].1)
        .collect();
    let [child] = children.iter().copied().collect::<Vec<_>>()[..] else {
        return Err(format!(
            "the calls after the account controls differ ({} targets)",
            children.len()
        ));
    };
    let (start, end) = image
        .function_bounds(child)
        .filter(|&(start, _)| start == child)
        .ok_or_else(|| format!("account row child {child:#x} is not a function start"))?;
    let pools = image.functions_at_column(b"leyline/src/box_pool.rs", 47);
    // Newer builds may turn the argument into a child in a call of its own first.
    let calls = image.branches(start, end, Callees::CODE_CALLS);
    let Some((make_mut, push)) = calls.windows(2).take(2).find_map(|pair| {
        let &[(_, first), (_, second)] = pair else {
            return None;
        };
        let make_mut = match image.calls_in(first, first + 5)[..] {
            [(at, target)] if at == first => target,
            _ => first,
        };
        pools
            .iter()
            .any(|&(start, _)| start == make_mut)
            .then_some((make_mut, second))
    }) else {
        return Err(format!(
            "account row child {child:#x} does not start with box_pool make_mut"
        ));
    };
    Ok(Inline {
        control,
        child,
        make_mut,
        push,
    })
}

// The account control's icon color comes from a small pick that returns the theme's danger, hover or normal field.
fn locate_danger(image: &Image, control: usize) -> Result<usize, String> {
    let calls = image.callees(control, Callees::CODE_CALLS);
    let found: Vec<usize> = calls
        .iter()
        .copied()
        .collect::<BTreeSet<usize>>()
        .into_iter()
        .filter(|&target| calls.iter().filter(|&&call| call == target).count() >= 2)
        .filter_map(|target| {
            let bytes = image.read(target, 0x80)?;
            let offsets: Vec<usize> = if image.arm64 {
                let code: Vec<Ins> = bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .enumerate()
                    .map(|(i, word)| arm64::decode(u32::from_le_bytes(*word), target + i * 4))
                    .collect();
                let end = code.iter().position(|ins| matches!(ins, Ins::Ret))?;
                code[..end]
                    .iter()
                    .filter_map(|ins| match *ins {
                        Ins::Add { rd, rn, imm, .. } if rd != 31 && rn != 31 && imm >= 0x100 => Some(imm as usize),
                        _ => None,
                    })
                    .collect()
            } else {
                let code: Vec<_> = Decoder::with_ip(64, bytes, target as u64, DecoderOptions::NONE)
                    .into_iter()
                    .collect();
                let end = code.iter().position(|ins| ins.mnemonic() == Mnemonic::Ret)?;
                code[..end]
                    .iter()
                    .filter(|ins| {
                        ins.mnemonic() == Mnemonic::Add
                            && ins.op0_kind() == OpKind::Register
                            && ins.op0_register() != Register::RSP
                            && ins.op1_kind() == OpKind::Immediate32to64
                            && ins.immediate64() >= 0x100
                    })
                    .map(|ins| ins.immediate64() as usize)
                    .collect()
            };
            match offsets[..] {
                [danger, hover, normal] if danger != hover && hover != normal && danger != normal => Some(danger),
                _ => None,
            }
        })
        .collect();
    let [danger] = found[..] else {
        return Err(format!(
            "the account control's color pick not unique ({} matches)",
            found.len()
        ));
    };
    Ok(danger)
}

// ---------------------------------------------------------------------------
// Native bridge API for JS plugins (MusicControls + GameActivityToggle)
// ---------------------------------------------------------------------------

pub fn set_game_activity_spotify_share(enabled: bool) {
    SPOTIFY_SHARE_ENABLED.store(enabled, Ordering::Release);
}

pub fn spotify_state_json() -> Value {
    ensure_spotify_poller();
    let guard = SPOTIFY_STATE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(track) = guard.as_ref() else {
        return Value::Null;
    };
    let extra = if track.playing {
        track.updated_at.elapsed().as_millis() as u64
    } else {
        0
    };
    let pos_ms = (track.position_ms + extra).min(track.duration_ms.max(track.position_ms));
    json!({
        "service": track.service,
        "id": track.track_id,
        "name": track.title,
        "artist": track.artist,
        "album": track.album,
        "link": track.link,
        "isPlaying": track.playing,
        "positionMs": pos_ms,
        "durationMs": track.duration_ms,
        "shuffling": track.shuffling,
        "repeating": track.repeating,
    })
}

fn refresh_music_playing_flag() {
    let native_playing = SPOTIFY_STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|t| t.playing);
    let ext_playing = EXTERNAL_MUSIC_STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|t| t.playing);
    if !native_playing && !ext_playing {
        MUSIC_PLAYING.store(false, Ordering::Release);
    }
}

pub fn set_music_lyrics(val: &Value) {
    let mut guard = LYRICS_STATE.lock().unwrap_or_else(|e| e.into_inner());
    if val.is_null() {
        *guard = None;
        drop(guard);
        refresh_music_playing_flag();
        request_main_thread_redraw();
        return;
    }
    let track_id = val["trackId"].as_str().unwrap_or_default().to_owned();
    let line = val["line"].as_str().unwrap_or_default().trim().to_owned();
    if line.is_empty() {
        *guard = None;
    } else {
        let line_label = intern(&truncate_chars(&line, 38));
        *guard = Some(MusicLyricsState { track_id, line_label });
    }
    drop(guard);
    request_main_thread_redraw();
}

pub fn set_external_music_state(val: &Value) {
    let mut guard = EXTERNAL_MUSIC_STATE.lock().unwrap_or_else(|e| e.into_inner());
    if val.is_null() {
        *guard = None;
        drop(guard);
        refresh_music_playing_flag();
        request_main_thread_redraw();
        return;
    }
    let title = val["name"].as_str().unwrap_or_default().trim().to_owned();
    if title.is_empty() {
        *guard = None;
        drop(guard);
        refresh_music_playing_flag();
        request_main_thread_redraw();
        return;
    }
    let service = val["service"].as_str().unwrap_or("Music").to_owned();
    let track_id = val["id"].as_str().unwrap_or_default().to_owned();
    let artist = val["artist"].as_str().unwrap_or_default().to_owned();
    let album = val["album"].as_str().unwrap_or_default().to_owned();
    let link = val["link"].as_str().unwrap_or_default().to_owned();
    let playing = val["isPlaying"].as_bool().unwrap_or(true);
    let position_ms = val["positionMs"].as_u64().unwrap_or(0);
    let duration_ms = val["durationMs"].as_u64().unwrap_or(0);
    let shuffling = val["shuffling"].as_bool().unwrap_or(false);
    let repeating = val["repeating"].as_bool().unwrap_or(false);
    let title_label = intern(&truncate_chars(&title, 26));
    let artist_label = if artist.is_empty() {
        ""
    } else {
        intern(&truncate_chars(&artist, 30))
    };
    let album_label = if album.is_empty() {
        ""
    } else {
        intern(&truncate_chars(&album, 30))
    };
    let dur_label = mm_ss_label(duration_ms);
    MUSIC_PLAYING.store(playing, Ordering::Release);
    *guard = Some(MusicPlayerState {
        service,
        track_id,
        title,
        artist,
        album,
        title_label,
        artist_label,
        album_label,
        dur_label,
        link,
        artwork_asset: None,
        playing,
        position_ms,
        duration_ms,
        updated_at: Instant::now(),
        shuffling,
        repeating,
    });
    drop(guard);
    request_main_thread_redraw();
}

// ---------------------------------------------------------------------------
// macOS Spotify Desktop AppleScript poller + album art loader
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
static SPOTIFY_ERR_LOGGED: AtomicBool = AtomicBool::new(false);
#[cfg(target_os = "macos")]
static SPOTIFY_OK_LOGGED: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "macos")]
fn poll_spotify_macos() -> Option<MusicPlayerState> {
    // Note: avoid reserved AppleScript tokens like `st` (`1st`), which fail with -2741.
    const SCRIPT: &str = r#"if application "Spotify" is running then
    tell application "Spotify"
        set pState to (player state as text)
        if pState is not "stopped" then
            set tName to name of current track
            set tArtist to artist of current track
            set tAlbum to album of current track
            set tDur to duration of current track
            set tPos to player position
            set tArt to artwork url of current track
            set tId to id of current track
            set tShuf to shuffling
            set tRep to repeating
            return pState & linefeed & tName & linefeed & tArtist & linefeed & tAlbum & linefeed & tDur & linefeed & tPos & linefeed & tArt & linefeed & tId & linefeed & tShuf & linefeed & tRep
        end if
    end tell
end if"#;
    let out = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", SCRIPT])
        .output()
        .ok()?;
    if !out.status.success() {
        if !SPOTIFY_ERR_LOGGED.swap(true, Ordering::AcqRel) {
            let err = String::from_utf8_lossy(&out.stderr);
            crate::log(&format!("MusicControls: Spotify osascript failed: {}", err.trim()));
        }
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = text.trim_end_matches(['\r', '\n']).split('\n').collect();
    if lines.len() < 10 {
        return None;
    }
    let state_str = lines[0].trim();
    if state_str != "playing" && state_str != "paused" {
        return None;
    }
    let title = lines[1].trim().to_owned();
    if title.is_empty() {
        return None;
    }
    let artist = lines[2].trim().to_owned();
    let album = lines[3].trim().to_owned();
    let raw_dur = lines[4].trim().replace(',', ".").parse::<f64>().unwrap_or(0.0);
    let duration_ms = if raw_dur > 0.0 && raw_dur < 10_000.0 {
        (raw_dur * 1000.0) as u64
    } else {
        raw_dur.max(0.0) as u64
    };
    let raw_pos = lines[5].trim().replace(',', ".").parse::<f64>().unwrap_or(0.0);
    let position_ms = (raw_pos.max(0.0) * 1000.0) as u64;
    let artwork_url = lines[6].trim().to_owned();
    let raw_id = lines[7].trim();
    let track_id = raw_id
        .strip_prefix("spotify:track:")
        .or_else(|| raw_id.rsplit(':').next())
        .unwrap_or(raw_id)
        .to_owned();
    let shuffling = lines[8].trim().eq_ignore_ascii_case("true");
    let repeating = lines[9].trim().eq_ignore_ascii_case("true");
    let link = if !track_id.is_empty() {
        if settings_model::get_or("plugins.MusicControls.useSpotifyUris", false) {
            format!("spotify:track:{track_id}")
        } else {
            format!("https://open.spotify.com/track/{track_id}")
        }
    } else {
        String::new()
    };

    let artwork_asset = resolve_artwork_asset(&artwork_url);
    if !SPOTIFY_OK_LOGGED.swap(true, Ordering::AcqRel) {
        crate::log(&format!(
            "MusicControls: detected Spotify track \"{title}\" by {artist} (art={})",
            artwork_asset.is_some()
        ));
    }
    let title_label = intern(&truncate_chars(&title, 26));
    let artist_label = if artist.is_empty() {
        ""
    } else {
        intern(&truncate_chars(&artist, 30))
    };
    let album_label = if album.is_empty() {
        ""
    } else {
        intern(&truncate_chars(&album, 30))
    };
    let dur_label = mm_ss_label(duration_ms);
    Some(MusicPlayerState {
        service: "Spotify".to_owned(),
        track_id,
        title,
        artist,
        album,
        title_label,
        artist_label,
        album_label,
        dur_label,
        link,
        artwork_asset,
        playing: state_str == "playing",
        position_ms,
        duration_ms,
        updated_at: Instant::now(),
        shuffling,
        repeating,
    })
}

#[cfg(target_os = "macos")]
fn resolve_artwork_asset(url: &str) -> Option<&'static str> {
    if !url.starts_with("https://") {
        return None;
    }
    {
        let guard = ARTWORK_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = guard.as_ref().and_then(|m| m.get(url).copied()) {
            return Some(cached);
        }
    }
    let bytes = crate::plugin_api::badges::recognition::download(url)?;
    if bytes.is_empty() {
        return None;
    }
    let hash = fnv1a_64(FNV1A_64_OFFSET, url.as_bytes());
    let ext = if bytes.starts_with(b"\x89PNG") { "png" } else { "jpg" };
    let path = intern(&format!("equicord/music/art-{hash:016x}.{ext}"));
    crate::components::artwork::add(path, Vec::leak(bytes));
    let mut guard = ARTWORK_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if map.len() >= 64 {
        map.clear();
    }
    map.insert(url.to_owned(), path);
    Some(path)
}

fn ensure_spotify_poller() {
    #[cfg(target_os = "macos")]
    {
        if SPOTIFY_POLLER_STARTED.swap(true, Ordering::AcqRel) {
            return;
        }
        std::thread::spawn(|| {
            loop {
                let enabled = settings_model::get_or("plugins.MusicControls.enabled", false)
                    && (settings_model::get_or("plugins.MusicControls.showSpotifyControls", false)
                        || settings_model::get_or("plugins.MusicControls.showSpotifyLyrics", false));
                if !enabled {
                    if let Ok(mut g) = SPOTIFY_STATE.lock() {
                        *g = None;
                    }
                    std::thread::sleep(Duration::from_millis(2000));
                    continue;
                }
                let next = poll_spotify_macos();
                let playing = next.as_ref().is_some_and(|t| t.playing);
                MUSIC_PLAYING.store(playing, Ordering::Release);
                let sleep_ms = if next.is_some() { 2000 } else { 3000 };
                let changed = if let Ok(mut g) = SPOTIFY_STATE.lock() {
                    let diff = g.as_ref().map(|t| (&t.track_id, t.playing, t.shuffling, t.repeating))
                        != next
                            .as_ref()
                            .map(|t| (&t.track_id, t.playing, t.shuffling, t.repeating));
                    *g = next;
                    diff
                } else {
                    false
                };
                if changed {
                    request_main_thread_redraw();
                }
                std::thread::sleep(Duration::from_millis(sleep_ms));
            }
        });
    }
}

#[cfg(target_os = "macos")]
fn run_spotify_applescript(script: String) {
    std::thread::spawn(move || {
        let _ = std::process::Command::new("/usr/bin/osascript")
            .args(["-e", &script])
            .output();
        std::thread::sleep(Duration::from_millis(120));
        let refreshed = poll_spotify_macos();
        MUSIC_PLAYING.store(refreshed.as_ref().is_some_and(|t| t.playing), Ordering::Release);
        if let Ok(mut g) = SPOTIFY_STATE.lock() {
            *g = refreshed;
        }
        request_main_thread_redraw();
    });
}

fn on_music_left_click(action: &'static str, app: *mut c_void) {
    on_music_action_with_app(action, app);
}

fn on_music_seek(pct: f32, app: *mut c_void) {
    let pct = f64::from(pct.clamp(0.0, 1.0));
    let is_spotify = SPOTIFY_STATE
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|t| t.service == "Spotify"))
        .unwrap_or(false);
    if is_spotify {
        #[cfg(target_os = "macos")]
        {
            let target_sec = SPOTIFY_STATE
                .lock()
                .ok()
                .and_then(|mut g| {
                    g.as_mut().map(|t| {
                        let sec = (t.duration_ms as f64 / 1000.0) * pct;
                        t.position_ms = (sec * 1000.0) as u64;
                        t.updated_at = Instant::now();
                        sec
                    })
                })
                .unwrap_or(0.0);
            run_spotify_applescript(format!(
                r#"tell application "Spotify" to set player position to {target_sec:.2}"#
            ));
            Gpui::notify_current_view(app);
            return;
        }
    }
    crate::bridge::dispatch_event("equicord:music-action", json!({ "action": format!("seek:{pct:.3}") }));
    Gpui::notify_current_view(app);
}

fn on_music_action_with_app(action: &'static str, app: *mut c_void) {
    let is_spotify = SPOTIFY_STATE
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|t| t.service == "Spotify"))
        .unwrap_or(false);

    if is_spotify {
        #[cfg(target_os = "macos")]
        {
            match action {
                "music:open" => {
                    let link = SPOTIFY_STATE
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().map(|t| t.link.clone()))
                        .unwrap_or_default();
                    if !link.is_empty() {
                        let _ = crate::plugins::natives::call("openExternal", &json!([link]));
                    }
                    return;
                }
                "music:playpause" => {
                    if let Ok(mut g) = SPOTIFY_STATE.lock()
                        && let Some(t) = g.as_mut()
                    {
                        let extra = if t.playing {
                            t.updated_at.elapsed().as_millis() as u64
                        } else {
                            0
                        };
                        t.position_ms = (t.position_ms + extra).min(t.duration_ms.max(t.position_ms));
                        t.updated_at = Instant::now();
                        t.playing = !t.playing;
                    }
                    run_spotify_applescript(r#"tell application "Spotify" to playpause"#.to_owned());
                }
                "music:next" => {
                    run_spotify_applescript(r#"tell application "Spotify" to next track"#.to_owned());
                }
                "music:prev" => {
                    let restart_if_gt_3s =
                        settings_model::get_or("plugins.MusicControls.previousButtonRestartsTrack", true);
                    let pos_ms = SPOTIFY_STATE
                        .lock()
                        .ok()
                        .and_then(|g| {
                            g.as_ref().map(|t| {
                                t.position_ms
                                    + if t.playing {
                                        t.updated_at.elapsed().as_millis() as u64
                                    } else {
                                        0
                                    }
                            })
                        })
                        .unwrap_or(0);
                    if restart_if_gt_3s && pos_ms > 3000 {
                        if let Ok(mut g) = SPOTIFY_STATE.lock()
                            && let Some(t) = g.as_mut()
                        {
                            t.position_ms = 0;
                            t.updated_at = Instant::now();
                        }
                        run_spotify_applescript(r#"tell application "Spotify" to set player position to 0"#.to_owned());
                    } else {
                        run_spotify_applescript(r#"tell application "Spotify" to previous track"#.to_owned());
                    }
                }
                "music:shuffle" => {
                    let next = SPOTIFY_STATE
                        .lock()
                        .ok()
                        .and_then(|mut g| {
                            g.as_mut().map(|t| {
                                t.shuffling = !t.shuffling;
                                t.shuffling
                            })
                        })
                        .unwrap_or(false);
                    run_spotify_applescript(format!(
                        r#"tell application "Spotify" to set shuffling to {}"#,
                        if next { "true" } else { "false" }
                    ));
                }
                "music:repeat" => {
                    let next = SPOTIFY_STATE
                        .lock()
                        .ok()
                        .and_then(|mut g| {
                            g.as_mut().map(|t| {
                                t.repeating = !t.repeating;
                                t.repeating
                            })
                        })
                        .unwrap_or(false);
                    run_spotify_applescript(format!(
                        r#"tell application "Spotify" to set repeating to {}"#,
                        if next { "true" } else { "false" }
                    ));
                }
                _ => {}
            }
            Gpui::notify_current_view(app);
            return;
        }
    }

    let cmd = action.strip_prefix("music:").unwrap_or(action);
    crate::bridge::dispatch_event("equicord:music-action", json!({ "action": cmd }));
    Gpui::notify_current_view(app);
}

// ---------------------------------------------------------------------------
// 1:1 MusicControls player card + GameActivityToggle right-click popover
// ---------------------------------------------------------------------------

fn render_music_control_btn(
    g: &Gpui,
    action: &'static str,
    icon: &'static str,
    icon_size: f32,
    color: [f32; 4],
    bg: Option<[f32; 4]>,
) -> Div {
    let glyph = g.hover_icon(icon, icon_size, color, [0.0, 0.0, 1.0, 1.0]);
    let btn = g.style(g.flex(g.div()), |style| {
        style.px::<2>(style.layout.size, 30.0);
        style.flex_shrink(0.0);
        style.put(style.layout.align_items, 4u8); // Center
        style.put(style.layout.justify_content, 4u8); // Center
        style.px::<4>(style.layout.corner_radii, 6.0);
        if let Some(bg) = bg {
            style.background(bg);
        }
    });
    let btn = g.hover_background(btn, [0.0, 0.0, 1.0, 0.10]);
    let btn = g.attach_left_click(btn, action, on_music_left_click);
    g.child(btn, glyph)
}

fn render_lyrics_strip(g: &Gpui, line: &'static str) -> Div {
    let strip = g.style(g.flex(g.div()), |style| {
        style.width(1.0);
        style.px::<1>(style.layout.padding, 6.0);
        style.px::<1>(style.layout.padding + 8, 10.0);
        style.px::<1>(style.layout.padding + 16, 6.0);
        style.px::<1>(style.layout.padding + 24, 10.0);
        style.px::<2>(style.layout.gap, 6.0);
        style.put(style.layout.align_items, 4u8); // Center
        style.put(style.layout.justify_content, 4u8); // Center
        style.background([0.0, 0.0, 0.02, 1.0]);
        style.border();
        style.px::<4>(style.layout.corner_radii, 8.0);
    });
    let note = g.hover_icon("icons/Music.svg", 13.0, [0.0, 0.0, 0.72, 1.0], [0.0, 0.0, 0.90, 1.0]);
    let txt = g.style(g.text(line, 12.0, 500.0, [0.0, 0.0, 0.90, 1.0]), |style| {
        style.flex_shrink(1.0);
        style.px::<1>(style.layout.min_size, 0.0);
        style.put(style.layout.overflow, [2u8; 2]);
    });
    g.child(g.child(strip, note), txt)
}

fn active_music_track() -> Option<ActiveTrack> {
    if !settings_model::get_or("plugins.MusicControls.enabled", false) {
        return None;
    }
    let show_spotify_controls = settings_model::get_or("plugins.MusicControls.showSpotifyControls", false);
    let show_spotify_lyrics = settings_model::get_or("plugins.MusicControls.showSpotifyLyrics", false);
    let show_tidal_controls = settings_model::get_or("plugins.MusicControls.showTidalControls", false);
    let show_tidal_lyrics = settings_model::get_or("plugins.MusicControls.showTidalLyrics", false);

    if !show_spotify_controls && !show_spotify_lyrics && !show_tidal_controls && !show_tidal_lyrics {
        return None;
    }
    if show_spotify_controls || show_spotify_lyrics {
        ensure_spotify_poller();
    }

    let spotify = if show_spotify_controls || show_spotify_lyrics {
        SPOTIFY_STATE.lock().ok().and_then(|g| g.clone())
    } else {
        None
    };
    let external = EXTERNAL_MUSIC_STATE.lock().ok().and_then(|g| g.clone());
    let track = spotify.or_else(|| {
        external.filter(|t| {
            if t.service == "Tidal" {
                show_tidal_controls || show_tidal_lyrics
            } else {
                show_spotify_controls || show_spotify_lyrics
            }
        })
    })?;

    let is_tidal = track.service == "Tidal";
    let show_player = if is_tidal {
        show_tidal_controls
    } else {
        show_spotify_controls
    };
    let show_lyrics = if is_tidal {
        show_tidal_lyrics
    } else {
        show_spotify_lyrics
    };
    Some((track, show_player, show_lyrics))
}

fn build_music_player_div(g: &Gpui, track: MusicPlayerState, show_player: bool, show_lyrics: bool) -> Div {
    let is_tidal = track.service == "Tidal";

    let lyrics_above = settings_model::value("plugins.MusicControls.lyricsPosition")
        .and_then(|v| v.as_str().map(|s| s == "above"))
        .unwrap_or(false);
    let show_note = settings_model::get_or("plugins.MusicControls.showMusicNoteOnNoLyrics", true);
    let hover_controls = settings_model::get_or("plugins.MusicControls.hoverControls", false);
    ensure_music_icons();
    MUSIC_PLAYING.store(track.playing, Ordering::Release);
    ensure_music_ticker();

    let (controls_anim, is_animating) = if !hover_controls {
        (1.0f32, false)
    } else if let Ok(guard) = MUSIC_HOVER_ANIM.lock() {
        match *guard {
            Some(anim) => anim.sample(),
            None => (
                if MUSIC_CARD_HOVERED.load(Ordering::Acquire) {
                    1.0
                } else {
                    0.0
                },
                false,
            ),
        }
    } else {
        (
            if MUSIC_CARD_HOVERED.load(Ordering::Acquire) {
                1.0
            } else {
                0.0
            },
            false,
        )
    };
    MUSIC_ANIMATING.store(is_animating, Ordering::Release);

    let lyric_line: Option<&'static str> = if show_lyrics {
        let l = LYRICS_STATE.lock().ok().and_then(|guard| {
            guard
                .as_ref()
                .filter(|s| s.track_id.is_empty() || s.track_id == track.track_id)
                .map(|s| s.line_label)
        });
        l.or_else(|| show_note.then_some("♪"))
    } else {
        None
    };

    // Float flush directly above `UserPanels` (`bottom: 100%`, same exact left/right width as
    // Phoenix's `justjxke` account bar underneath).
    let mut wrapper = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.put(style.layout.position, 1u8); // Absolute
        style.put(style.layout.inset + 16, (u64::from(1.0f32.to_bits()) << 32) | 2); // bottom: 100%
        style.px::<1>(style.layout.inset + 24, 0.0); // left: 0
        style.px::<1>(style.layout.inset + 8, 0.0); // right: 0
        style.width(1.0);
        style.px::<2>(style.layout.gap, 4.0);
        style.flex_shrink(0.0);
    });
    wrapper = g.block_mouse(wrapper);

    if lyrics_above && let Some(line) = lyric_line {
        wrapper = g.child(wrapper, render_lyrics_strip(g, line));
    }

    if show_player {
        let extra_ms = if track.playing {
            track.updated_at.elapsed().as_millis() as u64
        } else {
            0
        };
        let pos_ms = (track.position_ms + extra_ms).min(track.duration_ms.max(track.position_ms));
        let progress = if track.duration_ms > 0 {
            (pos_ms as f32 / track.duration_ms as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };

        // 1:1 dark OLED player card docked flush above the account bar (matches Discord Stable).
        let mut card = g.style(g.flex_col(g.flex(g.div())), |style| {
            style.width(1.0);
            style.px::<1>(style.layout.padding, 10.0); // top
            style.px::<1>(style.layout.padding + 8, 12.0); // right
            style.px::<1>(style.layout.padding + 16, 8.0); // bottom
            style.px::<1>(style.layout.padding + 24, 12.0); // left
            style.px::<2>(style.layout.gap, 8.0);
            // Rounded top corners (10px), flush bottom edge (0px) sitting directly on account bar.
            style.put(
                style.layout.corner_radii,
                [
                    u64::from(10.0f32.to_bits()) << 32,
                    u64::from(10.0f32.to_bits()) << 32,
                    0u64,
                    0u64,
                ],
            );
            style.background([0.0, 0.0, 0.02, 1.0]);
            style.border();
        });
        if hover_controls {
            card = g.attach_hover_state(card, &MUSIC_CARD_HOVERED, on_music_card_hover);
        }

        // Row 1: 44x44 rounded Album Art + Title / Artist / Album
        let art_box = if let Some(asset) = track.artwork_asset {
            g.rounded_image_with_radius(asset, 44.0, 4.0)
        } else {
            let fallback_icon = g.hover_icon(
                if is_tidal {
                    "icons/Music.svg"
                } else {
                    "icons/SpotifyBrand.svg"
                },
                24.0,
                if is_tidal {
                    [0.0, 0.0, 0.85, 1.0]
                } else {
                    [0.39, 0.65, 0.48, 1.0]
                },
                [0.0, 0.0, 1.0, 1.0],
            );
            let box_div = g.style(g.flex(g.div()), |style| {
                style.px::<2>(style.layout.size, 44.0);
                style.flex_shrink(0.0);
                style.put(style.layout.align_items, 4u8);
                style.put(style.layout.justify_content, 4u8);
                style.px::<4>(style.layout.corner_radii, 4.0);
                style.background([0.65, 0.08, 0.14, 1.0]);
            });
            g.child(box_div, fallback_icon)
        };
        let art_wrap = g.style(g.div(), |style| {
            style.px::<2>(style.layout.size, 44.0);
            style.flex_shrink(0.0);
        });
        let art_slot = g.child(
            g.attach_left_click(art_wrap, "music:open", on_music_left_click),
            art_box,
        );

        let mut info = g.style(g.flex_col(g.flex(g.div())), |style| {
            style.flex_grow(1.0);
            style.flex_shrink(1.0);
            style.px::<1>(style.layout.min_size, 0.0);
            style.px::<2>(style.layout.gap, 1.0);
            style.put(style.layout.overflow, [2u8; 2]);
        });
        info = g.child(info, g.text(track.title_label, 13.5, 700.0, [0.0, 0.0, 1.0, 1.0]));
        if !track.artist_label.is_empty() {
            info = g.child(info, g.text(track.artist_label, 12.0, 400.0, [0.0, 0.0, 0.80, 1.0]));
        }
        if !track.album_label.is_empty() {
            info = g.child(info, g.text(track.album_label, 12.0, 400.0, [0.0, 0.0, 0.72, 1.0]));
        }

        let top_row = g.style(g.flex(g.div()), |style| {
            style.width(1.0);
            style.px::<2>(style.layout.gap, 10.0);
            style.put(style.layout.align_items, 4u8); // Center
        });
        card = g.child(card, g.child(g.child(top_row, art_slot), info));

        // Row 2: Scrubber Progress Bar + Timestamps (`00:10` .. `02:16`)
        let percent_len = |fraction: f32| (u64::from(fraction.to_bits()) << 32) | 2;
        let rail = g.style(g.div(), |style| {
            style.width(1.0);
            style.px::<1>(style.layout.size + 8, 4.0);
            style.px::<4>(style.layout.corner_radii, 2.0);
            style.background([0.65, 0.06, 0.25, 1.0]);
        });
        let fill = g.style(g.div(), |style| {
            style.put(style.layout.position, 1u8);
            style.px::<1>(style.layout.inset, 5.0); // top
            style.px::<1>(style.layout.inset + 24, 0.0); // left
            style.put(style.layout.size, percent_len(progress));
            style.px::<1>(style.layout.size + 8, 4.0);
            style.px::<4>(style.layout.corner_radii, 2.0);
            style.background([0.653, 0.86, 0.65, 1.0]); // Blurple progress bar
        });
        // Position the 12px scrubber knob via proportional flex spacers across the full bar width
        // so 0% sits flush at the left edge and 100% sits flush at the right edge at any sidebar width.
        let left_spacer = g.style(g.div(), |style| {
            style.px::<1>(style.layout.min_size, 0.0);
            style.flex_grow(progress);
            style.flex_shrink(1.0);
        });
        let knob = g.style(g.div(), |style| {
            style.px::<2>(style.layout.size, 12.0);
            style.flex_shrink(0.0);
            style.px::<4>(style.layout.corner_radii, 6.0);
            style.background([0.0, 0.0, 1.0, 1.0]); // White scrubber knob
        });
        let right_spacer = g.style(g.div(), |style| {
            style.px::<1>(style.layout.min_size, 0.0);
            style.flex_grow((1.0 - progress).max(0.0));
            style.flex_shrink(1.0);
        });
        let knob_track = g.style(g.flex(g.div()), |style| {
            style.put(style.layout.position, 1u8);
            style.px::<4>(style.layout.inset, 0.0);
            style.width(1.0);
            style.px::<1>(style.layout.size + 8, 14.0);
            style.put(style.layout.align_items, 4u8);
        });
        let knob_track = g.child(g.child(g.child(knob_track, left_spacer), knob), right_spacer);

        let bar_wrap = g.style(g.flex(g.div()), |style| {
            style.width(1.0);
            style.px::<1>(style.layout.size + 8, 14.0);
            style.put(style.layout.align_items, 4u8);
        });
        let bar_wrap = g.attach_seek_bar(bar_wrap, on_music_seek);
        let bar_wrap = g.child(g.child(g.child(bar_wrap, rail), fill), knob_track);

        let times = g.style(g.flex(g.div()), |style| {
            style.width(1.0);
            style.put(style.layout.justify_content, 6u8); // SpaceBetween
            style.put(style.layout.align_items, 4u8);
        });
        let times = g.child(
            g.child(times, g.text(mm_ss_label(pos_ms), 11.0, 500.0, [0.0, 0.0, 0.85, 1.0])),
            g.text(track.dur_label, 11.0, 500.0, [0.0, 0.0, 0.85, 1.0]),
        );
        let progress_col = g.child(g.child(g.stack(2.0), bar_wrap), times);
        card = g.child(card, progress_col);

        // Row 3: Shuffle / Previous / Play-Pause / Next / Repeat — smoothly slides open/closed
        // (180ms ease-out cubic height + opacity) when hovering anywhere on the card.
        if controls_anim > 0.01 {
            let mut ctrls = g.style(g.flex(g.div()), |style| {
                style.width(1.0);
                style.px::<2>(style.layout.gap, 12.0);
                style.put(style.layout.justify_content, 4u8); // Center
                style.put(style.layout.align_items, 4u8);
                if controls_anim < 0.999 {
                    style.px::<1>(style.layout.size + 8, 34.0 * controls_anim);
                    style.put(style.layout.overflow, [2u8; 2]); // Clip smoothly while sliding
                    style.put(style.layout.opacity, 1u32);
                    style.put(style.layout.opacity + 4, controls_anim);
                } else {
                    style.px::<1>(style.layout.size + 8, 34.0);
                }
            });
            let active_green = [0.39, 0.65, 0.48, 1.0];
            let active_green_bg = Some([0.39, 0.32, 0.14, 1.0]);
            let idle_col = [0.0, 0.0, 0.78, 1.0];
            let white = [0.0, 0.0, 0.96, 1.0];

            ctrls = g.child(
                ctrls,
                render_music_control_btn(
                    g,
                    "music:shuffle",
                    ICON_SHUFFLE,
                    18.0,
                    if track.shuffling { active_green } else { idle_col },
                    if track.shuffling { active_green_bg } else { None },
                ),
            );
            ctrls = g.child(
                ctrls,
                render_music_control_btn(g, "music:prev", ICON_PREV, 20.0, idle_col, None),
            );
            ctrls = g.child(
                ctrls,
                render_music_control_btn(
                    g,
                    "music:playpause",
                    if track.playing {
                        "icons/Pause.svg"
                    } else {
                        "icons/Play.svg"
                    },
                    20.0,
                    white,
                    None,
                ),
            );
            ctrls = g.child(
                ctrls,
                render_music_control_btn(g, "music:next", ICON_NEXT, 20.0, idle_col, None),
            );
            ctrls = g.child(
                ctrls,
                render_music_control_btn(
                    g,
                    "music:repeat",
                    ICON_REPEAT,
                    18.0,
                    if track.repeating { active_green } else { idle_col },
                    if track.repeating { active_green_bg } else { None },
                ),
            );
            card = g.child(card, ctrls);
        }

        wrapper = g.child(wrapper, card);
    }

    if !lyrics_above && let Some(line) = lyric_line {
        wrapper = g.child(wrapper, render_lyrics_strip(g, line));
    }

    wrapper
}

fn on_user_area_right_click(arg: &'static str, app: *mut c_void) {
    let mut parts = arg.splitn(3, '\x1f');
    let (Some(slot), Some(owner), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
        return;
    };
    if owner == "GameActivityToggle" {
        let now_open = !GAME_ACTIVITY_MENU_OPEN.load(Ordering::Acquire);
        GAME_ACTIVITY_MENU_OPEN.store(now_open, Ordering::Release);
        crate::bridge::dispatch_event(
            "equicord:extension-context",
            json!({ "slot": slot, "owner": owner, "id": id, "open": now_open }),
        );
        Gpui::notify_current_view(app);
    } else {
        crate::bridge::dispatch_event(
            "equicord:extension-context",
            json!({ "slot": slot, "owner": owner, "id": id }),
        );
    }
}

fn dismiss_game_activity_menu(app: *mut c_void) {
    if GAME_ACTIVITY_MENU_OPEN.swap(false, Ordering::AcqRel) {
        Gpui::notify_current_view(app);
    }
}

fn on_spotify_share_click(_arg: &'static str, app: *mut c_void) {
    let next = !SPOTIFY_SHARE_ENABLED.load(Ordering::Acquire);
    SPOTIFY_SHARE_ENABLED.store(next, Ordering::Release);
    GAME_ACTIVITY_MENU_OPEN.store(false, Ordering::Release);
    crate::bridge::dispatch_event(
        "equicord:extension-action",
        json!({
            "slot": "user_area",
            "owner": "GameActivityToggle",
            "id": "game-activity-toggle",
            "action": "toggle-spotify",
            "value": if next { "true" } else { "false" },
        }),
    );
    Gpui::notify_current_view(app);
}

fn render_game_activity_popover(g: &Gpui) -> Div {
    let checked = SPOTIFY_SHARE_ENABLED.load(Ordering::Acquire);

    // Checkbox matching Discord Stable's `"Share Spotify Activity [ ]"` right-click popover.
    let checkbox = g.style(g.flex(g.div()), |style| {
        style.px::<2>(style.layout.size, 20.0);
        style.flex_shrink(0.0);
        style.put(style.layout.align_items, 4u8);
        style.put(style.layout.justify_content, 4u8);
        style.px::<4>(style.layout.corner_radii, 4.0);
        if checked {
            style.background([0.653, 0.86, 0.65, 1.0]);
        } else {
            style.border();
        }
    });
    let checkbox = if checked {
        let tick = g.hover_icon(
            "icons/CheckmarkSmallBold.svg",
            14.0,
            [0.0, 0.0, 1.0, 1.0],
            [0.0, 0.0, 1.0, 1.0],
        );
        g.child(checkbox, tick)
    } else {
        checkbox
    };

    let row_inner = g.style(g.flex(g.div()), |style| {
        style.width(1.0);
        style.px::<1>(style.layout.padding, 9.0);
        style.px::<1>(style.layout.padding + 8, 12.0);
        style.px::<1>(style.layout.padding + 16, 9.0);
        style.px::<1>(style.layout.padding + 24, 12.0);
        style.px::<2>(style.layout.gap, 12.0);
        style.put(style.layout.align_items, 4u8);
        style.put(style.layout.justify_content, 6u8); // SpaceBetween
        style.px::<4>(style.layout.corner_radii, 6.0);
        style.background([0.65, 0.07, 0.14, 0.98]);
    });
    let row_inner = g.hover_background(row_inner, [0.65, 0.09, 0.22, 1.0]);
    let row_inner = g.attach_left_click(row_inner, "gat:toggle-spotify", on_spotify_share_click);
    let label = g.text("Share Spotify Activity", 14.0, 500.0, [0.0, 0.0, 0.96, 1.0]);
    let item = g.child(g.child(row_inner, label), checkbox);

    let card = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.put(style.layout.position, 1u8);
        style.px::<1>(style.layout.inset + 16, 62.0); // bottom: directly above account bar
        style.px::<1>(style.layout.inset + 8, 12.0); // right
        style.px::<1>(style.layout.size, 236.0);
        style.px::<4>(style.layout.padding, 6.0);
        style.px::<4>(style.layout.corner_radii, 10.0);
        style.background([0.66, 0.08, 0.07, 0.99]);
        style.border();
    });
    g.child(card, item)
}

/// Appends any active above-panel cards (`MusicControls` Spotify/Tidal player + synced lyrics)
/// and the floating `GameActivityToggle` right-click `"Share Spotify Activity"` popover directly
/// onto `UserPanels`'s own live `Div` — leaving Phoenix's native `justjxke` account bar 100%
/// untouched in place.
#[cfg(target_arch = "aarch64")]
pub fn attach_user_panels_overlays(orig_any: [u64; 4], app: *mut c_void) {
    let Some((music, popover_open)) = pending_overlays(app) else {
        return;
    };
    let g = Gpui;
    if let Some((track, show_player, show_lyrics)) = music {
        let _ = g.append_to_any_div(orig_any, || build_music_player_div(&g, track, show_player, show_lyrics));
    }
    if popover_open {
        let _ = g.append_deferred_overlay_to_any_div(
            orig_any,
            || render_game_activity_popover(&g),
            Some(dismiss_game_activity_menu),
        );
    }
}

fn pending_overlays(app: *mut c_void) -> Option<(Option<ActiveTrack>, bool)> {
    if !app.is_null() {
        LAST_USER_PANELS_APP.store(app as usize, Ordering::Release);
    }
    if !gpui::is_ready() {
        return None;
    }
    let music = active_music_track();
    let popover_open = GAME_ACTIVITY_MENU_OPEN.load(Ordering::Acquire);
    (music.is_some() || popover_open).then_some((music, popover_open))
}

// ---------------------------------------------------------------------------
// Inline Mute/Deafen toolbar buttons (`equicord.ui.userArea`)
// ---------------------------------------------------------------------------

fn on_user_area_click(arg: &'static str) {
    let mut parts = arg.splitn(3, '\x1f');
    let (Some(slot), Some(owner), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
        return;
    };
    {
        let app = gpui::click_app();
        if !app.is_null() && owner == "MicLoopbackTester" {
            crate::patches::mic_loopback_tester::toggle_mic_loopback(app);
        }
    }
    let ctx = crate::plugin_api::extensions::live_context();
    let mut payload = json!({
        "slot": slot,
        "owner": owner,
        "id": id,
    });
    if ctx.channel_id != 0 {
        payload["channelId"] = json!(ctx.channel_id.to_string());
    }
    if ctx.guild_id != 0 {
        payload["guildId"] = json!(ctx.guild_id.to_string());
    }
    if ctx.user_id != 0 {
        payload["userId"] = json!(ctx.user_id.to_string());
    }
    crate::bridge::dispatch_event("equicord:extension-click", payload);
}

fn short_label(entry: &crate::plugin_api::extensions::ExtensionEntry, max_chars: usize) -> String {
    let raw = entry.meta["label"]
        .as_str()
        .or_else(|| entry.meta["text"].as_str())
        .or_else(|| entry.meta["tooltip"].as_str())
        .or_else(|| entry.meta["title"].as_str())
        .unwrap_or(&entry.id)
        .trim();
    if raw.is_empty() {
        entry.id.clone()
    } else if raw.chars().count() > max_chars {
        let mut s: String = raw.chars().take(max_chars.saturating_sub(1)).collect();
        s.push('…');
        s
    } else {
        raw.to_owned()
    }
}

fn user_area_row(g: &Gpui) -> Option<Div> {
    let entries = crate::plugin_api::extensions::visible_by_priority("user_area");
    if entries.is_empty() {
        return None;
    }

    let mut row = g.style(g.flex(g.div()), |style| {
        style.px::<2>(style.layout.gap, 4.0);
        style.put(style.layout.align_items, 4u8); // Center
    });

    for entry in entries.iter().take(MAX_USER_AREA_BUTTONS) {
        row = g.child(row, user_area_button(g, entry));
    }
    Some(row)
}

fn user_area_button(g: &Gpui, entry: &crate::plugin_api::extensions::ExtensionEntry) -> Div {
    if entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
        let owner = intern(&entry.owner);
        let id = intern(&entry.id);
        return crate::components::settings::tabs::plugins::render_extension_node(
            g,
            "user_area",
            owner,
            id,
            &entry.meta["node"],
        );
    }
    let arg = intern(&format!("user_area\x1f{}\x1f{}", entry.owner, entry.id));
    let icon = g.valid_icon(&entry.meta).map(intern);
    let show_label = entry.meta["showLabel"].as_bool().unwrap_or(false);
    let slashed = entry.meta["slash"].as_bool().unwrap_or(false);
    let has_context_menu = entry.meta["contextMenu"].as_bool().unwrap_or(false);
    let disabled = entry.meta["disabled"].as_bool().unwrap_or(false);
    let click: fn(&'static str) = if disabled { |_| {} } else { on_user_area_click };
    let btn = if let (Some(icon_path), false) = (icon, show_label) {
        let tooltip = intern(&short_label(entry, 32));
        let (color, hover, bg) = Gpui::slot_icon_colors(&entry.meta);
        let danger = DANGER.load(Ordering::Relaxed);
        let (color, hover) = if entry.meta["redGlow"].as_bool() == Some(true) && danger != 0 {
            let (h, s, l, a) = crate::components::theme_engine::rgba_u32_to_hsl(danger);
            let red = [h / 360.0, s, l, f32::from(a) / 255.0];
            (red, red)
        } else {
            (color, hover)
        };
        let (icon_path, slashed) = match (entry.owner.as_str(), icon_path, slashed) {
            ("GameActivityToggle", "icons/GameController.svg", true) => {
                (crate::components::artwork::GAME_CONTROLLER_SLASH, false)
            }
            ("GameActivityToggle", "icons/GameController.svg", false) => {
                (crate::components::artwork::GAME_CONTROLLER, false)
            }
            _ => (icon_path, slashed),
        };
        g.slot_icon_button_slashed(
            arg, tooltip, icon_path, slashed, 32.0, 20.0, 6.0, color, hover, bg, click,
        )
    } else {
        let label = intern(&short_label(entry, 16));
        let variant = Gpui::slot_button_variant(&entry.meta);
        g.button_for_icon(g.div(), arg, label, variant, 0, icon, click)
    };
    if disabled {
        g.style(btn, |style| {
            style.put(style.layout.opacity, 1u32);
            style.put(style.layout.opacity + 4, 0.5f32);
        })
    } else if has_context_menu {
        g.attach_right_click(btn, arg, on_user_area_right_click)
    } else {
        btn
    }
}

extern "C" fn eq_user_area_post(out: *mut [[u64; 4]; 2]) {
    if out.is_null() || !gpui::is_ready() {
        return;
    }
    // SAFETY: `out` holds the initialized `(AnyElement, AnyElement)` pair (Mute, Deafen) written by original.
    let first = unsafe { (*out)[0] };
    if first[0] == 0 {
        return;
    }
    let g = Gpui;
    let Some(row) = user_area_row(&g) else {
        return;
    };
    let row = g.push_any(row, first);
    // SAFETY: `first` was moved into `row`; `into_any` replaces `(*out)[0]` while preserving `(*out)[1]`.
    g.into_any(row, unsafe { (*out)[0].as_mut_ptr().cast() });
}

#[repr(C)]
struct Hosted {
    drop: *const (),
    size: usize,
    align: usize,
    entity: *const (),
    empty: *const (),
    send: *const (),
    update: *const (),
    render: *const (),
    cached: *const (),
    styled: *const (),
}

// SAFETY: the table holds only function addresses and is never written.
unsafe impl Sync for Hosted {}

static HOSTED: Hosted = Hosted {
    drop: hosted_ignore as *const (),
    size: 8,
    align: 8,
    entity: eq_hosted_entity as *const (),
    empty: eq_hosted_empty as *const (),
    send: hosted_ignore as *const (),
    update: hosted_ignore as *const (),
    #[cfg(target_arch = "x86_64")]
    render: hosted_render as *const (),
    #[cfg(target_arch = "aarch64")]
    render: eq_hosted_render as *const (),
    cached: eq_hosted_cached as *const (),
    styled: hosted_styled as *const (),
};

extern "C" fn hosted_ignore() {}

extern "C" fn hosted_styled() -> bool {
    false
}

#[cfg(target_arch = "x86_64")]
extern "C" fn eq_hosted_empty(out: *mut u64) -> *mut u64 {
    // SAFETY: `out` is the slot the caller hands in for the returned value.
    unsafe { out.write(u64::MAX) };
    out
}

#[cfg(target_arch = "x86_64")]
extern "C" fn eq_hosted_cached(out: *mut u32) -> *mut u32 {
    // SAFETY: `out` is the slot the caller hands in for the returned Option.
    unsafe { out.write(0) };
    out
}

extern "C" fn hosted_render(out: *mut u64, index: *const usize, _: *mut u8, _: usize) -> *mut u64 {
    // SAFETY: `out` is the renderer's Option<AnyElement> slot and `index` the data of an Rc `add_plugin_buttons` made.
    let index = unsafe {
        out.write(0);
        index.read()
    };
    let _ = std::panic::catch_unwind(|| {
        if !gpui::is_ready() {
            return;
        }
        let g = Gpui;
        if let Some(entry) = crate::plugin_api::extensions::visible_by_priority("user_area").get(index) {
            g.into_any(user_area_button(&g, entry), out.cast());
        }
    });
    out
}

unsafe extern "C" {
    fn eq_hosted_entity();
    #[cfg(target_arch = "aarch64")]
    fn eq_hosted_empty();
    #[cfg(target_arch = "aarch64")]
    fn eq_hosted_cached();
    #[cfg(target_arch = "aarch64")]
    fn eq_hosted_render();
}

#[cfg(target_arch = "x86_64")]
core::arch::global_asm!(
    ".globl eq_hosted_entity",
    "eq_hosted_entity:",
    "    mov eax, -1",
    "    xor edx, edx",
    "    ret",
);

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_hosted_entity",
    ".p2align 2",
    "_eq_hosted_entity:",
    "    mov w0, #-1",
    "    mov w1, #0",
    "    ret",
    ".globl _eq_hosted_empty",
    ".p2align 2",
    "_eq_hosted_empty:",
    "    mov x9, #-1",
    "    str x9, [x8]",
    "    ret",
    ".globl _eq_hosted_cached",
    ".p2align 2",
    "_eq_hosted_cached:",
    "    str wzr, [x8]",
    "    ret",
    ".globl _eq_hosted_render",
    ".p2align 2",
    "_eq_hosted_render:",
    "    mov x3, x2",
    "    mov x2, x1",
    "    mov x1, x0",
    "    mov x0, x8",
    "    b {render}",
    render = sym hosted_render,
);

fn add_plugin_buttons(parent: &mut usize) {
    let Some(inline) = INLINE.get().filter(|_| gpui::is_ready()) else {
        return;
    };
    let count = crate::plugin_api::extensions::visible_by_priority("user_area")
        .len()
        .min(MAX_USER_AREA_BUTTONS);
    // SAFETY: make_mut and push are the ones the account row's child call makes, the Rc is laid out like
    // Phoenix's Rc<dyn _> with our table, and Phoenix frees it with its own allocator.
    unsafe {
        let make_mut: extern "C" fn(*mut usize) -> *mut u8 = core::mem::transmute(inline.make_mut);
        let push: extern "C" fn(*mut u8, *const [usize; 4]) = core::mem::transmute(inline.push);
        for index in 0..count {
            let rc = gpui::allocate(8, 24).cast::<[usize; 3]>();
            if rc.is_null() {
                return;
            }
            rc.write([1, 1, index]);
            push(
                make_mut(parent),
                &[4, rc as usize, &HOSTED as *const Hosted as usize, 0],
            );
        }
    }
}

extern "C-unwind" fn control_detour(index: usize, a: usize, b: usize, c: usize) -> usize {
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(usize, usize, usize, usize) -> usize =
        unsafe { core::mem::transmute(CONTROL_TRAMP.load(Ordering::Acquire)) };
    let offset = DANGER_OFFSET.load(Ordering::Relaxed);
    if offset != 0 && b != 0 {
        // SAFETY: the account control takes the theme it colors its icons from as its third argument, and
        // `offset` is the danger color field it reads from that theme.
        DANGER.store(
            unsafe { ((b + offset) as *const u32).read_unaligned() },
            Ordering::Relaxed,
        );
    }
    let control = original(index, a, b, c);
    if index as u8 == 0 {
        MUTE.store(control, Ordering::Release);
    }
    control
}

extern "C-unwind" fn child_detour(mut parent: usize, child: usize) -> usize {
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(usize, usize) -> usize =
        unsafe { core::mem::transmute(CHILD_TRAMP.load(Ordering::Acquire)) };
    if child != 0
        && MUTE
            .compare_exchange(child, 0, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
    {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| add_plugin_buttons(&mut parent)));
    }
    original(parent, child)
}

fn install_inline(image: &Image) -> Result<Inline, String> {
    use crate::utils::arguments::forwards;
    let inline = locate_inline(image)?;
    forwards(image, inline.control, 4).map_err(|refusal| refusal.describe("the account control"))?;
    forwards(image, inline.child, 2).map_err(|refusal| refusal.describe("the account row child"))?;
    let hooks = [
        (inline.control, control_detour as *const () as usize, &CONTROL_TRAMP),
        (inline.child, child_detour as *const () as usize, &CHILD_TRAMP),
    ];
    // SAFETY: `control` builds one account control by index and returns its element, `child` adds an element
    // to another and returns it, and each detour forwards the arguments its target reads.
    unsafe { crate::utils::hook::Hook::install_all(&hooks) }
        .map_err(|(at, err)| format!("account row hook at {:#x} failed: {err}", at - image.base))?;
    let _ = INLINE.set(inline);
    Ok(inline)
}

#[cfg(target_arch = "x86_64")]
type Pair = *mut [[u64; 4]; 2];

#[cfg(target_arch = "x86_64")]
#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn controls_detour(
    out: Pair,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
    h: usize,
) -> Pair {
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(Pair, usize, usize, usize, usize, usize, usize, usize) -> Pair =
        unsafe { core::mem::transmute(USER_AREA_TRAMP.load(Ordering::Acquire)) };
    original(out, a, b, c, d, e, f, h);
    eq_user_area_post(out);
    out
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn host_detour(out: *mut Div, host: *mut Div, child: usize) -> *mut Div {
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(*mut Div, *mut Div, usize) -> *mut Div =
        unsafe { core::mem::transmute(USER_AREA_TRAMP.load(Ordering::Acquire)) };
    original(out, host, child);
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if !gpui::is_ready() {
            return;
        }
        let g = Gpui;
        if let Some(hidden) = crate::patches::collapsible_ui::hidden_user_area(&g) {
            // SAFETY: the original wrote the host Div to `out`, and it moves into the hidden wrapper written back.
            unsafe { out.write_unaligned(g.child(hidden, out.read_unaligned())) };
            return;
        }
        if let Some(row) = user_area_row(&g).filter(|_| INLINE.get().is_none()) {
            // SAFETY: the original wrote the host Div to `out`, and it moves through `g.child` back into it.
            unsafe { out.write_unaligned(g.child(out.read_unaligned(), row)) };
        }
        attach_overlays(out);
    }));
    out
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn panels_child_detour(out: *mut Div, host: *mut Div, child: usize) -> *mut Div {
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(*mut Div, *mut Div, usize) -> *mut Div =
        unsafe { core::mem::transmute(PANELS_CHILD_TRAMP.load(Ordering::Acquire)) };
    original(out, host, child);
    if PANELS_CHILD_LEFT.try_update(Ordering::AcqRel, Ordering::Acquire, |left| left.checked_sub(1)) == Ok(1) {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if !gpui::is_ready() {
                return;
            }
            let g = Gpui;
            if let Some(hidden) = crate::patches::collapsible_ui::hidden_user_area(&g) {
                // SAFETY: the original wrote the Div to `out`, and it moves into the hidden wrapper written back.
                unsafe { out.write_unaligned(g.child(hidden, out.read_unaligned())) };
                return;
            }
            attach_overlays(out);
        }));
    }
    out
}

#[cfg(target_arch = "x86_64")]
fn attach_overlays(out: *mut Div) {
    let Some((music, popover_open)) = pending_overlays(core::ptr::null_mut()) else {
        return;
    };
    let g = Gpui;
    Gpui::enter_render_guard();
    // SAFETY: the original wrote the Div to `out`, and it moves out of `out` and back into it.
    let mut host = unsafe { out.read_unaligned() };
    host = g.style(host, |style| style.put(style.layout.overflow, [0u8; 2]));
    if let Some((track, show_player, show_lyrics)) = music {
        host = g.child(host, build_music_player_div(&g, track, show_player, show_lyrics));
    }
    if popover_open {
        host = g.deferred_overlay(host, render_game_activity_popover(&g), Some(dismiss_game_activity_menu));
    }
    // SAFETY: as above.
    unsafe { out.write_unaligned(host) };
    Gpui::leave_render_guard();
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn render_detour(out: usize, a: usize, b: usize, c: usize, d: usize, e: usize, f: usize) -> usize {
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(usize, usize, usize, usize, usize, usize, usize) -> usize =
        unsafe { core::mem::transmute(RENDER_TRAMP.load(Ordering::Acquire)) };
    if gpui::is_ready() {
        let window = [out, a, b, c, d, e, f][RENDER_WINDOW.load(Ordering::Relaxed)];
        Gpui::capture_user_panels_view(window as *mut c_void);
    }
    PANELS_CHILD_LEFT.store(PANELS_CHILD_CALLS.load(Ordering::Relaxed), Ordering::Release);
    original(out, a, b, c, d, e, f)
}

#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
fn render_window(image: &Image, render: usize) -> Result<usize, crate::utils::arguments::Refusal> {
    use crate::utils::arguments::{self, Refusal};
    let registers = arguments::abi(image)?.registers();
    match arguments::forwards(image, render, RENDER_ARGUMENTS) {
        Ok(()) => Ok(RENDER_ARGUMENTS - 2),
        Err(Refusal::Fewer { found, .. }) if found > registers => Ok(found - 2),
        Err(refusal) => Err(refusal),
    }
}

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    fn eq_user_area_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_user_area_entry",
    ".p2align 2",
    "_eq_user_area_entry:",
    "    stp x29, x30, [sp, #-32]!",
    "    mov x29, sp",
    "    str x19, [sp, #16]",
    "    mov x19, x8",
    "    adrp x16, {tramp}@PAGE",
    "    ldr x16, [x16, {tramp}@PAGEOFF]",
    "    blr x16",
    "    mov x0, x19",
    "    bl {post}",
    "    ldr x19, [sp, #16]",
    "    ldp x29, x30, [sp], #32",
    "    ret",
    tramp = sym USER_AREA_TRAMP,
    post = sym eq_user_area_post,
);

pub fn install(image: &Image) -> String {
    use crate::utils::hook::Hook;
    let site = match locate(image) {
        Ok(site) => site,
        Err(err) => return format!("user_area: {err}"),
    };
    let inline = match site {
        Site::Controls(_) => String::new(),
        Site::LastChild(..) => match install_inline(image) {
            Ok(inline) => {
                let danger = match locate_danger(image, inline.control) {
                    Ok(offset) => {
                        DANGER_OFFSET.store(offset, Ordering::Relaxed);
                        format!(", danger color at theme {offset:#x}")
                    }
                    Err(err) => format!(", {err}"),
                };
                format!(
                    ", plugin buttons in the account row at {:#x}{danger}",
                    inline.child - image.base
                )
            }
            Err(err) => format!(", {err}"),
        },
    };
    #[cfg(target_arch = "aarch64")]
    let (target, detour) = match site {
        Site::Controls(target) => (target, eq_user_area_entry as *const () as usize),
        Site::LastChild(target, _) => {
            return format!("user_area: no arm64 entry for the host's last child at {target:#x}{inline}");
        }
    };
    #[cfg(target_arch = "x86_64")]
    let (target, detour) = {
        let (target, detour, count) = match site {
            Site::Controls(target) => (target, controls_detour as *const () as usize, CONTROLS_ARGUMENTS),
            Site::LastChild(target, _) => (target, host_detour as *const () as usize, HOST_ARGUMENTS),
        };
        if let Err(refusal) = crate::utils::arguments::forwards(image, target, count) {
            return refusal.describe("user_area: hook target");
        }
        (target, detour)
    };
    // SAFETY: `target` is either Phoenix's account panel Mute+Deafen controls pair builder (sret
    // `(AnyElement, AnyElement)`) or the function that adds the user panels host's last child (sret `Div`).
    // The arm64 entry forwards `x0..x6` and `x8`, the x86-64 detours forward every argument the target reads.
    let hook = match unsafe { Hook::install(target, detour, &USER_AREA_TRAMP) } {
        Ok(h) => h,
        Err(err) => return format!("user_area: hook install failed at {target:#x}: {err}"),
    };
    std::mem::forget(hook);
    ensure_spotify_poller();
    let what = match site {
        Site::Controls(_) => "account panel controls",
        Site::LastChild(..) => "user panels host",
    };
    #[cfg(target_arch = "aarch64")]
    let render = "";
    #[cfg(target_arch = "x86_64")]
    let render = match site {
        Site::Controls(_) => locate_panels(image).and_then(|(child, render, calls)| {
            crate::utils::arguments::forwards(image, child, HOST_ARGUMENTS)
                .map_err(|refusal| refusal.describe("the UserPanels child"))?;
            // SAFETY: `child` adds a child to the Div the UserPanels render builds (sret `Div`), and the
            // detour forwards its three arguments.
            let hook = unsafe { Hook::install(child, panels_child_detour as *const () as usize, &PANELS_CHILD_TRAMP) }
                .map_err(|err| format!("UserPanels child hook failed at {child:#x}: {err}"))?;
            std::mem::forget(hook);
            PANELS_CHILD_CALLS.store(calls, Ordering::Relaxed);
            Ok(render)
        }),
        Site::LastChild(_, render) => Ok(render),
    };
    #[cfg(target_arch = "x86_64")]
    let render = match render {
        Ok(render) => match render_window(image, render) {
            Ok(window) => {
                RENDER_WINDOW.store(window, Ordering::Relaxed);
                // SAFETY: `render` starts the user panels render, and the detour forwards every argument the
                // check counted.
                match unsafe { Hook::install(render, render_detour as *const () as usize, &RENDER_TRAMP) } {
                    Ok(hook) => {
                        std::mem::forget(hook);
                        format!(", its render at {:#x}", render - image.base)
                    }
                    Err(err) => format!(", render hook failed at {render:#x}: {err}"),
                }
            }
            Err(refusal) => format!(", {}", refusal.describe("the user panels render")),
        },
        Err(err) => format!(", {err}"),
    };
    format!("user_area: hooked {what} at {:#x}{render}{inline}", target - image.base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::pins::{Address, Count, Index, Offset, Pins};

    #[test]
    fn time_labels_are_made_once_per_second_up_to_the_ceiling() {
        for second in 0..5000 {
            mm_ss_label(second * 1000);
        }
        let first = mm_ss_label(4_999_000);
        let again = mm_ss_label(4_999_400);
        assert_eq!(first, "83:19");
        assert!(core::ptr::eq(first, again));
        let ceiling = mm_ss_label(35_999_000);
        assert_eq!(ceiling, "599:59");
        assert!(core::ptr::eq(ceiling, mm_ss_label(36_000_000)));
        assert!(core::ptr::eq(ceiling, mm_ss_label(u64::MAX)));
        let cache = MM_SS_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(cache.as_ref().map(HashMap::len), Some(5001));
    }

    #[test]
    fn locates_user_area_hook() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_mem, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let mut pins = Pins::open(&image, "user_area");
            match locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}")) {
                Site::Controls(target) => {
                    pins.address("controls", target);
                    let panels = locate_panels(&image).ok().filter(|_| !image.arm64);
                    pins.pin("panels_child", panels.map(|(child, ..)| Address(child - image.base)));
                    pins.pin(
                        "panels_render",
                        panels.map(|(_, render, _)| Address(render - image.base)),
                    );
                    pins.pin("panels_child_calls", panels.map(|(.., calls)| Count(calls)));
                }
                Site::LastChild(target, render) => {
                    pins.address("last_child", target);
                    pins.address("render", render);
                    if !image.arm64 {
                        pins.pin("render_window", render_window(&image, render).ok().map(Index));
                    }
                    let inline = locate_inline(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
                    pins.address("account_control", inline.control);
                    pins.address("account_child", inline.child);
                    pins.address("account_make_mut", inline.make_mut);
                    pins.address("account_push", inline.push);
                    let danger =
                        locate_danger(&image, inline.control).unwrap_or_else(|err| panic!("{variable}: {err}"));
                    pins.pin("danger_color_offset", Offset(danger));
                }
            }
        }
    }

    #[test]
    fn the_x86_hook_targets_forward_their_arguments() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_mem, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let (target, count) = match locate(&image).unwrap() {
                Site::Controls(target) => {
                    if let Ok((child, render, _)) = locate_panels(&image) {
                        assert_eq!(
                            crate::utils::arguments::forwards(&image, child, 3),
                            Ok(()),
                            "{variable}"
                        );
                        assert!(render_window(&image, render).is_ok(), "{variable}");
                    }
                    (target, 8)
                }
                Site::LastChild(target, render) => {
                    assert!(render_window(&image, render).is_ok(), "{variable}");
                    let inline = locate_inline(&image).unwrap();
                    assert_eq!(
                        crate::utils::arguments::forwards(&image, inline.control, 4),
                        Ok(()),
                        "{variable}"
                    );
                    assert_eq!(
                        crate::utils::arguments::forwards(&image, inline.child, 2),
                        Ok(()),
                        "{variable}"
                    );
                    (target, 3)
                }
            };
            assert_eq!(
                crate::utils::arguments::forwards(&image, target, count),
                Ok(()),
                "{variable}"
            );
        }
    }
}
