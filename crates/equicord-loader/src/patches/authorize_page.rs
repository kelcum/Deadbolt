use std::ffi::c_void;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::locate::{functions_referencing, x86_entry};
use crate::components::settings::tabs::cloud;
use crate::plugin_api::notifications;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::hook::Hook;
use crate::utils::image::{Image, Slots};
use crate::utils::ops::{Op, Target};

static OPEN_LINK: AtomicUsize = AtomicUsize::new(0);
static OPEN_URL_TRAMP: AtomicUsize = AtomicUsize::new(0);

type Open = extern "C-unwind" fn(*const u8, usize, *mut c_void);

#[derive(Debug)]
struct Found {
    open_link: usize,
    open_url: usize,
}

fn locate(image: &Image) -> Result<Found, String> {
    let handlers: Vec<usize> = functions_referencing(image, b"deep link: nothing in the app")
        .into_iter()
        .collect();
    let [handler] = handlers[..] else {
        return Err(format!("link handler not unique ({} matches)", handlers.len()));
    };
    // Links the system hands over open as origin 0.
    let mut links: Vec<usize> = image
        .callers(handler)
        .into_iter()
        .filter_map(|site| image.function_bounds(site))
        .filter(|&(start, end)| {
            flow::walk(image, start, end, |ins, state| match ins.op {
                Op::Call(Target::Direct(target)) if target == handler => ControlFlow::Break(
                    [1, 2, 3, 4].map(|n| state.argument(n))
                        == [
                            Value::Argument(0),
                            Value::Argument(1),
                            Value::Constant(0),
                            Value::Argument(2),
                        ],
                ),
                _ => ControlFlow::Continue(()),
            }) == Some(true)
        })
        .map(|(start, _)| start)
        .collect();
    links.dedup();
    let [open_link] = links[..] else {
        return Err(format!("launch link opener not unique ({} matches)", links.len()));
    };
    let (start, end) = image.function_bounds(handler).ok_or("link handler has no bounds")?;
    let mut urls: Vec<usize> = Vec::new();
    let _ = flow::walk(image, start, end, |ins, state| {
        let target = match ins.op {
            Op::Call(Target::Direct(target)) => Some(target),
            Op::Call(Target::Slot(slot)) => image.slot(slot, Slots::InCode),
            _ => None,
        };
        let from_stack = |n| {
            matches!(
                state.argument(n),
                Value::Loaded {
                    from: Holder::Stack,
                    ..
                }
            )
        };
        if from_stack(0) && from_stack(1) && state.argument(2) == Value::Argument(4) {
            urls.extend(target);
        }
        ControlFlow::<()>::Continue(())
    });
    urls.sort_unstable();
    urls.dedup();
    let [open_url] = urls[..] else {
        return Err(format!("url opener not unique ({} matches)", urls.len()));
    };
    Ok(Found {
        open_link: x86_entry(image, open_link, 3)?,
        open_url: x86_entry(image, open_url, 3)?,
    })
}

extern "C-unwind" fn open_url_detour(url: *const u8, len: usize, app: *mut c_void) {
    // SAFETY: Phoenix passes the &str it is about to open.
    let link = std::str::from_utf8(unsafe { std::slice::from_raw_parts(url, len) }).ok();
    if link.is_some_and(cloud::take_redirect) {
        return;
    }
    // SAFETY: set before the entry is patched.
    let original: Open = unsafe { std::mem::transmute(OPEN_URL_TRAMP.load(Ordering::Acquire)) };
    if let Some(target) = link.and_then(super::open_in_app::rewrite) {
        original(target.as_ptr(), target.len(), app);
    } else {
        original(url, len, app);
    }
}

pub(crate) fn open(query: &str) -> bool {
    let open_link = OPEN_LINK.load(Ordering::Acquire);
    let link = format!("discord://-/oauth2/authorize?{query}");
    open_link != 0
        && notifications::run_on_app(move |app| {
            // SAFETY: install stores the handler Phoenix runs for links the system hands over, which borrows the link.
            let open: Open = unsafe { std::mem::transmute(open_link) };
            open(link.as_ptr(), link.len(), app);
        })
}

pub fn install(image: &Image) -> String {
    let found = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("authorize_page: {err}"),
    };
    // SAFETY: the target starts open_url(&str, &mut App), which returns nothing, and the detour forwards every argument.
    match unsafe { Hook::install(found.open_url, open_url_detour as *const () as usize, &OPEN_URL_TRAMP) } {
        Ok(hook) => {
            std::mem::forget(hook);
            OPEN_LINK.store(found.open_link, Ordering::Release);
            format!("authorize_page: hooked at {:#x}", found.open_url - image.base)
        }
        Err(err) => format!("authorize_page: hook failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn locates_the_link_and_url_openers() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let found = super::locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = crate::utils::pins::Pins::open(&image, "authorize_page");
            pins.address("open_link", found.open_link);
            pins.address("open_url", found.open_url);
        }
    }
}
