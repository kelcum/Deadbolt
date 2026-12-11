// Live native injection of `api::badges` (Equicord/Vencord donors, Contributors, and
// plugin-registered badges) into Phoenix's `ProfileBadges` `Vec<BadgeItem>` collector.
// Uses string and call-graph anchors (no hex byte signatures).

#[cfg(target_arch = "aarch64")]
use std::collections::HashSet;
#[cfg(target_arch = "aarch64")]
use std::panic::{catch_unwind, AssertUnwindSafe};
#[cfg(target_arch = "aarch64")]
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(target_arch = "aarch64")]
use std::sync::Mutex;

#[cfg(target_arch = "aarch64")]
use crate::api::{badges, SharedString};
#[cfg(target_arch = "aarch64")]
use crate::log;
use crate::utils::arm64::{self, Ins};
#[cfg(target_arch = "aarch64")]
use crate::utils::hook::Hook;
use crate::utils::image::Image;

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
const DISPLAY_BADGE_SIZE: usize = 0x1d8;
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
const BADGE_ITEM_SIZE: usize = 0x130;
#[cfg(target_arch = "aarch64")]
const USER_ID_PTR_OFFSET: usize = 0x40;
#[cfg(target_arch = "aarch64")]
const MAX_INJECTED_BADGES: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub struct Targets {
    pub collect_badge_items: usize,
    pub reserve_badges: usize,
    pub badge_item_new: usize,
}

#[cfg(target_arch = "aarch64")]
static COLLECT_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static RESERVE_BADGES: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static BADGE_ITEM_NEW: AtomicUsize = AtomicUsize::new(0);

#[cfg(target_arch = "aarch64")]
#[repr(C)]
struct RawVecBadgeItem {
    cap: usize,
    ptr: *mut u8,
    len: usize,
}

#[cfg(target_arch = "aarch64")]
#[repr(C, align(8))]
struct BadgeItem([u8; BADGE_ITEM_SIZE]);

#[cfg(target_arch = "aarch64")]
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

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C" fn eq_collect_badges_detour(iter: *mut u8, out: *mut RawVecBadgeItem) {
    let tramp = COLLECT_TRAMP.load(Ordering::Acquire);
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

    // SAFETY: tramp is the original collect_badge_items entry; ABI passes iter in x0, sret in x8.
    unsafe { eq_call_collect_badges_tramp(tramp, iter, out) };

    if user_id == 0 || out.is_null() {
        return;
    }
    let reserve_ptr = RESERVE_BADGES.load(Ordering::Relaxed);
    let item_new = BADGE_ITEM_NEW.load(Ordering::Relaxed);
    if reserve_ptr == 0 || item_new == 0 {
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
        // SAFETY: out is a valid Vec<BadgeItem> returned by collect_badge_items; reserve_ptr is Vec<BadgeItem>::reserve.
        let v = unsafe { &mut *out };
        if v.cap.saturating_sub(v.len) < add_count {
            let reserve: extern "C" fn(*mut RawVecBadgeItem, usize) = unsafe { core::mem::transmute(reserve_ptr) };
            reserve(out, add_count);
        }
        if v.ptr.is_null() || v.cap.saturating_sub(v.len) < add_count {
            return;
        }

        // Shift existing badges right when injecting START-position badges.
        if !start_badges.is_empty() && v.len > 0 {
            unsafe {
                core::ptr::copy(
                    v.ptr,
                    v.ptr.add(start_badges.len() * BADGE_ITEM_SIZE),
                    v.len * BADGE_ITEM_SIZE,
                );
            }
        }
        for (idx, b) in start_badges.iter().enumerate() {
            let tooltip = SharedString::new(intern_str(&b.description));
            let mut item = BadgeItem([0u8; BADGE_ITEM_SIZE]);
            unsafe {
                eq_call_badge_item_new(
                    item_new,
                    b.icon_src.as_ptr(),
                    b.icon_src.len(),
                    &tooltip,
                    item.0.as_mut_ptr(),
                );
                core::ptr::copy_nonoverlapping(
                    item.0.as_ptr(),
                    v.ptr.add(idx * BADGE_ITEM_SIZE),
                    BADGE_ITEM_SIZE,
                );
            }
        }
        v.len += start_badges.len();

        for b in &end_badges {
            let tooltip = SharedString::new(intern_str(&b.description));
            let mut item = BadgeItem([0u8; BADGE_ITEM_SIZE]);
            unsafe {
                eq_call_badge_item_new(
                    item_new,
                    b.icon_src.as_ptr(),
                    b.icon_src.len(),
                    &tooltip,
                    item.0.as_mut_ptr(),
                );
                core::ptr::copy_nonoverlapping(
                    item.0.as_ptr(),
                    v.ptr.add(v.len * BADGE_ITEM_SIZE),
                    BADGE_ITEM_SIZE,
                );
            }
            v.len += 1;
        }
    }));
}

type Decoded = ((usize, usize), Vec<(usize, Ins)>);

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn decode_func_arm64(image: &Image, func: usize) -> Option<Decoded> {
    let (from, to) = image.function_bounds(func)?;
    if from != func || to <= from || to - from > 0x20_000 {
        return None;
    }
    let bytes = image.read(from, to - from)?;
    let words = bytes
        .chunks_exact(4)
        .enumerate()
        .map(|(i, chunk)| {
            let at = from + i * 4;
            (at, arm64::decode(u32::from_le_bytes(chunk.try_into().unwrap()), at))
        })
        .collect();
    Some(((from, to), words))
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn has_imm(words: &[(usize, Ins)], imm: u64) -> bool {
    words
        .iter()
        .any(|&(_, ins)| matches!(ins, Ins::Mov { imm: v, .. } if v == imm))
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn locate_arm64(image: &Image) -> Result<Targets, String> {
    // 1. Anchor on "Customize your badges" and find the unique `collect_badge_items` callee
    //    across all referencing functions (whose body mentions both 0x1d8 and 0x130).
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

    // 2. Find `collect_badge_items`: callee of badge section that mentions both 0x1d8 and 0x130.
    let mut collectors = Vec::new();
    for &(sec_from, sec_to) in &section_funcs {
        for (_, target) in image.calls_in(sec_from, sec_to) {
            if let Some(((c_from, c_to), cwords)) = decode_func_arm64(image, target) {
                if has_imm(&cwords, DISPLAY_BADGE_SIZE as u64) && has_imm(&cwords, BADGE_ITEM_SIZE as u64) {
                    collectors.push((c_from, c_to));
                }
            }
        }
    }
    collectors.sort_unstable();
    collectors.dedup();
    let [(collect_badge_items, collect_to)] = collectors[..] else {
        return Err(format!(
            "collect_badge_items not unique ({} matches)",
            collectors.len()
        ));
    };

    // 3. Find `map_display_badges`: callee of `collect_badge_items` that also mentions both 0x1d8 and 0x130.
    let mut mappers = Vec::new();
    for (_, target) in image.calls_in(collect_badge_items, collect_to) {
        if let Some(((m_from, m_to), mwords)) = decode_func_arm64(image, target) {
            if has_imm(&mwords, DISPLAY_BADGE_SIZE as u64) && has_imm(&mwords, BADGE_ITEM_SIZE as u64) {
                mappers.push((m_from, m_to));
            }
        }
    }
    mappers.sort_unstable();
    mappers.dedup();
    let [(map_from, map_to)] = mappers[..] else {
        return Err(format!("map_display_badges not unique ({} matches)", mappers.len()));
    };

    // 4. Inside `map_display_badges`, locate `Vec<BadgeItem>::reserve` (small function with 0x130 + align 8)
    //    and `BadgeItem::new_with_tooltip` (stores SharedString at [x19 + 0xe8] and finishes via helper).
    let mut reserves = Vec::new();
    let mut builders = Vec::new();
    for (_, target) in image.calls_in(map_from, map_to) {
        if let Some(((_, _), words)) = decode_func_arm64(image, target) {
            if words.len() <= 14 && has_imm(&words, BADGE_ITEM_SIZE as u64) && has_imm(&words, 8) {
                reserves.push(target);
            }
            let stores_tooltip = words.iter().any(|&(_, ins)| {
                matches!(
                    ins,
                    Ins::Store {
                        rn: 19,
                        offset: 0xe8,
                        size: 8,
                        ..
                    }
                )
            });
            let loads_shared = words.iter().any(|&(_, ins)| {
                matches!(
                    ins,
                    Ins::Load {
                        rn: 20,
                        offset: 0x10,
                        size: 8,
                        ..
                    }
                )
            });
            if stores_tooltip && loads_shared {
                builders.push(target);
            }
        }
    }
    reserves.sort_unstable();
    reserves.dedup();
    let [reserve_badges] = reserves[..] else {
        return Err(format!("Vec<BadgeItem>::reserve not unique ({} matches)", reserves.len()));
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
        badge_item_new,
    })
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn locate(image: &Image) -> Result<Targets, String> {
    if image.arm64 {
        locate_arm64(image)
    } else {
        Err("x86_64 profile badges locator pending PE/ELF verification".to_owned())
    }
}

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    let targets = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("badges: {err}"),
    };
    RESERVE_BADGES.store(targets.reserve_badges, Ordering::Relaxed);
    BADGE_ITEM_NEW.store(targets.badge_item_new, Ordering::Relaxed);
    // SAFETY: targets.collect_badge_items starts with a relocatable stack-frame prologue and
    // matches eq_collect_badges_entry's ARM64 ABI (x0 = &mut BadgeMapIter, x8 = sret Vec<BadgeItem>).
    match unsafe {
        Hook::install(
            targets.collect_badge_items,
            eq_collect_badges_entry as *const () as usize,
            &COLLECT_TRAMP,
        )
    } {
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

    #[test]
    fn locates_profile_badges_hooks() {
        let Some((_memory, image)) = load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let found = locate(&image).expect("badges locator should resolve on macOS Mach-O");
        assert!(found.collect_badge_items > image.base, "{found:?}");
        assert!(found.reserve_badges > image.base, "{found:?}");
        assert!(found.badge_item_new > image.base, "{found:?}");
        assert_ne!(found.collect_badge_items, found.reserve_badges);
        assert_ne!(found.collect_badge_items, found.badge_item_new);
    }
}
