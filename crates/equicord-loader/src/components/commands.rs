// Live native injection of `equicord.commands` slash commands into Phoenix's
// built-in command collector (`collect_built_in_commands`). Uses string, pointer, and
// call-graph anchors (no hex byte signatures) to locate the static `BUILT_IN_COMMANDS`
// table and `collect_built_in_commands`.

#[cfg(target_arch = "aarch64")]
use std::collections::HashSet;
#[cfg(target_arch = "aarch64")]
use std::panic::{catch_unwind, AssertUnwindSafe};
#[cfg(target_arch = "aarch64")]
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(target_arch = "aarch64")]
use std::sync::{Arc, Mutex};

#[cfg(target_arch = "aarch64")]
use crate::api::commands;
#[cfg(target_arch = "aarch64")]
use crate::log;
use crate::utils::arm64::{self, Ins};
#[cfg(target_arch = "aarch64")]
use crate::utils::hook::Hook;
use crate::utils::image::Image;

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
const BUILT_IN_STRIDE: usize = 0x58;
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
const COMMAND_SIZE: usize = 0x238;
#[cfg(target_arch = "aarch64")]
const FIRST_EQUICORD_ID: u8 = 32;
#[cfg(target_arch = "aarch64")]
const MAX_EQUICORD_COMMANDS: usize = 220;

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Targets {
    pub table_start: usize,
    pub table_end: usize,
    pub collect_fn: usize,
}

#[cfg(target_arch = "aarch64")]
static COLLECT_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static REWRITE_TRAMP: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static TRY_ALLOC_FN: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static TABLE_START: AtomicUsize = AtomicUsize::new(0);
#[cfg(target_arch = "aarch64")]
static TABLE_END: AtomicUsize = AtomicUsize::new(0);

#[cfg(target_arch = "aarch64")]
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

#[cfg(target_arch = "aarch64")]
// SAFETY: pointers inside BuiltInOption only reference &'static str data.
unsafe impl Send for BuiltInOption {}
#[cfg(target_arch = "aarch64")]
unsafe impl Sync for BuiltInOption {}

#[cfg(target_arch = "aarch64")]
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

#[cfg(target_arch = "aarch64")]
// SAFETY: pointers inside BuiltInCommand only reference &'static str / &'static [BuiltInOption].
unsafe impl Send for BuiltInCommand {}
#[cfg(target_arch = "aarch64")]
unsafe impl Sync for BuiltInCommand {}

#[cfg(target_arch = "aarch64")]
const _: () = {
    assert!(size_of::<BuiltInOption>() == BUILT_IN_STRIDE);
    assert!(size_of::<BuiltInCommand>() == BUILT_IN_STRIDE);
};

#[cfg(target_arch = "aarch64")]
#[repr(C)]
struct BuiltInIterHead {
    ptr: *const BuiltInCommand,
    end: *const BuiltInCommand,
}

#[cfg(target_arch = "aarch64")]
struct CachedTable {
    version: u64,
    commands: Arc<Vec<BuiltInCommand>>,
}

#[cfg(target_arch = "aarch64")]
static CACHED: Mutex<Option<CachedTable>> = Mutex::new(None);

#[cfg(target_arch = "aarch64")]
fn intern_str(s: &str) -> &'static str {
    static STRINGS: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
    let mut guard = STRINGS.lock().unwrap_or_else(|e| e.into_inner());
    let set = guard.get_or_insert_with(HashSet::new);
    if let Some(&existing) = set.get(s) {
        return existing;
    }
    let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
    set.insert(leaked);
    leaked
}

#[cfg(target_arch = "aarch64")]
fn option_for_usage(usage: &str) -> &'static [BuiltInOption] {
    static OPTIONS: Mutex<Option<std::collections::HashMap<&'static str, &'static [BuiltInOption]>>> =
        Mutex::new(None);
    let desc = intern_str(if usage.trim().is_empty() {
        "Optional command arguments"
    } else {
        usage.trim()
    });
    let mut guard = OPTIONS.lock().unwrap_or_else(|e| e.into_inner());
    let map = guard.get_or_insert_with(std::collections::HashMap::new);
    if let Some(&slice) = map.get(desc) {
        return slice;
    }
    let opt = BuiltInOption {
        _reserved: [0; 4],
        name_ptr: "args".as_ptr(),
        name_len: 4,
        desc_key_ptr: "".as_ptr(),
        desc_key_len: 0,
        desc_ptr: desc.as_ptr(),
        desc_len: desc.len(),
        flags: 0x0000_0003_0000_0000, // STRING (3), optional (required = 0)
    };
    let leaked: &'static [BuiltInOption] = Box::leak(vec![opt].into_boxed_slice());
    map.insert(desc, leaked);
    leaked
}

#[cfg(target_arch = "aarch64")]
fn is_valid_command_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

#[cfg(target_arch = "aarch64")]
fn combined_table(orig_start: usize, orig_end: usize) -> Option<Arc<Vec<BuiltInCommand>>> {
    let ver = commands::version();
    if let Ok(guard) = CACHED.lock() {
        if let Some(ref cached) = *guard {
            if cached.version == ver {
                return Some(cached.commands.clone());
            }
        }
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
        existing_names.insert(cmd.name.clone());
        let name = intern_str(&cmd.name);
        let desc_text = if cmd.description.trim().is_empty() {
            format!("[Equicord: {}]", cmd.owner)
        } else {
            format!("{} ({})", cmd.description.trim(), cmd.owner)
        };
        let desc = intern_str(&desc_text);
        let opts = option_for_usage(&cmd.usage);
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
extern "C" {
    fn eq_collect_commands_entry();
    fn eq_call_collect_commands_tramp(tramp: usize, iter: *mut BuiltInIterHead, out: *mut u8);
    fn eq_rewrite_command_entry();
}

#[cfg(target_arch = "aarch64")]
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
        let cmd_name = trimmed
            .trim_start_matches('/')
            .split_whitespace()
            .next()
            .unwrap_or("");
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
        unsafe {
            arm64::call_sret(
                alloc_fn,
                alloc_out.as_mut_ptr().cast(),
                [full.len(), 0, 1, 1, 0, 0, 0, 0],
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

#[cfg(target_arch = "aarch64")]
#[no_mangle]
extern "C" fn eq_collect_commands_detour(iter: *mut BuiltInIterHead, out: *mut u8) {
    let tramp = COLLECT_TRAMP.load(Ordering::Acquire);
    let orig_start = TABLE_START.load(Ordering::Relaxed);
    let orig_end = TABLE_END.load(Ordering::Relaxed);

    // Keep the Arc alive on our stack until collect_built_in_commands finishes iterating it.
    let mut _keep_alive: Option<Arc<Vec<BuiltInCommand>>> = None;
    if !iter.is_null() && orig_start != 0 && orig_end > orig_start {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: iter points to the stack-allocated FilterMap<slice::Iter<BuiltInCommand>, ...>.
            let head = unsafe { &mut *iter };
            if head.ptr as usize == orig_start && head.end as usize == orig_end {
                if let Some(table) = combined_table(orig_start, orig_end) {
                    if !table.is_empty() {
                        head.ptr = table.as_ptr();
                        // SAFETY: table.len() is the exact length of the slice.
                        head.end = unsafe { table.as_ptr().add(table.len()) };
                        _keep_alive = Some(table);
                    }
                }
            }
        }));
    }

    // SAFETY: tramp is the original collect_built_in_commands entry; ABI passes iter in x0, sret in x8.
    unsafe { eq_call_collect_commands_tramp(tramp, iter, out) };
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn read_usize(image: &Image, addr: usize) -> Option<usize> {
    let bytes = image.read(addr, size_of::<usize>())?;
    Some(usize::from_ne_bytes(bytes.try_into().ok()?))
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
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

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
#[allow(clippy::type_complexity)]
fn decode_func_arm64(image: &Image, func: usize) -> Option<((usize, usize), Vec<(usize, Ins)>)> {
    let (from, to) = image.function_bounds(func)?;
    if from != func || to <= from || to - from > 0x20_000 {
        return None;
    }
    let bytes = image.read(from, to - from)?;
    let words = bytes
        .chunks_exact(4)
        .enumerate()
        .map(|(i, chunk)| {
            let at = from + i * 4;
            (at, arm64::decode(u32::from_le_bytes(chunk.try_into().unwrap()), at))
        })
        .collect();
    Some(((from, to), words))
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
fn locate_arm64(image: &Image) -> Result<Targets, String> {
    // 1. Anchor on "COMMAND_SHRUG_DESCRIPTION" inside the static BUILT_IN_COMMANDS table.
    let shrug_entries: Vec<usize> = image
        .find(b"COMMAND_SHRUG_DESCRIPTION")
        .into_iter()
        .flat_map(|at| image.pointer_refs(at))
        .filter_map(|ptr_slot| ptr_slot.checked_sub(0x20))
        .filter(|&entry| is_built_in_entry(image, entry))
        .collect();
    let [shrug_entry] = shrug_entries[..] else {
        return Err(format!(
            "COMMAND_SHRUG_DESCRIPTION entry not unique ({} matches)",
            shrug_entries.len()
        ));
    };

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
            .chunks_exact(4)
            .enumerate()
            .map(|(i, chunk)| {
                let at = site + i * 4;
                (at, arm64::decode(u32::from_le_bytes(chunk.try_into().unwrap()), at))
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
        if let Some(target) = first_bl {
            if let Some(((_, _), cwords)) = decode_func_arm64(image, target) {
                let has_stride = cwords
                    .iter()
                    .any(|&(_, ci)| matches!(ci, Ins::Add { imm, .. } if imm as usize == BUILT_IN_STRIDE));
                let has_cmd_size = cwords
                    .iter()
                    .any(|&(_, ci)| matches!(ci, Ins::Mov { imm, .. } if imm as usize == COMMAND_SIZE));
                if has_stride && has_cmd_size {
                    collectors.push(target);
                }
            }
        }
    }
    collectors.sort_unstable();
    collectors.dedup();
    let [collect_fn] = collectors[..] else {
        return Err(format!(
            "collect_built_in_commands not unique ({} matches)",
            collectors.len()
        ));
    };

    Ok(Targets {
        table_start,
        table_end,
        collect_fn,
    })
}

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
/// Locate Phoenix's built-in command rewriter (`rewrite_built_in_command`) and its
/// `RawVec::try_allocate_in` callee via the `"¯\_(ツ)_/¯sides"` literal (zero hex patterns).
pub fn locate_executor_arm64(image: &Image) -> Result<(usize, usize), String> {
    let needle = "¯\\_(ツ)_/¯sides".as_bytes();
    let mut hits: Vec<usize> = image
        .find(needle)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect();
    hits.sort_unstable();
    hits.dedup();
    let [rewrite_fn] = hits[..] else {
        return Err(format!(
            "rewrite_built_in_command not unique ({} matches)",
            hits.len()
        ));
    };

    let (start, end) = image
        .function_bounds(rewrite_fn)
        .ok_or("rewrite_built_in_command bounds missing")?;
    let bytes = image
        .read(start, end - start)
        .ok_or("rewrite_built_in_command bytes unreadable")?;
    let mut allocs = Vec::new();
    let mut saw_align_one = 0usize;
    for (idx, chunk) in bytes.chunks_exact(4).enumerate() {
        let pc = start + idx * 4;
        let word = u32::from_le_bytes(chunk.try_into().unwrap());
        match arm64::decode(word, pc) {
            Ins::Mov { rd: 3, imm: 1 } => saw_align_one = 3,
            Ins::Bl(target) if saw_align_one > 0 => {
                allocs.push(target);
                saw_align_one = 0;
            }
            _ => saw_align_one = saw_align_one.saturating_sub(1),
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

#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
pub fn locate(image: &Image) -> Result<Targets, String> {
    if image.arm64 {
        locate_arm64(image)
    } else {
        Err("built-in command collector locator reads only arm64 code".to_owned())
    }
}

#[cfg(target_arch = "aarch64")]
pub fn install(image: &Image) -> String {
    let targets = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("commands: {err}"),
    };
    TABLE_START.store(targets.table_start, Ordering::Relaxed);
    TABLE_END.store(targets.table_end, Ordering::Relaxed);
    let native_count = (targets.table_end - targets.table_start) / BUILT_IN_STRIDE;
    // SAFETY: targets.collect_fn starts with a relocatable stack-frame prologue and matches
    // eq_collect_commands_entry's ARM64 ABI (x0 = &mut BuiltInIterHead, x8 = sret Vec<Command>).
    let collect_status = match unsafe {
        Hook::install(
            targets.collect_fn,
            eq_collect_commands_entry as *const () as usize,
            &COLLECT_TRAMP,
        )
    } {
        Ok(_) => format!(
            "commands: hooked built-in slash command collector at {:#x} ({native_count} native entries at {:#x})",
            targets.collect_fn, targets.table_start
        ),
        Err(err) => {
            log(&format!("commands: hook failed: {err}"));
            return format!("commands: hook failed: {err}");
        }
    };

    match locate_executor_arm64(image) {
        Ok((rewrite_fn, try_alloc)) => {
            TRY_ALLOC_FN.store(try_alloc, Ordering::Relaxed);
            // SAFETY: `rewrite_fn` has a standard 4-instruction frame prologue (zero PC-relative ops)
            // and takes `(x0: ptr, x1: len, x8: sret Option<(String, bool)>)`.
            match unsafe {
                Hook::install(
                    rewrite_fn,
                    eq_rewrite_command_entry as *const () as usize,
                    &REWRITE_TRAMP,
                )
            } {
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

#[cfg(not(target_arch = "aarch64"))]
pub fn install(_image: &Image) -> String {
    "commands: off on x86_64, the built-in command collector and executor are located on arm64 only".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;

    #[test]
    fn locates_builtin_slash_command_collector() {
        let Some((_memory, image)) = load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let found = locate(&image).expect("commands locator should resolve on macOS Mach-O");
        let count = (found.table_end - found.table_start) / BUILT_IN_STRIDE;
        assert!(count >= 10, "expected >= 10 built-in commands, got {count}");
        assert!(found.collect_fn > image.base, "{found:?}");
    }

    #[test]
    fn locates_builtin_slash_command_executor() {
        let Some((_memory, image)) = load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let (rewrite_fn, try_alloc) =
            locate_executor_arm64(&image).expect("rewrite_built_in_command executor should resolve");
        assert!(rewrite_fn > image.base);
        assert!(try_alloc > image.base);
    }
}
