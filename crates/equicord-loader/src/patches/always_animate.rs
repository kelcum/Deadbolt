use std::cell::Cell;
use std::collections::BTreeSet;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde_json::Value as Json;

use super::locate::{functions_referencing, x86_entry};
use crate::api::{SharedString, settings_model};
use crate::plugins::natives;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::hook::{Hook, replace_direct_call};
use crate::utils::image::{Callees, Image, Slots, Survivors, choose};
use crate::utils::ops::{Op, Operand, Target};

const STATIC: usize = 0;
const ANIMATED: usize = 1;

static ASSET: AtomicUsize = AtomicUsize::new(0);
static DECORATION: AtomicUsize = AtomicUsize::new(0);
static NAMEPLATE: AtomicUsize = AtomicUsize::new(0);
static SHOP_ASSET: AtomicUsize = AtomicUsize::new(0);
static STATUS_EMOJI: AtomicUsize = AtomicUsize::new(0);
static NAME: AtomicUsize = AtomicUsize::new(0);
#[cfg(all(windows, target_arch = "x86_64"))]
static GRADIENT_TICK: AtomicUsize = AtomicUsize::new(0);
#[cfg(all(windows, target_arch = "x86_64"))]
static GRADIENT_LOOP: AtomicUsize = AtomicUsize::new(0);
static GRADIENT_OFFSET: AtomicUsize = AtomicUsize::new(0);
static MEDIA: AtomicUsize = AtomicUsize::new(0);
static PLAY_OFFSET: AtomicUsize = AtomicUsize::new(0);
static UNFOCUSED_OFFSET: AtomicUsize = AtomicUsize::new(0);
static HOVER_PLAYS: AtomicUsize = AtomicUsize::new(0);
static HOVER_POLICY_OFFSET: AtomicUsize = AtomicUsize::new(0);

static REDUCED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static NAMEPLATE_MOTION: Cell<Option<bool>> = const { Cell::new(None) };
}

#[repr(C)]
struct Words<const N: usize>([usize; N]);

#[repr(C)]
#[derive(Clone, Copy)]
struct AssetOptions {
    size: [u32; 2],
    animated: u8,
    gif: u8,
}

type Asset = extern "C-unwind" fn(usize, *const [&str; 2], usize, usize, *const AssetOptions, usize, usize) -> Words<3>;
type SplitAsset =
    extern "C-unwind" fn(usize, *const u8, usize, usize, usize, *const AssetOptions, usize, usize) -> Words<3>;
type Decoration = extern "C-unwind" fn(usize, usize, *const AssetOptions) -> Words<3>;
type Nameplate = extern "C-unwind" fn(usize, usize) -> Words<9>;
type ShopAsset = extern "C-unwind" fn(usize, usize, usize, usize, usize) -> Words<3>;
type StatusEmoji = extern "C-unwind" fn(usize, usize, usize, usize) -> bool;
type Media = extern "C-unwind" fn(*mut u8, *const u8, usize, usize) -> Words<7>;
type HoverPlays = extern "C-unwind" fn(usize, *const u8, usize, usize, usize) -> bool;

fn enabled(setting: &str) -> bool {
    settings_model::with_read(|values| {
        values.get("plugins.AlwaysAnimate.enabled").and_then(Json::as_bool) == Some(true)
            && values.get(setting).and_then(Json::as_bool).unwrap_or(true)
    })
}

fn forced(setting: &str) -> Option<bool> {
    if REDUCED.load(Ordering::Relaxed) {
        Some(false)
    } else {
        enabled(setting).then_some(true)
    }
}

fn shop_kind(kind: usize, motion: Option<bool>) -> usize {
    match (kind as u8, motion) {
        (0, Some(true)) => ANIMATED,
        (1, Some(false)) => STATIC,
        _ => kind,
    }
}

fn asset_setting(path: &str) -> &'static str {
    if path.starts_with("guilds/") && path.ends_with("/banners") && !path.contains("/users/") {
        "plugins.AlwaysAnimate.serverBanners"
    } else {
        "plugins.AlwaysAnimate.icons"
    }
}

fn media_settings(url: &str) -> &'static [&'static str] {
    if !url.contains("animated=true") && !url.ends_with("/animated") {
        &[]
    } else if url.contains("/collectibles-shop/") {
        &["plugins.AlwaysAnimate.nameplates", "plugins.AlwaysAnimate.icons"]
    } else if url.contains("/banners/") {
        &["plugins.AlwaysAnimate.serverBanners", "plugins.AlwaysAnimate.icons"]
    } else if ["/icons/", "/avatars/", "/avatar-decoration-presets/"]
        .iter()
        .any(|kind| url.contains(kind))
    {
        &["plugins.AlwaysAnimate.icons"]
    } else {
        &[]
    }
}

/// # Safety
/// `url` is a live GPUI string.
unsafe fn settings_at(url: *const u8) -> &'static [&'static str] {
    // SAFETY: the caller's.
    unsafe { SharedString::bytes_at(url, 4096) }
        .ok()
        .and_then(|url| std::str::from_utf8(url).ok())
        .map_or(&[], media_settings)
}

extern "C-unwind" fn asset_detour(
    cdn: usize,
    paths: *const [&str; 2],
    hash: usize,
    len: usize,
    options: *const AssetOptions,
    quality: usize,
    webp: usize,
) -> Words<3> {
    // SAFETY: set before the entry is patched.
    let original: Asset = unsafe { std::mem::transmute(ASSET.load(Ordering::Acquire)) };
    // SAFETY: Phoenix lends both for the call.
    let ([_, path], mut options) = unsafe { (*paths, *options) };
    if let Some(animated) = forced(asset_setting(path)) {
        options.animated = animated.into();
    }
    original(cdn, paths, hash, len, &options, quality, webp)
}

#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn split_asset_detour(
    cdn: usize,
    path: *const u8,
    path_len: usize,
    hash: usize,
    len: usize,
    options: *const AssetOptions,
    quality: usize,
    webp: usize,
) -> Words<3> {
    let original: SplitAsset = unsafe { std::mem::transmute(ASSET.load(Ordering::Acquire)) };
    let (name, mut options) = unsafe {
        (
            std::str::from_utf8_unchecked(std::slice::from_raw_parts(path, path_len)),
            *options,
        )
    };
    if let Some(animated) = forced(asset_setting(name)) {
        options.animated = animated.into();
    }
    original(cdn, path, path_len, hash, len, &options, quality, webp)
}

extern "C-unwind" fn decoration_detour(cdn: usize, decoration: usize, options: *const AssetOptions) -> Words<3> {
    // SAFETY: set before the entry is patched.
    let original: Decoration = unsafe { std::mem::transmute(DECORATION.load(Ordering::Acquire)) };
    // SAFETY: Phoenix lends the options for the call.
    let mut options = unsafe { *options };
    if let Some(animated) = forced("plugins.AlwaysAnimate.icons") {
        options.animated = animated.into();
    }
    original(cdn, decoration, &options)
}

extern "C-unwind" fn nameplate_detour(cdn: usize, nameplate: usize) -> Words<9> {
    // SAFETY: set before the entry is patched.
    let original: Nameplate = unsafe { std::mem::transmute(NAMEPLATE.load(Ordering::Acquire)) };
    NAMEPLATE_MOTION.set(forced("plugins.AlwaysAnimate.nameplates"));
    let urls = original(cdn, nameplate);
    NAMEPLATE_MOTION.set(None);
    urls
}

extern "C-unwind" fn shop_asset_detour(cdn: usize, sku: usize, kind: usize, suffix: usize, len: usize) -> Words<3> {
    // SAFETY: set before the entry is patched.
    let original: ShopAsset = unsafe { std::mem::transmute(SHOP_ASSET.load(Ordering::Acquire)) };
    original(cdn, sku, shop_kind(kind, NAMEPLATE_MOTION.get()), suffix, len)
}

extern "C-unwind" fn status_emoji_detour(app: usize, hovered: usize, focused: usize, cx: usize) -> bool {
    // SAFETY: set before the entry is patched.
    let original: StatusEmoji = unsafe { std::mem::transmute(STATUS_EMOJI.load(Ordering::Acquire)) };
    forced("plugins.AlwaysAnimate.statusEmojis").unwrap_or_else(|| original(app, hovered, focused, cx))
}

extern "C-unwind" fn media_detour(media: *mut u8, url: *const u8, window: usize, cx: usize) -> Words<7> {
    // SAFETY: set before the entry is patched.
    let original: Media = unsafe { std::mem::transmute(MEDIA.load(Ordering::Acquire)) };
    // SAFETY: Phoenix lends both for the call, and the locator reads the flags' places out of it.
    unsafe {
        let motion = settings_at(url).iter().find_map(|setting| forced(setting));
        if motion == Some(false) {
            media.add(PLAY_OFFSET.load(Ordering::Relaxed)).write(0);
        } else if motion == Some(true) {
            media.add(PLAY_OFFSET.load(Ordering::Relaxed)).write(1);
            let unfocused = media.add(UNFOCUSED_OFFSET.load(Ordering::Relaxed));
            unfocused.write(unfocused.read().max(1));
        }
    }
    original(media, url, window, cx)
}

extern "C-unwind" fn hover_plays(state: usize, policy: *const u8, hovered: usize, window: usize, cx: usize) -> bool {
    // SAFETY: set before the call is patched.
    let original: HoverPlays = unsafe { std::mem::transmute(HOVER_PLAYS.load(Ordering::Acquire)) };
    // SAFETY: the image that plays on hover starts with its animated address and holds the policy.
    let settings = unsafe { settings_at(policy.sub(HOVER_POLICY_OFFSET.load(Ordering::Relaxed))) };
    settings
        .first()
        .and_then(|setting| forced(setting))
        .unwrap_or_else(|| original(state, policy, hovered, window, cx))
}

/// # Safety
/// `name` is the display name Phoenix is about to render, and it owns it.
unsafe fn animate_gradient(name: *mut u8) {
    if let Some(animated) = forced("plugins.AlwaysAnimate.roleGradients") {
        // SAFETY: the locator reads the flag's place out of the render.
        unsafe { name.add(GRADIENT_OFFSET.load(Ordering::Relaxed)).write(animated.into()) };
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
extern "C-unwind" fn gradient_tick(id: usize, secs: u64, nanos: u32, window: usize, cx: usize) {
    let original: extern "C-unwind" fn(usize, u64, u32, usize, usize) =
        unsafe { std::mem::transmute(GRADIENT_TICK.load(Ordering::Acquire)) };
    if forced("plugins.AlwaysAnimate.roleGradients") == Some(true) {
        let wait = crate::components::gpui::image_frames::name_beat();
        return original(id, wait.as_secs(), wait.subsec_nanos(), window, cx);
    }
    original(id, secs, nanos, window, cx);
}

#[cfg(all(windows, target_arch = "x86_64"))]
const SIXTIETH: u32 = 1_000_000_000 / 60 + 1;
#[cfg(all(windows, target_arch = "x86_64"))]
const EVERY: usize = 0x20;

#[cfg(all(windows, target_arch = "x86_64"))]
extern "C" fn slow_loop(motion: *mut u8) {
    if forced("plugins.AlwaysAnimate.roleGradients") == Some(true) {
        let wait = crate::components::gpui::image_frames::name_beat();
        // SAFETY: the name render built these settings on its own stack for this call, with the interval found below.
        unsafe {
            motion
                .add(EVERY)
                .cast::<[u64; 2]>()
                .write_unaligned([wait.as_secs(), u64::from(wait.subsec_nanos())]);
        }
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[unsafe(naked)]
unsafe extern "C" fn gradient_loop() {
    core::arch::naked_asm!(
        "push rcx",
        "push rdx",
        "push r8",
        "push r9",
        "sub rsp, 0x28",
        "mov rcx, rdx",
        "call {slow}",
        "add rsp, 0x28",
        "pop r9",
        "pop r8",
        "pop rdx",
        "pop rcx",
        "jmp qword ptr [rip + {run}]",
        slow = sym slow_loop,
        run = sym GRADIENT_LOOP,
    );
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[derive(Debug)]
struct Frames {
    tick: (usize, usize),
    motion: (usize, usize),
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn gradient_frames(image: &Image) -> Result<Frames, String> {
    use iced_x86::{Code, Decoder, DecoderOptions, Instruction, Mnemonic, Register};
    let (mut ticks, mut loops) = (BTreeSet::new(), BTreeSet::new());
    let call = |code: &[Instruction], within: usize| {
        code.iter()
            .take(within)
            .find(|next| next.mnemonic() == Mnemonic::Call)
            .filter(|call| call.code() == Code::Call_rel32_64)
            .map(|call| (call.ip() as usize, call.near_branch_target() as usize))
    };
    let sixty_a_second = |at: usize| {
        image.read_uint(at + EVERY, 8) == Some(0)
            && image.read_uint(at + EVERY + 8, 8) == Some(SIXTIETH as usize)
            && image.read_uint(at + EVERY + 16, 4) == Some(1_000_000_001)
    };
    for start in functions_referencing(image, b"role-gradient") {
        let Some((start, end)) = image.function_bounds(start) else {
            continue;
        };
        let Some(bytes) = image.read(start, end - start) else {
            continue;
        };
        let code: Vec<_> = Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
            .into_iter()
            .collect();
        for (at, ins) in code.iter().enumerate() {
            let after = &code[at + 1..];
            if ins.code() == Code::Mov_r32_imm32 && ins.op0_register() == Register::R8D && ins.immediate32() == SIXTIETH
            {
                ticks.extend(call(after, 3));
            }
            if ins.mnemonic() == Mnemonic::Lea
                && ins.is_ip_rel_memory_operand()
                && sixty_a_second(ins.ip_rel_memory_address() as usize)
                && after
                    .iter()
                    .take(6)
                    .any(|copy| copy.mnemonic() == Mnemonic::Movsq && copy.has_rep_prefix())
            {
                loops.extend(call(after, 12));
            }
        }
    }
    let only = |found: BTreeSet<(usize, usize)>, what: &str| match Vec::from_iter(found)[..] {
        [one] => Ok(one),
        ref found => Err(format!("{} {what}, expected 1", found.len())),
    };
    let tick = only(ticks, "name ticks")?;
    let motion = only(loops, "name loops")?;
    crate::utils::arguments::forwards(image, tick.1, 5).map_err(|refusal| refusal.describe("name frames"))?;
    Ok(Frames { tick, motion })
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn pace_names(image: &Image) -> Result<(), String> {
    let Frames { tick, motion } = gradient_frames(image)?;
    GRADIENT_TICK.store(tick.1, Ordering::Release);
    GRADIENT_LOOP.store(motion.1, Ordering::Release);
    replace_direct_call(image, tick.0, tick.1, gradient_tick as *const () as usize, || Ok(()))?;
    replace_direct_call(
        image,
        motion.0,
        motion.1,
        gradient_loop as *const () as usize,
        || Ok(()),
    )
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn name_entry(out: usize, name: *mut u8, window: usize, cx: usize) -> usize {
    // SAFETY: the arguments are the render's own.
    unsafe { animate_gradient(name) };
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(usize, *mut u8, usize, usize) -> usize =
        unsafe { std::mem::transmute(NAME.load(Ordering::Acquire)) };
    original(out, name, window, cx)
}

#[cfg(target_arch = "aarch64")]
#[unsafe(naked)]
unsafe extern "C" fn name_entry() {
    core::arch::naked_asm!("mov x3, x8", "b {}", sym name_detour);
}

#[cfg(target_arch = "aarch64")]
unsafe extern "C-unwind" fn name_detour(
    name: *mut u8,
    window: usize,
    cx: usize,
    out: *mut u8,
) -> crate::utils::arm64::Pair {
    // SAFETY: the arguments are the render's own, and the trampoline is set before the entry is patched.
    unsafe {
        animate_gradient(name);
        crate::utils::arm64::call_sret(
            NAME.load(Ordering::Acquire),
            out,
            [name as usize, window, cx, 0, 0, 0, 0, 0],
        )
    }
}

#[derive(Debug, PartialEq)]
struct Found {
    asset: usize,
    split_asset: bool,
    decoration: usize,
    nameplate: usize,
    shop_asset: usize,
    status_emoji: usize,
    name: usize,
    gradient: usize,
    media: MediaElement,
    hover: Hover,
}

#[derive(Debug, PartialEq)]
struct MediaElement {
    element: usize,
    play: usize,
    unfocused: usize,
}

#[derive(Debug, PartialEq)]
struct Hover {
    site: usize,
    plays: usize,
    policy: usize,
}

fn field(argument: u8, offset: i64, size: u8) -> Value {
    Value::Loaded {
        from: Holder::Argument(argument),
        offset,
        size,
    }
}

fn callers(image: &Image, target: usize) -> BTreeSet<(usize, usize)> {
    image
        .callers(target)
        .into_iter()
        .filter_map(|site| image.function_bounds(site))
        .collect()
}

fn find_call<T>(
    image: &Image,
    (start, end): (usize, usize),
    found: impl Fn(Option<usize>, [Value; 5]) -> Option<T>,
) -> Result<T, String> {
    let hidden = usize::from(!image.arm64);
    flow::walk(image, start, end, |insn, state| {
        let target = match insn.op {
            Op::Call(Target::Direct(target)) => Some(target),
            Op::Jump(Target::Direct(target)) if !(start..end).contains(&target) => Some(target),
            Op::Call(Target::Slot(slot)) => image.slot(slot, Slots::InImage),
            Op::Call(_) => None,
            _ => return ControlFlow::Continue(()),
        };
        match found(target, std::array::from_fn(|n| state.argument(hidden + n))) {
            Some(value) => ControlFlow::Break(value),
            None => ControlFlow::Continue(()),
        }
    })
    .ok_or_else(|| format!("{start:#x} makes no such call"))
}

fn asset(image: &Image) -> Result<(usize, bool), String> {
    let templates = functions_referencing(image, b"\xc0\x01/\xc0\x01/\xc0\x01.\xc0\x06?size=\xc0\x00");
    let options = if image.arm64 { 4 } else { 5 };
    choose(
        functions_referencing(image, b"\x07guilds/\xc0\x08/banners\x00")
            .into_iter()
            .flat_map(|banner| image.callees(banner, Callees::DIRECT_AND_SLOT_CALLS))
            .filter(|target| templates.contains(target))
            .collect::<BTreeSet<_>>(),
        Survivors::One,
        |target| {
            let (start, end) = image.function_bounds(target).ok_or("no bounds")?;
            flow::walk(image, start, end, |insn, state| {
                let mem = match insn.op {
                    Op::Load { mem, size: 1, .. } => mem,
                    Op::Compare {
                        lhs: Operand::Mem(mem), ..
                    } => mem,
                    _ => return ControlFlow::Continue(()),
                };
                match mem.base.filter(|_| mem.offset == 8).map(|base| state.value(base)) {
                    Some(Value::Argument(at)) if at == options => ControlFlow::Break((target, false)),
                    Some(Value::Argument(at)) if !image.arm64 && at == options + 1 => {
                        ControlFlow::Break((target, true))
                    }
                    _ => ControlFlow::Continue(()),
                }
            })
            .ok_or_else(|| format!("{target:#x} does not read the animated option"))
        },
    )
    .named("asset address")
}

// A decoration is either a shop item, whose id and kind go to the shop assets, or a hash.
fn decoration(image: &Image) -> Result<(usize, usize), String> {
    let first = u8::from(!image.arm64);
    choose(
        functions_referencing(image, b"\xc0\x1b/avatar-decoration-presets/")
            .into_iter()
            .flat_map(|hash| callers(image, hash))
            .collect::<BTreeSet<_>>(),
        Survivors::One,
        |bounds| {
            find_call(image, bounds, |target, [cdn, sku, kind, ..]| {
                let shop = cdn == Value::Argument(first)
                    && sku == field(first + 1, 8, 8)
                    && matches!(kind, Value::Loaded { from: Holder::Argument(options), offset: 8, .. } if options == first + 2);
                target.filter(|_| shop)
            })
            .map(|shop_asset| (bounds.0, shop_asset))
        },
    )
    .named("avatar decoration")
}

fn nameplate(image: &Image, shop_asset: usize) -> Result<usize, String> {
    let first = u8::from(!image.arm64);
    choose(callers(image, shop_asset), Survivors::One, |bounds| {
        find_call(image, bounds, |target, arguments| {
            (target == Some(shop_asset)
                && arguments[..3] == [Value::Argument(first), field(first + 1, 8, 8), Value::Constant(2)])
            .then_some(bounds.0)
        })
    })
    .named("nameplate")
}

fn status_emoji(image: &Image) -> Result<usize, String> {
    choose(
        image
            .functions_at_column(b"discord-desktop-shared/src/media.rs", 24)
            .into_iter()
            .flat_map(|(policy, _)| callers(image, policy).into_iter().map(move |bounds| (policy, bounds)))
            .filter(|(_, (start, end))| end - start < 0x60),
        Survivors::One,
        |(policy, bounds)| {
            if image.branches(bounds.0, bounds.1, Callees::CALLS).len() > 2 {
                return Err(format!("{:#x} does more than ask the policy", bounds.0));
            }
            find_call(image, bounds, |target, arguments| {
                (target == Some(policy)
                    && arguments[..3] == [Value::Argument(0), Value::Constant(1), Value::Argument(3)])
                .then_some(bounds.0)
            })
        },
    )
    .named("status emoji")
}

// The render takes the role gradient out of the name, leaving -1, and reads its animate flag in between.
fn gradient(image: &Image, (start, end): (usize, usize)) -> Result<(usize, usize), String> {
    let name = Value::Argument(u8::from(!image.arm64));
    let (mut taken, mut animate) = (None, None);
    flow::walk(image, start, end, |insn, state| {
        match insn.op {
            Op::Load { mem, size: 8, .. } if mem.base.is_some_and(|base| state.value(base) == name) => {
                (taken, animate) = (Some(mem), None);
            }
            Op::Load { mem, size: 1, .. } if taken.is_some_and(|taken| taken.base == mem.base) => {
                animate = Some(mem.offset as usize);
            }
            Op::Store { src, mem, size: 8, .. } if taken == Some(mem) => {
                let gone = match src {
                    Operand::Imm(value) => value == -1,
                    Operand::Reg(reg) => state.value(reg) == Value::Constant(u64::MAX),
                    Operand::Mem(_) => false,
                };
                if let Some(animate) = animate.filter(|_| gone) {
                    return ControlFlow::Break((start, animate));
                }
            }
            Op::Call(_) => taken = None,
            _ => {}
        }
        ControlFlow::Continue(())
    })
    .ok_or_else(|| format!("{start:#x} takes no role gradient"))
}

fn media(image: &Image) -> Result<MediaElement, String> {
    let element = Holder::Argument(u8::from(!image.arm64));
    choose(
        image
            .functions_at_column(b"mana-image/src/media.rs", 70)
            .into_iter()
            .flat_map(|(frame, _)| callers(image, frame).into_iter().map(move |bounds| (frame, bounds))),
        Survivors::One,
        |(frame, (start, end))| {
            let mut flags = Vec::new();
            flow::walk(image, start, end, |insn, state| {
                match insn.op {
                    Op::Load { mem, size: 1, .. } => {
                        if let Value::Loaded { from, offset, .. } = state.load(mem, 0, 1)
                            && from == element
                        {
                            flags.push(offset as usize);
                        }
                    }
                    Op::Call(Target::Direct(target)) if target == frame => return ControlFlow::Break(()),
                    Op::Call(Target::Slot(slot)) if image.slot(slot, Slots::InImage) == Some(frame) => {
                        return ControlFlow::Break(());
                    }
                    _ => {}
                }
                ControlFlow::Continue(())
            })
            .ok_or("no frame call")?;
            let (Some(&play), Some(&unfocused)) = (flags.first(), flags.last()) else {
                return Err("reads no flags".to_owned());
            };
            Ok(MediaElement {
                element: start,
                play,
                unfocused,
            })
        },
    )
    .named("media element")
}

fn hover(image: &Image) -> Result<Hover, String> {
    let element = Holder::Argument(u8::from(!image.arm64));
    let delays = functions_referencing(image, b"hover-delay");
    choose(
        image
            .functions_at_column(b"leyline/src/gpui_backend.rs", 17)
            .into_iter()
            .filter(|(plays, _)| delays.contains(plays))
            .flat_map(|(plays, _)| callers(image, plays).into_iter().map(move |bounds| (plays, bounds))),
        Survivors::One,
        |(plays, (start, end))| {
            flow::walk(image, start, end, |insn, state| {
                let target = match insn.op {
                    Op::Call(Target::Direct(target)) => Some(target),
                    Op::Call(Target::Slot(slot)) => image.slot(slot, Slots::InImage),
                    _ => None,
                };
                if target == Some(plays)
                    && let Value::Stack(_) = state.argument(0)
                    && let Value::Offset { from, offset } = state.argument(1)
                    && from == element
                {
                    ControlFlow::Break(Hover {
                        site: insn.at,
                        plays,
                        policy: offset as usize,
                    })
                } else {
                    ControlFlow::Continue(())
                }
            })
            .ok_or_else(|| format!("{start:#x} keeps its hover policy elsewhere"))
        },
    )
    .named("image that plays on hover")
}

pub(super) fn picture_play(image: &Image, size: usize) -> Result<usize, String> {
    let hover = hover(image)?;
    let (start, end) = image
        .function_bounds(hover.site)
        .ok_or("hover renderer has no bounds")?;
    let mut picture = None;
    let mut playing = None;
    let mut forced = std::collections::BTreeSet::new();
    let stored = flow::walk(image, start, end, |insn, state| {
        if insn.at < hover.site
            && matches!(insn.op, Op::Call(_))
            && let Value::Stack(base) = state.argument(0)
            && let Value::Offset { from, offset } = state.argument(1)
            && from == Holder::Argument(u8::from(!image.arm64))
            && offset + size as i64 == hover.policy as i64
        {
            picture = Some(base);
        }
        if insn.at > hover.site
            && let Some(base) = picture
        {
            if matches!(insn.op, Op::Call(_))
                && playing.is_none()
                && state.argument(1) == Value::Stack(base)
                && let Value::Stack(copy) = state.argument(0)
                && copy.abs_diff(base) >= size as u64
            {
                playing = Some(copy);
            }
            if let Op::Store { src, mem, size: 1, .. } = insn.op
                && let Value::Stack(at) = state.address(mem, 0)
            {
                let within = |base: i64| usize::try_from(at - base).ok().filter(|&play| play < size);
                match state.operand(src) {
                    Value::Returned(Some(plays)) if plays == hover.plays => {
                        if let Some(play) = within(base) {
                            return ControlFlow::Break(play);
                        }
                    }
                    Value::Constant(1) => forced.extend(playing.and_then(within)),
                    _ => {}
                }
            }
        }
        ControlFlow::Continue(())
    });
    stored
        .or_else(|| forced.pop_first().filter(|_| forced.is_empty()))
        .ok_or_else(|| "hover renderer did not store playback in the picture".to_owned())
}

fn locate(image: &Image) -> Result<Found, String> {
    let (decoration, shop_asset) = decoration(image)?;
    let (name, gradient) = choose(
        image.functions_in_file(b"features_ui/display_name.rs"),
        Survivors::One,
        |bounds| gradient(image, bounds),
    )
    .named("display name")?;
    let media = media(image)?;
    let (asset, split_asset) = asset(image)?;
    Ok(Found {
        asset: x86_entry(image, asset, if split_asset { 9 } else { 8 })?,
        split_asset,
        decoration: x86_entry(image, decoration, 4)?,
        nameplate: x86_entry(image, nameplate(image, shop_asset)?, 3)?,
        shop_asset: x86_entry(image, shop_asset, 6)?,
        status_emoji: x86_entry(image, status_emoji(image)?, 4)?,
        name: x86_entry(image, name, 4)?,
        gradient,
        media: MediaElement {
            element: x86_entry(image, media.element, 5)?,
            ..media
        },
        hover: hover(image)?,
    })
}

fn set_reduced_motion(args: &Json) -> Result<Json, String> {
    let reduced = args[0].as_bool().ok_or("setReducedMotion expects a boolean")?;
    REDUCED.store(reduced, Ordering::Relaxed);
    crate::components::gpui::redraw_workspace();
    Ok(Json::Bool(true))
}

pub fn install(image: &Image) -> String {
    let found = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("always_animate: {err}"),
    };
    GRADIENT_OFFSET.store(found.gradient, Ordering::Relaxed);
    PLAY_OFFSET.store(found.media.play, Ordering::Relaxed);
    UNFOCUSED_OFFSET.store(found.media.unfocused, Ordering::Relaxed);
    HOVER_POLICY_OFFSET.store(found.hover.policy, Ordering::Relaxed);
    let asset_entry = if found.split_asset {
        split_asset_detour as *const () as usize
    } else {
        asset_detour as *const () as usize
    };
    // SAFETY: each target starts its located function and each detour forwards every argument it takes.
    let hooked = unsafe {
        Hook::install_all(&[
            (found.asset, asset_entry, &ASSET),
            (found.decoration, decoration_detour as *const () as usize, &DECORATION),
            (found.nameplate, nameplate_detour as *const () as usize, &NAMEPLATE),
            (found.shop_asset, shop_asset_detour as *const () as usize, &SHOP_ASSET),
            (
                found.status_emoji,
                status_emoji_detour as *const () as usize,
                &STATUS_EMOJI,
            ),
            (found.name, name_entry as *const () as usize, &NAME),
            (found.media.element, media_detour as *const () as usize, &MEDIA),
        ])
    };
    if let Err((_, err)) = hooked {
        return format!("always_animate: {err}");
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    crate::log(&match pace_names(image) {
        Ok(()) => "always_animate: moving names paced".to_owned(),
        Err(err) => format!("always_animate: moving names not paced, {err}"),
    });
    HOVER_PLAYS.store(found.hover.plays, Ordering::Release);
    match replace_direct_call(
        image,
        found.hover.site,
        found.hover.plays,
        hover_plays as *const () as usize,
        || Ok(()),
    ) {
        Ok(()) => {
            natives::register("setReducedMotion", set_reduced_motion);
            format!("always_animate: hooked images at {:#x}", found.asset - image.base)
        }
        Err(err) => format!("always_animate: images that play on hover: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(windows, target_arch = "x86_64"))]
    #[test]
    fn locates_the_frames_moving_names_ask_for() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        println!(
            "{:x?}",
            gradient_frames(&image).unwrap_or_else(|error| panic!("{error}"))
        );
    }

    #[test]
    fn locates_the_animated_images() {
        use crate::utils::pins::{Offset, Pins};
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let found = locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "always_animate");
            pins.address("asset", found.asset);
            pins.address("decoration", found.decoration);
            pins.address("nameplate", found.nameplate);
            pins.address("shop_asset", found.shop_asset);
            pins.address("status_emoji", found.status_emoji);
            pins.address("name", found.name);
            pins.pin("gradient_offset", Offset(found.gradient));
            pins.address("media", found.media.element);
            pins.pin("play_offset", Offset(found.media.play));
            pins.pin("unfocused_offset", Offset(found.media.unfocused));
            pins.address("hover_site", found.hover.site);
            pins.address("hover_plays", found.hover.plays);
            pins.pin("hover_policy_offset", Offset(found.hover.policy));
        }
    }

    #[test]
    fn reduced_motion_wins_over_always_animate_until_it_is_turned_off() {
        let _home = settings_model::tests::Home::new("reduced-motion");
        let icons = "plugins.AlwaysAnimate.icons";
        assert_eq!(forced(icons), None);
        set_reduced_motion(&serde_json::json!([true])).unwrap();
        assert_eq!(forced(icons), Some(false));
        settings_model::put("plugins.AlwaysAnimate.enabled", Json::Bool(true));
        assert_eq!(forced(icons), Some(false));
        assert!(set_reduced_motion(&serde_json::json!(["on"])).is_err());
        assert_eq!(forced(icons), Some(false));
        set_reduced_motion(&serde_json::json!([false])).unwrap();
        assert_eq!(forced(icons), Some(true));
        settings_model::put("plugins.AlwaysAnimate.enabled", Json::Bool(false));
        assert_eq!(forced(icons), None);
    }

    #[test]
    fn a_nameplate_swaps_only_its_still_and_moving_pictures() {
        const VIDEO: usize = 2;
        for (motion, kinds) in [
            (None, [STATIC, ANIMATED, VIDEO]),
            (Some(true), [ANIMATED, ANIMATED, VIDEO]),
            (Some(false), [STATIC, STATIC, VIDEO]),
        ] {
            assert_eq!([STATIC, ANIMATED, VIDEO].map(|kind| shop_kind(kind, motion)), kinds);
        }
    }

    #[test]
    fn only_a_servers_own_banner_follows_the_banner_setting() {
        let banners = "plugins.AlwaysAnimate.serverBanners";
        assert_eq!(asset_setting("guilds/1/banners"), banners);
        for path in [
            "guilds/1/users/1/banners",
            "users/1/banners",
            "guilds/1/icons",
            "users/1/avatars",
        ] {
            assert_ne!(asset_setting(path), banners, "{path}");
        }
    }

    #[test]
    fn only_moving_icons_banners_and_shop_items_are_kept_playing() {
        let cdn = "https://cdn.discordapp.com";
        for (path, setting) in [
            ("icons/1/a.webp?size=80&animated=true", "icons"),
            ("guilds/1/users/1/avatars/a.webp?animated=true", "icons"),
            ("banners/1/a.webp?animated=true", "serverBanners"),
            ("media/v1/collectibles-shop/1/animated", "nameplates"),
        ] {
            let first = media_settings(&format!("{cdn}/{path}"))[0];
            assert_eq!(first, format!("plugins.AlwaysAnimate.{setting}"), "{path}");
        }
        for path in [
            "icons/1/a.webp?size=80",
            "emojis/1.webp?animated=true",
            "media/v1/collectibles-shop/1/static",
        ] {
            assert!(media_settings(&format!("{cdn}/{path}")).is_empty(), "{path}");
        }
    }
}
