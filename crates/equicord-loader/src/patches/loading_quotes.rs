use std::hash::{BuildHasher, RandomState};
use std::ops::ControlFlow;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::locate::{functions_referencing, x86_entry};
use crate::api::{SharedString, settings_model};
use crate::plugin_api::deadbolt_splash;
use crate::utils::flow::{self, Value};
use crate::utils::hook::Hook;
use crate::utils::image::{Callees, Image};
use crate::utils::ops::{Cond, Op};

const NATIVE_TIPS: usize = 58;

fn locate(image: &Image) -> Result<usize, String> {
    let headings = functions_referencing(image, b"LOADING_DID_YOU_KNOW");
    let views = functions_referencing(image, b"connecting-tip");
    let selectors = functions_referencing(image, b"LOADING_TIP_21");
    let mut matches = Vec::new();
    for &view in views.intersection(&headings) {
        let Some((start, end)) = image.function_bounds(view) else {
            continue;
        };
        for (_, target) in image.branches(start, end, Callees::DIRECT_AND_SLOT_CALLS) {
            if !selectors.contains(&target) {
                continue;
            }
            let Some((start, end)) = image.function_bounds(target) else {
                continue;
            };
            let mut plain = false;
            let mut rich = false;
            let mut bytes = 0u32;
            let mut indexed = false;
            flow::walk_with_output::<()>(image, start, end, |ins, state| {
                if let Some(test) = state.test(ins)
                    && test.lhs == Value::Argument(0)
                    && let Value::Constant(bound) = test.rhs
                    && !test.and
                {
                    indexed |= match test.cond {
                        Cond::Above | Cond::BelowOrEqual => bound == NATIVE_TIPS as u64 - 1,
                        Cond::AboveOrEqual | Cond::Below => bound == NATIVE_TIPS as u64,
                        _ => false,
                    };
                }
                if let Op::Store { mem, src, size, pair } = ins.op
                    && mem.base.is_some_and(|base| state.value(base) == Value::Output)
                {
                    let width = size * if pair.is_some() { 2 } else { 1 };
                    if (0..32).contains(&mem.offset) && mem.offset + i64::from(width) <= 32 {
                        bytes |= (u32::MAX >> (32 - width)) << mem.offset;
                    }
                    if mem.offset == 0 && size == 8 {
                        plain |= state.operand(src) == Value::Constant(0);
                        rich |= state.operand(src) == Value::Constant(1);
                    }
                }
                ControlFlow::Continue(())
            });
            if indexed && plain && rich && bytes == u32::MAX {
                matches.push(target);
            }
        }
    }
    let [target] = matches[..] else {
        return Err("loading tip selector not unique".into());
    };
    x86_entry(image, target, 2)
}

static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static RANDOM: OnceLock<RandomState> = OnceLock::new();

#[repr(C)]
struct Tip {
    kind: usize,
    text: SharedString,
}

type Selector = extern "C-unwind" fn(usize) -> Tip;

fn choose<'a>(seed: usize, presets: bool, discord: bool, custom: &'a str, delimiter: &str) -> Option<&'a str> {
    let mut quotes = include_str!("../../../../plugins/loadingQuotes/quotes.txt")
        .lines()
        .map(str::trim)
        .filter(|line| presets && !line.is_empty() && !line.starts_with('#'))
        .chain(custom.split(delimiter).filter(|s| !s.is_empty()));
    let count = quotes.clone().count() + if discord { NATIVE_TIPS } else { 0 };
    if count == 0 {
        return Some("Did you really disable all loading quotes? What a buffoon you are...");
    }
    quotes.nth(seed % count)
}

extern "C-unwind" fn select_tip(index: usize) -> Tip {
    deadbolt_splash::connecting_screen_drawn();
    if deadbolt_splash::enabled() {
        if let Some(text) = deadbolt_splash::tip(index, NATIVE_TIPS).and_then(|text| SharedString::try_owned(&text)) {
            return Tip { kind: 0, text };
        }
    } else if settings_model::get("plugins.LoadingQuotes.enabled") {
        let custom = settings_model::value("plugins.LoadingQuotes.additionalQuotes");
        let delimiter = settings_model::value("plugins.LoadingQuotes.additionalQuotesDelimiter");
        let seed = RANDOM.get_or_init(RandomState::new).hash_one(index) as usize;
        if let Some(text) = choose(
            seed,
            settings_model::get_or("plugins.LoadingQuotes.enablePluginPresetQuotes", true),
            settings_model::get("plugins.LoadingQuotes.enableDiscordPresetQuotes"),
            custom.as_ref().and_then(|v| v.as_str()).unwrap_or_default(),
            delimiter.as_ref().and_then(|v| v.as_str()).unwrap_or("|"),
        )
        .and_then(SharedString::try_owned)
        {
            return Tip { kind: 0, text };
        }
    }
    // SAFETY: Hook publishes the original selector before enabling the detour.
    let original: Selector = unsafe { std::mem::transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    original(index)
}

pub fn install(image: &Image) -> String {
    let Ok(target) = locate(image) else {
        return "LoadingQuotes: loading tip selector not found".into();
    };
    // SAFETY: the selector takes a tip index and returns a tag and 24 bytes through the hidden output pointer.
    match unsafe { Hook::install(target, select_tip as *const () as usize, &TRAMPOLINE) } {
        Ok(_) => format!("LoadingQuotes: hooked loading tips at {:#x}", target - image.base),
        Err(e) => format!("LoadingQuotes: hook failed: {e}"),
    }
}

#[test]
fn locates_the_loading_tip_selector() {
    use crate::utils::pins::{Address, Pins};
    for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
        let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
            continue;
        };
        let target = locate(&image).unwrap();
        Pins::open(&image, "loading_quotes").pin("selector", Some(Address(target - image.base)));
    }
}

#[test]
fn selects_preset_custom_and_native_quotes() {
    assert_eq!(choose(0, true, false, "", "|"), Some("Explode"));
    assert_eq!(choose(3, false, false, "one::::two::", "::"), Some("two"));
    assert_eq!(choose(0, false, true, "one", "|"), Some("one"));
    assert_eq!(choose(1, false, true, "one", "|"), None);
    assert_eq!(choose(0, false, true, "", "|"), None);
    assert!(choose(0, false, false, "", "|").unwrap().contains("disable"));
}
