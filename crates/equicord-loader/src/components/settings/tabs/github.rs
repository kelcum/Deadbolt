use std::sync::OnceLock;

use crate::api::rest::{Response, RestError};
use crate::components::gpui::intern;

pub(super) const REPO: &str = "Equicord/Equicord-2";
pub(super) const REPO_URL: &str = "https://github.com/Equicord/Equicord-2";
pub(super) const HASH: &str = env!("EQUICORD_GIT_HASH");
pub(super) const NOT_ON_GITHUB: &str = "This build's commit is not on GitHub.";

pub(super) fn short(hash: &str) -> &str {
    hash.get(..7).unwrap_or(hash)
}

pub(super) fn commit_url(hash: &str) -> String {
    format!("https://github.com/{REPO}/commit/{hash}")
}

pub(super) fn build() -> [&'static str; 2] {
    static BUILD: OnceLock<[&'static str; 2]> = OnceLock::new();
    *BUILD.get_or_init(|| [format!("({})", short(HASH)), commit_url(HASH)].map(intern))
}

pub(super) fn failure(result: &Result<Response, RestError>) -> String {
    match result {
        Ok(response) => format!("GitHub returned status {}.", response.status),
        Err(err) => format!("Could not reach GitHub: {err}"),
    }
}
