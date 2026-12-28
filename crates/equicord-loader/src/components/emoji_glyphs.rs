use std::mem::MaybeUninit;
use std::sync::atomic::{AtomicUsize, Ordering};

use iced_x86::{Instruction, Mnemonic, OpKind, Register};
use image::imageops::{self, FilterType};
use image::{Rgba, RgbaImage};

use super::{artwork, emoji_images};
use crate::patches::locate::{functions_referencing, x86_code};
use crate::utils::arguments;
use crate::utils::hook::Hook;
use crate::utils::image::{Callees, Image};

static BOUNDS: AtomicUsize = AtomicUsize::new(0);
static RASTERIZE: AtomicUsize = AtomicUsize::new(0);
static LAYOUT: AtomicUsize = AtomicUsize::new(0);

const MARK: u32 = 0x8000_0000;
const HIDDEN: u16 = 0x7fff;
const ADVANCE: f32 = 1.373;
const SIDE: f32 = 1.1;
const TOP: f32 = 0.9;
const MOST_TEXT: usize = 4096;
const MOST_SIDE: f32 = 1024.0;

#[repr(C)]
struct Glyph {
    x: f32,
    y: f32,
    index: usize,
    id: u32,
    color: u8,
}

#[repr(C)]
struct Run {
    capacity: usize,
    glyphs: *mut Glyph,
    len: usize,
    rest: [usize; 4],
    font: usize,
}

#[repr(C)]
struct Line {
    capacity: usize,
    runs: *mut Run,
    len: usize,
    text: usize,
    font_size: f32,
    width: f32,
    ascent: f32,
    descent: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Params {
    font: usize,
    glyph: u32,
    font_size: f32,
    scale: f32,
    subpixel: [u8; 3],
    color: u8,
    smooth: MaybeUninit<[u8; 8]>,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bounds {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

#[repr(C)]
struct Measured {
    failed: u32,
    bounds: Bounds,
}

#[repr(C)]
struct Drawn {
    width: i32,
    height: i32,
    capacity: usize,
    pixels: *mut u8,
    len: usize,
}

type Measure = unsafe extern "C-unwind" fn(*mut Measured, usize, *const Params) -> *mut Measured;
type Draw = unsafe extern "C-unwind" fn(*mut Drawn, usize, *const Params, *const Bounds) -> *mut Drawn;
type Shape = unsafe extern "C-unwind" fn(*mut Line, usize, *const u8, usize, f32, usize, usize) -> *mut Line;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Targets {
    pub bounds: usize,
    pub rasterize: usize,
    pub layout: usize,
}

fn flag(letter: char) -> bool {
    ('\u{1f1e6}'..='\u{1f1ff}').contains(&letter)
}

fn emoji_end(text: &str) -> usize {
    let mut letters = text.char_indices().peekable();
    let Some((_, first)) = letters.next() else {
        return 0;
    };
    if flag(first) {
        return match letters.next() {
            Some((at, second)) if flag(second) => at + second.len_utf8(),
            _ => 0,
        };
    }
    let mut end = first.len_utf8();
    let mut joined = false;
    for (at, letter) in letters {
        let part = matches!(letter, '\u{fe0f}' | '\u{20e3}' | '\u{1f3fb}'..='\u{1f3ff}' | '\u{e0020}'..='\u{e007f}');
        if letter == '\u{200d}' {
            joined = true;
            continue;
        }
        if !joined && !part {
            break;
        }
        joined = false;
        end = at + letter.len_utf8();
    }
    end
}

fn code(text: &str) -> String {
    let parts: Vec<_> = text.chars().map(|letter| format!("{:x}", letter as u32)).collect();
    parts.join("-")
}

fn may_hold_emoji(text: &str) -> bool {
    text.len() <= MOST_TEXT && text.bytes().any(|byte| matches!(byte, 0xe2 | 0xe3 | 0xf0)) || text.contains('\u{20e3}')
}

fn swap(glyphs: &mut [&mut Glyph], text: &str, line: &mut Line, number: impl Fn(&str) -> Option<u16>) {
    let sane = glyphs.iter().all(|glyph| {
        glyph.x.is_finite() && glyph.id <= 0xffff && glyph.color <= 1 && text.is_char_boundary(glyph.index)
    });
    let forward = glyphs
        .windows(2)
        .all(|pair| pair[0].index <= pair[1].index && pair[0].x <= pair[1].x + 0.01);
    if !sane || !forward {
        return;
    }
    let mut at = 0;
    while at < glyphs.len() {
        let start = glyphs[at].index;
        let rest = &text[start..];
        let first = rest.chars().next();
        let wanted = glyphs[at].color == 1 || first.is_some_and(|letter| letter >= '\u{1f300}' || flag(letter));
        let end = start + if wanted { emoji_end(rest) } else { 0 };
        let next = at + glyphs[at..].iter().take_while(|glyph| glyph.index < end).count();
        let found = if next > at {
            number(&code(&text[start..end]))
        } else {
            None
        };
        let Some(found) = found.filter(|&found| found < HIDDEN) else {
            at += 1;
            continue;
        };
        let left = glyphs[at].x;
        let right = glyphs.get(next).map_or(line.width, |glyph| glyph.x);
        glyphs[at].id |= MARK | u32::from(found) << 16;
        glyphs[at].color = 1;
        for glyph in &mut glyphs[at + 1..next] {
            glyph.id |= MARK | u32::from(HIDDEN) << 16;
            glyph.color = 0;
        }
        if next > at + 1 {
            let moved = left + ADVANCE * line.font_size - right;
            for glyph in &mut glyphs[next..] {
                glyph.x += moved;
            }
            line.width += moved;
        }
        at = next;
    }
}

unsafe extern "C-unwind" fn layout(
    out: *mut Line,
    system: usize,
    text: *const u8,
    len: usize,
    font_size: f32,
    fonts: usize,
    count: usize,
) -> *mut Line {
    // SAFETY: the trampoline shares the ABI that `locate` checked.
    let original: Shape = unsafe { core::mem::transmute(LAYOUT.load(Ordering::Acquire)) };
    // SAFETY: the arguments are the host's own.
    let result = unsafe { original(out, system, text, len, font_size, fonts, count) };
    if !emoji_images::active() || artwork::allocator() == 0 || len == 0 || len > MOST_TEXT {
        return result;
    }
    // SAFETY: the host passes a valid UTF-8 text and owns the line it just wrote to `out`.
    let (text, line) = unsafe { (std::slice::from_raw_parts(text, len), &mut *out) };
    let Ok(text) = std::str::from_utf8(text) else {
        return result;
    };
    if !may_hold_emoji(text) || line.text != len || line.font_size != font_size || line.runs.is_null() {
        return result;
    }
    let mut glyphs = Vec::new();
    // SAFETY: `locate` checked the run and glyph sizes, and nothing else holds the line yet.
    unsafe {
        for run in std::slice::from_raw_parts_mut(line.runs, line.len) {
            if run.len > 0 {
                glyphs.extend(std::slice::from_raw_parts_mut(run.glyphs, run.len));
            }
        }
    }
    swap(&mut glyphs, text, line, emoji_images::number);
    result
}

fn marked(params: &Params) -> Option<u16> {
    (params.glyph & MARK != 0).then_some((params.glyph >> 16 & 0x7fff) as u16)
}

fn square(params: &Params) -> Bounds {
    let em = params.font_size * params.scale;
    let side = (SIDE * em).clamp(1.0, MOST_SIDE).round();
    Bounds {
        x: ((ADVANCE - SIDE) / 2.0 * em).round() as i32,
        y: -(TOP * em).round() as i32,
        width: side as i32,
        height: side as i32,
    }
}

unsafe extern "C-unwind" fn measure(out: *mut Measured, system: usize, params: *const Params) -> *mut Measured {
    // SAFETY: the host passes its own glyph parameters.
    let given = unsafe { *params };
    let Some(number) = marked(&given) else {
        // SAFETY: the trampoline shares the ABI that `locate` checked.
        let original: Measure = unsafe { core::mem::transmute(BOUNDS.load(Ordering::Acquire)) };
        // SAFETY: the arguments are the host's own.
        return unsafe { original(out, system, params) };
    };
    let bounds = if number == HIDDEN {
        Bounds {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        }
    } else {
        square(&given)
    };
    // SAFETY: `out` is the host's return slot.
    unsafe { out.write(Measured { failed: 0, bounds }) };
    out
}

fn paint(picture: Option<&RgbaImage>, width: u32, height: u32) -> Vec<u8> {
    let mut pixels = vec![0; width as usize * height as usize * 4];
    let Some(picture) = picture else {
        return pixels;
    };
    let mut solid = picture.clone();
    for Rgba([red, green, blue, alpha]) in solid.pixels_mut() {
        for channel in [red, green, blue] {
            *channel = (u16::from(*channel) * u16::from(*alpha) / 255) as u8;
        }
    }
    let scaled = imageops::resize(&solid, width, height, FilterType::Triangle);
    for (to, Rgba([red, green, blue, alpha])) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(scaled.pixels()) {
        let full = |channel: u8| (u32::from(channel) * 255 / u32::from(*alpha).max(1)).min(255) as u8;
        *to = [full(*blue), full(*green), full(*red), *alpha];
    }
    pixels
}

unsafe extern "C-unwind" fn rasterize(
    out: *mut Drawn,
    system: usize,
    params: *const Params,
    bounds: *const Bounds,
) -> *mut Drawn {
    // SAFETY: the host passes its own glyph parameters and bounds.
    let (given, size) = unsafe { (*params, *bounds) };
    // SAFETY: the trampoline shares the ABI that `locate` checked.
    let original: Draw = unsafe { core::mem::transmute(RASTERIZE.load(Ordering::Acquire)) };
    let Some(number) = marked(&given) else {
        // SAFETY: the arguments are the host's own.
        return unsafe { original(out, system, params, bounds) };
    };
    if number == HIDDEN {
        let plain = Params {
            glyph: given.glyph & 0xffff,
            ..given
        };
        // SAFETY: the arguments are the host's own, with a glyph the font holds.
        return unsafe { original(out, system, &plain, bounds) };
    }
    let pixels = paint(
        emoji_images::pixels(number).as_deref(),
        size.width.max(1) as u32,
        size.height.max(1) as u32,
    );
    // SAFETY: the host frees this Vec with the allocator it came from, and `layout` marks nothing before it is known.
    unsafe {
        let allocate: extern "C" fn(usize, usize) -> *mut u8 = core::mem::transmute(artwork::allocator());
        let bytes = allocate(pixels.len(), 1);
        if bytes.is_null() {
            std::process::abort();
        }
        core::ptr::copy_nonoverlapping(pixels.as_ptr(), bytes, pixels.len());
        out.write(Drawn {
            width: size.width.max(1),
            height: size.height.max(1),
            capacity: pixels.len(),
            pixels: bytes,
            len: pixels.len(),
        });
    }
    out
}

fn only(found: impl IntoIterator<Item = usize>, what: &str) -> Result<usize, String> {
    let found: Vec<_> = found.into_iter().collect();
    match found[..] {
        [one] => Ok(one),
        _ => Err(format!("{what} not unique ({} matches)", found.len())),
    }
}

fn code_of(image: &Image, function: usize) -> Vec<Instruction> {
    image
        .function_bounds(function)
        .map_or_else(Vec::new, |(start, end)| x86_code(image, start, end))
}

fn stack_arguments(code: &[Instruction]) -> Option<Vec<u64>> {
    let frame = code
        .iter()
        .position(|ins| ins.mnemonic() == Mnemonic::Sub && ins.op0_register() == Register::RSP)?;
    let pushed = code[..frame]
        .iter()
        .filter(|ins| ins.mnemonic() == Mnemonic::Push)
        .count();
    let based = code.get(frame + 1)?;
    if pushed != frame
        || based.mnemonic() != Mnemonic::Lea
        || based.op0_register() != Register::RBP
        || based.memory_base() != Register::RSP
    {
        return None;
    }
    let entry = code[frame].immediate(1) + pushed as u64 * 8 - based.memory_displacement64();
    let mut read: Vec<u64> = code
        .iter()
        .filter(|ins| ins.memory_base() == Register::RBP && ins.memory_displacement64() < 0x1_0000)
        .filter_map(|ins| ins.memory_displacement64().checked_sub(entry))
        .filter(|&offset| offset >= 0x28)
        .collect();
    read.sort_unstable();
    read.dedup();
    Some(read)
}

fn stores(code: &[Instruction], base: Register, offsets: &[u64]) -> bool {
    offsets.iter().all(|&offset| {
        code.iter().any(|ins| {
            ins.op0_kind() == OpKind::Memory
                && ins.memory_base() == base
                && ins.memory_index() == Register::None
                && ins.memory_displacement64() == offset
                && matches!(
                    ins.mnemonic(),
                    Mnemonic::Mov | Mnemonic::Movss | Mnemonic::Movdqu | Mnemonic::Movups
                )
        })
    })
}

fn stores_through_one(code: &[Instruction], offsets: &[u64]) -> bool {
    code.iter()
        .filter(|ins| ins.op0_kind() == OpKind::Memory)
        .map(|ins| ins.memory_base())
        .filter(|base| !matches!(base, Register::RSP | Register::RBP | Register::RIP | Register::None))
        .any(|base| stores(code, base, offsets))
}

fn reads_color(code: &[Instruction]) -> bool {
    code.iter().any(|ins| {
        ins.mnemonic() == Mnemonic::Cmp
            && ins.op0_kind() == OpKind::Memory
            && ins.memory_size().size() == 1
            && ins.memory_displacement64() == 0x17
            && !matches!(ins.memory_base(), Register::RSP | Register::RBP)
    })
}

fn reads_past(code: &[Instruction], arguments: &[Register]) -> bool {
    let mut held = arguments.to_vec();
    let mut past = false;
    for ins in code {
        let (to, from) = (ins.op0_register().full_register(), ins.op1_register().full_register());
        if ins.memory_base() != Register::None
            && held.contains(&ins.memory_base())
            && ins.memory_index() == Register::None
            && ins.mnemonic() != Mnemonic::Lea
        {
            past |= ins.memory_displacement64() + ins.memory_size().size() as u64 > size_of::<Params>() as u64;
        }
        if ins.op0_kind() == OpKind::Register
            && !matches!(ins.mnemonic(), Mnemonic::Cmp | Mnemonic::Test | Mnemonic::Push)
        {
            held.retain(|&register| register != to);
            if ins.mnemonic() == Mnemonic::Mov && ins.op1_kind() == OpKind::Register && held.contains(&from) {
                held.push(to);
            }
        }
        if ins.mnemonic() == Mnemonic::Call {
            held.retain(|&register| {
                !matches!(
                    register,
                    Register::RAX
                        | Register::RCX
                        | Register::RDX
                        | Register::R8
                        | Register::R9
                        | Register::R10
                        | Register::R11
                )
            });
        }
    }
    past
}

fn writes_glyph(code: &[Instruction]) -> bool {
    let store = |ins: &Instruction, offset: u64, kind: Mnemonic, size: usize| {
        ins.mnemonic() == kind
            && ins.op0_kind() == OpKind::Memory
            && ins.memory_displacement64() == offset
            && ins.memory_size().size() == size
    };
    code.windows(5).any(|five| {
        let base = five[0].memory_base();
        five.iter().all(|ins| ins.memory_base() == base)
            && [
                (0x10, Mnemonic::Mov, 4),
                (0, Mnemonic::Movss, 4),
                (4, Mnemonic::Movss, 4),
                (8, Mnemonic::Mov, 8),
                (0x14, Mnemonic::Mov, 1),
            ]
            .iter()
            .all(|&(offset, kind, size)| five.iter().any(|ins| store(ins, offset, kind, size)))
    })
}

fn pushes_run(code: &[Instruction]) -> bool {
    let shifted = code
        .iter()
        .any(|ins| ins.mnemonic() == Mnemonic::Shl && ins.op1_kind() == OpKind::Immediate8 && ins.immediate8() == 6);
    let copied = [0u64, 0x10, 0x20, 0x30].iter().all(|&offset| {
        code.iter().any(|ins| {
            ins.mnemonic() == Mnemonic::Movups
                && ins.op0_kind() == OpKind::Memory
                && ins.memory_index() != Register::None
                && ins.memory_displacement64() == offset
        })
    });
    shifted && copied
}

pub fn locate(image: &Image) -> Result<Targets, String> {
    let bounds = only(
        functions_referencing(image, b"Failed to measure color glyph layers"),
        "glyph bounds",
    )?;
    let slot = only(image.pointer_refs(bounds), "text system table")?;
    let entry = |place: usize| {
        image
            .read_uint(slot + place * 8, 8)
            .filter(|&at| image.function_start(at) == Some(at))
            .ok_or_else(|| format!("text system entry {place} is not a function"))
    };
    let (rasterize, layout) = (entry(1)?, entry(2)?);
    if functions_referencing(image, b"color glyph layer coverage is smaller than its bounds")
        .into_iter()
        .ne([rasterize])
    {
        return Err("glyph drawing moved in the text system table".to_owned());
    }
    if !functions_referencing(image, b"failed to find the initial font's space glyph").contains(&layout) {
        return Err("line layout moved in the text system table".to_owned());
    }
    for (target, count, what) in [(bounds, 3, "bounds"), (rasterize, 4, "drawing")] {
        arguments::forwards(image, target, count).map_err(|refusal| refusal.describe(what))?;
    }
    let (measured, drawn, shaped) = (
        code_of(image, bounds),
        code_of(image, rasterize),
        code_of(image, layout),
    );
    if stack_arguments(&shaped) != Some(vec![0x28, 0x30, 0x38]) {
        return Err("line layout takes other arguments".to_owned());
    }
    if !reads_color(&measured) || !stores_through_one(&measured, &[0, 4, 8, 0xc, 0x10]) {
        return Err("glyph bounds changed shape".to_owned());
    }
    if !reads_color(&drawn) || !stores_through_one(&drawn, &[0, 4, 8, 0x10, 0x18]) {
        return Err("glyph drawing changed shape".to_owned());
    }
    if [&measured, &drawn]
        .into_iter()
        .any(|code| reads_past(code, &[Register::R8]))
    {
        return Err("glyph parameters grew".to_owned());
    }
    if !stores_through_one(&shaped, &[0, 8, 0x10, 0x18, 0x20, 0x24, 0x2c]) {
        return Err("line layout changed shape".to_owned());
    }
    let shaper = only(
        functions_referencing(image, b"DirectWrite returned a null glyph indices array"),
        "glyph run reader",
    )?;
    let mut near = image.callees(shaper, Callees::CALLS);
    near.sort_unstable();
    near.dedup();
    if !near.iter().any(|&at| pushes_run(&code_of(image, at))) {
        return Err("text run size changed".to_owned());
    }
    if !near
        .iter()
        .flat_map(|&at| image.callees(at, Callees::CALLS))
        .any(|at| writes_glyph(&code_of(image, at)))
    {
        return Err("glyph record changed shape".to_owned());
    }
    Ok(Targets {
        bounds,
        rasterize,
        layout,
    })
}

pub fn install(image: &Image) -> String {
    let targets = match locate(image) {
        Ok(targets) => targets,
        Err(err) => return format!("emoji_glyphs: {err}"),
    };
    // SAFETY: `locate` matched all three by meaning and argument count, and no text is drawn yet.
    let hooked = unsafe {
        Hook::install_all(&[
            (targets.bounds, measure as *const () as usize, &BOUNDS),
            (targets.rasterize, rasterize as *const () as usize, &RASTERIZE),
            (targets.layout, layout as *const () as usize, &LAYOUT),
        ])
    };
    match hooked {
        Ok(()) => format!("emoji_glyphs: hooked at {:#x}", targets.layout - image.base),
        Err((_, err)) => format!("emoji_glyphs: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(width: f32) -> Line {
        Line {
            capacity: 0,
            runs: std::ptr::null_mut(),
            len: 0,
            text: 0,
            font_size: 10.0,
            width,
            ascent: 0.0,
            descent: 0.0,
        }
    }

    fn glyph(index: usize, x: f32, color: u8) -> Glyph {
        Glyph {
            x,
            y: 0.0,
            index,
            id: 7,
            color,
        }
    }

    fn swapped(text: &str, mut glyphs: Vec<Glyph>, width: f32) -> (Vec<(u32, u8, f32)>, f32) {
        let mut line = line(width);
        swap(
            &mut glyphs.iter_mut().collect::<Vec<_>>(),
            text,
            &mut line,
            |code| match code {
                "1f525" => Some(1),
                "1f1f5-1f1f1" => Some(2),
                _ => None,
            },
        );
        (
            glyphs.iter().map(|glyph| (glyph.id, glyph.color, glyph.x)).collect(),
            line.width,
        )
    }

    #[test]
    fn records_match_the_host() {
        assert_eq!(size_of::<Glyph>(), 0x18);
        assert_eq!(size_of::<Run>(), 0x40);
        assert_eq!(size_of::<Line>(), 0x30);
        assert_eq!(size_of::<Params>(), 0x20);
        assert_eq!(size_of::<Measured>(), 0x14);
        assert_eq!(size_of::<Drawn>(), 0x20);
        assert_eq!(std::mem::offset_of!(Params, color), 0x17);
        assert_eq!(std::mem::offset_of!(Params, smooth), 0x18);
    }

    #[test]
    fn letters_reach_the_host_untouched() {
        static SEEN: std::sync::Mutex<Vec<[usize; 4]>> = std::sync::Mutex::new(Vec::new());
        unsafe extern "C-unwind" fn host_bounds(
            out: *mut Measured,
            system: usize,
            params: *const Params,
        ) -> *mut Measured {
            SEEN.lock().unwrap().push([out as usize, system, params as usize, 0]);
            let bounds = Bounds {
                x: 1,
                y: -9,
                width: 6,
                height: 9,
            };
            unsafe { out.write(Measured { failed: 0, bounds }) };
            out
        }
        unsafe extern "C-unwind" fn host_draw(
            out: *mut Drawn,
            system: usize,
            params: *const Params,
            bounds: *const Bounds,
        ) -> *mut Drawn {
            SEEN.lock()
                .unwrap()
                .push([out as usize, system, params as usize, bounds as usize]);
            let (width, height) = unsafe { ((*bounds).width, (*bounds).height) };
            let smooth = unsafe { (*params).smooth.assume_init()[0] };
            let len = (width * height) as usize * if smooth == 0 { 1 } else { 3 };
            unsafe {
                out.write(Drawn {
                    width,
                    height,
                    capacity: len,
                    pixels: std::ptr::null_mut(),
                    len,
                })
            };
            out
        }
        BOUNDS.store(host_bounds as *const () as usize, Ordering::Release);
        RASTERIZE.store(host_draw as *const () as usize, Ordering::Release);
        for (glyph, smooth, pixels) in [
            (36, 1, 162),
            (36, 0, 54),
            (0xffff, 1, 162),
            (MARK | u32::from(HIDDEN) << 16 | 7, 1, 162),
        ] {
            let params = Params {
                font: 3,
                glyph,
                font_size: 16.0,
                scale: 1.0,
                subpixel: [0; 3],
                color: 0,
                smooth: MaybeUninit::new([smooth, 0, 0, 0, 0, 0, 0, 0]),
            };
            let mut measured = MaybeUninit::<Measured>::uninit();
            let mut drawn = MaybeUninit::<Drawn>::uninit();
            let size = Bounds {
                x: 1,
                y: -9,
                width: 6,
                height: 9,
            };
            let (bounds, drawn_len) = unsafe {
                measure(measured.as_mut_ptr(), 5, &params);
                rasterize(drawn.as_mut_ptr(), 5, &params, &size);
                (measured.assume_init_ref().bounds, drawn.assume_init_ref().len)
            };
            assert_eq!(drawn_len, pixels);
            let seen = std::mem::take(&mut *SEEN.lock().unwrap());
            if glyph & MARK == 0 {
                assert_eq!(bounds, size);
                assert_eq!(seen[0], [measured.as_ptr() as usize, 5, &raw const params as usize, 0]);
                assert_eq!(seen[1][2..], [&raw const params as usize, &raw const size as usize]);
            }
        }
    }

    #[test]
    fn reads_whole_emojis() {
        for (text, wanted) in [
            ("\u{1f525}general", "1f525"),
            ("\u{1f1f5}\u{1f1f1}\u{1f1e9}\u{1f1ea}", "1f1f5-1f1f1"),
            ("\u{1f44d}\u{1f3fd}!", "1f44d-1f3fd"),
            ("\u{2764}\u{fe0f}\u{200d}\u{1f525} x", "2764-fe0f-200d-1f525"),
            ("1\u{fe0f}\u{20e3}2", "31-fe0f-20e3"),
            ("\u{1f600}\u{1f601}", "1f600"),
        ] {
            assert_eq!(code(&text[..emoji_end(text)]), wanted);
        }
        assert_eq!(emoji_end("\u{1f1f5}a"), 0);
    }

    #[test]
    fn swaps_an_emoji_and_leaves_letters() {
        let (glyphs, width) = swapped("\u{1f525}a", vec![glyph(0, 0.0, 1), glyph(4, 13.0, 0)], 18.0);
        assert_eq!(glyphs, [(MARK | 1 << 16 | 7, 1, 0.0), (7, 0, 13.0)]);
        assert_eq!(width, 18.0);
    }

    #[test]
    fn joins_the_two_letters_of_a_flag() {
        let text = "\u{1f1f5}\u{1f1f1}a";
        let (glyphs, width) = swapped(text, vec![glyph(0, 0.0, 0), glyph(4, 4.0, 0), glyph(8, 8.0, 0)], 12.0);
        assert_eq!(glyphs[0].0, MARK | 2 << 16 | 7);
        assert_eq!(glyphs[1].0, MARK | 0x7fff << 16 | 7);
        assert!((glyphs[2].2 - 13.73).abs() < 0.01);
        assert!((width - 17.73).abs() < 0.01);
    }

    #[test]
    fn leaves_unknown_and_backward_text_alone() {
        let (glyphs, _) = swapped("\u{1f600}a", vec![glyph(0, 0.0, 1), glyph(4, 13.0, 0)], 18.0);
        assert_eq!(glyphs[0].0, 7);
        let (glyphs, _) = swapped("\u{1f525}a", vec![glyph(4, 0.0, 0), glyph(0, 5.0, 1)], 18.0);
        assert_eq!(glyphs[1].0, 7);
    }

    #[test]
    fn paints_blue_first_without_dark_edges() {
        let mut picture = RgbaImage::new(4, 4);
        for at in 0..2 {
            for row in 0..4 {
                picture.put_pixel(at, row, Rgba([200, 100, 50, 255]));
            }
        }
        let pixels = paint(Some(&picture), 4, 4);
        assert_eq!(pixels[..4], [50, 100, 200, 255]);
        let small = paint(Some(&picture), 1, 1);
        assert!(small[2] >= 195 && small[3] > 100 && small[3] < 155);
    }

    #[test]
    fn locates_the_text_system() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let found = locate(&image);
        assert!(found.is_ok(), "{found:?}");
    }
}
