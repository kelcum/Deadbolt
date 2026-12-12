// Live native injection of `api::badges` (Equicord/Vencord donors, Contributors, and
// plugin-registered badges) into Phoenix's `ProfileBadges` `Vec<BadgeItem>` collector.
// Uses string and call-graph anchors (no hex byte signatures).

use std::collections::HashSet;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use iced_x86::{Code, Decoder, DecoderOptions, Instruction, OpKind};

use crate::api::{badges, SharedString};
use crate::log;
use crate::utils::arm64::{self, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::Image;

const DISPLAY_BADGE_SIZES: [usize; 2] = [0x1d8, 0x1d0];
const BADGE_ITEM_SIZES: [usize; 2] = [0x130, 0x148];
const USER_ID_PTR_OFFSET: usize = 0x40;
const MAX_INJECTED_BADGES: usize = 12;
#[cfg(target_arch = "x86_64")]
const COLLECT_ARGUMENTS: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Targets {
    pub collect_badge_items: usize,
    pub reserve_badges: usize,
    pub reserve_is_raw: bool,
    pub badge_item_new: usize,
    pub item_size: usize,
}

static COLLECT_TRAMP: AtomicUsize = AtomicUsize::new(0);
static RESERVE_BADGES: AtomicUsize = AtomicUsize::new(0);
static RESERVE_IS_RAW: AtomicBool = AtomicBool::new(false);
static BADGE_ITEM_NEW: AtomicUsize = AtomicUsize::new(0);
static BADGE_ITEM_SIZE: AtomicUsize = AtomicUsize::new(0);

#[repr(C)]
struct RawVecBadgeItem {
    cap: usize,
    ptr: *mut u8,
    len: usize,
}

#[repr(C, align(8))]
struct BadgeItem([u8; BADGE_ITEM_SIZES[1]]);

fn intern_str(s: &str) -> &'static str {
    static STRINGS: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    let mut guard = STRINGS.lock().unwrap_or_else(|e| e.into_inner());
    let set = guard.get_or_insert_with(HashSet::new);
    if let Some(&existing) = set.get(s) {
        return existing;
    }
    let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
    set.insert(leaked);
    leaked
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_collect_badges_entry",
    ".p2align 2",
    "_eq_collect_badges_entry:",
    "    mov x1, x8",
    "    b _eq_collect_badges_detour",
    ".globl _eq_call_collect_badges_tramp",
    ".p2align 2",
    "_eq_call_collect_badges_tramp:",
    "    mov x9, x0",
    "    mov x0, x1",
    "    mov x8, x2",
    "    br x9",
    ".globl _eq_call_badge_item_new",
    ".p2align 2",
    "_eq_call_badge_item_new:",
    "    mov x9, x0",
    "    mov x0, x1",
    "    mov x1, x2",
    "    mov x2, x3",
    "    mov x8, x4",
    "    br x9",
);

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_collect_badges_entry();
    fn eq_call_collect_badges_tramp(tramp: usize, iter: *mut u8, out: *mut RawVecBadgeItem);
    fn eq_call_badge_item_new(
        fn_ptr: usize,
        url_ptr: *const u8,
        url_len: usize,
        tooltip: *const SharedString,
        out: *mut u8,
    );
}

#[cfg(target_arch = "x86_64")]
unsafe fn eq_call_badge_item_new(
    fn_ptr: usize,
    url_ptr: *const u8,
    url_len: usize,
    tooltip: *const SharedString,
    out: *mut u8,
) {
    let new: extern "C-unwind" fn(*mut u8, *const u8, usize, *const SharedString) -> *mut u8 =
        core::mem::transmute(fn_ptr);
    new(out, url_ptr, url_len, tooltip);
}

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C" fn eq_collect_badges_detour(iter: *mut u8, out: *mut RawVecBadgeItem) {
    let tramp = COLLECT_TRAMP.load(Ordering::Acquire);
    let user_id = profile_user(iter);
    // SAFETY: tramp is the original collect_badge_items entry; ABI passes iter in x0, sret in x8.
    unsafe { eq_call_collect_badges_tramp(tramp, iter, out) };
    append_badges(out, user_id);
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn collect_detour(out: *mut RawVecBadgeItem, iter: *mut u8) -> *mut RawVecBadgeItem {
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(*mut RawVecBadgeItem, *mut u8) -> *mut RawVecBadgeItem =
        unsafe { core::mem::transmute(COLLECT_TRAMP.load(Ordering::Acquire)) };
    let user_id = profile_user(iter);
    let result = original(out, iter);
    append_badges(out, user_id);
    result
}

fn profile_user(iter: *mut u8) -> u64 {
    let mut user_id: u64 = 0;
    if !iter.is_null() {
        // SAFETY: collect_badge_items caller stores `&user_id` (*const u64) at [iter + 0x40].
        unsafe {
            let uid_ptr = iter.add(USER_ID_PTR_OFFSET).cast::<*const u64>().read_unaligned();
            if !uid_ptr.is_null() && (uid_ptr as usize) >= 0x10000 {
                let candidate = uid_ptr.read_unaligned();
                // Discord snowflakes are >= 10^16 (post-2015 epoch).
                if candidate >= 10_000_000_000_000_000 {
                    user_id = candidate;
                    crate::api::extensions::record_profile_user(user_id);
                }
            }
        }
    }
    user_id
}

fn append_badges(out: *mut RawVecBadgeItem, user_id: u64) {
    if user_id == 0 || out.is_null() {
        return;
    }
    let reserve_ptr = RESERVE_BADGES.load(Ordering::Relaxed);
    let item_new = BADGE_ITEM_NEW.load(Ordering::Relaxed);
    let item_size = BADGE_ITEM_SIZE.load(Ordering::Relaxed);
    if reserve_ptr == 0 || item_new == 0 || item_size == 0 {
        return;
    }

    let _ = catch_unwind(AssertUnwindSafe(|| {
        let user_id_str = user_id.to_string();
        let all: Vec<_> = badges::native_entries_for_user(&user_id_str)
            .into_iter()
            .filter(|b| b.icon_src.starts_with("https://") || b.icon_src.starts_with("http://"))
            .take(MAX_INJECTED_BADGES)
            .collect();
        if all.is_empty() {
            return;
        }
        let mut start_badges = Vec::new();
        let mut end_badges = Vec::new();
        for b in all {
            if b.position == 0 {
                start_badges.push(b);
            } else {
                end_badges.push(b);
            }
        }
        let add_count = start_badges.len() + end_badges.len();
        // SAFETY: out is a valid Vec<BadgeItem> returned by collect_badge_items; reserve_ptr is either
        // Vec<BadgeItem>::reserve(self, additional) or RawVecInner::reserve(self, len, additional, align, elem_size).
        let v = unsafe { &mut *out };
        if v.cap.saturating_sub(v.len) < add_count {
            if RESERVE_IS_RAW.load(Ordering::Relaxed) {
                let raw_reserve: extern "C" fn(*mut RawVecBadgeItem, usize, usize, usize, usize) =
                    unsafe { core::mem::transmute(reserve_ptr) };
                raw_reserve(out, v.len, add_count, 8, item_size);
            } else {
                let reserve: extern "C" fn(*mut RawVecBadgeItem, usize) = unsafe { core::mem::transmute(reserve_ptr) };
                reserve(out, add_count);
            }
        }
        if v.ptr.is_null() || v.cap.saturating_sub(v.len) < add_count {
            return;
        }

        // Shift existing badges right when injecting START-position badges.
        if !start_badges.is_empty() && v.len > 0 {
            unsafe {
                core::ptr::copy(v.ptr, v.ptr.add(start_badges.len() * item_size), v.len * item_size);
            }
        }
        for (idx, b) in start_badges.iter().enumerate() {
            let tooltip = SharedString::new(intern_str(&b.description));
            let mut item = BadgeItem([0u8; BADGE_ITEM_SIZES[1]]);
            unsafe {
                eq_call_badge_item_new(
                    item_new,
                    b.icon_src.as_ptr(),
                    b.icon_src.len(),
                    &tooltip,
                    item.0.as_mut_ptr(),
                );
                core::ptr::copy_nonoverlapping(item.0.as_ptr(), v.ptr.add(idx * item_size), item_size);
            }
        }
        v.len += start_badges.len();

        for b in &end_badges {
            let tooltip = SharedString::new(intern_str(&b.description));
            let mut item = BadgeItem([0u8; BADGE_ITEM_SIZES[1]]);
            unsafe {
                eq_call_badge_item_new(
                    item_new,
                    b.icon_src.as_ptr(),
                    b.icon_src.len(),
                    &tooltip,
                    item.0.as_mut_ptr(),
                );
                core::ptr::copy_nonoverlapping(item.0.as_ptr(), v.ptr.add(v.len * item_size), item_size);
            }
            v.len += 1;
        }
    }));
}

type Decoded = ((usize, usize), Vec<(usize, Ins)>);

fn decode_func_arm64(image: &Image, func: usize) -> Option<Decoded> {
    let (from, to) = image.function_bounds(func)?;
    if from != func || to <= from || to - from > 0x20_000 {
        return None;
    }
    let bytes = image.read(from, to - from)?;
    let words = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .map(|(i, chunk)| {
            let at = from + i * 4;
            (at, arm64::decode(u32::from_le_bytes(*chunk), at))
        })
        .collect();
    Some(((from, to), words))
}

fn decode_func_x86(image: &Image, func: usize) -> Option<((usize, usize), Vec<Instruction>)> {
    let (from, to) = image.function_bounds(func)?;
    if from != func || to <= from || to - from > 0x20_000 {
        return None;
    }
    let code = image.read(from, to - from)?;
    Some((
        (from, to),
        Decoder::with_ip(64, code, from as u64, DecoderOptions::NONE)
            .into_iter()
            .collect(),
    ))
}

fn mod_inv_odd(odd: u64) -> u64 {
    let mut inv = 1u64;
    for _ in 0..6 {
        inv = inv.wrapping_mul(2u64.wrapping_sub(odd.wrapping_mul(inv)));
    }
    inv
}

fn mentions_display_size(imms: &[u64], display_size: usize) -> bool {
    let size = display_size as u64;
    if imms.contains(&size) {
        return true;
    }
    let odd = size >> size.trailing_zeros();
    odd > 1 && imms.contains(&mod_inv_odd(odd))
}

fn unwrap_arm64_branch(image: &Image, mut target: usize) -> usize {
    let Some(code) = image.code() else {
        return target;
    };
    let range = code.base..code.base + code.size;
    for _ in 0..4 {
        if !range.contains(&target) {
            break;
        }
        let Some(bytes) = image.read(target, 4) else {
            break;
        };
        let word = u32::from_le_bytes(bytes.try_into().unwrap());
        match arm64::decode(word, target) {
            Ins::B(dest) if dest != target => target = dest,
            _ => break,
        }
    }
    target
}

fn immediates(image: &Image, func: usize) -> Option<((usize, usize), Vec<u64>)> {
    if image.arm64 {
        let (bounds, words) = decode_func_arm64(image, func)?;
        let mut imms = Vec::new();
        let mut regs: [Option<u64>; 32] = [None; 32];
        for (_, ins) in words {
            match ins {
                Ins::Mov { rd, imm } => {
                    imms.push(imm);
                    if (rd as usize) < regs.len() {
                        regs[rd as usize] = Some(imm);
                    }
                }
                Ins::Movk { rd, imm, shift } if (rd as usize) < regs.len() => {
                    if let Some(prev) = regs[rd as usize] {
                        let mask = !(0xffffu64 << shift);
                        let combined = (prev & mask) | ((imm as u64) << shift);
                        regs[rd as usize] = Some(combined);
                        imms.push(combined);
                    }
                }
                _ => {}
            }
        }
        return Some((bounds, imms));
    }
    let (bounds, code) = decode_func_x86(image, func)?;
    let imms = code
        .iter()
        .flat_map(|ins| {
            (0..ins.op_count())
                .filter(|&i| {
                    matches!(
                        ins.op_kind(i),
                        OpKind::Immediate8
                            | OpKind::Immediate16
                            | OpKind::Immediate32
                            | OpKind::Immediate64
                            | OpKind::Immediate8to16
                            | OpKind::Immediate8to32
                            | OpKind::Immediate8to64
                            | OpKind::Immediate32to64
                    )
                })
                .map(|i| ins.immediate(i))
        })
        .collect();
    Some((bounds, imms))
}

pub fn locate(image: &Image) -> Result<Targets, String> {
    let callees = |from: usize, to: usize| {
        let mut found: Vec<usize> = image.calls_in(from, to).into_iter().map(|(_, target)| target).collect();
        if let Some(code) = image.read(from, to - from).filter(|_| !image.arm64) {
            found.extend(
                Decoder::with_ip(64, code, from as u64, DecoderOptions::NONE)
                    .into_iter()
                    .filter(|ins| ins.is_ip_rel_memory_operand())
                    .filter_map(|ins| crate::components::gpui::call_target(image, &ins)),
            );
        }
        found
    };
    // 1. Anchor on "Customize your badges" and find the unique `collect_badge_items` callee
    //    across all referencing functions (whose body mentions both 0x1d8 and the BadgeItem size).
    let mut section_funcs: Vec<(usize, usize)> = image
        .find(b"Customize your badges")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_bounds(site))
        .collect();
    section_funcs.sort_unstable();
    section_funcs.dedup();
    if section_funcs.is_empty() {
        return Err("badge section renderer not found".to_owned());
    }

    // 2. Find `collect_badge_items`: callee of badge section that mentions both the DisplayBadge and BadgeItem sizes.
    let mut collectors = Vec::new();
    for &(sec_from, sec_to) in &section_funcs {
        for target in callees(sec_from, sec_to) {
            if let Some(((c_from, c_to), cimms)) = immediates(image, target) {
                for display_size in DISPLAY_BADGE_SIZES {
                    for item_size in BADGE_ITEM_SIZES {
                        if mentions_display_size(&cimms, display_size) && cimms.contains(&(item_size as u64)) {
                            collectors.push((c_from, c_to, display_size, item_size));
                        }
                    }
                }
            }
        }
    }
    collectors.sort_unstable();
    collectors.dedup();
    let [(collect_badge_items, collect_to, display_size, item_size)] = collectors[..] else {
        return Err(format!("collect_badge_items not unique ({} matches)", collectors.len()));
    };

    // 3. Find `map_display_badges`: callee of `collect_badge_items`, or of one of its callees, that also mentions
    //    both sizes.
    let mut mappers = Vec::new();
    for (parent_from, parent_to) in std::iter::once((collect_badge_items, collect_to)).chain(
        callees(collect_badge_items, collect_to)
            .into_iter()
            .filter_map(|target| image.function_bounds(target)),
    ) {
        for target in callees(parent_from, parent_to) {
            if let Some(((m_from, m_to), mimms)) = immediates(image, target) {
                if m_from != collect_badge_items
                    && mentions_display_size(&mimms, display_size)
                    && mimms.contains(&(item_size as u64))
                {
                    mappers.push((m_from, m_to, parent_from, parent_to));
                }
            }
        }
    }
    mappers.sort_unstable();
    mappers.dedup();
    let [(map_from, map_to, parent_from, parent_to)] = mappers[..] else {
        return Err(format!("map_display_badges not unique ({} matches)", mappers.len()));
    };

    // 4. Inside `map_display_badges` and its caller, locate `Vec<BadgeItem>::reserve` (small function with the item
    //    size + align 8) or inlined `RawVecInner::reserve(self, len, additional, 8, item_size)`, and
    //    `BadgeItem::new_with_tooltip` (stores the tooltip SharedString at +0xd8/+0xe8).
    let small = if image.arm64 { 14 * 4 } else { 0x40 };
    let mut reserves = Vec::new();
    let mut builders = Vec::new();
    for target in callees(map_from, map_to)
        .into_iter()
        .chain(callees(parent_from, parent_to))
    {
        if let Some(((from, to), imms)) = immediates(image, target) {
            if to - from <= small && imms.contains(&(item_size as u64)) && imms.contains(&8) {
                reserves.push((target, false));
            }
        }
        if image.arm64 {
            if let Some((_, words)) = decode_func_arm64(image, target) {
                let out_reg = words.iter().find_map(|&(_, ins)| match ins {
                    Ins::Store {
                        rn,
                        offset: 0xe8,
                        size: 8,
                        simd: false,
                        ..
                    } if rn < 29 => {
                        let has_head = words.iter().any(|&(_, other)| {
                            matches!(
                                other,
                                Ins::Store {
                                    rn: r2,
                                    offset: 0xd8,
                                    size: 16,
                                    simd: true,
                                    ..
                                } if r2 == rn
                            )
                        });
                        has_head.then_some(rn)
                    }
                    _ => None,
                });
                let loads_shared = out_reg.is_some_and(|out_r| {
                    words.iter().any(|&(_, ins)| {
                        matches!(
                            ins,
                            Ins::Load {
                                rn,
                                offset: 0x10,
                                size: 8,
                                simd: false,
                                ..
                            } if rn < 29 && rn != out_r
                        )
                    })
                });
                if loads_shared {
                    builders.push(target);
                }
            }
        } else if let Some((_, code)) = decode_func_x86(image, target) {
            let stores_tooltip = code.iter().any(|last| {
                last.code() == Code::Mov_rm64_r64
                    && last.memory_displacement64() == 0xe8
                    && code.iter().any(|first| {
                        first.code() == Code::Movups_xmmm128_xmm
                            && first.memory_displacement64() == 0xd8
                            && first.memory_base() == last.memory_base()
                    })
            });
            if stores_tooltip {
                builders.push(target);
            }
        }
    }
    if reserves.is_empty() && image.arm64 {
        if let Some((_, words)) = decode_func_arm64(image, map_from) {
            for (idx, &(_, ins)) in words.iter().enumerate() {
                if let Ins::Bl(raw_target) = ins {
                    let window = &words[idx.saturating_sub(6)..idx];
                    let sets_align = window.iter().any(|&(_, wi)| matches!(wi, Ins::Mov { rd: 3, imm: 8 }));
                    let sets_size = window
                        .iter()
                        .any(|&(_, wi)| matches!(wi, Ins::Mov { rd: 4, imm } if imm == item_size as u64));
                    if sets_align && sets_size {
                        reserves.push((unwrap_arm64_branch(image, raw_target), true));
                    }
                }
            }
        }
    }
    if reserves.is_empty() && !image.arm64 {
        if let Some((_, code)) = decode_func_x86(image, map_from) {
            for (idx, call) in code.iter().enumerate() {
                let passes = |value: u64| {
                    code[idx.saturating_sub(6)..idx]
                        .iter()
                        .any(|ins| ins.op_count() == 2 && ins.try_immediate(1).is_ok_and(|imm| imm == value))
                };
                if call.code() == Code::Call_rel32_64 && passes(8) && passes(item_size as u64) {
                    reserves.push((call.near_branch_target() as usize, true));
                }
            }
        }
    }
    reserves.sort_unstable();
    reserves.dedup();
    let [(reserve_badges, reserve_is_raw)] = reserves[..] else {
        return Err(format!(
            "Vec<BadgeItem>::reserve not unique ({} matches)",
            reserves.len()
        ));
    };

    builders.sort_unstable();
    builders.dedup();
    let [badge_item_new] = builders[..] else {
        return Err(format!(
            "BadgeItem::new_with_tooltip not unique ({} matches)",
            builders.len()
        ));
    };

    Ok(Targets {
        collect_badge_items,
        reserve_badges,
        reserve_is_raw,
        badge_item_new,
        item_size,
    })
}

pub fn install(image: &Image) -> String {
    let targets = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("badges: {err}"),
    };
    #[cfg(target_arch = "x86_64")]
    if let Err(refusal) = crate::utils::arguments::forwards(image, targets.collect_badge_items, COLLECT_ARGUMENTS) {
        return refusal.describe("badges: collector");
    }
    #[cfg(target_arch = "aarch64")]
    let detour = eq_collect_badges_entry as *const () as usize;
    #[cfg(target_arch = "x86_64")]
    let detour = collect_detour as *const () as usize;
    RESERVE_BADGES.store(targets.reserve_badges, Ordering::Relaxed);
    RESERVE_IS_RAW.store(targets.reserve_is_raw, Ordering::Relaxed);
    BADGE_ITEM_NEW.store(targets.badge_item_new, Ordering::Relaxed);
    BADGE_ITEM_SIZE.store(targets.item_size, Ordering::Relaxed);
    // SAFETY: targets.collect_badge_items starts with a relocatable stack-frame prologue and
    // matches the detour's ABI (&mut BadgeMapIter, sret Vec<BadgeItem> in x8 or as the first argument).
    match unsafe { Hook::install(targets.collect_badge_items, detour, &COLLECT_TRAMP) } {
        Ok(_) => format!(
            "badges: hooked ProfileBadges collector at {:#x} (reserve={:#x}, item_new={:#x})",
            targets.collect_badge_items, targets.reserve_badges, targets.badge_item_new
        ),
        Err(err) => {
            log(&format!("badges: hook failed: {err}"));
            format!("badges: hook failed: {err}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Address, Pins, Size};

    #[test]
    fn locates_profile_badges_hooks() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let found = locate(&image).ok();
            let mut pins = Pins::open(&image, "badges");
            pins.pin(
                "collect",
                found.map(|found| Address(found.collect_badge_items - image.base)),
            );
            pins.pin("reserve", found.map(|found| Address(found.reserve_badges - image.base)));
            pins.pin(
                "item_new",
                found.map(|found| Address(found.badge_item_new - image.base)),
            );
            pins.pin("item_size", found.map(|found| Size(found.item_size)));
            if let Some(found) = found.filter(|_| !image.arm64) {
                assert_eq!(
                    crate::utils::arguments::forwards(&image, found.collect_badge_items, 2),
                    Ok(()),
                    "{variable}"
                );
            }
        }
    }
}
