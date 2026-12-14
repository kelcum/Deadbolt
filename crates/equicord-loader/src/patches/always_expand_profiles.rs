use std::collections::BTreeSet;
use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::api::settings_model;
use crate::utils::arguments::forwards;
use crate::utils::hook::Hook;
use crate::utils::image::{Callees, Image, Reach};

const POPOUT_GUILD: usize = 0;
const POPOUT_USER: usize = 0x118 / 8;

static POPOUT_TRAMP: AtomicUsize = AtomicUsize::new(0);
static TARGETS: OnceLock<Targets> = OnceLock::new();

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Targets {
    pub popout: usize,
    pub modal: usize,
    pub drop_view: usize,
}

#[repr(C)]
struct View([usize; 7]);

const RETURNING_CALLS: Callees = Callees {
    reach: Reach::FirstReturn,
    ..Callees::DIRECT_AND_SLOT_CALLS
};

pub fn locate(image: &Image) -> Result<Targets, String> {
    let openers: Vec<Vec<usize>> = image
        .functions_at_column(b"nav/profile_modal.rs", 41)
        .into_iter()
        .map(|(start, _)| image.callees(start, RETURNING_CALLS))
        .collect();
    // An opener may reach the profile opener through a wrapper of its own.
    let reaches = |calls: &[usize], open: usize| {
        calls.contains(&open)
            || calls
                .iter()
                .any(|&at| image.callees(at, Callees::DIRECT_AND_SLOT_CALLS).contains(&open))
    };
    let own: BTreeSet<[usize; 2]> = openers
        .iter()
        .filter_map(|calls| calls.last_chunk::<2>().copied())
        .filter(|&[open, _]| openers.len() > 1 && openers.iter().all(|calls| reaches(calls, open)))
        .collect();
    let &[[open, drop_view]] = &*own.into_iter().collect::<Vec<_>>() else {
        return Err("AlwaysExpandProfiles: profile modal opener not unique".to_owned());
    };
    let wrappers: BTreeSet<usize> = image
        .callers(open)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        // Newer builds fill the request in a leaf helper first.
        .filter(|&at| {
            image
                .callees(at, Callees::DIRECT_AND_SLOT_CALLS)
                .split_last()
                .is_some_and(|(&last, before)| {
                    last == open
                        && before
                            .iter()
                            .all(|&at| image.callees(at, Callees::DIRECT_AND_SLOT_CALLS).is_empty())
                })
        })
        .collect();
    let mut wrappers: Vec<(usize, usize)> = wrappers.into_iter().map(|at| (image.callers(at).len(), at)).collect();
    wrappers.sort_unstable();
    let modal = match wrappers[..] {
        [.., (second, _), (most, modal)] if most > second => modal,
        _ => return Err("AlwaysExpandProfiles: user profile modal unclear".to_owned()),
    };
    let hooks: BTreeSet<usize> = image
        .callees(open, Callees::DIRECT_AND_SLOT_CALLS)
        .into_iter()
        .collect();
    let near: BTreeSet<usize> = image
        .functions_at_column(b"sidebar_voice/rows.rs", 45)
        .into_iter()
        .flat_map(|(start, _)| image.callees(start, Callees::DIRECT_AND_SLOT_CALLS))
        .flat_map(|at| image.callees(at, Callees::DIRECT_AND_SLOT_CALLS))
        .collect();
    let mut near: Vec<(usize, usize)> = near
        .into_iter()
        .map(|at| {
            let shared: BTreeSet<usize> = image
                .callees(at, Callees::DIRECT_AND_SLOT_CALLS)
                .into_iter()
                .filter(|at| hooks.contains(at))
                .collect();
            (shared.len(), at)
        })
        .collect();
    near.sort_unstable();
    let popout = match near[..] {
        [.., (second, _), (most, popout)] if most > second + 1 => popout,
        _ => return Err("AlwaysExpandProfiles: profile popout opener unclear".to_owned()),
    };
    Ok(Targets {
        popout,
        modal,
        drop_view,
    })
}

pub fn open_profile(
    workspace: *mut c_void,
    user: u64,
    guild: [u64; 2],
    window: *mut c_void,
    context: *mut c_void,
) -> bool {
    let Some(targets) = TARGETS.get() else {
        return false;
    };
    // SAFETY: Phoenix's own opener for a user's full profile, called with the workspace, window and context
    // it runs with. It returns the opened view, which its callers drop.
    unsafe {
        let modal: extern "C-unwind" fn(*mut c_void, u64, u64, u64, *mut c_void, *mut c_void) -> View =
            std::mem::transmute(targets.modal);
        let drop: extern "C-unwind" fn(*mut View) = std::mem::transmute(targets.drop_view);
        let mut view = modal(workspace, user, guild[0], guild[1], window, context);
        drop(&mut view);
    }
    true
}

extern "C-unwind" fn popout_detour(
    workspace: *mut c_void,
    popout: *mut u64,
    window: *mut c_void,
    context: *mut c_void,
) {
    if settings_model::get_or("plugins.AlwaysExpandProfiles.enabled", false) {
        // SAFETY: the popout's request starts with its `Option<u64>` server and holds the user id.
        let (guild, user) = unsafe {
            (
                popout.add(POPOUT_GUILD).cast::<[u64; 2]>().read(),
                popout.add(POPOUT_USER).read(),
            )
        };
        if crate::plugin_api::extensions::is_snowflake(user) && open_profile(workspace, user, guild, window, context) {
            return;
        }
    }
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(*mut c_void, *mut u64, *mut c_void, *mut c_void) =
        unsafe { std::mem::transmute(POPOUT_TRAMP.load(Ordering::Acquire)) };
    original(workspace, popout, window, context)
}

fn hookable(image: &Image, targets: &Targets) -> Result<(), String> {
    forwards(image, targets.popout, 4).map_err(|refusal| refusal.describe("AlwaysExpandProfiles: hook target"))
}

pub fn install(image: &Image) -> String {
    let targets = match locate(image) {
        Ok(targets) => targets,
        Err(err) => return err,
    };
    if let Err(refusal) = hookable(image, &targets) {
        return refusal;
    }
    let _ = TARGETS.set(targets);
    // SAFETY: the opener takes the four arguments the detour forwards and returns nothing.
    match unsafe { Hook::install_all(&[(targets.popout, popout_detour as *const () as usize, &POPOUT_TRAMP)]) } {
        Ok(()) => format!(
            "AlwaysExpandProfiles: hooked the profile popout at {:#x}, full profile at {:#x}",
            targets.popout - image.base,
            targets.modal - image.base,
        ),
        Err((_, err)) => format!("AlwaysExpandProfiles: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_the_profile_popout_and_the_full_profile() {
        use crate::utils::pins::{Address, Pins};
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let targets = locate(&image).unwrap();
            if !image.arm64 {
                forwards(&image, targets.popout, 4).unwrap_or_else(|refusal| panic!("{}", refusal.describe(variable)));
            }
            let mut pins = Pins::open(&image, "always_expand_profiles");
            pins.pin("popout", Some(Address(targets.popout - image.base)));
            pins.pin("modal", Some(Address(targets.modal - image.base)));
            pins.pin("drop_view", Some(Address(targets.drop_view - image.base)));
        }
    }
}
