use super::locate::OUTSIDE_DIRECT_AND_SLOT_CALLS;
use crate::utils::image::{Image, Survivors, choose};
use crate::utils::ops::{self, Op};

pub(crate) fn locate_drop_slow(image: &Image, make_mut: usize) -> Result<usize, String> {
    let targets = image
        .callees(make_mut, OUTSIDE_DIRECT_AND_SLOT_CALLS)
        .into_iter()
        .filter(|&at| {
            image.function_bounds(at).is_some_and(|(start, end)| {
                (0x30..0x80).contains(&(end - start))
                    && !image.callees(at, OUTSIDE_DIRECT_AND_SLOT_CALLS).is_empty()
                    && ops::code(image, start, end).iter().any(|insn| insn.op == Op::Return)
            })
        });
    choose(targets, Survivors::Agree, Ok).named("Leyline Rc drop_slow")
}

#[test]
fn profile_tabs_release_a_shared_box_on_its_last_reference() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static DROPS: AtomicUsize = AtomicUsize::new(0);
    extern "C-unwind" fn release(_: *mut usize) {
        DROPS.fetch_add(1, Ordering::Relaxed);
    }
    let mut strong = 2usize;
    let node = (&raw mut strong) as usize;
    let slow = release as *const () as usize;
    // SAFETY: the test substitutes the count and a callback that never reads the payload.
    unsafe {
        drop_node(slow, node);
        assert_eq!(strong, 1);
        assert_eq!(DROPS.load(Ordering::Relaxed), 0);
        drop_node(slow, node);
    }
    assert_eq!(strong, 0);
    assert_eq!(DROPS.load(Ordering::Relaxed), 1);
}

pub(crate) unsafe fn drop_node(drop_slow: usize, mut node: usize) {
    if node == 0 {
        return;
    }
    // SAFETY: `node` is an owned leyline `Rc` box whose strong count sits at offset 0; when it reaches 0,
    // `drop_slow(&mut node)` runs its drop glue and releases the box.
    unsafe {
        let strong = node as *mut usize;
        let next = strong.read().saturating_sub(1);
        strong.write(next);
        if next == 0 {
            let slow: extern "C-unwind" fn(*mut usize) = std::mem::transmute(drop_slow);
            slow(&mut node);
        }
    }
}
