use std::collections::BTreeSet;
#[cfg(target_arch = "aarch64")]
use std::sync::atomic::{AtomicUsize, Ordering};

use super::locate::{functions_referencing, read_u32};
#[cfg(target_arch = "aarch64")]
use crate::api::settings_model;
use crate::utils::arm64::{self, Ins};
#[cfg(target_arch = "aarch64")]
use crate::utils::hook::Hook;
use crate::utils::image::Image;

#[cfg(target_arch = "aarch64")]
static NO_MOSAIC_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static NO_MOSAIC_ALLOC: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static NO_MOSAIC_DEALLOC: AtomicUsize = AtomicUsize::new(0);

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

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    match locate_no_mosaic(image) {
        Ok(targets) => {
            NO_MOSAIC_ALLOC.store(targets.host_alloc, Ordering::Relaxed);
            NO_MOSAIC_DEALLOC.store(targets.host_dealloc, Ordering::Relaxed);
            match unsafe { Hook::install(targets.layout_mosaic, eq_no_mosaic_entry as *const () as usize, &NO_MOSAIC_TRAMP) } {
                Ok(h) => {
                    std::mem::forget(h);
                    format!(
                        "NoMosaic: hooked layout_mosaic at {:#x}",
                        targets.layout_mosaic - image.base
                    )
                }
                Err(e) => format!("NoMosaic: hook failed: {e}"),
            }
        }
        Err(e) => format!("NoMosaic: {e}"),
    }
}

#[cfg(target_arch = "x86_64")]
pub fn install(_image: &Image) -> String {
    "NoMosaic: arm64 only, mosaicclip-message-notice is not in x86 builds".to_owned()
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
            let mut pins = Pins::open(&image, "no_mosaic");
            pins.pin(
                "layout_mosaic",
                locate_no_mosaic(&image).ok().map(|t| at(t.layout_mosaic)),
            );
        }
    }
}
