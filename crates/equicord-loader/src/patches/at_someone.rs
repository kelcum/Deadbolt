use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::mem::MaybeUninit;
use std::ops::ControlFlow;
use std::sync::RwLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value as Json;

use super::gateway::alloc_phoenix_string;
use super::locate::{follow_tail_branches, functions_referencing};
use crate::api::settings_model;
use crate::api::state::channel_guild_id;
use crate::plugin_api::context_menu::grow_size;
use crate::plugins::natives;
use crate::utils::arguments::{Refusal, forwards};
use crate::utils::flow::{self, Holder, Returns, Value};
use crate::utils::hook::Hook;
use crate::utils::image::{Callees, Image, Survivors, choose};
use crate::utils::ops::{self, Op, Operand, Target};

static SUGGEST_TRAMP: AtomicUsize = AtomicUsize::new(0);
static MATCH_TRAMP: AtomicUsize = AtomicUsize::new(0);
static BUILD_TRAMP: AtomicUsize = AtomicUsize::new(0);
static PUSH_TRAMP: AtomicUsize = AtomicUsize::new(0);
static COPY_TRAMPS: [AtomicUsize; 4] = [const { AtomicUsize::new(0) }; 4];
static LABEL_TRAMP: AtomicUsize = AtomicUsize::new(0);
static PLAIN_TRAMP: AtomicUsize = AtomicUsize::new(0);
static NOTICE_TRAMP: AtomicUsize = AtomicUsize::new(0);
static GROW_ONE: AtomicUsize = AtomicUsize::new(0);
static HERE_TEXT: AtomicUsize = AtomicUsize::new(0);
static ORDER: RwLock<Vec<u64>> = RwLock::new(Vec::new());

thread_local! {
    static NODES: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

const MENTION: &str = "@someone";
const DESCRIPTION: &str = "Mention someone randomly";

const ROW: usize = 0x130;
const ROW_USER_TAG: usize = 0;
const ROW_USER: usize = 8;
const ROW_LABEL: usize = 0x10;
const ROW_TEXT: usize = 0x28;
const ROW_DESCRIPTION: usize = 0x40;
const ROW_NONE: [usize; 8] = [0x58, 0x70, 0x88, 0xa0, 0xb8, 0xd0, 0xe8, 0x108];
const ROW_FLAGS: usize = 0x128;
const ROW_KIND: usize = 0x12a;
const USER: u8 = 0;
const ROLE: u8 = 1;
const HERE: u8 = 3;

const OPTION_DESCRIPTIONS: usize = 0x10;
const OPTION_EVERYONE: usize = 0x28;
const OPTION_HERE: usize = 0x29;
const OPTION_SCOPE: usize = 0x2b;
const USERS_ONLY: u8 = 2;

const NODE: usize = 0x58;
const TEXT_TAG: usize = 0;
const EVERYONE_TAG: u8 = 0x1c;
const HERE_TAG: u8 = 0x1d;
const LAST_TAG: u8 = 0x25;
const NO_MATCH: u8 = 0xff;
const SOMEONE: u64 = u64::from_ne_bytes(*b"@someone");

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Suggestions {
    pub rows: usize,
    pub grow_one: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Markup {
    pub matcher: usize,
    pub builder: usize,
    pub push_text: usize,
    pub here_text: usize,
    pub copies: Vec<usize>,
    pub label: usize,
    pub plain_text: usize,
    pub notice_text: usize,
}

#[repr(C)]
struct Rows {
    capacity: usize,
    rows: *mut [u8; ROW],
    len: usize,
}

#[repr(C)]
struct Parsed {
    tag: u8,
    value: MaybeUninit<u64>,
    rest: MaybeUninit<[u64; 9]>,
    len: MaybeUninit<usize>,
}

#[repr(C)]
struct PhoenixString([usize; 3]);

type Suggest = extern "C-unwind" fn(usize, u64, *const u8, usize, usize, *const u8) -> Rows;
type Match = extern "C-unwind" fn(*const u8, usize) -> Parsed;
type Build = extern "C-unwind" fn(usize, *const u8, usize, usize, usize, usize);
type Push = extern "C-unwind" fn(usize, *const u8, usize, usize);
type Copy = extern "C-unwind" fn(*mut u8, *const u8);
type Label = extern "C-unwind" fn(usize, usize, usize, *const u8) -> PhoenixString;
type Plain = extern "C-unwind" fn(*const u8, usize, usize);
type Notice = extern "C-unwind" fn(*const u8, usize, usize, usize, usize, usize);

fn named(image: &Image, (start, end): (usize, usize), text: &[u8]) -> Vec<(usize, usize)> {
    let mut found = flow::addresses(image, start, end);
    found.retain(|&(_, at)| image.read(at, text.len()) == Some(text));
    found
}

pub fn locate_suggestions(image: &Image) -> Result<Suggestions, String> {
    choose(
        functions_referencing(image, b"everyone")
            .into_iter()
            .filter_map(|f| image.function_bounds(f))
            .filter(|&bounds| !named(image, bounds, b"here").is_empty()),
        Survivors::One,
        |bounds| {
            check_rows(image, bounds)?;
            let mut grows: Vec<usize> = image
                .branches(bounds.0, bounds.1, Callees::DIRECT_AND_SLOT_CALLS)
                .into_iter()
                .map(|(_, target)| target)
                .filter(|&target| grow_size(image, follow_tail_branches(image, target)) == Some(ROW as u64))
                .collect();
            grows.sort_unstable();
            grows.dedup();
            let [grow_one] = grows[..] else {
                return Err(format!("row grow_one not unique ({} matches)", grows.len()));
            };
            Ok(Suggestions {
                rows: bounds.0,
                grow_one,
            })
        },
    )
    .named("mention suggestions")
}

fn check_rows(image: &Image, (start, end): (usize, usize)) -> Result<(), String> {
    let mut stores: BTreeMap<i64, (u8, Value)> = BTreeMap::new();
    let mut options = Vec::new();
    let mut beyond = None;
    let row = flow::walk_outlined(image, Returns::ThroughOutput, start, end, |insn, state| {
        if let Some(mem) = insn.mem
            && let Value::Loaded {
                from: Holder::Argument(5),
                offset,
                ..
            } = state.load(mem, 0, 1)
        {
            options.push(offset as usize);
        }
        if let Some(mem) = insn.mem
            && let Value::Argument(n @ 6..) = state.load(mem, 0, 8)
        {
            beyond = Some(n);
        }
        match insn.op {
            Op::Store { src, pair, mem, size } => {
                if let Value::Stack(at) = state.address(mem, 0) {
                    stores.insert(at, (size, state.operand(src)));
                    if let Some(pair) = pair {
                        stores.insert(at + i64::from(size), (size, state.value(pair)));
                    }
                }
            }
            Op::Call(_) if state.argument(2) == Value::Constant(ROW as u64) => {
                if let Value::Stack(row) = state.argument(1) {
                    return ControlFlow::Break(row);
                }
            }
            _ => {}
        }
        ControlFlow::Continue(())
    })
    .ok_or_else(|| format!("no {ROW:#x} byte row is copied"))?;
    if let Some(n) = beyond {
        return Err(format!("argument {n} is read past the options"));
    }
    let at = |offset: usize| stores.get(&(row + offset as i64)).copied();
    if let Some(offset) = ROW_NONE
        .into_iter()
        .find(|&offset| at(offset) != Some((8, Value::Constant(u64::MAX))))
    {
        return Err(format!("row field {offset:#x} is not None"));
    }
    if let Some(offset) = [ROW_LABEL, ROW_TEXT]
        .into_iter()
        .find(|&offset| at(offset).is_none() || at(offset + 0x10).is_none())
    {
        return Err(format!("row text {offset:#x} is not stored"));
    }
    let flags = match (at(ROW_FLAGS), at(ROW_FLAGS + 1)) {
        (Some((2, flags)), _) => flags == Value::Constant(0x200),
        (Some((1, low)), Some((1, high))) => low == Value::Constant(0) && high == Value::Constant(2),
        _ => false,
    };
    if !flags || !matches!(at(ROW_KIND), Some((1, _))) {
        return Err("row flags and kind are not stored".into());
    }
    let here = stores.iter().any(|(&at, &(_, text))| {
        matches!(text, Value::Address(text) if image.read(text, 4) == Some(b"here"))
            && stores.get(&(at + 0x10)) == Some(&(1, Value::Constant(u64::from(HERE))))
    });
    if !here {
        return Err(format!("here is not kind {HERE}"));
    }
    match [OPTION_DESCRIPTIONS, OPTION_EVERYONE, OPTION_HERE, OPTION_SCOPE]
        .into_iter()
        .find(|offset| !options.contains(offset))
    {
        Some(offset) => Err(format!("option {offset:#x} is not read")),
        None => Ok(()),
    }
}

fn locate_user_rows(image: &Image, suggestions: &Suggestions) -> Result<usize, String> {
    let mut reached = BTreeSet::from([suggestions.rows]);
    for _ in 0..3 {
        let next: Vec<usize> = reached
            .iter()
            .flat_map(|&f| image.callees(f, Callees::DIRECT_AND_SLOT_CALLS))
            .collect();
        reached.extend(next);
    }
    choose(
        functions_referencing(image, b"\x02<@\xc0\x01>\0")
            .into_iter()
            .filter(|f| reached.contains(f)),
        Survivors::One,
        |f| {
            let (start, end) = image.function_bounds(f).ok_or("no function bounds")?;
            let mut stores: BTreeMap<i64, (u8, Value)> = BTreeMap::new();
            flow::walk_outlined(image, Returns::ThroughOutput, start, end, |insn, state| {
                match insn.op {
                    Op::Store { src, pair, mem, size } => {
                        if let Value::Stack(at) = state.address(mem, 0) {
                            stores.insert(at, (size, state.operand(src)));
                            if let Some(pair) = pair {
                                stores.insert(at + i64::from(size), (size, state.value(pair)));
                            }
                        }
                    }
                    Op::Call(_) if state.argument(2) == Value::Constant(ROW as u64) => {
                        if let Value::Stack(row) = state.argument(1) {
                            return ControlFlow::Break(row);
                        }
                    }
                    _ => {}
                }
                ControlFlow::Continue(())
            })
            .and_then(|row| {
                let at = |offset: usize| stores.get(&(row + offset as i64)).copied();
                (at(ROW_USER_TAG) == Some((8, Value::Constant(1)))
                    && matches!(at(ROW_USER), Some((8, Value::Argument(_))))
                    && at(ROW_KIND) == Some((1, Value::Constant(u64::from(USER)))))
                .then_some(f)
            })
            .ok_or_else(|| format!("{f:#x} does not keep the user id at {ROW_USER:#x}"))
        },
    )
    .named("user mention row")
}

pub fn locate_markup(image: &Image) -> Result<Markup, String> {
    let here = functions_referencing(image, b"@here");
    let mut both = functions_referencing(image, b"@everyone");
    both.retain(|f| here.contains(f));
    let matcher = choose(both.iter().copied(), Survivors::One, |f| {
        let (start, end) = image.function_bounds(f).ok_or("no function bounds")?;
        let mut stores = Vec::new();
        flow::walk_outlined::<()>(image, Returns::ThroughOutput, start, end, |insn, state| {
            if let Op::Store { src, mem, size, .. } = insn.op {
                let offset = match state.address(mem, 0) {
                    Value::Output => 0,
                    Value::Offset {
                        from: Holder::Output,
                        offset,
                    } => offset as usize,
                    _ => return ControlFlow::Continue(()),
                };
                if let Value::Constant(value) = state.operand(src) {
                    stores.push((offset, size, value));
                }
            }
            ControlFlow::Continue(())
        });
        let mentions = [
            (0, 1, u64::from(EVERYONE_TAG)),
            (NODE, 8, 9),
            (0, 1, u64::from(HERE_TAG)),
            (NODE, 8, 5),
        ];
        if !stores.starts_with(&mentions) || !stores.contains(&(0, 1, u64::from(NO_MATCH))) {
            return Err("the result is not built as expected".to_string());
        }
        Ok(f)
    })
    .named("mention matcher")?;
    let (builder, push_text, here_text) = choose(
        both.into_iter().filter_map(|f| image.function_bounds(f)),
        Survivors::One,
        |bounds| {
            let [(here_site, here_text)] = named(image, bounds, b"@here")[..] else {
                return Err("@here not unique".to_string());
            };
            let [(everyone_site, _)] = named(image, bounds, b"@everyone")[..] else {
                return Err("@everyone not unique".to_string());
            };
            flow::walk(image, bounds.0, bounds.1, |insn, state| match insn.op {
                Op::Multiply { src, by, .. }
                    if state.operand(src) == Value::Argument(2)
                        && state.operand(by) == Value::Constant(NODE as u64) =>
                {
                    ControlFlow::Break(())
                }
                _ => ControlFlow::Continue(()),
            })
            .ok_or_else(|| format!("nodes are not {NODE:#x} bytes"))?;
            let code = ops::code(image, bounds.0, bounds.1);
            let calls = image.branches(bounds.0, bounds.1, Callees::DIRECT_AND_SLOT_CALLS);
            let next_call = |mut from: usize| {
                for _ in 0..3 {
                    let insn = code
                        .iter()
                        .find(|insn| insn.at >= from && matches!(insn.op, Op::Call(_) | Op::Jump(_)))?;
                    let Op::Jump(Target::Direct(to)) = insn.op else {
                        return calls
                            .iter()
                            .find(|&&(site, _)| site == insn.at)
                            .map(|&(_, target)| target);
                    };
                    from = to;
                }
                None
            };
            let push = next_call(here_site).ok_or("no call takes @here")?;
            let everyone = next_call(everyone_site).ok_or("no call takes @everyone")?;
            if everyone != push && !image.callees(everyone, Callees::DIRECT_AND_SLOT_CALLS).contains(&push) {
                return Err("@everyone and @here do not reach the same function".into());
            }
            Ok((bounds.0, push, here_text))
        },
    )
    .named("message markup builder")?;
    let drafts = image.functions_in_file(b"src/ops/drafts.rs");
    let label = image
        .choose_in_file(&[b"src/ops/drafts.rs"], 14, Survivors::One, |(start, end)| {
            if image
                .callees(start, Callees::DIRECT_AND_SLOT_CALLS)
                .iter()
                .any(|callee| *callee != start && drafts.iter().any(|(f, _)| f == callee))
            {
                return Err("only wraps the label".into());
            }
            flow::walk_outlined(image, Returns::ThroughOutput, start, end, |insn, state| {
                match state.test(insn) {
                    Some(test)
                        if matches!(
                            test.lhs,
                            Value::Loaded {
                                from: Holder::Argument(3),
                                offset: 0,
                                size: 1,
                            }
                        ) =>
                    {
                        ControlFlow::Break(start)
                    }
                    _ => ControlFlow::Continue(()),
                }
            })
            .ok_or_else(|| "no node tag is compared".to_string())
        })
        .named("message box mention label")?;
    let from_ast: Vec<usize> = image
        .functions_at_column(b"markup/src/ast.rs", 35)
        .into_iter()
        .flat_map(|(f, _)| image.callees(f, Callees::DIRECT_AND_SLOT_CALLS))
        .collect();
    let callees = |functions: &BTreeSet<usize>| -> BTreeSet<usize> {
        functions
            .iter()
            .flat_map(|&f| image.callees(f, Callees::DIRECT_AND_SLOT_CALLS))
            .collect()
    };
    let previews = image.functions_at_column(b"markup/src/intl.rs", 52);
    let around_builder = image
        .callers(builder)
        .into_iter()
        .filter_map(|site| image.function_start(site));
    let mut copies = callees(&functions_referencing(image, b"[Original Message Deleted]"));
    copies.retain(|&f| is_copy(image, f));
    for (what, mut found) in [
        ("parser", from_ast.iter().copied().collect()),
        ("preview", callees(&previews.into_iter().map(|(f, _)| f).collect())),
        ("builder", callees(&callees(&around_builder.collect()))),
    ] {
        found.retain(|f| copies.contains(f) || is_copy(image, *f));
        if found.is_empty() {
            return Err(format!("the {what} calls no message node copy"));
        }
        copies.extend(found);
    }
    if copies.len() > COPY_TRAMPS.len() {
        return Err(format!("{} message node copies", copies.len()));
    }
    let plain_text = choose(from_ast, Survivors::Agree, |f| check_text(image, f)).named("plain message text")?;
    let notice_text = choose(
        functions_referencing(image, b"SYSTEM_MESSAGE_PINNED_MESSAGE_NO_CTA")
            .into_iter()
            .flat_map(|f| image.callees(f, Callees::DIRECT_AND_SLOT_CALLS))
            .flat_map(|f| image.callees(f, Callees::DIRECT_AND_SLOT_CALLS))
            .filter(|&f| f != plain_text),
        Survivors::Agree,
        |f| check_text(image, f),
    )
    .named("notification message text")?;
    Ok(Markup {
        matcher,
        builder,
        push_text,
        here_text,
        copies: copies.into_iter().collect(),
        label,
        plain_text,
        notice_text,
    })
}

fn is_copy(image: &Image, f: usize) -> bool {
    let Some((start, end)) = image.function_bounds(f) else {
        return false;
    };
    if start != f {
        return false;
    }
    let (mut read, mut tags) = (false, BTreeSet::new());
    flow::walk::<()>(image, start, end, |insn, state| {
        match insn.op {
            Op::Load { mem, size: 1, .. } => {
                read |= state.address(mem, 0) == Value::Argument(1);
            }
            Op::Immediate { value, .. } => {
                tags.insert(value as i64);
            }
            Op::Store {
                src: Operand::Imm(tag),
                size: 1,
                ..
            } => {
                tags.insert(tag);
            }
            _ => {}
        }
        ControlFlow::Continue(())
    });
    read && (1..=LAST_TAG).all(|tag| tags.contains(&tag.into()))
}

fn check_text(image: &Image, f: usize) -> Result<usize, String> {
    let (start, end) = image.function_bounds(f).ok_or("no function bounds")?;
    if start != f || !image.callees(f, Callees::DIRECT_AND_SLOT_CALLS).contains(&f) {
        return Err("does not call itself".into());
    }
    let mut sized = false;
    let mut here = image
        .read(start, end - start)
        .is_some_and(|code| code.windows(4).any(|text| text == b"@her"));
    flow::walk::<()>(image, start, end, |insn, state| {
        match insn.op {
            Op::Multiply { src, by, .. } => {
                sized |= state.operand(src) == Value::Argument(1) && state.operand(by) == Value::Constant(NODE as u64);
            }
            Op::Store { src, size: 4, .. } => {
                here |= state.operand(src) == Value::Constant(u64::from(u32::from_le_bytes(*b"@her")));
            }
            _ => {}
        }
        ControlFlow::Continue(())
    });
    if !sized || !here {
        return Err(format!("nodes of {NODE:#x} bytes {sized}, writes @here {here}"));
    }
    Ok(f)
}

fn enabled() -> bool {
    settings_model::get_or("plugins.AtSomeone.enabled", false)
}

fn put_first(rows: &mut [[u8; ROW]], order: &[u64]) {
    rows.sort_by_key(|row| {
        let word = |at: usize| u64::from_le_bytes(std::array::from_fn(|i| row[at + i]));
        let user = (row[ROW_KIND] == USER && word(ROW_USER_TAG) == 1).then(|| word(ROW_USER));
        user.and_then(|user| order.iter().position(|&id| id == user))
            .unwrap_or(order.len())
    });
}

fn set_mention_order(args: &Json) -> Result<Json, String> {
    let ids = args[0]
        .as_array()
        .ok_or("setMentionOrder expects an array of user ids")?;
    *ORDER.write().unwrap_or_else(|err| err.into_inner()) =
        ids.iter().filter_map(|id| id.as_str()?.parse().ok()).collect();
    Ok(Json::Bool(true))
}

extern "C-unwind" fn suggest_detour(
    store: usize,
    channel: u64,
    query: *const u8,
    query_len: usize,
    limit: usize,
    options: *const u8,
) -> Rows {
    // SAFETY: set before the entry is patched.
    let original: Suggest = unsafe { std::mem::transmute(SUGGEST_TRAMP.load(Ordering::Acquire)) };
    let mut rows = original(store, channel, query, query_len, limit, options);
    let order = ORDER.read().unwrap_or_else(|err| err.into_inner());
    if !order.is_empty() && rows.len > 1 {
        put_first(unsafe { std::slice::from_raw_parts_mut(rows.rows, rows.len) }, &order);
    }
    drop(order);
    if !enabled() || channel_guild_id(channel).is_none() {
        return rows;
    }
    // SAFETY: the query is the text Phoenix just searched for, and the option bytes are ones its function reads.
    let (query, everyone, scope) = unsafe {
        (
            std::slice::from_raw_parts(query, query_len),
            *options.add(OPTION_EVERYONE),
            *options.add(OPTION_SCOPE),
        )
    };
    let mut name = MENTION[1..].bytes();
    if everyone == 0 || scope == USERS_ONLY || !query.iter().all(|q| name.any(|n| n == *q)) {
        return rows;
    }
    // SAFETY: the rows were just handed to us, the row is laid out as the ones checked at startup, and its texts
    // come from Phoenix's allocator like the ones it frees with the rows.
    unsafe { insert_row(&mut rows, *options.add(OPTION_DESCRIPTIONS).cast::<usize>() != 0) };
    rows
}

// SAFETY: `rows` must be a Vec the suggestions function returned.
unsafe fn insert_row(rows: &mut Rows, described: bool) {
    let (Some(label), Some(text)) = (alloc_phoenix_string(MENTION), alloc_phoenix_string(MENTION)) else {
        return;
    };
    let description = described
        .then(|| alloc_phoenix_string(DESCRIPTION))
        .flatten()
        .unwrap_or([usize::MAX, 0, 0]);
    let mut row = [0u8; ROW];
    for offset in ROW_NONE {
        row[offset..offset + 8].fill(0xff);
    }
    for (offset, string) in [(ROW_LABEL, label), (ROW_TEXT, text), (ROW_DESCRIPTION, description)] {
        row.as_mut_ptr()
            .add(offset)
            .cast::<[usize; 3]>()
            .write_unaligned(string);
    }
    row[ROW_FLAGS..ROW_FLAGS + 2].copy_from_slice(&0x200u16.to_le_bytes());
    row[ROW_KIND] = HERE;
    if rows.len == rows.capacity {
        let grow_one: extern "C-unwind" fn(&mut Rows) = std::mem::transmute(GROW_ONE.load(Ordering::Acquire));
        grow_one(rows);
    }
    let at = (0..rows.len)
        .find(|&i| (*rows.rows.add(i))[ROW_KIND] == ROLE)
        .unwrap_or(rows.len);
    let slot = rows.rows.add(at);
    slot.copy_to(slot.add(1), rows.len - at);
    slot.write(row);
    rows.len += 1;
}

extern "C-unwind" fn match_detour(text: *const u8, len: usize) -> Parsed {
    // SAFETY: set before the entry is patched.
    let original: Match = unsafe { std::mem::transmute(MATCH_TRAMP.load(Ordering::Acquire)) };
    let mut parsed = original(text, len);
    if parsed.tag == HERE_TAG {
        parsed.value.write(0);
    } else if parsed.tag == NO_MATCH
        // SAFETY: the arguments are the text the function just matched.
        && unsafe { std::slice::from_raw_parts(text, len) }.starts_with(MENTION.as_bytes())
        && enabled()
    {
        parsed.tag = HERE_TAG;
        parsed.value.write(SOMEONE);
        parsed.len.write(MENTION.len());
    }
    parsed
}

extern "C-unwind" fn build_detour(
    context: usize,
    nodes: *const u8,
    count: usize,
    style: usize,
    out: usize,
    flag: usize,
) {
    struct Restore((usize, usize));
    impl Drop for Restore {
        fn drop(&mut self) {
            NODES.set(self.0);
        }
    }
    let _restore = Restore(NODES.replace((nodes as usize, count)));
    // SAFETY: set before the entry is patched.
    let original: Build = unsafe { std::mem::transmute(BUILD_TRAMP.load(Ordering::Acquire)) };
    original(context, nodes, count, style, out, flag)
}

extern "C-unwind" fn push_detour(out: usize, text: *const u8, len: usize, style: usize) {
    // SAFETY: set before the entry is patched.
    let original: Push = unsafe { std::mem::transmute(PUSH_TRAMP.load(Ordering::Acquire)) };
    if text as usize == HERE_TEXT.load(Ordering::Acquire) {
        let (nodes, count) = NODES.get();
        for i in 0..count {
            let node = (nodes + i * NODE) as *const u8;
            // SAFETY: the builder running on this thread is still reading these nodes, and the matcher detour
            // writes the value of every node with this tag.
            unsafe {
                if *node != HERE_TAG {
                    continue;
                }
                NODES.set((nodes + (i + 1) * NODE, count - i - 1));
                if is_someone(node) {
                    return original(out, MENTION.as_ptr(), MENTION.len(), style);
                }
            }
            break;
        }
    }
    original(out, text, len, style)
}

// SAFETY: `node` must point to a node the matcher detour has seen.
unsafe fn is_someone(node: *const u8) -> bool {
    *node == HERE_TAG && node.add(8).cast::<u64>().read_unaligned() == SOMEONE
}

extern "C-unwind" fn copy_detour<const N: usize>(out: *mut u8, node: *const u8) {
    // SAFETY: set before the entry is patched.
    let original: Copy = unsafe { std::mem::transmute(COPY_TRAMPS[N].load(Ordering::Acquire)) };
    original(out, node);
    // SAFETY: the node was just copied to `out`, which has room for a whole node.
    unsafe {
        if *node == HERE_TAG {
            out.add(8)
                .cast::<MaybeUninit<u64>>()
                .write(node.add(8).cast::<MaybeUninit<u64>>().read());
        }
    }
}

extern "C-unwind" fn label_detour(state: usize, names: usize, vtable: usize, node: *const u8) -> PhoenixString {
    // SAFETY: the node is the one the box draws, and its label is freed by Phoenix.
    if unsafe { is_someone(node) }
        && let Some(label) = unsafe { alloc_phoenix_string(MENTION) }
    {
        return PhoenixString(label);
    }
    // SAFETY: set before the entry is patched.
    let original: Label = unsafe { std::mem::transmute(LABEL_TRAMP.load(Ordering::Acquire)) };
    original(state, names, vtable, node)
}

fn with_someone_as_text(nodes: *const u8, count: usize, convert: impl Fn(*const u8, usize)) {
    let mut from = 0;
    for i in 0..count {
        // SAFETY: the caller passes `count` nodes.
        if !unsafe { is_someone(nodes.add(i * NODE)) } {
            continue;
        }
        convert(nodes.wrapping_add(from * NODE), i - from);
        let mut text = [0usize; NODE / 8];
        text[0] = TEXT_TAG;
        text[1..4].copy_from_slice(&[MENTION.len(), MENTION.as_ptr() as usize, MENTION.len()]);
        convert(text.as_ptr().cast(), 1);
        from = i + 1;
    }
    convert(nodes.wrapping_add(from * NODE), count - from);
}

extern "C-unwind" fn plain_detour(nodes: *const u8, count: usize, out: usize) {
    // SAFETY: set before the entry is patched.
    let original: Plain = unsafe { std::mem::transmute(PLAIN_TRAMP.load(Ordering::Acquire)) };
    with_someone_as_text(nodes, count, |nodes, count| original(nodes, count, out));
}

extern "C-unwind" fn notice_detour(nodes: *const u8, count: usize, names: usize, a: usize, b: usize, out: usize) {
    // SAFETY: set before the entry is patched.
    let original: Notice = unsafe { std::mem::transmute(NOTICE_TRAMP.load(Ordering::Acquire)) };
    with_someone_as_text(nodes, count, |nodes, count| original(nodes, count, names, a, b, out));
}

// The check cannot follow the name table the Linux build indexes on its stack, `check_rows` covers its arguments.
fn suggestions_hookable(image: &Image, found: &Suggestions) -> Result<(), String> {
    match forwards(image, found.rows, 7) {
        Ok(()) | Err(Refusal::IndexedStackRead(_)) => Ok(()),
        Err(refusal) => Err(refusal.describe("mention suggestions")),
    }
}

fn install_suggestions(image: &Image) -> Result<String, String> {
    let found = locate_suggestions(image)?;
    suggestions_hookable(image, &found)?;
    GROW_ONE.store(found.grow_one, Ordering::Release);
    // SAFETY: the target starts the function found above, which returns its Vec through the hidden result pointer
    // as the detour does.
    unsafe { Hook::install(found.rows, suggest_detour as *const () as usize, &SUGGEST_TRAMP) }
        .map_err(|e| format!("mention suggestions hook failed: {e}"))?;
    let order = match locate_user_rows(image, &found) {
        Ok(_) => {
            natives::register("setMentionOrder", set_mention_order);
            String::new()
        }
        Err(err) => format!(", no mention order: {err}"),
    };
    Ok(format!(
        "AtSomeone: hooked the mention suggestions at {:#x}{order}",
        found.rows - image.base
    ))
}

fn hookable(image: &Image, found: &Markup) -> Result<(), String> {
    found
        .copies
        .iter()
        .try_for_each(|&copy| forwards(image, copy, 2))
        .and(forwards(image, found.matcher, 3))
        .and(forwards(image, found.builder, 6))
        .and(forwards(image, found.push_text, 4))
        .and(forwards(image, found.label, 5))
        .and(forwards(image, found.plain_text, 3))
        .and(forwards(image, found.notice_text, 6))
        .map_err(|refusal| refusal.describe("mention markup"))
}

fn install_markup(image: &Image) -> Result<String, String> {
    let found = locate_markup(image)?;
    hookable(image, &found)?;
    HERE_TEXT.store(found.here_text, Ordering::Release);
    let copies = [
        copy_detour::<0> as *const () as usize,
        copy_detour::<1> as *const () as usize,
        copy_detour::<2> as *const () as usize,
        copy_detour::<3> as *const () as usize,
    ];
    let mut hooks = vec![
        (found.push_text, push_detour as *const () as usize, &PUSH_TRAMP),
        (found.builder, build_detour as *const () as usize, &BUILD_TRAMP),
        (found.label, label_detour as *const () as usize, &LABEL_TRAMP),
        (found.plain_text, plain_detour as *const () as usize, &PLAIN_TRAMP),
        (found.notice_text, notice_detour as *const () as usize, &NOTICE_TRAMP),
    ];
    for ((&copy, detour), tramp) in found.copies.iter().zip(copies).zip(&COPY_TRAMPS) {
        hooks.push((copy, detour, tramp));
    }
    hooks.push((found.matcher, match_detour as *const () as usize, &MATCH_TRAMP));
    // SAFETY: the targets start the functions found above and take the arguments of their detours. The matcher
    // and the label return their result through the hidden result pointer, the others return nothing.
    unsafe { Hook::install_all(&hooks) }.map_err(|(index, e)| format!("mention markup hook {index} failed: {e}"))?;
    Ok(format!(
        "AtSomeone: hooked the mention matcher at {:#x} and the message markup at {:#x}",
        found.matcher - image.base,
        found.builder - image.base
    ))
}

pub fn install(image: &Image) -> Vec<String> {
    [install_suggestions(image), install_markup(image)]
        .into_iter()
        .map(|status| status.unwrap_or_else(|e| format!("AtSomeone: {e}")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(tag: u64, id: u64, kind: u8) -> [u8; ROW] {
        let mut row = [0; ROW];
        row[ROW_USER_TAG..ROW_USER_TAG + 8].copy_from_slice(&tag.to_le_bytes());
        row[ROW_USER..ROW_USER + 8].copy_from_slice(&id.to_le_bytes());
        row[ROW_KIND] = kind;
        row
    }

    #[test]
    fn chosen_users_come_first_and_the_other_rows_keep_their_order() {
        let before = [
            row(1, 10, USER),
            row(1, 11, USER),
            row(1, 12, USER),
            row(0, 12, HERE),
            row(0, 11, ROLE),
        ];
        let mut rows = before;
        put_first(&mut rows, &[12, 99, 11]);
        assert!(rows == [before[2], before[1], before[0], before[3], before[4]]);
        let mut rows = before;
        put_first(&mut rows, &[99]);
        assert!(rows == before);
    }

    #[test]
    fn the_mention_order_skips_what_is_no_id_and_an_empty_list_clears_it() {
        let order = || ORDER.read().unwrap().clone();
        set_mention_order(&serde_json::json!([["848339671629299742", "nobody", 1, "1"]])).unwrap();
        assert_eq!(order(), [848339671629299742, 1]);
        assert!(set_mention_order(&serde_json::json!(["1"])).is_err());
        assert_eq!(order(), [848339671629299742, 1]);
        set_mention_order(&serde_json::json!([[]])).unwrap();
        assert!(order().is_empty());
    }

    #[test]
    fn finds_where_a_user_row_keeps_its_id() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let found = locate_suggestions(&image).and_then(|found| locate_user_rows(&image, &found));
            if variable == "EQUICORD_TEST_PE" {
                assert!(found.is_ok(), "{variable}: {found:?}");
            } else if let Err(err) = found {
                println!("{variable}: {err}");
            }
        }
    }

    #[test]
    fn locates_the_mention_suggestions_and_markup() {
        use crate::utils::pins::{Address, Pins};
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let at = |address: usize| Address(address - image.base);
            let rows = locate_suggestions(&image)
                .and_then(|found| suggestions_hookable(&image, &found).map(|()| found))
                .inspect_err(|e| println!("{variable}: {e}"))
                .ok();
            let markup = locate_markup(&image)
                .and_then(|found| hookable(&image, &found).map(|()| found))
                .inspect_err(|e| println!("{variable}: {e}"))
                .ok();
            let mut pins = Pins::open(&image, "at_someone");
            pins.pin("suggestions", rows.map(|found| at(found.rows)));
            pins.pin("grow_one", rows.map(|found| at(found.grow_one)));
            pins.pin("matcher", markup.as_ref().map(|found| at(found.matcher)));
            pins.pin("builder", markup.as_ref().map(|found| at(found.builder)));
            pins.pin("push_text", markup.as_ref().map(|found| at(found.push_text)));
            pins.pin("here_text", markup.as_ref().map(|found| at(found.here_text)));
            for (i, name) in ["copy_0", "copy_1", "copy_2", "copy_3"].into_iter().enumerate() {
                let copy = markup.as_ref().and_then(|found| found.copies.get(i));
                pins.pin(name, copy.map(|&copy| at(copy)));
            }
            pins.pin("label", markup.as_ref().map(|found| at(found.label)));
            pins.pin("plain_text", markup.as_ref().map(|found| at(found.plain_text)));
            pins.pin("notice_text", markup.as_ref().map(|found| at(found.notice_text)));
        }
    }
}
