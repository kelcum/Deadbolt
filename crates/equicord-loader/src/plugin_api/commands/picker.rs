// Live native injection of `equicord.commands` slash commands into Phoenix's
// built-in command collector (`collect_built_in_commands`). Uses string, pointer, and
// call-graph anchors (no hex byte signatures) to locate the static `BUILT_IN_COMMANDS`
// table and `collect_built_in_commands`.

use crate::utils::intern::Interner;
use std::collections::{BTreeSet, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use iced_x86::{Decoder, DecoderOptions, Instruction, MemorySize, Mnemonic, Register};

use crate::components::gpui::call_target;
use crate::log;
use crate::plugin_api::commands;
use crate::utils::arguments;
use crate::utils::arm64::{self, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::{Callees, Image};

const BUILT_IN_STRIDE: usize = 0x58;
const COMMAND_SIZES: [usize; 2] = [0x238, 0xa0];
const FIRST_EQUICORD_ID: u8 = 32;
const MAX_EQUICORD_COMMANDS: usize = 220;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Targets {
    pub table_start: usize,
    pub table_end: usize,
    pub collect_fn: usize,
}

static COLLECT_TRAMP: AtomicUsize = AtomicUsize::new(0);
static REWRITE_TRAMP: AtomicUsize = AtomicUsize::new(0);
static TRY_ALLOC_FN: AtomicUsize = AtomicUsize::new(0);
static TABLE_START: AtomicUsize = AtomicUsize::new(0);
static TABLE_END: AtomicUsize = AtomicUsize::new(0);

#[repr(C)]
#[derive(Clone, Copy)]
struct BuiltInOption {
    _reserved: [usize; 4],
    name_ptr: *const u8,
    name_len: usize,
    desc_key_ptr: *const u8,
    desc_key_len: usize,
    desc_ptr: *const u8,
    desc_len: usize,
    // Low byte: required (0 = optional), byte +4: ApplicationCommandOptionType (3 = STRING).
    flags: u64,
}

// SAFETY: pointers inside BuiltInOption only reference &'static str data.
unsafe impl Send for BuiltInOption {}
unsafe impl Sync for BuiltInOption {}

#[repr(C)]
#[derive(Clone, Copy)]
struct BuiltInCommand {
    gate_lo: usize,
    gate_hi: usize,
    name_ptr: *const u8,
    name_len: usize,
    desc_key_ptr: *const u8,
    desc_key_len: usize,
    desc_ptr: *const u8,
    desc_len: usize,
    options_ptr: *const BuiltInOption,
    options_len: usize,
    // Low byte (+0x50): dm_enabled (1 = DMs & guilds); next byte (+0x51): built_in_id (u8).
    flags: u64,
}

// SAFETY: pointers inside BuiltInCommand only reference &'static str / &'static [BuiltInOption].
unsafe impl Send for BuiltInCommand {}
unsafe impl Sync for BuiltInCommand {}

const _: () = {
    assert!(size_of::<BuiltInOption>() == BUILT_IN_STRIDE);
    assert!(size_of::<BuiltInCommand>() == BUILT_IN_STRIDE);
};

#[repr(C)]
struct BuiltInIterHead {
    ptr: *const BuiltInCommand,
    end: *const BuiltInCommand,
}

struct CachedTable {
    version: u64,
    commands: Arc<Vec<BuiltInCommand>>,
}

static CACHED: Mutex<Option<CachedTable>> = Mutex::new(None);

const MOST_COMMAND_TEXTS: usize = 2048;
const MOST_COMMAND_TEXT_BYTES: usize = 256 << 10;
const MOST_OPTION_SETS: usize = 256;
/// Names and descriptions Phoenix reads from the command table for as long as it runs.
static COMMAND_TEXTS: Interner = Interner::new("command names", MOST_COMMAND_TEXTS, MOST_COMMAND_TEXT_BYTES);

// Every option is offered as STRING: other kinds carry ranges and choice sets Phoenix reads from its own tables.
/// The options Phoenix shows for `entry`, or `None` when they do not all fit, so a command never loses one.
fn options_of(entry: &commands::CommandEntry) -> Option<&'static [BuiltInOption]> {
    static SETS_FULL_LOGGED: AtomicBool = AtomicBool::new(false);
    static OPTIONS: Mutex<Option<std::collections::HashMap<String, &'static [BuiltInOption]>>> = Mutex::new(None);
    let mut shown: Vec<(&str, String, bool)> = match entry.options.first() {
        Some(first) if first.kind == commands::SUB_COMMAND => {
            let names: Vec<&str> = entry.options.iter().map(|option| option.name.as_str()).collect();
            vec![("subcommand", names.join(", "), true)]
        }
        Some(_) => entry
            .options
            .iter()
            .map(|option| (option.name.as_str(), option.description.clone(), option.required))
            .collect(),
        None if entry.usage.trim() != format!("/{}", entry.name) => {
            vec![("args", entry.usage.trim().to_owned(), false)]
        }
        None => Vec::new(),
    };
    shown.retain(|(name, _, _)| is_valid_command_name(name));
    let key = format!("{shown:?}");
    let mut guard = OPTIONS.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(std::collections::HashMap::new);
    if let Some(&slice) = map.get(&key) {
        return Some(slice);
    }
    if map.len() >= MOST_OPTION_SETS {
        if !SETS_FULL_LOGGED.swap(true, Ordering::Relaxed) {
            log(&format!(
                "commands: all {MOST_OPTION_SETS} option sets are taken, commands with new options are left out"
            ));
        }
        return None;
    }
    let built: Vec<BuiltInOption> = shown
        .into_iter()
        .map(|(name, description, required)| {
            let name = COMMAND_TEXTS.get(name).ok()?;
            let desc = match description.trim() {
                "" => name,
                text => COMMAND_TEXTS.get(text).unwrap_or(name),
            };
            Some(BuiltInOption {
                _reserved: [0; 4],
                name_ptr: name.as_ptr(),
                name_len: name.len(),
                desc_key_ptr: "".as_ptr(),
                desc_key_len: 0,
                desc_ptr: desc.as_ptr(),
                desc_len: desc.len(),
                flags: 0x0000_0003_0000_0000 | if required { 0x101 } else { 0 },
            })
        })
        .collect::<Option<_>>()?;
    let leaked: &'static [BuiltInOption] = Box::leak(built.into_boxed_slice());
    map.insert(key, leaked);
    Some(leaked)
}

fn is_valid_command_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn combined_table(orig_start: usize, orig_end: usize) -> Option<Arc<Vec<BuiltInCommand>>> {
    let ver = commands::version();
    if let Ok(guard) = CACHED.lock()
        && let Some(ref cached) = *guard
        && cached.version == ver
    {
        return Some(cached.commands.clone());
    }
    let orig_count = (orig_end.saturating_sub(orig_start)) / BUILT_IN_STRIDE;
    if orig_count == 0 || orig_count > 64 {
        return None;
    }
    // SAFETY: orig_start..orig_end is Phoenix's static BUILT_IN_COMMANDS slice in __DATA_CONST.
    let orig_slice = unsafe { std::slice::from_raw_parts(orig_start as *const BuiltInCommand, orig_count) };
    let mut existing_names: HashSet<String> = HashSet::with_capacity(orig_count);
    for entry in orig_slice {
        if !entry.name_ptr.is_null() && entry.name_len <= 64 {
            let bytes = unsafe { std::slice::from_raw_parts(entry.name_ptr, entry.name_len) };
            if let Ok(s) = std::str::from_utf8(bytes) {
                existing_names.insert(s.to_ascii_lowercase());
            }
        }
    }

    let eq_cmds = commands::all_entries();
    let mut combined = Vec::with_capacity(orig_count + eq_cmds.len().min(MAX_EQUICORD_COMMANDS));
    combined.extend_from_slice(orig_slice);

    let mut added: usize = 0;
    for cmd in eq_cmds {
        if added >= MAX_EQUICORD_COMMANDS {
            break;
        }
        if !is_valid_command_name(&cmd.name) || existing_names.contains(&cmd.name) {
            continue;
        }
        let (Ok(name), Some(opts)) = (COMMAND_TEXTS.get(&cmd.name), options_of(&cmd)) else {
            log(&format!("commands: /{} is left out, its texts do not fit", cmd.name));
            continue;
        };
        existing_names.insert(cmd.name.clone());
        let desc_text = if cmd.description.trim().is_empty() {
            format!("[Equicord: {}]", cmd.owner)
        } else {
            format!("{} ({})", cmd.description.trim(), cmd.owner)
        };
        let desc = COMMAND_TEXTS.get(&desc_text).unwrap_or(name);
        let cmd_id = FIRST_EQUICORD_ID + (added % MAX_EQUICORD_COMMANDS) as u8;
        combined.push(BuiltInCommand {
            gate_lo: 0,
            gate_hi: 0,
            name_ptr: name.as_ptr(),
            name_len: name.len(),
            desc_key_ptr: "".as_ptr(),
            desc_key_len: 0,
            desc_ptr: desc.as_ptr(),
            desc_len: desc.len(),
            options_ptr: opts.as_ptr(),
            options_len: opts.len(),
            flags: 1u64 | (u64::from(cmd_id) << 8),
        });
        added += 1;
    }

    let arc = Arc::new(combined);
    if let Ok(mut guard) = CACHED.lock() {
        *guard = Some(CachedTable {
            version: ver,
            commands: arc.clone(),
        });
    }
    Some(arc)
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_collect_commands_entry",
    ".p2align 2",
    "_eq_collect_commands_entry:",
    "    mov x1, x8",
    "    b _eq_collect_commands_detour",
    ".globl _eq_call_collect_commands_tramp",
    ".p2align 2",
    "_eq_call_collect_commands_tramp:",
    "    mov x9, x0",
    "    mov x0, x1",
    "    mov x8, x2",
    "    br x9",
    ".globl _eq_rewrite_command_entry",
    ".p2align 2",
    "_eq_rewrite_command_entry:",
    "    stp x29, x30, [sp, #-48]!",
    "    mov x29, sp",
    "    stp x19, x20, [sp, #16]",
    "    str x21, [sp, #32]",
    "    mov x19, x0",
    "    mov x20, x1",
    "    mov x21, x8",
    "    adrp x16, {rw_tramp}@PAGE",
    "    ldr x16, [x16, {rw_tramp}@PAGEOFF]",
    "    blr x16",
    "    mov x0, x19",
    "    mov x1, x20",
    "    mov x2, x21",
    "    bl {rw_post}",
    "    ldr x21, [sp, #32]",
    "    ldp x19, x20, [sp, #16]",
    "    ldp x29, x30, [sp], #48",
    "    ret",
    rw_tramp = sym REWRITE_TRAMP,
    rw_post = sym eq_rewrite_command_post,
);

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    fn eq_collect_commands_entry();
    fn eq_call_collect_commands_tramp(tramp: usize, iter: *mut BuiltInIterHead, out: *mut u8);
    fn eq_rewrite_command_entry();
}

extern "C" fn eq_rewrite_command_post(ptr: *const u8, len: usize, out: *mut [usize; 4]) {
    if out.is_null() || ptr.is_null() || len == 0 || len > 4096 {
        return;
    }
    let alloc_fn = TRY_ALLOC_FN.load(Ordering::Relaxed);
    if alloc_fn == 0 {
        return;
    }
    // SAFETY: `out` is Phoenix's `Option<(String, bool)>` sret slot (`None` writes `usize::MAX` at word 0).
    if unsafe { (*out)[0] } != usize::MAX {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `ptr..ptr+len` is Phoenix's UTF-8 slash-command text slice.
        let bytes = unsafe { std::slice::from_raw_parts(ptr, len) };
        let Ok(raw) = std::str::from_utf8(bytes) else {
            return;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        let cmd_name = trimmed.trim_start_matches('/').split_whitespace().next().unwrap_or("");
        if !commands::has_command(cmd_name) {
            return;
        }
        let full = if trimmed.starts_with('/') {
            trimmed.to_owned()
        } else {
            format!("/{trimmed}")
        };
        let mut alloc_out = [usize::MAX, 0usize, 0usize];
        // SAFETY: `alloc_fn` is Phoenix's `RawVec::try_allocate_in(cap, zeroed=0, size=1, align=1)`,
        // returning `Result<(cap, ptr), Err>` in `x8` (`alloc_out[0] == 0` => Ok, `[1] = cap`, `[2] = ptr`).
        #[cfg(target_arch = "aarch64")]
        unsafe {
            arm64::call_sret(
                alloc_fn,
                alloc_out.as_mut_ptr().cast(),
                [full.len(), 0, 1, 1, 0, 0, 0, 0],
            );
        }
        // SAFETY: as above, with the result slot as the hidden first argument.
        #[cfg(target_arch = "x86_64")]
        unsafe {
            std::mem::transmute::<usize, extern "C" fn(*mut usize, usize, usize, usize, usize)>(alloc_fn)(
                alloc_out.as_mut_ptr(),
                full.len(),
                0,
                1,
                1,
            );
        }
        if alloc_out[0] != 0 || alloc_out[2] == 0 {
            return;
        }
        // SAFETY: `alloc_out[2]` is a freshly allocated Phoenix heap buffer of `alloc_out[1] >= full.len()` bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(full.as_ptr(), alloc_out[2] as *mut u8, full.len());
            (*out)[0] = alloc_out[1]; // String::cap
            (*out)[1] = alloc_out[2]; // String::ptr
            (*out)[2] = full.len(); // String::len
            (*out)[3] = 0; // tts = false
        }
    }));
}

fn swap_in_combined_table(iter: *mut BuiltInIterHead) -> Option<Arc<Vec<BuiltInCommand>>> {
    let orig_start = TABLE_START.load(Ordering::Relaxed);
    let orig_end = TABLE_END.load(Ordering::Relaxed);

    let mut keep_alive: Option<Arc<Vec<BuiltInCommand>>> = None;
    if !iter.is_null() && orig_start != 0 && orig_end > orig_start {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: iter points to the stack-allocated FilterMap<slice::Iter<BuiltInCommand>, ...>.
            let head = unsafe { &mut *iter };
            if head.ptr as usize == orig_start
                && head.end as usize == orig_end
                && let Some(table) = combined_table(orig_start, orig_end)
                && !table.is_empty()
            {
                head.ptr = table.as_ptr();
                // SAFETY: table.len() is the exact length of the slice.
                head.end = unsafe { table.as_ptr().add(table.len()) };
                keep_alive = Some(table);
            }
        }));
    }
    keep_alive
}

#[cfg(target_arch = "aarch64")]
#[unsafe(no_mangle)]
extern "C" fn eq_collect_commands_detour(iter: *mut BuiltInIterHead, out: *mut u8) {
    let tramp = COLLECT_TRAMP.load(Ordering::Acquire);
    // Keep the Arc alive on our stack until collect_built_in_commands finishes iterating it.
    let _keep_alive = swap_in_combined_table(iter);
    // SAFETY: tramp is the original collect_built_in_commands entry; ABI passes iter in x0, sret in x8.
    unsafe { eq_call_collect_commands_tramp(tramp, iter, out) };
}

#[cfg(target_arch = "x86_64")]
type Collect = extern "C-unwind" fn(*mut u8, *mut BuiltInIterHead) -> *mut u8;

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn collect_detour(out: *mut u8, iter: *mut BuiltInIterHead) -> *mut u8 {
    let _keep_alive = swap_in_combined_table(iter);
    // SAFETY: set before the entry is patched.
    let original: Collect = unsafe { std::mem::transmute(COLLECT_TRAMP.load(Ordering::Acquire)) };
    original(out, iter)
}

#[cfg(target_arch = "x86_64")]
type Rewrite = extern "C-unwind" fn(*mut [usize; 4], *const u8, usize) -> *mut [usize; 4];

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn rewrite_detour(out: *mut [usize; 4], ptr: *const u8, len: usize) -> *mut [usize; 4] {
    // SAFETY: set before the entry is patched.
    let original: Rewrite = unsafe { std::mem::transmute(REWRITE_TRAMP.load(Ordering::Acquire)) };
    original(out, ptr, len);
    eq_rewrite_command_post(ptr, len, out);
    out
}

fn read_usize(image: &Image, addr: usize) -> Option<usize> {
    let bytes = image.read(addr, size_of::<usize>())?;
    Some(usize::from_ne_bytes(bytes.try_into().ok()?))
}

fn is_built_in_entry(image: &Image, addr: usize) -> bool {
    let Some(name_ptr) = read_usize(image, addr + 0x10) else {
        return false;
    };
    let Some(name_len) = read_usize(image, addr + 0x18) else {
        return false;
    };
    let Some(desc_key_ptr) = read_usize(image, addr + 0x20) else {
        return false;
    };
    let Some(desc_key_len) = read_usize(image, addr + 0x28) else {
        return false;
    };
    if !(1..=32).contains(&name_len) || !(4..=80).contains(&desc_key_len) {
        return false;
    }
    let Some(name) = image.read(name_ptr, name_len) else {
        return false;
    };
    let Some(desc_key) = image.read(desc_key_ptr, desc_key_len) else {
        return false;
    };
    name.iter()
        .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        && desc_key
            .iter()
            .all(|&b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

#[allow(clippy::type_complexity)]
fn decode_func_arm64(image: &Image, func: usize) -> Option<((usize, usize), Vec<(usize, Ins)>)> {
    let (from, to) = image.function_bounds(func)?;
    if from != func || to <= from || to - from > 0x20_000 {
        return None;
    }
    let bytes = image.read(from, to - from)?;
    let words = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .map(|(i, chunk)| {
            let at = from + i * 4;
            (at, arm64::decode(u32::from_le_bytes(*chunk), at))
        })
        .collect();
    Some(((from, to), words))
}

fn collectors_arm64(image: &Image, table_start: usize, span: usize) -> Vec<usize> {
    let mut collectors = Vec::new();
    for site in image.lea_refs(table_start) {
        let Some((from, to)) = image.function_bounds(site) else {
            continue;
        };
        let scan_end = (site + 0x70).min(to);
        let Some(bytes) = image.read(site, scan_end - site) else {
            continue;
        };
        let words: Vec<(usize, Ins)> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .map(|(i, chunk)| {
                let at = site + i * 4;
                (at, arm64::decode(u32::from_le_bytes(*chunk), at))
            })
            .collect();
        let Some(span_idx) = words
            .iter()
            .position(|&(_, ins)| matches!(ins, Ins::Add { imm, .. } if imm as usize == span))
        else {
            continue;
        };
        let first_bl = words[span_idx + 1..].iter().find_map(|&(_, ins)| match ins {
            Ins::Bl(target) if !(from..to).contains(&target) => Some(target),
            _ => None,
        });
        if let Some(target) = first_bl
            && let Some(((_, _), cwords)) = decode_func_arm64(image, target)
        {
            let has_stride = cwords
                .iter()
                .any(|&(_, ci)| matches!(ci, Ins::Add { imm, .. } if imm as usize == BUILT_IN_STRIDE));
            let has_cmd_size = cwords
                .iter()
                .any(|&(_, ci)| matches!(ci, Ins::Mov { imm, .. } if COMMAND_SIZES.contains(&(imm as usize))));
            if has_stride && has_cmd_size {
                collectors.push(target);
            }
        }
    }
    collectors
}

fn collectors_x86(image: &Image, table_start: usize, table_end: usize) -> Vec<usize> {
    let ends = image.lea_refs(table_end);
    image
        .lea_refs(table_start)
        .into_iter()
        .filter_map(|site| {
            let (from, to) = image.function_bounds(site)?;
            if !ends.iter().any(|end| (from..to).contains(end)) {
                return None;
            }
            let (_, target) = image
                .branches(site, to, Callees::CODE_CALLS)
                .into_iter()
                .find(|(_, target)| !(from..to).contains(target))?;
            let (start, end) = image.function_bounds(target).filter(|&(start, _)| start == target)?;
            let (mut stride, mut command_size) = (false, false);
            for ins in Decoder::with_ip(64, image.read(start, end - start)?, start as u64, DecoderOptions::NONE) {
                let imm = ins.try_immediate(1).ok();
                stride |= imm == Some(BUILT_IN_STRIDE as u64)
                    || ins.mnemonic() == Mnemonic::Lea && ins.memory_displacement64() == BUILT_IN_STRIDE as u64;
                command_size |=
                    ins.mnemonic() == Mnemonic::Mov && imm.is_some_and(|imm| COMMAND_SIZES.contains(&(imm as usize)));
            }
            (stride && command_size).then_some(target)
        })
        .collect()
}

fn hookable(image: &Image, targets: &Targets) -> Result<(), String> {
    if image.arm64 {
        return Ok(());
    }
    arguments::forwards(image, targets.collect_fn, 2).map_err(|refusal| refusal.describe("collector"))
}

pub fn locate(image: &Image) -> Result<Targets, String> {
    // 1. Anchor on "COMMAND_SHRUG_DESCRIPTION" inside the static BUILT_IN_COMMANDS table. Some builds carry two copies.
    let shrug_entries: Vec<usize> = image
        .find(b"COMMAND_SHRUG_DESCRIPTION")
        .into_iter()
        .flat_map(|at| image.pointer_refs(at))
        .filter_map(|ptr_slot| ptr_slot.checked_sub(0x20))
        .filter(|&entry| is_built_in_entry(image, entry))
        .collect();
    if shrug_entries.is_empty() {
        return Err("COMMAND_SHRUG_DESCRIPTION entry not found".to_owned());
    }

    let mut found = Vec::new();
    for shrug_entry in shrug_entries {
        // 2. Walk backwards and forwards by stride 0x58 to recover exact table bounds.
        let mut table_start = shrug_entry;
        while let Some(prev) = table_start.checked_sub(BUILT_IN_STRIDE) {
            if is_built_in_entry(image, prev) {
                table_start = prev;
            } else {
                break;
            }
        }
        let mut table_end = shrug_entry + BUILT_IN_STRIDE;
        while is_built_in_entry(image, table_end) {
            table_end += BUILT_IN_STRIDE;
        }
        let span = table_end - table_start;
        if span < 5 * BUILT_IN_STRIDE {
            return Err(format!("BUILT_IN_COMMANDS table unexpectedly small ({span:#x})"));
        }

        // 3. Find callers referencing table_start that compute `table_start + span` and call `collect_built_in_commands`.
        let collectors = if image.arm64 {
            collectors_arm64(image, table_start, span)
        } else {
            collectors_x86(image, table_start, table_end)
        };
        found.extend(collectors.into_iter().map(|collect_fn| Targets {
            table_start,
            table_end,
            collect_fn,
        }));
    }
    found.sort_unstable_by_key(|targets| targets.collect_fn);
    found.dedup();
    let [targets] = found[..] else {
        return Err(format!(
            "collect_built_in_commands not unique ({} matches)",
            found.len()
        ));
    };
    Ok(targets)
}

/// Locate Phoenix's built-in command rewriter (`rewrite_built_in_command`) and its
/// `RawVec::try_allocate_in` callee, the one function writing the shrug and table flip faces that names no command.
pub fn locate_executor(image: &Image) -> Result<(usize, usize), String> {
    let [shrug, flip, names, executor] = ["¯\\_(ツ)_/¯", "(╯°□°)╯︵ ┻━┻", "tableflip", "new_nick"].map(|needle| {
        image
            .find(needle.as_bytes())
            .into_iter()
            .flat_map(|at| image.lea_refs(at))
            .filter_map(|site| image.function_start(site))
            .collect::<BTreeSet<usize>>()
    });
    // Other callers inline a copy of the rewriter. Its own caller is the executor that names /nick's option.
    let hits: Vec<usize> = shrug
        .intersection(&flip)
        .filter(|at| !names.contains(at))
        .filter(|&&at| {
            image
                .callers(at)
                .into_iter()
                .filter_map(|site| image.function_start(site))
                .any(|caller| executor.contains(&caller))
        })
        .copied()
        .collect();
    let [rewrite_fn] = hits[..] else {
        return Err(format!("rewrite_built_in_command not unique ({} matches)", hits.len()));
    };

    let (start, end) = image
        .function_bounds(rewrite_fn)
        .ok_or("rewrite_built_in_command bounds missing")?;
    let bytes = image
        .read(start, end - start)
        .ok_or("rewrite_built_in_command bytes unreadable")?;
    let mut allocs = Vec::new();
    if image.arm64 {
        let mut saw_align_one = 0usize;
        for (idx, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
            let pc = start + idx * 4;
            let word = u32::from_le_bytes(*chunk);
            match arm64::decode(word, pc) {
                Ins::Mov { rd: 3, imm: 1 } => saw_align_one = 3,
                Ins::Bl(target) if saw_align_one > 0 => {
                    allocs.push(target);
                    saw_align_one = 0;
                }
                _ => saw_align_one = saw_align_one.saturating_sub(1),
            }
        }
    } else {
        let code: Vec<Instruction> = Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
            .into_iter()
            .collect();
        for window in code.windows(3) {
            let checks_result = window[1..].iter().any(|ins| {
                ins.mnemonic() == Mnemonic::Cmp
                    && ins.memory_size() == MemorySize::UInt32
                    && matches!(ins.memory_base(), Register::RSP | Register::RBP)
                    && ins.try_immediate(1).ok() == Some(1)
            });
            if checks_result {
                allocs.extend(call_target(image, &window[0]));
            }
        }
    }
    allocs.sort_unstable();
    allocs.dedup();
    let [try_alloc] = allocs[..] else {
        return Err(format!(
            "RawVec::try_allocate_in inside rewrite_built_in_command not unique ({} matches)",
            allocs.len()
        ));
    };
    Ok((rewrite_fn, try_alloc))
}

pub fn install(image: &Image) -> String {
    let targets = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("commands: {err}"),
    };
    if let Err(refusal) = hookable(image, &targets) {
        return format!("commands: {refusal}");
    }
    TABLE_START.store(targets.table_start, Ordering::Relaxed);
    TABLE_END.store(targets.table_end, Ordering::Relaxed);
    let native_count = (targets.table_end - targets.table_start) / BUILT_IN_STRIDE;
    #[cfg(target_arch = "aarch64")]
    let collect_detour = eq_collect_commands_entry as *const () as usize;
    #[cfg(target_arch = "x86_64")]
    let collect_detour = collect_detour as *const () as usize;
    // SAFETY: targets.collect_fn starts with a relocatable stack-frame prologue and matches
    // eq_collect_commands_entry's ARM64 ABI (x0 = &mut BuiltInIterHead, x8 = sret Vec<Command>), or on x86
    // collect_detour's (sret first, then &mut BuiltInIterHead).
    let collect_status = match unsafe { Hook::install(targets.collect_fn, collect_detour, &COLLECT_TRAMP) } {
        Ok(_) => format!(
            "commands: hooked built-in slash command collector at {:#x} ({native_count} native entries at {:#x})",
            targets.collect_fn, targets.table_start
        ),
        Err(err) => {
            log(&format!("commands: hook failed: {err}"));
            return format!("commands: hook failed: {err}");
        }
    };

    match locate_executor(image) {
        Ok((rewrite_fn, try_alloc)) => {
            if !image.arm64
                && let Err(refusal) = arguments::forwards(image, rewrite_fn, 3)
            {
                return format!("{collect_status}; executor {}", refusal.describe("rewriter"));
            }
            TRY_ALLOC_FN.store(try_alloc, Ordering::Relaxed);
            #[cfg(target_arch = "aarch64")]
            let rewrite_detour = eq_rewrite_command_entry as *const () as usize;
            #[cfg(target_arch = "x86_64")]
            let rewrite_detour = rewrite_detour as *const () as usize;
            // SAFETY: `rewrite_fn` has a standard 4-instruction frame prologue (zero PC-relative ops)
            // and takes `(x0: ptr, x1: len, x8: sret Option<(String, bool)>)`, or on x86 `(sret, ptr, len)`.
            match unsafe { Hook::install(rewrite_fn, rewrite_detour, &REWRITE_TRAMP) } {
                Ok(h) => {
                    std::mem::forget(h);
                    format!(
                        "{collect_status}; executor hooked at {:#x} (alloc={:#x})",
                        rewrite_fn - image.base,
                        try_alloc - image.base
                    )
                }
                Err(err) => format!("{collect_status}; executor hook skipped: {err}"),
            }
        }
        Err(err) => format!("{collect_status}; executor locate skipped: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Address, Pins};

    #[test]
    fn locates_builtin_slash_command_collector() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let found = locate(&image).expect("commands locator should resolve");
            let count = (found.table_end - found.table_start) / BUILT_IN_STRIDE;
            assert!(count >= 10, "expected >= 10 built-in commands, got {count}");
            if !image.arm64 {
                arguments::forwards(&image, found.collect_fn, 2).expect("collector forwards its arguments");
            }
            let mut pins = Pins::open(&image, "commands.collector");
            pins.pin("table", Address(found.table_start - image.base));
            pins.pin("function", Address(found.collect_fn - image.base));
        }
    }

    #[test]
    fn locates_builtin_slash_command_executor() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let (rewrite_fn, try_alloc) =
                locate_executor(&image).expect("rewrite_built_in_command executor should resolve");
            if !image.arm64 {
                arguments::forwards(&image, rewrite_fn, 3).expect("rewriter forwards its arguments");
            }
            let mut pins = Pins::open(&image, "commands.executor");
            pins.pin("function", Address(rewrite_fn - image.base));
            pins.pin("try_alloc", Address(try_alloc - image.base));
        }
    }
}
