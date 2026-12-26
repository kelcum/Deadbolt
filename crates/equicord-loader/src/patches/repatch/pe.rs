use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

use super::Patched;
use super::load_config::{RECORD, load_flags};

// The same steps and record as `equicord-inject --install`, so either can uninstall it.
pub fn patch(lib: &Path, exe: &Path) -> Result<Patched, String> {
    let dir = exe.parent().ok_or_else(|| format!("{} has no folder", exe.display()))?;
    let live = dir.join("version.dll");
    let flags = load_flags(exe).ok_or_else(|| format!("could not locate DependentLoadFlags in {}", exe.display()))?;
    if flags.value.allows_app_dir()
        && std::fs::read(&live).is_ok_and(|installed| std::fs::read(lib).is_ok_and(|current| installed == current))
    {
        return Ok(Patched::Already);
    }
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(exe)
        .map_err(|err| format!("could not open {} for writing: {err}", exe.display()))?;
    let staged = dir.join("version.dll.new");
    std::fs::copy(lib, &staged)
        .and_then(|_| std::fs::rename(&staged, &live))
        .map_err(|err| {
            let _ = std::fs::remove_file(&staged);
            format!("could not write {}: {err}", live.display())
        })?;
    if flags.value.allows_app_dir() {
        return Ok(Patched::Now);
    }
    let record = dir.join(RECORD);
    std::fs::write(&record, flags.record()).map_err(|err| format!("could not write {}: {err}", record.display()))?;
    file.seek(SeekFrom::Start(flags.offset.0))
        .and_then(|_| file.write_all(&flags.value.with_app_dir().0.to_le_bytes()))
        .and_then(|()| file.sync_all())
        .map_err(|err| format!("could not write {}: {err}", exe.display()))?;
    Ok(Patched::Now)
}

#[cfg(test)]
mod tests {
    use super::super::load_config::tests::{BUILD, SHIPPED_FLAGS, discord_exe};
    use super::*;

    const RECORD_TEXT: &str = "8286 2048 1610612737";

    fn app_with(name: &str, exe: &[u8]) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("equicord-repatch-pe-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("DiscordCanary.exe"), exe).unwrap();
        std::fs::write(dir.join("equicord.dll"), b"loader bytes").unwrap();
        (dir.clone(), dir.join("equicord.dll"))
    }

    #[test]
    fn a_new_build_gets_the_loader_the_flag_and_the_injector_record() {
        let (dir, lib) = app_with("new", &discord_exe(BUILD, 0x3010, SHIPPED_FLAGS));
        let exe = dir.join("DiscordCanary.exe");

        assert!(matches!(patch(&lib, &exe), Ok(Patched::Now)));
        let mut patched = discord_exe(BUILD, 0x3010, SHIPPED_FLAGS);
        patched[0x205E..0x2060].copy_from_slice(&0x0A00u16.to_le_bytes());
        assert_eq!(std::fs::read(&exe).unwrap(), patched);
        assert_eq!(std::fs::read(dir.join("version.dll")).unwrap(), b"loader bytes");
        assert_eq!(std::fs::read_to_string(dir.join(RECORD)).unwrap(), RECORD_TEXT);

        assert!(matches!(patch(&lib, &exe), Ok(Patched::Already)));
        assert_eq!(std::fs::read_to_string(dir.join(RECORD)).unwrap(), RECORD_TEXT);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_locked_build_is_left_alone_and_patched_on_the_next_try() {
        use std::os::windows::fs::OpenOptionsExt;
        let shipped = discord_exe(BUILD, 0x3010, SHIPPED_FLAGS);
        let (dir, lib) = app_with("locked", &shipped);
        let exe = dir.join("DiscordCanary.exe");
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&exe).unwrap();
        assert!(patch(&lib, &exe).is_err());
        drop(held);
        assert_eq!(std::fs::read(&exe).unwrap(), shipped);
        assert!(!dir.join("version.dll").exists());
        assert!(!dir.join(RECORD).exists());
        assert!(matches!(patch(&lib, &exe), Ok(Patched::Now)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_file_without_load_flags_is_left_alone() {
        let (dir, lib) = app_with("not-pe", b"MZ, cut short");
        let exe = dir.join("DiscordCanary.exe");

        assert!(patch(&lib, &exe).is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"MZ, cut short");
        assert!(!dir.join("version.dll").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
