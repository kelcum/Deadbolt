use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
#[cfg(any(
    test,
    any(
        all(target_arch = "x86_64", any(windows, target_os = "linux")),
        all(target_os = "macos", target_arch = "aarch64")
    )
))]
use std::time::{Duration, Instant};

use serde_json::{Value, json};

#[cfg(any(
    test,
    any(
        all(target_arch = "x86_64", any(windows, target_os = "linux")),
        all(target_os = "macos", target_arch = "aarch64")
    )
))]
const MAX_PROFILES: usize = 128;
#[cfg(any(
    test,
    any(
        all(target_arch = "x86_64", any(windows, target_os = "linux")),
        all(target_os = "macos", target_arch = "aarch64")
    )
))]
const REFRESH_INTERVAL: Duration = Duration::from_millis(250);
struct Factory {
    owner: String,
    id: String,
    priority: f64,
}

struct Profile {
    request: u64,
    #[cfg(any(
        test,
        any(
            all(target_arch = "x86_64", any(windows, target_os = "linux")),
            all(target_os = "macos", target_arch = "aarch64")
        )
    ))]
    requested_at: Instant,
    pending: HashMap<String, u64>,
    nodes: HashMap<String, Value>,
}

struct Registry {
    factories: Vec<Factory>,
    profiles: HashMap<u64, Profile>,
    #[cfg(any(
        test,
        any(
            all(target_arch = "x86_64", any(windows, target_os = "linux")),
            all(target_os = "macos", target_arch = "aarch64")
        )
    ))]
    next_request: u64,
}

static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(|| {
    Mutex::new(Registry {
        factories: Vec::new(),
        profiles: HashMap::new(),
        #[cfg(any(
            test,
            any(
                all(target_arch = "x86_64", any(windows, target_os = "linux")),
                all(target_os = "macos", target_arch = "aarch64")
            )
        ))]
        next_request: 1,
    })
});

pub fn register(owner: &str, id: &str, priority: f64) {
    let mut registry = REGISTRY.lock().unwrap_or_else(|error| error.into_inner());
    let factory = Factory {
        owner: owner.to_owned(),
        id: id.to_owned(),
        priority: if priority == 0.0 { 0.0 } else { priority },
    };
    if let Some(existing) = registry.factories.iter_mut().find(|factory| factory.id == id) {
        *existing = factory;
    } else {
        registry.factories.push(factory);
    }
    registry.profiles.clear();
    drop(registry);
    crate::components::gpui::redraw_workspace();
}

pub fn remove(id: &str) -> bool {
    remove_where(|factory| factory.id == id)
}

pub fn clear_owner(owner: &str) {
    remove_where(|factory| factory.owner == owner);
}

fn remove_where(matches: impl Fn(&Factory) -> bool) -> bool {
    let mut registry = REGISTRY.lock().unwrap_or_else(|error| error.into_inner());
    let before = registry.factories.len();
    registry.factories.retain(|factory| !matches(factory));
    if registry.factories.len() == before {
        return false;
    }
    registry.profiles.clear();
    drop(registry);
    crate::components::gpui::redraw_workspace();
    true
}

pub fn accept(owner: &str, payload: &Value) -> bool {
    let field = |key: &str| payload[key].as_str()?.parse::<u64>().ok();
    let (Some(user), Some(request), Some(id)) = (field("userId"), field("request"), payload["id"].as_str()) else {
        return false;
    };
    let mut registry = REGISTRY.lock().unwrap_or_else(|error| error.into_inner());
    if !registry
        .factories
        .iter()
        .any(|factory| factory.owner == owner && factory.id == id)
    {
        return false;
    }
    let Some(profile) = registry.profiles.get_mut(&user) else {
        return false;
    };
    if profile.pending.get(id) != Some(&request) {
        return false;
    }
    profile.pending.remove(id);
    let node = &payload["node"];
    let changed = if node.is_object() {
        if profile.nodes.get(id) == Some(node) {
            false
        } else {
            profile.nodes.insert(id.to_owned(), node.clone());
            true
        }
    } else {
        profile.nodes.remove(id).is_some()
    };
    drop(registry);
    if changed {
        crate::components::gpui::redraw_workspace();
    }
    true
}

#[cfg(any(
    test,
    any(
        all(target_arch = "x86_64", any(windows, target_os = "linux")),
        all(target_os = "macos", target_arch = "aarch64")
    )
))]
pub(crate) struct Icon {
    owner: String,
    id: String,
    node: Value,
}

#[cfg(any(
    test,
    any(
        all(target_arch = "x86_64", any(windows, target_os = "linux")),
        all(target_os = "macos", target_arch = "aarch64")
    )
))]
fn resolve(user: u64) -> Vec<Icon> {
    let mut registry = REGISTRY.lock().unwrap_or_else(|error| error.into_inner());
    if registry.factories.is_empty() {
        return Vec::new();
    }
    let profile = registry.profiles.get(&user);
    let mut factories: Vec<_> = registry.factories.iter().collect();
    factories.sort_by(|a, b| b.priority.total_cmp(&a.priority));
    let icons = factories
        .into_iter()
        .filter_map(|factory| {
            Some(Icon {
                owner: factory.owner.clone(),
                id: factory.id.clone(),
                node: profile?.nodes.get(&factory.id)?.clone(),
            })
        })
        .collect();
    if profile.is_some_and(|profile| profile.requested_at.elapsed() < REFRESH_INTERVAL) {
        return icons;
    }

    // A refresh can rerun completed factories while a slower promise remains in flight.
    let factories: Vec<_> = registry
        .factories
        .iter()
        .filter(|factory| profile.is_none_or(|profile| !profile.pending.contains_key(&factory.id)))
        .map(|factory| (factory.owner.clone(), factory.id.clone()))
        .collect();
    if factories.is_empty() {
        return icons;
    }

    let needs_profile = profile.is_none();
    let request = registry.next_request;
    registry.next_request += 1;
    let now = Instant::now();
    if needs_profile
        && registry.profiles.len() == MAX_PROFILES
        && let Some(oldest) = registry
            .profiles
            .iter()
            .min_by_key(|(_, profile)| profile.request)
            .map(|(&id, _)| id)
    {
        registry.profiles.remove(&oldest);
    }
    let profile = registry.profiles.entry(user).or_insert_with(|| Profile {
        request,
        requested_at: now,
        pending: HashMap::new(),
        nodes: HashMap::new(),
    });
    profile.request = request;
    profile.requested_at = now;
    profile
        .pending
        .extend(factories.iter().map(|(_, id)| (id.clone(), request)));
    drop(registry);

    let event = json!({ "userId": user.to_string(), "request": request.to_string(), "factories": factories });
    if !crate::bridge::try_dispatch_event("equicord:render-nickname-icons", event) {
        let mut registry = REGISTRY.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(profile) = registry.profiles.get_mut(&user) {
            profile.pending.retain(|_, pending| *pending != request);
        }
    }
    icons
}

pub fn install(image: &crate::utils::image::Image) -> String {
    #[cfg(any(
        all(target_arch = "x86_64", any(windows, target_os = "linux")),
        all(target_os = "macos", target_arch = "aarch64")
    ))]
    return native::install(image);
    #[cfg(not(any(
        all(target_arch = "x86_64", any(windows, target_os = "linux")),
        all(target_os = "macos", target_arch = "aarch64")
    )))]
    {
        let _ = image;
        "nickname_icons: the profile nickname renderer is unavailable on this build".to_owned()
    }
}

#[cfg(any(
    all(target_arch = "x86_64", any(windows, target_os = "linux")),
    all(target_os = "macos", target_arch = "aarch64")
))]
pub(crate) fn render_icons(g: &crate::components::gpui::Gpui, icons: &[Icon]) -> crate::components::gpui::Div {
    let mut row = g.style(g.gap(g.flex(g.div()), 4.0), |style| {
        style.put(style.layout.align_items, 4u8);
        style.flex_shrink(0.0);
    });
    for icon in icons {
        row = g.child(
            row,
            crate::components::settings::tabs::plugins::render_extension_node(
                g,
                "nickname_icon",
                &icon.owner,
                &icon.id,
                &icon.node,
            ),
        );
    }
    row
}

#[cfg(any(
    all(target_arch = "x86_64", any(windows, target_os = "linux")),
    all(target_os = "macos", target_arch = "aarch64")
))]
mod native {
    use std::cell::Cell;
    use std::collections::BTreeSet;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::super::{
        extensions::is_snowflake, message_decorations::append_nickname_icons, profile_sections::locate_profile_bodies,
    };
    use crate::components::gpui;
    use crate::utils::arguments::{Abi, Refusal, abi, forwards};
    use crate::utils::arm64::{self, Addressing, Ins};
    use crate::utils::hook::{Hook, replace_direct_call};
    use crate::utils::image::{Callees, Image};
    use iced_x86::{Code, Decoder, DecoderOptions, Mnemonic, OpKind, Register};

    #[cfg_attr(target_arch = "aarch64", allow(dead_code))]
    struct Sites {
        profile: usize,
        header_call: Option<(usize, usize)>,
        username_row: usize,
        user_offset: usize,
        full: FullRow,
    }

    struct FullRow {
        site: usize,
        target: usize,
        mode_offset: usize,
        card_last: bool,
    }

    static PROFILE_RENDER: AtomicUsize = AtomicUsize::new(0);
    static USERNAME_ROW: AtomicUsize = AtomicUsize::new(0);
    static USER_OFFSET: AtomicUsize = AtomicUsize::new(0);
    static CARD_LAST: AtomicBool = AtomicBool::new(false);
    static MODE_OFFSET: AtomicUsize = AtomicUsize::new(0);
    static FULL_ROW: AtomicUsize = AtomicUsize::new(0);

    thread_local! { static PROFILE: Cell<(u64, bool)> = const { Cell::new((0, false)) }; }

    fn references(image: &Image, label: &[u8], prefix: usize) -> BTreeSet<usize> {
        image
            .find(label)
            .into_iter()
            .filter_map(|address| address.checked_sub(prefix))
            .flat_map(|address| image.lea_refs(address))
            .filter_map(|site| image.function_start(site))
            .collect()
    }

    fn called_within(image: &Image, target: usize, expected: usize, remaining: usize) -> bool {
        remaining != 0
            && image
                .callers(target)
                .into_iter()
                .filter_map(|site| image.function_start(site))
                .any(|caller| caller == expected || called_within(image, caller, expected, remaining - 1))
    }

    fn arm_code(image: &Image, start: usize, end: usize) -> Option<Vec<Ins>> {
        Some(
            image
                .read(start, end.checked_sub(start)?)?
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .map(|(index, bytes)| arm64::decode(u32::from_le_bytes(*bytes), start + index * 4))
                .collect(),
        )
    }

    fn arm_mode(image: &Image, profile: usize, modal_site: usize) -> Option<usize> {
        let entry = arm_code(image, profile, profile + 0x90)?;
        let start = modal_site.checked_sub(0x150)?.max(profile);
        let code = arm_code(image, start, modal_site)?;
        let branch = code
            .iter()
            .rposition(|ins| matches!(ins, Ins::BCond { cond: 1, target } if *target > modal_site))?;
        let Ins::Add {
            rd: 31,
            rn: mode,
            imm: -1,
            flags: true,
        } = *code.get(branch.checked_sub(1)?)?
        else {
            return None;
        };
        let load = code[..branch - 1].iter().rposition(|ins| {
            matches!(ins,
                Ins::Load { rt, size: 1, mode: Addressing::Offset, simd: false, .. } if *rt == mode
            )
        })?;
        let Ins::Load { rn: base, offset, .. } = code[load] else {
            return None;
        };
        let early = entry.iter().position(|ins| {
            matches!(ins,
                Ins::Load { rn, offset: field, size: 1, mode: Addressing::Offset, simd: false, .. }
                    if *rn == base && *field == offset
            )
        });
        let end = early.map_or(start + load * 4, |i| profile + i * 4);
        let words = image.read(profile, end - profile)?.as_chunks::<4>().0;
        let Ins::Add {
            rn: card,
            imm,
            flags: false,
            ..
        } = words.iter().enumerate().rev().find_map(|(i, bytes)| {
            let word = u32::from_le_bytes(*bytes);
            arm64::writes_gpr(word, base).then(|| arm64::decode(word, profile + i * 4))
        })?
        else {
            return None;
        };
        if !(early.is_some() && card == 0)
            && !entry
                .iter()
                .any(|ins| matches!(ins, Ins::MovReg { rd, rm: 0 | 4 } if *rd == card))
        {
            return None;
        }
        usize::try_from(imm + offset).ok()
    }

    fn x86_mode(image: &Image, profile: usize, modal_site: usize) -> Option<(usize, bool)> {
        use crate::utils::{
            flow::{self, Value},
            ops,
        };
        use std::ops::ControlFlow;
        let bytes = image.read(profile, modal_site.checked_sub(profile)?)?;
        let code: Vec<_> = Decoder::with_ip(64, bytes, profile as u64, DecoderOptions::NONE)
            .into_iter()
            .collect();
        let mode = code
            .iter()
            .rposition(|ins| ins.code() == Code::Cmp_AL_imm8 && ins.immediate8() == 1)?;
        let field = code[..mode].iter().rev().take(14).find(|ins| {
            ins.code() == Code::Mov_r8_rm8
                && ins.op0_register() == Register::AL
                && ins.memory_base().is_gpr64()
                && ins.memory_index() == Register::None
        })?;
        if abi(image).ok()? == Abi::SysV {
            let saved = code
                .iter()
                .find(|ins| ins.mnemonic() == Mnemonic::Mov && ins.op0_register() == field.memory_base())?;
            if saved.op1_register() != Register::R9 {
                return None;
            }
            return Some((field.memory_displacement64() as usize, true));
        }
        let reg = ops::x86_reg(field.memory_base())?;
        let offset = field.memory_displacement64() as usize;
        flow::walk(image, profile, field.next_ip() as usize, |ins, state| {
            if ins.next() == field.next_ip() as usize {
                return ControlFlow::Break(match state.value(reg) {
                    Value::Argument(1) => Some((offset, false)),
                    Value::Argument(5) => Some((offset, true)),
                    _ => None,
                });
            }
            ControlFlow::Continue(())
        })?
    }

    fn setter_body(image: &Image, target: usize, abi: Abi) -> Option<usize> {
        match abi {
            Abi::Arm64 => {
                let body = match *arm_code(image, target, target + 4)?.first()? {
                    Ins::B(body) => body,
                    _ => target,
                };
                let (_, end) = image.function_bounds(body)?;
                let code = arm_code(image, body, end.min(body + 24 * 4))?;
                let call = code.iter().position(|ins| matches!(ins, Ins::Bl(_)))?;
                let [.., to, Ins::Mov { rd: 2, .. }, _] = code[..=call] else {
                    return None;
                };
                (matches!(to, Ins::Add { rd: 0, .. } | Ins::MovReg { rd: 0, .. })
                    && !code[..call].iter().any(|ins| {
                        matches!(
                            ins,
                            Ins::Mov { rd: 1, .. }
                                | Ins::MovReg { rd: 1, .. }
                                | Ins::Add { rd: 1, .. }
                                | Ins::Load { rt: 1, .. }
                        )
                    }))
                .then_some(body)
            }
            Abi::Win64 | Abi::SysV => {
                let (source, destination, copy_length) = if abi == Abi::Win64 {
                    (Register::RDX, Register::RCX, Register::R8D)
                } else {
                    (Register::RSI, Register::RDI, Register::EDX)
                };
                let (_, end) = image.function_bounds(target)?;
                let code: Vec<_> = Decoder::with_ip(
                    64,
                    image.read(target, end - target)?,
                    target as u64,
                    DecoderOptions::NONE,
                )
                .into_iter()
                .take(24)
                .collect();
                let call = code.iter().position(|ins| ins.mnemonic() == Mnemonic::Call)?;
                let [.., length, to, _] = &code[..=call] else {
                    return None;
                };
                (length.code() == Code::Mov_r32_imm32
                    && length.op0_register() == copy_length
                    && to.code() == Code::Mov_rm64_r64
                    && to.op0_register() == destination
                    && !code[..call]
                        .iter()
                        .any(|ins| ins.op0_kind() == OpKind::Register && ins.op0_register().full_register() == source))
                .then_some(target)
            }
        }
    }

    fn full_row(
        image: &Image,
        profile: usize,
        header: usize,
        modal: &BTreeSet<usize>,
        abi: Abi,
    ) -> Result<FullRow, String> {
        let modal_calls: Vec<_> = image
            .branches_of(profile, Callees::DIRECT_AND_SLOT_CALLS)
            .into_iter()
            .filter(|&(_, target)| modal.contains(&target))
            .collect();
        let [(modal_site, _)] = modal_calls[..] else {
            return Err("full-profile render call is not unique".to_owned());
        };
        // The profile renderer branches to the modal layout when its card mode equals one.
        let (mode_offset, card_last) = match abi {
            Abi::Win64 | Abi::SysV => x86_mode(image, profile, modal_site),
            Abi::Arm64 => arm_mode(image, profile, modal_site).map(|offset| (offset, false)),
        }
        .ok_or("profile mode field is missing")?;

        let (_, end) = image.function_bounds(header).ok_or("profile header has no bounds")?;
        let pronouns: Vec<_> = image
            .find(b"profile-pronouns-field")
            .into_iter()
            .flat_map(|address| image.lea_refs(address))
            .filter(|site| (header..end).contains(site))
            .collect();
        let [pronoun_site] = pronouns[..] else {
            return Err("the alternate profile pronoun row is not unique".to_owned());
        };
        // The alternate layout fills its native username row from a list of children.
        let bound = image
            .find(b"profile-name-trailing")
            .into_iter()
            .flat_map(|address| image.lea_refs(address))
            .filter(|site| (pronoun_site..end).contains(site))
            .min()
            .ok_or("the profile trailing-name row does not follow the pronoun row")?;
        let calls: Vec<_> = image
            .branches(header, end, Callees::DIRECT_AND_SLOT_CALLS)
            .into_iter()
            .filter(|&(site, _)| (pronoun_site..bound).contains(&site))
            .filter(|&(site, target)| {
                abi != Abi::Arm64
                    || matches!(arm_code(image, site, site + 4).as_deref(),
                    Some([Ins::Bl(actual)]) if *actual == target)
            })
            .filter_map(|(site, target)| Some((site, target, setter_body(image, target, abi)?)))
            .collect();
        let [(site, target, body)] = calls[..] else {
            return Err(format!("found {} alternate username row insertion points", calls.len()));
        };
        forwards(image, body, 2).or_else(|error| match error {
            Refusal::Fewer { .. } => Ok(()),
            _ => Err(error.describe("alternate username row")),
        })?;
        Ok(FullRow {
            site,
            target,
            mode_offset,
            card_last,
        })
    }

    fn locate(image: &Image) -> Result<Sites, String> {
        let abi = abi(image).map_err(|error| error.describe("profile renderer ABI"))?;
        let info = references(image, b"profile-user-info", 0);
        let trailing = references(image, b"profile-name-trailing", 0);
        let headers: Vec<_> = info.intersection(&trailing).copied().collect();
        let [header] = headers[..] else {
            return Err(format!("found {} profile name renderers", headers.len()));
        };
        let modal = references(image, b"profile_upsell.profile_modal", 0);
        let profiles: Vec<_> = image
            .callers(header)
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .filter(|&caller| {
                image
                    .branches_of(caller, Callees::DIRECT_AND_SLOT_CALLS)
                    .iter()
                    .any(|&(_, target)| modal.contains(&target))
            })
            .collect();
        let [profile] = profiles[..] else {
            return Err(format!("found {} shared profile renderers", profiles.len()));
        };
        // The format string starts with Leyline's interpolation and the suffix length.
        let usernames = references(image, b"-username-row", 2);
        let rows: Vec<_> = usernames
            .into_iter()
            .filter(|&row| called_within(image, row, header, 3))
            .collect();
        let [username_row] = rows[..] else {
            return Err(format!("found {} username row constructors", rows.len()));
        };
        let header_call = if abi == Abi::Arm64 {
            let calls: Vec<_> = image
                .branches_of(profile, Callees::DIRECT)
                .into_iter()
                .filter(|&(site, target)| {
                    target == header && matches!(arm_code(image, site, site + 4).as_deref(), Some([Ins::Bl(_)]))
                })
                .collect();
            let [(site, target)] = calls[..] else {
                return Err("the ARM64 profile header call is not unique".to_owned());
            };
            // The caller supplies the card in x0, three context arguments, and the Div return slot in x8.
            let expected = [8, 1, 0, 2, 3];
            let values = arm_code(image, site - expected.len() * 4, site).ok_or("missing ARM64 header arguments")?;
            if !values.iter().zip(expected).all(|(ins, reg)| match ins {
                Ins::Add {
                    rd,
                    rn: 31,
                    flags: false,
                    ..
                }
                | Ins::MovReg { rd, .. } => *rd == reg,
                Ins::Load {
                    rt: 2,
                    rn: 31,
                    size: 8,
                    mode: Addressing::Offset,
                    simd: false,
                    ..
                } => reg == 2,
                _ => false,
            }) {
                return Err("the ARM64 profile header arguments changed".to_owned());
            }
            Some((site, target))
        } else {
            None
        };
        let outer = header_call.is_none().then_some((profile, 6, "profile renderer"));
        for (target, count, label) in outer.into_iter().chain([(username_row, 5, "username row")]) {
            match forwards(image, target, count) {
                Ok(()) | Err(Refusal::Fewer { .. }) => {}
                Err(refusal) => return Err(refusal.describe(label)),
            }
        }
        let user_offset = locate_profile_bodies(image)?.card_user;
        let full = full_row(image, profile, header, &modal, abi)?;
        Ok(Sites {
            profile,
            header_call,
            username_row,
            user_offset,
            full,
        })
    }

    #[cfg(windows)]
    static CARD_RENDER: [AtomicUsize; 2] = [const { AtomicUsize::new(0) }; 2];
    #[cfg(windows)]
    static CARD_USER: AtomicUsize = AtomicUsize::new(0);

    // The expanded card renders independently of the sidebar. Its name element
    // formats the user ID from the first argument into profile-card-name-{}.
    #[cfg(windows)]
    fn expanded_card(image: &Image, row: usize) -> Option<([usize; 2], usize)> {
        let mut sites = image
            .find(b"profile-card-name-")
            .into_iter()
            .flat_map(|name| image.lea_refs(name - 1))
            .filter_map(|site| {
                let start = image.function_start(site)?;
                if !called_within(image, row, start, 3)
                    || !matches!(forwards(image, start, 4), Ok(()) | Err(Refusal::Fewer { .. }))
                {
                    return None;
                }
                let bytes = image.read(start, site.checked_sub(start)?)?;
                let mut card = Register::None;
                let mut field = None;
                for ins in Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE) {
                    if ins.mnemonic() == Mnemonic::Mov && ins.op1_register() == Register::RCX && card == Register::None
                    {
                        card = ins.op0_register();
                    }
                    if ins.mnemonic() == Mnemonic::Lea
                        && card != Register::None
                        && ins.memory_base() == card
                        && ins.memory_index() == Register::None
                    {
                        field = Some(ins.memory_displacement64() as usize);
                    }
                }
                Some((start, field.filter(|offset| (8..4096).contains(offset))?))
            });
        let (first, offset) = sites.next()?;
        let (second, other) = sites.next()?;
        (first != second && offset == other && sites.next().is_none()).then_some(([first, second], offset))
    }

    #[cfg(windows)]
    extern "C-unwind" fn expanded<const I: usize>(card: *const u8, b: usize, c: usize, d: usize) -> usize {
        type Render = extern "C-unwind" fn(*const u8, usize, usize, usize) -> usize;
        // SAFETY: expanded_card verifies the card argument, ID field and forwarding count.
        let original: Render = unsafe { std::mem::transmute(CARD_RENDER[I].load(Ordering::Acquire)) };
        let user = unsafe {
            card.add(CARD_USER.load(Ordering::Relaxed))
                .cast::<u64>()
                .read_unaligned()
        };
        with_user(user, false, || original(card, b, c, d))
    }

    fn with_profile<T>(card: *const u8, render: impl FnOnce() -> T) -> T {
        if card.is_null() {
            return render();
        }
        // SAFETY: the render call supplies a live card with the user and mode fields verified by the locator.
        let (user, full) = unsafe {
            (
                card.add(USER_OFFSET.load(Ordering::Relaxed))
                    .cast::<u64>()
                    .read_unaligned(),
                card.add(MODE_OFFSET.load(Ordering::Relaxed)).read() == 1,
            )
        };
        with_user(user, full, render)
    }

    fn with_user<T>(user: u64, full: bool, render: impl FnOnce() -> T) -> T {
        struct Restore((u64, bool));
        impl Drop for Restore {
            fn drop(&mut self) {
                PROFILE.set(self.0);
            }
        }
        let _restore = Restore(PROFILE.replace((user, full)));
        render()
    }

    #[cfg(target_arch = "x86_64")]
    extern "C-unwind" fn profile(out: *mut u8, a: usize, b: usize, c: usize, cx: usize, last: usize) -> *mut u8 {
        type Profile = extern "C-unwind" fn(*mut u8, usize, usize, usize, usize, usize) -> *mut u8;
        // SAFETY: the verified renderer's trampoline is initialized before the hook is installed.
        let original: Profile = unsafe { std::mem::transmute(PROFILE_RENDER.load(Ordering::Acquire)) };
        let profile_card = if CARD_LAST.load(Ordering::Relaxed) { last } else { a } as *const u8;
        with_profile(profile_card, || original(out, a, b, c, cx, last))
    }

    #[cfg(target_arch = "aarch64")]
    core::arch::global_asm!(
        ".globl _eq_nickname_profile_entry",
        ".p2align 2",
        "_eq_nickname_profile_entry:",
        "mov x4, x3",
        "mov x3, x2",
        "mov x2, x1",
        "mov x1, x0",
        "mov x0, x8",
        "b _eq_nickname_profile_header",
    );

    #[cfg(target_arch = "aarch64")]
    unsafe extern "C-unwind" {
        fn eq_nickname_profile_entry();
    }

    #[cfg(target_arch = "aarch64")]
    #[unsafe(no_mangle)]
    extern "C-unwind" fn eq_nickname_profile_header(out: *mut u8, card: *const u8, a: usize, b: usize, c: usize) {
        with_profile(card, || {
            // SAFETY: the replaced call passes the verified header arguments and return storage.
            unsafe {
                arm64::call_sret(
                    PROFILE_RENDER.load(Ordering::Acquire),
                    out,
                    [card as usize, a, b, c, 0, 0, 0, 0],
                )
            };
        });
    }

    extern "C-unwind" fn username_row(id: *const u8, len: usize, tight: u8, size: f32, hidden: u8) -> usize {
        type Username = extern "C-unwind" fn(*const u8, usize, u8, f32, u8) -> usize;
        // SAFETY: the verified native constructor's trampoline is initialized before the hook is installed.
        let original: Username = unsafe { std::mem::transmute(USERNAME_ROW.load(Ordering::Acquire)) };
        let row = original(id, len, tight, size, hidden);
        let (user, full) = PROFILE.get();
        if full && FULL_ROW.load(Ordering::Relaxed) != 0 {
            return row;
        }
        append_icons(row, user)
    }

    extern "C-unwind" fn full_username_row(row: usize, children: *mut u8) -> usize {
        type SetChildren = extern "C-unwind" fn(usize, *mut u8) -> usize;
        // SAFETY: the redirected call was verified against the original child-list setter.
        let original: SetChildren = unsafe { std::mem::transmute(FULL_ROW.load(Ordering::Acquire)) };
        let (user, full) = PROFILE.get();
        // The host appends the username group to this row. Insert the icons first,
        // in the same order as the shared profile component in legacy Equicord.
        let row = if full { append_icons(row, user) } else { row };
        original(row, children)
    }

    fn append_icons(row: usize, user: u64) -> usize {
        if row == 0 || !gpui::is_ready() || !is_snowflake(user) {
            return row;
        }
        let icons = std::panic::catch_unwind(|| super::resolve(user)).unwrap_or_default();

        if icons.is_empty() {
            return row;
        }
        append_nickname_icons(row, icons)
    }

    pub fn install(image: &Image) -> String {
        let sites = match locate(image) {
            Ok(sites) => sites,
            Err(error) => return format!("nickname_icons: {error}"),
        };
        #[cfg(windows)]
        let expanded_site = expanded_card(image, sites.username_row);
        USER_OFFSET.store(sites.user_offset, Ordering::Relaxed);
        CARD_LAST.store(sites.full.card_last, Ordering::Relaxed);
        MODE_OFFSET.store(sites.full.mode_offset, Ordering::Relaxed);
        let row_hook = (sites.username_row, username_row as *const () as usize, &USERNAME_ROW);
        #[cfg(target_arch = "x86_64")]
        let hooks = {
            if sites.header_call.is_some() {
                return "nickname_icons: unexpected ARM64 profile adapter".to_owned();
            }
            // SAFETY: the profile and row targets and their forwarding counts were checked by the locator.
            unsafe {
                Hook::install_all(&[
                    (sites.profile, profile as *const () as usize, &PROFILE_RENDER),
                    row_hook,
                ])
            }
        };
        #[cfg(target_arch = "aarch64")]
        let hooks = {
            let Some((site, target)) = sites.header_call else {
                return "nickname_icons: missing ARM64 profile header call".to_owned();
            };
            // SAFETY: the forwarding count and native username constructor were verified by the locator.
            let row = unsafe { Hook::install(row_hook.0, row_hook.1, row_hook.2) };
            match row {
                Ok(row) => match replace_direct_call(
                    image,
                    site,
                    target,
                    eq_nickname_profile_entry as *const () as usize,
                    || {
                        PROFILE_RENDER.store(target, Ordering::Release);
                        Ok(())
                    },
                ) {
                    Ok(()) => {
                        std::mem::forget(row);
                        Ok(())
                    }
                    Err(error) => {
                        // SAFETY: the username hook was just installed and the header redirect failed.
                        let _ = unsafe { row.remove() };
                        Err((site, error))
                    }
                },
                Err(error) => Err((sites.username_row, error)),
            }
        };
        match hooks {
            Ok(()) => {
                #[cfg(windows)]
                if let Some(([first, second], offset)) = expanded_site {
                    CARD_USER.store(offset, Ordering::Relaxed);
                    // SAFETY: expanded_card checked the renderer signature before installation.
                    if unsafe {
                        Hook::install_all(&[
                            (first, expanded::<0> as *const () as usize, &CARD_RENDER[0]),
                            (second, expanded::<1> as *const () as usize, &CARD_RENDER[1]),
                        ])
                    }
                    .is_err()
                    {
                        crate::log("nickname_icons: expanded card hook unavailable");
                    }
                }
                match replace_direct_call(
                    image,
                    sites.full.site,
                    sites.full.target,
                    full_username_row as *const () as usize,
                    || {
                        FULL_ROW.store(sites.full.target, Ordering::Release);
                        Ok(())
                    },
                ) {
                    Ok(()) => format!(
                        "nickname_icons: hooked inline username row at {:#x} and full profile at {:#x}",
                        sites.username_row - image.base,
                        sites.full.site - image.base
                    ),
                    Err(error) => {
                        FULL_ROW.store(0, Ordering::Relaxed);
                        format!(
                            "nickname_icons: hooked inline username row at {:#x}; full profile: {error}",
                            sites.username_row - image.base
                        )
                    }
                }
            }
            Err((target, error)) => format!("nickname_icons: hook at {target:#x} failed: {error}"),
        }
    }

    #[cfg(test)]
    #[test]
    fn locates_the_profile_nickname_row() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let sites = locate(&image).unwrap_or_else(|error| panic!("{variable}: {error}"));
            assert_ne!(sites.profile, sites.username_row);
            if let Some((site, target)) = sites.header_call {
                assert!(image.call_refs(target).contains(&site));
            }
            let header = image.function_start(sites.full.site).expect("full profile header");
            assert!(
                image
                    .branches_of(header, Callees::DIRECT_AND_SLOT_CALLS)
                    .contains(&(sites.full.site, sites.full.target)),
                "verified full profile username call"
            );
        }
    }
}

#[cfg(test)]
pub(crate) fn test_age_profile(user: u64, age: Duration) {
    let mut registry = REGISTRY.lock().unwrap_or_else(|error| error.into_inner());
    registry.profiles.get_mut(&user).unwrap().requested_at -= age;
}

#[cfg(test)]
pub(crate) fn test_icons(user: u64) -> Vec<(String, String, Value)> {
    resolve(user)
        .into_iter()
        .map(|icon| (icon.owner, icon.id, icon.node))
        .collect()
}
