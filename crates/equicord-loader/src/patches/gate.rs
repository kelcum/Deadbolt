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
    #[allow(unused_mut)]
    let mut status = access_gate(image);
    #[cfg(windows)]
    {
        status.push_str("; ");
        status.push_str(&select_users(image));
    }
    status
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

#[cfg(windows)]
fn select_users(image: &Image) -> String {
    // je +6; add rsp,20h; pop rsi; ret; lea rdx,[rip+render]; render disp wildcarded
    const JE: &[u8] =
        &[0x74, 0x06, 0x48, 0x83, 0xC4, 0x20, 0x5E, 0xC3, 0x48, 0x8D, 0x15, 0, 0, 0, 0];
    const MASK: &[bool] = &[
        true, true, true, true, true, true, true, true, true, true, true, false, false, false,
        false,
    ];
    const STRING: &[u8] = b"This app isn't available for your account";
    const WINDOW: usize = 0x2000;

    let Some(&string) = image.find(STRING).first() else {
        return "select-users: gate string not found".to_owned();
    };
    let leas = image.lea_refs(string);
    if leas.is_empty() {
        return "select-users: gate string is never loaded".to_owned();
    }

    let sites: Vec<usize> = image
        .find_masked(JE, MASK)
        .into_iter()
        .filter(|&je| {
            // Keep the site only if its lea rdx loads the fn that loads the string.
            let render = je.wrapping_add(15).wrapping_add(image.read_i32(je + 11) as usize);
            leas.iter().any(|&l| (render..render + WINDOW).contains(&l))
        })
        .collect();

    match sites.as_slice() {
        [je] => {
            // SAFETY: the first two bytes are the je; two NOPs replace them.
            if unsafe { image.write(*je, &[0x90, 0x90]) } {
                format!("select-users: opened (je at {je:#x})")
            } else {
                format!("select-users: found je at {je:#x} but could not patch it")
            }
        }
        [] => "select-users: no string-verified site".to_owned(),
        many => format!("select-users: ambiguous, {} sites", many.len()),
    }
}
