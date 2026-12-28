use super::*;
use crate::components::gpui::locate;
use crate::utils::arguments;
use crate::utils::image::Callees;

static APPEND: AtomicUsize = AtomicUsize::new(0);
static MODAL_KEY: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn install_open(image: &Image) -> Result<(), String> {
    let (site, key) = modal_key_call(image)?;
    crate::utils::hook::replace_direct_call(image, site, key, modal_key as *const () as usize, || {
        MODAL_KEY.store(key, Ordering::Release);
        Ok(())
    })
}

extern "C-unwind" fn modal_key(out: *mut u8, user: u64, has_guild: u64, guild: u64) -> *mut u8 {
    // SAFETY: modal_key_call checks the output pointer, user and optional guild before patching the call.
    let original: extern "C-unwind" fn(*mut u8, u64, u64, u64) -> *mut u8 =
        unsafe { core::mem::transmute(MODAL_KEY.load(Ordering::Acquire)) };
    reset_tabs(user);
    original(out, user, has_guild, guild)
}

fn modal_key_call(image: &Image) -> Result<(usize, usize), String> {
    use crate::utils::flow::Holder;

    let wrapper = crate::patches::always_expand_profiles::targets(image)?.modal;
    let (start, end) = image.function_bounds(wrapper).ok_or("missing profile opener bounds")?;
    let (call, open) = image
        .branches(start, end, Callees::CODE_CALLS)
        .last()
        .copied()
        .ok_or("missing profile opener")?;
    let (open_start, open_end) = image.function_bounds(open).ok_or("missing profile request bounds")?;
    let (site, key) = image
        .branches(open_start, open_end, Callees::CODE_CALLS)
        .first()
        .copied()
        .ok_or("missing profile key call")?;
    let field = flow::walk_with_output(image, open_start, open_end, |insn, state| {
        if insn.at == site
            && matches!(state.argument(0), Value::Stack(_))
            && let Value::Loaded {
                from: Holder::Argument(1),
                offset,
                size: 8,
            } = state.argument(1)
            && [0, 8].into_iter().enumerate().all(|(i, offset)| {
                state.argument(i + 2)
                    == Value::Loaded {
                        from: Holder::Argument(1),
                        offset,
                        size: 8,
                    }
            })
        {
            return ControlFlow::Break(offset);
        }
        ControlFlow::Continue(())
    })
    .ok_or("profile key does not read the request user and guild")?;
    flow::walk_with_output(image, start, end, |insn, state| {
        if insn.at == call
            && let Value::Stack(request) = state.argument(2)
            && state.pointee(Value::Stack(request + field)) == Value::Argument(1)
            && state.pointee(Value::Stack(request)) == Value::Argument(2)
            && state.pointee(Value::Stack(request + 8)) == Value::Argument(3)
        {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    })
    .ok_or("profile opener does not forward the requested user and guild")?;
    let (start, end) = image.function_bounds(key).ok_or("missing profile key builder bounds")?;
    let marker = b"USER_PROFILE_MODAL_KEY:";
    if !flow::addresses(image, start, end)
        .iter()
        .any(|&(_, at)| image.read(at + 1, marker.len()) == Some(marker))
    {
        return Err("missing profile modal key format".into());
    }
    arguments::forwards(image, key, 4).map_err(|e| e.describe("profile key builder"))?;
    flow::walk_with_output(image, start, end, |insn, state| {
        if insn.op == Op::Return && state.value(Reg(0)) == Value::Output {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    })
    .ok_or("profile key does not return the output pointer")?;
    Ok((site, key))
}

pub(crate) fn install(image: &Image) -> Result<(), String> {
    let modal = function_using(image, b"profile_upsell.profile_modal")?;
    let basics = locate::BASICS.get().ok_or("GPUI builders unavailable")?;
    let (site, append) = body_call(image, modal, basics)?;
    crate::utils::hook::replace_direct_call(image, site, append, append_body as *const () as usize, || {
        APPEND.store(append, Ordering::Release);
        Ok(())
    })
}

type Append = extern "C-unwind" fn(*mut Div, *mut Div, *mut u8) -> *mut Div;

pub(crate) struct Panel {
    user: u64,
    tabs: Vec<Tab>,
    pub(super) selected: Option<usize>,
}

struct Widgets {
    column: Div,
    row: Div,
    buttons: Vec<Div>,
    content: Option<Div>,
}

impl Panel {
    pub(super) fn new(user: u64) -> Option<Self> {
        if !Gpui::clicks_ready() || !crate::plugin_api::extensions::is_snowflake(user) {
            return None;
        }
        let Resolved { tabs, selected, .. } = resolve(user, View::Tabs);
        (!tabs.is_empty()).then_some(Self { user, tabs, selected })
    }

    fn widgets(&self, show_return: bool) -> Widgets {
        let g = Gpui;
        let Self {
            user,
            ref tabs,
            selected,
        } = *self;
        let light = light_profile(user, crate::plugin_api::extensions::live_context().guild_id);
        let mut buttons = Vec::with_capacity(tabs.len() + usize::from(show_return && selected.is_some()));
        if show_return && selected.is_some() {
            let button = g.style(g.div(), |style| style.px::<4>(style.layout.padding, 6.0));
            let label = g.text("Profile", 13.0, 600.0, [0.0, 0.0, if light { 0.1 } else { 1.0 }, 0.75]);
            buttons.push(self.native_button(g.child(button, label)));
        }
        for (index, tab) in tabs.iter().enumerate() {
            let active = selected == Some(index);
            let button = g.style(g.div(), |style| {
                style.px::<4>(style.layout.padding, 6.0);
                style.px::<4>(style.layout.corner_radii, 6.0);
                if active {
                    style.background([0.0, 0.0, if light { 0.0 } else { 1.0 }, 0.14]);
                }
            });
            let color = [0.0, 0.0, if light { 0.1 } else { 1.0 }, if active { 1.0 } else { 0.75 }];
            let button = g.child(button, g.text(&tab.label, 13.0, 600.0, color));
            let token = json!([user, tab.key.owner, tab.key.id]).to_string();
            buttons.push(g.attach_left_click_owned(button, &token, |token, _| {
                if let Ok((user, owner, id)) = serde_json::from_str::<(u64, String, String)>(token) {
                    Gpui.reset_menu_scroll("equicord-profile-tab-body");
                    select_tab(user, Some((&owner, &id)));
                }
            }));
        }
        let content = selected.and_then(|index| tabs.get(index)).map(|tab| {
            use crate::components::settings::tabs::plugins::{NodeContext, entry_places, render_extension_node_at};
            let id = json!([user, tab.key.id]).to_string();
            let content = render_extension_node_at(
                &g,
                &entry_places("profile_tab", &tab.key.owner, &tab.key.id),
                "profile_tab",
                &tab.key.owner,
                &id,
                &tab.node,
                NodeContext { depth: 0, light },
            );
            g.menu_scroll(content, "equicord-profile-tab-body", 320.0)
        });
        let row = g.style(g.flex(g.div()), |style| {
            style.width(1.0);
            style.px::<2>(style.layout.gap, 4.0);
            style.put(style.layout.flex_wrap, 1u8);
            style.flex_shrink(0.0);
        });
        let column = g.style(g.flex_col(g.flex(g.div())), |style| {
            style.width(1.0);
            style.flex_grow(1.0);
            style.px::<1>(style.layout.min_size + 8, 0.0);
        });
        Widgets {
            column,
            row,
            buttons,
            content,
        }
    }

    pub(crate) fn render(&self) -> Div {
        let (parent, content) = self.widgets(true).layout();
        match content {
            Some(content) => Gpui.child(parent, content),
            None => parent,
        }
    }

    fn native_button(&self, button: Div) -> Div {
        Gpui.attach_left_click_owned(button, &self.user.to_string(), |user, _| {
            if let Ok(user) = user.parse() {
                select_tab(user, None);
            }
        })
    }
}

impl Widgets {
    fn layout(mut self) -> (Div, Option<Div>) {
        for button in self.buttons {
            self.row = Gpui.child(self.row, button);
        }
        (Gpui.child(self.column, self.row), self.content)
    }
}

extern "C-unwind" fn append_body(out: *mut Div, header: *mut Div, body: *mut u8) -> *mut Div {
    // SAFETY: body_call verifies the three arguments and the Div return before installing this call.
    let original: Append = unsafe { core::mem::transmute(APPEND.load(Ordering::Acquire)) };
    let g = Gpui;
    let prepared = std::panic::catch_unwind(|| {
        let panel = Panel::new(crate::plugin_api::nickname_icons::RENDERING_USER.get())?;
        let native = g.style(g.div(), |style| {
            style.flex_grow(1.0);
            style.flex_shrink(1.0);
            style.px::<1>(style.layout.min_size, 0.0);
        });
        Some((panel.widgets(false), panel.native_button(native)))
    });
    let Ok(Some((mut widgets, native))) = prepared else {
        return original(out, header, body);
    };
    // SAFETY: the first append returned the complete header Div consumed by this second append.
    let native = g.child(native, unsafe { header.read() });
    widgets.row = g.child(widgets.row, native);
    let (mut parent, content) = widgets.layout();
    let Some(content) = content else {
        return original(out, &mut parent, body);
    };
    let mut hidden = g.style(g.div(), |style| {
        style.px::<2>(style.layout.size, 0.0);
        style.px::<2>(style.layout.max_size, 0.0);
        style.put(style.layout.overflow, [2u8; 2]);
    });
    let result = original(out, &mut hidden, body);
    // SAFETY: move the initialized native body into the tree so Phoenix still owns and drops it.
    unsafe { out.write(g.child(g.child(parent, content), out.read())) };
    result
}

fn body_call(image: &Image, modal: usize, basics: &locate::Basics) -> Result<(usize, usize), String> {
    let (start, end) = image.function_bounds(modal).ok_or("missing profile modal bounds")?;
    let labels = image.find(b"profile-tab-list");
    let bars = image.find(b"profile-tabs");
    let refs = flow::addresses(image, start, end);
    let [list] = refs
        .iter()
        .filter_map(|&(at, addr)| labels.contains(&addr).then_some(at))
        .collect::<Vec<_>>()[..]
    else {
        return Err("profile tab list not unique".into());
    };
    if !refs.iter().any(|(_, addr)| bars.contains(addr)) {
        return Err("missing profile tab bar".into());
    }
    let mut rule = Callees::CODE_CALLS;
    rule.arm64.thunks = crate::utils::image::Arm64Thunks::LookedThrough;
    let calls: HashMap<_, _> = image.branches(start, end, rule).into_iter().collect();
    let output = flow::output_register(arguments::abi(image).map_err(|e| e.describe("profile tab builders"))?);
    let first_arg = usize::from(!image.arm64);
    let mut builders = Vec::new();
    flow::walk::<()>(image, start, end, |insn, state| {
        if insn.at > list
            && let Some(&target) = calls.get(&insn.at)
        {
            builders.push((
                insn.at,
                target,
                state.value(output),
                state.argument(first_arg),
                state.argument(first_arg + 1),
            ));
        }
        ControlFlow::Continue(())
    });
    let mut candidates = Vec::new();
    for (i, &(_, target, column, source, _)) in builders.iter().enumerate() {
        if target != basics.flex_col || !matches!(column, Value::Stack(_)) || !matches!(source, Value::Stack(_)) {
            continue;
        }
        if i == 0 || builders[i - 1].1 != basics.div_flex || builders[i - 1].2 != source {
            continue;
        }
        let Some((j, &(_, append, header, _, child))) = builders
            .iter()
            .enumerate()
            .skip(i + 1)
            .find(|(_, call)| call.3 == column)
        else {
            continue;
        };
        if !matches!(header, Value::Stack(_)) || !matches!(child, Value::Stack(_)) {
            continue;
        }
        let Some(&(site, next, out, _, body)) = builders[j + 1..].iter().find(|call| call.3 == header) else {
            continue;
        };
        if next == append && out == column && matches!(body, Value::Stack(_)) {
            candidates.push((site, next));
        }
    }
    let [(site, append)] = candidates[..] else {
        return Err(format!("profile tab body not unique ({} matches)", candidates.len()));
    };
    arguments::forwards(image, append, first_arg + 2).map_err(|e| e.describe("profile tab child"))?;
    let (_, end) = image.function_bounds(append).ok_or("missing tab child bounds")?;
    let mut copied = [false; size_of::<Div>()];
    flow::walk_with_output(image, append, end, |insn, state| {
        if matches!(insn.op, Op::Call(_))
            && state.argument(0) == Value::Output
            && state.argument(1) == Value::Argument(0)
            && state.argument(2) == Value::Constant(size_of::<Div>() as u64)
        {
            return ControlFlow::Break(());
        }
        if image.arm64
            && let Op::Store { src, pair, mem, size } = insn.op
        {
            use crate::utils::flow::Holder;
            for (i, value) in [Some(state.operand(src)), pair.map(|reg| state.value(reg))]
                .into_iter()
                .flatten()
                .enumerate()
            {
                if let Value::Loaded {
                    from: Holder::Output,
                    offset,
                    ..
                } = state.load(mem, i as i64 * i64::from(size), size)
                    && let Ok(at) = usize::try_from(offset)
                    && let Some(bytes) = copied.get_mut(at..).and_then(|tail| tail.get_mut(..usize::from(size)))
                {
                    bytes.fill(
                        value
                            == Value::Loaded {
                                from: Holder::Argument(0),
                                offset,
                                size,
                            },
                    );
                }
            }
            if copied.iter().all(|&byte| byte) {
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    })
    .ok_or("profile tab child does not return its parent div")?;
    Ok((site, append))
}

#[cfg(test)]
#[test]
fn locates_the_profile_tab_body_append() {
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Address, Pins};
    for target in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
        let Some((_memory, image)) = load(target) else {
            continue;
        };
        let modal = function_using(&image, b"profile_upsell.profile_modal").unwrap();
        let basics = locate::basics(&image).unwrap();
        let mut pins = Pins::open(&image, "profile_tabs");
        if !functions_referencing(&image, b"profile-tab-list").contains(&modal) {
            assert!(body_call(&image, modal, &basics).is_err());
        } else {
            let (site, append) = body_call(&image, modal, &basics).unwrap();
            pins.pin("body_call", Address(site - image.base));
            pins.pin("append", Address(append - image.base));
        }
        let (site, append, drop_slow) = leyline::body_call(&image).unwrap();
        pins.pin("leyline_body_call", Address(site - image.base));
        pins.pin("leyline_append", Address(append - image.base));
        pins.pin("leyline_drop_slow", Address(drop_slow - image.base));
        if !image.arm64 {
            let (site, key) = modal_key_call(&image).unwrap();
            pins.pin("modal_key_call", Address(site - image.base));
            pins.pin("modal_key", Address(key - image.base));
        }
    }
}
