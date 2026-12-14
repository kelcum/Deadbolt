//! `equicord.ui.serverList` in the guild rail. Items go under Home (`position: "above"`) through the
//! rail's item renderer, the only function that loads `"rail-home"`, and over "Add a Server"
//! (`position: "below"`) through the only function that loads `"rail-add-menu"`.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::hash::{DefaultHasher, Hash, Hasher};
#[cfg(target_arch = "x86_64")]
use std::sync::atomic::Ordering;
use std::sync::atomic::{AtomicU64, AtomicUsize};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use iced_x86::{
    Code, Decoder, DecoderOptions, FlowControl, InstructionInfoFactory, Mnemonic, OpAccess, OpKind, Register,
};
use serde_json::json;

use crate::components::gpui::locate::{abi, branch_target};
use crate::components::gpui::{self, Gpui, SharedString};
use crate::components::plugin_modal::{RED, parse_color};
use crate::utils::arguments;
use crate::utils::arm64::{self, Addressing, Ins};
use crate::utils::image::Image;

static ITEM_TRAMP: AtomicUsize = AtomicUsize::new(0);
static ADD_TRAMP: AtomicUsize = AtomicUsize::new(0);

const ITEM_ARGUMENTS: usize = 8;
const ADD_ARGUMENTS: usize = 6;

const STATE: &[u8] = b"components/virtual_list/state.rs";
const BORROW: usize = 0x10;
const VALUE: usize = 0x18;
const ITEM: usize = 16;
const TAG: usize = 8;
const RAIL_ITEM: usize = 16;
const RAIL_VIEW: &[u8] = b"discord-desktop-guild-rail-view/src/native.rs";
const BADGE_METRICS: &[u8] = b"components/badge_metrics.rs";
const FACE_GROUP: &str = "equicord-server-list-face";

#[derive(Clone, Copy)]
struct List {
    field: usize,
    kind: usize,
    items: usize,
    remeasure: usize,
    offset_of: usize,
}

#[derive(Clone, Copy)]
struct Rail {
    items: usize,
    separator: u32,
}

static LIST: OnceLock<List> = OnceLock::new();
static RAIL: OnceLock<Rail> = OnceLock::new();
static FACE: OnceLock<usize> = OnceLock::new();
static BADGE_TEXT: OnceLock<usize> = OnceLock::new();
static TAGS: Mutex<[(u32, u32, f64, u8); 3]> = Mutex::new([(0, 0, 0.0, 0); 3]);

static IMAGES: Mutex<Option<HashMap<String, Option<&'static str>>>> = Mutex::new(None);
static INTERNED: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);
static HOVERED: AtomicU64 = AtomicU64::new(0);
static HOVER_ARGS: Mutex<Option<HashMap<u64, &'static str>>> = Mutex::new(None);

fn intern(s: &str) -> &'static str {
    let mut guard = INTERNED.lock().unwrap_or_else(|e| e.into_inner());
    let set = guard.get_or_insert_with(HashSet::new);
    if let Some(&existing) = set.get(s) {
        return existing;
    }
    let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
    set.insert(leaked);
    leaked
}

fn only_loader(image: &Image, anchor: &[u8]) -> Result<usize, String> {
    let mut hits: Vec<usize> = image
        .find(anchor)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_start(site))
        .collect();
    hits.sort_unstable();
    hits.dedup();
    match hits[..] {
        [target] => Ok(target),
        _ => Err(format!(
            "{} loader not unique ({} matches)",
            String::from_utf8_lossy(anchor),
            hits.len()
        )),
    }
}

fn entry(image: &Image, anchor: &[u8], count: usize) -> Result<usize, String> {
    let target = only_loader(image, anchor)?;
    if !image.arm64 {
        arguments::forwards(image, target, count).map_err(|refusal| refusal.describe("renderer"))?;
    }
    Ok(target)
}

fn list(image: &Image) -> Result<List, String> {
    let [(rebuild, rebuild_end)] = image.functions_at_column(STATE, 49)[..] else {
        return Err("list rebuild not unique".to_owned());
    };
    let code = image
        .read(rebuild, rebuild_end - rebuild)
        .ok_or("list rebuild outside image")?;
    let (kind, items) = if image.arm64 {
        let decoded: Vec<(usize, Ins)> = code
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .map(|(i, word)| {
                (
                    rebuild + i * 4,
                    arm64::decode(u32::from_le_bytes(*word), rebuild + i * 4),
                )
            })
            .collect();
        let Some((kind, base, taken)) = decoded.windows(3).find_map(|window| match *window {
            [
                (
                    _,
                    Ins::Load {
                        rt,
                        rn,
                        offset,
                        size: 8,
                        mode: Addressing::Offset,
                        simd: false,
                    },
                ),
                (
                    _,
                    Ins::Add {
                        rd: 31,
                        rn: compared,
                        imm: 1,
                        flags: true,
                    },
                ),
                (_, Ins::BCond { cond: 0, target }),
            ] if compared == rt => Some((offset as usize, rn, target)),
            _ => None,
        }) else {
            return Err("list items check not found".to_owned());
        };
        let mut loads = decoded
            .iter()
            .skip_while(|&&(pc, _)| pc != taken)
            .filter_map(|&(_, ins)| match ins {
                Ins::Load {
                    rn,
                    offset,
                    size: 8,
                    simd: false,
                    ..
                }
                | Ins::LoadPair {
                    rn,
                    offset,
                    size: 8,
                    simd: false,
                    ..
                } if rn == base => Some((ins, offset as usize)),
                _ => None,
            });
        match (loads.next(), loads.next()) {
            (Some((Ins::LoadPair { .. }, items)), _) => (kind, items),
            (Some((_, items)), Some((_, len))) if len == items + 8 => (kind, items),
            _ => return Err("list items not read".to_owned()),
        }
    } else {
        let decoded: Vec<_> = Decoder::with_ip(64, code, rebuild as u64, DecoderOptions::NONE)
            .into_iter()
            .collect();
        let Some((check, taken)) = decoded.windows(2).find_map(|pair| {
            let [check, jump] = pair else {
                return None;
            };
            (check.code() == Code::Cmp_rm64_imm8
                && check.memory_index() == Register::None
                && check.immediate(1) == u64::MAX
                && jump.mnemonic() == Mnemonic::Je)
                .then(|| (check, jump.near_branch_target()))
        }) else {
            return Err("list items check not found".to_owned());
        };
        let mut loads = decoded.iter().skip_while(|ins| ins.ip() != taken).filter(|ins| {
            ins.mnemonic() != Mnemonic::Lea
                && ins.op_count() == 2
                && ins.op0_kind() == OpKind::Register
                && ins.op1_kind() == OpKind::Memory
                && ins.memory_base() == check.memory_base()
                && ins.memory_index() == Register::None
        });
        let kind = check.memory_displacement64() as usize;
        match (loads.next(), loads.next()) {
            (Some(pair), _) if pair.memory_size().size() == 16 => (kind, pair.memory_displacement64() as usize),
            (Some(ptr), Some(len)) if len.memory_displacement64() == ptr.memory_displacement64() + 8 => {
                (kind, ptr.memory_displacement64() as usize)
            }
            _ => return Err("list items not read".to_owned()),
        }
    };

    let remeasures: Vec<usize> = image
        .functions_at_column(STATE, 28)
        .into_iter()
        .filter(|&(start, end)| {
            let Some(code) = image.read(start, end - start) else {
                return false;
            };
            let calls: Vec<Option<usize>> = if image.arm64 {
                code.as_chunks::<4>()
                    .0
                    .iter()
                    .enumerate()
                    .filter_map(
                        |(i, word)| match arm64::decode(u32::from_le_bytes(*word), start + i * 4) {
                            Ins::Bl(target) => Some(Some(target)),
                            Ins::Blr(_) => Some(None),
                            _ => None,
                        },
                    )
                    .collect()
            } else {
                Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
                    .into_iter()
                    .filter(|ins| ins.mnemonic() == Mnemonic::Call)
                    .map(|ins| (ins.op0_kind() == OpKind::NearBranch64).then(|| ins.near_branch_target() as usize))
                    .collect()
            };
            // Remeasure clears the measured heights first, the other rebuild callers do not.
            calls.iter().position(|&target| target == Some(rebuild)) == Some(1)
        })
        .map(|(start, _)| start)
        .collect();
    let [remeasure] = remeasures[..] else {
        return Err(format!("list remeasure not unique ({} matches)", remeasures.len()));
    };

    let offset_of: Vec<usize> = image
        .functions_at_column(STATE, 24)
        .into_iter()
        .map(|(start, _)| start)
        .collect();
    let (args, _) = abi(image);
    let mut info = InstructionInfoFactory::new();
    let mut fields = Vec::new();
    for site in image.callers(only_loader(image, b"rail-home")?) {
        let Some((start, end)) = image.function_bounds(site) else {
            continue;
        };
        let Some(code) = image.read(start, end - start) else {
            continue;
        };
        if image.arm64 {
            let mut held: Vec<(u8, usize)> = Vec::new();
            for (i, word) in code.as_chunks::<4>().0.iter().enumerate() {
                let word = u32::from_le_bytes(*word);
                match arm64::decode(word, start + i * 4) {
                    Ins::Bl(mut target) => {
                        for _ in 0..3 {
                            let Some(&next) = image.read(target, 4).and_then(|bytes| bytes.first_chunk::<4>()) else {
                                break;
                            };
                            let Ins::B(next) = arm64::decode(u32::from_le_bytes(next), target) else {
                                break;
                            };
                            target = next;
                        }
                        if offset_of.contains(&target)
                            && let Some(&(_, field)) = held.iter().find(|&&(register, _)| register == 0)
                        {
                            fields.push((field, target));
                        }
                        held.retain(|&(register, _)| register > 18);
                    }
                    Ins::Add {
                        rd,
                        rn,
                        imm,
                        flags: false,
                    } if word >> 31 == 1 && rn != 31 && imm > 0 => {
                        held.retain(|&(register, _)| register != rd);
                        held.push((rd, imm as usize));
                    }
                    Ins::MovReg { rd, rm } => {
                        let copied = held
                            .iter()
                            .find(|&&(register, _)| register == rm)
                            .map(|&(_, field)| field);
                        held.retain(|&(register, _)| register != rd);
                        if let Some(field) = copied {
                            held.push((rd, field));
                        }
                    }
                    Ins::Store { .. }
                    | Ins::StorePair { .. }
                    | Ins::B(_)
                    | Ins::BCond { .. }
                    | Ins::Cbz { .. }
                    | Ins::Tbz { .. }
                    | Ins::Nop => {}
                    Ins::LoadPair { rt, rt2, .. } => held.retain(|&(register, _)| register != rt && register != rt2),
                    _ => held.retain(|&(register, _)| u32::from(register) != word & 31),
                }
            }
            continue;
        }
        let mut held: Vec<(Register, usize)> = Vec::new();
        for ins in Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE) {
            if ins.mnemonic() == Mnemonic::Call {
                let mut target = branch_target(image, &ins);
                for _ in 0..3 {
                    let Some((at, bytes)) = target.and_then(|at| Some((at, image.read(at, 16)?))) else {
                        break;
                    };
                    let thunk = Decoder::with_ip(64, bytes, at as u64, DecoderOptions::NONE)
                        .into_iter()
                        .take(4)
                        .find(|ins| {
                            ins.op0_kind() != OpKind::Register
                                || ins.op0_register() != Register::RBP
                                || !matches!(ins.mnemonic(), Mnemonic::Push | Mnemonic::Mov | Mnemonic::Pop)
                        });
                    let Some(jump) = thunk.filter(|jump| jump.mnemonic() == Mnemonic::Jmp) else {
                        break;
                    };
                    target = branch_target(image, &jump);
                }
                if let Some(target) = target.filter(|target| offset_of.contains(target))
                    && let Some(&(_, field)) = held.iter().find(|&&(register, _)| register == args[0])
                {
                    fields.push((field, target));
                }
                held.retain(|(register, _)| !args.contains(register) && *register != Register::RAX);
                continue;
            }
            let copied = if matches!(ins.code(), Code::Mov_r64_rm64 | Code::Mov_rm64_r64)
                && ins.op0_kind() == OpKind::Register
                && ins.op1_kind() == OpKind::Register
            {
                held.iter()
                    .find(|&&(register, _)| register == ins.op1_register())
                    .map(|&(_, field)| field)
            } else if ins.code() == Code::Lea_r64_m
                && ins.memory_index() == Register::None
                && !matches!(
                    ins.memory_base(),
                    Register::RIP | Register::RSP | Register::RBP | Register::None
                )
                && ins.memory_displacement64() as i64 > 0
            {
                Some(ins.memory_displacement64() as usize)
            } else {
                None
            };
            let written: Vec<Register> = info
                .info(&ins)
                .used_registers()
                .iter()
                .filter(|used| {
                    matches!(
                        used.access(),
                        OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite
                    )
                })
                .map(|used| used.register().full_register())
                .collect();
            held.retain(|(register, _)| !written.contains(register));
            if let Some(field) = copied {
                held.push((ins.op0_register(), field));
            }
        }
    }
    fields.sort_unstable();
    fields.dedup();
    let [(field, offset_of)] = fields[..] else {
        return Err(format!("rail list field not unique ({} matches)", fields.len()));
    };
    Ok(List {
        field,
        kind,
        items,
        remeasure,
        offset_of,
    })
}

fn rail(image: &Image) -> Result<Rail, String> {
    let renderer = only_loader(image, b"rail-home")?;
    let (start, end) = image.function_bounds(renderer).ok_or("item renderer bounds unknown")?;
    let code = image.read(start, end - start).ok_or("item renderer outside image")?;
    let sites: HashSet<usize> = image
        .find(b"separator")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter(|site| (start..end).contains(site))
        .collect();
    if sites.is_empty() {
        return Err("separator literal not loaded".to_owned());
    }
    // The renderer bounds the index by the items' len and reads the item from the ptr just before it.
    let (loads, cases, next): (Vec<usize>, Vec<usize>, HashMap<usize, Vec<usize>>) = if image.arm64 {
        let decoded: Vec<(usize, Ins)> = code
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .map(|(i, word)| (start + i * 4, arm64::decode(u32::from_le_bytes(*word), start + i * 4)))
            .collect();
        let loads = decoded
            .iter()
            .take(40)
            .filter_map(|&(_, ins)| match ins {
                Ins::Load {
                    rn: 0,
                    offset,
                    size: 8,
                    mode: Addressing::Offset,
                    simd: false,
                    ..
                } => Some(offset as usize),
                _ => None,
            })
            .collect();
        let Some(at) = decoded.iter().position(|&(_, ins)| {
            matches!(
                ins,
                Ins::LoadIndexed {
                    size: 1 | 2,
                    simd: false,
                    ..
                }
            )
        }) else {
            return Err("kind switch not found".to_owned());
        };
        let Ins::LoadIndexed { rn, size, .. } = decoded[at].1 else {
            unreachable!()
        };
        let mut table = None;
        let mut base = None;
        for &(_, ins) in decoded[at.saturating_sub(8)..at].iter() {
            match ins {
                Ins::Adrp { rd, page } if rd == rn => table = Some(page),
                Ins::Add {
                    rd,
                    rn: from,
                    imm,
                    flags: false,
                } if rd == rn && from == rn => table = table.map(|page| page + imm as usize),
                Ins::Adr { target, .. } => base = Some(target),
                _ => {}
            }
        }
        let (Some(table), Some(base)) = (table, base) else {
            return Err("kind switch table not read".to_owned());
        };
        let size = usize::from(size);
        let cases = (0..256)
            .map_while(|kind| image.read_uint(table + kind * size, size))
            .map(|entry| base + entry * 4)
            .take_while(|target| (start..end).contains(target))
            .collect();
        let next = decoded
            .iter()
            .map(|&(pc, ins)| {
                let to = match ins {
                    Ins::B(target) => vec![target],
                    Ins::BCond { target, .. } | Ins::Cbz { target, .. } | Ins::Tbz { target, .. } => {
                        vec![target, pc + 4]
                    }
                    Ins::Ret | Ins::Br(_) | Ins::Brk | Ins::Udf => Vec::new(),
                    _ => vec![pc + 4],
                };
                (pc, to)
            })
            .collect();
        (loads, cases, next)
    } else {
        let (registers, _) = abi(image);
        let decoded: Vec<_> = Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
            .into_iter()
            .collect();
        let loads = decoded
            .iter()
            .take(40)
            .filter(|ins| {
                ins.memory_base() == registers[1]
                    && ins.memory_index() == Register::None
                    && ins.memory_size().size() == 8
            })
            .map(|ins| ins.memory_displacement64() as usize)
            .collect();
        let Some(switch) = decoded.windows(2).find_map(|pair| {
            let [table, read] = pair else {
                return None;
            };
            (table.code() == Code::Lea_r64_m
                && table.memory_base() == Register::RIP
                && read.code() == Code::Movsxd_r64_rm32
                && read.memory_base() == table.op0_register()
                && read.memory_index_scale() == 4)
                .then(|| table.memory_displacement64() as usize)
        }) else {
            return Err("kind switch not found".to_owned());
        };
        let cases = (0..256)
            .map_while(|kind| image.try_read_i32(switch + kind * 4))
            .map(|entry| switch.wrapping_add_signed(entry as isize))
            .take_while(|target| (start..end).contains(target))
            .collect();
        let next = decoded
            .iter()
            .map(|ins| {
                let after = ins.next_ip() as usize;
                let to = match ins.flow_control() {
                    FlowControl::UnconditionalBranch => vec![ins.near_branch_target() as usize],
                    FlowControl::ConditionalBranch => vec![ins.near_branch_target() as usize, after],
                    FlowControl::Return | FlowControl::IndirectBranch | FlowControl::Interrupt => Vec::new(),
                    _ => vec![after],
                };
                (ins.ip() as usize, to)
            })
            .collect();
        (loads, cases, next)
    };
    let [len, ptr, ..] = loads[..] else {
        return Err("rail items not read".to_owned());
    };
    if len != ptr + 8 {
        return Err("rail items not read".to_owned());
    }
    let kinds: Vec<u32> = (0u32..)
        .zip(&cases)
        .filter(|&(_, &case)| {
            let mut seen = HashSet::new();
            let mut queue = vec![case];
            while let Some(at) = queue.pop() {
                if sites.contains(&at) {
                    return true;
                }
                if seen.insert(at)
                    && let Some(to) = next.get(&at)
                {
                    queue.extend(to.iter().filter(|target| (start..end).contains(*target)));
                }
            }
            false
        })
        .map(|(kind, _)| kind)
        .collect();
    let [separator] = kinds[..] else {
        return Err(format!("separator kind not unique ({} matches)", kinds.len()));
    };
    Ok(Rail { items: ptr, separator })
}

fn face(image: &Image) -> Result<usize, String> {
    let [(face, _)] = image.functions_at_column(RAIL_VIEW, 60)[..] else {
        return Err("rail icon face not unique".to_owned());
    };
    if image.arm64 {
        return Err("rail icon face takes a float, not called on arm64 yet".to_owned());
    }
    // The size is a float, which takes an argument slot on Windows and a vector register on System V.
    let count = if matches!(arguments::abi(image), Ok(arguments::Abi::Win64)) {
        7
    } else {
        6
    };
    arguments::forwards(image, face, count).map_err(|refusal| refusal.describe("rail icon face"))?;
    Ok(face)
}

fn badge_text(image: &Image) -> Result<usize, String> {
    let [(format, end)] = image.functions_at_column(BADGE_METRICS, 47)[..] else {
        return Err("badge count format not unique".to_owned());
    };
    if !image.arm64 {
        let (args, _) = abi(image);
        let code = image
            .read(format, end - format)
            .ok_or("badge count format outside image")?;
        Decoder::with_ip(64, code, format as u64, DecoderOptions::NONE)
            .into_iter()
            .find(|ins| {
                ins.code() == Code::Cmp_rm32_imm32
                    && ins.op0_kind() == OpKind::Register
                    && ins.op0_register().full_register() == args[1]
                    && ins.immediate32() == 1000
            })
            .ok_or("badge count format does not compare its count with 1000")?;
    }
    Ok(format)
}

fn fit(state: usize, index: usize, position: &str, tiles: usize) {
    let Some(list) = LIST.get() else {
        return;
    };
    // SAFETY: `state` is the rail state the hooked renderer was given, `list` was located in the host's code
    // for this layout, and the item is only written while the list's `RefCell` is not borrowed.
    unsafe {
        let rc = ((state + list.field) as *const usize).read_unaligned();
        if ((rc + BORROW) as *const isize).read_unaligned() != 0 {
            return;
        }
        let value = rc + VALUE;
        if ((value + list.kind) as *const u64).read_unaligned() != u64::MAX {
            return;
        }
        let ptr = ((value + list.items) as *const usize).read_unaligned();
        let len = ((value + list.items + 8) as *const usize).read_unaligned();
        if index >= len {
            return;
        }
        let tag = (ptr + index * ITEM + TAG) as *mut u32;
        let current = tag.read_unaligned();
        let slot = match position {
            "above" => 0,
            "below" => 1,
            _ => 2,
        };
        let offset_of: extern "C-unwind" fn(usize, usize) -> f64 = std::mem::transmute(list.offset_of);
        let height = || offset_of(state + list.field, index + 1) - offset_of(state + list.field, index);
        {
            let mut tags = TAGS.lock().unwrap_or_else(|e| e.into_inner());
            let (base, written, applied, retries) = &mut tags[slot];
            if current != *written {
                *base = current;
            }
            // The tag is the item's height in quarter pixels, a tile and its gap are 48.
            let want = base.saturating_add(tiles as u32 * 48 * 4);
            // The list can record the old height after this render, so check it on later ones. Tiles are
            // further apart than 16.
            if current != want {
                tag.write_unaligned(want);
                *written = want;
                *retries = 16;
            } else if *retries == 0 || (height() - *applied).abs() < 16.0 {
                return;
            } else {
                *retries -= 1;
            }
        }
        let remeasure: extern "C-unwind" fn(usize) = std::mem::transmute(list.remeasure);
        remeasure(state + list.field);
        // Reading an offset makes the list apply the rebuilt heights to the positions it draws.
        let now = height();
        TAGS.lock().unwrap_or_else(|e| e.into_inner())[slot].2 = now;
        // A notify during a frame is lost, so ask for the next render once this one is out.
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(500));
            let _ = crate::plugin_api::notifications::on_app(Gpui::notify_current_view);
        });
    }
}

fn on_server_list_click(arg: &'static str) {
    dispatch("equicord:extension-click", arg);
}

fn dispatch(event: &str, arg: &str) {
    let mut parts = arg.splitn(3, '\x1f');
    let (Some(slot), Some(owner), Some(id)) = (parts.next(), parts.next(), parts.next()) else {
        return;
    };
    let ctx = crate::plugin_api::extensions::live_context();
    let mut payload = json!({
        "slot": slot,
        "owner": owner,
        "id": id,
    });
    if ctx.channel_id != 0 {
        payload["channelId"] = json!(ctx.channel_id.to_string());
    }
    if ctx.guild_id != 0 {
        payload["guildId"] = json!(ctx.guild_id.to_string());
    }
    crate::bridge::dispatch_event(event, payload);
}

fn short_label(entry: &crate::plugin_api::extensions::ExtensionEntry, max_chars: usize) -> String {
    let raw = entry.meta["label"]
        .as_str()
        .or_else(|| entry.meta["text"].as_str())
        .or_else(|| entry.meta["tooltip"].as_str())
        .or_else(|| entry.meta["title"].as_str())
        .unwrap_or(&entry.id)
        .trim();
    if raw.is_empty() {
        entry.id.clone()
    } else if raw.chars().count() > max_chars {
        let mut s: String = raw.chars().take(max_chars.saturating_sub(1)).collect();
        s.push('…');
        s
    } else {
        raw.to_owned()
    }
}

fn on_server_list_right_click(arg: &'static str, _app: *mut c_void) {
    dispatch("equicord:extension-context", arg);
}

fn on_server_list_mouse_down(arg: &'static str, _app: *mut c_void) {
    dispatch("equicord:extension-mousedown", arg);
}

fn on_server_list_hover(key: u64, hovered: bool, _app: *mut c_void) {
    let arg = HOVER_ARGS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|args| args.get(&key).copied());
    let Some(arg) = arg else {
        return;
    };
    let event = if hovered {
        "equicord:extension-mouseenter"
    } else {
        "equicord:extension-mouseleave"
    };
    dispatch(event, arg);
}

fn wrap(out: *mut [u64; 4], position: &str, app: usize) -> usize {
    if out.is_null() || !gpui::is_ready() {
        return 0;
    }
    // SAFETY: `out` holds the initialized 32-byte `AnyElement` written by the hooked renderer.
    let orig = unsafe { *out };
    if orig[0] == 0 {
        return 0;
    }
    let mut entries = crate::plugin_api::extensions::visible_for_slot("server_list");
    entries.retain(|entry| entry.meta["position"].as_str().unwrap_or("above") == position);
    if entries.is_empty() {
        return 0;
    }
    let priority =
        |entry: &crate::plugin_api::extensions::ExtensionEntry| entry.meta["priority"].as_f64().unwrap_or(0.0);
    entries.sort_by(|a, b| priority(b).total_cmp(&priority(a)));

    let g = Gpui;
    let mut col = g.gap(g.flex_col(g.flex(g.div())), 8.0);
    if position != "below" {
        col = g.push_any(col, orig);
    }

    for entry in &entries {
        let owner = intern(&entry.owner);
        let id = intern(&entry.id);
        let arg = intern(&format!("server_list\x1f{owner}\x1f{id}"));
        let tooltip = match entry.meta["tooltip"].as_str().map(str::trim) {
            Some(tooltip) if !tooltip.is_empty() => intern(tooltip),
            _ => intern(&short_label(entry, 100)),
        };
        let selected = entry.meta["selected"].as_bool().unwrap_or(false);
        let unread = entry.meta["unread"].as_bool().unwrap_or(false);
        let (color, hover, bg) = Gpui::slot_icon_colors(&entry.meta);
        let bg = bg.or(Some([0.65, 0.08, 0.22, 0.72]));
        let icon = g.valid_icon(&entry.meta).map(intern);
        let image = entry.meta["imageUrl"]
            .as_str()
            .filter(|url| url.starts_with("https://"))
            .and_then(|url| {
                let mut images = IMAGES.lock().unwrap_or_else(|e| e.into_inner());
                let images = images.get_or_insert_with(HashMap::new);
                if let Some(&asset) = images.get(url) {
                    return asset;
                }
                images.insert(url.to_owned(), None);
                let url = url.to_owned();
                std::thread::spawn(move || {
                    let Some(bytes) = crate::plugin_api::badges::recognition::download(&url) else {
                        crate::log(&format!("server_list: could not download {url}"));
                        return;
                    };
                    let mut hasher = DefaultHasher::new();
                    url.hash(&mut hasher);
                    let asset = intern(&format!("equicord/server_list/{:x}", hasher.finish()));
                    crate::components::artwork::add(asset, Vec::leak(bytes));
                    IMAGES
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get_or_insert_with(HashMap::new)
                        .insert(url, Some(asset));
                });
                None
            });

        let tile = if entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
            let node = crate::components::settings::tabs::plugins::render_extension_node(
                &g,
                "server_list",
                owner,
                id,
                &entry.meta["node"],
            );
            g.slot_glyph_button(arg, tooltip, node, 40.0, 12.0, bg, on_server_list_click)
        } else if let Some(image) = image {
            let image = g.animated_cover_image(image, 40.0, 12.0, 0);
            g.slot_glyph_button(arg, tooltip, image, 40.0, 12.0, bg, on_server_list_click)
        } else if let (Some(icon), false) = (icon, entry.meta["showLabel"].as_bool().unwrap_or(false))
            && let (Some(&face), Some(glyph), true) = (FACE.get(), Gpui::icon_id(icon), app != 0)
        {
            let face = |id: &'static str, active: bool| {
                let mut element = [0u64; 4];
                // SAFETY: `face` is the rail's icon face with its argument count checked, `app` is the App of the
                // rail render this runs in and `id` is static. It writes an AnyElement to `element`.
                unsafe {
                    let build: extern "C" fn(*mut [u64; 4], *const u8, usize, u16, f32, bool, usize) =
                        std::mem::transmute(face);
                    build(&mut element, id.as_ptr(), id.len(), glyph, 20.0, active, app);
                }
                g.push_any(g.div(), element)
            };
            let mut area = g.group(face(arg, selected), FACE_GROUP);
            if !selected {
                let hover = g.style(face(intern(&format!("{arg}\x1fhover")), true), |style| {
                    style.put(style.layout.position, 1u8); // Absolute
                    style.px::<4>(style.layout.inset, 0.0);
                    style.put(style.layout.opacity, 1u32);
                    style.put(style.layout.opacity + 4, 0.0f32);
                });
                area = g.child(
                    area,
                    g.group_hover(hover, FACE_GROUP, |style| {
                        style.put(style.layout.opacity, 1u32);
                        style.put(style.layout.opacity + 4, 1.0f32);
                    }),
                );
            }
            g.child(area, g.cover_button(arg, tooltip, 2, on_server_list_click))
        } else if let (Some(icon), false) = (icon, entry.meta["showLabel"].as_bool().unwrap_or(false)) {
            g.slot_icon_button(
                arg,
                tooltip,
                icon,
                40.0,
                20.0,
                12.0,
                color,
                hover,
                bg,
                on_server_list_click,
            )
        } else {
            let label = intern(&short_label(entry, 12));
            let variant = Gpui::slot_button_variant(&entry.meta);
            g.button_for_icon(g.div(), arg, label, variant, 0, icon, on_server_list_click)
        };
        let mut tile = g.child(g.flex(g.div()), tile);
        if entry.meta["contextMenu"].as_bool().unwrap_or(false) {
            tile = g.attach_right_click(tile, arg, on_server_list_right_click);
        }
        tile = crate::plugin_api::button_menu::attach(
            &g,
            tile,
            entry,
            crate::plugin_api::button_menu::Placement::Right(40.0),
        );

        let badge = match &entry.meta["badge"] {
            serde_json::Value::Number(count) => count.as_u64().filter(|&count| count > 0).map(|count| {
                let count = u32::try_from(count).unwrap_or(u32::MAX);
                let text = match BADGE_TEXT.get() {
                    Some(&format) => {
                        let mut text = SharedString::new("");
                        // SAFETY: `format` is Phoenix's badge count format `fn(out, count, plus)`, which writes
                        // a SharedString to `text`.
                        unsafe {
                            #[cfg(not(target_arch = "aarch64"))]
                            {
                                let format: extern "C" fn(*mut SharedString, u32, bool) = std::mem::transmute(format);
                                format(&mut text, count, false);
                            }
                            #[cfg(target_arch = "aarch64")]
                            arm64::call_sret(
                                format,
                                (&mut text as *mut SharedString).cast(),
                                [count as usize, 0, 0, 0, 0, 0, 0, 0],
                            );
                        }
                        text
                    }
                    None if count < 1000 => SharedString::new(intern(&count.to_string())),
                    None => SharedString::new(intern(&format!("{}k+", (count / 1000).min(9)))),
                };
                let width = match count {
                    ..10 => 16.0,
                    10..100 => 22.0,
                    _ => 30.0,
                };
                (text, Some(width))
            }),
            serde_json::Value::String(text) if !text.is_empty() => Some((SharedString::new(intern(text)), None)),
            _ => None,
        };
        if let Some((badge, width)) = badge {
            let text = parse_color(entry.meta["badgeTextColor"].as_str(), [0.0, 0.0, 1.0, 1.0]);
            let badge = g.flex(g.text_shared(&badge, 11.0, 700.0, text));
            let color = parse_color(entry.meta["badgeColor"].as_str(), RED);
            let badge = g.style(badge, |style| {
                style.put(style.layout.position, 1u8); // Absolute
                style.px::<1>(style.layout.inset + 8, -4.0);
                style.px::<1>(style.layout.inset + 16, -4.0);
                match width {
                    Some(width) => {
                        style.px::<1>(style.layout.size, width);
                        style.px::<1>(style.layout.size + 8, 16.0);
                        style.put(style.layout.align_items, 4u8); // Center
                        style.put(style.layout.justify_content, 4u8); // Center
                    }
                    None => {
                        style.px::<1>(style.layout.padding + 8, 4.0);
                        style.px::<1>(style.layout.padding + 24, 4.0);
                    }
                }
                style.px::<4>(style.layout.corner_radii, 8.0);
                style.background(color);
            });
            tile = g.child(tile, badge);
        }
        if entry.meta["hover"].as_bool().unwrap_or(false) {
            let mut hasher = DefaultHasher::new();
            arg.hash(&mut hasher);
            let key = hasher.finish() | 1;
            HOVER_ARGS
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(key, arg);
            tile = g.attach_hover_id(tile, key, &HOVERED, on_server_list_hover);
        }
        if entry.meta["mouseDown"].as_bool().unwrap_or(false) {
            tile = g.attach_left_click(g.child(g.flex(g.div()), tile), arg, on_server_list_mouse_down);
        }

        let mut row = g.style(g.flex(g.div()), |style| {
            style.width(1.0);
            style.put(style.layout.justify_content, 4u8); // Center
        });
        if entry.meta["showPill"].as_bool().unwrap_or(true) {
            let height = if selected {
                40.0
            } else if unread {
                8.0
            } else {
                0.0
            };
            let mut pill = g.style(g.div(), |style| {
                style.put(style.layout.position, 1u8); // Absolute
                style.px::<1>(style.layout.inset, (40.0 - height) * 0.5);
                style.px::<1>(style.layout.inset + 24, 0.0);
                style.px::<1>(style.layout.size, 4.0);
                style.px::<1>(style.layout.size + 8, height);
                style.px::<4>(style.layout.corner_radii, 2.0);
                style.background([0.0, 0.0, 1.0, 1.0]);
            });
            if !selected {
                pill = g.group_hover(pill, "equicord-server-list", |style| {
                    style.px::<1>(style.layout.inset, 10.0);
                    style.px::<1>(style.layout.size + 8, 20.0);
                });
                row = g.group(row, "equicord-server-list");
            }
            row = g.child(row, pill);
        }
        col = g.child(col, g.child(row, tile));
    }
    if position == "below" {
        col = g.push_any(col, orig);
    }

    // SAFETY: `orig` was moved into `col`; `into_any` replaces `*out` with the wrapped `AnyElement`.
    g.into_any(col, out.cast());
    entries.len()
}

extern "C" fn eq_rail_item_post(out: *mut [u64; 4], index: usize, state: usize, app: usize, window: usize) {
    if gpui::is_ready() {
        Gpui::capture_rail_view(window as *mut c_void);
    }
    // Index 0 of the rail is Home.
    if index == 0 {
        let tiles = wrap(out, "above", app);
        fit(state, index, "above", tiles);
        return;
    }
    let Some(rail) = RAIL.get() else {
        return;
    };
    // SAFETY: `state` is the rail state the hooked renderer was given and `rail` was located in its bounds check.
    let first = unsafe {
        let ptr = ((state + rail.items) as *const usize).read_unaligned();
        let len = ((state + rail.items + 8) as *const usize).read_unaligned();
        index < len
            && (0..=index).find(|&i| ((ptr + i * RAIL_ITEM) as *const u32).read_unaligned() == rail.separator)
                == Some(index)
    };
    if first {
        let tiles = wrap(out, "in", app);
        fit(state, index, "in", tiles);
    }
}

extern "C" fn eq_rail_add_post(out: *mut [u64; 4], kind: u32, state: usize, index: usize, app: usize) {
    // The special item renderer switches on the item's u32 kind: 0xc is Add a Server.
    if kind == 0xc {
        let tiles = wrap(out, "below", app);
        fit(state, index, "below", tiles);
    }
}

#[cfg(target_arch = "aarch64")]
unsafe extern "C" {
    fn eq_rail_item_entry();
    fn eq_rail_add_entry();
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_rail_item_entry",
    ".p2align 2",
    "_eq_rail_item_entry:",
    "    stp x29, x30, [sp, #-48]!",
    "    mov x29, sp",
    "    stp x19, x20, [sp, #16]",
    "    stp x21, x22, [sp, #32]",
    "    mov x19, x8",
    "    mov x20, x1",
    "    mov x21, x0",
    "    mov x22, x5",
    "    adrp x16, {tramp}@PAGE",
    "    ldr x16, [x16, {tramp}@PAGEOFF]",
    "    blr x16",
    "    mov x0, x19",
    "    mov x1, x20",
    "    mov x2, x21",
    "    mov x3, xzr",
    "    mov x4, x22",
    "    bl {post}",
    "    ldp x21, x22, [sp, #32]",
    "    ldp x19, x20, [sp, #16]",
    "    ldp x29, x30, [sp], #48",
    "    ret",
    tramp = sym ITEM_TRAMP,
    post = sym eq_rail_item_post,
);

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_rail_add_entry",
    ".p2align 2",
    "_eq_rail_add_entry:",
    "    stp x29, x30, [sp, #-48]!",
    "    mov x29, sp",
    "    stp x19, x20, [sp, #16]",
    "    stp x21, x22, [sp, #32]",
    "    mov x19, x8",
    "    mov x21, x0",
    "    mov x22, x1",
    "    mov w20, #0",
    "    cbz x2, 1f",
    "    cmp x2, #0x10000",
    "    b.lo 1f",
    "    ldr w20, [x2]",
    "1:",
    "    adrp x16, {tramp}@PAGE",
    "    ldr x16, [x16, {tramp}@PAGEOFF]",
    "    blr x16",
    "    mov x0, x19",
    "    mov w1, w20",
    "    mov x2, x21",
    "    mov x3, x22",
    "    mov x4, xzr",
    "    bl {post}",
    "    ldp x21, x22, [sp, #32]",
    "    ldp x19, x20, [sp, #16]",
    "    ldp x29, x30, [sp], #48",
    "    ret",
    tramp = sym ADD_TRAMP,
    post = sym eq_rail_add_post,
);

#[cfg(target_arch = "x86_64")]
type Item = extern "C-unwind" fn(*mut [u64; 4], usize, usize, usize, usize, usize, usize, usize) -> *mut [u64; 4];

#[cfg(target_arch = "x86_64")]
#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn item_detour(
    out: *mut [u64; 4],
    state: usize,
    index: usize,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
) -> *mut [u64; 4] {
    // SAFETY: set before the entry is patched.
    let original: Item = unsafe { std::mem::transmute(ITEM_TRAMP.load(Ordering::Acquire)) };
    original(out, state, index, a, b, c, d, e);
    // SAFETY: the last argument is the renderer's `&mut Context`, which starts with the App.
    let app = unsafe { (e as *const usize).read() };
    eq_rail_item_post(out, index, state, app, d);
    out
}

#[cfg(target_arch = "x86_64")]
type Add = extern "C-unwind" fn(*mut [u64; 4], usize, usize, *const u32, usize, usize) -> *mut [u64; 4];

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn add_detour(
    out: *mut [u64; 4],
    state: usize,
    index: usize,
    item: *const u32,
    c: usize,
    d: usize,
) -> *mut [u64; 4] {
    let kind = if item.is_null() || (item as usize) < 0x10000 {
        0
    } else {
        // SAFETY: `item` is the rail item the renderer switches on, read before the renderer takes it.
        unsafe { item.read_unaligned() }
    };
    // SAFETY: set before the entry is patched.
    let original: Add = unsafe { std::mem::transmute(ADD_TRAMP.load(Ordering::Acquire)) };
    original(out, state, index, item, c, d);
    // SAFETY: the last argument is the renderer's `&mut Context`, which starts with the App.
    let app = unsafe { (d as *const usize).read() };
    eq_rail_add_post(out, kind, state, index, app);
    out
}

pub fn install(image: &Image) -> String {
    use crate::utils::hook::Hook;
    #[cfg(target_arch = "aarch64")]
    let detours = [
        eq_rail_item_entry as *const () as usize,
        eq_rail_add_entry as *const () as usize,
    ];
    #[cfg(target_arch = "x86_64")]
    let detours = [item_detour as *const () as usize, add_detour as *const () as usize];
    let mut status = Vec::new();
    match list(image) {
        Ok(found) => {
            status.push(format!(
                "fits the rail list through {:#x}",
                found.remeasure - image.base
            ));
            let _ = LIST.set(found);
        }
        Err(err) => status.push(format!("rail list fit: {err}")),
    }
    match rail(image) {
        Ok(found) => {
            let _ = RAIL.set(found);
        }
        Err(err) => status.push(format!("rail separator: {err}")),
    }
    match face(image) {
        Ok(found) => {
            status.push(format!(
                "draws icon tiles with the rail face at {:#x}",
                found - image.base
            ));
            let _ = FACE.set(found);
        }
        Err(err) => status.push(format!("icon face: {err}")),
    }
    match badge_text(image) {
        Ok(found) => {
            let _ = BADGE_TEXT.set(found);
        }
        Err(err) => status.push(format!("badge count: {err}")),
    }
    for (name, anchor, count, detour, trampoline) in [
        (
            "rail item renderer",
            b"rail-home".as_slice(),
            ITEM_ARGUMENTS,
            detours[0],
            &ITEM_TRAMP,
        ),
        (
            "add button",
            b"rail-add-menu".as_slice(),
            ADD_ARGUMENTS,
            detours[1],
            &ADD_TRAMP,
        ),
    ] {
        let target = match entry(image, anchor, count) {
            Ok(target) => target,
            Err(err) => {
                status.push(format!("{name}: {err}"));
                continue;
            }
        };
        // SAFETY: both are guild rail renderers that write an `AnyElement` to their sret. On x86 `forwards`
        // checked that they take no argument the detour drops.
        match unsafe { Hook::install(target, detour, trampoline) } {
            Ok(hook) => {
                std::mem::forget(hook);
                status.push(format!("hooked the {name} at {:#x}", target - image.base));
            }
            Err(err) => status.push(format!("{name}: hook install failed at {target:#x}: {err}")),
        }
    }
    format!("server_list: {}", status.join(", "))
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Address, Index, Offset, Pins};

    #[test]
    fn locates_server_list_hook() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let mut pins = Pins::open(&image, "server_list");
            let found = |anchor, count| {
                super::entry(&image, anchor, count)
                    .ok()
                    .map(|at| Address(at - image.base))
            };
            pins.pin("item_renderer", found(b"rail-home", super::ITEM_ARGUMENTS));
            pins.pin("renderer", found(b"rail-add-menu", super::ADD_ARGUMENTS));
            let list = super::list(&image).ok();
            pins.pin("list_offset", list.map(|list| Offset(list.field)));
            pins.pin("items_kind_offset", list.map(|list| Offset(list.kind)));
            pins.pin("items_offset", list.map(|list| Offset(list.items)));
            pins.pin("remeasure", list.map(|list| Address(list.remeasure - image.base)));
            pins.pin("offset_of", list.map(|list| Address(list.offset_of - image.base)));
            let rail = super::rail(&image).ok();
            pins.pin("rail_items_offset", rail.map(|rail| Offset(rail.items)));
            pins.pin("separator_kind", rail.map(|rail| Index(rail.separator as usize)));
            pins.pin("icon_face", super::face(&image).ok().map(|at| Address(at - image.base)));
            pins.pin(
                "badge_count_format",
                super::badge_text(&image).ok().map(|at| Address(at - image.base)),
            );
        }
    }
}
