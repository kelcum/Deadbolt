use std::cell::RefCell;
use std::sync::atomic::{AtomicU16, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use super::{GPUI_STYLE_SIZE, GRID_TEMPLATES, GridConversion, storage, template::Template};
use crate::utils::{hook::Hook, image::Image};

type Templates = [Option<Arc<Template>>; 2];

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ALLOCATOR: OnceLock<storage::HostAllocator> = OnceLock::new();

struct Layout {
    identity: usize,
    binding: Option<Binding>,
}

struct Binding {
    marker: u16,
    original: [GridOption; 2],
    templates: Templates,
}

#[derive(Clone, Copy, PartialEq)]
#[repr(C)]
struct GridOption {
    repeat: u16,
    min_size: u8,
}

impl GridOption {
    unsafe fn read(style: *const u8, offset: usize) -> Self {
        // SAFETY: the caller owns or borrows the verified native Style.
        unsafe {
            let min_size = style.add(offset + 2).read();
            // An empty native option leaves its count uninitialized.
            let repeat = if min_size == u8::MAX {
                0
            } else {
                style.add(offset).cast::<u16>().read_unaligned()
            };
            Self { repeat, min_size }
        }
    }

    unsafe fn write(self, style: *mut u8, offset: usize) {
        // SAFETY: the caller owns the verified native Style's template field.
        unsafe {
            style.add(offset).cast::<u16>().write_unaligned(self.repeat);
            style.add(offset + 2).write(self.min_size);
        }
    }
}

thread_local! {
    static LAYOUT: RefCell<Option<Layout>> = const { RefCell::new(None) };
}

pub(in crate::components::gpui) struct LayoutScope(Option<Layout>);

impl Drop for LayoutScope {
    fn drop(&mut self) {
        LAYOUT.replace(self.0.take());
    }
}

pub(in crate::components::gpui) fn enter_layout(identity: usize) -> Option<LayoutScope> {
    if !crate::plugin_api::surface_classes::active() || ORIGINAL.load(Ordering::Acquire) == 0 {
        return None;
    }
    Some(enter(identity))
}

fn enter(identity: usize) -> LayoutScope {
    LayoutScope(LAYOUT.replace(Some(Layout {
        identity,
        binding: None,
    })))
}

#[repr(C, align(16))]
struct StyleCopy([std::mem::MaybeUninit<u8>; GPUI_STYLE_SIZE]);

/// Adds a per-layout identifier to the initialized GPUI Style. Native layout
/// copies this Style by value before calling the conversion.
pub(in crate::components::gpui) unsafe fn remember(identity: usize, style: *mut u8, templates: Templates) {
    LAYOUT.with_borrow_mut(|active| {
        let Some(layout) = active.as_mut().filter(|layout| layout.identity == identity) else {
            return;
        };
        static NEXT: AtomicU16 = AtomicU16::new(0);
        let marker = 0x8000 | (NEXT.fetch_add(1, Ordering::Relaxed) & 0x7fff);
        // Use two valid option values with complementary counts. Both must
        // agree with this layout before the converter uses the binding.
        let current = GRID_TEMPLATES.map(|offset| unsafe { GridOption::read(style, offset) });
        let original = layout
            .binding
            .as_ref()
            .filter(|previous| current == [marker_option(previous.marker, 0), marker_option(previous.marker, 1)])
            .map_or(current, |previous| previous.original);
        for (axis, offset) in GRID_TEMPLATES.into_iter().enumerate() {
            unsafe { marker_option(marker, axis).write(style, offset) };
        }
        layout.binding = Some(Binding {
            marker,
            original,
            templates,
        });
    });
}

fn marker_option(marker: u16, axis: usize) -> GridOption {
    GridOption {
        repeat: if axis == 0 { marker } else { !marker },
        min_size: 0,
    }
}

unsafe fn restore(style: *const u8, copy: &mut StyleCopy) -> Option<Templates> {
    LAYOUT.with_borrow(|active| {
        let binding = active.as_ref()?.binding.as_ref()?;
        if !GRID_TEMPLATES
            .into_iter()
            .enumerate()
            .all(|(axis, offset)| (unsafe { GridOption::read(style, offset) }) == marker_option(binding.marker, axis))
        {
            return None;
        }
        let destination = copy.0.as_mut_ptr().cast::<u8>();
        // SAFETY: this is a shallow, temporary copy passed only by shared
        // reference. Nothing drops the copied native fields or takes ownership.
        unsafe { destination.copy_from_nonoverlapping(style, GPUI_STYLE_SIZE) };
        for (offset, original) in GRID_TEMPLATES.into_iter().zip(binding.original) {
            unsafe { original.write(destination, offset) };
        }
        Some(binding.templates.clone())
    })
}

pub(in crate::components::gpui) fn install(image: &Image) -> Result<(), String> {
    let conversion = GridConversion::locate(image).ok_or("GPUI grid converter or storage unavailable")?;
    // SAFETY: the constructor allocates and frees these exact vector layouts.
    let allocator = unsafe {
        storage::HostAllocator {
            allocate: std::mem::transmute::<usize, unsafe extern "C-unwind" fn(usize, usize) -> *mut u8>(
                conversion.allocate,
            ),
            deallocate: std::mem::transmute::<usize, unsafe extern "C-unwind" fn(*mut u8, usize, usize)>(
                conversion.deallocate,
            ),
        }
    };
    ALLOCATOR
        .set(allocator)
        .map_err(|_| "GPUI grid allocator already initialized")?;
    #[cfg(target_arch = "x86_64")]
    let entry = convert as *const () as usize;
    #[cfg(target_arch = "aarch64")]
    let entry = eq_grid_convert_entry as *const () as usize;
    // SAFETY: the locator found the host's GPUI-to-Taffy conversion.
    let hook = unsafe { Hook::install(conversion.style, entry, &ORIGINAL)? };
    std::mem::forget(hook);
    Ok(())
}

unsafe fn apply(out: *mut u8, templates: Option<Templates>, rem_size: f32, scale: f32) {
    let (Some(allocator), Some(templates)) = (ALLOCATOR.get(), templates) else {
        return;
    };
    let _ = std::panic::catch_unwind(|| {
        const VECTOR_SIZE: usize = 3 * size_of::<usize>();
        // The verified Taffy Style starts with the row and column template vectors.
        for (axis, template) in templates.iter().enumerate() {
            if let Some(template) = template {
                // SAFETY: the native conversion just initialized these fields and
                // retains ownership until it returns to the Taffy request.
                unsafe { storage::replace(out.add(axis * VECTOR_SIZE), allocator, template, rem_size, scale) };
            }
        }
    });
}

unsafe fn conversion_input(style: *const u8, copy: &mut StyleCopy) -> (*const u8, Option<Templates>) {
    let templates = if style.is_null() {
        None
    } else {
        unsafe { restore(style, copy) }
    };
    if templates.is_some() {
        (copy.0.as_ptr().cast(), templates)
    } else {
        (style, None)
    }
}

#[cfg(target_arch = "x86_64")]
unsafe extern "C-unwind" fn convert(out: *mut u8, style: *const u8, rem_size: f32, scale: f32) -> *mut u8 {
    type Convert = unsafe extern "C-unwind" fn(*mut u8, *const u8, f32, f32) -> *mut u8;
    // SAFETY: the platform's C ABI places the indirect output, style and
    // scale arguments in the registers used by the verified converter.
    let original: Convert = unsafe { std::mem::transmute(ORIGINAL.load(Ordering::Acquire)) };
    let mut copy = StyleCopy([std::mem::MaybeUninit::uninit(); GPUI_STYLE_SIZE]);
    let (input, templates) = unsafe { conversion_input(style, &mut copy) };
    let result = unsafe { original(out, input, rem_size, scale) };
    unsafe { apply(out, templates, rem_size, scale) };
    result
}

#[cfg(target_arch = "aarch64")]
core::arch::global_asm!(
    ".globl _eq_grid_convert_entry",
    "_eq_grid_convert_entry:",
    "mov x1, x8",
    "b {convert}",
    ".globl _eq_grid_convert_original",
    "_eq_grid_convert_original:",
    "mov x8, x1",
    "br x2",
    convert = sym convert,
);

#[cfg(target_arch = "aarch64")]
unsafe extern "C-unwind" {
    fn eq_grid_convert_entry();
    fn eq_grid_convert_original(
        style: *const u8,
        out: *mut u8,
        address: usize,
        rem_size: f32,
        scale: f32,
    ) -> crate::utils::arm64::Pair;
}

#[cfg(target_arch = "aarch64")]
unsafe extern "C-unwind" fn convert(
    style: *const u8,
    out: *mut u8,
    rem_size: f32,
    scale: f32,
) -> crate::utils::arm64::Pair {
    // SAFETY: the tail-call shim restores the native indirect-result register.
    let mut copy = StyleCopy([std::mem::MaybeUninit::uninit(); GPUI_STYLE_SIZE]);
    let (input, templates) = unsafe { conversion_input(style, &mut copy) };
    let result = unsafe { eq_grid_convert_original(input, out, ORIGINAL.load(Ordering::Acquire), rem_size, scale) };
    unsafe { apply(out, templates, rem_size, scale) };
    result
}

#[test]
fn surface_grid_tracks_copied_styles_and_ignores_unrelated_layouts() {
    let mut style = [0u8; GPUI_STYLE_SIZE];
    let parent = Arc::new(Template::parse("[parent] 10px 1fr").unwrap());
    let child = Arc::new(Template::parse("[child] 20px 1fr").unwrap());
    let outer = enter(1);
    let mut normalized = StyleCopy([std::mem::MaybeUninit::uninit(); GPUI_STYLE_SIZE]);
    let mut get = |style: &[u8; GPUI_STYLE_SIZE]| unsafe { restore(style.as_ptr(), &mut normalized) };
    unsafe { remember(1, style.as_mut_ptr(), [None, Some(parent.clone())]) };
    unsafe { remember(2, style.as_mut_ptr(), [None, Some(child.clone())]) };
    let copied = style;
    assert_eq!(get(&copied), Some([None, Some(parent.clone())]));
    assert!(get(&[0u8; GPUI_STYLE_SIZE]).is_none());
    {
        let _inner = enter(2);
        let mut own = [0u8; GPUI_STYLE_SIZE];
        unsafe { remember(2, own.as_mut_ptr(), [Some(child.clone()), None]) };
        assert!(get(&copied).is_none());
        assert_eq!(get(&own), Some([Some(child), None]));
    }
    assert_eq!(get(&copied), Some([None, Some(parent)]));
    drop(outer);
    assert!(get(&copied).is_none());
    // SAFETY: the last successful restoration copied initialized input over the entire buffer.
    let result = unsafe { std::slice::from_raw_parts(normalized.0.as_ptr().cast::<u8>(), GPUI_STYLE_SIZE) };
    assert_eq!(result, [0u8; GPUI_STYLE_SIZE]);
}
