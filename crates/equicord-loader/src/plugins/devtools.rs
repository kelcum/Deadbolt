// Discord staff-gates devtools. On Ctrl+Shift+I we flip the real devtools flag
// (bit 0 of byte 5 of the settings record) so its own close and pop-out controls
// keep working. The four code sites are resolved at runtime by signature scan;
// the byte shapes are build gb71ec80 anchors, re-derive if a scan ever misses.

use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use crate::plugins::{Dev, Plugin};
use crate::utils::hook::Hook;
use crate::utils::image::Image;

pub static PLUGIN: Plugin = define_plugin! {
    name: "DevTools",
    description: "Toggle Phoenix's developer tools with Ctrl+Shift+I.",
    authors: &[Dev { name: "thororen", id: 848339671629299742 }],
    tags: &["Developers"],
    enabled_by_default: true,
};

#[link(name = "kernel32")]
extern "system" {
    fn SetEnvironmentVariableW(name: *const u16, value: *const u16) -> i32;
    fn GetCurrentProcessId() -> u32;
}

#[link(name = "user32")]
extern "system" {
    fn GetAsyncKeyState(key: i32) -> i16;
    fn GetForegroundWindow() -> *mut c_void;
    fn GetWindowThreadProcessId(wnd: *mut c_void, pid: *mut u32) -> u32;
}

// Render-gate chain: call readiness; test al,al; je render-gate; set rcx; call
// bitfield-getter; bt rax,0x28. One masked scan yields readiness, the render-gate
// je, and the bitfield getter. The bt bit index and the 74/84 shapes are the
// build gb71ec80 anchors.
const RENDER_CHAIN: &[u8] = &[
    0xE8, 0, 0, 0, 0, 0x84, 0xC0, 0x74, 0, 0, 0, 0, 0xE8, 0, 0, 0, 0, 0x48, 0x0F, 0xBA, 0xE0, 0x28,
];
const RENDER_CHAIN_MASK: &[bool] = &[
    true, false, false, false, false, true, true, true, false, false, false, false, true, false,
    false, false, false, true, true, true, true, true,
];

static PENDING: AtomicBool = AtomicBool::new(false);
static BITS_TRAMP: AtomicUsize = AtomicUsize::new(0);
static RESOLVE: AtomicUsize = AtomicUsize::new(0);

extern "system" fn bitfield_detour(settings: *mut c_void) -> u64 {
    if PENDING.swap(false, Ordering::Relaxed) {
        let resolve: extern "system" fn(*mut c_void) -> *mut u8 =
            unsafe { std::mem::transmute(RESOLVE.load(Ordering::Relaxed)) };
        let record = resolve(settings);
        if !record.is_null() {
            // SAFETY: byte 5 of the settings record holds the devtools flag in bit 0;
            // the resolver returned a valid record, so the field is mapped.
            unsafe { *record.add(5) ^= 1 };
        }
    }
    let orig: extern "system" fn(*mut c_void) -> u64 =
        unsafe { std::mem::transmute(BITS_TRAMP.load(Ordering::Relaxed)) };
    orig(settings)
}

fn foreground_is_ours() -> bool {
    let mut pid = 0u32;
    // SAFETY: GetForegroundWindow may return null; GetWindowThreadProcessId tolerates it.
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
        pid == GetCurrentProcessId()
    }
}

pub fn enable(image: &Image) -> String {
    let name: Vec<u16> =
        OsStr::new("DISCORD_DESKTOP_DEVTOOLS_OPEN").encode_wide().chain(std::iter::once(0)).collect();
    let one: Vec<u16> = OsStr::new("1").encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: two null-terminated UTF-16 strings.
    unsafe { SetEnvironmentVariableW(name.as_ptr(), one.as_ptr()) };

    let chain = image.find_masked(RENDER_CHAIN, RENDER_CHAIN_MASK);
    let [base] = chain.as_slice() else {
        return format!("devtools: render-gate signature not unique ({} matches)", chain.len());
    };
    let base = *base;
    let readiness = (base + 5).wrapping_add(image.read_i32(base + 1) as usize);
    let render_je = base + 7;
    let getter = (base + 17).wrapping_add(image.read_i32(base + 13) as usize);

    let mut status = String::from("devtools: Ctrl+Shift+I toggles devtools");

    if (image.read_i32(render_je) as u32) & 0xFFFF == 0x0F74 {
        // SAFETY: replacing the readiness je rel8 with two NOPs in the image's code.
        unsafe { image.write(render_je, &[0x90, 0x90]) };
    } else {
        status.push_str("; render je guard mismatch, left unpatched");
    }

    // Popout teardown branch: the readiness `jne` skips the window close when the
    // staff gate passes. Of all test-al/jne sites, keep the one whose preceding
    // call (an optional nop apart) targets readiness, then flip it to jmp.
    let mut popout: Vec<usize> = Vec::new();
    for test in image.find(&[0x84, 0xC0, 0x75]) {
        if test < image.base + 6 {
            continue;
        }
        let near = test - 5;
        let far = test - 6;
        let hit = ((image.read_i32(near) as u32 & 0xFF) == 0xE8
            && (near + 5).wrapping_add(image.read_i32(near + 1) as usize) == readiness)
            || ((image.read_i32(test - 1) as u32 & 0xFF) == 0x90
                && (image.read_i32(far) as u32 & 0xFF) == 0xE8
                && (far + 5).wrapping_add(image.read_i32(far + 1) as usize) == readiness);
        if hit {
            popout.push(test + 2);
        }
    }
    match popout.as_slice() {
        [jne] => {
            let jne = *jne;
            let window = image.read_i32(jne - 2) as u32;
            if window & 0xFFFF == 0xC084 && (window >> 16) & 0xFF == 0x75 {
                // SAFETY: flipping the jne opcode to jmp (rel8 unchanged) in the image's code.
                unsafe { image.write(jne, &[0xEB]) };
            } else {
                status.push_str("; popout jne guard mismatch, left unpatched");
            }
        }
        [] => status.push_str("; popout jne site not found, left unpatched"),
        many => {
            status.push_str(&format!("; popout jne ambiguous ({} sites), left unpatched", many.len()))
        }
    }

    // Record resolver: the first `call rel32; test rax,rax` in the getter prologue.
    let mut resolver = None;
    for off in 0..0x30 {
        let a = getter + off;
        if (image.read_i32(a) as u32 & 0xFF) == 0xE8
            && (image.read_i32(a + 5) as u32 & 0x00FF_FFFF) == 0x00C0_8548
        {
            resolver = Some((a + 5).wrapping_add(image.read_i32(a + 1) as usize));
            break;
        }
    }
    let Some(resolver) = resolver else {
        return format!("{status}; record resolver not found, getter left unhooked");
    };
    RESOLVE.store(resolver, Ordering::Relaxed);

    // SAFETY: a wrapper over the settings getter; the detour matches its ABI.
    match unsafe { Hook::install(getter, bitfield_detour as *const () as usize) } {
        Ok(hook) => BITS_TRAMP.store(hook.trampoline(), Ordering::Relaxed),
        Err(err) => return format!("{status}; getter hook failed: {err}"),
    }

    std::thread::spawn(|| {
        let down = |k| unsafe { GetAsyncKeyState(k) as u16 & 0x8000 != 0 };
        let mut prev = false;
        loop {
            std::thread::sleep(Duration::from_millis(40));
            let i = down(0x49);
            if i && !prev && down(0x11) && down(0x10) && foreground_is_ours() && PLUGIN.enabled() {
                PENDING.store(true, Ordering::Relaxed);
            }
            prev = i;
        }
    });

    status
}
