// Managed audio player registry mirroring original Equicord's @api/AudioPlayer.
// Tracks per-plugin playback handles, supports stop/delete/volume/speed controls,
// and cleanly terminates OS audio subprocesses on plugin stop or Engine teardown.

use std::collections::HashMap;
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::api::settings_model;

#[derive(Clone, Debug)]
struct PlayerEntry {
    owner: String,
    url: String,
    volume: f64,
    speed: f64,
    looping: bool,
    child: Arc<Mutex<Option<Child>>>,
    generation: Arc<AtomicU64>,
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static TMP_SEQ: AtomicU64 = AtomicU64::new(1);
static PLAYERS: Mutex<Option<HashMap<u64, PlayerEntry>>> = Mutex::new(None);
static VOLUME_SCALES: Mutex<Option<HashMap<String, f64>>> = Mutex::new(None);
static URL_REWRITES: Mutex<Option<Vec<(String, String, String)>>> = Mutex::new(None);
static SOUND_VOLUMES: Mutex<Option<Vec<(String, String, f64)>>> = Mutex::new(None);
static SOUND_REMAPS: Mutex<Option<Vec<(String, String, String)>>> = Mutex::new(None);
static CUSTOM_SOUNDS_DIRTY: AtomicBool = AtomicBool::new(true);
static CUSTOM_SOUNDS_CACHE: Mutex<Option<HashMap<String, CustomSoundOverride>>> = Mutex::new(None);

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
#[derive(Clone, Debug)]
struct CustomSoundOverride {
    enabled: bool,
    selected_sound: String,
    url: String,
    volume: f64,
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
pub struct BundledResolution {
    pub custom_url: Option<String>,
    pub remapped_name: Option<String>,
    pub volume: f64,
}

pub fn invalidate_custom_sounds_cache() {
    CUSTOM_SOUNDS_DIRTY.store(true, Ordering::Release);
}

fn is_allowed_audio_url(url: &str) -> bool {
    if url.starts_with("https://") {
        return true;
    }
    if let Some(rest) = url.strip_prefix("http://") {
        return rest.starts_with("127.0.0.1:")
            || rest.starts_with("127.0.0.1/")
            || rest.starts_with("[::1]:")
            || rest.starts_with("[::1]/")
            || rest
                .get(..10)
                .is_some_and(|p| p.eq_ignore_ascii_case("localhost:") || p.eq_ignore_ascii_case("localhost/"));
    }
    false
}

fn sanitize_volume(v: f64, default: f64) -> f64 {
    if v.is_finite() { v.clamp(0.0, 2.0) } else { default }
}

fn sanitize_speed(s: f64, default: f64) -> f64 {
    if s.is_finite() { s.clamp(0.25, 4.0) } else { default }
}

pub fn set_volume_scale(owner: &str, scale: f64) {
    if !scale.is_finite() {
        return;
    }
    let mut guard = VOLUME_SCALES.lock().unwrap_or_else(|e| e.into_inner());
    guard
        .get_or_insert_with(HashMap::new)
        .insert(owner.to_owned(), scale.clamp(0.0, 2.0));
}

pub fn set_sound_volume(owner: &str, needle: &str, scale: f64) {
    let needle = needle.trim();
    if needle.is_empty() || !scale.is_finite() {
        return;
    }
    let mut guard = SOUND_VOLUMES.lock().unwrap_or_else(|e| e.into_inner());
    let list = guard.get_or_insert_with(Vec::new);
    list.retain(|(o, n, _)| !(o == owner && n == needle));
    list.push((owner.to_owned(), needle.to_owned(), scale.clamp(0.0, 2.0)));
}

pub fn set_sound_remap(owner: &str, needle: &str, target: &str) {
    let needle = needle.trim();
    let target = target.trim();
    if needle.is_empty() || target.is_empty() {
        return;
    }
    let mut guard = SOUND_REMAPS.lock().unwrap_or_else(|e| e.into_inner());
    let list = guard.get_or_insert_with(Vec::new);
    list.retain(|(o, n, _)| !(o == owner && n == needle));
    list.push((owner.to_owned(), needle.to_owned(), target.to_owned()));
}

pub fn set_url_rewrite(owner: &str, needle: &str, replacement: &str) -> Result<(), String> {
    let needle = needle.trim();
    let replacement = replacement.trim();
    if needle.is_empty() {
        return Err("match pattern is required".to_owned());
    }
    if !replacement.starts_with("https://") {
        return Err("replacement URL must start with https://".to_owned());
    }
    let mut guard = URL_REWRITES.lock().unwrap_or_else(|e| e.into_inner());
    let list = guard.get_or_insert_with(Vec::new);
    list.retain(|(o, n, _)| !(o == owner && n == needle));
    list.push((owner.to_owned(), needle.to_owned(), replacement.to_owned()));
    Ok(())
}

pub fn clear_rules(owner: &str) {
    if let Ok(mut g) = VOLUME_SCALES.lock() {
        if let Some(m) = g.as_mut() {
            m.remove(owner);
        }
    }
    if let Ok(mut g) = URL_REWRITES.lock() {
        if let Some(list) = g.as_mut() {
            list.retain(|(o, _, _)| o != owner);
        }
    }
    if let Ok(mut g) = SOUND_VOLUMES.lock() {
        if let Some(list) = g.as_mut() {
            list.retain(|(o, _, _)| o != owner);
        }
    }
    if let Ok(mut g) = SOUND_REMAPS.lock() {
        if let Some(list) = g.as_mut() {
            list.retain(|(o, _, _)| o != owner);
        }
    }
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn canonical_sound_id(name: &str) -> &str {
    match name {
        "halloween_call_calling" | "winter_call_calling" => "call_calling",
        "halloween_call_ringing"
        | "winter_call_ringing"
        | "call_ringing_beat"
        | "call_ringing_snow_halation"
        | "call_ringing_snowsgiving" => "call_ringing",
        "halloween_deafen" | "winter_deafen" => "deafen",
        "halloween_disconnect" | "winter_disconnect" => "disconnect",
        "halloween_message1" => "message1",
        "halloween_mute" | "winter_mute" => "mute",
        "halloween_undeafen" | "winter_undeafen" => "undeafen",
        "halloween_unmute" | "winter_unmute" => "unmute",
        "halloween_user_join" | "winter_user_join" => "user_join",
        "halloween_user_leave" | "winter_user_leave" => "user_leave",
        _ => name,
    }
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn resolve_soundpack_name(pack: &str, name: &str) -> Option<&'static str> {
    let base = canonical_sound_id(name);
    let target = match pack {
        "" => return None,
        "classic" => match base {
            "call_calling" => "call_calling",
            "call_ringing" => "call_ringing",
            "deafen" => "deafen",
            "disconnect" => "disconnect",
            "message1" => "message1",
            "mute" => "mute",
            "undeafen" => "undeafen",
            "unmute" => "unmute",
            "user_join" => "user_join",
            "user_leave" => "user_leave",
            _ => return None,
        },
        "halloween" => match base {
            "call_calling" => "halloween_call_calling",
            "call_ringing" => "halloween_call_ringing",
            "deafen" => "halloween_deafen",
            "disconnect" => "halloween_disconnect",
            "message1" => "halloween_message1",
            "mute" => "halloween_mute",
            "undeafen" => "halloween_undeafen",
            "unmute" => "halloween_unmute",
            "user_join" => "halloween_user_join",
            "user_leave" => "halloween_user_leave",
            _ => return None,
        },
        "winter_holiday" => match base {
            "call_calling" => "winter_call_calling",
            "call_ringing" => "winter_call_ringing",
            "deafen" => "winter_deafen",
            "disconnect" => "winter_disconnect",
            "mute" => "winter_mute",
            "undeafen" => "winter_undeafen",
            "unmute" => "winter_unmute",
            "user_join" => "winter_user_join",
            "user_leave" => "winter_user_leave",
            _ => return None,
        },
        "retro" if base == "message1" => "bit_message1",
        "bop" if base == "message1" => "bop_message1",
        "ducky" if base == "message1" => "ducky_message1",
        "lofi" if base == "message1" => "lofi_message1",
        "asmr" if base == "message1" => "asmr_message1",
        "discodo" if base == "message1" => "discodo",
        _ => return None,
    };
    (target != name).then_some(target)
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn load_custom_sound_overrides() -> HashMap<String, CustomSoundOverride> {
    let mut out = HashMap::new();
    let path = crate::home().join("plugins-data").join("CustomSounds.json");
    let Ok(text) = std::fs::read_to_string(path) else {
        return out;
    };
    let Ok(root) = serde_json::from_str::<Value>(&text) else {
        return out;
    };
    let Some(map) = root.get("soundOverrides").and_then(Value::as_object) else {
        return out;
    };
    for (id, entry) in map {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let enabled = obj.get("enabled").and_then(Value::as_bool).unwrap_or(false);
        let selected_sound = obj
            .get("selectedSound")
            .and_then(Value::as_str)
            .unwrap_or("default")
            .trim()
            .to_owned();
        let url = obj
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        let volume = obj
            .get("volume")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
            .unwrap_or(100.0)
            .clamp(0.0, 200.0);
        out.insert(
            id.clone(),
            CustomSoundOverride {
                enabled,
                selected_sound,
                url,
                volume,
            },
        );
    }
    out
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn lookup_custom_sound_override(name: &str) -> Option<CustomSoundOverride> {
    let mut guard = CUSTOM_SOUNDS_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if CUSTOM_SOUNDS_DIRTY.swap(false, Ordering::AcqRel) || guard.is_none() {
        *guard = Some(load_custom_sound_overrides());
    }
    let map = guard.as_ref()?;
    let base = canonical_sound_id(name);
    map.get(name).or_else(|| map.get(base)).cloned()
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn resolve_bundled_with(
    name: &str,
    volume: f64,
    soundpack: Option<&str>,
    override_entry: Option<&CustomSoundOverride>,
) -> BundledResolution {
    let key = if name.is_empty() {
        String::new()
    } else {
        format!("sounds/{name}.mp3")
    };
    let (mut resolved_url, mut resolved_vol) = resolve_global(&key, volume);
    if !key.is_empty() {
        if let Ok(g) = SOUND_VOLUMES.lock() {
            if let Some(list) = g.as_ref() {
                for (_, needle, scale) in list {
                    if key.contains(needle.as_str()) || name == needle {
                        resolved_vol *= *scale;
                    }
                }
            }
        }
    }
    let mut remapped_name: Option<String> = None;
    if !key.is_empty() {
        if let Ok(g) = SOUND_REMAPS.lock() {
            if let Some(list) = g.as_ref() {
                for (_, needle, target) in list {
                    if key.contains(needle.as_str()) || name == needle {
                        remapped_name = Some(target.clone());
                        break;
                    }
                }
            }
        }
    }
    if !name.is_empty() {
        if remapped_name.is_none() {
            if let Some(pack) = soundpack {
                if let Some(target) = resolve_soundpack_name(pack, name) {
                    remapped_name = Some(target.to_owned());
                }
            }
        }
        if let Some(ov) = override_entry.filter(|ov| ov.enabled) {
            resolved_vol *= (ov.volume / 100.0).clamp(0.0, 2.0);
            if ov.selected_sound == "custom" {
                if ov.url.starts_with("https://") {
                    resolved_url = ov.url.clone();
                }
            } else if !ov.selected_sound.is_empty() && ov.selected_sound != "default" {
                remapped_name = Some(ov.selected_sound.clone());
            }
        }
    }
    let custom_url = (!key.is_empty() && resolved_url != key && resolved_url.starts_with("https://"))
        .then_some(resolved_url);
    BundledResolution {
        custom_url,
        remapped_name,
        volume: sanitize_volume(resolved_vol, 1.0),
    }
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn resolve_bundled(name: &str, volume: f64) -> BundledResolution {
    let custom_enabled = !name.is_empty() && settings_model::get_or("plugins.CustomSounds.enabled", false);
    let soundpack = custom_enabled
        .then(|| {
            settings_model::value("plugins.CustomSounds.soundpack")
                .and_then(|v| v.as_str().map(str::to_owned))
        })
        .flatten();
    let override_entry = custom_enabled
        .then(|| lookup_custom_sound_override(name))
        .flatten();
    resolve_bundled_with(name, volume, soundpack.as_deref(), override_entry.as_ref())
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn resolve_bundled_remap(name: &str) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    let resolved = resolve_bundled(name, 1.0);
    if resolved.custom_url.is_some() || resolved.volume <= 0.0 {
        return None;
    }
    resolved.remapped_name.filter(|mapped| !mapped.is_empty() && mapped != name)
}

pub fn resolve_global(url: &str, volume: f64) -> (String, f64) {
    let mut resolved_url = url.to_owned();
    if let Ok(g) = URL_REWRITES.lock() {
        if let Some(list) = g.as_ref() {
            for (_, needle, replacement) in list {
                if resolved_url.contains(needle.as_str()) {
                    resolved_url = replacement.clone();
                    break;
                }
            }
        }
    }
    let mut resolved_vol = volume;
    if let Ok(g) = VOLUME_SCALES.lock() {
        if let Some(map) = g.as_ref() {
            for scale in map.values() {
                resolved_vol *= *scale;
            }
        }
    }
    (resolved_url, sanitize_volume(resolved_vol, 1.0))
}

fn ensure_cached_audio(url: &str) -> Option<std::path::PathBuf> {
    let dir = crate::home().join("cache").join("audio");
    let _ = std::fs::create_dir_all(&dir);
    let hash = hash_url(url);
    let ext = audio_ext(url);
    let path = dir.join(format!("{hash:016x}.{ext}"));
    if !path.exists() {
        let bytes = crate::api::rest::download_https(url)?;
        if bytes.is_empty() {
            return None;
        }
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = dir.join(format!("{hash:016x}.{ext}.{}.{seq}.tmp", std::process::id()));
        if std::fs::write(&tmp, bytes).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return None;
        }
        if std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
            if !path.exists() {
                return None;
            }
        }
    }
    Some(path)
}

/// Non-blocking one-shot playback of a cached `https://` audio URL at `volume`
/// (used by the native Phoenix sound-player hook when `CustomSounds` rewrites a built-in sound).
pub fn play_oneshot(url: &str, volume: f64) {
    let url = url.trim().to_owned();
    if !url.starts_with("https://") || !volume.is_finite() || volume <= 0.0 {
        return;
    }
    let vol = volume.clamp(0.0, 2.0);
    std::thread::spawn(move || {
        let Some(path) = ensure_cached_audio(&url) else {
            return;
        };
        if let Ok(mut child) = spawn_os_player(&path, vol, 1.0) {
            let _ = child.wait();
        }
    });
}

#[cfg(test)]
type PlayMock = Box<dyn Fn(&Value) + Send + Sync>;
#[cfg(test)]
static TEST_MOCK: Mutex<Option<PlayMock>> = Mutex::new(None);

#[cfg(test)]
pub fn set_test_mock(mock: Option<impl Fn(&Value) + Send + Sync + 'static>) {
    if let Ok(mut g) = TEST_MOCK.lock() {
        *g = mock.map(|f| Box::new(f) as PlayMock);
    }
}

#[cfg(test)]
pub fn clear_test_mock() {
    if let Ok(mut g) = TEST_MOCK.lock() {
        *g = None;
    }
}

fn with_players<R>(f: impl FnOnce(&mut HashMap<u64, PlayerEntry>) -> R) -> R {
    let mut guard = PLAYERS.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    f(map)
}

fn kill_child(slot: &Arc<Mutex<Option<Child>>>) {
    if let Ok(mut guard) = slot.lock() {
        if let Some(mut child) = guard.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn hash_url(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn audio_ext(url: &str) -> &'static str {
    let clean = url.split('?').next().unwrap_or(url).to_ascii_lowercase();
    if clean.ends_with(".wav") {
        "wav"
    } else if clean.ends_with(".ogg") {
        "ogg"
    } else if clean.ends_with(".m4a") {
        "m4a"
    } else {
        "mp3"
    }
}

pub fn create(owner: &str, url: &str, volume: f64, speed: f64, looping: bool) -> Result<u64, String> {
    let url = url.trim().to_owned();
    if !is_allowed_audio_url(&url) {
        return Err("audio player only allows https:// or localhost URLs".to_owned());
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let entry = PlayerEntry {
        owner: owner.to_owned(),
        url,
        volume: sanitize_volume(volume, 1.0),
        speed: sanitize_speed(speed, 1.0),
        looping,
        child: Arc::new(Mutex::new(None)),
        generation: Arc::new(AtomicU64::new(0)),
    };
    with_players(|m| {
        m.insert(id, entry);
    });
    Ok(id)
}

pub fn update(owner: &str, id: u64, url: Option<&str>, volume: Option<f64>, speed: Option<f64>, looping: Option<bool>) -> bool {
    with_players(|m| {
        let Some(p) = m.get_mut(&id) else {
            return false;
        };
        if p.owner != owner {
            return false;
        }
        if let Some(u) = url {
            let trimmed = u.trim();
            if is_allowed_audio_url(trimmed) {
                p.url = trimmed.to_owned();
            }
        }
        if let Some(v) = volume.filter(|v| v.is_finite()) {
            p.volume = v.clamp(0.0, 2.0);
        }
        if let Some(s) = speed.filter(|s| s.is_finite()) {
            p.speed = s.clamp(0.25, 4.0);
        }
        if let Some(l) = looping {
            p.looping = l;
        }
        true
    })
}

pub fn play(owner: &str, id: u64, override_url: Option<&str>, override_volume: Option<f64>, override_speed: Option<f64>) -> Result<(), String> {
    let snapshot = with_players(|m| {
        m.get(&id)
            .filter(|p| p.owner == owner)
            .cloned()
    })
    .ok_or_else(|| "audio player not found".to_owned())?;

    let raw_url = override_url
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(str::to_owned)
        .unwrap_or(snapshot.url);
    let eff_vol = override_volume.filter(|v| v.is_finite()).unwrap_or(snapshot.volume);
    let (url, volume) = resolve_global(&raw_url, eff_vol);
    if !is_allowed_audio_url(&url) {
        return Err("audio player only allows https:// or localhost URLs".to_owned());
    }
    let speed = sanitize_speed(override_speed.filter(|s| s.is_finite()).unwrap_or(snapshot.speed), 1.0);
    let looping = snapshot.looping;

    let play_gen = snapshot.generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    kill_child(&snapshot.child);

    #[cfg(test)]
    {
        if let Ok(g) = TEST_MOCK.lock() {
            if let Some(mock) = g.as_ref() {
                mock(&json!({
                    "id": id,
                    "owner": owner,
                    "url": url,
                    "volume": volume,
                    "speed": speed,
                    "loop": looping,
                }));
                return Ok(());
            }
        }
    }

    if volume <= 0.0 {
        return Ok(());
    }

    let child_slot = snapshot.child.clone();
    let gen_counter = snapshot.generation.clone();
    std::thread::spawn(move || {
        let Some(path) = ensure_cached_audio(&url) else {
            return;
        };

        loop {
            if gen_counter.load(Ordering::Acquire) != play_gen {
                break;
            }
            let Ok(mut child) = spawn_os_player(&path, volume, speed) else {
                break;
            };
            let stored = match child_slot.lock() {
                Ok(mut g) if gen_counter.load(Ordering::Acquire) == play_gen => {
                    if let Some(mut old) = g.replace(child) {
                        let _ = old.kill();
                        let _ = old.wait();
                    }
                    true
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    false
                }
            };
            if !stored {
                break;
            }
            // Wait for playback completion without holding the lock across the whole wait.
            loop {
                std::thread::sleep(std::time::Duration::from_millis(50));
                if gen_counter.load(Ordering::Acquire) != play_gen {
                    return;
                }
                let done = match child_slot.lock() {
                    Ok(mut g) => {
                        if gen_counter.load(Ordering::Acquire) != play_gen {
                            return;
                        }
                        match g.as_mut() {
                            Some(c) => match c.try_wait() {
                                Ok(Some(_)) | Err(_) => {
                                    *g = None;
                                    true
                                }
                                Ok(None) => false,
                            },
                            None => return, // killed externally via stop() / delete()
                        }
                    }
                    Err(_) => true,
                };
                if done {
                    break;
                }
            }
            if !looping {
                break;
            }
        }
    });

    Ok(())
}

fn spawn_os_player(path: &std::path::Path, volume: f64, speed: f64) -> std::io::Result<Child> {
    let volume = sanitize_volume(volume, 1.0);
    let speed = sanitize_speed(speed, 1.0);
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/afplay")
            .env_remove("DYLD_INSERT_LIBRARIES")
            .env_remove("LD_PRELOAD")
            .arg("-v")
            .arg(format!("{volume:.2}"))
            .arg("-r")
            .arg(format!("{speed:.2}"))
            .arg(path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    }
    #[cfg(target_os = "linux")]
    {
        let _ = (volume, speed);
        std::process::Command::new("ffplay")
            .env_remove("DYLD_INSERT_LIBRARIES")
            .env_remove("LD_PRELOAD")
            .args(["-nodisp", "-autoexit", "-loglevel", "quiet"])
            .arg(path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    }
    #[cfg(windows)]
    {
        let _ = speed;
        std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-WindowStyle",
                "Hidden",
                "-Command",
                "Add-Type -AssemblyName presentationCore; $p = New-Object System.Windows.Media.MediaPlayer; $p.Open([Uri]$env:EQ_AUDIO_PATH); $p.Volume = [double]$env:EQ_AUDIO_VOL; $p.Play(); Start-Sleep -Seconds 5",
            ])
            .env("EQ_AUDIO_PATH", path)
            .env("EQ_AUDIO_VOL", format!("{:.2}", volume.clamp(0.0, 1.0)))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    }
}

pub fn stop(owner: &str, id: u64) -> bool {
    let target = with_players(|m| {
        m.get(&id)
            .filter(|p| p.owner == owner)
            .map(|p| (p.child.clone(), p.generation.clone()))
    });
    if let Some((slot, generation)) = target {
        generation.fetch_add(1, Ordering::AcqRel);
        kill_child(&slot);
        true
    } else {
        false
    }
}

pub fn delete(owner: &str, id: u64) -> bool {
    let removed = with_players(|m| {
        if m.get(&id).is_some_and(|p| p.owner == owner) {
            m.remove(&id)
        } else {
            None
        }
    });
    if let Some(entry) = removed {
        entry.generation.fetch_add(1, Ordering::AcqRel);
        kill_child(&entry.child);
        true
    } else {
        false
    }
}

pub fn is_playing(owner: &str, id: u64) -> bool {
    let slot = with_players(|m| {
        m.get(&id).filter(|p| p.owner == owner).map(|p| p.child.clone())
    });
    slot.is_some_and(|s| s.lock().is_ok_and(|g| g.is_some()))
}

pub fn list() -> Value {
    with_players(|m| {
        Value::Array(
            m.iter()
                .map(|(id, p)| {
                    json!({
                        "id": id,
                        "owner": p.owner,
                        "url": p.url,
                        "volume": p.volume,
                        "speed": p.speed,
                        "loop": p.looping,
                        "playing": p.child.lock().is_ok_and(|g| g.is_some()),
                    })
                })
                .collect(),
        )
    })
}

pub fn clear_owner(owner: &str) {
    clear_rules(owner);
    let to_kill: Vec<(Arc<Mutex<Option<Child>>>, Arc<AtomicU64>)> = with_players(|m| {
        let ids: Vec<u64> = m
            .iter()
            .filter_map(|(id, p)| (p.owner == owner).then_some(*id))
            .collect();
        ids.into_iter()
            .filter_map(|id| m.remove(&id).map(|p| (p.child, p.generation)))
            .collect()
    });
    for (slot, generation) in to_kill {
        generation.fetch_add(1, Ordering::AcqRel);
        kill_child(&slot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soundpack_remaps_seasonal_and_message_variants() {
        assert_eq!(resolve_soundpack_name("retro", "message1"), Some("bit_message1"));
        assert_eq!(resolve_soundpack_name("bop", "message1"), Some("bop_message1"));
        assert_eq!(resolve_soundpack_name("ducky", "message1"), Some("ducky_message1"));
        assert_eq!(resolve_soundpack_name("lofi", "message1"), Some("lofi_message1"));
        assert_eq!(resolve_soundpack_name("asmr", "message1"), Some("asmr_message1"));
        assert_eq!(resolve_soundpack_name("discodo", "message1"), Some("discodo"));
        assert_eq!(resolve_soundpack_name("halloween", "deafen"), Some("halloween_deafen"));
        assert_eq!(resolve_soundpack_name("winter_holiday", "mute"), Some("winter_mute"));
        assert_eq!(resolve_soundpack_name("classic", "halloween_deafen"), Some("deafen"));
        assert_eq!(resolve_soundpack_name("", "message1"), None);
    }

    #[test]
    fn per_sound_volume_remap_and_url_rewrite_apply_and_clear() {
        clear_rules("TestAudioOwner");
        set_sound_volume("TestAudioOwner", "message1", 0.5);
        set_sound_remap("TestAudioOwner", "message1", "bit_message1");
        set_url_rewrite("TestAudioOwner", "/call_ringing.", "https://example.com/ring.mp3").unwrap();

        let msg = resolve_bundled_with("message1", 0.8, None, None);
        assert_eq!(msg.custom_url, None);
        assert_eq!(msg.remapped_name.as_deref(), Some("bit_message1"));
        assert!((msg.volume - 0.4).abs() < 1e-6);

        let ring = resolve_bundled_with("call_ringing", 1.0, None, None);
        assert_eq!(ring.custom_url.as_deref(), Some("https://example.com/ring.mp3"));
        assert!((ring.volume - 1.0).abs() < 1e-6);

        clear_rules("TestAudioOwner");
        let after = resolve_bundled_with("message1", 0.8, None, None);
        assert_eq!(after.remapped_name, None);
        assert!((after.volume - 0.8).abs() < 1e-6);

        let ov = CustomSoundOverride {
            enabled: true,
            selected_sound: "default".to_owned(),
            url: String::new(),
            volume: 50.0,
        };
        let packed = resolve_bundled_with("message1", 0.8, Some("retro"), Some(&ov));
        assert_eq!(packed.remapped_name.as_deref(), Some("bit_message1"));
        assert!((packed.volume - 0.4).abs() < 1e-6);
    }
}
