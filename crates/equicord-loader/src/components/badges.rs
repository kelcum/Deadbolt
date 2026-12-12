use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Mutex;

use iced_x86::{Code, Decoder, DecoderOptions, Register};
use serde_json::json;

use crate::api::badges::{self, ProfileBadge, Source};
use crate::components::gpui::{self, Div, Gpui, MODAL_SIZE_LG, MODAL_SIZE_SM};
use crate::plugins::{self, natives};
use crate::utils::arm64::{self, Ins};
use crate::utils::image::Image;

#[cfg(target_arch = "x86_64")]
const ROW_ARGUMENTS: usize = 7;
const TEXT: [f32; 4] = [0.0, 0.0, 0.96, 1.0];
const LINK: [f32; 4] = [0.556, 0.95, 0.50, 1.0];
const MENU_BACKGROUND: [f32; 4] = [0.66, 0.08, 0.07, 0.99];
const MENU_HOVER: [f32; 4] = [0.65, 0.09, 0.22, 1.0];
const DONOR_EMOJIS: [&str; 2] = [
    "https://cdn.discordapp.com/emojis/1026533070955872337.png",
    "https://cdn.discordapp.com/emojis/1026533090627174460.png",
];
const TRANSLATOR: &str = "Equicord Translator";
// The settings card grid virtualizes against the settings scroll past 24 rows of two.
const CARDS_PER_GRID: usize = 48;

static ROW_TRAMP: AtomicUsize = AtomicUsize::new(0);
static USER_OFFSET: AtomicUsize = AtomicUsize::new(0);
static MENU: Mutex<Option<&'static str>> = Mutex::new(None);
static MODAL_USER: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub builder: usize,
    pub user_offset: usize,
}

fn functions_referencing(image: &Image, needle: &[u8]) -> Vec<usize> {
    let mut found: Vec<usize> = image
        .find(needle)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

pub fn locate(image: &Image) -> Result<Row, String> {
    let overflow = functions_referencing(image, b"PROFILE_USER_BADGES_OVERFLOW_COUNT");
    let found: Vec<usize> = functions_referencing(image, b"Customize your badges")
        .into_iter()
        .filter(|function| overflow.contains(function))
        .collect();
    let [builder] = found[..] else {
        return Err(format!("badge row builder not unique ({} matches)", found.len()));
    };
    let (start, end) = image
        .function_bounds(builder)
        .ok_or_else(|| format!("no bounds for the badge row builder at {builder:#x}"))?;
    let code = image
        .read(start, (end - start).min(0x100))
        .ok_or_else(|| format!("badge row builder at {start:#x} outside the image"))?;
    let profile_field = |offset: u64| (0x80..0x1000).contains(&offset).then_some(offset as usize);
    let user_offset = if image.arm64 {
        code.as_chunks::<4>().0.iter().enumerate().find_map(|(i, word)| {
            match arm64::decode(u32::from_le_bytes(*word), start + i * 4) {
                Ins::Load {
                    rn,
                    offset,
                    size: 8,
                    simd: false,
                    ..
                } if rn < 29 => profile_field(offset as u64),
                _ => None,
            }
        })
    } else {
        Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
            .into_iter()
            .find_map(|ins| {
                (ins.code() == Code::Mov_r64_rm64
                    && ins.memory_index() == Register::None
                    && !matches!(
                        ins.memory_base(),
                        Register::None | Register::RSP | Register::RBP | Register::RIP
                    ))
                .then(|| profile_field(ins.memory_displacement64()))
                .flatten()
            })
    }
    .ok_or("the badge row builder reads no profile user")?;
    Ok(Row { builder, user_offset })
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_badge_row_entry",
    ".p2align 2",
    "_eq_badge_row_entry:",
    "    stp x29, x30, [sp, #-48]!",
    "    mov x29, sp",
    "    stp x19, x20, [sp, #16]",
    "    str x21, [sp, #32]",
    "    mov x19, x8",
    "    mov x20, x4",
    "    mov x21, x5",
    "    adrp x16, {tramp}@PAGE",
    "    ldr x16, [x16, {tramp}@PAGEOFF]",
    "    blr x16",
    "    mov x0, x19",
    "    mov x1, x20",
    "    mov x2, x21",
    "    bl {post}",
    "    ldr x21, [sp, #32]",
    "    ldp x19, x20, [sp, #16]",
    "    ldp x29, x30, [sp], #48",
    "    ret",
    tramp = sym ROW_TRAMP,
    post = sym eq_badge_row_post,
);

#[cfg(target_arch = "aarch64")]
extern "C" {
    fn eq_badge_row_entry();
}

#[cfg(target_arch = "x86_64")]
type Builder = extern "C-unwind" fn(*mut [u64; 4], usize, usize, usize, usize, *const u8, *mut c_void) -> *mut [u64; 4];

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn row_detour(
    out: *mut [u64; 4],
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    profile: *const u8,
    app: *mut c_void,
) -> *mut [u64; 4] {
    // SAFETY: set before the entry is patched.
    let original: Builder = unsafe { core::mem::transmute(ROW_TRAMP.load(Ordering::Acquire)) };
    let result = original(out, a, b, c, d, profile, app);
    eq_badge_row_post(out, profile, app);
    result
}

extern "C" fn eq_badge_row_post(out: *mut [u64; 4], profile: *const u8, app: *mut c_void) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let offset = USER_OFFSET.load(Ordering::Relaxed);
        if out.is_null() || (profile as usize) < 0x10000 || app.is_null() || offset == 0 || !gpui::is_ready() {
            return;
        }
        // SAFETY: profile is the props the builder read the user from at this offset.
        let user = unsafe { profile.add(offset).cast::<u64>().read_unaligned() };
        if !crate::api::extensions::is_snowflake(user) {
            return;
        }
        crate::api::extensions::record_profile_user(user);
        let guild = match crate::api::extensions::live_context().guild_id {
            0 => String::new(),
            id => id.to_string(),
        };
        let shown = badges::for_profile(&user.to_string(), &guild);
        if shown.is_empty() {
            return;
        }
        // SAFETY: out holds the Option<AnyElement> the builder returned, None is a first word of zero.
        let native = unsafe {
            let value = *out;
            (*out)[0] = 0;
            value
        };
        let g = Gpui;
        let row = gpui::render_with_app(app, || {
            let row = g.style(g.flex(g.div()), |style| {
                style.put(style.layout.flex_wrap, 1u8);
                style.put(style.layout.align_items, 4u8);
                style.px::<2>(style.layout.gap, 4.0);
            });
            let mut row = shown.iter().enumerate().fold(row, |row, (index, badge)| {
                g.child(row, icon(&g, user, &guild, index, badge))
            });
            if native[0] != 0 {
                row = g.push_any(row, native);
            }
            row
        });
        g.into_any(row, out.cast());
    }));
}

fn icon(g: &Gpui, user: u64, guild: &str, index: usize, badge: &ProfileBadge) -> Div {
    let token = gpui::intern(format!("badge\x1f{user}\x1f{guild}\x1f{index}"));
    let round = match &badge.source {
        Source::EquicordDonor | Source::VencordDonor => true,
        Source::Contributor => badge.text("id") != Some("vencord_contributor_badge"),
        Source::Plugin { owner, .. } => owner == "GlobalBadges",
    };
    let image = match badge.text("iconSrc") {
        Some(url) if round => g.raster_image(gpui::intern(url.to_owned()), 18.0, 9.0),
        Some(url) => g.raster_image(gpui::intern(url.to_owned()), 20.0, 0.0),
        None => g.div(),
    };
    let tooltip = gpui::intern(badge.text("description").unwrap_or_default().to_owned());
    let cell = g.slot_glyph_button(token, tooltip, image, 22.0, 4.0, None, on_click);
    let cell = g.attach_right_click(cell, token, on_context);
    if *MENU.lock().unwrap_or_else(|err| err.into_inner()) != Some(token) {
        return cell;
    }
    let mut menu = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.put(style.layout.position, 1u8);
        style.px::<1>(style.layout.inset, 26.0);
        style.px::<1>(style.layout.inset + 24, 0.0);
        style.px::<1>(style.layout.size, 220.0);
        style.px::<4>(style.layout.padding, 6.0);
        style.px::<4>(style.layout.corner_radii, 8.0);
        style.background(MENU_BACKGROUND);
        style.border();
    });
    for (field, label, icon, copy) in [
        ("description", "Copy Badge Name", "icons/Copy.svg", "name"),
        ("iconSrc", "Copy Badge Image Link", "icons/Link.svg", "link"),
    ] {
        if badge.text(field).is_none() {
            continue;
        }
        let item = g.style(g.flex(g.div()), |style| {
            style.px::<4>(style.layout.padding, 8.0);
            style.px::<2>(style.layout.gap, 8.0);
            style.put(style.layout.align_items, 4u8);
            style.px::<4>(style.layout.corner_radii, 4.0);
        });
        let item = g.hover_background(item, MENU_HOVER);
        let item = g.attach_left_click(item, gpui::intern(format!("{token}\x1f{copy}")), on_copy);
        let item = g.child(item, g.hover_icon(icon, 16.0, TEXT, TEXT));
        menu = g.child(menu, g.child(item, g.text(label, 14.0, 500.0, TEXT)));
    }
    g.deferred_overlay(cell, menu, Some(close_menu))
}

fn find(token: &str) -> Option<(u64, String, ProfileBadge)> {
    let mut parts = token.split('\x1f').skip(1);
    let user: u64 = parts.next()?.parse().ok()?;
    let guild = parts.next()?.to_owned();
    let index: usize = parts.next()?.parse().ok()?;
    let badge = badges::for_profile(&user.to_string(), &guild).into_iter().nth(index)?;
    Some((user, guild, badge))
}

fn dispatch(user: u64, guild: String, badge: &ProfileBadge, context: bool) {
    if let Source::Plugin { owner, key, index } = &badge.source {
        crate::bridge::dispatch_event(
            "equicord:badge-click",
            json!({
                "owner": owner,
                "key": key,
                "index": index,
                "userId": user.to_string(),
                "guildId": guild,
                "context": context,
            }),
        );
    }
}

fn on_click(token: &'static str) {
    let Some((user, guild, badge)) = find(token) else {
        return;
    };
    if let Some(link) = badge.text("link") {
        let _ = natives::call("openExternal", &json!([link]));
    }
    match badge.source {
        Source::Contributor => {
            MODAL_USER.store(user, Ordering::Relaxed);
            let name = display_name(user);
            let _ = gpui::open_custom_view_modal(name, MODAL_SIZE_LG, contributor_modal);
        }
        Source::EquicordDonor if badge.text("description") == Some(TRANSLATOR) => {
            if !gpui::open_custom_view_modal(TRANSLATOR, MODAL_SIZE_SM, translator_modal) {
                open_link("https://weblate.equicord.org/projects/equicord/");
            }
        }
        Source::EquicordDonor => {
            if !gpui::open_custom_view_modal("Equicord Donor", MODAL_SIZE_SM, donor_modal) {
                open_link("https://github.com/sponsors/thororen1234");
            }
        }
        Source::VencordDonor => {
            if !gpui::open_custom_view_modal("Vencord Donor", MODAL_SIZE_SM, donor_modal) {
                open_link("https://github.com/sponsors/Vendicated");
            }
        }
        Source::Plugin { .. } => dispatch(user, guild, &badge, false),
    }
}

fn on_context(token: &'static str, app: *mut c_void) {
    let Some((user, guild, badge)) = find(token) else {
        return;
    };
    match &badge.source {
        Source::Plugin { owner, .. } if owner != "GlobalBadges" => dispatch(user, guild, &badge, true),
        Source::Contributor => {}
        _ => {
            *MENU.lock().unwrap_or_else(|err| err.into_inner()) = Some(token);
            Gpui::notify_current_view(app);
        }
    }
}

fn close_menu(app: *mut c_void) {
    if MENU.lock().unwrap_or_else(|err| err.into_inner()).take().is_some() {
        Gpui::notify_current_view(app);
    }
}

fn on_copy(arg: &'static str, app: *mut c_void) {
    let Some((token, copy)) = arg.rsplit_once('\x1f') else {
        return;
    };
    let field = if copy == "name" { "description" } else { "iconSrc" };
    if let Some(text) = find(token).and_then(|(_, _, badge)| badge.text(field).map(str::to_owned)) {
        if natives::call("copyToClipboard", &json!([text])).is_ok() {
            let _ = natives::call("showToast", &json!(["Copied to clipboard!", "success"]));
        }
    }
    close_menu(app);
}

fn display_name(user: u64) -> &'static str {
    #[cfg(any(windows, target_os = "macos"))]
    if let Some(name) = crate::api::users::get(user)
        .as_ref()
        .and_then(|found| found["username"].as_str())
        .filter(|name| !name.is_empty())
    {
        return gpui::intern(name.to_owned());
    }
    let author = plugins::all()
        .into_iter()
        .flat_map(|plugin| plugin.authors)
        .find(|author| author.id == user)
        .map(|author| author.name);
    author.unwrap_or_else(|| gpui::intern(user.to_string()))
}

fn open_link(url: &'static str) {
    let _ = natives::call("openExternal", &json!([url]));
}

fn centered(g: &Gpui, gap: f32) -> Div {
    g.style(g.flex(g.div()), |style| {
        style.width(1.0);
        style.put(style.layout.align_items, 4u8);
        style.put(style.layout.justify_content, 4u8);
        style.px::<2>(style.layout.gap, gap);
    })
}

fn special_modal(
    g: &Gpui,
    images: &[(&'static str, f32)],
    lines: &[&'static str],
    button: &'static str,
    click: fn(),
) -> Div {
    let pictures = images.iter().fold(centered(g, 16.0), |row, &(url, size)| {
        g.child(row, g.raster_image(url, size, 0.0))
    });
    let text = lines.iter().fold(g.stack(12.0), |text, &line| {
        g.child(text, g.text(line, 16.0, 0.0, TEXT))
    });
    let body = g.child(g.child(g.stack(16.0), pictures), text);
    g.child(body, g.button(centered(g, 0.0), button, 0, click))
}

fn donor_modal(g: &Gpui, title: &'static str) -> Div {
    let images = [(DONOR_EMOJIS[0], 64.0), (DONOR_EMOJIS[1], 64.0)];
    if title == "Equicord Donor" {
        special_modal(
            g,
            &images,
            &[
                "This Badge is a special perk for Equicord (Not Vencord) Donors",
                "Please consider supporting the development of Equicord by becoming a donor. It would mean a lot! :3",
            ],
            "Donate",
            || open_link("https://github.com/sponsors/thororen1234"),
        )
    } else {
        special_modal(
            g,
            &images,
            &[
                "This Badge is a special perk for Vencord Donors",
                "Please consider supporting the development of Vencord by becoming a donor. It would mean a lot!!",
            ],
            "Donate",
            || open_link("https://github.com/sponsors/Vendicated"),
        )
    }
}

fn translator_modal(g: &Gpui, _: &'static str) -> Div {
    special_modal(
        g,
        &[("https://badge.equicord.org/translator.png", 96.0)],
        &["Awarded to contributors who expand Equicord's language support by translating content for the community."],
        "Translate Here",
        || open_link("https://weblate.equicord.org/projects/equicord/"),
    )
}

fn contributor_modal(g: &Gpui, name: &'static str) -> Div {
    let user = MODAL_USER.load(Ordering::Relaxed);
    let mut authored: Vec<_> = plugins::all()
        .into_iter()
        .filter(|plugin| !plugin.name.ends_with("API") && plugin.authors.iter().any(|author| author.id == user))
        .collect();
    authored.sort_by_key(|plugin| plugin.required);
    let mut header = g.style(g.flex(g.div()), |style| {
        style.put(style.layout.align_items, 4u8);
        style.px::<2>(style.layout.gap, 12.0);
    });
    if let Some(avatar) = g.native_avatar(user, name, 4) {
        header = g.child(header, avatar);
    }
    header = g.child(header, g.text(name, 20.0, 700.0, TEXT));
    let summary = match authored.len() {
        0 => vec![
            (
                gpui::intern(format!("{name} has not made any plugins. They likely")),
                None,
            ),
            ("contributed", Some("https://github.com/Equicord/Equicord")),
            ("in other ways!", None),
        ],
        count => vec![
            (gpui::intern(format!("{name} has")), None),
            ("contributed", Some("https://github.com/Equicord/Equicord")),
            (
                gpui::intern(format!("to {count} {}!", if count == 1 { "plugin" } else { "plugins" })),
                None,
            ),
        ],
    };
    let body = g.child(
        g.child(g.stack(16.0), header),
        g.rich_text(&summary, 14.0, LINK, open_link),
    );
    authored.chunks(CARDS_PER_GRID).fold(body, |body, plugins| {
        g.child(
            body,
            crate::components::settings::tabs::plugins::plugin_cards_grid(g, plugins, 0.0),
        )
    })
}

pub fn refresh() {
    let _ = crate::api::notifications::on_app(Gpui::notify_current_view);
}

pub fn install(image: &Image) -> String {
    let row = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("badges: {err}"),
    };
    #[cfg(target_arch = "x86_64")]
    if let Err(refusal) = crate::utils::arguments::forwards(image, row.builder, ROW_ARGUMENTS) {
        return refusal.describe("badges: row builder");
    }
    #[cfg(target_arch = "aarch64")]
    let detour = eq_badge_row_entry as *const () as usize;
    #[cfg(target_arch = "x86_64")]
    let detour = row_detour as *const () as usize;
    USER_OFFSET.store(row.user_offset, Ordering::Relaxed);
    // SAFETY: row.builder was found by its strings and returns its Option<AnyElement> through the sret, and the
    // detour forwards every argument the check counted.
    match unsafe { crate::utils::hook::Hook::install(row.builder, detour, &ROW_TRAMP) } {
        Ok(_) => format!(
            "badges: hooked the badge row at {:#x}, user at profile {:#x}",
            row.builder - image.base,
            row.user_offset
        ),
        Err(err) => format!("badges: hook at {:#x} failed: {err}", row.builder - image.base),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Offset, Pins};

    #[test]
    fn locates_the_badge_row_and_its_profile_user() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let row = locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "badges");
            pins.address("row", row.builder);
            pins.pin("user_offset", Offset(row.user_offset));
            if !image.arm64 {
                assert_eq!(
                    crate::utils::arguments::forwards(&image, row.builder, 7),
                    Ok(()),
                    "{variable}"
                );
            }
        }
    }
}
