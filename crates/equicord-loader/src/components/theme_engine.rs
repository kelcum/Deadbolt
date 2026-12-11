//! Live full-client GPUI Theme Engine.
//!
//! Hooks `ManaTheme::current(app: &App) -> &ManaTheme` (the single universal read choke point
//! with ~2,000 call sites across every Phoenix GPUI widget) and constructs contrast-checked
//! 749-token `Palette`s using Phoenix's own native `static_theme_for_base` + `Palette::mix`
//! OKLab mixer, plus Blurple->accent hue shifting and text/muted overrides — zero hex patterns,
//! zero hardcoded token indices, zero Nitro requirement, and instant lossless restore.

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::ffi::c_void;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicPtr, AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use iced_x86::{Decoder, DecoderOptions, Mnemonic};
#[cfg(test)]
use iced_x86::{Instruction, OpKind, Register};

use crate::api::{settings_model, styles};
use crate::components::gpui;
#[cfg(target_arch = "aarch64")]
use crate::utils::arm64;
use crate::utils::hook::Hook;
use crate::utils::image::Image;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Palette {
    pub colors: [u32; 749], // 0x000..0xbb4: 749 semantic tokens packed as 0xRRGGBBAA
    pub saturation: f32,    // 0xbb4..0xbb8
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StaticTheme {
    pub header: [u8; 0x30],
    pub palette: Palette,
    pub trailer: [u8; 0x38], // base_theme: u8 at +0xc18
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MixSpec {
    pub mode: u32,          // 1
    pub strength: f32,      // 5.0
    pub primary_rgb: u32,   // 0x00RRGGBB
    pub secondary_rgb: u32, // 0x00RRGGBB
    pub primary_pct: f32,   // OKLab mix weight vs 100.0 base
    pub secondary_pct: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ManaTheme {
    pub base_tag: u64, // 0 = &'static StaticTheme, 1 = Arc<StaticTheme> (+0x10)
    pub base_static_theme: *const StaticTheme,
    pub palette_tag: u64, // 0 = &'static Palette, 1 = Arc<StaticTheme> (+0x40), 2 = Arc<Palette> (+0x10)
    pub palette_ptr: *const Palette,
    pub secondary_tag: usize, // usize::MAX (-1) = None (Clone/Drop no-op)
    pub secondary_ptr: usize,
    pub extra: [u64; 2],
    pub gradient_storage: [u8; 0x60],
    pub gradient_tag: u8, // +0xa0: 2 = None
    pub _pad_a1: [u8; 7],
    pub saturation: f32,  // +0xa8
    pub flags: [u8; 12],  // +0xac..+0xb8
    pub base_theme: u8,   // +0xb8: 0=Ash, 1=Light, 2=Onyx, 3=Darker
    pub _pad_b9: [u8; 7],
}

const _: () = {
    assert!(core::mem::size_of::<Palette>() == 0xbb8);
    assert!(core::mem::size_of::<StaticTheme>() == 0xc20);
    assert!(core::mem::size_of::<MixSpec>() == 0x18);
    assert!(core::mem::size_of::<ManaTheme>() == 0xc0);
};

#[derive(Debug, Clone, Copy)]
pub struct ThemeEngineTargets {
    pub mana_theme_current: usize,
    pub static_theme_for_base: usize,
    pub palette_mix: usize,
}

static CURRENT_TRAMP: AtomicUsize = AtomicUsize::new(0);
static WRAPPER_TRAMP: AtomicUsize = AtomicUsize::new(0);
static SCOPES: AtomicUsize = AtomicUsize::new(0);
static STATIC_THEME_FOR_BASE: AtomicUsize = AtomicUsize::new(0);
static PALETTE_MIX: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, PartialEq)]
struct ThemeKey {
    revision: u64,
    base: u8,
    saturation: u32,
    flags: [u8; 12],
}

struct CachedTheme {
    key: ThemeKey,
    theme: *const ManaTheme,
}

static CACHED: [AtomicPtr<CachedTheme>; 8] = [const { AtomicPtr::new(core::ptr::null_mut()) }; 8];
static NEXT_CACHED: AtomicUsize = AtomicUsize::new(0);
static REBUILD_LOCK: Mutex<()> = Mutex::new(());

static DELETED_TEXT_REV: AtomicU64 = AtomicU64::new(u64::MAX);
static DELETED_TEXT_THEME: AtomicPtr<ManaTheme> = AtomicPtr::new(core::ptr::null_mut());
static DELETED_TEXT_LOCK: Mutex<()> = Mutex::new(());

type Leaked = Mutex<Option<HashMap<u64, usize>>>;
static LEAKED_STATICS: Leaked = Mutex::new(None);
static LEAKED_THEMES: Leaked = Mutex::new(None);
static LEAKED_PALETTES: Leaked = Mutex::new(None);

thread_local! {
    static DELETED_TEXT_OVERRIDE: Cell<bool> = const { Cell::new(false) };
}

/// Temporarily redirects `ManaTheme::current` and `MessageRowTheme::with_flags` on the calling
/// thread to a danger-red text palette (`#f04747` / `#be3535`, matching Original Equicord's
/// `deleteStyleText.css`) while `MessageRow::render` builds a deleted message row.
pub fn set_deleted_text_override(active: bool) {
    DELETED_TEXT_OVERRIDE.with(|flag| flag.set(active));
}

pub fn is_deleted_text_override() -> bool {
    DELETED_TEXT_OVERRIDE.with(Cell::get)
}

fn rgb_f32_to_u24([r, g, b]: [f32; 3]) -> u32 {
    let rb = (r.clamp(0.0, 1.0) * 255.0).round() as u32;
    let gb = (g.clamp(0.0, 1.0) * 255.0).round() as u32;
    let bb = (b.clamp(0.0, 1.0) * 255.0).round() as u32;
    (rb << 16) | (gb << 8) | bb
}

fn rgb_f32_to_rgba_u32([r, g, b]: [f32; 3], a: u8) -> u32 {
    (rgb_f32_to_u24([r, g, b]) << 8) | u32::from(a)
}

fn rgba_u32_to_hsl(rgba: u32) -> (f32, f32, f32, u8) {
    let r = ((rgba >> 24) & 0xff) as f32 / 255.0;
    let g = ((rgba >> 16) & 0xff) as f32 / 255.0;
    let b = ((rgba >> 8) & 0xff) as f32 / 255.0;
    let a = (rgba & 0xff) as u8;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    if (max - min).abs() < 1e-6 {
        return (0.0, 0.0, l, a);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let mut h = if (max - r).abs() < 1e-6 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < 1e-6 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h *= 60.0;
    if h < 0.0 {
        h += 360.0;
    }
    (h, s, l, a)
}

fn hsl_to_rgba_u32(h_deg: f32, s: f32, l: f32, a: u8) -> u32 {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h = h_deg.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r1, g1, b1) = if h < 1.0 {
        (c, x, 0.0)
    } else if h < 2.0 {
        (x, c, 0.0)
    } else if h < 3.0 {
        (0.0, c, x)
    } else if h < 4.0 {
        (0.0, x, c)
    } else if h < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    let m = l - c * 0.5;
    rgb_f32_to_rgba_u32([r1 + m, g1 + m, b1 + m], a)
}

fn calls(image: &Image, start: usize, end: usize) -> Vec<(usize, usize)> {
    if image.arm64 {
        return image.calls_in(start, end);
    }
    let Some(code) = image.read(start, end - start) else {
        return Vec::new();
    };
    Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
        .into_iter()
        .filter(|ins| matches!(ins.mnemonic(), Mnemonic::Call | Mnemonic::Jmp))
        .filter_map(|ins| Some((ins.ip() as usize, gpui::branch_target(image, &ins)?)))
        .filter(|(_, target)| !(start..end).contains(target))
        .collect()
}

#[cfg(test)]
fn decode(image: &Image, (start, end): (usize, usize)) -> Vec<Instruction> {
    image
        .read(start, end - start)
        .map(|code| {
            Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
                .into_iter()
                .collect()
        })
        .unwrap_or_default()
}

/// Locate `ManaTheme::current`, `static_theme_for_base`, and `Palette::mix` via zero-hex anchors.
pub fn locate_theme_engine(image: &Image) -> Result<ThemeEngineTargets, String> {
    // 1. `ManaTheme::current` — unique highest-caller function referencing `"mana_gpui::theme::ManaTheme"`.
    let theme_fns: BTreeSet<usize> = image
        .find(b"mana_gpui::theme::ManaTheme")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect();
    if theme_fns.is_empty() {
        return Err("no functions reference mana_gpui::theme::ManaTheme".to_owned());
    }
    // On x86 ManaTheme::current is a wrapper, so the hook goes on the global getter it falls back to.
    if !image.arm64 && theme_fns.len() != 1 {
        return Err(format!("ManaTheme getter not unique ({} matches)", theme_fns.len()));
    }
    let (mana_theme_current, call_count) = theme_fns
        .into_iter()
        .map(|f| (f, image.call_refs(f).len()))
        .max_by_key(|&(_, count)| count)
        .ok_or_else(|| "ManaTheme::current not found".to_owned())?;
    if image.arm64 && call_count < 100 {
        return Err(format!(
            "ManaTheme::current caller count unexpectedly low ({call_count})"
        ));
    }

    let (static_theme_for_base, palette_mix) = locate_palette_mix(image)?;
    Ok(ThemeEngineTargets {
        mana_theme_current,
        static_theme_for_base,
        palette_mix,
    })
}

// The wrapper is the getter caller with the most callers, and its first call is `try_global::<Scopes>`.
fn locate_wrapper(image: &Image, getter: usize) -> Result<(usize, usize), String> {
    let (wrapper, callers) = image
        .callers(getter)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|wrapper| (wrapper, image.callers(wrapper).len()))
        .max_by_key(|&(_, count)| count)
        .ok_or("the ManaTheme getter has no callers")?;
    if callers < 1000 {
        return Err(format!("ManaTheme wrapper at {wrapper:#x} has only {callers} callers"));
    }
    let (start, end) = image
        .function_bounds(wrapper)
        .ok_or_else(|| format!("no bounds for the ManaTheme wrapper at {wrapper:#x}"))?;
    let scopes = calls(image, start, end)
        .first()
        .map(|&(_, scopes)| scopes)
        .filter(|&scopes| scopes != getter)
        .ok_or_else(|| format!("the ManaTheme wrapper at {wrapper:#x} does not read the theme scopes first"))?;
    Ok((wrapper, scopes))
}

pub fn locate_palette_mix(image: &Image) -> Result<(usize, usize), String> {
    // 2. `theme_mix_cached_gradient` — smaller function referencing `mana-gpui/src/theme_mix.rs` col 11.
    let mut mix_fns: Vec<(usize, usize)> = image
        .functions_at_column(b"mana-gpui/src/theme_mix.rs", 11)
        .into_iter()
        .collect();
    mix_fns.sort_by_key(|&(s, e)| e - s);
    let &(cached_start, cached_end) = mix_fns
        .first()
        .ok_or_else(|| "theme_mix.rs col 11 function not found".to_owned())?;

    // 3. Inside `theme_mix_cached_gradient`, find `palette_cache_get_2`: the callee containing the
    //    adjacent BL pair `bl base_palette_for_theme; ...; bl Palette::mix` (<= 0x20 bytes apart),
    //    where `base_palette_for_theme` is a tiny <= 0x30-byte thunk with 1 BL to `static_theme_for_base`
    //    and `Palette::mix` is the large >= 0x2000-byte OKLab palette mixer.
    let mut found_static_theme = None;
    let mut found_palette_mix = None;
    'outer: for (_, callee) in calls(image, cached_start, cached_end) {
        let Some((cs, ce)) = image.function_bounds(callee) else {
            continue;
        };
        let sub_calls = calls(image, cs, ce);
        for pair in sub_calls.windows(2) {
            let (call0_site, base_thunk) = pair[0];
            let (call1_site, mix_candidate) = pair[1];
            if call1_site.saturating_sub(call0_site) > 0x20 {
                continue;
            }
            let Some((ms, me)) = image.function_bounds(mix_candidate) else {
                continue;
            };
            if me - ms < 0x2000 {
                continue;
            }
            let Some((bs, be)) = image.function_bounds(base_thunk) else {
                continue;
            };
            if be - bs > 0x30 {
                continue;
            }
            let inner = calls(image, bs, be);
            if inner.len() == 1 && image.function_start(inner[0].1) == Some(inner[0].1) {
                found_static_theme = Some(inner[0].1);
                found_palette_mix = Some(mix_candidate);
                break 'outer;
            }
        }
    }

    let (Some(static_theme_for_base), Some(palette_mix)) = (found_static_theme, found_palette_mix) else {
        return Err("could not resolve static_theme_for_base and Palette::mix from theme_mix.rs".to_owned());
    };
    Ok((static_theme_for_base, palette_mix))
}

fn lerp_rgba_rgb(orig: u32, target_rgb: [f32; 3], t: f32) -> u32 {
    let r = ((orig >> 24) & 0xff) as f32 / 255.0;
    let g = ((orig >> 16) & 0xff) as f32 / 255.0;
    let b = ((orig >> 8) & 0xff) as f32 / 255.0;
    let a = (orig & 0xff) as u8;
    let mix = |a: f32, b: f32| a + (b - a) * t;
    rgb_f32_to_rgba_u32(
        [mix(r, target_rgb[0]), mix(g, target_rgb[1]), mix(b, target_rgb[2])],
        a,
    )
}

fn rebuild_static(orig_is_light: bool, static_fn: impl Fn(u8) -> *const StaticTheme) -> Option<(StaticTheme, u8)> {
    let pal = styles::active_palette_for_mode(orig_is_light);
    let has_colors = pal.bg_primary_rgb.is_some()
        || pal.bg_secondary_rgb.is_some()
        || pal.bg_tertiary_rgb.is_some()
        || pal.surface_rgb.is_some()
        || pal.border_rgb.is_some()
        || pal.header_rgb.is_some()
        || pal.accent_rgb.is_some()
        || pal.text_rgb.is_some()
        || pal.muted_rgb.is_some();
    if !has_colors {
        return None;
    }

    let mix_fn_addr = PALETTE_MIX.load(Ordering::Relaxed);
    if mix_fn_addr == 0 {
        return None;
    }

    let primary_rgb = pal
        .bg_primary_rgb
        .or(pal.bg_secondary_rgb)
        .or(pal.bg_tertiary_rgb)
        .unwrap_or(if orig_is_light { [0.95, 0.95, 0.96] } else { [0.07, 0.07, 0.10] });
    let secondary_rgb = pal
        .bg_secondary_rgb
        .or(pal.bg_tertiary_rgb)
        .or(pal.bg_primary_rgb)
        .unwrap_or(primary_rgb);
    let luma = 0.2126 * primary_rgb[0] + 0.7152 * primary_rgb[1] + 0.0722 * primary_rgb[2];
    let base_theme: u8 = if luma > 0.52 {
        1 // Light
    } else if luma < 0.14 {
        2 // Onyx / rich dark base so dark themes (e.g. ClientTheme dark red) stay deep, not washed out
    } else {
        3 // Darker (default dark)
    };
    let is_light_base = base_theme == 1;

    let base_static_ptr = static_fn(base_theme);
    if base_static_ptr.is_null() {
        return None;
    }
    // SAFETY: `static_fn` hands out a live `StaticTheme` (0xc20 bytes) for `0..=3`.
    let mut custom_static = unsafe { *base_static_ptr };

    // 1. Run Phoenix's native OKLab `Palette::mix(&base_palette, &mix_spec)` when background colors are provided.
    if pal.bg_primary_rgb.is_some() || pal.bg_secondary_rgb.is_some() || pal.bg_tertiary_rgb.is_some() {
        let (primary_pct, secondary_pct) = if luma < 0.20 {
            (175.0, 195.0)
        } else {
            (120.0, 140.0)
        };
        let spec = MixSpec {
            mode: 1,
            strength: 5.0,
            primary_rgb: rgb_f32_to_u24(primary_rgb),
            secondary_rgb: rgb_f32_to_u24(secondary_rgb),
            primary_pct,
            secondary_pct,
        };
        let mut mixed = custom_static.palette;
        #[cfg(target_arch = "aarch64")]
        // SAFETY: `Palette::mix` takes `(x0=&base, x1=&spec, x8=*mut Palette)` and initializes `mixed`.
        unsafe {
            arm64::call_sret(
                mix_fn_addr,
                (&mut mixed as *mut Palette).cast(),
                [
                    (&custom_static.palette as *const Palette) as usize,
                    (&spec as *const MixSpec) as usize,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            );
        }
        #[cfg(not(target_arch = "aarch64"))]
        // SAFETY: `Palette::mix` takes the sret `*mut Palette` first, then `&base` and `&spec`, and initializes `mixed`.
        unsafe {
            let mix: extern "C-unwind" fn(*mut Palette, *const Palette, *const MixSpec) -> *mut Palette =
                core::mem::transmute(mix_fn_addr);
            mix(&mut mixed, &custom_static.palette, &spec);
        }
        // `Palette::mix` pulls text, icons and status colours toward the background too.
        for (mixed, &base) in mixed.colors.iter_mut().zip(&custom_static.palette.colors) {
            let [r, g, b, a] = base.to_be_bytes();
            let light = rgba_u32_to_hsl(base).2;
            if a >= 200
                && (r.max(g).max(b) - r.min(g).min(b) >= 64
                    || if is_light_base { light <= 0.55 } else { light >= 0.45 })
            {
                *mixed = base;
            }
        }
        custom_static.palette = mixed;
    }

    // 2. Shift Blurple brand tokens to theme's `--brand-500` / accent and remap text, heading,
    //    muted, border, and elevated surface tokens by matching against the unmodified base palette
    //    (zero hardcoded token indices!).
    let base_colors = unsafe { &(*base_static_ptr).palette.colors };
    let accent_hsl = pal.accent_rgb.map(|rgb| rgba_u32_to_hsl(rgb_f32_to_rgba_u32(rgb, 255)));
    let text_rgb = pal.text_rgb;
    let header_rgb = pal.header_rgb.or(pal.text_rgb);
    for (i, &orig_c) in base_colors.iter().enumerate() {
        let orig_a = (orig_c & 0xff) as u8;
        if orig_a == 0 {
            continue;
        }
        let (bh, bsat, blig, _) = rgba_u32_to_hsl(orig_c);
        // Brand / accent Blurple tokens.
        if let Some((ah, asat, _, _)) = accent_hsl {
            if (220.0..=252.0).contains(&bh) && bsat > 0.40 {
                custom_static.palette.colors[i] =
                    hsl_to_rgba_u32(ah, (bsat * 0.3 + asat * 0.7).clamp(0.0, 1.0), blig, orig_a);
                continue;
            }
        }
        // Semi-transparent neutral border / hairline divider tokens.
        if let Some(border_rgb) = pal.border_rgb {
            if (8..=90).contains(&orig_a) && bsat < 0.15 {
                custom_static.palette.colors[i] = rgb_f32_to_rgba_u32(border_rgb, orig_a);
                continue;
            }
        }
        // Opaque / high-alpha neutral text, heading, muted, and elevated card surface tokens.
        if orig_a >= 200 && bsat < 0.14 {
            if !is_light_base {
                // Dark base: bright neutral tokens are heading/body text; mid-lightness are muted text;
                // subtle elevated dark grays are floating/card surfaces.
                if let Some(hdr) = header_rgb {
                    if blig >= 0.96 && pal.header_rgb.is_some() {
                        custom_static.palette.colors[i] = lerp_rgba_rgb(orig_c, hdr, 0.75);
                        continue;
                    }
                }
                if let Some(txt) = text_rgb {
                    if (0.82..0.995).contains(&blig)
                        || matches!(orig_c & 0xffff_ff00, 0xf3f3_f400 | 0xf2f3_f500 | 0xdbde_e100)
                    {
                        custom_static.palette.colors[i] = rgb_f32_to_rgba_u32(txt, orig_a);
                        continue;
                    }
                }
                if let Some(mut_c) = pal.muted_rgb {
                    if (0.48..0.82).contains(&blig)
                        || matches!(orig_c & 0xffff_ff00, 0xabac_b200 | 0x949b_a400 | 0x9d9e_a500)
                    {
                        custom_static.palette.colors[i] = rgb_f32_to_rgba_u32(mut_c, orig_a);
                        continue;
                    }
                }
                if let Some(surf_rgb) = pal.surface_rgb {
                    if orig_a == 255 && (0.14..0.28).contains(&blig) {
                        custom_static.palette.colors[i] =
                            lerp_rgba_rgb(custom_static.palette.colors[i], surf_rgb, 0.65);
                    }
                }
            } else {
                // Light base: dark neutral tokens are heading/body text; mid-dark are muted text;
                // high-lightness off-whites are floating/card surfaces.
                if let Some(hdr) = header_rgb {
                    if blig <= 0.12 {
                        custom_static.palette.colors[i] = rgb_f32_to_rgba_u32(hdr, orig_a);
                        continue;
                    }
                }
                if let Some(txt) = text_rgb {
                    if blig <= 0.28 || matches!(orig_c & 0xffff_ff00, 0x2e30_3500 | 0x3133_3800 | 0x0606_0700) {
                        custom_static.palette.colors[i] = rgb_f32_to_rgba_u32(txt, orig_a);
                        continue;
                    }
                }
                if let Some(mut_c) = pal.muted_rgb {
                    if (0.28..0.58).contains(&blig) {
                        custom_static.palette.colors[i] = rgb_f32_to_rgba_u32(mut_c, orig_a);
                        continue;
                    }
                }
                if let Some(surf_rgb) = pal.surface_rgb {
                    if orig_a == 255 && (0.90..0.985).contains(&blig) {
                        custom_static.palette.colors[i] =
                            lerp_rgba_rgb(custom_static.palette.colors[i], surf_rgb, 0.65);
                    }
                }
            }
        }
    }

    Some((custom_static, base_theme))
}

unsafe fn bytes_of<T: Copy>(value: &T) -> &[u8] {
    // SAFETY: the caller passes a theme struct without padding, so every byte is initialized.
    unsafe { core::slice::from_raw_parts((value as *const T).cast::<u8>(), core::mem::size_of::<T>()) }
}

// Phoenix may keep a tag 0 `&'static` from any theme we return, so nothing here is ever freed.
unsafe fn leak_once<T: Copy>(leaked: &Leaked, value: T) -> &'static T {
    // SAFETY: the caller passes a theme struct without padding.
    let bytes = unsafe { bytes_of(&value) };
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    let key = hasher.finish();
    let mut guard = leaked.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if let Some(&at) = map.get(&key) {
        // SAFETY: the caller keeps one `T` per map, and its entries are leaked and never freed.
        let existing = unsafe { &*(at as *const T) };
        // SAFETY: as above.
        if unsafe { bytes_of(existing) } == bytes {
            return existing;
        }
    }
    let fresh: &'static T = Box::leak(Box::new(value));
    map.insert(key, fresh as *const T as usize);
    fresh
}

fn rebuild_theme(orig: *const ManaTheme, orig_is_light: bool) -> *mut ManaTheme {
    let static_fn_addr = STATIC_THEME_FOR_BASE.load(Ordering::Relaxed);
    if static_fn_addr == 0 {
        return core::ptr::null_mut();
    }
    // SAFETY: `static_theme_for_base` returns a `&'static StaticTheme` (0xc20 bytes) for `0..=3`.
    let static_fn: unsafe extern "C" fn(u8) -> *const StaticTheme = unsafe { core::mem::transmute(static_fn_addr) };
    let Some((custom_static, base_theme)) = rebuild_static(orig_is_light, |base| unsafe { static_fn(base) }) else {
        return core::ptr::null_mut();
    };
    // SAFETY: `StaticTheme` has no padding and `LEAKED_STATICS` holds only `StaticTheme`s.
    let leaked_static: &'static StaticTheme = unsafe { leak_once(&LEAKED_STATICS, custom_static) };
    let (saturation, flags) = if !orig.is_null() {
        // SAFETY: `orig` is the live `&ManaTheme` returned by the trampoline.
        let o = unsafe { &*orig };
        (o.saturation, o.flags)
    } else {
        (1.0, [0u8; 12])
    };
    let custom_mana = ManaTheme {
        base_tag: 0,
        base_static_theme: leaked_static as *const StaticTheme,
        palette_tag: 0,
        palette_ptr: &leaked_static.palette as *const Palette,
        secondary_tag: usize::MAX,
        secondary_ptr: 0,
        extra: [0, 0],
        gradient_storage: [0u8; 0x60],
        gradient_tag: 2, // None
        _pad_a1: [0u8; 7],
        saturation,
        flags,
        base_theme,
        _pad_b9: [0u8; 7],
    };
    // SAFETY: `ManaTheme` has no padding and `LEAKED_THEMES` holds only `ManaTheme`s.
    unsafe { leak_once(&LEAKED_THEMES, custom_mana) as *const ManaTheme }.cast_mut()
}

fn build_deleted_text_palette(src_palette: Palette, is_light: bool) -> Palette {
    let mut out = src_palette;

    // Exact colors from Original Equicord's `deleteStyleText.css`:
    // --text-default / --text-muted / --interactive-icon-default: #f04747
    // --text-strong / --embed-title / --text-link: #be3535
    let danger_text: [f32; 3] = [0xf0 as f32 / 255.0, 0x47 as f32 / 255.0, 0x47 as f32 / 255.0];
    let danger_muted: [f32; 3] = [0xd8 as f32 / 255.0, 0x43 as f32 / 255.0, 0x43 as f32 / 255.0];
    let danger_link: [f32; 3] = [0xbe as f32 / 255.0, 0x35 as f32 / 255.0, 0x35 as f32 / 255.0];

    for i in 0..749 {
        let orig_c = src_palette.colors[i];
        let orig_a = (orig_c & 0xff) as u8;
        if orig_a < 160 {
            continue;
        }
        let (bh, bsat, blig, _) = rgba_u32_to_hsl(orig_c);
        // Link blue tokens -> #be3535 (`--text-link`)
        if (195.0..=225.0).contains(&bh) && bsat > 0.45 && blig > 0.35 && blig < 0.78 {
            out.colors[i] = rgb_f32_to_rgba_u32(danger_link, orig_a);
            continue;
        }
        if bsat >= 0.16 {
            continue;
        }
        if !is_light {
            // Dark/Ash/Onyx base: bright & mid-lightness neutrals are message text, usernames,
            // timestamps, and icons; low-lightness (< 0.38) are backgrounds/surfaces — leave untouched.
            if blig >= 0.72 {
                out.colors[i] = rgb_f32_to_rgba_u32(danger_text, orig_a);
            } else if blig >= 0.42 {
                out.colors[i] = rgb_f32_to_rgba_u32(danger_muted, orig_a);
            }
        } else {
            // Light base: dark & mid-dark neutrals are text/icons; high-lightness (> 0.75) are backgrounds.
            if blig <= 0.35 {
                out.colors[i] = rgb_f32_to_rgba_u32(danger_text, orig_a);
            } else if blig <= 0.60 {
                out.colors[i] = rgb_f32_to_rgba_u32(danger_muted, orig_a);
            }
        }
    }
    out
}

/// Returns a cached leaked `&'static Palette` with neutral text/muted/link tokens remapped
/// to Original Equicord's `#f04747` / `#be3535` danger red for deleted messages.
pub fn deleted_text_palette(src: *const Palette, is_light: bool) -> *const Palette {
    static CACHE: Mutex<Option<HashMap<u64, usize>>> = Mutex::new(None);
    if src.is_null() {
        return core::ptr::null();
    }
    let mut hasher = DefaultHasher::new();
    // SAFETY: `src` points to a live `Palette`, which has no padding.
    unsafe { bytes_of(&*src) }.hash(&mut hasher);
    is_light.hash(&mut hasher);
    let key = hasher.finish();
    {
        let guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&cached) = guard.as_ref().and_then(|m| m.get(&key)) {
            return cached as *const Palette;
        }
    }
    // SAFETY: `src` points to a valid live `Palette` owned by Phoenix's `ChatTheme` / `ManaTheme`.
    let built = build_deleted_text_palette(unsafe { *src }, is_light);
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(HashMap::new);
    if let Some(&cached) = map.get(&key) {
        return cached as *const Palette;
    }
    // SAFETY: `Palette` has no padding and `LEAKED_PALETTES` holds only `Palette`s.
    let leaked: &'static Palette = unsafe { leak_once(&LEAKED_PALETTES, built) };
    let ptr = leaked as *const Palette as usize;
    map.insert(key, ptr);
    leaked as *const Palette
}

fn build_deleted_text_theme(active: *const ManaTheme) -> *mut ManaTheme {
    if active.is_null() {
        return core::ptr::null_mut();
    }
    // SAFETY: `active` is a live `&ManaTheme` from Phoenix or our cached theme.
    let src = unsafe { &*active };
    if src.base_static_theme.is_null() || src.palette_ptr.is_null() {
        return core::ptr::null_mut();
    }
    let is_light = src.base_theme == 1;
    let actual_base_ptr = match src.base_tag {
        0 => src.base_static_theme,
        1 => unsafe { src.base_static_theme.cast::<u8>().add(0x10).cast::<StaticTheme>() },
        _ => return core::ptr::null_mut(),
    };
    let actual_palette_ptr = match src.palette_tag {
        0 => src.palette_ptr,
        1 => unsafe { src.palette_ptr.cast::<u8>().add(0x40).cast::<Palette>() },
        2 => unsafe { src.palette_ptr.cast::<u8>().add(0x10).cast::<Palette>() },
        _ => return core::ptr::null_mut(),
    };
    let mut custom_static = unsafe { *actual_base_ptr };
    let src_palette = unsafe { *actual_palette_ptr };
    custom_static.palette = build_deleted_text_palette(src_palette, is_light);

    // SAFETY: `StaticTheme` has no padding and `LEAKED_STATICS` holds only `StaticTheme`s.
    let leaked_static: &'static StaticTheme = unsafe { leak_once(&LEAKED_STATICS, custom_static) };
    let mut custom_mana = *src;
    custom_mana.base_tag = 0;
    custom_mana.base_static_theme = leaked_static as *const StaticTheme;
    custom_mana.palette_tag = 0;
    custom_mana.palette_ptr = &leaked_static.palette as *const Palette;
    custom_mana.secondary_tag = usize::MAX;
    custom_mana.secondary_ptr = 0;
    custom_mana.gradient_tag = 2;
    // SAFETY: `ManaTheme` has no padding and `LEAKED_THEMES` holds only `ManaTheme`s.
    unsafe { leak_once(&LEAKED_THEMES, custom_mana) as *const ManaTheme }.cast_mut()
}

fn deleted_text_theme(active: *const ManaTheme, rev_key: u64) -> *const ManaTheme {
    if DELETED_TEXT_REV.load(Ordering::Acquire) == rev_key {
        let ptr = DELETED_TEXT_THEME.load(Ordering::Acquire);
        if !ptr.is_null() {
            return ptr;
        }
    }
    let _guard = DELETED_TEXT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if DELETED_TEXT_REV.load(Ordering::Acquire) == rev_key {
        let ptr = DELETED_TEXT_THEME.load(Ordering::Acquire);
        if !ptr.is_null() {
            return ptr;
        }
    }
    let next = build_deleted_text_theme(active);
    if !next.is_null() {
        DELETED_TEXT_THEME.store(next, Ordering::Release);
        DELETED_TEXT_REV.store(rev_key, Ordering::Release);
        next
    } else {
        active
    }
}

extern "C-unwind" fn mana_theme_current_detour(app: *const c_void, location: *const c_void) -> *const ManaTheme {
    let orig_fn: extern "C-unwind" fn(*const c_void, *const c_void) -> *const ManaTheme =
        unsafe { core::mem::transmute(CURRENT_TRAMP.load(Ordering::Acquire)) };
    themed(orig_fn(app, location))
}

extern "C-unwind" fn mana_theme_wrapper_detour(app: *const c_void) -> *const ManaTheme {
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(*const c_void) -> *const ManaTheme =
        unsafe { core::mem::transmute(WRAPPER_TRAMP.load(Ordering::Acquire)) };
    let theme = original(app);
    // SAFETY: `try_global::<Scopes>` takes the app and returns the `Vec` of pushed themes or null.
    let scopes: extern "C-unwind" fn(*const c_void) -> *const [usize; 3] =
        unsafe { core::mem::transmute(SCOPES.load(Ordering::Relaxed)) };
    // SAFETY: the scopes `Vec` is an app global and outlives this call, and cache entries are never freed.
    // The wrapper returns the top scope whenever one is pushed. Those are deliberately different themes.
    if unsafe { scopes(app).as_ref() }.is_some_and(|scopes| scopes[2] != 0)
        || CACHED
            .iter()
            .any(|slot| unsafe { slot.load(Ordering::Acquire).as_ref() }.is_some_and(|c| c.theme == theme))
        || theme == DELETED_TEXT_THEME.load(Ordering::Acquire).cast_const()
    {
        return theme;
    }
    themed(theme)
}

fn themed(orig: *const ManaTheme) -> *const ManaTheme {
    // SAFETY: `orig` is null or the live `&ManaTheme` Phoenix returned.
    let (base, saturation, flags) = unsafe { orig.as_ref() }.map_or((0, 1.0f32.to_bits(), [0; 12]), |o| {
        (o.base_theme, o.saturation.to_bits(), o.flags)
    });
    let key = ThemeKey {
        revision: styles::theme_revision(),
        base,
        saturation,
        flags,
    };
    let orig_is_light = base == 1;
    styles::set_host_light_mode(orig_is_light);

    // SAFETY: cache entries are leaked and never freed.
    let cached = || {
        CACHED
            .iter()
            .find_map(|slot| unsafe { slot.load(Ordering::Acquire).as_ref() }.filter(|c| c.key == key))
    };
    let active = match cached() {
        Some(c) => c.theme,
        None => {
            let _guard = REBUILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            cached().map_or_else(
                || {
                    let theme = rebuild_theme(orig, orig_is_light).cast_const();
                    let entry = Box::leak(Box::new(CachedTheme { key, theme }));
                    CACHED[NEXT_CACHED.fetch_add(1, Ordering::Relaxed) % CACHED.len()].store(entry, Ordering::Release);
                    theme
                },
                |c| c.theme,
            )
        }
    };
    let active = if active.is_null() { orig } else { active };

    if DELETED_TEXT_OVERRIDE.with(Cell::get) {
        let base_theme_byte = if !active.is_null() {
            u64::from(unsafe { (*active).base_theme })
        } else {
            0
        };
        let key = (key.revision << 4) | (u64::from(orig_is_light) << 3) | (base_theme_byte & 0x7);
        return deleted_text_theme(active, key);
    }
    active
}

fn on_setting_change(key: &str) {
    if key == "useQuickCss" || key == styles::ENABLED_THEMES_KEY || key == styles::THEME_LINKS_KEY {
        styles::bump_theme_revision();
    }
}

pub fn install(image: &Image) -> String {
    let targets = match locate_theme_engine(image) {
        Ok(t) => t,
        Err(err) => return format!("theme_engine: {err}"),
    };
    if !image.arm64 {
        if let Err(refusal) = crate::utils::arguments::forwards(image, targets.mana_theme_current, 2) {
            return refusal.describe("theme_engine: the ManaTheme getter");
        }
    }
    STATIC_THEME_FOR_BASE.store(targets.static_theme_for_base, Ordering::Relaxed);
    PALETTE_MIX.store(targets.palette_mix, Ordering::Relaxed);
    settings_model::on_change(on_setting_change);

    // SAFETY: the getter takes the app and at most a panic `Location` (checked above on x86) and returns
    // `&ManaTheme`, and the detour forwards both registers.
    match unsafe {
        Hook::install(
            targets.mana_theme_current,
            mana_theme_current_detour as *const () as usize,
            &CURRENT_TRAMP,
        )
    } {
        Ok(h) => {
            std::mem::forget(h);
            let mut msg = format!(
                "theme_engine: hooked ManaTheme::current at {:#x} (static={:#x}, mix={:#x})",
                targets.mana_theme_current - image.base,
                targets.static_theme_for_base - image.base,
                targets.palette_mix - image.base,
            );
            msg.push_str(
                &match locate_wrapper(image, targets.mana_theme_current).and_then(|(wrapper, scopes)| {
                    if !image.arm64 {
                        crate::utils::arguments::forwards(image, wrapper, 1)
                            .map_err(|refusal| refusal.describe("the wrapper"))?;
                    }
                    SCOPES.store(scopes, Ordering::Relaxed);
                    // SAFETY: the wrapper takes only the app (checked above on x86) and returns `&ManaTheme`.
                    let hook = unsafe {
                        Hook::install(wrapper, mana_theme_wrapper_detour as *const () as usize, &WRAPPER_TRAMP)
                    }?;
                    std::mem::forget(hook);
                    Ok(wrapper)
                }) {
                    Ok(wrapper) => format!("; wrapper={:#x}", wrapper - image.base),
                    Err(err) => format!("; wrapper off: {err}"),
                },
            );
            msg
        }
        Err(err) => format!("theme_engine: hook failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "C" fn fake_static_theme_for_base(_base: u8) -> *const StaticTheme {
        static BASE: StaticTheme = StaticTheme {
            header: [0; 0x30],
            palette: Palette {
                colors: [0x5865_f2ff; 749],
                saturation: 1.0,
            },
            trailer: [0; 0x38],
        };
        &BASE
    }

    extern "C" fn fake_palette_mix(base: *const Palette, _spec: *const MixSpec) -> Palette {
        // SAFETY: `rebuild_static` passes its live base palette.
        unsafe { *base }
    }

    #[test]
    fn rebuilding_the_same_theme_returns_the_same_leaked_pointers() {
        let _lock = crate::api::settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("eq-theme-cache-test-{}", std::process::id()));
        std::env::set_var("EQUICORD_HOME", &tmp);
        styles::register_style(
            "ThemeCacheTest",
            "main",
            ".theme-dark { --background-primary: #1e1e2e; --brand-500: #cba6f7; }
             .theme-light { --background-primary: #eff1f5; --brand-500: #8839ef; }",
        )
        .unwrap();
        STATIC_THEME_FOR_BASE.store(fake_static_theme_for_base as *const () as usize, Ordering::Relaxed);
        PALETTE_MIX.store(fake_palette_mix as *const () as usize, Ordering::Relaxed);

        let dark = rebuild_theme(core::ptr::null(), false);
        let light = rebuild_theme(core::ptr::null(), true);
        assert!(!dark.is_null() && !light.is_null());
        assert_ne!(dark, light);
        assert_eq!(rebuild_theme(core::ptr::null(), false), dark);
        assert_eq!(rebuild_theme(core::ptr::null(), true), light);

        let deleted = build_deleted_text_theme(dark);
        assert!(!deleted.is_null());
        assert_eq!(build_deleted_text_theme(dark), deleted);

        // SAFETY: `dark` is a leaked theme whose static theme is leaked too.
        let palette = unsafe { &(*(*dark).base_static_theme).palette };
        let moved = Box::new(*palette);
        let red = deleted_text_palette(palette, false);
        assert!(!red.is_null());
        assert_eq!(deleted_text_palette(&*moved, false), red);

        styles::clear_owner("ThemeCacheTest");
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn locates_theme_engine_hooks_macho() {
        let Some((_mem, image)) = crate::utils::image::testing::load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let targets = locate_theme_engine(&image).expect("theme engine targets");
        assert!(targets.mana_theme_current > image.base);
        assert!(targets.static_theme_for_base > image.base);
        assert!(targets.palette_mix > image.base);
        assert_ne!(targets.static_theme_for_base, targets.palette_mix);
        let (wrapper, scopes) = locate_wrapper(&image, targets.mana_theme_current).expect("ManaTheme wrapper");
        let mut pins = crate::utils::pins::Pins::open(&image, "theme_engine");
        pins.address("mana_theme_current", targets.mana_theme_current);
        pins.address("wrapper", wrapper);
        pins.address("scopes", scopes);
        // `static_theme_for_base` is the OnceLock-backed `[StaticTheme; 4]` accessor (~0x50 bytes, 1 init BL).
        let (ss, se) = image
            .function_bounds(targets.static_theme_for_base)
            .expect("static_theme_for_base bounds");
        assert!(
            se - ss >= 0x30 && se - ss <= 0x100,
            "unexpected static_theme_for_base size {:#x}",
            se - ss
        );
        assert!(
            image.calls_in(ss, se).len() <= 2,
            "unexpected outgoing call count in static_theme_for_base"
        );
        let (ms, me) = image
            .function_bounds(targets.palette_mix)
            .expect("palette_mix bounds");
        assert!(me - ms >= 0x2000, "unexpected palette_mix size {:#x}", me - ms);
    }

    #[test]
    fn locates_the_mana_theme_getter_on_x86() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_mem, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let targets = locate_theme_engine(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = crate::utils::pins::Pins::open(&image, "theme_engine");
            pins.address("mana_theme_current", targets.mana_theme_current);
            pins.address("static_theme_for_base", targets.static_theme_for_base);
            pins.address("palette_mix", targets.palette_mix);
            crate::utils::arguments::forwards(&image, targets.mana_theme_current, 2)
                .unwrap_or_else(|refusal| panic!("{}", refusal.describe(variable)));
            let (wrapper, scopes) =
                locate_wrapper(&image, targets.mana_theme_current).unwrap_or_else(|err| panic!("{variable}: {err}"));
            pins.address("wrapper", wrapper);
            pins.address("scopes", scopes);
            crate::utils::arguments::forwards(&image, wrapper, 1)
                .unwrap_or_else(|refusal| panic!("{}", refusal.describe(variable)));
            let reads = |at: usize, fits: &dyn Fn(&Instruction) -> bool| {
                image
                    .function_bounds(at)
                    .is_some_and(|bounds| decode(&image, bounds).iter().any(fits))
            };
            assert!(
                reads(targets.static_theme_for_base, &|ins| ins.mnemonic() == Mnemonic::Imul
                    && ins.immediate(2) == core::mem::size_of::<StaticTheme>() as u64),
                "{variable}: static_theme_for_base does not step by a StaticTheme"
            );
            assert!(
                image
                    .callers(targets.static_theme_for_base)
                    .into_iter()
                    .filter(|&site| image
                        .function_bounds(site)
                        .is_some_and(|(start, end)| end - start <= 0x30))
                    .any(|site| reads(site, &|ins| ins.mnemonic() == Mnemonic::Add
                        && ins.op0_register() == Register::RAX
                        && ins.op1_kind() == OpKind::Immediate8to64
                        && ins.immediate(1) == core::mem::offset_of!(StaticTheme, palette) as u64)),
                "{variable}: no caller takes the palette at its StaticTheme offset"
            );
            assert!(
                reads(targets.palette_mix, &|ins| ins.mnemonic() == Mnemonic::Mov
                    && ins.op0_kind() == OpKind::Memory
                    && ins.memory_displacement64()
                        == core::mem::offset_of!(Palette, saturation) as u64),
                "{variable}: Palette::mix does not write the saturation at its Palette offset"
            );
        }
    }
}
