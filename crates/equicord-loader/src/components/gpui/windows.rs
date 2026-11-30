// FFI over Discord Phoenix's own GPUI/Mana element builders, called at base+rva
// with their Win64 ABI (sret ptr in rcx). Element handles are fixed-size buffers.

use core::ffi::c_void;
use core::mem::transmute;
use std::sync::OnceLock;

use iced_x86::{Decoder, DecoderOptions, Mnemonic, OpKind, Register};

use crate::utils::image::Image;
use crate::components::artwork;

const PREF: usize = 0x140000000;

#[repr(C, align(16))]
pub struct Div([u8; 0x88]);

#[repr(C, align(16))]
pub struct Switch([u8; 0x248]);

#[repr(C, align(16))]
struct Button([u8; 0x400]);

#[repr(C, align(16))]
struct Svg([u8; 0x600]);

#[repr(C)]
struct Callback {
    strong: usize,
    weak: usize,
    action: [usize; 3],
}

#[repr(C)]
struct CallbackVtable {
    drop: usize,
    size: usize,
    align: usize,
    call_once: *const c_void,
    call_mut: *const c_void,
    call: *const c_void,
}

// SAFETY: the vtable contains only immutable function pointers and layout data.
unsafe impl Sync for CallbackVtable {}

impl CallbackVtable {
    const fn new(call: *const c_void) -> Self {
        Self { drop: 0, size: size_of::<[usize; 3]>(), align: align_of::<usize>(), call_once: call, call_mut: call, call }
    }
}

static SWITCH_CALLBACK: CallbackVtable = CallbackVtable::new(on_switch as *const c_void);
static BUTTON_CALLBACK: CallbackVtable = CallbackVtable::new(on_button as *const c_void);
static BUTTON_FOR_CALLBACK: CallbackVtable = CallbackVtable::new(on_button_for as *const c_void);

unsafe fn on_switch(action: *const [usize; 3], checked: bool, _window: *mut c_void, _app: *mut c_void) {
    // SAFETY: our GPUI closure captures a change handler and the &'static str id it is called with.
    unsafe {
        let [change, id, len] = *action;
        let change: fn(&'static str, bool) = transmute(change);
        change(std::str::from_utf8_unchecked(std::slice::from_raw_parts(id as *const u8, len)), checked);
    }
}

unsafe extern "C" fn on_button(action: *const usize, _event: *const c_void, _window: *mut c_void, _app: *mut c_void) {
    // SAFETY: our GPUI closure captures one function pointer of this type.
    let click: fn() = unsafe { transmute(*action) };
    click();
}

unsafe extern "C" fn on_button_for(action: *const [usize; 3], _event: *const c_void, _window: *mut c_void, _app: *mut c_void) {
    // SAFETY: our GPUI closure captures a click handler and the &'static str it is called with.
    unsafe {
        let [click, arg, len] = *action;
        let click: fn(&'static str) = transmute(click);
        click(std::str::from_utf8_unchecked(std::slice::from_raw_parts(arg as *const u8, len)));
    }
}

struct Controls {
    allocate: usize,
    switch_change: usize,
    switch_label: usize,
    switch_description: usize,
    button_new: usize,
    button_click: usize,
    button_variant: usize,
    button_scale: usize,
    div_flex: usize,
    div_child_button: usize,
    style_mut: usize,
    layout: Layout,
    svg: SvgBuilders,
    raster: Raster,
    div_child_text: usize,
}

static CONTROLS: OnceLock<Controls> = OnceLock::new();
static PREPARED: OnceLock<bool> = OnceLock::new();

pub fn readiness() -> Result<(), &'static str> {
    match PREPARED.get() {
        Some(true) => Ok(()),
        Some(false) => Err("Native settings controls are unavailable on this Discord build."),
        None => Err("Loading..."),
    }
}

struct Raster {
    construct: usize,
    add: usize,
    style_box: usize,
}

impl Raster {
    fn resolve(image: &Image) -> Result<Self, String> {
        // This use of the balance card's PNG constructs an embedded GPUI Img,
        // sets its width and height, then adds it directly to a Div.
        let mut matches = Vec::new();
        for literal in image.find(b"features_ui/orbs/balance_widget_card_asset.png") {
            for site in image.lea_refs(literal) {
                let Some(code) = image.read(site + 7, 7) else { continue };
                if !code.starts_with(&[0x4C, 0x8D, 0x0D]) {
                    continue;
                }
                let calls = direct_calls(image, site, 0x85, false)?;
                if let [construct, width, height, add] = calls.as_slice() {
                    let style_box = field(image, *width, &[0x48, 0x8B, 0x82])?;
                    let secondary = field(image, *height, &[0x48, 0x8B, 0x82])?;
                    let extent = field(image, *add, &[0x41, 0xB8])?;
                    if secondary == style_box && style_box + 8 <= extent && extent <= size_of::<Svg>() {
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

struct SvgBuilders {
    new: usize,
    path: usize,
    into_any: usize,
    style_box: usize,
    children: usize,
    push: usize,
}

impl SvgBuilders {
    fn resolve(image: &Image, div_child: usize) -> Result<Self, String> {
        let spotify = anchor(image, b"features_ui/platform-spotify.svg")?;
        let new = *direct_calls(image, spotify - 5, 5, false)?.first().ok_or("SVG constructor missing")?;
        let calls = direct_calls(image, spotify, 0x100, true)?;
        let [path, _, size, .., into_any] = calls.as_slice() else {
            return Err("SVG builders missing".to_owned());
        };
        let style_box = field(image, *size, &[0x48, 0x8B, 0x82])?;
        let size = field(image, *into_any, &[0x41, 0xB8])?;
        if style_box + 8 > size || size > size_of::<Svg>() {
            return Err("SVG builders use an unsupported layout".to_owned());
        }
        let calls = direct_calls(image, div_child, 0x80, true)?;
        let [_, push, ..] = calls.as_slice() else {
            return Err("native Div child storage missing".to_owned());
        };
        let child_code = image.read(div_child, 0x60).ok_or("Div child builder outside image")?;
        let children = child_code.windows(4).find(|window| window.starts_with(&[0x48, 0x8D, 0x48]))
            .ok_or("Div child storage field missing")?[3] as usize;
        Ok(Self { new, path: *path, into_any: *into_any, style_box, children, push: *push })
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
}

impl Layout {
    fn fields<'a>(image: &'a Image, formatter: usize) -> Result<std::collections::HashMap<&'a [u8], usize>, String> {
        let code = image.read(formatter, 0xe00).ok_or("style formatter outside image")?;
        let decoder = Decoder::with_ip(64, code, formatter as u64, DecoderOptions::NONE);
        let mut fields = std::collections::HashMap::new();
        let (mut name, mut length, mut offset) = (None, None, None);
        for ins in decoder.into_iter().take_while(|ins| ins.mnemonic() != Mnemonic::Ret) {
            match (ins.mnemonic(), ins.op0_register(), ins.op1_kind()) {
                (Mnemonic::Lea, Register::RDX, OpKind::Memory) if ins.is_ip_rel_memory_operand() => {
                    name = Some(ins.ip_rel_memory_address() as usize);
                }
                (Mnemonic::Lea, Register::R9, OpKind::Memory) if ins.memory_base() == Register::RSI => {
                    offset = Some(ins.memory_displacement64() as usize);
                }
                (Mnemonic::Mov, Register::R9, OpKind::Register) if ins.op1_register() == Register::RSI => {
                    offset = Some(0);
                }
                (Mnemonic::Mov, Register::R8D, OpKind::Immediate32) => {
                    length = Some(ins.immediate32() as usize);
                }
                (Mnemonic::Call, _, _) => {
                    if let (Some(name), Some(length), Some(offset)) = (name.take(), length.take(), offset.take()) {
                        if let Some(field) = image.read(name, length) {
                            fields.insert(field, offset);
                        }
                    }
                }
                _ => {}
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
        })
    }
}

pub struct Style {
    ptr: *mut u8,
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

fn direct_calls(image: &Image, start: usize, len: usize, through_return: bool) -> Result<Vec<usize>, String> {
    let code = image.read(start, len).ok_or("GPUI code outside image")?;
    let decoder = Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE);
    Ok(decoder
        .into_iter()
        .take_while(|ins| !through_return || ins.mnemonic() != Mnemonic::Ret)
        .filter(|ins| ins.mnemonic() == Mnemonic::Call && ins.op0_kind() == OpKind::NearBranch64)
        .map(|ins| ins.near_branch_target() as usize)
        .collect())
}

fn anchor(image: &Image, key: &[u8]) -> Result<usize, String> {
    let sites: Vec<_> = image.find(key).into_iter().flat_map(|addr| image.lea_refs(addr)).collect();
    match sites.as_slice() {
        [site] => Ok(*site),
        _ => Err(format!("GPUI anchor {:?} is ambiguous", String::from_utf8_lossy(key))),
    }
}

fn field(image: &Image, func: usize, opcode: &[u8]) -> Result<usize, String> {
    let code = image.read(func, 0x150).ok_or("GPUI setter outside image")?;
    let at = code.windows(opcode.len()).position(|bytes| bytes == opcode).ok_or("GPUI setter field missing")?;
    let offset = func + at + opcode.len();
    Ok(image.read_i32(offset) as usize)
}

fn callback_layout(image: &Image, setter: usize) -> Result<(usize, usize), String> {
    // The two stores after the allocator put the Rc data and vtable in the
    // widget. They are followed by the widget's size for the return copy.
    let code = image.read(setter, 0x150).ok_or("GPUI callback setter outside image")?;
    let start = code.windows(21).position(|bytes| matches!(bytes,
        [0x48, 0x89, 0x86, _, _, _, _, 0x48, 0x8D, 0x05, _, _, _, _, 0x48, 0x89, 0x86, _, _, _, _]
    )).ok_or("GPUI callback setter stores missing")?;
    let pair = setter + start;
    let data = image.read_i32(pair + 3) as usize;
    let vtable = image.read_i32(pair + 17) as usize;
    let size = image.read_i32(pair + 22) as usize;
    if code.get(start + 21) != Some(&0xB9) || data.checked_add(8) != Some(vtable) || vtable + 8 > size {
        return Err("GPUI callback widget layout changed".to_owned());
    }
    Ok((data, size))
}

pub fn prepare(image: &Image, developer_mode: usize) -> Result<(), String> {
    let result = prepare_controls(image, developer_mode);
    let _ = PREPARED.set(result.is_ok());
    result
}

fn prepare_controls(image: &Image, developer_mode: usize) -> Result<(), String> {
    let switches = direct_calls(image, developer_mode, 0x202, false)?;
    let [_, _, label, _, _, description, _, on_change, into_div, ..] = switches.as_slice() else {
        return Err("Developer Mode switch builders missing".to_owned());
    };
    let (switch_change, switch_size) = callback_layout(image, *on_change)?;
    let switch_label = field(image, *label, &[0x48, 0x8D, 0x82])?;
    let switch_description = field(image, *description, &[0x0F, 0xB6, 0x87])?;
    if switch_size > size_of::<Switch>()
        || switch_label.max(switch_description) + size_of::<SharedString>() > switch_size
        || *into_div != Gpui::new(image.base).at(0x14015c1f1)
    {
        return Err("Developer Mode switch layout changed".to_owned());
    }
    let allocate = *direct_calls(image, *on_change, 0x80, true)?
        .first().ok_or("GPUI callback allocator missing")?;

    let sign_in = anchor(image, b"tester-updates-sign-in")?;
    let buttons = direct_calls(image, sign_in, 0x1b0, false)?;
    let [button_new, _, _, _, on_click, row, ..] = buttons.as_slice() else {
        return Err("Tester Updates button builders missing".to_owned());
    };
    let (button_click, button_size) = callback_layout(image, *on_click)?;
    if button_size > size_of::<Button>() {
        return Err("Tester Updates button exceeds its buffer".to_owned());
    }
    let calls = direct_calls(image, *row, 0x300, true)?;
    let [div_new, _, pad_axes, div_flex, .., div_child_button, div_child] = calls.as_slice() else {
        return Err("Tester Updates row builders missing".to_owned());
    };
    let existing = Gpui::new(image.base);
    if *div_new != existing.at(0x148457500) || *div_child != existing.at(0x14842bc60) {
        return Err("Tester Updates row layout changed".to_owned());
    }
    let style_mut = *direct_calls(image, *pad_axes, 0x60, true)?
        .first().ok_or("ActionRow style accessor missing")?;
    let layout = Layout::resolve(image)?;
    let code = image.read(sign_in, 0x50).ok_or("Tester Updates button outside image")?;
    let variant = code.windows(7).position(|bytes| matches!(bytes, [0xC6, 0x80, _, _, _, _, 0]))
        .ok_or("Tester Updates button variant missing")?;
    let button_variant = image.read_i32(sign_in + variant + 2) as usize;
    if button_variant >= button_size {
        return Err("Tester Updates button variant outside its buffer".to_owned());
    }
    let remove = anchor(image, b"forum-reaction-remove")?;
    let code = image.read(remove, 0x40).ok_or("forum reaction button outside image")?;
    let scale = code.windows(7).position(|bytes| matches!(bytes, [0xC6, 0x80, _, _, _, _, 1]))
        .ok_or("forum reaction button size missing")?;
    let button_scale = image.read_i32(remove + scale + 2) as usize;
    if button_scale >= button_size {
        return Err("forum reaction button size outside its buffer".to_owned());
    }
    let svg = SvgBuilders::resolve(image, *div_child)?;
    let raster = Raster::resolve(image)?;
    let siblings = image.read(*div_child, 0x260).ok_or("Div text siblings outside image")?;
    let head = &siblings[..0x18];
    let div_child_text = siblings.windows(head.len()).enumerate().skip(1)
        .filter(|&(_, code)| code == head)
        .find_map(|(offset, _)| {
            let function = div_child + offset;
            let calls = direct_calls(image, function, 0xd0, true).ok()?;
            let [convert, push, ..] = calls.as_slice() else { return None };
            let code = image.read(*convert, 0xe0)?;
            let checks = code.windows(3).any(|bytes| bytes == [0x80, 0xF9, 0xFF])
                && code.windows(3).any(|bytes| bytes == [0x80, 0xF9, 0x19]);
            (checks && *push == svg.push).then_some(function)
        }).ok_or("Div SharedString child builder missing")?;
    artwork::prepare(image, allocate)?;
    CONTROLS.set(Controls {
        allocate,
        switch_change,
        switch_label,
        switch_description,
        button_new: *button_new,
        button_click,
        button_variant,
        button_scale,
        div_flex: *div_flex,
        div_child_button: *div_child_button,
        style_mut,
        layout,
        svg,
        raster,
        div_child_text,
    }).map_err(|_| "GPUI controls already prepared".to_owned())
}

// gpui SharedString: tag 0x18 marks a borrowed &'static str; ptr/len follow.
#[repr(C)]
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

pub struct Gpui {
    base: usize,
}

impl Gpui {
    pub fn new(base: usize) -> Gpui {
        Gpui { base }
    }

    fn at(&self, va: usize) -> usize {
        self.base + (va - PREF)
    }

    fn callback(&self, target: *mut u8, action: [usize; 3], vtable: &'static CallbackVtable) {
        let controls = CONTROLS.get().unwrap();
        // SAFETY: Phoenix allocates and later drops this Rc using its own allocator.
        unsafe {
            let allocate: extern "C" fn(usize, usize) -> *mut Callback = transmute(controls.allocate);
            let rc = allocate(align_of::<Callback>(), size_of::<Callback>());
            rc.write(Callback { strong: 1, weak: 1, action });
            target.cast::<*mut Callback>().write_unaligned(rc);
            target.add(size_of::<usize>()).cast::<*const CallbackVtable>().write_unaligned(vtable);
        }
    }

    pub fn button(&self, parent: Div, label: &'static str, variant: u8, click: fn()) -> Div {
        self.any_button(parent, label.trim(), label, variant, [click as usize, 0, 0], &BUTTON_CALLBACK)
    }

    // arg doubles as the element ID, so it must be unique on the page.
    pub fn button_for(&self, parent: Div, arg: &'static str, label: &'static str, variant: u8, click: fn(&'static str)) -> Div {
        let action = [click as usize, arg.as_ptr() as usize, arg.len()];
        self.any_button(parent, arg, label, variant, action, &BUTTON_FOR_CALLBACK)
    }

    fn any_button(
        &self,
        mut parent: Div,
        id: &'static str,
        label: &'static str,
        variant: u8,
        action: [usize; 3],
        vtable: &'static CallbackVtable,
    ) -> Div {
        let controls = CONTROLS.get().unwrap();
        let mut button = Button([0; 0x400]);
        let mut out = Div([0; 0x88]);
        let text = SharedString::new(label);
        // SAFETY: prepared builders consume native button and div buffers.
        unsafe {
            let new: extern "C" fn(*mut u8, *const u8, usize, &SharedString) = transmute(controls.button_new);
            new(button.0.as_mut_ptr(), id.as_ptr(), id.len(), &text);
            button.0[controls.button_variant] = variant;
            button.0[controls.button_scale] = 1; // Mana's small button.
            self.callback(button.0.as_mut_ptr().add(controls.button_click), action, vtable);
            let child: extern "C" fn(*mut u8, *mut u8, *mut u8) = transmute(controls.div_child_button);
            child(out.0.as_mut_ptr(), parent.0.as_mut_ptr(), button.0.as_mut_ptr());
        }
        out
    }

    pub fn flex(&self, mut div: Div) -> Div {
        let mut out = Div([0; 0x88]);
        // SAFETY: the native builder moves the div into the return buffer.
        unsafe {
            let flex: extern "C" fn(*mut u8, *mut u8) = transmute(CONTROLS.get().unwrap().div_flex);
            flex(out.0.as_mut_ptr(), div.0.as_mut_ptr());
        }
        out
    }

    pub fn style(&self, mut div: Div, apply: impl FnOnce(Style)) -> Div {
        let controls = CONTROLS.get().unwrap();
        // SAFETY: the ActionRow style accessor returns this Div's live refinement.
        unsafe {
            let style_mut: extern "C" fn(*mut u8) -> *mut u8 = transmute(controls.style_mut);
            apply(Style { ptr: style_mut(div.0.as_mut_ptr()), layout: &controls.layout });
        }
        div
    }

    pub fn gap(&self, div: Div, gap: f32) -> Div {
        self.style(div, |style| style.px::<2>(style.layout.gap, gap))
    }

    pub fn stack(&self, gap: f32) -> Div {
        let div = self.flex_col(self.flex(self.div()));
        self.gap(div, gap)
    }

    pub fn center(&self, content: Div) -> Div {
        let content = self.style(content, |style| {
            style.width(1.0);
            style.px::<1>(style.layout.max_size, 696.0);
        });
        let root = self.style(self.stack(0.0), |style| {
            style.width(1.0);
            style.put(style.layout.align_items, 4u8);
        });
        self.child(root, content)
    }

    pub fn card(&self, gap: f32, padding: f32, color: [f32; 4], bordered: bool) -> Div {
        self.style(self.stack(gap), |style| {
            style.px::<4>(style.layout.padding, padding);
            style.px::<4>(style.layout.corner_radii, 6.0);
            if bordered {
                style.border();
            }
            style.background(color);
        })
    }

    pub fn divider(&self) -> Div {
        self.style(self.div(), |style| {
            style.px::<1>(style.layout.size + 8, 1.0);
            style.background([0.65, 0.05, 0.65, 0.18]);
        })
    }

    fn svg_layer(&self, mut div: Div, asset: &'static str, layout: impl FnOnce(&Style)) -> Div {
        let controls = CONTROLS.get().unwrap();
        let svg = &controls.svg;
        let mut initial = Svg([0; 0x600]);
        let mut art = Svg([0; 0x600]);
        let mut element = [0u64; 4];
        // SAFETY: all builders and their buffers follow the native bundled SVG path.
        unsafe {
            let new: extern "C" fn(*mut u8, *const u8) = transmute(svg.new);
            let path: extern "C" fn(*mut u8, *mut u8, *const u8, usize) = transmute(svg.path);
            let into_any: extern "C" fn(*mut u64, *mut u8) = transmute(svg.into_any);
            let push: extern "C" fn(*mut u8, *mut u64) = transmute(svg.push);
            new(initial.0.as_mut_ptr(), self.at(0x1532e51d0) as *const u8);
            path(art.0.as_mut_ptr(), initial.0.as_mut_ptr(), asset.as_ptr(), asset.len());
            let ptr = art.0.as_ptr().add(svg.style_box).cast::<*mut u8>().read_unaligned();
            let style = Style { ptr, layout: &controls.layout };
            style.put(style.layout.position, 1u8);
            style.put(style.layout.text_color, 1u32);
            style.put(style.layout.text_color + 4, [0.0f32, 0.0, 1.0, 1.0]);
            layout(&style);
            into_any(element.as_mut_ptr(), art.0.as_mut_ptr());
            push(div.0.as_mut_ptr().add(svg.children), element.as_mut_ptr());
        }
        div
    }

    pub fn recognition_card(&self, pattern: &'static str, mascot: &'static str, height: f32, color: [f32; 4]) -> Div {
        let donations = pattern == crate::components::artwork::DONATIONS;
        let card = self.style(self.card(7.0, 20.0, color, !donations), |style| {
            style.px::<1>(style.layout.min_size + 8, height);
            style.put(style.layout.overflow, [2u8; 2]); // Hidden in both axes.
        });
        let card = self.svg_layer(card, pattern, |style| {
            let percent = |fraction: f32| (u64::from(fraction.to_bits()) << 32) | 2;
            // GPUI fits SVGs inside their bounds. Extend the donation art into the clipped edges.
            if donations {
                style.put(style.layout.inset, [percent(-0.05); 4]);
                style.put(style.layout.size, [percent(1.1); 2]);
            } else {
                style.px::<4>(style.layout.inset, 0.0);
                style.put(style.layout.size, [percent(1.0); 2]);
            }
            style.put(style.layout.text_color + 4, [0.0f32, 0.0, 1.0, 0.70]);
        });
        let mascot = self.style(self.image(mascot, 56.0), |style| {
            style.put(style.layout.position, 1u8);
            style.px::<1>(style.layout.inset, 24.0);
            style.px::<1>(style.layout.inset + 8, 22.0);
        });
        self.child(card, mascot)
    }

    pub fn image(&self, asset: &'static str, size: f32) -> Div {
        let mut layer = self.style(self.div(), |style| style.px::<2>(style.layout.size, size));
        let controls = CONTROLS.get().unwrap();
        let raster = &controls.raster;
        let mut img = Svg([0; 0x600]);
        let mut out = Div([0; 0x88]);
        // SAFETY: the decoded builders construct and consume the host Img.
        unsafe {
            let new: extern "C" fn(*mut u8, *const u8, usize, *const u8) = transmute(raster.construct);
            let add: extern "C" fn(*mut u8, *mut u8, *mut u8) = transmute(raster.add);
            new(img.0.as_mut_ptr(), asset.as_ptr(), asset.len(), self.at(0x1532e51d0) as *const u8);
            let ptr = img.0.as_ptr().add(raster.style_box).cast::<*mut u8>().read_unaligned();
            Style { ptr, layout: &controls.layout }.px::<2>(controls.layout.size, size);
            add(out.0.as_mut_ptr(), layer.0.as_mut_ptr(), img.0.as_mut_ptr());
        }
        out
    }

    pub fn icon(&self, asset: &'static str, size: f32, color: [f32; 4]) -> Div {
        let group = self.style(self.div(), |style| style.px::<2>(style.layout.size, size));
        self.svg_layer(group, asset, |style| {
            style.px::<4>(style.layout.inset, 0.0);
            style.px::<2>(style.layout.size, size);
            style.put(style.layout.text_color + 4, color);
        })
    }

    pub fn card_text(&self, text: &'static str, size: f32, bold: bool, dark: bool) -> Div {
        let color = [0.0, 0.0, if dark { 0.10 } else { 1.0 }, 1.0];
        let line = self.text(text, size, if bold { 700.0 } else { 0.0 }, color);
        self.style(line, |style| style.width(0.80))
    }

    pub fn text(&self, text: &'static str, size: f32, weight: f32, color: [f32; 4]) -> Div {
        let mut line = self.style(self.div(), |style| {
            style.px::<1>(style.layout.font_size, size);
            if weight > 0.0 {
                style.put(style.layout.font_weight, 1u32);
                style.put(style.layout.font_weight + 4, weight);
            }
            style.put(style.layout.text_color, 1u32);
            style.put(style.layout.text_color + 4, color);
        });
        let mut out = Div([0; 0x88]);
        let mut child = SharedString::new(text);
        // SAFETY: the native builder appends the borrowed string element and moves the Div to out.
        unsafe {
            let add: extern "C" fn(*mut u8, *mut u8, *mut SharedString) =
                transmute(CONTROLS.get().unwrap().div_child_text);
            add(out.0.as_mut_ptr(), line.0.as_mut_ptr(), &mut child);
        }
        out
    }

    pub fn action_row(&self, equal_width: bool, backplate: Option<[f32; 4]>, actions: &[(&'static str, &'static str, f32, fn())]) -> Div {
        let mut row = self.style(self.flex(self.div()), |style| style.px::<2>(style.layout.gap, if equal_width { 0.0 } else { 8.0 }));
        for &(label, icon, label_width, click) in actions {
            let mut cell = self.div();
            if equal_width {
                cell = self.style(cell, |style| {
                    style.width(1.0 / 3.0);
                    style.px::<4>(style.layout.padding, 3.0);
                });
            }
            if let Some(color) = backplate {
                cell = self.style(cell, |style| {
                    style.px::<4>(style.layout.corner_radii, 6.0);
                    style.background(color);
                });
            }
            let button = self.button(cell, label, 1, click);
            if icon.is_empty() {
                row = self.child(row, button);
                continue;
            }
            let layer = self.style(self.flex(self.div()), |style| {
                style.put(style.layout.position, 1u8);
                style.px::<4>(style.layout.inset, 0.0);
                style.put(style.layout.align_items, 4u8);
                style.put(style.layout.justify_content, 4u8);
            });
            let group = self.style(self.div(), |style| {
                style.px::<1>(style.layout.size, label_width + 28.0);
                style.px::<1>(style.layout.size + 8, 18.0);
            });
            let glyph = self.svg_layer(group, icon, |style| {
                style.px::<4>(style.layout.inset, 0.0);
                if label.ends_with('\u{2003}') {
                    style.px::<1>(style.layout.inset + 24, label_width + 10.0);
                }
                style.px::<2>(style.layout.size, 18.0);
                if icon == "icons/HeartOutline.svg" {
                    style.put(style.layout.text_color + 4, [0.91f32, 0.75, 0.71, 1.0]);
                }
            });
            row = self.child(row, self.child(button, self.child(layer, glyph)));
        }
        row
    }

    pub fn switch_row(&self, id: &'static str, title: &'static str, description: &'static str, checked: bool, change: fn(&'static str, bool)) -> Div {
        let controls = CONTROLS.get().unwrap();
        let mut switch = self.switch(id, checked);
        let ptr = switch.0.as_mut_ptr();
        // SAFETY: the identified optional strings and callback are empty in Switch::new.
        unsafe {
            if !title.is_empty() {
                ptr.add(controls.switch_label).cast::<SharedString>().write_unaligned(SharedString::new(title));
                ptr.add(controls.switch_description).cast::<SharedString>().write_unaligned(SharedString::new(description));
            }
            self.callback(ptr.add(controls.switch_change), [change as usize, id.as_ptr() as usize, id.len()], &SWITCH_CALLBACK);
        }
        self.switch_div(switch)
    }

    pub fn div(&self) -> Div {
        let mut d = Div([0u8; 0x88]);
        // SAFETY: calling Discord's div_new with its documented Win64 ABI.
        unsafe {
            let f: extern "C" fn(*mut u8, *const u8) -> *mut u8 = transmute(self.at(0x148457500));
            f(d.0.as_mut_ptr(), self.at(0x1532e51d0) as *const u8);
        }
        d
    }

    pub fn flex_col(&self, mut d: Div) -> Div {
        let mut out = Div([0u8; 0x88]);
        // SAFETY: div_flex_col(sret, self); copies the 0x88 handle self->sret.
        unsafe {
            let f: extern "C" fn(*mut u8, *mut u8) -> *mut u8 = transmute(self.at(0x148460490));
            f(out.0.as_mut_ptr(), d.0.as_mut_ptr());
        }
        out
    }

    pub fn text_block(&self, title: &SharedString, subtitle: &SharedString) -> Div {
        let mut out = Div([0u8; 0x88]);
        // SAFETY: text_block(sret, *const SharedString, *const SharedString).
        unsafe {
            let f: extern "C" fn(*mut u8, *const SharedString, *const SharedString) -> *mut u8 =
                transmute(self.at(0x14014b98b));
            f(out.0.as_mut_ptr(), title, subtitle);
        }
        out
    }

    pub fn child(&self, mut parent: Div, mut child: Div) -> Div {
        let mut out = Div([0u8; 0x88]);
        // SAFETY: div_child_div(sret, self, child); child is converted and pushed
        // into self's children, then self is copied to sret.
        unsafe {
            let f: extern "C" fn(*mut u8, *mut u8, *mut u8) -> *mut u8 =
                transmute(self.at(0x14842bc60));
            f(out.0.as_mut_ptr(), parent.0.as_mut_ptr(), child.0.as_mut_ptr());
        }
        out
    }

    pub fn switch(&self, id: &'static str, initial: bool) -> Switch {
        let mut s = Switch([0u8; 0x248]);
        // SAFETY: switch_new(sret, id_ptr, id_len, initial); fills the whole 0x248
        // Switch from its internal template plus the id we pass.
        unsafe {
            let f: extern "C" fn(*mut u8, *const u8, usize, u8) -> *mut u8 =
                transmute(self.at(0x148b8d766));
            f(s.0.as_mut_ptr(), id.as_ptr(), id.len(), initial as u8);
        }
        s
    }

    pub fn switch_div(&self, mut s: Switch) -> Div {
        let mut out = Div([0u8; 0x88]);
        // SAFETY: switch_into_div(sret, *mut Switch); wraps the Switch in a Div.
        unsafe {
            let f: extern "C" fn(*mut u8, *mut u8) -> *mut u8 = transmute(self.at(0x14015c1f1));
            f(out.0.as_mut_ptr(), s.0.as_mut_ptr());
        }
        out
    }

    pub fn into_any(&self, mut d: Div, sret: *mut u8) {
        // SAFETY: sret points at the 32-byte AnyElement slot handed to the hook.
        unsafe {
            let f: extern "C" fn(*mut u8, *mut u8) -> *mut u8 = transmute(self.at(0x148460650));
            f(sret, d.0.as_mut_ptr());
        }
    }
}
