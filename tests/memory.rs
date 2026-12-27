//! What the Hessian's runs say they hold at most (`Product::memory_bytes`,
//! `Block::memory_bytes`), against what they allocate: a global allocator here counts the
//! bytes the heap holds and the most it held, so each count is held to the run itself, on the
//! CPU and on the GPU's kernels run by the CPU ([`Host`]), whose device memory is on the heap
//! too and is taken out. Runs, gradients and inversions have plans their tests hold exact
//! against the arrays they hold; the Hessian's figures have no plan, and drifted unseen.
//!
//! One test, its cases one after another: the heap is the process's, so nothing else may run
//! beside them.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::Result;
use vibe_rations::born::Change;
use vibe_rations::config::Config;
use vibe_rations::cuda::{Args, Device, Host, Kernel};
use vibe_rations::gradient::{balancing_weights, l2_misfit};
use vibe_rations::model::Model;
use vibe_rations::receiver::Receivers;
use vibe_rations::simulation::Simulation;

/// Bytes the heap holds, device memory a [`Counted`] device holds among them, and the most the
/// heap held besides the device's since [`start`].
static HELD: AtomicUsize = AtomicUsize::new(0);
static DEVICE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

struct Counting;

impl Counting {
    fn held(change: isize) {
        let now = if change >= 0 {
            HELD.fetch_add(change as usize, Ordering::SeqCst) + change as usize
        } else {
            HELD.fetch_sub(change.unsigned_abs(), Ordering::SeqCst) - change.unsigned_abs()
        };
        PEAK.fetch_max(
            now.saturating_sub(DEVICE.load(Ordering::SeqCst)),
            Ordering::SeqCst,
        );
    }
}

// SAFETY: every call goes to the system's allocator as it came; the counts are atomics.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract, passed on.
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            Self::held(layout.size() as isize);
        }
        p
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // SAFETY: as above.
        let p = unsafe { System.alloc_zeroed(layout) };
        if !p.is_null() {
            Self::held(layout.size() as isize);
        }
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        // SAFETY: as above.
        unsafe { System.dealloc(p, layout) };
        Self::held(-(layout.size() as isize));
    }

    unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: as above.
        let q = unsafe { System.realloc(p, layout, size) };
        if !q.is_null() {
            Self::held(size as isize - layout.size() as isize);
        }
        q
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// The heap besides the device's now, from which the peak counts afresh.
fn start() -> usize {
    let now = HELD
        .load(Ordering::SeqCst)
        .saturating_sub(DEVICE.load(Ordering::SeqCst));
    PEAK.store(now, Ordering::SeqCst);
    now
}

/// The kernels on the CPU, their device memory counted as it is allocated (before it is, so
/// that the heap never holds it uncounted) and forgotten once the device has freed it.
struct Counted {
    host: Option<Host>,
    bytes: usize,
}

impl Counted {
    fn new() -> Self {
        Self {
            host: Some(Host::build().expect("the kernels build with the system's C compiler")),
            bytes: 0,
        }
    }
}

impl Counted {
    fn host(&mut self) -> &mut Host {
        self.host.as_mut().expect("a device in use")
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        // The host's memory first, so that the heap never holds it uncounted.
        drop(self.host.take());
        DEVICE.fetch_sub(self.bytes, Ordering::SeqCst);
    }
}

impl Device for Counted {
    fn name(&self) -> String {
        self.host.as_ref().map_or_else(String::new, Host::name)
    }

    fn prepare(&mut self, half_length: usize, mechanisms: usize) -> Result<()> {
        self.host().prepare(half_length, mechanisms)
    }

    fn free_bytes(&mut self) -> Result<Option<usize>> {
        self.host().free_bytes()
    }

    fn alloc(&mut self, bytes: usize) -> Result<u64> {
        // The host allocates whole eight-byte words, one at least.
        let words = 8 * bytes.div_ceil(8).max(1);
        DEVICE.fetch_add(words, Ordering::SeqCst);
        self.bytes += words;
        self.host().alloc(bytes)
    }

    fn upload(&mut self, to: u64, data: &[u8]) -> Result<()> {
        self.host().upload(to, data)
    }

    fn download(&mut self, from: u64, out: &mut [u8]) -> Result<()> {
        self.host().download(from, out)
    }

    fn launch(
        &mut self,
        kernel: Kernel,
        grid: [u32; 3],
        block: [u32; 3],
        args: &Args,
    ) -> Result<()> {
        self.host().launch(kernel, grid, block, args)
    }

    fn wait(&mut self) -> Result<()> {
        self.host().wait()
    }
}

/// Water over rock under a free surface, a sphere in the rock, absorbing layers at the sides
/// and the bottom; with `quality` the media attenuate, each its own.
fn config(quality: bool) -> String {
    let q = |qp: f64, qs: f64| {
        if quality {
            format!("qp = {qp:?}\n")
                + &if qs > 0.0 {
                    format!("qs = {qs:?}\n")
                } else {
                    String::new()
                }
        } else {
            String::new()
        }
    };
    format!(
        r#"
        [grid]
        points = [40, 36, 30]
        spacing = [10.0, 10.0, 10.0]
        [time]
        duration = 0.15
        [boundary]
        pml_width = 8
        [scheme]
        optimised_for = 4.0
        [output]
        record_every = 3
        [[model.layer]]
        top = 0.0
        vp = 1500.0
        vs = 0.0
        rho = 1000.0
        {}
        [[model.layer]]
        top = 41.0
        vp = 2400.0
        vs = 1200.0
        rho = 2100.0
        {}
        [[model.sphere]]
        center = [200.0, 180.0, 170.0]
        radius = 40.0
        vp = 2700.0
        vs = 1450.0
        rho = 2200.0
        {}
        [[source]]
        position = [150.0, 180.0, 60.0]
        force = [3e8, 0.0, 1e9]
        wavelet = {{ kind = "ricker", frequency = 20.0 }}
        [receivers]
        components = ["vx", "vz", "p"]
        [[receivers.line]]
        from = [120.0, 180.0, 50.0]
        to = [280.0, 180.0, 50.0]
        count = 9
        {}
        "#,
        q(400.0, 0.0),
        q(80.0, 40.0),
        q(50.0, 25.0),
        if quality {
            "[attenuation]\nband = [0.5, 60.0]"
        } else {
            ""
        },
    )
}

/// A configuration whose time step and layers are pinned at its own model's, its observed
/// traces those of the model with the sphere slower, and the L2 misfit against them.
struct Case {
    cfg: Config,
    model: Model,
    observed: Vec<Vec<f32>>,
    weights: Vec<f64>,
}

impl Case {
    fn new(quality: bool) -> Self {
        let base = std::path::Path::new(".");
        let text = config(quality);
        let mut cfg = Config::from_toml(&text).unwrap();
        let model = Model::from_config(Simulation::grid(&cfg).unwrap(), &cfg.model, base).unwrap();
        let dt = Simulation::with_model(&cfg, model.clone())
            .unwrap()
            .solver
            .dt();
        cfg.time.dt = Some(dt);
        cfg.time.courant = None;
        cfg.boundary.pml_vp_max.get_or_insert(model.vp_range()[1]);
        let mut truth = Config::from_toml(&text.replace("vp = 2700.0", "vp = 2550.0")).unwrap();
        (truth.time, truth.boundary) = (cfg.time.clone(), cfg.boundary.clone());
        let mut observed = Simulation::new(&truth, base).unwrap();
        observed.run(None, false).unwrap();
        let observed = observed.receivers;
        let weights = balancing_weights(&observed.traces, &observed.components);
        Self {
            cfg,
            model,
            observed: observed.traces,
            weights,
        }
    }

    fn misfit(&self, r: &Receivers) -> Result<(f64, Vec<Vec<f32>>)> {
        l2_misfit(&r.traces, &self.observed, &self.weights)
    }

    fn curvature(&self, d: &[Vec<f32>]) -> Result<Vec<Vec<f32>>> {
        Ok(d.iter()
            .zip(&self.weights)
            .map(|(d, &w)| d.iter().map(|&x| (w * x as f64) as f32).collect())
            .collect())
    }

    /// Two nodes in the rock beside the sphere and one in it.
    fn nodes(&self) -> Vec<usize> {
        let g = self.model.grid;
        [[18, 18, 12], [19, 18, 12], [20, 18, 17]]
            .iter()
            .map(|&[i, j, k]| g.interior_idx(i, j, k))
            .collect()
    }

    /// vp changed at one node of the sphere, and where the media attenuate 1/Qs there too.
    fn change(&self, quality: bool) -> Change {
        let g = self.model.grid;
        let node = g.interior_idx(20, 18, 17);
        let mut speeds = [(); 3].map(|_| vec![0.0; g.interior_len()]);
        speeds[0][node] = 100.0;
        let change = Change::from_velocities(&self.model, speeds.each_ref().map(Vec::as_slice));
        if !quality {
            return change;
        }
        let mut losses = [(); 2].map(|_| vec![0.0; g.interior_len()]);
        losses[1][node] = 0.01;
        change.with_losses(losses)
    }

    /// The most the heap held, the device's taken out, from before the simulation was set
    /// up until `run` returned, and what `run` said it held.
    fn measure(&self, run: impl FnOnce(&mut Simulation) -> usize) -> (usize, usize) {
        let base = start();
        let mut sim = Simulation::with_model(&self.cfg, self.model.clone()).unwrap();
        let claimed = run(&mut sim);
        drop(sim);
        (PEAK.load(Ordering::SeqCst) - base, claimed)
    }
}

/// Each count within 3% of what its run held at most, where one run decides it: the arrays
/// a count leaves out are small beside the grid's (the traces' vectors, the receivers'
/// operators, the chain rule's scratch), and one that left out or doubled a grid-sized array
/// would be off by a tenth or more on these grids. With two nodes the gradient run decides
/// a block's count whatever runs at once; five nodes' columns all at once, each in a thread,
/// decide it. Those count each column at its own peak, a bound: elastic, a column's Born run
/// is about its peak throughout (the bound 1.054 times what was held), but with Q its peak
/// is its assembly's moment, its sums spread over the grid and what the gain of the
/// gradient's sums makes of them, which 25 columns stepping together don't reach at once
/// (1.62 times, a Born run being 0.63 of its column's peak). Before 27 Dec 2026 the GPU's
/// counts left out the adjoint run's set-up (0.54 to 0.81 of what they held), the CPU's a
/// second wavefield as a checkpoint was restored (0.965 to 0.982), and five nodes' columns
/// counted 2.06 and 2.75 times what they held.
#[test]
fn the_hessians_runs_hold_what_they_say() {
    let mut failed = Vec::new();
    for quality in [false, true] {
        let case = Case::new(quality);
        let medium = if quality { "with Q" } else { "elastic" };
        let nodes = case.nodes();
        let mut check = |what: String, (held, claimed): (usize, usize), most: f64| {
            let ratio = claimed as f64 / held as f64;
            eprintln!("{what}: claimed {claimed} B, held {held} B, {ratio:.3}");
            if !(0.97..=most).contains(&ratio) {
                failed.push(format!("{what}: {ratio:.3}"));
            }
        };
        let g = case.model.grid;
        let many: Vec<usize> = (0..5).map(|i| g.interior_idx(16 + i, 18, 12)).collect();
        let side = many.len() * if quality { 5 } else { 3 };
        let threads = rayon::ThreadPoolBuilder::new()
            .num_threads(side)
            .build()
            .unwrap();
        check(
            format!("block on the CPU, {medium}, {side} columns at once"),
            case.measure(|sim| {
                threads.install(|| {
                    let b = vibe_rations::hessian::hessian_block(
                        sim,
                        &many,
                        |r| case.misfit(r),
                        |d| case.curvature(d),
                        None,
                        side,
                    )
                    .unwrap();
                    b.memory_bytes
                })
            }),
            if quality { 1.75 } else { 1.1 },
        );
        check(
            format!("product on the CPU, {medium}"),
            case.measure(|sim| {
                let change = case.change(quality);
                let p = vibe_rations::hessian::hessian_product(
                    sim,
                    &change,
                    |r| case.misfit(r),
                    |d| case.curvature(d),
                    None,
                )
                .unwrap();
                p.memory_bytes
            }),
            1.03,
        );
        for at_once in [1, 2] {
            check(
                format!("block on the CPU, {medium}, {at_once} at once"),
                case.measure(|sim| {
                    let b = vibe_rations::hessian::hessian_block(
                        sim,
                        &nodes,
                        |r| case.misfit(r),
                        |d| case.curvature(d),
                        None,
                        at_once,
                    )
                    .unwrap();
                    b.memory_bytes
                }),
                1.03,
            );
        }
        check(
            format!("product on the kernels, {medium}"),
            case.measure(|sim| {
                let change = case.change(quality);
                let p = vibe_rations::cuda::hessian_product(
                    sim,
                    &change,
                    |r| case.misfit(r),
                    |d| case.curvature(d),
                    None,
                    Counted::new(),
                )
                .unwrap();
                p.memory_bytes
            }),
            1.03,
        );
        check(
            format!("block on the kernels, {medium}"),
            case.measure(|sim| {
                let b = vibe_rations::cuda::hessian_block(
                    sim,
                    &nodes,
                    |r| case.misfit(r),
                    |d| case.curvature(d),
                    None,
                    Counted::new(),
                )
                .unwrap();
                b.memory_bytes
            }),
            1.03,
        );
    }
    assert!(failed.is_empty(), "counts off: {failed:?}");
}
