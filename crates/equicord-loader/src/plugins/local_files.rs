use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::components::settings::tabs::updater;
use crate::home;

const LIMIT: u64 = 256 << 20;

fn size(path: &Path, remaining: &mut u32) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if *remaining == 0 {
        return 0;
    }
    *remaining -= 1;
    if meta.is_file() {
        return meta.len();
    }
    if !meta.is_dir() {
        return 0;
    }
    fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| size(&entry.path(), remaining))
        .sum()
}

fn temporary() -> Vec<PathBuf> {
    let cache = home().join("cache");
    if !fs::symlink_metadata(&cache).is_ok_and(|meta| meta.is_dir()) {
        return Vec::new();
    }
    fs::read_dir(cache)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            [
                ("notification-", ".png"),
                ("expression-", ".video"),
                ("locate-", ".bin"),
            ]
            .iter()
            .any(|(start, end)| name.starts_with(start) && name.ends_with(end))
        })
        .map(|entry| entry.path())
        .collect()
}

pub(super) fn inspect(_: &Value) -> Result<Value, String> {
    let mut remaining = 50_000;
    let rows: Vec<Value> = [
        ("Theme cache", "cache/themes"),
        ("Emoji cache", "cache/emoji"),
        ("All cache", "cache"),
        ("Settings", "settings"),
        ("Themes", "themes"),
        ("User plugins", "userplugins"),
        ("Removed user plugins", "removed-userplugins"),
    ]
    .iter()
    .map(|(name, folder)| json!({ "name": name, "bytes": size(&home().join(folder), &mut remaining) }))
    .collect();
    let temporary: u64 = temporary().iter().map(|path| size(path, &mut 1)).sum();
    Ok(json!({ "rows": rows, "temporaryBytes": temporary, "partial": remaining == 0 }))
}

pub(super) fn clear(_: &Value) -> Result<Value, String> {
    let removed = temporary()
        .into_iter()
        .filter(|path| fs::remove_file(path).is_ok())
        .count();
    Ok(Value::from(removed))
}

fn folder() -> PathBuf {
    home().join("rollback")
}

fn read(path: &Path) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    (meta.is_file() && meta.len() <= LIMIT).then(|| fs::read(path).ok())?
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn checkpoint() -> Option<(Value, Vec<u8>)> {
    let info: Value = serde_json::from_slice(&read(&folder().join("build.json"))?).ok()?;
    let build = read(&folder().join("build.bin"))?;
    (info["sha256"] == hex(&build)).then_some((info, build))
}

pub(super) fn status(_: &Value) -> Result<Value, String> {
    Ok(json!({ "supported": updater::module().is_ok(), "backup": checkpoint().map(|(info, _)| info) }))
}

pub(super) fn save(_: &Value) -> Result<Value, String> {
    let build = read(&updater::module()?).ok_or("Could not read the current build.")?;
    let created = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let info = json!({ "created": created, "bytes": build.len(), "sha256": hex(&build) });
    let folder = folder();
    fs::create_dir_all(&folder)
        .and_then(|()| fs::write(folder.join("build.bin.new"), &build))
        .and_then(|()| fs::rename(folder.join("build.bin.new"), folder.join("build.bin")))
        .and_then(|()| fs::write(folder.join("build.json"), info.to_string()))
        .map_err(|err| format!("Could not save checkpoint: {}", err.kind()))?;
    Ok(info)
}

pub(super) fn restore(_: &Value) -> Result<Value, String> {
    let (_, build) = checkpoint().ok_or("No valid build checkpoint.")?;
    updater::replace(&updater::module()?, &build)
        .map_err(|err| format!("Could not restore the build: {}", err.kind()))?;
    Ok(Value::Bool(true))
}
