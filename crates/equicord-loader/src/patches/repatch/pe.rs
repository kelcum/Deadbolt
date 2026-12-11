use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use super::Patched;

pub const APP_DIR: u16 = 0x0200;

pub struct LoadFlags {
    pub offset: u64,
    pub value: u16,
    pub build: u32,
}

// DependentLoadFlags (load config + 0x4E) and the build's TimeDateStamp.
pub fn load_flags(exe: &Path) -> Option<LoadFlags> {
    let mut f = std::fs::File::open(exe).ok()?;
    let mut h = vec![0u8; 0x2000];
    f.read_exact(&mut h).ok()?;
    let g16 = |o: usize| -> Option<u16> { Some(u16::from_le_bytes(h.get(o..o.checked_add(2)?)?.try_into().ok()?)) };
    let g32 = |o: usize| -> Option<u32> { Some(u32::from_le_bytes(h.get(o..o.checked_add(4)?)?.try_into().ok()?)) };
    let pe = g32(0x3C)? as usize;
    if h.get(pe..pe.checked_add(4)?) != Some(b"PE\0\0") {
        return None;
    }
    let num_sec = g16(pe.checked_add(6)?)? as usize;
    let build = g32(pe.checked_add(8)?)?;
    let opt = pe.checked_add(24)?;
    let lc_rva = g32(opt.checked_add(112 + 10 * 8)?)? as u64;
    if lc_rva == 0 {
        return None;
    }
    let sec = opt.checked_add(g16(pe.checked_add(20)?)? as usize)?;
    let mut lc_off = None;
    for i in 0..num_sec {
        let o = sec.checked_add(i.checked_mul(40)?)?;
        let (vsize, vaddr, raw) = (g32(o + 8)? as u64, g32(o + 12)? as u64, g32(o + 20)? as u64);
        if vaddr <= lc_rva && lc_rva < vaddr.saturating_add(vsize) {
            lc_off = Some(raw.checked_add(lc_rva - vaddr)?);
            break;
        }
    }
    let offset = lc_off?.checked_add(0x4E)?;
    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut b = [0u8; 2];
    f.read_exact(&mut b).ok()?;
    Some(LoadFlags {
        offset,
        value: u16::from_le_bytes(b),
        build,
    })
}

// The same steps and record as `equicord-inject --install`, so either can uninstall it.
pub fn patch(lib: &Path, exe: &Path) -> Result<Patched, String> {
    let dir = exe.parent().ok_or_else(|| format!("{} has no folder", exe.display()))?;
    let live = dir.join("version.dll");
    let flags = load_flags(exe).ok_or_else(|| format!("could not locate DependentLoadFlags in {}", exe.display()))?;
    if flags.value & APP_DIR != 0 && live.is_file() {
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
    if flags.value & APP_DIR != 0 {
        return Ok(Patched::Now);
    }
    let record = dir.join("equicord-loadcfg.bak");
    std::fs::write(&record, format!("{} {} {}", flags.offset, flags.value, flags.build))
        .map_err(|err| format!("could not write {}: {err}", record.display()))?;
    file.seek(SeekFrom::Start(flags.offset))
        .and_then(|_| file.write_all(&(flags.value | APP_DIR).to_le_bytes()))
        .and_then(|()| file.sync_all())
        .map_err(|err| format!("could not write {}: {err}", exe.display()))?;
    Ok(Patched::Now)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const RECORD: &str = "8286 2048 1610612737";

    pub fn discord_exe(flags: u16) -> Vec<u8> {
        let mut exe = vec![0u8; 0x3000];
        let put16 = |exe: &mut [u8], at: usize, value: u16| exe[at..at + 2].copy_from_slice(&value.to_le_bytes());
        let put32 = |exe: &mut [u8], at: usize, value: u32| exe[at..at + 4].copy_from_slice(&value.to_le_bytes());
        exe[..2].copy_from_slice(b"MZ");
        put32(&mut exe, 0x3C, 0x80);
        exe[0x80..0x84].copy_from_slice(b"PE\0\0");
        put16(&mut exe, 0x86, 1);
        put32(&mut exe, 0x88, 0x6000_0001);
        put16(&mut exe, 0x98, 0x20B);
        put16(&mut exe, 0x94, 240);
        put32(&mut exe, 0x98 + 192, 0x3010);
        put32(&mut exe, 0x188 + 8, 0x1000);
        put32(&mut exe, 0x188 + 12, 0x3000);
        put32(&mut exe, 0x188 + 20, 0x2000);
        put16(&mut exe, 0x205E, flags);
        exe
    }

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
        let (dir, lib) = app_with("new", &discord_exe(0x0800));
        let exe = dir.join("DiscordCanary.exe");

        assert!(matches!(patch(&lib, &exe), Ok(Patched::Now)));
        let mut patched = discord_exe(0x0800);
        patched[0x205E..0x2060].copy_from_slice(&0x0A00u16.to_le_bytes());
        assert_eq!(std::fs::read(&exe).unwrap(), patched);
        assert_eq!(std::fs::read(dir.join("version.dll")).unwrap(), b"loader bytes");
        assert_eq!(
            std::fs::read_to_string(dir.join("equicord-loadcfg.bak")).unwrap(),
            RECORD
        );

        assert!(matches!(patch(&lib, &exe), Ok(Patched::Already)));
        assert_eq!(
            std::fs::read_to_string(dir.join("equicord-loadcfg.bak")).unwrap(),
            RECORD
        );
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
