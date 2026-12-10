// Reads users from Phoenix's state store, the way its avatar URL builder does:
// read-lock the store through the client handle, look the id up in the users map,
// fall back to the signed in user, release the lock. See docs/re/avatars.md.

#[cfg(windows)]
use std::sync::OnceLock;

#[cfg(windows)]
use discord_types::shared::ids::UserId;
use iced_x86::{Code, Instruction, Mnemonic, OpKind, Register};
#[cfg(windows)]
use serde_json::{json, Value};

#[cfg(windows)]
use crate::api::{Location, LOCATION};
use crate::components::gpui::{abi, call_target};
use crate::utils::image::{choose, Image, Survivors};

#[cfg_attr(not(windows), allow(dead_code))]
#[derive(PartialEq)]
struct Store {
    read: usize,
    release: usize,
    lookup: usize,
    users: usize,
    current: usize,
}

#[cfg(windows)]
static STORE: OnceLock<Option<Store>> = OnceLock::new();

// User record fields, from the avatar URL builder and the display name helper.
#[cfg(windows)]
const ID: usize = 0x40;
#[cfg(windows)]
const USERNAME: usize = 0x30;
#[cfg(windows)]
const GLOBAL_NAME: usize = 0x48;
#[cfg(windows)]
const AVATAR: usize = 0x58;

// The store read is the first call after the instruction that loads the
// location, the lookup is the call after it. Both are positions in `addresses`.
fn store_calls(addresses: &[usize], site: usize) -> Option<(usize, usize)> {
    let read = addresses.partition_point(|&call| call < site);
    (read + 1 < addresses.len()).then_some((read, read + 1))
}

fn media_sites(image: &Image) -> Vec<usize> {
    image.column_refs(b"discord-desktop-shared/src/media.rs", 24)
}

fn locate(image: &Image) -> Result<(usize, Store), String> {
    choose(media_sites(image), Survivors::Agree, |site| {
        let builder = image.function_start(site).ok_or("avatar url builder missing")?;
        Ok((builder, store_at(image, site)?))
    })
    .named("avatar url builder")
}

pub fn avatar_url_builder(image: &Image) -> Result<usize, String> {
    locate(image).map(|(builder, _)| builder)
}

const MAX_FIELD: usize = 0x10000;

fn store_at(image: &Image, site: usize) -> Result<Store, String> {
    let (args, _) = abi(image);
    let (start, end) = image.function_bounds(site).ok_or("avatar url builder missing")?;
    let code = image
        .instructions(start, end - start)
        .ok_or("avatar url builder outside image")?;
    if !code
        .iter()
        .any(|ins| ins.ip() as usize == site && ins.op0_register() == args[2])
    {
        return Err("location is not passed to the store read".to_owned());
    }
    let calls: Vec<(usize, usize)> = code
        .iter()
        .enumerate()
        .filter_map(|(at, ins)| Some((at, call_target(image, ins)?)))
        .collect();
    let addresses: Vec<usize> = calls.iter().map(|&(at, _)| code[at].ip() as usize).collect();
    let (first, second) = store_calls(&addresses, site).ok_or("store calls missing")?;
    let ((read, read_target), (lookup, lookup_target)) = (calls[first], calls[second]);
    // ASM: `lea reg, [frame+d]`, `mov arg0, reg`, read, then `mov store, [reg]`, and the release takes `lea arg0, [frame+d]`. The frame is rbp on Windows and rsp on Linux.
    let (slot, frame, guard) = code[..read]
        .iter()
        .rev()
        .find(|ins| ins.mnemonic() == Mnemonic::Lea && matches!(ins.memory_base(), Register::RBP | Register::RSP))
        .map(|ins| (ins.op0_register(), ins.memory_base(), ins.memory_displacement64()))
        .ok_or("store guard missing")?;
    let (_, release) = calls
        .iter()
        .find(|&&(at, _)| {
            at > lookup
                && code[at - 1].mnemonic() == Mnemonic::Lea
                && code[at - 1].op0_register() == args[0]
                && code[at - 1].memory_base() == frame
                && code[at - 1].memory_displacement64() == guard
        })
        .copied()
        .ok_or("store release missing")?;
    let store = code[read + 1..lookup]
        .iter()
        .find(|ins| {
            ins.code() == Code::Mov_r64_rm64
                && ins.op1_kind() == OpKind::Memory
                && ins.memory_index() == Register::None
                && (ins.memory_base() == slot && ins.memory_displacement64() == 0
                    || ins.memory_base() == frame && ins.memory_displacement64() == guard)
        })
        .map(|ins| ins.op0_register());
    let field = |ins: &Instruction| (ins.memory_displacement64() as usize) < MAX_FIELD;
    let users = code[..lookup]
        .iter()
        .rev()
        .find(|ins| ins.mnemonic() == Mnemonic::Lea && ins.op0_register() == args[0])
        .filter(|ins| Some(ins.memory_base()) == store && ins.memory_index() == Register::None && field(ins))
        .map(|ins| ins.memory_displacement64() as usize)
        .ok_or("users map missing")?;
    let current = code[lookup..]
        .iter()
        .find(|ins| {
            ins.code() == Code::Cmp_rm32_imm8
                && ins.op0_kind() == OpKind::Memory
                && ins.immediate8() == 2
                && Some(ins.memory_base()) == store
                && ins.memory_index() == Register::None
                && field(ins)
        })
        .map(|ins| ins.memory_displacement64() as usize)
        .ok_or("signed in user missing")?;
    Ok(Store {
        read: read_target,
        release,
        lookup: lookup_target,
        users,
        current,
    })
}

#[cfg(windows)]
unsafe fn text(field: *const u8) -> Option<String> {
    let inner = field.cast::<usize>().read_unaligned();
    let len = field.add(8).cast::<usize>().read_unaligned();
    (inner != 0)
        .then(|| String::from_utf8_lossy(std::slice::from_raw_parts((inner + 0x10) as *const u8, len)).into_owned())
}

// Locates the store off the UI thread, so the first lookup from a render is cheap.
#[cfg(windows)]
pub fn prepare(host: &Image) {
    store(Some(host));
}

#[cfg(windows)]
fn store(host: Option<&Image>) -> Option<&'static Store> {
    STORE
        .get_or_init(|| {
            let owned;
            let image = match host {
                Some(image) => Some(image),
                None => {
                    owned = Image::host();
                    owned.as_ref()
                }
            };
            let store = image
                .ok_or("host image not found".to_owned())
                .and_then(|image| locate(image).map(|(_, store)| store));
            if let Err(err) = &store {
                crate::log(&format!("users: store unavailable: {err}"));
            }
            store.ok()
        })
        .as_ref()
}

// None before Phoenix has a client, or when the user is not cached.
#[cfg(windows)]
pub fn get(id: UserId) -> Option<Value> {
    let store = store(None)?;
    let client = crate::api::rest::core();
    if client == 0 {
        return None;
    }
    // SAFETY: the same calls the avatar URL builder makes. The guard holds the read
    // lock until release, and the record is only read while it is held.
    unsafe {
        let mut guard = [0usize; 4];
        let read: extern "C" fn(*mut usize, *const usize, *const Location) = std::mem::transmute(store.read);
        read(guard.as_mut_ptr(), &client, &LOCATION);
        let base = guard[0];
        let lookup: extern "C" fn(usize, *const u64) -> usize = std::mem::transmute(store.lookup);
        let raw = id.get();
        let mut record = lookup(base + store.users, &raw);
        if record == 0 && ((base + store.current) as *const u32).read_unaligned() != 2 {
            record = base + store.current;
        }
        let user = (record != 0 && ((record + ID) as *const u64).read_unaligned() == raw).then(|| {
            let field = |at: usize| text((record + at) as *const u8);
            json!({
                "id": id.to_string(),
                "username": field(USERNAME),
                "globalName": field(GLOBAL_NAME),
                "avatar": field(AVATAR),
            })
        });
        let release: extern "C" fn(*mut usize) = std::mem::transmute(store.release);
        release(guard.as_mut_ptr());
        user
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use crate::utils::pins::{Offset, Pins};

    #[test]
    fn the_store_calls_are_the_two_after_the_location_is_loaded() {
        let calls = [0x1010, 0x1040, 0x1080, 0x10c0];
        assert_eq!(super::store_calls(&calls, 0x1000), Some((0, 1)));
        assert_eq!(super::store_calls(&calls, 0x1020), Some((1, 2)));
        assert_eq!(super::store_calls(&calls, 0x1041), Some((2, 3)));
        assert_eq!(super::store_calls(&calls, 0x1090), None);
        assert_eq!(super::store_calls(&calls, 0x2000), None);
    }

    #[test]
    fn locates_the_store_calls_of_the_avatar_url_builder() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let (builder, store) = super::locate(&image).unwrap();
            assert_ne!(store.users, store.current, "{variable}");
            let mut pins = Pins::open(&image, "users.avatar_url");
            pins.address("builder", builder);
            pins.address("store.read", store.read);
            pins.address("store.lookup", store.lookup);
            pins.address("store.release", store.release);
            pins.pin("store.users_offset", Offset(store.users));
            pins.pin("store.current_offset", Offset(store.current));
        }
    }

    #[test]
    fn every_media_site_gives_the_store_or_a_named_refusal() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let mut sites = super::media_sites(&image);
            sites.sort_unstable();
            let (mut agree, mut refused) = (Vec::new(), BTreeMap::<String, Vec<usize>>::new());
            for site in sites {
                match super::store_at(&image, site) {
                    Ok(_) => agree.push(site),
                    Err(reason) => refused.entry(reason.replace(' ', "_")).or_default().push(site),
                }
            }
            assert!(
                refused.contains_key("users_map_missing"),
                "{variable}: no media site is refused for a missing users map."
            );
            let mut pins = Pins::open(&image, "users.media_sites");
            pins.addresses("store", agree);
            for (reason, sites) in refused {
                pins.addresses(&format!("refused.{reason}"), sites);
            }
        }
    }
}
