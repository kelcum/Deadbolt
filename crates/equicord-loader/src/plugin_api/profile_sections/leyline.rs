use super::*;
use crate::utils::arguments;
use crate::utils::image::Callees;

pub(super) fn body_call(image: &Image) -> Result<(usize, usize), String> {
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
    let [(_, make_mut), (push, _), ..] = image.branches(start, end, Callees::CODE_CALLS)[..] else {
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
    flow::walk(image, start, end, |insn, state| {
        if insn.at == push
            && state.argument(0) == Value::Returned(Some(make_mut))
            && let Value::Stack(child) = state.argument(1)
            && state.pointee(Value::Stack(child)) == Value::Constant(0)
            && state.pointee(Value::Stack(child + 8)) == Value::Argument(1)
        {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    })
    .ok_or("profile builder does not append its second argument as a box")?;
    Ok((site, append))
}
