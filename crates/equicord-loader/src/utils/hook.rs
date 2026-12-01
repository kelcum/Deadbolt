use iced_x86::{BlockEncoder, BlockEncoderOptions, Decoder, DecoderOptions, InstructionBlock};

use crate::utils::sys;

const JMP_LEN: usize = 14;
const TRAMPOLINE_CAP: usize = 128;

// jmp qword [rip+0]; <abs addr>
fn abs_jmp(target: usize) -> [u8; JMP_LEN] {
    let mut j = [0u8; JMP_LEN];
    j[0] = 0xFF;
    j[1] = 0x25;
    j[6..].copy_from_slice(&(target as u64).to_le_bytes());
    j
}

// For hooks installed while other threads run: one of them can enter the detour
// between patching the entry and publishing the trampoline.
pub fn trampoline(slot: &std::sync::atomic::AtomicUsize) -> usize {
    loop {
        let trampoline = slot.load(std::sync::atomic::Ordering::Acquire);
        if trampoline != 0 {
            return trampoline;
        }
        std::hint::spin_loop();
    }
}

pub struct Hook {
    target: usize,
    stolen: Vec<u8>,
    trampoline: usize,
}

impl Hook {
    /// # Safety
    ///
    /// `target` must begin a function with >= 14 bytes of relocatable
    /// instructions, and `detour` must share its ABI.
    pub unsafe fn install(target: usize, detour: usize) -> Result<Hook, String> {
        let head = std::slice::from_raw_parts(target as *const u8, 32);
        let mut decoder = Decoder::with_ip(64, head, target as u64, DecoderOptions::NONE);
        let mut instrs = Vec::new();
        let mut taken = 0usize;
        while taken < JMP_LEN {
            let insn = decoder.decode();
            if insn.is_invalid() {
                return Err(format!("undecodable instruction at {:#x}", target + taken));
            }
            taken += insn.len();
            instrs.push(insn);
        }

        let trampoline = sys::alloc_exec_near(target, TRAMPOLINE_CAP);
        if trampoline == 0 {
            return Err("trampoline allocation failed".to_owned());
        }
        let block = InstructionBlock::new(&instrs, trampoline as u64);
        let mut moved = BlockEncoder::encode(64, block, BlockEncoderOptions::NONE)
            .map_err(|e| format!("relocating stolen bytes: {e}"))?
            .code_buffer;
        moved.extend_from_slice(&abs_jmp(target + taken));
        if moved.len() > TRAMPOLINE_CAP {
            return Err("trampoline larger than reserved".to_owned());
        }
        if !sys::write_code(trampoline, &moved) {
            return Err("could not write trampoline".to_owned());
        }

        let stolen = head[..taken].to_vec();
        let mut patch = abs_jmp(detour).to_vec();
        patch.resize(taken, 0x90);
        if !sys::write_code(target, &patch) {
            return Err(format!("could not patch entry at {target:#x}"));
        }

        Ok(Hook {
            target,
            stolen,
            trampoline,
        })
    }

    pub fn trampoline(&self) -> usize {
        self.trampoline
    }

    /// # Safety
    ///
    /// No thread may be executing inside the overwritten prologue.
    pub unsafe fn remove(&self) {
        sys::write_code(self.target, &self.stolen);
    }
}

extern "system" fn selftest_detour() -> u32 {
    0x5678
}

pub fn self_test() -> String {
    // mov eax,0x1234; nop*9; ret; pad
    const STUB: [u8; 16] = [
        0xB8, 0x34, 0x12, 0x00, 0x00, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0xC3, 0x90,
    ];
    // SAFETY: a stub we author, in memory we allocate executable.
    unsafe {
        let stub = sys::alloc_exec(64);
        if stub == 0 {
            return "hook: self-test could not allocate stub".to_owned();
        }
        sys::write_code(stub, &STUB);

        let hook = match Hook::install(stub, selftest_detour as *const () as usize) {
            Ok(hook) => hook,
            Err(err) => return format!("hook: self-test install failed: {err}"),
        };
        let hooked: extern "system" fn() -> u32 = std::mem::transmute(stub);
        let original: extern "system" fn() -> u32 = std::mem::transmute(hook.trampoline());
        let (detoured, passthrough) = (hooked(), original());
        hook.remove();
        if detoured == 0x5678 && passthrough == 0x1234 {
            "hook: self-test ok".to_owned()
        } else {
            format!("hook: self-test wrong (detour {detoured:#x}, trampoline {passthrough:#x})")
        }
    }
}
