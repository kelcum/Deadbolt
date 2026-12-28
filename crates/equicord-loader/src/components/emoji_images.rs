use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};

use image::RgbaImage;

use serde_json::Value;

use crate::api::rest;
use crate::components::settings;
use crate::home;
use crate::utils::fnv::{FNV1A_64_OFFSET, fnv1a_64};

const VARIATION: &str = "fe0f";
const PNG: &[u8] = b"\x89PNG";

struct Source {
    base: String,
    folder: PathBuf,
}

static SOURCE: RwLock<Option<Arc<Source>>> = RwLock::new(None);
static ASKED: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static PICTURES: LazyLock<Mutex<Pictures>> = LazyLock::new(Mutex::default);

const MOST_PICTURES: usize = 0x7ffe;

struct Picture {
    file: PathBuf,
    pixels: Option<Arc<RgbaImage>>,
}

#[derive(Default)]
struct Pictures {
    known: HashMap<String, u16>,
    all: Vec<Picture>,
}

impl Pictures {
    fn add(&mut self, code: &str, file: PathBuf) {
        if self.all.len() < MOST_PICTURES {
            self.known.insert(bare(code), self.all.len() as u16);
            self.all.push(Picture { file, pixels: None });
        }
    }
}

fn bare(code: &str) -> String {
    let parts: Vec<_> = code
        .split('-')
        .filter(|&part| part != VARIATION)
        .map(|part| part.trim_start_matches('0'))
        .collect();
    parts.join("-")
}

fn pictures() -> std::sync::MutexGuard<'static, Pictures> {
    PICTURES.lock().unwrap_or_else(|err| err.into_inner())
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn number(code: &str) -> Option<u16> {
    let source = SOURCE.read().unwrap_or_else(|err| err.into_inner()).clone()?;
    if let Some(&number) = pictures().known.get(&bare(code)) {
        return Some(number);
    }
    let file = source.folder.join(format!("{code}.png"));
    if ASKED.lock().unwrap_or_else(|err| err.into_inner()).insert(file.clone()) {
        let code = code.to_owned();
        std::thread::spawn(move || download(&source, &file, &code));
    }
    None
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn pixels(number: u16) -> Option<Arc<RgbaImage>> {
    let file = {
        let pictures = pictures();
        let picture = pictures.all.get(usize::from(number))?;
        if let Some(pixels) = &picture.pixels {
            return Some(pixels.clone());
        }
        picture.file.clone()
    };
    let bytes = std::fs::read(file).ok()?;
    let pixels = Arc::new(
        image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
            .ok()?
            .into_rgba8(),
    );
    if let Some(picture) = pictures().all.get_mut(usize::from(number)) {
        picture.pixels = Some(pixels.clone());
    }
    Some(pixels)
}

fn remembered() -> PathBuf {
    home().join("cache").join("emoji").join("source.txt")
}

fn use_base(base: Option<String>) {
    let source = base.map(|base| {
        let folder = home()
            .join("cache")
            .join("emoji")
            .join(format!("{:016x}", fnv1a_64(FNV1A_64_OFFSET, base.as_bytes())));
        Arc::new(Source { base, folder })
    });
    {
        let mut pictures = pictures();
        pictures.known.clear();
        let files = source
            .iter()
            .flat_map(|source| std::fs::read_dir(&source.folder))
            .flatten()
            .flatten();
        for file in files.map(|entry| entry.path()) {
            if file.extension().is_some_and(|extension| extension == "png")
                && let Some(code) = file.file_stem().and_then(|name| name.to_str())
            {
                pictures.add(code, file.clone());
            }
        }
    }
    ACTIVE.store(source.is_some(), Ordering::Release);
    *SOURCE.write().unwrap_or_else(|err| err.into_inner()) = source;
}

pub fn restore() {
    if let Ok(base) = std::fs::read_to_string(remembered())
        && base.starts_with("https://")
    {
        use_base(Some(base));
    }
}

pub fn set(args: &Value) -> Result<Value, String> {
    let base = match &args[0] {
        Value::Null => None,
        Value::String(base) if base.starts_with("https://") && base.ends_with('/') => Some(base.clone()),
        _ => return Err("setEmojiImages expects an https folder ending in a slash, or null".to_owned()),
    };
    let file = remembered();
    match &base {
        Some(base) => {
            let _ = file.parent().map(std::fs::create_dir_all);
            std::fs::write(file, base).map_err(|err| format!("setEmojiImages: {}", err.kind()))?;
        }
        None => {
            let _ = std::fs::remove_file(file);
        }
    }
    use_base(base);
    Ok(Value::Bool(true))
}

fn names(code: &str) -> Vec<String> {
    let parts: Vec<_> = code.split('-').map(|part| format!("{part:0>4}")).collect();
    let mut names = vec![parts.join("-")];
    let mut add = |parts: Vec<&str>| {
        let name = parts.join("-");
        if !names.contains(&name) {
            names.push(name);
        }
    };
    let bare: Vec<_> = parts
        .iter()
        .map(String::as_str)
        .filter(|&part| part != VARIATION)
        .collect();
    add([&bare[..1.min(bare.len())], &[VARIATION], &bare[1.min(bare.len())..]].concat());
    add(bare
        .iter()
        .flat_map(|&part| match part {
            "2640" | "2642" | "2695" | "2696" | "2708" | "2764" | "26a7" | "2194" | "2195" | "27a1" => {
                vec![part, VARIATION]
            }
            _ => vec![part],
        })
        .collect());
    add(bare);
    names
}

fn download(source: &Source, file: &Path, code: &str) -> Option<Vec<u8>> {
    let found = names(code).iter().find_map(|name| {
        rest::download_https(&format!("{}{name}.png", source.base)).filter(|bytes| bytes.starts_with(PNG))
    });
    let Some(bytes) = found else {
        crate::log(&format!("emoji images: none for {code}"));
        return None;
    };
    let _ = std::fs::create_dir_all(&source.folder);
    let part = file.with_extension(format!("{:?}.part", std::thread::current().id()));
    if std::fs::write(&part, &bytes).is_ok()
        && std::fs::rename(&part, file).is_ok()
        && SOURCE
            .read()
            .unwrap_or_else(|err| err.into_inner())
            .as_ref()
            .is_some_and(|current| current.base == source.base)
    {
        pictures().add(code, file.to_owned());
    }
    Some(bytes)
}

fn load(source: Arc<Source>, code: String) -> Option<Vec<u8>> {
    let file = source.folder.join(format!("{code}.png"));
    if let Ok(bytes) = std::fs::read(&file) {
        return bytes.starts_with(PNG).then_some(bytes);
    }
    if !ASKED.lock().unwrap_or_else(|err| err.into_inner()).insert(file.clone()) {
        return None;
    }
    if settings::on_ui_thread() {
        std::thread::spawn(move || download(&source, &file, &code));
        return None;
    }
    download(&source, &file, &code)
}

pub fn replacement(path: &[u8]) -> Option<Vec<u8>> {
    let name = path.strip_prefix(b"emoji/")?.strip_suffix(b".svg")?;
    let name = std::str::from_utf8(name).ok()?;
    if name.is_empty() || !name.bytes().all(|byte| byte.is_ascii_hexdigit() || byte == b'-') {
        return None;
    }
    let source = SOURCE.read().unwrap_or_else(|err| err.into_inner()).clone()?;
    load(source, name.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tries_the_names_other_emoji_sets_use() {
        assert_eq!(names("1f600")[0], "1f600");
        assert!(names("2764").contains(&"2764-fe0f".to_owned()));
        assert!(names("23-20e3").contains(&"0023-fe0f-20e3".to_owned()));
        assert!(names("1f3f3-fe0f-200d-1f308").contains(&"1f3f3-fe0f-200d-1f308".to_owned()));
        assert!(names("1f937-200d-2640-fe0f").contains(&"1f937-200d-2640-fe0f".to_owned()));
        assert!(names("1f468-200d-2764-200d-1f468").contains(&"1f468-200d-2764-fe0f-200d-1f468".to_owned()));
    }

    #[test]
    fn finds_a_picture_however_its_name_is_written() {
        assert_eq!(bare("2764-fe0f"), "2764");
        assert_eq!(bare("0023-fe0f-20e3"), "23-20e3");
        assert_eq!(bare("1f1f5-1f1f1"), "1f1f5-1f1f1");
    }

    #[test]
    fn leaves_everything_but_emojis_alone() {
        assert_eq!(replacement(b"icons/Link.svg"), None);
        assert_eq!(replacement(b"emoji/../secret.svg"), None);
        assert!(set(&serde_json::json!(["http://example.com/"])).is_err());
        assert!(set(&serde_json::json!(["https://example.com"])).is_err());
    }
}
