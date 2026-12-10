use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use iced_x86::{
    Code, Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, MemorySize, Mnemonic, OpAccess,
    OpKind, Register,
};

use crate::utils::image::{choose, unique, Format, Image, Survivors};

pub static BASICS: OnceLock<Basics> = OnceLock::new();
pub static PREPARED: OnceLock<Readiness> = OnceLock::new();

pub enum Readiness {
    Ready,
    Unavailable,
}

pub fn readiness() -> Result<(), &'static str> {
    match PREPARED.get() {
        Some(Readiness::Ready) => Ok(()),
        Some(Readiness::Unavailable) => Err("Native settings controls are unavailable on this Discord build."),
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

pub enum Length {
    Px(f32),
    Percent(f32),
}

impl Length {
    fn encoded(self) -> u64 {
        match self {
            Length::Px(px) => u64::from(px.to_bits()) << 32,
            Length::Percent(fraction) => (u64::from(fraction.to_bits()) << 32) | 2,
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

    pub fn some<T>(&self, at: usize, value: T) {
        self.put(at, 1u32);
        self.put(at + 4, value);
    }

    pub fn lengths<const N: usize>(&self, at: usize, length: Length) {
        self.put(at, [length.encoded(); N]);
    }

    pub fn px<const N: usize>(&self, at: usize, value: f32) {
        self.lengths::<N>(at, Length::Px(value));
    }

    pub fn align_items(&self, align: super::AlignItems) {
        self.put(self.layout.align_items, align);
    }

    pub fn justify_content(&self, justify: super::Align) {
        self.put(self.layout.justify_content, justify);
    }

    pub fn width(&self, width: f32) {
        self.lengths::<1>(self.layout.size, Length::Percent(width));
    }

    pub fn opacity(&self, opacity: f32) {
        self.some(self.layout.opacity, opacity);
    }

    pub fn grow(&self) {
        self.put(self.layout.flex_grow, (u64::from(1.0f32.to_bits()) << 32) | 1);
    }

    pub fn border(&self) {
        self.px::<4>(self.layout.border_widths, 1.0);
        self.some(self.layout.border_color, [0.65f32, 0.05, 0.65, 0.18]);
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
    pub svg: Result<SvgBuilders, String>,
    pub raster: Result<Raster, String>,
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
        let sites = image.string_refs(b"features_ui/orbs/balance_widget_card_asset.png");
        choose(sites, Survivors::One, |site| {
            let setup: Vec<Instruction> = decode(image, site, 0x20)?.into_iter().collect();
            if !setup.iter().any(|ins| ins.mnemonic() == Mnemonic::Call) {
                return Err("no call follows the asset".to_owned());
            }
            let fourth = setup
                .into_iter()
                .take_while(|ins| ins.mnemonic() != Mnemonic::Call)
                .filter(|ins| {
                    ins.op0_kind() == OpKind::Register
                        && ins.op0_register().full_register() == args[3]
                        && !matches!(ins.mnemonic(), Mnemonic::Cmp | Mnemonic::Test)
                })
                .last()
                .ok_or("fourth argument not set")?;
            let fourth = match (fourth.mnemonic(), fourth.op1_kind()) {
                _ if fourth.op0_register() != args[3] => {
                    return Err("fourth argument set in part".to_owned());
                }
                (Mnemonic::Lea, OpKind::Memory) if fourth.is_ip_rel_memory_operand() => RasterArg::Location,
                (Mnemonic::Mov, OpKind::Memory) if !fourth.is_ip_rel_memory_operand() => RasterArg::App,
                (Mnemonic::Mov, OpKind::Register) => RasterArg::App,
                _ => return Err(format!("fourth argument set by an unknown {:?}", fourth.mnemonic())),
            };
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
    #[cfg_attr(not(windows), allow(dead_code))]
    pub display: usize,
}

impl Layout {
    fn fields(image: &Image, formatter: usize) -> Result<HashMap<&[u8], usize>, String> {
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
            display: at(b"display")?,
        })
    }
}

pub fn abi(image: &Image) -> ([Register; 4], [Register; 4]) {
    match image.format {
        Format::Elf => (
            [Register::RDI, Register::RSI, Register::RDX, Register::RCX],
            [Register::EDI, Register::ESI, Register::EDX, Register::ECX],
        ),
        Format::Pe | Format::MachO | Format::Raw => (
            [Register::RCX, Register::RDX, Register::R8, Register::R9],
            [Register::ECX, Register::EDX, Register::R8D, Register::R9D],
        ),
    }
}

fn decode(image: &Image, start: usize, len: usize) -> Result<Decoder<'_>, String> {
    Ok(image.decoder(start, len).ok_or("GPUI code outside image")?)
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
            let target = image.read_usize(ins.ip_rel_memory_address() as usize)?;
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
    let sites: Vec<_> = image.string_refs(key);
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
        .find_map(|ins| mov_imm32(&ins, register))
        .ok_or_else(|| "GPUI setter size missing".to_owned())
}

pub(super) fn mov_imm32(ins: &Instruction, register: Register) -> Option<usize> {
    (ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == register && ins.op1_kind() == OpKind::Immediate32)
        .then(|| ins.immediate32() as usize)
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
    let mut texts: Vec<usize> = image
        .callers(*push)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Bound {
    pub at: usize,
    pub limit: u32,
}

pub struct TableRead {
    pub start: usize,
    pub ends: Vec<usize>,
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
    pub table_end: usize,
    pub entry: usize,
    pub table_reads: Vec<TableRead>,
    pub native_starts: Vec<usize>,
    pub bounds: Vec<Bound>,
    pub last_section: u8,
    pub last_native_page: u8,
    pub last_section_tests: Vec<usize>,
    pub icon_table: usize,
    pub icon_sites: Vec<usize>,
    pub icons: Vec<u16>,
}

fn page_read(image: &Image, function: usize, arg: Register) -> Option<usize> {
    let (mut copies, mut spills) = (vec![arg], Vec::new());
    decode(image, function, 0x200).ok()?.into_iter().find_map(|ins| {
        let slot = (ins.memory_index() == Register::None && matches!(ins.memory_base(), Register::RSP | Register::RBP))
            .then(|| (ins.memory_base(), ins.memory_displacement64()));
        let moves = ins.mnemonic() == Mnemonic::Mov;
        if let (OpKind::Memory, Some(slot)) = (ins.op0_kind(), slot) {
            spills.retain(|&spill| spill != slot);
            if moves && ins.op1_kind() == OpKind::Register && copies.contains(&ins.op1_register()) {
                spills.push(slot);
            }
        }
        if ins.op0_kind() == OpKind::Register {
            copies.retain(|&copy| copy != ins.op0_register());
            let copied = match ins.op1_kind() {
                OpKind::Register => copies.contains(&ins.op1_register()),
                OpKind::Memory => {
                    ins.memory_size() == MemorySize::UInt64 && slot.is_some_and(|slot| spills.contains(&slot))
                }
                _ => false,
            };
            if moves && copied {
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

const SECTIONS: usize = 6;
const ENTRY: usize = 0x40;

#[derive(Debug, PartialEq)]
enum LogOut {
    Index(usize),
    Offset(usize),
}

#[derive(Debug, PartialEq)]
enum TableUse {
    Rows,
    End,
    LogOut(LogOut),
    Unmoved(LogOut),
    Unknown,
}

fn last_section_index(ins: &Instruction) -> Option<usize> {
    (ins.code() == Code::Cmp_rm64_imm8
        && ins.op0_kind() == OpKind::Register
        && ins.immediate8to64() == SECTIONS as i64 - 1)
        .then(|| ins.next_ip() as usize - 1)
}

fn steps(ins: &Instruction, register: Register, stride: u64) -> bool {
    ins.op0_kind() == OpKind::Register
        && ins.op0_register() == register
        && match ins.mnemonic() {
            Mnemonic::Inc => stride == 1,
            Mnemonic::Add => {
                matches!(ins.op1_kind(), OpKind::Immediate8to64 | OpKind::Immediate32to64) && ins.immediate(1) == stride
            }
            _ => false,
        }
}

fn jumped_over(region: &[Instruction], head: u64, step: u64) -> bool {
    let end = region.last().map_or(head, Instruction::next_ip);
    region.iter().any(|ins| match ins.flow_control() {
        FlowControl::IndirectBranch => true,
        FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch => {
            let (at, to) = (ins.ip(), ins.near_branch_target());
            if to == head {
                at < step
            } else if to < head || to >= end {
                false
            } else {
                (at < step && to > step) || (at > step && to <= step)
            }
        }
        _ => false,
    })
}

fn counts(
    info: &mut InstructionInfoFactory,
    region: &[Instruction],
    head: u64,
    register: Register,
    stride: u64,
) -> bool {
    let mut writes = region.iter().filter(|&ins| {
        info.info(ins).used_registers().iter().any(|used| {
            used.register().full_register() == register
                && matches!(
                    used.access(),
                    OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite
                )
        })
    });
    match (writes.next(), writes.next()) {
        (Some(step), None) => steps(step, register, stride) && !jumped_over(region, head, step.ip()),
        _ => false,
    }
}

fn pushes_log_out(ins: &Instruction) -> bool {
    ins.code() == Code::Mov_rm8_imm8 && ins.immediate8() == 0xff && ins.memory_index() != Register::None
}

fn log_out_test(code: &[Instruction], site: usize, bounds: &[usize]) -> Option<LogOut> {
    code.iter().enumerate().find_map(|(at, head)| {
        if (head.ip() as usize) < site
            || head.code() != Code::Cmp_rm64_imm32
            || head.op0_kind() != OpKind::Register
            || !bounds.contains(&(head.next_ip() as usize - 4))
        {
            return None;
        }
        let entries = head.op0_register();
        let back = at
            + 1
            + code[at + 1..].iter().position(|ins| {
                ins.mnemonic() == Mnemonic::Jmp
                    && ins.op0_kind() == OpKind::NearBranch64
                    && ins.near_branch_target() == head.ip()
            })?;
        let last = at
            + 1
            + code[at + 1..].iter().rposition(|ins| {
                matches!(
                    ins.flow_control(),
                    FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch
                ) && ins.near_branch_target() == head.ip()
            })?;
        let body = &code[at + 1..=back];
        let region = &code[at + 1..=last];
        let mut info = InstructionInfoFactory::new();
        if !counts(&mut info, region, head.ip(), entries, ENTRY as u64) {
            return None;
        }
        body.windows(2).enumerate().find_map(|(index, pair)| {
            let [test, branch] = pair else { return None };
            let skip = branch.near_branch_target() as usize;
            let selected = branch.mnemonic() == Mnemonic::Jne
                && skip > branch.ip() as usize
                && body[index + 2..]
                    .iter()
                    .take_while(|ins| (ins.ip() as usize) < skip)
                    .any(pushes_log_out);
            if !selected || test.op0_kind() != OpKind::Register {
                return None;
            }
            let register = test.op0_register();
            let offset = (SECTIONS - 1) * ENTRY..SECTIONS * ENTRY;
            match last_section_index(test) {
                Some(at) => counts(&mut info, region, head.ip(), register, 1).then_some(LogOut::Index(at)),
                None => (test.code() == Code::Cmp_rm64_imm32
                    && register == entries
                    && offset.contains(&(test.immediate32to64() as usize)))
                .then(|| LogOut::Offset(test.next_ip() as usize - 4)),
            }
        })
    })
}

fn table_use(code: &[Instruction], site: usize, rows: bool, ends: bool, bounds: &[usize]) -> TableUse {
    match (rows || ends, log_out_test(code, site, bounds)) {
        (true, Some(test)) => TableUse::Unmoved(test),
        (false, Some(test)) => TableUse::LogOut(test),
        (true, None) if rows => TableUse::Rows,
        (true, None) => TableUse::End,
        (false, None) => TableUse::Unknown,
    }
}

fn native_starts(native: Vec<(usize, usize)>, moved: &HashSet<usize>) -> Result<Vec<usize>, String> {
    if let Some(&(site, function)) = native.iter().find(|(_, function)| moved.contains(function)) {
        return Err(format!(
            "settings section table read at {site:#x} is unknown and shares the function at {function:#x} with a moved read"
        ));
    }
    Ok(native.into_iter().map(|(site, _)| site).collect())
}

fn row_last_section_tests(code: &[Instruction]) -> Vec<usize> {
    code.iter()
        .enumerate()
        .filter_map(|(at, ins)| {
            let divider = code[at + 1..].iter().take(3).any(|next| {
                next.code() == Code::Mov_rm32_imm32 && next.op0_kind() == OpKind::Memory && next.immediate32() == 7
            });
            last_section_index(ins).filter(|_| divider)
        })
        .collect()
}

pub fn sidebar(image: &Image, developer_mode: usize, icons: &[&str]) -> Result<Sidebar, String> {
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
    let is_section = |entry: usize| {
        let word = |i: usize| image.read_usize(entry + i * 8);
        let text = |i: usize| {
            word(i)
                .zip(word(i + 1).filter(|len| (1..0x100).contains(len)))
                .and_then(|(ptr, len)| image.read(ptr, len))
                .is_some_and(|text| text.iter().all(|byte| (0x20..0x7f).contains(byte)))
        };
        word(0).is_some_and(|flag| flag <= 1) && text(1) && text(3)
    };
    let sections = (0..=SECTIONS).take_while(|&i| is_section(table + i * ENTRY)).count();
    if sections != SECTIONS {
        return Err(format!("settings has {sections} native sections, not {SECTIONS}"));
    }
    let table_end = table + sections * ENTRY;
    let mut last_native_page = 0;
    for section in (table..table_end).step_by(ENTRY) {
        let pages = image
            .read_usize(section + 0x30)
            .zip(
                image
                    .read_usize(section + 0x38)
                    .filter(|count| (1..0x100).contains(count)),
            )
            .and_then(|(pages, count)| image.read(pages, count))
            .ok_or_else(|| format!("settings section at {section:#x} has no readable page list"))?;
        last_native_page = pages.iter().copied().fold(last_native_page, u8::max);
    }

    let (rows, rows_end) = image
        .function_bounds(row_loop)
        .ok_or("settings row builder outside a function")?;
    let (mut table_reads, mut native) = (Vec::new(), Vec::new());
    let mut bounds = Vec::new();
    let mut last_section_tests = Vec::new();
    let mut moved = HashSet::from([rows]);
    for site in image.lea_refs(table) {
        let (function, end) = image
            .function_bounds(site)
            .ok_or("settings table loader outside a function")?;
        let code: Vec<_> = decode(image, function, end - function)?.into_iter().collect();
        let site_bounds: Vec<Bound> = code
            .iter()
            .filter(|ins| {
                let ip = ins.ip() as usize;
                ip + 0x20 >= site
                    && ip < site + 0x60
                    && ins.mnemonic() == Mnemonic::Cmp
                    && ins.op1_kind() == OpKind::Immediate32to64
                    && ((sections - 1) * ENTRY..=(sections + 1) * ENTRY).contains(&(ins.immediate32to64() as usize))
                    && ins.immediate32to64() % 8 == 0
            })
            .map(|ins| Bound {
                at: ins.next_ip() as usize - 4,
                limit: ins.immediate32(),
            })
            .collect();
        let bound_sites: Vec<usize> = site_bounds.iter().map(|bound| bound.at).collect();
        let site_ends: Vec<usize> = code
            .iter()
            .filter(|ins| {
                (site..site + 0x20).contains(&(ins.ip() as usize))
                    && ins.mnemonic() == Mnemonic::Lea
                    && ins.is_ip_rel_memory_operand()
                    && ins.ip_rel_memory_address() as usize == table_end
            })
            .map(|ins| ins.ip() as usize)
            .collect();
        match table_use(&code, site, function == rows, !site_ends.is_empty(), &bound_sites) {
            TableUse::Rows | TableUse::End => {}
            TableUse::LogOut(LogOut::Index(test)) => last_section_tests.push(test),
            TableUse::LogOut(LogOut::Offset(test)) if bound_sites.contains(&test) => {}
            TableUse::LogOut(LogOut::Offset(test)) => {
                return Err(format!(
                    "settings gear menu Log Out test at {test:#x} is not a loop bound"
                ));
            }
            TableUse::Unmoved(LogOut::Index(test) | LogOut::Offset(test)) => {
                return Err(format!(
                    "settings section table read at {site:#x} has a Log Out test at {test:#x} the loader does not move"
                ));
            }
            TableUse::Unknown => {
                native.push((site, function));
                continue;
            }
        }
        moved.insert(function);
        table_reads.push(TableRead {
            start: site,
            ends: site_ends,
        });
        bounds.extend(site_bounds);
    }
    let native_starts = native_starts(native, &moved)?;
    let rows_code: Vec<_> = decode(image, rows, rows_end - rows)?.into_iter().collect();
    let row_tests = row_last_section_tests(&rows_code);
    let [row_test] = row_tests[..] else {
        return Err(format!(
            "settings row builder has {} last section tests, not one",
            row_tests.len()
        ));
    };
    last_section_tests.push(row_test);
    last_section_tests.sort_unstable();
    bounds.sort_unstable();
    bounds.dedup();
    if !bounds
        .iter()
        .any(|bound| bound.at < row_loop && bound.at + 0x20 > row_loop)
    {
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
    for site in image.string_refs(b"settings-logout") {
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
    let (page_name, write_str) = unique(page_names, "settings page name")?;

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
    let icon_table = unique(icon_tables, "settings icon table")?;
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
        table_end,
        entry: ENTRY,
        table_reads,
        native_starts,
        bounds,
        last_section: SECTIONS as u8 - 1,
        last_native_page,
        last_section_tests,
        icon_table,
        icon_sites,
        icons,
    })
}

// Every IconName path with its id, from the catalog holding first.
pub fn icon_names(image: &Image, first: &str) -> Result<Vec<(String, u16)>, String> {
    // IconName records are 0x50 bytes; the packed asset catalog uses a different index.
    let path = |record: usize| {
        let descriptor = image.read_usize(record + 0x10)?;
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
        svg: SvgBuilders::resolve(image, svg),
        raster: Raster::resolve(image, svg),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::{decoded, load};
    use crate::utils::pins::{Id, Offset, Pins, Size};

    const SIDEBAR_ICONS: [&str; 3] = ["icons/Settings.svg", "icons/Clock.svg", "icons/QrCode.svg"];

    // ASM: the Windows gear menu loop from its table lea to the back edge, `cmp r12, 0x180` at +0x11,
    // `cmp rdi, 5` at +0x4e, `add r12, 0x40` and `inc rdi` before the jmp.
    const WINDOWS_GEAR_MENU: [u8; 313] = [
        0x4c, 0x8d, 0x2d, 0xbf, 0x9b, 0x86, 0x13, 0x48, 0x8d, 0x5d, 0x58, 0x4c, 0x8d, 0x75, 0x18, 0x31, 0xff, 0x49,
        0x81, 0xfc, 0x80, 0x01, 0x00, 0x00, 0x0f, 0x84, 0x1b, 0x01, 0x00, 0x00, 0x4b, 0x8b, 0x44, 0x2c, 0x30, 0x4b,
        0x8b, 0x4c, 0x2c, 0x38, 0x48, 0x01, 0xc1, 0x48, 0x89, 0x45, 0x18, 0x48, 0x89, 0x4d, 0x20, 0x48, 0x8d, 0x85,
        0x98, 0x00, 0x00, 0x00, 0x48, 0x89, 0x45, 0x28, 0x48, 0x89, 0xd9, 0x4c, 0x89, 0xf2, 0xe8, 0xfe, 0x6a, 0x00,
        0x00, 0x90, 0x48, 0x8b, 0x75, 0x68, 0x48, 0x83, 0xff, 0x05, 0x75, 0x25, 0x48, 0x3b, 0x75, 0x58, 0x75, 0x10,
        0xc6, 0x85, 0xaf, 0x00, 0x00, 0x00, 0x01, 0x48, 0x89, 0xd9, 0xe8, 0xc5, 0x05, 0xf8, 0xff, 0x90, 0x48, 0x8b,
        0x45, 0x60, 0xc6, 0x04, 0x30, 0xff, 0x48, 0xff, 0xc6, 0x48, 0x89, 0x75, 0x68, 0x48, 0x85, 0xf6, 0x74, 0x0d,
        0x4b, 0x8d, 0x0c, 0x2c, 0xf6, 0x01, 0x01, 0x74, 0x12, 0x31, 0xc0, 0xeb, 0x22, 0x48, 0x89, 0xd9, 0xe8, 0xfb,
        0x79, 0x06, 0x00, 0x90, 0xe9, 0x94, 0x00, 0x00, 0x00, 0x48, 0x8b, 0x41, 0x08, 0x0f, 0x10, 0x41, 0x20, 0x0f,
        0x29, 0x45, 0xc0, 0x0f, 0x10, 0x41, 0x10, 0x0f, 0x29, 0x45, 0xb0, 0x48, 0x8b, 0x4d, 0x68, 0x48, 0x8d, 0x55,
        0x40, 0x48, 0x89, 0x4a, 0x10, 0x0f, 0x10, 0x45, 0x58, 0x0f, 0x11, 0x02, 0x48, 0x89, 0x45, 0x18, 0x0f, 0x28,
        0x45, 0xb0, 0x0f, 0x28, 0x4d, 0xc0, 0x41, 0x0f, 0x11, 0x4f, 0x10, 0x41, 0x0f, 0x11, 0x07, 0x48, 0x8b, 0xb5,
        0x90, 0x00, 0x00, 0x00, 0x48, 0x3b, 0xb5, 0x80, 0x00, 0x00, 0x00, 0x75, 0x0d, 0x48, 0x8d, 0x8d, 0x80, 0x00,
        0x00, 0x00, 0xe8, 0x3d, 0x06, 0xf8, 0xff, 0x90, 0x48, 0x8b, 0x85, 0x88, 0x00, 0x00, 0x00, 0x48, 0x89, 0xf1,
        0x48, 0xc1, 0xe1, 0x06, 0x0f, 0x10, 0x45, 0x18, 0x0f, 0x10, 0x4d, 0x28, 0x0f, 0x10, 0x55, 0x38, 0x0f, 0x10,
        0x5d, 0x48, 0x0f, 0x11, 0x5c, 0x08, 0x30, 0x0f, 0x11, 0x54, 0x08, 0x20, 0x0f, 0x11, 0x4c, 0x08, 0x10, 0x0f,
        0x11, 0x04, 0x08, 0x48, 0xff, 0xc6, 0x48, 0x89, 0xb5, 0x90, 0x00, 0x00, 0x00, 0x49, 0x83, 0xc4, 0x40, 0x48,
        0xff, 0xc7, 0xe9, 0xd8, 0xfe, 0xff, 0xff,
    ];

    // ASM: the Linux gear menu loop from its table lea to the back edge, `cmp r14, 0x1b8` at +0xc,
    // `cmp r14, 0x178` at +0x4c, `add r14, 0x40` before the jmp.
    const LINUX_GEAR_MENU: [u8; 324] = [
        0x4c, 0x8d, 0x3d, 0x7e, 0x32, 0x76, 0x0e, 0x4c, 0x8d, 0x6c, 0x24, 0x38, 0x49, 0x81, 0xfe, 0xb8, 0x01, 0x00,
        0x00, 0x0f, 0x84, 0x2b, 0x01, 0x00, 0x00, 0x4b, 0x8b, 0x44, 0x3e, 0xf8, 0x4b, 0x8b, 0x0c, 0x3e, 0x48, 0x01,
        0xc1, 0x48, 0x89, 0x44, 0x24, 0x58, 0x48, 0x89, 0x4c, 0x24, 0x60, 0x48, 0x8d, 0x44, 0x24, 0x08, 0x48, 0x89,
        0x44, 0x24, 0x68, 0x4c, 0x89, 0xef, 0x48, 0x8d, 0x74, 0x24, 0x58, 0xff, 0x15, 0xde, 0x25, 0x12, 0x0f, 0x48,
        0x8b, 0x6c, 0x24, 0x48, 0x49, 0x81, 0xfe, 0x78, 0x01, 0x00, 0x00, 0x75, 0x21, 0x48, 0x3b, 0x6c, 0x24, 0x38,
        0x75, 0x09, 0x4c, 0x89, 0xef, 0xff, 0x15, 0x18, 0x0a, 0x12, 0x0f, 0x48, 0x8b, 0x44, 0x24, 0x40, 0xc6, 0x04,
        0x28, 0xff, 0x48, 0xff, 0xc5, 0x48, 0x89, 0x6c, 0x24, 0x48, 0x48, 0x85, 0xed, 0x74, 0x0c, 0x43, 0xf6, 0x44,
        0x3e, 0xc8, 0x01, 0x74, 0x12, 0x31, 0xc0, 0xeb, 0x2f, 0x4c, 0x89, 0xef, 0xff, 0x15, 0x45, 0x23, 0x11, 0x0f,
        0xe9, 0xa6, 0x00, 0x00, 0x00, 0x4b, 0x8b, 0x44, 0x3e, 0xd0, 0x43, 0x0f, 0x10, 0x44, 0x3e, 0xe8, 0x0f, 0x29,
        0x84, 0x24, 0xe0, 0x00, 0x00, 0x00, 0x43, 0x0f, 0x10, 0x44, 0x3e, 0xd8, 0x0f, 0x29, 0x84, 0x24, 0xd0, 0x00,
        0x00, 0x00, 0x48, 0x8b, 0x4c, 0x24, 0x48, 0x49, 0x89, 0x4c, 0x24, 0x10, 0x0f, 0x10, 0x44, 0x24, 0x38, 0x41,
        0x0f, 0x11, 0x04, 0x24, 0x48, 0x89, 0x44, 0x24, 0x58, 0x0f, 0x28, 0x84, 0x24, 0xd0, 0x00, 0x00, 0x00, 0x0f,
        0x28, 0x8c, 0x24, 0xe0, 0x00, 0x00, 0x00, 0x0f, 0x11, 0x4b, 0x10, 0x0f, 0x11, 0x03, 0x48, 0x8b, 0x6c, 0x24,
        0x20, 0x48, 0x3b, 0x6c, 0x24, 0x10, 0x75, 0x0b, 0x48, 0x8d, 0x7c, 0x24, 0x10, 0xff, 0x15, 0x98, 0x09, 0x12,
        0x0f, 0x48, 0x8b, 0x44, 0x24, 0x18, 0x48, 0x89, 0xe9, 0x48, 0xc1, 0xe1, 0x06, 0x0f, 0x10, 0x44, 0x24, 0x58,
        0x0f, 0x10, 0x4c, 0x24, 0x68, 0x0f, 0x10, 0x54, 0x24, 0x78, 0x0f, 0x10, 0x9c, 0x24, 0x88, 0x00, 0x00, 0x00,
        0x0f, 0x11, 0x5c, 0x08, 0x30, 0x0f, 0x11, 0x54, 0x08, 0x20, 0x0f, 0x11, 0x4c, 0x08, 0x10, 0x0f, 0x11, 0x04,
        0x08, 0x48, 0xff, 0xc5, 0x48, 0x89, 0x6c, 0x24, 0x20, 0x49, 0x83, 0xc6, 0x40, 0xe9, 0xc8, 0xfe, 0xff, 0xff,
    ];

    // ASM: lea r13, [table]; xor edi, edi; cmp r12, 0x180; je out; cmp rdi, 5; jne skip;
    // mov byte ptr [rax+rsi], 0xff; skip: add r12, 0x40; inc rdi; jmp to the cmp r12; out: ret.
    const LOOP: [u8; 45] = [
        0x4c, 0x8d, 0x2d, 0x00, 0x10, 0x00, 0x00, 0x31, 0xff, 0x49, 0x81, 0xfc, 0x80, 0x01, 0x00, 0x00, 0x0f, 0x84,
        0x16, 0x00, 0x00, 0x00, 0x48, 0x83, 0xff, 0x05, 0x75, 0x04, 0xc6, 0x04, 0x30, 0xff, 0x49, 0x83, 0xc4, 0x40,
        0x48, 0xff, 0xc7, 0xe9, 0xdd, 0xff, 0xff, 0xff, 0xc3,
    ];

    fn loop_use(bytes: &[u8]) -> TableUse {
        table_use(&decoded(0x1000, bytes), 0x1000, false, false, &[0x100c])
    }

    #[test]
    fn the_windows_gear_menu_tests_the_last_section_by_index() {
        let code = decoded(0x1000, &WINDOWS_GEAR_MENU);
        assert_eq!(
            table_use(&code, 0x1000, false, false, &[0x1014]),
            TableUse::LogOut(LogOut::Index(0x1051))
        );
    }

    #[test]
    fn the_linux_gear_menu_tests_the_last_section_by_offset() {
        let code = decoded(0x1000, &LINUX_GEAR_MENU);
        assert_eq!(
            table_use(&code, 0x1000, false, false, &[0x100f, 0x104f]),
            TableUse::LogOut(LogOut::Offset(0x104f))
        );
    }

    #[test]
    fn a_linux_offset_test_below_the_last_section_is_unknown() {
        let mut bytes = LINUX_GEAR_MENU;
        bytes[0x4f] = 0x38;
        assert_eq!(
            table_use(&decoded(0x1000, &bytes), 0x1000, false, false, &[0x100f]),
            TableUse::Unknown
        );
    }

    #[test]
    fn a_linux_offset_test_of_a_register_other_than_the_table_counter_is_unknown() {
        let mut bytes = LINUX_GEAR_MENU;
        bytes[0x4e] = 0xfd;
        assert_eq!(
            table_use(&decoded(0x1000, &bytes), 0x1000, false, false, &[0x100f, 0x104f]),
            TableUse::Unknown
        );
    }

    #[test]
    fn an_unknown_read_in_a_function_with_a_moved_read_is_refused() {
        let moved = HashSet::from([0x200, 0x300]);
        assert_eq!(
            native_starts(vec![(0x110, 0x100), (0x210, 0x200)], &moved),
            Err(
                "settings section table read at 0x210 is unknown and shares the function at 0x200 with a moved read"
                    .to_owned()
            )
        );
        assert_eq!(
            native_starts(vec![(0x110, 0x100), (0x410, 0x400)], &moved),
            Ok(vec![0x110, 0x410])
        );
    }

    #[test]
    fn the_smallest_gear_menu_loop_tests_the_last_section_by_index() {
        assert_eq!(loop_use(&LOOP), TableUse::LogOut(LogOut::Index(0x1019)));
    }

    #[test]
    fn a_compare_of_a_register_the_loop_does_not_count_is_unknown() {
        let mut bytes = LOOP;
        bytes[24] = 0xf8;
        assert_eq!(loop_use(&bytes), TableUse::Unknown);
    }

    #[test]
    fn a_counter_the_loop_also_writes_elsewhere_is_unknown() {
        let mut bytes = LOOP.to_vec();
        bytes[18] = 0x19;
        bytes.splice(39..44, [0x48, 0xff, 0xc7, 0xe9, 0xda, 0xff, 0xff, 0xff]);
        assert_eq!(loop_use(&bytes), TableUse::Unknown);
    }

    // ASM: lea r13, [table]; xor edi, edi; cmp r12, 0x180; je out; test byte ptr [r12+r13], 1; je over;
    // inc rdi; over: cmp rdi, 5; jne skip; mov byte ptr [rax+rsi], 0xff; skip: add r12, 0x40; jmp to the
    // cmp r12; out: ret.
    const SKIPPED_STEP: [u8; 52] = [
        0x4c, 0x8d, 0x2d, 0x00, 0x10, 0x00, 0x00, 0x31, 0xff, 0x49, 0x81, 0xfc, 0x80, 0x01, 0x00, 0x00, 0x0f, 0x84,
        0x1d, 0x00, 0x00, 0x00, 0x43, 0xf6, 0x04, 0x2c, 0x01, 0x74, 0x03, 0x48, 0xff, 0xc7, 0x48, 0x83, 0xff, 0x05,
        0x75, 0x04, 0xc6, 0x04, 0x30, 0xff, 0x49, 0x83, 0xc4, 0x40, 0xe9, 0xd6, 0xff, 0xff, 0xff, 0xc3,
    ];

    #[test]
    fn a_counter_step_a_branch_in_the_loop_skips_is_unknown() {
        assert_eq!(loop_use(&SKIPPED_STEP), TableUse::Unknown);
    }

    // ASM: lea r13, [table]; xor edi, edi; cmp r12, 0x180; je out; cmp rdi, 5; jne skip;
    // mov byte ptr [rax+rsi], 0xff; skip: add r12, 0x40; inc rdi; test al, al; jne cold; jmp to the cmp r12;
    // cold: inc rdi; jmp to the cmp r12; out: ret.
    const COLD_STEP: [u8; 57] = [
        0x4c, 0x8d, 0x2d, 0x00, 0x10, 0x00, 0x00, 0x31, 0xff, 0x49, 0x81, 0xfc, 0x80, 0x01, 0x00, 0x00, 0x0f, 0x84,
        0x22, 0x00, 0x00, 0x00, 0x48, 0x83, 0xff, 0x05, 0x75, 0x04, 0xc6, 0x04, 0x30, 0xff, 0x49, 0x83, 0xc4, 0x40,
        0x48, 0xff, 0xc7, 0x84, 0xc0, 0x75, 0x05, 0xe9, 0xd9, 0xff, 0xff, 0xff, 0x48, 0xff, 0xc7, 0xe9, 0xd1, 0xff,
        0xff, 0xff, 0xc3,
    ];

    #[test]
    fn a_counter_also_stepped_past_the_first_back_jump_is_unknown() {
        assert_eq!(loop_use(&COLD_STEP), TableUse::Unknown);
    }

    #[test]
    fn a_branch_other_than_jne_is_unknown() {
        let mut bytes = LOOP;
        bytes[26] = 0x72;
        assert_eq!(loop_use(&bytes), TableUse::Unknown);
    }

    #[test]
    fn a_log_out_push_the_branch_does_not_skip_is_unknown() {
        let mut bytes = LOOP;
        bytes[27] = 0;
        assert_eq!(loop_use(&bytes), TableUse::Unknown);
    }

    #[test]
    fn a_compare_of_another_section_is_unknown() {
        let mut bytes = LOOP;
        bytes[25] = 4;
        assert_eq!(loop_use(&bytes), TableUse::Unknown);
    }

    #[test]
    fn a_table_counter_with_another_stride_is_unknown() {
        let mut bytes = LOOP;
        bytes[35] = 0x38;
        assert_eq!(loop_use(&bytes), TableUse::Unknown);
    }

    #[test]
    fn a_loop_without_a_located_bound_is_unknown() {
        assert_eq!(
            table_use(&decoded(0x1000, &LOOP), 0x1000, false, false, &[]),
            TableUse::Unknown
        );
    }

    #[test]
    fn a_table_read_without_the_log_out_push_is_unknown() {
        let mut bytes = WINDOWS_GEAR_MENU;
        bytes[113] = 0xfe;
        assert_eq!(
            table_use(&decoded(0x1000, &bytes), 0x1000, false, false, &[0x1014]),
            TableUse::Unknown
        );
    }

    #[test]
    fn a_log_out_test_in_the_row_builder_or_an_end_loop_is_not_moved() {
        let code = decoded(0x1000, &LOOP);
        assert_eq!(
            table_use(&code, 0x1000, true, false, &[0x100c]),
            TableUse::Unmoved(LogOut::Index(0x1019))
        );
        assert_eq!(
            table_use(&code, 0x1000, false, true, &[0x100c]),
            TableUse::Unmoved(LogOut::Index(0x1019))
        );
        let mut bytes = LOOP;
        bytes[28] = 0x90;
        bytes[29..32].copy_from_slice(&[0x90; 3]);
        assert_eq!(
            table_use(&decoded(0x1000, &bytes), 0x1000, true, false, &[0x100c]),
            TableUse::Rows
        );
        assert_eq!(
            table_use(&decoded(0x1000, &bytes), 0x1000, false, true, &[0x100c]),
            TableUse::End
        );
    }

    #[test]
    fn finds_the_row_builders_last_section_test_before_its_divider() {
        // ASM: test dil, 1; jne; cmp rbx, 5; je; lea rdx, [rbp+0xb90]; mov dword ptr [rdx], 7.
        let windows = [
            0x40, 0xf6, 0xc7, 0x01, 0x75, 0x2e, 0x48, 0x83, 0xfb, 0x05, 0x74, 0x6a, 0x48, 0x8d, 0x95, 0x90, 0x0b, 0x00,
            0x00, 0xc7, 0x02, 0x07, 0x00, 0x00, 0x00,
        ];
        assert_eq!(row_last_section_tests(&decoded(0x1000, &windows)), [0x1009]);
        // ASM: test bl, 1; jne; cmp r14, 5; je; lea rsi, [rsp+0xb70]; mov dword ptr [rsi], 7.
        let linux = [
            0xf6, 0xc3, 0x01, 0x75, 0x21, 0x49, 0x83, 0xfe, 0x05, 0x74, 0x44, 0x48, 0x8d, 0xb4, 0x24, 0x70, 0x0b, 0x00,
            0x00, 0xc7, 0x06, 0x07, 0x00, 0x00, 0x00,
        ];
        assert_eq!(row_last_section_tests(&decoded(0x1000, &linux)), [0x1008]);
        let mut other = windows;
        other[21] = 8;
        assert_eq!(row_last_section_tests(&decoded(0x1000, &other)), Vec::<usize>::new());
    }

    fn located(variable: &str) -> Option<(Vec<u64>, Image, Builders)> {
        let (memory, image) = load(variable)?;
        let developer_mode = anchor(&image, b"set-devmode").unwrap();
        let basics = basics(&image, developer_mode).unwrap();
        let builders = builders(&image, developer_mode, &basics, 0x258, 0x400, 0x600).unwrap();
        let sidebar = sidebar(&image, developer_mode, &SIDEBAR_ICONS).unwrap();
        let (svg, raster) = (builders.svg.as_ref().unwrap(), builders.raster.as_ref().unwrap());

        let mut pins = Pins::open(&image, "gpui.builders");
        for (name, at) in [
            ("div_new", basics.div_new),
            ("location", basics.location),
            ("div_flex", basics.div_flex),
            ("flex_col", basics.flex_col),
            ("style_mut", basics.style_mut),
            ("text_block", basics.text_block),
            ("div_child", basics.div_child),
            ("into_any", basics.into_any),
            ("div_child_button", basics.div_child_button),
            ("div_child_text", basics.div_child_text),
            ("push", basics.push),
            ("allocate", builders.allocate),
            ("switch_new", builders.switch_new),
            ("switch_into_div", builders.switch_into_div),
            ("button_new", builders.button_new),
            ("svg.new", svg.new),
            ("svg.path", svg.path),
            ("svg.into_any", svg.into_any),
            ("raster.construct", raster.construct),
            ("raster.add", raster.add),
        ] {
            pins.address(name, at);
        }
        for (name, offset) in [
            ("widgets.children_offset", basics.children),
            ("widgets.switch_change_offset", builders.switch_change),
            ("widgets.button_click_offset", builders.button_click),
            ("widgets.button_variant_offset", builders.button_variant),
        ] {
            pins.pin(name, Offset(offset));
        }
        let l = &builders.layout;
        for (name, offset) in [
            ("layout.size_offset", l.size),
            ("layout.max_size_offset", l.max_size),
            ("layout.padding_offset", l.padding),
            ("layout.gap_offset", l.gap),
            ("layout.align_items_offset", l.align_items),
            ("layout.justify_content_offset", l.justify_content),
            ("layout.corner_radii_offset", l.corner_radii),
            ("layout.border_widths_offset", l.border_widths),
            ("layout.border_color_offset", l.border_color),
            ("layout.background_offset", l.background),
            ("layout.position_offset", l.position),
            ("layout.inset_offset", l.inset),
            ("layout.text_color_offset", l.text_color),
            ("layout.font_size_offset", l.font_size),
            ("layout.font_weight_offset", l.font_weight),
            ("layout.line_height_offset", l.line_height),
            ("layout.min_size_offset", l.min_size),
            ("layout.overflow_offset", l.overflow),
            ("layout.opacity_offset", l.opacity),
            ("layout.flex_wrap_offset", l.flex_wrap),
            ("layout.flex_basis_offset", l.flex_basis),
            ("layout.flex_grow_offset", l.flex_grow),
            ("layout.flex_shrink_offset", l.flex_shrink),
            ("layout.display_offset", l.display),
            ("svg.style_box_offset", svg.style_box),
            ("raster.style_box_offset", raster.style_box),
        ] {
            pins.pin(name, Offset(offset));
        }
        pins.pin("widgets.switch_size", Size(builders.switch_size));
        pins.pin("widgets.button_size", Size(builders.button_size));
        drop(pins);

        let s = &sidebar;
        let mut pins = Pins::open(&image, "settings.sidebar");
        for (name, at) in [
            ("render", s.render),
            ("nav", s.nav),
            ("label", s.label),
            ("label_ctor", s.label_ctor),
            ("normalize", s.normalize),
            ("parent", s.parent),
            ("table", s.table),
            ("icon_table", s.icon_table),
            ("asset_loader", asset_loader(&image).unwrap()),
        ] {
            pins.address(name, at);
        }
        pins.pin("page_offset", Offset(s.page_at));
        let [settings, clock, qr_code] = s.icons[..] else {
            panic!("{variable}: {} sidebar icons", s.icons.len());
        };
        for (name, id) in [
            ("icons.settings", settings),
            ("icons.clock", clock),
            ("icons.qr_code", qr_code),
        ] {
            pins.pin(name, Id(usize::from(id)));
        }
        pins.addresses("table_starts", s.table_reads.iter().map(|read| read.start));
        pins.addresses("native_starts", s.native_starts.iter().copied());
        pins.addresses(
            "table_ends",
            s.table_reads.iter().flat_map(|read| read.ends.iter().copied()),
        );
        pins.addresses("bounds", s.bounds.iter().map(|bound| bound.at));
        pins.addresses("last_section_tests", s.last_section_tests.iter().copied());
        pins.pin("last_native_page", Id(usize::from(s.last_native_page)));
        pins.addresses("icon_sites", s.icon_sites.iter().copied());
        drop(pins);
        Some((memory, image, builders))
    }

    #[test]
    fn locates_windows_builders() {
        let Some((_memory, _image, builders)) = located("EQUICORD_TEST_PE") else {
            return;
        };
        assert_eq!(builders.raster.map(|raster| raster.fourth), Ok(RasterArg::App));
    }

    #[test]
    fn locates_linux_builders() {
        let Some((_memory, _image, builders)) = located("EQUICORD_TEST_ELF") else {
            return;
        };
        assert_eq!(builders.raster.map(|raster| raster.fourth), Ok(RasterArg::App));
    }
}
