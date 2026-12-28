//! Native attachment sites for the Mana expression picker.

use std::cell::Cell;
use std::ffi::c_void;
use std::ops::ControlFlow;
use std::sync::OnceLock;

use iced_x86::{Mnemonic, Register};

use super::{arguments, code, one, references, replace_direct_call};
use crate::patches::locate::x86_code;
use crate::utils::{
    flow::{self, Value},
    image::Image,
    ops::{Op, Target},
};

type CallSite = (usize, usize);

#[derive(Debug)]
struct Routes {
    render: CallSite,
    tabs: usize,
}

fn locate(image: &Image) -> Result<Routes, String> {
    let cards = references(image, b"expression-picker-card");
    let navigation = references(image, b"expression-picker-nav");
    let categories = references(image, b"Expression Picker Categories");
    let mut routes = Vec::new();
    for panel in references(image, b"expression-picker-panel") {
        let Some((start, end)) = image.function_bounds(panel) else {
            continue;
        };
        let Some(card) = cards.iter().copied().filter(|&site| (panel..end).contains(&site)).min() else {
            continue;
        };
        let Ok(render) = locate_renderer_call(image, start) else {
            continue;
        };
        for (_, nav) in image.calls_in(start, panel) {
            let Some((nav_start, nav_end)) = image.function_bounds(nav) else {
                continue;
            };
            if nav != nav_start
                || !navigation.iter().any(|site| (nav..nav_end).contains(site))
                || !categories.iter().any(|site| (nav..nav_end).contains(site))
            {
                continue;
            }
            // The last navigation builder call appends the completed tab row
            // to its outer container and returns that container.
            let tabs = code(image, nav)?;
            let terminator = tabs.iter().rposition(|ins| ins.mnemonic() == Mnemonic::Ret);
            let Some((tabs, append)) = terminator.and_then(|at| tabs[..at].iter().rev().find_map(super::call)) else {
                continue;
            };
            if !appends_child(image, append) {
                continue;
            }
            // The selected content is the panel renderer's third argument.
            // Its native ownership transfer comes before the popup card.
            flow::walk::<()>(image, start, end, |insn, state| {
                if (panel..card).contains(&insn.at)
                    && insn.op == Op::Call(Target::Direct(append))
                    && state.argument(1) == Value::Argument(2)
                {
                    routes.push(Routes { render, tabs });
                }
                ControlFlow::Continue(())
            });
        }
    }
    one(
        routes.into_iter(),
        "Mana picker tab or content attachment unavailable or ambiguous",
    )
}

fn locate_renderer_call(image: &Image, renderer: usize) -> Result<CallSite, String> {
    arguments::forwards(image, renderer, 4).map_err(|error| error.describe("Mana panel renderer"))?;
    let mut sites = image.call_refs(renderer).into_iter().filter(|site| {
        let Some((start, end)) = image.function_bounds(*site) else {
            return false;
        };
        // The parent prepares the selected child and optional overlay, then
        // forwards its borrowed native render context to the panel.
        flow::walk::<()>(image, start, end, |insn, state| {
            if insn.at == *site
                && insn.op == Op::Call(Target::Direct(renderer))
                && state.argument(1) == Value::Argument(1)
            {
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        })
        .is_some()
    });
    one(
        sites.by_ref().map(|site| (site, renderer)),
        "Mana panel render context unavailable or ambiguous",
    )
}

fn appends_child(image: &Image, entry: usize) -> bool {
    let Some((start, end)) = image.function_bounds(entry) else {
        return false;
    };
    if start != entry || arguments::forwards(image, entry, 2).is_err() {
        return false;
    }
    // The appender moves the child pointer into a discriminated node record.
    // Its other call borrows the parent so native code owns the actual append.
    flow::walk::<()>(image, start, end, |insn, state| {
        if let Op::Call(Target::Direct(_)) = insn.op
            && let Value::Stack(node) = state.argument(1)
            && state.pointee(Value::Stack(node)) == Value::Constant(0)
            && state.pointee(Value::Stack(node + 8)) == Value::Argument(1)
        {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    })
    .is_some()
}

type Render = unsafe extern "C-unwind" fn(usize, *const c_void, usize, usize) -> usize;
static RENDER: OnceLock<Render> = OnceLock::new();

thread_local! {
    static IN_MANA_PICKER: Cell<bool> = const { Cell::new(false) };
}

unsafe extern "C-unwind" fn render_panel(picker: usize, context: *const c_void, child: usize, overlay: usize) -> usize {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            IN_MANA_PICKER.set(self.0);
        }
    }

    let original = RENDER.get().expect("Mana renderer installed before use");
    let _restore = Restore(IN_MANA_PICKER.replace(!context.is_null()));
    // SAFETY: the locator verified the four arguments at the native call site.
    unsafe { original(picker, context, child, overlay) }
}

type GifContent = unsafe extern "C-unwind" fn(*mut c_void, *const c_void) -> usize;
type GifFront = unsafe extern "C-unwind" fn(usize, usize, usize, usize, usize, usize) -> usize;
static GIF_CONTENT: OnceLock<GifContent> = OnceLock::new();
static GIF_FRONT: OnceLock<GifFront> = OnceLock::new();

fn locate_gif_content(image: &Image) -> Result<(CallSite, CallSite, Grid), String> {
    let header = references(image, b"gif-picker-header");
    let content = references(image, b"gif-picker-content");
    let (content_id, render, _) = one(
        content.into_iter().filter_map(|site| {
            let (start, end) = image.function_bounds(site)?;
            header
                .iter()
                .any(|&site| (start..end).contains(&site))
                .then_some((site, start, end))
        }),
        "Mana GIF content builder unavailable or ambiguous",
    )?;
    arguments::forwards(image, render, 2).map_err(|error| error.describe("Mana GIF content builder"))?;
    let site = one(
        image.call_refs(render).into_iter().filter(|site| {
            let Some((start, end)) = image.function_bounds(*site) else {
                return false;
            };
            flow::walk(image, start, end, |insn, state| {
                if insn.at > *site
                    && matches!(insn.op, Op::Call(Target::Direct(_)))
                    && state.argument(0) == Value::Returned(Some(render))
                {
                    return ControlFlow::Break(());
                }
                ControlFlow::Continue(())
            })
            .is_some()
        }),
        "Mana GIF content call unavailable or ambiguous",
    )?;
    let front = one(
        references(image, b"gif-picker-front").into_iter().filter_map(|site| {
            let (start, end) = image.function_bounds(site)?;
            let (call, target) = *image.calls_in(site, end).first()?;
            image
                .callers(start)
                .iter()
                .any(|site| (*site > content_id) && image.function_start(*site) == Some(render))
                .then_some((call, target))
        }),
        "Mana GIF home builder unavailable or ambiguous",
    )?;
    arguments::forwards(image, front.1, 6).map_err(|error| error.describe("Mana GIF home factory"))?;
    let grid = Grid::locate(image, front.1)?;
    Ok(((site, render), front, grid))
}

fn install_gif_content(image: &Image) -> Result<(), String> {
    let ((site, render), front, grid) = locate_gif_content(image)?;
    GRID.set(grid).map_err(|_| "GIF grid already installed")?;
    replace_direct_call(image, front.0, front.1, render_home as *const () as usize, || {
        // SAFETY: location checked this six-argument factory used by the home grid.
        GIF_FRONT
            .set(unsafe { std::mem::transmute::<usize, GifFront>(front.1) })
            .map_err(|_| "Mana GIF home already installed")
    })?;
    replace_direct_call(image, site, render, render_gif_content as *const () as usize, || {
        // SAFETY: preserve the checked two-argument Mana content render.
        GIF_CONTENT
            .set(unsafe { std::mem::transmute::<usize, GifContent>(render) })
            .map_err(|_| "Mana GIF content already installed")
    })
}

// The front page is a single virtual section. Its key and cell callbacks
// must translate the same index, including when the user scrolls back up.
struct Callback {
    offset: usize,
    native: usize,
    table: [usize; 6],
    invoke: usize,
}

struct Grid {
    key: Callback,
    cell: Callback,
}

static GRID: OnceLock<Grid> = OnceLock::new();

impl Grid {
    fn locate(image: &Image, factory: usize) -> Result<Self, String> {
        use iced_x86::{OpKind, Register};
        let instructions = code(image, factory)?;
        // Check the section vector transfer, including its pointer and length,
        // before treating the start of the output as the native Vec header.
        let copies_sections = instructions.windows(4).any(|ops| {
            let [len, store_len, pair, store_pair] = ops else {
                return false;
            };
            len.mnemonic() == Mnemonic::Mov
                && len.op1_kind() == OpKind::Memory
                && len.memory_displacement64() == 16
                && store_len.mnemonic() == Mnemonic::Mov
                && store_len.op0_kind() == OpKind::Memory
                && store_len.memory_base() == Register::RSI
                && store_len.memory_displacement64() == 16
                && store_len.op1_register() == len.op0_register()
                && pair.mnemonic() == Mnemonic::Movups
                && pair.memory_base() == len.memory_base()
                && pair.memory_displacement64() == 0
                && store_pair.mnemonic() == Mnemonic::Movups
                && store_pair.op0_kind() == OpKind::Memory
                && store_pair.memory_base() == Register::RSI
                && store_pair.memory_displacement64() == 0
                && store_pair.op1_register() == pair.op0_register()
        });
        if !copies_sections {
            return Err("Mana GIF section layout unavailable".into());
        }
        let callback = |index: Register, replacement: usize| {
            one(
                instructions.windows(2).filter_map(|pair| {
                    let [addr, store] = pair else { return None };
                    if addr.mnemonic() != Mnemonic::Lea
                        || !addr.is_ip_rel_memory_operand()
                        || store.mnemonic() != Mnemonic::Mov
                        || store.op0_kind() != OpKind::Memory
                        || store.memory_base() != Register::RSI
                        || store.op1_register() != addr.op0_register()
                        || store.memory_index() != Register::None
                    {
                        return None;
                    }
                    let native = addr.ip_rel_memory_address() as usize;
                    let mut table = [0; 6];
                    for (i, word) in table.iter_mut().enumerate() {
                        *word = image.read_uint(native + i * 8, 8)?;
                    }
                    let invoke = table[5];
                    if table[0] == 0
                        || table[2] != 8
                        || table[4] != invoke
                        || table[1] == 0
                        || (index == Register::R9 && table[1] != 8)
                        || (index == Register::R8 && table[1] <= 8)
                    {
                        return None;
                    }
                    let body = code(image, invoke).ok()?;
                    if !body.iter().any(|i| {
                        i.mnemonic() == Mnemonic::Cmp && i.op0_register() == index && i.op1_kind() == OpKind::Memory
                    }) || !body
                        .iter()
                        .any(|i| i.mnemonic() == Mnemonic::Imul && i.op1_register() == index)
                    {
                        return None;
                    }
                    let offset = store.memory_displacement64() as usize;
                    if !(24..1024).contains(&offset) || !offset.is_multiple_of(8) {
                        return None;
                    }
                    table[4] = replacement;
                    table[5] = replacement;
                    Some(Callback {
                        offset,
                        native,
                        table,
                        invoke,
                    })
                }),
                "Mana GIF grid callback unavailable or ambiguous",
            )
        };
        let key = callback(Register::R9, grid_key as *const () as usize)?;
        let cell = callback(Register::R8, grid_cell as *const () as usize)?;
        if key.offset + 32 != cell.offset {
            return Err("Unexpected GIF grid callbacks".into());
        }
        Ok(Self { key, cell })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tile {
    Native(usize),
    Folder(usize),
}

fn category_count(stock: usize, folders: usize, only: bool) -> Option<usize> {
    if !(2..=4096).contains(&stock) {
        return None;
    }
    (if only { 2 } else { stock }).checked_add(folders)
}

fn category(index: usize, folders: usize) -> Tile {
    match index.checked_sub(2) {
        None => Tile::Native(index),
        Some(i) if i < folders => Tile::Folder(i),
        _ => Tile::Native(index - folders),
    }
}

fn home_layout() -> Option<(usize, bool)> {
    crate::plugin_api::extensions::with_visible_meta(super::SLOT, "GifCollections", "gif-collections", |meta| {
        let count = meta["categories"].as_array()?.len().max(1);
        Some((count, meta["onlyShowCollections"] == true))
    })
}

unsafe extern "C-unwind" fn grid_key(
    out: *mut crate::api::SharedString,
    data: usize,
    section: usize,
    index: usize,
) -> *mut crate::api::SharedString {
    let count = home_layout().map_or(0, |x| x.0);
    match category(index, count) {
        Tile::Folder(i) => {
            // SAFETY: Phoenix supplies an uninitialized SharedString return slot.
            unsafe {
                out.write(crate::api::SharedString::owned(&format!("eq-gif-{i}")));
            }
            out
        }
        Tile::Native(i) => {
            type Key = unsafe extern "C-unwind" fn(
                *mut crate::api::SharedString,
                usize,
                usize,
                usize,
            ) -> *mut crate::api::SharedString;
            // SAFETY: preserve the native closure, section and return slot.
            unsafe { std::mem::transmute::<usize, Key>(GRID.get().unwrap().key.invoke)(out, data, section, i) }
        }
    }
}

unsafe extern "C-unwind" fn grid_cell(data: usize, section: usize, index: usize, context: usize) -> usize {
    let count = home_layout().map_or(0, |x| x.0);
    let i = match category(index, count) {
        Tile::Folder(i) => {
            if let Some(node) = crate::plugin_api::message_decorations::gif_folder_node(i) {
                return node;
            } else {
                index
            }
        }
        Tile::Native(i) => i,
    };
    type CellFn = unsafe extern "C-unwind" fn(usize, usize, usize, usize) -> usize;
    // SAFETY: pass the original borrowed render context to the native cell builder.
    unsafe { std::mem::transmute::<usize, CellFn>(GRID.get().unwrap().cell.invoke)(data, section, i, context) }
}

unsafe extern "C-unwind" fn render_home(a: usize, b: usize, c: usize, d: usize, e: usize, f: usize) -> usize {
    let original = GIF_FRONT.get().expect("GIF factory installed");
    // SAFETY: the original constructor initializes the returned grid in its output slot.
    let out = unsafe { original(a, b, c, d, e, f) };
    let Some((folders, only)) = home_layout() else {
        return out;
    };
    if out != a || out == 0 || !crate::plugin_api::message_decorations::hosts_views() {
        return out;
    }
    let grid = GRID.get().unwrap();
    // SAFETY: both vtable offsets come from the constructor's output stores.
    // Its first field is the moved single-section Vec<usize>. Replace only
    // the borrowed callbacks on this new instance, preserving native drop.
    unsafe {
        let words = out as *mut usize;
        let key = words.byte_add(grid.key.offset);
        let cell = words.byte_add(grid.cell.offset);
        if key.read() != grid.key.native
            || cell.read() != grid.cell.native
            || words.read() != 1
            || words.add(2).read() != 1
        {
            return out;
        }
        let len = words.add(1).read() as *mut usize;
        if len.is_null() || !len.is_aligned() {
            return out;
        }
        let stock = len.read();
        let Some(total) = category_count(stock, folders, only) else {
            return out;
        };
        key.write(grid.key.table.as_ptr() as usize);
        cell.write(grid.cell.table.as_ptr() as usize);
        len.write(total);
    }
    out
}

unsafe extern "C-unwind" fn render_gif_content(props: *mut c_void, context: *const c_void) -> usize {
    let original = GIF_CONTENT.get().expect("Mana GIF content installed before use");
    // SAFETY: preserve the native render arguments and move its owned return once.
    let stock = unsafe { original(props, context) };
    if stock == 0 || !super::mana_collection_open() {
        return stock;
    }
    crate::plugin_api::message_decorations::prepend_gif_collections(stock)
}

pub(super) fn install(image: &Image) -> Result<(), String> {
    let routes = locate(image)?;
    replace_direct_call(
        image,
        routes.render.0,
        routes.render.1,
        render_panel as *const () as usize,
        || {
            // SAFETY: the call takes the native picker, its context and two children.
            RENDER
                .set(unsafe { std::mem::transmute::<usize, Render>(routes.render.1) })
                .map_err(|_| "Mana renderer already installed")
        },
    )?;
    if let Err(error) = install_gif_content(image) {
        crate::log(&format!("expression_picker: {error}"));
    } else {
        crate::log("expression_picker: Mana GIF collections attached");
    }
    install_tab(image, routes.tabs)
}
type TabCollector = unsafe extern "C-unwind" fn(*mut c_void, *const [usize; 9]) -> *mut c_void;
type TabLabel = unsafe extern "C-unwind" fn(*mut [u8; 24], u8) -> *mut [u8; 24];
type TabId = unsafe extern "C-unwind" fn(*mut c_void, *const u8, usize) -> *mut c_void;

static TAB_COLLECTOR: OnceLock<TabCollector> = OnceLock::new();
static TAB_LABEL: OnceLock<TabLabel> = OnceLock::new();
static TAB_ID: OnceLock<TabId> = OnceLock::new();
static TAB_INTERACTION_ID: OnceLock<TabId> = OnceLock::new();

type SetTabMessage = unsafe extern "C-unwind" fn(*mut c_void, *const c_void) -> *mut c_void;
type BorrowTab = unsafe extern "C-unwind" fn(*mut *mut c_void) -> *mut u8;
type MessageTypeId = unsafe extern "C-unwind" fn(*mut [u64; 2], *const c_void) -> *mut [u64; 2];

#[derive(Debug, PartialEq, Eq)]
struct TabMessage {
    setter: CallSite,
    borrow: usize,
    vtable_offset: usize,
    vtable: usize,
    type_id: usize,
}

struct TabMessageHook {
    set: SetTabMessage,
    borrow: BorrowTab,
    vtable_offset: usize,
    vtable: usize,
    type_id: MessageTypeId,
    favorite_vtable: [usize; 4],
}

static TAB_MESSAGE: OnceLock<TabMessageHook> = OnceLock::new();

fn locate_tab_message(image: &Image, after: usize) -> Result<TabMessage, String> {
    use crate::utils::flow::Holder;

    let (_, end) = image.function_bounds(after).ok_or("Mana tab collector body missing")?;
    one(
        image.calls_in(after + 1, end).into_iter().filter_map(|(site, setter)| {
            let (start, end) = image.function_bounds(setter)?;
            if start != setter || arguments::forwards(image, setter, 2).is_err() {
                return None;
            }
            let mut borrow = None;
            flow::walk(image, start, end, |insn, state| {
                if let Op::Call(Target::Direct(target)) = insn.op
                    && let Value::Stack(local) = state.argument(0)
                    && state.pointee(Value::Stack(local)) == Value::Argument(0)
                {
                    borrow = Some(target);
                }
                if let Op::Store { src, mem, size: 8, .. } = insn.op
                    && let Value::Offset {
                        from: Holder::Returned(Some(owner)),
                        offset,
                    } = state.address(mem, 0)
                    && Some(owner) == borrow
                    && let Value::Address(vtable) = state.operand(src)
                    && image.read_uint(vtable, 8) == Some(0)
                    && image.read_uint(vtable + 8, 8) == Some(12)
                    && image.read_uint(vtable + 16, 8) == Some(4)
                    && let Some(type_id) = image.read_uint(vtable + 24, 8)
                    && arguments::forwards_leaf(image, type_id, 2).is_ok()
                    && let Ok(vtable_offset) = usize::try_from(offset)
                {
                    return ControlFlow::Break(TabMessage {
                        setter: (site, setter),
                        borrow: owner,
                        vtable_offset,
                        vtable,
                        type_id,
                    });
                }
                ControlFlow::Continue(())
            })
        }),
        "Mana tab click message is missing or ambiguous",
    )
}

unsafe extern "C-unwind" fn set_tab_message(node: *mut c_void, message: *const c_void) -> *mut c_void {
    let hook = TAB_MESSAGE.get().expect("Mana tab message installed before use");
    // SAFETY: the validated collector call passes its owned node and borrowed native message.
    let mut node = unsafe { (hook.set)(node, message) };
    if BUILDING_FAVORITE_TAB.get() {
        // SAFETY: the native setter uses this same borrow to make the node uniquely
        // owned before writing its erased message. Preserve its owner and payload.
        let data = unsafe { (hook.borrow)(&mut node) };
        let slot = unsafe { data.add(hook.vtable_offset).cast::<usize>() };
        if unsafe { slot.read() } == hook.vtable {
            unsafe { slot.write(hook.favorite_vtable.as_ptr() as usize) };
        }
    }
    node
}

unsafe extern "C-unwind" fn favorite_type_id(out: *mut [u64; 2], message: *const c_void) -> *mut [u64; 2] {
    let hook = TAB_MESSAGE.get().expect("Mana tab message installed before dispatch");
    // The scoped tab uses the stock GIF action to open the Div picker. Select
    // the extension before Phoenix processes that action and renders the picker.
    super::on_click(super::OPEN);
    unsafe { (hook.type_id)(out, message) }
}

const FAVORITE_TAB_ID: &str = "equicord-expression-favorite-tab";
const FAVORITE_TAB_LABEL: &str = "Favourite Anything";

thread_local! {
    static BUILDING_FAVORITE_TAB: Cell<bool> = const { Cell::new(false) };
}

fn install_tab(image: &Image, tabs_append: usize) -> Result<(), String> {
    let (collector, label) = locate_stock_tabs(image, tabs_append)?;
    let [id, interaction_id, position] =
        locate_stock_tab_identity(image, image.function_start(label.0).ok_or("Mana tab builder missing")?)?;
    let message = locate_tab_message(image, position.0)?;
    replace_direct_call(
        image,
        message.setter.0,
        message.setter.1,
        set_tab_message as *const () as usize,
        || {
            // SAFETY: the locator ties the setter to its native node borrow and click
            // message vtable. Keep the same trivial drop, payload layout and TypeId.
            let hook = unsafe {
                TabMessageHook {
                    set: std::mem::transmute::<usize, SetTabMessage>(message.setter.1),
                    borrow: std::mem::transmute::<usize, BorrowTab>(message.borrow),
                    vtable_offset: message.vtable_offset,
                    vtable: message.vtable,
                    type_id: std::mem::transmute::<usize, MessageTypeId>(message.type_id),
                    favorite_vtable: [0, 12, 4, favorite_type_id as *const () as usize],
                }
            };
            TAB_MESSAGE.set(hook).map_err(|_| "Mana tab message already installed")
        },
    )?;
    for ((site, target), original, replacement) in [
        (id, &TAB_ID, favorite_tab_id as *const () as usize),
        (
            interaction_id,
            &TAB_INTERACTION_ID,
            favorite_tab_interaction_id as *const () as usize,
        ),
    ] {
        replace_direct_call(image, site, target, replacement, || {
            // SAFETY: checked calls forward a node and the stock tab ID slice.
            original
                .set(unsafe { std::mem::transmute::<usize, TabId>(target) })
                .map_err(|_| "Mana tab ID already installed")
        })?;
    }
    replace_direct_call(
        image,
        label.0,
        label.1,
        favorite_tab_label as *const () as usize,
        || {
            // SAFETY: this is the native short-string output slot for a stock tab enum.
            TAB_LABEL
                .set(unsafe { std::mem::transmute::<usize, TabLabel>(label.1) })
                .map_err(|_| "Mana label already installed")
        },
    )?;
    replace_direct_call(
        image,
        collector.0,
        collector.1,
        append_favorite_tab as *const () as usize,
        || {
            // SAFETY: the locator checked the borrowed nine-word range and captures.
            TAB_COLLECTOR
                .set(unsafe { std::mem::transmute::<usize, TabCollector>(collector.1) })
                .map_err(|_| "Mana tab collector already installed")
        },
    )
}

unsafe extern "C-unwind" fn append_favorite_tab(row: *mut c_void, tabs: *const [usize; 9]) -> *mut c_void {
    let original = TAB_COLLECTOR.get().expect("Mana tab collector installed before use");
    if tabs.is_null() || !IN_MANA_PICKER.get() || !super::extensions::has_visible_slot(super::SLOT) {
        return unsafe { original(row, tabs) };
    }
    // SAFETY: the checked call supplies the live stock Tab range and captures.
    let mut favorite = unsafe { tabs.read() };
    let count = favorite[1].saturating_sub(favorite[0]);
    if favorite[0] == 0 || !(1..=4).contains(&count) {
        return unsafe { original(row, tabs) };
    }
    // SAFETY: the native iterator uses a contiguous range of one-byte tab values.
    let stock = unsafe { std::slice::from_raw_parts(favorite[0] as *const u8, count) };
    const GIF_TAB: u8 = 2;
    if !stock.contains(&GIF_TAB) {
        return unsafe { original(row, tabs) };
    }
    // Both builder calls describe the same ordered set to accessibility consumers.
    let tab_count = count + 1;
    favorite[4] = (&tab_count as *const usize) as usize;
    let row = unsafe { original(row, &favorite) };
    let kind = [GIF_TAB];
    favorite[0] = kind.as_ptr() as usize;
    favorite[1] = favorite[0] + kind.len();
    favorite[2] = favorite[2].saturating_add(count);
    // Keep the native GIF action so Phoenix can open the existing gallery host.
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            BUILDING_FAVORITE_TAB.set(self.0);
        }
    }
    let _restore = Restore(BUILDING_FAVORITE_TAB.replace(true));
    unsafe { original(row, &favorite) }
}

unsafe extern "C-unwind" fn favorite_tab_label(out: *mut [u8; 24], kind: u8) -> *mut [u8; 24] {
    if !BUILDING_FAVORITE_TAB.get() {
        return unsafe { TAB_LABEL.get().expect("Mana tab label installed before use")(out, kind) };
    }
    // Leyline's inline, owned short string stores the UTF-8 length in byte zero.
    let mut label = [0; 24];
    let entries = super::extensions::visible_for_slot(super::SLOT);
    let title = match entries.as_slice() {
        [entry] => entry.meta["label"].as_str().unwrap_or(FAVORITE_TAB_LABEL),
        _ => "Saved",
    };
    let bytes = if title.len() <= 23 { title.as_bytes() } else { b"Saved" };
    label[0] = bytes.len() as u8;
    label[1..=bytes.len()].copy_from_slice(bytes);
    unsafe { out.write(label) };
    out
}

unsafe extern "C-unwind" fn favorite_tab_id(node: *mut c_void, id: *const u8, len: usize) -> *mut c_void {
    let original = TAB_ID.get().expect("Mana tab ID installed before use");
    if BUILDING_FAVORITE_TAB.get() {
        return unsafe { original(node, FAVORITE_TAB_ID.as_ptr(), FAVORITE_TAB_ID.len()) };
    }
    unsafe { original(node, id, len) }
}

unsafe extern "C-unwind" fn favorite_tab_interaction_id(node: *mut c_void, id: *const u8, len: usize) -> *mut c_void {
    let original = TAB_INTERACTION_ID
        .get()
        .expect("Mana tab interaction ID installed before use");
    if BUILDING_FAVORITE_TAB.get() {
        return unsafe { original(node, FAVORITE_TAB_ID.as_ptr(), FAVORITE_TAB_ID.len()) };
    }
    unsafe { original(node, id, len) }
}

fn locate_stock_tabs(image: &Image, tabs_append: usize) -> Result<(CallSite, CallSite), String> {
    use crate::utils::flow::Holder;

    let (navigation, end) = image
        .function_bounds(tabs_append)
        .ok_or("Mana navigation renderer missing")?;
    let collector = flow::walk(image, navigation, end, |insn, state| {
        if insn.at == tabs_append
            && let Value::Returned(Some(target)) = state.argument(1)
        {
            return ControlFlow::Break(target);
        }
        ControlFlow::Continue(())
    })
    .ok_or("Mana tab row is not the result of the native collector")?;
    let (start, end) = image.function_bounds(collector).ok_or("Mana tab collector missing")?;
    arguments::forwards(image, collector, 2).map_err(|err| err.describe("Mana tab collector"))?;

    // The collector borrows an iterator and its per-row captures. The first
    // two words are the beginning and end of the stock tab range.
    let mut fields = 0u16;
    flow::walk::<()>(image, start, end, |insn, state| {
        if let Op::Load { mem, size: 8, .. } = insn.op
            && let Value::Loaded {
                from: Holder::Argument(1),
                offset,
                ..
            } = state.load(mem, 0, 8)
            && (0..=64).contains(&offset)
            && offset % 8 == 0
        {
            fields |= 1 << (offset / 8);
        }
        ControlFlow::Continue(())
    });
    if !matches!(fields, 0xff | 0x1ff) {
        return Err("Mana tab collector does not read the full native range and captures".into());
    }

    let label_sources = references(image, b"EXPRESSION_PICKER_SOUNDMOJI");
    let labels = |start, end| {
        image.calls_in(start, end).into_iter().filter(|&(_, candidate)| {
            let Some((first, last)) = image.function_bounds(candidate) else {
                return false;
            };
            candidate == first
                && label_sources.iter().any(|site| (first..last).contains(site))
                && arguments::forwards(image, candidate, 2).is_ok()
        })
    };
    let outlined = image.calls_in(start, end).into_iter().filter_map(|(_, builder)| {
        let (first, last) = image.function_bounds(builder)?;
        (first == builder && image.call_refs(builder).len() == 1).then_some((first, last))
    });
    let label = one(
        labels(start, end).chain(outlined.flat_map(|(first, last)| labels(first, last))),
        "Mana native tab label builder missing or ambiguous",
    )?;
    let collector_call = one(
        image
            .call_refs(collector)
            .into_iter()
            .filter(|&site| (navigation..tabs_append).contains(&site)),
        "Mana tab collector call missing or ambiguous",
    )?;
    Ok(((collector_call, collector), label))
}

fn keeps_table(image: &Image, table: usize, first: usize, second: usize) -> bool {
    let code = x86_code(image, table, second);
    let Some((load, rest)) = code.split_first() else {
        return false;
    };
    let register = load.op0_register();
    let saved = matches!(
        register,
        Register::RBX | Register::RSI | Register::RDI | Register::R12 | Register::R13 | Register::R14 | Register::R15
    );
    let loaded = |from: usize, to: usize| {
        rest.iter()
            .rposition(|ins| {
                (from..to).contains(&(ins.ip() as usize)) && ins.op0_register().full_register() == Register::RDX
            })
            .filter(|&at| rest[at].mnemonic() == Mnemonic::Mov && rest[at].memory_base() == register)
    };
    saved
        && loaded(table, first).is_some()
        && loaded(first, second).is_some_and(|last| {
            rest[..last]
                .iter()
                .all(|ins| ins.op0_register().full_register() != register)
        })
}

fn locate_stock_tab_identity(image: &Image, builder: usize) -> Result<[CallSite; 3], String> {
    let (start, end) = image
        .function_bounds(builder)
        .ok_or("Mana picker tab collector missing")?;
    let mut setters = Vec::new();
    for id in image.find(b"emoji-picker-tab") {
        for table in image.pointer_refs(id) {
            let matches_id = |index: usize, name: &[u8]| {
                image
                    .read_uint(table + index * size_of::<usize>(), size_of::<usize>())
                    .and_then(|addr| image.read(addr, name.len()))
                    == Some(name)
            };
            if !matches_id(1, b"sticker-picker-tab") || !matches_id(2, b"gif-picker-tab") {
                continue;
            }
            for site in image
                .lea_refs(table)
                .into_iter()
                .filter(|site| (start..end).contains(site))
            {
                // Each use loads the ID from this table and immediately gives
                // the string slice and the current node to a native setter.
                let mut calls = image.calls_in(site, end).into_iter();
                let Some(setter) = calls.next() else {
                    continue;
                };
                if arguments::forwards(image, setter.1, 3).is_ok() {
                    setters.push(setter);
                }
                if let Some(next) = calls.next()
                    && keeps_table(image, site, setter.0, next.0)
                    && arguments::forwards(image, next.1, 3).is_ok()
                {
                    setters.push(next);
                }
            }
        }
    }
    setters.sort_unstable();
    setters.dedup();
    let [id, interaction_id] = setters[..] else {
        return Err("Mana picker tab requires two native identity setters".into());
    };
    let click = one(
        image
            .calls_in(interaction_id.0 + 1, end)
            .into_iter()
            .filter(|&(_, function)| {
                let Some((first, last)) = image.function_bounds(function) else {
                    return false;
                };
                if first != function || arguments::forwards(image, function, 3).is_err() {
                    return false;
                }
                let mut stores = [None; 3];
                flow::walk::<()>(image, first, last, |insn, state| {
                    if let Op::Store { src, mem, size: 8, .. } = insn.op {
                        let value = state.operand(src);
                        match (mem.offset, value) {
                            (0, Value::Constant(1)) => stores[0] = mem.base,
                            (8, Value::Argument(1)) => stores[1] = mem.base,
                            (16, Value::Argument(2)) => stores[2] = mem.base,
                            _ => {}
                        }
                    }
                    ControlFlow::Continue(())
                });
                stores[0].is_some() && stores[0] == stores[1] && stores[1] == stores[2]
            }),
        "Mana picker tab action record is missing or ambiguous",
    )?;
    Ok([id, interaction_id, click])
}

#[cfg(all(test, windows, target_arch = "x86_64"))]
#[test]
fn locates_mana_picker_attachments() {
    use crate::utils::{image::testing::load, pins::Pins};

    let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
        return;
    };
    // Older fixtures have only the Div picker. The Mana card has its own
    // stable ID in the panel renderer.
    if references(&image, b"expression-picker-card").is_empty() {
        return;
    }
    let sites = locate(&image).expect("Mana picker attachments");
    if !references(&image, b"gif-picker-front").is_empty() {
        locate_gif_content(&image).expect("GIF home grid callbacks");
    }
    let mut pins = Pins::open(&image, "expression_picker_mana");
    pins.address("mana_render", sites.render.0);
    pins.address("mana_tabs_child", sites.tabs);
    let (collector, label) = locate_stock_tabs(&image, sites.tabs).expect("Mana stock tab route");
    pins.address("mana_tab_collector", collector.0);
    pins.address("mana_tab_label", label.0);
    let [id, interaction, click] =
        locate_stock_tab_identity(&image, image.function_start(label.0).unwrap()).expect("Mana stock tab identity");
    pins.address("mana_tab_id", id.0);
    pins.address("mana_tab_interaction_id", interaction.0);
    pins.address("mana_tab_action", click.0);
    let message = locate_tab_message(&image, click.0).expect("Mana tab click message");
    pins.address("mana_tab_message", message.setter.0);
}

#[test]
fn gif_grid_preserves_shortcuts_and_offsets_suggestions() {
    use Tile::{Folder, Native};
    let tiles = |only| {
        (0..category_count(5, 3, only).unwrap())
            .map(|i| category(i, 3))
            .collect::<Vec<_>>()
    };
    assert_eq!(tiles(true), [Native(0), Native(1), Folder(0), Folder(1), Folder(2)]);
    assert_eq!(
        tiles(false),
        [
            Native(0),
            Native(1),
            Folder(0),
            Folder(1),
            Folder(2),
            Native(2),
            Native(3),
            Native(4)
        ]
    );
}

#[test]
fn gif_grid_rejects_incomplete_or_overflowing_sections() {
    assert_eq!(category_count(1, 4, true), None);
    assert_eq!(category_count(2, usize::MAX, false), None);
}
