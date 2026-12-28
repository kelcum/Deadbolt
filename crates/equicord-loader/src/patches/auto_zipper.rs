use std::cell::Cell;
use std::collections::BTreeSet;
use std::ffi::c_void;
use std::io;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::locate::{functions_referencing, read_u32, x86_code, x86_entry, x86_has_immediate};
use super::upload_images;
use crate::api::settings_model;
use crate::components::gpui::allocate;
use crate::log;
use crate::utils::arm64::{self, Ins};
use crate::utils::flow::{self, Holder, Value};
use crate::utils::hook::Hook;
use crate::utils::image::{Callees, Image, Survivors, choose};
use crate::utils::ops::{Op, Target};

const EXTENSIONS: &str = ".psd,.blend,.exe,.dmg,.app,.apk,.iso";
const MOST_BYTES: usize = 512 << 20;
const MOST_FILES: usize = 0xffff;

static STAGE: AtomicUsize = AtomicUsize::new(0);
static ADD: AtomicUsize = AtomicUsize::new(0);
static DROP: AtomicUsize = AtomicUsize::new(0);
static PASTE: AtomicUsize = AtomicUsize::new(0);
static NEXT: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static ZIPPING: Cell<bool> = const { Cell::new(false) };
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RawPath {
    capacity: usize,
    bytes: *const u8,
    len: usize,
    #[cfg(windows)]
    known_utf8: usize,
}

#[repr(C)]
struct Staged([usize; 4]);

type Stage = extern "C-unwind" fn(*const RawPath, usize) -> Staged;
type Add = extern "C-unwind" fn(*mut c_void, *mut c_void, *const u8, usize, *mut c_void) -> usize;
type Pasted = extern "C-unwind" fn(*mut c_void, *mut [usize; 3], *mut [usize; 3], *mut c_void) -> usize;
type Dropped = extern "C-unwind" fn(*mut c_void, *mut c_void, usize, *mut c_void, *mut c_void) -> usize;

fn wanted(name: &str, extensions: &str) -> bool {
    let Some(dot) = name.rfind('.') else {
        return false;
    };
    let extension = name[dot..].to_lowercase();
    extensions
        .split(',')
        .map(|entry| entry.trim().to_lowercase())
        .any(|entry| !entry.is_empty() && (entry == extension || !entry.starts_with('.') && extension[1..] == entry))
}

fn collect(folder: &Path, name: &str, files: &mut Vec<(String, PathBuf)>, bytes: &mut u64) -> io::Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        let name = format!("{name}{}", entry.file_name().to_string_lossy());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            collect(&entry.path(), &format!("{name}/"), files, bytes)?;
        } else if kind.is_file() {
            *bytes += entry.metadata()?.len();
            files.push((name, entry.path()));
        }
        if *bytes > MOST_BYTES as u64 || files.len() > MOST_FILES {
            return Err(io::Error::other("too large to zip"));
        }
    }
    Ok(())
}

pub(crate) fn crc32(previous: u32, data: &[u8]) -> u32 {
    static TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < 256 {
            let (mut crc, mut bit) = (i as u32, 0);
            while bit < 8 {
                crc = if crc & 1 == 1 { crc >> 1 ^ 0xedb8_8320 } else { crc >> 1 };
                bit += 1;
            }
            table[i] = crc;
            i += 1;
        }
        table
    };
    !data.iter().fold(!previous, |crc: u32, &byte| {
        crc >> 8 ^ TABLE[((crc ^ byte as u32) & 0xff) as usize]
    })
}

#[derive(Default)]
pub(crate) struct ZipDirectory {
    entries: Vec<u8>,
    count: u16,
}

impl ZipDirectory {
    pub(crate) const LOCAL_HEADER_SIZE: u64 = 30;

    pub(crate) fn entry(&mut self, name: &str, offset: u32, crc: u32, size: u32, deflated: Option<u32>) -> Vec<u8> {
        const UTF8_NAMES: u16 = 0x800;
        const JANUARY_1980: u32 = 0x0021_0000;
        let mut header = b"PK\x03\x04".to_vec();
        let method = if deflated.is_some() { 8 } else { 0 };
        for half in [20, UTF8_NAMES, method] {
            header.extend(half.to_le_bytes());
        }
        for word in [JANUARY_1980, crc, deflated.unwrap_or(size), size] {
            header.extend(word.to_le_bytes());
        }
        header.extend((name.len() as u16).to_le_bytes());
        header.extend([0; 2]);
        self.entries.extend(b"PK\x01\x02\x14\x00");
        self.entries.extend(&header[4..]);
        self.entries.extend([0; 10]);
        self.entries.extend(offset.to_le_bytes());
        self.entries.extend(name.as_bytes());
        self.count += 1;
        header.extend(name.as_bytes());
        header
    }

    pub(crate) fn finish(self, offset: u32) -> Vec<u8> {
        let mut out = self.entries;
        let size = out.len() as u32;
        out.extend(b"PK\x05\x06\0\0\0\0");
        out.extend(self.count.to_le_bytes());
        out.extend(self.count.to_le_bytes());
        out.extend(size.to_le_bytes());
        out.extend(offset.to_le_bytes());
        out.extend([0; 2]);
        out
    }
}

pub(crate) fn zip(files: &[(String, Vec<u8>)], level: u8) -> Vec<u8> {
    let mut out = Vec::new();
    let mut directory = ZipDirectory::default();
    for (name, data) in files {
        let packed = miniz_oxide::deflate::compress_to_vec(data, level);
        out.extend(directory.entry(
            name,
            out.len() as u32,
            crc32(0, data),
            data.len() as u32,
            Some(packed.len() as u32),
        ));
        out.extend(packed);
    }
    out.extend(directory.finish(out.len() as u32));
    out
}

fn zipped(path: &Path, extensions: &str, into: &Path) -> io::Result<Option<PathBuf>> {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return Ok(None);
    };
    let metadata = std::fs::metadata(path)?;
    let (mut files, mut bytes) = (Vec::new(), 0);
    let base = if metadata.is_dir() {
        collect(path, "", &mut files, &mut bytes)?;
        name
    } else if wanted(name, extensions) {
        if metadata.len() > MOST_BYTES as u64 {
            return Err(io::Error::other("too large to zip"));
        }
        files.push((name.to_owned(), path.to_owned()));
        name.rfind('.').filter(|&dot| dot > 0).map_or(name, |dot| &name[..dot])
    } else {
        return Ok(None);
    };
    let files = files
        .into_iter()
        .map(|(name, path)| Ok((name, std::fs::read(path)?)))
        .collect::<io::Result<Vec<_>>>()?;
    std::fs::create_dir_all(into)?;
    let target = into.join(format!("{base}.zip"));
    std::fs::write(&target, zip(&files, 6))?;
    Ok(Some(target))
}

extern "C-unwind" fn stage_detour(paths: *const RawPath, count: usize) -> Staged {
    // SAFETY: set before the entry is patched.
    let original: Stage = unsafe { std::mem::transmute(STAGE.load(Ordering::Acquire)) };
    let zipping = ZIPPING.get() && settings_model::get_or("plugins.AutoZipper.enabled", false);
    if count == 0 || !zipping && !upload_images::active() {
        return original(paths, count);
    }
    let mut batch = upload_images::Batch::default();
    let extensions = settings_model::value("plugins.AutoZipper.extensions")
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| EXTENSIONS.to_owned());
    // SAFETY: Phoenix lends its &[PathBuf], whose bytes are UTF-8 unless the path itself is not.
    let mut paths = unsafe { std::slice::from_raw_parts(paths, count) }.to_vec();
    let mut kept = Vec::new();
    for raw in &mut paths {
        // SAFETY: as above.
        let Ok(path) = std::str::from_utf8(unsafe { std::slice::from_raw_parts(raw.bytes, raw.len) }) else {
            continue;
        };
        let into = folder().join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
        let archive = if zipping {
            zipped(Path::new(path), &extensions, &into)
        } else {
            Ok(None)
        };
        let changed = match archive {
            Ok(None) => upload_images::prepare(Path::new(path), &into, &mut batch),
            archive => archive,
        };
        match changed {
            Ok(Some(zip)) => {
                let Some(zip) = zip.to_str().map(str::to_owned) else {
                    continue;
                };
                *raw = RawPath {
                    capacity: zip.len(),
                    bytes: zip.as_ptr(),
                    len: zip.len(),
                    #[cfg(windows)]
                    known_utf8: 1,
                };
                kept.push(zip);
            }
            Ok(None) => {}
            Err(err) => log(&format!("AutoZipper: a file could not be zipped or cleaned: {err}")),
        }
    }
    let staged = original(paths.as_ptr(), paths.len());
    batch.announce();
    staged
}

/// Stage an editor export through the same path as a file picker selection.
/// The caller holds the live ChatPaneView and its Context for this update.
pub(crate) unsafe fn add_generated(pane: *mut c_void, cx: *mut c_void, path: &str) -> bool {
    use crate::components::gpui::allocate;
    let target = ADD.load(Ordering::Acquire);
    if target == 0 || path.is_empty() || !cfg!(all(windows, target_arch = "x86_64")) {
        return false;
    }
    let item = allocate(align_of::<RawPath>(), size_of::<RawPath>()).cast::<RawPath>();
    if item.is_null() {
        return false;
    }
    let bytes = allocate(1, path.len());
    if bytes.is_null() {
        return false;
    }
    // SAFETY: the located add-files routine consumes a Vec<PathBuf>. The
    // staging hook reads its slice and the host drops both allocations.
    unsafe {
        std::ptr::copy_nonoverlapping(path.as_ptr(), bytes, path.len());
        item.write(RawPath {
            capacity: path.len(),
            bytes,
            len: path.len(),
            #[cfg(windows)]
            known_utf8: 1,
        });
        let mut paths = [1, item as usize, 1];
        let add: Add = std::mem::transmute(target);
        add(
            pane,
            paths.as_mut_ptr().cast(),
            b"file_picker".as_ptr(),
            b"file_picker".len(),
            cx,
        ) != 0
    }
}

extern "C-unwind" fn add_detour(
    pane: *mut c_void,
    paths: *mut c_void,
    source: *const u8,
    len: usize,
    cx: *mut c_void,
) -> usize {
    // SAFETY: the source is an Option<&'static str>, None with a null pointer.
    let pasted = !source.is_null() && unsafe { std::slice::from_raw_parts(source, len) } == b"clipboard";
    let before = ZIPPING.replace(pasted);
    // SAFETY: set before the entry is patched.
    let original: Add = unsafe { std::mem::transmute(ADD.load(Ordering::Acquire)) };
    let added = original(pane, paths, source, len, cx);
    ZIPPING.set(before);
    added
}

unsafe fn clean_pasted(name: *mut [usize; 3], bytes: *mut [usize; 3]) {
    unsafe {
        let ([room, name_at, name_len], [capacity, at, len]) = (name.read(), bytes.read());
        let text = std::slice::from_raw_parts(name_at as *const u8, name_len);
        let Ok(text) = std::str::from_utf8(text) else { return };
        let mut batch = upload_images::Batch::default();
        let data = std::slice::from_raw_parts(at as *const u8, len).to_vec();
        if let Some((text, data)) = upload_images::clean(text, data, &mut batch)
            && data.len() <= capacity
        {
            let target = if text.len() <= room {
                name_at as *mut u8
            } else {
                allocate(1, text.len())
            };
            if target.is_null() {
                return;
            }
            std::ptr::copy_nonoverlapping(text.as_ptr(), target, text.len());
            name.write([room.max(text.len()), target as usize, text.len()]);
            std::ptr::copy_nonoverlapping(data.as_ptr(), at as *mut u8, data.len());
            bytes.write([capacity, at, data.len()]);
        }
        batch.announce();
    }
}

extern "C-unwind" fn paste_detour(
    pane: *mut c_void,
    name: *mut [usize; 3],
    bytes: *mut [usize; 3],
    cx: *mut c_void,
) -> usize {
    if upload_images::active() {
        unsafe { clean_pasted(name, bytes) };
    }
    let original: Pasted = unsafe { std::mem::transmute(PASTE.load(Ordering::Acquire)) };
    original(pane, name, bytes, cx)
}

extern "C-unwind" fn drop_detour(
    pane: *mut c_void,
    paths: *mut c_void,
    shift: usize,
    window: *mut c_void,
    cx: *mut c_void,
) -> usize {
    let before = ZIPPING.replace(true);
    // SAFETY: set before the entry is patched.
    let original: Dropped = unsafe { std::mem::transmute(DROP.load(Ordering::Acquire)) };
    let dropped = original(pane, paths, shift, window, cx);
    ZIPPING.set(before);
    dropped
}

fn folder() -> PathBuf {
    crate::home().join("cache").join("zips")
}

#[derive(Debug)]
struct Found {
    stage: usize,
    add: usize,
    dropped: usize,
    paste: Result<usize, String>,
}

fn locate(image: &Image) -> Result<Found, String> {
    const FILE: u64 = 0x656c_6966;
    let holds_file = |target: usize| {
        let Some((start, end)) = image.function_bounds(target).filter(|(start, end)| end - start < 0x600) else {
            return false;
        };
        if image.arm64 {
            (start..end).step_by(4).any(|pc| {
                read_u32(image, pc)
                    .is_some_and(|word| matches!(arm64::decode(word, pc), Ins::Mov { imm, .. } if imm == FILE & 0xffff))
            })
        } else {
            x86_code(image, start, end)
                .iter()
                .any(|ins| x86_has_immediate(ins, FILE))
        }
    };
    let callers = |target: usize| -> BTreeSet<usize> {
        image
            .callers(target)
            .into_iter()
            .filter_map(|site| image.function_start(site))
            .collect()
    };
    let pickers = functions_referencing(image, b"file_picker");
    // Dropped files and picked files are staged by the same function.
    let found: Vec<(usize, usize, Vec<usize>)> = functions_referencing(image, b"drag_drop")
        .into_iter()
        .flat_map(|dropped| {
            let stages: BTreeSet<usize> = image.callees(dropped, Callees::CALLS).into_iter().collect();
            stages.into_iter().map(move |stage| (stage, dropped))
        })
        .filter(|&(stage, _)| holds_file(stage))
        .map(|(stage, dropped)| {
            let adds: Vec<usize> = callers(stage)
                .into_iter()
                .filter(|&add| add != dropped && !callers(add).is_disjoint(&pickers))
                .collect();
            (stage, dropped, adds)
        })
        .filter(|(_, _, adds)| !adds.is_empty())
        .collect();
    let [(stage, dropped, ref adds)] = found[..] else {
        return Err(format!("drop handler not unique ({} matches)", found.len()));
    };
    let add = choose(adds.iter().copied(), Survivors::One, |add| {
        image
            .callers(add)
            .into_iter()
            .any(|site| {
                image
                    .function_bounds(site)
                    .and_then(|(start, end)| {
                        flow::walk(image, start, end, |insn, state| {
                            if insn.at != site {
                                return ControlFlow::Continue(());
                            }
                            ControlFlow::Break(matches!(
                                (state.argument(2), state.argument(3)),
                                (Value::Address(at), Value::Constant(len)) if image.read(at, len as usize) == Some(b"file_picker")
                            ))
                        })
                    })
                    .unwrap_or(false)
            })
            .then_some(add)
            .ok_or_else(|| format!("{add:#x} is not given the file_picker source"))
    })
    .named("add files")?;
    let direct = |function: usize| -> BTreeSet<usize> { image.callees(function, Callees::CALLS).into_iter().collect() };
    let handlers = callers(add);
    let (staging, adding) = (direct(stage), direct(add));
    let pasted =
        choose(functions_referencing(image, b"clipboard"), Survivors::One, |function| {
            let calls = direct(function);
            let uploads =
                image.function_bounds(function).is_some_and(|(start, end)| {
                    flow::walk(image, start, end, |insn, state| {
                let sized = matches!(
                    (insn.op, state.argument(2)),
                    (Op::Call(Target::Direct(call)), Value::Loaded { from: Holder::Argument(2), offset: 0x10, .. })
                        if staging.contains(&call)
                );
                if sized { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
            })
            .is_some()
                });
            let stages = calls
                .iter()
                .any(|call| adding.contains(call) && !staging.contains(call));
            (uploads && stages && !callers(function).is_disjoint(&handlers))
                .then_some(function)
                .ok_or_else(|| format!("{function:#x} does not stage a pasted image"))
        })
        .named("paste image");
    Ok(Found {
        paste: pasted.and_then(|pasted| x86_entry(image, pasted, 4)),
        stage: x86_entry(image, stage, 3)?,
        add: x86_entry(image, add, 5)?,
        dropped: x86_entry(image, dropped, 5)?,
    })
}

pub(super) fn staging(image: &Image) -> Result<(usize, usize), String> {
    locate(image).map(|found| (found.stage, found.add))
}

pub fn install(image: &Image) -> String {
    let found = match locate(image) {
        Ok(found) => found,
        Err(err) => return format!("AutoZipper: {err}"),
    };
    let _ = std::fs::remove_dir_all(folder());
    // SAFETY: each target starts its located function and each detour forwards every argument it takes.
    match unsafe {
        Hook::install_all(&[
            (found.stage, stage_detour as *const () as usize, &STAGE),
            (found.add, add_detour as *const () as usize, &ADD),
            (found.dropped, drop_detour as *const () as usize, &DROP),
        ])
    } {
        Ok(()) => {
            upload_images::register();
            let pasted = found.paste.and_then(|paste| unsafe {
                Hook::install_all(&[(paste, paste_detour as *const () as usize, &PASTE)])
                    .map_err(|(_, err)| err.to_string())
            });
            let pasted = pasted.map_or_else(
                |err| format!(", pasted images are left alone: {err}"),
                |()| String::new(),
            );
            format!(
                "AutoZipper: hooked file staging at {:#x}{pasted}",
                found.stage - image.base
            )
        }
        Err((_, err)) => format!("AutoZipper: {err}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_the_file_staging() {
        use crate::utils::pins::Pins;
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            let found = locate(&image).unwrap_or_else(|err| panic!("{variable}: {err}"));
            let mut pins = Pins::open(&image, "auto_zipper");
            pins.address("stage", found.stage);
            pins.address("add", found.add);
            pins.address("drop", found.dropped);
            if variable == "EQUICORD_TEST_PE" {
                println!(
                    "paste {:#x}",
                    found.paste.unwrap_or_else(|err| panic!("{err}")) - image.base
                );
            }
        }
    }

    #[test]
    fn a_pasted_image_shrinks_in_place_and_can_get_a_longer_name() {
        let _lock = settings_model::tests::LOCK.lock().unwrap_or_else(|e| e.into_inner());
        settings_model::set("plugins.StripImageMetadata.enabled", true);
        settings_model::set("plugins.StripImageMetadata.showToast", false);
        let chunk = |kind: &[u8], body: &[u8]| {
            let mut out = (body.len() as u32).to_be_bytes().to_vec();
            out.extend([kind, body, &[0; 4]].concat());
            out
        };
        let plain = [
            b"\x89PNG\r\n\x1a\n".to_vec(),
            chunk(b"IHDR", &[0; 13]),
            chunk(b"IEND", b""),
        ]
        .concat();
        let mut data = plain.clone();
        data.splice(33..33, chunk(b"tEXt", b"GPS\0here"));
        let mut text = b"image.png".to_vec();
        let mut name = [text.capacity(), text.as_mut_ptr() as usize, text.len()];
        let mut bytes = [data.capacity(), data.as_mut_ptr() as usize, data.len()];
        let kept = unsafe {
            clean_pasted(&mut name, &mut bytes);
            std::slice::from_raw_parts(bytes[1] as *const u8, bytes[2])
        };
        settings_model::set("plugins.StripImageMetadata.enabled", false);
        assert_eq!(kept, plain);
        assert_eq!((bytes[1], name[2]), (data.as_ptr() as usize, 9));
    }

    #[test]
    fn only_listed_extensions_are_wanted() {
        assert!(wanted("Setup.EXE", EXTENSIONS));
        assert!(wanted("a.tar.psd", "psd, .blend"));
        assert!(!wanted("exe", EXTENSIONS));
        assert!(!wanted("a.txt", EXTENSIONS));
        assert!(!wanted("a.", ", ,"));
    }

    #[test]
    fn a_file_and_a_folder_become_zips_and_other_files_stay() {
        let root = std::env::temp_dir().join(format!("equicord-zip-{}", std::process::id()));
        let folder = root.join("my folder");
        std::fs::create_dir_all(folder.join("sub")).unwrap();
        std::fs::write(folder.join("a.txt"), "one").unwrap();
        std::fs::write(folder.join("sub").join("b.txt"), "two two two two").unwrap();
        std::fs::write(root.join("app.exe"), "123456789").unwrap();
        std::fs::write(root.join("note.txt"), "note").unwrap();
        let into = root.join("out");
        assert_eq!(zipped(&root.join("note.txt"), EXTENSIONS, &into).unwrap(), None);
        let file = zipped(&root.join("app.exe"), EXTENSIONS, &into).unwrap().unwrap();
        assert_eq!(file, into.join("app.zip"));
        let file = std::fs::read(file).unwrap();
        assert_eq!(&file[..4], b"PK\x03\x04");
        assert_eq!(file[14..18], 0xcbf4_3926_u32.to_le_bytes());
        assert_eq!(&file[30..37], b"app.exe");
        let zip = zipped(&folder, EXTENSIONS, &into).unwrap().unwrap();
        assert_eq!(zip, into.join("my folder.zip"));
        let zip = std::fs::read(zip).unwrap();
        for name in [&b"a.txt"[..], b"sub/b.txt"] {
            assert_eq!(zip.windows(name.len()).filter(|window| *window == name).count(), 2);
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
