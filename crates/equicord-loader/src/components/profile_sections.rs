//! Live native User Profile Sections (`equicord.ui.profileSections`) injection hook.
//!
//! Locates Phoenix's user profile popout body (`Div` sret) and full user profile
//! modal body (`AnyElement` sret) via the call graph from `"USER_PROFILE_MEMBER_SINCE"`,
//! disambiguated by `"bot-profile-tos"` (popout) and `"pb-roles-toggle-ix"` (modal) —
//! zero hex byte patterns. When visible `profile_section` entries are registered in
//! `api::extensions`, appends a compact native Equicord section card containing
//! clickable entries that dispatch `equicord:extension-click`.

use std::collections::{BTreeSet, HashSet};
use std::sync::atomic::AtomicUsize;
#[cfg(target_arch = "x86_64")]
use std::sync::atomic::Ordering;
use std::sync::Mutex;
#[cfg(target_arch = "x86_64")]
use std::sync::OnceLock;

use iced_x86::{Code, Decoder, DecoderOptions, Instruction, Register};
use serde_json::json;

use crate::components::gpui::{self, Div, Gpui};
use crate::utils::image::Image;

static POPOUT_TRAMP: AtomicUsize = AtomicUsize::new(0);
static MODAL_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "x86_64")]
static CARD_USER: OnceLock<usize> = OnceLock::new();

const MAX_PROFILE_SECTIONS: usize = 8;
const HOST_DIV_SIZE: usize = 0x88;
#[cfg(target_arch = "x86_64")]
const BODY_ARGUMENTS: usize = 5;
#[cfg(all(target_arch = "x86_64", windows))]
const ABOUT_ARGUMENTS: usize = 5;
#[cfg(all(target_arch = "x86_64", not(windows)))]
const ABOUT_ARGUMENTS: usize = 8;

static INTERNED: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);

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

fn functions_referencing(image: &Image, needle: &[u8]) -> BTreeSet<usize> {
    image
        .find(needle)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect()
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
#[derive(Debug, Clone, Copy)]
pub struct ProfileSectionHooks {
    pub popout_div: usize,
    pub modal_any: usize,
}

/// Locate Phoenix's profile popout (`Div`) and full profile modal (`AnyElement`) body renderers.
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn locate_profile_section_hooks(image: &Image) -> Result<ProfileSectionHooks, String> {
    let member_since_fns: Vec<usize> = functions_referencing(image, b"USER_PROFILE_MEMBER_SINCE")
        .into_iter()
        .collect();
    let [intl_fn] = member_since_fns[..] else {
        return Err(format!(
            "USER_PROFILE_MEMBER_SINCE helper not unique ({} matches)",
            member_since_fns.len()
        ));
    };

    let callers: BTreeSet<usize> = image
        .call_refs(intl_fn)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    let popout_refs = functions_referencing(image, b"bot-profile-tos");
    let modal_refs = functions_referencing(image, b"pb-roles-toggle-ix");

    let popouts: Vec<usize> = callers.intersection(&popout_refs).copied().collect();
    let modals: Vec<usize> = callers.intersection(&modal_refs).copied().collect();

    let [popout_div] = popouts[..] else {
        return Err(format!(
            "profile popout renderer not unique ({} matches; callers={})",
            popouts.len(),
            callers.len()
        ));
    };
    let [modal_any] = modals[..] else {
        return Err(format!(
            "profile modal renderer not unique ({} matches; callers={})",
            modals.len(),
            callers.len()
        ));
    };

    Ok(ProfileSectionHooks { popout_div, modal_any })
}

#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProfileBodies {
    pub popout_any: usize,
    pub about_div: usize,
    pub card_user: usize,
}

#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
fn function_using(image: &Image, needle: &[u8]) -> Result<usize, String> {
    let found: Vec<usize> = functions_referencing(image, needle).into_iter().collect();
    let [function] = found[..] else {
        return Err(format!(
            "{} not unique ({} matches)",
            String::from_utf8_lossy(needle),
            found.len()
        ));
    };
    Ok(function)
}

#[cfg_attr(target_arch = "aarch64", allow(dead_code))]
pub fn locate_profile_bodies(image: &Image) -> Result<ProfileBodies, String> {
    let popout_any = function_using(image, b"profile_upsell.profile_popout")?;
    let about_div = function_using(image, b"prof-add-connection")?;
    if !functions_referencing(image, b"profile-bio-emoji").contains(&about_div) {
        return Err("the about section has no profile-bio-emoji".to_owned());
    }
    let footer =
        function_using(image, b"prof-footer-view-full").or_else(|_| function_using(image, b"prof-view-full"))?;
    let (start, end) = image
        .function_bounds(footer)
        .ok_or_else(|| format!("no bounds for the card footer at {footer:#x}"))?;
    let code = image
        .read(start, end - start)
        .ok_or_else(|| format!("card footer at {start:#x} outside the image"))?;
    let plain_load = |ins: &Instruction| {
        (ins.code() == Code::Mov_r64_rm64
            && ins.memory_index() == Register::None
            && !matches!(
                ins.memory_base(),
                Register::None | Register::RIP | Register::RSP | Register::RBP
            ))
        .then(|| (ins.memory_base(), ins.memory_displacement64() as usize))
    };
    let decoded: Vec<Instruction> = Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
        .into_iter()
        .collect();
    let mut offsets: Vec<usize> = decoded
        .windows(3)
        .filter_map(|loads| {
            let [(card, user), (tag_base, 0), (id_base, 8)] =
                [plain_load(&loads[0])?, plain_load(&loads[1])?, plain_load(&loads[2])?]
            else {
                return None;
            };
            (user >= 0x100 && card == tag_base && card == id_base).then_some(user)
        })
        .collect();
    offsets.sort_unstable();
    offsets.dedup();
    let [card_user] = offsets[..] else {
        return Err(format!("user id in the card not unique ({} matches)", offsets.len()));
    };
    Ok(ProfileBodies {
        popout_any,
        about_div,
        card_user,
    })
}

fn on_profile_section_click(arg: &'static str) {
    let mut parts = arg.splitn(3, '\x1f');
    let (Some(slot), Some(owner), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
        return;
    };
    let ctx = crate::api::extensions::live_context();
    let mut payload = json!({
        "slot": slot,
        "owner": owner,
        "id": id,
    });
    if ctx.user_id != 0 {
        payload["userId"] = json!(ctx.user_id.to_string());
    }
    if ctx.channel_id != 0 {
        payload["channelId"] = json!(ctx.channel_id.to_string());
    }
    if ctx.guild_id != 0 {
        payload["guildId"] = json!(ctx.guild_id.to_string());
    }
    crate::bridge::dispatch_event("equicord:extension-click", payload);
}

fn short_label(entry: &crate::api::extensions::ExtensionEntry, max_chars: usize) -> String {
    let raw = entry.meta["title"]
        .as_str()
        .or_else(|| entry.meta["label"].as_str())
        .or_else(|| entry.meta["text"].as_str())
        .or_else(|| entry.meta["tooltip"].as_str())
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

fn build_profile_sections_div(
    g: &Gpui,
    entries: &[crate::api::extensions::ExtensionEntry],
) -> Option<Div> {
    if entries.is_empty() {
        return None;
    }
    let mut card = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.width(1.0);
        style.px::<4>(style.layout.padding, 8.0);
        style.px::<4>(style.layout.corner_radii, 8.0);
        style.px::<2>(style.layout.gap, 6.0);
        style.border();
        style.background([0.65, 0.08, 0.16, 0.45]);
    });
    let heading = g.text("EQUICORD", 11.0, 700.0, [0.65, 0.12, 0.78, 1.0]);
    card = g.child(card, heading);

    // Lazily allocate `row` only when at least one button entry is rendered so we never
    // leak an unused host `Div` when all entries are custom `UiNode`s.
    let mut row: Option<Div> = None;
    for entry in entries.iter().take(MAX_PROFILE_SECTIONS) {
        if entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
            let owner = intern(&entry.owner);
            let id = intern(&entry.id);
            let rendered = crate::components::settings::tabs::plugins::render_extension_node(
                g,
                "profile_section",
                owner,
                id,
                &entry.meta["node"],
            );
            card = g.child(card, rendered);
            continue;
        }
        let mut r = row.take().unwrap_or_else(|| {
            g.style(g.flex(g.div()), |style| {
                style.width(1.0);
                style.put(style.layout.flex_wrap, 1u8);
                style.px::<2>(style.layout.gap, 6.0);
                style.put(style.layout.align_items, 4u8);
            })
        });
        let arg = intern(&format!("profile_section\x1f{}\x1f{}", entry.owner, entry.id));
        let icon = g.valid_icon(&entry.meta).map(intern);
        let has_label = entry.meta["title"]
            .as_str()
            .or_else(|| entry.meta["label"].as_str())
            .or_else(|| entry.meta["text"].as_str())
            .is_some_and(|s| !s.trim().is_empty());
        let icon_only = entry.meta["iconOnly"].as_bool().unwrap_or(!has_label)
            && entry.meta["showLabel"].as_bool() != Some(true);
        if let (Some(icon_path), true) = (icon, icon_only) {
            let tooltip = intern(&short_label(entry, 32));
            let (color, hover, bg) = Gpui::slot_icon_colors(&entry.meta);
            let btn = g.slot_icon_button(
                arg,
                tooltip,
                icon_path,
                28.0,
                18.0,
                6.0,
                color,
                hover,
                bg,
                on_profile_section_click,
            );
            r = g.child(r, btn);
        } else {
            let label = intern(&short_label(entry, 24));
            let variant = Gpui::slot_button_variant(&entry.meta);
            r = g.button_for_icon(r, arg, label, variant, 0, icon, on_profile_section_click);
        }
        row = Some(r);
    }
    if let Some(r) = row {
        card = g.child(card, r);
    }
    Some(card)
}

fn entry_matches_profile_user(
    entry: &crate::api::extensions::ExtensionEntry,
    user_str: &str,
    guild_str: &str,
    ch_str: &str,
) -> bool {
    if entry.meta["hidden"].as_bool() == Some(true) || entry.meta["visible"].as_bool() == Some(false) {
        return false;
    }
    if let Some(aid) = entry.meta["authorId"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        if user_str.is_empty() || aid != user_str {
            return false;
        }
    }
    crate::api::extensions::entry_matches_context(entry, "", ch_str, guild_str, user_str)
}

fn visible_profile_sections() -> Vec<crate::api::extensions::ExtensionEntry> {
    let all = crate::api::extensions::visible_for_slot("profile_section");
    if all.is_empty() {
        return all;
    }
    let ctx = crate::api::extensions::live_context();
    let user_str = if ctx.user_id != 0 { ctx.user_id.to_string() } else { String::new() };
    let guild_str = if ctx.guild_id != 0 { ctx.guild_id.to_string() } else { String::new() };
    let ch_str = if ctx.channel_id != 0 { ctx.channel_id.to_string() } else { String::new() };
    let mut seen = HashSet::new();
    all.into_iter()
        .filter(|e| entry_matches_profile_user(e, &user_str, &guild_str, &ch_str))
        .filter(|e| seen.insert((e.owner.clone(), e.id.clone())))
        .collect()
}

extern "C" fn eq_profile_div_post(out: *mut u8, user_id: u64) {
    if crate::api::extensions::is_snowflake(user_id) {
        crate::api::extensions::record_profile_user(user_id);
    }
    if out.is_null() || !gpui::is_ready() {
        return;
    }
    let entries = visible_profile_sections();
    if entries.is_empty() {
        return;
    }
    let g = Gpui;
    let Some(section) = build_profile_sections_div(&g, &entries) else {
        return;
    };
    let mut orig_slot = core::mem::MaybeUninit::<Div>::zeroed();
    // SAFETY: `out` holds the initialized 0x88-byte host `Div` returned by Phoenix's profile
    // popout body. Copying exactly `HOST_DIV_SIZE` bytes avoids reading/writing past the sret slot.
    let orig = unsafe {
        core::ptr::copy_nonoverlapping(out, orig_slot.as_mut_ptr().cast::<u8>(), HOST_DIV_SIZE);
        orig_slot.assume_init()
    };
    let updated = core::mem::ManuallyDrop::new(g.child(orig, section));
    // SAFETY: writes exactly the 0x88-byte moved `Div` back into the caller's sret buffer.
    unsafe {
        core::ptr::copy_nonoverlapping((&*updated as *const Div).cast::<u8>(), out, HOST_DIV_SIZE);
    }
}

extern "C" fn eq_profile_any_post(out: *mut [u64; 4], user_id: u64) {
    if crate::api::extensions::is_snowflake(user_id) {
        crate::api::extensions::record_profile_user(user_id);
    }
    if out.is_null() || !gpui::is_ready() {
        return;
    }
    // SAFETY: `out` holds the initialized 32-byte `AnyElement` (or `Option<AnyElement>`) from modal body.
    let orig = unsafe { *out };
    if orig[0] == 0 {
        return;
    }
    let entries = visible_profile_sections();
    if entries.is_empty() {
        return;
    }
    let g = Gpui;
    let Some(section) = build_profile_sections_div(&g, &entries) else {
        return;
    };
    let outer = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.width(1.0);
        style.px::<2>(style.layout.gap, 8.0);
    });
    let outer = g.push_any(outer, orig);
    let outer = g.child(outer, section);
    // SAFETY: `orig` was moved into `outer`; `into_any` writes the replacement `AnyElement` into `out`.
    g.into_any(outer, out.cast());
}

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_profile_popout_entry();
    fn eq_profile_modal_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_profile_popout_entry",
    ".p2align 2",
    "_eq_profile_popout_entry:",
    "    stp x29, x30, [sp, #-32]!",
    "    mov x29, sp",
    "    stp x19, x20, [sp, #16]",
    "    mov x19, x8",
    "    mov x20, #0",
    "    cbz x0, 1f",
    "    cmp x0, #0x10000",
    "    b.lo 1f",
    "    ldr x20, [x0, #0x2658]",
    "1:",
    "    adrp x16, {pop_tramp}@PAGE",
    "    ldr x16, [x16, {pop_tramp}@PAGEOFF]",
    "    blr x16",
    "    mov x0, x19",
    "    mov x1, x20",
    "    bl {pop_post}",
    "    ldp x19, x20, [sp, #16]",
    "    ldp x29, x30, [sp], #32",
    "    ret",
    ".globl _eq_profile_modal_entry",
    ".p2align 2",
    "_eq_profile_modal_entry:",
    "    stp x29, x30, [sp, #-32]!",
    "    mov x29, sp",
    "    stp x19, x20, [sp, #16]",
    "    mov x19, x8",
    "    mov x20, #0",
    "    cbz x0, 2f",
    "    cmp x0, #0x10000",
    "    b.lo 2f",
    "    ldr x20, [x0, #0x2658]",
    "2:",
    "    adrp x16, {mod_tramp}@PAGE",
    "    ldr x16, [x16, {mod_tramp}@PAGEOFF]",
    "    blr x16",
    "    mov x0, x19",
    "    mov x1, x20",
    "    bl {mod_post}",
    "    ldp x19, x20, [sp, #16]",
    "    ldp x29, x30, [sp], #32",
    "    ret",
    pop_tramp = sym POPOUT_TRAMP,
    pop_post = sym eq_profile_div_post,
    mod_tramp = sym MODAL_TRAMP,
    mod_post = sym eq_profile_any_post,
);

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    use crate::utils::hook::Hook;
    let hooks = match locate_profile_section_hooks(image) {
        Ok(h) => h,
        Err(err) => return format!("profile_sections: {err}"),
    };
    // SAFETY: both targets have zero stack arguments and standard `x8` sret return slots.
    let pop_hook = match unsafe {
        Hook::install(
            hooks.popout_div,
            eq_profile_popout_entry as *const () as usize,
            &POPOUT_TRAMP,
        )
    } {
        Ok(h) => h,
        Err(err) => return format!("profile_sections: popout hook failed: {err}"),
    };
    let mod_hook = match unsafe {
        Hook::install(
            hooks.modal_any,
            eq_profile_modal_entry as *const () as usize,
            &MODAL_TRAMP,
        )
    } {
        Ok(h) => h,
        Err(err) => return format!("profile_sections: modal hook failed: {err}"),
    };
    std::mem::forget(pop_hook);
    std::mem::forget(mod_hook);
    format!(
        "profile_sections: hooked popout at {:#x} and modal at {:#x}",
        hooks.popout_div - image.base,
        hooks.modal_any - image.base
    )
}

#[cfg(target_arch = "x86_64")]
type Body = extern "C-unwind" fn(*mut u8, usize, usize, usize, usize) -> *mut u8;

#[cfg(target_arch = "x86_64")]
fn card_user(card: usize) -> u64 {
    match CARD_USER.get() {
        // SAFETY: `card` is the card Phoenix is rendering, and the offset was located in its footer.
        Some(&offset) if card >= 0x10000 => unsafe { ((card + offset) as *const u64).read_unaligned() },
        _ => 0,
    }
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn popout_detour(out: *mut u8, card: usize, a: usize, b: usize, cx: usize) -> *mut u8 {
    // SAFETY: set before the entry is patched.
    let original: Body = unsafe { core::mem::transmute(POPOUT_TRAMP.load(Ordering::Acquire)) };
    let result = original(out, card, a, b, cx);
    eq_profile_any_post(out.cast(), card_user(card));
    result
}

#[cfg(all(target_arch = "x86_64", windows))]
extern "C-unwind" fn about_detour(out: *mut u8, card: usize, a: usize, b: usize, cx: usize) -> *mut u8 {
    // SAFETY: set before the entry is patched.
    let original: Body = unsafe { core::mem::transmute(MODAL_TRAMP.load(Ordering::Acquire)) };
    let result = original(out, card, a, b, cx);
    eq_profile_div_post(out, card_user(card));
    result
}

#[cfg(all(target_arch = "x86_64", not(windows)))]
type About = extern "C-unwind" fn(*mut u8, usize, usize, usize, usize, usize, usize, usize) -> *mut u8;

#[cfg(all(target_arch = "x86_64", not(windows)))]
#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn about_detour(
    out: *mut u8,
    card: usize,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
) -> *mut u8 {
    // SAFETY: set before the entry is patched.
    let original: About = unsafe { core::mem::transmute(MODAL_TRAMP.load(Ordering::Acquire)) };
    let result = original(out, card, a, b, c, d, e, f);
    eq_profile_div_post(out, card_user(card));
    result
}

#[cfg(target_arch = "x86_64")]
pub fn install(image: &Image) -> String {
    use crate::utils::hook::Hook;
    let bodies = match locate_profile_bodies(image) {
        Ok(bodies) => bodies,
        Err(err) => return format!("profile_sections: {err}"),
    };
    for (target, what, count) in [
        (bodies.popout_any, "popout body", BODY_ARGUMENTS),
        (bodies.about_div, "about section", ABOUT_ARGUMENTS),
    ] {
        if let Err(refusal) = crate::utils::arguments::forwards(image, target, count) {
            return refusal.describe(&format!("profile_sections: {what}"));
        }
    }
    let _ = CARD_USER.set(bodies.card_user);
    // SAFETY: both targets start the builders found by their strings, return their element in the sret
    // they take first, and the detours forward every argument the check counted.
    match unsafe {
        Hook::install_all(&[
            (bodies.popout_any, popout_detour as *const () as usize, &POPOUT_TRAMP),
            (bodies.about_div, about_detour as *const () as usize, &MODAL_TRAMP),
        ])
    } {
        Ok(()) => format!(
            "profile_sections: hooked popout at {:#x} and about section at {:#x}, user at card {:#x}",
            bodies.popout_any - image.base,
            bodies.about_div - image.base,
            bodies.card_user
        ),
        Err((target, err)) => format!("profile_sections: hook at {target:#x} failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Offset, Pins};

    #[test]
    fn locates_profile_sections_hooks() {
        let Some((_mem, image)) = load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let hooks = locate_profile_section_hooks(&image).expect("profile_sections hooks");
        let mut pins = Pins::open(&image, "profile_sections");
        pins.address("popout_div", hooks.popout_div);
        pins.address("modal_any", hooks.modal_any);
    }

    #[test]
    fn locates_the_x86_profile_bodies_and_the_card_user() {
        for (variable, about_arguments) in [("EQUICORD_TEST_PE", 5), ("EQUICORD_TEST_ELF", 8)] {
            let Some((_mem, image)) = load(variable) else {
                continue;
            };
            let bodies = locate_profile_bodies(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "profile_sections");
            pins.address("popout_any", bodies.popout_any);
            pins.address("about_div", bodies.about_div);
            pins.pin("card_user_offset", Offset(bodies.card_user));
            assert_eq!(crate::utils::arguments::forwards(&image, bodies.popout_any, 5), Ok(()));
            assert_eq!(
                crate::utils::arguments::forwards(&image, bodies.about_div, about_arguments),
                Ok(())
            );
        }
    }
}
