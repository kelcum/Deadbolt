use std::collections::HashMap;
use std::mem::{MaybeUninit, transmute};
use std::ops::ControlFlow;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::api::{SharedString, settings_model};
use crate::components::gpui;
use crate::plugin_api::badges::full_profile;
use crate::plugin_api::extensions::is_snowflake;
use crate::plugins::natives;
use crate::utils::hook::Hook;

use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Root, Value};
use crate::utils::image::{Callees, Image};
use crate::utils::ops::Op;

#[derive(Clone, Copy)]
#[repr(C)]
struct Row {
    name: MaybeUninit<[usize; 3]>,
    fields: [MaybeUninit<usize>; 12],
    guild: u64,
    tail: [MaybeUninit<usize>; 5],
}

#[derive(Clone, Copy)]
#[repr(C)]
struct List {
    begin: *const Row,
    end: *const Row,
    context: [usize; 3],
}

const ROW_SIZE: usize = size_of::<Row>();
const GUILD: usize = std::mem::offset_of!(Row, guild);

static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static DETAILS: Mutex<Option<Details>> = Mutex::new(None);

struct Details {
    user: u64,
    requested: Instant,
    guilds: HashMap<u64, String>,
}

struct Names(Vec<[usize; 3]>);

impl Drop for Names {
    fn drop(&mut self) {
        for name in self.0.drain(..) {
            // SAFETY: each entry owns a replacement name borrowed only during the native list call.
            unsafe { SharedString::release(name) };
        }
    }
}

fn locate(image: &Image, render: usize) -> Result<usize, String> {
    let labels = super::locate::functions_referencing(image, b"USER_PROFILE_MUTUAL_GUILD_GO_TO_SERVER_A11Y_LABEL");
    if labels.len() != 1 {
        return Err(format!("expected one mutual server label, found {}", labels.len()));
    }
    let label = *labels.first().unwrap();
    let site = image.only_caller(label).ok_or("mutual server label call not unique")?;
    let list = image.function_start(site).ok_or("mutual server list missing")?;
    let name_call = image
        .branches_of(list, Callees::DIRECT_AND_SLOT_CALLS)
        .into_iter()
        .map(|(at, _)| at)
        .filter(|&at| at < site)
        .max()
        .ok_or("mutual server name missing")?;
    let caller = |target| image.only_caller(target).and_then(|site| image.function_start(site));
    let tab = caller(list).ok_or("mutual server tab not unique")?;
    if !image.callees(render, Callees::DIRECT_AND_SLOT_CALLS).contains(&tab) {
        return Err("mutual servers are outside the full profile".into());
    }
    arguments::forwards(image, list, 2).map_err(|err| err.describe("mutual server list"))?;
    let (_, end) = image.function_bounds(list).ok_or("mutual server list has no bounds")?;
    let begin = Holder::Loaded {
        from: Root::Argument(1),
        offset: 0,
    };
    let mut fields = [false; 5];
    let mut guild = false;
    let mut stride = false;
    let mut name = false;
    flow::walk::<()>(image, list, end, |ins, state| {
        match ins.op {
            Op::Load { mem, size: 8, pair, .. } => {
                for extra in [0, 8].into_iter().take(1 + usize::from(pair.is_some())) {
                    let Value::Loaded { from, offset, .. } = state.load(mem, extra, 8) else {
                        continue;
                    };
                    if from == Holder::Argument(1) && (0..=32).contains(&offset) && offset % 8 == 0 {
                        fields[offset as usize / 8] = true;
                    }
                    guild |= from == begin && offset == GUILD as i64 && ins.at < name_call;
                }
            }
            Op::Call(_) if ins.at == name_call => {
                let arg = state.argument(0);
                name =
                    arg == Value::Loaded {
                        from: Holder::Argument(1),
                        offset: 0,
                        size: 8,
                    } || arg == Value::Offset { from: begin, offset: 0 };
            }
            Op::Add { imm, .. } if imm == ROW_SIZE as i64 && ins.at > site => stride = true,
            _ => {}
        }
        ControlFlow::Continue(())
    });
    if !fields.into_iter().all(|v| v) || !guild || !stride || !name {
        return Err("unrecognized mutual server iterator or name field".into());
    }
    Ok(list)
}

fn decorate(user: u64, rows: &[Row]) -> Option<(Vec<Row>, Names)> {
    let mut details = DETAILS.lock().unwrap_or_else(|e| e.into_inner());
    if details.as_ref().is_none_or(|d| {
        d.user != user
            || d.requested.elapsed() >= Duration::from_secs(10)
            || rows.iter().any(|row| !d.guilds.contains_key(&row.guild))
    }) {
        let guilds: Vec<_> = rows.iter().map(|row| row.guild.to_string()).collect();
        let event = json!({"userId": user.to_string(), "guildIds": guilds});
        if crate::bridge::try_dispatch_event("equicord:mutual-servers", event) {
            let mut guilds = details
                .take()
                .filter(|d| d.user == user)
                .map(|d| d.guilds)
                .unwrap_or_default();
            for row in rows {
                guilds.entry(row.guild).or_default();
            }
            *details = Some(Details {
                user,
                requested: Instant::now(),
                guilds,
            });
        }
    }
    let data = details.as_ref().filter(|d| d.user == user)?;
    let labels: Vec<_> = rows
        .iter()
        .enumerate()
        .filter_map(|(i, row)| {
            let label = data.guilds.get(&row.guild).filter(|s| !s.is_empty())?;
            Some((i, label.clone()))
        })
        .collect();
    drop(details);
    if labels.is_empty() {
        return None;
    }
    let mut copy = rows.to_vec();
    let mut names = Names(Vec::with_capacity(labels.len()));
    for (index, label) in labels {
        // SAFETY: the list passes the first field to the server name reader before formatting the label.
        let Ok(bytes) = (unsafe { SharedString::bytes_at(rows[index].name.as_ptr().cast(), 512) }) else {
            continue;
        };
        let Ok(name) = std::str::from_utf8(bytes) else { continue };
        if let Some(text) = SharedString::try_owned(&format!("{name} · {label}")) {
            // SAFETY: the three words are moved into Names. Phoenix borrows the row and retains its own copies.
            let words = unsafe { transmute::<SharedString, [usize; 3]>(text) };
            names.0.push(words);
            copy[index].name.write(words);
        }
    }
    Some((copy, names))
}

extern "C-unwind" fn list_detour(parent: usize, list: *const List) -> usize {
    // SAFETY: the locator checks both arguments and Hook publishes the trampoline before patching.
    let original: extern "C-unwind" fn(usize, *const List) -> usize =
        unsafe { transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    let changed = std::panic::catch_unwind(|| {
        let user = full_profile::rendered_user()?;
        if !settings_model::get_or("plugins.BetterMutualServers.enabled", false) {
            return None;
        }
        // SAFETY: the native iterator loads both bounds and the three captured values from its second argument.
        let mut view = unsafe { *list.as_ref()? };
        let bytes = (view.end as usize).checked_sub(view.begin as usize)?;
        if view.begin.is_null()
            || !view.begin.is_aligned()
            || !bytes.is_multiple_of(ROW_SIZE)
            || !(1..=512).contains(&(bytes / ROW_SIZE))
        {
            return None;
        }
        // SAFETY: the checked iterator borrows this range of rows for the duration of the call.
        let rows = unsafe { std::slice::from_raw_parts(view.begin, bytes / ROW_SIZE) };
        if rows.iter().any(|row| !is_snowflake(row.guild)) {
            return None;
        }
        let (copy, names) = decorate(user, rows)?;
        let range = copy.as_ptr_range();
        view.begin = range.start;
        view.end = range.end;
        Some((view, copy, names))
    });
    match changed {
        Ok(Some((view, _rows, _names))) => original(parent, &view),
        _ => original(parent, list),
    }
}

pub(crate) fn install(image: &Image, render: usize) -> Result<(), String> {
    let target = locate(image, render)?;
    // SAFETY: locate verified the list iterator layout and the detour forwards both arguments.
    unsafe { Hook::install(target, list_detour as *const () as usize, &TRAMPOLINE) }?;
    natives::register("setMutualServerDetails", |args| {
        let mut cache = DETAILS.lock().unwrap_or_else(|e| e.into_inner());
        if args[0].is_null() {
            *cache = None;
            return Ok(json!(false));
        }
        let user = args[0].as_str().and_then(|id| id.parse::<u64>().ok());
        let Some(data) = cache.as_mut().filter(|d| Some(d.user) == user) else {
            return Ok(json!(false));
        };
        let mut changed = false;
        for (id, label) in &mut data.guilds {
            if let Some(text) = args[1][id.to_string()]
                .as_str()
                .filter(|s| s.len() <= 1024 && s != label)
            {
                *label = text.to_owned();
                changed = true;
            }
        }
        drop(cache);
        if changed {
            gpui::redraw_workspace();
        }
        Ok(json!(changed))
    });
    crate::log(&format!(
        "BetterMutualServers: hooked list at {:#x}",
        target - image.base
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn adds_details_only_to_matching_rows_and_leaves_original_names_alone() {
        let name = SharedString::new("Lab");
        // SAFETY: the static name needs no drop and has the same three words as the field.
        let words = unsafe { transmute::<SharedString, [usize; 3]>(name) };
        let row = Row {
            name: MaybeUninit::new(words),
            fields: [MaybeUninit::uninit(); 12],
            guild: 1,
            tail: [MaybeUninit::uninit(); 5],
        };
        let rows = [row, Row { guild: 2, ..row }];
        *DETAILS.lock().unwrap() = Some(Details {
            user: 3,
            requested: Instant::now(),
            guilds: HashMap::from([(1, "Admin".into()), (2, String::new())]),
        });
        let (changed, _names) = decorate(3, &rows).unwrap();
        // SAFETY: the original name is static and the replacement is held by _names.
        let labels = [&rows[0], &changed[0], &changed[1]]
            .map(|r| unsafe { SharedString::bytes_at(r.name.as_ptr().cast(), 64).unwrap() });
        assert_eq!(labels, ["Lab".as_bytes(), "Lab · Admin".as_bytes(), "Lab".as_bytes()]);
        *DETAILS.lock().unwrap() = None;
    }

    #[test]
    fn locates_the_mutual_server_list() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let render = crate::plugin_api::badges::full_profile::locate(&image).unwrap().render;
            let list = locate(&image, render).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "better_mutual_servers");
            pins.address("list", list);
        }
    }
}
