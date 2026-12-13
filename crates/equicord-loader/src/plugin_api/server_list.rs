//! `equicord.ui.serverList` in the guild rail. Items go under Home (`position: "above"`) through the
//! rail's item renderer, the only function that loads `"rail-home"`, and over "Add a Server"
//! (`position: "below"`) through the only function that loads `"rail-add-menu"`.

use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::atomic::AtomicUsize;
#[cfg(target_arch = "x86_64")]
use std::sync::atomic::Ordering;
use std::sync::{Mutex, OnceLock};

use iced_x86::{Code, Decoder, DecoderOptions, InstructionInfoFactory, Mnemonic, OpAccess, OpKind, Register};
use serde_json::json;

use crate::components::gpui::locate::{abi, branch_target};
use crate::components::gpui::{self, Gpui};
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

#[derive(Clone, Copy)]
struct List {
    field: usize,
    kind: usize,
    items: usize,
    remeasure: usize,
    offset_of: usize,
}

static LIST: OnceLock<List> = OnceLock::new();
static TAGS: Mutex<[(u32, u32); 2]> = Mutex::new([(0, 0); 2]);

static INTERNED: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);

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
        {
            let mut tags = TAGS.lock().unwrap_or_else(|e| e.into_inner());
            let (base, written) = &mut tags[usize::from(position == "below")];
            if current != *written {
                *base = current;
            }
            // The tag is the item's height in quarter pixels, a tile and its gap are 48.
            let want = base.saturating_add(tiles as u32 * 48 * 4);
            if current == want {
                return;
            }
            tag.write_unaligned(want);
            *written = want;
        }
        let remeasure: extern "C-unwind" fn(usize) = std::mem::transmute(list.remeasure);
        remeasure(state + list.field);
        // Reading an offset makes the list apply the rebuilt heights to the positions it draws.
        let offset_of: extern "C-unwind" fn(usize, usize) -> f64 = std::mem::transmute(list.offset_of);
        offset_of(state + list.field, index + 1);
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

fn wrap(out: *mut [u64; 4], position: &str) -> usize {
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
    if position == "above" {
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

        let tile = if entry.meta.get("node").is_some_and(serde_json::Value::is_object) {
            let node = crate::components::settings::tabs::plugins::render_extension_node(
                &g,
                "server_list",
                owner,
                id,
                &entry.meta["node"],
            );
            g.slot_glyph_button(arg, tooltip, node, 40.0, 12.0, bg, on_server_list_click)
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

        let badge = match &entry.meta["badge"] {
            serde_json::Value::Number(count) => count.as_u64().filter(|&count| count > 0).map(|count| {
                if count > 999 {
                    format!("{}k+", count / 1000)
                } else {
                    count.to_string()
                }
            }),
            serde_json::Value::String(text) if !text.is_empty() => Some(text.clone()),
            _ => None,
        };
        if let Some(badge) = badge {
            let badge = g.text(intern(&badge), 11.0, 700.0, [0.0, 0.0, 1.0, 1.0]);
            let color = parse_color(entry.meta["badgeColor"].as_str(), RED);
            let badge = g.style(badge, |style| {
                style.put(style.layout.position, 1u8); // Absolute
                style.px::<1>(style.layout.inset + 8, -4.0);
                style.px::<1>(style.layout.inset + 16, -4.0);
                style.px::<1>(style.layout.padding + 8, 4.0);
                style.px::<1>(style.layout.padding + 24, 4.0);
                style.px::<4>(style.layout.corner_radii, 8.0);
                style.background(color);
            });
            tile = g.child(tile, badge);
        }

        let mut row = g.style(g.flex(g.div()), |style| {
            style.width(1.0);
            style.put(style.layout.justify_content, 4u8); // Center
        });
        if selected || unread {
            let height = if selected { 40.0 } else { 8.0 };
            let pill = g.style(g.div(), |style| {
                style.put(style.layout.position, 1u8); // Absolute
                style.px::<1>(style.layout.inset, (40.0 - height) * 0.5);
                style.px::<1>(style.layout.inset + 24, 0.0);
                style.px::<1>(style.layout.size, 4.0);
                style.px::<1>(style.layout.size + 8, height);
                style.px::<4>(style.layout.corner_radii, 2.0);
                style.background([0.0, 0.0, 1.0, 1.0]);
            });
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

extern "C" fn eq_rail_item_post(out: *mut [u64; 4], index: usize, state: usize) {
    // Index 0 of the rail is Home.
    if index == 0 {
        let tiles = wrap(out, "above");
        fit(state, index, "above", tiles);
    }
}

extern "C" fn eq_rail_add_post(out: *mut [u64; 4], kind: u32, state: usize, index: usize) {
    // The special item renderer switches on the item's u32 kind: 0xc is Add a Server.
    if kind == 0xc {
        let tiles = wrap(out, "below");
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
    "    str x21, [sp, #32]",
    "    mov x19, x8",
    "    mov x20, x1",
    "    mov x21, x0",
    "    adrp x16, {tramp}@PAGE",
    "    ldr x16, [x16, {tramp}@PAGEOFF]",
    "    blr x16",
    "    mov x0, x19",
    "    mov x1, x20",
    "    mov x2, x21",
    "    bl {post}",
    "    ldr x21, [sp, #32]",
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
    eq_rail_item_post(out, index, state);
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
    eq_rail_add_post(out, kind, state, index);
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
    use crate::utils::pins::{Address, Offset, Pins};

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
        }
    }
}
