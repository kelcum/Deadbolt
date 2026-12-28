// Phoenix installs an update into a new phoenix-<version> folder next to the running one and
// names it in install-state/phoenix.toml. That folder starts without Equicord, so it is patched
// while this one still runs, before Phoenix restarts into it.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::log;

#[cfg(target_os = "linux")]
mod elf;
#[cfg(windows)]
pub mod load_config;
#[cfg(target_os = "macos")]
mod macho;
pub mod packaging;
#[cfg(windows)]
mod pe;

#[cfg(target_os = "linux")]
use elf::patch;
#[cfg(target_os = "macos")]
use macho::patch;
#[cfg(windows)]
use pe::patch;

const POLL: Duration = Duration::from_secs(1);
const RETRY: Duration = Duration::from_secs(5);
const WARN_AFTER: u32 = 12;
const RECORD_MAX: u64 = 4 << 10;

pub enum Patched {
    Now,
    Already,
}

pub fn start(lib: Result<PathBuf, &'static str>) -> String {
    let lib = match lib {
        Ok(lib) => lib,
        Err(err) => return format!("repatch: {err}"),
    };
    let Some((running, root)) = crate::phoenix_install().and_then(|dir| Some((dir.clone(), dir.parent()?.to_owned())))
    else {
        return "repatch: Phoenix does not run from a phoenix-<version> folder, its updates are not watched".to_owned();
    };
    let record = root.join("install-state").join("phoenix.toml");
    let watched = format!("repatch: watching {}", record.display());
    std::thread::spawn(move || {
        let mut seen = None;
        let mut failed = None;
        let mut tries = 0;
        loop {
            let stamp = stamp(&record, &lib);
            if stamp.is_some() && stamp != seen {
                match repatch(&root, &running, &record, &lib) {
                    Ok(done) => {
                        if let Some(done) = done {
                            log(&done);
                        }
                        seen = stamp;
                    }
                    Err(err) => {
                        if failed != stamp {
                            log(&format!("repatch: {err}, trying again every 5 seconds"));
                            failed = stamp;
                            tries = 0;
                        }
                        tries += 1;
                        if tries == WARN_AFTER {
                            crate::plugin_api::notifications::show_rich(&serde_json::json!({
                                "title": "Deadbolt can't join the next Discord update",
                                "body": "Discord would start without Deadbolt after a restart. Run the Deadbolt installer again if that happens, your plugins and settings stay saved.",
                                "color": "var(--status-danger)",
                                "permanent": true,
                            }));
                        }
                        std::thread::sleep(RETRY);
                        continue;
                    }
                }
            }
            std::thread::sleep(POLL);
        }
    });
    watched
}

fn stamp(record: &Path, lib: &Path) -> Option<(SystemTime, SystemTime)> {
    let modified = |path| std::fs::metadata(path).and_then(|meta| meta.modified()).ok();
    Some((modified(record)?, modified(lib)?))
}

fn read_bounded(path: &Path, max: u64) -> Result<String, String> {
    let mut text = String::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(max + 1).read_to_string(&mut text))
        .map_err(|err| format!("could not read {}: {err}", path.display()))?;
    if text.len() as u64 > max {
        return Err(format!("{} is larger than {max} bytes", path.display()));
    }
    Ok(text)
}

fn repatch(root: &Path, running: &Path, record: &Path, lib: &Path) -> Result<Option<String>, String> {
    let text = read_bounded(record, RECORD_MAX)?;
    let next = text
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "next").then(|| value.trim().trim_matches('"').to_owned())
        })
        .ok_or_else(|| format!("{} names no next version", record.display()))?;
    if next.is_empty() || !next.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return Err(format!("{} names an unexpected version {next:?}", record.display()));
    }
    let dir = root.join(format!("phoenix-{next}"));
    if dir == running {
        return Ok(None);
    }
    let exe = packaging::runtime_executable(&dir).map_err(|err| err.to_string())?;
    if !exe.is_file() {
        return Err(format!("{} is missing", exe.display()));
    }
    let patched = patch(lib, &exe)?;
    #[cfg(windows)]
    for name in [
        load_config::BRANDING_RECORD,
        load_config::BRANDING_NAME,
        load_config::BRANDING_ICON,
    ] {
        if running.join(name).is_file() && !dir.join(name).exists() {
            let staged = dir.join(format!("{name}.new"));
            std::fs::copy(running.join(name), &staged)
                .and_then(|_| std::fs::rename(&staged, dir.join(name)))
                .map_err(|err| {
                    let _ = std::fs::remove_file(&staged);
                    format!("could not keep Equicord branding in {}: {err}", dir.display())
                })?;
        }
    }
    Ok(match patched {
        Patched::Now => Some(format!("repatch: patched {}", exe.display())),
        Patched::Already => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root_with(name: &str, record: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("equicord-repatch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("install-state")).unwrap();
        std::fs::create_dir_all(root.join("phoenix-2.0.1")).unwrap();
        std::fs::write(root.join("install-state/phoenix.toml"), record).unwrap();
        root
    }

    #[test]
    fn the_running_build_is_not_patched_again() {
        let root = root_with("running", "next = \"2.0.1\"\n");
        let outcome = repatch(
            &root,
            &root.join("phoenix-2.0.1"),
            &root.join("install-state/phoenix.toml"),
            &root.join("lib"),
        );
        assert_eq!(outcome, Ok(None));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_next_version_that_is_not_a_version_is_refused() {
        let root = root_with("traversal", "next = \"../../elsewhere\"\n");
        let record = root.join("install-state/phoenix.toml");
        let outcome = repatch(&root, &root.join("phoenix-2.0.1"), &record, &root.join("lib"));
        assert_eq!(
            outcome,
            Err(format!(
                "{} names an unexpected version \"../../elsewhere\"",
                record.display()
            ))
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_runtime_executable_with_a_path_is_refused() {
        let root = root_with("packaging", "next = \"2.0.2\"\n");
        std::fs::create_dir_all(root.join("phoenix-2.0.2")).unwrap();
        let packaging = root.join("phoenix-2.0.2").join("discord-packaging.json");
        std::fs::write(&packaging, r#"{"runtime_executable":"../DiscordCanary.exe"}"#).unwrap();
        let outcome = repatch(
            &root,
            &root.join("phoenix-2.0.1"),
            &root.join("install-state/phoenix.toml"),
            &root.join("lib"),
        );
        assert_eq!(
            outcome,
            Err(format!(
                "{} names a runtime_executable outside its folder: \"../DiscordCanary.exe\"",
                packaging.display()
            ))
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn the_folder_named_next_is_patched() {
        let root = root_with("next", "next = \"2.0.2\"\n");
        let dir = root.join("phoenix-2.0.2");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("discord-packaging.json"),
            r#"{"channel":"canary","runtime_executable":"DiscordCanary.exe"}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("DiscordCanary.exe"),
            load_config::tests::discord_exe(load_config::tests::BUILD, 0x3010, 0x0800),
        )
        .unwrap();
        std::fs::write(root.join("lib"), b"loader bytes").unwrap();
        let record = root.join("install-state/phoenix.toml");
        let running = root.join("phoenix-2.0.1");
        std::fs::write(running.join(load_config::BRANDING_RECORD), b"branded").unwrap();

        assert_eq!(
            repatch(&root, &running, &record, &root.join("lib")),
            Ok(Some(format!(
                "repatch: patched {}",
                dir.join("DiscordCanary.exe").display()
            )))
        );
        assert_eq!(std::fs::read(dir.join("version.dll")).unwrap(), b"loader bytes");
        assert!(dir.join(load_config::BRANDING_RECORD).is_file());
        assert_eq!(repatch(&root, &running, &record, &root.join("lib")), Ok(None));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_waiting_version_gets_a_loader_that_was_updated_after_it() {
        let root = root_with("updated-loader", "next = \"2.0.2\"\n");
        let dir = root.join("phoenix-2.0.2");
        let (running, lib) = (root.join("phoenix-2.0.1"), root.join("lib"));
        let record = root.join("install-state/phoenix.toml");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("discord-packaging.json"),
            r#"{"runtime_executable":"DiscordCanary.exe"}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("DiscordCanary.exe"),
            load_config::tests::discord_exe(load_config::tests::BUILD, 0x3010, 0x0800),
        )
        .unwrap();
        std::fs::write(&lib, b"loader bytes").unwrap();
        assert!(repatch(&root, &running, &record, &lib).is_ok());
        let seen = stamp(&record, &lib);
        assert!(seen.is_some());
        assert_eq!(stamp(&record, &lib), seen);

        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&lib, b"newer loader").unwrap();
        assert_ne!(stamp(&record, &lib), seen);
        assert!(repatch(&root, &running, &record, &lib).is_ok());
        assert_eq!(std::fs::read(dir.join("version.dll")).unwrap(), b"newer loader");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn branding_that_could_not_be_copied_is_copied_on_the_next_try() {
        let root = root_with("branding", "next = \"2.0.2\"\n");
        let dir = root.join("phoenix-2.0.2");
        let running = root.join("phoenix-2.0.1");
        let record = root.join("install-state/phoenix.toml");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("discord-packaging.json"),
            r#"{"runtime_executable":"DiscordCanary.exe"}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("DiscordCanary.exe"),
            load_config::tests::discord_exe(load_config::tests::BUILD, 0x3010, 0x0800),
        )
        .unwrap();
        std::fs::write(root.join("lib"), b"loader bytes").unwrap();
        std::fs::write(running.join(load_config::BRANDING_NAME), b"Mine").unwrap();
        let held = {
            use std::os::windows::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .write(true)
                .share_mode(0)
                .open(running.join(load_config::BRANDING_NAME))
                .unwrap()
        };
        assert!(repatch(&root, &running, &record, &root.join("lib")).is_err());
        assert!(!dir.join(load_config::BRANDING_NAME).exists());
        drop(held);

        assert_eq!(repatch(&root, &running, &record, &root.join("lib")), Ok(None));
        assert_eq!(std::fs::read(dir.join(load_config::BRANDING_NAME)).unwrap(), b"Mine");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_runtime_executable_inside_a_bundle_is_patched() {
        let root = root_with("bundle", "next = \"2.0.2\"\n");
        let dir = root.join("phoenix-2.0.2");
        let exe = dir.join("Discord Canary.app/Contents/MacOS/Discord Canary");
        std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
        std::fs::write(
            dir.join("discord-packaging.json"),
            r#"{"runtime_executable":"Discord Canary.app/Contents/MacOS/Discord Canary"}"#,
        )
        .unwrap();
        std::fs::write(
            &exe,
            load_config::tests::discord_exe(load_config::tests::BUILD, 0x3010, 0x0800),
        )
        .unwrap();
        std::fs::write(root.join("lib"), b"loader bytes").unwrap();

        assert_eq!(
            repatch(
                &root,
                &root.join("phoenix-2.0.1"),
                &root.join("install-state/phoenix.toml"),
                &root.join("lib")
            ),
            Ok(Some(format!("repatch: patched {}", exe.display())))
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}
