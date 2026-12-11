use std::sync::Mutex;

use iced_x86::{Code, Mnemonic};

use super::locate::{functions_referencing, read_u32, x86_code, LivePatchTarget, FMOV_S0_1_0};
use crate::api::settings_model;
use crate::utils::arm64;
use crate::utils::image::Image;

// Live-patchable `(addr, orig_word, enabled_word)` for PlainFolderIcon.
static PLAIN_FOLDER_SITE: Mutex<Option<(usize, u32, u32)>> = Mutex::new(None);

fn decode_b_ge(w: u32) -> Option<i64> {
    // B.GE label: 01010100 imm19 0 1010 (cond = 0xa)
    if (w & 0xff00_001f) != 0x5400_000a {
        return None;
    }
    let raw = ((w >> 5) & 0x7_ffff) as i32;
    let imm19 = if (raw & 0x4_0000) != 0 { raw | !0x7_ffff } else { raw };
    Some((imm19 as i64) * 4)
}

fn is_fcmp_sn_s0(w: u32) -> bool {
    // FCMP Sn, S0: 000 11110 00 1 Rm(00000) 00 1000 Rn 00000
    (w & 0xffff_fc1f) == 0x1e20_2000
}

pub fn locate_plain_folder_icon(image: &Image) -> Result<LivePatchTarget, String> {
    let fns = functions_referencing(image, b"rail-folder");
    if fns.len() != 1 {
        return Err(format!("rail-folder renderer not unique ({} matches)", fns.len()));
    }
    let rf = *fns.iter().next().unwrap();
    let Some((fs, fe)) = image.function_bounds(rf) else {
        return Err("rail-folder renderer missing bounds".to_owned());
    };
    let mut hits = Vec::new();
    if !image.arm64 {
        // `ucomiss xmm, [1.0]; jae plain` becomes `jmp plain`: `0f 83` to `90 e9` or `73` to `eb`, same rel.
        let code = x86_code(image, fs, fe);
        for (i, cmp) in code.iter().enumerate() {
            let Some(jae) = code[i + 1..].iter().find(|ins| ins.mnemonic() != Mnemonic::Mov) else {
                continue;
            };
            if cmp.mnemonic() != Mnemonic::Ucomiss
                || !cmp.is_ip_rel_memory_operand()
                || read_u32(image, cmp.ip_rel_memory_address() as usize) != Some(1.0f32.to_bits())
                || jae.mnemonic() != Mnemonic::Jae
            {
                continue;
            }
            let site = jae.ip() as usize;
            let Some(orig_word) = read_u32(image, site) else {
                continue;
            };
            let enabled_word = match jae.code() {
                Code::Jae_rel32_64 => (orig_word & 0xffff_0000) | 0xe990,
                Code::Jae_rel8_64 => (orig_word & 0xffff_ff00) | 0xeb,
                _ => continue,
            };
            hits.push(LivePatchTarget {
                site,
                orig_word,
                enabled_word,
            });
        }
    }
    let mut pc = fs;
    while image.arm64 && pc + 12 <= fe {
        if read_u32(image, pc) == Some(FMOV_S0_1_0) {
            for off in [4usize, 8] {
                if pc + off + 8 <= fe
                    && read_u32(image, pc + off).is_some_and(is_fcmp_sn_s0)
                    && read_u32(image, pc + off + 4).and_then(decode_b_ge).is_some()
                {
                    let b_pc = pc + off + 4;
                    let w = read_u32(image, b_pc).unwrap();
                    let delta = decode_b_ge(w).unwrap();
                    if let Some(enabled_word) = arm64::encode_b(b_pc, b_pc.wrapping_add(delta as usize)) {
                        hits.push(LivePatchTarget {
                            site: b_pc,
                            orig_word: w,
                            enabled_word,
                        });
                    }
                }
            }
        }
        pc += 4;
    }
    hits.dedup_by_key(|t| t.site);
    match hits[..] {
        [only] => Ok(only),
        _ => Err(format!(
            "rail-folder plain icon branch not unique ({} matches)",
            hits.len()
        )),
    }
}

fn apply_plain_folder_icon() {
    let site = *PLAIN_FOLDER_SITE.lock().unwrap_or_else(|e| e.into_inner());
    let Some((addr, orig_word, enabled_word)) = site else {
        return;
    };
    let enabled = settings_model::get_or("plugins.PlainFolderIcon.enabled", false);
    let word = if enabled { enabled_word } else { orig_word };
    let _ = unsafe { crate::utils::sys::write_code(addr, &word.to_le_bytes()) };
}

fn on_plain_folder_setting_change(path: &str) {
    if path == "plugins.PlainFolderIcon.enabled" {
        apply_plain_folder_icon();
    }
}

pub fn install(image: &Image) -> String {
    match locate_plain_folder_icon(image) {
        Ok(target) => {
            *PLAIN_FOLDER_SITE.lock().unwrap_or_else(|e| e.into_inner()) =
                Some((target.site, target.orig_word, target.enabled_word));
            apply_plain_folder_icon();
            settings_model::on_change(on_plain_folder_setting_change);
            format!(
                "PlainFolderIcon: patched rail-folder branch at {:#x}",
                target.site - image.base
            )
        }
        Err(e) => format!("PlainFolderIcon: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_the_x86_sites() {
        use crate::utils::pins::{Address, Pins};
        for variable in ["EQUICORD_TEST_PE", "EQUICORD_TEST_ELF", "EQUICORD_TEST_MACHO"] {
            let Some((_memory, image)) = crate::utils::image::testing::load(variable) else {
                continue;
            };
            if image.arm64 {
                continue;
            }
            let at = |address: usize| Address(address - image.base);
            let mut pins = Pins::open(&image, "plain_folder_icon");
            pins.pin("branch", locate_plain_folder_icon(&image).ok().map(|t| at(t.site)));
        }
    }

    #[test]
    fn locates_the_arm64_hooks() {
        use crate::utils::pins::{Address, Pins};
        let Some((_mem, image)) = crate::utils::image::testing::load("EQUICORD_TEST_MACHO") else {
            return;
        };
        let mut pins = Pins::open(&image, "plain_folder_icon");
        let plain_folder = locate_plain_folder_icon(&image).expect("PlainFolderIcon");
        assert!(plain_folder.site > image.base && plain_folder.orig_word != plain_folder.enabled_word);
        pins.pin("branch", Address(plain_folder.site - image.base));
    }
}
