use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use iced_x86::{FlowControl, Instruction, Mnemonic, OpKind, Register};
use serde_json::Value;

use super::locate::{x86_code, x86_has_immediate};
use crate::api::{settings_model, state};
use crate::components::artwork;
use crate::plugin_api::message_decorations::{RENDERING_ROW, request_redraw};
use crate::plugin_api::{extensions, user_avatars};
use crate::utils::arguments::{self, Refusal};
use crate::utils::hook::{Hook, replace_direct_call};
use crate::utils::image::Image;
use crate::utils::sys::is_plausible_ptr;

const COPIES: usize = 12;
const RENDER_ARGUMENTS: usize = 10;
const ICON_ARGUMENTS: usize = 7;
const MOST: usize = 4096;
const FRESH: Duration = Duration::from_secs(10);

const RICH_WORDS: usize = 0x110 / 8;
const RUNS: usize = 0x20 / 8;
const LINKS: usize = 0x38 / 8;
const GAMES: usize = 0x80 / 8;

const USER: u64 = 6;
const ROLE: u64 = 7;
const ROLE_STYLE: u32 = 0;
const PLAIN_STYLE: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy)]
struct Run {
    len: usize,
    style: [u8; 0x28],
    kind: u32,
    gradient: [u32; 4],
    color: u32,
    spoiler: u16,
    rest: [u8; 0x1e],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Link {
    start: usize,
    end: usize,
    kind: u64,
    data: [u64; 7],
}

#[repr(C)]
struct Game {
    hash: [usize; 3],
    name: [usize; 3],
    start: usize,
    end: usize,
    id: u64,
}

const _: () = assert!(size_of::<Run>() == 0x68 && size_of::<Link>() == 0x50 && size_of::<Game>() == 0x48);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Tag {
    User(u64),
    Role(u64),
}

impl Link {
    fn tag(&self) -> Option<Tag> {
        match (self.kind, self.data[0], self.data[1]) {
            (USER, id, _) => Some(Tag::User(id)),
            (ROLE, 1, id) => Some(Tag::Role(id)),
            _ => None,
        }
    }
}

#[derive(Clone, Default, PartialEq, Debug)]
struct Look {
    color: Option<u32>,
    picture: Option<String>,
}

#[derive(Default)]
struct Looks {
    known: HashMap<(u64, Tag), (Instant, Look)>,
    wanted: HashSet<(u64, Tag)>,
    working: bool,
}

static LOOKS: Mutex<Option<Looks>> = Mutex::new(None);
static RENDER: [AtomicUsize; COPIES] = [const { AtomicUsize::new(0) }; COPIES];
static ICON: [AtomicUsize; COPIES] = [const { AtomicUsize::new(0) }; COPIES];
static PICTURE: AtomicUsize = AtomicUsize::new(0);
static CORNER: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static OWN: Cell<usize> = const { Cell::new(0) };
    static ROUND: Cell<f32> = const { Cell::new(0.0) };
}

fn avatars() -> bool {
    settings_model::get_or("plugins.MentionAvatars.enabled", false)
}

fn colors() -> bool {
    settings_model::get_or("plugins.RoleColorEverywhere.enabled", false)
        && settings_model::get_or("plugins.RoleColorEverywhere.chatMentions", true)
}

fn role_color(role: &Value) -> Option<u32> {
    [&role["colors"]["primary_color"], &role["color"]]
        .into_iter()
        .filter_map(Value::as_u64)
        .find(|color| (1..=0xffffff).contains(color))
        .map(|color| color as u32)
}

fn member_id(member: &Value) -> Option<&str> {
    member["user"]["id"].as_str().or_else(|| member["user_id"].as_str())
}

fn look(tag: Tag, guild: &Value, messages: &Value, user: impl FnOnce(&str) -> Value) -> Look {
    let roles = guild["roles"].as_array().map_or(&[][..], Vec::as_slice);
    let id = match tag {
        Tag::Role(id) => {
            let id = id.to_string();
            let icon = roles
                .iter()
                .find(|role| role["id"] == id.as_str())
                .and_then(|role| role["icon"].as_str());
            return Look {
                color: None,
                picture: icon.map(|icon| format!("https://cdn.discordapp.com/role-icons/{id}/{icon}.png?size=64")),
            };
        }
        Tag::User(id) => id,
    };
    let text = id.to_string();
    let mention = messages.as_array().into_iter().flatten().rev().find_map(|message| {
        message["mentions"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|mention| mention["id"] == text.as_str())
    });
    let author = messages
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .find(|message| message["author"]["id"] == text.as_str() && message["member"].is_object())
        .map(|message| &message["member"]);
    let member = guild["members"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|member| member_id(member) == Some(&text))
        .or_else(|| {
            mention
                .map(|mention| &mention["member"])
                .filter(|member| member.is_object())
        })
        .or(author);
    let held = member.and_then(|member| member["roles"].as_array());
    let color = roles
        .iter()
        .filter(|role| role["id"] != guild["id"] && held.is_some_and(|held| held.contains(&role["id"])))
        .filter_map(|role| Some((role["position"].as_i64()?, role_color(role)?)))
        .max_by_key(|&(position, _)| position)
        .map(|(_, color)| color);
    let server = member
        .and_then(|member| member["avatar"].as_str())
        .zip(guild["id"].as_str())
        .map(|(hash, guild)| {
            format!("https://cdn.discordapp.com/guilds/{guild}/users/{id}/avatars/{hash}.png?size=64")
        });
    let picture = server.unwrap_or_else(|| {
        let known = mention
            .and_then(|mention| mention["avatar"].as_str())
            .map(str::to_owned)
            .or_else(|| user(&text)["avatar"].as_str().map(str::to_owned));
        match known {
            Some(hash) => format!("https://cdn.discordapp.com/avatars/{id}/{hash}.png?size=64"),
            None => format!("https://cdn.discordapp.com/embed/avatars/{}.png", (id >> 22) % 6),
        }
    });
    Look {
        color,
        picture: Some(user_avatars::source(id, Some(&picture)).unwrap_or(picture)),
    }
}

fn work() {
    loop {
        std::thread::sleep(Duration::from_millis(50));
        let wanted: Vec<(u64, Tag)> = {
            let mut looks = LOOKS.lock().unwrap_or_else(|err| err.into_inner());
            let looks = looks.get_or_insert_default();
            if looks.wanted.is_empty() {
                looks.working = false;
                return;
            }
            looks.wanted.drain().collect()
        };
        let channels: HashSet<u64> = wanted.iter().map(|&(channel, _)| channel).collect();
        let mut found = Vec::new();
        for channel in channels {
            let guild = state::channel_guild_id(channel)
                .map_or(Value::Null, |guild| state::query("guild", &guild.to_string(), ""));
            let messages = state::query("messages", &channel.to_string(), "");
            for &(_, tag) in wanted.iter().filter(|&&(at, _)| at == channel) {
                let look = look(tag, &guild, &messages, |id| state::query("user", id, ""));
                found.push(((channel, tag), look));
            }
        }
        let mut changed = false;
        let mut looks = LOOKS.lock().unwrap_or_else(|err| err.into_inner());
        let looks = looks.get_or_insert_default();
        if looks.known.len() > MOST {
            looks.known.clear();
        }
        for (key, look) in found {
            changed |= looks.known.get(&key).is_none_or(|(_, old)| *old != look);
            looks.known.insert(key, (Instant::now(), look));
        }
        if changed {
            request_redraw();
        }
    }
}

fn known(tag: Tag) -> Option<Look> {
    let (row, _) = RENDERING_ROW.get();
    let channel = if row == 0 {
        extensions::live_context().channel_id
    } else {
        row
    };
    if channel == 0 {
        return None;
    }
    let mut looks = LOOKS.lock().unwrap_or_else(|err| err.into_inner());
    let looks = looks.get_or_insert_default();
    let known = looks.known.get(&(channel, tag));
    if known.is_none_or(|(at, _)| at.elapsed() > FRESH) {
        looks.wanted.insert((channel, tag));
        if !looks.working {
            looks.working = std::thread::Builder::new()
                .name("equicord-mention-tags".to_owned())
                .spawn(work)
                .is_ok();
        }
    }
    known.map(|(_, look)| look.clone())
}

fn recolor(runs: &[Run], links: &[Link], color: impl Fn(Tag) -> Option<u32>) -> Option<Vec<Run>> {
    let mut out: Option<Vec<Run>> = None;
    for link in links {
        let Some(tag @ Tag::User(_)) = link.tag() else { continue };
        let Some(color) = color(tag) else { continue };
        let mut at = 0;
        for (index, run) in runs.iter().enumerate() {
            if at >= link.start && at < link.end && run.kind == PLAIN_STYLE {
                let run = &mut out.get_or_insert_with(|| runs.to_vec())[index];
                run.kind = ROLE_STYLE;
                run.color = color;
            }
            at += run.len;
        }
    }
    out
}

fn in_spoiler(runs: &[Run], start: usize) -> bool {
    let mut at = 0;
    runs.iter().any(|run| {
        let from = at;
        at += run.len;
        (from..at).contains(&start) && run.spoiler == 1
    })
}

unsafe fn list<'a, T>(rich: &[usize; RICH_WORDS], at: usize) -> &'a [T] {
    let [first, len] = [rich[at], rich[at + 1]];
    if len == 0 || len > MOST || !is_plausible_ptr(first) {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(first as *const T, len) }
}

type Render = extern "C-unwind" fn(usize, usize, usize, usize, usize, usize, usize, usize, usize, usize) -> usize;
type Icon = extern "C-unwind" fn(usize, usize, usize, usize, usize, usize, usize) -> usize;
type Picture = extern "C-unwind" fn(*mut [usize; 3], usize, u64, usize, u32) -> *mut [usize; 3];
type Corner = extern "C-unwind" fn(u8) -> f32;

#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn render<const COPY: usize>(
    out: usize,
    rich: usize,
    a: usize,
    b: usize,
    c: usize,
    d: usize,
    e: usize,
    f: usize,
    g: usize,
    h: usize,
) -> usize {
    let original: Render = unsafe { std::mem::transmute(RENDER[COPY].load(Ordering::Acquire)) };
    if is_plausible_ptr(rich) && colors() {
        let mut copy = unsafe { *(rich as *const [usize; RICH_WORDS]) };
        let links = unsafe { list::<Link>(&copy, LINKS) };
        if !links.is_empty()
            && let Some(runs) = recolor(unsafe { list(&copy, RUNS) }, links, |tag| known(tag)?.color)
        {
            copy[RUNS] = runs.as_ptr() as usize;
            return original(out, copy.as_ptr() as usize, a, b, c, d, e, f, g, h);
        }
    }
    original(out, rich, a, b, c, d, e, f, g, h)
}

extern "C-unwind" fn icon<const COPY: usize>(
    out: usize,
    element: usize,
    rich: usize,
    start: usize,
    end: usize,
    context: usize,
    style: usize,
) -> usize {
    let original: Icon = unsafe { std::mem::transmute(ICON[COPY].load(Ordering::Acquire)) };
    ROUND.set(0.0);
    if is_plausible_ptr(rich) && is_plausible_ptr(style & !4) && artwork::allocator() != 0 && avatars() {
        let mut copy = unsafe { *(rich as *const [usize; RICH_WORDS]) };
        let picture = unsafe { list::<Link>(&copy, LINKS) }
            .iter()
            .find(|link| link.start == start && !in_spoiler(unsafe { list(&copy, RUNS) }, start))
            .and_then(Link::tag)
            .and_then(known)
            .and_then(|look| look.picture);
        if let Some(picture) = picture {
            let game = Game {
                hash: [picture.len(), picture.as_ptr() as usize, picture.len()],
                name: [0, 1, 0],
                start,
                end,
                id: 0,
            };
            copy[GAMES] = &raw const game as usize;
            copy[GAMES + 1] = 1;
            let before = OWN.replace(&raw const game as usize);
            ROUND.set(unsafe { *((style + 0x10) as *const f32) } / 2.0);
            let made = original(out, element, copy.as_ptr() as usize, start, end, context, style);
            OWN.set(before);
            ROUND.set(0.0);
            return made;
        }
    }
    original(out, element, rich, start, end, context, style)
}

extern "C-unwind" fn picture(out: *mut [usize; 3], context: usize, id: u64, game: usize, size: u32) -> *mut [usize; 3] {
    if game != 0 && game == OWN.get() {
        let [len, text, _] = unsafe { (*(game as *const Game)).hash };
        let allocate: extern "C" fn(usize, usize) -> *mut u8 = unsafe { std::mem::transmute(artwork::allocator()) };
        let copy = allocate(len, 1);
        unsafe {
            if copy.is_null() {
                out.write([usize::MAX, 0, 0]);
            } else {
                std::ptr::copy_nonoverlapping(text as *const u8, copy, len);
                out.write([len, copy as usize, len]);
            }
        }
        return out;
    }
    let original: Picture = unsafe { std::mem::transmute(PICTURE.load(Ordering::Acquire)) };
    original(out, context, id, game, size)
}

extern "C-unwind" fn corner(kind: u8) -> f32 {
    let round = ROUND.replace(0.0);
    if round > 0.0 {
        return round;
    }
    let original: Corner = unsafe { std::mem::transmute(CORNER.load(Ordering::Acquire)) };
    original(kind)
}

macro_rules! copies {
    ($function:ident as $kind:ty) => {
        [
            $function::<0> as $kind as usize,
            $function::<1> as $kind as usize,
            $function::<2> as $kind as usize,
            $function::<3> as $kind as usize,
            $function::<4> as $kind as usize,
            $function::<5> as $kind as usize,
            $function::<6> as $kind as usize,
            $function::<7> as $kind as usize,
            $function::<8> as $kind as usize,
            $function::<9> as $kind as usize,
            $function::<10> as $kind as usize,
            $function::<11> as $kind as usize,
        ]
    };
}

struct Targets {
    icons: Vec<usize>,
    renders: Vec<usize>,
    pictures: Vec<usize>,
    corners: Vec<usize>,
    picture: usize,
    corner: usize,
}

fn functions_with(image: &Image, text: &[u8]) -> Vec<(usize, usize)> {
    let mut found: Vec<_> = image
        .find(text)
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .filter_map(|site| image.function_bounds(site))
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

fn called(ins: &Instruction) -> Option<usize> {
    (ins.flow_control() == FlowControl::Call && ins.op0_kind() == OpKind::NearBranch64)
        .then(|| ins.near_branch_target() as usize)
}

fn reads(ins: &Instruction, offset: u64) -> bool {
    ins.op1_kind() == OpKind::Memory && ins.memory_index() == Register::None && ins.memory_displacement64() == offset
}

fn stores(ins: &Instruction, value: u64) -> bool {
    ins.mnemonic() == Mnemonic::Mov && ins.op0_kind() == OpKind::Memory && x86_has_immediate(ins, value)
}

fn check_layout(image: &Image) -> Result<(), String> {
    let valid = functions_with(image, b"UNKNOWN_GAME_PLACEHOLDER")
        .into_iter()
        .any(|(start, end)| {
            let code = x86_code(image, start, end);
            let count = |value| {
                code.iter()
                    .filter(|ins| stores(ins, value) && ins.memory_size().size() == 8)
                    .count()
            };
            let plain = code.iter().any(|ins| {
                stores(ins, PLAIN_STYLE as u64) && ins.memory_size().size() == 4 && ins.memory_displacement64() == 0x28
            });
            let color = code.iter().any(|ins| {
                ins.mnemonic() == Mnemonic::Mov
                    && ins.op0_kind() == OpKind::Memory
                    && ins.op1_kind() == OpKind::Register
                    && ins.memory_size().size() == 4
                    && ins.memory_displacement64() == 0x3c
            });
            count(USER) == 2 && count(ROLE) == 2 && plain && color
        });
    valid.then_some(()).ok_or_else(|| "the tag layout changed".to_owned())
}

fn icon_calls(image: &Image, (start, end): (usize, usize)) -> Option<((usize, usize), (usize, usize))> {
    let code = x86_code(image, start, end);
    let check = code.iter().position(|ins| {
        ins.mnemonic() == Mnemonic::Cmp
            && ins.op0_kind() == OpKind::Memory
            && ins.memory_base() == Register::R9
            && ins.memory_displacement64() == 0
            && x86_has_immediate(ins, u64::MAX)
    })?;
    let head = &code[..check];
    let items = head
        .iter()
        .any(|ins| ins.mnemonic() == Mnemonic::Mov && reads(ins, 0x80))
        && head
            .iter()
            .any(|ins| ins.mnemonic() == Mnemonic::Mov && reads(ins, 0x88))
        && head.iter().any(|ins| {
            ins.mnemonic() == Mnemonic::Cmp && ins.memory_base() == Register::R9 && ins.memory_displacement64() == 0x30
        })
        && head.iter().any(|ins| {
            ins.mnemonic() == Mnemonic::Add && ins.op0_register() == Register::R9 && x86_has_immediate(ins, 0x48)
        });
    let call = check + code[check..].iter().position(|ins| called(ins).is_some())?;
    let id = code[check..call]
        .iter()
        .any(|ins| ins.op0_register() == Register::R8 && ins.memory_base() == Register::R9 && reads(ins, 0x40));
    let names: Vec<usize> = image.find(b"game-mention-icon");
    let name = code
        .iter()
        .position(|ins| ins.mnemonic() == Mnemonic::Lea && names.contains(&(ins.memory_displacement64() as usize)))?;
    let round = code[..name].iter().rposition(|ins| called(ins).is_some())?;
    let kind = &code[round.checked_sub(1)?];
    let rounded = kind.mnemonic() == Mnemonic::Mov
        && kind.op0_register() == Register::CL
        && x86_has_immediate(kind, 1)
        && round > call;
    (items && id && rounded).then_some((
        (code[call].ip() as usize, called(&code[call])?),
        (code[round].ip() as usize, called(&code[round])?),
    ))
}

fn takes_text(image: &Image, target: usize) -> bool {
    let Some((start, end)) = image.function_bounds(target) else {
        return false;
    };
    let mut registers = HashSet::from([Register::RDX]);
    let mut slots = HashSet::new();
    let mut frame = false;
    for ins in x86_code(image, start, end) {
        let slot = (ins.memory_base(), ins.memory_displacement64());
        if ins.mnemonic() == Mnemonic::Imul
            && registers.contains(&ins.memory_base())
            && reads(&ins, 0x28)
            && x86_has_immediate(&ins, size_of::<Run>() as u64)
        {
            return true;
        }
        let probes = std::mem::replace(
            &mut frame,
            ins.mnemonic() == Mnemonic::Mov
                && ins.op0_register() == Register::EAX
                && ins.op1_kind() == OpKind::Immediate32,
        );
        if ins.flow_control() == FlowControl::Call {
            if probes {
                continue;
            }
            for register in [Register::RAX, Register::RCX, Register::RDX, Register::R8, Register::R9] {
                registers.remove(&register);
            }
            continue;
        }
        let kept = ins.mnemonic() == Mnemonic::Mov
            && match ins.op1_kind() {
                OpKind::Register => registers.contains(&ins.op1_register()),
                OpKind::Memory => slots.contains(&slot),
                _ => false,
            };
        match ins.op0_kind() {
            OpKind::Register if kept => {
                registers.insert(ins.op0_register());
            }
            OpKind::Register if !matches!(ins.mnemonic(), Mnemonic::Cmp | Mnemonic::Test | Mnemonic::Push) => {
                registers.remove(&ins.op0_register().full_register());
            }
            OpKind::Memory if kept => {
                slots.insert(slot);
            }
            OpKind::Memory if ins.mnemonic() == Mnemonic::Mov => {
                slots.remove(&slot);
            }
            _ => {}
        }
    }
    false
}

fn accepts(image: &Image, target: usize, forwarded: usize, what: &str) -> Result<(), String> {
    match arguments::forwards(image, target, forwarded) {
        Ok(()) | Err(Refusal::Fewer { .. }) => Ok(()),
        Err(refusal) => Err(refusal.describe(what)),
    }
}

fn locate(image: &Image) -> Result<Targets, String> {
    check_layout(image)?;
    let guilds = functions_with(image, b"mention-guild-icon");
    let icons: Vec<(usize, usize)> = functions_with(image, b"game-mention-icon")
        .into_iter()
        .filter(|function| guilds.contains(function))
        .collect();
    if icons.is_empty() || icons.len() > COPIES {
        return Err(format!(
            "expected 1 to {COPIES} tag icon functions, found {}",
            icons.len()
        ));
    }
    let mut targets = Targets {
        icons: Vec::new(),
        renders: Vec::new(),
        pictures: Vec::new(),
        corners: Vec::new(),
        picture: 0,
        corner: 0,
    };
    for function in icons {
        let ((picture, made), (corner, rounded)) = icon_calls(image, function)
            .ok_or_else(|| format!("the tag icon function at {:#x} changed", function.0 - image.base))?;
        if !targets.icons.is_empty() && (targets.picture, targets.corner) != (made, rounded) {
            return Err("the tag icon functions call different helpers".to_owned());
        }
        (targets.picture, targets.corner) = (made, rounded);
        accepts(image, function.0, ICON_ARGUMENTS, "tag icon function")?;
        targets.icons.push(function.0);
        targets.pictures.push(picture);
        targets.corners.push(corner);
        targets.renders.extend(
            image
                .callers(function.0)
                .into_iter()
                .filter_map(|site| image.function_start(site)),
        );
    }
    targets.renders.sort_unstable();
    targets.renders.dedup();
    if targets.renders.is_empty() || targets.renders.len() > COPIES {
        return Err(format!(
            "expected 1 to {COPIES} text functions, found {}",
            targets.renders.len()
        ));
    }
    for &target in &targets.renders {
        accepts(image, target, RENDER_ARGUMENTS, "text function")?;
        if !takes_text(image, target) {
            return Err(format!("the text function at {:#x} changed", target - image.base));
        }
    }
    Ok(targets)
}

fn hook(image: &Image) -> Result<String, String> {
    let targets = locate(image)?;
    PICTURE.store(targets.picture, Ordering::Release);
    CORNER.store(targets.corner, Ordering::Release);
    for &site in &targets.pictures {
        replace_direct_call(image, site, targets.picture, picture as *const () as usize, || Ok(()))?;
    }
    for &site in &targets.corners {
        replace_direct_call(image, site, targets.corner, corner as *const () as usize, || Ok(()))?;
    }
    let renders = copies!(render as Render);
    let icons = copies!(icon as Icon);
    let hooks: Vec<(usize, usize, &AtomicUsize)> = targets
        .renders
        .iter()
        .zip(renders)
        .zip(&RENDER)
        .chain(targets.icons.iter().zip(icons).zip(&ICON))
        .map(|((&target, detour), slot)| (target, detour, slot))
        .collect();
    unsafe { Hook::install_all(&hooks) }.map_err(|(at, err)| format!("hook {at}: {err}"))?;
    Ok(format!(
        "{} text and {} icon functions",
        targets.renders.len(),
        targets.icons.len()
    ))
}

pub fn install(image: &Image) -> String {
    match hook(image) {
        Ok(found) => format!("mention_tags: hooked {found}"),
        Err(err) => format!("mention_tags: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(len: usize, kind: u32) -> Run {
        Run {
            len,
            style: [0; 0x28],
            kind,
            gradient: [0; 4],
            color: 0,
            spoiler: 0,
            rest: [0; 0x1e],
        }
    }

    fn link(start: usize, end: usize, kind: u64, data: [u64; 2]) -> Link {
        let [first, second] = data;
        Link {
            start,
            end,
            kind,
            data: [first, second, 0, 0, 0, 0, 0],
        }
    }

    fn guild() -> Value {
        json!({
            "id": "300",
            "roles": [
                {"id": "300", "position": 9, "color": 9},
                {"id": "101", "position": 7, "color": 0},
                {"id": "102", "position": 4, "color": 255, "icon": "shield"},
                {"id": "103", "position": 5, "color": 123, "colors": {"primary_color": 65536}}
            ],
            "members": [{"user": {"id": "55"}, "roles": ["102"], "avatar": "server"}]
        })
    }

    #[test]
    fn colors_only_the_runs_of_a_tagged_user() {
        let runs = [
            run(3, u32::MAX),
            run(6, PLAIN_STYLE),
            run(1, u32::MAX),
            run(5, 1),
            run(4, PLAIN_STYLE),
        ];
        let links = [
            link(3, 9, USER, [11, 0]),
            link(10, 15, ROLE, [1, 12]),
            link(15, 19, USER, [13, 0]),
        ];
        let out = recolor(&runs, &links, |tag| (tag == Tag::User(11)).then_some(0xff8800)).unwrap();
        assert_eq!(
            out.iter().map(|run| run.kind).collect::<Vec<_>>(),
            [u32::MAX, 0, u32::MAX, 1, 2]
        );
        assert_eq!(
            out.iter().map(|run| run.color).collect::<Vec<_>>(),
            [0, 0xff8800, 0, 0, 0]
        );
        assert!(recolor(&runs, &links, |_| None).is_none());
        assert_eq!(links[1].tag(), Some(Tag::Role(12)));
        assert_eq!(link(0, 9, ROLE, [0, 0]).tag(), None);
        assert_eq!(link(0, 9, 3, [1, 2]).tag(), None);
    }

    #[test]
    fn finds_tags_inside_spoilers() {
        let hidden = Run {
            spoiler: 1,
            ..run(4, PLAIN_STYLE)
        };
        let runs = [run(3, PLAIN_STYLE), hidden, run(4, PLAIN_STYLE)];
        assert_eq!(
            [0, 3, 6, 7].map(|start| in_spoiler(&runs, start)),
            [false, true, true, false]
        );
        assert!(!in_spoiler(&[], 0));
    }

    #[test]
    fn takes_the_color_and_picture_of_the_tagged_member() {
        let messages = json!([
            {"mentions": [{"id": "44", "avatar": "a_face", "member": {"roles": ["101", "102", "103"]}}]},
            {"author": {"id": "66"}, "member": {"roles": ["102"]}}
        ]);
        let nobody = |_: &str| Value::Null;
        let tagged = look(Tag::User(44), &guild(), &messages, nobody);
        assert_eq!(tagged.color, Some(65536));
        assert_eq!(
            tagged.picture.as_deref(),
            Some("https://cdn.discordapp.com/avatars/44/a_face.png?size=64")
        );
        let member = look(Tag::User(55), &guild(), &messages, nobody);
        assert_eq!(member.color, Some(255));
        assert_eq!(
            member.picture.as_deref(),
            Some("https://cdn.discordapp.com/guilds/300/users/55/avatars/server.png?size=64")
        );
        let author = look(Tag::User(66), &guild(), &messages, |_| json!({"avatar": "own"}));
        assert_eq!(author.color, Some(255));
        assert_eq!(
            author.picture.as_deref(),
            Some("https://cdn.discordapp.com/avatars/66/own.png?size=64")
        );
        let stranger = look(Tag::User(7 << 22), &Value::Null, &Value::Null, nobody);
        assert_eq!(stranger.color, None);
        assert_eq!(
            stranger.picture.as_deref(),
            Some("https://cdn.discordapp.com/embed/avatars/1.png")
        );
    }

    #[test]
    fn takes_the_icon_of_a_tagged_role() {
        let role = |id| look(Tag::Role(id), &guild(), &Value::Null, |_| Value::Null);
        assert_eq!(
            role(102).picture.as_deref(),
            Some("https://cdn.discordapp.com/role-icons/102/shield.png?size=64")
        );
        assert_eq!(role(103), Look::default());
        assert_eq!(role(999), Look::default());
    }

    #[test]
    fn locates_the_tag_functions() {
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let targets = locate(&image).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(targets.icons.len(), targets.pictures.len());
        assert_eq!(targets.icons.len(), targets.corners.len());
        println!(
            "{} text, {} icon, picture {:#x}, corner {:#x}",
            targets.renders.len(),
            targets.icons.len(),
            targets.picture - image.base,
            targets.corner - image.base
        );
    }
}
