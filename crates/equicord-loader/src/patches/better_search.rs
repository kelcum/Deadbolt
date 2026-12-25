use std::collections::BTreeSet;
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::json;

use super::gateway::{alloc_phoenix_string, free};
use super::locate::{follow_tail_branches, functions_referencing};
use crate::api::gateway::{self, Verdict};
use crate::utils::arguments;
use crate::utils::flow::{self, Holder, Value};
use crate::utils::hook::Hook;
use crate::utils::image::{Callees, Image};
use crate::utils::ops::Op;

static TRAMPOLINE: AtomicUsize = AtomicUsize::new(0);
static GROW: AtomicUsize = AtomicUsize::new(0);
const PAGE: &str = "equicord:search-page";
const EVENT: &str = "equicord:search-filters";

#[repr(C)]
struct Text([usize; 3]);

impl Text {
    fn new(value: &str) -> Option<Self> {
        // SAFETY: the gateway allocator is checked before creating a Phoenix string.
        unsafe { alloc_phoenix_string(value).map(Self) }
    }

    fn read(&self) -> Option<&str> {
        let [cap, ptr, len] = self.0;
        if len == 0 {
            return Some("");
        }
        if len > cap || cap > 65536 || ptr < 0x10000 {
            return None;
        }
        // SAFETY: a live search parameter owns its UTF-8 buffer for the duration of the borrow.
        std::str::from_utf8(unsafe { std::slice::from_raw_parts(ptr as *const u8, len) }).ok()
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        if self.0[0] != 0 {
            // SAFETY: replaced and uncommitted strings still belong to Phoenix's allocator.
            unsafe { free(self.0[1], self.0[0]) };
        }
    }
}

type Pair = [Text; 2];

#[repr(C)]
struct Query {
    cap: usize,
    data: *mut Pair,
    len: usize,
}

fn locate(image: &Image) -> Result<(usize, usize), String> {
    let filters = functions_referencing(image, b"include_nsfw");
    let mentions = functions_referencing(image, b"mention_everyone");
    let builders: Vec<_> = filters.intersection(&mentions).copied().collect();
    let [build] = builders[..] else {
        return Err(format!("expected one search query builder, found {}", builders.len()));
    };
    arguments::forwards(image, build, if image.arm64 { 2 } else { 3 }).map_err(|err| err.describe("search query"))?;
    let (_, end) = image.function_bounds(build).ok_or("search query bounds missing")?;
    let mut buffer = false;
    let mut length = false;
    flow::walk_with_output::<()>(image, build, end, |ins, state| {
        if let Op::Store { mem, size, .. } = ins.op {
            match state.address(mem, 0) {
                Value::Output if size == 16 => buffer = true,
                Value::Offset {
                    from: Holder::Output,
                    offset: 16,
                } if size == 8 => length = true,
                _ => {}
            }
        }
        ControlFlow::Continue(())
    });
    if !buffer || !length {
        return Err(format!("search output missing buffer={buffer} length={length}"));
    }
    let calls = image.callees(build, Callees::DIRECT_AND_SLOT_CALLS);
    let mut candidates: BTreeSet<_> = calls.iter().copied().collect();
    for call in calls {
        if image
            .function_bounds(call)
            .is_some_and(|(start, end)| end - start < 512)
        {
            candidates.extend(image.callees(call, Callees::DIRECT_AND_SLOT_CALLS));
        }
    }
    let mut grows = BTreeSet::new();
    for addr in candidates {
        let addr = follow_tail_branches(image, addr);
        let Some((start, end)) = image.function_bounds(addr) else {
            continue;
        };
        if end - start > 128 {
            continue;
        }
        let matched = flow::walk(image, start, end, |ins, state| {
            if !matches!(ins.op, Op::Call(_)) {
                return ControlFlow::Continue(());
            }
            ControlFlow::Break(
                state.argument(0) == Value::Argument(0)
                    && state.argument(1)
                        == Value::Loaded {
                            from: Holder::Argument(0),
                            offset: 0,
                            size: 8,
                        }
                    && state.argument(2) == Value::Constant(1)
                    && state.argument(3) == Value::Constant(8)
                    && state.argument(4) == Value::Constant(size_of::<Pair>() as u64),
            )
        });
        if matched == Some(true) {
            grows.insert(start);
        }
    }
    if grows.len() != 1 {
        return Err(format!("expected one search pair grow function, found {}", grows.len()));
    }
    let grow = *grows.first().unwrap();
    arguments::forwards(image, grow, 1).map_err(|err| err.describe("search pair growth"))?;
    Ok((build, grow))
}

extern "C-unwind" fn build(query: usize, offset: u32) -> Query {
    // SAFETY: the builder returns a three-word vector through its hidden output pointer.
    let original: extern "C-unwind" fn(usize, u32) -> Query =
        unsafe { std::mem::transmute(TRAMPOLINE.load(Ordering::Acquire)) };
    let mut result = original(query, offset);
    if (gateway::has_before(EVENT) || gateway::has_before(PAGE))
        && result.len > 0
        && result.len <= result.cap
        && result.cap <= 4096
        && crate::utils::sys::is_plausible_ptr(result.data as usize)
    {
        if gateway::has_before(PAGE) {
            result.fix_page();
        }
        if gateway::has_before(EVENT) {
            result.filter();
        }
    }
    result
}

impl Query {
    fn entries(&mut self) -> &mut [Pair] {
        // SAFETY: the builder just returned this owned vector of initialized String pairs.
        unsafe { std::slice::from_raw_parts_mut(self.data, self.len) }
    }

    fn push(&mut self, pair: Pair) {
        if self.len == self.cap {
            // SAFETY: locate checks grow_one reserves one slot of the pair's size and alignment.
            let grow: extern "C-unwind" fn(&mut Query) = unsafe { std::mem::transmute(GROW.load(Ordering::Acquire)) };
            grow(self);
        }
        // SAFETY: the next slot is reserved and takes ownership of both strings.
        unsafe { self.data.add(self.len).write(pair) };
        self.len += 1;
    }

    fn fix_page(&mut self) -> Option<()> {
        let entries = self.entries();
        let index = entries.iter().position(|[key, _]| key.read() == Some("offset"))?;
        let offset = entries[index][1].read()?.parse::<u32>().ok()?;
        if offset <= 5000 {
            return None;
        }
        let sort = entries.iter().position(|[key, _]| key.read() == Some("sort_order"));
        let order = sort.and_then(|i| entries[i][1].read()).unwrap_or("desc");
        let Verdict::Replace(data) = gateway::local(PAGE, json!({"offset":offset,"sort_order":order}).to_string())?
        else {
            return None;
        };
        let next: serde_json::Value = serde_json::from_str(&data).ok()?;
        let order = next["sort_order"].as_str()?;
        if !matches!(order, "asc" | "desc") || next["offset"] != 0 {
            return None;
        }
        let zero = Text::new("0")?;
        let pair = [Text::new("sort_order")?, Text::new(order)?];
        entries[index][1] = zero;
        if let Some(i) = sort {
            entries[i] = pair;
        } else {
            self.push(pair);
        }
        Some(())
    }

    fn filter(&mut self) -> Option<()> {
        let entries = self.entries();
        let index = entries.iter().position(|[key, _]| key.read() == Some("content"))?;
        let content = entries[index][1].read()?;
        if !content.contains(':') {
            return None;
        }
        let Verdict::Replace(data) = gateway::local(EVENT, json!({"content":content}).to_string())? else {
            return None;
        };
        let next: serde_json::Value = serde_json::from_str(&data).ok()?;
        let rest = next["content"].as_str()?;
        let filters = next["filters"].as_array()?;
        if filters.is_empty() || filters.len() > 64 || rest.len() > content.len() {
            return None;
        }
        let mut additions = Vec::new();
        for pair in filters {
            let key = pair[0].as_str()?;
            let value = pair[1].as_str()?;
            if key.len() > 32 || value.len() > 4096 || !key.bytes().all(|b| b == b'_' || b.is_ascii_lowercase()) {
                return None;
            }
            additions.push([Text::new(key)?, Text::new(value)?]);
        }
        if rest.is_empty() {
            entries[index..].rotate_left(1);
            self.len -= 1;
            // SAFETY: the removed content pair is now outside the initialized prefix.
            unsafe { self.data.add(self.len).drop_in_place() };
        } else {
            entries[index][1] = Text::new(rest)?;
        }
        for pair in additions {
            let key = pair[0].read();
            if matches!(key, Some("include_nsfw" | "mention_everyone" | "slop")) {
                let current = self.entries();
                if let Some(existing) = current.iter_mut().find(|entry| entry[0].read() == key) {
                    *existing = pair;
                    continue;
                }
            }
            self.push(pair);
        }
        Some(())
    }
}

pub fn install(image: &Image) -> String {
    let (target, grow) = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("BetterSearch: {err}"),
    };
    GROW.store(grow, Ordering::Release);
    // SAFETY: locate verified the hidden output and the two explicit arguments.
    match unsafe { Hook::install(target, build as *const () as usize, &TRAMPOLINE) } {
        Ok(_) => format!("BetterSearch: query at {:#x}", target - image.base),
        Err(err) => format!("BetterSearch: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn locates_the_search_parameter_builder() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let (build, grow) = locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "better_search");
            pins.address("build", build);
            pins.address("grow", grow);
        }
    }
}
