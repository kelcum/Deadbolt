use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::patches::locate::functions_referencing;
use crate::utils::arguments;
use crate::utils::hook::Hook;
use crate::utils::image::{Image, Survivors, choose};

const MIN_GATEWAY_TASK: usize = 0x1000;
const MAX_SPAWNED: usize = 1024;
const VISIBILITY_ARGUMENTS: usize = 6;

static VISIBILITY: AtomicUsize = AtomicUsize::new(0);
static ACCOUNTS: Mutex<Option<Accounts>> = Mutex::new(None);

struct Spawned {
    client: usize,
    data: usize,
    size: usize,
}

struct Gateway {
    data: usize,
    size: usize,
    words: HashSet<usize>,
}

#[derive(Default)]
struct Accounts {
    spawned: VecDeque<Spawned>,
    sessions: HashMap<usize, usize>,
    gateways: HashMap<usize, Gateway>,
    background: HashSet<usize>,
    ready: HashMap<usize, Arc<str>>,
    current: usize,
}

struct Switch {
    from: usize,
    to: usize,
    ready: Option<Arc<str>>,
}

impl Accounts {
    fn spawned(&mut self, client: usize, data: usize, size: usize) {
        if self.spawned.len() == MAX_SPAWNED {
            self.spawned.pop_front();
        }
        self.spawned.push_back(Spawned { client, data, size });
    }

    fn owner(&self, session: usize) -> Option<&Spawned> {
        self.spawned
            .iter()
            .rev()
            .find(|task| (task.data..task.data + task.size).contains(&session))
    }

    fn background_at(&self, address: usize) -> bool {
        self.gateways.iter().any(|(client, task)| {
            self.background.contains(client)
                && ((task.data..task.data + task.size).contains(&address) || task.words.contains(&address))
        })
    }

    fn told(&mut self, client: usize, visible: bool, why: &str) -> Option<Switch> {
        if !visible {
            if why == "to the background" {
                self.background.insert(client);
            }
            return None;
        }
        if why == "overlay" || !self.background.remove(&client) {
            return None;
        }
        let from = std::mem::replace(&mut self.current, client);
        if from != 0 && from != client {
            self.background.insert(from);
        }
        Some(Switch {
            from,
            to: client,
            ready: self.ready.get(&client).cloned(),
        })
    }
}

fn accounts() -> MutexGuard<'static, Option<Accounts>> {
    ACCOUNTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn spawned(client: usize, data: usize, size: usize) {
    if size >= MIN_GATEWAY_TASK {
        accounts().get_or_insert_default().spawned(client, data, size);
    }
}

pub(super) fn in_background(client: usize) -> bool {
    accounts()
        .as_ref()
        .is_some_and(|accounts| accounts.background.contains(&client))
}

pub(crate) fn background_at(address: *const u8) -> bool {
    accounts()
        .as_ref()
        .is_some_and(|accounts| accounts.background_at(address as usize))
}

/// The background account that owns `session`, and `None` for the one on screen.
///
/// # Safety
/// `session` is the live gateway session of the task that calls this.
pub(crate) unsafe fn background_session(session: *const u8, ready: bool) -> Option<usize> {
    let mut guard = accounts();
    let accounts = guard.get_or_insert_default();
    let session = session as usize;
    if ready || !accounts.sessions.contains_key(&session) {
        let task = accounts.owner(session).map(|task| (task.client, task.data, task.size));
        accounts.sessions.insert(session, task.map_or(0, |(client, ..)| client));
        if let Some((client, data, size)) = task {
            // SAFETY: the calling task's own boxed future holds the session, so all of it is live here.
            let words = unsafe { std::slice::from_raw_parts(data as *const usize, size / size_of::<usize>()) };
            let words = words.iter().copied().filter(|word| *word > u16::MAX.into()).collect();
            accounts.gateways.insert(client, Gateway { data, size, words });
        }
    }
    let client = accounts.sessions[&session];
    if accounts.background.contains(&client) {
        return Some(client);
    }
    accounts.current = client;
    None
}

pub(super) fn keep_ready(client: Option<usize>, data: &str) {
    if let Some(accounts) = accounts().as_mut() {
        accounts.ready.insert(client.unwrap_or(accounts.current), data.into());
    }
}

fn told(client: usize, visible: bool, why: &str) {
    let Some(switch) = accounts().get_or_insert_default().told(client, visible, why) else {
        return;
    };
    super::rest::follow(client);
    crate::patches::gateway::forget_channel();
    super::state::switch_account(switch.from, switch.to);
    crate::log("accounts: plugins follow the account that is now on screen");
    if let Some(ready) = switch.ready {
        let _ = std::thread::Builder::new()
            .name("equicord-account".to_owned())
            .spawn(move || {
                if let Ok(data) = serde_json::from_str(&ready) {
                    crate::plugin_api::frecency::ingest("READY", &data);
                }
                super::gateway::emit("READY", &ready);
            });
    }
}

extern "C-unwind" fn visibility_detour(
    client: *const usize,
    account: usize,
    third: usize,
    visible: bool,
    why: *const u8,
    len: usize,
) -> usize {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Phoenix passes its client handle and a static string.
        let (client, why) = unsafe { (*client, std::slice::from_raw_parts(why, len)) };
        told(client, visible, std::str::from_utf8(why).unwrap_or_default());
    }));
    // SAFETY: set before the entry is patched, with the same arguments.
    let original: extern "C-unwind" fn(*const usize, usize, usize, bool, *const u8, usize) -> usize =
        unsafe { std::mem::transmute(VISIBILITY.load(Ordering::Acquire)) };
    original(client, account, third, visible, why, len)
}

fn locate(image: &Image) -> Result<usize, String> {
    let told = choose(
        functions_referencing(image, b"app: client told app visibility"),
        Survivors::One,
        Ok,
    )
    .named("account visibility")?;
    arguments::forwards(image, told, VISIBILITY_ARGUMENTS).map_err(|err| err.describe("account visibility"))?;
    Ok(told)
}

pub fn install(image: &Image) -> String {
    // SAFETY: the detour takes the arguments `locate` checked and forwards them unchanged.
    match locate(image)
        .and_then(|told| unsafe { Hook::install(told, visibility_detour as *const () as usize, &VISIBILITY) })
    {
        Ok(_) => "accounts: plugins follow the account on screen".to_owned(),
        Err(err) => format!("accounts: plugins see every signed in account, {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;
    use crate::utils::pins::Pins;

    #[test]
    fn locates_the_account_visibility() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let told = locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            Pins::open(&image, "accounts").address("visibility", told);
        }
    }

    #[test]
    fn a_switch_moves_the_old_account_to_the_background() {
        let mut accounts = Accounts::default();
        accounts.spawned(1, 0x10000, 0x2000);
        accounts.spawned(2, 0x20000, 0x2000);
        accounts.current = 1;
        assert_eq!(accounts.owner(0x20100).map(|task| task.client), Some(2));
        assert!(accounts.owner(0x30000).is_none());
        assert!(accounts.told(1, true, "signed in").is_none());
        assert!(accounts.told(2, false, "to the background").is_none());
        assert!(accounts.told(1, false, "app state").is_none());
        assert!(!accounts.background.contains(&1));
        assert!(accounts.told(2, true, "overlay").is_none());
        let switch = accounts.told(2, true, "switched accounts in place").unwrap();
        assert_eq!((switch.from, switch.to), (1, 2));
        assert_eq!(accounts.background, HashSet::from([1]));
    }

    #[test]
    fn only_a_background_gateway_owns_its_queue_and_channel() {
        let mut accounts = Accounts::default();
        for client in [1, 2] {
            let gateway = Gateway {
                data: client * 0x10000,
                size: 0x2000,
                words: HashSet::from([client * 0x1_000_000]),
            };
            accounts.gateways.insert(client, gateway);
        }
        accounts.background.insert(2);
        for (address, background) in [
            (0x10010, false),
            (0x20010, true),
            (0x1_000_000, false),
            (0x2_000_000, true),
        ] {
            assert_eq!(accounts.background_at(address), background);
        }
    }
}
