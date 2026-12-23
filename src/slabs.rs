//! A run split along x into slabs, each a solver of its own over its nodes alone, stepped side
//! by side with the halos across the cuts swapped between the half steps: the first step to
//! splitting one model over several GPUs or machines (domain decomposition). Here the slabs
//! are threads of one process on the CPU and the run is a forward one (`run --slabs`); its
//! traces and its wavefield are the undivided run's bit for bit.
//!
//! Why to the bit: a node's update reads its neighbours up to the stencil's half-length L
//! away, which near a cut lie in the next slab. Each slab's arrays are padded by a halo L
//! nodes wide, as the whole grid's are, and after each half step the halo across a cut is
//! filled with the neighbour's values there: after the velocities' half vx, vy and vz, which
//! the stress update differentiates along x, and after the stresses' half σxx, σxy and σxz,
//! the velocity update's. Nothing else is read across a cut. Everything else a node's update
//! uses is the whole grid's at that node: its material (the means at a slab's last plane take
//! the next slab's first, [`Material::of_first`]), the layers' profiles and the sponge's
//! factors, which depend only on the depth into a layer ([`Solver::slab`]), and the
//! arithmetic, which is the same however the nodes are split ([`crate::solver`]).
//!
//! Receivers may sit anywhere: each reads with the whole grid's weights ([`Sampling`]), each
//! term from the slab that holds its node, summed in the same order. Sources must sit in one
//! slab, at least L nodes from a cut, where a slab's weights are the whole grid's; the cuts
//! are chosen to leave them so. A split run writes no snapshots yet.

use std::ops::Range;
use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Result, bail, ensure};
use rayon::prelude::*;

use crate::config::Config;
use crate::cpml::layer_widths;
use crate::grid::Grid;
use crate::model::{Files, Model};
use crate::receiver::Receivers;
use crate::simulation::{self, Prepared, RunInfo, Simulation, human_time};
use crate::solver::{Field, Material, Sampling, Solver};
use crate::source::Source;
use crate::speed::{self, Speed};

/// The fields the stress update differentiates along x: swapped after the velocities' half.
const VELOCITIES: [Field; 3] = [Field::Vx, Field::Vy, Field::Vz];

/// The fields the velocity update differentiates along x: swapped after the stresses' half.
const STRESSES: [Field; 3] = [Field::Sxx, Field::Sxy, Field::Sxz];

/// One slab: a solver over some of the whole grid's nodes along x, and the sources in it.
pub struct Slab {
    /// Its first node along x in the whole grid.
    start: usize,
    pub solver: Solver,
    /// The sources in it, on its own nodes.
    sources: Vec<Source>,
}

impl Slab {
    /// The whole grid's nodes along x it holds.
    pub fn nodes(&self) -> Range<usize> {
        self.start..self.start + self.solver.grid().n[0]
    }

    /// Bytes it holds: its solver's and its sources' pre-warped series.
    pub fn memory_bytes(&self) -> usize {
        let series: usize = self
            .sources
            .iter()
            .map(|s| s.series.as_ref().map_or(0, Vec::len))
            .sum();
        self.solver.memory_bytes() + 8 * series
    }
}

/// A run split along x into slabs ([`crate::slabs`]).
pub struct Split {
    slabs: Vec<Slab>,
    /// The whole grid.
    grid: Grid,
    /// The run's receivers as an undivided run has them, their operators on the whole grid's
    /// padded indices.
    pub receivers: Receivers,
    /// Where each term of each receiver's operator reads, as [`Receivers::ops`] holds them:
    /// the slab, and the padded index in it.
    places: Vec<Vec<Vec<(usize, usize)>>>,
    /// Steps to take.
    pub steps: usize,
    /// Record the receivers every this many steps.
    pub record_every: usize,
    pub info: RunInfo,
    finished: bool,
}

impl Split {
    /// Sets up the run `cfg` describes, split into `count` slabs of about the same width,
    /// with cuts moved as little as keeps the sources clear of them ([`Split::with_cuts`]);
    /// `base` is the directory relative paths in the configuration start from.
    pub fn new(cfg: &Config, base: &Path, count: usize) -> Result<Self> {
        let clock = speed::clock();
        let model = Model::from_files(Simulation::grid(cfg)?, &cfg.model, Files::Dir(base))?;
        let mut split = Self::set_up(cfg, model, Cuts::Count(count))?;
        split.info.setup_seconds = speed::since(clock);
        Ok(split)
    }

    /// Sets up the run `cfg` describes, split at `cuts`, the first node along x of each slab
    /// but the first, in order: each slab at least as wide as the halo, the absorbing layers
    /// along x whole in the first and last, and every source at least the halo's width from
    /// a cut.
    pub fn with_cuts(cfg: &Config, base: &Path, cuts: &[usize]) -> Result<Self> {
        let clock = speed::clock();
        let model = Model::from_files(Simulation::grid(cfg)?, &cfg.model, Files::Dir(base))?;
        let mut split = Self::set_up(cfg, model, Cuts::At(cuts.to_vec()))?;
        split.info.setup_seconds = speed::since(clock);
        Ok(split)
    }

    fn set_up(cfg: &Config, model: Model, cuts: Cuts) -> Result<Self> {
        let p = Prepared::new(cfg, &model)?;
        let grid = model.grid;
        let nx = grid.n[0];
        let halo = grid.halos()[0];
        let layers = layer_widths(&grid, p.pml_width, p.free_surface)[0];
        let source_x: Vec<f64> = p.sources.iter().map(|(s, _)| s.point[0]).collect();
        let rules = Rules {
            nx,
            halo,
            layers,
            sources: &source_x,
        };
        let cuts = match cuts {
            Cuts::Count(count) => rules.choose(count)?,
            Cuts::At(cuts) => cuts,
        };
        rules.check(&cuts)?;

        let starts: Vec<usize> = std::iter::once(0).chain(cuts.iter().copied()).collect();
        let ends: Vec<usize> = cuts.iter().copied().chain(std::iter::once(nx)).collect();
        let last = starts.len() - 1;
        let slabs = starts
            .iter()
            .zip(&ends)
            .enumerate()
            .map(|(s, (&start, &end))| {
                // The material at its last plane averages with the next slab's first.
                let window = model.window(start..(end + 1).min(nx));
                let material =
                    Material::of_first(&window, p.dt, end - start, p.mechanisms.as_ref())?;
                let own = if end < nx {
                    window.window(0..end - start)
                } else {
                    window
                };
                let solver = p.finish_solver(Solver::slab(
                    own,
                    material,
                    p.dt,
                    p.pml_width,
                    p.free_surface,
                    &p.pml,
                    [s == 0, s == last],
                ));
                let sources = (0..p.sources.len())
                    .filter(|&i| owner(&starts, source_x[i]) == s)
                    .map(|i| {
                        let [x, y, z] = p.sources[i].0.point;
                        p.source(&solver, i, [x - start as f64, y, z])
                    })
                    .collect();
                Ok(Slab {
                    start,
                    solver,
                    sources,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        drop(model);

        let sampling = Sampling {
            grid,
            stencil: &p.stencil,
            free_surface: p.free_surface,
            surface_slope: p.surface_slope,
        };
        let receivers = Receivers::on(
            sampling,
            p.receivers.clone(),
            p.components.clone(),
            p.samples,
        );
        let widths: Vec<usize> = slabs.iter().map(|s| s.solver.grid().padded()[0]).collect();
        let place = |i: usize| -> (usize, usize) {
            let px = grid.padded()[0];
            let (at, row) = (i % px, i / px);
            let x = at - halo;
            let s = owner(&starts, x as f64);
            (s, row * widths[s] + halo + x - starts[s])
        };
        let places = receivers
            .ops
            .iter()
            .map(|ops| {
                ops.iter()
                    .map(|op| op.terms.iter().map(|&(_, i, _)| place(i)).collect())
                    .collect()
            })
            .collect();

        let mut info = p.info;
        info.slabs = Some(
            slabs
                .iter()
                .map(|s| [s.start, s.solver.grid().n[0]])
                .collect(),
        );
        if info.snapshots > 0 {
            info.warnings
                .push("a run split into slabs writes no snapshots yet".into());
            info.snapshots = 0;
        }
        Ok(Self {
            slabs,
            grid,
            receivers,
            places,
            steps: p.steps,
            record_every: p.record_every,
            info,
            finished: false,
        })
    }

    /// The slabs, in order along x.
    pub fn slabs(&self) -> &[Slab] {
        &self.slabs
    }

    /// Steps taken.
    pub fn step_count(&self) -> usize {
        self.slabs[0].solver.step
    }

    /// Advances every slab one step, with the sources, swapping the halos between the halves.
    pub fn step(&mut self) {
        let n = self.step_count();
        self.slabs.par_iter_mut().for_each(|slab| {
            let sources = &slab.sources;
            slab.solver.step_velocity_with(|f, t| {
                for s in sources.iter().filter(|s| s.is_force()) {
                    s.inject(f, n, t);
                }
            });
        });
        swap_halos(&mut self.slabs, &VELOCITIES);
        self.slabs.par_iter_mut().for_each(|slab| {
            let sources = &slab.sources;
            slab.solver.step_stress_with(|f, t| {
                for s in sources.iter().filter(|s| !s.is_force()) {
                    s.inject(f, n, t);
                }
            });
        });
        swap_halos(&mut self.slabs, &STRESSES);
    }

    /// Advances one step and records the receivers if this step is one to record.
    pub fn advance(&mut self) {
        let n = self.step_count();
        self.step();
        if n.is_multiple_of(self.record_every) {
            self.record();
        }
    }

    /// Records the receivers' next sample, each term of each from its slab.
    fn record(&mut self) {
        let slabs = &self.slabs;
        let mut places = self.places.iter().flatten();
        let mut values = Vec::new();
        self.receivers.record_with(|op| {
            let at = places.next().expect("a place for every operator");
            values.clear();
            values.extend(
                op.terms
                    .iter()
                    .zip(at)
                    .map(|(&(f, _, _), &(s, i))| slabs[s].solver.fields.get(f)[i]),
            );
            op.weigh(&values)
        });
    }

    /// Steps still to take.
    pub fn remaining(&self) -> usize {
        self.steps.saturating_sub(self.step_count())
    }

    /// The largest particle-velocity component anywhere, or infinity if any is not finite.
    pub fn peak_velocity(&self) -> f32 {
        self.slabs
            .iter()
            .map(|s| s.solver.peak_velocity())
            .fold(0.0, f32::max)
    }

    /// Runs every step, reporting progress on stderr if `progress`, and un-warps the traces
    /// and records its speed as [`Simulation::run`] does.
    pub fn run(&mut self, progress: bool) -> Result<()> {
        let clock = speed::clock();
        let start = progress.then(Instant::now);
        let mut last_report = start;
        let cells = self.grid.interior_len() as f64;
        while self.remaining() > 0 {
            self.advance();
            let done = self.step_count();
            let now = start.map(|_| Instant::now());
            let report = match (now, last_report) {
                (Some(now), Some(last)) => {
                    now - last >= Duration::from_secs(2) || done == self.steps
                }
                _ => false,
            };
            if report || done.is_multiple_of(100) || done == self.steps {
                let peak = self.peak_velocity();
                if !peak.is_finite() {
                    bail!(
                        "the wavefield blew up by step {done}; check the model, or lower dt or courant"
                    );
                }
                if let (true, Some(now), Some(start)) = (report, now, start) {
                    last_report = Some(now);
                    let elapsed = (now - start).as_secs_f64();
                    let eta = elapsed / done as f64 * (self.steps - done) as f64;
                    eprintln!(
                        "step {done:>6}/{}  t {:.4} s  peak |v| {peak:.3e} m/s  {:.0} Mcells/s  {} left",
                        self.steps,
                        done as f64 * self.info.dt,
                        cells * done as f64 / elapsed / 1e6,
                        human_time(eta),
                    );
                }
            }
        }
        // Timed to the last step, as a whole run is, over the whole grid's interior.
        if let Some(seconds) = speed::since(clock) {
            let updates = self.grid.interior_len() as u64 * self.steps as u64;
            self.info.speed = Some(Speed::new(seconds, updates, 1.0));
        }
        self.finish();
        Ok(())
    }

    /// After the last step, un-warps the traces if the run removes time dispersion, as
    /// [`Simulation::finish`] does.
    pub fn finish(&mut self) {
        if self.finished || self.remaining() > 0 {
            return;
        }
        self.finished = true;
        simulation::unwarp(&mut self.receivers, &self.info, self.record_every);
    }

    /// Writes what [`Simulation::write_outputs`] does.
    pub fn write_outputs(&self, dir: &Path) -> Result<()> {
        simulation::write_outputs(dir, &self.receivers, &self.info, self.record_every)
    }

    /// Bytes the run holds: its slabs' solvers, the sources' pre-warped series and the traces.
    pub fn memory_bytes(&self) -> usize {
        let slabs: usize = self.slabs.iter().map(|s| s.memory_bytes()).sum();
        let traces: usize = self.receivers.traces.iter().map(Vec::len).sum();
        slabs + 4 * traces
    }
}

/// How to cut the grid: into so many slabs, or at these nodes.
enum Cuts {
    Count(usize),
    At(Vec<usize>),
}

/// What a set of cuts must leave: slabs as wide as the halo at least, the layers along x
/// whole in the first and last slab, and every source the halo's width from a cut.
struct Rules<'a> {
    nx: usize,
    halo: usize,
    /// The layers' widths at the start and end of x.
    layers: (usize, usize),
    /// The sources' grid coordinates along x.
    sources: &'a [f64],
}

impl Rules<'_> {
    /// Whether a cut at `c` would leave every source in one slab, its weights inside it: at
    /// least `halo` nodes from the slab's first node, or `halo` from its last.
    fn clear_of_sources(&self, c: usize) -> bool {
        let (c, l) = (c as f64, self.halo as f64);
        self.sources.iter().all(|&x| x <= c - 1.0 - l || x >= c + l)
    }

    /// `count` cuts' worth of slabs of about the same width, each cut moved to the nearest
    /// node the rules allow.
    fn choose(&self, count: usize) -> Result<Vec<usize>> {
        ensure!(count >= 1, "a run needs at least one slab");
        // Not sized by `count`, which is whatever was typed: a cut is kept only where the
        // grid has room for it.
        let mut cuts = Vec::new();
        for s in 1..count {
            let lowest = self
                .layers
                .0
                .max(cuts.last().map_or(0, |&c| c + self.halo))
                .max(self.halo);
            // Room for the slabs that follow, each as wide as the halo; none where they are
            // wider together than the grid.
            let rest = (count - s).saturating_mul(self.halo);
            let highest = (self.nx - self.layers.1).min(self.nx.saturating_sub(rest));
            let target = s * self.nx / count;
            let fits = |c: &usize| (lowest..=highest).contains(c) && self.clear_of_sources(*c);
            let nearest = (0..self.nx)
                .flat_map(|d| [target.checked_sub(d), Some(target + d)])
                .flatten()
                .find(fits);
            match nearest {
                Some(c) => cuts.push(c),
                None => bail!(
                    "no place for cut {s} of {}: {} nodes along x can't hold {count} slabs at \
                     least {} nodes wide with the absorbing layers whole in the outer ones and \
                     every source {} nodes from a cut",
                    count - 1,
                    self.nx,
                    self.halo,
                    self.halo
                ),
            }
        }
        Ok(cuts)
    }

    fn check(&self, cuts: &[usize]) -> Result<()> {
        let mut start = 0;
        for &c in cuts.iter().chain(std::iter::once(&self.nx)) {
            ensure!(
                c >= start + self.halo,
                "a slab from node {start} to {c} along x is narrower than the halo, {} nodes",
                self.halo
            );
            start = c;
        }
        for &c in cuts {
            ensure!(
                c >= self.layers.0 && c <= self.nx - self.layers.1,
                "a cut at node {c} along x is inside an absorbing layer"
            );
            ensure!(
                self.clear_of_sources(c),
                "a source is within {} nodes of the cut at node {c} along x",
                self.halo
            );
        }
        Ok(())
    }
}

/// The slab, of those starting at `starts`, that holds grid coordinate `x` along x.
fn owner(starts: &[usize], x: f64) -> usize {
    starts.partition_point(|&s| s as f64 <= x) - 1
}

/// Fills each slab's halos across the cuts with the neighbours' values of `fields`: past a
/// slab's last node, the next slab's first; before its first, the previous slab's last.
fn swap_halos(slabs: &mut [Slab], fields: &[Field]) {
    for s in 1..slabs.len() {
        let (before, after) = slabs.split_at_mut(s);
        let (left, right) = (&mut before[s - 1].solver, &mut after[0].solver);
        let (gl, gr) = (left.grid(), right.grid());
        let h = gl.halos()[0];
        let (pl, pr, n) = (gl.padded()[0], gr.padded()[0], gl.n[0]);
        for &f in fields {
            let (l, r) = (left.fields.get_mut(f), right.fields.get_mut(f));
            l.par_chunks_exact_mut(pl)
                .zip(r.par_chunks_exact_mut(pr))
                .for_each(|(l, r)| {
                    l[h + n..2 * h + n].copy_from_slice(&r[h..2 * h]);
                    r[..h].copy_from_slice(&l[n..n + h]);
                });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A run with what a cut may meet: a free surface with the sponge along it, layers on the
    /// other sides, a moment tensor and a force (the force on the surface, where a value
    /// stands for half a cell) in different slabs, and receivers of every component on a
    /// line across every cut, on the nodes and between them. The model is made rough
    /// ([`rough`]) so that it varies along x at every cut.
    const RUN: &str = r#"
        [grid]
        points = [48, 20, 22]
        spacing = 10.0
        [time]
        duration = 0.15
        [boundary]
        pml_width = 6
        [[model.layer]]
        top = 0.0
        vp = 2500.0
        vs = 1000.0
        rho = 2000.0
        [[source]]
        position = [145.0, 95.0, 62.5]
        explosion = 1e12
        wavelet = { kind = "ricker", frequency = 10.0 }
        [[source]]
        position = [327.5, 100.0, 0.0]
        force = [2e9, 0.0, 1e10]
        wavelet = { kind = "ricker", frequency = 12.0 }
        [receivers]
        components = ["vx", "vy", "vz", "p"]
        [[receivers.line]]
        from = [60.0, 95.0, 0.0]
        to = [410.0, 95.0, 0.0]
        count = 36
        [[receivers.line]]
        from = [63.3, 81.7, 73.3]
        to = [403.3, 81.7, 73.3]
        count = 35
    "#;

    /// A number in [0, 1) that looks random, from `n` and `salt`.
    fn noise(n: usize, salt: u64) -> f32 {
        let mut z = (n as u64).wrapping_add(salt.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32
    }

    /// The model given a different value at every node, a tenth of the nodes fluid.
    fn rough(mut model: Model) -> Model {
        for n in 0..model.grid.interior_len() {
            model.vp[n] = 2000.0 + 1000.0 * noise(n, 1);
            model.vs[n] = if noise(n, 2) < 0.1 {
                0.0
            } else {
                700.0 + 500.0 * noise(n, 3)
            };
            model.rho[n] = 1800.0 + 600.0 * noise(n, 4);
        }
        model
    }

    fn model(cfg: &Config) -> Model {
        let grid = Simulation::grid(cfg).unwrap();
        rough(Model::from_files(grid, &cfg.model, Files::Dir(Path::new("."))).unwrap())
    }

    /// [`model`] attenuating, by a different Q at every node: Qs from 20 to 60, and a bulk
    /// modulus that loses something too, the fluid nodes' alone.
    fn lossy(cfg: &Config) -> Model {
        let mut model = model(cfg);
        let n = model.grid.interior_len();
        let (mut p, mut s) = (vec![0.0; n], vec![0.0; n]);
        for i in 0..n {
            let (vp, vs) = (model.vp[i], model.vs[i]);
            s[i] = if vs > 0.0 {
                1.0 / (20.0 + 40.0 * noise(i, 5))
            } else {
                0.0
            };
            // What the shear part loses, and more: the bulk modulus mustn't amplify.
            p[i] = 4.0 / 3.0 * (vs / vp).powi(2) * s[i] + 0.005 + 0.01 * noise(i, 6);
        }
        model.loss = Some(crate::model::Loss { p, s });
        model.validate().unwrap();
        model
    }

    /// Whether `slab`'s values of every field are `whole`'s at the same nodes, bit for bit,
    /// and across the halo along x too for the stresses, swapped last. The velocities' halos
    /// were swapped before the sponge damped the velocities, and are read only after the
    /// next swap.
    fn fields_match(whole: &Solver, slab: &Slab) -> bool {
        let (g, w) = (slab.solver.grid(), whole.grid());
        let h = g.halos()[0];
        let (p, pw, n) = (g.padded()[0], w.padded()[0], g.n[0]);
        Field::ALL.iter().all(|&f| {
            let xs = if STRESSES.contains(&f) {
                0..n + 2 * h
            } else {
                h..h + n
            };
            let (a, b) = (slab.solver.fields.get(f), whole.fields.get(f));
            a.chunks_exact(p).zip(b.chunks_exact(pw)).all(|(a, b)| {
                xs.clone()
                    .all(|x| a[x].to_bits() == b[x + slab.start].to_bits())
            })
        })
    }

    /// Whether `slab`'s memory of the absorbing layers is `whole`'s at the same nodes, bit for
    /// bit (the layouts of [`crate::solver`]'s `Outputs::row`).
    fn layers_match(whole: &Solver, slab: &Slab) -> bool {
        let (g, w) = (slab.solver.grid(), whole.grid());
        let [nx, ny, nz] = g.n;
        let wx = w.n[0];
        let (cs, cw) = (slab.solver.cpml(), whole.cpml());
        let [lo, _] = cs[0].widths();
        let (sx, swx) = (cs[0].width(), cw[0].width());
        // A slab's x layer is the whole's first or its last.
        let first = if lo > 0 { 0 } else { cw[0].widths()[0] };
        let (sy, sz) = (cs[1].width(), cs[2].width());
        let same = |a: f32, b: f32| a.to_bits() == b.to_bits();
        (0..2).all(|u| {
            let ([ax, ay, az], [bx, by, bz]) = (slab.solver.layers()[u], whole.layers()[u]);
            let x = (0..nz * ny).all(|r| {
                (0..3).all(|t| {
                    (0..sx).all(|s| {
                        same(
                            ax[r * 3 * sx + t * sx + s],
                            bx[r * 3 * swx + t * swx + first + s],
                        )
                    })
                })
            });
            let y = (0..nz * sy * 3)
                .all(|r| (0..nx).all(|i| same(ay[r * nx + i], by[r * wx + slab.start + i])));
            let z = (0..sz * ny * 3)
                .all(|r| (0..nx).all(|i| same(az[r * nx + i], bz[r * wx + slab.start + i])));
            x && y && z
        })
    }

    /// Whether `slab`'s memory of the relaxation mechanisms is `whole`'s at the same nodes,
    /// bit for bit: each strain rate's holds every mechanism's values at the interior nodes,
    /// one mechanism after another.
    fn mechanisms_match(whole: &Solver, slab: &Slab) -> bool {
        let (g, w) = (slab.solver.grid(), whole.grid());
        let (a, b) = (slab.solver.relaxing(), whole.relaxing());
        let (len, wlen) = (g.interior_len(), w.interior_len());
        let mechanisms = a[0].len() / len;
        assert_eq!(b[0].len(), mechanisms * wlen);
        a.iter().zip(b).all(|(a, b)| {
            (0..mechanisms).all(|l| {
                (0..g.n[2]).all(|k| {
                    (0..g.n[1]).all(|j| {
                        (0..g.n[0]).all(|i| {
                            let x = a[l * len + g.interior_idx(i, j, k)];
                            let y = b[l * wlen + w.interior_idx(i + slab.start, j, k)];
                            x.to_bits() == y.to_bits()
                        })
                    })
                })
            })
        })
    }

    /// Runs `text` whole and split at `cuts`, checking every slab against the whole after
    /// every step, and the traces at the end, bit for bit.
    fn steps_as_the_whole(text: &str, cuts: &[usize]) {
        steps_as_the_whole_of(text, cuts, model);
    }

    /// [`steps_as_the_whole`] with the model `make` makes of the configuration.
    fn steps_as_the_whole_of(text: &str, cuts: &[usize], make: fn(&Config) -> Model) {
        let cfg = Config::from_toml(text).unwrap();
        let mut whole = Simulation::with_model(&cfg, make(&cfg)).unwrap();
        let mut split = Split::set_up(&cfg, make(&cfg), Cuts::At(cuts.to_vec())).unwrap();
        assert_eq!(split.slabs().len(), cuts.len() + 1);
        assert!(split.steps > 50 && split.steps == whole.steps);
        while whole.remaining() > 0 {
            whole.advance();
            split.advance();
            let n = whole.solver.step;
            for slab in split.slabs() {
                assert!(
                    fields_match(&whole.solver, slab),
                    "the fields of slab {:?} differ after step {n}",
                    slab.nodes()
                );
                assert!(
                    layers_match(&whole.solver, slab),
                    "the layers' memory of slab {:?} differs after step {n}",
                    slab.nodes()
                );
                assert!(
                    mechanisms_match(&whole.solver, slab),
                    "the mechanisms' memory of slab {:?} differs after step {n}",
                    slab.nodes()
                );
            }
        }
        // The waves crossed the cuts.
        assert!(whole.solver.peak_velocity() > 0.0);
        whole.finish();
        split.finish();
        let traces = |r: &Receivers| -> Vec<Vec<u32>> {
            r.traces
                .iter()
                .map(|t| t.iter().map(|v| v.to_bits()).collect())
                .collect()
        };
        assert_eq!(traces(&split.receivers), traces(&whole.receivers));
        assert!(whole.receivers.traces.iter().flatten().any(|&v| v != 0.0));
    }

    #[test]
    fn a_split_run_steps_as_the_whole_bit_for_bit() {
        // Two cuts with the sources clear of them; a slab of the halo's width between the
        // left layer and the rest, the layers alone in the outer slabs; and no cut at all.
        steps_as_the_whole(RUN, &[20, 26]);
        steps_as_the_whole(RUN, &[6, 10, 38, 42]);
        steps_as_the_whole(RUN, &[]);
    }

    /// Where the model attenuates, each node's mechanisms are stepped from its own strain
    /// rates alone, so their memory needs no swap; the relaxation of the shear moduli between
    /// nodes takes the next slab's first plane, as the moduli do.
    #[test]
    fn a_split_run_that_attenuates_steps_as_the_whole_bit_for_bit() {
        let cfg = Config::from_toml(RUN).unwrap();
        let whole = Simulation::with_model(&cfg, lossy(&cfg)).unwrap();
        assert!(whole.solver.relaxation().is_some());
        assert!(whole.info.attenuation.is_some());
        steps_as_the_whole_of(RUN, &[20, 26], lossy);
        steps_as_the_whole_of(RUN, &[6, 10, 38, 42], lossy);
    }

    #[test]
    fn a_split_2d_run_steps_as_the_whole_bit_for_bit() {
        // Order 12, so a halo of 6, with the free surface's slope continued.
        let text = RUN
            .replace("points = [48, 20, 22]", "points = [60, 1, 22]")
            .replace("duration = 0.15", "duration = 0.15\n[scheme]\norder = 12")
            .replace("[boundary]", "[boundary]\nsurface_slope = true")
            .replace("95.0, 0.0]", "0.0, 0.0]")
            .replace("81.7, 73.3]", "0.0, 73.3]")
            .replace("[145.0, 95.0", "[145.0, 0.0")
            .replace("[327.5, 100.0", "[327.5, 0.0");
        steps_as_the_whole(&text, &[22, 40, 46]);
    }

    #[test]
    fn cuts_keep_clear_of_sources_and_layers() {
        let cfg = Config::from_toml(RUN).unwrap();
        let split = |cuts: Cuts| Split::set_up(&cfg, model(&cfg), cuts);
        let error = |cuts: &[usize]| format!("{:#}", split(Cuts::At(cuts.to_vec())).err().unwrap());
        assert!(error(&[4]).contains("inside an absorbing layer"));
        assert!(error(&[20, 23]).contains("narrower than the halo"));
        // The explosion is at x node 14.5, the force at 32.75; the halo is 4 nodes.
        assert!(error(&[18]).contains("within 4 nodes of the cut at node 18"));
        assert!(error(&[11]).contains("within 4 nodes of the cut at node 11"));
        assert!(error(&[30]).contains("within 4 nodes"));
        assert!(split(Cuts::At(vec![10, 38])).is_ok());
        // Three even slabs would cut at 16 and 32, too near both: the cuts move as little as
        // keeps them clear.
        let three = split(Cuts::Count(3)).unwrap();
        let nodes: Vec<_> = three.slabs().iter().map(Slab::nodes).collect();
        assert_eq!(nodes, [0..20, 20..28, 28..48]);
        let info = three.info.slabs.clone().unwrap();
        assert_eq!(info, [[0, 20], [20, 8], [28, 20]]);
        assert!(split(Cuts::Count(13)).is_err());
        // More slabs than the grid has room for, their halos alone wider than it, are refused
        // in the same words rather than by an overflow.
        // So are counts no machine could hold a cut for each of, or whose halos overflow.
        for count in [14, 48, 1000, 100_000_000_000, usize::MAX / 2, usize::MAX] {
            let e = format!("{:#}", split(Cuts::Count(count)).err().unwrap());
            assert!(e.contains("no place for cut 1"), "{count}: {e}");
        }
    }
}
