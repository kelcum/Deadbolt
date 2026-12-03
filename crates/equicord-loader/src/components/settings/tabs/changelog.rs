use std::sync::{Mutex, OnceLock};

use serde_json::Value;

use crate::api::rest;
use crate::components::gpui::{Div, Gpui, SharedString};
use crate::log;

const REPO: &str = "Equicord/Equicord-2";
const HASH: &str = env!("EQUICORD_GIT_HASH");
const TEXT: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
const MUTED: [f32; 4] = [0.0, 0.0, 0.86, 1.0];

enum State {
    Idle,
    Loading,
    Loaded(Vec<(&'static str, &'static str)>),
    Failed(&'static str),
}

static STATE: Mutex<State> = Mutex::new(State::Idle);

fn fetch() {
    let mut state = STATE.lock().unwrap_or_else(|err| err.into_inner());
    if matches!(*state, State::Loading) {
        return;
    }
    if HASH.is_empty() {
        *state = State::Failed("This build has no commit hash.");
        return;
    }
    *state = State::Loading;
    drop(state);
    let request = serde_json::json!({
        "method": "GET",
        "path": format!("https://api.github.com/repos/{REPO}/compare/{HASH}...main"),
        "headers": { "Accept": "application/vnd.github+json" },
    });
    rest::external(&request, |result| {
        // Native text borrows its string for as long as Phoenix keeps the element.
        let leak = |text: String| -> &'static str { Box::leak(text.into_boxed_str()) };
        let next = match result {
            Ok(response) if response.status == 200 => {
                let json: Value = serde_json::from_str(&response.text).unwrap_or_default();
                let commits = json["commits"].as_array().into_iter().flatten().rev().map(|commit| {
                    let message = commit["commit"]["message"].as_str().unwrap_or_default();
                    let sha = commit["sha"].as_str().unwrap_or_default();
                    let author = commit["commit"]["author"]["name"]
                        .as_str()
                        .or(commit["author"]["login"].as_str())
                        .unwrap_or("Unknown");
                    (
                        leak(message.lines().next().unwrap_or_default().to_owned()),
                        leak(format!("{} by {author}", &sha[..sha.len().min(7)])),
                    )
                });
                State::Loaded(commits.collect())
            }
            Ok(response) if response.status == 404 => State::Failed("This build's commit is not on GitHub."),
            Ok(response) => State::Failed(leak(format!("GitHub returned status {}.", response.status))),
            Err(err) => {
                log(&format!("changelog: {err}"));
                State::Failed(leak(format!("Could not reach GitHub: {err}")))
            }
        };
        *STATE.lock().unwrap_or_else(|err| err.into_inner()) = next;
    });
}

pub fn render(g: &Gpui) -> Div {
    if matches!(*STATE.lock().unwrap_or_else(|err| err.into_inner()), State::Idle) {
        fetch();
    }
    static BUILD: OnceLock<String> = OnceLock::new();
    let build = BUILD.get_or_init(|| format!("{REPO} at {}", &HASH[..HASH.len().min(7)]));
    let page = g.child(
        g.stack(16.0),
        g.text_block(&SharedString::new("Changelog"), &SharedString::new(build)),
    );
    let page = g.child(page, g.action_row(false, None, &[("Fetch Changes", "", 0.0, fetch)]));
    let state = STATE.lock().unwrap_or_else(|err| err.into_inner());
    let page = match &*state {
        State::Idle | State::Loading => g.child(page, g.text("Loading...", 14.0, 0.0, MUTED)),
        State::Failed(message) => g.child(page, g.text(message, 14.0, 0.0, MUTED)),
        State::Loaded(commits) if commits.is_empty() => g.child(page, g.text("You're up to date.", 14.0, 0.0, MUTED)),
        State::Loaded(commits) => {
            let list = commits.iter().fold(g.stack(12.0), |list, &(message, detail)| {
                let commit = g.child(g.stack(2.0), g.text(message, 14.0, 600.0, TEXT));
                g.child(list, g.child(commit, g.text(detail, 12.0, 0.0, MUTED)))
            });
            g.child(page, list)
        }
    };
    g.center(page)
}
