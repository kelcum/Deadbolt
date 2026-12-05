use core::ffi::c_void;
use core::mem::transmute;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use super::modal::RENDER_WINDOW;
use super::{
    CallbackVtable, Div, Gpui, Style, BASICS, BUTTON_FOR_CALLBACK, CONTROLS, DISMISS, HOVER, OVERLAY,
    STYLE_REFINEMENT_SIZE,
};

const TEXT: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const MUTED: [f32; 4] = [0.0, 0.0, 0.86, 1.0];
const FIELD: [f32; 4] = [0.65, 0.08, 0.52, 0.08];
const BORDER: [f32; 4] = [0.65, 0.05, 0.65, 0.18];
const MENU: [f32; 4] = [0.66, 0.06, 0.17, 1.0];
const PLACEHOLDER: [f32; 4] = [0.0, 0.0, 0.6, 1.0];
const BRAND: [f32; 4] = [0.653, 0.86, 0.65, 1.0];
const HIGHLIGHT: [f32; 4] = [0.65, 0.05, 0.65, 0.1];
const THUMB: [f32; 4] = [0.0, 0.0, 1.0, 0.25];
const CHECK: &str = "icons/CheckmarkLargeBold.svg";
const OPTION: f32 = 32.0;
const LIST: f32 = 180.0;
const CENTER: u8 = 4;
const SPACE_BETWEEN: u8 = 6;
const GROW: u64 = (0x3f80_0000 << 32) | 1;

// Selects whose option list is open, by id.
static OPEN: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
static SELECT_CALLBACK: CallbackVtable = CallbackVtable::new(on_select as *const c_void);
static DISMISS_CALLBACK: CallbackVtable = CallbackVtable::new(on_dismiss as *const c_void);
static TOGGLE_CALLBACK: CallbackVtable = CallbackVtable::new(on_toggle as *const c_void);
// The Rc<RefCell<Point<Pixels>>> scroll offset of open lists. It keeps one strong count of
// its own so gpui never frees it.
static SCROLL: AtomicUsize = AtomicUsize::new(0);
static JOINED: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
// The EntityId of the view that rendered the last open select.
static VIEW: AtomicU64 = AtomicU64::new(0);

fn redraw(app: *mut c_void) {
    let (Some(&(_, _, _, notify)), view) = (DISMISS.get(), VIEW.load(Ordering::Relaxed)) else {
        return;
    };
    if view == 0 {
        return;
    }
    // SAFETY: App::notify takes the app and the EntityId's two u32 halves.
    unsafe {
        let notify: extern "C" fn(*mut c_void, u32, u32) = transmute(notify);
        notify(app, view as u32, (view >> 32) as u32);
    }
}

unsafe extern "C" fn on_dismiss(
    _listener: *const [usize; 3],
    event: *const [f32; 2],
    _phase: u8,
    hitbox: *const u8,
    _window: *mut c_void,
    app: *mut c_void,
) {
    // SAFETY: MouseDownEvent starts with its position, and the Hitbox has its bounds after its id.
    let ([x, y], [left, top, width, height]) = unsafe { (*event, hitbox.add(8).cast::<[f32; 4]>().read_unaligned()) };
    // The list hangs 44px below the top of its field, and both count as inside.
    if (left..=left + width).contains(&x) && (top - 44.0..=top + height).contains(&y) {
        return;
    }
    OPEN.lock().unwrap_or_else(|err| err.into_inner()).clear();
    redraw(app);
}

unsafe extern "C" fn on_select(
    action: *const [usize; 3],
    _event: *const c_void,
    _window: *mut c_void,
    app: *mut c_void,
) {
    // SAFETY: our GPUI closure captures a choose handler (0 for the select itself) and its &'static str.
    let (choose, arg) = unsafe {
        let [choose, arg, len] = *action;
        (
            choose,
            std::str::from_utf8_unchecked(std::slice::from_raw_parts(arg as *const u8, len)),
        )
    };
    let mut open = OPEN.lock().unwrap_or_else(|err| err.into_inner());
    if choose == 0 {
        if !open.remove(arg) {
            open.insert(arg);
            let scroll = SCROLL.load(Ordering::Relaxed) as *mut u8;
            if !scroll.is_null() {
                // SAFETY: the Point follows the RcBox counts and the RefCell flag, and only the
                // main thread touches it.
                unsafe { scroll.add(0x18).cast::<[f32; 2]>().write([0.0; 2]) };
            }
        }
        drop(open);
        redraw(app);
        return;
    }
    open.clear();
    drop(open);
    // SAFETY: option buttons capture a fn(&'static str).
    let choose: fn(&'static str) = unsafe { transmute(choose) };
    choose(arg);
    redraw(app);
}

unsafe extern "C" fn on_toggle(
    action: *const [usize; 3],
    _event: *const c_void,
    _window: *mut c_void,
    app: *mut c_void,
) {
    // SAFETY: option buttons capture a fn(&'static str) and its &'static str.
    let (toggle, arg): (fn(&'static str), &'static str) = unsafe {
        let [toggle, arg, len] = *action;
        (
            transmute::<usize, fn(&'static str)>(toggle),
            std::str::from_utf8_unchecked(std::slice::from_raw_parts(arg as *const u8, len)),
        )
    };
    toggle(arg);
    redraw(app);
}

pub struct Choice {
    pub label: &'static str,
    pub value: &'static str,
    pub icon: Option<&'static str>,
}

impl Gpui {
    // Makes content clickable with a transparent Mana button over it. A run of em spaces
    // makes the button wider than any row, and content clips it.
    fn pressable(&self, content: Div, id: &'static str, action: [usize; 3], vtable: &'static CallbackVtable) -> Div {
        static WIDE: OnceLock<&'static str> = OnceLock::new();
        let wide = WIDE.get_or_init(|| String::leak("\u{2003}".repeat(64)));
        let button = self.any_button(self.flex(self.div()), id, wide, 1, action, vtable);
        let layer = self.style(button, |style| {
            style.put(style.layout.align_items, CENTER);
            style.put(style.layout.position, 1u8);
            style.px::<4>(style.layout.inset, 0.0);
            style.put(style.layout.overflow, [2u8; 2]);
            style.put(style.layout.opacity, 1u32);
            style.put(style.layout.opacity + 4, 0.0f32);
        });
        let content = self.style(content, |style| style.put(style.layout.overflow, [2u8; 2]));
        self.child(content, layer)
    }

    // Text that wraps between words. Each link is a (text, arg) part whose arg goes to click,
    // and it doubles as the element ID.
    pub fn rich_text(
        &self,
        parts: &[(&'static str, Option<&'static str>)],
        size: f32,
        link: [f32; 4],
        click: fn(&'static str),
    ) -> Div {
        let mut flow = self.style(self.flex(self.div()), |style| {
            style.put(style.layout.flex_wrap, 1u8);
            style.px::<1>(style.layout.gap, 4.0);
            style.px::<1>(style.layout.gap + 8, 2.0);
            style.px::<1>(style.layout.flex_basis, 0.0);
            style.put(style.layout.flex_grow, GROW);
        });
        for &(text, arg) in parts {
            let Some(arg) = arg else {
                for word in text.split_whitespace() {
                    flow = self.child(flow, self.text(word, size, 0.0, TEXT));
                }
                continue;
            };
            let word = self.text(text, size, 0.0, link);
            let action = [click as usize, arg.as_ptr() as usize, arg.len()];
            flow = self.child(flow, self.pressable(word, arg, action, &BUTTON_FOR_CALLBACK));
        }
        flow
    }

    // A rounded box tinted and outlined in color, with an svg icon such as
    // "icons/CircleInformation.svg" before the content.
    pub fn notice(&self, icon: &'static str, color: [f32; 4], content: Div) -> Div {
        let [h, s, l, _] = color;
        let notice = self.style(self.flex(self.div()), |style| {
            style.px::<2>(style.layout.gap, 8.0);
            style.px::<4>(style.layout.padding, 12.0);
            style.px::<4>(style.layout.corner_radii, 8.0);
            style.px::<4>(style.layout.border_widths, 1.0);
            style.put(style.layout.border_color, 1u32);
            style.put(style.layout.border_color + 4, [h, s, l, 0.6]);
            style.background([h, s, l, 0.1]);
        });
        let icon = self.style(self.hover_icon(icon, 20.0, color, color), |style| {
            style.put(style.layout.flex_shrink, 1u64);
        });
        self.child(self.child(notice, icon), content)
    }

    // A dropdown: the chosen option in a field, and the options below it while open.
    // choose gets the picked option's value. Values double as element IDs.
    pub fn select(
        &self,
        id: &'static str,
        choices: &[Choice],
        value: &str,
        disabled: bool,
        choose: fn(&'static str),
    ) -> Div {
        self.dropdown(id, choices, &[value], None, disabled, choose)
    }

    // A dropdown with a checkbox per option. toggle flips one value and the list stays open.
    pub fn select_many(
        &self,
        id: &'static str,
        choices: &[Choice],
        values: &[&str],
        placeholder: &'static str,
        toggle: fn(&'static str),
    ) -> Div {
        self.dropdown(id, choices, values, Some(placeholder), false, toggle)
    }

    fn dropdown(
        &self,
        id: &'static str,
        choices: &[Choice],
        values: &[&str],
        placeholder: Option<&'static str>,
        disabled: bool,
        choose: fn(&'static str),
    ) -> Div {
        let open = !disabled && OPEN.lock().unwrap_or_else(|err| err.into_inner()).contains(id);
        let row = |choice: Option<&Choice>, text: Div, height: f32| {
            let row = self.style(self.flex(self.div()), |style| {
                style.put(style.layout.align_items, CENTER);
                style.put(style.layout.justify_content, SPACE_BETWEEN);
                style.px::<1>(style.layout.size + 8, height);
                style.px::<1>(style.layout.padding + 8, 12.0);
                style.px::<1>(style.layout.padding + 24, 12.0);
                style.px::<4>(style.layout.corner_radii, 4.0);
            });
            let mut label = self.style(self.flex(self.div()), |style| {
                style.put(style.layout.align_items, CENTER);
                style.px::<2>(style.layout.gap, 8.0);
            });
            if let Some(icon) = choice.and_then(|choice| choice.icon) {
                let icon = match icon.starts_with("icons/") {
                    true => self.hover_icon(icon, 20.0, MUTED, MUTED),
                    false => self.rounded_image(icon, 20.0),
                };
                label = self.child(label, icon);
            }
            self.child(row, self.child(label, text))
        };
        let current: Vec<&Choice> = choices.iter().filter(|choice| values.contains(&choice.value)).collect();
        let text = match (placeholder, &current[..]) {
            (Some(placeholder), []) => self.text(placeholder, 14.0, 0.0, PLACEHOLDER),
            (Some(_), picked) => {
                let joined = picked.iter().map(|choice| choice.label).collect::<Vec<_>>().join(", ");
                let mut texts = JOINED.lock().unwrap_or_else(|err| err.into_inner());
                let joined = match texts.get(joined.as_str()) {
                    Some(&text) => text,
                    None => {
                        let text: &'static str = String::leak(joined);
                        texts.insert(text);
                        text
                    }
                };
                self.text(joined, 14.0, 0.0, TEXT)
            }
            (None, picked) => self.text(picked.first().map_or("None", |choice| choice.label), 14.0, 0.0, TEXT),
        };
        let chevron = if open {
            "icons/ChevronSmallUp.svg"
        } else {
            "icons/ChevronSmallDown.svg"
        };
        let shown = current.first().copied().filter(|_| placeholder.is_none());
        let field = self.child(row(shown, text, 40.0), self.hover_icon(chevron, 18.0, MUTED, MUTED));
        let field = self.style(field, |style| {
            style.px::<4>(style.layout.corner_radii, 8.0);
            style.px::<4>(style.layout.border_widths, 1.0);
            style.put(style.layout.border_color, 1u32);
            style.put(style.layout.border_color + 4, if open { BRAND } else { BORDER });
            style.background(FIELD);
            if disabled {
                style.put(style.layout.opacity, 1u32);
                style.put(style.layout.opacity + 4, 0.5f32);
            }
        });
        let field = match disabled {
            true => field,
            false => self.pressable(field, id, [0, id.as_ptr() as usize, id.len()], &SELECT_CALLBACK),
        };
        let mut select = self.child(self.stack(4.0), field);
        if !open {
            return select;
        }
        let mut list = self.style(self.stack(0.0), |style| {
            style.px::<4>(style.layout.padding, 4.0);
            style.px::<4>(style.layout.corner_radii, 8.0);
            style.border();
            style.background(MENU);
        });
        for choice in choices {
            let picked = values.contains(&choice.value);
            let text = self.text(choice.label, 14.0, 0.0, TEXT);
            let mut option = self.style(row(Some(choice), text, OPTION), |style| {
                style.put(style.layout.flex_shrink, 1u64);
            });
            if placeholder.is_some() {
                let mut checkbox = self.style(self.flex(self.div()), |style| {
                    style.put(style.layout.align_items, CENTER);
                    style.put(style.layout.justify_content, CENTER);
                    style.put(style.layout.flex_shrink, 1u64);
                    style.px::<2>(style.layout.size, 18.0);
                    style.px::<4>(style.layout.corner_radii, 4.0);
                    style.px::<4>(style.layout.border_widths, 1.0);
                    style.put(style.layout.border_color, 1u32);
                    style.put(style.layout.border_color + 4, if picked { BRAND } else { PLACEHOLDER });
                    if picked {
                        style.background(BRAND);
                    }
                });
                if picked {
                    checkbox = self.child(checkbox, self.hover_icon(CHECK, 14.0, TEXT, TEXT));
                }
                option = self.child(option, checkbox);
            } else if picked {
                option = self.child(option, self.hover_icon(CHECK, 16.0, TEXT, TEXT));
            }
            if let (Some(&(default, offset, _, _)), Some(&(_, interactivity))) = (HOVER.get(), OVERLAY.get()) {
                // SAFETY: the Div boxes its Interactivity, and gpui owns the Box<StyleRefinement> and
                // frees it with the element.
                unsafe {
                    let controls = &CONTROLS.get().unwrap().builders;
                    let allocate: extern "C" fn(usize, usize) -> *mut u8 = transmute(controls.allocate);
                    let default: extern "C" fn(*mut u8) = transmute(default);
                    let refinement = allocate(8, STYLE_REFINEMENT_SIZE);
                    default(refinement);
                    Style {
                        ptr: refinement,
                        layout: &controls.layout,
                    }
                    .background(HIGHLIGHT);
                    let boxed = option
                        .0
                        .as_mut_ptr()
                        .add(interactivity)
                        .cast::<*mut u8>()
                        .read_unaligned();
                    boxed.add(offset).cast::<*mut u8>().write_unaligned(refinement);
                }
            }
            let vtable = match placeholder {
                Some(_) => &TOGGLE_CALLBACK,
                None => &SELECT_CALLBACK,
            };
            let action = [choose as usize, choice.value.as_ptr() as usize, choice.value.len()];
            list = self.child(list, self.pressable(option, choice.value, action, vtable));
        }
        let (Some(&(_, _, behaviour, scroll)), Some(&(deferred, interactivity))) = (HOVER.get(), OVERLAY.get()) else {
            return self.child(select, list);
        };
        let occlude = |mut div: Div| {
            // SAFETY: the Div boxes its Interactivity at this offset, and 1 is HitboxBehavior::BlockMouse.
            unsafe {
                let interactivity = div.0.as_mut_ptr().add(interactivity).cast::<*mut u8>().read_unaligned();
                interactivity.add(behaviour).write(1);
            }
            div
        };
        let layer = self.style(self.stack(0.0), |style| {
            style.put(style.layout.position, 1u8);
            style.px::<1>(style.layout.inset, 44.0);
            style.px::<1>(style.layout.inset + 8, 0.0);
            style.px::<1>(style.layout.inset + 24, 0.0);
        });
        let mut list = occlude(list);
        if let Some(&(mouse_down, _, [views, depth], _)) = DISMISS.get() {
            // SAFETY: the render window's view stack is a Vec of u64 EntityIds. A fresh Div has an
            // empty listener Vec (cap, ptr, len), and gpui frees the boxed listener and its buffer
            // with the allocator they came from.
            unsafe {
                let window = RENDER_WINDOW.load(Ordering::Relaxed) as *const u8;
                if !window.is_null() {
                    let depth = window.add(depth).cast::<usize>().read_unaligned();
                    if depth > 0 {
                        let views = window.add(views).cast::<*const u64>().read_unaligned();
                        VIEW.store(views.add(depth - 1).read_unaligned(), Ordering::Relaxed);
                    }
                }
                let allocate: extern "C" fn(usize, usize) -> *mut [usize; 3] =
                    transmute(CONTROLS.get().unwrap().builders.allocate);
                let listener = allocate(align_of::<usize>(), size_of::<[usize; 3]>());
                listener.write([0; 3]);
                let boxed = allocate(align_of::<usize>(), size_of::<[usize; 2]>()).cast::<[usize; 2]>();
                boxed.write([listener as usize, &DISMISS_CALLBACK as *const CallbackVtable as usize]);
                let interactivity = list
                    .0
                    .as_mut_ptr()
                    .add(interactivity)
                    .cast::<*mut u8>()
                    .read_unaligned();
                interactivity
                    .add(mouse_down)
                    .cast::<[usize; 3]>()
                    .write_unaligned([1, boxed as usize, 1]);
            }
        }
        let mut thumb = None;
        if let Some(field) = scroll {
            list = self.style(list, |style| {
                style.px::<1>(style.layout.max_size + 8, LIST);
                style.put(style.layout.overflow, [2u8, 3u8]);
            });
            // SAFETY: an Rc<RefCell<Point<Pixels>>> is the RcBox counts, the RefCell flag and the
            // Point. A Div without an element_id keeps the scroll_offset we give it, and drops the
            // strong count we add for it.
            let offset = unsafe {
                let mut rc = SCROLL.load(Ordering::Relaxed) as *mut usize;
                if rc.is_null() {
                    let allocate: extern "C" fn(usize, usize) -> *mut usize =
                        transmute(CONTROLS.get().unwrap().builders.allocate);
                    rc = allocate(align_of::<usize>(), size_of::<[usize; 4]>());
                    rc.cast::<[usize; 4]>().write([1, 1, 0, 0]);
                    SCROLL.store(rc as usize, Ordering::Relaxed);
                }
                rc.write(rc.read() + 1);
                let interactivity = list
                    .0
                    .as_mut_ptr()
                    .add(interactivity)
                    .cast::<*mut u8>()
                    .read_unaligned();
                interactivity.add(field).cast::<*mut usize>().write_unaligned(rc);
                rc.cast::<u8>().add(0x1c).cast::<f32>().read()
            };
            let content = 8.0 + OPTION * choices.len() as f32;
            if content > LIST {
                let track = LIST - 8.0;
                let height = (track * LIST / content).max(20.0);
                let top = 4.0 + (-offset).clamp(0.0, content - LIST) / (content - LIST) * (track - height);
                thumb = Some(self.style(self.div(), |style| {
                    style.put(style.layout.position, 1u8);
                    style.px::<1>(style.layout.inset, top);
                    style.px::<1>(style.layout.inset + 8, 3.0);
                    style.px::<1>(style.layout.size, 4.0);
                    style.px::<1>(style.layout.size + 8, height);
                    style.px::<4>(style.layout.corner_radii, 2.0);
                    style.background(THUMB);
                }));
            }
        }
        let mut layer = self.child(layer, list);
        if let Some(thumb) = thumb {
            layer = self.child(layer, thumb);
        }
        let mut child = [0u64; 5];
        let mut element = [0u64; 4];
        self.into_any(layer, child.as_mut_ptr().cast());
        // Deferred draws paint sorted by priority, and Mana layers defer with usize::MAX.
        child[4] = usize::MAX as u64;
        // SAFETY: Deferred is the child AnyElement and a priority, and its into_any moves it into
        // an AnyElement that the Div's children own.
        unsafe {
            let into_any: extern "C" fn(*mut u64, *mut u64) = transmute(deferred);
            let push: extern "C" fn(*mut u8, *mut u64) = transmute(BASICS.get().unwrap().push);
            into_any(element.as_mut_ptr(), child.as_mut_ptr());
            push(
                select.0.as_mut_ptr().add(BASICS.get().unwrap().children),
                element.as_mut_ptr(),
            );
        }
        select
    }
}
