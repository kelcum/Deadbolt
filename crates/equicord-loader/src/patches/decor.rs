use std::cell::Cell;
use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::{LazyLock, RwLock};

use serde_json::Value;

use super::{better_activities, force_owner_crown};
use crate::api::{SharedString, settings_model};
use crate::plugins::natives;
use crate::utils::flow::{self, Value as Source};
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Callees, Image};

static IMAGES: LazyLock<RwLock<HashMap<u64, String>>> = LazyLock::new(RwLock::default);

thread_local! {
    static MEMBER: Cell<u64> = const { Cell::new(0) };
}

pub(super) fn enter(user: u64) {
    MEMBER.set(user);
}

fn locate(image: &Image, push: usize) -> Result<Vec<usize>, String> {
    let mut sites = Vec::new();
    for row in force_owner_crown::locate(image)?.rows {
        let calls: Vec<_> = image
            .branches_of(row.at, Callees::CALLS)
            .into_iter()
            .filter_map(|(site, target)| (target == push).then_some(site))
            .collect();
        let mut children = Vec::new();
        let (_, end) = image.function_bounds(row.at).ok_or("missing member row bounds")?;
        flow::walk::<()>(image, row.at, end, |insn, state| {
            if calls.contains(&insn.at) {
                children.push((insn.at, state.argument(0), state.argument(1)));
            }
            ControlFlow::Continue(())
        });
        let pushed = Source::Returned(Some(push));
        let mut candidates = children.windows(3).filter(|group| {
            matches!(group[0].2, Source::Returned(Some(at)) if at != push)
                && group[1].2 == pushed
                && group[2].1 == pushed
                && group[2].2 != pushed
        });
        let Some(group) = candidates.next() else {
            return Err(format!("member avatar missing at {:#x}", row.at - image.base));
        };
        if candidates.next().is_some() {
            return Err("member avatar is ambiguous".into());
        }
        sites.push(group[0].0);
    }
    Ok(sites)
}

extern "C-unwind" fn add_avatar(parent: usize, avatar: usize) -> usize {
    let user = MEMBER.take();
    let native = better_activities::native().expect("installed member row builders");
    let url = if user != 0 && settings_model::get_or("plugins.Decor.enabled", false) {
        IMAGES.read().unwrap_or_else(|e| e.into_inner()).get(&user).cloned()
    } else {
        None
    };
    // SAFETY: the row gives this call both owned elements, and the original push consumes them.
    unsafe {
        let Some(url) = url else {
            return native.push_element(parent, avatar);
        };
        let size = 38.4 * native.scale();
        let frame = native.styled(native.line(0.0), |style| {
            style.put(style.layout.position, 1u8);
            style.px::<4>(style.layout.inset, -3.2);
        });
        let frame = native.push_picture(frame, SharedString::owned(&url), size, true);
        let face = native.push_element(native.line(0.0), avatar);
        native.push_element(parent, native.push_element(face, frame))
    }
}

pub fn install(image: &Image) -> String {
    let Some(native) = better_activities::native() else {
        return "Decor: missing member row builders".into();
    };
    let sites = match locate(image, native.push_element) {
        Ok(sites) => sites,
        Err(err) => return format!("Decor: {err}"),
    };
    natives::register("setMemberDecorations", |args| {
        let mut images = IMAGES.write().unwrap_or_else(|e| e.into_inner());
        if args[0].is_null() {
            images.clear();
        } else {
            for (id, value) in args[0].as_object().ok_or("expected a decoration map")? {
                let Ok(user) = id.parse() else { continue };
                if let Some(url) = value.as_str().filter(|s| s.starts_with("https://") && s.len() <= 512) {
                    images.insert(user, url.to_owned());
                } else {
                    images.remove(&user);
                }
            }
        }
        drop(images);
        crate::plugin_api::member_list_decorators::header::redraw();
        Ok(Value::Bool(true))
    });
    for &site in &sites {
        if let Err(err) = replace_direct_call(
            image,
            site,
            native.push_element,
            add_avatar as *const () as usize,
            || Ok(()),
        ) {
            return format!("Decor: member avatar hook failed: {err}");
        }
    }
    format!("Decor: {} member avatar sites", sites.len())
}

#[cfg(test)]
mod tests {
    use crate::utils::pins::Pins;

    #[test]
    fn locates_decor_avatars() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let native = super::better_activities::locate(&image).unwrap();
            let sites = super::locate(&image, native[0].push_element).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "decor");
            pins.addresses("member_avatar", sites);
        }
    }
}
