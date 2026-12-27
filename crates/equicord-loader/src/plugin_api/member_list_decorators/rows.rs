//! What plugins add after a name, in member lists and in the DM list.
//!
//! A member row builds its name as a leyline element, which goes into a new line with the decorations behind it.
//! A DM row builds its name as a GPUI `AnyElement`, which is wrapped in a div the same way.

use std::cell::Cell;
use std::ffi::c_void;
use std::mem::transmute;
use std::ops::ControlFlow;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{Decoration, Icon, Row, clicked, for_row};
use crate::api::SharedString;
use crate::components::gpui::{self, Div, Gpui};
use crate::components::theme_engine::hsl_to_rgba_u32;
use crate::patches::better_activities::{self, Child};
use crate::patches::locate::follow_tail_branches;
use crate::patches::{clickable_roles, force_owner_crown};
use crate::plugin_api::message_decorations::append_icon;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::hook::Hook;
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Cond, Op};

const NAME_ARGUMENTS: usize = 6;
#[cfg(target_arch = "x86_64")]
const DM_ARGUMENTS: usize = 14;
const GAP: f32 = 4.0;
const FONT_SIZE: f32 = 12.0;
const FONT_WEIGHT: f32 = 500.0;

static NAME_TRAMP: AtomicUsize = AtomicUsize::new(0);
static DM_TRAMP: AtomicUsize = AtomicUsize::new(0);
static TOOLTIP: OnceLock<usize> = OnceLock::new();
static ROLE_TAG: OnceLock<usize> = OnceLock::new();

thread_local! {
    static BUILDING: Cell<Option<Row>> = const { Cell::new(None) };
}

#[derive(Clone, Copy, Debug)]
struct Targets {
    name: usize,
    tooltip: usize,
}

// The rows of a role's popout take other props and are no member list, so their name builder is left out.
fn locate_member(image: &Image) -> Result<Targets, String> {
    let gradient = image.find(b"member-role-name-gradient");
    let builders: Vec<usize> = gradient
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect();
    let leyline = better_activities::locate(image)?;
    let rows = force_owner_crown::locate(image)?.rows;
    let props = rows.first().ok_or("no member rows")?.user_id;
    let mut names = Vec::new();
    let mut tooltip = None;
    for (row, leyline) in rows.iter().zip(&leyline).filter(|(row, _)| row.user_id == props) {
        let row = image.callees(row.at, Callees::CALLS);
        names.extend(row.iter().copied().filter(|callee| builders.contains(callee)));
        // The crown sets its tooltip last, then asks for the scale its icon is drawn at.
        tooltip = tooltip.or_else(|| {
            row.iter().find_map(|&callee| {
                let crown = image.callees(callee, Callees::CALLS);
                let scale = crown
                    .iter()
                    .position(|&callee| follow_tail_branches(image, callee) == leyline.scale)?;
                let icon = crown.iter().position(|&callee| callee == leyline.push_icon)?;
                (crown.first() == Some(&leyline.element) && scale < icon)
                    .then(|| crown[..scale].last().copied())
                    .flatten()
            })
        });
    }
    names.sort_unstable();
    names.dedup();
    let [name] = names[..] else {
        return Err(format!("name builder not unique ({} matches)", names.len()));
    };
    let tooltip = tooltip.ok_or("no tooltip on the owner crown")?;
    Ok(Targets { name, tooltip })
}

fn role_tag(image: &Image, name: usize) -> Option<usize> {
    let (start, end) = image.function_bounds(name)?;
    let mut plain_branch = None;
    let mut loaded = None;
    let mut tags = Vec::new();
    flow::walk::<()>(image, start, end, |insn, state| {
        if Some(insn.at) == plain_branch
            && let Op::Load { mem, size: 1, .. } = insn.op
        {
            loaded = Some(state.load(mem, 0, 1));
        }
        if let Op::Branch(target) = insn.op
            && let Some(test) = state.test(insn)
            && !test.and
            && let Value::Loaded {
                from: Holder::Argument(2),
                offset,
                size,
            } = test.lhs
        {
            match (test.cond, test.rhs, offset, size) {
                (Cond::Equal, Value::Constant(u64::MAX), 0, 8) => plain_branch = Some(target),
                (Cond::NotEqual, Value::Constant(2), 8.., 1) if loaded == Some(test.lhs) => tags.push(offset as usize),
                _ => {}
            }
        }
        ControlFlow::Continue(())
    });
    let [tag] = tags[..] else { return None };
    Some(tag)
}

fn locate_dm(image: &Image) -> Result<usize, String> {
    let mut found: Vec<usize> = image
        .find(b"dm-name-tip")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect();
    found.sort_unstable();
    found.dedup();
    match found[..] {
        [one] => Ok(one),
        _ => Err(format!("DM name builder not unique ({} matches)", found.len())),
    }
}

pub fn enter(row: Row) {
    BUILDING.set(Some(row));
}

fn shown(row: Row) -> Vec<Decoration> {
    if !gpui::is_ready() {
        return Vec::new();
    }
    catch_unwind(AssertUnwindSafe(|| for_row(row))).unwrap_or_default()
}

pub(crate) unsafe fn with_tooltip(item: usize, text: &str) -> usize {
    let Some(&tooltip) = TOOLTIP.get().filter(|_| !text.is_empty()) else {
        return item;
    };
    let tooltip: extern "C-unwind" fn(usize, *const SharedString, usize, usize, usize) -> usize = transmute(tooltip);
    tooltip(item, &SharedString::owned(text), 0, 0, 0)
}

pub(crate) unsafe fn member_item(native: &better_activities::Targets, decoration: &Decoration, scale: f32) -> usize {
    let mut item = native.styled(native.line(2.0), |style| {
        style.flex_shrink(0.0);
        style.px::<1>(style.layout.font_size, FONT_SIZE);
        style.put(style.layout.font_weight, 1u32);
        style.put(style.layout.font_weight + 4, FONT_WEIGHT);
        style.put(style.layout.text_color, 1u32);
        style.put(style.layout.text_color + 4, decoration.color);
        if let Some(background) = decoration.background {
            style.px::<1>(style.layout.padding + 8, 4.0);
            style.px::<1>(style.layout.padding + 24, 4.0);
            style.px::<4>(style.layout.corner_radii, 4.0);
            style.background(background);
        }
    });
    match &decoration.icon {
        Some(Icon::Native(path)) => {
            if let Some(id) = Gpui::icon_id(path) {
                let [h, s, l, a] = decoration.color;
                let color = hsl_to_rgba_u32(h * 360.0, s, l, (a * 255.0) as u8);
                item = native.push_icon(item, id, color, decoration.size * scale);
            } else if let Ok(path) = gpui::interned_asset(path) {
                item = append_icon(item, path, decoration.size, decoration.color);
            }
        }
        Some(Icon::Picture(url)) => {
            item = native.push_picture(item, SharedString::owned(url), decoration.size * scale, false);
        }
        None => {}
    }
    if let Some(text) = &decoration.text {
        item = native.push(item, &Child::text(SharedString::owned(text)));
    }
    if let Some(text) = &decoration.tooltip {
        item = with_tooltip(item, text);
    }
    if let Some(click) = &decoration.click {
        clickable_roles::make_decoration_clickable(&mut item, click);
    }
    item
}

extern "C-unwind" fn name_detour(
    user: u64,
    name: usize,
    looks: usize,
    extra: usize,
    font: usize,
    flag: usize,
) -> usize {
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(u64, usize, usize, usize, usize, usize) -> usize =
        unsafe { transmute(NAME_TRAMP.load(Ordering::Acquire)) };
    let plain = looks != 0
        && ROLE_TAG.get().is_some_and(|&tag| {
            let looks = looks as *const u8;
            // SAFETY: role_tag verifies both reads on the name builder's borrowed third argument.
            unsafe { looks.cast::<u64>().read_unaligned() == u64::MAX && looks.add(tag).read() == 2 }
        });
    let element = original(user, name, looks, extra, font, flag);
    let row = BUILDING
        .take()
        .filter(|row| matches!(row, Row::Member { user: building, .. } if *building == user));
    let (Some(row), Some(native)) = (row, better_activities::native()) else {
        return element;
    };
    if element == 0 {
        return element;
    }
    let element = if let Some(color) = crate::patches::custom_user_colors::member_color(user, plain) {
        // SAFETY: the name builder returns an owned leyline element, as consumed by push_element below.
        unsafe {
            native.styled(element, |style| {
                style.put(style.layout.text_color, 1u32);
                style.put(style.layout.text_color + 4, color);
            })
        }
    } else {
        element
    };
    let decorations = shown(row);
    if decorations.is_empty() {
        return element;
    }
    // SAFETY: the name is an owned element, which the new line takes over and the row gets instead.
    unsafe {
        let scale = native.scale();
        let mut line = native.styled(native.line(GAP), |style| {
            style.px::<1>(style.layout.min_size, 0.0);
        });
        line = native.push_element(line, element);
        for decoration in &decorations {
            line = native.push_element(line, member_item(native, decoration, scale));
        }
        line
    }
}

fn member_item_id(index: usize) -> Option<&'static str> {
    static IDS: gpui::Places<{ super::MOST_ITEMS }> = gpui::Places::new();
    IDS.get(index, || format!("equicord-member-{index}"))
}

fn dm_item(g: &Gpui, channel: u64, index: usize, decoration: &Decoration) -> Div {
    let mut item = g.style(g.flex(g.div()), |style| {
        style.flex_shrink(0.0);
        style.put(style.layout.align_items, 4u8);
        style.px::<2>(style.layout.gap, 2.0);
        if let Some(background) = decoration.background {
            style.px::<1>(style.layout.padding + 8, 4.0);
            style.px::<1>(style.layout.padding + 24, 4.0);
            style.px::<4>(style.layout.corner_radii, 4.0);
            style.background(background);
        }
    });
    match &decoration.icon {
        Some(Icon::Native(path)) => {
            if let Ok(path) = gpui::interned_asset(path) {
                let icon = g.hover_icon(path, decoration.size, decoration.color, decoration.color);
                item = g.child(item, icon);
            }
        }
        Some(Icon::Picture(url)) => {
            let picture = g.moving_image(url, decoration.size, 0.0);
            item = g.child(item, picture);
        }
        None => {}
    }
    if let Some(text) = &decoration.text {
        let text = g.text_shared(SharedString::owned(text), FONT_SIZE, FONT_WEIGHT, decoration.color);
        item = g.child(item, text);
    }
    if (decoration.tooltip.is_some() || decoration.click.is_some())
        && let Some(id) = member_item_id(index)
    {
        let tooltip = decoration.tooltip.as_deref().unwrap_or_default();
        let click = decoration.click.clone().unwrap_or_else(|| channel.to_string());
        item = g.child(
            item,
            g.cover_button_owned(id, &click, tooltip, 0, |click| {
                if click.starts_with('{') {
                    clicked(click);
                } else if let Ok(channel) = click.parse() {
                    crate::patches::open_channel::open_dm(channel);
                }
            }),
        );
    }
    item
}

extern "C" fn eq_dm_name_post(out: *mut [u64; 4], channel: u64, app: *mut c_void) {
    let decorations = shown(Row::Dm { channel });
    // SAFETY: the builder wrote its element to `out`.
    if decorations.is_empty() || out.is_null() || unsafe { (*out)[0] } == 0 {
        return;
    }
    let g = Gpui;
    gpui::render_with_app(app, || {
        let line = g.style(g.flex(g.div()), |style| {
            style.put(style.layout.align_items, 4u8);
            style.px::<2>(style.layout.gap, GAP);
            style.px::<1>(style.layout.min_size, 0.0);
        });
        // SAFETY: the line takes over the element, and `out` gets the line instead.
        let mut line = g.push_any(line, unsafe { out.read() });
        for (index, decoration) in decorations.iter().enumerate() {
            if !decoration.below_name {
                line = g.child(line, dm_item(&g, channel, index, decoration));
            }
        }
        if decorations.iter().any(|item| item.below_name) {
            let column = g.style(g.flex_col(g.flex(g.div())), |style| {
                style.px::<1>(style.layout.min_size, 0.0);
                style.put(style.layout.overflow, [2u8; 2]);
            });
            line = g.child(column, line);
            for (index, decoration) in decorations.iter().enumerate() {
                if decoration.below_name {
                    line = g.child(line, dm_item(&g, channel, index, decoration));
                }
            }
        }
        g.into_any(line, out.cast());
    });
}

// Seven arguments, the window and the app last. The others are stack words a later build might read.
#[cfg(target_arch = "x86_64")]
type Dm = extern "C-unwind" fn(
    *mut [u64; 4],
    u64,
    usize,
    usize,
    usize,
    usize,
    *mut c_void,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
) -> *mut [u64; 4];

#[cfg(target_arch = "x86_64")]
#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn dm_detour(
    out: *mut [u64; 4],
    channel: u64,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    app: *mut c_void,
    e: usize,
    f: usize,
    g: usize,
    h: usize,
    i: usize,
    j: usize,
    k: usize,
) -> *mut [u64; 4] {
    // SAFETY: set before the entry is patched.
    let original: Dm = unsafe { transmute(DM_TRAMP.load(Ordering::Acquire)) };
    let ret = original(out, channel, a, b, c, d, app, e, f, g, h, i, j, k);
    eq_dm_name_post(out, channel, app);
    ret
}

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    fn eq_dm_name_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl {eq_dm_name_entry}",
    ".p2align 2",
    "{eq_dm_name_entry}:",
    "    stp x29, x30, [sp, #-48]!",
    "    mov x29, sp",
    "    stp x19, x20, [sp, #16]",
    "    str x21, [sp, #32]",
    "    mov x19, x8",
    "    mov x20, x0",
    "    mov x21, x5",
    crate::utils::arm64::load_trampoline!("{tramp}"),
    "    blr x16",
    "    mov x0, x19",
    "    mov x1, x20",
    "    mov x2, x21",
    "    bl {post}",
    "    ldr x21, [sp, #32]",
    "    ldp x19, x20, [sp, #16]",
    "    ldp x29, x30, [sp], #48",
    "    ret",
    tramp = sym DM_TRAMP,
    post = sym eq_dm_name_post,
    eq_dm_name_entry = sym eq_dm_name_entry,
);

fn install_member(image: &Image) -> Result<usize, String> {
    let targets = locate_member(image)?;
    arguments::forwards(image, targets.name, NAME_ARGUMENTS).map_err(|refusal| refusal.describe("name builder"))?;
    let _ = TOOLTIP.set(targets.tooltip);
    if let Some(tag) = role_tag(image, targets.name) {
        let _ = ROLE_TAG.set(tag);
    }
    // SAFETY: the name builder takes what the detour passes on and returns its element in a register.
    let hook = unsafe { Hook::install(targets.name, name_detour as *const () as usize, &NAME_TRAMP) }?;
    std::mem::forget(hook);
    Ok(targets.name)
}

fn install_dm(image: &Image) -> Result<usize, String> {
    let target = locate_dm(image)?;
    // The check cannot follow an array the Linux build indexes on its stack, which the spare words make up for.
    #[cfg(target_arch = "x86_64")]
    if let Err(refusal) = arguments::forwards(image, target, DM_ARGUMENTS)
        && !matches!(
            refusal,
            arguments::Refusal::Fewer { .. } | arguments::Refusal::IndexedStackRead(_)
        )
    {
        return Err(refusal.describe("DM name builder"));
    }
    #[cfg(target_arch = "x86_64")]
    let detour = dm_detour as *const () as usize;
    #[cfg(target_arch = "aarch64")]
    let detour = eq_dm_name_entry as *const () as usize;
    // SAFETY: the builder writes an `AnyElement` to its sret, and the detour passes every argument on.
    let hook = unsafe { Hook::install(target, detour, &DM_TRAMP) }?;
    std::mem::forget(hook);
    Ok(target)
}

pub fn install(image: &Image) -> String {
    let describe = |what: &str, installed: Result<usize, String>| match installed {
        Ok(at) => format!("{what} at {:#x}", at - image.base),
        Err(err) => format!("{what} off ({err})"),
    };
    format!(
        "member_list_decorators: {}, {}",
        describe("member names", install_member(image)),
        describe("DM names", install_dm(image)),
    )
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Address, Pins};

    #[test]
    fn locates_the_name_builders() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let at = |address: usize| Address(address - image.base);
            let member = super::locate_member(&image).expect(variable);
            if !image.arm64 {
                assert!(super::role_tag(&image, member.name).is_some(), "{variable}");
            }
            let mut pins = Pins::open(&image, "member_list_decorators");
            pins.pin("name", at(member.name));
            pins.pin("tooltip", at(member.tooltip));
            pins.pin("dm_name", at(super::locate_dm(&image).expect(variable)));
        }
    }
}
