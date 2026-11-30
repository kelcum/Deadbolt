use crate::image::Image;

const CHANNEL: &[u8] = &[0x0F, 0xB6, 0x41, 0x11, 0x83, 0xF8, 0x03, 0x0F, 0x85];
const EXPIRY: &[u8] = &[0x00, 0x08, 0x19, 0x48];
const NAG: &[u8] = &[0x00, 0x84, 0x0C, 0x24];
const NEVER: &[u8] = &[0x31, 0xC0, 0x89, 0x01, 0x48, 0x89, 0xC8, 0xC3];
const WINDOW: usize = 0x800;

pub fn disable(image: &Image) -> String {
    let anchors = image.find(CHANNEL);
    let candidates: Vec<_> = anchors
        .into_iter()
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
