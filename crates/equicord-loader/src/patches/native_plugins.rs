// High-value ARM64 macOS native Phoenix hooks for official Equicord plugins:
// - `DisableCallIdle`       (CallIdleManager::arm_idle_timer)
// - `UnlimitedAccounts`     (can_add_account < 5 gate)
// - `BypassPinPrompt`       (pin_message_shared::toggle dispatchers -> skip_confirm = true)
// - `LimitlessScreenshare`  (can_use_stream_quality predicate)
// - `StreamingCodecDisabler`(build_video_codec_offers 5-byte CodecCap slice filter)
// - `NoRPC`                 (RpcServerFuture::poll -> Poll::Ready(()))
// - `VolumeBooster`         (amplitude_to_perceptual_f32 + live 200.0f32 slider/backend clamps)
// - `BlockKrisp`            (krispGlobalInit -> error fallback to Standard noise suppression)
// - `UnlockedAvatarZoom`    (live FMOV S1, #N.0 patch on ImageCrop UI slider + set_zoom clamp)
// - `NoMosaic`              (layout_mosaic -> host-allocated 1-item full-width vertical rows)
// - `NeverPausePreviews`    (Client::set_app_visible + VideoWants::set_window_visible -> visible=1)
// - `BetterUploadButton`    (ChatPane::on_attach_click -> swap single-click / double-click)
// - `NoTypingAnimation`     (TypingDots::render + run_pulse_animation -> zero stack-local Duration)
// - `GifPaste`              (ChatPaneView::on_gif_picked -> native insert_into_composer flag)
// - `BetterFolders`         (toggle_guild_folder + set_guild_folder_expanded + collapse_all)
// - `MiddleClickTweaks`     (AppKit middle-click timestamp + MacPlatform/Platform open_url)
// - `BlurNSFW`              (classify_obscure_reason -> ObscureReason::Spoiler in NSFW channels)
// - `BetterGifPicker`       (GifPicker::load_favorites + GifPicker::new LR -> Favorites view)
// - `CleanerChannelGroups`  (live TBZ->B patch hiding unread channels in collapsed categories)
// - `PlainFolderIcon`       (live B.GE->B patch forcing native plain folder icon)
// - `ColorSighted`          (status_morph_geometry -> plain circle + artwork.rs SVG remap)
// - `NoRoleHeaders`         (member_group_header_height + MemberList row renderer empty div)
// - `AltKrispSwitch`        (noise-cancellation popout switch -> Krisp/None via set_voice_processing_patch)
// - `MicLoopbackTester`     (direct-call noise_popout::set_mic_test from user_area click)
// - `CollapsibleUI`         (GuildRail, SidebarNav, MemberList, ChannelHeader, UserPanels native collapse)
// - `FontLoader`            (gpui::text_system::TextSystem::resolve_font + CoreText font registration)
// - `NativeAudio`           (discord_desktop_platform::sounds::play_bundled_core -> CustomSounds + NotificationVolume)
//
// Zero hex byte patterns: every target is anchored by unique string literals,
// panic `Location`s, ADRP+ADD xrefs, vtable slots, and deterministic call-graph hops.

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};
use std::sync::Mutex;

use iced_x86::{Code, Decoder, DecoderOptions, Instruction, MemorySize, Mnemonic, OpKind, Register};

use crate::api::settings_model;
use crate::components::gpui::{self, Gpui};
use crate::utils::arm64::{self, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::Image;

static CALL_IDLE_TRAMP: AtomicUsize = AtomicUsize::new(0);
static UNLIMITED_ACC_TRAMP: AtomicUsize = AtomicUsize::new(0);
static PIN_A_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static PIN_B_TRAMP: AtomicUsize = AtomicUsize::new(0);
static SCREENSHARE_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static CODEC_OFFERS_TRAMP: AtomicUsize = AtomicUsize::new(0);
static NO_RPC_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static AMP_TO_PERC_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static AMP_TO_PERC_INNER: AtomicUsize = AtomicUsize::new(0);
static KRISP_INIT_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static NO_MOSAIC_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static NO_MOSAIC_ALLOC: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static NO_MOSAIC_DEALLOC: AtomicUsize = AtomicUsize::new(0);
static APP_VISIBLE_TRAMP: AtomicUsize = AtomicUsize::new(0);
static VIDEO_VISIBLE_TRAMP: AtomicUsize = AtomicUsize::new(0);
static CALLS_VIS_TRAMP: AtomicUsize = AtomicUsize::new(0);
static VIDEO_POLICY_VIS_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static UPLOAD_BTN_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static TYPING_DOTS_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static PULSE_ANIM_TRAMP: AtomicUsize = AtomicUsize::new(0);
static GIF_PASTE_TRAMP: AtomicUsize = AtomicUsize::new(0);
static TOGGLE_FOLDER_TRAMP: AtomicUsize = AtomicUsize::new(0);
static SET_FOLDER_EXP_TRAMP: AtomicUsize = AtomicUsize::new(0);
static COLLAPSE_ALL_FOLDERS_FN: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static MAC_OPEN_URL_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static PLATFORM_OPEN_URL_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static BLUR_NSFW_TRAMP: AtomicUsize = AtomicUsize::new(0);
static GIF_LOAD_FAVS_TRAMP: AtomicUsize = AtomicUsize::new(0);
static GIF_PICKER_NEW_START: AtomicUsize = AtomicUsize::new(0);
static GIF_PICKER_NEW_END: AtomicUsize = AtomicUsize::new(0);
static GIF_PICKER_MODE_OFF: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "x86_64")]
static GIF_PICKER_NEW_TRAMP: AtomicUsize = AtomicUsize::new(0);
static COLOR_SIGHTED_TRAMP: AtomicUsize = AtomicUsize::new(0);
static ROLE_HEADER_HEIGHT_TRAMP: AtomicUsize = AtomicUsize::new(0);
static ROLE_HEADER_ROW_TRAMP: AtomicUsize = AtomicUsize::new(0);
static ALT_KRISP_TRAMP: AtomicUsize = AtomicUsize::new(0);
static VOICE_PROC_PATCH_FN: AtomicUsize = AtomicUsize::new(0);
static ALT_KRISP_ACTIVE: AtomicBool = AtomicBool::new(true);
static SET_MIC_TEST_FN: AtomicUsize = AtomicUsize::new(0);
static MIC_TEST_ACTIVE: AtomicBool = AtomicBool::new(false);
static GUILD_BAR_TRAMP: AtomicUsize = AtomicUsize::new(0);
static CHANNEL_LIST_TRAMP: AtomicUsize = AtomicUsize::new(0);
static HEADER_BAR_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static USER_AREA_PANEL_TRAMP: AtomicUsize = AtomicUsize::new(0);
static RESOLVE_FONT_TRAMP: AtomicUsize = AtomicUsize::new(0);
static NATIVE_AUDIO_TRAMP: AtomicUsize = AtomicUsize::new(0);
static LOAD_BUNDLED_SOUND_TRAMP: AtomicUsize = AtomicUsize::new(0);
static FONT_LOADER_ENABLED: AtomicBool = AtomicBool::new(false);
static FONT_LOADER_CODE: AtomicBool = AtomicBool::new(false);
static FONT_LOADER_FAMILY: AtomicPtr<&'static str> = AtomicPtr::new(std::ptr::null_mut());
static FONT_INTERNED: Mutex<Option<HashMap<String, &'static &'static str>>> = Mutex::new(None);
static FONT_REGISTERED: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static FONT_ADD_FONTS: AtomicUsize = AtomicUsize::new(0);
static FONT_ALLOC: AtomicUsize = AtomicUsize::new(0);
static FONT_PENDING: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());
static FONT_PENDING_READY: AtomicBool = AtomicBool::new(false);

// Live-patchable `mov w8, #0x43480000` (200.0f32) addresses for VolumeBooster:
// UI sliders operate in perceptual %, while backend voice setters clamp linear amplitude %.
#[cfg(target_arch = "aarch64")]
static VOL_PERCEPTUAL_SITES: Mutex<Vec<usize>> = Mutex::new(Vec::new());
#[cfg(target_arch = "aarch64")]
static VOL_AMPLITUDE_SITES: Mutex<Vec<usize>> = Mutex::new(Vec::new());
// Live-patchable `fmov s1, #2.0` (`0x1e201001`) addresses for UnlockedAvatarZoom, `movss` loads of 2.0 on x86-64.
static ZOOM_CLAMP_SITES: Mutex<Vec<usize>> = Mutex::new(Vec::new());
#[cfg(target_arch = "x86_64")]
static ZOOM_CELL: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "x86_64")]
static VOL_CELL: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "x86_64")]
static TYPING_PULSE_CONFIG: Mutex<Option<(usize, [u8; 32])>> = Mutex::new(None);
// Live-patchable `(addr, orig_word, enabled_word)` for CleanerChannelGroups.
static CLEANER_GROUPS_SITE: Mutex<Option<(usize, u32, u32)>> = Mutex::new(None);
// Live-patchable `(addr, orig_word, enabled_word)` for PlainFolderIcon.
static PLAIN_FOLDER_SITE: Mutex<Option<(usize, u32, u32)>> = Mutex::new(None);

fn read_u32(image: &Image, addr: usize) -> Option<u32> {
    Some(u32::from_le_bytes(image.read(addr, 4)?.try_into().ok()?))
}

fn read_vtable_fn(image: &Image, slot_addr: usize) -> Option<usize> {
    let raw = u64::from_le_bytes(image.read(slot_addr, 8)?.try_into().ok()?);
    let cand = raw as usize;
    if cand >= image.base && cand < image.base + image.size {
        return Some(cand);
    }
    if (raw >> 63) == 0 {
        let rva = (raw & 0x000f_ffff_ffff) as usize;
        if rva > 0 && rva < image.size {
            return Some(image.base + rva);
        }
    }
    None
}

fn functions_referencing(image: &Image, needle: &[u8]) -> BTreeSet<usize> {
    image
        .find(needle)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect()
}

/// Find every `ADRP + ADD` materialized address inside `[start, end)`.
fn adrp_add_targets(image: &Image, start: usize, end: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut pc = start;
    while pc + 8 <= end {
        if let (Some(w0), Some(w1)) = (read_u32(image, pc), read_u32(image, pc + 4)) {
            if let (Ins::Adrp { rd, page }, Ins::Add { rn, imm, .. }) =
                (arm64::decode(w0, pc), arm64::decode(w1, pc + 4))
            {
                if rd == rn && imm >= 0 {
                    out.push((pc, page.wrapping_add(imm as usize)));
                }
            }
        }
        pc += 4;
    }
    out
}

fn address_loads(image: &Image, start: usize, end: usize) -> Vec<(usize, usize)> {
    if image.arm64 {
        return adrp_add_targets(image, start, end);
    }
    x86_code(image, start, end)
        .into_iter()
        .filter(|ins| ins.mnemonic() == Mnemonic::Lea && ins.is_ip_rel_memory_operand())
        .map(|ins| (ins.ip() as usize, ins.ip_rel_memory_address() as usize))
        .collect()
}

fn x86_code(image: &Image, start: usize, end: usize) -> Vec<Instruction> {
    let Some(bytes) = end.checked_sub(start).and_then(|len| image.read(start, len)) else {
        return Vec::new();
    };
    Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
        .into_iter()
        .collect()
}

/// Follow up to 3 unconditional tail-jump (`B target`) thunks.
fn follow_tail_branches(image: &Image, mut func: usize) -> usize {
    for _ in 0..3 {
        let Some((start, end)) = image.function_bounds(func) else {
            break;
        };
        let mut last_b = None;
        let mut pc = start;
        while pc + 4 <= end {
            if let Some(w) = read_u32(image, pc) {
                if let Ins::B(target) = arm64::decode(w, pc) {
                    if target < start || target >= end {
                        last_b = Some(target);
                    }
                }
            }
            pc += 4;
        }
        // Only follow pure thunk functions (very small body ending in `B`).
        if end - start <= 0x20 {
            if let Some(next) = last_b {
                func = next;
                continue;
            }
        }
        break;
    }
    func
}

/// Find `mov w8, #0x43480000` (200.0f32: `0x52a86908`) inside `[start, end)`.
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn find_mov_w8_200f(image: &Image, start: usize, end: usize) -> Option<usize> {
    const MOV_W8_200F: u32 = 0x52a8_6908; // movz w8, #0x4348, lsl #16
    let mut pc = start;
    while pc + 4 <= end {
        if read_u32(image, pc) == Some(MOV_W8_200F) {
            return Some(pc);
        }
        pc += 4;
    }
    None
}

fn functions_referencing_cells(image: &Image, needle: &[u8]) -> BTreeSet<usize> {
    image
        .find(needle)
        .into_iter()
        .flat_map(|at| image.pointer_refs(at))
        .flat_map(|cell| image.lea_refs(cell))
        .filter_map(|site| image.function_start(site))
        .collect()
}

fn x86_calls(image: &Image, start: usize, end: usize) -> Vec<usize> {
    x86_code(image, start, end)
        .into_iter()
        .filter(|ins| ins.mnemonic() == Mnemonic::Call)
        .filter_map(|ins| match ins.op0_kind() {
            OpKind::NearBranch64 => Some(ins.near_branch_target() as usize),
            OpKind::Memory if ins.is_ip_rel_memory_operand() => {
                read_vtable_fn(image, ins.ip_rel_memory_address() as usize)
            }
            _ => None,
        })
        .collect()
}

fn x86_body(image: &Image, func: usize) -> Option<((usize, usize), Vec<Instruction>)> {
    let (start, end) = image.function_bounds(func)?;
    Some(((start, end), x86_code(image, start, end)))
}

fn x86_has_immediate(ins: &Instruction, value: u64) -> bool {
    (0..ins.op_count()).any(|op| {
        matches!(
            ins.op_kind(op),
            OpKind::Immediate8
                | OpKind::Immediate16
                | OpKind::Immediate32
                | OpKind::Immediate64
                | OpKind::Immediate8to16
                | OpKind::Immediate8to32
                | OpKind::Immediate8to64
                | OpKind::Immediate32to64
        ) && ins.immediate(op) == value
    })
}

fn x86_entry(image: &Image, target: usize, arguments: usize) -> Result<usize, String> {
    if !image.arm64 {
        crate::utils::arguments::forwards(image, target, arguments)
            .map_err(|refusal| refusal.describe("hook target"))?;
    }
    Ok(target)
}

// ---------------------------------------------------------------------------
// 1. DisableCallIdle — `CallIdleManager::arm_idle_timer`
// ---------------------------------------------------------------------------

pub fn locate_disable_call_idle(image: &Image) -> Result<usize, String> {
    let f1 = functions_referencing(image, b"CallIdleManager");
    let f2 = functions_referencing(image, b"2026-10-camp-in-dm");
    let mut tail_targets = Vec::new();
    if !image.arm64 {
        let cells = functions_referencing_cells(image, b"2026-10-camp-in-dm");
        for wrapper in f1.iter().filter(|f| f2.contains(f) || cells.contains(f)) {
            let Some(((start, end), code)) = x86_body(image, *wrapper) else {
                continue;
            };
            for ins in code
                .iter()
                .filter(|ins| ins.mnemonic() == Mnemonic::Jmp && ins.op0_kind() == OpKind::NearBranch64)
            {
                let target = ins.near_branch_target() as usize;
                if !(start..end).contains(&target)
                    && x86_body(image, target)
                        .is_some_and(|(_, body)| body.iter().any(|ins| x86_has_immediate(ins, 180)))
                {
                    tail_targets.push(target);
                }
            }
        }
        tail_targets.sort_unstable();
        tail_targets.dedup();
        return match tail_targets[..] {
            [arm_timer] => x86_entry(image, arm_timer, 2),
            _ => Err(format!(
                "CallIdleManager::arm_idle_timer not unique ({})",
                tail_targets.len()
            )),
        };
    }
    for wrapper in f1.intersection(&f2).copied() {
        let Some((start, end)) = image.function_bounds(wrapper) else {
            continue;
        };
        let mut pc = start;
        while pc + 4 <= end {
            if let Some(w) = read_u32(image, pc) {
                if let Ins::B(target) = arm64::decode(w, pc) {
                    if target < start || target >= end {
                        // Verify target arms the 180s (`0xb4`) idle disconnect timer.
                        if let Some((ts, te)) = image.function_bounds(target) {
                            let mut tpc = ts;
                            while tpc + 4 <= te {
                                if let Some(tw) = read_u32(image, tpc) {
                                    if matches!(arm64::decode(tw, tpc), Ins::Mov { rd: 1, imm: 180 }) {
                                        tail_targets.push(target);
                                        break;
                                    }
                                }
                                tpc += 4;
                            }
                        }
                    }
                }
            }
            pc += 4;
        }
    }
    tail_targets.sort_unstable();
    tail_targets.dedup();
    match tail_targets[..] {
        [arm_timer] => Ok(arm_timer),
        _ => Err(format!(
            "CallIdleManager::arm_idle_timer not unique ({})",
            tail_targets.len()
        )),
    }
}

extern "C-unwind" fn call_idle_detour(app: *const c_void, force_reset: u8) {
    if settings_model::get_or("plugins.DisableCallIdle.enabled", false) {
        return;
    }
    let orig = CALL_IDLE_TRAMP.load(Ordering::Acquire);
    if orig != 0 {
        let f: extern "C-unwind" fn(*const c_void, u8) = unsafe { std::mem::transmute(orig) };
        f(app, force_reset);
    }
}

// ---------------------------------------------------------------------------
// 2. UnlimitedAccounts — `can_add_account(&mut NoticeState, count: usize) -> bool`
// ---------------------------------------------------------------------------

pub fn locate_unlimited_accounts(image: &Image) -> Result<usize, String> {
    let refs: Vec<usize> = image
        .find(b"accounts-add")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    let [site] = refs[..] else {
        return Err(format!("accounts-add ref not unique ({})", refs.len()));
    };
    let (_, render_end) = image
        .function_bounds(site)
        .ok_or_else(|| "MultiAccountsList::render bounds missing".to_owned())?;

    // Inspect callees shortly after `"accounts-add"` to find the on_click closure chain
    // that reaches a callee containing `cmp x1, #5` (`SUBS xzr, x1, #5`).
    let has_cmp_x1_5 = |fn_start: usize| -> bool {
        let Some((s, e)) = image.function_bounds(fn_start) else {
            return false;
        };
        if e - s > 0x100 {
            return false;
        }
        if !image.arm64 {
            return x86_code(image, s, e).iter().any(|ins| {
                ins.mnemonic() == Mnemonic::Cmp && ins.op0_kind() == OpKind::Register && x86_has_immediate(ins, 5)
            });
        }
        let mut pc = s;
        while pc + 4 <= e {
            if let Some(w) = read_u32(image, pc) {
                if matches!(arm64::decode(w, pc), Ins::Add { rd: 31, rn: 1, imm: -5, flags: true }) {
                    return true;
                }
            }
            pc += 4;
        }
        false
    };
    let callees = |start: usize, end: usize| -> Vec<usize> {
        if image.arm64 {
            image
                .calls_in(start, end)
                .into_iter()
                .map(|(_, target)| target)
                .collect()
        } else {
            x86_calls(image, start, end)
        }
    };

    let mut hits = Vec::new();
    for reg_fn in callees(site, (site + 0x120).min(render_end)) {
        let Some((rs, re)) = image.function_bounds(reg_fn) else {
            continue;
        };
        for (_, vt1) in address_loads(image, rs, re) {
            let Some(cb1) = read_vtable_fn(image, vt1 + 32) else {
                continue;
            };
            let Some((c1s, c1e)) = image.function_bounds(cb1) else {
                continue;
            };
            for (_, vt2) in address_loads(image, c1s, c1e) {
                let Some(cb2) = read_vtable_fn(image, vt2 + 32) else {
                    continue;
                };
                let on_add = if image.arm64 {
                    follow_tail_branches(image, cb2)
                } else {
                    x86_code(image, cb2, cb2 + 0x20)
                        .into_iter()
                        .take_while(|ins| !matches!(ins.mnemonic(), Mnemonic::Call | Mnemonic::Ret))
                        .find(|ins| ins.code() == Code::Jmp_rel32_64)
                        .map_or(cb2, |ins| ins.near_branch_target() as usize)
                };
                let Some((os, oe)) = image.function_bounds(on_add) else {
                    continue;
                };
                for callee in callees(os, oe) {
                    if has_cmp_x1_5(callee) {
                        hits.push(callee);
                    }
                }
                // Also follow a single non-thunk tail `B` inside `cb2`.
                let Some((c2s, c2e)) = image.function_bounds(cb2).filter(|_| image.arm64) else {
                    continue;
                };
                let mut pc = c2s;
                while pc + 4 <= c2e {
                    if let Some(w) = read_u32(image, pc) {
                        if let Ins::B(target) = arm64::decode(w, pc) {
                            if target < c2s || target >= c2e {
                                let dest = follow_tail_branches(image, target);
                                if let Some((ds, de)) = image.function_bounds(dest) {
                                    for (_, callee) in image.calls_in(ds, de) {
                                        if has_cmp_x1_5(callee) {
                                            hits.push(callee);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    pc += 4;
                }
            }
        }
    }
    hits.sort_unstable();
    hits.dedup();
    match hits[..] {
        [target] => x86_entry(image, target, 2),
        _ => Err(format!("can_add_account not unique ({})", hits.len())),
    }
}

extern "C-unwind" fn can_add_account_detour(notice_state: *mut c_void, count: usize) -> u8 {
    if settings_model::get_or("plugins.UnlimitedAccounts.enabled", false) {
        let max = settings_model::value("plugins.UnlimitedAccounts.maxAccounts")
            .and_then(|v| v.as_f64())
            .map(|n| n.max(0.0).round() as usize)
            .unwrap_or(0);
        return if max > 0 { u8::from(count < max) } else { 1 };
    }
    let orig = UNLIMITED_ACC_TRAMP.load(Ordering::Acquire);
    if orig != 0 {
        let f: extern "C-unwind" fn(*mut c_void, usize) -> u8 = unsafe { std::mem::transmute(orig) };
        f(notice_state, count)
    } else {
        1
    }
}

// ---------------------------------------------------------------------------
// 3. BypassPinPrompt — both `pin_message_shared::toggle` dispatchers (`w2 = 1`)
// ---------------------------------------------------------------------------

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn locate_bypass_pin_prompt(image: &Image) -> Result<(usize, usize), String> {
    let closure_fns: Vec<usize> = functions_referencing(
        image,
        b"discord_desktop_chat::chat::dialogs::pin_message_shared::toggle::{{closure}}",
    )
    .into_iter()
    .collect();
    let [hop0] = closure_fns[..] else {
        return Err(format!("pin closure not unique ({})", closure_fns.len()));
    };
    let mut hop1s: Vec<usize> = image
        .call_refs(hop0)
        .into_iter()
        .filter_map(|s| image.function_start(s))
        .collect();
    hop1s.sort_unstable();
    hop1s.dedup();
    let [hop1] = hop1s[..] else {
        return Err(format!("pin hop1 not unique ({})", hop1s.len()));
    };
    let mut toggles: Vec<usize> = image
        .call_refs(hop1)
        .into_iter()
        .filter_map(|s| image.function_start(s))
        .collect();
    toggles.sort_unstable();
    toggles.dedup();
    let [toggle] = toggles[..] else {
        return Err(format!("pin toggle fn not unique ({})", toggles.len()));
    };
    let mut dispatchers: Vec<usize> = image
        .call_refs(toggle)
        .into_iter()
        .filter_map(|s| image.function_start(s))
        .collect();
    dispatchers.sort_unstable();
    dispatchers.dedup();
    match dispatchers[..] {
        [a, b] => Ok((a, b)),
        _ => Err(format!("pin dispatchers expected 2, found {}", dispatchers.len())),
    }
}

#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
pub fn locate_bypass_pin_prompt_x86(image: &Image) -> Result<usize, String> {
    let toggles = image.functions_at_column(b"dialogs/pin_message_shared.rs", 10);
    let [(toggle, _)] = toggles[..] else {
        return Err(format!(
            "pin_message_shared::toggle not unique ({} matches)",
            toggles.len()
        ));
    };
    x86_entry(image, toggle, 5)
}

extern "C-unwind" fn pin_a_detour(a0: usize, a1: usize, skip_confirm: usize, a3: usize, a4: usize) -> usize {
    let skip = if settings_model::get_or("plugins.BypassPinPrompt.enabled", false) {
        1
    } else {
        skip_confirm
    };
    let orig = PIN_A_TRAMP.load(Ordering::Acquire);
    let f: extern "C-unwind" fn(usize, usize, usize, usize, usize) -> usize = unsafe { std::mem::transmute(orig) };
    f(a0, a1, skip, a3, a4)
}

#[cfg(target_arch = "aarch64")]
extern "C" fn pin_b_detour(a0: usize, a1: usize, skip_confirm: usize, a3: usize, a4: usize) -> usize {
    let skip = if settings_model::get_or("plugins.BypassPinPrompt.enabled", false) {
        1
    } else {
        skip_confirm
    };
    let orig = PIN_B_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(usize, usize, usize, usize, usize) -> usize = unsafe { std::mem::transmute(orig) };
    f(a0, a1, skip, a3, a4)
}

// ---------------------------------------------------------------------------
// 4. LimitlessScreenshare — `can_use_stream_quality(...) -> bool`
// ---------------------------------------------------------------------------

pub fn locate_limitless_screenshare(image: &Image) -> Result<usize, String> {
    let f1 = functions_referencing(image, b"2026-05-frontier-tuning");
    let f2 = functions_referencing(image, b"useStreamSettingsItems");
    if !image.arm64 {
        let mut hits = Vec::new();
        for owner in f1.union(&f2) {
            let Some(((os, oe), _)) = x86_body(image, *owner) else {
                continue;
            };
            for (_, callee) in image.calls_in(os, oe) {
                let Some((_, code)) = x86_body(image, callee) else {
                    continue;
                };
                for (i, ins) in code
                    .iter()
                    .enumerate()
                    .filter(|(_, ins)| ins.mnemonic() == Mnemonic::Call)
                {
                    let sixth = code[i.saturating_sub(8)..i].iter().any(|prev| {
                        prev.mnemonic() == Mnemonic::Mov
                            && x86_has_immediate(prev, 60)
                            && (matches!(prev.op0_register(), Register::R9 | Register::R9D)
                                || prev.op0_kind() == OpKind::Memory
                                    && prev.memory_base() == Register::RSP
                                    && prev.memory_displacement64() == 0x28)
                    });
                    if sixth && ins.op0_kind() == OpKind::NearBranch64 {
                        hits.push(ins.near_branch_target() as usize);
                    }
                }
            }
        }
        hits.sort_unstable();
        hits.dedup();
        return match hits[..] {
            [pred] => x86_entry(image, pred, 6),
            _ => Err(format!("can_use_stream_quality not unique ({})", hits.len())),
        };
    }
    let owners: Vec<usize> = f1.intersection(&f2).copied().collect();
    let [owner] = owners[..] else {
        return Err(format!(
            "stream settings owner not unique ({} matches)",
            owners.len()
        ));
    };
    let (os, oe) = image
        .function_bounds(owner)
        .ok_or_else(|| "stream settings owner bounds missing".to_owned())?;

    // Find callee that itself invokes `can_use_stream_quality` right after `mov w5, #60` (`0x3c`).
    let mut hits = Vec::new();
    for (_, callee) in image.calls_in(os, oe) {
        let Some((cs, ce)) = image.function_bounds(callee) else {
            continue;
        };
        for (call_pc, target) in image.calls_in(cs, ce) {
            if call_pc >= cs + 4 {
                if let Some(prev) = read_u32(image, call_pc - 4) {
                    if matches!(arm64::decode(prev, call_pc - 4), Ins::Mov { rd: 5, imm: 60 }) {
                        hits.push(target);
                    }
                }
            }
        }
    }
    hits.sort_unstable();
    hits.dedup();
    match hits[..] {
        [pred] => Ok(pred),
        _ => Err(format!("can_use_stream_quality not unique ({})", hits.len())),
    }
}

extern "C-unwind" fn screenshare_quality_detour(
    a0: usize,
    a1: usize,
    a2: usize,
    a3: usize,
    a4: usize,
    a5: usize,
) -> u8 {
    if settings_model::get_or("plugins.LimitlessScreenshare.enabled", false) {
        return 1;
    }
    let orig = SCREENSHARE_TRAMP.load(Ordering::Acquire);
    let f: extern "C-unwind" fn(usize, usize, usize, usize, usize, usize) -> u8 = unsafe { std::mem::transmute(orig) };
    f(a0, a1, a2, a3, a4, a5)
}

// ---------------------------------------------------------------------------
// 5. StreamingCodecDisabler — `build_video_codec_offers(caps, len, sret x8)`
// ---------------------------------------------------------------------------

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn locate_streaming_codec_disabler(image: &Image) -> Result<usize, String> {
    let mut hop0s = BTreeSet::new();
    for at in image.find(b"AV1H265H264VP8VP9") {
        // Intersect functions referencing `"AV1"` (+0), `"H265"` (+3), and `"H264"` (+7).
        let refs_at = |off: usize| -> BTreeSet<usize> {
            image
                .lea_refs(at + off)
                .into_iter()
                .filter_map(|site| image.function_start(site))
                .collect()
        };
        let av1 = refs_at(0);
        let h265 = refs_at(3);
        let h264 = refs_at(7);
        for f in h265.intersection(&av1).copied() {
            if h264.contains(&f) {
                hop0s.insert(f);
            }
        }
    }
    let mut valid_builders = Vec::new();
    for hop0 in hop0s {
        let mut hop1s: Vec<usize> = image
            .call_refs(hop0)
            .into_iter()
            .filter_map(|s| image.function_start(s))
            .collect();
        hop1s.sort_unstable();
        hop1s.dedup();
        let [hop1] = hop1s[..] else {
            continue;
        };
        let mut builders: Vec<usize> = image
            .call_refs(hop1)
            .into_iter()
            .filter_map(|s| image.function_start(s))
            .collect();
        builders.sort_unstable();
        builders.dedup();
        if let [builder] = builders[..] {
            valid_builders.push(builder);
        }
    }
    valid_builders.sort_unstable();
    valid_builders.dedup();
    match valid_builders[..] {
        [builder] => Ok(builder),
        _ => Err(format!(
            "build_video_codec_offers not unique ({})",
            valid_builders.len()
        )),
    }
}

#[cfg(target_arch = "aarch64")]
extern "C" fn codec_offers_detour(caps_ptr: *const [u8; 5], caps_len: usize, sret_out: *mut u8) {
    let tramp = CODEC_OFFERS_TRAMP.load(Ordering::Acquire);
    if !settings_model::get_or("plugins.StreamingCodecDisabler.enabled", false)
        || caps_ptr.is_null()
        || caps_len == 0
        || caps_len > 64
    {
        unsafe {
            arm64::call_sret(tramp, sret_out, [caps_ptr as usize, caps_len, 0, 0, 0, 0, 0, 0]);
        }
        return;
    }

    let dis_av1 = settings_model::get_or("plugins.StreamingCodecDisabler.disableAv1Codec", false);
    let dis_h265 = settings_model::get_or("plugins.StreamingCodecDisabler.disableH265Codec", false);
    let dis_h264 = settings_model::get_or("plugins.StreamingCodecDisabler.disableH264Codec", false);
    let dis_vp8 = settings_model::get_or("plugins.StreamingCodecDisabler.disableVP8Codec", false);
    let dis_vp9 = settings_model::get_or("plugins.StreamingCodecDisabler.disableVP9Codec", false);
    if !(dis_av1 || dis_h265 || dis_h264 || dis_vp8 || dis_vp9) {
        unsafe {
            arm64::call_sret(tramp, sret_out, [caps_ptr as usize, caps_len, 0, 0, 0, 0, 0, 0]);
        }
        return;
    }

    // SAFETY: `caps_ptr` points to `caps_len` valid 5-byte `CodecCap` entries.
    let slice = unsafe { std::slice::from_raw_parts(caps_ptr, caps_len) };
    let mut filtered = Vec::with_capacity(caps_len);
    for &entry in slice {
        let disabled = match entry[4] {
            0 => dis_av1,
            1 => dis_h265,
            2 => dis_h264,
            3 => dis_vp8,
            4 => dis_vp9,
            _ => false,
        };
        if !disabled {
            filtered.push(entry);
        }
    }
    // Never leave the offer list completely empty; fall back to VP8 (3) or original slice.
    if filtered.is_empty() {
        for &entry in slice {
            if entry[4] == 3 {
                filtered.push(entry);
            }
        }
    }
    let (ptr, len) = if filtered.is_empty() {
        (caps_ptr, caps_len)
    } else {
        (filtered.as_ptr(), filtered.len())
    };
    unsafe {
        arm64::call_sret(tramp, sret_out, [ptr as usize, len, 0, 0, 0, 0, 0, 0]);
    }
}

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_codec_offers_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_codec_offers_entry",
    ".p2align 2",
    "_eq_codec_offers_entry:",
    "    mov x2, x8",
    "    b {detour}",
    detour = sym codec_offers_detour,
);

// ---------------------------------------------------------------------------
// 6. NoRPC — `RpcServerFuture::poll` -> `Poll::Ready(())` (`0`)
// ---------------------------------------------------------------------------

pub fn locate_no_rpc(image: &Image) -> Result<usize, String> {
    let fns: Vec<usize> = functions_referencing(
        image,
        b"rpc: every discord-ipc slot and RPC port is taken; this account has no local RPC",
    )
    .into_iter()
    .collect();
    match fns[..] {
        [poll_fn] => x86_entry(image, poll_fn, 2),
        _ => Err(format!("RpcServerFuture::poll not unique ({})", fns.len())),
    }
}

extern "C-unwind" fn no_rpc_poll_detour(fut: *mut c_void, cx: *mut c_void) -> u8 {
    if settings_model::get_or("plugins.NoRPC.enabled", false) {
        // Leave generator state at 0 (Unresumed) so `drop_in_place` frees all fields cleanly.
        return 0;
    }
    let orig = NO_RPC_TRAMP.load(Ordering::Acquire);
    let f: extern "C-unwind" fn(*mut c_void, *mut c_void) -> u8 = unsafe { std::mem::transmute(orig) };
    f(fut, cx)
}

// ---------------------------------------------------------------------------
// 7. VolumeBooster — perceptual clamp hook + live 200.0f32 immediate patches
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub struct VolumeBoosterTargets {
    pub amp_to_perceptual_f32: usize,
    pub amp_to_perceptual_inner: usize,
    pub perceptual_sites: Vec<usize>,
    pub amplitude_sites: Vec<usize>,
}

pub fn locate_volume_booster(image: &Image) -> Result<VolumeBoosterTargets, String> {
    let f1 = functions_referencing(image, b"USER_VOLUME");
    let f2 = functions_referencing(image, b"user-volume");
    let slider_fns: Vec<usize> = f1.intersection(&f2).copied().collect();
    if slider_fns.is_empty() {
        return Err("USER_VOLUME slider_for not found".to_owned());
    }

    if !image.arm64 {
        // x86 loads 200.0 from constant pools: the f32 slider and backend clamps and the f64 perceptual clamp.
        let loads_200 = |start: usize, end: usize| -> Vec<(usize, MemorySize)> {
            x86_code(image, start, end)
                .into_iter()
                .filter(|ins| ins.is_ip_rel_memory_operand())
                .filter(|ins| {
                    let at = ins.ip_rel_memory_address() as usize;
                    match ins.memory_size() {
                        MemorySize::Float32 => read_u32(image, at) == Some(200.0f32.to_bits()),
                        MemorySize::Float64 => image.read(at, 8) == Some(&200.0f64.to_le_bytes()[..]),
                        _ => false,
                    }
                })
                .map(|ins| (ins.ip() as usize, ins.memory_size()))
                .collect()
        };
        let mut amp_fns = Vec::new();
        let mut perceptual_sites = Vec::new();
        for (start, end) in slider_fns.iter().filter_map(|&f| image.function_bounds(f)) {
            for (cs, ce) in x86_calls(image, start, end)
                .into_iter()
                .filter_map(|callee| image.function_bounds(callee))
            {
                for (site, size) in loads_200(cs, ce) {
                    if size == MemorySize::Float32 {
                        perceptual_sites.push(site);
                    } else if ce - cs <= 0x100 {
                        amp_fns.push(cs);
                        perceptual_sites.push(site);
                    }
                }
            }
        }
        amp_fns.sort_unstable();
        amp_fns.dedup();
        let [amp_to_perceptual_f32] = amp_fns[..] else {
            return Err(format!(
                "amplitude_to_perceptual not unique ({} matches)",
                amp_fns.len()
            ));
        };
        for (start, end) in functions_referencing(image, b"stream-volume-slider")
            .into_iter()
            .filter_map(|f| image.function_bounds(f))
        {
            perceptual_sites.extend(loads_200(start, end).into_iter().map(|(site, _)| site));
        }
        let mut amplitude_sites = Vec::new();
        for anchor in [
            b"discord_desktop_voice::voice::user_volume::slider_for::{{closure}}::{{closure}}".as_slice(),
            b"discord_desktop_voice::voice::stream_volume::send_pending::{{closure}}".as_slice(),
        ] {
            for (cs, ce) in functions_referencing(image, anchor)
                .into_iter()
                .filter_map(|f| image.function_bounds(f))
            {
                for (_, vt) in address_loads(image, cs, ce) {
                    for (ps, pe) in [24usize, 32]
                        .into_iter()
                        .filter_map(|off| read_vtable_fn(image, vt + off))
                        .filter_map(|poll| image.function_bounds(poll))
                    {
                        for (vs, ve) in x86_calls(image, ps, pe)
                            .into_iter()
                            .filter_map(|set_vol| image.function_bounds(set_vol))
                        {
                            amplitude_sites.extend(loads_200(vs, ve).into_iter().map(|(site, _)| site));
                        }
                    }
                }
            }
        }
        perceptual_sites.sort_unstable();
        perceptual_sites.dedup();
        amplitude_sites.sort_unstable();
        amplitude_sites.dedup();
        if perceptual_sites.len() < 3 || amplitude_sites.len() < 2 {
            return Err(format!(
                "expected >=3 perceptual and >=2 amplitude VolumeBooster clamp sites, found {} perceptual and {} amplitude",
                perceptual_sites.len(),
                amplitude_sites.len(),
            ));
        }
        return Ok(VolumeBoosterTargets {
            amp_to_perceptual_f32,
            amp_to_perceptual_inner: amp_to_perceptual_f32,
            perceptual_sites,
            amplitude_sites,
        });
    }

    let mut amp_f32 = None;
    let mut amp_inner = None;
    let mut perceptual_sites = Vec::new();
    let mut amplitude_sites = Vec::new();

    for slider_for in slider_fns {
        let Some((s_start, s_end)) = image.function_bounds(slider_for) else {
            continue;
        };
        // Also check direct `mov w8, #0x43480000` (200.0f32) inside the popover/slider itself.
        if let Some(mov_pc) = find_mov_w8_200f(image, s_start, s_end) {
            perceptual_sites.push(mov_pc);
        }
        for (_, callee) in image.calls_in(s_start, s_end) {
            let Some((cs, ce)) = image.function_bounds(callee) else {
                continue;
            };
            // Layer 1: UI slider builder containing `mov w8, #0x43480000` (200.0f32).
            if let Some(mov_pc) = find_mov_w8_200f(image, cs, ce) {
                perceptual_sites.push(mov_pc);
            }
            // Layer 2: `amplitude_to_perceptual_f32` (tiny 9-insn wrapper with `mov x8, #0x4069000000000000` + 1 `bl`).
            if ce - cs <= 0x30 {
                let inner_calls = image.calls_in(cs, ce);
                if inner_calls.len() == 1 {
                    let mut has_200f64 = false;
                    let mut pc = cs;
                    while pc + 4 <= ce {
                        if let Some(w) = read_u32(image, pc) {
                            if w == 0xd2e8_0d28 {
                                // movz x8, #0x4069, lsl #48 (200.0f64)
                                has_200f64 = true;
                            }
                        }
                        pc += 4;
                    }
                    if has_200f64 {
                        amp_f32 = Some(callee);
                        amp_inner = Some(inner_calls[0].1);
                    }
                }
            }
        }
    }

    let (Some(amp_to_perceptual_f32), Some(amp_to_perceptual_inner)) = (amp_f32, amp_inner) else {
        return Err("amplitude_to_perceptual_f32 not found from USER_VOLUME".to_owned());
    };

    // Layer 2b: `stream-volume-slider` perceptual 200.0f32 UI sites (render, drag setter, keyboard handler),
    // excluding the global Output Volume slider (which calls neither `perceptual_to_amplitude_f32` nor
    // references `"stream-volume-slider"`).
    for stream_render in functions_referencing(image, b"stream-volume-slider") {
        if let Some((ss, se)) = image.function_bounds(stream_render) {
            if let Some(mov_pc) = find_mov_w8_200f(image, ss, se) {
                perceptual_sites.push(mov_pc);
            }
        }
    }

    let is_perc_to_amp_wrapper = |cand: usize| -> bool {
        if cand == amp_to_perceptual_f32 {
            return false;
        }
        let Some((cs, ce)) = image.function_bounds(cand) else {
            return false;
        };
        if ce - cs > 0x30 {
            return false;
        }
        let calls = image.calls_in(cs, ce);
        calls.len() == 1 && calls[0].1.abs_diff(amp_to_perceptual_inner) <= 0x1000
    };

    let sb_callees: HashSet<usize> = functions_referencing(image, b"soundboard_volume_setting")
        .into_iter()
        .flat_map(|f| external_callees_of(image, f))
        .collect();
    let sm_callees: HashSet<usize> = functions_referencing(image, b"soundmoji_volume_setting")
        .into_iter()
        .flat_map(|f| external_callees_of(image, f))
        .collect();
    let mut perc_to_amp = sb_callees
        .intersection(&sm_callees)
        .copied()
        .find(|&f| is_perc_to_amp_wrapper(f));
    if perc_to_amp.is_none() {
        if let Some((_, ae)) = image.function_bounds(amp_to_perceptual_f32) {
            if is_perc_to_amp_wrapper(ae) {
                perc_to_amp = Some(ae);
            }
        }
    }
    if let Some(p2a) = perc_to_amp {
        let mut callers: Vec<usize> = image
            .call_refs(p2a)
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .collect();
        callers.sort_unstable();
        callers.dedup();
        for caller in callers {
            if let Some((cs, ce)) = image.function_bounds(caller) {
                if let Some(mov_pc) = find_mov_w8_200f(image, cs, ce) {
                    perceptual_sites.push(mov_pc);
                }
            }
        }
    }

    // Layer 3: direct 1-hop anchors to `set_local_volume` and `set_stream_volume` backend amplitude clamps.
    for anchor in [
        b"discord_desktop_voice::voice::user_volume::slider_for::{{closure}}::{{closure}}".as_slice(),
        b"discord_desktop_voice::voice::stream_volume::send_pending::{{closure}}".as_slice(),
    ] {
        for ctor in functions_referencing(image, anchor) {
            let Some((cs, ce)) = image.function_bounds(ctor) else {
                continue;
            };
            for (_, vt) in adrp_add_targets(image, cs, ce) {
                for off in [24usize, 32] {
                    let Some(poll_fn) = read_vtable_fn(image, vt + off) else {
                        continue;
                    };
                    let Some((ps, pe)) = image.function_bounds(poll_fn) else {
                        continue;
                    };
                    for (_, set_vol) in image.calls_in(ps, pe) {
                        if let Some((vs, ve)) = image.function_bounds(set_vol) {
                            if let Some(mov_pc) = find_mov_w8_200f(image, vs, ve) {
                                amplitude_sites.push(mov_pc);
                            }
                        }
                    }
                }
            }
        }
    }

    perceptual_sites.sort_unstable();
    perceptual_sites.dedup();
    amplitude_sites.sort_unstable();
    amplitude_sites.dedup();
    if perceptual_sites.len() < 4 || amplitude_sites.len() < 2 {
        return Err(format!(
            "expected >=4 perceptual and >=2 amplitude VolumeBooster clamp sites, found {} perceptual and {} amplitude",
            perceptual_sites.len(),
            amplitude_sites.len(),
        ));
    }
    Ok(VolumeBoosterTargets {
        amp_to_perceptual_f32,
        amp_to_perceptual_inner,
        perceptual_sites,
        amplitude_sites,
    })
}

fn volume_boost_max_percent() -> f32 {
    if !settings_model::get_or("plugins.VolumeBooster.enabled", false) {
        return 200.0;
    }
    let mult = settings_model::value("plugins.VolumeBooster.multiplier")
        .and_then(|v| v.as_f64())
        .unwrap_or(2.0)
        .clamp(1.0, 5.0);
    // Snap to 100% steps (200..1000) so IEEE-754 f32 low 16 bits are guaranteed zero
    // for single-instruction `movz w8, #hi16, lsl #16` encoding.
    ((200.0 * mult / 100.0).round() as f32 * 100.0).clamp(200.0, 1000.0)
}

/// Convert a perceptual volume ceiling (`200..=1000%`) into the matching linear amplitude ceiling
/// encoded as the upper 16 bits of an IEEE-754 `f32` for `movz w8, #hi16, lsl #16` (rounded up so
/// the backend never under-clamps the slider max; `0x4348` = `200.0f32` when disabled).
fn volume_boost_amplitude_hi16(enabled: bool, max_pct: f32) -> u32 {
    if !enabled {
        return 0x4348;
    }
    let amp = (100.0 * 10f64.powf((f64::from(max_pct) / 100.0 - 1.0) * 6.0 / 20.0)) as f32;
    (amp.to_bits().saturating_add(0xffff) >> 16).min(0x7f7f)
}

#[cfg(target_arch = "aarch64")]
extern "C" fn amp_to_perceptual_detour(amp: f32) -> f32 {
    let inner = AMP_TO_PERC_INNER.load(Ordering::Relaxed);
    if inner != 0 && settings_model::get_or("plugins.VolumeBooster.enabled", false) {
        let max_pct = f64::from(volume_boost_max_percent());
        let f: extern "C" fn(f64, f64) -> f64 = unsafe { std::mem::transmute(inner) };
        return f(f64::from(amp), max_pct) as f32;
    }
    let orig = AMP_TO_PERC_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(f32) -> f32 = unsafe { std::mem::transmute(orig) };
    f(amp)
}

#[cfg(target_arch = "aarch64")]
fn apply_volume_clamps() {
    let enabled = settings_model::get_or("plugins.VolumeBooster.enabled", false);
    let max_f32 = volume_boost_max_percent();

    let perc_hi16 = (max_f32.to_bits() >> 16) as u32;
    let perc_bytes = (0x52a0_0008u32 | (perc_hi16 << 5)).to_le_bytes(); // movz w8, #hi16, lsl #16
    let perc_sites = VOL_PERCEPTUAL_SITES.lock().unwrap_or_else(|e| e.into_inner()).clone();
    for addr in perc_sites {
        // SAFETY: each site is a verified `movz w8, #hi16, lsl #16` immediate load in host __TEXT.
        let _ = unsafe { crate::utils::sys::write_code(addr, &perc_bytes) };
    }

    let amp_hi16 = volume_boost_amplitude_hi16(enabled, max_f32);
    let amp_bytes = (0x52a0_0008u32 | (amp_hi16 << 5)).to_le_bytes(); // movz w8, #hi16, lsl #16
    let amp_sites = VOL_AMPLITUDE_SITES.lock().unwrap_or_else(|e| e.into_inner()).clone();
    for addr in amp_sites {
        // SAFETY: each site is a verified `movz w8, #hi16, lsl #16` immediate load in host __TEXT.
        let _ = unsafe { crate::utils::sys::write_code(addr, &amp_bytes) };
    }
}

#[cfg(target_arch = "x86_64")]
fn apply_volume_clamps() {
    let cell = VOL_CELL.load(Ordering::Acquire);
    if cell == 0 {
        return;
    }
    let enabled = settings_model::get_or("plugins.VolumeBooster.enabled", false);
    let max_pct = volume_boost_max_percent();
    let amplitude = f32::from_bits(volume_boost_amplitude_hi16(enabled, max_pct) << 16);
    // SAFETY: `cell` is our own 16-byte allocation, only read by the redirected loads.
    unsafe {
        (cell as *mut f32).write_volatile(max_pct);
        (cell as *mut f32).add(1).write_volatile(amplitude);
        (cell as *mut f64).add(1).write_volatile(f64::from(max_pct));
    }
}

fn on_volume_setting_change(key: &str) {
    if key == "plugins.VolumeBooster.enabled" || key == "plugins.VolumeBooster.multiplier" {
        apply_volume_clamps();
    }
}

// ---------------------------------------------------------------------------
// 8. BlockKrisp — `krispGlobalInit(working_dir, log_cb, log_level) -> i32`
// ---------------------------------------------------------------------------

pub fn locate_block_krisp(image: &Image) -> Result<usize, String> {
    let fns: Vec<usize> = functions_referencing(image, b"krispGlobalInit: Null input argument")
        .into_iter()
        .collect();
    match fns[..] {
        [target] => x86_entry(image, target, 3),
        _ => Err(format!("krispGlobalInit not unique ({} matches)", fns.len())),
    }
}

extern "C-unwind" fn krisp_init_detour(working_dir: *const c_void, log_cb: *const c_void, log_level: i32) -> i32 {
    if settings_model::get_or("plugins.BlockKrisp.enabled", false) {
        return 1;
    }
    let orig = KRISP_INIT_TRAMP.load(Ordering::Acquire);
    let f: extern "C-unwind" fn(*const c_void, *const c_void, i32) -> i32 = unsafe { std::mem::transmute(orig) };
    f(working_dir, log_cb, log_level)
}

// ---------------------------------------------------------------------------
// 9. UnlockedAvatarZoom — live FMOV S1, #N.0 on ImageCrop UI slider & set_zoom
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct UnlockedAvatarZoomTargets {
    pub slider_max_site: usize,
    pub set_zoom_max_site: usize,
}

const FMOV_S0_1_0: u32 = 0x1e2e_1000;
const FMOV_S1_1_0: u32 = 0x1e2e_1001;
const FMOV_S1_2_0: u32 = 0x1e20_1001;

// Exact ARM64 FMOV S1, #imm8 encodings for integer zoom multipliers 2..=16.
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
const FMOV_S1_INT_IMM8: [u8; 15] = [
    0x00, // 2.0
    0x08, // 3.0
    0x10, // 4.0
    0x14, // 5.0
    0x18, // 6.0
    0x1c, // 7.0
    0x20, // 8.0
    0x22, // 9.0
    0x24, // 10.0
    0x26, // 11.0
    0x28, // 12.0
    0x2a, // 13.0
    0x2c, // 14.0
    0x2e, // 15.0
    0x30, // 16.0
];

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn encode_fmov_s1_zoom(mult: usize) -> u32 {
    let clamped = mult.clamp(2, 16);
    let imm8 = u32::from(FMOV_S1_INT_IMM8[clamped - 2]);
    0x1e20_1001u32 | (imm8 << 13)
}

pub fn locate_unlocked_avatar_zoom(image: &Image) -> Result<UnlockedAvatarZoomTargets, String> {
    let mut crop_fns: Vec<usize> = image
        .functions_at_column(b"discord-desktop-profile/src/nav/settings/image_crop.rs", 25)
        .into_iter()
        .map(|(start, _)| start)
        .collect();
    crop_fns.sort_unstable();
    crop_fns.dedup();
    if crop_fns.is_empty() {
        return Err("ImageCrop::new not found via image_crop.rs col 25".to_owned());
    }
    if !image.arm64 {
        let loads = |ins: &Instruction, value: f32| {
            ins.mnemonic() == Mnemonic::Movss
                && ins.is_ip_rel_memory_operand()
                && image.read(ins.ip_rel_memory_address() as usize, 4) == Some(&value.to_le_bytes()[..])
        };
        let mut slider_sites = Vec::new();
        let mut roots = Vec::new();
        for &cand in &crop_fns {
            let Some(((cs, ce), _)) = x86_body(image, cand) else {
                continue;
            };
            for (_, callee) in image.calls_in(cs, ce) {
                let Some((_, code)) = x86_body(image, callee) else {
                    continue;
                };
                for pair in code
                    .windows(2)
                    .filter(|pair| loads(&pair[0], 1.0) && loads(&pair[1], 2.0))
                {
                    slider_sites.push(pair[1].ip() as usize);
                    roots.push(cand);
                }
            }
        }
        slider_sites.sort_unstable();
        slider_sites.dedup();
        roots.sort_unstable();
        roots.dedup();
        let (&[slider_max_site], &[crop_new]) = (slider_sites.as_slice(), roots.as_slice()) else {
            return Err(format!(
                "UnlockedAvatarZoom slider max site not unique (sites={}, roots={})",
                slider_sites.len(),
                roots.len()
            ));
        };
        let mut visited = HashSet::new();
        let mut queue = VecDeque::from([(crop_new, 0usize)]);
        let mut set_zoom_sites = Vec::new();
        while let Some((func, depth)) = queue.pop_front() {
            if depth > 6 || visited.len() > 2500 || !visited.insert(func) {
                continue;
            }
            let Some(((fs, fe), code)) = x86_body(image, func) else {
                continue;
            };
            if fe - fs <= 0x100 {
                for (i, _) in code.iter().enumerate().filter(|(_, ins)| loads(ins, 1.0)) {
                    set_zoom_sites.extend(
                        code[i + 1..]
                            .iter()
                            .take(3)
                            .filter(|next| loads(next, 2.0))
                            .map(|next| next.ip() as usize),
                    );
                }
            }
            if depth == 6 || fe - fs > 0x2000 {
                continue;
            }
            let vtables = code
                .iter()
                .filter(|ins| ins.mnemonic() == Mnemonic::Lea && ins.is_ip_rel_memory_operand())
                .filter_map(|ins| read_vtable_fn(image, ins.ip_rel_memory_address() as usize + 0x20));
            let calls = image.calls_in(fs, fe).into_iter().map(|(_, target)| target);
            for next in calls.chain(vtables) {
                if !(fs..fe).contains(&next)
                    && image
                        .function_bounds(next)
                        .is_some_and(|(s, e)| s == next && e - s <= 0x2000)
                {
                    queue.push_back((next, depth + 1));
                }
            }
        }
        set_zoom_sites.sort_unstable();
        set_zoom_sites.dedup();
        let [set_zoom_max_site] = set_zoom_sites[..] else {
            return Err(format!(
                "UnlockedAvatarZoom set_zoom max site not unique ({} matches)",
                set_zoom_sites.len()
            ));
        };
        return Ok(UnlockedAvatarZoomTargets {
            slider_max_site,
            set_zoom_max_site,
        });
    }

    // Site 1: direct callee of an image_crop.rs col 25 function containing `fmov s0, #1.0; fmov s1, #2.0`.
    let mut slider_sites = Vec::new();
    let mut crop_new_candidates = Vec::new();
    for &cand in &crop_fns {
        let Some((c_start, c_end)) = image.function_bounds(cand) else {
            continue;
        };
        let mut found_here = false;
        for (_, callee) in image.calls_in(c_start, c_end) {
            let Some((cs, ce)) = image.function_bounds(callee) else {
                continue;
            };
            let mut pc = cs;
            while pc + 8 <= ce {
                if read_u32(image, pc) == Some(FMOV_S0_1_0) && read_u32(image, pc + 4) == Some(FMOV_S1_2_0) {
                    slider_sites.push(pc + 4);
                    found_here = true;
                }
                pc += 4;
            }
        }
        if found_here {
            crop_new_candidates.push(cand);
        }
    }
    slider_sites.sort_unstable();
    slider_sites.dedup();
    let ([slider_max_site], [crop_new]) = (slider_sites.as_slice(), crop_new_candidates.as_slice()) else {
        return Err(format!(
            "UnlockedAvatarZoom slider max site not unique (sites={}, roots={})",
            slider_sites.len(),
            crop_new_candidates.len()
        ));
    };
    let slider_max_site = *slider_max_site;
    let crop_new = *crop_new;

    // Site 2: Bounded BFS (max 2500 nodes, depth <= 6, handler size <= 0x2000)
    // from `crop_new` across calls + vtables (+0x20) + tail branches to find `ImageCropState::set_zoom`
    // (`<= 0x100` bytes, `fmov s1, #1.0` followed within 16B by `fmov s1, #2.0`).
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    queue.push_back((crop_new, 0usize));
    let mut set_zoom_sites = Vec::new();
    while let Some((func, depth)) = queue.pop_front() {
        if depth > 6 || visited.len() > 2500 || !visited.insert(func) {
            continue;
        }
        let Some((fs, fe)) = image.function_bounds(func) else {
            continue;
        };
        let fsize = fe - fs;
        if fsize <= 0x100 {
            let mut pc = fs;
            while pc + 16 <= fe {
                if read_u32(image, pc) == Some(FMOV_S1_1_0) {
                    for off in [4usize, 8, 12, 16] {
                        if pc + off + 4 <= fe && read_u32(image, pc + off) == Some(FMOV_S1_2_0) {
                            set_zoom_sites.push(pc + off);
                        }
                    }
                }
                pc += 4;
            }
        }
        if depth < 6 && fsize <= 0x2000 {
            for (_, raw_callee) in image.calls_in(fs, fe) {
                let target = follow_tail_branches(image, raw_callee);
                if !visited.contains(&target) && image.function_bounds(target).is_some_and(|(s, e)| e - s <= 0x2000) {
                    queue.push_back((target, depth + 1));
                }
            }
            for (_, vt) in adrp_add_targets(image, fs, fe) {
                if let Some(vf) = read_vtable_fn(image, vt + 0x20) {
                    let target = follow_tail_branches(image, vf);
                    if !visited.contains(&target) && image.function_bounds(target).is_some_and(|(s, e)| e - s <= 0x2000)
                    {
                        queue.push_back((target, depth + 1));
                    }
                }
            }
        }
    }
    set_zoom_sites.sort_unstable();
    set_zoom_sites.dedup();
    let [set_zoom_max_site] = set_zoom_sites[..] else {
        return Err(format!(
            "UnlockedAvatarZoom set_zoom max site not unique ({} matches)",
            set_zoom_sites.len()
        ));
    };

    Ok(UnlockedAvatarZoomTargets {
        slider_max_site,
        set_zoom_max_site,
    })
}

fn avatar_zoom_multiplier() -> usize {
    if !settings_model::get_or("plugins.UnlockedAvatarZoom.enabled", false) {
        return 2;
    }
    settings_model::value("plugins.UnlockedAvatarZoom.zoomMultiplier")
        .and_then(|v| v.as_f64())
        .map(|n| n.round() as usize)
        .unwrap_or(4)
        .clamp(2, 16)
}

#[cfg(target_arch = "aarch64")]
fn apply_avatar_zoom() {
    let insn = encode_fmov_s1_zoom(avatar_zoom_multiplier());
    let bytes = insn.to_le_bytes();
    let sites = ZOOM_CLAMP_SITES.lock().unwrap_or_else(|e| e.into_inner()).clone();
    for addr in sites {
        // SAFETY: each site is a verified `fmov s1, #imm8` instruction in host __TEXT.
        let _ = unsafe { crate::utils::sys::write_code(addr, &bytes) };
    }
}

#[cfg(target_arch = "x86_64")]
fn apply_avatar_zoom() {
    let cell = ZOOM_CELL.load(Ordering::Acquire);
    if cell != 0 {
        // SAFETY: the cell is our own allocation, only read by the redirected `movss` loads.
        unsafe { (cell as *mut f32).write_volatile(avatar_zoom_multiplier() as f32) };
    }
}

fn on_avatar_zoom_setting_change(key: &str) {
    if key == "plugins.UnlockedAvatarZoom.enabled" || key == "plugins.UnlockedAvatarZoom.zoomMultiplier" {
        apply_avatar_zoom();
    }
}

// ---------------------------------------------------------------------------
// 10. NoMosaic — `layout_mosaic(ratios, len, max_width: s0, sret x8)`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub struct NoMosaicTargets {
    pub layout_mosaic: usize,
    pub host_alloc: usize,
    pub host_dealloc: usize,
}

#[repr(C)]
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
struct RawVec<T> {
    cap: usize,
    ptr: *mut T,
    len: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
struct MosaicCol {
    idx_cap: usize,
    idx_ptr: *mut usize,
    idx_len: usize,
    width: f32,
    _pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
struct MosaicRow {
    cols_cap: usize,
    cols_ptr: *mut MosaicCol,
    cols_len: usize,
    height: f32,
    flag: u8,
    _pad: [u8; 3],
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn locate_no_mosaic(image: &Image) -> Result<NoMosaicTargets, String> {
    let notice_fns: Vec<usize> = functions_referencing(image, b"mosaicclip-message-notice")
        .into_iter()
        .collect();
    if notice_fns.len() < 2 {
        return Err(format!("mosaicclip-message-notice callers < 2 ({})", notice_fns.len()));
    }

    // Collect depth-1 and depth-2 callees per notice function, then intersect and filter for `cmp x1, #4`.
    let mut sets: Vec<BTreeSet<usize>> = Vec::with_capacity(notice_fns.len());
    for &f in &notice_fns {
        let mut reachable = BTreeSet::new();
        if let Some((s, e)) = image.function_bounds(f) {
            for (_, c1) in image.calls_in(s, e) {
                reachable.insert(c1);
                if let Some((s2, e2)) = image.function_bounds(c1) {
                    for (_, c2) in image.calls_in(s2, e2) {
                        reachable.insert(c2);
                    }
                }
            }
        }
        sets.push(reachable);
    }

    let mut common = sets[0].clone();
    for s in &sets[1..] {
        common.retain(|x| s.contains(x));
    }

    // `cmp x1, #4` = `subs xzr, x1, #4` = `0xf100_103f`.
    const CMP_X1_4: u32 = 0xf100_103f;
    let mut candidates = Vec::new();
    for f in common {
        let Some((s, e)) = image.function_bounds(f) else {
            continue;
        };
        let mut pc = s;
        while pc + 4 <= e {
            if read_u32(image, pc) == Some(CMP_X1_4) {
                candidates.push(f);
                break;
            }
            pc += 4;
        }
    }
    let [layout_mosaic] = candidates[..] else {
        return Err(format!("layout_mosaic not unique ({} matches)", candidates.len()));
    };

    // Locate host_alloc (via tiny 8-byte `mov w0, #0x20; b host_alloc` thunk called by layout_mosaic)
    // and host_dealloc (`mov w1, #0x40; bl host_dealloc` inside layout_mosaic).
    let Some((ms, me)) = image.function_bounds(layout_mosaic) else {
        return Err("layout_mosaic missing bounds".to_owned());
    };
    const MOV_W0_0X20: u32 = 0x5280_0400; // movz w0, #0x20
    const MOV_W1_0X40: u32 = 0x5280_0801; // movz w1, #0x40

    let mut allocs = Vec::new();
    let mut deallocs = Vec::new();
    for (call_site, callee) in image.calls_in(ms, me) {
        if let Some((ts, te)) = image.function_bounds(callee) {
            if te - ts == 8 && read_u32(image, ts) == Some(MOV_W0_0X20) {
                if let Some(w1) = read_u32(image, ts + 4) {
                    if let Ins::B(dest) = arm64::decode(w1, ts + 4) {
                        allocs.push(dest);
                    }
                }
            }
        }
        if call_site >= ms + 4 && read_u32(image, call_site - 4) == Some(MOV_W1_0X40) {
            if let Some((ds, de)) = image.function_bounds(callee) {
                if de - ds <= 0x10 {
                    deallocs.push(callee);
                }
            }
        }
    }
    allocs.sort_unstable();
    allocs.dedup();
    deallocs.sort_unstable();
    deallocs.dedup();
    let ([host_alloc], [host_dealloc]) = (allocs.as_slice(), deallocs.as_slice()) else {
        return Err(format!(
            "NoMosaic host allocators not unique (alloc={}, dealloc={})",
            allocs.len(),
            deallocs.len()
        ));
    };

    Ok(NoMosaicTargets {
        layout_mosaic,
        host_alloc: *host_alloc,
        host_dealloc: *host_dealloc,
    })
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_no_mosaic_entry",
    ".p2align 2",
    "_eq_no_mosaic_entry:",
    "    mov x2, x8",
    "    b _eq_no_mosaic_detour",
    ".globl _eq_call_no_mosaic_tramp",
    ".p2align 2",
    "_eq_call_no_mosaic_tramp:",
    "    mov x16, x0",
    "    mov x8, x1",
    "    mov x0, x2",
    "    mov x1, x3",
    "    br x16",
);

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_no_mosaic_entry();
    fn eq_call_no_mosaic_tramp(
        tramp: usize,
        sret: *mut RawVec<MosaicRow>,
        ratios: *const f32,
        len: usize,
        max_width: f32,
    );
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C" fn eq_no_mosaic_detour(ratios: *const f32, len: usize, sret: *mut RawVec<MosaicRow>, max_width: f32) {
    let tramp = NO_MOSAIC_TRAMP.load(Ordering::Acquire);
    let alloc_addr = NO_MOSAIC_ALLOC.load(Ordering::Relaxed);
    let dealloc_addr = NO_MOSAIC_DEALLOC.load(Ordering::Relaxed);
    if !settings_model::get_or("plugins.NoMosaic.enabled", false)
        || ratios.is_null()
        || sret.is_null()
        || len <= 1
        || len > 128
        || alloc_addr == 0
        || dealloc_addr == 0
    {
        unsafe { eq_call_no_mosaic_tramp(tramp, sret, ratios, len, max_width) };
        return;
    }

    let host_alloc: extern "C" fn(usize) -> *mut u8 = unsafe { std::mem::transmute(alloc_addr) };
    let host_dealloc: extern "C" fn(*mut u8, usize) = unsafe { std::mem::transmute(dealloc_addr) };
    let out_bytes = len * core::mem::size_of::<MosaicRow>();
    let out_ptr = host_alloc(out_bytes) as *mut MosaicRow;
    if out_ptr.is_null() {
        unsafe { eq_call_no_mosaic_tramp(tramp, sret, ratios, len, max_width) };
        return;
    }

    let mut built = 0usize;
    for i in 0..len {
        let mut tmp = RawVec::<MosaicRow> {
            cap: 0,
            ptr: core::ptr::null_mut(),
            len: 0,
        };
        // Bound each single-item row's width by its aspect ratio * 350px (matching Discord's
        // non-mosaic thumbnail sizing) so portrait/square/landscape images keep distinct widths.
        let ratio = unsafe { *ratios.add(i) };
        let item_max_width = if ratio.is_finite() && ratio > 0.05 {
            (ratio * 350.0).min(max_width).max(160.0)
        } else {
            max_width
        };
        unsafe { eq_call_no_mosaic_tramp(tramp, &mut tmp, ratios.add(i), 1, item_max_width) };
        if tmp.len == 1 && !tmp.ptr.is_null() {
            unsafe {
                let row = *tmp.ptr;
                if row.cols_len >= 1 && !row.cols_ptr.is_null() {
                    let col = &*row.cols_ptr;
                    if col.idx_len >= 1 && !col.idx_ptr.is_null() {
                        *col.idx_ptr = i;
                    }
                }
                *out_ptr.add(built) = row;
                built += 1;
                if tmp.cap > 0 {
                    host_dealloc(tmp.ptr as *mut u8, tmp.cap * core::mem::size_of::<MosaicRow>());
                }
            }
        } else if !tmp.ptr.is_null() && tmp.cap > 0 {
            host_dealloc(tmp.ptr as *mut u8, tmp.cap * core::mem::size_of::<MosaicRow>());
        }
    }

    if built == 0 {
        host_dealloc(out_ptr as *mut u8, out_bytes);
        unsafe { eq_call_no_mosaic_tramp(tramp, sret, ratios, len, max_width) };
        return;
    }

    unsafe {
        *sret = RawVec {
            cap: len,
            ptr: out_ptr,
            len: built,
        };
    }
}

// ---------------------------------------------------------------------------
// 11. NeverPausePreviews — `Client::set_app_visible` + `VideoWants::set_window_visible`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub struct NeverPausePreviewsTargets {
    pub set_app_visible: usize,
    pub set_window_visible: usize,
    pub calls_visibility_update: Option<usize>,
    pub video_policy_set_app_visible: Option<usize>,
}

pub fn locate_never_pause_previews(image: &Image) -> Result<NeverPausePreviewsTargets, String> {
    if !image.arm64 {
        let unique = |needle: &[u8], label: &str| {
            let hits: Vec<usize> = functions_referencing(image, needle).into_iter().collect();
            match hits[..] {
                [only] => Ok(only),
                _ => Err(format!("{label} not unique ({} matches)", hits.len())),
            }
        };
        let calls_before_ret = |func: usize| -> Vec<usize> {
            let Some(((start, end), code)) = x86_body(image, func) else {
                return Vec::new();
            };
            let end = code
                .iter()
                .find(|ins| ins.mnemonic() == Mnemonic::Ret)
                .map_or(end, |ins| ins.ip() as usize);
            x86_calls(image, start, end)
        };
        let set_app_visible = *calls_before_ret(unique(b"app: client told app visibility", "app visibility log")?)
            .last()
            .ok_or("app visibility log makes no call")?;
        // `set_video_pip_open` sends `SetPipOpen` to the video actor, `set_window_visible` sends through the same call.
        let pip_open = *calls_before_ret(unique(b"video: picture in picture reported", "video pip anchor")?)
            .last()
            .ok_or("video pip anchor makes no call")?;
        let sends: Vec<usize> = calls_before_ret(pip_open)
            .into_iter()
            .filter_map(|sender| image.function_bounds(sender))
            .filter(|(start, end)| end - start < 0x60)
            .flat_map(|(start, end)| x86_calls(image, start, end))
            .collect();
        let mut senders: Vec<usize> =
            calls_before_ret(unique(b"voice: app visibility changed", "voice visibility log")?)
                .into_iter()
                .filter(|&sender| {
                    image
                        .function_bounds(sender)
                        .is_some_and(|(start, end)| x86_calls(image, start, end).iter().any(|c| sends.contains(c)))
                })
                .collect();
        senders.sort_unstable();
        senders.dedup();
        let [set_window_visible] = senders[..] else {
            return Err(format!(
                "VideoWants::set_window_visible not unique ({} matches)",
                senders.len()
            ));
        };
        let pair = locate_never_pause_previews_x86(image).ok();
        return Ok(NeverPausePreviewsTargets {
            set_app_visible: x86_entry(image, set_app_visible, 2)?,
            set_window_visible: x86_entry(image, set_window_visible, 2)?,
            calls_visibility_update: pair.map(|(calls, _)| calls),
            video_policy_set_app_visible: pair.map(|(_, policy)| policy),
        });
    }
    // Target A: `Client::set_app_visible` via `"set_app_visible"` command table entry.
    let mut app_visible_candidates = Vec::new();
    for str_addr in image.find(b"set_app_visible") {
        for entry_addr in image.pointer_refs(str_addr) {
            let Some(len_bytes) = image.read(entry_addr + 8, 8) else {
                continue;
            };
            let name_len = u64::from_le_bytes(len_bytes.try_into().unwrap());
            if name_len != 15 {
                continue;
            }
            let Some(handler_fn) = read_vtable_fn(image, entry_addr + 16) else {
                continue;
            };
            let Some((hs, he)) = image.function_bounds(handler_fn) else {
                continue;
            };
            for (_, vt) in adrp_add_targets(image, hs, he) {
                let Some(poll_fn) = read_vtable_fn(image, vt + 24) else {
                    continue;
                };
                let Some((ps, pe)) = image.function_bounds(poll_fn) else {
                    continue;
                };
                for (_, callee) in image.calls_in(ps, pe) {
                    let Some((cs, ce)) = image.function_bounds(callee) else {
                        continue;
                    };
                    // `Client::set_app_visible` stores `w19` at `[x21, #0x62]` and has body size 0x180..=0x600.
                    if ce - cs >= 0x180 && ce - cs <= 0x600 {
                        let mut pc = cs;
                        while pc + 4 <= ce {
                            if let Some(w) = read_u32(image, pc) {
                                if matches!(
                                    arm64::decode(w, pc),
                                    Ins::Store { offset: 0x62, size: 1, .. }
                                ) {
                                    app_visible_candidates.push(callee);
                                    break;
                                }
                            }
                            pc += 4;
                        }
                    }
                }
            }
        }
    }
    app_visible_candidates.sort_unstable();
    app_visible_candidates.dedup();
    let [set_app_visible] = app_visible_candidates[..] else {
        return Err(format!(
            "Client::set_app_visible not unique ({} matches)",
            app_visible_candidates.len()
        ));
    };

    // Target B: `VideoWants::set_window_visible` via `"video: picture in picture reported"`
    // -> last `bl` (`set_video_pip_open`) -> `SetPipOpen` (`mov w8, #0x34`) -> next fn (`mov w8, #0x33`).
    const MOV_W8_0X34: u32 = 0x5280_0688; // movz w8, #0x34
    const MOV_W8_0X33: u32 = 0x5280_0668; // movz w8, #0x33

    let pip_fns: Vec<usize> = functions_referencing(image, b"video: picture in picture reported")
        .into_iter()
        .collect();
    let [pip_fn] = pip_fns[..] else {
        return Err(format!("video pip anchor not unique ({} matches)", pip_fns.len()));
    };
    let Some((ps, pe)) = image.function_bounds(pip_fn) else {
        return Err("video pip anchor missing bounds".to_owned());
    };
    let mut win_vis_candidates = Vec::new();
    for (_, callee) in image.calls_in(ps, pe) {
        let Some((cs, ce)) = image.function_bounds(callee) else {
            continue;
        };
        for (_, sub) in image.calls_in(cs, ce) {
            let Some((ss, se)) = image.function_bounds(sub) else {
                continue;
            };
            let has_34 = (ss..se).step_by(4).any(|pc| read_u32(image, pc) == Some(MOV_W8_0X34));
            if has_34 {
                // Next function immediately after `SetPipOpen` contains `mov w8, #0x33`.
                let mut probe = se;
                for _ in 0..4 {
                    let Some((ns, ne)) = image.function_bounds(probe) else {
                        break;
                    };
                    if (ns..ne).step_by(4).any(|pc| read_u32(image, pc) == Some(MOV_W8_0X33)) {
                        win_vis_candidates.push(ns);
                        break;
                    }
                    probe = ne;
                }
            }
        }
    }
    win_vis_candidates.sort_unstable();
    win_vis_candidates.dedup();
    let [set_window_visible] = win_vis_candidates[..] else {
        return Err(format!(
            "VideoWants::set_window_visible not unique ({} matches)",
            win_vis_candidates.len()
        ));
    };

    let calls_visibility_update = {
        let hits: Vec<usize> = functions_referencing(image, b"video: app visibility for calls changed")
            .into_iter()
            .collect();
        match hits[..] {
            [only] => Some(only),
            _ => None,
        }
    };
    let video_policy_set_app_visible = {
        let hits: Vec<usize> = functions_referencing(image, b"video policy: hidden-app timer started")
            .into_iter()
            .collect();
        match hits[..] {
            [only] => Some(only),
            _ => None,
        }
    };

    Ok(NeverPausePreviewsTargets {
        set_app_visible,
        set_window_visible,
        calls_visibility_update,
        video_policy_set_app_visible,
    })
}

pub fn locate_never_pause_previews_x86(image: &Image) -> Result<(usize, usize), String> {
    let unique = |needle: &[u8], label: &str| {
        let hits: Vec<usize> = functions_referencing(image, needle).into_iter().collect();
        match hits[..] {
            [only] => Ok(only),
            _ => Err(format!("{label} not unique ({} matches)", hits.len())),
        }
    };
    let calls = unique(b"video: app visibility for calls changed", "calls visibility update")?;
    let policy = unique(
        b"video policy: hidden-app timer started",
        "video policy set_app_visible",
    )?;
    Ok((x86_entry(image, calls, 2)?, x86_entry(image, policy, 4)?))
}

extern "C-unwind" fn calls_visibility_update_detour(state: *mut c_void, popouts_visible: usize) {
    // When `popouts_visible != 0`, `window_visibility` keeps `calls_visible = true`, preventing
    // both the `"Paused to save resources"` overlay and the downstream media-engine pause.
    let effective = if settings_model::get_or("plugins.NeverPausePreviews.enabled", false) {
        popouts_visible.max(1)
    } else {
        popouts_visible
    };
    let orig = CALLS_VIS_TRAMP.load(Ordering::Acquire);
    let f: extern "C-unwind" fn(*mut c_void, usize) = unsafe { std::mem::transmute(orig) };
    f(state, effective);
}

extern "C-unwind" fn video_policy_set_app_visible_detour(
    policy: *mut c_void,
    visible: u8,
    now_a: u64,
    now_b: u64,
) -> u8 {
    let effective = if settings_model::get_or("plugins.NeverPausePreviews.enabled", false) {
        1
    } else {
        visible
    };
    let orig = VIDEO_POLICY_VIS_TRAMP.load(Ordering::Acquire);
    let f: extern "C-unwind" fn(*mut c_void, u8, u64, u64) -> u8 = unsafe { std::mem::transmute(orig) };
    f(policy, effective, now_a, now_b)
}

extern "C-unwind" fn app_visible_detour(client: *const c_void, visible: u8) {
    let effective = if settings_model::get_or("plugins.NeverPausePreviews.enabled", false) {
        1
    } else {
        visible
    };
    let orig = APP_VISIBLE_TRAMP.load(Ordering::Acquire);
    let f: extern "C-unwind" fn(*const c_void, u8) = unsafe { std::mem::transmute(orig) };
    f(client, effective);
}

extern "C-unwind" fn video_visible_detour(actor: *const c_void, visible: u8) {
    let effective = if settings_model::get_or("plugins.NeverPausePreviews.enabled", false) {
        1
    } else {
        visible
    };
    let orig = VIDEO_VISIBLE_TRAMP.load(Ordering::Acquire);
    let f: extern "C-unwind" fn(*const c_void, u8) = unsafe { std::mem::transmute(orig) };
    f(actor, effective);
}

// ---------------------------------------------------------------------------
// 12. BetterUploadButton — `ChatPane::on_attach_click(pane, click_count, win, cx)`
// ---------------------------------------------------------------------------

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn locate_better_upload_button(image: &Image) -> Result<usize, String> {
    let sites: Vec<usize> = image
        .find(b"CHAT_ATTACH_PLUS_BUTTON_A11Y_LABEL")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    if sites.is_empty() {
        return Err("CHAT_ATTACH_PLUS_BUTTON_A11Y_LABEL not found".to_owned());
    }

    // `cmp x22, #2` = `subs xzr, x22, #2` = `0xf100_0adf`.
    const CMP_X22_2: u32 = 0xf100_0adf;

    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    for site in sites {
        if let Some((_, fe)) = image.function_bounds(site) {
            let end = (site + 0x2a0).min(fe);
            for (_, callee) in image.calls_in(site, end) {
                queue.push_back((follow_tail_branches(image, callee), 0usize));
            }
        }
    }

    let mut matches = Vec::new();
    while let Some((func, depth)) = queue.pop_front() {
        if depth > 5 || visited.len() > 2500 || !visited.insert(func) {
            continue;
        }
        let Some((fs, fe)) = image.function_bounds(func) else {
            continue;
        };
        let fsize = fe - fs;
        if fsize <= 0x100 {
            let cmp_count = (fs..fe)
                .step_by(4)
                .filter(|&pc| read_u32(image, pc) == Some(CMP_X22_2))
                .count();
            if cmp_count >= 2 {
                matches.push(func);
                continue;
            }
        }
        if depth < 5 && fsize <= 0x2000 {
            for (_, raw_callee) in image.calls_in(fs, fe) {
                let next = follow_tail_branches(image, raw_callee);
                if !visited.contains(&next) && image.function_bounds(next).is_some_and(|(s, e)| e - s <= 0x2000) {
                    queue.push_back((next, depth + 1));
                }
            }
            for (_, vt) in adrp_add_targets(image, fs, fe) {
                if let Some(vf) = read_vtable_fn(image, vt + 0x20) {
                    let next = follow_tail_branches(image, vf);
                    if !visited.contains(&next) && image.function_bounds(next).is_some_and(|(s, e)| e - s <= 0x2000) {
                        queue.push_back((next, depth + 1));
                    }
                }
            }
        }
    }
    matches.sort_unstable();
    matches.dedup();
    match matches[..] {
        [target] => Ok(target),
        _ => Err(format!("ChatPane::on_attach_click not unique ({} matches)", matches.len())),
    }
}

#[cfg(target_arch = "aarch64")]
extern "C" fn upload_button_detour(pane: *mut c_void, click_count: usize, window: *mut c_void, cx: *mut c_void) {
    let effective = if settings_model::get_or("plugins.BetterUploadButton.enabled", false) {
        match click_count {
            1 => 2,
            2 => 1,
            other => other,
        }
    } else {
        click_count
    };
    let orig = UPLOAD_BTN_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(*mut c_void, usize, *mut c_void, *mut c_void) = unsafe { std::mem::transmute(orig) };
    f(pane, effective, window, cx);
}

// ---------------------------------------------------------------------------
// 13. NoTypingAnimation — `TypingDots::render` + `run_pulse_animation`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub struct NoTypingAnimationTargets {
    pub typing_dots_render: usize,
    pub run_pulse_animation: usize,
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn locate_no_typing_animation(image: &Image) -> Result<NoTypingAnimationTargets, String> {
    let mut render_fns: Vec<usize> = image
        .functions_at_column(b"leyline/src/typing_dots_native.rs", 9)
        .into_iter()
        .map(|(start, _)| start)
        .collect();
    render_fns.sort_unstable();
    render_fns.dedup();
    let [typing_dots_render] = render_fns[..] else {
        return Err(format!("TypingDots::render not unique ({} matches)", render_fns.len()));
    };
    let Some((rs, re)) = image.function_bounds(typing_dots_render) else {
        return Err("TypingDots::render missing bounds".to_owned());
    };
    // Unique `bl` returning `(bool, f32)` in `(w0, s0)` — immediately followed
    // (within 4..=12 bytes) by both storing `s0` (`str s0, [...]`) and loading
    // `fmov s0, #1.0` (`0x1e2e1000`) for the resting opacity.
    let mut anim_fns = Vec::new();
    for (site, callee) in image.calls_in(rs, re) {
        let has_store_s0 = (4usize..=12)
            .step_by(4)
            .any(|off| site + off + 4 <= re && read_u32(image, site + off).is_some_and(|w| (w & 0xffc0_001f) == 0xbd00_0000));
        let has_fmov_1 = (4usize..=12)
            .step_by(4)
            .any(|off| site + off + 4 <= re && read_u32(image, site + off) == Some(FMOV_S0_1_0));
        if has_store_s0 && has_fmov_1 {
            anim_fns.push(callee);
        }
    }
    anim_fns.sort_unstable();
    anim_fns.dedup();
    let [run_pulse_animation] = anim_fns[..] else {
        return Err(format!(
            "run_pulse_animation not unique ({} matches)",
            anim_fns.len()
        ));
    };
    Ok(NoTypingAnimationTargets {
        typing_dots_render,
        run_pulse_animation,
    })
}

#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
pub fn locate_typing_pulse_config(image: &Image) -> Result<usize, String> {
    let renders = image.functions_at_column(b"leyline/src/typing_dots_native.rs", 9);
    let [(render, _)] = renders[..] else {
        return Err(format!("TypingDots::render not unique ({} matches)", renders.len()));
    };
    let Some((_, code)) = x86_body(image, render) else {
        return Err("TypingDots::render missing bounds".to_owned());
    };
    let blocks: BTreeSet<usize> = code
        .iter()
        .filter(|ins| {
            ins.mnemonic() == Mnemonic::Movups && ins.is_ip_rel_memory_operand() && ins.op1_kind() == OpKind::Memory
        })
        .map(|ins| ins.ip_rel_memory_address() as usize)
        .collect();
    let configs: Vec<usize> = blocks
        .iter()
        .copied()
        .filter(|&at| !blocks.contains(&(at - 16)) && (1..5).all(|i| blocks.contains(&(at + i * 16))))
        .collect();
    match configs[..] {
        [config] => Ok(config),
        _ => Err(format!(
            "run_pulse_animation config not unique ({} matches)",
            configs.len()
        )),
    }
}

#[cfg(target_arch = "x86_64")]
fn apply_typing_pulse_config() {
    let Some((config, original)) = *TYPING_PULSE_CONFIG.lock().unwrap_or_else(|e| e.into_inner()) else {
        return;
    };
    let bytes = if settings_model::get_or("plugins.NoTypingAnimation.enabled", false) {
        [0; 32]
    } else {
        original
    };
    // SAFETY: `config` starts the read-only pulse config TypingDots::render copies, `original` holds its first 32 bytes.
    let _ = unsafe { crate::utils::sys::write_code(config, &bytes) };
}

#[cfg(target_arch = "x86_64")]
fn on_typing_setting_change(key: &str) {
    if key == "plugins.NoTypingAnimation.enabled" {
        apply_typing_pulse_config();
    }
}

thread_local! {
    static IN_TYPING_DOTS: Cell<bool> = const { Cell::new(false) };
}

#[cfg(target_arch = "aarch64")]
struct TypingDotsGuard(bool);

#[cfg(target_arch = "aarch64")]
impl Drop for TypingDotsGuard {
    fn drop(&mut self) {
        IN_TYPING_DOTS.with(|c| c.set(self.0));
    }
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C" fn eq_typing_dots_detour(self_ptr: usize, window: usize, cx: usize, sret_out: *mut u8) {
    let prev = IN_TYPING_DOTS.with(|c| c.get());
    let suppress = settings_model::get_or("plugins.NoTypingAnimation.enabled", false);
    IN_TYPING_DOTS.with(|c| c.set(suppress));
    let _guard = TypingDotsGuard(prev);
    let tramp = TYPING_DOTS_TRAMP.load(Ordering::Acquire);
    unsafe {
        arm64::call_sret(tramp, sret_out, [self_ptr, window, cx, 0, 0, 0, 0, 0]);
    }
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C" fn eq_prepare_pulse_config(orig: *const u8, scratch: *mut u8) -> *const u8 {
    if orig.is_null() || !IN_TYPING_DOTS.with(|c| c.get()) {
        return orig;
    }
    // SAFETY: `orig` may point into read-only `__TEXT,__const`, so we never write to it in place.
    // `scratch` is an 80-byte 16-byte-aligned buffer on `_eq_pulse_anim_entry`'s stack frame that
    // remains live across the `blr x16` call into `PULSE_ANIM_TRAMP`.
    unsafe {
        std::ptr::copy_nonoverlapping(orig, scratch, 80);
        std::ptr::write_bytes(scratch, 0, 32);
    }
    scratch
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_typing_dots_entry",
    ".p2align 2",
    "_eq_typing_dots_entry:",
    "    mov x3, x8",
    "    b _eq_typing_dots_detour",
    ".globl _eq_pulse_anim_entry",
    ".p2align 2",
    "_eq_pulse_anim_entry:",
    "    stp x29, x30, [sp, #-208]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    stp x4, x5, [sp, #48]",
    "    stp x6, x7, [sp, #64]",
    "    str x8, [sp, #80]",
    "    stp d0, d1, [sp, #176]",
    "    stp d2, d3, [sp, #192]",
    "    mov x0, x1",
    "    add x1, sp, #96",
    "    bl _eq_prepare_pulse_config",
    "    mov x16, x0",
    "    ldp x2, x3, [sp, #32]",
    "    ldp x4, x5, [sp, #48]",
    "    ldp x6, x7, [sp, #64]",
    "    ldr x8, [sp, #80]",
    "    ldp d0, d1, [sp, #176]",
    "    ldp d2, d3, [sp, #192]",
    "    ldr x0, [sp, #16]",
    "    mov x1, x16",
    "    adrp x16, {pulse_tramp}@PAGE",
    "    ldr x16, [x16, {pulse_tramp}@PAGEOFF]",
    "    blr x16",
    "    ldp x29, x30, [sp], #208",
    "    ret",
    pulse_tramp = sym PULSE_ANIM_TRAMP,
);

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_typing_dots_entry();
    fn eq_pulse_anim_entry();
    fn eq_gif_load_favs_entry();
    fn eq_role_header_row_entry();
    fn eq_collapse_guild_bar_entry();
    fn eq_collapse_channel_list_entry();
    fn eq_collapse_header_bar_entry();
    fn eq_collapse_user_area_entry();
}

// ---------------------------------------------------------------------------
// ARM64 architectural instruction decoders (used for live single-word patches
// and dynamic struct field offset recovery — zero hex byte patterns)
// ---------------------------------------------------------------------------

fn encode_b(delta_bytes: i64) -> Option<u32> {
    if delta_bytes & 3 != 0 {
        return None;
    }
    let imm26 = delta_bytes >> 2;
    if !(-(1 << 25)..(1 << 25)).contains(&imm26) {
        return None;
    }
    Some(0x1400_0000 | ((imm26 as u32) & 0x03ff_ffff))
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn decode_tbz(w: u32) -> Option<(u8, u8, i64)> {
    // TBZ Rt, #bit, label: op=0110110 (bit 24 == 0, bits 30..25 == 0b011011)
    if (w & 0x7f00_0000) != 0x3600_0000 {
        return None;
    }
    let rt = (w & 0x1f) as u8;
    let bit = (((w >> 31) << 5) | ((w >> 19) & 0x1f)) as u8;
    let raw = ((w >> 5) & 0x3fff) as i32;
    let imm14 = if (raw & 0x2000) != 0 { raw | !0x3fff } else { raw };
    Some((rt, bit, (imm14 as i64) * 4))
}

fn decode_b_ge(w: u32) -> Option<i64> {
    // B.GE label: 01010100 imm19 0 1010 (cond = 0xa)
    if (w & 0xff00_001f) != 0x5400_000a {
        return None;
    }
    let raw = ((w >> 5) & 0x7_ffff) as i32;
    let imm19 = if (raw & 0x4_0000) != 0 { raw | !0x7_ffff } else { raw };
    Some((imm19 as i64) * 4)
}

fn decode_ldrb_uimm(w: u32) -> Option<(u8, u8, usize)> {
    // LDRB Wt, [Xn, #pimm]: 00 111 0 01 01 imm12 Rn Rt
    if (w & 0xffc0_0000) != 0x3940_0000 {
        return None;
    }
    let rt = (w & 0x1f) as u8;
    let rn = ((w >> 5) & 0x1f) as u8;
    let imm = ((w >> 10) & 0xfff) as usize;
    Some((rt, rn, imm))
}

fn decode_cmp_w_imm(w: u32) -> Option<(u8, u32)> {
    // CMP Wn, #imm12 (SUBS WZR, Wn, #imm12, shift=0): 011 10001 00 imm12 Rn 11111
    if (w & 0xffc0_001f) != 0x7100_001f {
        return None;
    }
    let rn = ((w >> 5) & 0x1f) as u8;
    let imm = (w >> 10) & 0xfff;
    Some((rn, imm))
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn decode_movz_w(w: u32) -> Option<(u8, u16, u8)> {
    if (w & 0xff80_0000) != 0x5280_0000 {
        return None;
    }
    let rd = (w & 0x1f) as u8;
    let imm16 = ((w >> 5) & 0xffff) as u16;
    let hw = ((w >> 21) & 0x3) as u8;
    Some((rd, imm16, hw))
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn decode_movk_w(w: u32) -> Option<(u8, u16, u8)> {
    if (w & 0xff80_0000) != 0x7280_0000 {
        return None;
    }
    let rd = (w & 0x1f) as u8;
    let imm16 = ((w >> 5) & 0xffff) as u16;
    let hw = ((w >> 21) & 0x3) as u8;
    Some((rd, imm16, hw))
}

fn is_fcmp_sn_s0(w: u32) -> bool {
    // FCMP Sn, S0: 000 11110 00 1 Rm(00000) 00 1000 Rn 00000
    (w & 0xffff_fc1f) == 0x1e20_2000
}

fn unique_caller_of(image: &Image, func: usize, label: &str) -> Result<usize, String> {
    let mut callers: Vec<usize> = image
        .call_refs(func)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    callers.sort_unstable();
    callers.dedup();
    match callers[..] {
        [only] => Ok(only),
        _ => Err(format!("{label} not unique ({} matches)", callers.len())),
    }
}

// ---------------------------------------------------------------------------
// 14. GifPaste — `<ChatPaneView as PanePickers>::on_gif_picked`
// ---------------------------------------------------------------------------

pub fn locate_gif_paste(image: &Image) -> Result<usize, String> {
    let fns = functions_referencing(
        image,
        b"<discord_desktop_chat::chat::pane::ChatPaneView as discord_desktop_chat::chat::pane_pickers::PanePickers>::chat_send_gif_link::{{closure}}",
    );
    if fns.len() != 1 {
        return Err(format!("chat_send_gif_link closure not unique ({} matches)", fns.len()));
    }
    let closure_fn = *fns.iter().next().unwrap();
    let spawn_fn = unique_caller_of(image, closure_fn, "chat_send_gif_link spawn")?;
    let send_fn = unique_caller_of(image, spawn_fn, "chat_send_gif_link")?;
    let inner_fn = unique_caller_of(image, send_fn, "on_gif_picked inner")?;
    let thunk = unique_caller_of(image, inner_fn, "PanePickers::on_gif_picked vtable thunk")?;
    x86_entry(image, thunk, 7)
}

extern "C-unwind" fn gif_paste_detour(
    pane: *mut c_void,
    url: *mut c_void,
    title: *mut c_void,
    meta: *mut c_void,
    insert_into_composer: usize,
    win: *mut c_void,
    cx: *mut c_void,
) {
    let effective = if settings_model::get_or("plugins.GifPaste.enabled", false) {
        // Normal click inserts the GIF URL into the composer; Shift+click inverts to send.
        insert_into_composer ^ 1
    } else {
        insert_into_composer
    };
    let orig = GIF_PASTE_TRAMP.load(Ordering::Acquire);
    let f: extern "C-unwind" fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void, usize, *mut c_void, *mut c_void) =
        unsafe { std::mem::transmute(orig) };
    f(pane, url, title, meta, effective, win, cx);
}

// ---------------------------------------------------------------------------
// 15. BetterFolders — `toggle_guild_folder` + `collapse_all_guild_folders`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct BetterFoldersTargets {
    pub toggle_guild_folder: usize,
    pub collapse_all_guild_folders: usize,
    pub set_guild_folder_expanded: usize,
}

pub fn locate_better_folders(image: &Image) -> Result<BetterFoldersTargets, String> {
    let fns = functions_referencing(image, b"guild_folder_clicked");
    if fns.len() != 1 {
        return Err(format!("guild_folder_clicked logger not unique ({} matches)", fns.len()));
    }
    let track_fn = unique_caller_of(image, *fns.iter().next().unwrap(), "track_guild_folder_clicked")?;
    let toggle = unique_caller_of(image, track_fn, "toggle_guild_folder")?;
    let Some((ts, te)) = image.function_bounds(toggle) else {
        return Err("toggle_guild_folder missing bounds".to_owned());
    };
    let mut toggle_callees: BTreeSet<usize> = image
        .calls_in(ts, te)
        .into_iter()
        .map(|(_, c)| if image.arm64 { follow_tail_branches(image, c) } else { c })
        .collect();
    for (_, c) in image.calls_in(ts, te) {
        toggle_callees.insert(c);
    }

    // Both `load_expanded_folders` and `save_expanded_folders` (called by `toggle`)
    // load the `"guilds_bar.expanded_folders"` pref descriptor via `ADRP+ADD`.
    // Its exact 3 `lea_refs` are `[collapse_all, save, load]`.
    let mut pref_descs: BTreeSet<usize> = BTreeSet::new();
    for &callee in &toggle_callees {
        let Some((cs, ce)) = image.function_bounds(callee) else {
            continue;
        };
        for (_, target) in address_loads(image, cs, ce) {
            if let Some(str_ptr) = read_vtable_fn(image, target) {
                if image.read(str_ptr, 27) == Some(b"guilds_bar.expanded_folders") {
                    pref_descs.insert(target);
                }
            }
        }
    }
    if pref_descs.len() != 1 {
        return Err(format!(
            "guilds_bar.expanded_folders pref descriptor not unique ({} matches)",
            pref_descs.len()
        ));
    }
    let desc = *pref_descs.iter().next().unwrap();
    let mut desc_users: Vec<usize> = image
        .lea_refs(desc)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    desc_users.sort_unstable();
    desc_users.dedup();
    if !image.arm64 {
        // On x86 only `load` leas the descriptor, the writers copy it with plain loads.
        let [load] = desc_users[..] else {
            return Err(format!(
                "guilds_bar.expanded_folders loader not unique ({} matches)",
                desc_users.len()
            ));
        };
        let load_callees = external_callees_of(image, load);
        let mut writers = Vec::new();
        for &save in toggle_callees.iter().filter(|&&c| load_callees.contains(&c)) {
            let sites = image.call_refs(save);
            if sites.len() > 16 {
                continue;
            }
            for f in sites.into_iter().filter_map(|site| image.function_start(site)) {
                let Some((fs, fe)) = image.function_bounds(f) else {
                    continue;
                };
                if f != load
                    && f != toggle
                    && x86_code(image, fs, fe)
                        .iter()
                        .any(|ins| ins.is_ip_rel_memory_operand() && ins.ip_rel_memory_address() as usize == desc)
                {
                    writers.push(f);
                }
            }
        }
        writers.sort_unstable();
        writers.dedup();
        let (set_expanded_hits, collapse_hits): (Vec<usize>, Vec<usize>) = writers
            .into_iter()
            .partition(|&f| external_callees_of(image, f).contains(&load));
        let [collapse_all] = collapse_hits[..] else {
            return Err(format!(
                "collapse_all_guild_folders not unique ({} matches)",
                collapse_hits.len()
            ));
        };
        let [set_expanded] = set_expanded_hits[..] else {
            return Err(format!(
                "set_guild_folder_expanded not unique ({} matches)",
                set_expanded_hits.len()
            ));
        };
        return Ok(BetterFoldersTargets {
            toggle_guild_folder: toggle,
            collapse_all_guild_folders: collapse_all,
            set_guild_folder_expanded: set_expanded,
        });
    }
    if desc_users.len() != 3 {
        return Err(format!(
            "guilds_bar.expanded_folders users expected 3, got {}",
            desc_users.len()
        ));
    }
    let not_called_by_toggle: Vec<usize> = desc_users
        .iter()
        .copied()
        .filter(|f| !toggle_callees.contains(f))
        .collect();
    let [collapse_all] = not_called_by_toggle[..] else {
        return Err(format!(
            "collapse_all_guild_folders not unique ({} matches)",
            not_called_by_toggle.len()
        ));
    };

    let mut set_expanded_hits = Vec::new();
    for &user in &desc_users {
        if user == collapse_all {
            continue;
        }
        let mut callers: Vec<usize> = image
            .call_refs(user)
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .collect();
        callers.sort_unstable();
        callers.dedup();
        if callers.len() == 2 && callers.contains(&toggle) {
            for c in callers {
                if c != toggle {
                    set_expanded_hits.push(c);
                }
            }
        }
    }
    set_expanded_hits.sort_unstable();
    set_expanded_hits.dedup();
    let [set_expanded] = set_expanded_hits[..] else {
        return Err(format!(
            "set_guild_folder_expanded not unique ({} matches)",
            set_expanded_hits.len()
        ));
    };

    Ok(BetterFoldersTargets {
        toggle_guild_folder: toggle,
        collapse_all_guild_folders: collapse_all,
        set_guild_folder_expanded: set_expanded,
    })
}

fn better_folders_close_others() -> bool {
    settings_model::get_or("plugins.BetterFolders.enabled", false)
        && settings_model::get_or("plugins.BetterFolders.closeOthers", false)
}

extern "C" fn toggle_guild_folder_detour(client: *mut c_void, folder_id: u64, was_expanded: u8) -> u8 {
    if was_expanded == 0 && !client.is_null() && better_folders_close_others() {
        let collapse = COLLAPSE_ALL_FOLDERS_FN.load(Ordering::Acquire);
        if collapse != 0 {
            let f: extern "C" fn(*mut c_void) = unsafe { std::mem::transmute(collapse) };
            f(client);
        }
    }
    let orig = TOGGLE_FOLDER_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(*mut c_void, u64, u8) -> u8 = unsafe { std::mem::transmute(orig) };
    f(client, folder_id, was_expanded)
}

extern "C" fn set_guild_folder_expanded_detour(client: *mut c_void, folder_id: u64, expanded: u8) {
    if expanded != 0 && !client.is_null() && better_folders_close_others() {
        let collapse = COLLAPSE_ALL_FOLDERS_FN.load(Ordering::Acquire);
        if collapse != 0 {
            let f: extern "C" fn(*mut c_void) = unsafe { std::mem::transmute(collapse) };
            f(client);
        }
    }
    let orig = SET_FOLDER_EXP_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(*mut c_void, u64, u8) = unsafe { std::mem::transmute(orig) };
    f(client, folder_id, expanded);
}

// ---------------------------------------------------------------------------
// 16. MiddleClickTweaks — `MacPlatform::open_url` + `discord_desktop_platform::open_url`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub struct MiddleClickTweaksTargets {
    pub mac_open_url: usize,
    pub platform_open_url: usize,
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn locate_middle_click_tweaks(image: &Image) -> Result<MiddleClickTweaksTargets, String> {
    let shims = functions_referencing(image, b"openURL:\0");
    if shims.len() != 1 {
        return Err(format!("NSWorkspace::openURL: shim not unique ({} matches)", shims.len()));
    }
    let shim = *shims.iter().next().unwrap();
    let mut callers: Vec<usize> = image
        .call_refs(shim)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    callers.sort_unstable();
    callers.dedup();
    let gpui_refs = functions_referencing(image, b"gpui_macos::platform");
    let plat_refs = functions_referencing(image, b"NSWorkspace found no application to open it");
    let mac_hits: Vec<usize> = callers.iter().copied().filter(|f| gpui_refs.contains(f)).collect();
    let plat_hits: Vec<usize> = callers.iter().copied().filter(|f| plat_refs.contains(f)).collect();
    let [mac_open_url] = mac_hits[..] else {
        return Err(format!("MacPlatform::open_url not unique ({} matches)", mac_hits.len()));
    };
    let [platform_open_url] = plat_hits[..] else {
        return Err(format!(
            "discord_desktop_platform::open_url not unique ({} matches)",
            plat_hits.len()
        ));
    };
    Ok(MiddleClickTweaksTargets {
        mac_open_url,
        platform_open_url,
    })
}

#[cfg(target_arch = "aarch64")]
fn is_media_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    if lower.contains("cdn.discordapp.com/")
        || lower.contains("media.discordapp.net/")
        || lower.contains("images-ext-")
        || lower.contains("tenor.com/")
        || lower.contains("giphy.com/")
    {
        return true;
    }
    let path = lower.split(['?', '#']).next().unwrap_or("");
    [
        ".png", ".jpg", ".jpeg", ".gif", ".webp", ".avif", ".bmp", ".svg", ".mp4", ".webm", ".mov", ".m4v", ".mp3",
        ".ogg", ".wav", ".flac",
    ]
    .iter()
    .any(|ext| path.ends_with(ext))
}

#[cfg(target_arch = "aarch64")]
fn should_block_middle_click_url(url_ptr: *const u8, url_len: usize) -> bool {
    if !settings_model::get_or("plugins.MiddleClickTweaks.enabled", false) {
        return false;
    }
    let scope = settings_model::value("plugins.MiddleClickTweaks.openScope")
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "none".to_owned());
    if scope == "none" {
        return false;
    }
    let threshold = settings_model::value("plugins.MiddleClickTweaks.pasteThreshold")
        .and_then(|v| v.as_f64())
        .map(|n| n.round().max(1.0) as u64)
        .unwrap_or(100);
    #[cfg(target_os = "macos")]
    if crate::patches::macos_appkit::ms_since_middle_click() > threshold {
        return false;
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = threshold;
        return false;
    }
    let url = if !url_ptr.is_null() && url_len > 0 && url_len <= 16_384 {
        std::str::from_utf8(unsafe { std::slice::from_raw_parts(url_ptr, url_len) }).unwrap_or("")
    } else {
        ""
    };
    match scope.as_str() {
        "both" => true,
        "media" => is_media_url(url),
        "links" => !is_media_url(url),
        _ => false,
    }
}

#[cfg(target_arch = "aarch64")]
extern "C" fn mac_open_url_detour(platform: *const c_void, url_ptr: *const u8, url_len: usize) {
    if should_block_middle_click_url(url_ptr, url_len) {
        return;
    }
    let orig = MAC_OPEN_URL_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(*const c_void, *const u8, usize) = unsafe { std::mem::transmute(orig) };
    f(platform, url_ptr, url_len);
}

#[cfg(target_arch = "aarch64")]
extern "C" fn platform_open_url_detour(
    this: *const c_void,
    url_ptr: *const u8,
    url_len: usize,
) -> *mut c_void {
    if should_block_middle_click_url(url_ptr, url_len) {
        return std::ptr::null_mut();
    }
    let orig = PLATFORM_OPEN_URL_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(*const c_void, *const u8, usize) -> *mut c_void =
        unsafe { std::mem::transmute(orig) };
    f(this, url_ptr, url_len)
}

// ---------------------------------------------------------------------------
// 17. BlurNSFW — `libdiscord` `classify_obscure_reason`
// ---------------------------------------------------------------------------

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn locate_blur_nsfw(image: &Image) -> Result<usize, String> {
    let spoiler_fns = functions_referencing(image, b"SPOILER_");
    let mut to_obscure_inputs = Vec::new();
    for f in spoiler_fns {
        let Some((s, e)) = image.function_bounds(f) else {
            continue;
        };
        if e - s > 0x80 {
            continue;
        }
        let mut callers: Vec<usize> = image
            .call_refs(f)
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .collect();
        callers.sort_unstable();
        callers.dedup();
        for c in callers {
            let mut cc: Vec<usize> = image
                .call_refs(c)
                .into_iter()
                .filter_map(|site| image.function_start(site))
                .collect();
            cc.sort_unstable();
            cc.dedup();
            if cc.len() >= 8 {
                to_obscure_inputs.push(c);
            }
        }
    }
    to_obscure_inputs.sort_unstable();
    to_obscure_inputs.dedup();
    let [to_obscure] = to_obscure_inputs[..] else {
        return Err(format!(
            "Attachment::to_obscure_input not unique ({} matches)",
            to_obscure_inputs.len()
        ));
    };

    let mut hits = Vec::new();
    for site in image.call_refs(to_obscure) {
        let Some((fs, fe)) = image.function_bounds(site) else {
            continue;
        };
        let calls = image.calls_in(fs, fe);
        for pair in calls.windows(2) {
            if pair[0].1 != to_obscure {
                continue;
            }
            let cand = pair[1].1;
            let Some((cs, ce)) = image.function_bounds(cand) else {
                continue;
            };
            if ce - cs > 0x48 {
                continue;
            }
            // `classify_obscure_reason` ends in a tail-branch `B leaf` where `leaf`
            // selects `ObscureReason::Spoiler` (`mov w?, #4`).
            let mut pc = cs;
            while pc + 4 <= ce {
                if let Some(w) = read_u32(image, pc) {
                    if let Ins::B(leaf) = arm64::decode(w, pc) {
                        if (leaf < cs || leaf >= ce) && image.function_bounds(leaf).is_some_and(|(ls, le)| {
                            le - ls <= 0x80
                                && (ls..le).step_by(4).any(|p| {
                                    read_u32(image, p).is_some_and(|lw| decode_movz_w(lw).is_some_and(|(_, imm, hw)| imm == 4 && hw == 0))
                                })
                        }) {
                            hits.push(cand);
                        }
                    }
                }
                pc += 4;
            }
        }
    }
    hits.sort_unstable();
    hits.dedup();
    match hits[..] {
        [target] => Ok(target),
        _ => Err(format!("classify_obscure_reason not unique ({} matches)", hits.len())),
    }
}

#[cfg(target_arch = "aarch64")]
fn should_blur_active_nsfw_channel() -> bool {
    if !settings_model::get_or("plugins.BlurNSFW.enabled", false) {
        return false;
    }
    let blur_amount = settings_model::value("plugins.BlurNSFW.blurAmount")
        .and_then(|v| v.as_f64())
        .unwrap_or(10.0);
    if blur_amount <= 0.0 {
        return false;
    }
    let ctx = crate::api::extensions::live_context();
    let ch_id = if ctx.channel_id != 0 {
        ctx.channel_id.to_string()
    } else {
        String::new()
    };
    let ch = if !ch_id.is_empty() {
        crate::api::state::query("channel", &ch_id, "")
    } else {
        serde_json::Value::Null
    };
    let parent_id = ch["parent_id"].as_str().unwrap_or("");

    let ignored = settings_model::value("plugins.BlurNSFW.ignoredChannels")
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default();
    if !ignored.is_empty() && !ch_id.is_empty() {
        for tok in ignored.split(|c: char| c.is_ascii_whitespace() || c == ',') {
            let t = tok.trim();
            if !t.is_empty() && (t == ch_id || (!parent_id.is_empty() && t == parent_id)) {
                return false;
            }
        }
    }
    if settings_model::get_or("plugins.BlurNSFW.blurAllChannels", false) {
        return true;
    }
    if ch_id.is_empty() {
        return false;
    }
    if ch["nsfw"].as_bool() == Some(true) {
        return true;
    }
    if !parent_id.is_empty() {
        let parent = crate::api::state::query("channel", parent_id, "");
        if parent["nsfw"].as_bool() == Some(true) {
            return true;
        }
    }
    false
}

#[cfg(target_arch = "aarch64")]
extern "C" fn blur_nsfw_detour(policy: *const c_void, channel_ctx: u8, media_input: *const c_void) -> u8 {
    let orig = BLUR_NSFW_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(*const c_void, u8, *const c_void) -> u8 = unsafe { std::mem::transmute(orig) };
    let res = f(policy, channel_ctx, media_input);
    if res == 0xff && should_blur_active_nsfw_channel() {
        return 4; // ObscureReason::Spoiler
    }
    res
}

// ---------------------------------------------------------------------------
// 18. BetterGifPicker — `GifPicker::load_favorites` + caller-LR `GifPicker::new`
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct BetterGifPickerTargets {
    pub load_favorites: usize,
    pub gif_picker_new_start: usize,
    pub gif_picker_new_end: usize,
    pub mode_off: usize,
}

pub fn locate_better_gif_picker(image: &Image) -> Result<BetterGifPickerTargets, String> {
    let fav_cl = functions_referencing(
        image,
        b"discord_desktop_expressions::chat::gif_picker::GifPicker::load_favorites::{{closure}}",
    );
    if fav_cl.len() != 1 {
        return Err(format!("GifPicker::load_favorites closure not unique ({} matches)", fav_cl.len()));
    }
    let fav_spawn = unique_caller_of(image, *fav_cl.iter().next().unwrap(), "load_favorites spawn")?;
    let load_favorites = unique_caller_of(image, fav_spawn, "GifPicker::load_favorites")?;

    let fp_cl = functions_referencing(
        image,
        b"discord_desktop_expressions::chat::gif_picker::GifPicker::fetch_front_page::{{closure}}",
    );
    if fp_cl.len() != 1 {
        return Err(format!("GifPicker::fetch_front_page closure not unique ({} matches)", fp_cl.len()));
    }
    let fp_spawn = unique_caller_of(image, *fp_cl.iter().next().unwrap(), "fetch_front_page spawn")?;
    let gif_picker_new = unique_caller_of(image, fp_spawn, "GifPicker::new")?;
    let Some((gif_picker_new_start, gif_picker_new_end)) = image.function_bounds(gif_picker_new) else {
        return Err("GifPicker::new missing bounds".to_owned());
    };

    // Dynamically recover the `GifPicker` view-mode field offset (`+0x30c`) from
    // `on_search_changed` (a caller of `load_favorites` checking `self.mode == 4` Favorites).
    let mut mode_offs = Vec::new();
    for site in image.call_refs(load_favorites) {
        let Some((cs, ce)) = image.function_bounds(site) else {
            continue;
        };
        if cs == gif_picker_new_start || ce - cs <= 0x20 {
            continue;
        }
        if !image.arm64 {
            mode_offs.extend(
                x86_code(image, cs, ce)
                    .iter()
                    .filter(|ins| {
                        ins.mnemonic() == Mnemonic::Cmp
                            && ins.op0_kind() == OpKind::Memory
                            && ins.memory_size() == MemorySize::UInt8
                            && ins.op1_kind() == OpKind::Immediate8
                            && ins.immediate8() == 4
                            && ins.memory_index() == Register::None
                    })
                    .map(|ins| ins.memory_displacement64() as usize)
                    .filter(|off| (0x100..=0x800).contains(off)),
            );
            continue;
        }
        let mut pc = cs;
        while pc + 8 <= ce {
            if let Some(w0) = read_u32(image, pc) {
                if let Some((rt, _rn, imm)) = decode_ldrb_uimm(w0) {
                    if (0x100..=0x800).contains(&imm) {
                        let matched = [4usize, 8].into_iter().any(|off| {
                            pc + off + 4 <= ce
                                && read_u32(image, pc + off)
                                    .and_then(decode_cmp_w_imm)
                                    .is_some_and(|(crn, cimm)| crn == rt && cimm == 4)
                        });
                        if matched {
                            mode_offs.push(imm);
                        }
                    }
                }
            }
            pc += 4;
        }
    }
    mode_offs.sort_unstable();
    mode_offs.dedup();
    let [mode_off] = mode_offs[..] else {
        return Err(format!("GifPicker mode_off not unique ({} matches)", mode_offs.len()));
    };

    Ok(BetterGifPickerTargets {
        load_favorites,
        gif_picker_new_start,
        gif_picker_new_end,
        mode_off,
    })
}

#[no_mangle]
extern "C" fn eq_gif_load_favs_detour(
    this: *mut u8,
    query: *mut c_void,
    mut track_viewed: u8,
    cx: *mut c_void,
    caller_lr: usize,
) {
    let new_s = GIF_PICKER_NEW_START.load(Ordering::Relaxed);
    let new_e = GIF_PICKER_NEW_END.load(Ordering::Relaxed);
    let mode_off = GIF_PICKER_MODE_OFF.load(Ordering::Relaxed);
    if !this.is_null()
        && mode_off != 0
        && track_viewed == 0
        && caller_lr >= new_s
        && caller_lr < new_e
        && settings_model::get_or("plugins.BetterGifPicker.enabled", false)
    {
        // SAFETY: `this` is a live `&mut GifPicker` inside `GifPicker::new`,
        // `mode_off` was dynamically decoded from `GifPicker::on_search_changed`,
        // and `[4, 1]` matches `GifPicker::select_favorites` (`Favorites` + active flag).
        unsafe {
            *this.add(mode_off) = 4;
            *this.add(mode_off + 1) = 1;
        }
        track_viewed = 1;
    }
    let orig = GIF_LOAD_FAVS_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(*mut u8, *mut c_void, u8, *mut c_void) = unsafe { std::mem::transmute(orig) };
    f(this, query, track_viewed, cx);
}

#[cfg(target_arch = "x86_64")]
thread_local! {
    static IN_GIF_PICKER_NEW: Cell<bool> = const { Cell::new(false) };
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn gif_picker_new_detour(a: usize, b: usize, c: usize, d: usize, e: usize) -> usize {
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(usize, usize, usize, usize, usize) -> usize =
        unsafe { std::mem::transmute(GIF_PICKER_NEW_TRAMP.load(Ordering::Acquire)) };
    IN_GIF_PICKER_NEW.set(true);
    let out = original(a, b, c, d, e);
    IN_GIF_PICKER_NEW.set(false);
    out
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn gif_load_favs_detour(this: *mut u8, query: *mut c_void, track_viewed: u8, cx: *mut c_void) {
    let caller = if IN_GIF_PICKER_NEW.get() {
        GIF_PICKER_NEW_START.load(Ordering::Relaxed)
    } else {
        0
    };
    eq_gif_load_favs_detour(this, query, track_viewed, cx, caller);
}

// ---------------------------------------------------------------------------
// 19. CleanerChannelGroups — live `TBZ -> B` patch on collapsed-category pass
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct LivePatchTarget {
    pub site: usize,
    pub orig_word: u32,
    pub enabled_word: u32,
}

pub fn locate_cleaner_channel_groups(image: &Image) -> Result<LivePatchTarget, String> {
    if !image.arm64 {
        // `cmp byte [is_unread], 0; jne visible` after the kind mask: the jne jumps to the next instruction.
        let mut hits = Vec::new();
        for (fs, fe) in image.functions_at_column(b"libdiscord/crates/channels/src/lib.rs", 17) {
            let code = x86_code(image, fs, fe);
            for (i, ins) in code.iter().enumerate() {
                let Some([bt, _, cmp, jne]) = code.get(i + 1..i + 5) else {
                    continue;
                };
                if ins.mnemonic() != Mnemonic::Mov
                    || !x86_has_immediate(ins, 0x29dc21)
                    || bt.mnemonic() != Mnemonic::Bt
                    || cmp.mnemonic() != Mnemonic::Cmp
                    || cmp.memory_size() != MemorySize::UInt8
                    || !x86_has_immediate(cmp, 0)
                {
                    continue;
                }
                let at = jne.ip() as usize;
                let site = match jne.code() {
                    Code::Jne_rel8_64 => at,
                    Code::Jne_rel32_64 => at + 2,
                    _ => continue,
                };
                if let Some(orig_word) = read_u32(image, site) {
                    hits.push(LivePatchTarget {
                        site,
                        orig_word,
                        enabled_word: if site == at { orig_word & 0xffff_00ff } else { 0 },
                    });
                }
            }
        }
        return match hits[..] {
            [only] => Ok(only),
            _ => Err(format!(
                "collapsed-category unread guard not unique ({} matches)",
                hits.len()
            )),
        };
    }
    let cat_menus = functions_referencing(image, b"COLLAPSE_CATEGORY");
    if cat_menus.len() != 1 {
        return Err(format!("COLLAPSE_CATEGORY menu not unique ({} matches)", cat_menus.len()));
    }
    let cat_menu = *cat_menus.iter().next().unwrap();
    let Some((ms, me)) = image.function_bounds(cat_menu) else {
        return Err("COLLAPSE_CATEGORY menu missing bounds".to_owned());
    };
    let mut vis_fns = Vec::new();
    let mut direct_callees: Vec<usize> = image.calls_in(ms, me).into_iter().map(|(_, c)| c).collect();
    direct_callees.sort_unstable();
    direct_callees.dedup();
    for callee in direct_callees {
        for site in image.call_refs(callee) {
            let Some((fs, fe)) = image.function_bounds(site) else {
                continue;
            };
            // Check for the `0x0029dc21` text/announcement/forum channel-type bitmask
            // (`movz wR, #0xdc21` + `movk wR, #0x29, lsl #16`).
            let mut pc = fs;
            while pc + 8 <= fe {
                if let (Some(w0), Some(w1)) = (read_u32(image, pc), read_u32(image, pc + 4)) {
                    if let (Some((r0, 0xdc21, 0)), Some((r1, 0x0029, 1))) = (decode_movz_w(w0), decode_movk_w(w1)) {
                        if r0 == r1 {
                            vis_fns.push((fs, fe, pc + 4));
                            break;
                        }
                    }
                }
                pc += 4;
            }
        }
    }
    vis_fns.sort_unstable();
    vis_fns.dedup();
    let [(fs, fe, movk_pc)] = vis_fns[..] else {
        return Err(format!(
            "collapsed-category visibility pass not unique ({} matches)",
            vis_fns.len()
        ));
    };
    let _ = fs;
    // After `movk wR, #0x29, lsl #16`, the 2nd `TBZ w?, #0, +delta` (preceded by `LDRB`)
    // is the `if !is_unread { hide_in_collapsed }` guard.
    let mut tbz_count = 0usize;
    let mut pc = movk_pc + 4;
    let scan_end = (movk_pc + 96).min(fe);
    while pc + 4 <= scan_end {
        if let Some(w) = read_u32(image, pc) {
            if let Some((_rt, 0, delta)) = decode_tbz(w) {
                tbz_count += 1;
                if tbz_count == 2 {
                    let enabled_word = encode_b(delta)
                        .ok_or_else(|| format!("CleanerChannelGroups: out-of-range TBZ delta {delta}"))?;
                    return Ok(LivePatchTarget {
                        site: pc,
                        orig_word: w,
                        enabled_word,
                    });
                }
            }
        }
        pc += 4;
    }
    Err("CleanerChannelGroups: unread TBZ guard not found".to_owned())
}

fn apply_cleaner_channel_groups() {
    let site = *CLEANER_GROUPS_SITE.lock().unwrap_or_else(|e| e.into_inner());
    let Some((addr, orig_word, enabled_word)) = site else {
        return;
    };
    let enabled = settings_model::get_or("plugins.CleanerChannelGroups.enabled", false);
    let word = if enabled { enabled_word } else { orig_word };
    let _ = unsafe { crate::utils::sys::write_code(addr, &word.to_le_bytes()) };
}

fn on_cleaner_groups_setting_change(path: &str) {
    if path == "plugins.CleanerChannelGroups.enabled" {
        apply_cleaner_channel_groups();
    }
}

// ---------------------------------------------------------------------------
// 20. PlainFolderIcon — live `B.GE -> B` patch on `rail-folder` renderer
// ---------------------------------------------------------------------------

pub fn locate_plain_folder_icon(image: &Image) -> Result<LivePatchTarget, String> {
    let fns = functions_referencing(image, b"rail-folder");
    if fns.len() != 1 {
        return Err(format!("rail-folder renderer not unique ({} matches)", fns.len()));
    }
    let rf = *fns.iter().next().unwrap();
    let Some((fs, fe)) = image.function_bounds(rf) else {
        return Err("rail-folder renderer missing bounds".to_owned());
    };
    let mut hits = Vec::new();
    if !image.arm64 {
        // `ucomiss xmm, [1.0]; jae plain` becomes `jmp plain`: `0f 83` to `90 e9` or `73` to `eb`, same rel.
        for pair in x86_code(image, fs, fe).windows(2) {
            let [cmp, jae] = pair else {
                continue;
            };
            if cmp.mnemonic() != Mnemonic::Ucomiss
                || !cmp.is_ip_rel_memory_operand()
                || read_u32(image, cmp.ip_rel_memory_address() as usize) != Some(1.0f32.to_bits())
                || jae.mnemonic() != Mnemonic::Jae
            {
                continue;
            }
            let site = jae.ip() as usize;
            let Some(orig_word) = read_u32(image, site) else {
                continue;
            };
            let enabled_word = match jae.code() {
                Code::Jae_rel32_64 => (orig_word & 0xffff_0000) | 0xe990,
                Code::Jae_rel8_64 => (orig_word & 0xffff_ff00) | 0xeb,
                _ => continue,
            };
            hits.push(LivePatchTarget {
                site,
                orig_word,
                enabled_word,
            });
        }
    }
    let mut pc = fs;
    while image.arm64 && pc + 12 <= fe {
        if read_u32(image, pc) == Some(FMOV_S0_1_0) {
            for off in [4usize, 8] {
                if pc + off + 8 <= fe
                    && read_u32(image, pc + off).is_some_and(is_fcmp_sn_s0)
                    && read_u32(image, pc + off + 4).and_then(decode_b_ge).is_some()
                {
                    let b_pc = pc + off + 4;
                    let w = read_u32(image, b_pc).unwrap();
                    let delta = decode_b_ge(w).unwrap();
                    if let Some(enabled_word) = encode_b(delta) {
                        hits.push(LivePatchTarget {
                            site: b_pc,
                            orig_word: w,
                            enabled_word,
                        });
                    }
                }
            }
        }
        pc += 4;
    }
    hits.dedup_by_key(|t| t.site);
    match hits[..] {
        [only] => Ok(only),
        _ => Err(format!("rail-folder plain icon branch not unique ({} matches)", hits.len())),
    }
}

fn apply_plain_folder_icon() {
    let site = *PLAIN_FOLDER_SITE.lock().unwrap_or_else(|e| e.into_inner());
    let Some((addr, orig_word, enabled_word)) = site else {
        return;
    };
    let enabled = settings_model::get_or("plugins.PlainFolderIcon.enabled", false);
    let word = if enabled { enabled_word } else { orig_word };
    let _ = unsafe { crate::utils::sys::write_code(addr, &word.to_le_bytes()) };
}

fn on_plain_folder_setting_change(path: &str) {
    if path == "plugins.PlainFolderIcon.enabled" {
        apply_plain_folder_icon();
    }
}

// ---------------------------------------------------------------------------
// 21. ColorSighted — `mana_gpui::components::avatar_status::status_morph_geometry`
// ---------------------------------------------------------------------------

pub fn locate_color_sighted(image: &Image) -> Result<usize, String> {
    const FILE_SUFFIX: &[u8] = b"mana-gpui/src/components/avatar_status.rs";
    let avatars = functions_referencing(image, b"{}-status-morph");
    if avatars.len() != 1 {
        return Err(format!("mana-avatar renderer not unique ({} matches)", avatars.len()));
    }
    let avatar_fn = *avatars.iter().next().unwrap();
    let Some((as_, ae)) = image.function_bounds(avatar_fn) else {
        return Err("mana-avatar renderer missing bounds".to_owned());
    };
    let mut call_counts: HashMap<usize, usize> = HashMap::new();
    for (_, callee) in image.calls_in(as_, ae) {
        if callee >= as_ && callee < ae {
            continue;
        }
        *call_counts.entry(callee).or_insert(0) += 1;
    }
    let mut hits = Vec::new();
    for (callee, count) in call_counts {
        if count != 2 {
            continue;
        }
        let Some((cs, ce)) = image.function_bounds(callee) else {
            continue;
        };
        let has_avatar_status_loc = address_loads(image, cs, ce).into_iter().any(|(_, loc)| {
            let Some(ptr) = read_vtable_fn(image, loc) else {
                return false;
            };
            let Some(len_bytes) = image.read(loc + 8, 8) else {
                return false;
            };
            let len = usize::from_le_bytes(len_bytes.try_into().unwrap());
            (FILE_SUFFIX.len()..=256).contains(&len)
                && image.read(ptr, len).is_some_and(|s| {
                    s.iter()
                        .map(|&c| if c == b'\\' { b'/' } else { c })
                        .collect::<Vec<u8>>()
                        .ends_with(FILE_SUFFIX)
                })
        });
        if has_avatar_status_loc {
            hits.push(callee);
        }
    }
    hits.sort_unstable();
    match hits[..] {
        [target] => Ok(target),
        _ => Err(format!("status_morph_geometry not unique ({} matches)", hits.len())),
    }
}

extern "C" fn color_sighted_detour(
    out: *mut f32,
    avatar_size: u8,
    status: u8,
    is_mobile: u8,
    is_typing: u8,
) {
    let (eff_status, eff_mobile) =
        if status != 0 && settings_model::get_or("plugins.ColorSighted.enabled", false) {
            // Status 0 = Online (solid circle); force is_mobile = 0 so non-online mobile
            // users don't get rendered as a phone icon. Real RGBA color is written by caller.
            (0u8, 0u8)
        } else {
            (status, is_mobile)
        };
    let orig = COLOR_SIGHTED_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(*mut f32, u8, u8, u8, u8) = unsafe { std::mem::transmute(orig) };
    f(out, avatar_size, eff_status, eff_mobile, is_typing);
}

// ---------------------------------------------------------------------------
// 22. NoRoleHeaders — `member_group_header_height` + `MemberList` row renderer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct NoRoleHeadersTargets {
    pub height_fn: usize,
    pub row_render_fn: usize,
}

pub fn locate_no_role_headers(image: &Image) -> Result<NoRoleHeadersTargets, String> {
    let rows = functions_referencing(image, b"member-group-host");
    if rows.len() != 1 {
        return Err(format!("member-group-host row renderer not unique ({} matches)", rows.len()));
    }
    let row_render_fn = *rows.iter().next().unwrap();
    let Some((rs, re)) = image.function_bounds(row_render_fn) else {
        return Err("member-group-host missing bounds".to_owned());
    };
    let a11y_fns = functions_referencing(image, b"CHANNEL_MEMBERS_A11Y_LABEL");
    let mut header_builders: Vec<usize> = image
        .calls_in(rs, re)
        .into_iter()
        .map(|(_, c)| c)
        .filter(|c| a11y_fns.contains(c))
        .collect();
    header_builders.sort_unstable();
    header_builders.dedup();
    let [header_builder] = header_builders[..] else {
        return Err(format!(
            "member role header builder not unique ({} matches)",
            header_builders.len()
        ));
    };

    let ml_renders = functions_referencing(image, b"member-list-heading");
    if ml_renders.len() != 1 {
        return Err(format!("MemberList::render not unique ({} matches)", ml_renders.len()));
    }
    let ml_render = *ml_renders.iter().next().unwrap();
    let (Some((hs, he)), Some((ms, me))) = (image.function_bounds(header_builder), image.function_bounds(ml_render))
    else {
        return Err("NoRoleHeaders: missing function bounds".to_owned());
    };
    let ml_callees: HashSet<usize> = image.calls_in(ms, me).into_iter().map(|(_, c)| c).collect();
    let mut height_fns: Vec<usize> = image
        .calls_in(hs, he)
        .into_iter()
        .map(|(_, c)| c)
        .filter(|c| {
            ml_callees.contains(c)
                && image
                    .function_bounds(*c)
                    .is_some_and(|(s, e)| e - s > 0x20 && e - s < 0x100)
        })
        .collect();
    height_fns.sort_unstable();
    height_fns.dedup();
    let [height_fn] = height_fns[..] else {
        return Err(format!(
            "member_group_header_height not unique ({} matches)",
            height_fns.len()
        ));
    };

    Ok(NoRoleHeadersTargets {
        height_fn,
        row_render_fn,
    })
}

extern "C" fn role_header_height_detour() -> f32 {
    if settings_model::get_or("plugins.NoRoleHeaders.enabled", false) {
        // Visually 0px while avoiding any exact-0 division/clamp edge case in VirtualList.
        return 0.001;
    }
    let orig = ROLE_HEADER_HEIGHT_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn() -> f32 = unsafe { std::mem::transmute(orig) };
    f()
}

#[no_mangle]
extern "C" fn eq_role_header_try_skip(row: *const u8, sret: *mut u8) -> u32 {
    if row.is_null() || sret.is_null() || !gpui::is_ready() {
        return 0;
    }
    if !settings_model::get_or("plugins.NoRoleHeaders.enabled", false) {
        return 0;
    }
    // `MemberRow` discriminant: 0 = Role/Online GroupHeader, 1 = Member, 2 = Offline GroupHeader.
    // Skip BOTH header variants (0 and 2) whenever `role_header_height_detour` collapses header
    // height so the "Offline" label never overlaps the first offline member.
    // SAFETY: `row` is a borrowed `&MemberRow` passed by Phoenix's `MemberList` item builder.
    let disc = unsafe { *row };
    if disc != 0 && disc != 2 {
        return 0;
    }
    let g = Gpui;
    g.into_any(g.div(), sret);
    1
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn role_header_row_detour(
    sret: *mut u8,
    row: *const u8,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
) -> *mut u8 {
    if eq_role_header_try_skip(row, sret) != 0 {
        return sret;
    }
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(*mut u8, *const u8, usize, usize, usize, usize, usize) -> *mut u8 =
        unsafe { std::mem::transmute(ROLE_HEADER_ROW_TRAMP.load(Ordering::Acquire)) };
    original(sret, row, a, b, c, d, e)
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_gif_load_favs_entry",
    ".p2align 2",
    "_eq_gif_load_favs_entry:",
    "    mov x4, x30",
    "    b _eq_gif_load_favs_detour",
    ".globl _eq_role_header_row_entry",
    ".p2align 2",
    "_eq_role_header_row_entry:",
    "    stp x29, x30, [sp, #-80]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    stp x4, x5, [sp, #48]",
    "    str x8, [sp, #64]",
    "    mov x1, x8",
    "    bl _eq_role_header_try_skip",
    "    cbnz w0, 1f",
    "    ldr x8, [sp, #64]",
    "    ldp x4, x5, [sp, #48]",
    "    ldp x2, x3, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #80",
    "    adrp x16, {role_row_tramp}@PAGE",
    "    ldr x16, [x16, {role_row_tramp}@PAGEOFF]",
    "    br x16",
    "1:",
    "    ldp x29, x30, [sp], #80",
    "    ret",
    role_row_tramp = sym ROLE_HEADER_ROW_TRAMP,
);

// ---------------------------------------------------------------------------
// 23. AltKrispSwitch — noise popout switch -> Krisp/None via voice processing patch
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct AltKrispSwitchTargets {
    pub popout_switch_on_change: usize,
    pub set_voice_processing_patch: usize,
}

fn external_callees_of(image: &Image, func: usize) -> Vec<usize> {
    let Some((s, e)) = image.function_bounds(func) else {
        return Vec::new();
    };
    let mut out: Vec<usize> = image
        .calls_in(s, e)
        .into_iter()
        .filter_map(|(_, c)| (c < s || c >= e).then_some(c))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn external_bl_targets(image: &Image, func: usize) -> Vec<usize> {
    let Some((s, e)) = image.function_bounds(func) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut pc = s;
    while pc + 4 <= e {
        if let Some(w) = read_u32(image, pc) {
            if let Ins::Bl(target) = arm64::decode(w, pc) {
                out.push(target);
            }
        }
        pc += 4;
    }
    out
}

fn last_external_b(image: &Image, func: usize) -> Option<usize> {
    let (s, e) = image.function_bounds(func)?;
    let mut last = None;
    let mut pc = s;
    while pc + 4 <= e {
        if let Some(w) = read_u32(image, pc) {
            if let Ins::B(target) = arm64::decode(w, pc) {
                if target < s || target >= e {
                    last = Some(target);
                }
            }
        }
        pc += 4;
    }
    last
}

/// Follow up to 3 closure-vtable tail-branch wrappers (stopping once a function
/// makes `BL` calls or has no external tail `B`).
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn follow_wrapper_tail_b(image: &Image, mut func: usize) -> usize {
    for _ in 0..4 {
        if !external_bl_targets(image, func).is_empty() {
            break;
        }
        if let Some(next) = last_external_b(image, func) {
            func = next;
        } else {
            break;
        }
    }
    func
}

fn lea_sites_in(image: &Image, needle: &[u8], start: usize, end: usize) -> Vec<usize> {
    let mut sites: Vec<usize> = image
        .find(needle)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter(|&site| site >= start && site < end)
        .collect();
    sites.sort_unstable();
    sites.dedup();
    sites
}

pub fn locate_alt_krisp_switch(image: &Image) -> Result<AltKrispSwitchTargets, String> {
    let render_fns = functions_referencing(image, b"noise-cancellation-popout-switch");
    if render_fns.len() != 1 {
        return Err(format!("noise_popout::render not unique ({} matches)", render_fns.len()));
    }
    let render_fn = *render_fns.iter().next().unwrap();
    let Some((rs, re)) = image.function_bounds(render_fn) else {
        return Err("noise_popout::render missing bounds".to_owned());
    };
    let start_sites = lea_sites_in(image, b"noise-cancellation-popout-switch", rs, re);
    let end_sites = lea_sites_in(image, b"noise-cancellation-popout-switch-wrap", rs, re);
    // Filter out sites that actually belong to the longer `-wrap` string when finding start.
    let end_pc = *end_sites
        .first()
        .ok_or_else(|| "noise-cancellation-popout-switch-wrap ref missing".to_owned())?;
    let start_pc = start_sites
        .into_iter()
        .find(|&p| p < end_pc)
        .ok_or_else(|| "noise-cancellation-popout-switch ref before wrap missing".to_owned())?;

    if !image.arm64 {
        let mut handlers = Vec::new();
        for (cs, ce) in x86_calls(image, start_pc, end_pc)
            .into_iter()
            .filter(|callee| !(rs..re).contains(callee))
            .filter_map(|callee| image.function_bounds(callee))
        {
            for (_, vt) in address_loads(image, cs, ce) {
                let Some(call_mut) = read_vtable_fn(image, vt + 32) else {
                    continue;
                };
                let jump = x86_code(image, call_mut, call_mut + 0x20)
                    .into_iter()
                    .take_while(|ins| !matches!(ins.mnemonic(), Mnemonic::Call | Mnemonic::Ret))
                    .find(|ins| ins.mnemonic() == Mnemonic::Jmp);
                let target = jump.and_then(|ins| match ins.op0_kind() {
                    OpKind::NearBranch64 => Some(ins.near_branch_target() as usize),
                    OpKind::Memory if ins.is_ip_rel_memory_operand() => {
                        read_vtable_fn(image, ins.ip_rel_memory_address() as usize)
                    }
                    _ => None,
                });
                if let Some(target) = target.filter(|&t| t >= call_mut + 0x20 || t < call_mut) {
                    handlers.push(target);
                }
            }
        }
        handlers.sort_unstable();
        handlers.dedup();
        let [popout_switch_on_change] = handlers[..] else {
            return Err(format!(
                "noise popout switch on_change not unique ({} matches)",
                handlers.len()
            ));
        };
        let set_nc = image
            .function_bounds(popout_switch_on_change)
            .and_then(|(s, e)| x86_calls(image, s, e).last().copied())
            .ok_or("popout switch on_change makes no call")?;
        let nc_callees: HashSet<usize> = image
            .function_bounds(set_nc)
            .map(|(s, e)| x86_calls(image, s, e).into_iter().collect())
            .unwrap_or_default();
        // The patch setter is the `voice processing` sibling whose closure reads the 4-byte patch by value.
        let patch_fns: Vec<usize> = functions_referencing(image, b"voice processing")
            .into_iter()
            .filter(|&f| f != set_nc)
            .filter(|&f| {
                image.function_bounds(f).is_some_and(|(s, e)| {
                    x86_calls(image, s, e)
                        .into_iter()
                        .filter(|c| nc_callees.contains(c))
                        .count()
                        >= 8
                        && address_loads(image, s, e).into_iter().any(|(_, vt)| {
                            read_vtable_fn(image, vt + 32)
                                .and_then(|body| x86_body(image, body))
                                .is_some_and(|(_, code)| {
                                    code.iter().any(|ins| {
                                        ins.mnemonic() == Mnemonic::Mov
                                            && ins.op0_kind() == OpKind::Register
                                            && ins.op1_kind() == OpKind::Memory
                                            && ins.memory_size() == MemorySize::UInt32
                                            && !matches!(
                                                ins.memory_base(),
                                                Register::RSP | Register::RBP | Register::RIP
                                            )
                                    })
                                })
                        })
                })
            })
            .collect();
        let [set_voice_processing_patch] = patch_fns[..] else {
            return Err(format!(
                "set_voice_processing_patch not unique ({} matches)",
                patch_fns.len()
            ));
        };
        return Ok(AltKrispSwitchTargets {
            popout_switch_on_change: x86_entry(image, popout_switch_on_change, 2)?,
            set_voice_processing_patch: x86_entry(image, set_voice_processing_patch, 4)?,
        });
    }

    let mut switch_handlers = Vec::new();
    for (_, callee) in image.calls_in(start_pc, end_pc) {
        if callee >= rs && callee < re {
            continue;
        }
        let Some((cs, ce)) = image.function_bounds(callee) else {
            continue;
        };
        for (_, vt) in address_loads(image, cs, ce) {
            // Closure vtable slot 4 (+0x20) is `FnMut::call_mut`.
            if let Some(call_mut) = read_vtable_fn(image, vt + 32) {
                if image.function_bounds(call_mut).is_some() {
                    let target = follow_wrapper_tail_b(image, call_mut);
                    if external_bl_targets(image, target).len() >= 2 {
                        switch_handlers.push(target);
                    }
                }
            }
        }
    }
    switch_handlers.sort_unstable();
    switch_handlers.dedup();
    let [popout_switch_on_change] = switch_handlers[..] else {
        return Err(format!(
            "noise popout switch on_change not unique ({} matches)",
            switch_handlers.len()
        ));
    };

    let bls = external_bl_targets(image, popout_switch_on_change);
    let set_nc = *bls
        .get(1)
        .ok_or_else(|| "popout switch on_change missing 2nd BL (set_noise_cancellation)".to_owned())?;
    let nc_callees: HashSet<usize> = external_callees_of(image, set_nc).into_iter().collect();

    let cam_fns = functions_referencing(image, b"NO_CAMERA_ACCESS");
    if cam_fns.len() != 1 {
        return Err(format!("NO_CAMERA_ACCESS handler not unique ({} matches)", cam_fns.len()));
    }
    let voice_settings_fn = *cam_fns.iter().next().unwrap();
    let mut patch_fns = Vec::new();
    for callee in external_callees_of(image, voice_settings_fn) {
        if callee == set_nc {
            continue;
        }
        let shared = external_callees_of(image, callee)
            .into_iter()
            .filter(|c| nc_callees.contains(c))
            .count();
        if shared >= 10 {
            patch_fns.push(callee);
        }
    }
    patch_fns.sort_unstable();
    patch_fns.dedup();
    let [set_voice_processing_patch] = patch_fns[..] else {
        return Err(format!(
            "set_voice_processing_patch not unique ({} matches)",
            patch_fns.len()
        ));
    };

    Ok(AltKrispSwitchTargets {
        popout_switch_on_change,
        set_voice_processing_patch,
    })
}

pub fn toggle_alt_krisp(app: *mut c_void) {
    if app.is_null() {
        return;
    }
    let patch_fn = VOICE_PROC_PATCH_FN.load(Ordering::Acquire);
    if patch_fn == 0 {
        return;
    }
    let next = !ALT_KRISP_ACTIVE.load(Ordering::Relaxed);
    ALT_KRISP_ACTIVE.store(next, Ordering::Relaxed);
    let patch: [u8; 4] = [2, 0, u8::from(next), 2];
    let f: extern "C-unwind" fn(*mut c_void, u32, u8, *const [u8; 4]) = unsafe { std::mem::transmute(patch_fn) };
    f(app, 0x0000_0101, 1, &patch);
}

extern "C-unwind" fn alt_krisp_switch_detour(checked: u8, app: *mut c_void) {
    if !app.is_null() && settings_model::get_or("plugins.AltKrispSwitch.enabled", false) {
        let patch_fn = VOICE_PROC_PATCH_FN.load(Ordering::Acquire);
        if patch_fn != 0 {
            let krisp_on = (checked & 1) != 0;
            ALT_KRISP_ACTIVE.store(krisp_on, Ordering::Relaxed);
            // `[echo_cancellation=None(2), noise_suppression=Some(false)(0), noise_cancellation=Some(krisp_on), agc=None(2)]`
            let patch: [u8; 4] = [2, 0, u8::from(krisp_on), 2];
            let f: extern "C-unwind" fn(*mut c_void, u32, u8, *const [u8; 4]) =
                unsafe { std::mem::transmute(patch_fn) };
            f(app, 0x0000_0101, 1, &patch);
            return;
        }
    }
    let orig = ALT_KRISP_TRAMP.load(Ordering::Acquire);
    let f: extern "C-unwind" fn(u8, *mut c_void) = unsafe { std::mem::transmute(orig) };
    f(checked, app);
}

// ---------------------------------------------------------------------------
// 24. MicLoopbackTester — direct call to `noise_popout::set_mic_test`
// ---------------------------------------------------------------------------

pub fn locate_mic_loopback_tester(image: &Image) -> Result<usize, String> {
    let render_fns = functions_referencing(image, b"noise-popout-mic-test");
    if render_fns.len() != 1 {
        return Err(format!("noise_popout::render not unique ({} matches)", render_fns.len()));
    }
    let render_fn = *render_fns.iter().next().unwrap();
    let Some((rs, re)) = image.function_bounds(render_fn) else {
        return Err("noise_popout::render missing bounds".to_owned());
    };
    let start_pc = *lea_sites_in(image, b"noise-popout-mic-test", rs, re)
        .first()
        .ok_or_else(|| "noise-popout-mic-test ref missing".to_owned())?;
    let end_pc = *lea_sites_in(image, b"NOISE_CANCELLATION_POPOUT_MIC_TEST_TITLE", rs, re)
        .first()
        .ok_or_else(|| "NOISE_CANCELLATION_POPOUT_MIC_TEST_TITLE ref missing".to_owned())?;
    if start_pc >= end_pc {
        return Err("noise-popout-mic-test range inverted".to_owned());
    }
    let mut hits = Vec::new();
    for (_, callee) in image.calls_in(start_pc, end_pc) {
        if callee >= rs && callee < re {
            continue;
        }
        let Some((cs, ce)) = image.function_bounds(callee) else {
            continue;
        };
        for (_, vt) in address_loads(image, cs, ce) {
            if let Some(call_mut) = read_vtable_fn(image, vt + 32) {
                let tail = if image.arm64 {
                    last_external_b(image, call_mut)
                } else {
                    image.function_bounds(call_mut).and_then(|(s, e)| {
                        x86_code(image, s, e)
                            .iter()
                            .filter(|ins| ins.code() == Code::Jmp_rel32_64)
                            .map(|ins| ins.near_branch_target() as usize)
                            .rfind(|&t| t < s || t >= e)
                    })
                };
                if let Some(target) = tail {
                    if image.function_bounds(target).is_some_and(|(ts, te)| te - ts >= 0x100) {
                        hits.push(target);
                    }
                }
            }
        }
    }
    hits.sort_unstable();
    hits.dedup();
    match hits[..] {
        [target] => Ok(target),
        _ => Err(format!("noise_popout::set_mic_test not unique ({} matches)", hits.len())),
    }
}

pub fn toggle_mic_loopback(app: *mut c_void) {
    if app.is_null() {
        return;
    }
    let f_addr = SET_MIC_TEST_FN.load(Ordering::Acquire);
    if f_addr == 0 {
        return;
    }
    let next = !MIC_TEST_ACTIVE.load(Ordering::Relaxed);
    MIC_TEST_ACTIVE.store(next, Ordering::Relaxed);
    let f: extern "C" fn(u8, *mut c_void) = unsafe { std::mem::transmute(f_addr) };
    f(u8::from(next), app);
}

// ---------------------------------------------------------------------------
// 25. CollapsibleUI — native GPUI panel collapse hooks
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct CollapsibleUiTargets {
    pub guild_bar: usize,
    pub channel_list: usize,
    pub header_bar: usize,
    pub user_area: usize,
}

pub fn locate_collapsible_ui(image: &Image) -> Result<CollapsibleUiTargets, String> {
    let rail_scroll = functions_referencing(image, b"rail-scroll");
    let rail_nav = functions_referencing(image, b"rail-nav");
    let mut guild_hits: Vec<usize> = rail_scroll.intersection(&rail_nav).copied().collect();
    if guild_hits.is_empty() {
        guild_hits = rail_nav
            .iter()
            .flat_map(|&f| image.call_refs(f))
            .filter_map(|site| image.function_start(site))
            .filter(|f| rail_scroll.contains(f))
            .collect();
        guild_hits.sort_unstable();
        guild_hits.dedup();
    }
    let [guild_bar] = guild_hits[..] else {
        return Err(format!("GuildRail::render not unique ({} matches)", guild_hits.len()));
    };

    let ch_hits = functions_referencing(image, b"sidebar-nav");
    if ch_hits.len() != 1 {
        return Err(format!("SidebarNav render not unique ({} matches)", ch_hits.len()));
    }
    let channel_list = *ch_hits.iter().next().unwrap();

    let hdr_a11y = functions_referencing(image, b"CHANNEL_HEADER_BAR_A11Y_LABEL");
    let hdr_jump = functions_referencing(image, b"channel-header-jump");
    let hdr_hits: Vec<usize> = hdr_a11y.intersection(&hdr_jump).copied().collect();
    let [header_bar] = hdr_hits[..] else {
        return Err(format!("ChannelHeader render not unique ({} matches)", hdr_hits.len()));
    };

    let mut user_hits = functions_referencing(image, b"user-panels");
    if user_hits.len() > 1 {
        user_hits = image
            .find(b"user-panels")
            .into_iter()
            .filter(|&at| image.read(at + 11, 1) != Some(b"-"))
            .flat_map(|at| image.lea_refs(at))
            .filter_map(|site| image.function_start(site))
            .collect();
    }
    if user_hits.len() != 1 {
        return Err(format!("UserPanels render not unique ({} matches)", user_hits.len()));
    }
    let user_area = *user_hits.iter().next().unwrap();

    Ok(CollapsibleUiTargets {
        guild_bar,
        channel_list,
        header_bar,
        user_area,
    })
}

#[no_mangle]
extern "C" fn eq_try_collapse_any(out: *mut u8) -> u32 {
    if out.is_null() || !gpui::is_ready() {
        return 0;
    }
    if !settings_model::get_or("plugins.CollapsibleUI.enabled", false)
        || !settings_model::get_or("plugins.CollapsibleUI.channelListCollapsed", false)
    {
        return 0;
    }
    // `SidebarNav` returns a `0x20`-byte `AnyElement` in `x8`.
    let g = Gpui;
    g.into_any(g.div(), out);
    1
}

#[no_mangle]
extern "C" fn eq_try_collapse_div(out: *mut u8, panel_kind: u32) -> u32 {
    if out.is_null() || !gpui::is_ready() {
        return 0;
    }
    if !settings_model::get_or("plugins.CollapsibleUI.enabled", false) {
        return 0;
    }
    let key = match panel_kind {
        0 => "plugins.CollapsibleUI.guildBarCollapsed",
        1 => "plugins.CollapsibleUI.headerBarCollapsed",
        _ => return 0,
    };
    if !settings_model::get_or(key, false) {
        return 0;
    }
    // Both `GuildRail::render` and `ChannelHeader` return a `0x88`-byte `gpui::Div` directly in `x8`.
    let div = std::mem::ManuallyDrop::new(Gpui.div());
    unsafe {
        core::ptr::copy_nonoverlapping((&*div as *const gpui::Div).cast::<u8>(), out, 0x88);
    }
    1
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn collapse_guild_bar_detour(out: *mut u8, a: usize, b: usize, c: usize) -> *mut u8 {
    if eq_try_collapse_div(out, 0) != 0 {
        return out;
    }
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(*mut u8, usize, usize, usize) -> *mut u8 =
        unsafe { std::mem::transmute(GUILD_BAR_TRAMP.load(Ordering::Acquire)) };
    original(out, a, b, c)
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn collapse_channel_list_detour(out: *mut u8, a: usize, b: usize, c: usize) -> *mut u8 {
    if eq_try_collapse_any(out) != 0 {
        return out;
    }
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(*mut u8, usize, usize, usize) -> *mut u8 =
        unsafe { std::mem::transmute(CHANNEL_LIST_TRAMP.load(Ordering::Acquire)) };
    original(out, a, b, c)
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn collapse_header_bar_detour(
    out: *mut u8,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
) -> *mut u8 {
    if eq_try_collapse_div(out, 1) != 0 {
        return out;
    }
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(*mut u8, usize, usize, usize, usize, usize) -> *mut u8 =
        unsafe { std::mem::transmute(HEADER_BAR_TRAMP.load(Ordering::Acquire)) };
    original(out, a, b, c, d, e)
}

pub fn hidden_user_area(g: &Gpui) -> Option<gpui::Div> {
    (settings_model::get_or("plugins.CollapsibleUI.enabled", false)
        && settings_model::get_or("plugins.CollapsibleUI.userAreaCollapsed", false))
    .then(|| {
        g.style(g.div(), |style| {
            style.px::<2>(style.layout.size, 0.0);
            style.px::<2>(style.layout.max_size, 0.0);
            style.put(style.layout.overflow, [2u8; 2]);
            style.put(style.layout.opacity, 1u32);
            style.put(style.layout.opacity + 4, 0.0f32);
        })
    })
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C" fn eq_user_area_post_collapse(
    out: *mut u8,
    app: *mut core::ffi::c_void,
    window: *mut core::ffi::c_void,
) {
    if out.is_null() || !gpui::is_ready() {
        return;
    }
    Gpui::capture_user_panels_view(window);
    // `UserPanels` returns a `0x88`-byte Mana wrapper whose `[0x00..0x68]` holds its Rc,
    // `ElementId("user-panels")`, and overlay slot, and whose `[0x68..0x88]` holds the
    // inner `AnyElement` (`[u64; 4]`). Replacing only the `AnyElement` at `+0x68` preserves
    // the outer wrapper's `ElementId` and metadata intact.
    let inner_ptr = unsafe { out.add(0x68).cast::<[u64; 4]>() };
    let orig_any = unsafe { inner_ptr.read() };
    if orig_any[0] == 0 {
        return;
    }
    if let Some(hidden) = hidden_user_area(&Gpui) {
        // Keep `orig_any` inside a 0x0 hidden wrapper so GPUI still drops its ArenaCell/subtree
        // at frame teardown instead of leaking it every frame.
        let g = Gpui;
        let hidden = g.push_any(hidden, orig_any);
        g.into_any(hidden, inner_ptr.cast());
        return;
    }
    Gpui::enter_render_guard();
    if !app.is_null() {
        gpui::render_with_app(app, || {
            crate::components::user_area::attach_user_panels_overlays(orig_any, app);
        });
    } else {
        crate::components::user_area::attach_user_panels_overlays(orig_any, app);
    }
    Gpui::leave_render_guard();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_collapse_guild_bar_entry",
    ".p2align 2",
    "_eq_collapse_guild_bar_entry:",
    "    stp x29, x30, [sp, #-64]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x8, [sp, #32]",
    "    mov x0, x8",
    "    mov w1, #0",
    "    bl _eq_try_collapse_div",
    "    cbnz w0, 1f",
    "    ldp x2, x8, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #64",
    "    adrp x16, {guild_bar_tramp}@PAGE",
    "    ldr x16, [x16, {guild_bar_tramp}@PAGEOFF]",
    "    br x16",
    "1:",
    "    ldp x29, x30, [sp], #64",
    "    ret",
    ".globl _eq_collapse_channel_list_entry",
    ".p2align 2",
    "_eq_collapse_channel_list_entry:",
    "    stp x29, x30, [sp, #-64]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x8, [sp, #32]",
    "    mov x0, x8",
    "    bl _eq_try_collapse_any",
    "    cbnz w0, 1f",
    "    ldp x2, x8, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #64",
    "    adrp x16, {channel_list_tramp}@PAGE",
    "    ldr x16, [x16, {channel_list_tramp}@PAGEOFF]",
    "    br x16",
    "1:",
    "    ldp x29, x30, [sp], #64",
    "    ret",
    ".globl _eq_collapse_header_bar_entry",
    ".p2align 2",
    "_eq_collapse_header_bar_entry:",
    "    stp x29, x30, [sp, #-80]!",
    "    mov x29, sp",
    "    stp x0, x1, [sp, #16]",
    "    stp x2, x3, [sp, #32]",
    "    stp x4, x5, [sp, #48]",
    "    str x8, [sp, #64]",
    "    mov x0, x8",
    "    mov w1, #1",
    "    bl _eq_try_collapse_div",
    "    cbnz w0, 1f",
    "    ldr x8, [sp, #64]",
    "    ldp x4, x5, [sp, #48]",
    "    ldp x2, x3, [sp, #32]",
    "    ldp x0, x1, [sp, #16]",
    "    ldp x29, x30, [sp], #80",
    "    adrp x16, {header_bar_tramp}@PAGE",
    "    ldr x16, [x16, {header_bar_tramp}@PAGEOFF]",
    "    br x16",
    "1:",
    "    ldp x29, x30, [sp], #80",
    "    ret",
    ".globl _eq_collapse_user_area_entry",
    ".p2align 2",
    "_eq_collapse_user_area_entry:",
    "    stp x29, x30, [sp, #-48]!",
    "    mov x29, sp",
    "    stp x19, x20, [sp, #16]",
    "    str x21, [sp, #32]",
    "    mov x19, x8",
    "    mov x20, x3",
    "    mov x21, x2",
    "    adrp x16, {user_area_tramp}@PAGE",
    "    ldr x16, [x16, {user_area_tramp}@PAGEOFF]",
    "    blr x16",
    "    mov x0, x19",
    "    mov x1, x20",
    "    mov x2, x21",
    "    bl _eq_user_area_post_collapse",
    "    ldr x21, [sp, #32]",
    "    ldp x19, x20, [sp, #16]",
    "    ldp x29, x30, [sp], #48",
    "    ret",
    guild_bar_tramp = sym GUILD_BAR_TRAMP,
    channel_list_tramp = sym CHANNEL_LIST_TRAMP,
    header_bar_tramp = sym HEADER_BAR_TRAMP,
    user_area_tramp = sym USER_AREA_PANEL_TRAMP,
);

// ---------------------------------------------------------------------------
// 26. FontLoader — `gpui::text_system::TextSystem::resolve_font` + CoreText
// ---------------------------------------------------------------------------

pub fn locate_font_loader(image: &Image) -> Result<usize, String> {
    let ts_fns = functions_referencing(image, b"gpui::text_system");
    if ts_fns.is_empty() {
        return Err("gpui::text_system not found".to_owned());
    }
    let slow = ts_fns
        .into_iter()
        .filter_map(|f| image.function_bounds(f).map(|(s, e)| (e - s, f)))
        .min_by_key(|&(sz, _)| sz)
        .map(|(_, f)| f)
        .ok_or_else(|| "gpui::text_system missing bounds".to_owned())?;
    unique_caller_of(image, slow, "TextSystem::resolve_font")
}

#[derive(Debug, Clone, Copy)]
#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
pub struct FontRegistration {
    pub add_fonts: usize,
    pub alloc: usize,
}

#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
pub fn locate_font_registration(image: &Image) -> Result<FontRegistration, String> {
    let sites: Vec<usize> = image
        .find(b"mana-gpui: failed to register a font")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    let functions: Vec<usize> = sites
        .iter()
        .filter_map(|&site| image.function_start(site))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let (&[register], Some(&message)) = (&functions[..], sites.iter().min()) else {
        return Err(format!("font registration not unique ({} matches)", functions.len()));
    };
    let code = image
        .read(register, message - register)
        .ok_or("font registration outside image")?;
    let code: Vec<Instruction> = Decoder::with_ip(64, code, register as u64, DecoderOptions::NONE)
        .into_iter()
        .collect();
    let checked: Vec<(usize, usize)> = code
        .windows(4)
        .enumerate()
        .filter_map(|(at, next)| {
            let target = gpui::call_target(image, &next[0])?;
            let tests = |ins: &Instruction, register: Register| {
                ins.mnemonic() == Mnemonic::Test && ins.op0_register() == register && ins.op1_register() == register
            };
            let after: Vec<&Instruction> = next[1..].iter().filter(|ins| ins.mnemonic() != Mnemonic::Nop).collect();
            let first = *after.first()?;
            let kept = (first.mnemonic() == Mnemonic::Mov && first.op1_register() == Register::RAX)
                .then(|| first.op0_register());
            let tested = tests(first, Register::RAX)
                || kept.is_some_and(|kept| {
                    after
                        .get(1)
                        .is_some_and(|ins| tests(ins, kept) || tests(ins, Register::RAX))
                });
            tested.then_some((at, target))
        })
        .collect();
    let [.., (alloc_at, alloc), (_, add_fonts)] = checked[..] else {
        return Err("TextSystem::add_fonts call not found".to_owned());
    };
    let args = match crate::utils::arguments::abi(image) {
        Ok(crate::utils::arguments::Abi::Win64) => [Register::ECX, Register::EDX],
        _ => [Register::EDI, Register::ESI],
    };
    let sets = |value: u64, register: Register| {
        code[alloc_at.saturating_sub(2)..alloc_at].iter().any(|ins| {
            ins.code() == Code::Mov_r32_imm32 && ins.op0_register() == register && u64::from(ins.immediate32()) == value
        })
    };
    if !sets(0x18, args[0]) || !sets(8, args[1]) {
        return Err(format!("font list allocation at {:#x} changed", code[alloc_at].ip()));
    }
    Ok(FontRegistration { add_fonts, alloc })
}

#[cfg(target_os = "macos")]
mod coretext_fonts {
    use std::ffi::c_void;
    use std::path::Path;

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFURLCreateFromFileSystemRepresentation(
            allocator: *const c_void,
            buffer: *const u8,
            buf_len: isize,
            is_directory: u8,
        ) -> *const c_void;
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "CoreText", kind = "framework")]
    extern "C" {
        fn CTFontManagerRegisterFontsForURL(font_url: *const c_void, scope: u32, error: *mut *const c_void) -> u8;
    }

    pub fn register_font_file(path: &Path) -> bool {
        let Some(s) = path.to_str() else {
            return false;
        };
        let bytes = s.as_bytes();
        // SAFETY: `bytes` is a valid UTF-8 filesystem path; scope 1 = kCTFontManagerScopeProcess.
        unsafe {
            let url = CFURLCreateFromFileSystemRepresentation(
                std::ptr::null(),
                bytes.as_ptr(),
                bytes.len() as isize,
                0,
            );
            if url.is_null() {
                return false;
            }
            let ok = CTFontManagerRegisterFontsForURL(url, 1, std::ptr::null_mut()) != 0;
            CFRelease(url);
            ok
        }
    }
}

fn intern_font_family(family: &str) -> &'static &'static str {
    let mut guard = FONT_INTERNED.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if let Some(&s) = map.get(family) {
        return s;
    }
    let leaked_str: &'static str = Box::leak(family.to_owned().into_boxed_str());
    let leaked_ref: &'static &'static str = Box::leak(Box::new(leaked_str));
    map.insert(family.to_owned(), leaked_ref);
    leaked_ref
}

fn ensure_google_font_registered(family: String) {
    {
        let mut guard = FONT_REGISTERED.lock().unwrap_or_else(|e| e.into_inner());
        let set = guard.get_or_insert_with(HashSet::new);
        if !set.insert(family.clone()) {
            return;
        }
    }
    std::thread::spawn(move || {
        let dir = crate::home().join("fonts").join(
            family
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect::<String>(),
        );
        let _ = std::fs::create_dir_all(&dir);
        let mut ttf_files: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "ttf" || e == "otf"))
            .collect();
        if ttf_files.is_empty() {
            let encoded: String = family
                .bytes()
                .map(|b| match b {
                    b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
                    b' ' => "+".to_owned(),
                    _ => format!("%{:02X}", b),
                })
                .collect();
            let css_url = format!(
                "https://fonts.googleapis.com/css2?family={encoded}:wght@400;500;600;700&display=swap"
            );
            #[cfg(target_os = "macos")]
            let css = {
                // Classic Safari UA instructs Google Fonts CSS2 to serve direct .ttf URLs.
                let Ok(out) = std::process::Command::new("/usr/bin/curl")
                    .args([
                        "-sL",
                        "--max-time",
                        "8",
                        "-A",
                        "Mozilla/5.0 (Macintosh; U; Intel Mac OS X 10_6_8; en-us) AppleWebKit/533.21.1",
                        &css_url,
                    ])
                    .output()
                else {
                    return;
                };
                if !out.status.success() {
                    return;
                }
                out.stdout
            };
            // Phoenix's HTTP client refuses requests until Discord is ready.
            #[cfg(not(target_os = "macos"))]
            let Some(css) = (0..20).find_map(|attempt| {
                if attempt > 0 {
                    std::thread::sleep(std::time::Duration::from_secs(3));
                }
                crate::api::rest::download_https(&css_url)
            }) else {
                return;
            };
            let css = String::from_utf8_lossy(&css);
            let mut idx = 0usize;
            for part in css.split("url(").skip(1) {
                let Some(end) = part.find(')') else { continue };
                let url = part[..end].trim().trim_matches(|c| c == '\'' || c == '"');
                if !url.starts_with("https://fonts.gstatic.com/") || (!url.ends_with(".ttf") && !url.ends_with(".otf"))
                {
                    continue;
                }
                let ext = if url.ends_with(".otf") { "otf" } else { "ttf" };
                let dest = dir.join(format!("face-{idx}.{ext}"));
                idx += 1;
                #[cfg(target_os = "macos")]
                let saved = std::process::Command::new("/usr/bin/curl")
                    .args(["-sL", "--max-time", "10", "-o"])
                    .arg(&dest)
                    .arg(url)
                    .status()
                    .is_ok_and(|st| st.success());
                #[cfg(not(target_os = "macos"))]
                let saved =
                    crate::api::rest::download_https(url).is_some_and(|bytes| std::fs::write(&dest, bytes).is_ok());
                if saved && dest.metadata().is_ok_and(|m| m.len() > 1024) {
                    ttf_files.push(dest);
                }
                if idx >= 6 {
                    break;
                }
            }
        }
        #[cfg(target_os = "macos")]
        for file in ttf_files {
            let _ = coretext_fonts::register_font_file(&file);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let fonts: Vec<Vec<u8>> = ttf_files.iter().filter_map(|file| std::fs::read(file).ok()).collect();
            if !fonts.is_empty() {
                FONT_PENDING.lock().unwrap_or_else(|e| e.into_inner()).extend(fonts);
                FONT_PENDING_READY.store(true, Ordering::Release);
            }
        }
    });
}

fn sync_font_loader_state() {
    let enabled = settings_model::get_or("plugins.FontLoader.enabled", false);
    let code = settings_model::get_or("plugins.FontLoader.applyOnCodeBlocks", false);
    let family = settings_model::value("plugins.FontLoader.selectedFont")
        .and_then(|v| v.as_str().map(str::trim).map(str::to_owned))
        .unwrap_or_default();
    FONT_LOADER_CODE.store(code, Ordering::Relaxed);
    if enabled && !family.is_empty() {
        let interned = intern_font_family(&family);
        FONT_LOADER_FAMILY.store((interned as *const &'static str).cast_mut(), Ordering::Release);
        FONT_LOADER_ENABLED.store(true, Ordering::Release);
        ensure_google_font_registered(family);
    } else {
        FONT_LOADER_ENABLED.store(false, Ordering::Release);
        FONT_LOADER_FAMILY.store(std::ptr::null_mut(), Ordering::Release);
    }
}

fn on_font_loader_setting_change(path: &str) {
    if path.starts_with("plugins.FontLoader.") {
        sync_font_loader_state();
    }
}

fn read_gpui_shared_str(raw: &[u8; 24]) -> Option<&str> {
    let tag = raw[0];
    if tag <= 23 {
        std::str::from_utf8(&raw[1..1 + usize::from(tag)]).ok()
    } else if tag == 24 {
        let ptr = usize::from_le_bytes(raw[8..16].try_into().ok()?);
        let len = usize::from_le_bytes(raw[16..24].try_into().ok()?);
        if ptr == 0 || len > 512 {
            return None;
        }
        std::str::from_utf8(unsafe { std::slice::from_raw_parts(ptr as *const u8, len) }).ok()
    } else {
        let arc = usize::from_le_bytes(raw[8..16].try_into().ok()?);
        let len = usize::from_le_bytes(raw[16..24].try_into().ok()?);
        if arc == 0 || len > 512 {
            return None;
        }
        std::str::from_utf8(unsafe { std::slice::from_raw_parts((arc + 16) as *const u8, len) }).ok()
    }
}

extern "C" fn resolve_font_detour(text_system: *const c_void, font: *const [u8; 48]) -> usize {
    let orig = RESOLVE_FONT_TRAMP.load(Ordering::Acquire);
    let f: extern "C" fn(*const c_void, *const [u8; 48]) -> usize = unsafe { std::mem::transmute(orig) };
    let (add_fonts, alloc) = (
        FONT_ADD_FONTS.load(Ordering::Acquire),
        FONT_ALLOC.load(Ordering::Acquire),
    );
    if add_fonts != 0 && alloc != 0 && FONT_PENDING_READY.swap(false, Ordering::AcqRel) {
        let mut fonts = std::mem::take(&mut *FONT_PENDING.lock().unwrap_or_else(|e| e.into_inner()));
        fonts.retain(|bytes| !bytes.is_empty());
        // SAFETY: both were located in the function where Phoenix registers its own fonts: `alloc` is its
        // `__rust_alloc(size, align)`, `add_fonts` is `TextSystem::add_fonts(&self, Vec<Cow<'static, [u8]>>)`
        // taking the Vec by pointer and returning a null error on success. Every buffer it takes ownership
        // of comes from Phoenix's allocator, and `text_system` is the `&TextSystem` resolve_font was called with.
        unsafe {
            let alloc: extern "C" fn(usize, usize) -> *mut u8 = std::mem::transmute(alloc);
            let add_fonts: extern "C" fn(*const c_void, *mut [usize; 3]) -> *mut c_void =
                std::mem::transmute(add_fonts);
            let list = if fonts.is_empty() {
                std::ptr::null_mut()
            } else {
                alloc(fonts.len() * 24, 8).cast::<[usize; 3]>()
            };
            if !list.is_null() {
                let mut count = 0;
                for bytes in &fonts {
                    let data = alloc(bytes.len(), 1);
                    if !data.is_null() {
                        std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
                        list.add(count).write([bytes.len(), data as usize, bytes.len()]);
                        count += 1;
                    }
                }
                let mut owned = [fonts.len(), list as usize, count];
                add_fonts(text_system, &mut owned);
            }
        }
    }
    if FONT_LOADER_ENABLED.load(Ordering::Acquire) && !font.is_null() {
        let fam_slot = FONT_LOADER_FAMILY.load(Ordering::Acquire);
        if !fam_slot.is_null() {
            // SAFETY: `fam_slot` points to an immutable leaked `&'static str` published with Release.
            let target_family: &'static str = unsafe { *fam_slot };
            let ptr = target_family.as_ptr() as usize;
            let len = target_family.len();
            if ptr != 0 && len > 0 {
                let bytes = unsafe { *font };
                let family_bytes: [u8; 24] = bytes[0..24].try_into().unwrap();
                if let Some(fam) = read_gpui_shared_str(&family_bytes) {
                    let is_ui_font = fam.eq_ignore_ascii_case("gg sans");
                    let is_code_font = FONT_LOADER_CODE.load(Ordering::Relaxed)
                        && (fam.eq_ignore_ascii_case("gg sans mono") || fam.eq_ignore_ascii_case("monospace"));
                    if is_ui_font || is_code_font {
                        // Stack-local bitwise copy of `Font` with `SharedString::Static` family.
                        // Never dropped here so borrowed `Arc`s at +0x18/+0x20 keep exact refcounts.
                        let mut patched = bytes;
                        patched[0..8].fill(0);
                        patched[0] = 24; // SharedString::Static
                        patched[8..16].copy_from_slice(&ptr.to_le_bytes());
                        patched[16..24].copy_from_slice(&len.to_le_bytes());
                        return f(text_system, &patched);
                    }
                }
            }
        }
    }
    f(text_system, font)
}

// ---------------------------------------------------------------------------
// 27. NativeAudio — `discord_desktop_platform::sounds::play_bundled_core`
//     (wires Phoenix's built-in notification/voice/UI sound player into
//      `api::audio` for `CustomSounds` URL rewrites and `NotificationVolume` scaling)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct NativeAudioTargets {
    pub play_bundled_core: usize,
    pub load_bundled_sound: usize,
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
    let sb_fns = functions_referencing(image, b"soundboard sound, by key");
    if sb_fns.len() != 1 {
        return Err(format!("play_soundboard not unique ({} matches)", sb_fns.len()));
    }
    let sm_fns = functions_referencing(image, b"soundmoji, by key");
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
        if shared >= 2 {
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
    for f in s0.into_iter().filter(|f| core_caller_callees.contains(f)) {
        let Some((fs, fe)) = image.function_bounds(f) else {
            continue;
        };
        let formats_bundled_mp3 = address_loads(image, fs, fe).into_iter().any(|(_, target)| {
            image
                .read(target, 32)
                .is_some_and(|raw| raw.windows(7).any(|w| w == b"sounds/") && raw.windows(4).any(|w| w == b".mp3"))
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

    Ok(NativeAudioTargets {
        play_bundled_core,
        load_bundled_sound,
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
    route: u8,
    id_present: u64,
    id_val: u64,
    fallback_bytes: *mut u8,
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
    if route == 2 {
        orig(name_ptr, name_len, bytes, volume, route, id_present, id_val, fallback_bytes);
        return;
    }
    let resolved = crate::api::audio::resolve_bundled(name.unwrap_or(""), f64::from(volume));
    if let Some(ref custom_url) = resolved.custom_url {
        // Pass route = 2 so Phoenix runs its own `drop_in_place` on `bytes` and `fallback_bytes`
        // without playing the built-in sound; play the custom URL asynchronously via `api::audio`.
        orig(name_ptr, name_len, bytes, 0.0, 2, id_present, id_val, fallback_bytes);
        if resolved.volume > 0.0 {
            crate::api::audio::play_oneshot(custom_url, resolved.volume);
        }
        return;
    }
    if resolved.volume <= 0.0 {
        orig(name_ptr, name_len, bytes, 0.0, 2, id_present, id_val, fallback_bytes);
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
        route,
        id_present,
        id_val,
        fallback_bytes,
    );
}

// ---------------------------------------------------------------------------
// Unified ARM64 installer
// ---------------------------------------------------------------------------

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> Vec<String> {
    let mut lines = Vec::new();

    match locate_disable_call_idle(image) {
        Ok(target) => match unsafe { Hook::install(target, call_idle_detour as *const () as usize, &CALL_IDLE_TRAMP) } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!("DisableCallIdle: hooked arm_idle_timer at {:#x}", target - image.base));
            }
            Err(e) => lines.push(format!("DisableCallIdle: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("DisableCallIdle: {e}")),
    }

    match locate_unlimited_accounts(image) {
        Ok(target) => match unsafe {
            Hook::install(target, can_add_account_detour as *const () as usize, &UNLIMITED_ACC_TRAMP)
        } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!("UnlimitedAccounts: hooked can_add_account at {:#x}", target - image.base));
            }
            Err(e) => lines.push(format!("UnlimitedAccounts: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("UnlimitedAccounts: {e}")),
    }

    match locate_bypass_pin_prompt(image) {
        Ok((a, b)) => {
            let ha = unsafe { Hook::install(a, pin_a_detour as *const () as usize, &PIN_A_TRAMP) };
            let hb = unsafe { Hook::install(b, pin_b_detour as *const () as usize, &PIN_B_TRAMP) };
            match (ha, hb) {
                (Ok(ha), Ok(hb)) => {
                    std::mem::forget(ha);
                    std::mem::forget(hb);
                    lines.push(format!(
                        "BypassPinPrompt: hooked dispatchers at {:#x} and {:#x}",
                        a - image.base,
                        b - image.base
                    ));
                }
                (ra, rb) => lines.push(format!("BypassPinPrompt: hook failed (a={:?}, b={:?})", ra.err(), rb.err())),
            }
        }
        Err(e) => lines.push(format!("BypassPinPrompt: {e}")),
    }

    match locate_limitless_screenshare(image) {
        Ok(target) => match unsafe {
            Hook::install(target, screenshare_quality_detour as *const () as usize, &SCREENSHARE_TRAMP)
        } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!(
                    "LimitlessScreenshare: hooked can_use_stream_quality at {:#x}",
                    target - image.base
                ));
            }
            Err(e) => lines.push(format!("LimitlessScreenshare: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("LimitlessScreenshare: {e}")),
    }

    match locate_streaming_codec_disabler(image) {
        Ok(target) => match unsafe {
            Hook::install(target, eq_codec_offers_entry as *const () as usize, &CODEC_OFFERS_TRAMP)
        } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!(
                    "StreamingCodecDisabler: hooked build_video_codec_offers at {:#x}",
                    target - image.base
                ));
            }
            Err(e) => lines.push(format!("StreamingCodecDisabler: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("StreamingCodecDisabler: {e}")),
    }

    match locate_no_rpc(image) {
        Ok(target) => match unsafe { Hook::install(target, no_rpc_poll_detour as *const () as usize, &NO_RPC_TRAMP) } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!("NoRPC: hooked RpcServerFuture::poll at {:#x}", target - image.base));
            }
            Err(e) => lines.push(format!("NoRPC: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("NoRPC: {e}")),
    }

    match locate_volume_booster(image) {
        Ok(targets) => {
            AMP_TO_PERC_INNER.store(targets.amp_to_perceptual_inner, Ordering::Relaxed);
            match unsafe {
                Hook::install(
                    targets.amp_to_perceptual_f32,
                    amp_to_perceptual_detour as *const () as usize,
                    &AMP_TO_PERC_TRAMP,
                )
            } {
                Ok(h) => {
                    std::mem::forget(h);
                    *VOL_PERCEPTUAL_SITES.lock().unwrap_or_else(|e| e.into_inner()) =
                        targets.perceptual_sites.clone();
                    *VOL_AMPLITUDE_SITES.lock().unwrap_or_else(|e| e.into_inner()) =
                        targets.amplitude_sites.clone();
                    apply_volume_clamps();
                    settings_model::on_change(on_volume_setting_change);
                    lines.push(format!(
                        "VolumeBooster: hooked amp_to_perceptual at {:#x} ({} perceptual + {} amplitude clamp sites)",
                        targets.amp_to_perceptual_f32 - image.base,
                        targets.perceptual_sites.len(),
                        targets.amplitude_sites.len(),
                    ));
                }
                Err(e) => lines.push(format!("VolumeBooster: hook failed: {e}")),
            }
        }
        Err(e) => lines.push(format!("VolumeBooster: {e}")),
    }

    match locate_block_krisp(image) {
        Ok(target) => match unsafe { Hook::install(target, krisp_init_detour as *const () as usize, &KRISP_INIT_TRAMP) } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!("BlockKrisp: hooked krispGlobalInit at {:#x}", target - image.base));
            }
            Err(e) => lines.push(format!("BlockKrisp: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("BlockKrisp: {e}")),
    }

    match locate_unlocked_avatar_zoom(image) {
        Ok(targets) => {
            *ZOOM_CLAMP_SITES.lock().unwrap_or_else(|e| e.into_inner()) =
                vec![targets.slider_max_site, targets.set_zoom_max_site];
            apply_avatar_zoom();
            settings_model::on_change(on_avatar_zoom_setting_change);
            lines.push(format!(
                "UnlockedAvatarZoom: patched slider at {:#x} and set_zoom at {:#x}",
                targets.slider_max_site - image.base,
                targets.set_zoom_max_site - image.base,
            ));
        }
        Err(e) => lines.push(format!("UnlockedAvatarZoom: {e}")),
    }

    match locate_no_mosaic(image) {
        Ok(targets) => {
            NO_MOSAIC_ALLOC.store(targets.host_alloc, Ordering::Relaxed);
            NO_MOSAIC_DEALLOC.store(targets.host_dealloc, Ordering::Relaxed);
            match unsafe { Hook::install(targets.layout_mosaic, eq_no_mosaic_entry as *const () as usize, &NO_MOSAIC_TRAMP) } {
                Ok(h) => {
                    std::mem::forget(h);
                    lines.push(format!(
                        "NoMosaic: hooked layout_mosaic at {:#x}",
                        targets.layout_mosaic - image.base
                    ));
                }
                Err(e) => lines.push(format!("NoMosaic: hook failed: {e}")),
            }
        }
        Err(e) => lines.push(format!("NoMosaic: {e}")),
    }

    match locate_never_pause_previews(image) {
        Ok(targets) => {
            let ha = unsafe {
                Hook::install(
                    targets.set_app_visible,
                    app_visible_detour as *const () as usize,
                    &APP_VISIBLE_TRAMP,
                )
            };
            let hb = unsafe {
                Hook::install(
                    targets.set_window_visible,
                    video_visible_detour as *const () as usize,
                    &VIDEO_VISIBLE_TRAMP,
                )
            };
            match (ha, hb) {
                (Ok(ha), Ok(hb)) => {
                    std::mem::forget(ha);
                    std::mem::forget(hb);
                    let mut extra = String::new();
                    if let Some(cv) = targets.calls_visibility_update {
                        if let Ok(hc) = unsafe {
                            Hook::install(
                                cv,
                                calls_visibility_update_detour as *const () as usize,
                                &CALLS_VIS_TRAMP,
                            )
                        } {
                            std::mem::forget(hc);
                            extra.push_str(&format!(", calls_vis={:#x}", cv - image.base));
                        }
                    }
                    if let Some(vp) = targets.video_policy_set_app_visible {
                        if let Ok(hv) = unsafe {
                            Hook::install(
                                vp,
                                video_policy_set_app_visible_detour as *const () as usize,
                                &VIDEO_POLICY_VIS_TRAMP,
                            )
                        } {
                            std::mem::forget(hv);
                            extra.push_str(&format!(", video_policy={:#x}", vp - image.base));
                        }
                    }
                    lines.push(format!(
                        "NeverPausePreviews: hooked set_app_visible at {:#x} and set_window_visible at {:#x}{extra}",
                        targets.set_app_visible - image.base,
                        targets.set_window_visible - image.base,
                    ));
                }
                (ra, rb) => lines.push(format!(
                    "NeverPausePreviews: hook failed (app={:?}, video={:?})",
                    ra.err(),
                    rb.err()
                )),
            }
        }
        Err(e) => lines.push(format!("NeverPausePreviews: {e}")),
    }

    match locate_better_upload_button(image) {
        Ok(target) => match unsafe {
            Hook::install(target, upload_button_detour as *const () as usize, &UPLOAD_BTN_TRAMP)
        } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!(
                    "BetterUploadButton: hooked on_attach_click at {:#x}",
                    target - image.base
                ));
            }
            Err(e) => lines.push(format!("BetterUploadButton: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("BetterUploadButton: {e}")),
    }

    match locate_no_typing_animation(image) {
        Ok(targets) => {
            let ha = unsafe {
                Hook::install(
                    targets.typing_dots_render,
                    eq_typing_dots_entry as *const () as usize,
                    &TYPING_DOTS_TRAMP,
                )
            };
            let hb = unsafe {
                Hook::install(
                    targets.run_pulse_animation,
                    eq_pulse_anim_entry as *const () as usize,
                    &PULSE_ANIM_TRAMP,
                )
            };
            match (ha, hb) {
                (Ok(ha), Ok(hb)) => {
                    std::mem::forget(ha);
                    std::mem::forget(hb);
                    lines.push(format!(
                        "NoTypingAnimation: hooked TypingDots::render at {:#x} and run_pulse_animation at {:#x}",
                        targets.typing_dots_render - image.base,
                        targets.run_pulse_animation - image.base,
                    ));
                }
                (ra, rb) => lines.push(format!(
                    "NoTypingAnimation: hook failed (render={:?}, pulse={:?})",
                    ra.err(),
                    rb.err()
                )),
            }
        }
        Err(e) => lines.push(format!("NoTypingAnimation: {e}")),
    }

    match locate_gif_paste(image) {
        Ok(target) => match unsafe { Hook::install(target, gif_paste_detour as *const () as usize, &GIF_PASTE_TRAMP) } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!("GifPaste: hooked on_gif_picked at {:#x}", target - image.base));
            }
            Err(e) => lines.push(format!("GifPaste: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("GifPaste: {e}")),
    }

    match locate_better_folders(image) {
        Ok(targets) => {
            COLLAPSE_ALL_FOLDERS_FN.store(targets.collapse_all_guild_folders, Ordering::Release);
            let ha = unsafe {
                Hook::install(
                    targets.toggle_guild_folder,
                    toggle_guild_folder_detour as *const () as usize,
                    &TOGGLE_FOLDER_TRAMP,
                )
            };
            let hb = unsafe {
                Hook::install(
                    targets.set_guild_folder_expanded,
                    set_guild_folder_expanded_detour as *const () as usize,
                    &SET_FOLDER_EXP_TRAMP,
                )
            };
            match (ha, hb) {
                (Ok(ha), Ok(hb)) => {
                    std::mem::forget(ha);
                    std::mem::forget(hb);
                    lines.push(format!(
                        "BetterFolders: hooked toggle at {:#x}, set_expanded at {:#x} (collapse_all={:#x})",
                        targets.toggle_guild_folder - image.base,
                        targets.set_guild_folder_expanded - image.base,
                        targets.collapse_all_guild_folders - image.base,
                    ));
                }
                (ra, rb) => lines.push(format!(
                    "BetterFolders: hook failed (toggle={:?}, set={:?})",
                    ra.err(),
                    rb.err()
                )),
            }
        }
        Err(e) => lines.push(format!("BetterFolders: {e}")),
    }

    match locate_middle_click_tweaks(image) {
        Ok(targets) => {
            let ha = unsafe {
                Hook::install(
                    targets.mac_open_url,
                    mac_open_url_detour as *const () as usize,
                    &MAC_OPEN_URL_TRAMP,
                )
            };
            let hb = unsafe {
                Hook::install(
                    targets.platform_open_url,
                    platform_open_url_detour as *const () as usize,
                    &PLATFORM_OPEN_URL_TRAMP,
                )
            };
            match (ha, hb) {
                (Ok(ha), Ok(hb)) => {
                    std::mem::forget(ha);
                    std::mem::forget(hb);
                    lines.push(format!(
                        "MiddleClickTweaks: hooked open_url at {:#x} and {:#x}",
                        targets.mac_open_url - image.base,
                        targets.platform_open_url - image.base,
                    ));
                }
                (ra, rb) => lines.push(format!(
                    "MiddleClickTweaks: hook failed (mac={:?}, plat={:?})",
                    ra.err(),
                    rb.err()
                )),
            }
        }
        Err(e) => lines.push(format!("MiddleClickTweaks: {e}")),
    }

    match locate_blur_nsfw(image) {
        Ok(target) => match unsafe { Hook::install(target, blur_nsfw_detour as *const () as usize, &BLUR_NSFW_TRAMP) } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!(
                    "BlurNSFW: hooked classify_obscure_reason at {:#x}",
                    target - image.base
                ));
            }
            Err(e) => lines.push(format!("BlurNSFW: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("BlurNSFW: {e}")),
    }

    match locate_better_gif_picker(image) {
        Ok(targets) => {
            GIF_PICKER_NEW_START.store(targets.gif_picker_new_start, Ordering::Release);
            GIF_PICKER_NEW_END.store(targets.gif_picker_new_end, Ordering::Release);
            GIF_PICKER_MODE_OFF.store(targets.mode_off, Ordering::Release);
            match unsafe {
                Hook::install(
                    targets.load_favorites,
                    eq_gif_load_favs_entry as *const () as usize,
                    &GIF_LOAD_FAVS_TRAMP,
                )
            } {
                Ok(h) => {
                    std::mem::forget(h);
                    lines.push(format!(
                        "BetterGifPicker: hooked load_favorites at {:#x} (new={:#x}..{:#x}, mode=+{:#x})",
                        targets.load_favorites - image.base,
                        targets.gif_picker_new_start - image.base,
                        targets.gif_picker_new_end - image.base,
                        targets.mode_off,
                    ));
                }
                Err(e) => lines.push(format!("BetterGifPicker: hook failed: {e}")),
            }
        }
        Err(e) => lines.push(format!("BetterGifPicker: {e}")),
    }

    match locate_cleaner_channel_groups(image) {
        Ok(target) => {
            *CLEANER_GROUPS_SITE.lock().unwrap_or_else(|e| e.into_inner()) =
                Some((target.site, target.orig_word, target.enabled_word));
            apply_cleaner_channel_groups();
            settings_model::on_change(on_cleaner_groups_setting_change);
            lines.push(format!(
                "CleanerChannelGroups: patched collapsed-category unread guard at {:#x}",
                target.site - image.base
            ));
        }
        Err(e) => lines.push(format!("CleanerChannelGroups: {e}")),
    }

    match locate_plain_folder_icon(image) {
        Ok(target) => {
            *PLAIN_FOLDER_SITE.lock().unwrap_or_else(|e| e.into_inner()) =
                Some((target.site, target.orig_word, target.enabled_word));
            apply_plain_folder_icon();
            settings_model::on_change(on_plain_folder_setting_change);
            lines.push(format!(
                "PlainFolderIcon: patched rail-folder branch at {:#x}",
                target.site - image.base
            ));
        }
        Err(e) => lines.push(format!("PlainFolderIcon: {e}")),
    }

    match locate_color_sighted(image) {
        Ok(target) => match unsafe {
            Hook::install(target, color_sighted_detour as *const () as usize, &COLOR_SIGHTED_TRAMP)
        } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!(
                    "ColorSighted: hooked status_morph_geometry at {:#x} (+ artwork.rs SVG remap)",
                    target - image.base
                ));
            }
            Err(e) => lines.push(format!("ColorSighted: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("ColorSighted: {e}")),
    }

    match locate_no_role_headers(image) {
        Ok(targets) => {
            let ha = unsafe {
                Hook::install(
                    targets.height_fn,
                    role_header_height_detour as *const () as usize,
                    &ROLE_HEADER_HEIGHT_TRAMP,
                )
            };
            let hb = unsafe {
                Hook::install(
                    targets.row_render_fn,
                    eq_role_header_row_entry as *const () as usize,
                    &ROLE_HEADER_ROW_TRAMP,
                )
            };
            match (ha, hb) {
                (Ok(ha), Ok(hb)) => {
                    std::mem::forget(ha);
                    std::mem::forget(hb);
                    lines.push(format!(
                        "NoRoleHeaders: hooked header_height at {:#x} and row_render at {:#x}",
                        targets.height_fn - image.base,
                        targets.row_render_fn - image.base,
                    ));
                }
                (ra, rb) => lines.push(format!(
                    "NoRoleHeaders: hook failed (height={:?}, row={:?})",
                    ra.err(),
                    rb.err()
                )),
            }
        }
        Err(e) => lines.push(format!("NoRoleHeaders: {e}")),
    }

    match locate_alt_krisp_switch(image) {
        Ok(targets) => {
            VOICE_PROC_PATCH_FN.store(targets.set_voice_processing_patch, Ordering::Release);
            match unsafe {
                Hook::install(
                    targets.popout_switch_on_change,
                    alt_krisp_switch_detour as *const () as usize,
                    &ALT_KRISP_TRAMP,
                )
            } {
                Ok(h) => {
                    std::mem::forget(h);
                    lines.push(format!(
                        "AltKrispSwitch: hooked popout switch at {:#x} (patch_fn={:#x})",
                        targets.popout_switch_on_change - image.base,
                        targets.set_voice_processing_patch - image.base,
                    ));
                }
                Err(e) => lines.push(format!("AltKrispSwitch: hook failed: {e}")),
            }
        }
        Err(e) => lines.push(format!("AltKrispSwitch: {e}")),
    }

    match locate_mic_loopback_tester(image) {
        Ok(target) => {
            SET_MIC_TEST_FN.store(target, Ordering::Release);
            lines.push(format!(
                "MicLoopbackTester: bound noise_popout::set_mic_test at {:#x}",
                target - image.base
            ));
        }
        Err(e) => lines.push(format!("MicLoopbackTester: {e}")),
    }

    match locate_collapsible_ui(image) {
        Ok(targets) => {
            let h1 = unsafe {
                Hook::install(
                    targets.guild_bar,
                    eq_collapse_guild_bar_entry as *const () as usize,
                    &GUILD_BAR_TRAMP,
                )
            };
            let h2 = unsafe {
                Hook::install(
                    targets.channel_list,
                    eq_collapse_channel_list_entry as *const () as usize,
                    &CHANNEL_LIST_TRAMP,
                )
            };
            let h3 = unsafe {
                Hook::install(
                    targets.header_bar,
                    eq_collapse_header_bar_entry as *const () as usize,
                    &HEADER_BAR_TRAMP,
                )
            };
            let h4 = unsafe {
                Hook::install(
                    targets.user_area,
                    eq_collapse_user_area_entry as *const () as usize,
                    &USER_AREA_PANEL_TRAMP,
                )
            };
            match (h1, h2, h3, h4) {
                (Ok(h1), Ok(h2), Ok(h3), Ok(h4)) => {
                    std::mem::forget(h1);
                    std::mem::forget(h2);
                    std::mem::forget(h3);
                    std::mem::forget(h4);
                    lines.push(format!(
                        "CollapsibleUI: hooked guild={:#x}, channel={:#x}, header={:#x}, user_area={:#x} (+ member_list)",
                        targets.guild_bar - image.base,
                        targets.channel_list - image.base,
                        targets.header_bar - image.base,
                        targets.user_area - image.base,
                    ));
                }
                (r1, r2, r3, r4) => lines.push(format!(
                    "CollapsibleUI: hook failed (guild={:?}, ch={:?}, hdr={:?}, user={:?})",
                    r1.err(),
                    r2.err(),
                    r3.err(),
                    r4.err(),
                )),
            }
        }
        Err(e) => lines.push(format!("CollapsibleUI: {e}")),
    }

    match locate_font_loader(image) {
        Ok(target) => {
            sync_font_loader_state();
            settings_model::on_change(on_font_loader_setting_change);
            match unsafe {
                Hook::install(
                    target,
                    resolve_font_detour as *const () as usize,
                    &RESOLVE_FONT_TRAMP,
                )
            } {
                Ok(h) => {
                    std::mem::forget(h);
                    lines.push(format!(
                        "FontLoader: hooked TextSystem::resolve_font at {:#x}",
                        target - image.base
                    ));
                }
                Err(e) => lines.push(format!("FontLoader: hook failed: {e}")),
            }
        }
        Err(e) => lines.push(format!("FontLoader: {e}")),
    }

    match locate_native_audio(image) {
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
                lines.push(format!(
                    "NativeAudio: hooked load_bundled_sound at {:#x} and play_bundled_core at {:#x} (CustomSounds + NotificationVolume)",
                    targets.load_bundled_sound - image.base,
                    targets.play_bundled_core - image.base,
                ));
            }
            Err((idx, e)) => lines.push(format!("NativeAudio: hook {idx} failed: {e}")),
        },
        Err(e) => lines.push(format!("NativeAudio: {e}")),
    }

    lines
}

#[cfg(target_arch = "x86_64")]
pub fn install(image: &Image) -> Vec<String> {
    use crate::utils::arguments::{abi, forwards, Abi};

    let mut lines = Vec::new();

    match locate_disable_call_idle(image) {
        Ok(target) => match unsafe { Hook::install(target, call_idle_detour as *const () as usize, &CALL_IDLE_TRAMP) } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!("DisableCallIdle: hooked arm_idle_timer at {:#x}", target - image.base));
            }
            Err(e) => lines.push(format!("DisableCallIdle: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("DisableCallIdle: {e}")),
    }

    match locate_unlimited_accounts(image) {
        // SAFETY: `target` starts can_add_account and the detour forwards both arguments.
        Ok(target) => match unsafe {
            Hook::install(
                target,
                can_add_account_detour as *const () as usize,
                &UNLIMITED_ACC_TRAMP,
            )
        } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!(
                    "UnlimitedAccounts: hooked can_add_account at {:#x}",
                    target - image.base
                ));
            }
            Err(e) => lines.push(format!("UnlimitedAccounts: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("UnlimitedAccounts: {e}")),
    }

    match locate_bypass_pin_prompt_x86(image) {
        // SAFETY: `target` starts pin_message_shared::toggle and the detour forwards all 5 arguments.
        Ok(target) => match unsafe { Hook::install(target, pin_a_detour as *const () as usize, &PIN_A_TRAMP) } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!("BypassPinPrompt: hooked toggle at {:#x}", target - image.base));
            }
            Err(e) => lines.push(format!("BypassPinPrompt: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("BypassPinPrompt: {e}")),
    }

    match locate_limitless_screenshare(image) {
        Ok(target) => match unsafe {
            Hook::install(target, screenshare_quality_detour as *const () as usize, &SCREENSHARE_TRAMP)
        } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!(
                    "LimitlessScreenshare: hooked can_use_stream_quality at {:#x}",
                    target - image.base
                ));
            }
            Err(e) => lines.push(format!("LimitlessScreenshare: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("LimitlessScreenshare: {e}")),
    }

    lines.push("StreamingCodecDisabler: arm64 only, build_video_codec_offers is not found on x86".to_owned());

    match locate_no_rpc(image) {
        Ok(target) => match unsafe { Hook::install(target, no_rpc_poll_detour as *const () as usize, &NO_RPC_TRAMP) } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!("NoRPC: hooked RpcServerFuture::poll at {:#x}", target - image.base));
            }
            Err(e) => lines.push(format!("NoRPC: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("NoRPC: {e}")),
    }

    let volume = locate_volume_booster(image).and_then(|targets| {
        let cell = crate::utils::sys::alloc_data_near(targets.amp_to_perceptual_f32, 16);
        if cell == 0 {
            return Err("no memory near the volume loads".to_owned());
        }
        // SAFETY: a fresh allocation of at least 16 bytes.
        unsafe {
            (cell as *mut f32).write(200.0);
            (cell as *mut f32).add(1).write(200.0);
            (cell as *mut f64).add(1).write(200.0);
        }
        let mut patches = Vec::new();
        for (sites, f32_offset) in [(&targets.perceptual_sites, 0), (&targets.amplitude_sites, 4)] {
            for &site in sites {
                let code = image
                    .read(site, 15)
                    .ok_or_else(|| format!("load at {site:#x} unreadable"))?;
                let mut decoder = Decoder::with_ip(64, code, site as u64, DecoderOptions::NONE);
                let ins = decoder.decode();
                let slot = cell
                    + if ins.memory_size() == MemorySize::Float64 {
                        8
                    } else {
                        f32_offset
                    };
                let disp = i32::try_from(slot as i64 - (site + ins.len()) as i64)
                    .map_err(|_| format!("cell out of reach of {site:#x}"))?;
                patches.push((site + decoder.get_constant_offsets(&ins).displacement_offset(), disp));
            }
        }
        for (at, disp) in patches {
            // SAFETY: points a 200.0 load's rip displacement at our cell, which holds the same 200.0.
            if !unsafe { crate::utils::sys::write_code(at, &disp.to_le_bytes()) } {
                return Err(format!("write failed at {at:#x}"));
            }
        }
        VOL_CELL.store(cell, Ordering::Release);
        Ok(targets)
    });
    match volume {
        Ok(targets) => {
            apply_volume_clamps();
            settings_model::on_change(on_volume_setting_change);
            lines.push(format!(
                "VolumeBooster: redirected {} perceptual and {} amplitude clamps (amp_to_perceptual at {:#x})",
                targets.perceptual_sites.len(),
                targets.amplitude_sites.len(),
                targets.amp_to_perceptual_f32 - image.base,
            ));
        }
        Err(e) => lines.push(format!("VolumeBooster: {e}")),
    }

    match locate_block_krisp(image) {
        Ok(target) => match unsafe { Hook::install(target, krisp_init_detour as *const () as usize, &KRISP_INIT_TRAMP) } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!("BlockKrisp: hooked krispGlobalInit at {:#x}", target - image.base));
            }
            Err(e) => lines.push(format!("BlockKrisp: hook failed: {e}")),
        },
        #[cfg(windows)]
        Err(_) => lines.push(format!(
            "BlockKrisp: {}",
            crate::patches::krisp::watch_media_library(|base, size| {
                match locate_block_krisp(&Image::loaded(base, size)) {
                    // SAFETY: `target` starts krispGlobalInit, the detour forwards all three arguments.
                    Ok(target) => match unsafe {
                        Hook::install(target, krisp_init_detour as *const () as usize, &KRISP_INIT_TRAMP)
                    } {
                        Ok(h) => {
                            std::mem::forget(h);
                            format!("hooked krispGlobalInit at {:#x} in the media library", target - base)
                        }
                        Err(e) => format!("hook failed: {e}"),
                    },
                    Err(e) => format!("media library: {e}"),
                }
            })
        )),
        #[cfg(not(windows))]
        Err(e) => lines.push(format!("BlockKrisp: {e}")),
    }

    let zoom = locate_unlocked_avatar_zoom(image).and_then(|targets| {
        let cell = crate::utils::sys::alloc_data_near(targets.slider_max_site, 4);
        if cell == 0 {
            return Err("no memory near the zoom loads".to_owned());
        }
        // SAFETY: a fresh allocation of at least 4 bytes.
        unsafe { (cell as *mut f32).write(2.0) };
        for site in [targets.slider_max_site, targets.set_zoom_max_site] {
            // SAFETY: `site` is a `movss` load the locator decoded inside the image.
            let code = unsafe { std::slice::from_raw_parts(site as *const u8, 15) };
            let mut decoder = Decoder::with_ip(64, code, site as u64, DecoderOptions::NONE);
            let ins = decoder.decode();
            let at = site + decoder.get_constant_offsets(&ins).displacement_offset();
            let disp = i32::try_from(cell as i64 - (site + ins.len()) as i64)
                .map_err(|_| format!("cell out of reach of {site:#x}"))?;
            // SAFETY: points the load's rip displacement at our cell, which holds the original 2.0.
            if !unsafe { crate::utils::sys::write_code(at, &disp.to_le_bytes()) } {
                return Err(format!("write failed at {at:#x}"));
            }
        }
        ZOOM_CELL.store(cell, Ordering::Release);
        Ok(targets)
    });
    match zoom {
        Ok(targets) => {
            *ZOOM_CLAMP_SITES.lock().unwrap_or_else(|e| e.into_inner()) =
                vec![targets.slider_max_site, targets.set_zoom_max_site];
            apply_avatar_zoom();
            settings_model::on_change(on_avatar_zoom_setting_change);
            lines.push(format!(
                "UnlockedAvatarZoom: patched slider at {:#x} and set_zoom at {:#x}",
                targets.slider_max_site - image.base,
                targets.set_zoom_max_site - image.base,
            ));
        }
        Err(e) => lines.push(format!("UnlockedAvatarZoom: {e}")),
    }

    lines.push("NoMosaic: arm64 only, mosaicclip-message-notice is not in x86 builds".to_owned());

    match locate_never_pause_previews_x86(image) {
        // SAFETY: both targets start the functions that log their visibility strings, and each detour
        // forwards every argument its target reads.
        Ok((calls, policy)) => match unsafe {
            Hook::install_all(&[
                (
                    calls,
                    calls_visibility_update_detour as *const () as usize,
                    &CALLS_VIS_TRAMP,
                ),
                (
                    policy,
                    video_policy_set_app_visible_detour as *const () as usize,
                    &VIDEO_POLICY_VIS_TRAMP,
                ),
            ])
        } {
            Ok(()) => lines.push(format!(
                "NeverPausePreviews: hooked calls visibility at {:#x} and video policy at {:#x}",
                calls - image.base,
                policy - image.base
            )),
            Err((idx, e)) => lines.push(format!("NeverPausePreviews: hook {idx} failed: {e}")),
        },
        Err(e) => lines.push(format!("NeverPausePreviews: {e}")),
    }

    match locate_never_pause_previews(image) {
        // SAFETY: both targets take (self, visible) and the detours forward both.
        Ok(t) => match unsafe {
            Hook::install_all(&[
                (
                    t.set_app_visible,
                    app_visible_detour as *const () as usize,
                    &APP_VISIBLE_TRAMP,
                ),
                (
                    t.set_window_visible,
                    video_visible_detour as *const () as usize,
                    &VIDEO_VISIBLE_TRAMP,
                ),
            ])
        } {
            Ok(()) => lines.push(format!(
                "NeverPausePreviews: hooked set_app_visible at {:#x} and set_window_visible at {:#x}",
                t.set_app_visible - image.base,
                t.set_window_visible - image.base
            )),
            Err((idx, e)) => lines.push(format!("NeverPausePreviews: hook {idx} failed: {e}")),
        },
        Err(e) => lines.push(format!("NeverPausePreviews: {e}")),
    }

    lines.push("BetterUploadButton: arm64 only, on_attach_click is not found on x86".to_owned());

    match locate_typing_pulse_config(image) {
        Ok(config) => match image
            .read(config, 32)
            .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
        {
            Some(original) => {
                *TYPING_PULSE_CONFIG.lock().unwrap_or_else(|e| e.into_inner()) = Some((config, original));
                apply_typing_pulse_config();
                settings_model::on_change(on_typing_setting_change);
                lines.push(format!(
                    "NoTypingAnimation: patched pulse config at {:#x}",
                    config - image.base
                ));
            }
            None => lines.push(format!(
                "NoTypingAnimation: pulse config at {:#x} unreadable",
                config - image.base
            )),
        },
        Err(e) => lines.push(format!("NoTypingAnimation: {e}")),
    }

    match locate_gif_paste(image) {
        Ok(target) => match unsafe { Hook::install(target, gif_paste_detour as *const () as usize, &GIF_PASTE_TRAMP) } {
            Ok(h) => {
                std::mem::forget(h);
                lines.push(format!("GifPaste: hooked on_gif_picked at {:#x}", target - image.base));
            }
            Err(e) => lines.push(format!("GifPaste: hook failed: {e}")),
        },
        Err(e) => lines.push(format!("GifPaste: {e}")),
    }

    match locate_better_folders(image) {
        Ok(t) => match forwards(image, t.toggle_guild_folder, 3)
            .and(forwards(image, t.set_guild_folder_expanded, 3))
            .and(forwards(image, t.collapse_all_guild_folders, 1))
        {
            Ok(()) => {
                COLLAPSE_ALL_FOLDERS_FN.store(t.collapse_all_guild_folders, Ordering::Release);
                // SAFETY: found from the folder click logger, the detours forward all three arguments.
                match unsafe {
                    Hook::install_all(&[
                        (
                            t.toggle_guild_folder,
                            toggle_guild_folder_detour as *const () as usize,
                            &TOGGLE_FOLDER_TRAMP,
                        ),
                        (
                            t.set_guild_folder_expanded,
                            set_guild_folder_expanded_detour as *const () as usize,
                            &SET_FOLDER_EXP_TRAMP,
                        ),
                    ])
                } {
                    Ok(()) => lines.push(format!(
                        "BetterFolders: hooked toggle at {:#x}, set_expanded at {:#x} (collapse_all={:#x})",
                        t.toggle_guild_folder - image.base,
                        t.set_guild_folder_expanded - image.base,
                        t.collapse_all_guild_folders - image.base,
                    )),
                    Err((idx, e)) => lines.push(format!("BetterFolders: hook {idx} failed: {e}")),
                }
            }
            Err(refusal) => lines.push(refusal.describe("BetterFolders: hook target")),
        },
        Err(e) => lines.push(format!("BetterFolders: {e}")),
    }

    lines.push("MiddleClickTweaks: macOS only, it needs the AppKit middle-click time".to_owned());
    lines.push("BlurNSFW: arm64 only, x86 builds inline the SPOILER_ check it is found by".to_owned());

    match locate_better_gif_picker(image) {
        Ok(t) => match forwards(image, t.gif_picker_new_start, 5).and(forwards(image, t.load_favorites, 4)) {
            Ok(()) => {
                GIF_PICKER_NEW_START.store(t.gif_picker_new_start, Ordering::Release);
                GIF_PICKER_NEW_END.store(t.gif_picker_new_end, Ordering::Release);
                GIF_PICKER_MODE_OFF.store(t.mode_off, Ordering::Release);
                // SAFETY: both were found from their spawned closures, the detours forward every argument.
                match unsafe {
                    Hook::install_all(&[
                        (
                            t.gif_picker_new_start,
                            gif_picker_new_detour as *const () as usize,
                            &GIF_PICKER_NEW_TRAMP,
                        ),
                        (
                            t.load_favorites,
                            gif_load_favs_detour as *const () as usize,
                            &GIF_LOAD_FAVS_TRAMP,
                        ),
                    ])
                } {
                    Ok(()) => lines.push(format!(
                        "BetterGifPicker: hooked load_favorites at {:#x} and new at {:#x} (mode=+{:#x})",
                        t.load_favorites - image.base,
                        t.gif_picker_new_start - image.base,
                        t.mode_off,
                    )),
                    Err((idx, e)) => lines.push(format!("BetterGifPicker: hook {idx} failed: {e}")),
                }
            }
            Err(refusal) => lines.push(refusal.describe("BetterGifPicker: hook target")),
        },
        Err(e) => lines.push(format!("BetterGifPicker: {e}")),
    }

    match locate_cleaner_channel_groups(image) {
        Ok(target) => {
            *CLEANER_GROUPS_SITE.lock().unwrap_or_else(|e| e.into_inner()) =
                Some((target.site, target.orig_word, target.enabled_word));
            apply_cleaner_channel_groups();
            settings_model::on_change(on_cleaner_groups_setting_change);
            lines.push(format!(
                "CleanerChannelGroups: patched collapsed-category unread guard at {:#x}",
                target.site - image.base
            ));
        }
        Err(e) => lines.push(format!("CleanerChannelGroups: {e}")),
    }

    match locate_plain_folder_icon(image) {
        Ok(target) => {
            *PLAIN_FOLDER_SITE.lock().unwrap_or_else(|e| e.into_inner()) =
                Some((target.site, target.orig_word, target.enabled_word));
            apply_plain_folder_icon();
            settings_model::on_change(on_plain_folder_setting_change);
            lines.push(format!(
                "PlainFolderIcon: patched rail-folder branch at {:#x}",
                target.site - image.base
            ));
        }
        Err(e) => lines.push(format!("PlainFolderIcon: {e}")),
    }

    match locate_color_sighted(image) {
        Ok(target) => match forwards(image, target, 5) {
            Ok(()) => {
                // SAFETY: found from the status-morph avatar and its Location, the detour forwards all five arguments.
                match unsafe { Hook::install(target, color_sighted_detour as *const () as usize, &COLOR_SIGHTED_TRAMP) }
                {
                    Ok(h) => {
                        std::mem::forget(h);
                        lines.push(format!(
                            "ColorSighted: hooked status_morph_geometry at {:#x}",
                            target - image.base
                        ));
                    }
                    Err(e) => lines.push(format!("ColorSighted: hook failed: {e}")),
                }
            }
            Err(refusal) => lines.push(refusal.describe("ColorSighted: hook target")),
        },
        Err(e) => lines.push(format!("ColorSighted: {e}")),
    }

    match locate_no_role_headers(image) {
        Ok(t) => match forwards(image, t.height_fn, 0).and(forwards(image, t.row_render_fn, 7)) {
            Ok(()) => {
                // SAFETY: the row renderer writes to its first argument, the detours forward every argument.
                match unsafe {
                    Hook::install_all(&[
                        (
                            t.height_fn,
                            role_header_height_detour as *const () as usize,
                            &ROLE_HEADER_HEIGHT_TRAMP,
                        ),
                        (
                            t.row_render_fn,
                            role_header_row_detour as *const () as usize,
                            &ROLE_HEADER_ROW_TRAMP,
                        ),
                    ])
                } {
                    Ok(()) => lines.push(format!(
                        "NoRoleHeaders: hooked header_height at {:#x} and row_render at {:#x}",
                        t.height_fn - image.base,
                        t.row_render_fn - image.base,
                    )),
                    Err((idx, e)) => lines.push(format!("NoRoleHeaders: hook {idx} failed: {e}")),
                }
            }
            Err(refusal) => lines.push(refusal.describe("NoRoleHeaders: hook target")),
        },
        Err(e) => lines.push(format!("NoRoleHeaders: {e}")),
    }

    match locate_alt_krisp_switch(image) {
        Ok(targets) => {
            VOICE_PROC_PATCH_FN.store(targets.set_voice_processing_patch, Ordering::Release);
            // SAFETY: the handler takes (checked, app) and the detour forwards both.
            match unsafe {
                Hook::install(
                    targets.popout_switch_on_change,
                    alt_krisp_switch_detour as *const () as usize,
                    &ALT_KRISP_TRAMP,
                )
            } {
                Ok(h) => {
                    std::mem::forget(h);
                    lines.push(format!(
                        "AltKrispSwitch: hooked popout switch at {:#x} (patch_fn={:#x})",
                        targets.popout_switch_on_change - image.base,
                        targets.set_voice_processing_patch - image.base,
                    ));
                }
                Err(e) => lines.push(format!("AltKrispSwitch: hook failed: {e}")),
            }
        }
        Err(e) => lines.push(format!("AltKrispSwitch: {e}")),
    }

    match locate_mic_loopback_tester(image).and_then(|target| {
        forwards(image, target, 2)
            .map(|()| target)
            .map_err(|refusal| refusal.describe("set_mic_test"))
    }) {
        Ok(target) => {
            SET_MIC_TEST_FN.store(target, Ordering::Release);
            lines.push(format!(
                "MicLoopbackTester: bound noise_popout::set_mic_test at {:#x}",
                target - image.base
            ));
        }
        Err(e) => lines.push(format!("MicLoopbackTester: {e}")),
    }

    match locate_collapsible_ui(image) {
        Ok(t) => {
            let panels: [(&str, usize, usize, usize, &AtomicUsize); 3] = [
                (
                    "guild",
                    t.guild_bar,
                    4,
                    collapse_guild_bar_detour as *const () as usize,
                    &GUILD_BAR_TRAMP,
                ),
                (
                    "channel",
                    t.channel_list,
                    4,
                    collapse_channel_list_detour as *const () as usize,
                    &CHANNEL_LIST_TRAMP,
                ),
                (
                    "header",
                    t.header_bar,
                    6,
                    collapse_header_bar_detour as *const () as usize,
                    &HEADER_BAR_TRAMP,
                ),
            ];
            for (name, target, count, detour, slot) in panels {
                if let Err(refusal) = forwards(image, target, count) {
                    lines.push(refusal.describe(&format!("CollapsibleUI: {name}")));
                    continue;
                }
                // SAFETY: each panel renders into its first argument, the detour forwards every argument.
                match unsafe { Hook::install(target, detour, slot) } {
                    Ok(h) => {
                        std::mem::forget(h);
                        lines.push(format!("CollapsibleUI: hooked {name} at {:#x}", target - image.base));
                    }
                    Err(e) => lines.push(format!("CollapsibleUI: {name} hook failed: {e}")),
                }
            }
            lines.push(format!(
                "CollapsibleUI: user area at {:#x} is hidden by the user_area host hook, builds without user-panels-host keep it",
                t.user_area - image.base
            ));
        }
        Err(e) => lines.push(format!("CollapsibleUI: {e}")),
    }

    match locate_font_loader(image) {
        Ok(target) => match forwards(image, target, 2) {
            Ok(()) => {
                let registration = locate_font_registration(image).map(|found| {
                    FONT_ADD_FONTS.store(found.add_fonts, Ordering::Release);
                    FONT_ALLOC.store(found.alloc, Ordering::Release);
                    format!(
                        "downloaded fonts go through TextSystem::add_fonts at {:#x}",
                        found.add_fonts - image.base
                    )
                });
                sync_font_loader_state();
                settings_model::on_change(on_font_loader_setting_change);
                // SAFETY: resolve_font takes (&TextSystem, &Font), the detour forwards both.
                match unsafe { Hook::install(target, resolve_font_detour as *const () as usize, &RESOLVE_FONT_TRAMP) } {
                    Ok(h) => {
                        std::mem::forget(h);
                        lines.push(format!(
                            "FontLoader: hooked TextSystem::resolve_font at {:#x}, {}",
                            target - image.base,
                            registration.unwrap_or_else(|e| format!("only installed fonts work: {e}"))
                        ));
                    }
                    Err(e) => lines.push(format!("FontLoader: hook failed: {e}")),
                }
            }
            Err(refusal) => lines.push(refusal.describe("FontLoader: hook target")),
        },
        Err(e) => lines.push(format!("FontLoader: {e}")),
    }

    // The volume takes a slot of its own only on Windows.
    let play_slots = if abi(image) == Ok(Abi::Win64) { 8 } else { 7 };
    match locate_native_audio(image) {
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
                Ok(()) => lines.push(format!(
                    "NativeAudio: hooked load_bundled_sound at {:#x} and play_bundled_core at {:#x}",
                    t.load_bundled_sound - image.base,
                    t.play_bundled_core - image.base,
                )),
                Err((idx, e)) => lines.push(format!("NativeAudio: hook {idx} failed: {e}")),
            },
            Err(refusal) => lines.push(refusal.describe("NativeAudio: hook target")),
        },
        Err(e) => lines.push(format!("NativeAudio: {e}")),
    }

    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_the_x86_native_plugin_sites() {
        use crate::utils::arguments::{abi, forwards, Abi};
        use crate::utils::pins::{Address, Count, Offset, Pins};
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let at = |address: usize| Address(address - image.base);
            let mut pins = Pins::open(&image, "native_plugins");
            if image.arm64 {
                pins.pin(
                    "disable_call_idle.arm_idle_timer",
                    locate_disable_call_idle(&image).ok().map(at),
                );
                pins.pin(
                    "unlimited_accounts.can_add_account",
                    locate_unlimited_accounts(&image).ok().map(at),
                );
                let pin = locate_bypass_pin_prompt(&image).ok();
                pins.pin("bypass_pin_prompt.dispatcher_a", pin.map(|(a, _)| at(a)));
                pins.pin("bypass_pin_prompt.dispatcher_b", pin.map(|(_, b)| at(b)));
                pins.pin(
                    "limitless_screenshare.can_use_stream_quality",
                    locate_limitless_screenshare(&image).ok().map(at),
                );
                pins.pin(
                    "streaming_codec_disabler.build_video_codec_offers",
                    locate_streaming_codec_disabler(&image).ok().map(at),
                );
                pins.pin("no_rpc.poll", locate_no_rpc(&image).ok().map(at));
                pins.pin(
                    "volume_booster.amp_to_perceptual",
                    locate_volume_booster(&image).ok().map(|t| at(t.amp_to_perceptual_f32)),
                );
                pins.pin("block_krisp.krisp_global_init", locate_block_krisp(&image).ok().map(at));
                let zoom = locate_unlocked_avatar_zoom(&image).ok();
                pins.pin(
                    "unlocked_avatar_zoom.slider_max",
                    zoom.clone().map(|t| at(t.slider_max_site)),
                );
                pins.pin(
                    "unlocked_avatar_zoom.set_zoom_max",
                    zoom.map(|t| at(t.set_zoom_max_site)),
                );
                pins.pin(
                    "no_mosaic.layout_mosaic",
                    locate_no_mosaic(&image).ok().map(|t| at(t.layout_mosaic)),
                );
                let previews = locate_never_pause_previews(&image).ok();
                pins.pin(
                    "never_pause_previews.set_app_visible",
                    previews.map(|t| at(t.set_app_visible)),
                );
                pins.pin(
                    "never_pause_previews.set_window_visible",
                    previews.map(|t| at(t.set_window_visible)),
                );
                pins.pin(
                    "better_upload_button.on_attach_click",
                    locate_better_upload_button(&image).ok().map(at),
                );
                let typing = locate_no_typing_animation(&image).ok();
                pins.pin(
                    "no_typing_animation.typing_dots_render",
                    typing.map(|t| at(t.typing_dots_render)),
                );
                pins.pin(
                    "no_typing_animation.run_pulse_animation",
                    typing.map(|t| at(t.run_pulse_animation)),
                );
                pins.pin("gif_paste.on_gif_picked", locate_gif_paste(&image).ok().map(at));
                continue;
            }
            pins.pin(
                "disable_call_idle.arm_idle_timer",
                locate_disable_call_idle(&image).ok().map(at),
            );
            pins.pin(
                "unlimited_accounts.can_add_account",
                locate_unlimited_accounts(&image).ok().map(at),
            );
            pins.pin(
                "bypass_pin_prompt.toggle",
                locate_bypass_pin_prompt_x86(&image).ok().map(at),
            );
            pins.pin(
                "limitless_screenshare.can_use_stream_quality",
                locate_limitless_screenshare(&image).ok().map(at),
            );
            pins.pin("no_rpc.poll", locate_no_rpc(&image).ok().map(at));
            let volume = locate_volume_booster(&image).ok();
            pins.pin(
                "volume_booster.amp_to_perceptual",
                volume.as_ref().map(|t| at(t.amp_to_perceptual_f32)),
            );
            pins.pin(
                "volume_booster.perceptual_sites",
                volume.as_ref().map(|t| Count(t.perceptual_sites.len())),
            );
            pins.pin(
                "volume_booster.amplitude_sites",
                volume.map(|t| Count(t.amplitude_sites.len())),
            );
            pins.pin("block_krisp.krisp_global_init", locate_block_krisp(&image).ok().map(at));
            let zoom = locate_unlocked_avatar_zoom(&image).ok();
            pins.pin(
                "unlocked_avatar_zoom.slider_max",
                zoom.clone().map(|t| at(t.slider_max_site)),
            );
            pins.pin(
                "unlocked_avatar_zoom.set_zoom_max",
                zoom.map(|t| at(t.set_zoom_max_site)),
            );
            let previews = locate_never_pause_previews_x86(&image).ok();
            pins.pin(
                "never_pause_previews.calls_visibility_update",
                previews.map(|(calls, _)| at(calls)),
            );
            pins.pin(
                "never_pause_previews.video_policy_set_app_visible",
                previews.map(|(_, policy)| at(policy)),
            );
            let previews = locate_never_pause_previews(&image).ok();
            pins.pin(
                "never_pause_previews.set_app_visible",
                previews.map(|t| at(t.set_app_visible)),
            );
            pins.pin(
                "never_pause_previews.set_window_visible",
                previews.map(|t| at(t.set_window_visible)),
            );
            pins.pin(
                "no_typing_animation.pulse_config",
                locate_typing_pulse_config(&image).ok().map(at),
            );
            pins.pin("gif_paste.on_gif_picked", locate_gif_paste(&image).ok().map(at));
            let folders = locate_better_folders(&image).ok();
            pins.pin("better_folders.toggle", folders.map(|t| at(t.toggle_guild_folder)));
            pins.pin(
                "better_folders.set_expanded",
                folders.map(|t| at(t.set_guild_folder_expanded)),
            );
            pins.pin(
                "better_folders.collapse_all",
                folders.map(|t| at(t.collapse_all_guild_folders)),
            );
            let gif = locate_better_gif_picker(&image).ok();
            pins.pin("better_gif_picker.load_favorites", gif.map(|t| at(t.load_favorites)));
            pins.pin("better_gif_picker.new", gif.map(|t| at(t.gif_picker_new_start)));
            pins.pin("better_gif_picker.mode_offset", gif.map(|t| Offset(t.mode_off)));
            pins.pin(
                "cleaner_channel_groups.unread_guard",
                locate_cleaner_channel_groups(&image).ok().map(|t| at(t.site)),
            );
            let plain = locate_plain_folder_icon(&image).ok();
            pins.pin("plain_folder_icon.branch", plain.map(|t| at(t.site)));
            pins.pin(
                "color_sighted.status_morph_geometry",
                locate_color_sighted(&image).ok().map(at),
            );
            let roles = locate_no_role_headers(&image).ok();
            pins.pin("no_role_headers.header_height", roles.map(|t| at(t.height_fn)));
            pins.pin("no_role_headers.row_render", roles.map(|t| at(t.row_render_fn)));
            let krisp = locate_alt_krisp_switch(&image).ok();
            pins.pin(
                "alt_krisp_switch.popout_switch_on_change",
                krisp.map(|t| at(t.popout_switch_on_change)),
            );
            pins.pin(
                "alt_krisp_switch.set_voice_processing_patch",
                krisp.map(|t| at(t.set_voice_processing_patch)),
            );
            pins.pin(
                "mic_loopback_tester.set_mic_test",
                locate_mic_loopback_tester(&image).ok().map(at),
            );
            let collapse = locate_collapsible_ui(&image).ok();
            pins.pin("collapsible_ui.guild_bar", collapse.map(|t| at(t.guild_bar)));
            pins.pin("collapsible_ui.channel_list", collapse.map(|t| at(t.channel_list)));
            pins.pin("collapsible_ui.header_bar", collapse.map(|t| at(t.header_bar)));
            pins.pin("collapsible_ui.user_area", collapse.map(|t| at(t.user_area)));
            pins.pin("font_loader.resolve_font", locate_font_loader(&image).ok().map(at));
            let fonts = (!image.arm64).then(|| locate_font_registration(&image).ok()).flatten();
            pins.pin("font_loader.add_fonts", fonts.map(|t| at(t.add_fonts)));
            pins.pin("font_loader.alloc", fonts.map(|t| at(t.alloc)));
            let play_slots = if abi(&image) == Ok(Abi::Win64) { 8 } else { 7 };
            let audio = locate_native_audio(&image).ok().filter(|t| {
                forwards(&image, t.load_bundled_sound, 3)
                    .and(forwards(&image, t.play_bundled_core, play_slots))
                    .is_ok()
            });
            pins.pin(
                "native_audio.load_bundled_sound",
                audio.map(|t| at(t.load_bundled_sound)),
            );
            pins.pin("native_audio.play_bundled_core", audio.map(|t| at(t.play_bundled_core)));
        }
    }

    #[test]
    fn locates_all_arm64_native_plugin_hooks() {
        let Some((_mem, image)) = crate::utils::image::testing::load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let folders = locate_better_folders(&image).expect("BetterFolders");
        let mid_click = locate_middle_click_tweaks(&image).expect("MiddleClickTweaks");
        let blur_nsfw = locate_blur_nsfw(&image).expect("BlurNSFW");
        let gif_picker = locate_better_gif_picker(&image).expect("BetterGifPicker");
        let cleaner = locate_cleaner_channel_groups(&image).expect("CleanerChannelGroups");
        let plain_folder = locate_plain_folder_icon(&image).expect("PlainFolderIcon");
        let color_sighted = locate_color_sighted(&image).expect("ColorSighted");
        let no_roles = locate_no_role_headers(&image).expect("NoRoleHeaders");
        let alt_krisp = locate_alt_krisp_switch(&image).expect("AltKrispSwitch");
        let mic_test = locate_mic_loopback_tester(&image).expect("MicLoopbackTester");
        let collapse = locate_collapsible_ui(&image).expect("CollapsibleUI");
        let font_loader = locate_font_loader(&image).expect("FontLoader");
        let native_audio = locate_native_audio(&image).expect("NativeAudio");

        assert!(folders.toggle_guild_folder > image.base);
        assert!(folders.collapse_all_guild_folders > image.base);
        assert!(folders.set_guild_folder_expanded > image.base);
        assert!(mid_click.mac_open_url > image.base && mid_click.platform_open_url > image.base);
        assert_ne!(mid_click.mac_open_url, mid_click.platform_open_url);
        assert!(blur_nsfw > image.base);
        assert!(gif_picker.load_favorites > image.base);
        assert!(gif_picker.gif_picker_new_end > gif_picker.gif_picker_new_start);
        assert!((0x100..=0x800).contains(&gif_picker.mode_off));
        assert!(cleaner.site > image.base && cleaner.orig_word != cleaner.enabled_word);
        assert!(plain_folder.site > image.base && plain_folder.orig_word != plain_folder.enabled_word);
        assert!(color_sighted > image.base);
        assert!(no_roles.height_fn > image.base && no_roles.row_render_fn > image.base);
        assert!(alt_krisp.popout_switch_on_change > image.base);
        assert!(alt_krisp.set_voice_processing_patch > image.base);
        assert!(mic_test > image.base);
        assert!(collapse.guild_bar > image.base);
        assert!(collapse.channel_list > image.base);
        assert!(collapse.header_bar > image.base);
        assert!(collapse.user_area > image.base);
        assert!(font_loader > image.base);
        assert!(native_audio.play_bundled_core > image.base);
        assert!(native_audio.load_bundled_sound > image.base);
        assert_ne!(native_audio.play_bundled_core, native_audio.load_bundled_sound);
    }

    #[test]
    fn encodes_volume_booster_amplitude_clamps() {
        assert_eq!(volume_boost_amplitude_hi16(false, 200.0), 0x4348);
        assert_eq!(volume_boost_amplitude_hi16(false, 1000.0), 0x4348);
        assert_eq!(volume_boost_amplitude_hi16(true, 200.0), 0x4348);
        let amp_400 = f32::from_bits(volume_boost_amplitude_hi16(true, 400.0) << 16);
        assert!((794.0..=800.0).contains(&amp_400), "400% -> {amp_400}");
        let amp_1000 = f32::from_bits(volume_boost_amplitude_hi16(true, 1000.0) << 16);
        assert!((50_118.0..=50_500.0).contains(&amp_1000), "1000% -> {amp_1000}");
    }

    #[test]
    fn encodes_fmov_s1_zoom_multipliers() {
        assert_eq!(encode_fmov_s1_zoom(2), FMOV_S1_2_0);
        assert_eq!(encode_fmov_s1_zoom(3), 0x1e21_1001);
        assert_eq!(encode_fmov_s1_zoom(4), 0x1e22_1001);
        assert_eq!(encode_fmov_s1_zoom(8), 0x1e24_1001);
        assert_eq!(encode_fmov_s1_zoom(16), 0x1e26_1001);
        assert_eq!(encode_fmov_s1_zoom(99), 0x1e26_1001);
    }
}
