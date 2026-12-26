use std::collections::HashMap;
use std::sync::OnceLock;

use crate::plugins::natives;
use crate::utils::image::Image;

const ENTRY: usize = 48;
static EMOJI: OnceLock<Emoji> = OnceLock::new();

#[derive(Default)]
struct Emoji {
    by_name: HashMap<String, String>,
    by_char: HashMap<String, String>,
}

impl Emoji {
    fn search(&self, query: &str) -> Vec<&str> {
        let query = query.trim().trim_matches(':').to_ascii_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        let mut matches = self
            .by_name
            .iter()
            .filter(|(name, _)| name.contains(&query))
            .collect::<Vec<_>>();
        matches.sort_unstable_by_key(|(name, _)| (!name.starts_with(&query), name.len(), *name));
        let mut results = Vec::new();
        for (_, emoji) in matches {
            if !results.contains(&emoji.as_str()) {
                results.push(emoji.as_str());
                if results.len() == 12 {
                    break;
                }
            }
        }
        results
    }
}

fn text(image: &Image, at: usize) -> Option<&str> {
    let ptr = image.read_uint(at, 8)?;
    let len = image.read_uint(at + 8, 8)?;
    if !(1..=128).contains(&len) {
        return None;
    }
    std::str::from_utf8(image.read(ptr, len)?).ok()
}

fn locate(image: &Image) -> Result<(usize, Emoji), String> {
    let mut candidates = image.literal_slice_refs("😀".as_bytes());
    candidates.retain(|&at| text(image, at + ENTRY) == Some("😃") && text(image, at + 2 * ENTRY) == Some("😄"));
    let [start] = candidates[..] else {
        return Err(format!("expected one emoji table, found {}", candidates.len()));
    };
    let mut table = Emoji::default();
    for at in (start..).step_by(ENTRY).take(8192) {
        let Some(emoji) = text(image, at) else { break };
        let Some(aliases) = image.read_uint(at + 16, 8) else {
            break;
        };
        let Some(count @ 1..=64) = image.read_uint(at + 24, 8) else {
            break;
        };
        for index in 0..count {
            let name = aliases
                .checked_add(index * 16)
                .and_then(|slot| text(image, slot))
                .ok_or("invalid emoji alias")?;
            let name = name.to_ascii_lowercase();
            let value = table.by_name.entry(name.clone()).or_insert_with(|| emoji.to_owned());
            if value.as_str() == emoji {
                table.by_char.entry(emoji.to_owned()).or_insert(name);
            }
        }
        if emoji == "🏿"
            && table.by_name.get("skin-tone-5").is_some_and(|tone| tone == emoji)
            && table.by_name.get("smile").is_some_and(|s| s == "😄")
        {
            return Ok((start, table));
        }
    }
    Err(format!("incomplete emoji table after {} names", table.by_name.len()))
}

pub fn install(image: &Image) -> String {
    let (start, table) = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("BetterPlusReacts: {err}"),
    };
    let count = table.by_name.len();
    let _ = EMOJI.set(table);
    natives::register("emojiForShortcode", |args| {
        let emoji = args[0].as_str().and_then(|name| EMOJI.get()?.by_name.get(name));
        Ok(serde_json::json!(emoji))
    });
    natives::register("shortcodeForEmoji", |args| {
        let name = args[0].as_str().and_then(|emoji| EMOJI.get()?.by_char.get(emoji));
        Ok(serde_json::json!(name))
    });
    natives::register("searchEmoji", |args| {
        let query = args[0].as_str().unwrap_or_default();
        Ok(serde_json::json!(EMOJI.get().map(|table| table.search(query))))
    });
    format!("BetterPlusReacts: {count} emoji names at {:#x}", start - image.base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Count, Pins};

    #[test]
    fn emoji_search_prefers_exact_names_and_skips_duplicate_aliases() {
        let mut table = Emoji::default();
        for (name, emoji) in [("cat", "🐱"), ("cat_face", "🐱"), ("cat2", "🐈"), ("black_cat", "🐈‍⬛")] {
            table.by_name.insert(name.into(), emoji.into());
        }
        assert_eq!(table.search(" :CAT: "), ["🐱", "🐈", "🐈‍⬛"]);
        assert!(table.search("::").is_empty());
    }

    #[test]
    fn reads_phoenix_emoji_aliases() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let (start, table) = locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let names = &table.by_name;
            assert_eq!(names[&table.by_char["😀"]], "😀");
            assert_eq!(names[&table.by_char["🔥"]], "🔥");
            assert!(!table.by_char.contains_key("fire"));
            assert_eq!(names["grinning_face"], "😀");
            assert_eq!(names["grinning"], "😀");
            assert_eq!(names["smile"], "😄");
            assert_eq!(names["fire"], "🔥");
            assert_eq!(table.search("fire")[0], "🔥");
            let mut pins = Pins::open(&image, "better_plus_reacts");
            pins.address("emoji_table", start);
            pins.pin("names", Count(names.len()));
        }
    }
}
