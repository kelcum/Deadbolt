use crate::utils::image::Image;

// cmp [rdi+?],3; jne; push rax; call access; cmp al,2; setne al; add rsp,8; ret
#[cfg(target_os = "macos")]
const CALLER: &[u8] = &[
    0x83, 0x7F, 0x00, 0x03, 0x75, 0x00, 0x50, 0xE8, 0x00, 0x00, 0x00, 0x00, 0x3C, 0x02, 0x0F, 0x95, 0xC0, 0x48, 0x83,
    0xC4, 0x08, 0xC3,
];
#[cfg(target_os = "macos")]
const MASK: &[bool] = &[
    true, true, false, true, true, false, true, true, false, false, false, false, true, true, true, true, true, true,
    true, true, true, true,
];
#[cfg(target_os = "macos")]
const CALL: usize = 7;

// No file I/O, so it is safe to call from the entry point under the loader lock.
pub fn open(image: &Image) -> String {
    access_gate(image)
}

fn access_gate(image: &Image) -> String {
    const ALLOWED: &[u8] = &[0xB0, 0x02, 0xC3]; // mov al,2; ret

    let target = match access(image) {
        Ok(target) => target,
        Err(error) => return error,
    };
    // SAFETY: target starts the access function, inside this image's code.
    if unsafe { image.write(target, ALLOWED) } {
        format!("access gate: opened (access fn at {target:#x})")
    } else {
        format!("access gate: found fn at {target:#x} but could not patch it")
    }
}

#[cfg(target_os = "macos")]
fn access(image: &Image) -> Result<usize, String> {
    let callers = image.find_masked(CALLER, MASK);
    let [caller] = callers.as_slice() else {
        return Err(format!(
            "access gate: caller pattern not unique ({} matches)",
            callers.len()
        ));
    };
    let target = caller
        .wrapping_add(CALL + 5)
        .wrapping_add(image.read_i32(*caller + CALL + 1) as usize);
    if target.wrapping_sub(image.base) >= image.size {
        return Err(format!("access gate: call target {target:#x} is outside the image"));
    }
    Ok(target)
}

#[cfg(not(target_os = "macos"))]
fn access(image: &Image) -> Result<usize, String> {
    let refs: Vec<usize> = image
        .find(b"desktop_access_gate_blocked")
        .into_iter()
        .flat_map(|at| image.lea_refs(at))
        .collect();
    let [lea] = refs.as_slice() else {
        return Err(format!("access gate: blocked string not unique ({} refs)", refs.len()));
    };
    let Some((start, end)) = image.function_bounds(*lea) else {
        return Err(format!("access gate: no function around {lea:#x}"));
    };
    let calls = image.calls_in(start, end);
    let mut found = Vec::new();
    for &(_, wrapper) in &calls {
        let Some((from, to)) = image.function_bounds(wrapper).filter(|&(from, _)| from == wrapper) else {
            continue;
        };
        for (site, target) in image.calls_in(from, to) {
            if calls.iter().any(|&(_, called)| called == target) && image.read(site + 5, 2) == Some(&[0x3C, 0x02][..]) {
                found.push(target);
            }
        }
    }
    found.sort_unstable();
    found.dedup();
    let [target] = found.as_slice() else {
        return Err(format!("access gate: access fn not unique ({} matches)", found.len()));
    };
    Ok(*target)
}

#[cfg(test)]
mod tests {
    use crate::utils::image::testing::load;

    #[test]
    fn locates_the_access_fn() {
        for (variable, expected) in [("EQUICORD_TEST_PE", 0x49b47fb), ("EQUICORD_TEST_ELF", 0xe315a1a)] {
            let Some((_memory, image)) = load(variable) else {
                continue;
            };
            assert_eq!(
                super::access(&image).map(|at| at - image.base),
                Ok(expected),
                "{variable}"
            );
        }
    }
}
