use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::api::rest::{self, Response};
use crate::api::settings_model::{self, Literal, TOGGLES};
use crate::components::gpui::{Div, Gpui, SharedString};
use crate::{home, log, plugins};

const AUTHENTICATED: &str = "cloud.authenticated";
const SYNC: &str = "cloud.settingsSync";
const URL: &str = "cloud.url";
const DEFAULT_URL: &str = "https://cloud.equicord.org/";
const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

// Mana button variants.
const SECONDARY: u8 = 1;
const DANGER: u8 = 2;

static STATUS: Mutex<Option<&'static str>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);
static ARMED: AtomicBool = AtomicBool::new(false);

fn report(status: String) {
    log(&format!("cloud: {status}"));
    if let Ok(mut slot) = STATUS.lock() {
        // Native text is borrowed for as long as Phoenix keeps the element.
        *slot = Some(Box::leak(status.into_boxed_str()));
    }
    BUSY.store(false, Ordering::Release);
}

fn begin() -> bool {
    ARMED.store(false, Ordering::Relaxed);
    !BUSY.swap(true, Ordering::AcqRel)
}

fn base() -> String {
    let url = settings_model::value(URL);
    url.as_ref()
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_URL)
        .trim_end_matches('/')
        .to_owned()
}

// Secrets per "<backend>:<user id>" and the last server manifest. Kept out of
// settings.json so they never land in an export.
fn state() -> Value {
    std::fs::read(home().join("settings").join("cloud.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_else(|| json!({ "secrets": {}, "manifest": [] }))
}

fn save(update: impl FnOnce(&mut Value)) {
    let mut state = state();
    update(&mut state);
    if let Err(err) = std::fs::write(home().join("settings").join("cloud.json"), state.to_string()) {
        log(&format!("cloud: cloud.json could not be saved: {err}"));
    }
}

fn forget(id: &str) {
    save(|state| {
        if let Some(secrets) = state["secrets"].as_object_mut() {
            secrets.remove(&format!("{}:{id}", base()));
        }
    });
}

fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let word = chunk
            .iter()
            .enumerate()
            .fold(0u32, |word, (i, &b)| word | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(match i <= chunk.len() {
                true => char::from(BASE64[(word >> (18 - 6 * i) & 63) as usize]),
                false => '=',
            });
        }
    }
    out
}

fn escape(text: &str) -> String {
    text.bytes()
        .map(|b| match b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            true => char::from(b).to_string(),
            false => format!("%{b:02X}"),
        })
        .collect()
}

fn keys() -> impl Iterator<Item = (String, Literal)> {
    TOGGLES
        .iter()
        .map(|t| (t.key.to_owned(), Literal::Bool(t.default)))
        .chain(plugins::setting_keys())
}

fn json(response: &Response) -> Value {
    serde_json::from_str(&response.text).unwrap_or_default()
}

// The "settings" entry of a sync response, decoded.
fn downloaded(response: &Value) -> Option<Value> {
    let entry = response["downloads"]
        .as_array()?
        .iter()
        .find(|entry| entry["key"] == "settings")?;
    let digits = entry["value"].as_str()?.trim_end_matches('=');
    let mut bytes = Vec::with_capacity(digits.len() / 4 * 3 + 2);
    let mut word = 0u32;
    for (i, digit) in digits.bytes().enumerate() {
        word = word << 6 | BASE64.iter().position(|&c| c == digit)? as u32;
        if i % 4 == 3 {
            bytes.extend_from_slice(&word.to_be_bytes()[1..]);
        }
    }
    match digits.len() % 4 {
        1 => return None,
        2 => bytes.push((word >> 4) as u8),
        3 => bytes.extend_from_slice(&((word >> 2) as u16).to_be_bytes()),
        _ => {}
    }
    serde_json::from_slice(&bytes).ok()
}

fn failure(response: &Value) -> Option<String> {
    let first = response["errors"].as_array()?.first()?;
    Some(format!(
        "Sync failed for {}: {}.",
        first["key"].as_str().unwrap_or("settings"),
        first["error"].as_str().unwrap_or("unknown error")
    ))
}

fn me(next: impl FnOnce(String) + Send + 'static) {
    rest::send(r#"{"method":"GET","path":"/users/@me"}"#, move |result| match result {
        Ok(response) if response.status == 200 => match json(&response)["id"].as_str() {
            Some(id) => next(id.to_owned()),
            None => report("Discord returned no user.".to_owned()),
        },
        Ok(response) => report(format!("Discord returned status {}.", response.status)),
        Err(err) => report(format!("Could not reach Discord: {err}")),
    });
}

// Calls next with the backend, the user ID and the cloud's Authorization header.
fn authorized(next: impl FnOnce(String, String, String) + Send + 'static) {
    me(move |id| {
        let base = base();
        let Some(secret) = state()["secrets"][format!("{base}:{id}")].as_str().map(str::to_owned) else {
            settings_model::set(AUTHENTICATED, false);
            return report("This account isn't connected. Enable cloud integration again.".to_owned());
        };
        let auth = encode(format!("{secret}:{id}").as_bytes());
        next(base, id, auth);
    });
}

fn call(method: &str, url: String, auth: String, body: Option<Value>, done: impl FnOnce(Value) + Send + 'static) {
    let mut request = json!({ "method": method, "path": url, "headers": { "Authorization": auth } });
    if let Some(body) = body {
        request["body"] = body;
    }
    rest::external(&request, move |result| match result {
        Ok(response) if response.status == 401 => {
            settings_model::set(AUTHENTICATED, false);
            report("Cloud sync was disabled because this account isn't connected.".to_owned());
        }
        Ok(response) if (200..300).contains(&response.status) => done(json(&response)),
        Ok(response) => report(format!("The cloud returned status {}.", response.status)),
        Err(err) => report(format!("Could not reach the cloud: {err}")),
    });
}

fn authorize() {
    me(|id| {
        let base = base();
        if state()["secrets"][format!("{base}:{id}")].is_string() {
            settings_model::set(AUTHENTICATED, true);
            return report("Cloud integration enabled.".to_owned());
        }
        let request = json!({ "method": "GET", "path": format!("{base}/v1/oauth/settings") });
        rest::external(&request, move |result| {
            let config = result
                .ok()
                .filter(|response| response.status == 200)
                .map(|response| json(&response));
            let config = config.unwrap_or_default();
            let (Some(client), Some(redirect)) = (config["clientId"].as_str(), config["redirectUri"].as_str()) else {
                return report("Setup failed, couldn't get the OAuth configuration.".to_owned());
            };
            let path = format!(
                "/oauth2/authorize?client_id={}&response_type=code&redirect_uri={}&scope=identify",
                escape(client),
                escape(redirect)
            );
            let body = json!({ "permissions": "0", "authorize": true, "integration_type": 0 });
            let request = json!({ "method": "POST", "path": path, "body": body });
            rest::send(&request.to_string(), move |result| {
                let location = match result {
                    Ok(response) if response.status == 200 => json(&response)["location"].as_str().map(str::to_owned),
                    Ok(response) => return report(format!("Discord refused the authorization ({}).", response.status)),
                    Err(err) => return report(format!("Setup failed: {err}")),
                };
                let Some(location) = location else {
                    return report("Discord returned no authorization.".to_owned());
                };
                let request = json!({ "method": "GET", "path": location, "headers": { "Accept": "application/json" } });
                rest::external(&request, move |result| {
                    let data = result.map(|response| json(&response)).unwrap_or_default();
                    let Some(secret) = data["secret"].as_str() else {
                        let reason = data["error"].as_str().unwrap_or("no secret returned");
                        return report(format!("Setup failed: {reason}."));
                    };
                    save(|state| state["secrets"][format!("{base}:{id}")] = Value::from(secret));
                    settings_model::set(AUTHENTICATED, true);
                    report("Cloud integration enabled.".to_owned());
                });
            });
        });
    });
}

fn enable(_: &'static str, on: bool) {
    if !on {
        ARMED.store(false, Ordering::Relaxed);
        return settings_model::set(AUTHENTICATED, false);
    }
    if begin() {
        authorize();
    }
}

fn reauthorize() {
    if begin() {
        me(|id| {
            forget(&id);
            settings_model::set(AUTHENTICATED, false);
            authorize();
        });
    }
}

// Writes this device's settings over the cloud's copy, so settings only
// desktop Equicord has stay as they are.
fn push() {
    if !begin() {
        return;
    }
    authorized(|base, _, auth| {
        let body = json!({ "client_manifest": [], "uploads": [] });
        call(
            "POST",
            format!("{base}/v2/sync"),
            auth.clone(),
            Some(body),
            move |response| {
                fn merge(into: &mut Value, from: Value) {
                    match (into, from) {
                        (Value::Object(into), Value::Object(from)) => {
                            for (key, value) in from {
                                merge(into.entry(key).or_insert(Value::Null), value);
                            }
                        }
                        (slot, value) => *slot = value,
                    }
                }
                let mut settings = downloaded(&response).unwrap_or_else(|| json!({}));
                merge(&mut settings, settings_model::export(keys())["settings"].take());
                let body = json!({
                    "client_manifest": response["server_manifest"],
                    "uploads": [{ "key": "settings", "value": encode(settings.to_string().as_bytes()) }],
                });
                call("POST", format!("{base}/v2/sync"), auth, Some(body), |response| {
                    save(|state| state["manifest"] = response["server_manifest"].clone());
                    report(failure(&response).unwrap_or_else(|| "Synchronized settings to the cloud.".to_owned()));
                });
            },
        );
    });
}

fn pull() {
    if !begin() {
        return;
    }
    authorized(|base, _, auth| {
        let body = json!({ "client_manifest": [], "uploads": [] });
        call("POST", format!("{base}/v2/sync"), auth, Some(body), |response| {
            save(|state| state["manifest"] = response["server_manifest"].clone());
            let imported = downloaded(&response).map(|settings| settings_model::import(&settings, keys()));
            report(match (failure(&response), imported) {
                (Some(failure), _) => failure,
                (None, Some(Ok(count))) => format!("Imported {count} settings from the cloud."),
                (None, Some(Err(err))) => format!("Import failed: {err}."),
                (None, None) => "There are no settings in the cloud.".to_owned(),
            });
        });
    });
}

fn delete_settings() {
    if !begin() {
        return;
    }
    authorized(|base, _, auth| {
        call(
            "GET",
            format!("{base}/v2/manifest"),
            auth.clone(),
            None,
            move |response| {
                save(|state| state["manifest"] = json!([]));
                let keys: Vec<&str> = response["entries"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|entry| entry["key"].as_str())
                    .collect();
                if keys.is_empty() {
                    return report("Settings deleted from the cloud.".to_owned());
                }
                let left = Arc::new(AtomicUsize::new(keys.len()));
                for key in keys {
                    let left = left.clone();
                    call(
                        "DELETE",
                        format!("{base}/v2/data/{}", escape(key)),
                        auth.clone(),
                        None,
                        move |_| {
                            if left.fetch_sub(1, Ordering::AcqRel) == 1 {
                                report("Settings deleted from the cloud.".to_owned());
                            }
                        },
                    );
                }
            },
        );
    });
}

fn delete_account() {
    if !ARMED.swap(true, Ordering::Relaxed) || !begin() {
        return;
    }
    authorized(|base, id, auth| {
        call("DELETE", format!("{base}/v1/"), auth, None, move |_| {
            forget(&id);
            save(|state| state["manifest"] = json!([]));
            settings_model::set(AUTHENTICATED, false);
            report("Erased all cloud data.".to_owned());
        });
    });
}

pub fn render(g: &Gpui) -> Div {
    let status = STATUS.lock().ok().and_then(|status| *status);
    let authenticated = settings_model::get_or(AUTHENTICATED, false);
    let sync = settings_model::get_or(SYNC, false);
    let page = g.child(
        g.stack(16.0),
        g.text_block(
            &SharedString::new("Cloud Integration"),
            &SharedString::new(status.unwrap_or("Sync your settings across devices with Equicord Cloud.")),
        ),
    );
    let page = g.child(
        page,
        g.switch_row(
            AUTHENTICATED,
            "Enable Cloud Integration",
            "Authorizes Equicord Cloud on your Discord account.",
            authenticated,
            enable,
        ),
    );
    if !authenticated {
        return g.center(page);
    }
    let page = g.child(
        page,
        g.action_row(false, None, &[("Reauthorize", "", 0.0, reauthorize)]),
    );
    let page = g.child(page, g.divider());
    let page = g.child(
        page,
        g.switch_row(SYNC, "Enable Settings Sync", "", sync, settings_model::set),
    );
    let page = match sync {
        true => g.child(
            page,
            g.action_row(
                false,
                None,
                &[("Sync to Cloud", "", 0.0, push), ("Sync from Cloud", "", 0.0, pull)],
            ),
        ),
        false => page,
    };
    let page = g.child(page, g.divider());
    let mut row = g.style(g.flex(g.div()), |style| style.px::<2>(style.layout.gap, 8.0));
    if sync {
        row = g.button(row, "Delete Cloud Settings", SECONDARY, delete_settings);
    }
    let erase = match ARMED.load(Ordering::Relaxed) {
        true => "Confirm Delete Cloud Account",
        false => "Delete Cloud Account",
    };
    g.center(g.child(page, g.button(row, erase, DANGER, delete_account)))
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    #[test]
    fn base64_round_trips() {
        assert_eq!(
            [b"M".as_slice(), b"Ma", b"Man"].map(super::encode),
            ["TQ==", "TWE=", "TWFu"]
        );
        for text in ["", "a", "ab", "abc", "{\"plugins\":{\"NoTrack\":{}}}"] {
            let value = super::encode(Value::from(text).to_string().as_bytes());
            let response = json!({ "downloads": [{ "key": "settings", "value": value }] });
            assert_eq!(super::downloaded(&response), Some(Value::from(text)));
        }
    }
}
