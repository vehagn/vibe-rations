//! The memory a run needs, worked out from its configuration without building it, so that a
//! model too large for the machine (or the browser) is caught before anything is allocated.
//!
//! Every large array is counted exactly, from the same quantities the run uses: the wavefield
//! and material on the padded grid, the model on the interior, the CPML memory variables, the
//! sources' pre-warped time series, the traces, and the copy a volume snapshot makes while it is
//! written. A gradient run ([`crate::gradient::gradient`]) holds much more: a second solver for
//! the adjoint, the residuals, checkpoints of the forward wavefield, one replayed segment of its
//! velocities, the correlation sums and the forward and adjoint strains. What is left (the
//! program, the stencil and receiver operators, per-thread scratch rows) is a few MiB.

use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::config::{Coefficients, Config, Format, InversionConfig, PlaneKind};
use crate::cpml::layer_widths;
use crate::gradient::{Strategy, checkpoint_interval, reconstruction_segment};
use crate::grid::Grid;
use crate::misfit::{Measure, Misfit};
use crate::model::{Files, Model};
use crate::npy;
use crate::receiver::Component;
use crate::simd::{Kernels, Subnormals};
use crate::simulation::{
    self, Layout, RunInfo, Simulation, Timing, layout, min_points_per_wavelength, timing,
};
use crate::solver::{Band, BandSize};
use crate::speed::Speed;
use crate::surface::Surface;

/// One part of a run's memory.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub what: String,
    pub bytes: u64,
    /// Held only for a moment (while a snapshot is written), not for the whole run.
    pub transient: bool,
}

/// A run's memory: its parts, what it holds throughout, and its peak.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Memory {
    pub parts: Vec<Part>,
    /// Held for the whole run.
    pub resident: u64,
    /// The most at any one time: the resident memory and the largest transient part.
    pub peak: u64,
}

/// What sets an inversion's memory besides its gradient runs.
#[derive(Clone, Copy, Debug)]
pub struct InversionSize {
    pub shots: usize,
    /// The inverted parameters at their free nodes.
    pub unknowns: u64,
    /// Pairs L-BFGS keeps.
    pub memory: usize,
    pub precondition: bool,
    /// The most any stage's misfits hold for one shot besides the observed traces
    /// ([`crate::misfit::Misfit::held_bytes`]): muted or filtered traces, weights, offsets,
    /// phase kernels.
    pub misfit_bytes: u64,
    /// Bytes of every shot's onsets, which a mute that begins at them needs (`onset.npy`, 4
    /// a receiver), or 0.
    pub onset_bytes: u64,
    /// Whether it estimates the receivers' side of the illumination, held between stages.
    pub receiver_side: bool,
    /// Whether it estimates the Gauss–Newton Hessian's diagonal, held between stages.
    pub hessian_diagonal: bool,
    /// Whether L-BFGS smooths its steps (`update_smoothing`), holding the free nodes' indices
    /// again ([`crate::inversion::Smoothing`]).
    pub smoothing: bool,
    /// Whether its gradient runs rebuild the forward wavefield backwards (`[inversion]
    /// reconstruct`) instead of replaying it from checkpoints.
    pub reconstruct: bool,
    /// Whether a quality factor is among its unknowns: the gradient is then summed over the
    /// shots for 1/Qp and 1/Qs too.
    pub losses: bool,
}

/// What decides a run's memory.
#[derive(Clone, Debug)]
pub struct Plan {
    /// The grid, with its halo.
    pub grid: Grid,
    /// Absorbing-layer nodes along each axis, both ends together.
    pub layer_nodes: [usize; 3],
    /// Whether the side layers also damp plainly (`pml_sponge` along a free surface).
    pub sponge: bool,
    pub steps: usize,
    /// Sources holding a pre-warped time series, one value per step.
    pub warped_sources: usize,
    /// Receivers times recorded components.
    pub traces: usize,
    /// Receivers recording pressure: a gradient run keeps a second copy of their residuals.
    pub pressure_traces: usize,
    pub samples: usize,
    pub volume_snapshots: bool,
    /// The nodes outside the absorbing layers along x, y and z.
    pub interior: [std::ops::Range<usize>; 3],
    pub free_surface: bool,
    /// Relaxation mechanisms of each modulus where the model attenuates (crate::attenuation),
    /// else none.
    pub mechanisms: usize,
}

impl Plan {
    /// The plan of a run of `steps` steps on `grid` (with its halo) as `cfg` sets it up.
    pub fn new(cfg: &Config, grid: Grid, steps: usize) -> Result<Self> {
        let b = &cfg.boundary;
        let widths = layer_widths(&grid, b.pml_width, b.free_surface);
        let receivers = cfg.receivers.positions()?.len();
        Ok(Self {
            grid,
            layer_nodes: widths.map(|(lo, hi)| lo + hi),
            sponge: b.free_surface && b.pml_sponge > 0.0 && b.pml_width > 0,
            steps,
            warped_sources: if cfg.scheme.remove_time_dispersion {
                cfg.sources.len()
            } else {
                0
            },
            traces: receivers * cfg.receivers.components.len(),
            pressure_traces: if cfg.receivers.components.contains(&Component::P) {
                receivers
            } else {
                0
            },
            samples: steps.div_ceil(cfg.output.record_every.max(1)),
            volume_snapshots: cfg.snapshots.iter().any(|s| s.plane == PlaneKind::Volume),
            interior: std::array::from_fn(|a| {
                let (n, (lo, hi)) = (grid.n[a], widths[a]);
                lo.min(n)..n.saturating_sub(hi).max(lo.min(n))
            }),
            free_surface: b.free_surface,
            mechanisms: if cfg.model.attenuates() {
                cfg.attenuation.mechanisms
            } else {
                0
            },
        })
    }

    /// The memory of a forward run.
    pub fn memory(&self) -> Memory {
        let mut parts = self.forward_parts();
        if self.volume_snapshots {
            // The nodes (three indices each), their values and their shading.
            parts.push(Part {
                what: "a volume snapshot, while it is written".into(),
                bytes: (24 + 4 + 4) * self.interior_nodes(),
                transient: true,
            });
        }
        Memory::of(parts)
    }

    /// The memory of a gradient run ([`crate::gradient::gradient`]) with a checkpoint every
    /// `checkpoint_every` steps (by default the interval that about minimises it), and of the
    /// observed traces the `gradient` command reads. It peaks while the forward run is
    /// replayed: on top of the forward run (which writes no snapshots then), the adjoint's
    /// solver and residuals, every checkpoint, one segment's velocities, the correlation sums,
    /// the illumination and the two strains. All but the sums and the illumination are freed
    /// before the gradient is put together. In a medium that attenuates a checkpoint holds
    /// the mechanisms' memory too, so they lie further apart
    /// ([`checkpoint_interval`]); the adjoint run keeps twelve arrays where the strain was
    /// six (what its relaxations made of the strain, and that's derivative with respect to
    /// 1/Q), there are five sums more a node for 1/Q, and under a free surface a plane
    /// beside each of a segment's steps.
    pub fn gradient_memory(&self, checkpoint_every: Option<usize>) -> Memory {
        let observed = part("observed traces", self.trace_bytes());
        Memory::of(self.gradient_parts(checkpoint_every, observed))
    }

    /// The memory of an inversion ([`crate::inversion::Inversion`]) whose shots are each like
    /// this plan's run (one source): one shot's gradient run at a time, every shot's observed
    /// traces, and the inversion's own arrays, with L-BFGS's memory full. It peaks in the
    /// gradient run a search makes of its first trial
    /// ([`crate::inversion::Inversion::iterate`]): the model as it stands, the start and the
    /// trial's, the gradient and illumination summed over the shots, and per unknown the
    /// L-BFGS pairs, the unknowns, their gradient, the preconditioner, the node's index and
    /// what the search holds, its direction, the trial and whether a bound holds the unknown.
    /// The gradient run replays checkpoints, or with `reconstruct` rebuilds the wavefield
    /// ([`Plan::reconstruction_memory`]'s parts).
    pub fn inversion_memory(&self, inversion: &InversionSize) -> Memory {
        let interior = self.interior_nodes();
        let n = inversion.unknowns;
        let shots = inversion.shots;
        let observed = part(
            format!("observed traces of {shots} shot(s)"),
            shots as u64 * self.trace_bytes(),
        );
        let mut parts = if inversion.reconstruct {
            self.reconstruction_parts(None, observed)
        } else {
            self.gradient_parts(None, observed)
        };
        // Each model holds 1/Qp and 1/Qs too where it attenuates.
        let arrays = if self.mechanisms > 0 { 5 } else { 3 };
        parts.extend([
            part(
                "models: as it stands, the start, and the one a step is tried at",
                3 * 4 * arrays * interior,
            ),
            part(
                "the gradient and illumination summed over the shots",
                8 * (4 + 2 * u64::from(inversion.losses)) * interior,
            ),
            part(
                format!(
                    "L-BFGS: {} pairs of changes of {n} unknowns",
                    inversion.memory
                ),
                16 * inversion.memory as u64 * n,
            ),
            part(
                "the unknowns, their gradient and the preconditioner",
                8 * n * (2 + u64::from(inversion.precondition)),
            ),
            part(
                "a line search: its direction, the step tried and the unknowns at a bound",
                (8 + 8 + 1) * n,
            ),
            part(
                "the misfits' own arrays: muted or filtered traces, weights, offsets, phase \
                 kernels",
                shots as u64 * inversion.misfit_bytes,
            ),
            part(
                "the receivers' side of the illumination",
                if inversion.receiver_side {
                    8 * interior
                } else {
                    0
                },
            ),
            part(
                "the Gauss–Newton Hessian's diagonal",
                if inversion.hessian_diagonal { 8 * n } else { 0 },
            ),
            part("the observed traces' onsets", inversion.onset_bytes),
            part(
                "the smoothing's copy of the free nodes' indices",
                if inversion.smoothing {
                    std::mem::size_of::<usize>() as u64 * n
                } else {
                    0
                },
            ),
            // Last, as a test expects.
            part(
                "the free nodes' indices",
                std::mem::size_of::<usize>() as u64 * n,
            ),
        ]);
        Memory::of(parts)
    }

    /// A gradient run's parts, with `observed` traces.
    fn gradient_parts(&self, checkpoint_every: Option<usize>, observed: Part) -> Vec<Part> {
        let padded = self.padded_nodes();
        let every = checkpoint_interval(self.steps, checkpoint_every, self.mechanisms);
        let checkpoints = self.steps.div_ceil(every);
        // The segment holds the velocities before its first step and after each of the others.
        let segment = if self.steps == 0 { 0 } else { every + 1 };
        let mut parts = self.adjoint_parts(observed);
        parts.extend([
            part(
                format!(
                    "checkpoints: {checkpoints}, every {every} steps, of the wavefield and \
                     layers' memory{}",
                    if self.mechanisms > 0 {
                        " and the mechanisms'"
                    } else {
                        ""
                    }
                ),
                checkpoints as u64 * self.checkpoint_bytes(),
            ),
            part(
                format!("a replayed segment: {segment} copies of the velocities"),
                segment as u64 * 4 * 3 * padded,
            ),
        ]);
        if self.mechanisms > 0 && self.free_surface {
            // One beside each of the segment's steps, and the one the correlations read.
            let [nx, ny, _] = self.grid.n.map(|n| n as u64);
            parts.push(part(
                "∂z vz on the free surface as each of the segment's steps left it",
                (every as u64 + 1) * 4 * nx * ny,
            ));
        }
        parts.extend(self.correlation_parts());
        parts
    }

    /// The memory of a gradient run that rebuilds the forward wavefield backwards from the
    /// band around the layers ([`Strategy::Reconstruct`] with `segment`, by default the
    /// length that needs least), with the observed traces: instead of the checkpoints and a
    /// replayed segment, a checkpoint at the start of every segment but the last, the band
    /// for one segment's steps, and the velocities after the step being taken back.
    pub fn reconstruction_memory(&self, segment: Option<usize>) -> Memory {
        Memory::of(self.reconstruction_parts(segment, part("observed traces", self.trace_bytes())))
    }

    /// [`Plan::reconstruction_memory`]'s parts, with `observed` traces.
    fn reconstruction_parts(&self, segment: Option<usize>, observed: Part) -> Vec<Part> {
        let band = self.band();
        self.rebuilt_parts(segment, observed, band.values, |k| {
            [
                part(
                    format!(
                        "the band around the layers for {k} steps, {} values a step",
                        band.values
                    ),
                    k as u64 * 4 * band.values,
                ),
                part("the band's index runs", band.runs_bytes()),
            ]
        })
    }

    /// The parts of a gradient run that rebuilds the forward wavefield backwards, a segment
    /// at a time, from records of `values` values a step, with `observed` traces: a
    /// checkpoint at the start of every segment but the last, what `records` says is kept
    /// for segments of as many steps as it is given, and the velocities after the step being
    /// taken back.
    fn rebuilt_parts(
        &self,
        segment: Option<usize>,
        observed: Part,
        values: u64,
        records: impl FnOnce(usize) -> [Part; 2],
    ) -> Vec<Part> {
        let k = reconstruction_segment(self.steps, self.checkpoint_bytes(), 4 * values, segment);
        let checkpoints = self.steps.div_ceil(k).saturating_sub(1);
        let mut parts = self.adjoint_parts(observed);
        parts.push(part(
            format!(
                "checkpoints: {checkpoints}, at the starts of segments of {k} steps, of the \
                 wavefield and layers' memory"
            ),
            checkpoints as u64 * self.checkpoint_bytes(),
        ));
        parts.extend(records(k));
        parts.push(part(
            "the velocities after the step being taken back",
            4 * 3 * self.padded_nodes(),
        ));
        parts.extend(self.correlation_parts());
        parts
    }

    /// The memory of a gradient run that rebuilds the forward wavefield inside a surface
    /// `inset` nodes in from the layers ([`Strategy::Surface`]), with the observed traces:
    /// as [`Plan::reconstruction_memory`], but the surface's records, one more than the
    /// segment's steps, and its operators instead of the band. Refused, as the run refuses
    /// it, where the surface doesn't fit inside the layers (every 2D grid).
    pub fn surface_memory(&self, segment: Option<usize>, inset: Option<usize>) -> Result<Memory> {
        Ok(Memory::of(self.surface_parts(
            segment,
            inset,
            part("observed traces", self.trace_bytes()),
        )?))
    }

    /// [`Plan::surface_memory`]'s parts, with `observed` traces.
    fn surface_parts(
        &self,
        segment: Option<usize>,
        inset: Option<usize>,
        observed: Part,
    ) -> Result<Vec<Part>> {
        let size = Surface::size(&self.interior, self.free_surface, self.grid.halo, inset)?;
        Ok(self.rebuilt_parts(segment, observed, size.values, |k| {
            [
                part(
                    format!(
                        "the surface's records for {k} steps and one more, {} values each",
                        size.values
                    ),
                    (k as u64 + 1) * 4 * size.values,
                ),
                part("the surface's operators", size.operator_bytes),
            ]
        }))
    }

    /// The memory of a gradient run that gets the forward wavefield back as `strategy` says;
    /// refused where the run would refuse it (a surface that doesn't fit; a rebuild in a
    /// medium that attenuates).
    pub fn strategy_memory(&self, strategy: Strategy) -> Result<Memory> {
        if self.mechanisms > 0 && !matches!(strategy, Strategy::Checkpoints { .. }) {
            return Err(crate::attenuation::not_rebuilt());
        }
        Ok(match strategy {
            Strategy::Checkpoints { every } => self.gradient_memory(every),
            Strategy::Reconstruct { segment } => self.reconstruction_memory(segment),
            Strategy::Surface { segment, inset } => self.surface_memory(segment, inset)?,
        })
    }

    /// Bytes a GPU run ([`crate::cuda`]) of `sources` sources holds on the device
    /// ([`Memories::gpu_device`]): its solver's, the sources' values at every step among
    /// them, and the receivers' readings.
    pub fn gpu_bytes(&self, sources: usize) -> u64 {
        let readings = if self.traces > 0 {
            GPU_RECEIVER_BUFFER
        } else {
            0
        };
        self.gpu_solver_bytes(sources as u64 * self.steps as u64) + readings
    }

    /// Bytes a solver holds on a GPU ([`crate::cuda::GpuSolver`]) whose sources have `values`
    /// values in all, one a step each: the wavefield and the material, the layers' memory,
    /// a, b and 1/κ at the nodes and half nodes of each layer, the sponge's factors, the
    /// sources' values, and the largest velocity of each row. Where the model attenuates,
    /// the mechanisms' memory and 1/Q where each modulus acts as well (not the model's own
    /// two arrays, which stay on the host).
    fn gpu_solver_bytes(&self, values: u64) -> u64 {
        let [_, ny, nz] = self.grid.n.map(|n| n as u64);
        let layers: u64 = self.layer_nodes.iter().map(|&n| n as u64).sum();
        let losses = if self.mechanisms == 0 {
            0
        } else {
            5 * self.padded_nodes()
        };
        4 * (17 * self.padded_nodes()
            + losses
            + self.psi()
            + self.relaxing()
            + 6 * layers
            + self.sponge_factors()
            + values
            + (ny * nz).max(4))
    }

    /// Bytes a gradient run on a GPU (`gradient --gpu`, [`crate::cuda::gradient`]) of
    /// `sources` sources holds on the device, at its peak, the adjoint's backward pass: the
    /// forward run as [`Plan::gpu_bytes`] counts it, the adjoint run's solver as well (its
    /// sources the receivers' residuals, a value per step and recorded trace, and no
    /// readings), the forward and adjoint strains, a segment's velocities replayed from a
    /// checkpoint every [`checkpoint_interval`] steps (one copy more than the steps, as on the
    /// CPU), the correlation sums and the illumination in double precision, and the pressure
    /// residuals where pressure is recorded. The checkpoints stay on the host. Not the
    /// operators' weights, as for a forward run. Where the model attenuates the adjoint run
    /// holds the mechanisms' memory and 1/Q as the forward run does, and what its
    /// relaxations make of its strain in the adjoint strain's place, twelve values a node
    /// for six; the sums for 1/Q come with the correlations' (five a node, in double
    /// precision); under a free surface each of the segment's steps keeps ∂z vz on its
    /// plane; and the pressure residuals are the adjoint run's own, entering as strains. The
    /// tests count it byte for byte against
    /// the GPU's kernels run by the CPU ([`crate::cuda::Host`]); what a real card adds on top
    /// (the driver's context, the compiled kernels, its rounding of each allocation) and what
    /// it reports free can't be tested without one.
    pub fn gpu_gradient_bytes(&self, sources: usize) -> u64 {
        let every = checkpoint_interval(self.steps, None, self.mechanisms) as u64;
        self.gpu_gradient_with(sources, every + 1, 0)
    }

    /// Bytes a gradient run on a GPU that rebuilds the forward wavefield from the band
    /// (`gradient --gpu --reconstruct`, `[inversion] reconstruct = true` on a GPU) holds on
    /// the device: as [`Plan::gpu_gradient_bytes`], with one copy of the velocities, the
    /// one after the step being taken back, where a replay holds a segment's, and the band
    /// besides, where each of its values is read from and room for one record. The records
    /// and the checkpoints stay on the host.
    pub fn gpu_reconstruct_bytes(&self, sources: usize) -> u64 {
        self.gpu_gradient_with(sources, 1, 12 * self.band().values)
    }

    /// The bytes of a GPU's gradient run with `slots` copies of the velocities and `band`
    /// bytes of the band's.
    fn gpu_gradient_with(&self, sources: usize, slots: u64, band: u64) -> u64 {
        let padded = self.padded_nodes();
        let [nx, ny, _] = self.grid.n.map(|n| n as u64);
        let relaxes = self.mechanisms > 0;
        // The adjoint's solver, its sources the residuals; where the model attenuates, what
        // it keeps of its relaxed strain and that's derivative besides.
        let kept = if relaxes { 4 * 12 * padded } else { 0 };
        let adjoint = self.gpu_solver_bytes(self.traces as u64 * self.steps as u64) + kept;
        // The forward strain rates, and the adjoint strain unless the adjoint run keeps it;
        // the velocities' slots; the sums, with those for 1/Q; the illumination; and ∂z vz
        // on a free surface for each slot but the first.
        let (strains, sums) = if relaxes { (6, 8 + 5) } else { (12, 8) };
        let surface = if relaxes && self.free_surface {
            nx * ny * (slots - 1)
        } else {
            0
        };
        let correlations = 4 * ((strains + 3 * slots) * padded + surface)
            + 8 * sums * padded
            + 8 * self.interior_nodes();
        let pressure = if relaxes {
            0
        } else {
            4 * self.pressure_traces as u64 * self.samples as u64
        };
        self.gpu_bytes(sources) + adjoint + correlations + pressure + band
    }

    /// The band a step back reads ([`Band`]), counted.
    pub fn band(&self) -> BandSize {
        Band::size(&self.interior, self.free_surface, self.grid.halos())
    }

    /// The forward run, the adjoint's solver, `observed` traces and the residuals.
    fn adjoint_parts(&self, observed: Part) -> Vec<Part> {
        let mut parts = self.forward_parts();
        parts.extend([
            part("the adjoint's solver, the same again", self.solver_bytes()),
            observed,
            part("residuals", self.trace_bytes()),
            part(
                "pressure residuals, as they enter the adjoint strain",
                4 * self.pressure_traces as u64 * self.samples as u64,
            ),
        ]);
        parts
    }

    /// The correlation sums, the illumination and the forward and adjoint strains.
    fn correlation_parts(&self) -> [Part; 3] {
        let padded = self.padded_nodes();
        let interior = self.interior_nodes();
        // In a medium that attenuates: five sums more for 1/Q where each modulus acts, and
        // of the adjoint run what its relaxations made of the strain and that's derivative
        // with respect to 1/Q (crate::solver::Relaxed) where the adjoint strain was.
        let (sums, strains) = if self.mechanisms > 0 {
            (
                part(
                    "correlation sums: 8 per padded node and 5 for 1/Q, in double precision",
                    8 * 13 * padded,
                ),
                part(
                    "the forward strain and what the adjoint's relaxations keep: 18 arrays \
                     on the padded grid",
                    4 * 18 * padded,
                ),
            )
        } else {
            (
                part(
                    "correlation sums: 8 per padded node, in double precision",
                    8 * 8 * padded,
                ),
                part(
                    "forward and adjoint strains: 12 arrays on the padded grid",
                    4 * 12 * padded,
                ),
            )
        };
        let illumination = part(
            "illumination: Σ|v|² per node, in double precision",
            8 * interior,
        );
        [sums, illumination, strains]
    }

    /// Values in an array on the padded grid, counted in 64 bits so that a 32-bit build (the
    /// browser's) can plan a run larger than it could hold.
    pub fn padded_nodes(&self) -> u64 {
        // Each axis too: one near 2³² nodes long wraps round in 32 bits with its halo.
        let halos = self.grid.halos();
        (0..3)
            .map(|a| self.grid.n[a] as u64 + 2 * halos[a] as u64)
            .product()
    }

    /// Values in an array on the grid without its halo, counted in 64 bits.
    pub fn interior_nodes(&self) -> u64 {
        self.grid.n.iter().map(|&n| n as u64).product()
    }

    /// Bytes of a checkpoint ([`crate::solver::State`]): the wavefield, the CPML memory and
    /// the mechanisms'.
    fn checkpoint_bytes(&self) -> u64 {
        4 * (9 * self.padded_nodes() + self.psi() + self.relaxing())
    }

    /// The mechanisms' memory variables where the model attenuates: for each mechanism the
    /// dilatation, two deviators and three shears, on the grid without its halo.
    fn relaxing(&self) -> u64 {
        6 * self.mechanisms as u64 * self.interior_nodes()
    }

    /// The values 1/Q takes where the model attenuates: of the bulk modulus and of the shear
    /// modulus at its four positions on the padded grid, and the model's own two.
    fn losses(&self) -> u64 {
        if self.mechanisms == 0 {
            return 0;
        }
        5 * self.padded_nodes() + 2 * self.interior_nodes()
    }

    fn trace_bytes(&self) -> u64 {
        4 * self.traces as u64 * self.samples as u64
    }

    /// The parts of a forward run held throughout: the solver's, the sources' and the traces.
    fn forward_parts(&self) -> Vec<Part> {
        let padded = self.padded_nodes();
        let interior = self.interior_nodes();
        let mut parts = vec![
            part("wavefield: 9 arrays on the padded grid", 4 * 9 * padded),
            part("material: 8 arrays on the padded grid", 4 * 8 * padded),
            part("model: vp, vs and rho", 4 * 3 * interior),
            part(
                "absorbing layers' memory",
                4 * (self.psi() + self.sponge_factors()),
            ),
            part(
                "sources' pre-warped time series",
                8 * self.warped_sources as u64 * self.steps as u64,
            ),
            part("traces", self.trace_bytes()),
        ];
        if self.mechanisms > 0 {
            // After the layers' memory, as the solver holds them.
            parts.insert(
                4,
                part(
                    format!(
                        "attenuation: 1/Q of the moduli (5 arrays on the padded grid, the \
                         model's 2) and {} mechanism(s)' memory (6 arrays each)",
                        self.mechanisms
                    ),
                    4 * (self.losses() + self.relaxing()),
                ),
            );
        }
        parts
    }

    /// Bytes of a solver (`Solver::memory_bytes`).
    fn solver_bytes(&self) -> u64 {
        let padded = self.padded_nodes();
        let interior = self.interior_nodes();
        4 * ((9 + 8) * padded
            + 3 * interior
            + self.psi()
            + self.sponge_factors()
            + self.losses()
            + self.relaxing())
    }

    /// The CPML memory variables: three per slab node, for velocities and for stresses.
    fn psi(&self) -> u64 {
        let [nx, ny, nz] = self.grid.n.map(|n| n as u64);
        let [w0, w1, w2] = self.layer_nodes.map(|w| w as u64);
        2 * 3 * (nz * ny * w0 + nz * w1 * nx + w2 * ny * nx)
    }

    /// The sponge's damping factors, one per node along each axis.
    fn sponge_factors(&self) -> u64 {
        let [nx, ny, nz] = self.grid.n.map(|n| n as u64);
        if self.sponge { nx + ny + nz } else { 0 }
    }
}

fn part(what: impl Into<String>, bytes: u64) -> Part {
    Part {
        what: what.into(),
        bytes,
        transient: false,
    }
}

/// The memory the run `cfg` describes would need, without building it: the model's extremes
/// (which set the time step, and so the number of steps and samples) come from its layers and
/// spheres, or from its files read through a piece at a time. `base` is the directory relative
/// paths start from.
pub fn estimate(cfg: &Config, base: &Path) -> Result<Memory> {
    estimate_with(cfg, Files::Dir(base))
}

/// [`estimate`] with the model's files from `files`, e.g. held in memory by a browser.
pub fn estimate_with(cfg: &Config, files: Files) -> Result<Memory> {
    Ok(plan(cfg, files)?.memory())
}

/// The memory a gradient run of `cfg` that gets the forward wavefield back as `strategy`
/// says would need ([`Plan::strategy_memory`]), worked out like [`estimate`].
pub fn estimate_gradient_with(cfg: &Config, base: &Path, strategy: Strategy) -> Result<Memory> {
    estimate_gradient_in(cfg, Files::Dir(base), strategy)
}

/// [`estimate_gradient_with`] with the model's files from `files`, e.g. held in memory by a
/// browser.
pub fn estimate_gradient_in(cfg: &Config, files: Files, strategy: Strategy) -> Result<Memory> {
    plan(cfg, files)?.strategy_memory(strategy)
}

/// The memory an inversion of `cfg` (`invert`) would need ([`Plan::inversion_memory`]),
/// worked out like [`estimate`]. Each source is a shot, run with the time step all of them
/// set. Unknowns are counted at every node outside the layers, below `fixed_above` and above
/// `fixed_below`; vs isn't inverted where it starts at zero, nor is anything with
/// `fixed_fluids`, so with fluids in the model this is a little more than the inversion needs.
pub fn estimate_inversion(cfg: &Config, base: &Path) -> Result<Memory> {
    estimate_inversion_in(cfg, Files::Dir(base))
}

/// [`estimate_inversion`] with the model's files from `files`, e.g. held in memory by a
/// browser.
pub fn estimate_inversion_in(cfg: &Config, files: Files) -> Result<Memory> {
    inversion_settings(cfg)?;
    let (grid, timing) = timed(cfg, files)?;
    inversion_memory(cfg, grid, &timing, None)
}

fn inversion_settings(cfg: &Config) -> Result<&InversionConfig> {
    cfg.inversion
        .as_ref()
        .context("the configuration has no [inversion] section")
}

/// Whether an inversion of `cfg` alone on the CPU rebuilds the forward wavefield in its
/// gradient runs, as it does unless `[inversion] reconstruct` says otherwise; never in a model
/// that attenuates, where a step can't be taken back: asked to there, the inversion refuses,
/// and so does its plan.
fn rebuilds(cfg: &Config, settings: &InversionConfig) -> Result<bool> {
    let lossy = cfg.model.attenuates();
    if lossy && settings.reconstruct == Some(true) {
        return Err(crate::attenuation::not_rebuilt());
    }
    Ok(settings.reconstructs(true) && !lossy)
}

/// [`estimate_inversion`]'s memory, with the grid and timing worked out. Its gradient runs
/// rebuild the forward wavefield or replay it as `reconstruct` says, whatever the
/// configuration does; given none, as the configuration has it ([`rebuilds`]).
fn inversion_memory(
    cfg: &Config,
    grid: Grid,
    timing: &Timing,
    reconstruct: Option<bool>,
) -> Result<Memory> {
    let settings = inversion_settings(cfg)?;
    let steps = timing.steps;
    // The traces' sampling and the sources' frequency, as `Inversion::new` sets them.
    let interval = cfg.output.record_every.max(1) as f64 * timing.dt;
    let source_frequency = Measure::source_frequency(cfg)?;
    let receivers = cfg.receivers.positions()?.len();
    let components = cfg.receivers.components.len();
    let samples = steps.div_ceil(cfg.output.record_every.max(1));
    let mut misfit_bytes = 0;
    for stage in settings.stages()? {
        let measure = Measure::of(&stage, settings, source_frequency);
        misfit_bytes = misfit_bytes
            .max(Misfit::held_bytes(&measure, receivers, components, samples, interval)? as u64);
    }
    let reconstruct = match reconstruct {
        Some(way) => way,
        None => rebuilds(cfg, settings)?,
    };
    let size = InversionSize {
        shots: cfg.sources.len(),
        unknowns: unknowns(cfg, &grid, settings),
        memory: settings.memory,
        precondition: settings.precondition
            || settings.source_taper.is_some()
            || settings
                .parameters
                .iter()
                .any(|&p| settings.scale.of(p) != 1.0),
        misfit_bytes,
        onset_bytes: if settings.uses_onsets() {
            4 * (cfg.sources.len() * receivers) as u64
        } else {
            0
        },
        receiver_side: settings.precondition && settings.receiver_runs > 0,
        hessian_diagonal: settings.precondition && settings.hessian_probes > 0,
        smoothing: settings.update_smoothing.is_some(),
        reconstruct,
        losses: settings.parameters.iter().any(|p| p.loss().is_some()),
    };
    Ok(Plan::new(&cfg.shot(0)?, grid, steps)?.inversion_memory(&size))
}

/// The inverted parameters at their free nodes ([`free_nodes`]).
fn unknowns(cfg: &Config, grid: &Grid, settings: &InversionConfig) -> u64 {
    settings.parameters.len() as u64
        * free_nodes(cfg, grid, settings.fixed_above, settings.fixed_below)
}

/// The memory of an inversion of synthetic data, as the web page and the run server do it
/// ([`crate::view::InversionView`]): [`estimate_inversion`]'s, and the pictures of it, which
/// hold the start and the true model, and the model as it stands with its gradient. The true
/// model's forward runs come first and need less: they are the inversion's forward runs.
pub fn estimate_synthetic_inversion(cfg: &Config, base: &Path) -> Result<Memory> {
    // As `InversionView::new` takes it: the page's Gradient with stages is their first.
    let mut cfg = cfg.clone();
    cfg.inversion = cfg.inversion.map(InversionConfig::gradient_only);
    let cfg = &cfg;
    let m = estimate_inversion(cfg, base)?;
    let interior: u64 = cfg.grid.points.iter().map(|&n| n as u64).product();
    // The pictures show the gradient for vp, vs and ρ, not for a quality factor.
    let parameters = cfg.inversion.as_ref().map_or(0, |i| {
        i.parameters.iter().filter(|p| p.loss().is_none()).count()
    }) as u64;
    // vp, vs and ρ, and 1/Qp and 1/Qs with them where the model attenuates.
    let model = 4 * if cfg.model.attenuates() { 5 } else { 3 };
    let mut parts = m.parts;
    parts.extend([
        part(
            "pictures: the starting and the true model",
            2 * model * interior,
        ),
        part(
            "pictures: the model as it stands and its gradient",
            (model + 4 * parameters) * interior,
        ),
    ]);
    Ok(Memory::of(parts))
}

/// The most a GPU run (`run --gpu`, [`crate::cuda`]) keeps of the receivers' readings on the
/// device before it fetches them.
pub const GPU_RECEIVER_BUFFER: u64 = 64 << 20;

/// A run planned from its configuration alone, allocating nothing: what `vibe-rations plan`
/// prints, `POST /api/plan` answers and the web page's plan shows. Its grid, time step, steps,
/// accuracy and warnings are what [`Simulation::new`] would give, and it refuses what that
/// would refuse, except a model's unphysical values, which are found node by node as the model
/// is built; its memory is what each way of running it would need, and its disk what a run
/// writes. So it answers at once for runs far larger than this machine.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preview {
    /// Nodes along x, y and z.
    pub points: [usize; 3],
    /// Metres between them.
    pub spacing: [f64; 3],
    /// From the first node to the last along each axis, in metres.
    pub extent: [f64; 3],
    /// One node across y: a 2D run in the x–z plane.
    pub is_2d: bool,
    pub nodes: Nodes,
    /// Order of the spatial derivatives, and how their coefficients were chosen.
    pub order: usize,
    pub coefficients: Coefficients,
    /// For optimised coefficients, the largest k·h they were designed for.
    pub band: Option<f64>,
    pub remove_time_dispersion: bool,
    /// The time step and the largest stable one, in seconds.
    pub dt: f64,
    pub dt_stable: f64,
    /// dt as a fraction of dt_stable, as `[time] courant` gives it.
    pub courant: f64,
    pub steps: usize,
    /// steps × dt, in seconds.
    pub duration: f64,
    /// Samples each trace records, `sample_interval` seconds apart.
    pub samples: usize,
    pub sample_interval: f64,
    /// Grid points per shortest wavelength, and the fewest that keep numerical dispersion
    /// small at this order ([`crate::simulation::min_points_per_wavelength`]).
    pub points_per_wavelength: f64,
    pub min_points_per_wavelength: f64,
    /// The sources' highest and dominant frequencies, in Hz.
    pub max_frequency: f64,
    pub dominant_frequency: f64,
    /// The slowest wave (vs, or vp where vs is 0) and the fastest P wave, in m/s. Where the
    /// model attenuates the fastest is a wave of infinite frequency, faster than the model's
    /// own vp: it sets the time step.
    pub slowest_wave: f64,
    pub vp_max: f64,
    /// Interior nodes × steps: a forward run's work, as speeds in Mcell/s count it.
    pub cell_updates: u64,
    pub sources: usize,
    pub receivers: usize,
    /// The recorded components: vx, vy, vz, p.
    pub components: Vec<String>,
    /// How the model attenuates, if it does (crate::attenuation): a run, a gradient and an
    /// inversion take it on the CPU or a GPU, the gradients replaying checkpoints; a step
    /// there can't be taken back, so [`Memories`] then has no rebuilt gradient or inversion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attenuation: Option<crate::attenuation::Summary>,
    pub warnings: Vec<String>,
    pub memory: Memories,
    pub disk: Disk,
}

/// A planned run's nodes, counted in 64 bits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Nodes {
    /// The grid's: nx × ny × nz.
    pub interior: u64,
    /// With the halo the stencil reads around them: what each array holds.
    pub padded: u64,
    /// The halo's width.
    pub halo: usize,
    /// Absorbing-layer nodes along x, y and z, both ends together.
    pub layers: [usize; 3],
    /// Nodes inside the absorbing layers.
    pub in_layers: u64,
}

/// A planned run's memory, each way of running it: [`Memory`]'s parts, what it holds
/// throughout and its peak, in bytes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Memories {
    /// `run`: the forward run as configured, every source at once.
    pub run: Memory,
    /// `run --shots`: one shot, each source alone (the most any shot needs).
    pub shot: Memory,
    /// `gradient`, by how it gets the forward wavefield back.
    pub gradient: Gradients,
    /// `invert`, with the forward wavefield rebuilt or replayed; none without `[inversion]`,
    /// or with one `invert` refuses.
    pub invert: Option<Inversions>,
    /// Why `invert` refuses the `[inversion]` there is: the run's words.
    pub invert_refused: Option<String>,
    /// `run --gpu`: bytes on the GPU. The wavefield, the material and the layers' memory (what
    /// it checks before it starts), the layers' profiles, the sponge, the sources' values and
    /// [`GPU_RECEIVER_BUFFER`] for the receivers' readings, the most they take; not the
    /// operators' weights, 16 bytes each, a few dozen a source or receiver.
    pub gpu_device: u64,
}

/// A gradient run's memory ([`Plan::strategy_memory`]), with the defaults `gradient` takes.
/// Where the model attenuates only the replays, `checkpoints` and `gpu_device`, are runs
/// that would be taken: a step there isn't taken back.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gradients {
    /// Replayed from checkpoints (the default).
    pub checkpoints: Memory,
    /// Rebuilt backwards from the band around the layers (`--reconstruct`); none where the
    /// model attenuates, which the run refuses in `surface_refused`'s words.
    pub reconstruct: Option<Memory>,
    /// Rebuilt inside a surface (`--surface`), approximately; none where the surface doesn't
    /// fit inside the layers (every 2D grid) or the model attenuates, which the run refuses.
    pub surface: Option<Memory>,
    /// Why `--surface` is refused, where it is: the run's words.
    pub surface_refused: Option<String>,
    /// `gradient --gpu`: bytes on the GPU ([`Plan::gpu_gradient_bytes`]), replaying
    /// checkpoints; the checkpoints are the host's.
    pub gpu_device: u64,
    /// `gradient --gpu --reconstruct`: bytes on the GPU ([`Plan::gpu_reconstruct_bytes`]),
    /// rebuilding from the band; the band's records and the checkpoints are the host's. A GPU
    /// doesn't rebuild inside a surface, and where the model attenuates this is the figure
    /// of a run that is refused.
    pub gpu_reconstruct_device: u64,
}

/// An inversion's memory ([`estimate_inversion`]) and size.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Inversions {
    /// Its gradient runs rebuild the forward wavefield (`reconstruct = true`, the default);
    /// none where the model attenuates, which nothing rebuilds.
    pub reconstruct: Option<Memory>,
    /// They replay it from checkpoints (`reconstruct = false`).
    pub checkpoints: Memory,
    /// Whether `[inversion] reconstruct` is on: which of the two it needs.
    pub reconstructs: bool,
    /// One per source.
    pub shots: usize,
    /// Iterations over all its stages, at most.
    pub iterations: usize,
    /// Its stages, each starting with a gradient run per shot.
    pub stages: usize,
    /// Iterations whose step is a guess, the gradient scaled to `initial_step`, which a
    /// forward run per shot tries before the iteration's gradient run: the first of each
    /// stage that has any, and all of them where L-BFGS remembers no steps (`memory = 0`).
    /// A step L-BFGS scales is tried with the iteration's gradient run itself.
    pub guessed_steps: usize,
    /// Forward runs at each stage's start for the receivers' side of the illumination
    /// (`receiver_runs`; none without `precondition`).
    pub receiver_runs: usize,
    /// Gradient runs per shot at each stage's start for the Gauss–Newton Hessian's diagonal
    /// (`hessian_probes`; none without `precondition`).
    pub hessian_probes: usize,
    /// The inverted parameters at their free nodes.
    pub unknowns: u64,
    /// `invert --gpu`: bytes on the GPU, the most a shot's gradient run holds there
    /// ([`Plan::gpu_gradient_bytes`] with one source, replaying checkpoints, unless
    /// `reconstruct = true` is written: then [`Plan::gpu_reconstruct_bytes`]'s). Each run (a
    /// shot's gradient, its Hessian probes' gradients, which go the same way, a line search's
    /// forward run, which holds less) opens the card afresh, one at a time.
    pub gpu_device: u64,
}

/// What a planned run writes, in bytes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Disk {
    /// The traces: a `.npy` file per component, time.npy and receivers.csv. Exact.
    pub traces: u64,
    /// A gather's picture per component, with two receivers or more: PNGs, at most this
    /// (their size uncompressed; usually far less).
    pub gathers: u64,
    /// Each snapshot series in each format.
    pub snapshots: Vec<SnapshotFiles>,
    /// run.json, about.
    pub run_json: u64,
    /// Three arrays on the grid (vp, vs and rho, or their gradients): what `gradient` and
    /// `invert` write besides.
    pub model: u64,
    /// What `run` writes, at most: the traces, gathers, snapshots and run.json. Each shot of
    /// `run --shots` writes as much again.
    pub total: u64,
}

/// One snapshot series' files in one format.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SnapshotFiles {
    /// vx, vy, vz or p.
    pub field: String,
    /// xy, xz, yz or volume.
    pub plane: String,
    /// The node along the plane's normal; none for a volume.
    pub index: Option<usize>,
    /// npy or png.
    pub format: String,
    pub count: usize,
    /// All of them: exact for npy, at most for png.
    pub bytes: u64,
}

/// Plans the run `cfg` describes without building it ([`Preview`]): its model's extremes come
/// from its layers and spheres, or from its files, read once from `files`.
pub fn preview(cfg: &Config, files: Files) -> Result<Preview> {
    let grid = Simulation::grid(cfg)?;
    let [vp_max, slowest] = extremes(cfg, grid, files)?;
    let timing = timing(cfg, &grid, vp_max, slowest)?;
    let layout = layout(cfg, &grid, &timing, vp_max)?;
    let plan = Plan::new(cfg, grid, timing.steps)?;
    let run = plan.memory();
    let attenuation = match cfg.model.attenuates() {
        true => Some(simulation::mechanisms(cfg)?.summary()),
        false => None,
    };

    // Each shot has its own time step only with optimised coefficients designed for its own
    // wavelet; shots with the same highest frequency are alike.
    let mut shot: Option<Memory> = None;
    let mut seen = Vec::new();
    for s in 0..cfg.sources.len() {
        let one = cfg.shot(s)?;
        let f_max = one.sources[0].wavelet.wavelet()?.max_frequency();
        if seen.contains(&f_max.to_bits()) {
            continue;
        }
        seen.push(f_max.to_bits());
        let steps = simulation::timing(&one, &grid, vp_max, slowest)?.steps;
        let m = Plan::new(&one, grid, steps)?.memory();
        if shot.as_ref().is_none_or(|w| m.peak > w.peak) {
            shot = Some(m);
        }
    }

    // As a gradient run would take or refuse each: where the model attenuates, nothing
    // rebuilds the forward wavefield.
    let surface = plan.strategy_memory(Strategy::Surface {
        segment: None,
        inset: None,
    });
    let gradient = Gradients {
        checkpoints: plan.gradient_memory(None),
        reconstruct: plan
            .strategy_memory(Strategy::Reconstruct { segment: None })
            .ok(),
        surface_refused: surface.as_ref().err().map(|e| format!("{e:#}")),
        surface: surface.ok(),
        gpu_device: plan.gpu_gradient_bytes(cfg.sources.len()),
        gpu_reconstruct_device: plan.gpu_reconstruct_bytes(cfg.sources.len()),
    };
    // Planned apart: an [inversion] that `invert` would refuse leaves the run, which takes no
    // notice of it, planned, and says why.
    let (invert, invert_refused) = match &cfg.inversion {
        None => (None, None),
        Some(settings) => match inversions(cfg, grid, &timing, settings) {
            Ok(i) => (Some(i), None),
            Err(e) => (None, Some(format!("{e:#}"))),
        },
    };

    let interior = plan.interior_nodes();
    let inside: u64 = plan.interior.iter().map(|r| r.len() as u64).product();
    let disk = disk(cfg, &grid, &timing, &layout, &run);
    let components: Vec<String> = cfg
        .receivers
        .components
        .iter()
        .map(|c| c.name().to_string())
        .collect();
    Ok(Preview {
        points: grid.n,
        spacing: grid.h,
        extent: grid.extent(),
        is_2d: grid.is_2d(),
        nodes: Nodes {
            interior,
            padded: plan.padded_nodes(),
            halo: grid.halo,
            layers: plan.layer_nodes,
            in_layers: interior - inside,
        },
        order: cfg.scheme.order,
        coefficients: cfg.scheme.coefficients,
        band: timing.stencil.band(),
        remove_time_dispersion: cfg.scheme.remove_time_dispersion,
        dt: timing.dt,
        dt_stable: timing.dt_stable,
        courant: timing.dt / timing.dt_stable,
        steps: timing.steps,
        duration: timing.steps as f64 * timing.dt,
        samples: layout.samples,
        sample_interval: cfg.output.record_every as f64 * timing.dt,
        points_per_wavelength: timing.ppw,
        min_points_per_wavelength: min_points_per_wavelength(
            cfg.scheme.order,
            cfg.scheme.coefficients,
        ),
        max_frequency: timing.f_max,
        dominant_frequency: timing.f_dominant,
        slowest_wave: slowest,
        vp_max,
        cell_updates: interior * timing.steps as u64,
        sources: cfg.sources.len(),
        receivers: layout.receivers.len(),
        components,
        attenuation,
        warnings: layout.warnings,
        memory: Memories {
            gpu_device: plan.gpu_bytes(cfg.sources.len()),
            shot: shot.expect("timing refuses a configuration without sources"),
            run,
            gradient,
            invert,
            invert_refused,
        },
        disk,
    })
}

/// An inversion's memory both ways and its size ([`Inversions`]), refused as setting it up
/// refuses its `[inversion]` alone (`inversion::check_settings`).
fn inversions(
    cfg: &Config,
    grid: Grid,
    timing: &Timing,
    settings: &InversionConfig,
) -> Result<Inversions> {
    let stages = crate::inversion::check_settings(settings, cfg.sources.len())?;
    let reconstructs = rebuilds(cfg, settings)?;
    let memory = |reconstruct: bool| inversion_memory(cfg, grid, timing, Some(reconstruct));
    let preconditioned = |runs: usize| if settings.precondition { runs } else { 0 };
    Ok(Inversions {
        // A model that attenuates is replayed from checkpoints alone.
        reconstruct: match cfg.model.attenuates() {
            true => None,
            false => Some(memory(true)?),
        },
        checkpoints: memory(false)?,
        reconstructs,
        shots: cfg.sources.len(),
        iterations: stages.iter().map(|s| s.iterations).sum(),
        stages: stages.len(),
        guessed_steps: match settings.memory {
            0 => stages.iter().map(|s| s.iterations).sum(),
            _ => stages.iter().filter(|s| s.iterations > 0).count(),
        },
        receiver_runs: preconditioned(settings.receiver_runs),
        hessian_probes: preconditioned(settings.hessian_probes),
        unknowns: unknowns(cfg, &grid, settings),
        // Every shot runs with the time step they all set, as `inversion_memory` plans it.
        gpu_device: {
            let shot = Plan::new(&cfg.shot(0)?, grid, timing.steps)?;
            // The Hessian's probes are gradient runs as the shots' are.
            match settings.reconstruct {
                Some(true) => shot.gpu_reconstruct_bytes(1),
                _ => shot.gpu_gradient_bytes(1),
            }
        },
    })
}

impl Preview {
    /// The plan for people, as `vibe-rations plan` prints it: the run's grid, time step,
    /// accuracy and outputs, then the memory each way of running it needs, marked where it is
    /// more than `available`, and what it writes. The warnings are left to the caller.
    pub fn summary(&self, available: Option<u64>) -> String {
        let mut s = String::new();
        let [nx, ny, nz] = self.points;
        let [dx, dy, dz] = self.spacing;
        let [ex, ey, ez] = self.extent;
        let plane = if self.is_2d {
            ": 2D, the x–z plane"
        } else {
            ""
        };
        let _ = writeln!(
            s,
            "grid      {nx} × {ny} × {nz} nodes{plane}, spacing {dx} × {dy} × {dz} m, extent \
             {ex} × {ey} × {ez} m"
        );
        let n = &self.nodes;
        let _ = writeln!(
            s,
            "nodes     {} on the grid, {} with the halo, {:.0}% of them in the absorbing layers",
            count(n.interior),
            count(n.padded),
            100.0 * n.in_layers as f64 / n.interior.max(1) as f64
        );
        let _ = writeln!(
            s,
            "time      dt {:.4} ms ({:.0}% of the {:.4} ms limit), {} steps to {:.3} s",
            self.dt * 1e3,
            100.0 * self.courant,
            self.dt_stable * 1e3,
            count(self.steps as u64),
            self.duration
        );
        let _ = writeln!(
            s,
            "accuracy  {:.1} points per shortest wavelength{} ({:.0} m/s at {:.1} Hz), order-{} \
             stencils{}",
            self.points_per_wavelength,
            if self.points_per_wavelength < self.min_points_per_wavelength {
                format!(
                    ", fewer than the {} it wants",
                    self.min_points_per_wavelength
                )
            } else {
                format!(", {} or more wanted", self.min_points_per_wavelength)
            },
            self.slowest_wave,
            self.max_frequency,
            self.order,
            match self.band {
                Some(b) => format!(" optimised up to k·h = {b:.2}"),
                None => String::new(),
            }
        );
        if let Some(a) = &self.attenuation {
            let _ = writeln!(s, "loss      {}", a.line());
        }
        let _ = writeln!(
            s,
            "output    {} source(s), {} receiver(s) × {} samples of {}, {} snapshot series",
            self.sources,
            count(self.receivers as u64),
            count(self.samples as u64),
            if self.components.is_empty() {
                "nothing".to_string()
            } else {
                self.components.join(", ")
            },
            self.disk
                .snapshots
                .iter()
                .map(|f| (&f.field, &f.plane, f.index))
                .collect::<std::collections::BTreeSet<_>>()
                .len()
        );
        let _ = writeln!(
            s,
            "work      {:.3e} cell updates a run",
            self.cell_updates as f64
        );
        let m = &self.memory;
        let mut rows: Vec<(u64, String)> = vec![(m.run.peak, "run".into())];
        if self.sources > 1 {
            rows.push((m.shot.peak, "run --shots, a shot at a time".into()));
        }
        let g = &m.gradient;
        // A model that attenuates: its gradient replays checkpoints on the CPU, as a step
        // there can't be taken back, and nothing else takes it yet but `run`.
        let elastic = self.attenuation.is_none();
        rows.push((g.checkpoints.peak, "gradient".into()));
        if let Some(rebuilt) = &g.reconstruct {
            rows.push((rebuilt.peak, "gradient --reconstruct".into()));
        }
        if let (Some(surface), true) = (&g.surface, elastic) {
            rows.push((surface.peak, "gradient --surface".into()));
        }
        if let Some(i) = &m.invert {
            let (now, other) = match &i.reconstruct {
                Some(rebuilt) if i.reconstructs => (rebuilt, Some(&i.checkpoints)),
                rebuilt => (&i.checkpoints, rebuilt.as_ref()),
            };
            rows.push((
                now.peak,
                format!(
                    "invert ({}, {})",
                    counted(i.shots, "shot", "shots"),
                    counted(i.iterations, "iteration", "iterations")
                ),
            ));
            if let Some(other) = other {
                rows.push((
                    other.peak,
                    format!("invert with reconstruct = {}", !i.reconstructs),
                ));
            }
        }
        for (r, (bytes, what)) in rows.iter().enumerate() {
            let over = match available {
                Some(a) if *bytes > a => ": more than is available",
                _ => "",
            };
            let label = if r == 0 { "memory" } else { "" };
            let _ = writeln!(s, "{label:<6}  {:>10}  {what}{over}", human(*bytes));
        }
        if let (Some(why), true) = (&g.surface_refused, elastic) {
            let _ = writeln!(s, "        {:>10}  gradient --surface: refused, {why}", "–");
        }
        if let Some(why) = &m.invert_refused {
            let _ = writeln!(s, "        {:>10}  invert: refused, {why}", "–");
        }
        let _ = writeln!(
            s,
            "        {:>10}  run --gpu: on the GPU, at most",
            human(m.gpu_device)
        );
        let _ = writeln!(
            s,
            "        {:>10}  gradient --gpu: on the GPU, at most",
            human(g.gpu_device)
        );
        if elastic {
            let _ = writeln!(
                s,
                "        {:>10}  gradient --gpu --reconstruct: on the GPU, at most",
                human(g.gpu_reconstruct_device)
            );
        } else {
            let _ = writeln!(
                s,
                "        {:>10}  gradient --reconstruct, --surface: refused, a step in a model \
                 that attenuates (qp, qs) can't be taken back",
                "–"
            );
        }
        if let Some(i) = &m.invert {
            let _ = writeln!(
                s,
                "        {:>10}  invert --gpu: on the GPU, a shot at a time, at most",
                human(i.gpu_device)
            );
        }
        if let Some(a) = available {
            let _ = writeln!(s, "        {:>10}  available now", human(a));
        }
        let d = &self.disk;
        let snapshots: u64 = d.snapshots.iter().map(|f| f.bytes).sum();
        let _ = write!(
            s,
            "disk    {:>10}  run writes, at most: traces {}, gathers {}, snapshots {}, \
             run.json {}",
            human(d.total),
            human(d.traces),
            human(d.gathers),
            human(snapshots),
            human(d.run_json)
        );
        s
    }
}

/// What `run` writes for `cfg` ([`Disk`]).
fn disk(cfg: &Config, grid: &Grid, timing: &Timing, layout: &Layout, run: &Memory) -> Disk {
    let receivers = layout.receivers.len();
    let samples = layout.samples;
    let components = cfg.receivers.components.len() as u64;
    let traces = if receivers == 0 {
        0
    } else {
        // As `Simulation::write_outputs` writes them.
        let mut csv = String::from("receiver,x,y,z\n");
        for (n, p) in layout.receivers.iter().enumerate() {
            let [x, y, z] = [p[0] * grid.h[0], p[1] * grid.h[1], p[2] * grid.h[2]];
            let _ = writeln!(csv, "{n},{x},{y},{z}");
        }
        components * npy::file_len(&[receivers, samples])
            + npy::file_len(&[samples])
            + csv.len() as u64
    };
    let gathers = if receivers >= 2 {
        // As `image::write_gather` draws them.
        let column = (600 / receivers).clamp(1, 8);
        components * png_bound(receivers * column, samples.min(1000))
    } else {
        0
    };
    let [nx, ny, nz] = grid.n;
    let mut snapshots = Vec::new();
    for (s, &(index, every)) in cfg.snapshots.iter().zip(&layout.snapshots) {
        let count = timing.steps / every;
        let shape = match s.plane {
            PlaneKind::Xy => vec![ny, nx],
            PlaneKind::Xz => vec![nz, nx],
            PlaneKind::Yz => vec![nz, ny],
            PlaneKind::Volume => vec![nz, ny, nx],
        };
        let mut files = |format: &str, each: u64| {
            snapshots.push(SnapshotFiles {
                field: s.field.name().to_string(),
                plane: s.plane.name().to_string(),
                index: s.plane.normal().map(|_| index),
                format: format.to_string(),
                count,
                bytes: count as u64 * each,
            })
        };
        if s.formats.contains(&Format::Npy) {
            files("npy", npy::file_len(&shape));
        }
        if s.formats.contains(&Format::Png) && s.plane != PlaneKind::Volume {
            // As `image::write_section` scales them.
            let (h, w) = (shape[0], shape[1]);
            let scale = (512 / w.max(h)).max(1);
            files("png", png_bound(w * scale, h * scale));
        }
    }
    let run_json = run_json(cfg, grid, timing, layout, run);
    let model = 3 * npy::file_len(&grid.shape());
    let total = traces + gathers + snapshots.iter().map(|f| f.bytes).sum::<u64>() + run_json;
    Disk {
        traces,
        gathers,
        snapshots,
        run_json,
        model,
        total,
    }
}

/// The most an RGB PNG of `w` × `h` pixels takes: its rows unfiltered and uncompressed, and
/// room for its chunks and the compressor's framing.
fn png_bound(w: usize, h: usize) -> u64 {
    let raw = h as u64 * (1 + 3 * w as u64);
    raw + raw / 64 + 256
}

/// About the bytes of the run's run.json: [`RunInfo`] as the run writes it, but with the
/// model's ranges, which only building it finds, made of its extremes.
fn run_json(cfg: &Config, grid: &Grid, timing: &Timing, layout: &Layout, run: &Memory) -> u64 {
    let slowest = [timing.slowest; 2];
    let info = RunInfo {
        points: grid.n,
        spacing: grid.h,
        extent: grid.extent(),
        vp_range: slowest,
        vs_range: slowest,
        rho_range: slowest,
        dt: timing.dt,
        dt_stable: timing.dt_stable,
        steps: timing.steps,
        duration: timing.steps as f64 * timing.dt,
        max_frequency: timing.f_max,
        slowest_wave: timing.slowest,
        points_per_wavelength: timing.ppw,
        pml_width: cfg.boundary.pml_width,
        free_surface: cfg.boundary.free_surface,
        order: cfg.scheme.order,
        remove_time_dispersion: cfg.scheme.remove_time_dispersion,
        coefficients: cfg.scheme.coefficients,
        band: timing.stencil.band(),
        attenuation: match cfg.model.attenuates() {
            true => simulation::mechanisms(cfg).ok().map(|m| m.summary()),
            false => None,
        },
        kernels: Kernels::chosen(),
        subnormals: Subnormals::here(),
        device: None,
        // Numbers as long as most written (no clock is read: the browser has none).
        setup_seconds: Some(1.0 / 3.0),
        speed: Some(Speed {
            wall_seconds: 1.0 / 3.0,
            cell_updates: timing.steps as u64 * grid.interior_len() as u64,
            forward_runs: 1.0,
            mcells_per_second: 1.0 / 3.0,
            threads: 16,
            finished: 1_800_000_000,
            shared: false,
        }),
        memory_bytes: usize::try_from(run.peak).unwrap_or(usize::MAX),
        memory: run.clone(),
        sources: layout.sources.iter().map(|s| s.info.clone()).collect(),
        receivers: layout.receivers.len(),
        components: cfg
            .receivers
            .components
            .iter()
            .map(|c| c.name().to_string())
            .collect(),
        first_sample_time: 0.5 * timing.dt,
        sample_interval: cfg.output.record_every as f64 * timing.dt,
        samples: layout.samples,
        snapshots: cfg.snapshots.len(),
        slabs: None,
        warnings: layout.warnings.clone(),
    };
    serde_json::to_string_pretty(&info).map_or(0, |t| t.len() as u64 + 1)
}

fn plan(cfg: &Config, files: Files) -> Result<Plan> {
    let (grid, timing) = timed(cfg, files)?;
    Plan::new(cfg, grid, timing.steps)
}

/// The grid with its halo, and the run's timing, from the model's extremes.
fn timed(cfg: &Config, files: Files) -> Result<(Grid, Timing)> {
    let grid = Simulation::grid(cfg)?;
    let [vp_max, slowest] = extremes(cfg, grid, files)?;
    Ok((grid, timing(cfg, &grid, vp_max, slowest)?))
}

/// The fastest P speed the run steps and the model's slowest wave ([`Model::extremes_in`]),
/// as setting the run up finds them: where the model attenuates, the fastest is a wave of
/// infinite frequency.
pub(crate) fn extremes(cfg: &Config, grid: Grid, files: Files) -> Result<[f64; 2]> {
    let mechanisms = cfg
        .model
        .attenuates()
        .then(|| simulation::mechanisms(cfg))
        .transpose()?;
    Model::extremes_in(grid, &cfg.model, files, mechanisms.as_ref())
}

/// Nodes an inversion may change (`Inversion::new`): outside the absorbing layers, not above
/// `fixed_above` and not at or below `fixed_below`.
fn free_nodes(
    cfg: &Config,
    grid: &Grid,
    fixed_above: Option<f64>,
    fixed_below: Option<f64>,
) -> u64 {
    let b = &cfg.boundary;
    let [(x0, x1), (y0, y1), (top, w)] = layer_widths(grid, b.pml_width, b.free_surface);
    let [nx, ny, nz] = grid.n;
    let fixed = fixed_above.unwrap_or(f64::NEG_INFINITY);
    let bottom = fixed_below.unwrap_or(f64::INFINITY);
    let depths = (top..nz.saturating_sub(w))
        .filter(|&k| (fixed..bottom).contains(&(k as f64 * grid.h[2])))
        .count();
    [
        nx.saturating_sub(x0 + x1),
        ny.saturating_sub(y0 + y1),
        depths,
    ]
    .iter()
    .map(|&n| n as u64)
    .product()
}

/// Memory the system can still give this process. On Linux /proc/meminfo's MemAvailable, or
/// less if a cgroup (a container's memory limit) allows less; on macOS what `vm_stat` counts
/// as free or reclaimable ([`vm_stat_available`]).
pub fn available() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("/usr/bin/vm_stat")
            .output()
            .ok()?;
        vm_stat_available(&String::from_utf8_lossy(&out.stdout))
    }
    #[cfg(not(target_os = "macos"))]
    linux_available()
}

/// macOS's counterpart of MemAvailable from `vm_stat`'s output: the pages free, inactive,
/// speculative and purgeable, which the system hands over without swapping, times its page
/// size (16 KiB on Apple silicon, given in its first line).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn vm_stat_available(text: &str) -> Option<u64> {
    let page: u64 = text
        .lines()
        .next()?
        .split("page size of ")
        .nth(1)?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    let pages = |name: &str| -> Option<u64> {
        let line = text.lines().find(|l| l.starts_with(name))?;
        line.split(':')
            .nth(1)?
            .trim()
            .trim_end_matches('.')
            .parse()
            .ok()
    };
    let reclaimable =
        pages("Pages speculative").unwrap_or(0) + pages("Pages purgeable").unwrap_or(0);
    Some(page * (pages("Pages free")? + pages("Pages inactive")? + reclaimable))
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn linux_available() -> Option<u64> {
    let system = (|| {
        let text = std::fs::read_to_string("/proc/meminfo").ok()?;
        let line = text.lines().find(|l| l.starts_with("MemAvailable:"))?;
        let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
        Some(kib * 1024)
    })();
    let cgroup = (|| {
        let read = |f: &str| std::fs::read_to_string(format!("/sys/fs/cgroup/{f}")).ok();
        let max: u64 = read("memory.max")?.trim().parse().ok()?;
        let used: u64 = read("memory.current")?.trim().parse().ok()?;
        Some(max.saturating_sub(used))
    })();
    match (system, cgroup) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// A count for people, its thousands apart: 1,611.
fn count(n: u64) -> String {
    let digits = n.to_string();
    let mut s = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            s.push(',');
        }
        s.push(c);
    }
    s
}

/// `n` and the word for that many, for people: "1 shot", "5 shots".
pub fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Bytes for people: B, KiB, MiB or GiB.
pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KiB", "MiB", "GiB"];
    let mut v = bytes as f64;
    let mut unit = 0;
    while v >= 1024.0 && unit < UNITS.len() - 1 {
        v /= 1024.0;
        unit += 1;
    }
    match unit {
        0 => format!("{bytes} B"),
        _ if v < 10.0 => format!("{v:.2} {}", UNITS[unit]),
        _ => format!("{v:.0} {}", UNITS[unit]),
    }
}

/// Two amounts for people, a need and what there is for it say, as [`human`] writes them,
/// unless that writes them alike though they differ: then in MiB to a tenth, or in bytes.
/// "Needs 3.88 GiB and at most 3.88 GiB fits" helps nobody.
pub fn human_pair(a: u64, b: u64) -> [String; 2] {
    let pair = [human(a), human(b)];
    if pair[0] != pair[1] || a == b {
        return pair;
    }
    let mib = |v: u64| format!("{:.1} MiB", v as f64 / (1u64 << 20) as f64);
    let pair = [mib(a), mib(b)];
    if pair[0] != pair[1] {
        return pair;
    }
    [format!("{a} B"), format!("{b} B")]
}

impl Memory {
    /// The totals of `parts`, without those that hold nothing.
    fn of(mut parts: Vec<Part>) -> Self {
        parts.retain(|p| p.bytes > 0);
        let resident = parts.iter().filter(|p| !p.transient).map(|p| p.bytes).sum();
        let peak = resident
            + parts
                .iter()
                .filter(|p| p.transient)
                .map(|p| p.bytes)
                .max()
                .unwrap_or(0);
        Self {
            parts,
            resident,
            peak,
        }
    }

    /// The memory without its transient parts: what a run holds that writes no snapshots (the
    /// web page's).
    pub fn without_transients(mut self) -> Self {
        self.parts.retain(|p| !p.transient);
        Self::of(self.parts)
    }

    /// A table for people, one part a line, then the totals.
    pub fn table(&self) -> String {
        let mut s = String::new();
        for p in &self.parts {
            let _ = writeln!(
                s,
                "  {:>10}  {}{}",
                human(p.bytes),
                p.what,
                if p.transient { " (only then)" } else { "" }
            );
        }
        if self.peak > self.resident {
            let _ = writeln!(s, "  {:>10}  held throughout the run", human(self.resident));
        }
        let _ = write!(s, "  {:>10}  at most, plus a few MiB", human(self.peak));
        s
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_what_macos_can_hand_over_from_vm_stat() {
        // An Apple-silicon Mac's `vm_stat`, shortened.
        let text = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\n\
                    Pages free:                               10000.\n\
                    Pages active:                            500000.\n\
                    Pages inactive:                          200000.\n\
                    Pages speculative:                         3000.\n\
                    Pages throttled:                              0.\n\
                    Pages wired down:                        150000.\n\
                    Pages purgeable:                           7000.\n";
        assert_eq!(super::vm_stat_available(text), Some(16384 * 220_000));
        assert_eq!(super::vm_stat_available("no page size here"), None);
    }

    /// A plan's numbers read back from its JSON as they were: serde_json's default parser
    /// rounds some to the next double, and since the stencil's design took its maths from
    /// `libm` a plan's dt_stable, 0.0018200007773681566 s, was one, so the server's plan no
    /// longer matched `plan --json` (tests/remote.rs).
    #[test]
    fn a_plans_numbers_read_back_from_json_exactly() {
        let x = 0.0018200007773681566_f64;
        let text = serde_json::to_string(&x).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            value.as_f64().map(f64::to_bits),
            Some(x.to_bits()),
            "{text}"
        );
    }

    use super::*;
    use crate::simulation::Simulation;

    const BASE: &str = r#"
        [grid]
        points = [40, 36, 30]
        spacing = 10.0
        [time]
        duration = 0.2
        [boundary]
        pml_width = 8
        [[model.layer]]
        top = 0.0
        vp = 2000.0
        vs = 1000.0
        rho = 2000.0
        [[model.layer]]
        top = 150.0
        vp = 3500.0
        vs = 2000.0
        rho = 2400.0
        [[model.sphere]]
        center = [200.0, 180.0, 100.0]
        radius = 30.0
        vp = 1500.0
        vs = 0.0
        rho = 1000.0
        [[source]]
        position = [200.0, 180.0, 60.0]
        explosion = 1e12
        wavelet = { kind = "ricker", frequency = 10.0 }
        [[source]]
        position = [100.0, 100.0, 60.0]
        force = [0.0, 0.0, 1e9]
        wavelet = { kind = "ricker", frequency = 8.0 }
        [receivers]
        components = ["vx", "vz", "p"]
        [[receivers.line]]
        from = [100.0, 180.0, 0.0]
        to = [300.0, 180.0, 0.0]
        count = 11
        [output]
        record_every = 2
    "#;

    fn sim(text: &str) -> Simulation {
        Simulation::new(&Config::from_toml(text).unwrap(), Path::new(".")).unwrap()
    }

    /// [`BASE`] as a 2D run: one node across y, and everything on the plane y = 0.
    fn planar() -> String {
        BASE.replace("points = [40, 36, 30]", "points = [40, 1, 30]")
            .replace(", 180.0, ", ", 0.0, ")
            .replace("[100.0, 100.0, 60.0]", "[100.0, 0.0, 60.0]")
    }

    /// `text` with a shear Q in its upper layer and both in its lower one.
    fn lossy(text: &str) -> String {
        text.replace("vs = 1000.0\n", "vs = 1000.0\n        qs = 30.0\n")
            .replace(
                "vs = 2000.0\n",
                "vs = 2000.0\n        qp = 120.0\n        qs = 60.0\n",
            )
    }

    /// A model that attenuates is planned as it is set up, the time step from its unrelaxed
    /// speeds, and the plan says how Q is fitted and what takes it: `run`, and a gradient
    /// and an inversion that replay checkpoints, the Born run and the Hessian between nodes;
    /// rebuilt backwards they refuse it, as the plan says they would.
    #[test]
    fn a_model_that_attenuates_is_planned_and_what_takes_it_is_said() {
        let here = Path::new(".");
        let elastic = format!("{BASE}\n[inversion]\nobserved = \"o\"\niterations = 2");
        let text = lossy(&elastic);
        let cfg = Config::from_toml(&text).unwrap();
        let p = preview(&cfg, Files::Dir(here)).unwrap();
        let mut sim = Simulation::new(&cfg, here).unwrap();
        let i = &sim.info;
        assert_eq!((p.dt, p.dt_stable, p.steps), (i.dt, i.dt_stable, i.steps));
        assert_eq!(p.memory.run, i.memory);
        assert_eq!(p.warnings, i.warnings);
        // The time step follows a wave of infinite frequency, faster than the model's.
        let unlossy = preview(&Config::from_toml(&elastic).unwrap(), Files::Dir(here)).unwrap();
        assert!(p.vp_max > i.vp_range[1] && p.vp_max < 1.05 * i.vp_range[1]);
        assert!(p.dt < unlossy.dt && p.dt > 0.95 * unlossy.dt);
        assert!(p.memory.run.peak > unlossy.memory.run.peak);

        let a = p.attenuation.clone().unwrap();
        assert_eq!(Some(&a), i.attenuation.as_ref());
        assert_eq!(a.mechanisms, 3);
        assert_eq!(a.band, [p.max_frequency / 100.0, p.max_frequency]);
        assert_eq!(a.reference_frequency, p.dominant_frequency);
        assert_eq!(a.relaxation_frequencies.len(), 3);
        assert!(a.q_error > 0.01 && a.q_error < a.q_error_at_least && a.q_error_at_least < 0.08);
        assert_eq!(unlossy.attenuation, None);

        // It reads back from its JSON, and an elastic plan's JSON is what it was.
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Preview>(&json).unwrap(), p);
        assert!(json.contains("\"attenuation\":{\"mechanisms\":3"));
        assert!(
            !serde_json::to_string(&unlossy)
                .unwrap()
                .contains("attenuation")
        );
        assert!(
            serde_json::to_string(i)
                .unwrap()
                .contains("\"attenuation\"")
        );

        let said = p.summary(None);
        assert!(
            said.lines().any(|l| l.starts_with("loss      Q within")),
            "{said}"
        );
        assert!(sim.info.summary().contains("loss      Q within"));
        // A gradient is planned, replaying checkpoints further apart than an elastic run's
        // (each holds the mechanisms' memory), and no other way.
        let row = |said: &str, what: &str| said.lines().any(|l| l.ends_with(what));
        assert!(row(&said, "  gradient"), "{said}");
        assert!(!row(&said, "  gradient --reconstruct"), "{said}");
        assert!(row(&unlossy.summary(None), "  gradient --reconstruct"));
        let every = |p: &Preview| {
            let parts = &p.memory.gradient.checkpoints.parts;
            let checkpoints = parts.iter().find(|p| p.what.starts_with("checkpoints: "));
            checkpoints.unwrap().what.clone()
        };
        let steps = p.steps as f64;
        let wanted = |arrays: f64| format!(", every {} steps", (arrays * steps).sqrt().ceil());
        assert!(every(&p).contains(&wanted(9.0)), "{}", every(&p));
        assert!(every(&unlossy).contains(&wanted(3.0)));
        assert!(
            said.contains("gradient --reconstruct, --surface: refused, a step in a model"),
            "{said}"
        );
        // An inversion is planned too, its gradients replayed, with no other way beside it.
        assert!(row(&said, "invert (2 shots, 2 iterations)"), "{said}");
        assert!(!said.contains("invert with reconstruct"), "{said}");
        assert!(unlossy.summary(None).contains("invert with reconstruct"));
        let invert = p.memory.invert.as_ref().unwrap();
        assert!(!invert.reconstructs && invert.reconstruct.is_none());
        let g = &p.memory.gradient;
        assert!(g.reconstruct.is_none() && g.surface.is_none());
        assert!(g.surface_refused.as_ref().unwrap().contains("taken back"));
        assert!(invert.checkpoints.peak > p.memory.gradient.checkpoints.peak);
        // Asked to rebuild, it is refused as the inversion refuses it.
        let rebuilding = text.replace("iterations = 2", "iterations = 2\nreconstruct = true");
        let asked = Config::from_toml(&rebuilding).unwrap();
        let refused = preview(&asked, Files::Dir(here)).unwrap();
        let why = refused.memory.invert_refused.clone().unwrap();
        assert!(why.contains("can't be taken back"), "{why}");
        assert_eq!(refused.memory.invert, None);
        // A forward run goes on a GPU too, where it holds the mechanisms' memory as well;
        // and so do a gradient and an inversion, replaying checkpoints there as here.
        assert!(said.contains("run --gpu: on the GPU"), "{said}");
        assert!(said.contains("gradient --gpu: on the GPU"), "{said}");
        assert!(!said.contains("gradient --gpu --reconstruct"), "{said}");
        assert!(said.contains("invert --gpu: on the GPU"), "{said}");
        let more = 4 * (5 * p.nodes.padded + 6 * 3 * p.nodes.interior);
        assert!(p.memory.gpu_device >= unlossy.memory.gpu_device + more);
        assert!(unlossy.summary(None).contains("run --gpu: on the GPU"));
        // The adjoint run holds as much more again, and what it keeps of its relaxed strain
        // in the adjoint strain's place; the sums for 1/Q come with the rest.
        let on_gpu = |p: &Preview| p.memory.gradient.gpu_device - p.memory.gpu_device;
        assert!(on_gpu(&p) > on_gpu(&unlossy) + more + 4 * 6 * p.nodes.padded);

        let nothing = |r: &crate::receiver::Receivers| Ok((0.0, r.traces.clone()));
        // A step in such a medium isn't taken back, so no gradient rebuilds its forward run,
        // and the plan refuses it in the run's words.
        let plan = Plan::new(&cfg, sim.solver.grid(), sim.steps).unwrap();
        for strategy in [
            Strategy::Reconstruct { segment: None },
            Strategy::Surface {
                segment: None,
                inset: None,
            },
        ] {
            let rebuilt = crate::gradient::gradient_with(&mut sim, nothing, strategy);
            let said = format!("{:#}", rebuilt.err().unwrap());
            assert!(said.contains("can't be taken back"), "{said}");
            let planned = plan.strategy_memory(strategy).err().unwrap();
            assert_eq!(format!("{planned:#}"), said);
        }
        assert!(
            plan.strategy_memory(Strategy::Checkpoints { every: None })
                .is_ok()
        );
        // The adjoint run itself takes it: the same step, on the residuals.
        let residuals = sim.receivers.traces.clone();
        assert!(crate::adjoint::Adjoint::new(&sim, residuals).is_ok());
        let n = sim.solver.grid().interior_len();
        let change = crate::born::Change {
            rho: vec![1.0; n],
            lambda: vec![0.0; n],
            mu: vec![0.0; n],
            loss: None,
        };
        // The Born run takes it too, the change of 1/Q that the model's change makes with it.
        let mut beside = Simulation::new(&cfg, here).unwrap();
        assert!(crate::born::born(&mut beside, &change).is_ok());
        // And so does the Hessian between nodes, whose Born runs scatter what the gradient
        // run kept at the positions.
        let mut beside = Simulation::new(&cfg, here).unwrap();
        let block = crate::hessian::hessian_block(
            &mut beside,
            &[n / 2],
            nothing,
            |t| Ok(t.to_vec()),
            None,
            1,
        );
        assert!(block.is_ok());
        // An inversion asked to rebuild says what the plan said.
        let settings = asked.inversion.clone().unwrap();
        let start = sim.solver.model().clone();
        let observed = cfg
            .sources
            .iter()
            .map(|_| sim.receivers.traces.clone().into());
        let inversion = crate::inversion::Inversion::new(
            &asked,
            start,
            observed.collect(),
            &settings,
            crate::inversion::Compute::Cpu,
        );
        assert_eq!(format!("{:#}", inversion.err().unwrap()), why);
        // Nothing stepped: the run is still at rest for `run` to take, or a gradient
        // replayed from checkpoints.
        assert_eq!(sim.solver.step, 0);
        let run = crate::gradient::gradient(&mut sim, nothing, None).unwrap();
        assert!(sim.receivers.traces.iter().flatten().any(|&v| v != 0.0));
        assert!(run.gradient.mu.iter().any(|&g| g != 0.0));
        assert_eq!(run.checkpoint_every, (9.0 * steps).sqrt().ceil() as usize);
    }

    /// The estimate, made without building anything, counts exactly what a run allocates.
    #[test]
    fn counts_what_a_run_allocates() {
        let volume =
            "[[snapshot]]\nfield = \"vz\"\nplane = \"volume\"\ninterval = 0.1\nformats = [\"npy\"]";
        for (base, extra) in [
            (BASE.to_string(), ""),
            (
                BASE.to_string(),
                "[scheme]\nremove_time_dispersion = false\norder = 4",
            ),
            (BASE.to_string(), volume),
            (planar(), ""),
            (planar(), volume),
            // Models that attenuate: the 1/Q arrays and each mechanism's memory.
            (lossy(BASE), ""),
            (lossy(BASE), "[attenuation]\nmechanisms = 2"),
            (
                lossy(&planar()).replace("pml_width = 8", "pml_width = 8\nfree_surface = true"),
                "[attenuation]\nmechanisms = 5\nband = [0.05, 50.0]",
            ),
        ] {
            let text = format!("{base}\n{extra}");
            let cfg = Config::from_toml(&text).unwrap();
            let m = estimate(&cfg, Path::new(".")).unwrap();
            let s = sim(&text);
            assert_eq!(s.solver.relaxation().is_some(), base.contains("qs"));
            let series: usize = s
                .sources
                .iter()
                .map(|x| x.series.as_ref().map_or(0, Vec::len))
                .sum();
            let traces: usize = s.receivers.traces.iter().map(Vec::len).sum();
            let allocated = (s.solver.memory_bytes() + 8 * series + 4 * traces) as u64;
            assert_eq!(m.resident, allocated, "{text}");
            assert_eq!(s.info.memory, m, "{text}");
            if extra.contains("volume") {
                assert_eq!(
                    m.peak,
                    m.resident + 32 * s.solver.grid().interior_len() as u64
                );
            } else {
                assert_eq!(m.peak, m.resident);
            }
        }
    }

    /// A gradient run's plan counts what `gradient` holds at its peak, with the observed
    /// traces: with and without pressure, the transform, a free surface (and its sponge), and
    /// with the default interval and one that leaves a short last segment; and in media that
    /// attenuate, with three mechanisms and five, with and without a free surface, in 2D too.
    #[test]
    fn counts_what_a_gradient_run_allocates() {
        let free_surface = BASE.replace("pml_width = 8", "pml_width = 8\nfree_surface = true");
        let walls = BASE.replace("pml_width = 8", "pml_width = 8\nfree_surface = false");
        let velocity_only = BASE.replace(r#"["vx", "vz", "p"]"#, r#"["vx", "vz"]"#);
        for (text, every) in [
            (BASE.to_string(), None),
            (
                format!("{BASE}\n[scheme]\nremove_time_dispersion = false\norder = 4"),
                None,
            ),
            (free_surface.clone(), Some(7)),
            (velocity_only, Some(1000)),
            (planar(), None),
            (lossy(BASE), None),
            (lossy(&free_surface), Some(7)),
            (
                format!("{}\n[attenuation]\nmechanisms = 5", lossy(&walls)),
                None,
            ),
            (lossy(&planar()), Some(1000)),
        ] {
            let cfg = Config::from_toml(&text).unwrap();
            let strategy = Strategy::Checkpoints { every };
            let m = estimate_gradient_with(&cfg, Path::new("."), strategy).unwrap();
            let mut s = sim(&text);
            let observed = s.receivers.traces.clone();
            let weights = vec![1.0; observed.len()];
            let run = crate::gradient::gradient(
                &mut s,
                |r| crate::gradient::l2_misfit(&r.traces, &observed, &weights),
                every,
            )
            .unwrap();
            let held = run.memory_bytes + 4 * observed.iter().map(Vec::len).sum::<usize>();
            assert_eq!(m.peak, held as u64, "{every:?}\n{}", m.table());
            assert_eq!(m.peak, m.resident);
            let forward = estimate(&cfg, Path::new(".")).unwrap();
            assert!(m.peak > 3 * forward.peak);
        }
    }

    /// A gradient run that rebuilds the forward wavefield is counted exactly too: with the
    /// default segments, seven-step ones and the whole run as one; with layers all round
    /// (a band above too) and at order 4.
    #[test]
    fn counts_what_a_rebuilding_gradient_run_allocates() {
        use crate::gradient::{Strategy, gradient_with, l2_misfit};
        let walls = BASE.replace("pml_width = 8", "pml_width = 8\nfree_surface = false");
        for (text, segment) in [
            (BASE.to_string(), None),
            (BASE.to_string(), Some(7)),
            (BASE.to_string(), Some(1 << 30)),
            (walls, None),
            (format!("{BASE}\n[scheme]\norder = 4"), Some(5)),
            (planar(), None),
            (
                planar().replace("pml_width = 8", "pml_width = 8\nfree_surface = false"),
                Some(7),
            ),
        ] {
            let strategy = Strategy::Reconstruct { segment };
            let cfg = Config::from_toml(&text).unwrap();
            let m = estimate_gradient_with(&cfg, Path::new("."), strategy).unwrap();
            let mut s = sim(&text);
            let observed = s.receivers.traces.clone();
            let weights = vec![1.0; observed.len()];
            let run = gradient_with(
                &mut s,
                |r| l2_misfit(&r.traces, &observed, &weights),
                strategy,
            )
            .unwrap();
            let held = run.memory_bytes + 4 * observed.iter().map(Vec::len).sum::<usize>();
            assert_eq!(m.peak, held as u64, "{segment:?}\n{}", m.table());
            let Strategy::Reconstruct { segment: Some(k) } = run.strategy else {
                panic!("{:?}", run.strategy)
            };
            assert!(
                m.table().contains(&format!("layers for {k} steps")),
                "{}",
                m.table()
            );
        }
        // Rebuilt inside a surface: the same cases, and one further in.
        for (text, segment, inset) in [
            (BASE.to_string(), None, None),
            (BASE.to_string(), Some(7), None),
            (BASE.to_string(), Some(1 << 30), None),
            (
                BASE.replace("pml_width = 8", "pml_width = 8\nfree_surface = false"),
                None,
                None,
            ),
            (format!("{BASE}\n[scheme]\norder = 4"), Some(5), Some(3)),
        ] {
            let strategy = Strategy::Surface { segment, inset };
            let cfg = Config::from_toml(&text).unwrap();
            let m = estimate_gradient_with(&cfg, Path::new("."), strategy).unwrap();
            let mut s = sim(&text);
            let observed = s.receivers.traces.clone();
            let weights = vec![1.0; observed.len()];
            let run = gradient_with(
                &mut s,
                |r| l2_misfit(&r.traces, &observed, &weights),
                strategy,
            )
            .unwrap();
            let held = run.memory_bytes + 4 * observed.iter().map(Vec::len).sum::<usize>();
            assert_eq!(m.peak, held as u64, "{segment:?} {inset:?}\n{}", m.table());
            let Strategy::Surface {
                segment: Some(k), ..
            } = run.strategy
            else {
                panic!("{:?}", run.strategy)
            };
            assert!(
                m.table().contains(&format!("records for {k} steps")),
                "{}",
                m.table()
            );
        }
        // Saved for the whole run, the band of this small grid outweighs the checkpoints it
        // spares; split into segments, it needs less than replaying from checkpoints.
        let cfg = Config::from_toml(BASE).unwrap();
        let plan = |s| {
            estimate_gradient_with(&cfg, Path::new("."), s)
                .unwrap()
                .peak
        };
        let replay = plan(Strategy::Checkpoints { every: None });
        let whole = plan(Strategy::Reconstruct {
            segment: Some(1 << 30),
        });
        let segments = plan(Strategy::Reconstruct { segment: None });
        assert!(
            segments < replay && segments <= whole,
            "{segments} {replay} {whole}"
        );
        // A surface's records are a quarter of the band's at order 8, so they need less
        // still.
        let surface = plan(Strategy::Surface {
            segment: None,
            inset: None,
        });
        assert!(surface < segments, "{surface} {segments}");
    }

    /// An inversion's plan counts what it holds at its peak, a gradient run after a step with
    /// L-BFGS's memory full, from its configuration alone: two shots recording velocity and
    /// pressure, the top held fixed, the gradient preconditioned; and in a model that
    /// attenuates, whose gradients replay checkpoints that hold the mechanisms' memory,
    /// its quality factors held or among the unknowns.
    #[test]
    fn counts_what_an_inversion_allocates() {
        use crate::inversion::{Compute, Inversion, Observed};
        let model = |vs: f64, stages: &str| {
            format!(
                r#"
                [grid]
                points = [30, 28, 24]
                spacing = 10.0
                [time]
                duration = 0.2
                [boundary]
                pml_width = 6
                [output]
                record_every = 2
                [[model.layer]]
                top = 0.0
                vp = 2200.0
                vs = 1200.0
                rho = 2000.0
                [[model.sphere]]
                center = [150.0, 140.0, 120.0]
                radius = 30.0
                vp = 2200.0
                vs = {vs}
                rho = 2000.0
                [[source]]
                position = [90.0, 140.0, 70.0]
                force = [0.0, 0.0, 1e9]
                wavelet = {{ kind = "ricker", frequency = 14.0 }}
                [[source]]
                position = [210.0, 120.0, 70.0]
                explosion = 1e12
                wavelet = {{ kind = "ricker", frequency = 14.0 }}
                [receivers]
                components = ["vx", "vz", "p"]
                [[receivers.line]]
                from = [80.0, 140.0, 100.0]
                to = [220.0, 140.0, 100.0]
                count = 8
                [inversion]
                observed = "unused"
                memory = 1
                fixed_above = 85.0
                {stages}
                "#
            )
        };
        // The same with Qp and Qs in the layer and the sphere.
        let lossy = |text: String| {
            let quality = "rho = 2000.0\nqp = 70.0\nqs = 40.0\n";
            text.replace("rho = 2000.0\n", quality)
        };
        let observed_of = |truth: &str| -> Vec<Observed> {
            let truth = Config::from_toml(truth).unwrap();
            (0..2)
                .map(|s| {
                    let shot = truth.shot(s).unwrap();
                    let mut sim = Simulation::new(&shot, Path::new(".")).unwrap();
                    sim.run(None, false).unwrap();
                    sim.receivers.traces.into()
                })
                .collect()
        };
        let observed = [
            observed_of(&model(1350.0, "")),
            observed_of(&lossy(model(1350.0, ""))),
        ];
        // As recorded; with a stage that filters (and so keeps filtered copies); with the
        // receivers' side of the illumination and a scale; with the phase misfit's kernels,
        // largest in its unfiltered stage; with a mute (a muted copy and the offsets); and
        // with the forward wavefield rebuilt backwards instead of replayed; and with the
        // Gauss–Newton diagonal, smoothed.
        let filtering = "[[inversion.stage]]\nmax_frequency = 10.0\niterations = 2";
        let receivers = "receiver_runs = 1\n[inversion.scale]\nvp = 0.5";
        let phase = "misfit = \"phase\"\n[[inversion.stage]]\niterations = 2\n\
                     [[inversion.stage]]\nmax_frequency = 10.0\niterations = 1";
        let muted = "[[inversion.mute]]\nkeep = \"before\"\nvelocity = 1000.0\ndelay = 0.1\n\
                     taper = 0.02";
        let replayed = "reconstruct = false";
        let shallow = "fixed_below = 120.0";
        let hessian = "hessian_probes = 1\nhessian_smoothing = 15.0";
        // The steps smoothed, the free nodes' indices held again.
        let smoothed = "update_smoothing = 25.0";
        // A mute from each trace's onset, which the shots then hold.
        let onsets = "[[inversion.mute]]\nkeep = \"before\"\nonsets = true\ndelay = 0.05\n\
                      taper = 0.02";
        // A preconditioner of the sources' taper alone.
        let tapered = "precondition = false\nsource_taper = 40.0";
        // And with the quality factors among the unknowns, whose gradient is summed too.
        let quality = "parameters = [\"vp\", \"vs\", \"qp\", \"qs\"]";
        for (stages, q) in [
            ("", false),
            (filtering, false),
            (receivers, false),
            (phase, false),
            (muted, false),
            (replayed, false),
            (shallow, false),
            (hessian, false),
            (smoothed, false),
            (onsets, false),
            (tapered, false),
            ("", true),
            (receivers, true),
            (quality, true),
        ] {
            let text = model(1200.0, stages);
            let text = if q { lossy(text) } else { text };
            let mut observed = observed[usize::from(q)].clone();
            if stages == onsets {
                for o in &mut observed {
                    o.onsets = Some(vec![0.03; 8]);
                }
            }
            let cfg = Config::from_toml(&text).unwrap();
            let m = estimate_inversion(&cfg, Path::new(".")).unwrap();
            let settings = cfg.inversion.clone().unwrap();
            let start =
                Model::from_config(Simulation::grid(&cfg).unwrap(), &cfg.model, Path::new("."))
                    .unwrap();
            let mut inversion =
                Inversion::new(&cfg, start, observed, &settings, Compute::Cpu).unwrap();
            assert_eq!(
                m.parts.last().unwrap().bytes as usize,
                8 * inversion.unknowns(),
                "the free nodes"
            );
            let first = inversion.iterate().unwrap().unwrap();
            let second = inversion.iterate().unwrap().unwrap();
            // The second search's first trial was a gradient run, with L-BFGS's one pair
            // and the search's own arrays to hold: the peak.
            assert!(
                first.memory == 1 && !second.restarted,
                "{stages}: {first:?} {second:?}"
            );
            assert_eq!(
                m.peak,
                inversion.memory_bytes() as u64,
                "{stages}, Q {q}\n{}",
                m.table()
            );
            let replays = matches!(inversion.strategy(), Strategy::Checkpoints { .. });
            assert_eq!(replays, q || stages == replayed, "{stages}, Q {q}");
        }
    }

    /// A plan gives what setting the run up gives, warnings and all, without building it:
    /// in 3D and 2D, with layers too thin, a coarse grid, receivers and a source in the layers,
    /// fourth-order Taylor coefficients, a volume snapshot and pressure.
    #[test]
    fn previews_what_setting_up_gives() {
        let warned = BASE
            .replace("pml_width = 8", "pml_width = 6")
            .replace("frequency = 10.0", "frequency = 40.0")
            .replace("from = [100.0, 180.0, 0.0]", "from = [20.0, 180.0, 0.0]")
            .replace("[100.0, 100.0, 60.0]", "[30.0, 100.0, 60.0]");
        let volume =
            "[[snapshot]]\nfield = \"p\"\nplane = \"volume\"\ninterval = 0.1\nformats = [\"npy\"]";
        for text in [
            BASE.to_string(),
            planar(),
            warned,
            format!("{BASE}\n[scheme]\norder = 4\ncoefficients = \"taylor\""),
            format!("{BASE}\n{volume}"),
        ] {
            let cfg = Config::from_toml(&text).unwrap();
            let p = preview(&cfg, Files::Dir(Path::new("."))).unwrap();
            let s = sim(&text);
            let i = &s.info;
            assert_eq!(
                (p.dt, p.dt_stable, p.steps, p.duration, p.samples),
                (i.dt, i.dt_stable, i.steps, i.duration, i.samples),
                "{text}"
            );
            assert_eq!(p.sample_interval, i.sample_interval);
            assert_eq!(
                (p.points_per_wavelength, p.max_frequency, p.slowest_wave),
                (i.points_per_wavelength, i.max_frequency, i.slowest_wave)
            );
            assert_eq!(p.vp_max, i.vp_range[1]);
            assert_eq!(
                (p.points, p.spacing, p.extent),
                (i.points, i.spacing, i.extent)
            );
            assert_eq!((p.order, p.band), (i.order, i.band));
            assert_eq!(p.warnings, i.warnings, "{text}");
            assert_eq!((p.receivers, &p.components), (i.receivers, &i.components));
            assert_eq!(p.memory.run, i.memory);
            assert_eq!(p.memory.run, estimate(&cfg, Path::new(".")).unwrap());
            assert_eq!(p.is_2d, s.solver.grid().is_2d());
            assert_eq!(p.nodes.padded, s.solver.grid().padded_len() as u64);
            assert_eq!(p.nodes.interior, s.solver.grid().interior_len() as u64);
            assert_eq!(p.cell_updates, p.nodes.interior * s.steps as u64);
            assert!((p.courant - i.dt / i.dt_stable).abs() < 1e-15);
            assert_eq!(
                p.min_points_per_wavelength,
                crate::simulation::min_points_per_wavelength(i.order, i.coefficients)
            );
            let inside = s
                .solver
                .interior()
                .iter()
                .map(|r| r.len() as u64)
                .product::<u64>();
            assert_eq!(p.nodes.in_layers, p.nodes.interior - inside);
            // One shot, every source but one left out: the most any needs.
            let shot = (0..cfg.sources.len())
                .map(|n| {
                    Simulation::new(&cfg.shot(n).unwrap(), Path::new("."))
                        .unwrap()
                        .info
                        .memory
                })
                .max_by_key(|m| m.peak)
                .unwrap();
            assert_eq!(p.memory.shot, shot);
        }
        // The warnings are those set-up gives, every kind of them.
        let cfg = Config::from_toml(&BASE.replace("pml_width = 8", "pml_width = 6")).unwrap();
        assert_eq!(
            preview(&cfg, Files::Dir(Path::new(".")))
                .unwrap()
                .warnings
                .len(),
            1
        );
    }

    /// A plan refuses what setting up refuses, in the same words.
    #[test]
    fn a_plan_refuses_what_setting_up_refuses() {
        for text in [
            BASE.replace("[200.0, 180.0, 60.0]", "[200.0, 180.0, 600.0]"),
            BASE.replace("from = [100.0, 180.0, 0.0]", "from = [-100.0, 180.0, 0.0]"),
            BASE.replace("pml_width = 8", "pml_width = 20"),
            BASE.replace("record_every = 2", "record_every = 0"),
            BASE.replace(r#"["vx", "vz", "p"]"#, r#"["vx", "vz", "vx"]"#),
            BASE.replace("duration = 0.2", "duration = 0.2\ncourant = 2.0"),
            format!(
                "{BASE}\n[[snapshot]]\nfield = \"vz\"\nplane = \"xy\"\nat = 900.0\n\
                 interval = 0.1"
            ),
        ] {
            let cfg = Config::from_toml(&text).unwrap();
            let planned = preview(&cfg, Files::Dir(Path::new("."))).unwrap_err();
            let set_up = Simulation::new(&cfg, Path::new(".")).err().unwrap();
            assert_eq!(format!("{planned:#}"), format!("{set_up:#}"));
        }
    }

    /// A plan refuses the model files setting up refuses, in the same words, from disk or from
    /// memory: rho's too, though it sets no speed; one missing, misshapen or cut short.
    #[test]
    fn a_plan_refuses_the_model_files_setting_up_refuses() {
        let dir =
            std::env::temp_dir().join(format!("vibe-rations-plan-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let text = BASE.replace(
            "[[model.layer]]\n        top = 0.0\n        vp = 2000.0\n        vs = 1000.0\n        \
             rho = 2000.0\n        [[model.layer]]\n        top = 150.0\n        vp = 3500.0\n        \
             vs = 2000.0\n        rho = 2400.0",
            "[model.files]\nvp = \"vp.npy\"\nvs = \"vs.npy\"\nrho = \"rho.npy\"",
        );
        let cfg = Config::from_toml(&text).unwrap();
        let [nx, ny, nz] = [40, 36, 30];
        let good = |v: f32| npy::to_bytes(&[nz, ny, nx], &vec![v; nx * ny * nz]).unwrap();
        let section = npy::to_bytes(&[nz, nx], &vec![2000.0; nx * nz]).unwrap();
        let misshapen =
            npy::to_bytes(&[nz, ny, nx - 1], &vec![2000.0; (nx - 1) * ny * nz]).unwrap();
        let mut cut = good(2000.0);
        cut.pop();
        let held = |vp: Vec<u8>, rho: Option<Vec<u8>>| {
            let mut files = vec![("vp.npy".to_string(), vp), ("vs.npy".into(), good(1000.0))];
            files.extend(rho.map(|r| ("rho.npy".to_string(), r)));
            files
        };
        // Planned, from either: rho a section of the grid, as setting up repeats it along y.
        let files = held(good(2500.0), Some(section));
        assert_eq!(preview(&cfg, Files::Memory(&files)).unwrap().vp_max, 2500.0);
        for refused in [
            held(good(2500.0), None),
            held(good(2500.0), Some(misshapen.clone())),
            held(good(2500.0), Some(cut)),
            held(misshapen, Some(good(2000.0))),
        ] {
            let _ = std::fs::remove_file(dir.join("rho.npy"));
            for (name, bytes) in &refused {
                std::fs::write(dir.join(name), bytes).unwrap();
            }
            let planned = preview(&cfg, Files::Dir(&dir)).unwrap_err();
            let set_up = Simulation::new(&cfg, &dir).err().unwrap();
            assert_eq!(format!("{planned:#}"), format!("{set_up:#}"));
            let planned = preview(&cfg, Files::Memory(&refused)).unwrap_err();
            let set_up = Simulation::with_files(&cfg, Files::Memory(&refused))
                .err()
                .unwrap();
            assert_eq!(format!("{planned:#}"), format!("{set_up:#}"));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A plan's gradient and inversion memory is what their estimates give, each way of
    /// getting the forward wavefield back; with no [inversion] there is no inversion's.
    #[test]
    fn previews_the_gradient_and_the_inversion() {
        let here = Path::new(".");
        let text = format!(
            "{BASE}\n[inversion]\nobserved = \"o\"\nfixed_above = 40.0\n\
             [[inversion.stage]]\nmax_frequency = 6.0\niterations = 2\n\
             [[inversion.stage]]\niterations = 3"
        );
        for text in [BASE.to_string(), text] {
            let cfg = Config::from_toml(&text).unwrap();
            let p = preview(&cfg, Files::Dir(here)).unwrap();
            let g = &p.memory.gradient;
            for (m, strategy) in [
                (Some(&g.checkpoints), Strategy::Checkpoints { every: None }),
                (
                    g.reconstruct.as_ref(),
                    Strategy::Reconstruct { segment: None },
                ),
                (
                    g.surface.as_ref(),
                    Strategy::Surface {
                        segment: None,
                        inset: None,
                    },
                ),
            ] {
                assert_eq!(
                    m,
                    estimate_gradient_with(&cfg, here, strategy).ok().as_ref()
                );
            }
            assert!(g.surface.is_some() && g.surface_refused.is_none());
            let Some(inv) = &p.memory.invert else {
                assert!(cfg.inversion.is_none());
                continue;
            };
            let rebuilt = inv.reconstruct.as_ref().unwrap();
            for (m, reconstruct) in [(rebuilt, true), (&inv.checkpoints, false)] {
                let mut cfg = cfg.clone();
                cfg.inversion.as_mut().unwrap().reconstruct = Some(reconstruct);
                assert_eq!(*m, estimate_inversion(&cfg, here).unwrap());
            }
            assert!(inv.reconstructs);
            assert_eq!((inv.shots, inv.iterations), (2, 5));
            // Its stages and the preconditioner's runs, which set how long it takes; the runs
            // only where it preconditions.
            assert_eq!(
                (inv.stages, inv.receiver_runs, inv.hessian_probes),
                (2, 0, 0)
            );
            // The steps that are guesses, each tried with a forward run per shot: a stage's
            // first, if it has one, and every step where L-BFGS remembers none.
            let guessed = |memory: usize, first: usize| {
                let mut c = cfg.clone();
                let i = c.inversion.as_mut().unwrap();
                (i.memory, i.stages[0].iterations) = (memory, first);
                let i = preview(&c, Files::Dir(here)).unwrap().memory.invert;
                let i = i.unwrap();
                (i.guessed_steps, i.iterations, i.stages)
            };
            assert_eq!(inv.guessed_steps, 2);
            assert_eq!(guessed(5, 2), (2, 5, 2));
            assert_eq!(guessed(5, 0), (1, 3, 2));
            assert_eq!(guessed(1, 2), (2, 5, 2));
            assert_eq!(guessed(0, 2), (5, 5, 2));
            assert_eq!(guessed(0, 0), (3, 3, 2));
            let mut probed = cfg.clone();
            probed.inversion.as_mut().unwrap().hessian_probes = 4;
            let inv = preview(&probed, Files::Dir(here))
                .unwrap()
                .memory
                .invert
                .unwrap();
            assert_eq!(
                (inv.stages, inv.receiver_runs, inv.hessian_probes),
                (2, 0, 4)
            );
            // On a card the probes go as the shots' gradients do: rebuilt where that is
            // written, they hold the card to no replay's memory.
            let on_card = |probes: usize, reconstruct: bool| {
                let mut c = cfg.clone();
                let i = c.inversion.as_mut().unwrap();
                (i.hessian_probes, i.reconstruct) = (probes, Some(reconstruct));
                let p = preview(&c, Files::Dir(here)).unwrap();
                p.memory.invert.unwrap().gpu_device
            };
            assert_eq!(on_card(4, true), on_card(0, true));
            assert!(on_card(4, true) < on_card(4, false));
            probed.inversion.as_mut().unwrap().precondition = false;
            let inv = preview(&probed, Files::Dir(here))
                .unwrap()
                .memory
                .invert
                .unwrap();
            assert_eq!((inv.receiver_runs, inv.hessian_probes), (0, 0));
            assert_eq!(
                inv.unknowns * 8,
                inv.reconstruct.unwrap().parts.last().unwrap().bytes
            );
        }
    }

    /// An `[inversion]` that `invert` would refuse leaves the run planned, which takes no notice
    /// of it, as `check` and `run` take the configuration; the plan says why instead.
    #[test]
    fn an_inversion_invert_refuses_leaves_the_run_planned() {
        let here = Path::new(".");
        for (inversion, why) in [
            (
                "iterations = 5\n[[inversion.stage]]\niterations = 2",
                "give the iterations of each [[inversion.stage]]",
            ),
            (
                "precondition = true\nhessian_probes = 2\nreceiver_runs = 2",
                "hessian_probes and receiver_runs exclude each other",
            ),
            ("parameters = []", "nothing to invert for"),
        ] {
            let text = format!("{BASE}\n[inversion]\nobserved = \"o\"\n{inversion}");
            let cfg = Config::from_toml(&text).unwrap();
            let p = preview(&cfg, Files::Dir(here)).unwrap();
            assert_eq!(p.memory.invert, None, "{inversion}");
            let refused = p.memory.invert_refused.clone().unwrap();
            assert!(refused.contains(why), "{refused}");
            // The run's figures are set-up's, as without the [inversion].
            let sim = Simulation::new(&cfg, here).unwrap();
            assert_eq!((p.dt, p.steps), (sim.info.dt, sim.info.steps));
            assert_eq!(p.memory.run, sim.info.memory);
            assert_eq!(p.memory.run, estimate(&cfg, here).unwrap());
            assert!(
                p.summary(None)
                    .contains(&format!("invert: refused, {refused}"))
            );
        }
        let text = format!("{BASE}\n[inversion]\nobserved = \"o\"\niterations = 2");
        let p = preview(&Config::from_toml(&text).unwrap(), Files::Dir(here)).unwrap();
        assert!(p.memory.invert.is_some() && p.memory.invert_refused.is_none());
    }

    /// A model far larger than this machine is planned at once, allocating nothing; counted in
    /// 64 bits, as a 32-bit build counts it too.
    #[test]
    fn plans_a_run_far_larger_than_the_machine() {
        let available = available().unwrap_or(16 << 30);
        // About 70 bytes a node for the run alone.
        let side = ((100 * available / 70) as f64).cbrt().ceil() as usize;
        let text = BASE.replace(
            "points = [40, 36, 30]",
            &format!("points = [{side}, {side}, {side}]"),
        );
        let p = preview(
            &Config::from_toml(&text).unwrap(),
            Files::Dir(Path::new(".")),
        )
        .unwrap();
        assert!(
            p.memory.run.peak > 100 * available,
            "{}",
            human(p.memory.run.peak)
        );
        assert_eq!(p.nodes.interior, (side as u64).pow(3));
        assert!(p.memory.gradient.checkpoints.peak > p.memory.run.peak);
        assert!(p.memory.gpu_device > 4 * 17 * p.nodes.padded);
        assert!(p.memory.gradient.gpu_device > 2 * p.memory.gpu_device);
    }

    /// What a run writes is what the plan says: exactly, for its traces and `.npy` snapshots;
    /// at most, for its pictures; and about, for run.json.
    #[test]
    fn previews_what_a_run_writes() {
        let snapshots = "[[snapshot]]\nfield = \"vz\"\nplane = \"xz\"\nat = 180.0\n\
                         interval = 0.05\nformats = [\"png\", \"npy\"]\n\
                         [[snapshot]]\nfield = \"p\"\nplane = \"volume\"\ninterval = 0.1\n\
                         formats = [\"npy\"]";
        let text = format!("{BASE}\n{snapshots}");
        let cfg = Config::from_toml(&text).unwrap();
        let p = preview(&cfg, Files::Dir(Path::new("."))).unwrap();
        let dir = std::env::temp_dir().join(format!("vibe-rations-disk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = sim(&text);
        s.run(Some(&dir), false).unwrap();
        s.write_outputs(&dir).unwrap();
        let size = |name: &str| std::fs::metadata(dir.join(name)).unwrap().len();
        let traces: u64 = ["vx.npy", "vz.npy", "p.npy", "time.npy", "receivers.csv"]
            .iter()
            .map(|f| size(f))
            .sum();
        assert_eq!(p.disk.traces, traces);
        let gathers: u64 = ["vx", "vz", "p"]
            .iter()
            .map(|c| size(&format!("{c}_gather.png")))
            .sum();
        assert!(gathers <= p.disk.gathers, "{gathers} {}", p.disk.gathers);
        let written: Vec<(String, u64)> = std::fs::read_dir(dir.join("snapshots"))
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                (
                    e.file_name().to_string_lossy().into_owned(),
                    e.metadata().unwrap().len(),
                )
            })
            .collect();
        assert_eq!(p.disk.snapshots.len(), 3);
        for f in &p.disk.snapshots {
            let prefix = match f.index {
                Some(i) => format!("{}_{}{i}_", f.field, f.plane),
                None => format!("{}_volume_", f.field),
            };
            let files: Vec<u64> = written
                .iter()
                .filter(|(n, _)| n.starts_with(&prefix) && n.ends_with(&format!(".{}", f.format)))
                .map(|(_, b)| *b)
                .collect();
            assert_eq!(files.len(), f.count, "{f:?}");
            let bytes: u64 = files.iter().sum();
            if f.format == "npy" {
                assert_eq!(bytes, f.bytes, "{f:?}");
            } else {
                assert!(bytes <= f.bytes, "{f:?}: {bytes}");
            }
        }
        let json = size("run.json") as f64;
        assert!(
            (p.disk.run_json as f64 - json).abs() < 0.05 * json,
            "{} {json}",
            p.disk.run_json
        );
        assert_eq!(
            p.disk.total,
            p.disk.traces
                + p.disk.gathers
                + p.disk.run_json
                + p.disk.snapshots.iter().map(|f| f.bytes).sum::<u64>()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The plan reads for people: a line for each part, each way of running it marked where
    /// it needs more than there is.
    #[test]
    fn a_plan_reads_for_people() {
        let text = format!(
            "{BASE}\n[inversion]\nobserved = \"o\"\n[[snapshot]]\nfield = \"vz\"\n\
             plane = \"xz\"\nat = 180.0\ninterval = 0.05\nformats = [\"png\", \"npy\"]"
        );
        let p = preview(
            &Config::from_toml(&text).unwrap(),
            Files::Dir(Path::new(".")),
        )
        .unwrap();
        let s = p.summary(Some(20 << 20));
        for label in [
            "grid", "nodes", "time", "accuracy", "output", "work", "memory", "disk",
        ] {
            assert!(
                s.lines().any(|l| l.starts_with(label)),
                "no {label} line in\n{s}"
            );
        }
        for what in [
            "  run\n",
            "run --shots",
            "gradient --reconstruct",
            "gradient --surface",
            "invert (2 shots, 10 iterations)",
            "invert with reconstruct = false",
            "run --gpu",
            "gradient --gpu --reconstruct",
            "available now",
            "1 snapshot series",
        ] {
            assert!(s.contains(what), "no {what} in\n{s}");
        }
        // 20 MiB is enough for the run, not for a gradient.
        let line = |what: &str| {
            s.lines()
                .find(|l| l.ends_with(what) || l.contains(&format!("{what}:")))
                .unwrap()
                .to_string()
        };
        assert!(!line("  run").contains("more than"), "{s}");
        assert!(line("  gradient").contains("more than is available"), "{s}");
        assert!(!p.summary(None).contains("available"));
        // One shot, one iteration: counted in words, not "(s)".
        let second = text.rfind("[[source]]").unwrap()..text.find("[receivers]").unwrap();
        let mut one = text.replace("observed = \"o\"", "observed = \"o\"\niterations = 1");
        one.replace_range(second, "");
        let one = Config::from_toml(&one).unwrap();
        assert_eq!(one.sources.len(), 1);
        let s = preview(&one, Files::Dir(Path::new(".")))
            .unwrap()
            .summary(None);
        assert!(s.contains("invert (1 shot, 1 iteration)"), "{s}");
    }

    #[test]
    fn grows_with_the_grid_and_reads_for_people() {
        let small = estimate(&Config::from_toml(BASE).unwrap(), Path::new(".")).unwrap();
        let big = BASE.replace("points = [40, 36, 30]", "points = [400, 360, 300]");
        let big = estimate(&Config::from_toml(&big).unwrap(), Path::new(".")).unwrap();
        // About a thousand times the nodes, though only the arrays on the grid scale so.
        assert!(big.resident > 500 * small.resident);
        assert_eq!(human(512), "512 B");
        assert_eq!(
            [0, 999, 1000, 1611, 683_467, 1_234_567].map(count),
            ["0", "999", "1,000", "1,611", "683,467", "1,234,567"]
        );
        assert_eq!(human(78 << 20), "78 MiB");
        assert_eq!(human(5 * (1 << 30) + (1 << 29)), "5.50 GiB");
        assert!(small.table().contains("wavefield"));
    }

    /// A need just over what there is reads differently from it.
    #[test]
    fn two_amounts_that_differ_read_differently() {
        let gib = 1u64 << 30;
        assert_eq!(human_pair(5 * gib, 4 * gib), ["5.00 GiB", "4.00 GiB"]);
        assert_eq!(human_pair(4 * gib, 4 * gib), ["4.00 GiB", "4.00 GiB"]);
        // 3.1 MiB over 3.88 GiB: both read "3.88 GiB" with two decimals.
        let limit = 4 * gib - (128 << 20);
        let over = limit + 3_250_000;
        assert_eq!(human(over), human(limit));
        assert_eq!(human_pair(over, limit), ["3971.1 MiB", "3968.0 MiB"]);
        assert_eq!(
            human_pair(limit + 1, limit),
            [format!("{} B", limit + 1), format!("{limit} B")]
        );
    }

    /// Files are read through for their extremes, which match the built model's.
    #[test]
    fn reads_model_files_in_pieces() {
        let dir = std::env::temp_dir().join(format!("vibe-rations-memory-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (nx, ny, nz) = (20, 18, 16);
        let n = nx * ny * nz;
        let vp: Vec<f32> = (0..n).map(|i| 2000.0 + (i % 97) as f32).collect();
        let vs: Vec<f32> = (0..n)
            .map(|i| {
                if i % 50 == 0 {
                    0.0
                } else {
                    900.0 + (i % 31) as f32
                }
            })
            .collect();
        let rho = vec![2000.0f32; n];
        for (name, data) in [("vp", &vp), ("vs", &vs), ("rho", &rho)] {
            crate::npy::write(&dir.join(format!("{name}.npy")), &[nz, ny, nx], data).unwrap();
        }
        let cfg = Config::from_toml(&format!(
            r#"
            [grid]
            points = [{nx}, {ny}, {nz}]
            spacing = 10.0
            [time]
            duration = 0.05
            [boundary]
            pml_width = 4
            [model.files]
            vp = "vp.npy"
            vs = "vs.npy"
            rho = "rho.npy"
            [[source]]
            position = [100.0, 90.0, 40.0]
            explosion = 1.0
            wavelet = {{ kind = "ricker", frequency = 10.0 }}
            "#
        ))
        .unwrap();
        let grid = cfg.grid.grid().unwrap().with_halo(4);
        let model = Model::from_config(grid, &cfg.model, &dir).unwrap();
        let extremes = Model::extremes(grid, &cfg.model, &dir).unwrap();
        assert_eq!(extremes, [model.vp_range()[1], model.slowest_wave()]);
        let s = Simulation::new(&cfg, &dir).unwrap();
        assert_eq!(estimate(&cfg, &dir).unwrap(), s.info.memory);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
