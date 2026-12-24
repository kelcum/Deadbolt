use std::collections::HashMap;
use std::sync::OnceLock;

use crate::plugins::natives;
use crate::utils::image::Image;

const ENTRY: usize = 48;
static EMOJI: OnceLock<HashMap<String, String>> = OnceLock::new();

fn text(image: &Image, at: usize) -> Option<&str> {
    let ptr = image.read_uint(at, 8)?;
    let len = image.read_uint(at + 8, 8)?;
    if !(1..=128).contains(&len) {
        return None;
    }
    std::str::from_utf8(image.read(ptr, len)?).ok()
}

fn locate(image: &Image) -> Result<(usize, HashMap<String, String>), String> {
    let mut candidates = image.literal_slice_refs("😀".as_bytes());
    candidates.retain(|&at| text(image, at + ENTRY) == Some("😃") && text(image, at + 2 * ENTRY) == Some("😄"));
    let [start] = candidates[..] else {
        return Err(format!("expected one emoji table, found {}", candidates.len()));
    };
    let mut names = HashMap::new();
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
            names
                .entry(name.to_ascii_lowercase())
                .or_insert_with(|| emoji.to_owned());
        }
        if emoji == "🏿"
            && names.get("skin-tone-5").is_some_and(|tone| tone == emoji)
            && names.get("smile").is_some_and(|s| s == "😄")
        {
            return Ok((start, names));
        }
    }
    Err(format!("incomplete emoji table after {} names", names.len()))
}

pub fn install(image: &Image) -> String {
    let (start, names) = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("BetterPlusReacts: {err}"),
    };
    let count = names.len();
    let _ = EMOJI.set(names);
    natives::register("emojiForShortcode", |args| {
        let emoji = args[0].as_str().and_then(|name| EMOJI.get()?.get(name));
        Ok(serde_json::json!(emoji))
    });
    format!("BetterPlusReacts: {count} emoji names at {:#x}", start - image.base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::image::testing::load;
    use crate::utils::pins::{Count, Pins};

    #[test]
    fn reads_phoenix_emoji_aliases() {
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            let (start, names) = locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            assert_eq!(names["grinning_face"], "😀");
            assert_eq!(names["grinning"], "😀");
            assert_eq!(names["smile"], "😄");
            assert_eq!(names["fire"], "🔥");
            let mut pins = Pins::open(&image, "better_plus_reacts");
            pins.address("emoji_table", start);
            pins.pin("names", Count(names.len()));
        }
    }
}
