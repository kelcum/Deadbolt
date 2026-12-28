//! Plugin media tabs in the native composer expression picker.

#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "expression_mana.rs"]
mod mana;

use std::{
    cell::Cell,
    ffi::c_void,
    ops::ControlFlow,
    sync::{
        OnceLock,
        atomic::{AtomicBool, AtomicU8, AtomicU64, AtomicUsize, Ordering::Relaxed},
    },
};

use iced_x86::{Code, Decoder, DecoderOptions, Instruction, Mnemonic, Register};
use serde_json::{Value, json};

use crate::{
    components::gpui::{self, Div, Gpui, Places},
    plugin_api::extensions::{self, ExtensionEntry},
    utils::{
        arguments,
        flow::{self, Holder},
        hook::{Hook, replace_direct_call},
        image::Image,
    },
};

#[path = "expression_video.rs"]
mod video;
pub(super) use video::preview as video_preview;

const SLOT: &str = "expression_picker";
const OPEN: &str = "open";
const GALLERY_SCROLL: &str = "equicord-expression-favorites";
const GALLERY_HEIGHT: f32 = 360.0;
const GRID_WIDTH: f32 = 456.0;
const COMPACT_GRID_WIDTH: f32 = 368.0;
const TILE_GAP: f32 = 6.0;
const SECTION_GAP: f32 = 12.0;
const LABEL_HEIGHT: f32 = 16.0;
const GROUPS: [(&str, &str); 3] = [("emoji", "Emoji"), ("sticker", "Stickers"), ("gif", "GIFs")];
static FILTER_IDS: Places<{ GROUPS.len() }> = Places::new();
const TEXT: [f32; 4] = [0.0, 0.0, 0.96, 1.0];
const MUTED: [f32; 4] = [0.0, 0.0, 0.75, 1.0];
const SURFACE: [f32; 4] = [0.0, 0.0, 1.0, 0.08];

type BuildTabs = unsafe extern "C-unwind" fn(*mut [u64; 4], *mut Div) -> *mut [u64; 4];
type AppendPanel = unsafe extern "C-unwind" fn(*mut c_void, *mut [u64; 4]) -> *mut c_void;
type NestedPanel = unsafe extern "C-unwind" fn(*mut c_void, *mut c_void, *mut [u64; 4]) -> *mut c_void;
type Root = unsafe extern "C-unwind" fn(usize, usize, usize, *mut c_void, *const *mut c_void) -> usize;

static TABS: OnceLock<BuildTabs> = OnceLock::new();
static PANEL: OnceLock<AppendPanel> = OnceLock::new();
static NESTED_PANEL: OnceLock<NestedPanel> = OnceLock::new();
static ROOT: OnceLock<Root> = OnceLock::new();
type StockClick = unsafe extern "C-unwind" fn(usize, usize, usize, *mut c_void);
static STOCK_CLICK: AtomicUsize = AtomicUsize::new(0);
static TRACE_PICKER: AtomicBool = AtomicBool::new(false);
static COMPACT_PANEL: OnceLock<CompactPanel> = OnceLock::new();
type CompactPanel = unsafe extern "C-unwind" fn(*mut Div, *mut Div, *mut [u64; 4]) -> *mut Div;
static COMPACT_CLICK: AtomicUsize = AtomicUsize::new(0);
static TRACED_PICKER_STAGES: AtomicU8 = AtomicU8::new(0);

fn trace_picker(stage: u8, name: &str) {
    if TRACE_PICKER.load(Relaxed) && TRACED_PICKER_STAGES.fetch_or(stage, Relaxed) & stage == 0 {
        crate::log(&format!(
            "expression_picker: {name} reached, scoped={}, visible={}, ready={}",
            IN_PICKER.get(),
            extensions::has_visible_slot(SLOT),
            gpui::is_ready(),
        ));
    }
}

static READY: AtomicBool = AtomicBool::new(false);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static VIEW: AtomicU64 = AtomicU64::new(0);
static HOVERED: AtomicU64 = AtomicU64::new(0);
static FILTERS: AtomicU8 = AtomicU8::new(0b111);
type StickerPreview = unsafe extern "C-unwind" fn(
    *mut [u64; 4],
    *const u8,
    usize,
    u64,
    u8,
    f32,
    u8,
    *mut c_void,
    *mut c_void,
) -> *mut [u64; 4];
type StickerContext = unsafe extern "C-unwind" fn(*mut c_void, *mut c_void) -> *const [u64; 7];
struct StickerTools {
    render: StickerPreview,
    context: StickerContext,
}
static STICKER_PREVIEW: OnceLock<StickerTools> = OnceLock::new();

thread_local! {
    static IN_PICKER: Cell<bool> = const { Cell::new(false) };
    static RENDER_CONTEXT: Cell<(*mut c_void, *mut c_void)> = const {
        Cell::new((std::ptr::null_mut(), std::ptr::null_mut()))
    };
}

#[derive(Debug)]
struct Routes {
    tabs: (usize, usize),
    panel: (usize, usize),
    nested: bool,
    root: usize,
    root_sites: Vec<usize>,
    stock_click: usize,
    compact_tabs: (usize, usize),
    compact_panel: (usize, usize),
    compact_click: usize,
}

fn references(image: &Image, marker: &[u8]) -> Vec<usize> {
    image
        .find(marker)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect()
}

fn code(image: &Image, start: usize) -> Result<Vec<Instruction>, String> {
    let (_, end) = image.function_bounds(start).ok_or("renderer bounds unavailable")?;
    let bytes = image.read(start, end - start).ok_or("renderer is outside the image")?;
    Ok(Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
        .into_iter()
        .collect())
}

fn one<T>(mut matches: impl Iterator<Item = T>, reason: &'static str) -> Result<T, String> {
    let first = matches.next().ok_or(reason)?;
    if matches.next().is_some() {
        return Err(reason.into());
    }
    Ok(first)
}

fn call(ins: &Instruction) -> Option<(usize, usize)> {
    (ins.code() == Code::Call_rel32_64).then(|| (ins.ip() as usize, ins.near_branch_target() as usize))
}

fn copies_div(instructions: &[Instruction], register: Register) -> bool {
    instructions.iter().any(|ins| {
        ins.code() == Code::Mov_r32_imm32
            && ins.op0_register() == register
            && ins.immediate32() as usize == size_of::<Div>()
    })
}

fn locate_stock_click(image: &Image, builders: impl IntoIterator<Item = usize>) -> Result<usize, String> {
    let word = |at| image.read(at, 8)?.try_into().ok().map(u64::from_le_bytes);
    let mut candidates = std::collections::BTreeSet::new();
    for target in builders {
        let Ok(builder) = code(image, target) else { continue };
        for pair in builder.windows(2) {
            let [address, store] = pair else { continue };
            if address.mnemonic() != Mnemonic::Lea
                || !address.is_ip_rel_memory_operand()
                || store.code() != Code::Mov_rm64_r64
                || store.op1_register() != address.op0_register()
                || store.memory_base() == Register::RBP
                || store.memory_base() == Register::RSP
            {
                continue;
            }
            let at = address.ip_rel_memory_address() as usize;
            if word(at + 8) != Some(48) || word(at + 16) != Some(8) {
                continue;
            }
            let Some(callback) = word(at + 32) else { continue };
            if word(at + 40) != Some(callback) {
                continue;
            }
            let callback = callback as usize;
            if image.function_start(callback) == Some(callback)
                && arguments::forwards(image, callback, 4).is_ok()
                && word(at + 24).is_some_and(|once| {
                    let (Ok(once), Ok(handler)) = (code(image, once as usize), code(image, callback)) else {
                        return false;
                    };
                    let Some((_, handler_call)) =
                        one(handler.iter().filter_map(call), "stock tab dispatcher not unique").ok()
                    else {
                        return false;
                    };
                    let literal = |instruction: &Instruction| {
                        (instruction.mnemonic() == Mnemonic::Lea && instruction.is_ip_rel_memory_operand())
                            .then(|| instruction.ip_rel_memory_address())
                    };
                    once.iter().filter_map(call).any(|(_, target)| target == callback)
                        || once.iter().filter_map(call).any(|(_, target)| target == handler_call)
                            && handler
                                .iter()
                                .filter_map(literal)
                                .any(|location| once.iter().filter_map(literal).any(|candidate| candidate == location))
                })
            {
                candidates.insert(callback);
            }
        }
    }
    one(candidates.into_iter(), "native expression tab click unavailable")
}

fn locate_panel_child(
    image: &Image,
    panel: &[Instruction],
    anchor: usize,
    handle: usize,
) -> Result<(usize, usize), String> {
    let basics = gpui::locate::basics(image)?;
    one(
        panel.iter().enumerate().filter_map(|(at, ins)| {
            let site = call(ins)?;
            if !(anchor..handle).contains(&site.0) {
                return None;
            }
            let wrapper = code(image, site.1).ok()?;
            if !copies_div(&wrapper, Register::R8D) {
                return None;
            }
            let calls: Vec<_> = wrapper.iter().filter_map(call).collect();
            let [(_, copy), (_, child_push), ..] = calls.as_slice() else {
                return None;
            };
            let mut child = Decoder::with_ip(
                64,
                image.read(*child_push, 16)?,
                *child_push as u64,
                DecoderOptions::NONE,
            );
            let offset = child.decode();
            let tail = child.decode();
            if offset.mnemonic() != Mnemonic::Add
                || offset.op0_register() != Register::RCX
                || offset.immediate(1) as usize != basics.children
                || tail.mnemonic() != Mnemonic::Jmp
                || tail.near_branch_target() as usize != basics.push
            {
                return None;
            }
            let copy: Vec<_> = Decoder::with_ip(64, image.read(*copy, 32)?, *copy as u64, DecoderOptions::NONE)
                .into_iter()
                .take_while(|ins| ins.mnemonic() != Mnemonic::Ret)
                .collect();
            let consumes_child = wrapper.iter().take(14).any(|ins| {
                ins.mnemonic() == Mnemonic::Mov
                    && ins.op0_register() == Register::RDX
                    && ins.op1_register() == Register::R8
            }) && [0, 16].into_iter().all(|offset| {
                copy.iter().any(|ins| {
                    ins.mnemonic() == Mnemonic::Movups
                        && ins.op1_kind() == iced_x86::OpKind::Memory
                        && ins.memory_base() == Register::RDX
                        && ins.memory_displacement64() == offset
                }) && copy.iter().any(|ins| {
                    ins.mnemonic() == Mnemonic::Movups
                        && ins.op0_kind() == iced_x86::OpKind::Memory
                        && ins.memory_base() == Register::RCX
                        && ins.memory_displacement64() == offset
                })
            });
            let setup = &panel[at.saturating_sub(12)..at];
            let moves_child = setup.iter().any(|ins| {
                ins.mnemonic() == Mnemonic::Lea
                    && ins.op0_register() == Register::R8
                    && ins.memory_base() == Register::RBP
            }) && [0, 16].into_iter().all(|offset| {
                setup.iter().any(|ins| {
                    ins.mnemonic() == Mnemonic::Movaps
                        && ins.op0_kind() == iced_x86::OpKind::Memory
                        && ins.memory_base() == Register::R8
                        && ins.memory_displacement64() == offset
                })
            });
            (consumes_child && moves_child && arguments::forwards(image, site.1, 3).is_ok()).then_some(site)
        }),
        "expression panel child append unavailable",
    )
}

fn locate(image: &Image) -> Result<Routes, String> {
    let background = references(image, b"expression-picker-refresh-tab-bg");
    let text = references(image, b"expression-picker-refresh-tab-text");
    let navigation: std::collections::BTreeSet<_> = references(image, b"expression-picker-nav")
        .into_iter()
        .filter_map(|site| image.function_bounds(site))
        .filter(|&(start, end)| {
            background.iter().any(|site| (start..end).contains(site))
                && text.iter().any(|site| (start..end).contains(site))
        })
        .map(|(start, _)| start)
        .collect();
    let nav = one(navigation.into_iter(), "refreshed expression navigation unavailable")?;
    let direct_target = |target| {
        image
            .read(target, 5)
            .map(|bytes| Decoder::with_ip(64, bytes, target as u64, DecoderOptions::NONE).decode())
            .filter(|entry| entry.code() == Code::Jmp_rel32_64)
            .map_or(target, |entry| entry.near_branch_target() as usize)
    };
    let is_div_conversion = |target| {
        let target = direct_target(target);
        let Ok(body) = code(image, target) else { return false };
        copies_div(&body, Register::R8D)
            && body.windows(4).any(|stores| {
                let [value, arena, vtable, store] = stores else {
                    return false;
                };
                let out = value.memory_base();
                value.code() == Code::Mov_rm64_r64
                    && value.op0_kind() == iced_x86::OpKind::Memory
                    && value.memory_displacement64() == 0
                    && arena.code() == Code::Mov_rm64_r64
                    && arena.memory_base() == out
                    && arena.memory_displacement64() == 8
                    && vtable.mnemonic() == Mnemonic::Lea
                    && vtable.is_ip_rel_memory_operand()
                    && store.code() == Code::Mov_rm64_r64
                    && store.memory_base() == out
                    && store.memory_displacement64() == 16
                    && store.op1_register() == vtable.op0_register()
            })
    };
    let nav_id = one(
        references(image, b"expression-picker-nav")
            .into_iter()
            .filter(|&site| image.function_start(site) == Some(nav)),
        "refreshed expression navigation id unavailable",
    )?;
    let tabs = one(
        code(image, nav)?.windows(3).filter_map(|block| {
            let [first, second, branch] = block else { return None };
            let site = call(branch)?;
            (site.0 > nav_id
                && [first, second].iter().any(|row| {
                    row.mnemonic() == Mnemonic::Lea
                        && row.op0_register() == Register::RDX
                        && row.memory_base() == Register::RBP
                })
                && is_div_conversion(site.1))
            .then_some(site)
        }),
        "refreshed expression navigation Div conversion unavailable",
    )?;

    let calls_from = |entry| {
        code(image, entry)
            .unwrap_or_default()
            .iter()
            .filter_map(call)
            .map(|(_, target)| target)
            .collect::<Vec<_>>()
    };
    let stock_click = locate_stock_click(image, calls_from(nav))?;
    let nav_thunk = one(
        image
            .call_refs(nav)
            .into_iter()
            .filter_map(|site| image.function_start(site)),
        "expression tab caller unavailable",
    )?;
    let (panel_fn, anchor) = one(
        references(image, b"expression-picker-panel")
            .into_iter()
            .filter_map(|site| {
                let start = image.function_start(site)?;
                (start == nav_thunk || calls_from(start).contains(&nav_thunk)).then_some((start, site))
            }),
        "composer expression panel unavailable",
    )?;
    // The panel moves its selected content's AnyElement into a layout wrapper.
    let panel_code = code(image, panel_fn)?;
    let panel = one(
        panel_code.iter().enumerate().filter_map(|(at, branch)| {
            let site = call(branch)?;
            if site.0 <= anchor {
                return None;
            }
            let before = &panel_code[..at];
            let out = |ins: &Instruction, reg| {
                ins.mnemonic() == Mnemonic::Lea && ins.op0_register() == reg && ins.memory_base() == Register::RBP
            };
            let nested = out(before.last()?, Register::RDX);
            let input_reg = if nested { Register::R8 } else { Register::RDX };
            let (output, args) = before[..at - usize::from(nested)].split_last()?;
            let end = args.iter().rposition(|ins| {
                !matches!(ins.code(), Code::Mov_rm8_imm8 | Code::Mov_rm8_r8) || ins.memory_base() != Register::RBP
            })?;
            let [.., first, second, input, high, low] = &args[..=end] else {
                return None;
            };
            let load = |ins: &Instruction| {
                matches!(ins.code(), Code::Movups_xmm_xmmm128 | Code::Movdqu_xmm_xmmm128)
                    && ins.memory_base() == Register::RBP
            };
            let store = |ins: &Instruction, register, offset| {
                matches!(ins.code(), Code::Movaps_xmmm128_xmm | Code::Movdqa_xmmm128_xmm)
                    && ins.memory_base() == input_reg
                    && ins.op1_register() == register
                    && ins.memory_displacement64() == offset
            };
            if !load(first)
                || !load(second)
                || second.memory_displacement64() != first.memory_displacement64().wrapping_add(16)
                || !out(input, input_reg)
                || !store(high, second.op0_register(), 16)
                || !store(low, first.op0_register(), 0)
                || !out(output, Register::RCX)
            {
                return None;
            }
            if nested {
                let tail = &panel_code[at + 1..];
                let next = tail.iter().take(12).position(|ins| call(ins).is_some())?;
                let child = tail[..next].last()?;
                if !out(child, Register::R8) || child.memory_displacement64() != output.memory_displacement64() {
                    return None;
                }
            }
            let wrapper = code(image, site.1).ok()?;
            if nested
                && !wrapper.iter().take_while(|ins| call(ins).is_none()).any(|ins| {
                    ins.mnemonic() == Mnemonic::Mov
                        && ins.op0_register() == Register::RDX
                        && ins.op1_register() == Register::R8
                })
            {
                return None;
            }
            let copy = wrapper.iter().find_map(call)?.1;
            let copy: Vec<_> = Decoder::with_ip(64, image.read(copy, 32)?, copy as u64, DecoderOptions::NONE)
                .into_iter()
                .take_while(|ins| ins.mnemonic() != Mnemonic::Ret)
                .collect();
            [0, 16]
                .iter()
                .all(|&offset| {
                    copy.iter().any(|ins| {
                        ins.code() == Code::Movups_xmm_xmmm128
                            && ins.memory_base() == Register::RDX
                            && ins.memory_displacement64() == offset
                    }) && copy.iter().any(|ins| {
                        ins.code() == Code::Movups_xmmm128_xmm
                            && ins.memory_base() == Register::RCX
                            && ins.memory_displacement64() == offset
                    })
                })
                .then_some((site, nested))
        }),
        "expression panel content wrapper unavailable",
    );
    let (panel, nested) = match panel {
        Ok(panel) => panel,
        Err(_) => {
            let handle = references(image, b"expression-picker-height-handle")
                .into_iter()
                .filter(|&site| site > anchor && image.function_start(site) == Some(panel_fn))
                .min()
                .ok_or("expression panel resize handle unavailable")?;
            (locate_panel_child(image, &panel_code, anchor, handle)?, true)
        }
    };

    // Canary can render either navigation layout under the same picker root.
    let compact_navs: std::collections::BTreeSet<_> =
        references(image, b"expression-picker-tabsExpression Picker Categories")
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .filter(|&entry| entry != nav)
            .collect();
    let nav_ids: std::collections::BTreeSet<_> = references(image, b"expression-picker-nav")
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .filter(|&entry| entry != nav)
        .collect();
    // Newer builds inline the compact navigation into the caller that names it.
    let (compact_thunk, compact_nav, compact_tabs) = one(
        nav_ids.into_iter().filter_map(|entry| {
            let compact_nav = match compact_navs.contains(&entry) {
                true => entry,
                false => one(
                    calls_from(entry)
                        .into_iter()
                        .filter(|target| compact_navs.contains(target)),
                    "",
                )
                .ok()?,
            };
            let compact_tabs = one(
                code(image, compact_nav)
                    .ok()?
                    .iter()
                    .filter_map(call)
                    .filter(|&(_, target)| target == tabs.1),
                "",
            )
            .ok()?;
            Some((entry, compact_nav, compact_tabs))
        }),
        "compact expression navigation unavailable",
    )?;
    let (compact_nav_site, compact_panel_fn) = one(
        image
            .call_refs(compact_thunk)
            .into_iter()
            .filter_map(|site| Some((site, image.function_start(site)?))),
        "compact expression panel unavailable",
    )?;
    let root_fn = one(
        image
            .call_refs(compact_panel_fn)
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .filter(|&entry| {
                let callees = calls_from(entry);
                callees.contains(&panel_fn) || callees.into_iter().any(|target| calls_from(target).contains(&panel_fn))
            }),
        "expression picker root unavailable",
    )?;
    let compact_panel = one(
        code(image, compact_panel_fn)?
            .iter()
            .filter_map(call)
            .filter(|&(site, target)| {
                if site <= compact_nav_site {
                    return false;
                }
                let Ok(body) = code(image, target) else { return false };
                let Some((_, copy)) = body.iter().find_map(call) else {
                    return false;
                };
                let Some(bytes) = image.read(copy, 32) else {
                    return false;
                };
                let mut copy = Decoder::with_ip(64, bytes, copy as u64, DecoderOptions::NONE);
                let mut words = [false; 2];
                for ins in (&mut copy)
                    .into_iter()
                    .take_while(|ins| ins.mnemonic() != Mnemonic::Ret)
                {
                    if ins.code() == Code::Movups_xmm_xmmm128 && ins.memory_base() == Register::RDX {
                        match ins.memory_displacement64() {
                            0 => words[0] = true,
                            16 => words[1] = true,
                            _ => {}
                        }
                    }
                }
                words == [true, true]
                    && copies_div(&body, Register::R8D)
                    && body.iter().any(|ins| {
                        ins.code() == Code::Mov_rm64_r64
                            && ins.op0_register() == Register::RDX
                            && ins.op1_register() == Register::R8
                    })
            }),
        "compact expression panel append unavailable",
    )?;
    let collectors: std::collections::BTreeSet<_> = calls_from(compact_nav)
        .into_iter()
        .flat_map(|entry| std::iter::once(entry).chain(calls_from(entry)))
        .filter(|&entry| {
            code(image, entry).is_ok_and(|body| {
                body.windows(4).any(|ops| {
                    let [count, .., copy] = ops else { return false };
                    count.code() == Code::Mov_r32_imm32
                        && count.op0_register() == Register::ECX
                        && [11, 12].contains(&count.immediate32())
                        && [Register::RDI, Register::RSI]
                            .iter()
                            .all(|&register| ops[1..3].iter().any(|ins| ins.op0_register() == register))
                        && copy.mnemonic() == Mnemonic::Movsq
                        && copy.has_rep_prefix()
                })
            })
        })
        .collect();
    if collectors.is_empty() {
        return Err("compact expression tab list collector unavailable".into());
    }
    let compact_click = locate_stock_click(image, collectors.into_iter().flat_map(calls_from).flat_map(calls_from))?;
    arguments::forwards(image, compact_panel.1, 3).map_err(|err| err.describe("compact panel"))?;
    let root_sites = root_sites(image, root_fn).ok_or("expression picker root caller unavailable")?;
    for (target, count, name) in [
        (direct_target(tabs.1), 2, "tabs"),
        (panel.1, if nested { 3 } else { 2 }, "panel"),
        (root_fn, 5, "root"),
    ] {
        arguments::forwards(image, target, count).map_err(|err| err.describe(name))?;
    }
    Ok(Routes {
        tabs,
        panel,
        nested,
        root: root_fn,
        root_sites,
        stock_click,
        compact_tabs,
        compact_panel,
        compact_click,
    })
}

fn root_sites(image: &Image, root: usize) -> Option<Vec<usize>> {
    let sites = image.call_refs(root);
    if sites.len() == 1 {
        return Some(sites);
    }
    let &[first, second] = &sites[..] else { return None };
    [(first, second), (second, first)]
        .into_iter()
        .find_map(|(direct, wrapped)| {
            let (wrapper, end) = image.function_bounds(wrapped)?;
            let forwards = flow::walk_with_output(image, wrapper, end, |insn, state| {
                if insn.at != wrapped {
                    return ControlFlow::Continue(());
                }
                let captured = (0..3).all(|index| {
                    state.argument(index + 1)
                        == flow::Value::Loaded {
                            from: Holder::Argument(2),
                            offset: 8 * index as i64,
                            size: 8,
                        }
                });
                ControlFlow::Break(captured && state.argument(4) == flow::Value::Argument(1))
            })?;
            let animated = image.function_start(image.only_caller(wrapper)?)?;
            let owner = image.function_start(image.only_caller(animated)?)?;
            (forwards && image.function_start(direct) == Some(owner)).then(|| vec![direct, wrapped])
        })
}

fn locate_sticker_preview(image: &Image) -> Result<usize, String> {
    let renderers: std::collections::BTreeSet<_> = references(image, b"{}-lottie")
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    one(
        renderers
            .into_iter()
            .flat_map(|renderer| image.call_refs(renderer))
            .filter_map(|site| {
                let wrapper = image.function_start(site)?;
                let body = code(image, wrapper).ok()?;
                // The compact sticker wrapper constructs an absent optional label.
                let no_label = body
                    .iter()
                    .any(|ins| ins.code() == Code::Mov_rm64_imm32 && ins.immediate32to64() == -1);
                let forwards_overlay_flag = body.iter().any(|ins| {
                    ins.code() == Code::Mov_rm8_r8
                        && ins.memory_base() == Register::RSP
                        && ins.memory_displacement64() == 0x38
                });
                (no_label
                    && forwards_overlay_flag
                    && body.iter().filter_map(call).count() == 1
                    && arguments::forwards(image, wrapper, 9).is_ok())
                .then_some(wrapper)
            }),
        "compact native sticker preview unavailable",
    )
}

const STICKER_CONTEXT_RETAINS: [usize; 3] = [1, 4, 5];

fn locate_sticker_context(image: &Image, renderer: usize) -> Result<usize, String> {
    let mut candidates = std::collections::BTreeSet::new();
    for site in image.call_refs(renderer) {
        let Some(start) = image.function_start(site) else {
            continue;
        };
        let body = code(image, start)?;
        let Some(end) = body.iter().position(|ins| ins.ip() as usize == site) else {
            continue;
        };
        let setup = &body[end.saturating_sub(65)..end];
        let Some(context_out) = setup.windows(2).find_map(|pair| {
            let [address, store] = pair else { return None };
            (address.mnemonic() == Mnemonic::Lea
                && address.memory_base() == Register::RBP
                && store.code() == Code::Mov_rm64_r64
                && store.memory_base() == Register::RSP
                && store.memory_displacement64() == 0x38
                && store.op1_register() == address.op0_register())
            .then_some(address.memory_displacement64())
        }) else {
            continue;
        };
        for (index, (_, context)) in setup
            .iter()
            .enumerate()
            .filter_map(|(i, ins)| call(ins).map(|call| (i, call)))
        {
            let retained: std::collections::BTreeSet<_> = setup[index + 1..]
                .iter()
                .take_while(|ins| call(ins).is_none())
                .collect::<Vec<_>>()
                .windows(2)
                .filter_map(|pair| {
                    let load = pair[0];
                    let retain = pair[1];
                    (load.code() == Code::Mov_r64_rm64
                        && load.memory_base() == Register::RAX
                        && retain.has_lock_prefix()
                        && retain.mnemonic() == Mnemonic::Inc
                        && retain.memory_base() == load.op0_register()
                        && retain.memory_displacement64() == 0)
                        .then_some(load.memory_displacement64() as usize)
                })
                .collect();
            let moves_context = (0..7).all(|slot| {
                setup[index + 1..].iter().any(|ins| {
                    ins.code() == Code::Mov_rm64_r64
                        && ins.memory_base() == Register::RBP
                        && ins.memory_displacement64() == context_out.wrapping_add(slot * 8)
                })
            });
            if moves_context
                && retained
                    .into_iter()
                    .eq(STICKER_CONTEXT_RETAINS.map(|slot| slot * size_of::<u64>()))
                && arguments::forwards(image, context, 2).is_ok()
            {
                candidates.insert(context);
            }
        }
    }
    one(
        candidates.into_iter(),
        "native sticker context construction unavailable",
    )
}

unsafe fn retain_sticker_context(source: *const [u64; 7]) -> Option<[u64; 7]> {
    use std::sync::atomic::AtomicIsize;

    let mut context = [0; 7];
    // SAFETY: the caller provides the native sticker context. Read its discriminant
    // separately because the leading word contains padding.
    context[0] = u64::from(unsafe { source.cast::<u32>().read() } == 1);
    for (slot, word) in context.iter_mut().enumerate().skip(1) {
        *word = unsafe { source.cast::<u64>().add(slot).read() };
    }
    if STICKER_CONTEXT_RETAINS.iter().any(|&slot| context[slot] == 0) {
        return None;
    }
    let counters = STICKER_CONTEXT_RETAINS.map(|slot| {
        // SAFETY: the native renderer's call site retains exactly these pointers
        // as intrusive reference counts before transferring the context.
        unsafe { &*(context[slot] as *const AtomicIsize) }
    });
    for (index, counter) in counters.iter().enumerate() {
        if counter
            .try_update(Relaxed, Relaxed, |count| {
                (count > 0 && count < isize::MAX).then(|| count + 1)
            })
            .is_err()
        {
            for owned in &counters[..index] {
                owned.fetch_sub(1, Relaxed);
            }
            return None;
        }
    }
    Some(context)
}

fn lottie(g: &Gpui, item: &Value, name: &str, size: f32) -> Option<Div> {
    let id = item["lottieId"].as_str()?.parse::<u64>().ok()?;
    let preview = STICKER_PREVIEW.get()?;
    let (window, app) = RENDER_CONTEXT.get();
    if window.is_null() || app.is_null() {
        return None;
    }
    let mut element = [0; 4];
    // SAFETY: context constructs the same window media context used at native sticker call sites.
    let source = unsafe { (preview.context)(window, app) };
    if source.is_null() {
        return None;
    }
    // SAFETY: copy the native context using its own retain operations before passing ownership.
    let mut sticker_context = unsafe { retain_sticker_context(source) }?;
    // SAFETY: the validated compact renderer accepts a borrowed label and the
    // live window/app, and writes its optional native AnyElement to the output.
    unsafe {
        (preview.render)(
            &mut element,
            name.as_ptr(),
            name.len(),
            id,
            3,
            size,
            0,
            sticker_context.as_mut_ptr().cast(),
            app,
        )
    };
    (element[0] != 0).then(|| g.push_any(g.div(), element))
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn refresh_folders() {
    super::gif_picker::redraw();
    let _ = crate::plugin_api::notifications::on_app(redraw_on_app);
}

pub(crate) fn redraw() {
    #[cfg(all(windows, target_arch = "x86_64"))]
    super::gif_picker::redraw();
    if ACTIVE.load(Relaxed) || extensions::has_visible_slot("expression_picker") {
        let _ = crate::plugin_api::notifications::on_app(redraw_on_app);
    }
}

pub(super) fn refresh_gallery() {
    use std::{sync::mpsc, thread, time::Duration};

    static REFRESH: OnceLock<Option<mpsc::SyncSender<()>>> = OnceLock::new();
    let sender = REFRESH.get_or_init(|| {
        let (sender, receiver) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("equicord-expression-animation".to_owned())
            .spawn(move || {
                while receiver.recv().is_ok() {
                    thread::sleep(Duration::from_millis(33));
                    // Coalesce requests from multiple tiles. If a redraw no longer
                    // renders the gallery, nothing schedules another refresh.
                    let _ = receiver.try_recv();
                    redraw();
                }
            })
            .ok()?;
        Some(sender)
    });
    if let Some(sender) = sender {
        let _ = sender.try_send(());
    }
}

fn redraw_on_app(app: *mut c_void) {
    Gpui::notify_view(app, VIEW.load(Relaxed));
}

unsafe extern "C-unwind" fn on_stock_click(capture: usize, event: usize, window: usize, app: *mut c_void) {
    #[cfg(all(windows, target_arch = "x86_64"))]
    super::gif_picker::close_folder_menu();
    if ACTIVE.swap(false, Relaxed) {
        HOVERED.store(0, Relaxed);
        redraw_on_app(app);
    }
    // SAFETY: the native tab callback was located through its own Closure vtable.
    let original =
        unsafe { std::mem::transmute::<usize, StockClick>(STOCK_CLICK.load(std::sync::atomic::Ordering::Acquire)) };
    // SAFETY: forward the native callback's borrowed capture, event and GPUI arguments.
    unsafe { original(capture, event, window, app) };
}

fn on_hover(_: u64, _: bool, app: *mut c_void) {
    redraw_on_app(app);
}

static SELECTED: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

fn source_key(entry: &ExtensionEntry) -> String {
    format!("source:{}:{}", entry.owner, entry.id)
}

fn selected_source<'a>(entries: &'a [ExtensionEntry], key: &str) -> Option<&'a ExtensionEntry> {
    entries
        .iter()
        .find(|entry| source_key(entry) == key)
        .or_else(|| entries.first())
}

fn saved_entries() -> Vec<ExtensionEntry> {
    let entries = extensions::visible_for_slot(SLOT);
    #[cfg(all(windows, target_arch = "x86_64"))]
    let entries = entries
        .into_iter()
        .filter(|entry| entry.owner != "GifCollections")
        .collect();
    entries
}

fn selected_entry() -> Option<ExtensionEntry> {
    let entries = saved_entries();
    let selected = SELECTED.lock().unwrap_or_else(|e| e.into_inner());
    selected_source(&entries, &selected).cloned()
}

fn picker_button(g: &Gpui, label: &str, action: &str, selected: bool) -> Div {
    let button = g.style(g.flex(g.div()), |s| {
        s.px::<4>(s.layout.corner_radii, 5.0);
        s.px::<4>(s.layout.padding, 5.0);
        s.background(if selected { [0.65, 0.72, 0.58, 1.0] } else { SURFACE });
    });
    let button = g.child(button, g.text(label, 12.0, 500.0, TEXT));
    g.attach_left_click_owned(button, action, |action, app| {
        on_click(action);
        redraw_on_app(app);
    })
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn gif_collections() -> Option<ExtensionEntry> {
    let [mut entries] = extensions::visible_matching([SLOT], |entry| {
        entry.owner == "GifCollections" && entry.id == "gif-collections"
    });
    entries.pop()
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn open_collection(action: &str, app: *mut c_void) {
    let Some(entry) = gif_collections() else { return };
    Gpui.reset_menu_scroll(GALLERY_SCROLL);
    *SELECTED.lock().unwrap_or_else(|e| e.into_inner()) = source_key(&entry);
    HOVERED.store(0, Relaxed);
    ACTIVE.store(true, Relaxed);
    on_click(action);
    redraw_on_app(app);
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn collection_action(action: &str) {
    if let Some(entry) = gif_collections() {
        dispatch_picker(&entry, action);
    }
}

fn dispatch_picker(entry: &ExtensionEntry, action: &str) {
    let context = extensions::live_context();
    crate::bridge::dispatch_event(
        "equicord:extension-action",
        json!({
            "slot": SLOT, "owner": entry.owner, "id": entry.id, "action": action, "channelId": context.channel_id.to_string(),
        }),
    );
}

fn panel_entry() -> Option<ExtensionEntry> {
    #[cfg(all(windows, target_arch = "x86_64"))]
    if let Some(entry) = gif_collections()
        && *SELECTED.lock().unwrap_or_else(|e| e.into_inner()) == source_key(&entry)
    {
        return Some(entry);
    }
    selected_entry()
}

fn on_click(action: &str) {
    if action == OPEN {
        SELECTED.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
    if action == "back" {
        ACTIVE.store(false, Relaxed);
    }
    let action = if action.starts_with("source:") {
        if !extensions::visible_for_slot(SLOT)
            .iter()
            .any(|entry| source_key(entry) == action)
        {
            return;
        }
        *SELECTED.lock().unwrap_or_else(|e| e.into_inner()) = action.to_owned();
        HOVERED.store(0, Relaxed);
        OPEN
    } else {
        action
    };
    let app = gpui::click_app();
    if let Some(index) = action
        .strip_prefix("filter:")
        .and_then(|s| s.parse::<u8>().ok())
        .filter(|&i| i < 3)
    {
        FILTERS.fetch_xor(1 << index, Relaxed);
        HOVERED.store(0, Relaxed);
    } else if let Some(entry) = panel_entry() {
        if action == OPEN {
            ACTIVE.store(true, Relaxed);
        }
        dispatch_picker(&entry, action);
    }
    redraw_on_app(app);
}

fn on_tile_click(action: &str, app: *mut c_void) {
    // The GPUI listener already filters left-button releases. The key is up here.
    on_click(action);
    redraw_on_app(app);
}

fn tile_size(kind: &str) -> f32 {
    match kind {
        "emoji" => 36.0,
        "sticker" => 77.0,
        _ => 108.0,
    }
}

fn tile_gap(kind: &str) -> f32 {
    match kind {
        "emoji" => 2.0,
        "sticker" => 10.0,
        _ => TILE_GAP,
    }
}

fn tile(g: &Gpui, entry: &Value, kind: &str, index: usize) -> Div {
    let size = tile_size(kind);
    let Some(id) = entry["id"].as_str() else { return g.div() };
    let name = entry["label"].as_str().unwrap_or("Saved item");
    let media_size = if kind == "emoji" { 32.0 } else { size };
    let key = index as u64 + 1;
    let row = g.style(g.flex(g.div()), |s| {
        s.px::<2>(s.layout.size, size);
        if kind == "gif" {
            s.px::<4>(s.layout.corner_radii, 5.0);
            s.background(SURFACE);
        }
        s.put(s.layout.align_items, 4u8);
        s.put(s.layout.justify_content, 4u8);
        s.put(s.layout.overflow, [2u8; 2]);
        s.flex_shrink(0.0);
    });
    let row = g.attach_hover_id(row, key, &HOVERED, on_hover);
    let row = if entry["manageable"] == true {
        g.attach_right_click_owned(row, &format!("manage:{id}"), |action, app| {
            on_click(action);
            redraw_on_app(app);
        })
    } else {
        row
    };
    let source = entry["src"].as_str().filter(|src| src.starts_with("https://"));
    let emoji = (kind == "emoji")
        .then(|| entry["unicode"].as_str())
        .flatten()
        .and_then(video::emoji_preview);
    let preview = if entry["folder"] == true {
        source
            .or_else(|| entry["video"].as_str().and_then(video::preview))
            .map_or_else(
                || g.div(),
                |src| {
                    use std::hash::{DefaultHasher, Hash, Hasher};
                    let mut hasher = DefaultHasher::new();
                    ("equicord/collection", id, src).hash(&mut hasher);
                    if src
                        .split(['?', '#'])
                        .next()
                        .is_some_and(|path| path.ends_with(".gif") || path.ends_with(".webp"))
                    {
                        refresh_gallery();
                    }
                    g.animated_cover_image(src, size - 24.0, 5.0, hasher.finish())
                },
            )
    } else {
        lottie(g, entry, name, media_size).unwrap_or_else(|| {
            match source
                .or(emoji)
                .or_else(|| entry["video"].as_str().and_then(video::preview))
            {
                Some(src) if kind == "gif" => {
                    use std::hash::{DefaultHasher, Hash, Hasher};
                    let mut hasher = DefaultHasher::new();
                    ("equicord/favourite-preview", id, src).hash(&mut hasher);
                    let path = src.split(['?', '#']).next().unwrap_or(src);
                    if path.ends_with(".gif") || path.ends_with(".webp") {
                        refresh_gallery();
                    }
                    g.animated_cover_image(src, size, 5.0, hasher.finish())
                }
                Some(src) => g.image(src, media_size),
                None => g.text(name, if kind == "emoji" { media_size } else { 11.0 }, 500.0, TEXT),
            }
        })
    };
    let row = if entry["folder"] == true {
        let column = g.child(g.stack(3.0), preview);
        let caption = name.chars().take(14).collect::<String>();
        g.child(row, g.child(column, g.text(&caption, 12.0, 600.0, TEXT)))
    } else {
        g.child(row, preview)
    };
    let hovered = HOVERED.load(Relaxed) == key;
    let remove_size = if kind == "emoji" { 14.0 } else { 22.0 };
    let pick = format!("pick:{id}");
    let pick_area = |top: f32, width: f32, height: f32| {
        let target = g.style(g.div(), |s| {
            s.put(s.layout.position, 1u8);
            s.px::<1>(s.layout.inset, top);
            s.px::<1>(s.layout.inset + 24, 0.0);
            s.px::<1>(s.layout.size, width);
            s.px::<1>(s.layout.size + 8, height);
        });
        g.attach_left_click_owned(target, &pick, on_tile_click)
    };
    if !hovered || entry["removable"] == false {
        return g.child(row, pick_area(0.0, size, size));
    }
    let row = g.child(row, pick_area(0.0, size - remove_size - 3.0, remove_size + 3.0));
    let row = g.child(row, pick_area(remove_size + 3.0, size, size - remove_size - 3.0));
    let glyph = g.hover_icon("icons/XSmall.svg", if kind == "emoji" { 8.0 } else { 12.0 }, TEXT, TEXT);
    let remove = g.slot_glyph_button_owned(
        "expression-remove-favourite",
        &format!("remove:{id}"),
        entry["removeLabel"].as_str().unwrap_or("Remove favourite"),
        glyph,
        remove_size,
        4.0,
        Some([0.0, 0.0, 0.10, 0.94]),
        on_click,
    );
    let remove = g.style(remove, |s| {
        s.put(s.layout.position, 1u8);
        s.px::<1>(s.layout.inset, 3.0);
        s.px::<1>(s.layout.inset + 8, 3.0);
    });
    g.child(row, remove)
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn mana_collection_open() -> bool {
    ACTIVE.load(Relaxed) && panel_entry().is_some_and(|active| active.owner == "GifCollections")
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(crate) fn render_mana_gif_collections(g: &Gpui) -> Div {
    let Some(entry) = gif_collections() else { return g.div() };
    collection_page(g, &entry)
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn collection_page(g: &Gpui, entry: &ExtensionEntry) -> Div {
    use std::hash::{DefaultHasher, Hash, Hasher};
    const VIEWPORT: f32 = 393.0;
    let title = entry.meta["heading"].as_str().unwrap_or("GIFs");
    let body = g.style(g.stack(0.0), |s| {
        s.width(1.0);
        s.flex_grow(1.0);
        s.px::<1>(s.layout.min_size + 8, 0.0);
    });
    let ink = if crate::api::styles::host_light_mode() {
        [0.0, 0.0, 0.12, 1.0]
    } else {
        TEXT
    };
    let header = g.style(g.flex(g.div()), |s| {
        s.width(1.0);
        s.px::<1>(s.layout.size + 8, 40.0);
        s.px::<1>(s.layout.padding + 24, 16.0);
        s.px::<1>(s.layout.padding + 16, 12.0);
        s.px::<2>(s.layout.gap, 16.0);
        s.put(s.layout.align_items, 4u8);
        s.flex_shrink(0.0);
        s.put(s.layout.overflow, [2u8; 2]);
    });
    let back = g.slot_glyph_button_owned(
        "collection-back",
        "back",
        "Back",
        g.hover_icon("icons/ArrowSmallLeft.svg", 24.0, ink, ink),
        24.0,
        4.0,
        None,
        on_click,
    );
    let body = g.child(body, g.child(g.child(header, back), g.text(title, 16.0, 600.0, ink)));
    let line = g.style(g.div(), |s| {
        s.width(1.0);
        s.px::<1>(s.layout.size + 8, 1.0);
        s.background(SURFACE);
    });
    let body = g.child(body, line);
    let items = entry.meta["items"].as_array().map(Vec::as_slice).unwrap_or_default();
    if items.is_empty() {
        let empty = g.style(g.flex(g.div()), |s| {
            s.flex_grow(1.0);
            s.put(s.layout.align_items, 4u8);
            s.put(s.layout.justify_content, 4u8);
        });
        return g.child(body, g.child(empty, g.text("No GIFs yet", 15.0, 500.0, MUTED)));
    }
    let (slots, height) = super::gif_picker::masonry(items.iter().map(|item| {
        let w = item["width"].as_f64().unwrap_or(1.0).max(1.0);
        let h = item["height"].as_f64().unwrap_or(1.0).max(1.0);
        (230.0 * (h / w) as f32).clamp(72.0, 360.0)
    }));
    let scroll = -g.menu_scroll_offset(GALLERY_SCROLL);
    let mut canvas = g.style(g.div(), |s| {
        s.width(1.0);
        s.px::<1>(s.layout.size + 8, height);
        s.flex_shrink(0.0);
    });
    for (i, (item, slot)) in items.iter().zip(slots).enumerate() {
        if g.tracks_scroll_offsets() && !slot.near(scroll, VIEWPORT) {
            continue;
        }
        let Some(id) = item["id"].as_str() else { continue };
        let key = i as u64 + 1;
        let row = g.style(g.div(), |s| {
            s.width(0.488);
            s.put(s.layout.position, 1u8);
            s.px::<1>(s.layout.inset, slot.top);
            s.px::<1>(s.layout.inset + if slot.right_column { 8 } else { 24 }, 0.0);
            s.px::<1>(s.layout.size + 8, slot.height);
            s.put(s.layout.overflow, [2u8; 2]);
            s.px::<4>(s.layout.corner_radii, 5.0);
            s.background(SURFACE);
        });
        let row = g.attach_hover_id(row, key, &HOVERED, on_hover);
        let mut row = g.attach_right_click_owned(row, &format!("manage:{id}"), on_tile_click);
        let src = item["src"]
            .as_str()
            .filter(|s| s.starts_with("https://"))
            .or_else(|| item["video"].as_str().and_then(video_preview));
        if let Some(src) = src {
            let mut hash = DefaultHasher::new();
            (id, src).hash(&mut hash);
            row = g.child(row, g.animated_cover_fill_width(src, slot.height, 5.0, hash.finish()));
            refresh_gallery();
        }
        let favorite = item["favorite"] == true;
        let show_star = HOVERED.load(Relaxed) == key || favorite;
        let area = |top: f32, right: f32, height: f32| {
            let hit = g.style(g.div(), |s| {
                s.put(s.layout.position, 1u8);
                s.px::<1>(s.layout.inset, top);
                s.px::<1>(s.layout.inset + 24, 0.0);
                s.px::<1>(s.layout.inset + 8, right);
                s.px::<1>(s.layout.size + 8, height);
            });
            g.attach_left_click_owned(hit, &format!("pick:{id}"), on_tile_click)
        };
        // Reserve the star corner even before the hover repaint.
        row = g.child(row, area(0.0, 40.0, 40.0));
        row = g.child(row, area(40.0, 0.0, slot.height - 40.0));
        if show_star {
            let ink = if favorite { [0.12, 1.0, 0.58, 1.0] } else { TEXT };
            let star = g.slot_glyph_button_owned(
                "collection-star",
                &format!("star:{id}"),
                if favorite {
                    "Remove from Favourites"
                } else {
                    "Add to Favourites"
                },
                g.hover_icon("icons/Star.svg", 20.0, ink, ink),
                32.0,
                5.0,
                Some([0.0, 0.0, 0.0, 0.45]),
                on_click,
            );
            row = g.child(
                row,
                g.style(star, |s| {
                    s.put(s.layout.position, 1u8);
                    s.px::<1>(s.layout.inset, 6.0);
                    s.px::<1>(s.layout.inset + 8, 6.0);
                }),
            );
        }
        canvas = g.child(canvas, row);
    }
    let inset = g.style(g.child(g.stack(0.0), canvas), |s| s.px::<4>(s.layout.padding, 12.0));
    let scroll = g.scroll_box(GALLERY_SCROLL, Some(VIEWPORT), None, None, false, inset);
    g.child(
        body,
        gallery_scrollbar(g, g.child(g.div(), scroll), height + 24.0, VIEWPORT),
    )
}

fn content(g: &Gpui, extension: &ExtensionEntry, grid_width: f32) -> Div {
    let (window, _) = RENDER_CONTEXT.get();
    // SAFETY: RENDER_CONTEXT borrows Window from the active native picker render.
    let (grid_width, gallery_height) =
        unsafe { Gpui::layout_viewport(window) }.map_or((grid_width, GALLERY_HEIGHT), |[width, height]| {
            (
                (width - 40.0).clamp(108.0, grid_width),
                (height - 120.0).clamp(64.0, GALLERY_HEIGHT),
            )
        });
    let mut body = g.style(g.stack(10.0), |s| {
        s.width(1.0);
        s.flex_grow(1.0);
        s.px::<1>(s.layout.min_size + 8, 0.0);
        s.px::<4>(s.layout.padding, 10.0);
    });
    let sources = saved_entries();
    if sources.len() > 1 && extension.owner != "GifCollections" {
        let mut tabs = g.style(g.flex(g.div()), |s| {
            s.px::<2>(s.layout.gap, 5.0);
            s.put(s.layout.flex_wrap, 1u8);
        });
        for source in &sources {
            let label = source.meta["label"].as_str().unwrap_or(&source.owner);
            let selected = source.owner == extension.owner && source.id == extension.id;
            tabs = g.child(tabs, picker_button(g, label, &source_key(source), selected));
        }
        body = g.child(body, tabs);
    }
    let category = extension.meta["mediaKind"].as_str();
    let filters = if category.is_some() { 7 } else { FILTERS.load(Relaxed) };
    let mut toggles = g.style(g.flex(g.div()), |s| s.px::<2>(s.layout.gap, 6.0));
    if let Some(actions) = extension.meta["pickerActions"].as_array() {
        for action in actions {
            if let (Some(label), Some(id)) = (action["label"].as_str(), action["action"].as_str()) {
                toggles = g.child(toggles, picker_button(g, label, id, false));
            }
        }
    }
    for (index, (_, label)) in GROUPS.iter().enumerate() {
        if category.is_some() {
            break;
        }
        let selected = filters & (1 << index) != 0;
        let Some(action) = FILTER_IDS.get(index, || format!("filter:{index}")) else {
            continue;
        };
        let color = if selected { [0.65, 0.72, 0.61, 1.0] } else { MUTED };
        let mut box_view = g.style(g.flex(g.div()), |s| {
            s.px::<2>(s.layout.size, 14.0);
            s.px::<4>(s.layout.corner_radii, 3.0);
            s.px::<4>(s.layout.border_widths, 1.0);
            s.put(s.layout.border_color, 1u32);
            s.put(s.layout.border_color + 4, color);
            s.put(s.layout.align_items, 4u8);
            s.put(s.layout.justify_content, 4u8);
            if selected {
                s.background(color);
            }
        });
        if selected {
            box_view = g.child(box_view, g.hover_icon("icons/CheckmarkSmall.svg", 11.0, TEXT, TEXT));
        }
        let filter = g.style(g.flex(g.div()), |s| {
            s.px::<2>(s.layout.gap, 5.0);
            s.px::<1>(s.layout.size + 8, 24.0);
            s.put(s.layout.align_items, 4u8);
        });
        let filter = g.child(g.child(filter, box_view), g.text(label, 12.0, 500.0, TEXT));
        toggles = g.child(
            toggles,
            g.attach_left_click(filter, action, |action, app| {
                on_click(action);
                redraw_on_app(app);
            }),
        );
    }
    body = g.child(body, g.style(toggles, |s| s.flex_shrink(0.0)));
    let entries = extension.meta["items"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut sections = g.stack(SECTION_GAP);
    let mut section_count = 0;
    let mut content_height = 0.0;
    for (group, (kind, label)) in GROUPS.iter().enumerate() {
        if category.is_some_and(|value| value != *kind) || filters & (1 << group) == 0 {
            continue;
        }
        let gap = tile_gap(kind);
        let mut tiles = g.style(g.flex(g.div()), |s| {
            s.px::<1>(s.layout.size, grid_width);
            s.put(s.layout.flex_wrap, 1u8);
            s.px::<2>(s.layout.gap, gap);
        });
        let mut count = 0usize;
        for (i, item) in entries.iter().enumerate().filter(|(_, item)| item["kind"] == *kind) {
            tiles = g.child(tiles, tile(g, item, kind, i));
            count += 1;
        }
        let size = tile_size(kind);
        let columns = ((grid_width + gap) / (size + gap)) as usize;
        let rows = count.div_ceil(columns);
        let tiles_height = if rows == 0 {
            LABEL_HEIGHT
        } else {
            rows as f32 * size + (rows - 1) as f32 * gap
        };
        section_count += 1;
        content_height += LABEL_HEIGHT + TILE_GAP + tiles_height;

        let label = extension.meta["heading"].as_str().unwrap_or(label);
        let heading = g.style(g.text(label, 12.0, 600.0, TEXT), |s| {
            s.px::<1>(s.layout.size + 8, LABEL_HEIGHT);
        });
        let mut section = g.child(g.stack(TILE_GAP), heading);
        section = g.child(
            section,
            if count == 0 {
                g.style(
                    g.text(
                        extension.meta["emptyLabel"].as_str().unwrap_or("No favourites yet"),
                        12.0,
                        400.0,
                        MUTED,
                    ),
                    |s| {
                        s.px::<1>(s.layout.size + 8, LABEL_HEIGHT);
                    },
                )
            } else {
                tiles
            },
        );
        sections = g.child(sections, section);
    }
    if filters == 0 {
        sections = g.child(
            sections,
            g.text("Choose a filter to show your favourites", 12.0, 400.0, MUTED),
        );
    }
    content_height += (section_count as f32 - 1.0).max(0.0) * SECTION_GAP;
    let scroll = g.scroll_box(GALLERY_SCROLL, Some(gallery_height), None, None, false, sections);
    let viewport = g.child(g.div(), scroll);
    g.child(body, gallery_scrollbar(g, viewport, content_height, gallery_height))
}

#[cfg(windows)]
fn gallery_scrollbar(g: &Gpui, viewport: Div, content_height: f32, gallery_height: f32) -> Div {
    let overflow = content_height - gallery_height;
    if overflow <= 0.0 {
        return viewport;
    }

    // Refresh while the overflowing gallery is rendered so wheel input also
    // updates the thumb when there are no animated previews.
    refresh_gallery();
    let track = gallery_height - 4.0;
    let height = (track * gallery_height / content_height).max(24.0);
    let progress = (-g.menu_scroll_offset(GALLERY_SCROLL) / overflow).clamp(0.0, 1.0);
    let thumb = g.style(g.div(), |s| {
        s.put(s.layout.position, 1u8);
        s.px::<1>(s.layout.inset, 2.0 + progress * (track - height));
        s.px::<1>(s.layout.inset + 8, -6.0);
        s.px::<1>(s.layout.size, 3.0);
        s.px::<1>(s.layout.size + 8, height);
        s.px::<4>(s.layout.corner_radii, 2.0);
        s.background([0.0, 0.0, 1.0, 0.23]);
    });
    g.child(viewport, thumb)
}

#[cfg(not(windows))]
fn gallery_scrollbar(_: &Gpui, viewport: Div, _: f32, _: f32) -> Div {
    viewport
}

unsafe extern "C-unwind" fn render_root(
    out: usize,
    view: usize,
    input: usize,
    window: *mut c_void,
    context: *const *mut c_void,
) -> usize {
    #[cfg(all(windows, target_arch = "x86_64"))]
    gpui::observe_composer_expression(window);
    trace_picker(1, "root");
    let original = ROOT.get().expect("expression root installed before use");
    if !READY.load(Relaxed) || !extensions::has_visible_slot(SLOT) {
        ACTIVE.store(false, Relaxed);
        // SAFETY: forward the validated native render call.
        return unsafe { original(out, view, input, window, context) };
    }
    // SAFETY: the validated root uses the app pointer in its live context's first word.
    let app = unsafe { context.read() };
    VIEW.store(Gpui::rendered_view_id(window), Relaxed);
    IN_PICKER.set(true);
    RENDER_CONTEXT.set((window, app));
    let result = gpui::render_with_app(app, || {
        // SAFETY: preserve all original native arguments and the return buffer.
        unsafe { original(out, view, input, window, context) }
    });
    RENDER_CONTEXT.set((std::ptr::null_mut(), std::ptr::null_mut()));
    IN_PICKER.set(false);
    result
}

unsafe extern "C-unwind" fn render_tabs(out: *mut [u64; 4], row: *mut Div) -> *mut [u64; 4] {
    trace_picker(2, "navigation");
    let original = TABS.get().expect("expression tab conversion installed before use");
    let extension = (IN_PICKER.get() && gpui::is_ready()).then(selected_entry).flatten();
    if let Some(entry) = extension {
        // SAFETY: the native conversion consumes the caller's completed navigation Div.
        let parent = unsafe { row.read() };
        let (_, app) = RENDER_CONTEXT.get();
        let mut tabs = Gpui.child(parent, favorite_tab(&entry, app));
        // SAFETY: preserve the native conversion and its AnyElement output.
        return unsafe { original(out, &mut tabs) };
    }
    // SAFETY: forward the untouched native navigation.
    unsafe { original(out, row) }
}

fn favorite_tab(entry: &ExtensionEntry, app: *mut c_void) -> Div {
    let g = Gpui;
    let active = ACTIVE.load(Relaxed) && panel_entry().is_some_and(|item| item.owner != "GifCollections");
    let (fallback_ink, overlay) = if crate::api::styles::host_light_mode() {
        ([0.0, 0.0, 0.18, 1.0], 0.0)
    } else {
        ([0.628, 0.64, 0.88, 1.0], 1.0)
    };
    // SAFETY: the native picker render supplies the live App.
    let ink = unsafe { super::theme_engine::active_token(app, "text-default") }.unwrap_or(fallback_ink);
    let tab = g.style(g.flex(g.div()), |s| {
        s.px::<4>(s.layout.corner_radii, 8.0);
        s.px::<1>(s.layout.padding + 8, 12.0);
        s.px::<1>(s.layout.padding + 24, 12.0);
        s.px::<1>(s.layout.size + 8, 30.0);
        s.put(s.layout.align_items, 4u8);
        s.put(s.layout.justify_content, 4u8);
        s.put(s.layout.white_space, 1u8);
        s.flex_shrink(0.0);
        if active {
            s.background([0.0, 0.0, overlay, 0.12]);
        }
    });
    let tab = if active {
        tab
    } else {
        g.hover_background(tab, [0.0, 0.0, overlay, 0.08])
    };
    let label = if entry.owner == "FavoriteAnything" || saved_entries().len() > 1 {
        "Saved"
    } else {
        entry.meta["label"].as_str().unwrap_or("Saved")
    };
    let label = g.style(g.text(label, 14.0, 600.0, ink), |s| {
        s.px::<1>(s.layout.line_height, 18.0)
    });
    let tab = g.child(tab, label);
    g.attach_left_click(tab, OPEN, |action, app| {
        on_click(action);
        redraw_on_app(app);
    })
}

unsafe extern "C-unwind" fn on_compact_click(capture: usize, event: usize, window: usize, app: *mut c_void) {
    if ACTIVE.swap(false, Relaxed) {
        HOVERED.store(0, Relaxed);
        redraw_on_app(app);
    }
    // SAFETY: this is the validated native callback with its original arguments.
    let original =
        unsafe { std::mem::transmute::<usize, StockClick>(COMPACT_CLICK.load(std::sync::atomic::Ordering::Acquire)) };
    unsafe { original(capture, event, window, app) };
}

unsafe fn panel_content(child: *mut [u64; 4], width: f32) -> Option<[u64; 4]> {
    if !IN_PICKER.get() || !ACTIVE.load(Relaxed) || !gpui::is_ready() {
        return None;
    }
    let entry = panel_entry()?;
    let g = Gpui;
    #[cfg(all(windows, target_arch = "x86_64"))]
    let body = if entry.owner == "GifCollections" {
        collection_page(&g, &entry)
    } else {
        content(&g, &entry, width)
    };
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    let body = content(&g, &entry, width);
    let hidden = g.style(g.div(), |s| s.put(s.layout.display, 3u8));
    // SAFETY: take ownership of the stock AnyElement once and keep it mounted off the layout.
    let stock = g.push_any(hidden, unsafe { child.read() });
    let mut element = [0; 4];
    g.into_any(g.child(body, stock), element.as_mut_ptr().cast());
    Some(element)
}

unsafe extern "C-unwind" fn render_compact_panel(out: *mut Div, parent: *mut Div, child: *mut [u64; 4]) -> *mut Div {
    trace_picker(8, "compact content");
    let original = COMPACT_PANEL
        .get()
        .expect("compact expression panel installed before use");
    let mut content = unsafe { panel_content(child, COMPACT_GRID_WIDTH) };
    unsafe { original(out, parent, content.as_mut().map_or(child, std::ptr::from_mut)) }
}

unsafe extern "C-unwind" fn render_nested_panel(
    out: *mut c_void,
    parent: *mut c_void,
    child: *mut [u64; 4],
) -> *mut c_void {
    trace_picker(4, "content");
    let original = NESTED_PANEL
        .get()
        .expect("nested expression panel installed before use");
    let mut content = unsafe { panel_content(child, GRID_WIDTH) };
    unsafe { original(out, parent, content.as_mut().map_or(child, std::ptr::from_mut)) }
}

unsafe extern "C-unwind" fn render_panel(out: *mut c_void, child: *mut [u64; 4]) -> *mut c_void {
    trace_picker(4, "content");
    let original = PANEL.get().expect("expression panel installed before use");
    let mut content = unsafe { panel_content(child, GRID_WIDTH) };
    unsafe { original(out, content.as_mut().map_or(child, std::ptr::from_mut)) }
}

pub fn install(image: &Image) -> String {
    if !cfg!(all(windows, target_arch = "x86_64")) {
        return "expression_picker: unavailable on this platform".into();
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    if let Err(error) = mana::install(image) {
        crate::log(&format!(
            "expression_picker: native Mana Favorites tab unavailable, {error}"
        ));
    }
    let result = (|| {
        let routes = locate(image)?;
        replace_direct_call(
            image,
            routes.tabs.0,
            routes.tabs.1,
            render_tabs as *const () as usize,
            || {
                // SAFETY: locate verified the native two-argument Div conversion.
                TABS.set(unsafe { std::mem::transmute::<usize, BuildTabs>(routes.tabs.1) })
                    .map_err(|_| "tabs already installed")
            },
        )?;
        replace_direct_call(
            image,
            routes.panel.0,
            routes.panel.1,
            if routes.nested {
                render_nested_panel as *const () as usize
            } else {
                render_panel as *const () as usize
            },
            || {
                if routes.nested {
                    NESTED_PANEL
                        .set(unsafe { std::mem::transmute::<usize, NestedPanel>(routes.panel.1) })
                        .map_err(|_| "nested panel already installed")
                } else {
                    PANEL
                        .set(unsafe { std::mem::transmute::<usize, AppendPanel>(routes.panel.1) })
                        .map_err(|_| "panel already installed")
                }
            },
        )?;
        // SAFETY: locate verified the complete five-argument native root.
        ROOT.set(unsafe { std::mem::transmute::<usize, Root>(routes.root) })
            .map_err(|_| "root already installed")?;
        for &site in &routes.root_sites {
            replace_direct_call(image, site, routes.root, render_root as *const () as usize, || Ok(()))?;
        }
        // SAFETY: the located Closure vtable validates the complete four-argument prototype.
        unsafe { Hook::install(routes.stock_click, on_stock_click as *const () as usize, &STOCK_CLICK) }?;
        replace_direct_call(
            image,
            routes.compact_tabs.0,
            routes.compact_tabs.1,
            render_tabs as *const () as usize,
            || Ok(()),
        )?;
        replace_direct_call(
            image,
            routes.compact_panel.0,
            routes.compact_panel.1,
            render_compact_panel as *const () as usize,
            || {
                COMPACT_PANEL
                    .set(unsafe { std::mem::transmute::<usize, CompactPanel>(routes.compact_panel.1) })
                    .map_err(|_| "compact panel already installed")
            },
        )?;
        unsafe {
            Hook::install(
                routes.compact_click,
                on_compact_click as *const () as usize,
                &COMPACT_CLICK,
            )
        }?;
        match locate_sticker_preview(image)
            .and_then(|at| locate_sticker_context(image, at).map(|context| (at, context)))
        {
            Ok((at, context)) => {
                // SAFETY: the locators verified the renderer and context builders together.
                let _ = STICKER_PREVIEW.set(unsafe {
                    StickerTools {
                        render: std::mem::transmute::<usize, StickerPreview>(at),
                        context: std::mem::transmute::<usize, StickerContext>(context),
                    }
                });
            }
            Err(error) => crate::log(&format!("expression_picker: {error}")),
        }
        let trace_picker = std::env::var_os("EQUICORD_TRACE_PICKER").is_some();
        TRACE_PICKER.store(trace_picker, Relaxed);
        READY.store(true, Relaxed);
        Ok::<_, String>(routes)
    })();
    match result {
        Ok(routes) => format!(
            "expression_picker: tabs at {:#x}, panel at {:#x}",
            routes.tabs.0 - image.base,
            routes.panel.0 - image.base
        ),
        Err(error) => format!("expression_picker: {error}"),
    }
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
#[test]
fn locates_composer_expression_picker() {
    use crate::utils::{image::testing::load, pins::Pins};

    let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
        return;
    };
    if references(&image, b"expression-picker-refresh-tab-bg").is_empty() {
        return;
    }
    let routes = locate(&image).expect("expression picker");
    let mut pins = Pins::open(&image, "expression_picker");
    pins.address("stock_click", routes.stock_click);
    pins.address("tabs", routes.tabs.0);
    let _ = locate_sticker_context(&image, locate_sticker_preview(&image).unwrap()).expect("native sticker context");
    pins.address(
        "sticker_preview",
        locate_sticker_preview(&image).expect("native sticker preview"),
    );
    pins.address("panel", routes.panel.0);
    pins.address("root", routes.root_sites[0]);
}
