// The server list is a GPUI list whose items Phoenix renders one at a time by index into an
// AnyElement: Home, the guilds and folders, then Add a Server and Discover. The hook on that
// renderer puts the plugins' items under Home and under the last item. Every guild icon, also
// inside an open folder, comes from one tile builder, whose hook draws a plugin's badge over it.
// See docs/re/chrome.md.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::OnceLock;

use iced_x86::{Code, Instruction, Register};

use crate::api::chrome::{self, Bar};
use crate::api::guild_badges;
use crate::components::gpui::{self, intern, AlignItems, Div, Gpui, Variant};
use crate::utils::arguments::{self, Abi, Holding};
use crate::utils::hook::{Hook, Planned, Trampoline};
use crate::utils::image::{unique, Image};

const HOME: &[u8] = b"rail-home";
const GUILD: &[u8] = b"rail-guild";
const ITEM_ARGUMENTS: usize = 8;
const TILE_ARGUMENTS: usize = 11;
// The guild list the tile searches holds Arcs, whose data starts 0x10 in.
const ARC_DATA: usize = 0x10;

static ITEM: Trampoline<Item> = Trampoline::new();
static TILE: Trampoline<Tile> = Trampoline::new();
static LAYOUT: OnceLock<Layout> = OnceLock::new();

type Item = extern "C-unwind" fn(*mut [u64; 4], usize, usize, usize, usize, usize, usize, usize) -> *mut [u64; 4];
type Tile = extern "C-unwind" fn(
    *mut [u64; 4],
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
) -> *mut [u64; 4];

#[derive(Clone, Copy, Debug, PartialEq)]
struct Layout {
    item: usize,
    tile: usize,
    // The number of items, in the list state the renderer gets.
    count: usize,
    // The guild id, in the guild the tile gets.
    guild: usize,
}

fn code(image: &Image, start: usize) -> Vec<Instruction> {
    image
        .function_bounds(start)
        .and_then(|(start, end)| image.instructions(start, end - start))
        .unwrap_or_default()
}

fn plain_memory(ins: &Instruction) -> bool {
    ins.memory_index() == Register::None && !matches!(ins.memory_base(), Register::RIP | Register::RSP | Register::RBP)
}

// The second and third integer arguments.
fn arguments(abi: Abi) -> (Register, Register) {
    match abi {
        Abi::Win64 => (Register::RDX, Register::R8),
        Abi::SysV => (Register::RSI, Register::RDX),
    }
}

fn function(image: &Image, anchor: &[u8], name: &str) -> Result<usize, String> {
    unique(
        image
            .string_refs(anchor)
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .collect(),
        name,
    )
}

fn functions(image: &Image) -> Result<(usize, usize), String> {
    Ok((
        function(image, HOME, "server list: item renderer")?,
        function(image, GUILD, "server list: guild tile")?,
    ))
}

// The renderer first checks the index against the item count: cmp index, [state + count].
fn count(image: &Image, item: usize, abi: Abi) -> Option<usize> {
    let (state, index) = arguments(abi);
    let probe = arguments::stack_probe(image, abi);
    let (mut states, mut indexes) = (Holding::new(state, abi), Holding::new(index, abi));
    for ins in code(image, item).iter().take(48) {
        if ins.code() == Code::Cmp_r64_rm64
            && plain_memory(ins)
            && indexes.holds(ins.op0_register())
            && states.holds(ins.memory_base())
        {
            return Some(ins.memory_displacement64() as usize);
        }
        if ins.code() == Code::Call_rel32_64 && probe(ins.near_branch_target() as usize) {
            continue;
        }
        states.step(ins);
        indexes.step(ins);
    }
    None
}

// The tile's first load through the guild is its id, which it then looks up in the list of guild Arcs:
// mov id, [guild + offset] and later cmp [arc + 0x10 + offset], id.
fn guild_id(image: &Image, tile: usize, abi: Abi) -> Option<usize> {
    let (_, guild) = arguments(abi);
    let probe = arguments::stack_probe(image, abi);
    let code = code(image, tile);
    let mut holding = Holding::new(guild, abi);
    let (at, load) = code.iter().enumerate().find(|(_, ins)| {
        if ins.code() == Code::Mov_r64_rm64 && plain_memory(ins) && holding.holds(ins.memory_base()) {
            return true;
        }
        if ins.code() != Code::Call_rel32_64 || !probe(ins.near_branch_target() as usize) {
            holding.step(ins);
        }
        false
    })?;
    let offset = load.memory_displacement64() as usize;
    let compared = code[at + 1..(at + 32).min(code.len())].iter().any(|ins| {
        let register = match ins.code() {
            Code::Cmp_rm64_r64 => ins.op1_register(),
            Code::Cmp_r64_rm64 => ins.op0_register(),
            _ => return false,
        };
        register == load.op0_register()
            && plain_memory(ins)
            && ins.memory_displacement64() as usize == offset + ARC_DATA
    });
    compared.then_some(offset)
}

fn layout(image: &Image) -> Result<Layout, String> {
    let (item, tile) = functions(image)?;
    let abi = arguments::abi(image).map_err(|refusal| refusal.describe("server list"))?;
    Ok(Layout {
        item,
        tile,
        count: count(image, item, abi).ok_or("server list: the item renderer checks no item count")?,
        guild: guild_id(image, tile, abi).ok_or("server list: the guild tile reads no guild id")?,
    })
}

fn items(g: &Gpui, bar: Bar) -> Option<Div> {
    let buttons = chrome::buttons(bar);
    if buttons.is_empty() {
        return None;
    }
    let mut column = g.style(g.gap(g.flex_col(g.flex(g.div())), 8.0), |style| {
        style.align_items(AlignItems::Center);
        style.px::<4>(style.layout.padding, 4.0);
    });
    for button in &buttons {
        column = match (&button.icon, button.text) {
            (Some(icon), _) => g.icon_button(column, button.key, icon, button.tooltip, button.active, chrome::clicked),
            (None, Some(text)) => g.tooltip_button(
                column,
                button.key,
                text,
                Variant::Secondary,
                button.tooltip,
                Some(chrome::clicked),
            ),
            (None, None) => column,
        };
    }
    Some(column)
}

#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn item(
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
    let original = unsafe { ITEM.original() };
    let added = catch_unwind(AssertUnwindSafe(|| {
        let layout = LAYOUT.get()?;
        gpui::readiness().ok()?;
        // SAFETY: state is the server list's state, whose item count the renderer itself reads at this offset.
        let count = unsafe { ((state + layout.count) as *const usize).read_unaligned() };
        let bar = match index {
            0 => Bar::ServersAbove,
            _ if index + 1 == count => Bar::ServersBelow,
            _ => return None,
        };
        items(&Gpui, bar)
    }))
    .ok()
    .flatten();
    let Some(items) = added else {
        return original(out, state, index, a, b, c, d, e);
    };
    let mut element = [0u64; 4];
    original(&mut element, state, index, a, b, c, d, e);
    let g = Gpui;
    let column = g.style(g.flex_col(g.flex(g.div())), |style| {
        style.align_items(AlignItems::Center)
    });
    let column = g.child(g.push_any(column, &mut element), items);
    g.into_any(column, out.cast());
    out
}

fn pill(g: &Gpui, text: &str, color: Option<[f32; 4]>) -> Div {
    let label = g.text(intern(text.to_owned()), 11.0, 700.0, [0.0, 0.0, 1.0, 1.0]);
    g.style(label, |style| {
        style.put(style.layout.position, 1u8);
        style.px::<1>(style.layout.inset + 8, 10.0);
        style.px::<1>(style.layout.inset + 16, -2.0);
        style.px::<1>(style.layout.padding + 8, 4.0);
        style.px::<1>(style.layout.padding + 24, 4.0);
        style.px::<4>(style.layout.corner_radii, 8.0);
        style.background(color.unwrap_or([0.0, 0.74, 0.55, 1.0]));
    })
}

#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn tile(
    out: *mut [u64; 4],
    state: usize,
    guild: usize,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
    h: usize,
    i: usize,
) -> *mut [u64; 4] {
    // SAFETY: set before the entry is patched.
    let original = unsafe { TILE.original() };
    let badge = catch_unwind(AssertUnwindSafe(|| {
        let layout = LAYOUT.get()?;
        if !guild_badges::active() || gpui::readiness().is_err() {
            return None;
        }
        // SAFETY: guild is the guild the tile draws, whose id the tile itself reads at this offset.
        let id = unsafe { ((guild + layout.guild) as *const u64).read_unaligned() };
        guild_badges::badge(id).filter(|badge| badge.is_some())
    }))
    .ok()
    .flatten();
    let Some(Some(badged)) = badge.as_deref() else {
        return original(out, state, guild, a, b, c, d, e, f, h, i);
    };
    let mut element = [0u64; 4];
    original(&mut element, state, guild, a, b, c, d, e, f, h, i);
    let g = Gpui;
    let tile = g.push_any(g.flex(g.div()), &mut element);
    let tile = g.child(tile, pill(&g, &badged.text, badged.color));
    g.into_any(tile, out.cast());
    out
}

pub fn install(image: &Image) -> String {
    let layout = match layout(image) {
        Ok(layout) => layout,
        Err(err) => return err,
    };
    for (at, count, name) in [
        (layout.item, ITEM_ARGUMENTS, "server list: item renderer"),
        (layout.tile, TILE_ARGUMENTS, "server list: guild tile"),
    ] {
        if let Err(refusal) = arguments::forwards(image, at, count) {
            return refusal.describe(name);
        }
    }
    let _ = LAYOUT.set(layout);
    let hooks = [
        Planned::new(layout.item, &ITEM, item as Item),
        Planned::new(layout.tile, &TILE, tile as Tile),
    ];
    // SAFETY: item renders one list item into an AnyElement and is the only function that loads "rail-home", tile
    // is the only one that loads "rail-guild". Both detours forward every argument.
    match unsafe { Hook::install_all(&hooks) } {
        Ok(()) => format!(
            "server list: hooked the item renderer at {:#x} and the guild tile at {:#x}",
            layout.item, layout.tile
        ),
        Err((_, err)) => format!("server list: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::image::Arch;
    use crate::utils::pins::{Offset, Pins};

    #[test]
    fn locates_the_item_renderer_and_the_guild_tile() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let mut pins = Pins::open(&image, "server_list");
            if matches!(image.arch, Arch::Arm64) {
                let (item, tile) = super::functions(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
                pins.address("item_renderer", item);
                pins.address("guild_tile", tile);
                continue;
            }
            let layout = super::layout(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            pins.address("item_renderer", layout.item);
            pins.address("guild_tile", layout.tile);
            pins.pin("item_count_offset", Offset(layout.count));
            pins.pin("guild_id_offset", Offset(layout.guild));
        }
    }

    #[test]
    fn the_hooks_forward_every_argument() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let (item, tile) = super::functions(&image).unwrap();
        assert_eq!(crate::utils::arguments::count(&image, item), Ok(super::ITEM_ARGUMENTS));
        assert_eq!(crate::utils::arguments::count(&image, tile), Ok(super::TILE_ARGUMENTS));
    }
}
