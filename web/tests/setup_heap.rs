//! Setting a run up for the browser frees no large block. WebAssembly's heap never gives
//! memory back, so a grid-sized temporary freed during set-up leaves a hole that later arrays
//! may not fit: the threaded page then ran out of memory, during set-up, on grids its memory
//! line showed as fitting (Material::new's 16 bytes a node of f64 temporaries; the review of
//! 2026-11-29). Natively the peak counts showed nothing, since the temporaries were gone
//! before the wavefield came. This binary has a global allocator of its own that watches
//! large blocks, so it holds this one test alone.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use vibe_rations_web::setup;

/// Blocks at least this large are watched; set by the test.
static LARGE: AtomicUsize = AtomicUsize::new(usize::MAX);
/// The watched blocks alive, by address (0: a free slot).
static LIVE: [AtomicUsize; 256] = [const { AtomicUsize::new(0) }; 256];
/// Bytes of watched blocks freed (or moved by realloc), and blocks there was no slot for.
static FREED: AtomicUsize = AtomicUsize::new(0);
static UNWATCHED: AtomicUsize = AtomicUsize::new(0);

fn watch(p: *mut u8, size: usize) {
    if p.is_null() || size < LARGE.load(Ordering::SeqCst) {
        return;
    }
    let p = p as usize;
    if !LIVE.iter().any(|slot| {
        slot.compare_exchange(0, p, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }) {
        UNWATCHED.fetch_add(1, Ordering::SeqCst);
    }
}

fn unwatch(p: *mut u8, size: usize) {
    let p = p as usize;
    if let Some(slot) = LIVE.iter().find(|slot| slot.load(Ordering::SeqCst) == p) {
        slot.store(0, Ordering::SeqCst);
        FREED.fetch_add(size, Ordering::SeqCst);
    }
}

struct Watching;

unsafe impl GlobalAlloc for Watching {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        watch(p, l.size());
        p
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc_zeroed(l) };
        watch(p, l.size());
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        unwatch(p, l.size());
        unsafe { System.dealloc(p, l) };
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        let q = unsafe { System.realloc(p, l, new) };
        if !q.is_null() {
            // A block that grows may move, leaving its old place free.
            unwatch(p, l.size());
            watch(q, new);
        }
        q
    }
}

#[global_allocator]
static ALLOCATOR: Watching = Watching;

/// A run with layers, a sphere, a free surface, absorbing layers all round and receivers:
/// every part of set-up that makes arrays.
const CONFIG: &str = r#"
[grid]
points = [90, 80, 60]
spacing = 10.0
[time]
duration = 0.05
[boundary]
pml_width = 8
[[model.layer]]
top = 0.0
vp = 2000.0
vs = 1000.0
rho = 2000.0
[[model.layer]]
top = 300.0
vp = 3000.0
vs = 1700.0
rho = 2300.0
[[model.sphere]]
center = [450.0, 400.0, 400.0]
radius = 80.0
vp = 2500.0
vs = 1400.0
rho = 2200.0
[[source]]
position = [450.0, 400.0, 100.0]
explosion = 1e12
wavelet = { kind = "ricker", frequency = 15.0 }
[receivers]
components = ["vx", "vz", "p"]
[[receivers.line]]
from = [100.0, 400.0, 0.0]
to = [800.0, 400.0, 0.0]
count = 71
"#;

#[test]
fn setting_up_frees_no_block_the_size_of_the_grid() {
    // A quarter of one array on the grid's nodes: the grid's arrays and any temporary like
    // them are watched, the absorbing layers' slabs and the traces aren't.
    let nodes = 90 * 80 * 60;
    LARGE.store(nodes, Ordering::SeqCst);
    let view = setup(CONFIG, &[]).unwrap();
    let freed = FREED.load(Ordering::SeqCst);
    let live = LIVE
        .iter()
        .filter(|s| s.load(Ordering::SeqCst) != 0)
        .count();
    LARGE.store(usize::MAX, Ordering::SeqCst);
    assert_eq!(
        UNWATCHED.load(Ordering::SeqCst),
        0,
        "more large blocks than slots"
    );
    // The model's three arrays, the material's eight and the wavefield's nine, at least.
    assert!(
        live >= 20,
        "{live} large blocks alive: the check watches the wrong size"
    );
    assert_eq!(
        freed,
        0,
        "set-up freed {freed} bytes in blocks of at least {} bytes ({:.2} of the grid's \
         arrays of f32)",
        nodes,
        freed as f64 / (4 * nodes) as f64
    );
    drop(view);
}
