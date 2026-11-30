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

const CHANNEL: &[u8] = &[0x0F, 0xB6, 0x40, 0x11];
const CHANNEL_MASK: &[bool] = &[true, true, false, true];
const EXPIRY: &[u8] = &[0x00, 0x08, 0x19, 0x48];
const NAG: &[u8] = &[0x00, 0x84, 0x0C, 0x24];
const NEVER: &[u8] = &[0x31, 0xC0, 0x89, 0x01, 0x48, 0x89, 0xC8, 0xC3];
const WINDOW: usize = 0x800;

pub fn disable(image: &Image) -> String {
    let anchors = image.find_masked(CHANNEL, CHANNEL_MASK);
    let candidates: Vec<_> = anchors
        .into_iter()
        .filter(|&anchor| valid_channel_anchor(image, anchor))
        .filter(|&anchor| {
            [EXPIRY, NAG, NEVER].into_iter().all(|needle| {
                let start = anchor.saturating_sub(WINDOW).max(image.base);
                let end = anchor.saturating_add(WINDOW).min(image.base.saturating_add(image.size));
                image.contains_in(start, end, needle)
            })
        })
        .collect();

    let [state] = candidates.as_slice() else {
        return format!("build expiry: locator not unique ({} matches)", candidates.len());
    };

    // SAFETY: the unique candidate is the expiry-state function entry and this
    // byte sequence is its verified no-expiry return path for the Win64 ABI.
    if unsafe { image.write(*state, NEVER) } {
        format!("build expiry: disabled at {state:#x}")
    } else {
        format!("build expiry: could not patch {state:#x}")
    }
}

fn valid_channel_anchor(image: &Image, anchor: usize) -> bool {
    let Some(code) = image.read(anchor, 12) else { return false };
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
