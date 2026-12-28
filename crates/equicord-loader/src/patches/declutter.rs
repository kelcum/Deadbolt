use std::sync::{
    OnceLock,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

use iced_x86::{Code, Instruction, Mnemonic, Register};

use super::locate::{functions_referencing, x86_code};
use crate::api::settings_model;
use crate::utils::image::{Callees, Image};

static PROFILE_TAG: OnceLock<usize> = OnceLock::new();

// The profile builds an optional tag before its trigger. Follow the builder's
// own absent-tag path so it also drops the unused element id.
fn profile_tag(image: &Image) -> Option<usize> {
    let mut sites = Vec::new();
    for key in image
        .find(b"profile-tagprofile-tag-select")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
    {
        let Some(profile) = image.function_start(key) else {
            continue;
        };
        for trigger in image
            .find(b"profile-tag-trigger")
            .into_iter()
            .flat_map(|at| image.lea_refs(at))
        {
            if trigger <= key || image.function_start(trigger) != Some(profile) {
                continue;
            }
            for pair in x86_code(image, key, trigger).windows(2) {
                let [call, check] = pair else { continue };
                if call.code() != Code::Call_rel32_64
                    || check.code() != Code::Cmp_rm32_imm8
                    || check.immediate8() as i8 != -3
                {
                    continue;
                }
                if let Some(site) = profile_tag_guard(image, call) {
                    sites.push(site);
                }
            }
        }
    }
    let [site] = sites[..] else { return None };
    Some(site)
}

fn profile_tag_guard(image: &Image, call: &Instruction) -> Option<usize> {
    let builder = call.near_branch_target() as usize;
    let (start, end) = image.function_bounds(builder)?;
    if start != builder || image.only_caller(builder) != Some(call.ip() as usize) {
        return None;
    }
    absent_tag_branch(&x86_code(image, start, end))
}

fn absent_tag_branch(code: &[Instruction]) -> Option<usize> {
    // The builder saves its output pointer before checking the optional tag.
    // Only skip construction if the empty result goes to that same pointer.
    let index = code
        .iter()
        .position(|i| i.flow_control() != iced_x86::FlowControl::Next)?;
    let [save, test, skip, ..] = code.get(index.checked_sub(2)?..)? else {
        return None;
    };
    if save.mnemonic() != Mnemonic::Mov
        || save.op1_register() != Register::RCX
        || save.op0_register() == Register::None
        || test.code() != Code::Cmp_rm64_imm8
        || test.immediate8() as i8 != -1
        || test.memory_base() != Register::R8
        || skip.code() != Code::Je_rel8_64
    {
        return None;
    }
    let target = code.iter().position(|i| i.ip() == skip.near_branch_target())?;
    let [none, arg, drop, ret, ..] = &code[target..] else {
        return None;
    };
    (target > index
        && none.code() == Code::Mov_rm64_imm32
        && none.immediate32() as i32 == -3
        && none.memory_base() == save.op0_register()
        && none.memory_index() == Register::None
        && none.memory_displacement64() == 0
        && arg.mnemonic() == Mnemonic::Mov
        && arg.op0_register() == Register::RCX
        && arg.op1_register() == Register::RDX
        && drop.code() == Code::Call_rel32_64
        && ret.mnemonic() == Mnemonic::Mov
        && ret.op0_register() == Register::RAX
        && ret.op1_register() == save.op0_register())
    .then_some(skip.ip() as usize)
}

static HOVER_PREPAINT: OnceLock<usize> = OnceLock::new();

fn hover_prepaint(image: &Image) -> Option<usize> {
    let markers = functions_referencing(image, b"mana-tracked-hover");
    if markers.len() != 1 {
        return None;
    }
    image.function_start(image.only_caller(*markers.first()?)?)
}

fn apply_profile_tag() {
    let hide = settings_model::get_or("plugins.Declutter.enabled", false)
        && settings_model::get_or("plugins.Declutter.removeClanTag", true);
    crate::components::gpui::surface_layers::set_hidden_profile_hover(HOVER_PREPAINT.get().copied().filter(|_| hide));
    let Some(&site) = PROFILE_TAG.get() else { return };
    // SAFETY: the located short JE and JMP have the same displacement.
    if !unsafe { crate::utils::sys::write_code(site, &[if hide { 0xeb } else { 0x74 }]) } {
        crate::log("Declutter: could not update profile tag visibility");
    }
}

static BOOST_GOAL: OnceLock<usize> = OnceLock::new();

// The channel list tests the optional boost goal before appending its row and key.
// Require the skip branch to span that key but not the following actions divider.
fn boost_goal(image: &Image) -> Option<usize> {
    let mut sites = Vec::new();
    let dividers: Vec<_> = image
        .find(b"divider-actions")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    for label in image.find(b"boost-goal") {
        for key in image.lea_refs(label) {
            let Some(start) = image.function_start(key) else {
                continue;
            };
            let Some(divider) = dividers
                .iter()
                .copied()
                .filter(|&at| at > key && image.function_start(at) == Some(start))
                .min()
            else {
                continue;
            };
            for pair in x86_code(image, start, key).windows(2) {
                let [test, skip] = pair else { continue };
                if test.code() == Code::Test_rm8_imm8
                    && test.immediate8() == 1
                    && skip.mnemonic() == Mnemonic::Je
                    && (key + 1..divider).contains(&(skip.near_branch_target() as usize))
                {
                    sites.push(test.next_ip() as usize - 1);
                }
            }
        }
    }
    let [site] = sites[..] else { return None };
    Some(site)
}

static DECORATIONS: OnceLock<[usize; 2]> = OnceLock::new();

// The avatar chooses between two optional images before constructing the sprite.
// Follow the first fallback to the second and verify that the last one produces None.
fn decorations(image: &Image) -> Option<[usize; 2]> {
    let sprites = functions_referencing(image, b"decoration-sprite");
    let mut sites = Vec::new();
    for key in image.find(b"mana-avatar").into_iter().flat_map(|at| image.lea_refs(at)) {
        let Some(start) = image.function_start(key) else {
            continue;
        };
        // Some builds inline the sprite constructor into the avatar renderer.
        if !sprites.contains(&start)
            && !image
                .callees(start, Callees::CALLS)
                .iter()
                .any(|at| sprites.contains(at))
        {
            continue;
        }
        let code = x86_code(image, start, key);
        let absent = |cmp: &iced_x86::Instruction, branch: &iced_x86::Instruction| {
            cmp.code() == Code::Cmp_rm64_imm8 && cmp.immediate8() == 255 && branch.code() == Code::Je_rel8_64
        };
        for window in code.windows(3) {
            let branch = &window[if window[1].code() == Code::Mov_rm32_r32 { 2 } else { 1 }];
            if !absent(&window[0], branch) {
                continue;
            }
            let Some(fallback) = code.windows(5).find(|w| w[0].ip() == branch.near_branch_target()) else {
                continue;
            };
            if fallback[0].code() != Code::Mov_r64_rm64
                || !absent(&fallback[3], &fallback[4])
                || fallback[0].op0_register() != fallback[3].op0_register()
            {
                continue;
            }
            if code.iter().any(|i| {
                i.ip() == fallback[4].near_branch_target()
                    && i.code() == Code::Mov_rm64_imm32
                    && i.immediate32() == u32::MAX
                    && i.op0_register() == fallback[0].op0_register()
            }) {
                sites.push([branch.ip() as usize, fallback[4].ip() as usize]);
            }
        }
    }
    let [pair] = sites[..] else { return None };
    Some(pair)
}

static CHAT_DECORATION: OnceLock<usize> = OnceLock::new();

// Chat builds the static and animated decoration URLs together. Find the guard
// that skips both calls for a user with no decoration.
fn chat_decoration(image: &Image) -> Option<usize> {
    let mut sites = Vec::new();
    let parents = |target| {
        image
            .call_refs(target)
            .into_iter()
            .filter_map(|at| image.function_start(at))
            .collect::<Vec<_>>()
    };
    for url in functions_referencing(image, b"\xc0\x1b/avatar-decoration-presets/") {
        for asset in parents(url).into_iter().flat_map(parents) {
            let calls = image.call_refs(asset);
            let [first, second] = calls[..] else { continue };
            let start = image.function_start(first)?;
            if image.function_start(second) != Some(start) {
                continue;
            }
            let code = x86_code(image, start, first);
            for pair in code.windows(2) {
                if pair[0].code() == Code::Cmp_rm64_imm8
                    && pair[0].immediate8() == 2
                    && pair[1].code() == Code::Je_rel32_64
                {
                    let target = pair[1].near_branch_target() as usize;
                    if target > second
                        && image.function_start(target) == Some(start)
                        && x86_code(image, first, second)
                            .iter()
                            .any(|i| i.mnemonic() == Mnemonic::Je && i.near_branch_target() as usize == target)
                    {
                        sites.push(pair[1].ip() as usize);
                    }
                }
            }
        }
    }
    let [site] = sites[..] else { return None };
    Some(site)
}

static FRAME: OnceLock<usize> = OnceLock::new();

// The card and its overflow layer share the same frame sizing function.
// Its minimum-size check returns None before allocating the frame artwork.
fn frame_check(image: &Image) -> Option<usize> {
    let callees = |users: std::collections::BTreeSet<usize>| {
        users
            .into_iter()
            .flat_map(|at| image.callees(at, Callees::CALLS))
            .collect::<std::collections::BTreeSet<_>>()
    };
    let card = callees(
        image
            .functions_in_file(b"discord-desktop-features-ui/src/profile_frame.rs")
            .into_iter()
            .map(|(start, _)| start)
            .chain(functions_referencing(image, b"profile-frame-past"))
            .collect(),
    );
    let cover = callees(functions_referencing(image, b"profile-frame-cover-"));
    let mut sites = Vec::new();
    for &start in card.intersection(&cover) {
        let Some((_, end)) = image.function_bounds(start) else {
            continue;
        };
        let code = x86_code(image, start, end);
        for pair in code.windows(2) {
            if pair[0].mnemonic() != Mnemonic::Ucomiss || pair[1].code() != Code::Jbe_rel32_64 {
                continue;
            }
            let target = pair[1].near_branch_target();
            if target > pair[1].ip()
                && code.iter().any(|i| {
                    i.ip() == target
                        && i.code() == Code::Mov_rm64_imm32
                        && i.memory_base() != iced_x86::Register::None
                        && i.memory_displacement64() == 0
                        && i.immediate32() == u32::MAX
                })
            {
                sites.push(pair[1].ip() as usize);
            }
        }
    }
    let [site] = sites[..] else { return None };
    Some(site)
}

fn skip_if_absent(site: usize, hide: bool) {
    // SAFETY: the verified near JE and NOP + JMP share the same length and destination.
    if !unsafe { crate::utils::sys::write_code(site, if hide { &[0x90, 0xe9] } else { &[0x0f, 0x84] }) } {
        crate::log("Declutter: could not update cosmetic visibility");
    }
}

static EFFECT: OnceLock<usize> = OnceLock::new();

fn profile_effect(image: &Image) -> Option<usize> {
    let mut sites = Vec::new();
    for variant in functions_referencing(image, b"profile-effect-variant") {
        for at in image.call_refs(variant) {
            let start = image.function_start(at)?;
            // The accessibility guard and missing-effect check return the same empty element.
            for w in x86_code(image, start, at).windows(3) {
                if w[0].mnemonic() == Mnemonic::Jne
                    && w[1].code() == Code::Cmp_rm64_imm8
                    && w[1].immediate8() == 255
                    && w[2].code() == Code::Je_rel32_64
                    && w[0].near_branch_target() == w[2].near_branch_target()
                {
                    sites.push(w[2].ip() as usize);
                }
            }
        }
    }
    let [site] = sites[..] else { return None };
    Some(site)
}

fn apply_effect() {
    if let Some(&site) = EFFECT.get() {
        skip_if_absent(
            site,
            settings_model::get_or("plugins.Declutter.enabled", false)
                && settings_model::get_or("plugins.Declutter.removeProfileEffect", true),
        );
    }
}

fn apply_frames() {
    let Some(&site) = FRAME.get() else { return };
    let hide = settings_model::get_or("plugins.Declutter.enabled", false)
        && settings_model::get_or("plugins.Declutter.removeProfileFrame", true);
    // SAFETY: the verified near JBE and NOP + JMP use the same displacement.
    if !unsafe { crate::utils::sys::write_code(site, if hide { &[0x90, 0xe9] } else { &[0x0f, 0x86] }) } {
        crate::log("Declutter: could not update frame visibility");
    }
}

fn apply_decorations() {
    let hide = settings_model::get_or("plugins.Declutter.enabled", false)
        && settings_model::get_or("plugins.Declutter.removeAvatarDecoration", false)
        && !settings_model::get_or("plugins.Decor.enabled", false);
    if let Some(&site) = CHAT_DECORATION.get() {
        skip_if_absent(site, hide);
    }
    let Some(sites) = DECORATIONS.get() else { return };
    for &site in sites {
        // SAFETY: both sites are short JE instructions. JMP keeps the same displacement.
        if !unsafe { crate::utils::sys::write_code(site, &[if hide { 0xeb } else { 0x74 }]) } {
            crate::log("Declutter: could not update decoration visibility");
        }
    }
}

static REBUILD_ENTRIES: AtomicBool = AtomicBool::new(false);
type CheckEntries = unsafe extern "C-unwind" fn(usize, usize) -> u8;
static CHECK_ENTRIES: OnceLock<CheckEntries> = OnceLock::new();

// Walk from the boost entry builder to the retained list that decides whether
// to reuse its entries. The model and the retained rows belong to this caller.
fn channel_entries_builder(image: &Image, mask: usize) -> Option<usize> {
    let models = functions_referencing(image, b"discord_desktop_workspace::channel_list::ChannelListModel");
    let lists = functions_referencing(image, b"discord_desktop_channel_list::mana_list::ChannelListRetained");
    let mut entry = image.function_start(mask)?;
    let mut seen = std::collections::BTreeSet::new();
    while seen.insert(entry) {
        let build = image.only_caller(entry)?;
        let owner = image.function_start(build)?;
        // Stable keeps the model reference in the immediate caller of the retained list.
        if lists.contains(&owner)
            && (models.contains(&owner)
                || image
                    .only_caller(owner)
                    .and_then(|site| image.function_start(site))
                    .is_some_and(|caller| models.contains(&caller)))
        {
            return Some(build);
        }
        entry = owner;
    }
    None
}

fn channel_entries_check(image: &Image, mask: usize) -> Option<(usize, usize)> {
    let build = channel_entries_builder(image, mask)?;
    let (start, end) = image.function_bounds(build)?;
    reuse_check(&x86_code(image, start, end), build)
}

fn reuse_check(code: &[Instruction], build: usize) -> Option<(usize, usize)> {
    // The first successful check jumps over the rebuild. The rebuild path
    // tests the same model and key again before reading the previous entries.
    let mut sites = Vec::new();
    let ops: Vec<_> = code.iter().filter(|ins| ins.mnemonic() != Mnemonic::Nop).collect();
    for at in 0..ops.len() {
        let [key, flag, model, check, test, tail @ ..] = &ops[at..] else {
            break;
        };
        // With the model in a saved register, the compiler can restore it
        // between the AL test and its branch. MOV leaves the flags intact.
        let tail = match tail {
            [reload, rest @ ..]
                if model.code() == Code::Mov_rm64_r64
                    && reload.code() == Code::Mov_r64_rm64
                    && reload.op0_register() == model.op1_register()
                    && reload.memory_base() == Register::RBP =>
            {
                rest
            }
            _ => tail,
        };
        let [skip, key2, flag2, model2, again, test2, missing, ..] = tail else {
            continue;
        };
        if check.ip() as usize >= build {
            break;
        }
        if check.code() != Code::Call_rel32_64
            || again.code() != check.code()
            || again.near_branch_target() != check.near_branch_target()
            || key.code() != Code::Mov_r64_rm64
            || key.op0_register() != Register::RDX
            || key.memory_base() != Register::RBP
            || model.op0_register() != Register::RCX
            || !match model.code() {
                Code::Mov_r64_rm64 => model.memory_base() == Register::RBP,
                Code::Mov_rm64_r64 => model.op1_register().is_gpr64(),
                _ => false,
            }
            || flag.code() != Code::Mov_rm8_imm8
            || flag.memory_base() != Register::RBP
            || key2 != key
            || model2 != model
            || flag2 != flag
        {
            continue;
        }
        if test.code() == Code::Test_rm8_r8
            && test.op0_register() == Register::AL
            && test.op1_register() == Register::AL
            && test2 == test
            && skip.mnemonic() == Mnemonic::Jne
            && skip.near_branch_target() > build as u64
            && key2.ip() == skip.next_ip()
            && missing.mnemonic() == Mnemonic::Je
            && (missing.next_ip()..build as u64).contains(&missing.near_branch_target())
            && code.iter().any(|op| op.ip() == skip.near_branch_target())
        {
            sites.push((check.ip() as usize, check.near_branch_target() as usize));
        }
    }
    let [site] = sites[..] else { return None };
    Some(site)
}

unsafe extern "C-unwind" fn check_entries(model: usize, key: usize) -> u8 {
    // SAFETY: the checked direct call passes the model and key and tests AL.
    let original = CHECK_ENTRIES.get().expect("channel entry check installed");
    let reusable = unsafe { original(model, key) };
    // Only force a cache miss on the next check after a setting change.
    if REBUILD_ENTRIES.load(Ordering::Acquire) && REBUILD_ENTRIES.swap(false, Ordering::AcqRel) {
        return 0;
    }
    reusable
}

fn install_channel_refresh(image: &Image, mask: usize) -> Result<(), String> {
    let (site, original) = channel_entries_check(image, mask).ok_or("channel entry cache unavailable")?;
    crate::utils::hook::replace_direct_call(image, site, original, check_entries as *const () as usize, || {
        // SAFETY: the two matching calls load RCX and RDX and consume a byte in AL.
        let check = unsafe { std::mem::transmute::<usize, CheckEntries>(original) };
        CHECK_ENTRIES.set(check).map_err(|_| "channel check already registered")
    })
}

fn apply_boost() {
    let Some(&site) = BOOST_GOAL.get() else { return };
    let hide = settings_model::get_or("plugins.Declutter.enabled", false)
        && settings_model::get_or("plugins.Declutter.removeServerBoostInfo", true);
    // SAFETY: only the verified test's single-byte mask changes. Zero takes the normal absent-row branch.
    if !unsafe { crate::utils::sys::write_code(site, &[u8::from(!hide)]) } {
        crate::log("Declutter: could not update boost goal visibility");
    } else if CHECK_ENTRIES.get().is_some() {
        REBUILD_ENTRIES.store(true, Ordering::Release);
    }
}

static INVISIBLE_WARNING: OnceLock<[usize; 2]> = OnceLock::new();

// The popout checks the same status range twice, first for its accessible
// label and then for the caution icon. Both use unsigned comparisons.
fn invisible_warning(image: &Image) -> Option<[usize; 2]> {
    let renderers = functions_referencing(image, b"acct-status-caution");
    if renderers.len() != 1 {
        return None;
    }
    let call = image.only_caller(*renderers.first()?)?;
    let start = image.function_start(call)?;
    if !functions_referencing(image, b"CUSTOM_STATUS_INVISIBLE_STATUS_CAUTION").contains(&start)
        || !functions_referencing(image, b"account-status-list-item").contains(&start)
    {
        return None;
    }
    warning_checks(&x86_code(image, start, call))
}

fn warning_checks(code: &[Instruction]) -> Option<[usize; 2]> {
    let mut sites = Vec::new();
    for (i, block) in code.windows(4).enumerate() {
        let [zero, save, label, omit] = block else { continue };
        if zero.mnemonic() != Mnemonic::Xor
            || zero.op0_register() != Register::EAX
            || zero.op1_register() != Register::EAX
            || save.code() != Code::Mov_rm32_r32
            || save.op1_register() != Register::ECX
            || save.memory_base() != Register::RBP
            || label.code() != Code::Cmp_rm8_imm8
            || label.op0_register() != Register::CL
            || label.immediate8() != 2
            || omit.mnemonic() != Mnemonic::Cmovae
            || omit.op1_register() != Register::RAX
        {
            continue;
        }
        for row in code[i + 4..].windows(3) {
            let [icon, output, show] = row else { continue };
            if icon.code() == Code::Cmp_rm8_imm8
                && icon.memory_base() == save.memory_base()
                && icon.memory_displacement64() == save.memory_displacement64()
                && icon.immediate8() == label.immediate8()
                && output.mnemonic() == Mnemonic::Lea
                && output.memory_base() == Register::RBP
                && show.mnemonic() == Mnemonic::Setb
                && show.memory_base() == output.op0_register()
                && show.memory_displacement64() == 0
            {
                sites.push([label.next_ip() as usize - 1, icon.next_ip() as usize - 1]);
            }
        }
    }
    let [pair] = sites[..] else { return None };
    Some(pair)
}

fn apply_warning() {
    let Some(sites) = INVISIBLE_WARNING.get() else { return };
    let hide = settings_model::get_or("plugins.Declutter.enabled", false)
        && settings_model::get_or("plugins.Declutter.removeInvisibleWarning", false);
    for &site in sites {
        // SAFETY: changing only the verified upper bounds to zero makes the
        // display range empty without modifying the user's presence.
        if !unsafe { crate::utils::sys::write_code(site, &[if hide { 0 } else { 2 }]) } {
            crate::log("Declutter: could not update invisible warning");
        }
    }
}

fn apply_gift() {
    let hide = settings_model::get_or("plugins.Declutter.enabled", false)
        && settings_model::get_or("plugins.Declutter.removeGiftButton", false);
    crate::components::gpui::surface_layers::set_hidden_gift(hide);
}

fn changed(path: &str) {
    match path {
        "plugins.Declutter.enabled" => {
            apply_effect();
            apply_frames();
            apply_decorations();
            apply_boost();
            apply_profile_tag();
            apply_warning();
            apply_gift();
        }
        "plugins.Declutter.removeGiftButton" => apply_gift(),
        "plugins.Declutter.removeInvisibleWarning" => apply_warning(),
        "plugins.Declutter.removeClanTag" => apply_profile_tag(),
        "plugins.Declutter.removeProfileEffect" => apply_effect(),
        "plugins.Declutter.removeProfileFrame" => apply_frames(),
        "plugins.Declutter.removeAvatarDecoration" | "plugins.Decor.enabled" => apply_decorations(),
        "plugins.Declutter.removeServerBoostInfo" => apply_boost(),
        // The renderer reads this preference when it builds each name.
        "plugins.Declutter.removeDisplayNameStyles" => {}
        _ => return,
    }
    // Native changes do not invalidate cached rows through the stylesheet registry.
    crate::plugin_api::surface_classes::redraw();
}

pub fn install(image: &Image) -> String {
    if let Some((target, field)) = name_preference(image) {
        let _ = NAME_FIELD.set(field);
        // SAFETY: the preference callback takes an output buffer and the app.
        if let Err(e) = unsafe {
            crate::utils::hook::Hook::install(target, name_preferences as *const () as usize, &NAME_PREFERENCE)
        } {
            crate::log(&format!("Declutter: preference {e}"));
        }
    } else {
        crate::log("Declutter: preference not found");
    }
    if let Some(target) = emoji_rows(image) {
        // SAFETY: the category builder takes the three arguments forwarded by filter_rows.
        if let Err(error) =
            unsafe { crate::utils::hook::Hook::install(target, filter_rows as *const () as usize, &EMOJI_ROWS) }
        {
            crate::log(&format!("Declutter: emoji rows {error}"));
        }
    } else {
        crate::log("Declutter: emoji rows unavailable");
    }
    fn register<T>(slot: &OnceLock<T>, site: Option<T>, name: &str) {
        if let Some(site) = site {
            let _ = slot.set(site);
        } else {
            crate::log(&format!("Declutter: {name} check not found"));
        }
    }
    register(&EFFECT, profile_effect(image), "profile effect");
    register(&HOVER_PREPAINT, hover_prepaint(image), "tracked hover");
    register(&PROFILE_TAG, profile_tag(image), "profile tag");
    register(&FRAME, frame_check(image), "profile frame");
    register(&CHAT_DECORATION, chat_decoration(image), "chat decoration");
    register(&DECORATIONS, decorations(image), "avatar decoration");
    register(&INVISIBLE_WARNING, invisible_warning(image), "invisible warning");
    let boost = boost_goal(image);
    register(&BOOST_GOAL, boost, "boost goal");
    if settings_model::get_or("plugins.Declutter.enabled", false) {
        changed("plugins.Declutter.enabled");
    }
    if let Some(mask) = boost
        && let Err(error) = install_channel_refresh(image, mask)
    {
        crate::log(&format!("Declutter: {error}"));
    }
    settings_model::on_change(changed);
    "Declutter: registered visibility settings".into()
}

static EMOJI_ROWS: AtomicUsize = AtomicUsize::new(0);

fn emoji_rows(image: &Image) -> Option<usize> {
    let mut found = std::collections::BTreeSet::new();
    for picker in functions_referencing(image, b"premium emoji") {
        for target in image.callees(picker, Callees::CALLS) {
            let Some((_, end)) = image.function_bounds(target) else {
                continue;
            };
            let code = x86_code(image, target, end.min(target + 1024));
            if code.windows(3).any(|w| {
                w[0].code() == Code::Mov_r64_rm64
                    && w[0].memory_base() == iced_x86::Register::RDX
                    && w[0].memory_displacement64() == 8
                    && w[1].code() == Code::Mov_r64_rm64
                    && w[1].memory_base() == iced_x86::Register::RDX
                    && w[1].memory_displacement64() == 16
                    && w[2].code() == Code::Imul_r64_rm64_imm8
                    && w[2].immediate8() == 120
            }) && code
                .iter()
                .any(|i| i.code() == Code::Mov_rm64_r64 && i.memory_displacement64() == 96)
                && code
                    .iter()
                    .any(|i| i.mnemonic() == Mnemonic::Lea && i.memory_displacement64() == 32)
            {
                if let Err(e) = crate::utils::arguments::forwards(image, target, 3) {
                    crate::log(&e.describe("Declutter: picker"));
                    continue;
                }
                found.insert(target);
            }
        }
    }
    (found.len() == 1).then(|| *found.first().unwrap())
}

type Rows = unsafe extern "C-unwind" fn(usize, *const usize, usize) -> usize;

unsafe extern "C-unwind" fn filter_rows(out: usize, model: *const usize, query: usize) -> usize {
    // SAFETY: the verified picker helper borrows its input and returns the new model through out.
    let original: Rows = unsafe { std::mem::transmute(EMOJI_ROWS.load(Ordering::Acquire)) };
    if !settings_model::get_or("plugins.Declutter.enabled", false)
        || !settings_model::get_or("plugins.Declutter.removeUnavailableEmojiPicker", true)
    {
        return unsafe { original(out, model, query) };
    }
    // Keep category indices stable. The rail and grid both refer to the same table.
    type Row = [std::mem::MaybeUninit<usize>; 4];
    // SAFETY: the builder reads two Vec headers followed by four words. Rows
    // are borrowed for this call only. Phoenix clones the entries it retains.
    unsafe {
        let categories = model.add(1).read() as *const u8;
        let count = model.add(2).read();
        let rows = model.add(4).read() as *const Row;
        let len = model.add(5).read();
        if count == 0 || len == 0 || count > 4096 || len > 100_000 {
            return original(out, model, query);
        }
        let locked = |i: usize| {
            let category = categories.add(i * 120);
            category.add(113).read() == 3 && category.add(112).read() == 1
        };
        if !(0..count).any(locked) {
            return original(out, model, query);
        }
        let mut visible = Vec::new();
        for row in std::slice::from_raw_parts(rows, len) {
            // The header stores its index in word 1, a content row after its Vec.
            let header = (row[0].assume_init() as isize) < 0;
            let index = row[if header { 1 } else { 3 }].assume_init();
            if index >= count {
                return original(out, model, query);
            }
            if !locked(index) {
                visible.push(*row);
            }
        }
        // Phoenix inserts a divider at the boundary of each locked group, even
        // for empty sections. Omit those boundaries in the temporary layout only.
        type Category = [std::mem::MaybeUninit<usize>; 15];
        let mut layout = std::slice::from_raw_parts(categories.cast::<Category>(), count).to_vec();
        for (index, section) in layout.iter_mut().enumerate() {
            if locked(index) {
                section.as_mut_ptr().cast::<u8>().add(112).write(0);
            }
        }
        let mut view = model.cast::<[std::mem::MaybeUninit<usize>; 10]>().read();
        view[0].write(layout.capacity());
        view[1].write(layout.as_ptr() as usize);
        view[3].write(visible.capacity());
        view[4].write(visible.as_ptr() as usize);
        view[5].write(visible.len());
        original(out, view.as_ptr().cast(), query)
    }
}

// The profile's styled name builder falls back to plain text for missing
// cosmetics, disabled name styles or reduced motion. The profile also reads
// the same accessibility snapshot directly. Require both paths to agree.
fn name_preference(image: &Image) -> Option<(usize, usize)> {
    let mut matches = std::collections::BTreeSet::new();
    for profile in functions_referencing(image, b"profile-tagprofile-tag-select") {
        let calls = image.callees(profile, Callees::CALLS);
        for &builder in &calls {
            let Some((_, end)) = image.function_bounds(builder) else {
                continue;
            };
            let code = x86_code(image, builder, end.min(builder + 256));
            for w in code.windows(5) {
                if w[0].code() != Code::Call_rel32_64
                    || !calls.contains(&(w[0].near_branch_target() as usize))
                    || w[1].code() != Code::Cmp_rm8_imm8
                    || w[1].immediate8() != 1
                    || w[2].mnemonic() != Mnemonic::Jne
                    || w[3].code() != Code::Cmp_rm8_imm8
                    || w[3].immediate8() != 0
                    || w[4].mnemonic() != Mnemonic::Jne
                    || w[2].near_branch_target() != w[4].near_branch_target()
                {
                    continue;
                }
                let offset = w[1].memory_displacement64() as usize;
                let target = w[0].near_branch_target() as usize;
                if offset < 16
                    && code.windows(2).any(|p| {
                        p[0].code() == Code::Cmp_rm64_imm8
                            && p[0].immediate8() == 255
                            && p[1].mnemonic() == Mnemonic::Je
                            && p[1].near_branch_target() == w[2].near_branch_target()
                    })
                    && crate::utils::arguments::forwards(image, target, 2).is_ok()
                {
                    matches.insert((target, offset));
                }
            }
        }
    }
    (matches.len() == 1).then(|| *matches.first().unwrap())
}

static NAME_PREFERENCE: AtomicUsize = AtomicUsize::new(0);
static NAME_FIELD: OnceLock<usize> = OnceLock::new();

unsafe extern "C-unwind" fn name_preferences(out: *mut u8, app: usize) -> *mut u8 {
    type Preferences = unsafe extern "C-unwind" fn(*mut u8, usize) -> *mut u8;
    // SAFETY: the builder receives a caller-owned accessibility snapshot.
    let original: Preferences = unsafe { std::mem::transmute(NAME_PREFERENCE.load(Ordering::Acquire)) };
    let result = unsafe { original(out, app) };
    if result == out
        && !out.is_null()
        && let Some(&field) = NAME_FIELD.get()
        && settings_model::get_or("plugins.Declutter.enabled", false)
        && settings_model::get_or("plugins.Declutter.removeDisplayNameStyles", true)
    {
        // SAFETY: only the byte checked by the name renderer changes, never the stored preference.
        unsafe { out.add(field).write(0) };
    }
    result
}

#[cfg(test)]
#[test]
fn declutter_visibility_sites() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let image = &image;
    let sites = [
        ("invisible warning", invisible_warning(image).is_some()),
        ("boost goal", boost_goal(image).is_some()),
        (
            "channel list cache",
            boost_goal(image)
                .and_then(|site| channel_entries_check(image, site))
                .is_some(),
        ),
        ("avatar decoration", decorations(image).is_some()),
        ("chat decoration", chat_decoration(image).is_some()),
        (
            "library row",
            !functions_referencing(image, b"dm-library-link").is_empty(),
        ),
        (
            "family center row",
            !functions_referencing(image, b"dm-family-center-link").is_empty(),
        ),
        ("tracked hover", hover_prepaint(image).is_some()),
        ("profile tag", profile_tag(image).is_some()),
        ("profile frame", frame_check(image).is_some()),
        ("profile effect", profile_effect(image).is_some()),
        ("emoji rows", emoji_rows(image).is_some()),
        ("name preference", name_preference(image).is_some()),
    ];
    let missing: Vec<_> = sites
        .iter()
        .filter_map(|(name, found)| (!found).then_some(name))
        .collect();
    assert!(missing.is_empty(), "missing Declutter sites: {missing:?}");
}

#[cfg(test)]
#[test]
fn declutter_rejects_incompatible_tag_cleanup() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let site = profile_tag(&image).expect("profile tag branch");
    let (start, end) = image.function_bounds(site).unwrap();
    let mut code = x86_code(&image, start, end);
    let skip = code.iter().find(|i| i.ip() == site as u64).unwrap();
    let target = code.iter().position(|i| i.ip() == skip.near_branch_target()).unwrap();
    let store = code[target];
    code[target].set_memory_base(Register::RSP);
    assert_eq!(absent_tag_branch(&code), None);
    code[target] = store;
    code[target + 2].set_code(Code::Nopd);
    assert_eq!(absent_tag_branch(&code), None);
}

#[cfg(test)]
#[test]
fn declutter_requires_matching_warning_checks() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let [label, icon] = invisible_warning(&image).expect("account warning");
    let (start, end) = image.function_bounds(label).unwrap();
    let mut code = x86_code(&image, start, end);
    assert_eq!(warning_checks(&code), Some([label, icon]));
    let i = code.iter().position(|ins| ins.next_ip() as usize == icon + 1).unwrap();
    code[i].set_immediate8(1);
    assert!(warning_checks(&code).is_none());
    code[i].set_immediate8(2);
    code[i].set_memory_base(Register::RSP);
    assert!(warning_checks(&code).is_none());
}

#[cfg(test)]
#[test]
fn declutter_requires_the_same_cache_check_on_both_paths() {
    let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
        return;
    };
    let mask = boost_goal(&image).unwrap();
    let (check, target) = channel_entries_check(&image, mask).unwrap();
    let (start, end) = image.function_bounds(check).unwrap();
    let mut code = x86_code(&image, start, end);
    let second = code
        .iter()
        .position(|ins| {
            ins.ip() > check as u64 && ins.code() == Code::Call_rel32_64 && ins.near_branch_target() == target as u64
        })
        .unwrap();
    let build = channel_entries_builder(&image, mask).unwrap();
    assert_eq!(reuse_check(&code, build), Some((check, target)));
    code[second].set_near_branch64(0);
    assert!(reuse_check(&code, build).is_none());
}
