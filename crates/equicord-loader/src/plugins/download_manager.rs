use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use super::natives;

const LIMIT: u64 = 1 << 30;

struct Job {
    id: u64,
    name: String,
    received: u64,
    total: u64,
    status: &'static str,
    error: &'static str,
    cancelled: Arc<AtomicBool>,
}

static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());

pub(super) fn register() {
    natives::register("startDownload", start);
    natives::register("listDownloads", |_| {
        Ok(jobs()
            .iter()
            .map(|job| {
                json!({
                    "id": job.id,
                    "name": job.name,
                    "received": job.received,
                    "total": job.total,
                    "status": job.status,
                    "error": job.error,
                })
            })
            .collect())
    });
    natives::register("cancelDownload", |args| {
        let id = args[0].as_u64();
        for job in jobs().iter().filter(|job| id.is_none() || id == Some(job.id)) {
            job.cancelled.store(true, Ordering::Relaxed);
        }
        Ok(Value::Bool(true))
    });
}

fn jobs() -> std::sync::MutexGuard<'static, Vec<Job>> {
    JOBS.lock().unwrap_or_else(|err| err.into_inner())
}

fn update(id: u64, change: impl FnOnce(&mut Job)) {
    if let Some(job) = jobs().iter_mut().find(|job| job.id == id) {
        change(job);
    }
}

fn attachment(url: &str) -> bool {
    ["https://cdn.discordapp.com", "https://media.discordapp.net"]
        .iter()
        .filter_map(|host| url.strip_prefix(host))
        .any(|path| path.starts_with("/attachments/") || path.starts_with("/ephemeral-attachments/"))
}

fn start(args: &Value) -> Result<Value, String> {
    let url = args[0].as_str().filter(|url| attachment(url));
    let total = args[2].as_u64().filter(|&total| total <= LIMIT);
    let (Some(url), Some(total)) = (url, total) else {
        return Err("Unsupported attachment or file larger than 1 GiB.".to_owned());
    };
    let url = url.to_owned();
    let name = natives::sanitize_download_filename(args[1].as_str().unwrap_or("download"));
    let cancelled = Arc::new(AtomicBool::new(false));
    let id = {
        let mut jobs = jobs();
        if jobs.iter().any(|job| matches!(job.status, "choosing" | "downloading")) {
            return Err("Finish or cancel the active download first.".to_owned());
        }
        if jobs.len() >= 30 {
            jobs.remove(0);
        }
        let id = jobs.last().map_or(1, |job| job.id + 1);
        jobs.push(Job {
            id,
            name: name.clone(),
            received: 0,
            total,
            status: "choosing",
            error: "",
            cancelled: cancelled.clone(),
        });
        id
    };
    let spawned = std::thread::Builder::new().spawn(move || {
        let path = crate::components::settings::tabs::backup_restore::save_path(&name);
        let Some(path) = path.filter(|_| !cancelled.load(Ordering::Relaxed)) else {
            return update(id, |job| job.status = "cancelled");
        };
        update(id, |job| {
            job.status = "downloading";
            if let Some(name) = path.file_name() {
                job.name = name.to_string_lossy().into_owned();
            }
        });
        let result = fetch(&url, &path, total, &cancelled, |received| {
            update(id, |job| job.received = received);
        });
        update(id, |job| match result {
            Ok(()) => job.status = "done",
            Err(_) if cancelled.load(Ordering::Relaxed) => {
                job.status = "cancelled";
                job.error = "Download cancelled or timed out.";
            }
            Err(err) => {
                job.status = "failed";
                job.error = if err.kind() == io::ErrorKind::AlreadyExists {
                    "Choose a new filename. Existing files are never overwritten."
                } else {
                    "Could not save the complete attachment. Retry or use Discord's normal download."
                };
            }
        });
    });
    if spawned.is_err() {
        update(id, |job| job.status = "failed");
        return Err("Could not start download.".to_owned());
    }
    Ok(json!(id))
}

fn fetch(url: &str, path: &Path, total: u64, cancelled: &AtomicBool, progress: impl FnMut(u64)) -> io::Result<()> {
    if path.exists() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .proxy(None)
        .timeout_global(Some(Duration::from_secs(600)))
        .build()
        .into();
    let response = agent.get(url).call().map_err(io::Error::other)?;
    if response.status().as_u16() != 200 {
        return Err(io::Error::other("attachment unavailable"));
    }
    save(response.into_body().into_reader(), path, total, cancelled, progress)
}

fn save(
    mut reader: impl Read,
    path: &Path,
    total: u64,
    cancelled: &AtomicBool,
    mut progress: impl FnMut(u64),
) -> io::Result<()> {
    let random = getrandom::u64().map_err(|err| io::Error::other(err.to_string()))?;
    let part: PathBuf = path.with_file_name(format!(".deadbolt-download-{random:016x}.part"));
    let mut file = File::create_new(&part)?;
    let result = (|| {
        let mut buffer = vec![0; 64 * 1024];
        let mut received = 0;
        loop {
            if cancelled.load(Ordering::Relaxed) {
                return Err(io::Error::other("cancelled"));
            }
            let read = reader.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            received += read as u64;
            if received > total {
                return Err(io::Error::other("attachment exceeds expected size"));
            }
            file.write_all(&buffer[..read])?;
            progress(received);
        }
        if received != total {
            return Err(io::Error::other("attachment was incomplete"));
        }
        file.sync_all()?;
        std::fs::hard_link(&part, path)
    })();
    drop(file);
    let _ = std::fs::remove_file(part);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_only_complete_new_files() {
        assert!(attachment("https://cdn.discordapp.com/attachments/1/2/a"));
        assert!(!attachment("https://cdn.discordapp.com.example.org/attachments/1"));
        let path = std::env::temp_dir().join(format!("equicord-download-{}", std::process::id()));
        let cancelled = AtomicBool::new(false);
        assert!(save(&b"abc"[..], &path, 4, &cancelled, |_| {}).is_err());
        assert!(!path.exists());
        save(&b"abc"[..], &path, 3, &cancelled, |_| {}).unwrap();
        assert!(save(&b"xyz"[..], &path, 3, &cancelled, |_| {}).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"abc");
        std::fs::remove_file(path).unwrap();
    }
}
