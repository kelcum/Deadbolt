// FFI over Discord Phoenix's own GPUI/Mana element builders, called at base+rva
// with their Win64 ABI (sret ptr in rcx). Element handles are fixed-size buffers.

use core::mem::transmute;

const PREF: usize = 0x140000000;

#[repr(C, align(16))]
pub struct Div([u8; 0x88]);

#[repr(C, align(16))]
pub struct Switch([u8; 0x248]);

// gpui SharedString: tag 0x18 marks a borrowed &'static str; ptr/len follow.
#[repr(C)]
pub struct SharedString {
    tag: u64,
    ptr: *const u8,
    len: usize,
}

impl SharedString {
    pub fn new(text: &'static str) -> SharedString {
        SharedString { tag: 0x18, ptr: text.as_ptr(), len: text.len() }
    }
}

pub struct Gpui {
    base: usize,
}

impl Gpui {
    pub fn new(base: usize) -> Gpui {
        Gpui { base }
    }

    fn at(&self, va: usize) -> usize {
        self.base + (va - PREF)
    }

    pub fn div(&self) -> Div {
        let mut d = Div([0u8; 0x88]);
        // SAFETY: calling Discord's div_new with its documented Win64 ABI.
        unsafe {
            let f: extern "C" fn(*mut u8, *const u8) -> *mut u8 = transmute(self.at(0x148457500));
            f(d.0.as_mut_ptr(), self.at(0x1532e51d0) as *const u8);
        }
        d
    }

    pub fn flex_col(&self, mut d: Div) -> Div {
        let mut out = Div([0u8; 0x88]);
        // SAFETY: div_flex_col(sret, self); copies the 0x88 handle self->sret.
        unsafe {
            let f: extern "C" fn(*mut u8, *mut u8) -> *mut u8 = transmute(self.at(0x148460490));
            f(out.0.as_mut_ptr(), d.0.as_mut_ptr());
        }
        out
    }

    pub fn text_block(&self, title: &SharedString, subtitle: &SharedString) -> Div {
        let mut out = Div([0u8; 0x88]);
        // SAFETY: text_block(sret, *const SharedString, *const SharedString).
        unsafe {
            let f: extern "C" fn(*mut u8, *const SharedString, *const SharedString) -> *mut u8 =
                transmute(self.at(0x14014b98b));
            f(out.0.as_mut_ptr(), title, subtitle);
        }
        out
    }

    pub fn child(&self, mut parent: Div, mut child: Div) -> Div {
        let mut out = Div([0u8; 0x88]);
        // SAFETY: div_child_div(sret, self, child); child is converted and pushed
        // into self's children, then self is copied to sret.
        unsafe {
            let f: extern "C" fn(*mut u8, *mut u8, *mut u8) -> *mut u8 =
                transmute(self.at(0x14842bc60));
            f(out.0.as_mut_ptr(), parent.0.as_mut_ptr(), child.0.as_mut_ptr());
        }
        out
    }

    pub fn switch(&self, id: &'static str, initial: bool) -> Switch {
        let mut s = Switch([0u8; 0x248]);
        // SAFETY: switch_new(sret, id_ptr, id_len, initial); fills the whole 0x248
        // Switch from its internal template plus the id we pass.
        unsafe {
            let f: extern "C" fn(*mut u8, *const u8, usize, u8) -> *mut u8 =
                transmute(self.at(0x148b8d766));
            f(s.0.as_mut_ptr(), id.as_ptr(), id.len(), initial as u8);
        }
        s
    }

    pub fn switch_div(&self, mut s: Switch) -> Div {
        let mut out = Div([0u8; 0x88]);
        // SAFETY: switch_into_div(sret, *mut Switch); wraps the Switch in a Div.
        unsafe {
            let f: extern "C" fn(*mut u8, *mut u8) -> *mut u8 = transmute(self.at(0x14015c1f1));
            f(out.0.as_mut_ptr(), s.0.as_mut_ptr());
        }
        out
    }

    pub fn into_any(&self, mut d: Div, sret: *mut u8) {
        // SAFETY: sret points at the 32-byte AnyElement slot handed to the hook.
        unsafe {
            let f: extern "C" fn(*mut u8, *mut u8) -> *mut u8 = transmute(self.at(0x148460650));
            f(sret, d.0.as_mut_ptr());
        }
    }
}
