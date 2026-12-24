use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::clickable_roles::{ROLE_DOT, make_clickable};
use super::locate::functions_referencing;
use crate::api::settings_model;
use crate::plugin_api::extensions;
use crate::utils::arguments;
use crate::utils::flow::{self, Value};
use crate::utils::hook::Hook;
use crate::utils::image::Image;

static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);

fn locate(image: &Image, pill: usize) -> Result<usize, String> {
    let dots = functions_referencing(image, b"\x13role-pill-gradient-\xc0");
    if dots.len() != 1 {
        return Err(format!("expected one role dot, found {}", dots.len()));
    }
    let dot = *dots.first().unwrap();
    let site = image.only_caller(dot).ok_or("role dot call not unique")?;
    let (start, end) = image.function_bounds(site).ok_or("role dot caller missing")?;
    if start != pill {
        return Err("role dot outside profile role pill".into());
    }
    arguments::forwards(image, dot, 3).map_err(|err| err.describe("role dot"))?;
    let verified = flow::walk(image, start, end, |ins, state| {
        if ins.at != site {
            return ControlFlow::Continue(());
        }
        ControlFlow::Break(matches!(state.argument(0), Value::Returned(_)) && state.argument(2) == Value::Argument(2))
    });
    if verified != Some(true) {
        return Err("role dot does not receive the profile role".into());
    }
    Ok(dot)
}

extern "C-unwind" fn profile_dot(node: usize, gradient: usize, role: *const u64) -> usize {
    // SAFETY: install checks the three arguments and the profile pill's borrowed role pointer.
    let original: extern "C-unwind" fn(usize, usize, *const u64) -> usize =
        unsafe { std::mem::transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    let mut dot = original(node, gradient, role);
    if dot == 0
        || role.is_null()
        || !settings_model::get_or("plugins.BetterRoleDot.enabled", false)
        || !(settings_model::get_or("plugins.BetterRoleDot.copyRoleColorInProfilePopout", false)
            || settings_model::get_or("plugins.BetterRoleDot.bothStyles", false))
    {
        return dot;
    }
    let guild = extensions::live_context().guild_id;
    // SAFETY: the pill borrows the same role for its ID formatter, with the snowflake first.
    let role = unsafe { role.read() };
    if extensions::is_snowflake(guild) && extensions::is_snowflake(role) {
        make_clickable(&mut dot, &ROLE_DOT, || [guild as usize, role as usize]);
    }
    dot
}

pub(super) fn install(image: &Image, pill: usize) -> Result<Hook, String> {
    let dot = locate(image, pill)?;
    // SAFETY: locate verified the only call passes the element, gradient flag and role.
    unsafe { Hook::install(dot, profile_dot as *const () as usize, &TRAMPOLINE) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn locates_the_dot_inside_the_profile_role_pill() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let pills = functions_referencing(&image, b"\rprofile-role-\xc0");
            assert_eq!(pills.len(), 1);
            let dot = locate(&image, *pills.first().unwrap()).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "better_role_dot");
            pins.address("profile_dot", dot);
        }
    }
}
