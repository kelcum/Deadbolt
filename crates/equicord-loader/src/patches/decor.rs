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
static EDITED: LazyLock<RwLock<HashMap<u64, MemberImages>>> = LazyLock::new(RwLock::default);

#[derive(Clone, Default)]
struct MemberImages {
    avatar: Option<String>,
    decoration: Option<String>,
}

fn set_edited_images(args: &Value) -> Result<Value, String> {
    let mut images = HashMap::new();
    if !args[0].is_null() {
        for (id, entry) in args[0].as_object().ok_or("expected a member image map")? {
            let Ok(user) = id.parse() else { continue };
            let url = |key: &str| {
                entry[key]
                    .as_str()
                    .filter(|s| s.starts_with("https://") && s.len() <= 2048)
                    .map(str::to_owned)
            };
            let avatar = url("avatar");
            let decoration = url("decoration");
            if avatar.is_some() || decoration.is_some() {
                images.insert(user, MemberImages { avatar, decoration });
            }
        }
    }
    *EDITED.write().unwrap_or_else(|e| e.into_inner()) = images;
    crate::plugin_api::member_list_decorators::header::redraw();
    Ok(Value::Bool(true))
}

fn member_images(user: u64) -> MemberImages {
    let mut images = MemberImages::default();
    if user == 0 {
        return images;
    }
    if settings_model::get_or("plugins.EditUsers.enabled", false) {
        images = EDITED
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&user)
            .cloned()
            .unwrap_or_default();
    }
    if images.decoration.is_none() && settings_model::get_or("plugins.Decor.enabled", false) {
        images.decoration = IMAGES.read().unwrap_or_else(|e| e.into_inner()).get(&user).cloned();
    }
    images
}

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
    let images = member_images(user);
    // SAFETY: the row gives this call both owned elements, and the original push consumes them.
    unsafe {
        if images.avatar.is_none() && images.decoration.is_none() {
            return native.push_element(parent, avatar);
        }
        let mut face = native.push_element(native.line(0.0), avatar);
        for (url, size, inset) in [(images.avatar, 32.0, 0.0), (images.decoration, 38.4, -3.2)] {
            let Some(url) = url else { continue };
            let layer = native.styled(native.line(0.0), |style| {
                style.put(style.layout.position, 1u8);
                style.px::<4>(style.layout.inset, inset);
            });
            let layer = native.push_picture(layer, SharedString::owned(&url), size * native.scale(), true);
            face = native.push_element(face, layer);
        }
        native.push_element(parent, face)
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
    natives::register("setEditUserImages", set_edited_images);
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
    fn edit_users_images_replace_old_overrides_and_leave_decor_intact() {
        use super::{IMAGES, member_images, set_edited_images, settings_model};
        use serde_json::json;

        let _guard = settings_model::tests::LOCK.lock().unwrap_or_else(|e| e.into_inner());
        settings_model::set("plugins.EditUsers.enabled", true);
        settings_model::set("plugins.Decor.enabled", true);
        IMAGES.write().unwrap().insert(40, "https://example.test/decor".into());
        set_edited_images(&json!([{
            "40":{"avatar":"https://example.test/face","decoration":"https://example.test/frame"},
            "41":{"avatar":"file:///ignored"}
        }]))
        .unwrap();
        assert_eq!(member_images(40).avatar.as_deref(), Some("https://example.test/face"));
        assert_eq!(
            member_images(40).decoration.as_deref(),
            Some("https://example.test/frame")
        );
        assert!(member_images(41).avatar.is_none());
        set_edited_images(&json!([{"41":{"avatar":"https://example.test/second"}}])).unwrap();
        assert!(member_images(40).avatar.is_none());
        assert_eq!(
            member_images(40).decoration.as_deref(),
            Some("https://example.test/decor")
        );
        set_edited_images(&json!([null])).unwrap();
        assert!(member_images(41).avatar.is_none());
        IMAGES.write().unwrap().remove(&40);
        settings_model::set("plugins.EditUsers.enabled", false);
        settings_model::set("plugins.Decor.enabled", false);
    }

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
