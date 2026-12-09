// The bar that shows over a hovered message is a leyline tree (chat-timeline-view hover_bar.rs). Its
// buttons carry no closure, a click sends a MessagesMsg with the message id and an action byte to the
// message row's handler. The hook on the More button's builder adds the plugins' buttons with action
// bytes Phoenix does not use, and the hook on the row's message dispatch takes their messages before
// Phoenix sees them. See docs/re/chat-buttons.md.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::OnceLock;

use iced_x86::{Code, Instruction, Register};

use crate::api::message_popover::{self, SLOTS};
use crate::components::gpui::{self, SharedString};
use crate::utils::arguments;
use crate::utils::hook::{Hook, Trampoline};
use crate::utils::image::{unique, Arch, Image};

const BAR_TEMPLATE: &[u8] = b"\x04bar-\xc0";
const MESSAGES_MSG: &[u8] = b"discord_desktop_app_api::ui::message_row::MessagesMsg";
// Phoenix's actions are 0 to about 16.
const FIRST_ACTION: u8 = 0xe0;
const KEYS: [&str; SLOTS as usize] = [
    "equicord-0",
    "equicord-1",
    "equicord-2",
    "equicord-3",
    "equicord-4",
    "equicord-5",
    "equicord-6",
    "equicord-7",
    "equicord-8",
    "equicord-9",
    "equicord-10",
    "equicord-11",
    "equicord-12",
    "equicord-13",
    "equicord-14",
    "equicord-15",
];

static MORE: Trampoline<More> = Trampoline::new();
static HANDLER: Trampoline<Handler> = Trampoline::new();
static LAYOUT: OnceLock<Layout> = OnceLock::new();

type More = extern "C-unwind" fn(usize, usize, usize, usize) -> usize;
type Handler = extern "C-unwind" fn(usize, usize, usize, usize);
type BarButton = extern "C-unwind" fn(usize, *const u8, usize, u16, *mut SharedString, u8) -> usize;
type Append = extern "C-unwind" fn(usize, usize) -> usize;
type Downcast = extern "C-unwind" fn(usize) -> usize;

// Where a MessagesMsg variant built by a hover bar button keeps its fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Shape {
    outer: (usize, u64),
    tag: (usize, u64),
    message: usize,
    action: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Layout {
    more: usize,
    bar_button: usize,
    append: usize,
    handler: usize,
    downcast: usize,
    click: Shape,
    hover: Shape,
}

fn plain_memory(ins: &Instruction) -> bool {
    ins.memory_index() == Register::None && !matches!(ins.memory_base(), Register::RIP | Register::RSP)
}

fn code(image: &Image, start: usize) -> Vec<Instruction> {
    image
        .function_bounds(start)
        .and_then(|(start, end)| image.instructions(start, end - start))
        .unwrap_or_default()
}

// Direct calls and, as the ELF makes them, calls through the GOT.
fn callees(image: &Image, start: usize) -> Vec<usize> {
    code(image, start)
        .iter()
        .filter_map(|ins| match ins.code() {
            Code::Call_rel32_64 => Some(ins.near_branch_target() as usize),
            Code::Call_rm64 if ins.memory_base() == Register::RIP => {
                image.read_usize(ins.ip_rel_memory_address() as usize)
            }
            _ => None,
        })
        .collect()
}

// The message a function builds: the outer tag and the variant tag stored next to each other,
// then the message id and the action byte.
fn shape(code: &[Instruction]) -> Option<Shape> {
    code.iter().enumerate().find_map(|(at, ins)| {
        let tag = ins.immediate64();
        if ins.code() != Code::Mov_r64_imm64 || tag >> 63 != 1 || tag & !(1 << 63) >= 0x1000 {
            return None;
        }
        let near = &code[at.saturating_sub(8)..(at + 12).min(code.len())];
        let store = code[at + 1..(at + 4).min(code.len())].iter().find(|next| {
            next.code() == Code::Mov_rm64_r64 && plain_memory(next) && next.op1_register() == ins.op0_register()
        })?;
        let base = store.memory_base();
        let after = &code[at + 1..(at + 12).min(code.len())];
        let field = |code: Code| {
            after
                .iter()
                .find(|next| {
                    next.code() == code && next.memory_base() == base && next.op1_register() != ins.op0_register()
                })
                .map(|next| next.memory_displacement64() as usize)
        };
        let outer = near
            .iter()
            .find(|next| next.code() == Code::Mov_rm64_imm32 && next.memory_base() == base)?;
        Some(Shape {
            outer: (outer.memory_displacement64() as usize, outer.immediate32to64() as u64),
            tag: (store.memory_displacement64() as usize, tag),
            message: field(Code::Mov_rm64_r64)?,
            action: field(Code::Mov_rm8_r8)?,
        })
    })
}

// The hover message comes from a closure a callee of the button builder attaches: the call slot
// of a vtable it loads.
fn hover(image: &Image, inner: usize, click: &Shape) -> Result<Shape, String> {
    let found = callees(image, inner)
        .into_iter()
        .flat_map(|callee| code(image, callee))
        .filter(|ins| ins.code() == Code::Lea_r64_m && ins.memory_base() == Register::RIP)
        .filter_map(|ins| image.read_usize(ins.ip_rel_memory_address() as usize + 0x20))
        .filter_map(|call| shape(&code(image, call)))
        .filter(|found| found.outer == click.outer && found.tag.0 == click.tag.0 && found.tag.1 != click.tag.1)
        .collect();
    unique(found, "message popover: hover message")
}

fn locate(image: &Image) -> Result<Layout, String> {
    if matches!(image.arch, Arch::Arm64) {
        return Err("message popover: arm64 is not decoded".to_owned());
    }
    let functions = |sites: Vec<usize>| -> Vec<usize> {
        sites
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .collect()
    };
    // Every hover bar button is made by one builder, which names it from the "bar-" template and
    // builds its click message. Its wrapper only forwards to it.
    let (inner, bar_button) = unique(
        functions(
            image
                .find(BAR_TEMPLATE)
                .into_iter()
                .flat_map(|at| image.lea_refs(at))
                .collect(),
        )
        .into_iter()
        .filter(|&start| shape(&code(image, start)).is_some())
        .flat_map(|inner| {
            functions(image.callers(inner))
                .into_iter()
                .filter(move |&start| callees(image, start) == [inner])
                .map(move |wrapper| (inner, wrapper))
                .collect::<Vec<_>>()
        })
        .collect(),
        "message popover: bar button",
    )?;
    let loads = |start: usize, text: &[u8]| {
        code(image, start).iter().any(|ins| {
            ins.code() == Code::Lea_r64_m
                && ins.memory_base() == Register::RIP
                && image.read(ins.ip_rel_memory_address() as usize, text.len()) == Some(text)
        })
    };
    let more = unique(
        functions(image.callers(bar_button))
            .into_iter()
            .filter(|&start| loads(start, b"MORE") && loads(start, b"more"))
            .collect(),
        "message popover: More button",
    )?;
    let append = callees(image, more)
        .into_iter()
        .skip_while(|&target| target != bar_button)
        .nth(1)
        .ok_or("message popover: the More button appends nothing")?;
    let click = shape(&code(image, inner)).ok_or("message popover: the bar button builds no click message")?;
    let hover = hover(image, inner, &click)?;
    let (downcast, _) = unique(
        image
            .string_refs(MESSAGES_MSG)
            .into_iter()
            .filter_map(|site| image.function_bounds(site))
            .collect(),
        "message popover: MessagesMsg downcast",
    )?;
    // The handler adapter ends in a tail jump, so the hook goes on the dispatch that calls it. The
    // adapter's other caller is the dispatch's second path, three calls down.
    let adapter = unique(
        image
            .callers(downcast)
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .collect(),
        "message popover: MessagesMsg handler",
    )?;
    let callers: Vec<usize> = image
        .callers(adapter)
        .into_iter()
        .filter_map(|site| image.function_start(site))
        .collect();
    let handler = unique(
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
        "message popover: MessagesMsg dispatch",
    )?;
    Ok(Layout {
        more,
        bar_button,
        append,
        handler,
        downcast,
        click,
        hover,
    })
}

fn read<T: Copy>(at: usize) -> T {
    // SAFETY: the callers only read fields the locator found in a MessagesMsg Phoenix handed over.
    unsafe { (at as *const T).read_unaligned() }
}

fn ours(msg: usize, shape: &Shape) -> Option<u8> {
    let action = read::<u8>(msg + shape.action).wrapping_sub(FIRST_ACTION);
    (read::<u64>(msg + shape.outer.0) == shape.outer.1
        && read::<u64>(msg + shape.tag.0) == shape.tag.1
        && action < SLOTS)
        .then_some(action)
}

extern "C-unwind" fn more_detour(row: usize, shown: usize, context: usize, fourth: usize) -> usize {
    // SAFETY: set before the entry is patched.
    let original = unsafe { MORE.original() };
    let mut row = row;
    if let Some(layout) = LAYOUT.get() {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: both were found as the calls the More button's builder makes with these arguments.
            let (bar_button, append): (BarButton, Append) = unsafe {
                (
                    std::mem::transmute::<usize, BarButton>(layout.bar_button),
                    std::mem::transmute::<usize, Append>(layout.append),
                )
            };
            for button in message_popover::buttons() {
                let Some(icon) = gpui::icon(&button.icon) else {
                    continue;
                };
                let key = KEYS[usize::from(button.slot)];
                let mut label = SharedString::new(button.label);
                let made = bar_button(
                    context,
                    key.as_ptr(),
                    key.len(),
                    icon,
                    &mut label,
                    FIRST_ACTION + button.slot,
                );
                row = append(row, made);
            }
        }));
    }
    original(row, shown, context, fourth)
}

extern "C-unwind" fn handler_detour(window: usize, app: usize, handler: usize, msg: usize) {
    // SAFETY: set before the entry is patched.
    let original = unsafe { HANDLER.original() };
    let taken = LAYOUT.get().is_some_and(|layout| {
        // SAFETY: the downcast the handler adapter starts with, on the message the dispatch hands it.
        let msg = unsafe { std::mem::transmute::<usize, Downcast>(layout.downcast) }(msg);
        if let Some(slot) = ours(msg, &layout.click) {
            let message = read::<u64>(msg + layout.click.message);
            let _ = catch_unwind(|| message_popover::clicked(slot, message));
            return true;
        }
        ours(msg, &layout.hover).is_some()
    });
    if !taken {
        original(window, app, handler, msg);
    }
}

pub fn install(image: &Image) -> String {
    let layout = match locate(image) {
        Ok(layout) => layout,
        Err(err) => return err,
    };
    for (name, at, count) in [("More button", layout.more, 4), ("dispatch", layout.handler, 4)] {
        if let Err(refusal) = arguments::forwards(image, at, count) {
            return refusal.describe(&format!("message popover: {name}"));
        }
    }
    let _ = LAYOUT.set(layout);
    // SAFETY: the dispatch is the four argument caller of the adapter that downcasts to MessagesMsg, and the
    // detour forwards all four. Hooked first, so no button of ours shows before its clicks are taken.
    if let Err(err) = unsafe { Hook::install(layout.handler, &HANDLER, handler_detour) } {
        return format!("message popover: dispatch hook failed: {err}");
    }
    // SAFETY: more starts the More button's builder, the only function that loads its label, and the detour
    // forwards its four arguments.
    match unsafe { Hook::install(layout.more, &MORE, more_detour) } {
        Ok(_) => format!(
            "message popover: hooked at {:#x} and {:#x}",
            layout.more, layout.handler
        ),
        Err(err) => format!("message popover: More button hook failed: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;
    use crate::utils::image::{unique, Arch};
    use crate::utils::pins::{Index, Offset, Pins};

    #[test]
    fn locates_the_hover_bar_buttons_and_the_message_handler() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let mut pins = Pins::open(&image, "message_popover");
            if matches!(image.arch, Arch::Arm64) {
                let downcast = unique(
                    image
                        .string_refs(super::MESSAGES_MSG)
                        .into_iter()
                        .filter_map(|site| image.function_start(site))
                        .collect(),
                    "MessagesMsg downcast",
                )
                .unwrap_or_else(|err| panic!("{variable}: {err}"));
                pins.address("downcast", downcast);
                continue;
            }
            let layout = super::locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            pins.address("more", layout.more);
            pins.address("bar_button", layout.bar_button);
            pins.address("append", layout.append);
            pins.address("dispatch", layout.handler);
            pins.address("downcast", layout.downcast);
            for (name, shape) in [("click", layout.click), ("hover", layout.hover)] {
                pins.pin(&format!("{name}.outer"), Index(shape.outer.1 as usize));
                pins.pin(&format!("{name}.tag"), Index((shape.tag.1 & !(1 << 63)) as usize));
                pins.pin(&format!("{name}.message_offset"), Offset(shape.message));
                pins.pin(&format!("{name}.action_offset"), Offset(shape.action));
            }
            assert_eq!((layout.click.outer.0, layout.click.tag.0), (0, 8), "{variable}");
        }
    }

    #[test]
    fn the_hooked_functions_read_their_arguments() {
        let Some((_memory, image)) = load("EQUICORD_TEST_PE") else {
            return;
        };
        let layout = super::locate(&image).unwrap();
        assert_eq!(crate::utils::arguments::count(&image, layout.more), Ok(4));
        assert_eq!(crate::utils::arguments::count(&image, layout.handler), Ok(4));
    }
}
