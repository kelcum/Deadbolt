use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::mem::transmute;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{OnceLock, RwLock};

use serde_json::{Map, Value};

use super::better_activities::{self, Targets};
use super::force_owner_crown;
use super::locate::functions_referencing;
use crate::api::{ARC_TAG, SharedString, settings_model};
use crate::plugins::natives;
use crate::utils::arguments::abi;
use crate::utils::flow::{self, Holder};
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Op, Operand};

const ANIMATED: usize = 0x18;
const PALETTE: usize = 0x30;
const NONE: u8 = u8::MAX;
const NO_PALETTE: u8 = 2;
const COVER: u8 = 0;
const WRAPPER: usize = 0x80;

static ROWS: OnceLock<Vec<Row>> = OnceLock::new();
static BANNERS: RwLock<Option<HashMap<u64, String>>> = RwLock::new(None);
static EDIT_BANNERS: RwLock<Option<HashMap<u64, String>>> = RwLock::new(None);
static USRBG: RwLock<Option<Usrbg>> = RwLock::new(None);
static PICTURE: OnceLock<Picture> = OnceLock::new();
static PUSH_IMAGE: AtomicUsize = AtomicUsize::new(0);
static PUSH_ELEMENT: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static BANNER_DRAWN: Cell<bool> = const { Cell::new(false) };
    static MASK_FILLED: Cell<bool> = const { Cell::new(false) };
}

struct Usrbg {
    base: String,
    etags: HashMap<u64, String>,
}

#[derive(Debug, Clone, Copy)]
struct Row {
    user_id: usize,
    nameplate: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Picture {
    fit: usize,
    full: usize,
    play: usize,
}

#[derive(Debug)]
struct Found {
    rows: Vec<Row>,
    pushes: Vec<[usize; 2]>,
    picture: Picture,
}

// A row copies its props into its frame before it looks at them.
fn nameplate(image: &Image, row: usize) -> Result<usize, String> {
    let what = |text: &str| format!("member row {:#x}: {text}", row - image.base);
    let (start, end) = image.function_bounds(row).ok_or_else(|| what("no bounds"))?;
    let mut copies = Vec::new();
    let mut tags = BTreeMap::<i64, [bool; 2]>::new();
    flow::walk::<()>(image, start, end, |insn, state| {
        if matches!(insn.op, Op::Call(_))
            && let flow::Value::Stack(to) = state.argument(0)
            && let flow::Value::Offset {
                from: Holder::Argument(_),
                offset,
            } = state.argument(1)
            && let flow::Value::Constant(len @ 0x40..0x1000) = state.argument(2)
        {
            copies.push((to..to + len as i64, offset - to));
        }
        if let Op::Compare {
            lhs,
            rhs: Operand::Imm(tag @ (-1 | 0x19 | 0xff | 0xffff_ffff)),
        } = insn.op
            && let flow::Value::Loaded { from, offset, .. } = state.operand(lhs)
            && let Some(offset) = match from {
                Holder::Argument(_) => Some(offset),
                Holder::Stack => copies
                    .iter()
                    .find(|(frame, _)| frame.contains(&offset))
                    .map(|(_, shift)| offset + shift),
                _ => None,
            }
        {
            tags.entry(offset).or_default()[usize::from(tag == i64::from(ARC_TAG))] = true;
        }
        ControlFlow::Continue(())
    });
    let is = |offset: i64, none, text| tags.get(&offset) == Some(&[none, text]);
    let found: Vec<_> = tags
        .keys()
        .filter(|&&at| {
            is(at, false, true) && is(at + ANIMATED as i64, true, true) && is(at + PALETTE as i64, true, false)
        })
        .collect();
    match found[..] {
        [&at] => usize::try_from(at).map_err(|_| what("nameplate before the props")),
        _ => Err(what(&format!("nameplate not unique ({} matches)", found.len()))),
    }
}

// A nameplate's picture is made, then two of its flags are set: that it is contained and that its height is fixed.
fn flags(image: &Image, builder: usize, size: usize) -> Result<[usize; 2], String> {
    let what = |text: &str| format!("nameplate builder {:#x}: {text}", builder - image.base);
    let (start, end) = image.function_bounds(builder).ok_or_else(|| what("no bounds"))?;
    let output = flow::output_register(abi(image).map_err(|error| error.describe("nameplate builder"))?);
    let mut made = None;
    let mut set = Vec::new();
    flow::walk(image, start, end, |insn, state| {
        match insn.op {
            Op::Call(_) => {
                made = match state.value(output) {
                    flow::Value::Stack(at) => Some(at),
                    _ => None,
                };
                set.clear();
            }
            Op::Store { src, mem, size: 1, .. } => {
                if let Some(made) = made
                    && let flow::Value::Stack(at) = state.address(mem, 0)
                    && let Ok(at) = usize::try_from(at - made)
                    && at < size
                    && state.operand(src) == flow::Value::Constant(1)
                {
                    set.push(at);
                }
            }
            _ => {}
        }
        match set[..] {
            [one, two] => ControlFlow::Break([one, two]),
            _ => ControlFlow::Continue(()),
        }
    })
    .ok_or_else(|| what("picture flags missing"))
}

// The renderer tests whether a picture is full size, and if not, its width, its height and whether that is fixed.
fn picture(image: &Image, flags: [usize; 2], play: usize) -> Result<Picture, String> {
    let mut found = Vec::new();
    for function in functions_referencing(image, b"{}.tint_mask") {
        let Some((start, end)) = image.function_bounds(function) else {
            continue;
        };
        let mut fields = Vec::new();
        let mut branches = Vec::new();
        let mut jumps = Vec::new();
        flow::walk::<()>(image, start, end, |insn, state| {
            let mem = match insn.op {
                Op::Load { mem, .. } => mem,
                Op::Compare {
                    lhs: Operand::Mem(mem), ..
                } => mem,
                Op::Branch(target) => {
                    branches.push((insn.at, target));
                    return ControlFlow::Continue(());
                }
                Op::Jump(_) => {
                    jumps.push(insn.at);
                    return ControlFlow::Continue(());
                }
                _ => return ControlFlow::Continue(()),
            };
            if let flow::Value::Loaded { from, offset, .. } = state.load(mem, 0, 1)
                && let Ok(offset) = usize::try_from(offset)
            {
                fields.push((insn.at, from, offset));
            }
            ControlFlow::Continue(())
        });
        let last_before = |at: usize| fields.iter().rev().find(|(read, ..)| *read < at);
        for window in fields.windows(3) {
            let [(at, from, width), (_, from2, height), (_, from3, fixed)] = window else {
                continue;
            };
            let Some(fit) = flags.iter().find(|flag| *flag != fixed) else {
                continue;
            };
            if [from2, from3] != [from; 2] || *height != width + 4 || !flags.contains(fixed) {
                continue;
            }
            let previous = last_before(*at).filter(|(read, ..)| !jumps.iter().any(|jump| (read..at).contains(&jump)));
            let tested = branches.iter().filter(|(_, target)| target == at);
            for (_, holder, full) in tested.filter_map(|(site, _)| last_before(*site)).chain(previous) {
                if holder == from && full > height && !flags.contains(full) {
                    found.push(Picture {
                        fit: *fit,
                        full: *full,
                        play,
                    });
                }
            }
        }
    }
    found.sort_unstable();
    found.dedup();
    match found[..] {
        [one] => Ok(one),
        _ => Err(format!("picture size flags not unique ({found:x?})")),
    }
}

fn locate(image: &Image, targets: &Targets) -> Result<Found, String> {
    let member_rows = force_owner_crown::locate(image)?.rows;
    let mut rows = Vec::new();
    let mut builders = BTreeMap::new();
    for row in &member_rows {
        rows.push(Row {
            user_id: row.user_id,
            nameplate: nameplate(image, row.at)?,
        });
        let called: BTreeSet<_> = image.callees(row.at, Callees::CALLS).into_iter().collect();
        let wrapped = called
            .iter()
            .filter(|&&at| {
                image
                    .function_bounds(at)
                    .is_some_and(|(start, end)| end - start < WRAPPER)
            })
            .flat_map(|&at| image.callees(at, Callees::CALLS));
        let nested: Vec<_> = wrapped
            .chain(called.iter().copied())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter_map(|builder| {
                let calls = image.branches_of(builder, Callees::CALLS);
                let nested = calls.windows(3).find(|calls| {
                    [calls[0].1, calls[1].1, calls[2].1]
                        == [targets.push_image, targets.push_element, targets.push_element]
                })?;
                Some((builder, [nested[0].0, nested[1].0]))
            })
            .collect();
        let [(builder, sites)] = nested[..] else {
            return Err(format!(
                "member row {:#x}: nameplate builder not unique ({} matches)",
                row.at - image.base,
                nested.len()
            ));
        };
        builders.insert(builder, sites);
    }
    let play = super::always_animate::picture_play(image, targets.image_size)?;
    let mut pictures = Vec::new();
    for &builder in builders.keys() {
        pictures.push(picture(image, flags(image, builder, targets.image_size)?, play)?);
    }
    pictures.dedup();
    let [picture] = pictures[..] else {
        return Err("the nameplate builders disagree on the picture".to_owned());
    };
    Ok(Found {
        rows,
        pushes: builders.into_values().collect(),
        picture,
    })
}

fn on(setting: &str) -> bool {
    settings_model::get_or(&format!("plugins.BannersEverywhere.{setting}"), false)
}

fn by_user(texts: &Map<String, Value>) -> HashMap<u64, String> {
    texts
        .iter()
        .filter_map(|(user, text)| Some((user.parse().ok()?, text.as_str()?.to_owned())))
        .collect()
}

fn usrbg_banner(user: u64) -> Option<String> {
    let guard = USRBG.read().unwrap_or_else(|err| err.into_inner());
    let usrbg = guard.as_ref()?;
    let etag = usrbg.etags.get(&user)?;
    Some(format!("{}{user}?{etag}", usrbg.base))
}

fn edit_banner(user: u64) -> Option<String> {
    if !settings_model::get_or("plugins.EditUsers.enabled", false) {
        return None;
    }
    let banners = EDIT_BANNERS.read().unwrap_or_else(|err| err.into_inner());
    banners.as_ref()?.get(&user).cloned()
}

fn banner(user: u64) -> Option<String> {
    if let Some(url) = edit_banner(user) {
        return Some(url);
    }
    if !on("enabled") {
        return None;
    }
    let native = BANNERS
        .read()
        .unwrap_or_else(|err| err.into_inner())
        .as_ref()
        .and_then(|banners| banners.get(&user).cloned());
    if settings_model::get_or("plugins.USRBG.enabled", false)
        && (native.is_none() || !settings_model::get_or("plugins.USRBG.nitroFirst", true))
        && let Some(url) = usrbg_banner(user)
    {
        return Some(url);
    }
    let url = native?;
    Some(if on("animate") {
        url
    } else {
        url.replace(".gif", ".png")
    })
}

extern "C-unwind" fn fill_mask(mask: usize, picture: *mut u8) -> usize {
    // SAFETY: the original of the call this replaces, with its arguments.
    let push: extern "C-unwind" fn(usize, *mut u8) -> usize = unsafe { transmute(PUSH_IMAGE.load(Ordering::Acquire)) };
    let filled = BANNER_DRAWN.replace(false);
    MASK_FILLED.set(filled);
    let (true, Some(native), Some(at)) = (filled, better_activities::native(), PICTURE.get()) else {
        return push(mask, picture);
    };
    // SAFETY: the flags were read out of the code that fills this picture, and the mask is an owned element.
    unsafe {
        picture.add(at.fit).write(COVER);
        picture.add(at.full).write(1);
        picture.add(at.play).write(u8::from(on("animate")));
        let mask = native.styled(mask, |style| {
            let full = (u64::from(1f32.to_bits()) << 32) | 2;
            style.put(style.layout.size, [full; 2]);
        });
        push(mask, picture)
    }
}

extern "C-unwind" fn stretch_plate(plate: usize, mask: usize) -> usize {
    // SAFETY: the original of the call this replaces, with its arguments.
    let push: extern "C-unwind" fn(usize, usize) -> usize = unsafe { transmute(PUSH_ELEMENT.load(Ordering::Acquire)) };
    let (true, Some(native)) = (MASK_FILLED.replace(false), better_activities::native()) else {
        return push(plate, mask);
    };
    // SAFETY: the plate is an owned element, its left inset is the fourth.
    let plate = unsafe { native.styled(plate, |style| style.px::<1>(style.layout.inset + 24, 0.0)) };
    push(plate, mask)
}

/// # Safety
/// `props` points to the props of member row `row`, which the caller still owns.
pub(super) unsafe fn decorate(props: *mut u8, row: usize) {
    BANNER_DRAWN.set(false);
    let Some(row) = ROWS.get().and_then(|rows| rows.get(row)).filter(|_| !props.is_null()) else {
        return;
    };
    let edit_users_on = settings_model::get_or("plugins.EditUsers.enabled", false);
    if !on("enabled") && !edit_users_on {
        return;
    }
    // SAFETY: the user id and the nameplate option were read out of the row builders.
    let (user, plate) = unsafe {
        (
            props.add(row.user_id).cast::<u64>().read_unaligned(),
            props.add(row.nameplate),
        )
    };
    let edit_override = edit_banner(user);
    if !on("enabled") && edit_override.is_none() {
        return;
    }
    // SAFETY: as above, the option's tag is the palette's.
    let has_plate = unsafe { plate.add(PALETTE).read() } != NONE;
    if has_plate && edit_override.is_none() && on("preferNameplate") {
        return;
    }
    let url = edit_override.or_else(|| banner(user));
    // SAFETY: the row builder takes over the plate in the caller's props, and it drops only the strings of a plate.
    unsafe {
        if has_plate {
            SharedString::release(plate.cast::<[usize; 3]>().read_unaligned());
            SharedString::release(plate.add(ANIMATED).cast::<[usize; 3]>().read_unaligned());
        }
        let palette = plate.add(PALETTE);
        let Some(url) = url else {
            palette.write(NONE);
            return;
        };
        plate.cast::<SharedString>().write_unaligned(SharedString::owned(&url));
        plate.add(ANIMATED).write(NONE);
        palette.write(NO_PALETTE);
        BANNER_DRAWN.set(true);
    }
}

pub(crate) fn register_usrbg() {
    natives::register("setUsrbgBanners", |args| {
        if args[0].is_null() {
            *USRBG.write().unwrap_or_else(|err| err.into_inner()) = None;
            crate::components::gpui::redraw_workspace();
            return Ok(Value::Bool(true));
        }
        let list = args[0]
            .as_str()
            .ok_or("setUsrbgBanners expects the list as JSON text")?;
        let list: Value = serde_json::from_str(list).map_err(|err| format!("USRBG list: {err}"))?;
        let (Some(endpoint), Some(bucket), Some(prefix), Some(users)) = (
            list["endpoint"].as_str().filter(|url| url.starts_with("https://")),
            list["bucket"].as_str(),
            list["prefix"].as_str(),
            list["users"].as_object(),
        ) else {
            return Err("the USRBG list has no endpoint, bucket, prefix or users".into());
        };
        let usrbg = Usrbg {
            base: format!("{endpoint}/{bucket}/{prefix}"),
            etags: by_user(users),
        };
        *USRBG.write().unwrap_or_else(|err| err.into_inner()) = Some(usrbg);
        crate::components::gpui::redraw_workspace();
        Ok(Value::Bool(true))
    });
    natives::register("usrbgBanner", |args| {
        Ok(args[0]
            .as_str()
            .and_then(|s| s.parse().ok())
            .and_then(usrbg_banner)
            .map_or(Value::Null, Value::String))
    });
}

pub fn install(image: &Image) -> String {
    register_usrbg();
    let Some(targets) = better_activities::native() else {
        return "BannersEverywhere: no element builders".to_owned();
    };
    let found = match locate(image, targets) {
        Ok(found) => found,
        Err(err) => return format!("BannersEverywhere: {err}"),
    };
    PUSH_IMAGE.store(targets.push_image, Ordering::Release);
    PUSH_ELEMENT.store(targets.push_element, Ordering::Release);
    let _ = PICTURE.set(found.picture);
    for [fill, stretch] in found.pushes {
        for (site, original, detour) in [
            (fill, targets.push_image, fill_mask as *const () as usize),
            (stretch, targets.push_element, stretch_plate as *const () as usize),
        ] {
            if let Err(err) = replace_direct_call(image, site, original, detour, || Ok(())) {
                return format!("BannersEverywhere: nameplate call at {:#x}: {err}", site - image.base);
            }
        }
    }
    let nameplates = found.rows.iter().map(|row| format!("{:#x}", row.nameplate));
    let status = format!(
        "BannersEverywhere: nameplates at {}",
        nameplates.collect::<Vec<_>>().join(", ")
    );
    let _ = ROWS.set(found.rows);
    natives::register("setMemberBanners", |args| {
        let banners = match &args[0] {
            Value::Null => None,
            Value::Object(banners) => Some(by_user(banners)),
            _ => return Err("setMemberBanners expects an object or null".into()),
        };
        *BANNERS.write().unwrap_or_else(|err| err.into_inner()) = banners;
        crate::components::gpui::redraw_workspace();
        Ok(Value::Bool(true))
    });
    natives::register("setEditUserBanners", |args| {
        let banners = match &args[0] {
            Value::Null => None,
            Value::Object(banners) => Some(
                banners
                    .iter()
                    .filter_map(|(user, text)| {
                        let url = text.as_str().filter(|url| url.starts_with("https://"))?;
                        Some((user.parse().ok()?, url.to_owned()))
                    })
                    .collect(),
            ),
            _ => return Err("setEditUserBanners expects an object or null".into()),
        };
        *EDIT_BANNERS.write().unwrap_or_else(|err| err.into_inner()) = banners;
        crate::components::gpui::redraw_workspace();
        Ok(Value::Bool(true))
    });
    natives::register("profileBanners", |_| {
        Ok(crate::api::state::query("profileBanners", "", ""))
    });
    status
}

#[cfg(test)]
mod tests {
    use crate::utils::pins::{Address, Offset, Pins};

    #[test]
    fn locates_the_nameplate_of_every_member_row() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let targets =
                crate::patches::better_activities::locate(&image).unwrap_or_else(|error| panic!("{variable}: {error}"));
            let found = super::locate(&image, &targets[0]).unwrap_or_else(|error| panic!("{variable}: {error}"));
            let rows = found.rows;
            let mut pins = Pins::open(&image, "banners_everywhere");
            pins.list(
                "push_image_site",
                found.pushes.iter().map(|sites| Address(sites[0] - image.base)),
            );
            pins.list(
                "push_mask_site",
                found.pushes.iter().map(|sites| Address(sites[1] - image.base)),
            );
            pins.pin("picture.fit_offset", Offset(found.picture.fit));
            pins.pin("picture.full_offset", Offset(found.picture.full));
            pins.pin("picture.play_offset", Offset(found.picture.play));
            let first = rows[0];
            pins.pin("nameplate_offset", Offset(first.nameplate));
            let mut popout = rows.iter().filter(|row| row.user_id != first.user_id);
            if let Some(row) = popout.next() {
                assert!(popout.all(|other| other.nameplate == row.nameplate));
                pins.pin("popout.nameplate_offset", Offset(row.nameplate));
            }
        }
    }
}
