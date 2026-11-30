use crate::plugins::Plugin;
use crate::utils::image::Image;

pub const PLUGIN: Plugin = Plugin {
    name: "NoBuildExpiry",
    description: "Keep using this Discord build after it expires.",
    key: "plugins.NoBuildExpiry.enabled",
    restart_needed: true,
    required: true,
    enabled_by_default: true,
};

#[cfg(windows)]
const CHANNEL: &[u8] = &[0x0F, 0xB6, 0x40, 0x11];
#[cfg(windows)]
const CHANNEL_MASK: &[bool] = &[true, true, false, true];
#[cfg(windows)]
const EXPIRY: &[u8] = &[0x00, 0x08, 0x19, 0x48];
#[cfg(windows)]
const NAG: &[u8] = &[0x00, 0x84, 0x0C, 0x24];
#[cfg(windows)]
const NEVER: &[u8] = &[0x31, 0xC0, 0x89, 0x01, 0x48, 0x89, 0xC8, 0xC3];
#[cfg(windows)]
const WINDOW: usize = 0x800;
#[cfg(target_os = "linux")]
const CHANNEL: &[u8] = b"\x0f\xb6\x46\x11\x48\x83\xf8\x03\x77";
#[cfg(target_os = "linux")]
const CHANNEL_MASK: &[bool] = &[true; 9];
#[cfg(target_os = "linux")]
const EXPIRY: &[u8] = b"\x48\x05\x00\x08\x19\x48";
#[cfg(target_os = "linux")]
const NAG: &[u8] = b"\x48\x3d\x00\x84\x0c\x24";
#[cfg(target_os = "linux")]
const NEVER: &[u8] = b"\x31\xc0\x89\x07\x48\x89\xf8\xc3";
#[cfg(target_os = "linux")]
const WINDOW: usize = 0x120;

pub fn disable(image: &Image) -> String {
    let state = match locate(image) {
        Ok(state) => state,
        Err(error) => return error,
    };

    // SAFETY: the unique candidate starts with the verified channel dispatch,
    // contains both expiry constants and its ABI's position-independent no-expiry tail.
    if unsafe { image.write(state, NEVER) } {
        format!("build expiry: disabled at {state:#x}")
    } else {
        format!("build expiry: could not patch {state:#x}")
    }
}

fn locate(image: &Image) -> Result<usize, String> {
    let anchors = image.find_masked(CHANNEL, CHANNEL_MASK);
    let candidates: Vec<_> = anchors
        .into_iter()
        .filter(|&anchor| valid_channel_anchor(image, anchor))
        .filter(|&anchor| {
            [EXPIRY, NAG, NEVER].into_iter().all(|needle| {
                #[cfg(windows)]
                let start = anchor.saturating_sub(WINDOW).max(image.base);
                #[cfg(target_os = "linux")]
                let start = anchor;
                let end = anchor.saturating_add(WINDOW).min(image.base.saturating_add(image.size));
                image.contains_in(start, end, needle)
            })
        })
        .collect();

    let [state] = candidates.as_slice() else {
        return Err(format!(
            "build expiry: locator not unique ({} matches)",
            candidates.len()
        ));
    };

    Ok(*state)
}

fn valid_channel_anchor(image: &Image, anchor: usize) -> bool {
    let Some(code) = image.read(anchor, 12) else {
        return false;
    };
    // The build's release-channel field is loaded into eax. Allow any base
    // register, then accept either the eax or rax encoding of `cmp ..., 3`.
    if code[2] & 0xF8 != 0x40 {
        return false;
    }
    let branch = if code[4..].starts_with(&[0x48, 0x83, 0xF8, 0x03]) {
        &code[8..]
    } else if code[4..].starts_with(&[0x83, 0xF8, 0x03]) {
        &code[7..]
    } else {
        return false;
    };
    branch.first().is_some_and(|op| (0x70..=0x7F).contains(op))
        || branch.starts_with(&[0x0F]) && branch.get(1).is_some_and(|op| (0x80..=0x8F).contains(op))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn fixture() -> Vec<u8> {
        let mut code = vec![0xcc; WINDOW];
        code[..10].copy_from_slice(b"\x0f\xb6\x46\x11\x48\x83\xf8\x03\x77\x6e");
        code[0x51..0x51 + EXPIRY.len()].copy_from_slice(EXPIRY);
        code[0xd2..0xd2 + NAG.len()].copy_from_slice(NAG);
        code[0xda..0xda + NEVER.len()].copy_from_slice(NEVER);
        code
    }

    fn image(code: &[u8]) -> Image {
        Image {
            base: code.as_ptr() as usize,
            size: code.len(),
        }
    }

    #[test]
    fn locator_requires_unique_dispatch_constants_and_system_v_tail() {
        let code = fixture();
        assert_eq!(locate(&image(&code)), Ok(code.as_ptr() as usize));
        for offset in [0, 2, 0x51, 0xd2, 0xdc, 0xe0] {
            let mut changed = code.clone();
            changed[offset] ^= 1;
            assert!(locate(&image(&changed)).is_err(), "Accepted changed byte {offset:#x}");
        }
        let mut duplicate = code.clone();
        duplicate.extend_from_slice(&code);
        assert!(locate(&image(&duplicate)).unwrap_err().contains("2 matches"));
        assert!(locate(&image(&code[..0xd2])).is_err());
    }

    #[test]
    fn constants_before_the_entry_do_not_validate_an_unrelated_function() {
        let code = fixture();
        let mut changed = code.clone();
        changed[0x51..0x51 + EXPIRY.len()].fill(0xcc);
        changed.extend_from_slice(&code[..10]);
        assert!(locate(&image(&changed)).is_err());
    }
}
