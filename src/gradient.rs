//! Gradients of a misfit with respect to the model, from the forward and adjoint wavefields
//! (Tarantola 1984; Tromp, Tape & Liu 2005; Fichtner et al. 2006; Fichtner 2011, ch. 9).
//!
//! The gradient is that of the discrete forward run, not of the wave equation: it comes from
//! transposing the solver's own step (see the `adjoint` module), so outside the absorbing
//! layers it agrees with finite differences of the solver to its round-off. With the forward
//! equations written as v⁽ⁿ⁺½⁾ - v⁽ⁿ⁻½⁾ = B (D σ⁽ⁿ⁾ + f⁽ⁿ⁾) and σ⁽ⁿ⁺¹⁾ - σ⁽ⁿ⁾ = M e⁽ⁿ⁺½⁾ + g⁽ⁿ⁾,
//! where e is the strain rate the stress update uses ([`Solver::strain_rate`]), their
//! Lagrange multipliers are λ̂v = W B⁻¹ ṽ and λ̂σ = -W ε̃, with W the cell weights (volume times
//! the share of the cell, half on the free surface), ṽ the adjoint velocities and ε̃ the
//! adjoint strain: the adjoint strain rates summed backwards in time, plus the pressure
//! residuals, so that the adjoint stresses are σ̃ = M ε̃. Then
//!
//! ∂χ/∂B = Σₙ W ṽ⁽ⁿ⁺½⁾ (v⁽ⁿ⁺½⁾ - v⁽ⁿ⁻½⁾) / B²  at each velocity position, and
//! ∂χ/∂M = -Σₙ W ε̃⁽ⁿ⁺¹⁾ ⊗ e⁽ⁿ⁺½⁾  at each stress position,
//!
//! the zero-lag correlations of the classic density and stiffness kernels. The chain rule
//! through the material averaging (arithmetic for density, harmonic for μ) and the
//! free surface's plane-stress moduli takes them to ρ, λ and μ at the nodes.
//!
//! The adjoint strain is summed rather than recovered from the adjoint stress as M⁻¹ σ̃: M is
//! singular in fluids, and inverting it would cancel digits where μ ≪ λ.
//!
//! In a medium that attenuates (crate::attenuation) the stress update is σ⁽ⁿ⁺¹⁾ - σ⁽ⁿ⁾ =
//! M_U (R e)⁽ⁿ⁺½⁾, where R passes the strain rates through the mechanisms (bulk and shear
//! apart) and M_U are the unrelaxed moduli. R commutes with its modulus and its transpose is
//! itself run backwards in time, so the adjoint run is still the forward step, its own
//! mechanisms starting at rest, and the filter can sit on either side of the correlation.
//! Here it sits on the adjoint's: the adjoint run keeps what its relaxations make of its
//! strain rates ([`Relaxed`]), summed, and
//!
//! ∂χ/∂M_U = -Σₙ W (R̃ε̃)⁽ⁿ⁺¹⁾ ⊗ e⁽ⁿ⁺½⁾,
//!
//! with the forward run's plain strain rates, so the forward run's memory is never needed
//! backwards. The relaxations depend on 1/Q of each modulus where it acts, and those follow
//! the model's speeds even with Qp and Qs held: the bulk modulus's 1/Q is fixed by Qp, Qs
//! and both speeds, and between nodes the shear modulus's is a mean weighted by compliance.
//! So the run also sums the derivative of R̃ε̃ with respect to 1/Q against the same strain
//! rates (`Losses`), and the chain rule (`relaxed_to_nodes`) goes from the unrelaxed
//! moduli and the 1/Q to ρ, λ and μ at the reference frequency, the model's own
//! (crate::attenuation::Mechanisms::sensitivity). Left out, those terms cost up to 1.4% of
//! the gradient in the tests. On a free surface ∂z vz is what the stress update's condition
//! made of the relaxed strains, so each replayed step notes it there.
//!
//! The forward wavefield is needed backwards in time. Here it is recomputed from checkpoints
//! of the solver's state, which replays it exactly; reconstructing it from saved boundary
//! values instead (Dussaud et al. 2008) is cheaper and adds an error of its own. A step in a
//! medium that attenuates can't be taken back (what a mechanism forgot would have to grow
//! again), so there the checkpoints, which hold the mechanisms' memory, are the only way.
//!
//! Inside the absorbing layers the strain rates leave out the CPML, and neither the layers
//! nor the sponge are self-adjoint, so the gradient there is only approximate. Just outside
//! them it is off by about 1e-6 with a free surface, whose sponge damps the velocities after
//! the stress update has used them, and by more if a velocity receiver sits on the first node
//! outside a layer ([`Simulation::receivers_next_to_layers`]).

use anyhow::{Result, bail, ensure};
use rayon::prelude::*;
use serde::Serialize;

use crate::adjoint::{Adjoint, Keeping};
use crate::grid::Grid;
use crate::medium::{Attenuating, Medium};
use crate::model::Model;
use crate::receiver::{Component, Receivers};
use crate::simulation::Simulation;
use crate::solver::{Band, Field, Relaxation, Relaxed, Solver, State};
use crate::surface::Surface;

/// ½ Σ_c w_c Σ (d - d_obs)² over every recorded sample, and its derivative with respect to
/// each sample, w_c (d - d_obs): the adjoint source. Traces in the layout of
/// [`Receivers::traces`], one weight per component. Pressure is about 10⁶ times velocity, so
/// weight the components (e.g. with [`balancing_weights`]) when both are recorded.
pub fn l2_misfit(
    synthetic: &[Vec<f32>],
    observed: &[Vec<f32>],
    weights: &[f64],
) -> Result<(f64, Vec<Vec<f32>>)> {
    ensure!(
        synthetic.len() == observed.len() && synthetic.len() == weights.len(),
        "{} synthetic components, {} observed and {} weights",
        synthetic.len(),
        observed.len(),
        weights.len()
    );
    let mut misfit = 0.0;
    let mut residuals = Vec::with_capacity(synthetic.len());
    for ((s, o), &w) in synthetic.iter().zip(observed).zip(weights) {
        ensure!(
            s.len() == o.len(),
            "{} observed samples for {} synthetic ones",
            o.len(),
            s.len()
        );
        let r: Vec<f64> = s
            .iter()
            .zip(o)
            .map(|(&a, &b)| a as f64 - b as f64)
            .collect();
        misfit += 0.5 * w * r.iter().map(|x| x * x).sum::<f64>();
        residuals.push(r.iter().map(|&x| (w * x) as f32).collect());
    }
    Ok((misfit, residuals))
}

/// Weights 1/‖d_obs,c‖² that make each recorded component's misfit relative to its own
/// energy, so that pressure and velocity count alike. A velocity component that observed less
/// than 10⁻⁴ of the loudest velocity component's energy (vy on a symmetry plane, say) is
/// weighted as if it had that much, so its noise can't outweigh the others' signal; one that
/// observed nothing at all gets 0. `components` names the traces, as the receivers do.
pub fn balancing_weights(observed: &[Vec<f32>], components: &[Component]) -> Vec<f64> {
    let energy: Vec<f64> = observed
        .iter()
        .map(|o| o.iter().map(|&x| (x as f64).powi(2)).sum())
        .collect();
    let velocity = |c: &Component| !matches!(c, Component::P);
    let loudest = components
        .iter()
        .zip(&energy)
        .filter(|(c, _)| velocity(c))
        .fold(0.0f64, |m, (_, &e)| m.max(e));
    components
        .iter()
        .zip(&energy)
        .map(|(c, &e)| {
            let floor = if velocity(c) { 1e-4 * loudest } else { 0.0 };
            if e > 0.0 { 1.0 / e.max(floor) } else { 0.0 }
        })
        .collect()
}

/// The derivative of a misfit with respect to the model at every interior node (x fastest,
/// like [`Model`]), each with the other two parameters of its set held fixed.
#[derive(Clone, Debug)]
pub struct Gradient {
    /// ∂χ/∂ρ with λ and μ fixed, in units of χ per kg/m³.
    pub rho: Vec<f64>,
    /// ∂χ/∂λ, per Pa.
    pub lambda: Vec<f64>,
    /// ∂χ/∂μ, per Pa. Where μ = 0 the shear moduli's harmonic mean has a kink (it is 0 for
    /// any μ ≤ 0 and rises as 4μ above), so at a fluid node next to solid ones this holds
    /// only the part through the normal stresses; ∂χ/∂vs, where μ = ρ vs² smooths the kink
    /// out, is exact.
    pub mu: Vec<f64>,
    /// In a medium that attenuates, ∂χ/∂(1/Qp) and ∂χ/∂(1/Qs): each with the other, the
    /// density and the speeds at the reference frequency fixed, so they belong with
    /// [`Gradient::velocities`] as they are ([`losses_to_nodes`]). None from a model that
    /// loses nothing.
    pub loss: Option<[Vec<f64>; 2]>,
}

impl Gradient {
    /// Bytes its arrays hold.
    pub fn memory_bytes(&self) -> usize {
        let arrays = [&self.rho, &self.lambda, &self.mu].into_iter();
        arrays
            .chain(self.loss.iter().flatten())
            .map(|a| std::mem::size_of_val(a.as_slice()))
            .sum()
    }

    /// The same gradient for the parameters the model is given in: ∂χ/∂vp and ∂χ/∂vs with
    /// the other speed and ρ fixed, and ∂χ/∂ρ with both speeds fixed. With λ = ρ(vp² - 2vs²)
    /// and μ = ρ vs²: ∂χ/∂vp = 2ρ vp ∂χ/∂λ, ∂χ/∂vs = 2ρ vs (∂χ/∂μ - 2 ∂χ/∂λ) and
    /// ∂χ/∂ρ|vp,vs = ∂χ/∂ρ|λ,μ + (vp² - 2vs²) ∂χ/∂λ + vs² ∂χ/∂μ.
    pub fn velocities(&self, model: &Model) -> [Vec<f64>; 3] {
        let n = self.rho.len();
        let (mut vp, mut vs, mut rho) = (vec![0.0; n], vec![0.0; n], vec![0.0; n]);
        for i in 0..n {
            let (a, b, r) = (model.vp[i] as f64, model.vs[i] as f64, model.rho[i] as f64);
            let (gl, gm) = (self.lambda[i], self.mu[i]);
            vp[i] = 2.0 * r * a * gl;
            vs[i] = 2.0 * r * b * (gm - 2.0 * gl);
            rho[i] = self.rho[i] + (a * a - 2.0 * b * b) * gl + b * b * gm;
        }
        [vp, vs, rho]
    }
}

/// What a gradient run found.
pub struct Run {
    pub gradient: Gradient,
    /// The misfit the adjoint source came from, as the closure returned it.
    pub misfit: f64,
    /// Steps between checkpoints (with [`Strategy::Reconstruct`], the segments' length).
    pub checkpoint_every: usize,
    /// The most memory the run held at once, counted from its arrays: the forward run, the
    /// adjoint run with its residuals, the checkpoints, one replayed segment's velocities, the
    /// correlation sums, the illumination and the strains.
    /// [`crate::memory::Plan::gradient_memory`] works it out
    /// beforehand (with the observed traces, which are the caller's).
    pub memory_bytes: usize,
    /// Σₙ |v⁽ⁿ⁺½⁾|² of the forward run at every interior node (x fastest): how much of the
    /// source's wavefield reaches it, the diagonal of a source-side pseudo-Hessian (Shin et
    /// al. 2001) to precondition an inversion with.
    pub illumination: Vec<f64>,
    /// How the forward wavefield was had back, with the interval or segment it used.
    pub strategy: Strategy,
}

/// How a gradient run gets the forward wavefield back, step by step in reverse, to correlate
/// with the adjoint's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Strategy {
    /// Replay it a segment at a time from checkpoints `every` steps apart (by default
    /// [`checkpoint_interval`]'s), keeping a segment's velocities: exact, bit for bit.
    Checkpoints { every: Option<usize> },
    /// Rebuild it backwards ([`Solver::step_back_with`]) from the band around the absorbing
    /// layers ([`Band`]), saved for segments of `segment` steps: the last on the way forward,
    /// the others while replaying them from a checkpoint at their start (by default the length
    /// that needs least memory, [`reconstruction_segment`]). A segment as long as the run
    /// needs neither checkpoints nor replays. Exact outside the layers up to single-precision
    /// round-off, which accumulates over a segment; inside them it means nothing.
    Reconstruct { segment: Option<usize> },
    /// Rebuild it inside a closed surface one node wide from the velocities and tractions
    /// recorded on it, injected as sources into the time-reversed run (Aaker et al. 2020;
    /// [`Surface`]), the surface `inset` nodes inside the layers (by default, and at least,
    /// the stencil's half-length L): segments as for [`Strategy::Reconstruct`], each rebuilt
    /// from its end truncated to the surface. Approximate: the one-node surface stands in for
    /// the stencil's 2L-node reach, so the rebuilt field leaks a little; and the gradient
    /// means something only L nodes inside the surface, 2L in from the layers.
    Surface {
        segment: Option<usize>,
        inset: Option<usize>,
    },
}

impl Default for Strategy {
    fn default() -> Self {
        Self::Checkpoints { every: None }
    }
}

/// Steps per segment when the forward wavefield is rebuilt: `requested`, or by default the
/// length k that needs least memory for ⌈N/k⌉ - 1 checkpoints of `checkpoint_bytes` each
/// and k band records of `record_bytes`, about √(N C/B); the shortest of equals. Saving the
/// band for the whole run (k = N) spares the replays, but needs more memory unless the band is
/// small next to a checkpoint, as on large grids.
///
/// The memory only grows with k while ⌈N/k⌉ stays the same, so the least is at the shortest
/// k of some count of segments m, ⌈N/m⌉: the about 2√N of those are tried, not every k, so
/// that a plan of billions of steps answers at once.
pub fn reconstruction_segment(
    steps: usize,
    checkpoint_bytes: u64,
    record_bytes: u64,
    requested: Option<usize>,
) -> usize {
    let steps = steps.max(1);
    if let Some(k) = requested {
        return k.clamp(1, steps);
    }
    let n = steps as u64;
    let memory = |k: u64| -> u128 {
        (n.div_ceil(k) - 1) as u128 * checkpoint_bytes as u128 + k as u128 * record_bytes as u128
    };
    let (mut best, mut least) = (1, memory(1));
    let mut k = 1;
    loop {
        let m = n.div_ceil(k);
        if m == 1 {
            break;
        }
        // The shortest segment that makes fewer of them.
        k = n.div_ceil(m - 1);
        let bytes = memory(k);
        if bytes < least {
            (best, least) = (k, bytes);
        }
    }
    best as usize
}

/// Steps between checkpoints: `requested`, or by default ⌈√(3N)⌉, which about minimises the
/// memory of ⌈N/k⌉ checkpoints of nine arrays and a replayed segment of k + 1 velocity triples.
/// In a medium that attenuates a checkpoint holds six arrays more for each of its
/// `mechanisms` (their memory), so the default is ⌈√((3 + 2 `mechanisms`)N)⌉: with three, 1.73
/// times as far apart, for 13% less memory than at ⌈√(3N)⌉.
pub fn checkpoint_interval(steps: usize, requested: Option<usize>, mechanisms: usize) -> usize {
    requested
        .unwrap_or_else(|| {
            let arrays = (3 + 2 * mechanisms) as f64;
            (arrays * steps as f64).sqrt().ceil() as usize
        })
        .clamp(1, steps.max(1))
}

/// The correlations summed over the run, on the padded grid, per position: the density
/// terms Σ ṽ Δv for vx, vy, vz, then the stiffness terms for l2m and lam (on the free surface
/// the plane-stress a and b instead) and for mxy, mxz, myz, already weighted by -W.
///
/// In a medium that attenuates the fourth and fifth are for twice the unrelaxed shear modulus
/// and for the unrelaxed bulk modulus, as the relaxations take the normal strains apart, on
/// the free surface too ([`correlate_relaxed`]).
pub(crate) type Sums = Vec<[f64; 8]>;

/// In a medium that attenuates, the correlations for 1/Q of each modulus where it acts, on
/// the padded grid: of the bulk and the shear modulus at the nodes, then of the shear modulus
/// at the σxy, σxz and σyz positions, already weighted by -W, each still to be multiplied by
/// its modulus. With Q known they are what the misfit owes to those 1/Q following the
/// model's speeds: the bulk modulus's wherever P and S waves lose differently, and the shear
/// positions' wherever their four nodes do.
pub(crate) type Losses = Vec<[f64; 5]>;

/// Runs `sim` (fresh, at step 0) forward, recording its receivers and keeping a checkpoint
/// every `checkpoint_every` steps (by default [`checkpoint_interval`]'s); hands the
/// receivers to `adjoint_source`, which returns the misfit and its derivative with respect to
/// every sample (e.g. [`l2_misfit`]); then runs the adjoint backwards, replaying the forward
/// run a segment at a time from the checkpoints, and correlates the two. The receivers'
/// traces are as `run` leaves them: un-warped when the run removes time dispersion.
///
/// The time step and the absorbing layers stay as `sim` set them up, so the gradient is that
/// of the forward run with them fixed. With dt from a Courant fraction, both depend on the
/// fastest vp in the model; perturbing it changes them too.
///
/// Afterwards `sim` holds the recorded traces, but its solver is wherever the last replay
/// left it (the end of the first segment), not at the end of the run.
pub fn gradient(
    sim: &mut Simulation,
    adjoint_source: impl FnOnce(&Receivers) -> Result<(f64, Vec<Vec<f32>>)>,
    checkpoint_every: Option<usize>,
) -> Result<Run> {
    gradient_with(
        sim,
        adjoint_source,
        Strategy::Checkpoints {
            every: checkpoint_every,
        },
    )
}

/// [`gradient`], getting the forward wavefield back as `strategy` says. With
/// [`Strategy::Reconstruct`] the gradient outside the layers is the replay's up to round-off
/// (the band reaches the positions just outside the region that feed its first nodes), and
/// inside them it means nothing; afterwards the solver holds the rebuilt state before the
/// first step, and its CPML memory is stale.
pub fn gradient_with(
    sim: &mut Simulation,
    adjoint_source: impl FnOnce(&Receivers) -> Result<(f64, Vec<Vec<f32>>)>,
    strategy: Strategy,
) -> Result<Run> {
    match strategy {
        Strategy::Checkpoints { every } => {
            let every = checkpoint_interval(sim.steps, every, sim.solver.mechanisms());
            Ok(replay(sim, adjoint_source, every, &[])?.run)
        }
        Strategy::Reconstruct { .. } | Strategy::Surface { .. } => {
            if sim.solver.relaxation().is_some() {
                return Err(crate::attenuation::not_rebuilt());
            }
            rebuild(sim, adjoint_source, strategy)
        }
    }
}

/// The misfit of `sim`'s traces once it has finished, from `adjoint_source`, and its
/// derivative taken back to the samples the solver recorded, which the adjoint run injects.
pub(crate) fn residuals_of(
    sim: &mut Simulation,
    adjoint_source: impl FnOnce(&Receivers) -> Result<(f64, Vec<Vec<f32>>)>,
) -> Result<(f64, Vec<Vec<f32>>)> {
    // The traces as `run` writes them, and as observed data from it are: un-warped when the
    // run removes time dispersion (crate::tdt). The misfit is of those, so its derivative goes
    // back through the un-warping's transpose to the samples the solver recorded, which is
    // what the adjoint run injects. The gradient is then that of the whole discrete run,
    // the transforms included.
    sim.finish();
    let (misfit, residuals) = adjoint_source(&sim.receivers)?;
    ensure!(
        misfit.is_finite() && residuals.iter().flatten().all(|r| r.is_finite()),
        "the misfit or its derivative isn't finite; check the observed data"
    );
    Ok((misfit, sim.recorded_residuals(residuals)))
}

/// What [`replay`] leaves besides the gradient run.
pub(crate) struct Replayed {
    pub(crate) run: Run,
    /// The correlations' sums the gradient came from.
    pub(crate) sums: Sums,
    /// Per step and position asked for: the forward velocities' change over the step and
    /// its strain rates, and the adjoint velocities and strain that the step's correlations
    /// read (`Correlate::keep`). In a medium that attenuates the forward strain rates are
    /// what the step's relaxations made of them (the dilatation's, the xx and yy deviators',
    /// the three shears'), which is what a Born run scatters there.
    pub(crate) kept: [Vec<[f32; 9]>; 2],
    /// In a medium that attenuates, the sums for 1/Q and what is kept besides.
    pub(crate) medium: Medium<(), LossyReplayed>,
}

/// What [`Replayed`] holds besides in a medium that attenuates.
pub(crate) struct LossyReplayed {
    /// The sums for 1/Q.
    pub(crate) losses: Losses,
    /// What is kept at the positions besides: nothing where none were asked for.
    pub(crate) kept: Lossy,
}

/// What a gradient run in a medium that attenuates keeps at the positions asked for besides
/// [`Replayed::kept`], for the Hessian between nodes ([`crate::hessian::hessian_block`]).
#[derive(Default)]
pub(crate) struct Lossy {
    /// Per step and position, the derivative with respect to 1/Q of what the forward step's
    /// relaxations made of its strain rates, and of what the adjoint run's had made of its
    /// strain when the step's correlations read it, each of the six strains in the order of
    /// [`LOSSY`]: the dilatation's and the three shears', whose moduli's 1/Q follow the
    /// model, then the xx and yy deviators', whose 1/Q is the node's own 1/Qs.
    pub(crate) kept: [Vec<[f32; 6]>; 2],
    /// Per position, the forward strain rates summed against the second derivative of the
    /// adjoint strain's relaxations with respect to 1/Q, as the sums for 1/Q hold them
    /// against the first: what those sums gain for a change of 1/Q, per unit of it. The bulk
    /// modulus's, the three shear moduli's, then the deviators' (the sums' second).
    pub(crate) curved: Vec<[f64; 5]>,
}

/// [`gradient`] on the CPU with a checkpoint every `every` steps, keeping the values at the
/// padded positions `points` for every step.
pub(crate) fn replay(
    sim: &mut Simulation,
    adjoint_source: impl FnOnce(&Receivers) -> Result<(f64, Vec<Vec<f32>>)>,
    every: usize,
    points: &[usize],
) -> Result<Replayed> {
    ensure!(sim.solver.step == 0, "the forward run must start at rest");
    let checkpoints = crate::replay::run_forward(sim, &mut Here, every)?;
    let (misfit, residuals) = residuals_of(sim, adjoint_source)?;
    let mut c = Correlator::new(sim, residuals, sim.steps)?;
    c.keep_at(points, sim.steps);
    // Besides a segment: what holds the forward field, both runs, the sums, the illumination,
    // the two strains, the values kept and the checkpoints.
    let held = checkpoints.iter().map(State::memory_bytes).sum::<usize>();
    let fixed = sim.memory_bytes() + c.memory_bytes() + held;
    let mut segments = Segments {
        c,
        segment: Vec::with_capacity(every + 1),
        surface: Vec::new(),
        fixed,
        peak: 0,
    };
    crate::replay::run_back(sim, &mut segments, &checkpoints, every)?;
    let Segments { c, peak, .. } = segments;
    // The gradient's own arrays mustn't come on top of the rest.
    drop(checkpoints);
    let (sums, illumination, kept, medium) = c.finish();
    let losses = medium.as_ref().map(|_| (), |l| &l.losses);
    let gradient = sums_to_nodes(&sim.solver, &sums, losses);
    let run = Run {
        gradient,
        misfit,
        checkpoint_every: every,
        memory_bytes: peak,
        illumination,
        strategy: Strategy::Checkpoints { every: Some(every) },
    };
    Ok(Replayed {
        run,
        sums,
        kept,
        medium,
    })
}

/// The forward run of a gradient on the CPU: the simulation's own.
struct Here;

impl crate::replay::Forward for Here {
    type Checkpoint = State;
    const WAVEFIELDS: &'static str = "forward";

    fn checkpoint(&mut self, sim: &Simulation) -> Result<State> {
        Ok(sim.solver.state())
    }

    fn advance(&mut self, sim: &mut Simulation, _: usize) -> Result<()> {
        sim.advance();
        Ok(())
    }

    fn finite(&mut self, sim: &Simulation) -> Result<bool> {
        Ok(sim.solver.peak_velocity().is_finite())
    }
}

/// A gradient's way back on the CPU: a segment's velocities and what correlates them.
struct Segments {
    c: Correlator,
    /// The velocities before the segment's first step, then after each of its steps.
    segment: Vec<[Vec<f32>; 3]>,
    /// In a medium that attenuates under a free surface, ∂z vz on the surface as each of
    /// the segment's steps fixed it, a plane beside each entry of `segment` (the first
    /// empty): the velocities alone don't give it.
    surface: Vec<Vec<f32>>,
    /// Bytes held besides the segment.
    fixed: usize,
    /// The most bytes held at once.
    peak: usize,
}

impl crate::replay::Back for Segments {
    type Checkpoint = State;
    const WAVEFIELDS: &'static str = "the adjoint wavefield";

    fn restore(&mut self, sim: &mut Simulation, checkpoint: &State) -> Result<()> {
        sim.solver.restore(checkpoint);
        self.segment.clear();
        self.segment.push(velocities(&sim.solver));
        self.surface.clear();
        self.surface.push(Vec::new());
        Ok(())
    }

    fn replay(&mut self, sim: &mut Simulation, slot: usize) -> Result<()> {
        debug_assert_eq!(slot, self.segment.len());
        let plane = self.c.surface_plane();
        if let Medium::Lossy(LossyBack {
            kept: Some((kept, lossy)),
            ..
        }) = &mut self.c.back
        {
            // Where values are kept, the same step, bit for bit, keeping what a Born run
            // scatters at the positions.
            let n = sim.solver.step;
            let mut noted = (plane > 0).then(|| vec![0.0f32; plane]);
            lossy.replayed.clear();
            sim.step_keeping(&mut lossy.replayed, noted.as_deref_mut());
            self.surface.extend(noted);
            lossy.keep_forward(kept, n);
        } else if plane > 0 {
            let mut noted = vec![0.0f32; plane];
            sim.step_noting(&mut noted);
            self.surface.push(noted);
        } else {
            sim.step();
        }
        self.segment.push(velocities(&sim.solver));
        let len = sim.solver.grid().padded_len();
        let held = 4 * (3 * len * self.segment.len() + plane * (self.segment.len() - 1));
        self.peak = self.peak.max(self.fixed + held);
        Ok(())
    }

    fn step_back(&mut self, sim: &Simulation, n: usize, before: usize) -> Result<()> {
        if let Medium::Lossy(l) = &mut self.c.back
            && !l.surface.is_empty()
        {
            l.surface.copy_from_slice(&self.surface[before + 1]);
        }
        let [before, after] =
            [before, before + 1].map(|i| self.segment[i].each_ref().map(Vec::as_slice));
        crate::replay::gradient_step(&mut self.c, &sim.solver, n, before, after)
    }

    fn finite(&mut self) -> Result<bool> {
        Ok(self.c.adjoint().solver.peak_velocity().is_finite())
    }
}

/// [`gradient_with`] getting the forward wavefield back by rebuilding it backwards, from the
/// band around the layers ([`Strategy::Reconstruct`]) or inside a surface
/// ([`Strategy::Surface`]), a segment at a time.
fn rebuild(
    sim: &mut Simulation,
    adjoint_source: impl FnOnce(&Receivers) -> Result<(f64, Vec<Vec<f32>>)>,
    strategy: Strategy,
) -> Result<Run> {
    ensure!(sim.solver.step == 0, "the forward run must start at rest");
    let steps = sim.steps;
    let band = matches!(strategy, Strategy::Reconstruct { .. }).then(|| sim.band());
    let surface = match strategy {
        Strategy::Surface { inset, .. } => Some(Surface::new(&sim.solver, inset)?),
        _ => None,
    };
    let (every, strategy) = match strategy {
        Strategy::Reconstruct { segment } => {
            let record = 4 * band.as_ref().map_or(0, Band::len) as u64;
            let k = reconstruction_segment(steps, sim.solver.state_bytes() as u64, record, segment);
            (k, Strategy::Reconstruct { segment: Some(k) })
        }
        Strategy::Surface { segment, inset } => {
            let record = 4 * surface.as_ref().map_or(0, Surface::len) as u64;
            let k = reconstruction_segment(steps, sim.solver.state_bytes() as u64, record, segment);
            let inset = inset.unwrap_or(sim.solver.stencil().half_length());
            (
                k,
                Strategy::Surface {
                    segment: Some(k),
                    inset: Some(inset),
                },
            )
        }
        Strategy::Checkpoints { .. } => bail!("checkpoints replay; they don't rebuild"),
    };
    let segments = steps.div_ceil(every);
    // The last segment needs no checkpoint: its band is saved on the way forward.
    let last = segments.saturating_sub(1) * every;
    let mut records = match (&band, &surface) {
        (Some(b), _) => vec![0.0f32; every * b.len()],
        // A segment's records run from the state before its first step to the state after
        // its last.
        (_, Some(s)) => vec![0.0f32; (every + 1) * s.len()],
        _ => Vec::new(),
    };

    // Forward, keeping the state at the start of every segment.
    let mut checkpoints: Vec<State> = Vec::with_capacity(segments);
    for n in 0..steps {
        if n.is_multiple_of(every) && n < last {
            checkpoints.push(sim.solver.state());
        }
        if let Some(b) = &band
            && n >= last
        {
            let r = (n - last) * b.len();
            b.save(&sim.solver.fields, &mut records[r..r + b.len()]);
        }
        if let Some(s) = &surface
            && n >= last
        {
            let r = (n - last) * s.len();
            s.save(&sim.solver.fields, &mut records[r..r + s.len()]);
        }
        sim.advance();
        if (n.is_multiple_of(100) || n + 1 == steps) && !sim.solver.peak_velocity().is_finite() {
            bail!("the forward wavefield blew up by step {}", n + 1);
        }
    }
    if let Some(s) = &surface {
        let r = (steps - last) * s.len();
        s.save(&sim.solver.fields, &mut records[r..r + s.len()]);
    }
    let (misfit, residuals) = residuals_of(sim, adjoint_source)?;
    let mut c = Correlator::new(sim, residuals, steps)?;
    let len = sim.solver.grid().padded_len();
    // Besides the checkpoints and what holds the forward field: both runs, the sums, the
    // illumination and the two strains.
    let fixed = sim.memory_bytes() + c.memory_bytes();
    let held_checkpoints = checkpoints.iter().map(State::memory_bytes).sum::<usize>();
    // The velocities after the step being taken back, for the density term.
    let mut after: [Vec<f32>; 3] = std::array::from_fn(|_| vec![0.0f32; len]);
    let peak_bytes = fixed
        + held_checkpoints
        + 4 * records.len()
        + band.as_ref().map_or(0, Band::memory_bytes)
        + surface.as_ref().map_or(0, Surface::memory_bytes)
        + 4 * after.iter().map(Vec::len).sum::<usize>();

    if let Some(band) = &band {
        let blen = band.len();
        for s in (0..segments).rev() {
            let start = s * every;
            let end = (start + every).min(steps);
            if start < last {
                // Replay the segment for its band; it ends where the next one started.
                sim.solver.restore(&checkpoints[s]);
                for n in start..end {
                    let r = (n - start) * blen;
                    band.save(&sim.solver.fields, &mut records[r..r + blen]);
                    sim.step();
                }
            }
            for n in (start..end).rev() {
                for (a, v) in after.iter_mut().zip(sim.solver.fields.velocities()) {
                    a.copy_from_slice(v);
                }
                let r = (n - start) * blen;
                sim.step_back(band, &records[r..r + blen]);
                let before = sim.solver.fields.velocities();
                let after = after.each_ref().map(Vec::as_slice);
                crate::replay::gradient_step(&mut c, &sim.solver, n, before, after)?;
            }
            c.check()?;
        }
    } else if let Some(surface) = &surface {
        let slen = surface.len();
        let ops = sim.truncated_sources(surface);
        for s in (0..segments).rev() {
            let start = s * every;
            let end = (start + every).min(steps);
            let record = |n: usize| (n - start) * slen..(n - start + 1) * slen;
            if start < last {
                sim.solver.restore(&checkpoints[s]);
                for n in start..end {
                    surface.save(&sim.solver.fields, &mut records[record(n)]);
                    sim.step();
                }
                surface.save(&sim.solver.fields, &mut records[record(end)]);
            }
            // From the segment's end, exact, truncated to the surface and reversed.
            sim.begin_rebuild(surface, &ops, end, &records[record(end)]);
            for n in (start..end).rev() {
                for (a, v) in after.iter_mut().zip(sim.solver.fields.velocities()) {
                    a.copy_from_slice(v);
                }
                sim.rebuild_step(surface, &ops, n, &records[record(n)]);
                let before = sim.solver.fields.velocities();
                let after = after.each_ref().map(Vec::as_slice);
                crate::replay::gradient_step(&mut c, &sim.solver, n, before, after)?;
            }
            sim.solver.step = start;
            c.check()?;
        }
    }

    // The gradient's own arrays mustn't come on top of the rest.
    drop((checkpoints, records, after));
    let (sums, illumination, _, _) = c.finish();
    Ok(Run {
        gradient: to_nodes(&sim.solver, &sums),
        misfit,
        checkpoint_every: every,
        memory_bytes: peak_bytes,
        illumination,
        strategy,
    })
}

/// The adjoint run and what it is correlated into, a forward step at a time in reverse.
struct Correlator {
    pressure: PressureResiduals,
    sums: Sums,
    illumination: Vec<f64>,
    strain: [Vec<f32>; 6],
    /// The adjoint run, and what it keeps as its medium is elastic or attenuates.
    back: Medium<ElasticBack, LossyBack>,
}

/// A gradient's adjoint run in an elastic medium, and the adjoint strain summed from its
/// strain rates and the pressure residuals.
struct ElasticBack {
    adjoint: Adjoint,
    strain: [Vec<f32>; 6],
    /// The values kept at a few positions, if any are asked for.
    kept: Option<Kept>,
}

/// A gradient's adjoint run in a medium that attenuates, which keeps its strain itself as
/// its relaxations leave it ([`Keeping`]), and what the correlations take besides.
struct LossyBack {
    adjoint: Keeping,
    /// The sums for 1/Q.
    losses: Losses,
    /// Under a free surface, ∂z vz on the surface as the forward step being correlated
    /// fixed it (the way back sets it before each step), a value a node of the plane; else
    /// empty.
    surface: Vec<f32>,
    /// The values kept at a few positions, if any are asked for, and what is kept there
    /// besides.
    kept: Option<(Kept, KeptLossy)>,
}

/// The values [`Correlator::keep`] keeps at a few padded positions, a row a step.
struct Kept {
    points: Vec<usize>,
    forward: Vec<[f32; 9]>,
    adjoint: Vec<[f32; 9]>,
}

impl Kept {
    fn new(points: &[usize], steps: usize) -> Self {
        let np = points.len();
        Self {
            points: points.to_vec(),
            forward: vec![[0.0f32; 9]; steps * np],
            adjoint: vec![[0.0f32; 9]; steps * np],
        }
    }

    fn memory_bytes(&self) -> usize {
        std::mem::size_of_val(self.forward.as_slice())
            + std::mem::size_of_val(self.adjoint.as_slice())
    }

    /// Keeps forward step `n`'s velocity change from `before` to `after` and the adjoint
    /// velocities and `strain`, and, if given, the forward strain rates `forward` (in a
    /// medium that attenuates the forward step kept its own as it was replayed:
    /// [`KeptLossy::keep_forward`]).
    fn keep(
        &mut self,
        n: usize,
        adjoint: &Solver,
        strain: &[Vec<f32>; 6],
        forward: Option<&[Vec<f32>; 6]>,
        before: [&[f32]; 3],
        after: [&[f32]; 3],
    ) {
        let np = self.points.len();
        let back = adjoint.fields.velocities();
        let rows = self.forward[n * np..(n + 1) * np]
            .iter_mut()
            .zip(&mut self.adjoint[n * np..(n + 1) * np]);
        for (&p, (f, a)) in self.points.iter().zip(rows) {
            for c in 0..3 {
                f[c] = after[c][p] - before[c][p];
                a[c] = back[c][p];
            }
            for c in 0..6 {
                if let Some(forward) = forward {
                    f[3 + c] = forward[c][p];
                }
                a[3 + c] = strain[c][p];
            }
        }
    }
}

/// What [`Kept`] holds besides in a medium that attenuates ([`Lossy`]), and what it takes to
/// sum the forward strain rates against the second derivative of the adjoint strain's
/// relaxations with respect to 1/Q.
struct KeptLossy {
    /// The positions among the interior nodes, where the mechanisms' memory is.
    at: Vec<usize>,
    forward: Vec<[f32; 6]>,
    adjoint: Vec<[f32; 6]>,
    /// Per position, that second derivative of the adjoint strain so far, as the adjoint run
    /// keeps the strain itself and the first ([`Relaxed`]); and the strain as the step's
    /// correlations read it, to tell what the stress update then adds.
    curving: Vec<[f32; 6]>,
    ahead: Vec<[f32; 6]>,
    curved: Vec<[f64; 5]>,
    /// What the forward step being replayed makes of its strain rates through its
    /// relaxations, of that step alone ([`Simulation::step_keeping`]).
    replayed: Relaxed,
}

impl KeptLossy {
    fn memory_bytes(&self) -> usize {
        std::mem::size_of_val(self.at.as_slice())
            + std::mem::size_of_val(self.forward.as_slice())
            + std::mem::size_of_val(self.adjoint.as_slice())
            + std::mem::size_of_val(self.curving.as_slice())
            + std::mem::size_of_val(self.ahead.as_slice())
            + std::mem::size_of_val(self.curved.as_slice())
            + self.replayed.memory_bytes()
    }

    /// Keeps at the positions what forward step `n`'s relaxations made of its strain rates
    /// (`replayed`, of that step alone), and that's derivative with respect to 1/Q: the
    /// forward values a Born run scatters there, in the strain rates' place.
    fn keep_forward(&mut self, kept: &mut Kept, n: usize) {
        let np = kept.points.len();
        let relaxed = &self.replayed;
        let rows = kept.forward[n * np..(n + 1) * np]
            .iter_mut()
            .zip(&mut self.forward[n * np..(n + 1) * np]);
        for (&p, (f, lost)) in kept.points.iter().zip(rows) {
            for c in 0..6 {
                f[3 + c] = relaxed.strain[c][p];
            }
            *lost = LOSSY.map(|c| relaxed.loss[c][p]);
        }
    }
}

/// [`Relaxed`]'s six strains in the order a gradient run keeps them at positions
/// ([`Lossy`]): first the four whose moduli's 1/Q follow the model, the dilatation and the
/// three shears, then the xx and yy deviators, whose 1/Q at a node is 1/Qs and changes only
/// where the quality factors do.
pub(crate) const LOSSY: [usize; 6] = [0, 3, 4, 5, 1, 2];

/// What the second derivative with respect to 1/Q of the relaxation of `adjoint`'s strain
/// `c` (of [`Relaxed`]'s six) makes of its last step's strain rate at the padded position
/// `p`, `at` among the interior nodes: `relaxed` is what the relaxation itself made of it;
/// `relaxation` is how `adjoint`'s moduli relax.
pub(crate) fn curved_loss_at(
    adjoint: &Solver,
    relaxation: &Relaxation,
    c: usize,
    p: usize,
    at: usize,
    relaxed: f32,
) -> f32 {
    let s = match c {
        0 => &relaxation.bulk,
        1 | 2 => &relaxation.shear,
        3 => &relaxation.sxy,
        4 => &relaxation.sxz,
        _ => &relaxation.syz,
    };
    let len = adjoint.grid().interior_len();
    let memory = &adjoint.relaxing()[c];
    crate::born::curved_loss(&relaxation.stepping, memory, len, at, s[p], relaxed)
}

impl Correlator {
    fn new(sim: &Simulation, residuals: Vec<Vec<f32>>, steps: usize) -> Result<Self> {
        let pressure = PressureResiduals::new(sim, &residuals);
        let g = sim.solver.grid();
        let len = g.padded_len();
        let six = || std::array::from_fn::<_, 6, _>(|_| vec![0.0f32; len]);
        let back = match sim.solver.medium() {
            Medium::Elastic(()) => {
                let mut strain = six();
                pressure.add(&mut strain, steps);
                Medium::Elastic(ElasticBack {
                    adjoint: Adjoint::new(sim, residuals)?,
                    strain,
                    kept: None,
                })
            }
            // The adjoint run keeps its strain itself, the pressure residuals' share with it,
            // from its start.
            Medium::Lossy(_) => {
                let surface = sim.solver.free_surface();
                Medium::Lossy(LossyBack {
                    adjoint: Adjoint::keeping(sim, residuals)?,
                    losses: vec![[0.0; 5]; len],
                    surface: vec![0.0f32; if surface { g.n[0] * g.n[1] } else { 0 }],
                    kept: None,
                })
            }
        };
        Ok(Self {
            pressure,
            sums: vec![[0.0; 8]; len],
            illumination: vec![0.0f64; g.interior_len()],
            strain: six(),
            back,
        })
    }

    fn adjoint(&self) -> &Adjoint {
        match &self.back {
            Medium::Elastic(e) => &e.adjoint,
            Medium::Lossy(l) => &l.adjoint,
        }
    }

    fn adjoint_mut(&mut self) -> &mut Adjoint {
        match &mut self.back {
            Medium::Elastic(e) => &mut e.adjoint,
            Medium::Lossy(l) => &mut l.adjoint,
        }
    }

    /// The nodes of a free surface's plane on which a medium that attenuates notes ∂z vz
    /// as each forward step fixed it; none in an elastic medium or without a free surface.
    fn surface_plane(&self) -> usize {
        match &self.back {
            Medium::Lossy(l) => l.surface.len(),
            Medium::Elastic(_) => 0,
        }
    }

    /// Keeps the values at the padded positions `points` for each of `steps` steps.
    fn keep_at(&mut self, points: &[usize], steps: usize) {
        if points.is_empty() {
            return;
        }
        let kept = Kept::new(points, steps);
        let l = match &mut self.back {
            Medium::Elastic(e) => {
                e.kept = Some(kept);
                return;
            }
            Medium::Lossy(l) => l,
        };
        let np = points.len();
        let (adjoint, relaxation) = (&l.adjoint.solver, l.adjoint.relaxation());
        let relaxed = l.adjoint.kept();
        let g = adjoint.grid();
        let [hx, hy, hz] = g.halos();
        let [_, sy, sz] = g.strides();
        let at: Vec<usize> = points
            .iter()
            .map(|&p| g.interior_idx(p % sy - hx, (p % sz) / sy - hy, p / sz - hz))
            .collect();
        // What the run's start, the last pressure residuals, left of it.
        let curving = points
            .iter()
            .zip(&at)
            .map(|(&p, &at)| {
                LOSSY.map(|c| curved_loss_at(adjoint, relaxation, c, p, at, relaxed.strain[c][p]))
            })
            .collect();
        let lossy = KeptLossy {
            at,
            forward: vec![[0.0f32; 6]; steps * np],
            adjoint: vec![[0.0f32; 6]; steps * np],
            curving,
            ahead: vec![[0.0f32; 6]; np],
            curved: vec![[0.0f64; 5]; np],
            replayed: Relaxed::zeros(g.padded_len()),
        };
        l.kept = Some((kept, lossy));
    }

    fn memory_bytes(&self) -> usize {
        let back = match &self.back {
            Medium::Elastic(e) => {
                4 * e.strain.iter().map(Vec::len).sum::<usize>()
                    + e.kept.as_ref().map_or(0, Kept::memory_bytes)
            }
            Medium::Lossy(l) => {
                std::mem::size_of_val(l.losses.as_slice())
                    + 4 * l.surface.len()
                    + l.kept
                        .as_ref()
                        .map_or(0, |(k, l)| k.memory_bytes() + l.memory_bytes())
            }
        };
        self.adjoint().memory_bytes()
            + self.pressure.memory_bytes()
            + std::mem::size_of_val(self.sums.as_slice())
            + std::mem::size_of_val(self.illumination.as_slice())
            + 4 * self.strain.iter().map(Vec::len).sum::<usize>()
            + back
    }

    fn check(&self) -> Result<()> {
        ensure!(
            self.adjoint().solver.peak_velocity().is_finite(),
            "the adjoint wavefield blew up"
        );
        Ok(())
    }

    /// The sums, the illumination, the values kept, and in a medium that attenuates the
    /// sums for 1/Q and what is kept besides, freeing the rest.
    #[allow(clippy::type_complexity)]
    fn finish(
        self,
    ) -> (
        Sums,
        Vec<f64>,
        [Vec<[f32; 9]>; 2],
        Medium<(), LossyReplayed>,
    ) {
        let both = |k: Kept| [k.forward, k.adjoint];
        let none = || [Vec::new(), Vec::new()];
        let (kept, medium) = match self.back {
            Medium::Elastic(e) => (e.kept.map_or_else(none, both), Medium::Elastic(())),
            Medium::Lossy(l) => {
                let (kept, lossy) = match l.kept {
                    Some((k, l)) => (
                        both(k),
                        Lossy {
                            kept: [l.forward, l.adjoint],
                            curved: l.curved,
                        },
                    ),
                    None => (none(), Lossy::default()),
                };
                let losses = l.losses;
                (
                    kept,
                    Medium::Lossy(LossyReplayed {
                        losses,
                        kept: lossy,
                    }),
                )
            }
        };
        (self.sums, self.illumination, kept, medium)
    }
}

impl crate::replay::Correlate for Correlator {
    type Forward = Solver;
    type Velocities<'a> = [&'a [f32]; 3];

    fn strain_rate(&mut self, forward: &Solver, after: [&[f32]; 3]) -> Result<()> {
        forward.strain_rate(after, &mut self.strain);
        if let Medium::Lossy(l) = &self.back
            && !l.surface.is_empty()
        {
            // ∂z vz as the forward step's free surface fixed it through its memory.
            let g = forward.grid();
            let nx = g.n[0];
            for (j, noted) in l.surface.chunks(nx).enumerate() {
                let row = g.idx(0, j, 0);
                self.strain[2][row..row + nx].copy_from_slice(noted);
            }
        }
        Ok(())
    }

    fn adjoint_step(&mut self) -> Result<Option<usize>> {
        let adjoint = self.adjoint_mut();
        adjoint.step();
        Ok(adjoint.forward_step())
    }

    fn relaxes(&self) -> bool {
        self.back.is_lossy()
    }

    fn adjoint_velocities(&mut self) -> Result<Option<usize>> {
        let adjoint = self.adjoint_mut();
        let n = adjoint.pairing();
        adjoint.step_velocity_adding(|_| {});
        Ok(n)
    }

    fn adjoint_stresses(&mut self) -> Result<()> {
        let Medium::Lossy(l) = &mut self.back else {
            unreachable!("only a medium that attenuates steps back in halves")
        };
        l.adjoint.step_stress_adding(|_| {});
        // Where values are kept: the second derivative of what this step's relaxations
        // made, from what the kept strain gained by it.
        if let Some((k, kl)) = &mut l.kept {
            let (adjoint, relaxation) = (&l.adjoint.solver, l.adjoint.relaxation());
            let relaxed = l.adjoint.kept();
            let rows = kl.curving.iter_mut().zip(&kl.ahead);
            for ((&p, &at), (curving, ahead)) in k.points.iter().zip(&kl.at).zip(rows) {
                for (i, c) in LOSSY.into_iter().enumerate() {
                    let step = relaxed.strain[c][p] - ahead[i];
                    curving[i] += curved_loss_at(adjoint, relaxation, c, p, at, step);
                }
            }
        }
        Ok(())
    }

    fn correlate(
        &mut self,
        forward: &Solver,
        before: [&[f32]; 3],
        after: [&[f32]; 3],
    ) -> Result<()> {
        match &mut self.back {
            Medium::Lossy(l) => correlate_relaxed(
                forward,
                &l.adjoint.solver,
                &mut self.sums,
                &mut l.losses,
                &mut self.illumination,
                l.adjoint.kept(),
                &self.strain,
                before,
                after,
            ),
            Medium::Elastic(e) => correlate(
                forward,
                &e.adjoint.solver,
                &mut self.sums,
                &mut self.illumination,
                [&e.strain, &self.strain],
                before,
                after,
            ),
        }
        Ok(())
    }

    fn keep(&mut self, n: usize, before: [&[f32]; 3], after: [&[f32]; 3]) -> Result<()> {
        let l = match &mut self.back {
            Medium::Elastic(e) => {
                if let Some(k) = &mut e.kept {
                    let strain = Some(&self.strain);
                    k.keep(n, &e.adjoint.solver, &e.strain, strain, before, after);
                }
                return Ok(());
            }
            Medium::Lossy(l) => l,
        };
        let Some((k, kl)) = &mut l.kept else {
            return Ok(());
        };
        let adjoint = &l.adjoint.solver;
        let relaxed = l.adjoint.kept();
        k.keep(n, adjoint, &relaxed.strain, None, before, after);
        let np = k.points.len();
        let g = adjoint.grid();
        let plane = g.plane_len();
        let rows = (kl.adjoint[n * np..(n + 1) * np].iter_mut())
            .zip(&mut kl.ahead)
            .zip(kl.curving.iter().zip(&mut kl.curved));
        for (&p, ((lost, ahead), (curving, curved))) in k.points.iter().zip(rows) {
            *lost = LOSSY.map(|c| relaxed.loss[c][p]);
            *ahead = LOSSY.map(|c| relaxed.strain[c][p]);
            // As `correlate_relaxed` sums the forward strain rates against the relaxations'
            // first derivative, against the second.
            let k = p / plane - g.halos()[2];
            let e = |c: usize| self.strain[c][p] as f64;
            let theta = e(0) + e(1) + e(2);
            curved[0] += -weight(adjoint, Field::Sxx, k) * curving[0] as f64 * theta;
            let shears = [Field::Sxy, Field::Sxz, Field::Syz];
            for (c, field) in shears.into_iter().enumerate() {
                curved[1 + c] += -weight(adjoint, field, k) * curving[1 + c] as f64 * e(3 + c);
            }
            let (xx, yy) = (curving[4] as f64, curving[5] as f64);
            curved[4] +=
                -weight(adjoint, Field::Sxx, k) * (xx * (e(0) - e(2)) + yy * (e(1) - e(2)));
        }
        Ok(())
    }

    fn add_adjoint_strain_rate(&mut self) -> Result<()> {
        let Medium::Elastic(e) = &mut self.back else {
            unreachable!("a run that keeps its strain sums none")
        };
        let adjoint = &e.adjoint.solver;
        adjoint.add_strain_rate(adjoint.fields.velocities(), &mut e.strain);
        Ok(())
    }

    fn add_pressure(&mut self, n: usize) -> Result<()> {
        let Medium::Elastic(e) = &mut self.back else {
            unreachable!("a run that keeps its strain sums none")
        };
        self.pressure.add(&mut e.strain, n);
        Ok(())
    }
}

/// A copy of the velocities `s` holds.
pub(crate) fn velocities(s: &Solver) -> [Vec<f32>; 3] {
    s.fields.velocities().map(<[f32]>::to_vec)
}

/// A term of a pressure residual: (normal component 0–2, padded index, its interpolation
/// weight / (3W) there).
pub(crate) type PressureTerm = (usize, usize, f32);

/// The pressure residuals, as they enter the adjoint strain.
pub(crate) struct PressureResiduals {
    /// For each receiver, the terms it reads pressure from ([`PressureTerm`]). On a node, one
    /// per component.
    terms: Vec<Vec<PressureTerm>>,
    /// The pressure residuals, (receivers, samples), if pressure was recorded.
    values: Option<Vec<f32>>,
    samples: usize,
    record_every: usize,
}

impl PressureResiduals {
    pub(crate) fn new(sim: &Simulation, residuals: &[Vec<f32>]) -> Self {
        let r = &sim.receivers;
        let s = &sim.solver;
        let g = s.grid();
        let volume = g.cell_volume() as f32;
        let plane = g.plane_len();
        let terms = r
            .points
            .iter()
            .map(|&p| {
                [Field::Sxx, Field::Syy, Field::Szz]
                    .into_iter()
                    .enumerate()
                    .flat_map(|(c, f)| {
                        s.field_weights(f, p).into_iter().map(move |(i, w)| {
                            let k = i / plane - g.halo;
                            (
                                c,
                                i,
                                w * (1.0 / (3.0 * volume * s.cell_share(Field::Sxx, k))),
                            )
                        })
                    })
                    .collect()
            })
            .collect();
        let values = r
            .components
            .iter()
            .position(|&c| c == Component::P)
            .and_then(|c| residuals.get(c).cloned());
        Self {
            terms,
            values,
            samples: r.samples,
            record_every: sim.record_every,
        }
    }

    pub(crate) fn memory_bytes(&self) -> usize {
        4 * self.values.as_ref().map_or(0, Vec::len)
    }

    /// The sample whose residuals [`PressureResiduals::add`] adds for `n`, if it adds any.
    #[cfg(unix)]
    pub(crate) fn sample_for(&self, n: usize) -> Option<usize> {
        self.values.as_ref()?;
        let step = n.checked_sub(1)?;
        let sample = step / self.record_every;
        (step.is_multiple_of(self.record_every) && sample < self.samples).then_some(sample)
    }

    /// For each receiver, the terms it adds to the adjoint strain: (normal component 0–2,
    /// padded index, weight); and the residuals, (receivers, samples), if pressure was
    /// recorded (crate::cuda).
    #[cfg(unix)]
    pub(crate) fn parts(&self) -> (&[Vec<PressureTerm>], Option<&[f32]>, usize) {
        (&self.terms, self.values.as_deref(), self.samples)
    }

    /// Adds -W⁻¹ r_σ⁽ⁿ⁾, the residual of the pressure read from σ⁽ⁿ⁾ (recorded after forward
    /// step n - 1), to the normal components of the adjoint strain.
    pub(crate) fn add(&self, adjoint_strain: &mut [Vec<f32>; 6], n: usize) {
        let Some(values) = &self.values else {
            return;
        };
        let Some(step) = n.checked_sub(1) else {
            return;
        };
        if !step.is_multiple_of(self.record_every) {
            return;
        }
        let sample = step / self.record_every;
        if sample >= self.samples {
            return;
        }
        for (r, terms) in self.terms.iter().enumerate() {
            let delta = values[r * self.samples + sample];
            for &(c, p, w) in terms {
                adjoint_strain[c][p] += w * delta;
            }
        }
    }
}

/// The cell weight W of `field` on interior plane `k`.
pub(crate) fn weight(s: &Solver, field: Field, k: usize) -> f64 {
    s.grid().cell_volume() * s.cell_share(field, k) as f64
}

/// Adds -W ε̃ ⊗ e for the stiffness at every stress position, `strains` holding ε̃ and e;
/// ṽ (v⁽ⁿ⁺½⁾ - v⁽ⁿ⁻½⁾) for the density at every velocity position, with ṽ the adjoint
/// velocities `adjoint` holds now; and |v⁽ⁿ⁺½⁾|² to the illumination. One pass, since the sums
/// take 64 bytes a node and the pass is limited by memory: in three passes they were read and
/// written twice, and `after` read twice. Each sum gets the same terms in the same order as
/// before, so the gradient is the same bit for bit. The weight and buoyancy of the density
/// terms come in when the sums go to the nodes.
pub(crate) fn correlate(
    s: &Solver,
    adjoint: &Solver,
    sums: &mut Sums,
    illumination: &mut [f64],
    strains: [&[Vec<f32>; 6]; 2],
    before: [&[f32]; 3],
    after: [&[f32]; 3],
) {
    let g = s.grid();
    let [nx, ny, nz] = g.n;
    let len = g.plane_len();
    let halo = g.halo;
    let surface = s.free_surface();
    let [adjoint_strain, strain] = strains;
    let back = adjoint.fields.velocities();
    sums[halo * len..(halo + nz) * len]
        .par_chunks_mut(len)
        .zip(illumination.par_chunks_mut(nx * ny))
        .enumerate()
        .for_each(|(k, (plane, lit))| {
            let w_normal = weight(s, Field::Sxx, k);
            let w_xy = weight(s, Field::Sxy, k);
            let w_xz = weight(s, Field::Sxz, k);
            let w_yz = weight(s, Field::Syz, k);
            let on_surface = surface && k == 0;
            for j in 0..ny {
                let row = g.idx(0, j, k);
                let local = row - (halo + k) * len;
                for i in 0..nx {
                    let p = row + i;
                    let a = |c: usize| adjoint_strain[c][p] as f64;
                    let e = |c: usize| strain[c][p] as f64;
                    let (xx, yy, zz) = (-w_normal * a(0), -w_normal * a(1), -w_normal * a(2));
                    let (exx, eyy, ezz) = (e(0), e(1), e(2));
                    let sum = &mut plane[local + i];
                    if on_surface {
                        // σxx += a ∂x vx + b ∂y vy, σyy += b ∂x vx + a ∂y vy.
                        sum[3] += xx * exx + yy * eyy;
                        sum[4] += xx * eyy + yy * exx;
                    } else {
                        sum[3] += xx * exx + yy * eyy + zz * ezz;
                        sum[4] += xx * (eyy + ezz) + yy * (exx + ezz) + zz * (exx + eyy);
                    }
                    sum[5] += -w_xy * a(3) * e(3);
                    sum[6] += -w_xz * a(4) * e(4);
                    sum[7] += -w_yz * a(5) * e(5);
                    for c in 0..3 {
                        sum[c] += back[c][p] as f64 * (after[c][p] - before[c][p]) as f64;
                    }
                    lit[j * nx + i] += energy(after, p);
                }
            }
        });
}

/// [`correlate`] in a medium that attenuates, into `sums` (the correlations', then those for
/// 1/Q): `relaxed` is what the adjoint run's relaxations have made of its strain, and its
/// derivative with respect to each 1/Q, and `strain` the forward step's plain strain rates,
/// ∂z vz on a free surface the one the step fixed there. The filter being on the adjoint
/// side ([`Relaxed`]), a modulus's term is the two multiplied as without attenuation, but
/// the normal strains come apart as the update takes them: the dilatations for the bulk
/// modulus, Θ̃ θ, and the deviators for twice the shear modulus, X̃ exx + Ỹ eyy + Z̃ ezz
/// with Z̃ = -(X̃ + Ỹ). The same on a free surface, where the strain each run's condition
/// fixed stands for ∂z vz, so no plane-stress moduli are needed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn correlate_relaxed(
    s: &Solver,
    adjoint: &Solver,
    sums: &mut Sums,
    losses: &mut Losses,
    illumination: &mut [f64],
    relaxed: &Relaxed,
    strain: &[Vec<f32>; 6],
    before: [&[f32]; 3],
    after: [&[f32]; 3],
) {
    let g = s.grid();
    let [nx, ny, nz] = g.n;
    let len = g.plane_len();
    let halo = g.halos()[2];
    let back = adjoint.fields.velocities();
    sums[halo * len..(halo + nz) * len]
        .par_chunks_mut(len)
        .zip(losses[halo * len..(halo + nz) * len].par_chunks_mut(len))
        .zip(illumination.par_chunks_mut(nx * ny))
        .enumerate()
        .for_each(|(k, ((plane, lost), lit))| {
            let w_normal = weight(s, Field::Sxx, k);
            let w_shear = [Field::Sxy, Field::Sxz, Field::Syz].map(|f| weight(s, f, k));
            for j in 0..ny {
                let row = g.idx(0, j, k);
                let local = row - (halo + k) * len;
                for i in 0..nx {
                    let p = row + i;
                    let e = |c: usize| strain[c][p] as f64;
                    let (exx, eyy, ezz) = (e(0), e(1), e(2));
                    let theta = exx + eyy + ezz;
                    let (sum, loss) = (&mut plane[local + i], &mut lost[local + i]);
                    // What the relaxations made of the adjoint strain, then its derivative
                    // with respect to 1/Q, each against the same forward strain rates.
                    let terms = |of: &[Vec<f32>; 6]| {
                        let a = |c: usize| of[c][p] as f64;
                        (
                            -w_normal * (a(1) * (exx - ezz) + a(2) * (eyy - ezz)),
                            -w_normal * a(0) * theta,
                            [3, 4, 5].map(|c| -w_shear[c - 3] * a(c) * e(c)),
                        )
                    };
                    let (deviators, dilatation, shears) = terms(&relaxed.strain);
                    sum[3] += deviators;
                    sum[4] += dilatation;
                    for (sum, shear) in sum[5..].iter_mut().zip(shears) {
                        *sum += shear;
                    }
                    let (deviators, dilatation, shears) = terms(&relaxed.loss);
                    loss[0] += dilatation;
                    loss[1] += deviators;
                    for (loss, shear) in loss[2..].iter_mut().zip(shears) {
                        *loss += shear;
                    }
                    for c in 0..3 {
                        sum[c] += back[c][p] as f64 * (after[c][p] - before[c][p]) as f64;
                    }
                    lit[j * nx + i] += energy(after, p);
                }
            }
        });
}

/// [`correlate`]'s terms at one position, on the interior plane `k`, into its sums `sum`:
/// `adjoint` holds the adjoint velocities there and then the adjoint strain, `strain` the
/// strain rates and `change` the velocities' change over the step, each as [`correlate`]
/// reads it from its arrays. The same terms in the same order, so the sums come out bit for
/// bit ([`crate::hessian::hessian_block`] correlates Born runs at a few positions with it).
pub(crate) fn correlate_at(
    s: &Solver,
    k: usize,
    sum: &mut [f64; 8],
    adjoint: &[f32; 9],
    strain: [f32; 6],
    change: [f32; 3],
) {
    let w_normal = weight(s, Field::Sxx, k);
    let a = |c: usize| adjoint[3 + c] as f64;
    let e = |c: usize| strain[c] as f64;
    let (xx, yy, zz) = (-w_normal * a(0), -w_normal * a(1), -w_normal * a(2));
    let (exx, eyy, ezz) = (e(0), e(1), e(2));
    if s.free_surface() && k == 0 {
        sum[3] += xx * exx + yy * eyy;
        sum[4] += xx * eyy + yy * exx;
    } else {
        sum[3] += xx * exx + yy * eyy + zz * ezz;
        sum[4] += xx * (eyy + ezz) + yy * (exx + ezz) + zz * (exx + eyy);
    }
    sum[5] += -weight(s, Field::Sxy, k) * a(3) * e(3);
    sum[6] += -weight(s, Field::Sxz, k) * a(4) * e(4);
    sum[7] += -weight(s, Field::Syz, k) * a(5) * e(5);
    for c in 0..3 {
        sum[c] += adjoint[c] as f64 * change[c] as f64;
    }
}

/// [`correlate_relaxed`]'s terms at one position, on the interior plane `k`, into its sums
/// and those for 1/Q, `sums`, as [`correlate_at`] has [`correlate`]'s: `adjoint` holds the
/// adjoint velocities there and then what the adjoint run's relaxations have made of its
/// strain, and with it that's derivative with respect to 1/Q for the six strains in the
/// order of [`LOSSY`]; `strain` the plain strain rates, ∂z vz on a free surface the one the
/// step fixed there.
pub(crate) fn correlate_relaxed_at(
    s: &Solver,
    k: usize,
    sums: (&mut [f64; 8], &mut [f64; 5]),
    adjoint: (&[f32; 9], &[f32; 6]),
    strain: [f32; 6],
    change: [f32; 3],
) {
    let (sum, loss) = sums;
    let (adjoint, adjoint_loss) = adjoint;
    let w_normal = weight(s, Field::Sxx, k);
    let w_shear = [Field::Sxy, Field::Sxz, Field::Syz].map(|f| weight(s, f, k));
    let a = |c: usize| adjoint[3 + c] as f64;
    let d = |c: usize| adjoint_loss[c] as f64;
    let e = |c: usize| strain[c] as f64;
    let (exx, eyy, ezz) = (e(0), e(1), e(2));
    let theta = exx + eyy + ezz;
    sum[3] += -w_normal * (a(1) * (exx - ezz) + a(2) * (eyy - ezz));
    sum[4] += -w_normal * a(0) * theta;
    loss[0] += -w_normal * d(0) * theta;
    loss[1] += -w_normal * (d(4) * (exx - ezz) + d(5) * (eyy - ezz));
    for c in 0..3 {
        sum[5 + c] += -w_shear[c] * a(3 + c) * e(3 + c);
        loss[2 + c] += -w_shear[c] * d(1 + c) * e(3 + c);
    }
    for c in 0..3 {
        sum[c] += adjoint[c] as f64 * change[c] as f64;
    }
}

/// |v|² at padded index `p`, each component of `v` taken where it is stored.
#[inline(always)]
fn energy(v: [&[f32]; 3], p: usize) -> f64 {
    v.iter().map(|c| (c[p] as f64).powi(2)).sum::<f64>()
}

/// Adds |v|² at every interior node of `g`, each component of `v` taken where it is stored.
pub(crate) fn illuminate(g: &Grid, illumination: &mut [f64], v: [&[f32]; 3]) {
    let [nx, ny, _] = g.n;
    illumination
        .par_chunks_mut(nx * ny)
        .enumerate()
        .for_each(|(k, plane)| {
            for j in 0..ny {
                let row = g.idx(0, j, k);
                for i in 0..nx {
                    plane[j * nx + i] += energy(v, row + i);
                }
            }
        });
}

/// Takes the sums from the staggered positions to ρ, λ and μ at the nodes.
pub(crate) fn to_nodes(s: &Solver, sums: &Sums) -> Gradient {
    let g = s.grid();
    let [nx, ny, nz] = g.n;
    let dt = s.dt();
    let model = s.model();
    let n = g.interior_len();
    let mut out = Gradient {
        rho: vec![0.0; n],
        lambda: vec![0.0; n],
        mu: vec![0.0; n],
        loss: None,
    };
    let node =
        |i: usize, j: usize, k: usize| g.interior_idx(i.min(nx - 1), j.min(ny - 1), k.min(nz - 1));
    let mu_at = |q: usize| model.rho[q] as f64 * (model.vs[q] as f64).powi(2);
    let m = s.material();
    let fields = [Field::Vx, Field::Vy, Field::Vz];
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                let p = g.idx(i, j, k);
                let here = node(i, j, k);
                let sum = &sums[p];
                // Density: B = 2dt/(ρ₁ + ρ₂), ∂B/∂ρ = -B²/(2dt), so ∂χ/∂ρ = -W Σ ṽ Δv / (2dt)
                // for each of the two nodes.
                for (c, &field) in fields.iter().enumerate() {
                    let d = -weight(s, field, k) * sum[c] / (2.0 * dt);
                    let mut next = [i, j, k];
                    next[c] += 1;
                    out.rho[here] += d;
                    out.rho[node(next[0], next[1], next[2])] += d;
                }
                // l2m = dt(λ + 2μ), lam = dt λ; on the free surface through a and b.
                let (g_l2m, g_lam) = if s.free_surface() && k == 0 {
                    let (l2, l) = (m.l2m[p] as f64, m.lam[p] as f64);
                    let r = if l2 > 0.0 { l / l2 } else { 0.0 };
                    let (ga, gb) = (sum[3], sum[4]);
                    (
                        ga * (1.0 + r * r) + gb * r * r,
                        ga * (-2.0 * r) + gb * (1.0 - 2.0 * r),
                    )
                } else {
                    (sum[3], sum[4])
                };
                out.lambda[here] += dt * (g_l2m + g_lam);
                out.mu[here] += 2.0 * dt * g_l2m;
                // Shear: dt × the harmonic mean H of μ at four nodes, ∂H/∂μ_q = H²/(4 μ_q²).
                for (c, axes) in [(5, [0, 1]), (6, [0, 2]), (7, [1, 2])] {
                    let corners = [[0, 0], [1, 0], [0, 1], [1, 1]].map(|[a, b]| {
                        let mut q = [i, j, k];
                        q[axes[0]] += a;
                        q[axes[1]] += b;
                        node(q[0], q[1], q[2])
                    });
                    let mus = corners.map(mu_at);
                    if mus.iter().any(|&x| x <= 0.0) {
                        continue;
                    }
                    let h = 4.0 / mus.iter().map(|x| 1.0 / x).sum::<f64>();
                    for (&q, &mu) in corners.iter().zip(&mus) {
                        out.mu[q] += dt * sum[c] * h * h / (4.0 * mu * mu);
                    }
                }
            }
        }
    }
    out
}

/// The gradient at the nodes from the sums of a run of `s`: [`to_nodes`] in an elastic
/// medium; in one that attenuates, from its sums for 1/Q too (`losses`, which only a run in
/// such a medium makes), [`relaxed_to_nodes`] with the rows for 1/Qp and 1/Qs
/// ([`losses_to_nodes`]).
pub(crate) fn sums_to_nodes(s: &Solver, sums: &Sums, losses: Medium<(), &Losses>) -> Gradient {
    match s.medium_with(losses) {
        Medium::Elastic(()) => to_nodes(s, sums),
        Medium::Lossy((medium, losses)) => Gradient {
            loss: Some(losses_to_nodes(s, medium, sums, losses)),
            ..relaxed_to_nodes(s, medium, sums, losses)
        },
    }
}

/// [`to_nodes`] in a medium that attenuates, whose 1/Q are held: the sums are for the
/// unrelaxed moduli and for 1/Q where each modulus acts ([`correlate_relaxed`]), and the
/// gradient is for the model's ρ, λ and μ, those of waves at the reference frequency.
///
/// At a node the unrelaxed shear modulus is the model's times its stiffening, and the
/// unrelaxed bulk modulus and its 1/Q follow both of the model's moduli
/// ([`Mechanisms::sensitivity`]). At a shear position the modulus is the harmonic mean H of
/// four nodes' unrelaxed μ, and its 1/Q their mean s̄ weighted by compliance, which moves
/// with a node's modulus wherever the four lose differently: ∂H/∂μ_q = H²/(4 μ_q²) and
/// ∂s̄/∂μ_q = (s̄ − s_q) / (μ_q² Σ 1/μ).
pub(crate) fn relaxed_to_nodes(
    s: &Solver,
    medium: Attenuating<'_>,
    sums: &Sums,
    losses: &Losses,
) -> Gradient {
    let g = s.grid();
    let [nx, ny, nz] = g.n;
    let dt = s.dt();
    let model = s.model();
    let (mechanisms, lost) = (&medium.relaxation.mechanisms, medium.loss);
    let n = g.interior_len();
    let mut out = Gradient {
        rho: vec![0.0; n],
        lambda: vec![0.0; n],
        mu: vec![0.0; n],
        loss: None,
    };
    let node =
        |i: usize, j: usize, k: usize| g.interior_idx(i.min(nx - 1), j.min(ny - 1), k.min(nz - 1));
    // A node's shear modulus stiffened, its stiffening and its 1/Q, as the material takes
    // them ([`crate::solver::Material`]); most nodes lose what their neighbour does, so the
    // last stiffening is kept.
    let stiffened = std::cell::Cell::new((0.0f32, 1.0f64));
    let shear_at = |q: usize| {
        let mu = model.rho[q] as f64 * (model.vs[q] as f64).powi(2);
        let loss = lost.s[q];
        if mu == 0.0 || loss == 0.0 {
            return (mu, 1.0, 0.0);
        }
        if stiffened.get().0 != loss {
            stiffened.set((loss, mechanisms.stiffening(loss as f64)));
        }
        let stiffening = stiffened.get().1;
        (mu * stiffening, stiffening, loss as f64)
    };
    // A node's medium as the scheme steps it and how it follows the model's, kept likewise.
    let mut medium = ([0.0f32; 4], None);
    let fields = [Field::Vx, Field::Vy, Field::Vz];
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                let p = g.idx(i, j, k);
                let here = node(i, j, k);
                let (sum, loss) = (&sums[p], &losses[p]);
                // Density, as without attenuation.
                for (c, &field) in fields.iter().enumerate() {
                    let d = -weight(s, field, k) * sum[c] / (2.0 * dt);
                    let mut next = [i, j, k];
                    next[c] += 1;
                    out.rho[here] += d;
                    out.rho[node(next[0], next[1], next[2])] += d;
                }
                let values = [model.vp[here], model.vs[here], lost.p[here], lost.s[here]];
                if medium.0 != values || medium.1.is_none() {
                    let [vp, vs, lp, ls] = values.map(f64::from);
                    let unrelaxed = mechanisms.unrelaxed(vp, vs, lp, ls);
                    let sensitivity = mechanisms.sensitivity(vp, vs, lp, ls);
                    medium = (values, Some((unrelaxed, sensitivity)));
                }
                let (u, follows) = medium.1.expect("just set");
                let rho = model.rho[here] as f64;
                // The update's κ, times dt as the material holds it, and what the misfit
                // owes to its 1/Q.
                let kappa = dt * rho * (u.vp * u.vp - 4.0 / 3.0 * u.vs * u.vs);
                let (for_two_mu, for_kappa, for_loss) = (sum[3], sum[4], kappa * loss[0]);
                // With respect to the model's P modulus, the shear modulus held, and to its
                // shear modulus, the P modulus held.
                let by_p = dt * for_kappa * follows.bulk[0] + for_loss * follows.bulk_loss[0] / rho;
                let by_shear = dt
                    * (for_kappa * follows.bulk[1] + 2.0 * for_two_mu * follows.shear)
                    + for_loss * follows.bulk_loss[1] / rho;
                out.lambda[here] += by_p;
                out.mu[here] += 2.0 * by_p + by_shear;
                for (c, axes) in [(5, [0, 1]), (6, [0, 2]), (7, [1, 2])] {
                    let corners = [[0, 0], [1, 0], [0, 1], [1, 1]].map(|[a, b]| {
                        let mut q = [i, j, k];
                        q[axes[0]] += a;
                        q[axes[1]] += b;
                        node(q[0], q[1], q[2])
                    });
                    let shears = corners.map(shear_at);
                    if shears.iter().any(|&(mu, _, _)| mu <= 0.0) {
                        continue;
                    }
                    let compliance: f64 = shears.iter().map(|(mu, _, _)| 1.0 / mu).sum();
                    let h = 4.0 / compliance;
                    let mean = shears.iter().map(|(mu, _, s)| s / mu).sum::<f64>() / compliance;
                    for (&q, &(mu, stiffening, s)) in corners.iter().zip(&shears) {
                        let modulus = h * h / (4.0 * mu * mu);
                        let its_loss = (mean - s) / (mu * mu * compliance);
                        out.mu[q] +=
                            stiffening * dt * (sum[c] * modulus + h * loss[c - 3] * its_loss);
                    }
                }
            }
        }
    }
    out
}

/// The gradient for the quality factors in a medium that attenuates: ∂χ/∂(1/Qp) and
/// ∂χ/∂(1/Qs) at the nodes, the model's density and its speeds at the reference frequency
/// held, from the sums [`relaxed_to_nodes`] takes to ρ, λ and μ.
///
/// A node's 1/Qp and 1/Qs reach the scheme four ways ([`Mechanisms::loss_sensitivity`]). The
/// bulk modulus's 1/Q is theirs combined, and the shear modulus's at the node is 1/Qs
/// itself: what the misfit owes to each is the sums for 1/Q times the modulus. The unrelaxed
/// moduli stiffen with the loss, since the model's speeds are those at the reference
/// frequency: μ_U = μ σ(1/Qs), and κ_U through the condition that fixes vp. And at a shear
/// position, the harmonic mean H of four nodes' μ_U and the mean s̄ of their 1/Qs weighted
/// by compliance both move: ∂H/∂s_q = H²/(4 μ_q²) μ_q′ and ∂s̄/∂s_q = 1/(μ_q Σ 1/μ) +
/// (s̄ − s_q)/(μ_q² Σ 1/μ) μ_q′, with μ_q′ = μ σ′(s_q).
///
/// Where a node's bulk modulus is held lossless it feels 1/Qp not at all, and in a fluid
/// nothing follows 1/Qs: the derivative is zero there.
pub(crate) fn losses_to_nodes(
    s: &Solver,
    medium: Attenuating<'_>,
    sums: &Sums,
    losses: &Losses,
) -> [Vec<f64>; 2] {
    let g = s.grid();
    let [nx, ny, nz] = g.n;
    let dt = s.dt();
    let model = s.model();
    let (mechanisms, lost) = (&medium.relaxation.mechanisms, medium.loss);
    let n = g.interior_len();
    let (mut by_p, mut by_s) = (vec![0.0; n], vec![0.0; n]);
    let node =
        |i: usize, j: usize, k: usize| g.interior_idx(i.min(nx - 1), j.min(ny - 1), k.min(nz - 1));
    // A node's unrelaxed shear modulus, how it grows with the node's 1/Qs, and that 1/Qs;
    // most nodes lose what their neighbour does, so the last stiffening is kept.
    let stiffened = std::cell::Cell::new((f32::NAN, 1.0f64, 0.0f64));
    let shear_at = |q: usize| {
        let mu = model.rho[q] as f64 * (model.vs[q] as f64).powi(2);
        let loss = lost.s[q];
        if mu == 0.0 {
            return (0.0, 0.0, 0.0);
        }
        if stiffened.get().0 != loss {
            let l = loss as f64;
            stiffened.set((
                loss,
                mechanisms.stiffening(l),
                mechanisms.stiffening_slope(l),
            ));
        }
        let (_, stiffening, slope) = stiffened.get();
        (mu * stiffening, mu * slope, loss as f64)
    };
    // A node's medium as the scheme steps it and how it follows the node's 1/Q, kept likewise.
    let mut medium = ([0.0f32; 4], None);
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                let p = g.idx(i, j, k);
                let here = node(i, j, k);
                let (sum, loss) = (&sums[p], &losses[p]);
                let values = [model.vp[here], model.vs[here], lost.p[here], lost.s[here]];
                if medium.0 != values || medium.1.is_none() {
                    let [vp, vs, lp, ls] = values.map(f64::from);
                    let unrelaxed = mechanisms.unrelaxed(vp, vs, lp, ls);
                    let follows = mechanisms.loss_sensitivity(vp, vs, lp, ls);
                    medium = (values, Some((unrelaxed, follows)));
                }
                let (u, follows) = medium.1.expect("just set");
                let rho = model.rho[here] as f64;
                // The update's κ and 2μ at the node, times dt as the material holds them,
                // and what the misfit owes to each one's 1/Q.
                let kappa = dt * rho * (u.vp * u.vp - 4.0 / 3.0 * u.vs * u.vs);
                let two_mu = 2.0 * dt * rho * u.vs * u.vs;
                let (for_two_mu, for_kappa) = (sum[3], sum[4]);
                let (for_bulk_loss, for_shear_loss) = (kappa * loss[0], two_mu * loss[1]);
                by_p[here] +=
                    dt * rho * for_kappa * follows.bulk[0] + for_bulk_loss * follows.bulk_loss[0];
                by_s[here] +=
                    dt * rho * (for_kappa * follows.bulk[1] + 2.0 * for_two_mu * follows.shear)
                        + for_bulk_loss * follows.bulk_loss[1]
                        + for_shear_loss;
                for (c, axes) in [(5, [0, 1]), (6, [0, 2]), (7, [1, 2])] {
                    let corners = [[0, 0], [1, 0], [0, 1], [1, 1]].map(|[a, b]| {
                        let mut q = [i, j, k];
                        q[axes[0]] += a;
                        q[axes[1]] += b;
                        node(q[0], q[1], q[2])
                    });
                    let shears = corners.map(shear_at);
                    if shears.iter().any(|&(mu, _, _)| mu <= 0.0) {
                        continue;
                    }
                    let compliance: f64 = shears.iter().map(|(mu, _, _)| 1.0 / mu).sum();
                    let h = 4.0 / compliance;
                    let mean = shears.iter().map(|(mu, _, s)| s / mu).sum::<f64>() / compliance;
                    for (&q, &(mu, stiffer, s)) in corners.iter().zip(&shears) {
                        let modulus = h * h / (4.0 * mu * mu) * stiffer;
                        let its_loss =
                            1.0 / (mu * compliance) + (mean - s) / (mu * mu * compliance) * stiffer;
                        by_s[q] += dt * (sum[c] * modulus + h * loss[c - 3] * its_loss);
                    }
                }
            }
        }
    }
    [by_p, by_s]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Grid;
    use crate::simd::Kernels;

    #[test]
    fn the_l2_misfit_and_its_residuals() {
        let synthetic = vec![vec![1.0, 2.0], vec![0.5, 0.0]];
        let observed = vec![vec![1.0, 1.0], vec![0.0, 0.0]];
        let (m, r) = l2_misfit(&synthetic, &observed, &[1.0, 1.0]).unwrap();
        assert!((m - 0.5 * (1.0 + 0.25)).abs() < 1e-12);
        assert_eq!(r, vec![vec![0.0, 1.0], vec![0.5, 0.0]]);
        let (m, r) = l2_misfit(&synthetic, &observed, &[2.0, 0.0]).unwrap();
        assert!((m - 1.0).abs() < 1e-12);
        assert_eq!(r, vec![vec![0.0, 2.0], vec![0.0, 0.0]]);
        assert!(l2_misfit(&synthetic, &observed[..1], &[1.0]).is_err());
        assert!(l2_misfit(&synthetic, &observed, &[1.0]).is_err());
        assert!(l2_misfit(&synthetic, &[vec![1.0], vec![0.0, 0.0]], &[1.0, 1.0]).is_err());
    }

    #[test]
    fn segments_need_least_memory_as_a_search_of_every_length_finds() {
        let memory = |n: usize, c: u64, b: u64, k: usize| {
            (n.div_ceil(k) - 1) as u128 * c as u128 + k as u128 * b as u128
        };
        // Every length tried: the shortest of the least.
        let every = |n: usize, c: u64, b: u64| (1..=n).min_by_key(|&k| memory(n, c, b, k)).unwrap();
        for (c, b) in [
            (1000, 1),
            (100, 7),
            (9, 9),
            (1, 1000),
            (0, 5),
            (5, 0),
            (0, 0),
        ] {
            for n in (1..700).chain([997, 4096, 10_007]) {
                assert_eq!(
                    reconstruction_segment(n, c, b, None),
                    every(n, c, b),
                    "{n} steps, checkpoints of {c}, records of {b}"
                );
            }
        }
        // Billions of steps, as a long duration gives: as few lengths tried, and none shorter
        // or near it needs less.
        let n = u32::MAX as usize;
        let (c, b) = (36 << 20, 3 << 10);
        let k = reconstruction_segment(n, c, b, None);
        let least = memory(n, c, b, k);
        for other in (k.saturating_sub(5000).max(1)..k + 5000).chain([1, n]) {
            assert!(least <= memory(n, c, b, other), "{k} against {other}");
        }
        assert_eq!(reconstruction_segment(n, c, b, Some(10)), 10);
        assert_eq!(
            checkpoint_interval(n, None, 0),
            (3.0 * n as f64).sqrt().ceil() as usize
        );
        // In a medium that attenuates a checkpoint is 9 + 6 arrays a mechanism, a slot of a
        // segment three: the default interval needs no more than 5% over the least (the
        // least is at an interval that just saves a checkpoint, which the default isn't).
        for mechanisms in [1, 3, 5] {
            let arrays = |k: usize| (9 + 6 * mechanisms) * 1000usize.div_ceil(k) + 3 * (k + 1);
            let k = checkpoint_interval(1000, None, mechanisms);
            let least = (1..=1000).map(arrays).min().unwrap();
            assert!(arrays(k) as f64 <= 1.05 * least as f64, "{mechanisms}: {k}");
        }
        assert_eq!(checkpoint_interval(1000, Some(7), 3), 7);
        assert_eq!(checkpoint_interval(10, Some(70), 3), 10);
    }

    #[test]
    fn balancing_weights_divide_by_the_observed_energy() {
        use Component::{P, Vx, Vy, Vz};
        let w = balancing_weights(&[vec![3.0, 4.0], vec![0.0; 2]], &[Vx, Vz]);
        assert_eq!(w, vec![1.0 / 25.0, 0.0]);
        // A nearly silent velocity component is weighed as if it had 10⁻⁴ of the loudest's
        // energy; pressure, in other units, isn't compared with velocity.
        let w = balancing_weights(&[vec![100.0], vec![0.1], vec![0.5]], &[Vx, Vy, P]);
        assert_eq!(w, vec![1e-4, 1.0, 4.0]);
        let _ = Vz;
    }

    /// The replay is exact, so how often the run keeps checkpoints doesn't change the
    /// gradient by a bit: every step, intervals that don't divide the run, the default, and
    /// one longer than the run.
    #[test]
    fn checkpoint_intervals_give_identical_gradients() {
        let (steps, reference) = small_gradient(Strategy::Checkpoints { every: Some(1) });
        assert!(steps > 20 && steps % 9 != 0, "{steps} steps");
        assert!(reference.misfit > 0.0);
        assert!(reference.gradient.mu.iter().any(|&g| g != 0.0));
        for every in [Some(9), None, Some(steps), Some(1 << 40)] {
            let (_, r) = small_gradient(Strategy::Checkpoints { every });
            assert!(r.checkpoint_every <= steps, "{every:?}");
            assert_eq!(r.misfit, reference.misfit, "{every:?}");
            assert_eq!(r.gradient.rho, reference.gradient.rho, "{every:?}");
            assert_eq!(r.gradient.lambda, reference.gradient.lambda, "{every:?}");
            assert_eq!(r.gradient.mu, reference.gradient.mu, "{every:?}");
        }
    }

    /// In a medium that attenuates too, where a checkpoint holds the mechanisms' memory and,
    /// under a free surface, each replayed step notes ∂z vz there: under a free surface and
    /// under layers, and with the AVX2 loops as with the plain ones.
    #[test]
    fn checkpoint_intervals_give_identical_gradients_in_a_medium_that_attenuates() {
        let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        let same = |a: &Run, b: &Run, what: &str| {
            assert_eq!(a.misfit.to_bits(), b.misfit.to_bits(), "{what}");
            assert!(bits(&a.gradient.rho) == bits(&b.gradient.rho), "{what}");
            assert!(
                bits(&a.gradient.lambda) == bits(&b.gradient.lambda),
                "{what}"
            );
            assert!(bits(&a.gradient.mu) == bits(&b.gradient.mu), "{what}");
            assert!(a.illumination == b.illumination, "{what}");
        };
        for surface in [true, false] {
            let every = |every, kernels| {
                let strategy = Strategy::Checkpoints { every };
                gradient_of(&small_lossy_config(surface), strategy, kernels)
            };
            let ((steps, reference), _) = every(Some(1), Kernels::chosen());
            assert!(steps > 20 && steps % 9 != 0, "{steps} steps");
            assert!(reference.misfit > 0.0);
            assert!(reference.gradient.mu.iter().any(|&g| g != 0.0));
            for interval in [Some(9), None, Some(steps), Some(1 << 40)] {
                let ((_, r), _) = every(interval, Kernels::chosen());
                assert!(r.checkpoint_every <= steps, "{interval:?}");
                same(&r, &reference, &format!("{surface}, {interval:?}"));
            }
            let ((_, plain), _) = every(None, Kernels::Plain);
            if Kernels::Avx2.available() {
                let ((_, avx2), _) = every(None, Kernels::Avx2);
                same(&avx2, &plain, &format!("{surface}, AVX2"));
            }
        }
    }

    /// A gradient in a medium that attenuates isn't rebuilt backwards, from the band or
    /// inside a surface: a step there can't be taken back, and the refusal says what to do.
    #[test]
    fn a_gradient_in_a_medium_that_attenuates_is_not_rebuilt() {
        for strategy in [
            Strategy::Reconstruct { segment: None },
            Strategy::Surface {
                segment: None,
                inset: None,
            },
        ] {
            let cfg = small_lossy_config(true);
            let mut sim = Simulation::new(&cfg, std::path::Path::new(".")).unwrap();
            let refused = gradient_with(&mut sim, |r| Ok((0.0, r.traces.clone())), strategy);
            let said = format!("{:#}", refused.err().unwrap());
            assert!(said.contains("can't be taken back"), "{said}");
            assert!(said.contains("leave out --reconstruct"), "{said}");
            assert_eq!(sim.solver.step, 0);
        }
    }

    /// Rebuilt backwards from the band, the forward wavefield gives the replay's gradient at
    /// every node outside the layers to round-off, however long the segments: with one step
    /// each, most of them replayed; seven; the default; and the whole run, none replayed.
    #[test]
    fn rebuilt_gradients_match_the_replay() {
        let (steps, reference) = small_gradient(Strategy::Checkpoints { every: None });
        let sim = Simulation::new(&small_config(), std::path::Path::new(".")).unwrap();
        let [x, y, z] = sim.solver.interior();
        let g = sim.solver.grid();
        let nodes: Vec<usize> = z
            .flat_map(|k| {
                let x = x.clone();
                y.clone()
                    .flat_map(move |j| x.clone().map(move |i| g.interior_idx(i, j, k)))
            })
            .collect();
        for segment in [Some(1), Some(7), None, Some(steps)] {
            let (_, r) = small_gradient(Strategy::Reconstruct { segment });
            assert_eq!(r.misfit, reference.misfit, "{segment:?}");
            assert!(matches!(
                r.strategy,
                Strategy::Reconstruct { segment: Some(_) }
            ));
            for (name, a, b) in [
                ("rho", &r.gradient.rho, &reference.gradient.rho),
                ("lambda", &r.gradient.lambda, &reference.gradient.lambda),
                ("mu", &r.gradient.mu, &reference.gradient.mu),
            ] {
                let scale = nodes.iter().fold(0.0f64, |m, &n| m.max(b[n].abs()));
                let worst = nodes
                    .iter()
                    .fold(0.0f64, |m, &n| m.max((a[n] - b[n]).abs() / scale));
                println!("rebuilt, segment {segment:?}, {name}: off by {worst:.1e} of the largest");
                assert!(scale > 0.0 && worst < 1e-4, "{segment:?}, {name}: {worst}");
            }
        }
    }

    /// A two-layer model with a sphere, a force and an explosion inside the surface, for the
    /// rebuild inside a surface (`order` and `boundary` lines as given).
    fn surface_config(order: usize, boundary: &str, scheme: &str) -> crate::config::Config {
        crate::config::Config::from_toml(&format!(
            r#"
            [grid]
            points = [44, 40, 40]
            spacing = 10.0
            [time]
            duration = 0.25
            [boundary]
            pml_width = 6
            {boundary}
            [scheme]
            order = {order}
            {scheme}
            [[model.layer]]
            top = 0.0
            vp = 2000.0
            vs = 1000.0
            rho = 2000.0
            [[model.layer]]
            top = 230.0
            vp = 2600.0
            vs = 1400.0
            rho = 2200.0
            [[model.sphere]]
            center = [220.0, 200.0, 190.0]
            radius = 30.0
            vp = 2300.0
            vs = 1200.0
            rho = 2100.0
            [[source]]
            position = [170.0, 180.0, 150.0]
            force = [3e8, 0.0, 1e9]
            wavelet = {{ kind = "ricker", frequency = 18.0 }}
            [[source]]
            position = [260.0, 220.0, 240.0]
            explosion = 2e12
            wavelet = {{ kind = "ricker", frequency = 18.0, delay = 0.06 }}
            [receivers]
            components = ["vx", "vz", "p"]
            [[receivers.line]]
            from = [140.0, 200.0, 40.0]
            to = [300.0, 200.0, 40.0]
            count = 5
            [output]
            record_every = 2
            "#
        ))
        .unwrap()
    }

    /// Rebuilt inside a surface, the gradient approaches the replay's at the nodes whose
    /// gradient reads only values inside it: exactly (to round-off) at second order, where
    /// the one-node surface is the stencil's whole reach, and to about 10⁻³ of its largest
    /// value at orders 4 and 8, where it stands in for 2L nodes.
    ///
    /// Measured, the largest difference relative to each parameter's largest value (default
    /// segments; the whole run): order 2 with Taylor coefficients 4.5e-8–1.4e-7 with a free
    /// surface or layers all round; order 8, free surface, 1.1–4.0e-3; all round 4.5e-4–1.5e-3;
    /// order 4 3.4e-4–1.6e-3. The tolerances are about four times the largest.
    #[test]
    fn surface_gradients_approach_the_replay() {
        let optimised = "optimised_for = 4.0";
        let taylor = "coefficients = \"taylor\"";
        let all_round = "free_surface = false";
        for (label, order, boundary, scheme, tolerance) in [
            ("free surface, order 8", 8, "", optimised, 1.6e-2),
            ("layers all round, order 8", 8, all_round, optimised, 1.6e-2),
            ("free surface, order 4", 4, "", optimised, 1.6e-2),
            ("free surface, order 2, Taylor", 2, "", taylor, 1e-6),
            (
                "layers all round, order 2, Taylor",
                2,
                all_round,
                taylor,
                1e-6,
            ),
        ] {
            let cfg = surface_config(order, boundary, scheme);
            let run = |strategy| {
                let mut sim = Simulation::new(&cfg, std::path::Path::new(".")).unwrap();
                let zeros: Vec<Vec<f32>> = sim
                    .receivers
                    .traces
                    .iter()
                    .map(|t| vec![0.0; t.len()])
                    .collect();
                let weights = [1.0, 1.0, 1e-18];
                let r = gradient_with(
                    &mut sim,
                    |r| l2_misfit(&r.traces, &zeros, &weights),
                    strategy,
                )
                .unwrap();
                (sim, r)
            };
            let (sim, reference) = run(Strategy::Checkpoints { every: None });
            let surface = Surface::new(&sim.solver, None).unwrap();
            let [x, y, z] = surface.bounds.region(sim.solver.stencil().half_length());
            let g = sim.solver.grid();
            let nodes: Vec<usize> = z
                .flat_map(|k| {
                    let x = x.clone();
                    y.clone()
                        .flat_map(move |j| x.clone().map(move |i| g.interior_idx(i, j, k)))
                })
                .collect();
            for segment in [None, Some(usize::MAX)] {
                let (_, r) = run(Strategy::Surface {
                    segment,
                    inset: None,
                });
                for (name, a, b) in [
                    ("rho", &r.gradient.rho, &reference.gradient.rho),
                    ("lambda", &r.gradient.lambda, &reference.gradient.lambda),
                    ("mu", &r.gradient.mu, &reference.gradient.mu),
                ] {
                    let scale = nodes.iter().fold(0.0f64, |m, &n| m.max(b[n].abs()));
                    let worst = nodes
                        .iter()
                        .fold(0.0f64, |m, &n| m.max((a[n] - b[n]).abs() / scale));
                    let rms = (nodes.iter().map(|&n| (a[n] - b[n]).powi(2)).sum::<f64>()
                        / nodes.iter().map(|&n| b[n].powi(2)).sum::<f64>())
                    .sqrt();
                    println!(
                        "{label}, segments {:?}, {name}: off by {worst:.1e} of the largest, \
                         {rms:.1e} rms",
                        r.checkpoint_every
                    );
                    assert!(scale > 0.0 && worst < tolerance, "{label}, {name}: {worst}");
                }
            }
        }
    }

    fn small_config() -> crate::config::Config {
        crate::config::Config::from_toml(
            r#"
            [grid]
            points = [20, 18, 16]
            spacing = 10.0
            [time]
            duration = 0.03
            [boundary]
            pml_width = 4
            [[model.layer]]
            top = 0.0
            vp = 2000.0
            vs = 1000.0
            rho = 2000.0
            [[model.layer]]
            top = 70.0
            vp = 2500.0
            vs = 1400.0
            rho = 2200.0
            [[source]]
            position = [100.0, 90.0, 50.0]
            force = [0.0, 0.0, 1e9]
            wavelet = { kind = "ricker", frequency = 40.0 }
            [receivers]
            components = ["vx", "vz", "p"]
            [[receivers.point]]
            position = [70.0, 90.0, 0.0]
            [[receivers.point]]
            position = [120.0, 80.0, 100.0]
            [output]
            record_every = 3
            "#,
        )
        .unwrap()
    }

    /// A gradient of a small run with two layers, a force and three components, against
    /// silent observed traces.
    fn small_gradient(strategy: Strategy) -> (usize, Run) {
        small_gradient_with(strategy, Kernels::chosen()).0
    }

    /// [`small_config`] with Qp and Qs of their own in each layer, under a free surface or
    /// under layers.
    fn small_lossy_config(surface: bool) -> crate::config::Config {
        let mut cfg = small_config();
        cfg.boundary.free_surface = surface;
        for (layer, [qp, qs]) in cfg
            .model
            .layers
            .iter_mut()
            .zip([[60.0, 25.0], [110.0, 70.0]])
        {
            (layer.qp, layer.qs) = (Some(qp), Some(qs));
        }
        cfg
    }

    /// [`small_gradient`] with the update loops `kernels` names, and the traces it recorded.
    fn small_gradient_with(strategy: Strategy, kernels: Kernels) -> ((usize, Run), Vec<Vec<f32>>) {
        gradient_of(&small_config(), strategy, kernels)
    }

    /// [`small_gradient_with`] for the run `cfg` describes.
    fn gradient_of(
        cfg: &crate::config::Config,
        strategy: Strategy,
        kernels: Kernels,
    ) -> ((usize, Run), Vec<Vec<f32>>) {
        let mut sim = Simulation::new(cfg, std::path::Path::new(".")).unwrap();
        assert_eq!(sim.solver.set_kernels(kernels), kernels);
        let steps = sim.steps;
        let zeros: Vec<Vec<f32>> = sim
            .receivers
            .traces
            .iter()
            .map(|t| vec![0.0; t.len()])
            .collect();
        let weights = [1.0, 1.0, 1e-18];
        let r = gradient_with(
            &mut sim,
            |r| l2_misfit(&r.traces, &zeros, &weights),
            strategy,
        )
        .unwrap();
        ((steps, r), sim.receivers.traces)
    }

    /// [`correlate_at`] adds a position's terms as [`correlate`] adds them, bit for bit, on
    /// and below a free surface and without one, over two steps.
    #[test]
    fn a_position_correlates_as_the_grid_does() {
        for surface in [true, false] {
            let mut cfg = small_config();
            cfg.boundary.free_surface = surface;
            let sim = Simulation::new(&cfg, std::path::Path::new(".")).unwrap();
            let s = &sim.solver;
            let g = s.grid();
            let len = g.padded_len();
            let mut x = 0x2545_F491u32;
            let mut array = || -> Vec<f32> {
                (0..len)
                    .map(|_| {
                        x ^= x << 13;
                        x ^= x >> 17;
                        x ^= x << 5;
                        x as f32 / u32::MAX as f32 - 0.5
                    })
                    .collect()
            };
            let mut sums: Sums = vec![[0.0; 8]; len];
            let mut at: Sums = vec![[0.0; 8]; len];
            let mut unused = vec![0.0; g.interior_len()];
            for _ in 0..2 {
                let mut adjoint = s.at_rest();
                (adjoint.fields.vx, adjoint.fields.vy, adjoint.fields.vz) =
                    (array(), array(), array());
                let strains: [[Vec<f32>; 6]; 2] =
                    std::array::from_fn(|_| std::array::from_fn(|_| array()));
                let [before, after]: [[Vec<f32>; 3]; 2] =
                    std::array::from_fn(|_| std::array::from_fn(|_| array()));
                let (b, a) = (
                    before.each_ref().map(Vec::as_slice),
                    after.each_ref().map(Vec::as_slice),
                );
                let [adjoint_strain, strain] = &strains;
                correlate(
                    s,
                    &adjoint,
                    &mut sums,
                    &mut unused,
                    [adjoint_strain, strain],
                    b,
                    a,
                );
                let back = adjoint.fields.velocities();
                let [nx, ny, nz] = g.n;
                for k in 0..nz {
                    for j in 0..ny {
                        for i in 0..nx {
                            let p = g.idx(i, j, k);
                            let held: [f32; 9] = std::array::from_fn(|c| {
                                if c < 3 {
                                    back[c][p]
                                } else {
                                    adjoint_strain[c - 3][p]
                                }
                            });
                            correlate_at(
                                s,
                                k,
                                &mut at[p],
                                &held,
                                std::array::from_fn(|c| strain[c][p]),
                                std::array::from_fn(|c| a[c][p] - b[c][p]),
                            );
                        }
                    }
                }
            }
            assert!(sums.iter().any(|sum| sum.iter().all(|&v| v != 0.0)));
            assert!(sums == at, "free surface {surface}");
        }
    }

    /// The AVX2 loops give the plain loops' traces and gradients bit for bit (crate::simd),
    /// replayed from checkpoints or rebuilt backwards. Without AVX2 the plain loops run alone.
    #[test]
    fn the_avx2_loops_give_the_plain_gradient_bit_for_bit() {
        for strategy in [
            Strategy::Checkpoints { every: None },
            Strategy::Reconstruct { segment: None },
        ] {
            let ((_, plain), plain_traces) = small_gradient_with(strategy, Kernels::Plain);
            assert!(plain.gradient.mu.iter().any(|&g| g != 0.0));
            if !Kernels::Avx2.available() {
                continue;
            }
            let ((_, avx2), avx2_traces) = small_gradient_with(strategy, Kernels::Avx2);
            let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
            for (p, a) in plain_traces.iter().zip(&avx2_traces) {
                assert_eq!(bits(p), bits(a), "{strategy:?}: traces");
            }
            assert_eq!(
                plain.misfit.to_bits(),
                avx2.misfit.to_bits(),
                "{strategy:?}"
            );
            for (name, p, a) in [
                ("rho", &plain.gradient.rho, &avx2.gradient.rho),
                ("lambda", &plain.gradient.lambda, &avx2.gradient.lambda),
                ("mu", &plain.gradient.mu, &avx2.gradient.mu),
            ] {
                let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
                assert!(bits(p) == bits(a), "{strategy:?}: {name}");
            }
            assert!(plain.illumination == avx2.illumination, "{strategy:?}");
        }
    }

    #[test]
    fn refuses_a_misfit_that_is_not_finite() {
        use crate::config::Config;
        let cfg = Config::from_toml(
            r#"
            [grid]
            points = [16, 16, 16]
            spacing = 10.0
            [time]
            duration = 0.01
            [boundary]
            pml_width = 4
            [[model.layer]]
            top = 0.0
            vp = 2000.0
            vs = 1000.0
            rho = 2000.0
            [[source]]
            position = [80.0, 80.0, 50.0]
            explosion = 1e12
            wavelet = { kind = "ricker", frequency = 40.0 }
            [[receivers.point]]
            position = [70.0, 80.0, 0.0]
            "#,
        )
        .unwrap();
        let mut sim = Simulation::new(&cfg, std::path::Path::new(".")).unwrap();
        let e = gradient(
            &mut sim,
            |r| {
                let mut nan = r.traces.clone();
                nan[0][0] = f32::NAN;
                l2_misfit(&r.traces, &nan, &[1.0; 3])
            },
            None,
        )
        .err()
        .unwrap();
        assert!(e.to_string().contains("isn't finite"), "{e}");
    }

    /// The velocity parametrisation is the chain rule: a linear functional of (ρ, λ, μ)
    /// differentiated through λ = ρ(vp² - 2vs²), μ = ρ vs².
    #[test]
    fn converts_to_the_velocity_parametrisation() {
        let g = Grid::new([1, 1, 1], [1.0; 3]);
        let model = Model::homogeneous(g, 3000.0, 1500.0, 2200.0);
        let grad = Gradient {
            rho: vec![0.7],
            lambda: vec![-2e-10],
            mu: vec![5e-10],
            loss: None,
        };
        let f = |vp: f64, vs: f64, rho: f64| {
            0.7 * rho - 2e-10 * rho * (vp * vp - 2.0 * vs * vs) + 5e-10 * rho * vs * vs
        };
        let [gvp, gvs, grho] = grad.velocities(&model);
        let (vp, vs, rho) = (3000.0, 1500.0, 2200.0);
        let d = |a: f64, b: f64, step: f64| (a - b) / (2.0 * step);
        let close = |a: f64, b: f64| (a - b).abs() < 1e-6 * b.abs();
        assert!(close(
            gvp[0],
            d(f(vp + 1.0, vs, rho), f(vp - 1.0, vs, rho), 1.0)
        ));
        assert!(close(
            gvs[0],
            d(f(vp, vs + 1.0, rho), f(vp, vs - 1.0, rho), 1.0)
        ));
        assert!(close(
            grho[0],
            d(f(vp, vs, rho + 1.0), f(vp, vs, rho - 1.0), 1.0)
        ));
    }
}
