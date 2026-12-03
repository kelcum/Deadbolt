// Reads users from Phoenix's state store, the way its avatar URL builder does:
// read-lock the store through the client handle, look the id up in the users map,
// fall back to the signed in user, release the lock. See docs/re/avatars.md.

use std::sync::OnceLock;

use iced_x86::{Code, Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};
use serde_json::{json, Value};

use crate::utils::image::Image;

struct Store {
    read: usize,
    release: usize,
    lookup: usize,
    users: usize,
    current: usize,
}

static STORE: OnceLock<Option<Store>> = OnceLock::new();

#[repr(C)]
struct Location {
    file: *const u8,
    len: usize,
    line: u32,
    col: u32,
}

// SAFETY: points at a static string.
unsafe impl Sync for Location {}

static LOCATION: Location = Location {
    file: "equicord".as_ptr(),
    len: 8,
    line: 1,
    col: 1,
};

// User record fields, from the avatar URL builder and the display name helper.
const ID: usize = 0x40;
const USERNAME: usize = 0x30;
const GLOBAL_NAME: usize = 0x48;
const AVATAR: usize = 0x58;

// The store read is the first call after the instruction that loads the
// location, the lookup is the call after it. Both are positions in `addresses`.
fn store_calls(addresses: &[usize], site: usize) -> Option<(usize, usize)> {
    let read = addresses.partition_point(|&call| call < site);
    (read + 1 < addresses.len()).then_some((read, read + 1))
}

fn locate(image: &Image) -> Result<Store, String> {
    let sites: Vec<usize> = image
        .location(b"media.rs", 2512, 24)
        .into_iter()
        .flat_map(|location| image.lea_refs(location))
        .collect();
    let [site] = sites[..] else {
        return Err(format!("avatar url builder found {} times", sites.len()));
    };
    let (start, end) = image.function_bounds(site).ok_or("avatar url builder missing")?;
    let code: Vec<Instruction> = Decoder::with_ip(
        64,
        image
            .read(start, end - start)
            .ok_or("avatar url builder outside image")?,
        start as u64,
        DecoderOptions::NONE,
    )
    .into_iter()
    .collect();
    let calls: Vec<usize> = code
        .iter()
        .enumerate()
        .filter(|(_, ins)| ins.mnemonic() == Mnemonic::Call && ins.op0_kind() == OpKind::NearBranch64)
        .map(|(at, _)| at)
        .collect();
    let addresses: Vec<usize> = calls.iter().map(|&at| code[at].ip() as usize).collect();
    let (first, second) = store_calls(&addresses, site).ok_or("store calls missing")?;
    let (read, lookup) = (calls[first], calls[second]);
    // The read guard is a stack slot: `lea reg, [rbp+d]` then `mov rcx, reg`, and the
    // release is the later call taking `lea rcx, [rbp+d]`.
    let guard = code[..read]
        .iter()
        .rev()
        .find(|ins| ins.mnemonic() == Mnemonic::Lea && ins.memory_base() == Register::RBP)
        .map(|ins| ins.memory_displacement64())
        .ok_or("store guard missing")?;
    let release = calls
        .iter()
        .find(|&&at| {
            at > lookup
                && code[at - 1].mnemonic() == Mnemonic::Lea
                && code[at - 1].op0_register() == Register::RCX
                && code[at - 1].memory_base() == Register::RBP
                && code[at - 1].memory_displacement64() == guard
        })
        .ok_or("store release missing")?;
    let users = code[..lookup]
        .iter()
        .rev()
        .find(|ins| ins.mnemonic() == Mnemonic::Lea && ins.op0_register() == Register::RCX)
        .map(|ins| ins.memory_displacement64() as usize)
        .ok_or("users map missing")?;
    let current = code[lookup..]
        .iter()
        .find(|ins| ins.code() == Code::Cmp_rm32_imm8 && ins.op0_kind() == OpKind::Memory && ins.immediate8() == 2)
        .map(|ins| ins.memory_displacement64() as usize)
        .ok_or("signed in user missing")?;
    Ok(Store {
        read: code[read].near_branch_target() as usize,
        release: code[*release].near_branch_target() as usize,
        lookup: code[lookup].near_branch_target() as usize,
        users,
        current,
    })
}

unsafe fn text(field: *const u8) -> Option<String> {
    let inner = field.cast::<usize>().read_unaligned();
    let len = field.add(8).cast::<usize>().read_unaligned();
    (inner != 0)
        .then(|| String::from_utf8_lossy(std::slice::from_raw_parts((inner + 0x10) as *const u8, len)).into_owned())
}

// None before Phoenix has a client, or when the user is not cached.
pub fn get(id: u64) -> Option<Value> {
    let store = STORE
        .get_or_init(|| {
            let store = Image::host()
                .ok_or("host image not found".to_owned())
                .and_then(|image| locate(&image));
            if let Err(err) = &store {
                crate::log(&format!("users: store unavailable: {err}"));
            }
            store.ok()
        })
        .as_ref()?;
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
        let mut record = lookup(base + store.users, &id);
        if record == 0 && ((base + store.current) as *const u32).read_unaligned() != 2 {
            record = base + store.current;
        }
        let user = (record != 0 && ((record + ID) as *const u64).read_unaligned() == id).then(|| {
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
        let Some((_memory, image)) = crate::utils::image::testing::load("EQUICORD_TEST_PE") else {
            return;
        };
        let store = super::locate(&image).unwrap();
        let rva = |address: usize| address - image.base;
        assert_eq!(
            (
                rva(store.read),
                rva(store.lookup),
                rva(store.release),
                store.users,
                store.current
            ),
            (0x6e09090, 0x7ac7000, 0x4023, 0x3cc0, 0x8e98)
        );
    }
}
