use crate::utils::image::Image;

// cmp [rcx+?],3; jne; call access; cmp al,2; setne al; jmp; xor eax,eax
#[cfg(windows)]
const CALLER: &[u8] = &[
    0x83, 0x79, 0x00, 0x03, 0x75, 0x00, 0xE8, 0x00, 0x00, 0x00, 0x00, 0x3C, 0x02, 0x0F, 0x95, 0xC0,
    0xEB, 0x00, 0x31, 0xC0,
];
#[cfg(windows)]
const MASK: &[bool] = &[
    true, true, false, true, true, false, true, false, false, false, false, true, true, true, true,
    true, true, false, true, true,
];
#[cfg(windows)]
const CALL: usize = 6;

#[cfg(unix)]
const CALLER: &[u8] = &[
    0x83, 0x7F, 0x00, 0x03, 0x75, 0x00, 0x50, 0xE8, 0x00, 0x00, 0x00, 0x00, 0x3C, 0x02, 0x0F, 0x95,
    0xC0, 0x48, 0x83, 0xC4, 0x08, 0xC3,
];
#[cfg(unix)]
const MASK: &[bool] = &[
    true, true, false, true, true, false, true, true, false, false, false, false, true, true, true,
    true, true, true, true, true, true, true,
];
#[cfg(unix)]
const CALL: usize = 7;

// No file I/O, so it is safe to call from the entry point under the loader lock.
pub fn open(image: &Image) -> String {
    access_gate(image)
}

fn access_gate(image: &Image) -> String {
    const ALLOWED: &[u8] = &[0xB0, 0x02, 0xC3]; // mov al,2; ret

    let callers = image.find_masked(CALLER, MASK);
    let [caller] = callers.as_slice() else {
        return format!("access gate: caller pattern not unique ({} matches)", callers.len());
    };
    let target = caller
        .wrapping_add(CALL + 5)
        .wrapping_add(image.read_i32(*caller + CALL + 1) as usize);
    if target.wrapping_sub(image.base) >= image.size {
        return format!("access gate: call target {target:#x} is outside the image");
    }
    // SAFETY: target starts the access function, inside this image's code.
    if unsafe { image.write(target, ALLOWED) } {
        format!("access gate: opened (access fn at {target:#x})")
    } else {
        format!("access gate: found fn at {target:#x} but could not patch it")
    }
}
