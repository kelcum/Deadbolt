use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::locate::functions_referencing;
use crate::api::settings_model;
use crate::components::gpui::{self, Div, Gpui};
use crate::plugin_api::notifications::loaded_image;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::hook::{Hook, replace_direct_call};
use crate::utils::image::{Callees, Image, Slots};
use crate::utils::ops::{self, Op, Target};

#[repr(C)]
struct Element([u64; 4]);

type Render = unsafe extern "C-unwind" fn(usize, usize, *const u8, usize, usize, usize, usize) -> Element;
type Child = unsafe extern "C-unwind" fn(*mut Div, *const [u64; 4]) -> Div;

static RENDER: AtomicUsize = AtomicUsize::new(0);
static FIELD: AtomicUsize = AtomicUsize::new(0);
static CHILD: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static FOLDER: Cell<u64> = const { Cell::new(0) };
}

struct Restore(u64);

impl Drop for Restore {
    fn drop(&mut self) {
        FOLDER.set(self.0);
    }
}

unsafe extern "C-unwind" fn render_detour(
    rail: usize,
    index: usize,
    item: *const u8,
    a: usize,
    b: usize,
    c: usize,
    cx: usize,
) -> Element {
    // SAFETY: the renderer checks the item tag before using this field for the folder, menu and items keys.
    let id = unsafe {
        if item.cast::<u64>().read_unaligned() == u64::MAX {
            0
        } else {
            item.add(FIELD.load(Ordering::Relaxed)).cast::<u64>().read_unaligned()
        }
    };
    let _restore = Restore(FOLDER.replace(id));
    // SAFETY: the trampoline takes the same seven arguments and returns the renderer's AnyElement.
    unsafe {
        let original: Render = std::mem::transmute(RENDER.load(Ordering::Acquire));
        original(rail, index, item, a, b, c, cx)
    }
}

fn folder_background(id: u64, solid: bool) -> Option<[f32; 4]> {
    let Some(rgb) = crate::plugin_api::user_settings::folder_color(id) else {
        return solid.then_some([0.0, 0.0, 0.2, 1.0]);
    };
    let (h, s, l, _) = crate::components::theme_engine::rgba_u32_to_hsl(rgb << 8);
    Some([h / 360.0, s, l, if solid { 1.0 } else { 0.4 }])
}

unsafe extern "C-unwind" fn child_detour(parent: *mut Div, icon: *const [u64; 4]) -> Div {
    // SAFETY: the call target is saved before replacement.
    let original: Child = unsafe { std::mem::transmute(CHILD.load(Ordering::Acquire)) };
    let id = FOLDER.take();
    let replacement = std::panic::catch_unwind(|| {
        if id == 0 || !gpui::is_ready() {
            return None;
        }
        let (url, size, solid) = settings_model::with_read(|settings| {
            if !settings.get("plugins.CustomFolderIcons.enabled")?.as_bool()? {
                return None;
            }
            let entry = settings
                .get("plugins.CustomFolderIcons.folderIcons")?
                .get(id.to_string())?;
            let url = entry["url"].as_str()?.trim();
            if !url.starts_with("https://") {
                return None;
            }
            let size = entry["size"].as_f64().unwrap_or(100.0).clamp(25.0, 200.0) as f32;
            let solid = settings
                .get("plugins.CustomFolderIcons.solidIcon")
                .is_some_and(|v| v == true);
            Some((url.to_owned(), size, solid))
        })?;
        let (asset, _) = loaded_image(&url)?;
        let g = Gpui;
        let frame = g.style(g.flex(g.div()), |style| {
            style.px::<2>(style.layout.size, 40.0);
            style.px::<4>(style.layout.corner_radii, 12.0);
            style.put(style.layout.align_items, 4u8);
            style.put(style.layout.justify_content, 4u8);
            style.put(style.layout.overflow, [2u8; 2]);
            if let Some(background) = folder_background(id, solid) {
                style.background(background);
            }
        });
        let image = g.animated_cover_image(asset, 40.0 * size / 100.0, 0.0, id);
        let hidden = g.style(g.div(), |style| style.put(style.layout.display, 3u8));
        Some((g.child(frame, image), hidden))
    });
    let Ok(Some((frame, hidden))) = replacement else {
        // SAFETY: both arguments still belong to the native call.
        return unsafe { original(parent, icon) };
    };
    let g = Gpui;
    // SAFETY: the original icon transfers once to the hidden child for GPUI to drop.
    let hidden = g.push_any(hidden, unsafe { icon.read() });
    let mut custom = [0u64; 4];
    g.into_any(g.child(frame, hidden), custom.as_mut_ptr().cast());
    // SAFETY: the native child consumes the initialized replacement and the original parent.
    unsafe { original(parent, &custom) }
}

#[derive(Debug)]
struct Targets {
    render: usize,
    field: usize,
    site: usize,
    child: usize,
}

fn locate(image: &Image) -> Result<Targets, String> {
    let folders = functions_referencing(image, b"guild-folder-media-badge");
    let menus = functions_referencing(image, b"folder-menu");
    let mut renderers = folders.intersection(&menus);
    let Some(&render) = renderers.next().filter(|_| renderers.next().is_none()) else {
        return Err("folder renderer missing or ambiguous".into());
    };
    let (_, end) = image.function_bounds(render).ok_or("folder renderer bounds missing")?;
    let calls = image.branches_of(render, Callees::DIRECT_AND_SLOT_CALLS);
    let pills = functions_referencing(image, b"{}-pill");
    let mut rails = calls.iter().filter(|(_, to)| pills.contains(to));
    let Some(&(rail_site, rail)) = rails.next().filter(|_| rails.next().is_none()) else {
        return Err("folder rail item missing or ambiguous".into());
    };
    let abi = arguments::abi(image).map_err(|_| "unknown folder ABI")?;
    arguments::forwards(image, render, if image.arm64 { 7 } else { 8 })
        .map_err(|err| err.describe("folder renderer"))?;
    let mut ids = BTreeMap::<(usize, i64), Vec<usize>>::new();
    let mut folder_end = 0;
    let mut folder_fields = BTreeSet::new();
    let mut result = None;
    let mut written = BTreeSet::new();
    flow::walk_with_output::<()>(image, render, end, |ins, state| {
        if let Op::Branch(otherwise) = ins.op
            && let Some(test) = state.test(ins)
            && test.cond == ops::Cond::Equal
            && test.size == 8
            && test.lhs
                == (Value::Loaded {
                    from: Holder::Argument(2),
                    offset: 0,
                    size: 8,
                })
            && test.rhs == Value::Constant(u64::MAX)
            && !test.and
        {
            folder_end = otherwise;
        }
        if ins.at < folder_end
            && let Op::Load { mem, pair, size: 8, .. } = ins.op
            && let Value::Offset {
                from: Holder::Argument(2),
                offset,
            } = state.address(mem, 0)
        {
            folder_fields.insert(offset);
            if pair.is_some() {
                folder_fields.insert(offset + 8);
            }
        }
        if let Op::Store { mem, size, pair, .. } = ins.op
            && mem.base.is_some_and(|base| state.value(base) == Value::Output)
        {
            let bytes = size as i64 * (1 + i64::from(pair.is_some()));
            written.extend(mem.offset..mem.offset + bytes);
        }
        if let Op::Call(_) = ins.op
            && let Some(&(_, to)) = calls.iter().find(|&&(at, _)| at == ins.at)
        {
            if state.value(flow::output_register(abi)) == Value::Output {
                result = Some(to);
            }
            if let Value::Loaded {
                from: Holder::Argument(2),
                offset,
                size: 8,
            } = state.argument(1)
                && offset > 0
                && folder_fields.contains(&offset)
            {
                ids.entry((to, offset)).or_default().push(ins.at);
            }
        }
        ControlFlow::Continue(())
    });
    let mut output = result.ok_or("folder return missing")?;
    for _ in 0..3 {
        output = match ops::code(image, output, output + 8).first().map(|i| i.op) {
            Some(Op::Jump(Target::Direct(to))) => to,
            Some(Op::Jump(Target::Slot(slot))) => {
                image.slot(slot, Slots::InCode).ok_or("folder return thunk missing")?
            }
            _ => break,
        };
    }
    if output != gpui::locate::basics(image)?.into_any && !written.into_iter().eq(0..size_of::<Element>() as i64) {
        return Err("folder return is not an AnyElement".into());
    }
    let mut fields = ids.iter().filter_map(|(&(_, offset), uses)| {
        matches!(uses.as_slice(), &[key,menu,items] if key<rail_site && rail_site<menu && menu<items)
            .then_some(offset as usize)
    });
    let Some(field) = fields.next().filter(|_| fields.next().is_none()) else {
        return Err("folder ID missing or ambiguous".into());
    };
    let rail_calls = image.branches_of(rail, Callees::DIRECT_AND_SLOT_CALLS);
    let mut children = rail_calls.windows(3).filter_map(|window| {
        let [(site, child), _, (_, again)] = window else {
            return None;
        };
        (child == again
            && calls.iter().filter(|(_, to)| to == child).count() >= 2
            && rail_calls.iter().filter(|(_, to)| to == child).count() == 2)
            .then_some((*site, *child))
    });
    let Some((site, child)) = children.next().filter(|_| children.next().is_none()) else {
        return Err("folder icon child missing or ambiguous".into());
    };
    arguments::forwards(image, child, if image.arm64 { 2 } else { 3 }).map_err(|err| err.describe("rail child"))?;
    Ok(Targets {
        render,
        field,
        site,
        child,
    })
}

pub fn install(image: &Image) -> String {
    let found = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("custom_folder_icons: {err}"),
    };
    FIELD.store(found.field, Ordering::Relaxed);
    // SAFETY: the locator checks the folder item argument, forwarded arguments and return type.
    let hook = match unsafe { Hook::install(found.render, render_detour as *const () as usize, &RENDER) } {
        Ok(hook) => hook,
        Err(err) => return format!("custom_folder_icons: {err}"),
    };
    let detour = child_detour as *const () as usize;
    if let Err(err) = replace_direct_call(image, found.site, found.child, detour, || {
        CHILD.store(found.child, Ordering::Release);
        Ok(())
    }) {
        // SAFETY: installation runs before the rail can render.
        let _ = unsafe { hook.remove() };
        return format!("custom_folder_icons: {err}");
    }
    format!(
        "custom_folder_icons: hooked folder icon at {:#x}",
        found.site - image.base
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::pins::{Offset, Pins};

    #[test]
    fn folder_background_tracks_cached_settings_and_signed_ids() {
        use crate::plugin_api::user_settings;
        use serde_json::json;

        let _guard = settings_model::tests::LOCK
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        user_settings::reset();
        user_settings::ingest(
            "READY",
            &json!({
                "user_settings_proto": "",
                "user_settings": {"guild_folders": [{"id":42,"color":16711680},{"id":43,"color":16777216}]}
            }),
        );
        assert_eq!(folder_background(42, false), Some([0.0, 1.0, 0.5, 0.4]));
        assert_eq!(folder_background(43, false), None);
        assert_eq!(folder_background(43, true), Some([0.0, 0.0, 0.2, 1.0]));
        user_settings::ingest(
            "USER_SETTINGS_UPDATE",
            &json!({"guild_folders":[{"id":"42","color":0}]}),
        );
        assert_eq!(folder_background(42, true), Some([0.0, 0.0, 0.0, 1.0]));
        user_settings::update_setting(
            "guildFolders",
            "folders",
            &json!([{"id":{"value":"-4"},"color":{"value":"255"}}]),
        );
        assert_eq!(folder_background(42, false), None);
        assert_eq!(
            folder_background((-4i64) as u64, true),
            Some([2.0 / 3.0, 1.0, 0.5, 1.0])
        );
        user_settings::reset();
    }

    #[test]
    fn locates_the_folder_icon() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let found = locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "custom_folder_icons");
            pins.address("render", found.render);
            pins.pin("folder_id_offset", Offset(found.field));
            pins.address("child_call", found.site);
            pins.address("child", found.child);
        }
    }
}
