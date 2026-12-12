use std::collections::{BTreeSet, HashMap};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;

use iced_x86::{Mnemonic, OpKind, Register};

use super::locate::{calls, functions_referencing, read_u32, x86_code};
use crate::api::settings_model;
use crate::components::gpui::{self, Gpui};
#[cfg(any(test, target_arch = "x86_64"))]
use crate::utils::arguments::forwards;
use crate::utils::arm64::{self, Ins};
use crate::utils::hook::Hook;
use crate::utils::image::Image;

const CHANNEL_ACCESS_EXPANDED: usize = 0x118;
const TEXT_STYLE_TITLE: u16 = 0x17;
const ICON_SIZE_PX: f32 = 20.0;
const ICON_KIND: u32 = 6;
const ICON_CHEVRON_DOWN: u16 = 0x75;
const ICON_CHEVRON_RIGHT: u16 = 0x77;
const ICON_FLAGS: u16 = 0x100;
const THEME_ICON_COLOR: usize = 0x624;

static STATE_MUT_TRAMP: AtomicUsize = AtomicUsize::new(0);
static PAGE_TRAMP: AtomicUsize = AtomicUsize::new(0);
static HEADER_TRAMP: AtomicUsize = AtomicUsize::new(0);
static LAYOUT_TRAMP: AtomicUsize = AtomicUsize::new(0);
static ADAPTER_TRAMP: AtomicUsize = AtomicUsize::new(0);

static TARGETS: OnceLock<Targets> = OnceLock::new();
static LAST_STATE: AtomicUsize = AtomicUsize::new(0);
static LAST_ENTITY: AtomicU64 = AtomicU64::new(0);
static SIMPLIFIED_OPEN: AtomicBool = AtomicBool::new(true);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Targets {
    pub state_mut: usize,
    pub advanced_page: usize,
    pub advanced_header: usize,
    pub simple_view_layout: usize,
    pub perms_adapter: usize,
    pub click: Option<(usize, usize)>,
    pub drop_slow: usize,
    pub empty_div: usize,
    pub flex: usize,
    pub flex_col: usize,
    pub items_center: usize,
    pub gap: usize,
    pub text: usize,
    pub icon: usize,
    pub set_id: usize,
    pub append_child: usize,
}

#[repr(C)]
struct SimpleViewProps {
    private_card: usize,
    sync_card: usize,
    stage_card: usize,
    title_kind: u16,
    expanded: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SimplifiedCard {
    Hide,
    Collapse,
    Show,
}

#[repr(C)]
struct SharedString {
    tag: usize,
    ptr: *const u8,
    len: usize,
}

#[repr(C)]
struct IconProps {
    kind: u32,
    size: f32,
    color: u32,
    zero: [u32; 3],
    icon_id: u16,
    flags: u16,
}

#[repr(C)]
struct TypeId(u64, u64);

#[repr(C)]
struct AnyVtable {
    drop: extern "C" fn(*mut u8),
    size: usize,
    align: usize,
    type_id: extern "C" fn(*const u8) -> TypeId,
}

extern "C" fn drop_message(_: *mut u8) {}

extern "C" fn message_type(_: *const u8) -> TypeId {
    TypeId(0x4571_7569_636f_7264, 0x4164_7650_6572_6d73)
}

static MESSAGE: AnyVtable = AnyVtable {
    drop: drop_message,
    size: 8,
    align: 8,
    type_id: message_type,
};

fn unique(found: BTreeSet<usize>, what: &str) -> Result<usize, String> {
    match found.iter().copied().collect::<Vec<_>>()[..] {
        [one] => Ok(one),
        _ => Err(format!(
            "AdvancedPermissions: {what} not unique ({} matches)",
            found.len()
        )),
    }
}

fn callees(image: &Image, function: usize) -> Vec<usize> {
    image
        .function_bounds(function)
        .map(|(start, end)| {
            calls(image, start, end)
                .into_iter()
                .map(|(_, at)| at)
                .filter(|&at| at < start || at >= end)
                .collect()
        })
        .unwrap_or_default()
}

fn locate_click(image: &Image) -> Result<(usize, usize), String> {
    let make_mut = image
        .functions_at_column(b"leyline/src/box_pool.rs", 47)
        .into_iter()
        .map(|(start, _)| (image.callers(start).len(), start))
        .max()
        .map(|(_, start)| start)
        .ok_or("AdvancedPermissions: no box_pool.rs make_mut")?;
    let mut fields: HashMap<usize, usize> = HashMap::new();
    for site in image.callers(make_mut) {
        let field = if image.arm64 {
            let words: Vec<Ins> = (site..site + 0x60)
                .step_by(4)
                .filter_map(|pc| Some(arm64::decode(read_u32(image, pc)?, pc)))
                .collect();
            words[1..]
                .iter()
                .take(3)
                .find_map(|ins| match *ins {
                    Ins::Load {
                        rn: 0,
                        offset,
                        size: 8,
                        simd: false,
                        ..
                    } if offset > 0 => Some(offset as usize),
                    _ => None,
                })
                .filter(|&field| {
                    words.iter().any(|ins| {
                        matches!(*ins, Ins::Store { offset, size: 8, simd: false, .. } if offset as usize == field + 8)
                    })
                })
        } else {
            let code = x86_code(image, site, site + 0x60);
            code[1..]
                .iter()
                .take(4)
                .find_map(|next| {
                    (next.mnemonic() == Mnemonic::Mov
                        && next.op1_kind() == OpKind::Memory
                        && next.memory_base() == Register::RAX
                        && next.memory_index() == Register::None
                        && next.memory_displacement64() > 0)
                        .then(|| next.memory_displacement64() as usize)
                })
                .filter(|&field| {
                    code.windows(2).any(|pair| {
                        pair[0].mnemonic() == Mnemonic::Lea
                            && pair[0].is_ip_rel_memory_operand()
                            && pair[1].mnemonic() == Mnemonic::Mov
                            && pair[1].op0_kind() == OpKind::Memory
                            && pair[1].op1_register() == pair[0].op0_register()
                            && pair[1].memory_displacement64() as usize == field + 8
                    })
                })
        };
        if let Some(field) = field {
            *fields.entry(field).or_default() += 1;
        }
    }
    let mut counted: Vec<(usize, usize)> = fields.into_iter().map(|(field, count)| (count, field)).collect();
    counted.sort_unstable();
    match counted[..] {
        [.., (second, _), (first, field)] if first > 2 * second => Ok((make_mut, field)),
        [(first, field)] if first > 2 => Ok((make_mut, field)),
        _ => Err(format!("AdvancedPermissions: click field unclear {counted:x?}")),
    }
}

fn locate_adapter(image: &Image, message: &[u8]) -> Result<usize, String> {
    let downcast = unique(functions_referencing(image, message), "PermsMsg downcast")?;
    let callers: BTreeSet<usize> = image
        .callers(downcast)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    unique(
        callers
            .iter()
            .copied()
            .filter(|&caller| {
                let mut reached = vec![caller];
                for _ in 0..3 {
                    reached = reached.into_iter().flat_map(|at| callees(image, at)).collect();
                }
                callers.iter().any(|other| *other != caller && reached.contains(other))
            })
            .collect(),
        "PermsMsg adapter",
    )
}

pub fn locate(image: &Image) -> Result<Targets, String> {
    let advanced_header = unique(functions_referencing(image, b"ch-advanced-block"), "advanced header")?;
    let simple_view_layout = unique(
        image
            .callers(advanced_header)
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .collect(),
        "simple view layout",
    )?;
    let simple_view = unique(functions_referencing(image, b"csp-simple-view"), "simple view")?;
    let advanced_page = unique(functions_referencing(image, b"csp-advanced"), "advanced page")?;
    let sv_calls = callees(image, simple_view);
    let adv_calls: BTreeSet<usize> = callees(image, advanced_page).into_iter().collect();
    let layout_idx = sv_calls
        .iter()
        .position(|&at| at == simple_view_layout)
        .ok_or("AdvancedPermissions: simple view layout call missing")?;
    let state_mut = sv_calls
        .get(layout_idx.wrapping_sub(1))
        .copied()
        .filter(|at| adv_calls.contains(at))
        .ok_or("AdvancedPermissions: state getter not before simple view layout")?;

    let perms_adapter = locate_adapter(
        image,
        b"discord_desktop_channel_list_view::channel_permissions::PermsMsg",
    )?;
    let make_mut = image
        .functions_at_column(b"leyline/src/box_pool.rs", 47)
        .into_iter()
        .map(|(start, _)| (image.callers(start).len(), start))
        .max()
        .map(|(_, start)| start)
        .ok_or("AdvancedPermissions: no box_pool.rs make_mut")?;
    let click = locate_click(image).ok();
    let drop_slow = unique(
        callees(image, make_mut)
            .into_iter()
            .filter(|&at| {
                let callers = image.callers(at).len();
                // The panic helper make_mut also calls is as common but never returns.
                let returns = image.function_bounds(at).is_some_and(|(s, e)| {
                    if image.arm64 {
                        (s..e)
                            .step_by(4)
                            .any(|pc| read_u32(image, pc).is_some_and(|word| arm64::decode(word, pc) == Ins::Ret))
                    } else {
                        x86_code(image, s, e).iter().any(|ins| ins.mnemonic() == Mnemonic::Ret)
                    }
                });
                (5_000..=150_000).contains(&callers)
                    && image
                        .function_bounds(at)
                        .is_some_and(|(s, e)| (0x30..0x80).contains(&(e - s)))
                    && !callees(image, at).is_empty()
                    && returns
            })
            .collect(),
        "Rc drop_slow",
    )?;

    let svl_calls = callees(image, simple_view_layout);
    let ah_calls = callees(image, advanced_header);
    // Newer builds build the icon props in two calls before the icon push.
    let split = if ah_calls.get(12) == Some(&svl_calls[0]) { 0 } else { 2 };
    if svl_calls.len() < 11 || ah_calls.len() < 14 + split {
        return Err("AdvancedPermissions: unexpected call list length".to_owned());
    }
    let empty_div = svl_calls[0];
    let flex = svl_calls[1];
    let flex_col = svl_calls[2];
    let gap = svl_calls[4];
    let append_child = svl_calls[6];
    let items_center = ah_calls[3];
    let text = ah_calls[6];
    let icon = ah_calls[10 + split];
    let set_id = ah_calls[13 + split];
    if ah_calls[1] != empty_div
        || ah_calls[2] != flex
        || ah_calls[5] != gap
        || ah_calls[7] != append_child
        || ah_calls[11 + split] != append_child
        || ah_calls[12 + split] != empty_div
        || svl_calls[10] != advanced_header
    {
        return Err("AdvancedPermissions: builder helpers mismatched between layout and header".to_owned());
    }

    Ok(Targets {
        state_mut,
        advanced_page,
        advanced_header,
        simple_view_layout,
        perms_adapter,
        click,
        drop_slow,
        empty_div,
        flex,
        flex_col,
        items_center,
        gap,
        text,
        icon,
        set_id,
        append_child,
    })
}

fn drop_node(drop_slow: usize, mut node: usize) {
    if node == 0 {
        return;
    }
    // SAFETY: `node` is an owned leyline `Rc` box whose strong count sits at offset 0; when it reaches 0,
    // `drop_slow(&mut node)` runs its drop glue and releases the box.
    unsafe {
        let strong = node as *mut usize;
        let next = strong.read().saturating_sub(1);
        strong.write(next);
        if next == 0 {
            let slow: extern "C-unwind" fn(*mut usize) = std::mem::transmute(drop_slow);
            slow(&mut node);
        }
    }
}

fn make_clickable(targets: &Targets, node: &mut usize) {
    let Some((make_mut, click_field)) = targets.click else {
        return;
    };
    // SAFETY: `make_mut` is leyline's `Rc::make_mut` for an element and returns the element; the click
    // message is an `Option<Rc<dyn Any>>` at `click_field`, and Phoenix frees our Rc with its own allocator.
    unsafe {
        let make_mut: extern "C-unwind" fn(*mut usize) -> *mut u8 = std::mem::transmute(make_mut);
        let field = make_mut(node).add(click_field).cast::<[usize; 2]>();
        if (*field)[0] != 0 {
            return;
        }
        let rc = gpui::allocate(8, 24).cast::<u64>();
        if rc.is_null() {
            return;
        }
        rc.cast::<[u64; 3]>().write([1, 1, 0]);
        field.write([rc as usize, &MESSAGE as *const AnyVtable as usize]);
    }
}

extern "C-unwind" fn state_mut_detour(slot: *mut c_void) -> *mut u8 {
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(*mut c_void) -> *mut u8 =
        unsafe { std::mem::transmute(STATE_MUT_TRAMP.load(Ordering::Acquire)) };
    let state = original(slot);
    if !state.is_null() {
        let addr = state as usize;
        if LAST_STATE.swap(addr, Ordering::AcqRel) != addr {
            let collapsed = settings_model::get_or("plugins.AdvancedPermissions.collapsedByDefault", false);
            SIMPLIFIED_OPEN.store(!collapsed, Ordering::Release);
        }
        if settings_model::get_or("plugins.AdvancedPermissions.enabled", false) {
            // SAFETY: `state` is a valid `ChannelAccessState` whose `expanded` bool sits at +0x118.
            unsafe { state.add(CHANNEL_ACCESS_EXPANDED).write(1) };
        }
    }
    state
}

#[cfg(target_arch = "x86_64")]
extern "C-unwind" fn advanced_page_detour(
    sret: *mut c_void,
    self_ptr: *mut c_void,
    window: *mut c_void,
    cx: *const u64,
) -> *mut c_void {
    if !cx.is_null() {
        // SAFETY: `cx` is `&mut Context<ChannelSettings>` whose `EntityId` sits at +8.
        let entity = unsafe { cx.add(1).read() };
        if entity != 0 {
            LAST_ENTITY.store(entity, Ordering::Release);
        }
    }
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(*mut c_void, *mut c_void, *mut c_void, *const u64) -> *mut c_void =
        unsafe { std::mem::transmute(PAGE_TRAMP.load(Ordering::Acquire)) };
    original(sret, self_ptr, window, cx)
}

#[cfg(target_arch = "aarch64")]
#[repr(C)]
struct AnyElem([usize; 4]);

#[cfg(target_arch = "aarch64")]
extern "C-unwind" fn advanced_page_detour(self_ptr: *mut c_void, window: *mut c_void, cx: *const u64) -> AnyElem {
    if !cx.is_null() {
        // SAFETY: `cx` is `&mut Context<ChannelSettings>` whose `EntityId` sits at +8.
        let entity = unsafe { cx.add(1).read() };
        if entity != 0 {
            LAST_ENTITY.store(entity, Ordering::Release);
        }
    }
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(*mut c_void, *mut c_void, *const u64) -> AnyElem =
        unsafe { std::mem::transmute(PAGE_TRAMP.load(Ordering::Acquire)) };
    original(self_ptr, window, cx)
}

extern "C-unwind" fn advanced_header_detour(expanded: bool, theme: *const u8) -> usize {
    if settings_model::get_or("plugins.AdvancedPermissions.enabled", false) {
        if let Some(targets) = TARGETS.get() {
            // SAFETY: `empty_div` takes no arguments and returns an owned leyline `Rc<Node>`.
            let empty_div: extern "C-unwind" fn() -> usize = unsafe { std::mem::transmute(targets.empty_div) };
            return empty_div();
        }
    }
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(bool, *const u8) -> usize =
        unsafe { std::mem::transmute(HEADER_TRAMP.load(Ordering::Acquire)) };
    original(expanded, theme)
}

extern "C-unwind" fn simple_view_layout_detour(props: *mut SimpleViewProps, theme: *const u8) -> usize {
    if settings_model::get_or("plugins.AdvancedPermissions.enabled", false) && !props.is_null() && !theme.is_null() {
        if let Some(targets) = TARGETS.get() {
            let mode = settings_model::with_read(|values| {
                match values
                    .get("plugins.AdvancedPermissions.simplifiedCard")
                    .and_then(|v| v.as_str())
                {
                    Some("show") => SimplifiedCard::Show,
                    Some("collapse") => SimplifiedCard::Collapse,
                    _ => SimplifiedCard::Hide,
                }
            });
            match mode {
                SimplifiedCard::Show => {}
                SimplifiedCard::Hide => {
                    // SAFETY: `props` points to an initialized `SimpleViewProps` and `empty_div` / `drop_node`
                    // match Phoenix's leyline element ABIs.
                    unsafe {
                        let empty_div: extern "C-unwind" fn() -> usize = std::mem::transmute(targets.empty_div);
                        let old = (*props).private_card;
                        (*props).private_card = empty_div();
                        drop_node(targets.drop_slow, old);
                    }
                }
                SimplifiedCard::Collapse => {
                    // SAFETY: `props` points to an initialized `SimpleViewProps` and all resolved builder
                    // targets match Phoenix's leyline element ABIs.
                    unsafe {
                        let empty_div: extern "C-unwind" fn() -> usize = std::mem::transmute(targets.empty_div);
                        let flex: extern "C-unwind" fn(usize) -> usize = std::mem::transmute(targets.flex);
                        let flex_col: extern "C-unwind" fn(usize) -> usize = std::mem::transmute(targets.flex_col);
                        let items_center: extern "C-unwind" fn(usize) -> usize =
                            std::mem::transmute(targets.items_center);
                        let gap: extern "C-unwind" fn(usize, f32) -> usize = std::mem::transmute(targets.gap);
                        let text: extern "C-unwind" fn(u16, u32, u32, *const SharedString, *const u8) -> usize =
                            std::mem::transmute(targets.text);
                        let icon: extern "C-unwind" fn(usize, *const IconProps) -> usize =
                            std::mem::transmute(targets.icon);
                        let set_id: extern "C-unwind" fn(usize, *const u8, usize) -> usize =
                            std::mem::transmute(targets.set_id);
                        let append: extern "C-unwind" fn(usize, usize) -> usize =
                            std::mem::transmute(targets.append_child);

                        let old = (*props).private_card;
                        let open = SIMPLIFIED_OPEN.load(Ordering::Acquire);
                        let mut row = gap(items_center(flex(empty_div())), 8.0);
                        row = set_id(row, b"csp-simplified-toggle".as_ptr(), 21);
                        let title = SharedString {
                            tag: 0x18,
                            ptr: b"Simplified permissions".as_ptr(),
                            len: 22,
                        };
                        row = append(row, text(TEXT_STYLE_TITLE, 1, 0, &title, theme));
                        let chevron = IconProps {
                            kind: ICON_KIND,
                            size: ICON_SIZE_PX,
                            color: theme.add(THEME_ICON_COLOR).cast::<u32>().read(),
                            zero: [0; 3],
                            icon_id: if open { ICON_CHEVRON_DOWN } else { ICON_CHEVRON_RIGHT },
                            flags: ICON_FLAGS,
                        };
                        row = append(row, icon(empty_div(), &chevron));
                        make_clickable(targets, &mut row);

                        let mut col = append(gap(flex_col(empty_div()), 12.0), row);
                        if open {
                            col = append(col, old);
                        } else {
                            drop_node(targets.drop_slow, old);
                        }
                        (*props).private_card = col;
                    }
                }
            }
        }
    }
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(*mut SimpleViewProps, *const u8) -> usize =
        unsafe { std::mem::transmute(LAYOUT_TRAMP.load(Ordering::Acquire)) };
    original(props, theme)
}

extern "C-unwind" fn perms_adapter_detour(window: usize, app: *mut c_void, handler: usize, message: *const [usize; 2]) {
    // SAFETY: the adapter receives `&Rc<dyn Any>` and our sentinel message uses `MESSAGE` as its vtable.
    let ours = unsafe { !message.is_null() && (*message)[1] == &MESSAGE as *const AnyVtable as usize };
    if ours {
        SIMPLIFIED_OPEN.fetch_xor(true, Ordering::AcqRel);
        let entity = LAST_ENTITY.load(Ordering::Acquire);
        if entity != 0 {
            Gpui::notify_entity(app, entity);
        } else {
            Gpui::notify_current_view(app);
        }
        return;
    }
    // SAFETY: set before the entry is patched.
    let original: extern "C-unwind" fn(usize, *mut c_void, usize, *const [usize; 2]) =
        unsafe { std::mem::transmute(ADAPTER_TRAMP.load(Ordering::Acquire)) };
    original(window, app, handler, message)
}

pub fn install(image: &Image) -> String {
    let targets = match locate(image) {
        Ok(targets) => targets,
        Err(err) => return err,
    };
    #[cfg(target_arch = "x86_64")]
    if let Err(refusal) = forwards(image, targets.state_mut, 1)
        .and(forwards(image, targets.advanced_page, 4))
        .and(forwards(image, targets.advanced_header, 2))
        .and(forwards(image, targets.simple_view_layout, 2))
        .and(forwards(image, targets.perms_adapter, 4))
    {
        return refusal.describe("AdvancedPermissions: hook target");
    }
    let _ = TARGETS.set(targets);
    // SAFETY: each detour matches its target's ABI and forwards all arguments it reads.
    match unsafe {
        Hook::install_all(&[
            (
                targets.state_mut,
                state_mut_detour as *const () as usize,
                &STATE_MUT_TRAMP,
            ),
            (
                targets.advanced_page,
                advanced_page_detour as *const () as usize,
                &PAGE_TRAMP,
            ),
            (
                targets.advanced_header,
                advanced_header_detour as *const () as usize,
                &HEADER_TRAMP,
            ),
            (
                targets.simple_view_layout,
                simple_view_layout_detour as *const () as usize,
                &LAYOUT_TRAMP,
            ),
            (
                targets.perms_adapter,
                perms_adapter_detour as *const () as usize,
                &ADAPTER_TRAMP,
            ),
        ])
    } {
        Ok(()) => format!(
            "AdvancedPermissions: hooked state at {:#x}, page at {:#x}, header at {:#x}, layout at {:#x}, adapter at {:#x}",
            targets.state_mut - image.base,
            targets.advanced_page - image.base,
            targets.advanced_header - image.base,
            targets.simple_view_layout - image.base,
            targets.perms_adapter - image.base,
        ),
        Err((at, err)) => format!("AdvancedPermissions: hook at {:#x} failed: {err}", at - image.base),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_channel_permissions_hooks() {
        use crate::utils::pins::{Address, Offset, Pins};
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let targets = locate(&image).unwrap();
            if !image.arm64 {
                forwards(&image, targets.state_mut, 1)
                    .and(forwards(&image, targets.advanced_page, 4))
                    .and(forwards(&image, targets.advanced_header, 2))
                    .and(forwards(&image, targets.simple_view_layout, 2))
                    .and(forwards(&image, targets.perms_adapter, 4))
                    .unwrap_or_else(|refusal| panic!("{}", refusal.describe(variable)));
            }
            let at = |addr: usize| Address(addr - image.base);
            let mut pins = Pins::open(&image, "advanced_permissions");
            pins.pin("state_mut", Some(at(targets.state_mut)));
            pins.pin("advanced_page", Some(at(targets.advanced_page)));
            pins.pin("advanced_header", Some(at(targets.advanced_header)));
            pins.pin("simple_view_layout", Some(at(targets.simple_view_layout)));
            pins.pin("perms_adapter", Some(at(targets.perms_adapter)));
            pins.pin("make_mut", targets.click.map(|(make_mut, _)| at(make_mut)));
            pins.pin("click_offset", targets.click.map(|(_, field)| Offset(field)));
            pins.pin("drop_slow", Some(at(targets.drop_slow)));
            pins.pin("empty_div", Some(at(targets.empty_div)));
            pins.pin("flex", Some(at(targets.flex)));
            pins.pin("flex_col", Some(at(targets.flex_col)));
            pins.pin("items_center", Some(at(targets.items_center)));
            pins.pin("gap", Some(at(targets.gap)));
            pins.pin("text", Some(at(targets.text)));
            pins.pin("icon", Some(at(targets.icon)));
            pins.pin("set_id", Some(at(targets.set_id)));
            pins.pin("append_child", Some(at(targets.append_child)));
        }
    }
}
