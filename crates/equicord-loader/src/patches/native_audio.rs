use std::collections::{HashSet, VecDeque};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use iced_x86::Mnemonic;

use super::locate::{address_loads, external_callees_of, functions_referencing, read_u32, x86_body, x86_has_immediate};
use crate::utils::arm64::{self, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::Image;

static NATIVE_AUDIO_TRAMP: AtomicUsize = AtomicUsize::new(0);
static LOAD_BUNDLED_SOUND_TRAMP: AtomicUsize = AtomicUsize::new(0);
static PLAY_FLAG: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy)]
pub struct NativeAudioTargets {
    pub play_bundled_core: usize,
    pub load_bundled_sound: usize,
    pub play_flag: bool,
}

pub fn locate_native_audio(image: &Image) -> Result<NativeAudioTargets, String> {
    let voice_fns = functions_referencing(image, b"voice sound: off");
    if voice_fns.len() != 1 {
        return Err(format!("play_voice_sound not unique ({} matches)", voice_fns.len()));
    }
    let notif_fns = functions_referencing(image, b"notification sound: playing");
    if notif_fns.len() != 1 {
        return Err(format!(
            "play_notification_sound not unique ({} matches)",
            notif_fns.len()
        ));
    }
    let play_voice = *voice_fns.iter().next().unwrap();
    let play_notif = *notif_fns.iter().next().unwrap();

    let voice_c: HashSet<usize> = external_callees_of(image, play_voice).into_iter().collect();
    let notif_c: HashSet<usize> = external_callees_of(image, play_notif).into_iter().collect();
    let s0: HashSet<usize> = voice_c.intersection(&notif_c).copied().collect();

    let mut s1 = s0.clone();
    for &f in &s0 {
        for c in external_callees_of(image, f) {
            s1.insert(c);
        }
    }

    // Expand callees through tiny LLVM outlined thunks (size <= 0x40) so
    // `ensure_sound_thread` and `Sender::<Command>::send` are always reached.
    let callees_through_thunks = |func: usize| -> HashSet<usize> {
        let mut set: HashSet<usize> = external_callees_of(image, func).into_iter().collect();
        let direct: Vec<usize> = set.iter().copied().collect();
        for c in direct {
            if image.function_bounds(c).is_some_and(|(s, e)| e - s <= 0x40) {
                for sub in external_callees_of(image, c) {
                    set.insert(sub);
                }
            }
        }
        set
    };

    // Soundboard & soundmoji players share `ensure_sound_thread` and `Sender::<Command>::send`
    // with `play_bundled_core`, whereas generic runtime helpers in `S0` do not.
    let sound_module = play_voice.min(play_notif)..play_voice.max(play_notif);
    let players = |keyed: &[u8], short: &[u8]| match functions_referencing(image, keyed) {
        found if found.is_empty() => functions_referencing(image, short)
            .into_iter()
            .filter(|f| sound_module.contains(f))
            .collect(),
        found => found,
    };
    let sb_fns = players(b"soundboard sound, by key", b"soundboard sound");
    if sb_fns.len() != 1 {
        return Err(format!("play_soundboard not unique ({} matches)", sb_fns.len()));
    }
    let sm_fns = players(b"soundmoji, by key", b"soundmoji");
    if sm_fns.len() != 1 {
        return Err(format!("play_soundmoji not unique ({} matches)", sm_fns.len()));
    }
    let sb_c = callees_through_thunks(*sb_fns.iter().next().unwrap());
    let sm_c = callees_through_thunks(*sm_fns.iter().next().unwrap());
    let sound_thread_helpers: HashSet<usize> = sb_c
        .intersection(&sm_c)
        .copied()
        .filter(|f| !s0.contains(f))
        .collect();

    let mut hits = Vec::new();
    for f in s1 {
        let Some((fs, fe)) = image.function_bounds(f) else {
            continue;
        };
        if !(0x80..=0x400).contains(&(fe - fs)) {
            continue;
        }
        let shared = callees_through_thunks(f)
            .into_iter()
            .filter(|c| sound_thread_helpers.contains(c))
            .count();
        // On x86 canary the core reaches the sound thread through one helper, the players call it directly.
        if (shared >= 2 || (!image.arm64 && shared == 1 && s0.contains(&f)))
            && (!image.arm64 || image.call_refs(f).iter().any(|site| sound_module.contains(site)))
        {
            hits.push(f);
        }
    }
    hits.sort_unstable();
    hits.dedup();
    let [play_bundled_core] = hits[..] else {
        return Err(format!("play_bundled_core not unique ({} matches)", hits.len()));
    };

    // Locate `load_bundled_sound` structurally: shared direct callee of `play_voice_sound`,
    // `play_notification_sound`, and the callers of `play_bundled_core` that formats `sounds/{}.mp3`.
    let mut core_caller_callees = HashSet::new();
    for site in image.call_refs(play_bundled_core) {
        if let Some(caller) = image.function_start(site) {
            for c in external_callees_of(image, caller) {
                core_caller_callees.insert(c);
            }
        }
    }
    let mut load_hits = Vec::new();
    for f in s0
        .into_iter()
        .filter(|f| *f != play_bundled_core && core_caller_callees.contains(f))
    {
        let Some((fs, fe)) = image.function_bounds(f) else {
            continue;
        };
        let formats_bundled_mp3 = address_loads(image, fs, fe).into_iter().any(|(_, target)| {
            image
                .read(target, 32)
                .is_some_and(|raw| raw.windows(4).any(|w| w == b".mp3"))
        });
        if formats_bundled_mp3 {
            load_hits.push(f);
        }
    }
    load_hits.sort_unstable();
    load_hits.dedup();
    let [load_bundled_sound] = load_hits[..] else {
        return Err(format!(
            "load_bundled_sound not unique ({} matches)",
            load_hits.len()
        ));
    };

    // Newer cores take a should-play bool in the old route slot and the route in the old fallback slot.
    let play_flag = if image.arm64 {
        image.function_bounds(play_bundled_core).is_some_and(|(s, e)| {
            (s..e)
                .step_by(4)
                .map_while(|pc| read_u32(image, pc).map(|w| arm64::decode(w, pc)))
                .take_while(|ins| !matches!(ins, Ins::Bl(_)))
                .any(|ins| matches!(ins, Ins::Tbz { rt: 3, bit: 0, .. }))
        })
    } else {
        x86_body(image, play_bundled_core).is_some_and(|(_, code)| {
            let head: Vec<_> = code.iter().take_while(|ins| ins.mnemonic() != Mnemonic::Call).collect();
            head.iter().any(|ins| ins.mnemonic() == Mnemonic::Test)
                && !head
                    .iter()
                    .any(|ins| ins.mnemonic() == Mnemonic::Cmp && x86_has_immediate(ins, 2))
        })
    };

    Ok(NativeAudioTargets {
        play_bundled_core,
        load_bundled_sound,
        play_flag,
    })
}

static REMAPPED_SOUNDS: Mutex<VecDeque<(usize, usize, String, String)>> = Mutex::new(VecDeque::new());

const REMAPPED_SOUNDS_CAP: usize = 64;

unsafe fn read_cow_bytes_id(cow_ptr: *const u8) -> Option<(usize, usize)> {
    if cow_ptr.is_null() {
        return None;
    }
    let words = cow_ptr as *const usize;
    let tag_or_cap = words.read_unaligned();
    // `Option<Cow<[u8]>>` encodes `None` with discriminant `-2` (`!1usize`) at `+0x00`;
    // both `Cow::Borrowed(&[u8])` (`-1`) and `Cow::Owned(Vec<u8>)` (`cap`) store
    // `(data_ptr, byte_len)` at `+0x08` and `+0x10`.
    if tag_or_cap == !1usize {
        return None;
    }
    let data_ptr = words.add(1).read_unaligned();
    let byte_len = words.add(2).read_unaligned();
    if data_ptr == 0 || byte_len == 0 {
        return None;
    }
    Some((data_ptr, byte_len))
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_load_bundled_sound_entry",
    ".p2align 2",
    "_eq_load_bundled_sound_entry:",
    "    mov x2, x8",
    "    b _eq_load_bundled_sound_detour",
    ".globl _eq_call_load_bundled_tramp",
    ".p2align 2",
    "_eq_call_load_bundled_tramp:",
    "    mov x16, x3",
    "    mov x8, x2",
    "    br x16",
);

#[cfg(target_arch = "aarch64")]
extern "C-unwind" {
    fn eq_load_bundled_sound_entry();
    fn eq_call_load_bundled_tramp(
        name_ptr: *const u8,
        name_len: usize,
        sret: *mut c_void,
        tramp: usize,
    );
}

#[cfg(target_arch = "x86_64")]
unsafe fn eq_call_load_bundled_tramp(name_ptr: *const u8, name_len: usize, sret: *mut c_void, tramp: usize) {
    let f: extern "C-unwind" fn(*mut c_void, *const u8, usize) -> *mut c_void = std::mem::transmute(tramp);
    f(sret, name_ptr, name_len);
}

#[cfg(target_arch = "x86_64")]
unsafe extern "C-unwind" fn load_bundled_sound_detour(
    sret: *mut c_void,
    name_ptr: *const u8,
    name_len: usize,
) -> *mut c_void {
    eq_load_bundled_sound_detour(name_ptr, name_len, sret);
    sret
}

#[no_mangle]
unsafe extern "C-unwind" fn eq_load_bundled_sound_detour(
    name_ptr: *const u8,
    name_len: usize,
    sret: *mut c_void,
) {
    let tramp = LOAD_BUNDLED_SOUND_TRAMP.load(Ordering::Acquire);
    let name = if !name_ptr.is_null() && name_len > 0 && name_len <= 128 {
        std::str::from_utf8(std::slice::from_raw_parts(name_ptr, name_len)).ok()
    } else {
        None
    };
    if let Some(orig_name) = name {
        if let Some(mapped) = crate::api::audio::resolve_bundled_remap(orig_name) {
            eq_call_load_bundled_tramp(mapped.as_ptr(), mapped.len(), sret, tramp);
            // `Option<Cow<[u8]>>` encodes `None` with discriminant `-2` (`!1usize`) at `[sret + 0]`.
            if !sret.is_null() && *(sret as *const usize) != !1usize {
                if let Some((data_ptr, byte_len)) = read_cow_bytes_id(sret.cast::<u8>().cast_const()) {
                    let mut q = REMAPPED_SOUNDS.lock().unwrap_or_else(|e| e.into_inner());
                    while q.len() >= REMAPPED_SOUNDS_CAP {
                        q.pop_front();
                    }
                    q.push_back((data_ptr, byte_len, orig_name.to_owned(), mapped));
                }
                return;
            }
        }
    }
    eq_call_load_bundled_tramp(name_ptr, name_len, sret, tramp);
}

unsafe extern "C-unwind" fn play_bundled_core_detour(
    name_ptr: *const u8,
    name_len: usize,
    bytes: *mut u8,
    volume: f32,
    play_or_route: u8,
    id_present: u64,
    id_val: u64,
    route_or_fallback: *mut u8,
) {
    let orig: unsafe extern "C-unwind" fn(*const u8, usize, *mut u8, f32, u8, u64, u64, *mut u8) =
        std::mem::transmute(NATIVE_AUDIO_TRAMP.load(Ordering::Acquire));
    let name = if !name_ptr.is_null() && name_len > 0 && name_len <= 128 {
        std::str::from_utf8(std::slice::from_raw_parts(name_ptr, name_len)).ok()
    } else {
        None
    };
    // Match and pop by both the `Cow<[u8]>` buffer identity `(data_ptr, byte_len)` and
    // `orig_name == name` so cross-thread async callers match accurately and non-`play_bundled_core`
    // callers never poison unrelated plays.
    let matched_remap = read_cow_bytes_id(bytes.cast_const()).and_then(|(data_ptr, byte_len)| {
        let orig_name = name?;
        let mut q = REMAPPED_SOUNDS.lock().unwrap_or_else(|e| e.into_inner());
        let pos = q
            .iter()
            .rposition(|(p, l, o, _)| *p == data_ptr && *l == byte_len && o == orig_name)?;
        q.remove(pos).map(|(_, _, _, mapped)| mapped)
    });
    let (silent, skip) = if PLAY_FLAG.load(Ordering::Acquire) {
        (0, play_or_route == 0)
    } else {
        (2, play_or_route == 2)
    };
    if skip {
        orig(
            name_ptr,
            name_len,
            bytes,
            volume,
            play_or_route,
            id_present,
            id_val,
            route_or_fallback,
        );
        return;
    }
    let resolved = crate::api::audio::resolve_bundled(name.unwrap_or(""), f64::from(volume));
    if let Some(ref custom_url) = resolved.custom_url {
        // Pass `silent` so Phoenix runs its own `drop_in_place` on `bytes` (and `fallback_bytes` on older cores)
        // without playing the built-in sound; play the custom URL asynchronously via `api::audio`.
        orig(
            name_ptr,
            name_len,
            bytes,
            0.0,
            silent,
            id_present,
            id_val,
            route_or_fallback,
        );
        if resolved.volume > 0.0 {
            crate::api::audio::play_oneshot(custom_url, resolved.volume);
        }
        return;
    }
    if resolved.volume <= 0.0 {
        orig(
            name_ptr,
            name_len,
            bytes,
            0.0,
            silent,
            id_present,
            id_val,
            route_or_fallback,
        );
        return;
    }
    // Only substitute the cache-key `name` when `load_bundled_sound` actually loaded the matching
    // remapped MP3 bytes; never substitute `name` without matching bytes (which poisons the cache).
    let (out_ptr, out_len) = match matched_remap.as_deref() {
        Some(mapped) if !mapped.is_empty() => (mapped.as_ptr(), mapped.len()),
        _ => (name_ptr, name_len),
    };
    orig(
        out_ptr,
        out_len,
        bytes,
        (resolved.volume as f32).clamp(0.0, 2.0),
        play_or_route,
        id_present,
        id_val,
        route_or_fallback,
    );
}

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    match locate_native_audio(image).inspect(|t| PLAY_FLAG.store(t.play_flag, Ordering::Release)) {
        Ok(targets) => match unsafe {
            Hook::install_all(&[
                (
                    targets.load_bundled_sound,
                    eq_load_bundled_sound_entry as *const () as usize,
                    &LOAD_BUNDLED_SOUND_TRAMP,
                ),
                (
                    targets.play_bundled_core,
                    play_bundled_core_detour as *const () as usize,
                    &NATIVE_AUDIO_TRAMP,
                ),
            ])
        } {
            Ok(()) => {
                format!(
                    "NativeAudio: hooked load_bundled_sound at {:#x} and play_bundled_core at {:#x} (CustomSounds + NotificationVolume)",
                    targets.load_bundled_sound - image.base,
                    targets.play_bundled_core - image.base,
                )
            }
            Err((idx, e)) => format!("NativeAudio: hook {idx} failed: {e}"),
        },
        Err(e) => format!("NativeAudio: {e}"),
    }
}

#[cfg(target_arch = "x86_64")]
pub fn install(image: &Image) -> String {
    use crate::utils::arguments::{abi, forwards, Abi};

    // The volume takes a slot of its own only on Windows.
    let play_slots = if abi(image) == Ok(Abi::Win64) { 8 } else { 7 };
    match locate_native_audio(image).inspect(|t| PLAY_FLAG.store(t.play_flag, Ordering::Release)) {
        Ok(t) => match forwards(image, t.load_bundled_sound, 3).and(forwards(image, t.play_bundled_core, play_slots)) {
            // SAFETY: load_bundled_sound writes to its first argument, the detours forward every argument.
            Ok(()) => match unsafe {
                Hook::install_all(&[
                    (
                        t.load_bundled_sound,
                        load_bundled_sound_detour as *const () as usize,
                        &LOAD_BUNDLED_SOUND_TRAMP,
                    ),
                    (
                        t.play_bundled_core,
                        play_bundled_core_detour as *const () as usize,
                        &NATIVE_AUDIO_TRAMP,
                    ),
                ])
            } {
                Ok(()) => format!(
                    "NativeAudio: hooked load_bundled_sound at {:#x} and play_bundled_core at {:#x}",
                    t.load_bundled_sound - image.base,
                    t.play_bundled_core - image.base,
                ),
                Err((idx, e)) => format!("NativeAudio: hook {idx} failed: {e}"),
            },
            Err(refusal) => refusal.describe("NativeAudio: hook target"),
        },
        Err(e) => format!("NativeAudio: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_the_x86_sites() {
        use crate::utils::arguments::{abi, forwards, Abi};
        use crate::utils::pins::{Address, Byte, Pins};
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            if image.arm64 {
                continue;
            }
            let at = |address: usize| Address(address - image.base);
            let mut pins = Pins::open(&image, "native_audio");
            let play_slots = if abi(&image) == Ok(Abi::Win64) { 8 } else { 7 };
            let audio = locate_native_audio(&image).ok().filter(|t| {
                forwards(&image, t.load_bundled_sound, 3)
                    .and(forwards(&image, t.play_bundled_core, play_slots))
                    .is_ok()
            });
            pins.pin("load_bundled_sound", audio.map(|t| at(t.load_bundled_sound)));
            pins.pin("play_bundled_core", audio.map(|t| at(t.play_bundled_core)));
            pins.pin("play_flag", audio.map(|t| Byte(u8::from(t.play_flag))));
        }
    }

    #[test]
    fn locates_the_arm64_hooks() {
        let Some((_mem, image)) = crate::utils::image::testing::load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let native_audio = locate_native_audio(&image).expect("NativeAudio");
        assert!(native_audio.play_bundled_core > image.base);
        assert!(native_audio.load_bundled_sound > image.base);
        assert_ne!(native_audio.play_bundled_core, native_audio.load_bundled_sound);
        let mut pins = crate::utils::pins::Pins::open(&image, "native_audio");
        pins.address("load_bundled_sound", native_audio.load_bundled_sound);
        pins.address("play_bundled_core", native_audio.play_bundled_core);
        pins.pin("play_flag", crate::utils::pins::Byte(u8::from(native_audio.play_flag)));
    }
}
