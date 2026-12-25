use super::*;
use crate::utils::arguments;
use crate::utils::image::Callees;
use std::sync::OnceLock;

struct Targets {
    append: extern "C-unwind" fn(usize, usize) -> usize,
    drop_slow: usize,
}

static TARGETS: OnceLock<Targets> = OnceLock::new();

pub(crate) fn install(image: &Image) -> Result<(), String> {
    if !crate::plugin_api::message_decorations::hosts_views() {
        return Err("hosted views unavailable".into());
    }
    let (site, append, drop_slow) = body_call(image)?;
    crate::utils::hook::replace_direct_call(image, site, append, append_body as *const () as usize, || {
        // SAFETY: body_call checks that the builder takes two boxes and returns the parent.
        let append = unsafe { core::mem::transmute::<usize, extern "C-unwind" fn(usize, usize) -> usize>(append) };
        TARGETS
            .set(Targets { append, drop_slow })
            .map_err(|_| "profile tabs already installed")
    })
}

enum Content {
    Strip(usize),
    Panel(usize),
}

extern "C-unwind" fn append_body(column: usize, body: usize) -> usize {
    let targets = TARGETS.get().unwrap();
    let content = std::panic::catch_unwind(|| {
        let user = crate::plugin_api::badges::full_profile::rendered_user()?;
        let panel = tabs::Panel::new(user)?;
        let selected = panel.selected.is_some();
        let node = crate::plugin_api::message_decorations::profile_tabs_box(panel)?;
        Some(if selected {
            Content::Panel(node)
        } else {
            Content::Strip(node)
        })
    })
    .unwrap_or_default();
    join(column, body, content, targets.append, |native| {
        // SAFETY: append transferred both native boxes into this owned Leyline tree.
        unsafe { crate::patches::leyline::drop_node(targets.drop_slow, native) };
    })
}

fn join(
    column: usize,
    body: usize,
    content: Option<Content>,
    append: extern "C-unwind" fn(usize, usize) -> usize,
    release: impl FnOnce(usize),
) -> usize {
    match content {
        None => append(column, body),
        Some(Content::Strip(strip)) => append(append(column, strip), body),
        Some(Content::Panel(panel)) => {
            release(append(column, body));
            panel
        }
    }
}

#[test]
fn profile_tabs_release_only_the_replaced_native_tree() {
    extern "C-unwind" fn append(parent: usize, child: usize) -> usize {
        parent * 10 + child
    }
    let mut released = Vec::new();
    assert_eq!(join(1, 3, None, append, |node| released.push(node)), 13);
    assert_eq!(
        join(1, 3, Some(Content::Strip(2)), append, |node| released.push(node)),
        123
    );
    assert!(released.is_empty());
    assert_eq!(
        join(1, 3, Some(Content::Panel(4)), append, |node| released.push(node)),
        4
    );
    assert_eq!(released, [13]);
}

pub(super) fn body_call(image: &Image) -> Result<(usize, usize, usize), String> {
    let card = function_using(image, b"fp-card-column")?;
    let panel = function_using(image, b"fp-tabs-bar")?;
    if !image.callees(card, Callees::CODE_CALLS).contains(&panel) {
        return Err("profile card does not build the tab panel".into());
    }
    let (start, end) = image.function_bounds(panel).ok_or("missing profile panel bounds")?;
    let bars = image.find(b"fp-tabs-bar");
    let bodies = image.find(b"profile-tab-body");
    let refs = flow::addresses(image, start, end);
    let mut labels = refs
        .iter()
        .filter_map(|&(at, addr)| bodies.contains(&addr).then_some(at));
    let first = labels.next().ok_or("missing profile tab body")?;
    let last = labels.next_back().unwrap_or(first);
    let bar = refs
        .iter()
        .find(|(_, addr)| bars.contains(addr))
        .ok_or("missing profile tab bar")?
        .0;
    let calls = image.branches(start, end, Callees::CODE_CALLS);
    let triples = calls.windows(3).filter(|c| c[0].1 == c[1].1 && c[1].1 == c[2].1);
    let mut header = triples.clone().filter(|c| c[0].0 > bar && c[2].0 < first);
    let append = header.next().ok_or("missing profile header builder")?[2].1;
    let mut body = triples.filter(|c| c[0].0 > last && c[2].1 == append);
    let site = body.next().ok_or("missing profile body builder")?[2].0;
    if header.next().is_some() || body.next().is_some() {
        return Err("ambiguous profile panel builders".into());
    }
    arguments::forwards(image, append, 2).map_err(|e| e.describe("profile panel child"))?;
    flow::walk(image, start, end, |insn, state| {
        if insn.at == site
            && state.argument(0) == Value::Returned(Some(append))
            && state.argument(1) == Value::Returned(Some(append))
        {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    })
    .ok_or("profile body does not join two child trees")?;
    let (start, end) = image
        .function_bounds(append)
        .ok_or("missing profile child builder bounds")?;
    let [(make, make_mut), (push, _), ..] = image.branches(start, end, Callees::CODE_CALLS)[..] else {
        return Err("missing profile child append".into());
    };
    let entry = match image.calls_in(make_mut, make_mut + 5)[..] {
        [(at, target)] if at == make_mut => target,
        _ => make_mut,
    };
    if !image
        .functions_at_column(b"leyline/src/box_pool.rs", 47)
        .iter()
        .any(|&(at, _)| at == entry)
    {
        return Err("profile child builder does not use the Leyline box pool".into());
    }
    let returned = if image.arm64 { entry } else { make_mut };
    let mut parent = None;
    let mut appended = false;
    flow::walk(image, start, end, |insn, state| {
        if insn.at == make && state.pointee(state.argument(0)) == Value::Argument(0) {
            parent = Some(state.argument(0));
        }
        if insn.at == push
            && state.argument(0) == Value::Returned(Some(returned))
            && let Value::Stack(child) = state.argument(1)
            && state.pointee(Value::Stack(child)) == Value::Constant(0)
            && state.pointee(Value::Stack(child + 8)) == Value::Argument(1)
        {
            appended = true;
        }
        if appended
            && let Op::Load {
                dst: Reg(0),
                mem,
                size: 8,
                ..
            } = insn.op
            && Some(state.address(mem, 0)) == parent
        {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    })
    .ok_or("profile builder does not return the parent after appending a box")?;
    Ok((site, append, crate::patches::leyline::locate_drop_slow(image, entry)?))
}
