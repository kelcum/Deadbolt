use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use iced_x86::{Decoder, DecoderOptions, Instruction, MemorySize, Mnemonic, OpKind, Register};

use crate::utils::image::{choose, Image, Survivors};

pub static BASICS: OnceLock<Basics> = OnceLock::new();
pub static PREPARED: OnceLock<bool> = OnceLock::new();

pub fn readiness() -> Result<(), &'static str> {
    match PREPARED.get() {
        Some(true) => Ok(()),
        Some(false) => Err("Native settings controls are unavailable on this Discord build."),
        None => Err("Loading..."),
    }
}

// gpui SharedString: tag 0x18 marks a borrowed &'static str; ptr/len follow.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SharedString {
    tag: u64,
    ptr: *const u8,
    len: usize,
}

impl SharedString {
    pub fn new(text: &'static str) -> SharedString {
        SharedString {
            tag: 0x18,
            ptr: text.as_ptr(),
            len: text.len(),
        }
    }
}

pub struct Style {
    pub(super) ptr: *mut u8,
    pub layout: &'static Layout,
}

impl Style {
    pub fn put<T>(&self, at: usize, value: T) {
        // SAFETY: the field offsets come from the host's StyleRefinement formatter.
        unsafe { self.ptr.add(at).cast::<T>().write_unaligned(value) }
    }

    pub fn px<const N: usize>(&self, at: usize, value: f32) {
        self.put(at, [u64::from(value.to_bits()) << 32; N]);
    }

    pub fn width(&self, width: f32) {
        self.put(self.layout.size, (u64::from(width.to_bits()) << 32) | 2);
    }

    pub fn border(&self) {
        self.px::<4>(self.layout.border_widths, 1.0);
        self.put(self.layout.border_color, 1u32);
        self.put(self.layout.border_color + 4, [0.65f32, 0.05, 0.65, 0.18]);
    }

    pub fn background(&self, color: [f32; 4]) {
        let at = self.layout.background;
        self.put(at, 0u64);
        self.put(at + 8, color);
        self.put(at + 0x18, [0u64; 6]);
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub struct Basics {
    pub sign_in: usize,
    pub div_new: usize,
    pub location: usize,
    pub div_flex: usize,
    pub flex_col: usize,
    pub style_mut: usize,
    pub text_block: usize,
    pub div_child: usize,
    pub div_child_button: usize,
    pub div_child_text: usize,
    pub into_any: usize,
    pub push: usize,
    pub children: usize,
}

#[cfg_attr(not(windows), allow(dead_code))]
pub struct Builders {
    pub allocate: usize,
    pub switch_new: usize,
    pub switch_change: usize,
    pub switch_size: usize,
    pub switch_into_div: usize,
    pub button_new: usize,
    pub button_click: usize,
    pub button_size: usize,
    pub button_variant: usize,
    pub layout: Layout,
    pub svg: SvgBuilders,
    pub raster: Raster,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RasterArg {
    Location,
    App,
}

#[derive(PartialEq)]
pub struct Raster {
    pub construct: usize,
    pub add: usize,
    pub style_box: usize,
    pub fourth: RasterArg,
}

impl Raster {
    fn resolve(image: &Image, limit: usize) -> Result<Self, String> {
        // This use of the balance card's PNG constructs an embedded GPUI Img,
        // sets its width and height, then adds it directly to a Div.
        let (args, args32) = abi(image);
        let sites = image
            .find(b"features_ui/orbs/balance_widget_card_asset.png")
            .into_iter()
            .flat_map(|literal| image.lea_refs(literal));
        choose(sites, Survivors::One, |site| {
            let fourth = decode(image, site, 0x20)?
                .into_iter()
                .take_while(|ins| ins.mnemonic() != Mnemonic::Call)
                .filter(|ins| ins.op0_register() == args[3] && ins.op1_kind() == OpKind::Memory)
                .find_map(|ins| match ins.mnemonic() {
                    Mnemonic::Lea if ins.is_ip_rel_memory_operand() => Some(RasterArg::Location),
                    Mnemonic::Mov if !ins.is_ip_rel_memory_operand() => Some(RasterArg::App),
                    _ => None,
                })
                .ok_or("fourth argument not set")?;
            let calls = direct_calls(image, site, 0x85, false)?;
            let [construct, width, height, add] = calls[..] else {
                return Err(format!("{} calls after the asset, not 4", calls.len()));
            };
            if fourth == RasterArg::App && !reads_before_call(image, construct, args[3])? {
                return Err("constructor ignores the app".to_owned());
            }
            let style_box = load(image, width, args[1])?;
            let secondary = load(image, height, args[1])?;
            let extent = immediate(image, add, args32[2])?;
            if secondary != style_box || style_box + 8 > extent || extent > limit {
                return Err("unsupported image layout".to_owned());
            }
            Ok(Self {
                construct,
                add,
                style_box,
                fourth,
            })
        })
        .named("native raster image builders")
    }
}

fn reads_before_call(image: &Image, function: usize, register: Register) -> Result<bool, String> {
    Ok(decode(image, function, 0x60)?
        .into_iter()
        .take_while(|ins| ins.mnemonic() != Mnemonic::Call)
        .any(|ins| ins.op_count() > 1 && ins.op1_kind() == OpKind::Register && ins.op1_register() == register))
}

pub struct SvgBuilders {
    pub new: usize,
    pub path: usize,
    pub into_any: usize,
    pub style_box: usize,
}

impl SvgBuilders {
    fn resolve(image: &Image, limit: usize) -> Result<Self, String> {
        let (args, args32) = abi(image);
        let spotify = anchor(image, b"features_ui/platform-spotify.svg")?;
        let new = (5..=6)
            .find_map(|len| {
                let call = decode(image, spotify - len, len).ok()?.decode();
                (call.len() == len).then(|| call_target(image, &call)).flatten()
            })
            .ok_or("SVG constructor missing")?;
        let calls = direct_calls(image, spotify, 0x100, true)?;
        let [path, _, size, .., into_any] = calls.as_slice() else {
            return Err("SVG builders missing".to_owned());
        };
        let style_box = load(image, *size, args[1])?;
        let size = immediate(image, *into_any, args32[2])?;
        if style_box + 8 > size || size > limit {
            return Err("SVG builders use an unsupported layout".to_owned());
        }
        Ok(Self {
            new,
            path: *path,
            into_any: *into_any,
            style_box,
        })
    }
}

#[allow(dead_code)]
pub struct Layout {
    pub size: usize,
    pub max_size: usize,
    pub padding: usize,
    pub gap: usize,
    pub align_items: usize,
    pub justify_content: usize,
    pub corner_radii: usize,
    pub border_widths: usize,
    pub border_color: usize,
    pub background: usize,
    pub position: usize,
    pub inset: usize,
    pub text_color: usize,
    pub font_size: usize,
    pub font_weight: usize,
    pub line_height: usize,
    pub min_size: usize,
    pub overflow: usize,
    pub opacity: usize,
    pub flex_wrap: usize,
    pub flex_basis: usize,
    pub flex_grow: usize,
    pub flex_shrink: usize,
}

impl Layout {
    fn fields<'a>(image: &'a Image, formatter: usize) -> Result<HashMap<&'a [u8], usize>, String> {
        let (args, args32) = abi(image);
        let code = image.read(formatter, 0xe00).ok_or("style formatter outside image")?;
        let mut fields = HashMap::new();
        let (mut blocks, mut seen, mut this) = (vec![formatter], HashSet::new(), None);
        while let Some(start) = blocks.pop() {
            if !seen.insert(start) {
                continue;
            }
            let (mut name, mut length, mut offset, mut pushed) = (None, None, None, None);
            for ins in Decoder::with_ip(64, &code[start - formatter..], start as u64, DecoderOptions::NONE) {
                match (ins.mnemonic(), ins.op0_kind(), ins.op1_kind()) {
                    (Mnemonic::Lea, OpKind::Register, OpKind::Memory)
                        if ins.op0_register() == args[1] && ins.is_ip_rel_memory_operand() =>
                    {
                        name = Some(ins.ip_rel_memory_address() as usize);
                    }
                    (Mnemonic::Lea, OpKind::Register, OpKind::Memory)
                        if ins.op0_register() == args[3]
                            && !matches!(ins.memory_base(), Register::RSP | Register::RIP) =>
                    {
                        this = Some(ins.memory_base());
                        offset = Some(ins.memory_displacement64() as usize);
                    }
                    (Mnemonic::Mov, OpKind::Register, OpKind::Register)
                        if ins.op0_register() == args[3] && Some(ins.op1_register()) == this =>
                    {
                        offset = Some(0);
                    }
                    (Mnemonic::Mov, OpKind::Register, OpKind::Immediate32) if ins.op0_register() == args32[2] => {
                        length = Some(ins.immediate32() as usize);
                    }
                    (Mnemonic::Push, OpKind::Immediate8to64, _) => pushed = Some(ins.immediate8to64() as usize),
                    (Mnemonic::Pop, OpKind::Register, _) if ins.op0_register() == args[2] => length = pushed,
                    (Mnemonic::Call, _, _) => {
                        if let (Some(name), Some(length), Some(offset)) = (name.take(), length.take(), offset.take()) {
                            if let Some(field) = image.read(name, length) {
                                fields.insert(field, offset);
                            }
                        }
                    }
                    (Mnemonic::Ret | Mnemonic::Int3 | Mnemonic::Ud2, _, _) => break,
                    (mnemonic, OpKind::NearBranch64, _) => {
                        let target = ins.near_branch_target() as usize;
                        if (formatter..formatter + code.len()).contains(&target) {
                            blocks.push(target);
                        }
                        if mnemonic == Mnemonic::Jmp {
                            break;
                        }
                    }
                    (Mnemonic::Jmp, _, _) => break,
                    _ => {}
                }
            }
        }
        Ok(fields)
    }

    fn resolve(image: &Image) -> Result<Self, String> {
        let formatter = anchor(image, b"StyleRefinement")?;
        let fields = Self::fields(image, formatter)?;
        let at = |field: &[u8]| {
            fields
                .get(field)
                .copied()
                .ok_or_else(|| format!("style formatter field {} missing", String::from_utf8_lossy(field)))
        };
        let text = Self::fields(image, anchor(image, b"TextStyleRefinement")?)?;
        let text_base = at(b"text")?;
        let text_field = |name: &[u8]| {
            text.get(name)
                .map(|&at| text_base + at)
                .ok_or_else(|| format!("text formatter field {} missing", String::from_utf8_lossy(name)))
        };
        Ok(Self {
            size: at(b"size")?,
            max_size: at(b"max_size")?,
            padding: at(b"padding")?,
            gap: at(b"gap")?,
            align_items: at(b"align_items")?,
            justify_content: at(b"justify_content")?,
            corner_radii: at(b"corner_radii")?,
            border_widths: at(b"border_widths")?,
            border_color: at(b"border_color")?,
            background: at(b"background")?,
            position: at(b"position")?,
            inset: at(b"inset")?,
            text_color: text_field(b"color")?,
            font_size: text_field(b"font_size")?,
            font_weight: text_field(b"font_weight")?,
            line_height: text_field(b"line_height")?,
            min_size: at(b"min_size")?,
            overflow: at(b"overflow")?,
            opacity: at(b"opacity")?,
            flex_wrap: at(b"flex_wrap")?,
            flex_basis: at(b"flex_basis")?,
            flex_grow: at(b"flex_grow")?,
            flex_shrink: at(b"flex_shrink")?,
        })
    }
}

pub fn abi(image: &Image) -> ([Register; 4], [Register; 4]) {
    if image.read(image.base, 4) == Some(&b"\x7fELF"[..]) {
        (
            [Register::RDI, Register::RSI, Register::RDX, Register::RCX],
            [Register::EDI, Register::ESI, Register::EDX, Register::ECX],
        )
    } else {
        (
            [Register::RCX, Register::RDX, Register::R8, Register::R9],
            [Register::ECX, Register::EDX, Register::R8D, Register::R9D],
        )
    }
}

fn decode<'a>(image: &'a Image, start: usize, len: usize) -> Result<Decoder<'a>, String> {
    let code = image.read(start, len).ok_or("GPUI code outside image")?;
    Ok(Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE))
}

pub fn call_target(image: &Image, ins: &Instruction) -> Option<usize> {
    if ins.mnemonic() != Mnemonic::Call {
        return None;
    }
    branch_target(image, ins)
}

pub(super) fn branch_target(image: &Image, ins: &Instruction) -> Option<usize> {
    match ins.op0_kind() {
        OpKind::NearBranch64 => Some(ins.near_branch_target() as usize),
        OpKind::Memory if ins.is_ip_rel_memory_operand() => {
            let slot = image.read(ins.ip_rel_memory_address() as usize, 8)?;
            let target = usize::from_le_bytes(slot.try_into().ok()?);
            let code = image.code()?;
            (code.base..code.base + code.size).contains(&target).then_some(target)
        }
        _ => None,
    }
}

pub fn direct_calls(image: &Image, start: usize, len: usize, through_return: bool) -> Result<Vec<usize>, String> {
    Ok(decode(image, start, len)?
        .into_iter()
        .take_while(|ins| !through_return || ins.mnemonic() != Mnemonic::Ret)
        .filter_map(|ins| call_target(image, &ins))
        .collect())
}

pub fn anchor(image: &Image, key: &[u8]) -> Result<usize, String> {
    let sites: Vec<_> = image
        .find(key)
        .into_iter()
        .flat_map(|addr| image.lea_refs(addr))
        .collect();
    match sites.as_slice() {
        [] => Err(format!("GPUI anchor {:?} is missing", String::from_utf8_lossy(key))),
        [site] => Ok(*site),
        sites => Err(format!(
            "GPUI anchor {:?} is ambiguous ({} leas)",
            String::from_utf8_lossy(key),
            sites.len()
        )),
    }
}

fn load(image: &Image, func: usize, base: Register) -> Result<usize, String> {
    decode(image, func, 0x150)?
        .into_iter()
        .find(|ins| ins.mnemonic() == Mnemonic::Mov && ins.op1_kind() == OpKind::Memory && ins.memory_base() == base)
        .map(|ins| ins.memory_displacement64() as usize)
        .ok_or_else(|| "GPUI setter field missing".to_owned())
}

fn immediate(image: &Image, func: usize, register: Register) -> Result<usize, String> {
    decode(image, func, 0x150)?
        .into_iter()
        .find(|ins| {
            ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == register && ins.op1_kind() == OpKind::Immediate32
        })
        .map(|ins| ins.immediate32() as usize)
        .ok_or_else(|| "GPUI setter size missing".to_owned())
}

fn callback_layout(image: &Image, setter: usize) -> Result<(usize, usize), String> {
    // The two stores after the allocator put the Rc data and vtable in the
    // widget. They are followed by the widget's size for the return copy.
    let code: Vec<Instruction> = decode(image, setter, 0x150)?.into_iter().collect();
    let (data, vtable, size) = code
        .windows(4)
        .find_map(|window| {
            let [data, lea, vtable, size] = window else { return None };
            (data.mnemonic() == Mnemonic::Mov
                && data.op0_kind() == OpKind::Memory
                && data.op1_kind() == OpKind::Register
                && lea.mnemonic() == Mnemonic::Lea
                && lea.is_ip_rel_memory_operand()
                && vtable.mnemonic() == Mnemonic::Mov
                && vtable.op0_kind() == OpKind::Memory
                && vtable.memory_base() == data.memory_base()
                && vtable.op1_kind() == OpKind::Register
                && vtable.op1_register() == lea.op0_register()
                && size.mnemonic() == Mnemonic::Mov
                && size.op0_register() == Register::ECX
                && size.op1_kind() == OpKind::Immediate32)
                .then(|| {
                    (
                        data.memory_displacement64() as usize,
                        vtable.memory_displacement64() as usize,
                        size.immediate32() as usize,
                    )
                })
        })
        .ok_or("GPUI callback setter stores missing")?;
    if data.checked_add(8) != Some(vtable) || vtable + 8 > size {
        return Err("GPUI callback widget layout changed".to_owned());
    }
    Ok((data, size))
}

pub fn install(image: &Image, developer_mode: usize) -> Result<(), String> {
    let basics = basics(image, developer_mode)?;
    BASICS
        .set(basics)
        .map_err(|_| "GPUI builders already located".to_owned())
}

pub(super) fn basics(image: &Image, developer_mode: usize) -> Result<Basics, String> {
    let (args, _) = abi(image);
    let sign_in = anchor(image, b"phoenix-updates-sign-in")?;
    let test = anchor(image, b"phoenix-external-test")?;
    let buttons = direct_calls(image, test, 0x1b0, false)?;
    let [_, _, _, _, _, _, _, row, ..] = buttons.as_slice() else {
        return Err("External token row builders missing".to_owned());
    };
    let calls = direct_calls(image, *row, 0x300, true)?;
    let [div_new, _, pad_axes, div_flex, _, _, _, _, text_block, .., div_child_button, div_child] = calls.as_slice()
    else {
        return Err("Settings row builders missing".to_owned());
    };
    let style_mut = *direct_calls(image, *pad_axes, 0x60, true)?
        .first()
        .ok_or("ActionRow style accessor missing")?;

    let (location, flex_col) = (developer_mode.saturating_sub(0x100)..developer_mode)
        .rev()
        .find_map(|site| {
            let lea = decode(image, site, 0x10).ok()?.decode();
            if lea.mnemonic() != Mnemonic::Lea || lea.op0_register() != args[1] || !lea.is_ip_rel_memory_operand() {
                return None;
            }
            let calls = direct_calls(image, site, developer_mode - site, false).ok()?;
            match calls.as_slice() {
                [new, flex, flex_col, ..] if new == div_new && flex == div_flex => {
                    Some((lea.ip_rel_memory_address() as usize, *flex_col))
                }
                _ => None,
            }
        })
        .ok_or("Developer Mode row builders missing")?;

    let calls = direct_calls(image, *div_child, 0x80, true)?;
    let [into_any, push, ..] = calls.as_slice() else {
        return Err("native Div child storage missing".to_owned());
    };
    let mut children = None;
    for ins in decode(image, *div_child, 0x80)? {
        if call_target(image, &ins) == Some(*push) {
            break;
        }
        if ins.mnemonic() == Mnemonic::Lea
            && ins.op0_register() == args[0]
            && !matches!(ins.memory_base(), Register::RSP | Register::RBP | Register::RIP)
        {
            children = Some(ins.memory_displacement64() as usize);
        }
    }
    let children = children.ok_or("Div child storage field missing")?;
    let mut texts: Vec<usize> = super::modal::callers(image, *push)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .filter(|function| function != div_child)
        .collect();
    texts.sort_unstable();
    texts.dedup();
    texts.retain(|&function| {
        let Ok(calls) = direct_calls(image, function, 0xd0, true) else {
            return false;
        };
        let [convert, sibling, ..] = calls.as_slice() else {
            return false;
        };
        let Ok(convert) = decode(image, *convert, 0xe0) else {
            return false;
        };
        let compares: Vec<u8> = convert
            .into_iter()
            .filter(|ins| {
                ins.mnemonic() == Mnemonic::Cmp
                    && ins.op0_register() == Register::CL
                    && ins.op1_kind() == OpKind::Immediate8
            })
            .map(|ins| ins.immediate8())
            .collect();
        compares.contains(&0xFF) && compares.contains(&0x19) && sibling == push
    });
    let [div_child_text] = texts[..] else {
        return Err(format!(
            "Div SharedString child builder not unique ({} matches)",
            texts.len()
        ));
    };

    Ok(Basics {
        sign_in,
        div_new: *div_new,
        location,
        div_flex: *div_flex,
        flex_col,
        style_mut,
        text_block: *text_block,
        div_child: *div_child,
        div_child_button: *div_child_button,
        div_child_text,
        into_any: *into_any,
        push: *push,
        children,
    })
}

pub struct Sidebar {
    pub render: usize,
    pub nav: usize,
    pub page_at: usize,
    pub label: usize,
    pub label_ctor: usize,
    pub normalize: usize,
    pub parent: usize,
    pub page_name: usize,
    pub write_str: usize,
    pub table: usize,
    pub table_starts: Vec<usize>,
    pub table_ends: Vec<usize>,
    pub bounds: Vec<usize>,
    pub icon_table: usize,
    pub icon_sites: Vec<usize>,
    pub icons: Vec<u16>,
}

fn page_read(image: &Image, function: usize, arg: Register) -> Option<usize> {
    let mut copies = vec![arg];
    decode(image, function, 0x200).ok()?.into_iter().find_map(|ins| {
        if ins.op0_kind() == OpKind::Register {
            copies.retain(|&copy| copy != ins.op0_register());
            if ins.mnemonic() == Mnemonic::Mov
                && ins.op1_kind() == OpKind::Register
                && copies.contains(&ins.op1_register())
            {
                copies.push(ins.op0_register());
            }
        }
        let reads = match ins.mnemonic() {
            Mnemonic::Mov => ins.op1_kind() == OpKind::Memory,
            Mnemonic::Cmp => ins.op0_kind() == OpKind::Memory,
            _ => false,
        };
        (reads
            && ins.memory_size() == MemorySize::UInt8
            && ins.memory_index() == Register::None
            && copies.contains(&ins.memory_base()))
        .then(|| ins.memory_displacement64() as usize)
    })
}

pub fn sidebar(image: &Image, developer_mode: usize, icons: &[&str]) -> Result<Sidebar, String> {
    const SECTIONS: usize = 6;
    const ENTRY: usize = 0x40;
    let (args, _) = abi(image);
    let bytes = if args[0] == Register::RDI {
        [Register::DIL, Register::SIL]
    } else {
        [Register::CL, Register::DL]
    };

    let render = image
        .function_start(developer_mode)
        .ok_or("settings section renderer missing")?;
    let page_at = page_read(image, render, args[1]).ok_or("settings active page field missing")?;

    // The settings view stores a new page byte, then calls the nav bridge.
    let stores = image
        .find_code(&(page_at as u32).to_le_bytes())
        .unwrap_or_default()
        .into_iter()
        .flat_map(|hit| [(hit, hit.wrapping_sub(2)), (hit, hit.wrapping_sub(3))]);
    let nav = choose(stores, Survivors::Agree, |(hit, store)| {
        let mut code = decode(image, store, 0x30)?;
        let ins = code.decode();
        if ins.mnemonic() != Mnemonic::Mov
            || ins.op0_kind() != OpKind::Memory
            || ins.memory_size() != MemorySize::UInt8
            || matches!(ins.memory_base(), Register::RBP | Register::RSP)
            || ins.memory_displacement64() as usize != page_at
            || ins.next_ip() as usize != hit + 4
        {
            return Err(format!("no page store at {store:#x}"));
        }
        let nav = code
            .into_iter()
            .take(4)
            .find(|ins| ins.mnemonic() == Mnemonic::Call)
            .and_then(|ins| call_target(image, &ins))
            .ok_or_else(|| format!("no call after the page store at {store:#x}"))?;
        if page_read(image, nav, args[0]) != Some(page_at) {
            return Err(format!("{nav:#x} reads another page field"));
        }
        Ok(nav)
    })
    .named("settings nav bridge")?;

    // The row builder indexes the section table right after loading it.
    let mut loops = Vec::new();
    for id in image.find(b"USER_SETTINGS_USER_SECTION") {
        for slot in image.find(&id.to_le_bytes()) {
            for site in image.lea_refs(slot - 8) {
                let code: Vec<_> = decode(image, site, 0x10)?.into_iter().take(2).collect();
                if let [lea, load] = &code[..] {
                    if load.mnemonic() == Mnemonic::Mov
                        && load.op1_kind() == OpKind::Memory
                        && load.memory_index_scale() == 1
                        && (load.memory_base() == lea.op0_register() || load.memory_index() == lea.op0_register())
                    {
                        loops.push((slot - 8, site));
                    }
                }
            }
        }
    }
    let [(table, row_loop)] = loops[..] else {
        return Err(format!("settings section table not unique ({} matches)", loops.len()));
    };

    // Each loader of the table may bound a loop by the table size, or point at its end.
    let table_starts = image.lea_refs(table);
    let (mut table_ends, mut bounds) = (Vec::new(), Vec::new());
    for &site in &table_starts {
        let function = image
            .function_start(site)
            .ok_or("settings table loader outside a function")?;
        for ins in decode(image, function, site + 0x60 - function)? {
            let ip = ins.ip() as usize;
            if ip + 0x20 >= site
                && ip < site + 0x60
                && ins.mnemonic() == Mnemonic::Cmp
                && ins.op1_kind() == OpKind::Immediate32to64
                && ((SECTIONS - 1) * ENTRY..=(SECTIONS + 1) * ENTRY).contains(&(ins.immediate32to64() as usize))
                && ins.immediate32to64() % 8 == 0
            {
                bounds.push(ins.next_ip() as usize - 4);
            }
            if (site..site + 0x20).contains(&ip)
                && ins.mnemonic() == Mnemonic::Lea
                && ins.is_ip_rel_memory_operand()
                && ins.ip_rel_memory_address() as usize == table + SECTIONS * ENTRY
            {
                table_ends.push(ip);
            }
        }
    }
    bounds.sort_unstable();
    bounds.dedup();
    if !bounds.iter().any(|&bound| bound < row_loop && bound + 0x20 > row_loop) {
        return Err("settings row loop bound missing".to_owned());
    }

    let mut callees = direct_calls(image, row_loop, 0x2000, false)?;
    callees.sort_unstable();
    callees.dedup();
    let labels: Vec<_> = callees.iter().copied().filter(|&function| {
        let head: Vec<_> = decode(image, function, 0x20).map(|code| code.into_iter().take(4).collect()).unwrap_or_default();
        matches!(&head[..], [push, sub, mov, movzx]
            if push.mnemonic() == Mnemonic::Push
                && sub.mnemonic() == Mnemonic::Sub && sub.op0_register() == Register::RSP
                && mov.mnemonic() == Mnemonic::Mov && mov.op0_register() == push.op0_register() && mov.op1_register() == args[0]
                && movzx.mnemonic() == Mnemonic::Movzx && movzx.op1_register() == bytes[1])
    }).collect();
    let [label] = labels[..] else {
        return Err(format!("settings row label not unique ({} matches)", labels.len()));
    };
    // Every label arm jumps to the shared constructor call.
    let tail = decode(image, label, 0x80)?
        .into_iter()
        .find(|ins| ins.mnemonic() == Mnemonic::Jmp && ins.op0_kind() == OpKind::NearBranch64)
        .ok_or("settings row label arms missing")?
        .near_branch_target() as usize;
    let code: Vec<_> = decode(image, tail, 0x10)?.into_iter().take(2).collect();
    let label_ctor = match &code[..] {
        [mov, call] if mov.mnemonic() == Mnemonic::Mov && mov.op0_register() == args[0] => call_target(image, call),
        _ => None,
    }
    .ok_or("settings row label constructor missing")?;

    let normalizers: Vec<_> = callees
        .iter()
        .copied()
        .filter(|&function| {
            let body: Vec<_> = decode(image, function, 0x20)
                .map(|code| {
                    code.into_iter()
                        .take_while(|ins| ins.mnemonic() != Mnemonic::Ret)
                        .collect()
                })
                .unwrap_or_default();
            body.len() <= 8
                && body.iter().any(|ins| {
                    ins.mnemonic() == Mnemonic::And && ins.op1_kind() == OpKind::Immediate8 && ins.immediate8() == 0x1c
                })
                && body.iter().any(|ins| {
                    ins.mnemonic() == Mnemonic::Cmp && ins.op1_kind() == OpKind::Immediate8 && ins.immediate8() == 4
                })
                && body.iter().any(|ins| ins.mnemonic() == Mnemonic::Cmovne)
        })
        .collect();
    let [normalize] = normalizers[..] else {
        return Err(format!(
            "settings page normalizer not unique ({} matches)",
            normalizers.len()
        ));
    };

    // and arg,0x1c; cmp arg,4; setne al; neg al; or al,1; ret: the parent page lookup.
    let mut parents = Vec::new();
    for tail in image
        .find_code(&[0x0F, 0x95, 0xC0, 0xF6, 0xD8, 0x0C, 0x01, 0xC3])
        .ok_or("executable code range missing")?
    {
        parents.extend((6..=10).map(|len| tail - len).filter(|&start| {
            let code: Vec<_> = decode(image, start, tail - start).map(|code| code.into_iter().collect()).unwrap_or_default();
            matches!(&code[..], [and, cmp]
                if and.mnemonic() == Mnemonic::And && and.op0_register() == bytes[0] && and.op1_kind() == OpKind::Immediate8 && and.immediate8() == 0x1c
                    && cmp.mnemonic() == Mnemonic::Cmp && cmp.op0_register() == bytes[0] && cmp.op1_kind() == OpKind::Immediate8 && cmp.immediate8() == 4)
        }));
    }
    let [parent] = parents[..] else {
        return Err(format!(
            "settings parent page lookup not unique ({} matches)",
            parents.len()
        ));
    };

    // The gear menu ids each row `settings-{page:?}`, and that Debug impl indexes its name tables unchecked.
    let mut page_names = Vec::new();
    for site in image
        .find(b"settings-logout")
        .into_iter()
        .flat_map(|logout| image.lea_refs(logout))
    {
        let (start, end) = image
            .function_bounds(site)
            .ok_or("settings gear menu outside a function")?;
        for ins in decode(image, start, end - start)? {
            if ins.mnemonic() != Mnemonic::Lea || !ins.is_ip_rel_memory_operand() {
                continue;
            }
            let function = ins.ip_rel_memory_address() as usize;
            let code: Vec<_> = decode(image, function, 0x40)
                .map(|code| code.into_iter().take(12).collect())
                .unwrap_or_default();
            let Some(tail) = code
                .iter()
                .position(|ins| matches!(ins.mnemonic(), Mnemonic::Jmp | Mnemonic::Ret))
            else {
                continue;
            };
            let reads_page = code[..tail].iter().any(|ins| {
                ins.mnemonic() == Mnemonic::Movzx
                    && ins.memory_size() == MemorySize::UInt8
                    && ins.memory_base() == args[0]
                    && ins.memory_index() == Register::None
            });
            let tables = code[..tail]
                .iter()
                .filter(|ins| ins.mnemonic() == Mnemonic::Lea && ins.is_ip_rel_memory_operand())
                .count();
            if let (true, 2, Some(write_str)) = (reads_page, tables, branch_target(image, &code[tail])) {
                page_names.push((function, write_str));
            }
        }
    }
    page_names.sort_unstable();
    page_names.dedup();
    let [(page_name, write_str)] = page_names[..] else {
        return Err(format!("settings page name not unique ({} matches)", page_names.len()));
    };

    // The row builder, or a getter it calls, reads a u16 icon id indexed by page.
    let mut icon_tables = Vec::new();
    for (start, len) in std::iter::once((row_loop, 0x2000)).chain(callees.iter().map(|&function| (function, 0x20))) {
        let Ok(code) = decode(image, start, len) else { continue };
        let code: Vec<_> = code
            .into_iter()
            .take_while(|ins| len == 0x2000 || ins.mnemonic() != Mnemonic::Ret)
            .collect();
        icon_tables.extend(code.windows(2).filter_map(|pair| {
            let [lea, load] = pair else { return None };
            (lea.mnemonic() == Mnemonic::Lea
                && lea.is_ip_rel_memory_operand()
                && matches!(load.mnemonic(), Mnemonic::Movzx | Mnemonic::Mov)
                && load.memory_size() == MemorySize::UInt16
                && load.memory_base() == lea.op0_register()
                && load.memory_index_scale() == 2)
                .then(|| lea.ip_rel_memory_address() as usize)
        }));
    }
    icon_tables.sort_unstable();
    icon_tables.dedup();
    let [icon_table] = icon_tables[..] else {
        return Err(format!(
            "settings icon table not unique ({} matches)",
            icon_tables.len()
        ));
    };
    let icon_sites = image.lea_refs(icon_table);

    let first = icons.first().ok_or("no native icons requested")?;
    let names = icon_names(image, first)?;
    let icons = icons
        .iter()
        .map(|&path| {
            names
                .iter()
                .find(|(name, _)| name == path)
                .map(|&(_, id)| id)
                .ok_or_else(|| format!("native icon {path} not found"))
        })
        .collect::<Result<_, _>>()?;

    Ok(Sidebar {
        render,
        nav,
        page_at,
        label,
        label_ctor,
        normalize,
        parent,
        page_name,
        write_str,
        table,
        table_starts,
        table_ends,
        bounds,
        icon_table,
        icon_sites,
        icons,
    })
}

// Every IconName path with its id, from the catalog holding first.
pub fn icon_names(image: &Image, first: &str) -> Result<Vec<(String, u16)>, String> {
    // IconName records are 0x50 bytes; the packed asset catalog uses a different index.
    let path = |record: usize| {
        let descriptor = usize::from_le_bytes(image.read(record + 0x10, 8)?.try_into().ok()?);
        let slice = image.read(descriptor.wrapping_add(0x18), 16)?;
        let path = image.read(
            usize::from_le_bytes(slice[..8].try_into().ok()?),
            usize::from_le_bytes(slice[8..].try_into().ok()?),
        )?;
        (path.starts_with(b"icons/") && path.ends_with(b".svg")).then_some(path)
    };
    let first = first.as_bytes();
    let mut catalogs: Vec<usize> = image
        .find(first)
        .into_iter()
        .flat_map(|string| image.pointer_refs(string))
        .filter(|&slice| image.read(slice + 8, 8) == Some(&first.len().to_le_bytes()[..]))
        .flat_map(|slice| image.pointer_refs(slice - 0x18))
        .map(|slot| slot - 0x10)
        .filter(|&record| path(record) == Some(first))
        .map(|mut record| {
            while path(record - 0x50).is_some() {
                record -= 0x50;
            }
            record
        })
        .collect();
    catalogs.sort_unstable();
    catalogs.dedup();
    catalogs.retain(|&catalog| !image.lea_refs(catalog).is_empty());
    let [catalog] = catalogs[..] else {
        return Err(format!("native icon table not unique ({} matches)", catalogs.len()));
    };
    let name = |id: usize| Some(String::from_utf8_lossy(path(catalog + id * 0x50)?).into_owned());
    Ok((0..usize::from(u16::MAX))
        .map_while(|id| Some((name(id)?, id as u16)))
        .collect())
}

pub fn asset_loader(image: &Image) -> Result<usize, String> {
    const FIRST_ASSET: &[u8] = b"features_ui/active-developer.svg";
    let (args, _) = abi(image);
    let mut loaders = Vec::new();
    for path in image.find(FIRST_ASSET) {
        let mut record = Vec::from(path.to_le_bytes());
        record.extend(FIRST_ASSET.len().to_le_bytes());
        record.extend(0usize.to_le_bytes());
        for record in image.find(&record) {
            for bundle in image.find(&record.to_le_bytes()) {
                // The loader passes the bundle as its lookup's second argument.
                for site in image.lea_refs(bundle) {
                    if decode(image, site, 7)?.decode().op0_register() == args[1] {
                        loaders.extend(image.function_start(site));
                    }
                }
            }
        }
    }
    loaders.sort_unstable();
    loaders.dedup();
    match loaders[..] {
        [loader] => Ok(loader),
        _ => Err("native artwork asset loader not unique".to_owned()),
    }
}

pub fn builders(
    image: &Image,
    developer_mode: usize,
    basics: &Basics,
    switch: usize,
    button: usize,
    svg: usize,
) -> Result<Builders, String> {
    let switches = direct_calls(image, developer_mode, 0x202, false)?;
    let [switch_new, _, _, _, _, _, _, on_change, switch_into_div, ..] = switches.as_slice() else {
        return Err("Developer Mode switch builders missing".to_owned());
    };
    let (switch_change, switch_size) = callback_layout(image, *on_change)?;
    if switch_size > switch {
        return Err("Developer Mode switch layout changed".to_owned());
    }
    let allocate = *direct_calls(image, *on_change, 0x80, true)?
        .first()
        .ok_or("GPUI callback allocator missing")?;

    let buttons = direct_calls(image, basics.sign_in, 0x1b0, false)?;
    let [button_new, on_click, ..] = buttons.as_slice() else {
        return Err("Updates sign-in button builders missing".to_owned());
    };
    let (button_click, button_size) = callback_layout(image, *on_click)?;
    if button_size > button {
        return Err("Updates sign-in button exceeds its buffer".to_owned());
    }
    let button_variant = decode(image, basics.sign_in, 0x50)?
        .into_iter()
        .find(|ins| {
            ins.mnemonic() == Mnemonic::Mov
                && ins.memory_size() == MemorySize::UInt8
                && !matches!(ins.memory_base(), Register::RSP | Register::RBP)
                && ins.op1_kind() == OpKind::Immediate8
                && ins.immediate8() == 0
        })
        .ok_or("Updates sign-in button variant missing")?
        .memory_displacement64() as usize;
    if button_variant >= button_size {
        return Err("Updates sign-in button variant outside its buffer".to_owned());
    }
    Ok(Builders {
        allocate,
        switch_new: *switch_new,
        switch_change,
        switch_size,
        switch_into_div: *switch_into_div,
        button_new: *button_new,
        button_click,
        button_size,
        button_variant,
        layout: Layout::resolve(image)?,
        svg: SvgBuilders::resolve(image, svg)?,
        raster: Raster::resolve(image, svg)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;

    fn located(
        variable: &str,
        buffers: [usize; 3],
        widgets: [usize; 6],
        page_at: usize,
    ) -> Option<(Vec<u64>, Image, Basics, Builders, Sidebar, usize)> {
        let (memory, image) = load(variable)?;
        let developer_mode = anchor(&image, b"set-devmode").unwrap();
        let basics = basics(&image, developer_mode).unwrap();
        let [switch, button, svg] = buffers;
        let builders = builders(&image, developer_mode, &basics, switch, button, svg).unwrap();
        let l = &builders.layout;
        assert_eq!(
            [
                l.size,
                l.max_size,
                l.padding,
                l.gap,
                l.align_items,
                l.justify_content,
                l.corner_radii,
                l.border_widths
            ],
            [0x1e8, 0x208, 0x198, 0x1b8, 0x279, 0x27c, 0x130, 0x110],
        );
        assert_eq!(
            [
                l.border_color,
                l.background,
                l.position,
                l.inset,
                l.text_color,
                l.font_size,
                l.font_weight,
                l.line_height
            ],
            [0x250, 0x150, 0x275, 0x1c8, 0x88, 0x38, 0x30, 0x58],
        );
        assert_eq!(
            [
                l.min_size,
                l.overflow,
                l.opacity,
                l.flex_wrap,
                l.flex_basis,
                l.flex_grow,
                l.flex_shrink
            ],
            [0x1f8, 0x270, 0x100, 0x276, 0x238, 0xf0, 0xf8],
        );
        assert_eq!(
            [
                basics.children,
                builders.switch_change,
                builders.switch_size,
                builders.button_click,
                builders.button_size,
                builders.button_variant
            ],
            widgets,
        );
        assert_eq!([builders.svg.style_box, builders.raster.style_box], [0x410, 0x410]);
        let sidebar = sidebar(
            &image,
            developer_mode,
            &["icons/Settings.svg", "icons/Clock.svg", "icons/QrCode.svg"],
        )
        .unwrap();
        assert_eq!((sidebar.page_at, &sidebar.icons[..]), (page_at, &[547, 136, 510][..]));
        let loader = asset_loader(&image).unwrap();
        Some((memory, image, basics, builders, sidebar, loader))
    }

    #[test]
    fn locates_windows_builders() {
        let Some((_memory, image, basics, builders, sidebar, loader)) = located(
            "EQUICORD_TEST_PE",
            [0x258, 0x400, 0x600],
            [0x40, 0x240, 0x258, 0x2c0, 0x330, 0x32c],
            0x5bc,
        ) else {
            return;
        };
        let rva = |addr: usize| addr - image.base;
        let thunk = decode(&image, image.base + 0xc6349e0, 5).unwrap().decode();
        assert_eq!(
            (thunk.mnemonic(), thunk.near_branch_target() as usize),
            (Mnemonic::Jmp, basics.into_any)
        );
        assert_eq!(
            [
                basics.div_new,
                basics.location,
                basics.div_flex,
                basics.flex_col,
                basics.style_mut,
                basics.text_block,
                basics.div_child
            ]
            .map(rva),
            [0xc60be70, 0x13982100, 0xc634480, 0xc634820, 0xc620750, 0xb837c, 0xc5842d0],
        );
        assert_eq!(
            [
                basics.div_child_button,
                basics.div_child_text,
                basics.push,
                builders.allocate,
                builders.switch_new,
                builders.switch_into_div,
                builders.button_new
            ]
            .map(rva),
            [0x7d875f0, 0xc584360, 0xc57fe80, 0x1d112d, 0xd9c8992, 0xc2b27, 0x885677f],
        );
        assert_eq!(
            [
                builders.svg.new,
                builders.svg.path,
                builders.svg.into_any,
                builders.raster.construct,
                builders.raster.add
            ]
            .map(rva),
            [0xc60c070, 0x99708f0, 0x9cff250, 0x975b6a0, 0x9d13d60],
        );
        assert_eq!(builders.raster.fourth, RasterArg::App);
        let s = &sidebar;
        assert_eq!(
            [
                s.render,
                s.nav,
                s.label,
                s.label_ctor,
                s.normalize,
                s.parent,
                s.table,
                s.icon_table,
                loader
            ]
            .map(rva),
            [0x190091, 0x18d4c9, 0x86791f3, 0x9890690, 0x86791cb, 0x8679a15, 0x13981dc0, 0x139a0298, 0x7e36792],
        );
        assert_eq!(
            [&s.table_starts, &s.table_ends, &s.bounds, &s.icon_sites]
                .map(|sites| sites.iter().map(|&site| rva(site)).collect::<Vec<_>>()),
            [
                vec![0x18f7b0, 0x1c721a, 0x1c72e6],
                vec![0x18f7bf],
                vec![0x18f7df, 0x1c7209],
                vec![0x1c781f]
            ],
        );
    }

    #[test]
    fn locates_linux_builders() {
        let Some((_memory, image, basics, builders, sidebar, loader)) = located(
            "EQUICORD_TEST_ELF",
            [0x258, 0x400, 0x600],
            [0x40, 0x240, 0x258, 0x2b0, 0x320, 0x31c],
            0x5bc,
        ) else {
            return;
        };
        let rva = |addr: usize| addr - image.base;
        assert_eq!(
            [
                basics.div_new,
                basics.location,
                basics.div_flex,
                basics.flex_col,
                basics.style_mut,
                basics.div_child,
                basics.div_child_button
            ]
            .map(rva),
            [0xb1319e0, 0x1aabdef0, 0xb4015b0, 0xb401630, 0xb132bd0, 0xb140830, 0x1525c55a],
        );
        assert_eq!(
            [
                basics.div_child_text,
                basics.into_any,
                basics.push,
                builders.allocate,
                builders.switch_new,
                builders.switch_into_div,
                builders.button_new
            ]
            .map(rva),
            [0xb6c6f70, 0xb133670, 0xb132f30, 0xab203c0, 0x155da3de, 0xc1f94d9, 0x15c34101],
        );
        assert_eq!(
            [
                builders.svg.new,
                builders.svg.path,
                builders.svg.into_any,
                builders.raster.construct,
                builders.raster.add
            ]
            .map(rva),
            [0xb4ed0f0, 0xb4ed160, 0xb4f0d30, 0x164d48e0, 0x16dc4b60],
        );
        let s = &sidebar;
        assert_eq!(
            [
                s.render,
                s.nav,
                s.label,
                s.label_ctor,
                s.normalize,
                s.parent,
                s.table,
                s.icon_table,
                loader
            ]
            .map(rva),
            [0xc08346b, 0xc063f8f, 0xc0753af, 0xaf85ad0, 0xc0703ce, 0xc081bc3, 0x1aabdce0, 0x2815520, 0xbe54f98],
        );
        assert_eq!(
            [&s.table_starts, &s.table_ends, &s.bounds, &s.icon_sites]
                .map(|sites| sites.iter().map(|&site| rva(site)).collect::<Vec<_>>()),
            [
                vec![0xc2cf1a5, 0xc327f70, 0xc327fff, 0xc35aa5b],
                vec![0xc2cf1b5],
                vec![0xc327f66, 0xc35aa6a, 0xc35aaaa],
                vec![0xc075a6d]
            ],
        );
    }
}
