use crate::api::settings_model;

pub(crate) fn rewrite(url: &str) -> Option<String> {
    if !settings_model::get_or("plugins.OpenInApp.enabled", false) {
        return None;
    }
    let (service, target) = destination(url)?;
    settings_model::get_or(&format!("plugins.OpenInApp.{service}"), true).then_some(target)
}

fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn destination(url: &str) -> Option<(&'static str, String)> {
    if url.len() > 8192
        || url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '\\' | '"' | '<' | '>'))
    {
        return None;
    }
    let (host, rest) = url.strip_prefix("https://")?.split_once('/')?;
    let path = rest.split(['?', '#']).next()?.trim_end_matches('/');
    if path.is_empty() || path.split('/').any(|part| matches!(part, "" | "." | "..")) {
        return None;
    }
    let segments = path.split('/').collect::<Vec<_>>();
    match host {
        "open.spotify.com" => {
            let (kind, id) = match segments.as_slice() {
                [kind, id] => (*kind, *id),
                [locale, kind, id] if locale.strip_prefix("intl-").is_some_and(language) => (*kind, *id),
                _ => return None,
            };
            if !matches!(
                kind,
                "track" | "album" | "artist" | "playlist" | "user" | "episode" | "prerelease"
            ) || !identifier(id)
            {
                return None;
            }
            Some(("spotify", format!("spotify://{kind}/{id}")))
        }
        "steamcommunity.com" | "help.steampowered.com" | "store.steampowered.com" => {
            Some(("steam", format!("steam://openurl/{url}")))
        }
        "store.epicgames.com" => Some(("epic", format!("com.epicgames.launcher://store/{rest}"))),
        "listen.tidal.com" | "tidal.com" => {
            let (kind, id) = path.strip_prefix("browse/").unwrap_or(path).split_once('/')?;
            if !matches!(
                kind,
                "track" | "album" | "artist" | "playlist" | "user" | "video" | "mix"
            ) || !identifier(id)
            {
                return None;
            }
            Some(("tidal", format!("tidal://{kind}/{id}")))
        }
        "music.apple.com" | "geo.music.apple.com" => {
            let parts = if language(segments[0]) {
                &segments[1..]
            } else {
                &segments
            };
            if !matches!(
                parts,
                ["album" | "artist" | "playlist" | "song" | "curator", _]
                    | ["album" | "artist" | "playlist" | "song" | "curator", _, _]
            ) {
                return None;
            }
            Some(("itunes", format!("itunes://music.apple.com/us/{}", parts.join("/"))))
        }
        "vrchat.com" => {
            let ["home", kind, id] = segments.as_slice() else {
                return None;
            };
            if !matches!(*kind, "user" | "avatar" | "world" | "group") || !identifier(id) {
                return None;
            }
            Some(("vrcx", format!("vrcx://{kind}/{id}")))
        }
        "t.me" if path == rest && path.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') => {
            Some(("telegram", format!("tg://resolve?domain={path}")))
        }
        _ => None,
    }
}

fn language(value: &str) -> bool {
    value.len() == 2 && value.bytes().all(|b| b.is_ascii_alphabetic())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn respects_plugin_and_service_switches() {
        let enabled = "plugins.OpenInApp.enabled";
        let spotify = "plugins.OpenInApp.spotify";
        let previous = [settings_model::value(enabled), settings_model::value(spotify)];
        let url = "https://open.spotify.com/track/abc";
        settings_model::set(enabled, false);
        assert_eq!(rewrite(url), None);
        settings_model::set(enabled, true);
        settings_model::set(spotify, false);
        assert_eq!(rewrite(url), None);
        assert_eq!(
            rewrite("https://t.me/example").as_deref(),
            Some("tg://resolve?domain=example")
        );
        settings_model::set(spotify, true);
        assert_eq!(rewrite(url).as_deref(), Some("spotify://track/abc"));
        for (key, value) in [enabled, spotify].into_iter().zip(previous) {
            settings_model::write_quiet(key, value);
        }
    }

    #[test]
    fn routes_supported_https_links_only() {
        for (url, expected) in [
            ("https://open.spotify.com/intl-de/album/abc?si=x", "spotify://album/abc"),
            ("https://open.spotify.com/user/abc", "spotify://user/abc"),
            (
                "https://steamcommunity.com/profiles/123",
                "steam://openurl/https://steamcommunity.com/profiles/123",
            ),
            (
                "https://store.epicgames.com/en-US/p/example",
                "com.epicgames.launcher://store/en-US/p/example",
            ),
            ("https://listen.tidal.com/browse/track/123", "tidal://track/123"),
            (
                "https://music.apple.com/gb/song/item/123?i=4",
                "itunes://music.apple.com/us/song/item/123",
            ),
            ("https://vrchat.com/home/world/wrld_123", "vrcx://world/wrld_123"),
            ("https://t.me/example_user", "tg://resolve?domain=example_user"),
        ] {
            assert_eq!(destination(url).unwrap().1, expected);
        }
        for url in [
            "https://open.spotify.com.invalid/album/abc",
            "https://open.spotify.com@invalid.example/album/abc",
            "https://t.me/abc?start=secret",
            "https://steamcommunity.com/abc\nmore",
            "https://vrchat.com/home/user/../../other",
            "https://music.apple.com/gb",
            "https://discord.com/oauth2/authorize",
            "http://t.me/test",
            "spotify://track/abc",
        ] {
            assert_eq!(destination(url), None);
        }
    }
}
