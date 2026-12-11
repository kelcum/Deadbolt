use std::collections::BTreeSet;
#[cfg(target_arch = "aarch64")]
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(target_arch = "aarch64")]
use crate::api::settings_model;
#[cfg(target_arch = "aarch64")]
use crate::utils::arm64;
#[cfg(target_arch = "aarch64")]
use crate::utils::hook::Hook;
use crate::utils::image::Image;

#[cfg(target_arch = "aarch64")]
static CODEC_OFFERS_TRAMP: AtomicUsize = AtomicUsize::new(0);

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

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    match locate_streaming_codec_disabler(image) {
        Ok(target) => match unsafe {
            Hook::install(target, eq_codec_offers_entry as *const () as usize, &CODEC_OFFERS_TRAMP)
        } {
            Ok(h) => {
                std::mem::forget(h);
                format!(
                    "StreamingCodecDisabler: hooked build_video_codec_offers at {:#x}",
                    target - image.base
                )
            }
            Err(e) => format!("StreamingCodecDisabler: hook failed: {e}"),
        },
        Err(e) => format!("StreamingCodecDisabler: {e}"),
    }
}

#[cfg(target_arch = "x86_64")]
pub fn install(_image: &Image) -> String {
    "StreamingCodecDisabler: arm64 only, build_video_codec_offers is not found on x86".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_the_arm64_sites() {
        use crate::utils::pins::{Address, Pins};
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            if !image.arm64 {
                continue;
            }
            let at = |address: usize| Address(address - image.base);
            let mut pins = Pins::open(&image, "streaming_codec_disabler");
            pins.pin(
                "build_video_codec_offers",
                locate_streaming_codec_disabler(&image).ok().map(at),
            );
        }
    }
}
