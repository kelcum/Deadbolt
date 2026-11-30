use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};

use crate::utils::image::Image;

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
        SharedString { tag: 0x18, ptr: text.as_ptr(), len: text.len() }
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

pub struct Raster {
    pub construct: usize,
    pub add: usize,
    pub style_box: usize,
}

impl Raster {
    fn resolve(image: &Image, limit: usize) -> Result<Self, String> {
        // This use of the balance card's PNG constructs an embedded GPUI Img,
        // sets its width and height, then adds it directly to a Div.
        let (args, args32) = abi(image);
        let mut matches = Vec::new();
        for literal in image.find(b"features_ui/orbs/balance_widget_card_asset.png") {
            for site in image.lea_refs(literal) {
                let Some(location) = decode(image, site, 0x20).ok().and_then(|code| code.into_iter().nth(1)) else { continue };
                if location.mnemonic() != Mnemonic::Lea || location.op0_register() != args[3] || !location.is_ip_rel_memory_operand() {
                    continue;
                }
                let calls = direct_calls(image, site, 0x85, false)?;
                if let [construct, width, height, add] = calls.as_slice() {
                    let style_box = load(image, *width, args[1])?;
                    let secondary = load(image, *height, args[1])?;
                    let extent = immediate(image, *add, args32[2])?;
                    if secondary == style_box && style_box + 8 <= extent && extent <= limit {
                        matches.push(Self { construct: *construct, add: *add, style_box });
                    }
                }
            }
        }
        match matches.pop() {
            Some(raster) if matches.is_empty() => Ok(raster),
            _ => Err("native raster image builders not unique".to_owned()),
        }
    }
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
        Ok(Self { new, path: *path, into_any: *into_any, style_box })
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
                    (Mnemonic::Lea, OpKind::Register, OpKind::Memory) if ins.op0_register() == args[1] && ins.is_ip_rel_memory_operand() => {
                        name = Some(ins.ip_rel_memory_address() as usize);
                    }
                    (Mnemonic::Lea, OpKind::Register, OpKind::Memory)
                        if ins.op0_register() == args[3] && !matches!(ins.memory_base(), Register::RSP | Register::RIP) =>
                    {
                        this = Some(ins.memory_base());
                        offset = Some(ins.memory_displacement64() as usize);
                    }
                    (Mnemonic::Mov, OpKind::Register, OpKind::Register) if ins.op0_register() == args[3] && Some(ins.op1_register()) == this => {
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
        let at = |field: &[u8]| fields.get(field).copied()
            .ok_or_else(|| format!("style formatter field {} missing", String::from_utf8_lossy(field)));
        let text = Self::fields(image, anchor(image, b"TextStyleRefinement")?)?;
        let text_base = at(b"text")?;
        let text_field = |name: &[u8]| text.get(name).map(|&at| text_base + at)
            .ok_or_else(|| format!("text formatter field {} missing", String::from_utf8_lossy(name)));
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

fn abi(image: &Image) -> ([Register; 4], [Register; 4]) {
    if image.read(image.base, 4) == Some(&b"\x7fELF"[..]) {
        ([Register::RDI, Register::RSI, Register::RDX, Register::RCX], [Register::EDI, Register::ESI, Register::EDX, Register::ECX])
    } else {
        ([Register::RCX, Register::RDX, Register::R8, Register::R9], [Register::ECX, Register::EDX, Register::R8D, Register::R9D])
    }
}

fn decode<'a>(image: &'a Image, start: usize, len: usize) -> Result<Decoder<'a>, String> {
    let code = image.read(start, len).ok_or("GPUI code outside image")?;
    Ok(Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE))
}

fn call_target(image: &Image, ins: &Instruction) -> Option<usize> {
    if ins.mnemonic() != Mnemonic::Call {
        return None;
    }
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
    let sites: Vec<_> = image.find(key).into_iter().flat_map(|addr| image.lea_refs(addr)).collect();
    match sites.as_slice() {
        [site] => Ok(*site),
        _ => Err(format!("GPUI anchor {:?} is ambiguous", String::from_utf8_lossy(key))),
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
        .find(|ins| ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == register && ins.op1_kind() == OpKind::Immediate32)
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
                .then(|| (data.memory_displacement64() as usize, vtable.memory_displacement64() as usize, size.immediate32() as usize))
        })
        .ok_or("GPUI callback setter stores missing")?;
    if data.checked_add(8) != Some(vtable) || vtable + 8 > size {
        return Err("GPUI callback widget layout changed".to_owned());
    }
    Ok((data, size))
}

pub fn install(image: &Image, developer_mode: usize) -> Result<(), String> {
    let basics = basics(image, developer_mode)?;
    BASICS.set(basics).map_err(|_| "GPUI builders already located".to_owned())
}

fn basics(image: &Image, developer_mode: usize) -> Result<Basics, String> {
    let (args, _) = abi(image);
    let sign_in = anchor(image, b"tester-updates-sign-in")?;
    let buttons = direct_calls(image, sign_in, 0x1b0, false)?;
    let [_, _, _, _, _, row, ..] = buttons.as_slice() else {
        return Err("Tester Updates button builders missing".to_owned());
    };
    let calls = direct_calls(image, *row, 0x300, true)?;
    let [div_new, _, pad_axes, div_flex, _, _, _, _, text_block, .., div_child_button, div_child] = calls.as_slice() else {
        return Err("Tester Updates row builders missing".to_owned());
    };
    let style_mut = *direct_calls(image, *pad_axes, 0x60, true)?
        .first().ok_or("ActionRow style accessor missing")?;

    let (location, flex_col) = (developer_mode.saturating_sub(0x100)..developer_mode)
        .rev()
        .find_map(|site| {
            let lea = decode(image, site, 0x10).ok()?.decode();
            if lea.mnemonic() != Mnemonic::Lea || lea.op0_register() != args[1] || !lea.is_ip_rel_memory_operand() {
                return None;
            }
            let calls = direct_calls(image, site, developer_mode - site, false).ok()?;
            match calls.as_slice() {
                [new, flex, flex_col, ..] if new == div_new && flex == div_flex => Some((lea.ip_rel_memory_address() as usize, *flex_col)),
                _ => None,
            }
        })
        .ok_or("Developer Mode row builders missing")?;

    let calls = direct_calls(image, *div_child, 0x80, true)?;
    let [into_any, push, ..] = calls.as_slice() else {
        return Err("native Div child storage missing".to_owned());
    };
    let mut children = None;
    let mut head = None;
    for ins in decode(image, *div_child, 0x80)? {
        head = head.or((ins.mnemonic() == Mnemonic::Call).then(|| ins.ip() as usize - div_child));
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
    let siblings = image.read(*div_child, 0x260).ok_or("Div text siblings outside image")?;
    let head = &siblings[..head.ok_or("Div child builder missing")?];
    let div_child_text = siblings.windows(head.len()).enumerate().skip(1)
        .filter(|&(_, code)| code == head)
        .find_map(|(offset, _)| {
            let function = div_child + offset;
            let calls = direct_calls(image, function, 0xd0, true).ok()?;
            let [convert, sibling, ..] = calls.as_slice() else { return None };
            let code = image.read(*convert, 0xe0)?;
            let checks = code.windows(3).any(|bytes| bytes == [0x80, 0xF9, 0xFF])
                && code.windows(3).any(|bytes| bytes == [0x80, 0xF9, 0x19]);
            (checks && sibling == push).then_some(function)
        }).ok_or("Div SharedString child builder missing")?;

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

pub fn builders(image: &Image, developer_mode: usize, basics: &Basics, switch: usize, button: usize, svg: usize) -> Result<Builders, String> {
    let switches = direct_calls(image, developer_mode, 0x202, false)?;
    let [switch_new, _, _, _, _, _, _, on_change, switch_into_div, ..] = switches.as_slice() else {
        return Err("Developer Mode switch builders missing".to_owned());
    };
    let (switch_change, switch_size) = callback_layout(image, *on_change)?;
    if switch_size > switch {
        return Err("Developer Mode switch layout changed".to_owned());
    }
    let allocate = *direct_calls(image, *on_change, 0x80, true)?
        .first().ok_or("GPUI callback allocator missing")?;

    let buttons = direct_calls(image, basics.sign_in, 0x1b0, false)?;
    let [button_new, _, _, _, on_click, ..] = buttons.as_slice() else {
        return Err("Tester Updates button builders missing".to_owned());
    };
    let (button_click, button_size) = callback_layout(image, *on_click)?;
    if button_size > button {
        return Err("Tester Updates button exceeds its buffer".to_owned());
    }
    let code = image.read(basics.sign_in, 0x50).ok_or("Tester Updates button outside image")?;
    let variant = code.windows(7).position(|bytes| matches!(bytes, [0xC6, 0x80, _, _, _, _, 0]))
        .ok_or("Tester Updates button variant missing")?;
    let button_variant = image.read_i32(basics.sign_in + variant + 2) as usize;
    if button_variant >= button_size {
        return Err("Tester Updates button variant outside its buffer".to_owned());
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
    use std::io::{Read, Seek, SeekFrom};

    fn load(path: &str) -> (Vec<u64>, Image) {
        let mut file = std::fs::File::open(path).unwrap();
        let mut head = vec![0u8; 0x1000];
        file.read_exact(&mut head).unwrap();
        let int = |bytes: &[u8], at: usize, len: usize| bytes[at..at + len].iter().rev().fold(0, |v, &b| v << 8 | b as usize);
        let (mut pieces, mut dynamic, mut size) = (Vec::new(), None, 0);
        if head.starts_with(b"MZ") {
            let pe = int(&head, 0x3c, 4);
            size = int(&head, pe + 0x50, 4);
            pieces.push((0, 0, int(&head, pe + 0x54, 4)));
            let sections = pe + 0x18 + int(&head, pe + 0x14, 2);
            for section in (0..int(&head, pe + 6, 2)).map(|i| sections + i * 40) {
                let len = int(&head, section + 16, 4).min(int(&head, section + 8, 4));
                pieces.push((int(&head, section + 20, 4), int(&head, section + 12, 4), len));
            }
        } else {
            for header in (0..int(&head, 0x38, 2)).map(|i| int(&head, 0x20, 8) + i * 56) {
                let vaddr = int(&head, header + 0x10, 8);
                match int(&head, header, 4) {
                    1 => {
                        pieces.push((int(&head, header + 8, 8), vaddr, int(&head, header + 0x20, 8)));
                        size = size.max(vaddr + int(&head, header + 0x28, 8));
                    }
                    2 => dynamic = Some((vaddr, int(&head, header + 0x28, 8))),
                    _ => {}
                }
            }
        }
        let mut memory = vec![0u64; size.div_ceil(8)];
        // SAFETY: the allocation holds at least `size` bytes.
        let bytes = unsafe { std::slice::from_raw_parts_mut(memory.as_mut_ptr().cast::<u8>(), size) };
        for (offset, rva, len) in pieces {
            file.seek(SeekFrom::Start(offset as u64)).unwrap();
            file.read_exact(&mut bytes[rva..rva + len]).unwrap();
        }
        let base = bytes.as_ptr() as usize;
        if let Some((at, len)) = dynamic {
            let tag = |bytes: &[u8], wanted: usize| (at..at + len).step_by(16).find(|&entry| int(bytes, entry, 8) == wanted).map(|entry| int(bytes, entry + 8, 8));
            let (rela, rela_size) = (tag(bytes, 7).unwrap(), tag(bytes, 8).unwrap());
            for entry in (rela..rela + rela_size).step_by(24) {
                if int(bytes, entry + 8, 4) == 8 {
                    let (offset, value) = (int(bytes, entry, 8), base.wrapping_add(int(bytes, entry + 16, 8)));
                    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
                }
            }
        }
        (memory, Image::loaded(base, size))
    }

    fn located(variable: &str, buffers: [usize; 3]) -> Option<(Vec<u64>, Image, Basics, Builders)> {
        let Ok(path) = std::env::var(variable) else {
            println!("{variable} is not set, skipping");
            return None;
        };
        let (memory, image) = load(&path);
        let developer_mode = anchor(&image, b"set-devmode").unwrap();
        let basics = basics(&image, developer_mode).unwrap();
        let [switch, button, svg] = buffers;
        let builders = builders(&image, developer_mode, &basics, switch, button, svg).unwrap();
        let l = &builders.layout;
        assert_eq!(
            [l.size, l.max_size, l.padding, l.gap, l.align_items, l.justify_content, l.corner_radii, l.border_widths],
            [0x1e8, 0x208, 0x198, 0x1b8, 0x279, 0x27c, 0x130, 0x110],
        );
        assert_eq!(
            [l.border_color, l.background, l.position, l.inset, l.text_color, l.font_size, l.font_weight, l.line_height],
            [0x250, 0x150, 0x275, 0x1c8, 0x88, 0x38, 0x30, 0x58],
        );
        assert_eq!(
            [l.min_size, l.overflow, l.opacity, l.flex_wrap, l.flex_basis, l.flex_grow, l.flex_shrink],
            [0x1f8, 0x270, 0x100, 0x276, 0x238, 0xf0, 0xf8],
        );
        assert_eq!(
            [basics.children, builders.switch_change, builders.switch_size, builders.button_click, builders.button_size, builders.button_variant],
            [0x40, 0x230, 0x248, 0x298, 0x328, 0x323],
        );
        assert_eq!([builders.svg.style_box, builders.raster.style_box], [0x410, 0x410]);
        Some((memory, image, basics, builders))
    }

    #[test]
    fn locates_windows_builders() {
        let Some((_memory, image, basics, builders)) = located("EQUICORD_TEST_PE", [0x248, 0x400, 0x600]) else { return };
        let rva = |addr: usize| addr - image.base;
        let thunk = decode(&image, image.base + 0x8460650, 5).unwrap().decode();
        assert_eq!((thunk.mnemonic(), thunk.near_branch_target() as usize), (Mnemonic::Jmp, basics.into_any));
        assert_eq!(
            [basics.div_new, basics.location, basics.div_flex, basics.flex_col, basics.style_mut, basics.text_block, basics.div_child].map(rva),
            [0x8457500, 0x132e51d0, 0x84600f0, 0x8460490, 0x845b430, 0x14b98b, 0x842bc60],
        );
        assert_eq!(
            [basics.div_child_button, basics.div_child_text, basics.push, builders.allocate, builders.switch_new, builders.switch_into_div, builders.button_new].map(rva),
            [0x8cf0198, 0x842bcf0, 0x8b3aec0, 0xc4447, 0x8b8d766, 0x15c1f1, 0x9139375],
        );
        assert_eq!(
            [builders.svg.new, builders.svg.path, builders.svg.into_any, builders.raster.construct, builders.raster.add].map(rva),
            [0x8457710, 0x62ad0e0, 0x6342bf0, 0x8c6aaf0, 0x6427f60],
        );
    }

    #[test]
    fn locates_linux_builders() {
        let Some((_memory, image, basics, builders)) = located("EQUICORD_TEST_ELF", [0x248, 0x328, 0x558]) else { return };
        let rva = |addr: usize| addr - image.base;
        assert_eq!(
            [basics.div_new, basics.location, basics.div_flex, basics.flex_col, basics.style_mut, basics.div_child, basics.div_child_button].map(rva),
            [0x15446f60, 0x19372700, 0x1547e1f0, 0x1547e510, 0x154669d0, 0x15331d60, 0x133b9368],
        );
        assert_eq!(
            [basics.div_child_text, basics.into_any, basics.push, builders.allocate, builders.switch_new, builders.switch_into_div, builders.button_new].map(rva),
            [0x15331dd0, 0x15285e60, 0x1532de10, 0x95b523b, 0x132e1ec7, 0x946dd6b, 0x13481af2],
        );
        assert_eq!(
            [builders.svg.new, builders.svg.path, builders.svg.into_any, builders.raster.construct, builders.raster.add].map(rva),
            [0x154470e0, 0x14016ea0, 0x14658a10, 0x14180890, 0x150d96b0],
        );
    }
}
