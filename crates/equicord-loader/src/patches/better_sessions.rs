use std::mem::{MaybeUninit, transmute};
use std::ops::ControlFlow;
use std::panic::catch_unwind;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::locate::functions_referencing;
use crate::api::{SharedString, settings_model};
use crate::components::settings::tabs::equicord::local_time;
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::hook::replace_direct_call;
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Cond, Op};

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);

#[repr(C)]
struct LastUsed {
    tag: u32,
    millis: MaybeUninit<u64>,
}

fn locate(image: &Image) -> Result<(usize, usize), String> {
    let rows = functions_referencing(image, b"AUTH_SESSIONS_SESSION_LOG_OUT");
    let times = functions_referencing(image, b"AUTH_SESSIONS_ACTIVE_RECENTLY");
    let sites: Vec<_> = rows
        .into_iter()
        .flat_map(|row| image.branches_of(row, Callees::DIRECT_AND_SLOT_CALLS))
        .filter(|(_, target)| times.contains(target))
        .collect();
    let [(site, format)] = sites[..] else {
        return Err(format!("expected one device time call, found {}", sites.len()));
    };
    arguments::forwards(image, format, if image.arm64 { 2 } else { 3 }).map_err(|err| err.describe("device time"))?;
    let (_, end) = image.function_bounds(format).ok_or("device time bounds missing")?;
    let mut guard = false;
    let mut timestamp = false;
    flow::walk_with_output::<()>(image, format, end, |ins, state| {
        match ins.op {
            Op::Branch(_) => {
                guard = state.test(ins).is_some_and(|test| {
                    !test.and
                        && matches!(
                            (test.lhs, test.cond, test.rhs),
                            (
                                Value::Loaded {
                                    from: Holder::Argument(1),
                                    offset: 0,
                                    size: 4
                                },
                                Cond::NotEqual,
                                Value::Constant(1)
                            ) | (
                                Value::Loaded {
                                    from: Holder::Argument(1),
                                    offset: 0,
                                    size: 8
                                },
                                Cond::Equal,
                                Value::Constant(0)
                            )
                        )
                });
            }
            Op::Load { mem, size: 8, .. } if guard => {
                timestamp |= state.load(mem, 0, 8)
                    == Value::Loaded {
                        from: Holder::Argument(1),
                        offset: 8,
                        size: 8,
                    };
            }
            Op::Call(_) => return ControlFlow::Break(()),
            _ => {}
        }
        ControlFlow::Continue(())
    });
    if !timestamp {
        return Err("device timestamp layout changed".into());
    }
    Ok((site, format))
}

extern "C-unwind" fn device_time(context: usize, value: *const LastUsed) -> SharedString {
    // SAFETY: the saved call returns a SharedString and borrows the context and optional timestamp.
    let original: extern "C-unwind" fn(usize, *const LastUsed) -> SharedString =
        unsafe { transmute(ORIGINAL.load(Ordering::Acquire)) };
    let label = catch_unwind(|| {
        if !settings_model::get_or("plugins.BetterSessions.enabled", false) {
            return None;
        }
        // SAFETY: the Devices call borrows a LastUsed with the tag and payload verified by locate.
        unsafe { value.as_ref()?.label() }
    });
    label.ok().flatten().unwrap_or_else(|| original(context, value))
}

impl LastUsed {
    unsafe fn label(&self) -> Option<SharedString> {
        if self.tag != 1 {
            return None;
        }
        // SAFETY: the present variant initializes the timestamp at offset eight.
        let ms = unsafe { self.millis.assume_init() };
        if !(1_420_070_400_000..4_102_444_800_000).contains(&ms) {
            return None;
        }
        let seconds = ms / 1000;
        let [year, month, day, hour, minute] = local_time(seconds);
        SharedString::try_owned(&format!(
            "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{:02}",
            seconds % 60
        ))
    }
}

pub fn install(image: &Image) -> String {
    let (site, format) = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("BetterSessions: {err}"),
    };
    match replace_direct_call(image, site, format, device_time as *const () as usize, || {
        ORIGINAL.store(format, Ordering::Release);
        Ok(())
    }) {
        Ok(()) => format!("BetterSessions: device time at {:#x}", site - image.base),
        Err(err) => format!("BetterSessions: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn only_present_epoch_milliseconds_get_a_local_time() {
        let absent = LastUsed {
            tag: 0,
            millis: MaybeUninit::uninit(),
        };
        let elapsed = LastUsed {
            tag: 1,
            millis: MaybeUninit::new(3600000),
        };
        let date = LastUsed {
            tag: 1,
            millis: MaybeUninit::new(1_735_689_645_000),
        };
        // SAFETY: both present variants have initialized payloads and the returned text is inline.
        unsafe {
            assert!(absent.label().is_none());
            assert!(elapsed.label().is_none());
            let label = date.label().unwrap();
            let text = SharedString::bytes_at((&raw const label).cast(), 23).unwrap();
            assert_eq!(text.len(), 19);
            assert!(text.ends_with(b":45"));
        }
    }

    #[test]
    fn locates_only_the_devices_call_to_the_shared_formatter() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let (site, format) = locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "better_sessions");
            pins.address("device_time", site);
            pins.address("formatter", format);
        }
    }
}
