//! The Hessian's products: the change of the gradient for a change of the model, H δm, as the
//! discrete run computes the gradient (the tangent-linear model of
//! [`crate::gradient::gradient`], forward over reverse; in the continuous setting, Fichtner &
//! Trampert 2011's second-order adjoints).
//!
//! The gradient is g = T S(u, ũ): sums S over the run, bilinear in the forward wavefield u and
//! the adjoint wavefield ũ, taken to the nodes by T, whose factors depend on the model only
//! through the free surface's plane-stress moduli and the shear moduli's harmonic means. So
//!
//! H δm = T S(δu, ũ) + T S(u, δũ) + δT S(u, ũ),
//!
//! with δu the Born run ([`crate::born`]) and δũ the adjoint run's own change: the solver's
//! step on δṽ, δσ̃, driven by
//!
//! - the change of the residuals, the misfit's second derivative in the samples applied to
//!   the Born traces (for L2, `Misfit::gauss_newton_source`), entering as residuals do; and
//! - the adjoint run scattered by the change of the material, as the Born run scatters the
//!   forward one: (δB/B)(ṽ⁽ⁿ⁺½⁾ - ṽ⁽ⁿ⁺³ᐟ²⁾) on the velocities and δM (ε̃⁽ⁿ⁾ - ε̃⁽ⁿ⁺¹⁾) on the
//!   stresses, ε̃ the adjoint strain, and δM ε̃ᴺ in the stresses it starts from. A residual
//!   enters through the material too (B for a velocity, M for pressure); these differences
//!   include what the residuals added, so they take that in.
//!
//! Only the first drives δũ at zero residual, where ũ = 0: what is left is the Gauss–Newton
//! product, JᵀWJ δm. The rest, the second-order part, grows with the residual.
//!
//! The forward and Born runs are replayed together from checkpoints, so the product is exact
//! up to single-precision round-off outside the absorbing layers, where the gradient is, and
//! the gradient that comes with it is [`crate::gradient::gradient`]'s, bit for bit.
//!
//! # In a medium that attenuates
//!
//! With Qp and Qs held the gradient is g = T [S, L](u, ũ): besides S, sums L for 1/Q of each
//! modulus where it acts, s, which the model's change moves with the unrelaxed moduli
//! (`gradient::relaxed_to_nodes`). Each adjoint run keeps what its relaxations make of its
//! strain rates, R ẽ, and that's derivative ∂R/∂s ẽ, summed over its steps ([`Relaxed`]);
//! the sums are those against the forward run's plain strain rates. The product has the same
//! three terms, with
//!
//! - the Born run of [`crate::born`], whose sources hold δs;
//! - δũ driven as above, the stresses' scattering now δM (R ẽ) + M δs (∂R/∂s ẽ) of each
//!   adjoint step, and what the changed run keeps gaining δs ∂R/∂s ẽ and δs ∂²R/∂s² ẽ
//!   besides its own (`MaterialChange::add_loss_change`): the adjoint run's relaxations
//!   themselves change with s;
//! - δT from the second derivatives of the unrelaxed bulk modulus and of its 1/Q in the
//!   model's moduli, and of the shear positions' means (`add_relaxed_factors_change`).
//!
//! A step back is taken in two halves round the correlations, as the gradient's is
//! ([`replay::product_step`]). The adjoint run keeps each step's R ẽ alone, for its change
//! to scatter, and the sum over the steps beside it, so the gradient that comes with the
//! product is [`crate::gradient::gradient`]'s to round-off, not bit for bit.
//!
//! # The matrix between a few nodes
//!
//! With the run written as A(m) u = s, its adjoint as Aᵀ ũ = Rᵀ r and δuᵦ = -A⁻¹ (∂ᵦA) u the
//! Born run of a unit change of the parameter b, the Hessian's entries are
//!
//! Hₐᵦ = (R δuₐ)ᵀ W (R δuᵦ) - ũᵀ (∂ₐA) δuᵦ - ũᵀ (∂ᵦA) δuₐ - ũᵀ (∂ₐ∂ᵦA) u:
//!
//! the Born traces' inner product (Gauss–Newton's JᵀWJ); B, with Bₐᵦ the gradient's
//! correlation at a taken with the Born wavefield of b in the forward one's place, which is
//! T S(δu, ũ) above; its transpose, which is the share of T S(u, δũ) that the adjoint run
//! scattered by the change drives (ũᵀ (∂ᵦA) A⁻¹ (∂ₐA) u read from its other end); and δT S.
//! So the entries between a set of nodes need no adjoint run of their own per column
//! ([`hessian_block`]): one forward and one adjoint run, their values kept at the positions
//! around the nodes for every step, then per column one Born run driven from the kept
//! forward values and correlated there with the kept adjoint ones. The second-order part,
//! B + Bᵀ + δT S, then comes at its own size instead of as the difference of the product
//! and JᵀWJ, which loses as many digits as it is smaller.
//!
//! In a medium that attenuates the last term, -ũᵀ (∂ₐ∂ᵦA) u, is more than δT [S, L]: the
//! sums were taken through the adjoint run's relaxations, which change with s. A product
//! has that in what its changed adjoint run keeps; here it is δs L in a modulus's sum, the
//! sums for 1/Q being those through ∂R/∂s, and in the sum for 1/Q δs times the forward
//! strain rates summed against ∂²R/∂s² ẽ, which the gradient run sums at the positions
//! (`gradient::Lossy`), where alone a node's change moves s. The forward values kept there
//! are each step's R e and ∂R/∂s e, which a column's Born run scatters, and the adjoint
//! ones the sums of R ẽ and ∂R/∂s ẽ, which it is correlated with.

use anyhow::{Result, bail, ensure};

use rayon::prelude::*;

use crate::adjoint::{Adjoint, Keeping};
use crate::born::{
    Change, MaterialChange, Scattering, add_relaxed_stress_at, add_stress_at, add_velocity_at,
    unwarped,
};
use crate::gradient::{
    Gradient, Losses, PressureResiduals, Sums, checkpoint_interval, correlate, correlate_at,
    correlate_relaxed, correlate_relaxed_at, losses_to_nodes, relaxed_to_nodes, to_nodes,
    velocities,
};
use crate::grid::Grid;
use crate::medium::{Attenuating, Medium};
use crate::model::Model;
use crate::receiver::Receivers;
use crate::replay;
use crate::simulation::Simulation;
use crate::solver::{Relaxed, Solver, State};

/// What a Hessian product found.
pub struct Product {
    /// The gradient, as [`crate::gradient::gradient`] gives it with the same checkpoints.
    pub gradient: Gradient,
    /// H δm: the change of the gradient, in ρ, λ and μ, for the change of the model; in a
    /// medium that attenuates with its rows for 1/Qp and 1/Qs ([`Gradient::loss`]).
    pub product: Gradient,
    /// The product's two wavefield terms, in ρ, λ and μ: T S(δu, ũ), the Born run against
    /// the adjoint run, and T S(u, δũ), the forward run against the adjoint run's change
    /// (Fichtner & Trampert 2011's first two Hessian kernels; the second holds the
    /// Gauss–Newton product, the part of δũ the Born traces drive). The product is their sum
    /// and δT S(u, ũ).
    pub terms: [Gradient; 2],
    /// The misfit the adjoint source came from, as the closure returned it.
    pub misfit: f64,
    /// The most memory held at once, counted from its arrays: the forward, Born and two
    /// adjoint runs, both checkpoints, a replayed segment of both, the sums and the strains.
    pub memory_bytes: usize,
}

impl Product {
    /// Bytes its gradients hold: the gradient, the product and its two terms (for the GPU's
    /// count, which a browser hasn't got).
    #[cfg(unix)]
    pub(crate) fn arrays_bytes(&self) -> usize {
        let terms: usize = self.terms.iter().map(Gradient::memory_bytes).sum();
        self.gradient.memory_bytes() + self.product.memory_bytes() + terms
    }

    /// The product in vp, vs and ρ, for the change of them `speeds` (in that order) that the
    /// change in ρ, λ and μ was made from ([`Change::from_velocities`]) at the nodes of
    /// `model`: the product taken through [`Gradient::velocities`], plus that conversion's own
    /// change applied to the gradient, since its factors depend on the model.
    pub fn velocities(&self, model: &Model, speeds: [&[f64]; 3]) -> [Vec<f64>; 3] {
        let [mut vp, mut vs, mut rho] = self.product.velocities(model);
        let [dvp, dvs, drho] = speeds;
        let g = &self.gradient;
        for i in 0..vp.len() {
            let (a, b, r) = (model.vp[i] as f64, model.vs[i] as f64, model.rho[i] as f64);
            let (gl, gm) = (g.lambda[i], g.mu[i]);
            vp[i] += 2.0 * (drho[i] * a + r * dvp[i]) * gl;
            vs[i] += 2.0 * (drho[i] * b + r * dvs[i]) * (gm - 2.0 * gl);
            rho[i] += (2.0 * a * dvp[i] - 4.0 * b * dvs[i]) * gl + 2.0 * b * dvs[i] * gm;
        }
        [vp, vs, rho]
    }

    /// The product's rows for 1/Qp and 1/Qs in a medium that attenuates: the change of
    /// [`Gradient::loss`] for the change of the model, which the conversion to speeds
    /// leaves as it is, the speeds being held in either.
    pub fn losses(&self) -> Option<&[Vec<f64>; 2]> {
        self.product.loss.as_ref()
    }
}

/// Runs `sim` (fresh, at step 0) forward with a Born run beside it for the model change
/// `change`, keeping a checkpoint of both every `checkpoint_every` steps (by default
/// [`checkpoint_interval`]'s); hands the receivers to `adjoint_source`, which returns the
/// misfit and its derivative with respect to every sample, as for
/// [`crate::gradient::gradient`], and the Born traces to `curvature`, which returns the
/// misfit's second derivative in the samples applied to them; then runs the adjoint and its
/// change backwards, replaying both forward runs a segment at a time, and correlates the
/// four. Both closures see traces as `run` leaves them, un-warped when the run removes time
/// dispersion.
///
/// As for the gradient, the time step and the absorbing layers stay as `sim` set them up.
/// Afterwards `sim` holds the recorded traces, its solver wherever the last replay left it.
pub fn hessian_product(
    sim: &mut Simulation,
    change: &Change,
    adjoint_source: impl FnOnce(&Receivers) -> Result<(f64, Vec<Vec<f32>>)>,
    curvature: impl FnOnce(&[Vec<f32>]) -> Result<Vec<Vec<f32>>>,
    checkpoint_every: Option<usize>,
) -> Result<Product> {
    hessian_product_watched(
        sim,
        change,
        adjoint_source,
        curvature,
        checkpoint_every,
        |_, _, _| {},
    )
}

/// One of the four wavefields of a Hessian product, as [`hessian_product_watched`] shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wavefield {
    /// The forward run, u: the sources' field in the model as it is (the incident field).
    Forward,
    /// The Born run, δu: what the forward run scatters off the model's change, once.
    Born,
    /// The adjoint run, ũ: the residuals sent back from the receivers.
    Adjoint,
    /// The adjoint run's change, δũ (the second-order adjoint field): driven from the
    /// receivers by the Born traces, which is all of it at zero residual, and from within
    /// the medium by the adjoint run scattered off the model's change.
    ChangedAdjoint,
}

/// [`hessian_product`], showing `watch` each wavefield after each step, without changing a
/// bit of the product: the forward and Born runs as they first run, forward step n = 0, 1,
/// …, and the adjoint run and its change as they run back, after the step that pairs with
/// forward step n = N − 1, …, 0 (their velocities the adjoint of the forward velocities at
/// (n + ½)·dt, as [`Adjoint::forward_step`] says). For pictures of the fields, such as the
/// report's.
pub fn hessian_product_watched(
    sim: &mut Simulation,
    change: &Change,
    adjoint_source: impl FnOnce(&Receivers) -> Result<(f64, Vec<Vec<f32>>)>,
    curvature: impl FnOnce(&[Vec<f32>]) -> Result<Vec<Vec<f32>>>,
    checkpoint_every: Option<usize>,
    watch: impl FnMut(Wavefield, usize, &Solver),
) -> Result<Product> {
    let steps = sim.steps;
    let every = checkpoint_interval(steps, checkpoint_every, sim.solver.mechanisms());
    let mut runs = Beside {
        scattering: Scattering::new(sim, change)?,
        watch,
    };
    let checkpoints = replay::run_forward(sim, &mut runs, every)?;
    let Beside {
        mut scattering,
        watch,
    } = runs;
    sim.finish();
    let (misfit, residuals) = adjoint_source(&sim.receivers)?;
    let changes = curvature(&scattering.traces(sim)?)?;
    let adjoints = Adjoints::new(sim, &scattering.material, misfit, residuals, changes)?;
    let held: usize = checkpoints.iter().flatten().map(State::memory_bytes).sum();
    let mut back = ProductSegments::new(sim, scattering, adjoints, watch, held, every);
    replay::run_back(sim, &mut back, &checkpoints, every)?;
    drop(checkpoints);
    let ProductSegments { c, peak, .. } = back;
    let losses = c.runs.as_ref().map(|_| (), |l| l.losses.each_ref());
    Ok(Product::new(
        &sim.solver,
        change,
        c.sums.each_ref(),
        losses,
        misfit,
        peak,
    ))
}

/// A Hessian product's forward and Born runs on the CPU on their way forward, shown to
/// `watch`.
struct Beside<W> {
    scattering: Scattering,
    watch: W,
}

impl<W: FnMut(Wavefield, usize, &Solver)> replay::Forward for Beside<W> {
    type Checkpoint = [State; 2];
    const WAVEFIELDS: &'static str = "forward or Born";

    fn checkpoint(&mut self, sim: &Simulation) -> Result<[State; 2]> {
        Ok([sim.solver.state(), self.scattering.solver.state()])
    }

    fn advance(&mut self, sim: &mut Simulation, n: usize) -> Result<()> {
        self.scattering.advance(sim, true);
        (self.watch)(Wavefield::Forward, n, &sim.solver);
        (self.watch)(Wavefield::Born, n, &self.scattering.solver);
        Ok(())
    }

    fn finite(&mut self, sim: &Simulation) -> Result<bool> {
        Ok(sim.solver.peak_velocity().is_finite()
            && self.scattering.solver.peak_velocity().is_finite())
    }
}

/// A Hessian product's way back on the CPU: a segment of both forward runs' velocities and
/// what correlates them.
struct ProductSegments<W> {
    c: ProductCorrelator<W>,
    /// Both runs' velocities before the segment's first step, then after each of its steps.
    segment: Vec<[[Vec<f32>; 3]; 2]>,
    /// In a medium that attenuates under a free surface, ∂z vz on the surface as each of
    /// the segment's steps fixed it in the forward and in the Born run, a plane of each
    /// beside each entry of `segment` (the first empty): the velocities alone don't give it.
    surface: Vec<[Vec<f32>; 2]>,
    /// Bytes held besides the segment.
    fixed: usize,
    /// The most bytes held at once.
    peak: usize,
}

impl<W> ProductSegments<W> {
    /// From the runs as the way forward left them, the adjoint runs at their start, and the
    /// `held` bytes of the checkpoints, every `every` steps.
    fn new(
        sim: &Simulation,
        scattering: Scattering,
        adjoints: Adjoints,
        watch: W,
        held: usize,
        every: usize,
    ) -> Self {
        let g = sim.solver.grid();
        let len = g.padded_len();
        let six = |len: usize| std::array::from_fn::<_, 6, _>(|_| vec![0.0f32; len]);
        // In a medium that attenuates the adjoint runs keep their strains themselves, so
        // a step's has no array here, and the sums for 1/Q and the surface's planes do.
        let plane = if sim.solver.free_surface() {
            g.n[0] * g.n[1]
        } else {
            0
        };
        let Adjoints {
            pressure,
            changed_pressure,
            runs,
        } = adjoints;
        let runs = runs.map(
            |runs| ElasticProduct {
                runs,
                adjoint_step: six(len),
            },
            |runs| LossyProduct {
                runs,
                losses: std::array::from_fn(|_| vec![[0.0; 5]; len]),
                surface: std::array::from_fn(|_| vec![0.0f32; plane]),
            },
        );
        let c = ProductCorrelator {
            scattering,
            pressure: [pressure, changed_pressure],
            runs,
            strain: six(len),
            born_strain: six(len),
            ahead: std::array::from_fn(|_| vec![0.0f32; len]),
            sums: std::array::from_fn(|_| vec![[0.0; 8]; len]),
            unused: vec![0.0f64; g.interior_len()],
            watch,
        };
        let arrays = (c.strain.iter().chain(&c.born_strain))
            .chain(&c.ahead)
            .map(Vec::len)
            .sum::<usize>();
        let fixed = sim.memory_bytes()
            + c.scattering.memory_bytes()
            + c.runs.memory_bytes()
            + c.pressure
                .iter()
                .map(PressureResiduals::memory_bytes)
                .sum::<usize>()
            + 3 * std::mem::size_of_val(c.sums[0].as_slice())
            + std::mem::size_of_val(c.unused.as_slice())
            + 4 * arrays
            + held;
        Self {
            c,
            segment: Vec::with_capacity(every + 1),
            surface: Vec::new(),
            fixed,
            peak: 0,
        }
    }

    /// Keeps both runs' velocities as the segment's next.
    fn keep(&mut self, sim: &Simulation) {
        let born = &self.c.scattering.solver;
        self.segment
            .push([velocities(&sim.solver), velocities(born)]);
    }
}

impl<W: FnMut(Wavefield, usize, &Solver)> replay::Back for ProductSegments<W> {
    type Checkpoint = [State; 2];
    const WAVEFIELDS: &'static str = "an adjoint wavefield";

    fn restore(&mut self, sim: &mut Simulation, [forward, born]: &[State; 2]) -> Result<()> {
        sim.solver.restore(forward);
        self.c.scattering.solver.restore(born);
        self.segment.clear();
        self.keep(sim);
        self.surface.clear();
        self.surface.push([Vec::new(), Vec::new()]);
        Ok(())
    }

    fn replay(&mut self, sim: &mut Simulation, slot: usize) -> Result<()> {
        debug_assert_eq!(slot, self.segment.len());
        let plane = self.c.runs.plane();
        if plane > 0 {
            let mut noted = [vec![0.0f32; plane], vec![0.0f32; plane]];
            let [forward, born] = &mut noted;
            self.c
                .scattering
                .advance_noting(sim, false, Some([forward, born]));
            self.surface.push(noted);
        } else {
            self.c.scattering.advance(sim, false);
        }
        self.keep(sim);
        let len = sim.solver.grid().padded_len();
        let held = 4 * (6 * len * self.segment.len() + 2 * plane * (self.segment.len() - 1));
        self.peak = self.peak.max(self.fixed + held);
        Ok(())
    }

    fn step_back(&mut self, sim: &Simulation, n: usize, before: usize) -> Result<()> {
        // Planes are noted only in a medium that attenuates under a free surface.
        if let Medium::Lossy(l) = &mut self.c.runs
            && !l.surface[0].is_empty()
        {
            for (plane, noted) in l.surface.iter_mut().zip(&self.surface[before + 1]) {
                plane.copy_from_slice(noted);
            }
        }
        let [before, after] = [before, before + 1].map(|i| {
            self.segment[i]
                .each_ref()
                .map(|v| v.each_ref().map(Vec::as_slice))
        });
        replay::product_step(&mut self.c, &sim.solver, n, before, after)
    }

    fn finite(&mut self) -> Result<bool> {
        let (adjoint, changed) = self.c.runs.runs();
        Ok(
            adjoint.solver.peak_velocity().is_finite()
                && changed.solver.peak_velocity().is_finite(),
        )
    }
}

/// The adjoint runs of a Hessian product on the CPU and what they are correlated into.
struct ProductCorrelator<W> {
    /// The Born run, and the material's change it scatters off.
    scattering: Scattering,
    /// The pressure residuals and their change, which a medium that attenuates takes
    /// through the adjoint runs themselves.
    pressure: [PressureResiduals; 2],
    /// The adjoint runs, and what their medium has besides.
    runs: Medium<ElasticProduct, LossyProduct>,
    /// The forward and Born strain rates.
    strain: [Vec<f32>; 6],
    born_strain: [Vec<f32>; 6],
    /// The adjoint velocities before the step under way.
    ahead: [Vec<f32>; 3],
    /// S(u, ũ), S(δu, ũ) and S(u, δũ).
    sums: [Sums; 3],
    /// The illumination, which a product doesn't use.
    unused: Vec<f64>,
    watch: W,
}

/// A Hessian product's way back in an elastic medium: the adjoint runs, and ε̃⁽ⁿ⁾ - ε̃⁽ⁿ⁺¹⁾.
struct ElasticProduct {
    runs: ElasticAdjoints,
    adjoint_step: [Vec<f32>; 6],
}

/// A Hessian product's way back in a medium that attenuates: the adjoint runs, which keep
/// their strains as their relaxations leave them; the sums for 1/Q beside S(u, ũ),
/// S(δu, ũ) and S(u, δũ); and under a free surface ∂z vz there as the forward step being
/// correlated fixed it, in the forward and in the Born run (the way back sets them before
/// each step), a value a node of the plane, else empty.
struct LossyProduct {
    runs: LossyAdjoints,
    losses: [Losses; 3],
    surface: [Vec<f32>; 2],
}

impl Medium<ElasticProduct, LossyProduct> {
    /// The adjoint run and its change, whichever the medium.
    fn runs(&self) -> (&Adjoint, &Adjoint) {
        match self {
            Medium::Elastic(e) => (&e.runs.adjoint, &e.runs.changed),
            Medium::Lossy(l) => (&l.runs.adjoint, &l.runs.changed),
        }
    }

    fn runs_mut(&mut self) -> (&mut Adjoint, &mut Adjoint) {
        match self {
            Medium::Elastic(e) => (&mut e.runs.adjoint, &mut e.runs.changed),
            Medium::Lossy(l) => (&mut l.runs.adjoint, &mut l.runs.changed),
        }
    }

    /// The nodes of the surface's plane whose ∂z vz the way back notes: those of the free
    /// surface in a medium that attenuates, none otherwise.
    fn plane(&self) -> usize {
        match self {
            Medium::Elastic(_) => 0,
            Medium::Lossy(l) => l.surface[0].len(),
        }
    }

    /// Bytes the runs and their medium's arrays hold.
    fn memory_bytes(&self) -> usize {
        match self {
            Medium::Elastic(e) => {
                let steps = e.adjoint_step.iter().map(Vec::len).sum::<usize>();
                e.runs.memory_bytes() + 4 * steps
            }
            Medium::Lossy(l) => {
                let planes = l.surface.iter().map(Vec::len).sum::<usize>();
                l.runs.memory_bytes()
                    + 3 * std::mem::size_of_val(l.losses[0].as_slice())
                    + 4 * planes
            }
        }
    }
}

/// What only a medium that attenuates steps back in halves.
const IN_HALVES: &str = "only a medium that attenuates steps back in halves";
/// What only an elastic medium steps back whole.
const WHOLE: &str = "only an elastic medium steps back a whole step at a time";

impl<W: FnMut(Wavefield, usize, &Solver)> replay::ProductCorrelate for ProductCorrelator<W> {
    type Forward = Solver;
    type Velocities<'a> = [[&'a [f32]; 3]; 2];

    fn strain_rates(
        &mut self,
        forward: &Solver,
        [after, born_after]: Self::Velocities<'_>,
    ) -> Result<()> {
        forward.strain_rate(after, &mut self.strain);
        forward.strain_rate(born_after, &mut self.born_strain);
        // ∂z vz as each run's free surface fixed it through its memory, where noted.
        if let Medium::Lossy(l) = &self.runs {
            let g = forward.grid();
            let nx = g.n[0];
            for (strain, noted) in [&mut self.strain, &mut self.born_strain]
                .into_iter()
                .zip(&l.surface)
            {
                for (j, noted) in noted.chunks(nx).enumerate() {
                    let row = g.idx(0, j, 0);
                    strain[2][row..row + nx].copy_from_slice(noted);
                }
            }
        }
        Ok(())
    }

    fn relaxes(&self) -> bool {
        self.runs.is_lossy()
    }

    fn adjoint_velocities(&mut self) -> Result<Option<usize>> {
        let (adjoint, _) = self.runs.runs_mut();
        for (a, v) in self
            .ahead
            .iter_mut()
            .zip(adjoint.solver.fields.velocities())
        {
            a.copy_from_slice(v);
        }
        let n = adjoint.pairing();
        adjoint.step_velocity_adding(|_| {});
        Ok(n)
    }

    fn changed_velocities(&mut self) -> Result<()> {
        let (adjoint, changed) = self.runs.runs_mut();
        let (material, ahead) = (&self.scattering.material, &self.ahead);
        let back = adjoint.solver.fields.velocities();
        changed.step_velocity_adding(|f| material.add_velocity(f, ahead, back));
        Ok(())
    }

    fn adjoint_stresses(&mut self) -> Result<()> {
        let Medium::Lossy(LossyProduct { runs, .. }) = &mut self.runs else {
            unreachable!("{IN_HALVES}");
        };
        let LossyAdjoints {
            adjoint, relaxed, ..
        } = runs;
        // The step's alone, for the changed run to scatter; then into the sum.
        adjoint.kept_mut().clear();
        adjoint.step_stress_adding(|_| {});
        relaxed.add(adjoint.kept());
        Ok(())
    }

    fn changed_stresses(&mut self) -> Result<()> {
        let Medium::Lossy(LossyProduct { runs, .. }) = &mut self.runs else {
            unreachable!("{IN_HALVES}");
        };
        let LossyAdjoints {
            adjoint, changed, ..
        } = runs;
        let material = &self.scattering.material;
        let step = adjoint.kept();
        changed.step_stress_scattering(|solver, kept| {
            material.add_relaxed_stress(solver, step, Some(kept), None)
        });
        material.add_loss_change(
            &adjoint.solver,
            adjoint.relaxation(),
            step,
            changed.kept_mut(),
        );
        Ok(())
    }

    fn adjoint_step(&mut self) -> Result<Option<usize>> {
        let (adjoint, _) = self.runs.runs_mut();
        for (a, v) in self
            .ahead
            .iter_mut()
            .zip(adjoint.solver.fields.velocities())
        {
            a.copy_from_slice(v);
        }
        adjoint.step();
        Ok(adjoint.forward_step())
    }

    fn adjoint_step_strain(&mut self, forward: &Solver, n: usize) -> Result<()> {
        let Medium::Elastic(e) = &mut self.runs else {
            unreachable!("{WHOLE}");
        };
        forward.strain_rate(
            e.runs.adjoint.solver.fields.velocities(),
            &mut e.adjoint_step,
        );
        self.pressure[0].add(&mut e.adjoint_step, n);
        Ok(())
    }

    fn changed_step(&mut self, forward: &Solver) -> Result<()> {
        let Medium::Elastic(e) = &mut self.runs else {
            unreachable!("{WHOLE}");
        };
        let ElasticAdjoints {
            adjoint, changed, ..
        } = &mut e.runs;
        let (material, ahead, step) = (&self.scattering.material, &self.ahead, &e.adjoint_step);
        let back = adjoint.solver.fields.velocities();
        changed.step_adding(
            |f| material.add_velocity(f, ahead, back),
            |f| material.add_stress(forward, f, step),
        );
        Ok(())
    }

    fn show(&mut self, n: usize) {
        let (adjoint, changed) = self.runs.runs();
        (self.watch)(Wavefield::Adjoint, n, &adjoint.solver);
        (self.watch)(Wavefield::ChangedAdjoint, n, &changed.solver);
    }

    fn correlate(
        &mut self,
        forward: &Solver,
        term: replay::Term,
        [before, born_before]: Self::Velocities<'_>,
        [after, born_after]: Self::Velocities<'_>,
    ) -> Result<()> {
        let [sums, born_sums, changed_sums] = &mut self.sums;
        let e = match &mut self.runs {
            Medium::Elastic(e) => e,
            Medium::Lossy(l) => {
                // The adjoint run's sum over its steps, or what its change keeps itself.
                let [losses, born_losses, changed_losses] = &mut l.losses;
                let LossyAdjoints {
                    adjoint,
                    changed,
                    relaxed,
                } = &l.runs;
                let (on, sums, losses, relaxed, strain, before, after) = match term {
                    replay::Term::Gradient => (
                        &adjoint.solver,
                        sums,
                        losses,
                        relaxed,
                        &self.strain,
                        before,
                        after,
                    ),
                    replay::Term::Changed => (
                        &changed.solver,
                        changed_sums,
                        changed_losses,
                        changed.kept(),
                        &self.strain,
                        before,
                        after,
                    ),
                    replay::Term::Born => (
                        &adjoint.solver,
                        born_sums,
                        born_losses,
                        relaxed,
                        &self.born_strain,
                        born_before,
                        born_after,
                    ),
                };
                correlate_relaxed(
                    forward,
                    on,
                    sums,
                    losses,
                    &mut self.unused,
                    relaxed,
                    strain,
                    before,
                    after,
                );
                return Ok(());
            }
        };
        let a = &e.runs;
        let (on, sums, strains, before, after) = match term {
            replay::Term::Gradient => (
                &a.adjoint.solver,
                sums,
                [&a.adjoint_strain, &self.strain],
                before,
                after,
            ),
            replay::Term::Changed => (
                &a.changed.solver,
                changed_sums,
                [&a.changed_adjoint_strain, &self.strain],
                before,
                after,
            ),
            replay::Term::Born => (
                &a.adjoint.solver,
                born_sums,
                [&a.adjoint_strain, &self.born_strain],
                born_before,
                born_after,
            ),
        };
        correlate(forward, on, sums, &mut self.unused, strains, before, after);
        Ok(())
    }

    fn add_adjoint_strain(&mut self, run: replay::Adjoint, n: usize) -> Result<()> {
        let Medium::Elastic(e) = &mut self.runs else {
            unreachable!("{WHOLE}");
        };
        let a = &mut e.runs;
        let [pressure, changed_pressure] = &self.pressure;
        let (on, strain, pressure) = match run {
            replay::Adjoint::Adjoint => (&a.adjoint, &mut a.adjoint_strain, pressure),
            replay::Adjoint::Changed => {
                (&a.changed, &mut a.changed_adjoint_strain, changed_pressure)
            }
        };
        on.solver
            .add_strain_rate(on.solver.fields.velocities(), strain);
        pressure.add(strain, n);
        Ok(())
    }
}

/// The adjoint runs of a Hessian product, at their start ([`hessian_product`]'s): the
/// pressure residuals and their change, and the adjoint run and its change with what their
/// medium has besides.
pub(crate) struct Adjoints {
    pub(crate) pressure: PressureResiduals,
    pub(crate) changed_pressure: PressureResiduals,
    pub(crate) runs: Medium<ElasticAdjoints, LossyAdjoints>,
}

/// The adjoint runs in an elastic medium, and the adjoint strains ε̃ᴺ and δε̃ᴺ they start
/// from, the changed run starting with δM ε̃ᴺ besides its own residuals.
pub(crate) struct ElasticAdjoints {
    pub(crate) adjoint: Adjoint,
    pub(crate) changed: Adjoint,
    pub(crate) adjoint_strain: [Vec<f32>; 6],
    pub(crate) changed_adjoint_strain: [Vec<f32>; 6],
}

/// The adjoint runs in a medium that attenuates, where each keeps its strain itself, as its
/// relaxations leave it ([`Adjoint::keeping`]): the changed run's over its steps, which the
/// correlations read; the adjoint run's of a step alone, which its change scatters, their
/// sum over the steps being `relaxed`.
pub(crate) struct LossyAdjoints {
    pub(crate) adjoint: Keeping,
    pub(crate) changed: Keeping,
    /// What the adjoint run's relaxations have made of its strain over the steps it has
    /// taken ([`Relaxed`]).
    pub(crate) relaxed: Relaxed,
}

impl ElasticAdjoints {
    /// Bytes both runs and both strains hold.
    fn memory_bytes(&self) -> usize {
        let strains: usize = (self
            .adjoint_strain
            .iter()
            .chain(&self.changed_adjoint_strain))
        .map(Vec::len)
        .sum();
        self.adjoint.memory_bytes() + self.changed.memory_bytes() + 4 * strains
    }
}

impl LossyAdjoints {
    /// Bytes both runs and the adjoint run's sum hold.
    fn memory_bytes(&self) -> usize {
        self.adjoint.memory_bytes() + self.changed.memory_bytes() + self.relaxed.memory_bytes()
    }
}

impl Adjoints {
    /// Bytes they hold on the host: both adjoint runs as they start, the pressure residuals,
    /// both strains and what the relaxations kept (for the GPU's count).
    #[cfg(unix)]
    pub(crate) fn memory_bytes(&self) -> usize {
        let runs = match &self.runs {
            Medium::Elastic(e) => e.memory_bytes(),
            Medium::Lossy(l) => l.memory_bytes(),
        };
        runs + self.pressure.memory_bytes() + self.changed_pressure.memory_bytes()
    }

    /// From the misfit, its derivative in every sample and its second derivative applied to
    /// the Born traces, as the closures gave them; `sim` finished, `material` the change's.
    pub(crate) fn new(
        sim: &Simulation,
        material: &MaterialChange,
        misfit: f64,
        residuals: Vec<Vec<f32>>,
        changes: Vec<Vec<f32>>,
    ) -> Result<Self> {
        ensure!(
            misfit.is_finite()
                && residuals
                    .iter()
                    .chain(&changes)
                    .flatten()
                    .all(|r| r.is_finite()),
            "the misfit or its derivatives aren't finite; check the observed data"
        );
        let residuals = sim.recorded_residuals(residuals);
        let changes = sim.recorded_residuals(changes);
        let pressure = PressureResiduals::new(sim, &residuals);
        let changed_pressure = PressureResiduals::new(sim, &changes);
        let runs = match (
            Adjoint::in_medium(sim, residuals)?,
            Adjoint::in_medium(sim, changes)?,
        ) {
            (Medium::Lossy(adjoint), Medium::Lossy(mut changed)) => {
                // Each run starts from its last pressure residuals, taken as a strain
                // through the relaxations; the changed run's start gains what the adjoint
                // run's kept, scattered as each step's will be
                // ([`replay::ProductCorrelate`]).
                let start = adjoint.kept();
                changed.scatter_to_start(|solver, kept| {
                    material.add_relaxed_stress(solver, start, Some(kept), None)
                });
                let relaxation = adjoint.relaxation();
                material.add_loss_change(&adjoint.solver, relaxation, start, changed.kept_mut());
                Medium::Lossy(LossyAdjoints {
                    relaxed: start.clone(),
                    adjoint,
                    changed,
                })
            }
            (Medium::Elastic(adjoint), Medium::Elastic(mut changed)) => {
                let len = sim.solver.grid().padded_len();
                let six = || std::array::from_fn::<_, 6, _>(|_| vec![0.0f32; len]);
                let (mut adjoint_strain, mut changed_adjoint_strain) = (six(), six());
                pressure.add(&mut adjoint_strain, sim.steps);
                changed_pressure.add(&mut changed_adjoint_strain, sim.steps);
                let forward = &sim.solver;
                changed.add_to_start(|f| material.add_stress(forward, f, &adjoint_strain));
                Medium::Elastic(ElasticAdjoints {
                    adjoint,
                    changed,
                    adjoint_strain,
                    changed_adjoint_strain,
                })
            }
            _ => unreachable!("both runs are in the same medium"),
        };
        Ok(Self {
            pressure,
            changed_pressure,
            runs,
        })
    }
}

impl Product {
    /// From the sums S(u, ũ), S(δu, ũ) and S(u, δũ) of a run of `s` and the model change
    /// `change`: [`to_nodes`] of each, and δT S(u, ũ). In a medium that attenuates, with the
    /// same three's sums for 1/Q, `losses`: [`relaxed_to_nodes`] and its change.
    pub(crate) fn new(
        s: &Solver,
        change: &Change,
        sums: [&Sums; 3],
        losses: Medium<(), [&Losses; 3]>,
        misfit: f64,
        memory_bytes: usize,
    ) -> Self {
        // In a medium that attenuates each comes with its rows for 1/Qp and 1/Qs.
        let losses = s.medium_with(losses);
        let nodes = |i: usize| match &losses {
            Medium::Lossy((medium, losses)) => Gradient {
                loss: Some(losses_to_nodes(s, *medium, sums[i], losses[i])),
                ..relaxed_to_nodes(s, *medium, sums[i], losses[i])
            },
            Medium::Elastic(()) => to_nodes(s, sums[i]),
        };
        let gradient = nodes(0);
        let terms = [nodes(1), nodes(2)];
        let [scattered, changed] = &terms;
        let add = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x + y).collect();
        let mut product = Gradient {
            rho: add(&changed.rho, &scattered.rho),
            lambda: add(&changed.lambda, &scattered.lambda),
            mu: add(&changed.mu, &scattered.mu),
            loss: match (&changed.loss, &scattered.loss) {
                (Some(a), Some(b)) => Some([add(&a[0], &b[0]), add(&a[1], &b[1])]),
                _ => None,
            },
        };
        match losses {
            Medium::Lossy((medium, [losses, ..])) => {
                let for_losses =
                    add_lossy_factors_changes(s, medium, sums[0], losses, change, &mut product);
                for (row, d) in product.loss.iter_mut().flatten().zip(&for_losses) {
                    row.iter_mut().zip(d).for_each(|(r, d)| *r += d);
                }
            }
            Medium::Elastic(()) => add_factors_change(s, sums[0], change, &mut product),
        }
        Self {
            gradient,
            product,
            terms,
            misfit,
            memory_bytes,
        }
    }
}

/// Adds δT S: the change of `gradient::to_nodes`'s factors for the model change `change`,
/// applied to the sums `sums`. Only two kinds depend on the model: on the free surface, the
/// plane-stress moduli's, a = l2m - lam²/l2m and b = lam - lam²/l2m, through r = lam/l2m; and
/// the shear moduli's harmonic means', H²/(4μ_q²) with H = 4/Σ 1/μ_q.
fn add_factors_change(s: &Solver, sums: &Sums, change: &Change, out: &mut Gradient) {
    let g = s.grid();
    let [nx, ny, nz] = g.n;
    let dt = s.dt();
    let model = s.model();
    let m = s.material();
    let node =
        |i: usize, j: usize, k: usize| g.interior_idx(i.min(nx - 1), j.min(ny - 1), k.min(nz - 1));
    let mu_at = |q: usize| model.rho[q] as f64 * (model.vs[q] as f64).powi(2);
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                let p = g.idx(i, j, k);
                let here = node(i, j, k);
                let sum = &sums[p];
                let (l2, l) = (m.l2m[p] as f64, m.lam[p] as f64);
                if s.free_surface() && k == 0 && l2 > 0.0 {
                    // ∂χ/∂l2m = ga (1 + r²) + gb r² and ∂χ/∂lam = -2r ga + gb (1 - 2r).
                    let dl2 = dt * (change.lambda[here] + 2.0 * change.mu[here]);
                    let dl = dt * change.lambda[here];
                    let r = l / l2;
                    let dr = (dl * l2 - l * dl2) / (l2 * l2);
                    let (ga, gb) = (sum[3], sum[4]);
                    let d_l2m = 2.0 * r * (ga + gb) * dr;
                    let d_lam = -2.0 * (ga + gb) * dr;
                    out.lambda[here] += dt * (d_l2m + d_lam);
                    out.mu[here] += 2.0 * dt * d_l2m;
                }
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
                    let dh: f64 = corners
                        .iter()
                        .zip(&mus)
                        .map(|(&q, &mu)| h * h / (4.0 * mu * mu) * change.mu[q])
                        .sum();
                    for (&q, &mu) in corners.iter().zip(&mus) {
                        let d =
                            h * dh / (2.0 * mu * mu) - h * h * change.mu[q] / (2.0 * mu.powi(3));
                        out.mu[q] += dt * sum[c] * d;
                    }
                }
            }
        }
    }
}

/// [`add_factors_change`] in a medium that attenuates, whose 1/Q are held: the change of
/// `gradient::relaxed_to_nodes`'s factors, applied to the sums `sums` and those for 1/Q,
/// `losses`. At a node the unrelaxed bulk modulus and its 1/Q follow the model's two moduli
/// through second derivatives too ([`crate::attenuation::Mechanisms::curvature`]); the
/// unrelaxed shear modulus is the model's times a stiffening that 1/Qs alone sets, so it
/// has none. At a shear position both the harmonic mean H of four nodes' unrelaxed μ and
/// their 1/Q's mean weighted by compliance, s̄, change with every node's modulus. A free
/// surface has no factor of its own here: its condition is in the runs.
///
/// With P and μ the model's moduli, the gradient at a node is, for P, dt (G f₁ + ℓ F g₁),
/// and for μ, dt (G f₂ + ℓ F g₂) besides the shear modulus's own term: G and ℓ the sums for
/// the bulk modulus and its 1/Q, F the unrelaxed bulk modulus over density, f and g its
/// and that 1/Q's derivatives in vp² and vs². Each is of degree zero in the two moduli over
/// density, so a change of density alone changes neither.
fn add_relaxed_factors_change(
    s: &Solver,
    attenuating: Attenuating<'_>,
    sums: &Sums,
    losses: &Losses,
    change: &Change,
    out: &mut Gradient,
) {
    let g = s.grid();
    let [nx, ny, nz] = g.n;
    let dt = s.dt();
    let model = s.model();
    let (mechanisms, lost) = (&attenuating.relaxation.mechanisms, attenuating.loss);
    let node =
        |i: usize, j: usize, k: usize| g.interior_idx(i.min(nx - 1), j.min(ny - 1), k.min(nz - 1));
    // As `relaxed_to_nodes` takes a node's shear modulus: stiffened, its stiffening, its 1/Q.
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
                    let first = mechanisms.sensitivity(vp, vs, lp, ls);
                    let second = mechanisms.curvature(vp, vs, lp, ls);
                    medium = (values, Some((unrelaxed, first, second)));
                }
                let (u, first, second) = medium.1.expect("just set");
                let rho = model.rho[here] as f64;
                let (d_p, d_mu) = (change.lambda[here] + 2.0 * change.mu[here], change.mu[here]);
                if rho > 0.0 && (d_p != 0.0 || d_mu != 0.0) {
                    let bulk = u.vp * u.vp - 4.0 / 3.0 * u.vs * u.vs;
                    let (for_kappa, for_loss) = (sum[4], loss[0]);
                    let [f1, f2] = first.bulk;
                    let [g1, g2] = first.bulk_loss;
                    let [f11, f12, f22] = second.bulk;
                    let [g11, g12, g22] = second.bulk_loss;
                    let d_bulk = f1 * d_p + f2 * d_mu;
                    let by_p = for_kappa * (f11 * d_p + f12 * d_mu)
                        + for_loss * (d_bulk * g1 + bulk * (g11 * d_p + g12 * d_mu));
                    let by_shear = for_kappa * (f12 * d_p + f22 * d_mu)
                        + for_loss * (d_bulk * g2 + bulk * (g12 * d_p + g22 * d_mu));
                    out.lambda[here] += dt / rho * by_p;
                    out.mu[here] += dt / rho * (2.0 * by_p + by_shear);
                }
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
                    // The unrelaxed moduli's changes, and what H, Σ 1/μ and s̄ make of them.
                    let changes: [f64; 4] =
                        std::array::from_fn(|r| shears[r].1 * change.mu[corners[r]]);
                    let (mut d_h, mut d_compliance, mut d_mean) = (0.0, 0.0, 0.0);
                    for (&(mu, _, s), d) in shears.iter().zip(changes) {
                        d_h += h * h / (4.0 * mu * mu) * d;
                        d_compliance -= d / (mu * mu);
                        d_mean += (mean - s) / (mu * mu * compliance) * d;
                    }
                    for ((&q, &(mu, stiffening, s)), d) in corners.iter().zip(&shears).zip(changes)
                    {
                        // ∂H/∂μ_q = H²/(4 μ_q²) and H ∂s̄/∂μ_q = 4 (s̄ − s_q)/(μ_q² (Σ 1/μ)²).
                        let modulus = h * d_h / (2.0 * mu * mu) - h * h * d / (2.0 * mu.powi(3));
                        let square = mu * mu * compliance * compliance;
                        let its_loss = 4.0
                            * (d_mean / square
                                - 2.0 * (mean - s) * d / (square * mu)
                                - 2.0 * (mean - s) * d_compliance / (square * compliance));
                        out.mu[q] += stiffening * dt * (sum[c] * modulus + loss[c - 3] * its_loss);
                    }
                }
            }
        }
    }
}

/// δT S(u, ũ) in a medium that attenuates, for the model change `change`: adds the rows for
/// ρ, λ and μ to `moduli` and returns those for 1/Qp and 1/Qs. Where the quality factors are
/// held, the rows for the moduli take the operations they took
/// ([`add_relaxed_factors_change`]); the rows for 1/Q, and every row where 1/Q changes, the
/// whole chain rule's second derivatives ([`add_lossy_factors_change`]).
fn add_lossy_factors_changes(
    s: &Solver,
    medium: Attenuating<'_>,
    sums: &Sums,
    losses: &Losses,
    change: &Change,
    moduli: &mut Gradient,
) -> [Vec<f64>; 2] {
    let n = s.grid().interior_len();
    let mut for_losses = [vec![0.0; n], vec![0.0; n]];
    if change.loss.is_some() {
        add_lossy_factors_change(s, medium, sums, losses, change, moduli, &mut for_losses);
    } else {
        add_relaxed_factors_change(s, medium, sums, losses, change, moduli);
        let mut unused = Gradient {
            rho: Vec::new(),
            lambda: vec![0.0; n],
            mu: vec![0.0; n],
            loss: None,
        };
        add_lossy_factors_change(
            s,
            medium,
            sums,
            losses,
            change,
            &mut unused,
            &mut for_losses,
        );
    }
    for_losses
}

/// [`add_relaxed_factors_change`] with the quality factors among what changes and what the
/// product is for: the change of the factors of `gradient::relaxed_to_nodes` and of
/// `gradient::losses_to_nodes`, for a change of the model's moduli and of its 1/Qp and
/// 1/Qs, added to the rows for λ and μ in `out` and to those for 1/Qp and 1/Qs in
/// `for_losses`. With the quality factors held its rows for the moduli are that function's.
///
/// What the scheme steps depends on the model at a node through the unrelaxed bulk modulus
/// K and its 1/Q, s, functions of the two moduli over density and of the two 1/Q
/// ([`crate::attenuation::Mechanisms::curvature`] and `loss_curvature`), and through the
/// unrelaxed shear modulus μ σ(1/Qs), whose own 1/Q is 1/Qs. With G and ℓ the sums for a
/// modulus and for its 1/Q, the misfit's derivative is G K_x + ℓ K s_x, so its change has
/// G K_xy δy + ℓ (δK s_x + K s_xy δy), and for the shear modulus, D = 2μσ, G D_xy δy + ℓ δD
/// in the row of 1/Qs. At a shear position the modulus is the harmonic mean H of four
/// nodes' unrelaxed moduli m_q and its 1/Q their mean s̄ of 1/Qs weighted by compliance:
/// with C = Σ 1/m, the rows by m_q and by s_q are A_q = G H²/(4 m_q²) + ℓ 4(s̄ − s_q)/(m_q² C²)
/// and B_q = ℓ 4/(m_q C²), which change with every corner's m and s, and the model's μ_q and
/// 1/Qs reach m_q as σ and μ σ′.
fn add_lossy_factors_change(
    s: &Solver,
    attenuating: Attenuating<'_>,
    sums: &Sums,
    losses: &Losses,
    change: &Change,
    out: &mut Gradient,
    for_losses: &mut [Vec<f64>; 2],
) {
    let g = s.grid();
    let [nx, ny, nz] = g.n;
    let dt = s.dt();
    let model = s.model();
    let (mechanisms, lost) = (&attenuating.relaxation.mechanisms, attenuating.loss);
    let node =
        |i: usize, j: usize, k: usize| g.interior_idx(i.min(nx - 1), j.min(ny - 1), k.min(nz - 1));
    let of_losses = |q: usize| match &change.loss {
        Some([p, s]) => [p[q], s[q]],
        None => [0.0; 2],
    };
    // A node's shear modulus, the model's and stiffened, its stiffening with its first and
    // second derivatives in 1/Qs, and that 1/Qs; the last node's stiffening is kept.
    let stiffened = std::cell::Cell::new((f32::NAN, [1.0f64, 0.0, 0.0]));
    let shear_at = |q: usize| {
        let mu = model.rho[q] as f64 * (model.vs[q] as f64).powi(2);
        let loss = lost.s[q];
        if mu == 0.0 {
            return (0.0, 0.0, [1.0, 0.0, 0.0], 0.0);
        }
        if stiffened.get().0 != loss {
            let l = loss as f64;
            let by = [
                mechanisms.stiffening(l),
                mechanisms.stiffening_slope(l),
                mechanisms.stiffening_curve(l),
            ];
            stiffened.set((loss, by));
        }
        let by = stiffened.get().1;
        (mu, mu * by[0], by, loss as f64)
    };
    let mut medium = ([0.0f32; 4], None);
    for k in 0..nz {
        for j in 0..ny {
            for i in 0..nx {
                let p = g.idx(i, j, k);
                let here = node(i, j, k);
                let (sum, loss) = (&sums[p], &losses[p]);
                let rho = model.rho[here] as f64;
                let (d_p, d_mu) = (change.lambda[here] + 2.0 * change.mu[here], change.mu[here]);
                let [ds_p, ds_s] = of_losses(here);
                if rho > 0.0 && [d_p, d_mu, ds_p, ds_s].iter().any(|&d| d != 0.0) {
                    let values = [model.vp[here], model.vs[here], lost.p[here], lost.s[here]];
                    if medium.0 != values || medium.1.is_none() {
                        let [vp, vs, lp, ls] = values.map(f64::from);
                        medium = (
                            values,
                            Some((
                                mechanisms.unrelaxed(vp, vs, lp, ls),
                                mechanisms.sensitivity(vp, vs, lp, ls),
                                mechanisms.curvature(vp, vs, lp, ls),
                                mechanisms.loss_sensitivity(vp, vs, lp, ls),
                                mechanisms.loss_curvature(vp, vs, lp, ls),
                            )),
                        );
                    }
                    let (u, first, second, losing, curved) = medium.1.expect("just set");
                    // The change in vp², vs², 1/Qp and 1/Qs, and in those the unrelaxed
                    // bulk modulus over density F and its 1/Q with their derivatives.
                    let v = [d_p / rho, d_mu / rho, ds_p, ds_s];
                    let bulk = u.vp * u.vp - 4.0 / 3.0 * u.vs * u.vs;
                    let by = [first.bulk[0], first.bulk[1], losing.bulk[0], losing.bulk[1]];
                    let loss_by = [
                        first.bulk_loss[0],
                        first.bulk_loss[1],
                        losing.bulk_loss[0],
                        losing.bulk_loss[1],
                    ];
                    let (f, m) = (second.bulk, curved.bulk_mixed);
                    let twice = [
                        [f[0], f[1], m[0][0], m[0][1]],
                        [f[1], f[2], m[1][0], m[1][1]],
                        [m[0][0], m[1][0], curved.bulk[0], curved.bulk[1]],
                        [m[0][1], m[1][1], curved.bulk[1], curved.bulk[2]],
                    ];
                    let (f, m) = (second.bulk_loss, curved.bulk_loss_mixed);
                    let loss_twice = [
                        [f[0], f[1], m[0][0], m[0][1]],
                        [f[1], f[2], m[1][0], m[1][1]],
                        [m[0][0], m[1][0], 0.0, 0.0],
                        [m[0][1], m[1][1], 0.0, 0.0],
                    ];
                    let dot = |a: &[f64; 4]| a.iter().zip(&v).map(|(a, v)| a * v).sum::<f64>();
                    let d_bulk = dot(&by);
                    let (for_kappa, for_loss) = (sum[4], loss[0]);
                    let row = |x: usize| {
                        for_kappa * dot(&twice[x])
                            + for_loss * (d_bulk * loss_by[x] + bulk * dot(&loss_twice[x]))
                    };
                    let (by_p, by_shear) = (row(0), row(1));
                    out.lambda[here] += dt * by_p;
                    out.mu[here] += dt * (2.0 * by_p + by_shear);
                    for_losses[0][here] += dt * rho * row(2);
                    for_losses[1][here] += dt * rho * row(3);
                    // Twice the unrelaxed shear modulus, D = 2μσ(1/Qs), and its 1/Q, 1/Qs.
                    let mu = rho * (model.vs[here] as f64).powi(2);
                    let (stiffening, [slope, curve]) = (first.shear, curved.stiffer);
                    let (for_two_mu, for_its_loss) = (sum[3], loss[1]);
                    let d_two_mu = 2.0 * dt * (stiffening * d_mu + mu * slope * ds_s);
                    out.mu[here] += for_two_mu * 2.0 * dt * slope * ds_s;
                    for_losses[1][here] +=
                        for_two_mu * 2.0 * dt * (slope * d_mu + mu * curve * ds_s)
                            + for_its_loss * d_two_mu;
                }
                for (c, axes) in [(5, [0, 1]), (6, [0, 2]), (7, [1, 2])] {
                    let corners = [[0, 0], [1, 0], [0, 1], [1, 1]].map(|[a, b]| {
                        let mut q = [i, j, k];
                        q[axes[0]] += a;
                        q[axes[1]] += b;
                        node(q[0], q[1], q[2])
                    });
                    let moved = corners.map(|q| (change.mu[q], of_losses(q)[1]));
                    if moved.iter().all(|&(d_mu, ds)| d_mu == 0.0 && ds == 0.0) {
                        continue;
                    }
                    let shears = corners.map(shear_at);
                    if shears.iter().any(|&(_, m, _, _)| m <= 0.0) {
                        continue;
                    }
                    let compliance: f64 = shears.iter().map(|(_, m, _, _)| 1.0 / m).sum();
                    let h = 4.0 / compliance;
                    let mean = shears.iter().map(|(_, m, _, s)| s / m).sum::<f64>() / compliance;
                    let (for_modulus, for_loss) = (sum[c], loss[c - 3]);
                    // Each corner's unrelaxed modulus's change, and what H, Σ 1/m and s̄
                    // make of the four's and of the four 1/Qs's.
                    let changes: [f64; 4] = std::array::from_fn(|r| {
                        let ((mu, _, by, _), (d_mu, ds)) = (shears[r], moved[r]);
                        by[0] * d_mu + mu * by[1] * ds
                    });
                    let (mut d_h, mut d_compliance, mut d_mean) = (0.0, 0.0, 0.0);
                    for ((&(_, m, _, s), d), &(_, ds)) in shears.iter().zip(changes).zip(&moved) {
                        d_h += h * h / (4.0 * m * m) * d;
                        d_compliance -= d / (m * m);
                        d_mean += (mean - s) / (m * m * compliance) * d + ds / (m * compliance);
                    }
                    for r in 0..4 {
                        let ((mu, m, by, s), (d_mu, ds), d) = (shears[r], moved[r], changes[r]);
                        let square = m * m * compliance * compliance;
                        let by_modulus = for_modulus * h * h / (4.0 * m * m)
                            + for_loss * 4.0 * (mean - s) / square;
                        let d_by_modulus = for_modulus
                            * (h * d_h / (2.0 * m * m) - h * h * d / (2.0 * m.powi(3)))
                            + for_loss
                                * 4.0
                                * ((d_mean - ds) / square
                                    - 2.0 * (mean - s) * d / (square * m)
                                    - 2.0 * (mean - s) * d_compliance / (square * compliance));
                        let d_by_loss = for_loss
                            * 4.0
                            * (-d / square - 2.0 * d_compliance * m / (square * compliance));
                        let q = corners[r];
                        out.mu[q] += dt * (by[1] * ds * by_modulus + by[0] * d_by_modulus);
                        for_losses[1][q] += dt
                            * ((by[1] * d_mu + mu * by[2] * ds) * by_modulus
                                + mu * by[1] * d_by_modulus
                                + d_by_loss);
                    }
                }
            }
        }
    }
}

/// The Hessian between a set of nodes, entry by entry, in ρ, λ and μ, and in a medium that
/// attenuates in 1/Qp and 1/Qs too ([`hessian_block`]).
///
/// Each matrix is Pn × Pn for n nodes and P parameters at each ([`Block::parameters`]: 3, or
/// 5 where the model attenuates), row-major, a parameter's nodes together: the entry of
/// parameter p (ρ, λ, μ, 1/Qp, 1/Qs: 0 to 4) at the a-th node against parameter q at the
/// b-th is at `(p * n + a) * P * n + q * n + b`.
pub struct Block {
    /// The nodes, interior indices as [`Model`] counts them, in the order given.
    pub nodes: Vec<usize>,
    /// The gradient, as [`crate::gradient::gradient`] gives it with the same checkpoints.
    pub gradient: Gradient,
    /// The misfit the adjoint source came from, as the closure returned it.
    pub misfit: f64,
    /// J restricted to the nodes: for each column of the matrices, the Born traces of a unit
    /// change of its parameter at its node, in the layout of [`Receivers::traces`] and
    /// un-warped like the forward run's.
    pub jacobian: Vec<Vec<Vec<f32>>>,
    /// JᵀWJ: the inner products of the Born traces, through the misfit's second derivative
    /// in the samples.
    pub gauss_newton: Vec<f64>,
    /// B: a column is T S(δu, ũ) at the nodes, δu the Born run of a unit change of the
    /// column's parameter at its node. Not symmetric: the Hessian holds it and its transpose.
    pub scattered: Vec<f64>,
    /// δT S(u, ũ): the change of [`crate::gradient::to_nodes`]'s factors applied to the
    /// gradient's sums, between nodes that share a shear position or lie on a free surface.
    /// In a medium that attenuates, with what the sums themselves gain as 1/Q of a modulus
    /// changes with the model, the relaxations they were summed through changing with it.
    pub factors: Vec<f64>,
    /// The most memory held at once, counted from its arrays: the gradient run's, or the
    /// Born runs under way with every column's traces. Each column under way is counted at
    /// its own peak, so with several at once it is a bound: with Q a column's peak is its
    /// assembly's moment, which columns stepping together seldom reach at once.
    pub memory_bytes: usize,
}

impl Block {
    /// The parameters at each node: ρ, λ and μ, and where the model attenuates (where the
    /// gradient has rows for the quality factors) 1/Qp and 1/Qs.
    pub fn parameters(&self) -> usize {
        if self.gradient.loss.is_some() { 5 } else { 3 }
    }

    /// The matrices' side: the parameters at each node.
    pub fn side(&self) -> usize {
        self.parameters() * self.nodes.len()
    }

    /// The second-order part of the Hessian between the nodes, B + Bᵀ + δT S: what the
    /// adjoint wavefield, and so the residual, adds to Gauss–Newton's JᵀWJ.
    pub fn second_order(&self) -> Vec<f64> {
        let side = self.side();
        (0..side * side)
            .map(|i| {
                let (a, b) = (i / side, i % side);
                self.scattered[i] + self.scattered[b * side + a] + self.factors[i]
            })
            .collect()
    }

    /// The Hessian between the nodes, in ρ, λ and μ (and 1/Qp and 1/Qs).
    pub fn hessian(&self) -> Vec<f64> {
        let mut h = self.second_order();
        h.iter_mut()
            .zip(&self.gauss_newton)
            .for_each(|(h, g)| *h += g);
        h
    }

    /// `matrix`, between the nodes in ρ, λ and μ, taken to vp, vs and ρ (0, 1, 2, as
    /// [`Gradient::velocities`] orders them) at the nodes of `model`: CᵀMC, with C the
    /// derivative of ρ, λ = ρ(vp² - 2vs²) and μ = ρ vs² in vp, vs and ρ at each node. The
    /// rows and columns for 1/Qp and 1/Qs, the speeds being held in either, stay as they are.
    pub fn in_velocities(&self, model: &Model, matrix: &[f64]) -> Vec<f64> {
        let n = self.nodes.len();
        let parameters = self.parameters();
        let side = parameters * n;
        let jacobians: Vec<[[f64; 5]; 5]> = self
            .nodes
            .iter()
            .map(|&i| {
                let (a, b, r) = (model.vp[i] as f64, model.vs[i] as f64, model.rho[i] as f64);
                [
                    [0.0, 0.0, 1.0, 0.0, 0.0],
                    [2.0 * r * a, -4.0 * r * b, a * a - 2.0 * b * b, 0.0, 0.0],
                    [0.0, 2.0 * r * b, b * b, 0.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0, 0.0],
                    [0.0, 0.0, 0.0, 0.0, 1.0],
                ]
            })
            .collect();
        let mut out = vec![0.0; side * side];
        for (i, out) in out.iter_mut().enumerate() {
            let (row, column) = (i / side, i % side);
            let (v, a, w, b) = (row / n, row % n, column / n, column % n);
            for p in 0..parameters {
                for q in 0..parameters {
                    *out += jacobians[a][p][v]
                        * matrix[(p * n + a) * side + q * n + b]
                        * jacobians[b][q][w];
                }
            }
        }
        out
    }

    /// [`Block::jacobian`] for unit changes of vp, vs and ρ (the columns in that order, a
    /// parameter's nodes together, then 1/Qp's and 1/Qs's as they are) at the nodes of
    /// `model`: J C.
    pub fn jacobian_in_velocities(&self, model: &Model) -> Vec<Vec<Vec<f32>>> {
        let n = self.nodes.len();
        (0..self.side())
            .map(|column| {
                let (v, b) = (column / n, column % n);
                if v >= 3 {
                    return self.jacobian[column].clone();
                }
                let i = self.nodes[b];
                let (vp, vs, rho) = (model.vp[i] as f64, model.vs[i] as f64, model.rho[i] as f64);
                // ∂(ρ, λ, μ)/∂(vp, vs, ρ)'s column.
                let factors = [
                    [0.0, 2.0 * rho * vp, 0.0],
                    [0.0, -4.0 * rho * vs, 2.0 * rho * vs],
                    [1.0, vp * vp - 2.0 * vs * vs, vs * vs],
                ][v];
                let [of_rho, of_lambda, of_mu] =
                    [0, 1, 2].map(|p: usize| &self.jacobian[p * n + b]);
                of_rho
                    .iter()
                    .zip(of_lambda)
                    .zip(of_mu)
                    .map(|((r, l), m)| {
                        r.iter()
                            .zip(l)
                            .zip(m)
                            .map(|((&r, &l), &m)| {
                                (factors[0] * r as f64
                                    + factors[1] * l as f64
                                    + factors[2] * m as f64) as f32
                            })
                            .collect()
                    })
                    .collect()
            })
            .collect()
    }

    /// The Hessian between the nodes in vp, vs and ρ: [`Block::in_velocities`] of
    /// [`Block::hessian`], plus the conversion's own second derivatives applied to the
    /// gradient, three by three at each node, as [`Product::velocities`] adds them.
    pub fn velocities(&self, model: &Model) -> Vec<f64> {
        let n = self.nodes.len();
        let side = self.side();
        let mut h = self.in_velocities(model, &self.hessian());
        for (a, &i) in self.nodes.iter().enumerate() {
            let (vp, vs, rho) = (model.vp[i] as f64, model.vs[i] as f64, model.rho[i] as f64);
            let (gl, gm) = (self.gradient.lambda[i], self.gradient.mu[i]);
            let shear = gm - 2.0 * gl;
            let mut add = |v: usize, w: usize, x: f64| h[(v * n + a) * side + w * n + a] += x;
            add(0, 0, 2.0 * rho * gl);
            add(0, 2, 2.0 * vp * gl);
            add(2, 0, 2.0 * vp * gl);
            add(1, 1, 2.0 * rho * shear);
            add(1, 2, 2.0 * vs * shear);
            add(2, 1, 2.0 * vs * shear);
        }
        h
    }
}

/// [`positions_around`] `nodes`, once each checked to be the grid's nodes, each once.
pub(crate) fn positions_of(g: &Grid, nodes: &[usize]) -> Result<Vec<usize>> {
    let interior = g.interior_len();
    ensure!(
        nodes.iter().all(|&m| m < interior),
        "a node is outside the grid's {interior}"
    );
    let mut sorted = nodes.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    ensure!(sorted.len() == nodes.len(), "a node is given twice");
    Ok(positions_around(g, nodes))
}

/// The staggered positions a change at `nodes` moves, and whose sums reach them through
/// [`to_nodes`]: each node's own and the one before it along every axis and pair of axes
/// (padded indices, sorted).
fn positions_around(g: &Grid, nodes: &[usize]) -> Vec<usize> {
    let [nx, ny, _] = g.n;
    let mut points: Vec<usize> = nodes
        .iter()
        .flat_map(|&m| {
            let at = [m % nx, (m / nx) % ny, m / (nx * ny)];
            (0..8usize).filter_map(move |c| {
                let i = at[0].checked_sub(c & 1)?;
                let j = at[1].checked_sub((c >> 1) & 1)?;
                let k = at[2].checked_sub(c >> 2)?;
                Some(g.idx(i, j, k))
            })
        })
        .collect();
    points.sort_unstable();
    points.dedup();
    points
}

/// What one Born run of [`hessian_block`] leaves.
pub(crate) struct Column {
    /// The size of the change it ran with; the rest is per unit of it.
    scale: f64,
    traces: Vec<Vec<f32>>,
    /// T S(δu, ũ) and δT S(u, ũ) at the nodes: ρ, λ, μ (and 1/Qp, 1/Qs in a medium that
    /// attenuates), a parameter's nodes together.
    scattered: Vec<f64>,
    factors: Vec<f64>,
    /// The most bytes its making held at once, counted from its arrays: its change and what
    /// that changes, the Born run's (as [`BornAt::held`] says), its sums on the grid and the
    /// rows they make at the nodes.
    pub(crate) held: usize,
}

/// The Hessian's entries between the nodes `nodes` (interior indices, each once), in ρ, λ and
/// μ, and in a medium that attenuates in 1/Qp and 1/Qs too ([`Block`]), from one forward and
/// one adjoint run of `sim` (fresh, at step 0) and one Born run per node and parameter (the
/// module's text): the gradient run of
/// [`crate::gradient::gradient`] with checkpoints every `checkpoint_every` steps, keeping
/// both wavefields' values at the positions around the nodes for every step (36 bytes per
/// position and step each, 60 in a medium that attenuates), then the Born runs, `at_once`
/// of them side by side (1 unless the grid is too small to keep the threads busy; each
/// holds a solver of its own). `adjoint_source` and `curvature` are [`hessian_product`]'s;
/// `curvature` is called once per column.
///
/// Exact as the products are, where the gradient is: nodes inside the absorbing layers, or
/// near enough for their positions to lie there, get entries that mean nothing.
///
/// In a medium that attenuates (the module's text) the forward values kept are what each
/// step's relaxations made of its strain rates, with their derivative with respect to 1/Q,
/// kept as the steps are replayed; the adjoint ones what its relaxations had made of its
/// strain, with theirs; and a column's Born run scatters the first and is correlated with
/// the second as a product's is, at the positions. A product's changed adjoint run also
/// keeps what the change of 1/Q makes of the adjoint strain; here that share is the sums
/// for 1/Q and, for their own change, the forward strain rates summed against the
/// relaxations' second derivative at the positions, taken to the nodes with δT S. A column
/// of 1/Qp or 1/Qs changes the node's unrelaxed moduli and their 1/Q, and for 1/Qs the
/// shear modulus's own at the node, which the deviators' relaxations kept at the positions
/// carry; its rows for the moduli take the whole chain rule's second derivatives, as a
/// product's do.
pub fn hessian_block(
    sim: &mut Simulation,
    nodes: &[usize],
    adjoint_source: impl FnOnce(&Receivers) -> Result<(f64, Vec<Vec<f32>>)>,
    curvature: impl Fn(&[Vec<f32>]) -> Result<Vec<Vec<f32>>>,
    checkpoint_every: Option<usize>,
    at_once: usize,
) -> Result<Block> {
    let steps = sim.steps;
    let every = checkpoint_interval(steps, checkpoint_every, sim.solver.mechanisms());
    let g = sim.solver.grid();
    let points = positions_of(&g, nodes)?;
    let np = points.len();

    // The gradient run, as `gradient_with` replays it from checkpoints, keeping the values
    // at the positions.
    let crate::gradient::Replayed {
        run,
        sums,
        kept: [forward_kept, adjoint_kept],
        medium,
    } = crate::gradient::replay(sim, adjoint_source, every, &points)?;
    let kept = std::mem::size_of_val(forward_kept.as_slice())
        + std::mem::size_of_val(adjoint_kept.as_slice())
        + medium.as_ref().lossy().map_or(0, |l| {
            std::mem::size_of_val(l.kept.kept[0].as_slice())
                + std::mem::size_of_val(l.kept.kept[1].as_slice())
                + std::mem::size_of_val(l.kept.curved.as_slice())
                + std::mem::size_of_val(l.losses.as_slice())
        });
    let (gradient, misfit, peak_bytes) = (run.gradient, run.misfit, run.memory_bytes);

    // The Born runs: per column the solver's step on δv, δσ with the kept forward values as
    // its sources, correlated with the kept adjoint values where they were kept.
    let n = nodes.len();
    let side = if medium.is_lossy() { 5 * n } else { 3 * n };
    let sim = &*sim;
    let forward = &sim.solver;
    let plane = g.plane_len();
    // In a medium that attenuates under a free surface, where on the surface's plane a
    // position lies: ∂z vz there is what a step's condition fixed, noted a value a node.
    let [nx, ny, _] = g.n;
    let on_surface = |p: usize| {
        let ([hx, hy, _], [_, sy, sz]) = (g.halos(), g.strides());
        (p % sy - hx) + nx * ((p % sz) / sy - hy)
    };
    let surface = medium.is_lossy() && forward.free_surface();
    let gradient_kept = Kept {
        sums: &sums,
        medium: medium.as_ref().map(
            |_| (),
            |l| KeptLosses {
                losses: &l.losses,
                curved: &l.kept.curved,
            },
        ),
    };
    let born = |at: &AtPositions| -> Result<BornAt> {
        let AtPositions { material, loss, .. } = at;
        let mut solver = forward.at_rest();
        let r = &sim.receivers;
        let mut receivers =
            Receivers::new(&solver, r.points.clone(), r.components.clone(), r.samples);
        let mut born_sums = vec![[0.0f64; 8]; np];
        let mut born_losses = vec![[0.0f64; 5]; if medium.is_lossy() { np } else { 0 }];
        let mut noted = vec![0.0f32; if surface { nx * ny } else { 0 }];
        let mut before = vec![[0.0f32; 3]; np];
        for step in 0..steps {
            let rows = step * np..(step + 1) * np;
            let kept = &forward_kept[rows.clone()];
            let v = solver.fields.velocities();
            for (b, &p) in before.iter_mut().zip(&points) {
                *b = [v[0][p], v[1][p], v[2][p]];
            }
            match &medium {
                Medium::Lossy(lossy) => {
                    let lost = &lossy.kept.kept[0][rows.clone()];
                    solver.step_velocity_with(|f, _| add_velocity_at(f, &points, material, kept));
                    let noted = surface.then_some(noted.as_mut_slice());
                    solver.step_stress_keeping(None, noted, |s, _, noted| {
                        add_relaxed_stress_at(s, &points, material, loss, kept, lost, noted)
                    });
                }
                Medium::Elastic(()) => solver.step_with(
                    |f, _| add_velocity_at(f, &points, material, kept),
                    |f, _| add_stress_at(forward, f, &points, material, kept),
                ),
            }
            if step.is_multiple_of(sim.record_every) {
                receivers.record(&solver);
            }
            let v = solver.fields.velocities();
            let adjoint = &adjoint_kept[rows.clone()];
            for (i, ((&p, a), b)) in points.iter().zip(adjoint).zip(&before).enumerate() {
                let k = p / plane - g.halo;
                let mut strain = forward.strain_rate_at(v, p, k);
                let change = std::array::from_fn(|c| v[c][p] - b[c]);
                let Medium::Lossy(lossy) = &medium else {
                    correlate_at(forward, k, &mut born_sums[i], a, strain, change);
                    continue;
                };
                if surface && k == 0 {
                    strain[2] = noted[on_surface(p)];
                }
                correlate_relaxed_at(
                    forward,
                    k,
                    (&mut born_sums[i], &mut born_losses[i]),
                    (a, &lossy.kept.kept[1][rows.start + i]),
                    strain,
                    change,
                );
            }
        }
        ensure!(
            solver.peak_velocity().is_finite(),
            "a Born wavefield blew up"
        );
        let traces = unwarped(sim, &receivers);
        let held = solver.memory_bytes()
            + solver.model().memory_bytes()
            + 4 * 2 * traces.iter().map(Vec::len).sum::<usize>()
            + std::mem::size_of_val(born_sums.as_slice())
            + std::mem::size_of_val(born_losses.as_slice())
            + std::mem::size_of_val(noted.as_slice())
            + std::mem::size_of_val(before.as_slice());
        Ok(BornAt {
            sums: born_sums,
            losses: born_losses,
            traces,
            held,
        })
    };
    let run = |column: usize| block_column(forward, nodes, &points, &gradient_kept, column, born);
    let columns: Vec<usize> = (0..side).collect();
    let at_once = at_once.clamp(1, side.max(1));
    let columns: Vec<Column> = if at_once == 1 {
        columns.iter().map(|&c| run(c)).collect::<Result<_>>()?
    } else {
        columns
            .par_chunks(side.div_ceil(at_once))
            .map(|chunk| chunk.iter().map(|&c| run(c)).collect::<Result<Vec<_>>>())
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect()
    };

    // The columns under way at once: one for each chunk of them.
    let under_way = side.div_ceil(side.div_ceil(at_once));
    let column = columns.iter().map(|c| c.held).max().unwrap_or(0);
    let gradient_bytes = gradient.memory_bytes();
    let (mut block, traces) = Block::assemble(nodes, gradient, misfit, columns, curvature)?;
    // Beside the run, the gradient, its sums and the values kept: the columns under way and
    // every column's traces, twice while they are assembled, and the matrices.
    let second = sim.memory_bytes()
        + gradient_bytes
        + std::mem::size_of_val(sums.as_slice())
        + kept
        + under_way * column
        + 2 * traces
        + 3 * 8 * side * side;
    block.memory_bytes = peak_bytes.max(second);
    Ok(block)
}

/// The change [`hessian_block`] makes for its column `column` (a parameter's nodes together):
/// its parameter at its node changed by the size of the node's own value, for a Born
/// wavefield about the forward one's size in single precision; and that size. For 1/Qp and
/// 1/Qs (parameters 3 and 4) the node's own 1/Q, or a Q of 100's where it loses nothing.
pub(crate) fn column_change(forward: &Solver, nodes: &[usize], column: usize) -> (f64, Change) {
    let n = nodes.len();
    let interior = forward.grid().interior_len();
    let (parameter, node) = (column / n, nodes[column % n]);
    let model = forward.model();
    let (rho, vp) = (model.rho[node] as f64, model.vp[node] as f64);
    let mut change = Change {
        rho: vec![0.0; interior],
        lambda: vec![0.0; interior],
        mu: vec![0.0; interior],
        loss: None,
    };
    if parameter >= 3 {
        let lost = model.loss.as_ref().expect("a model that attenuates");
        let own = [&lost.p, &lost.s][parameter - 3][node] as f64;
        let scale = if own > 0.0 { own } else { 0.01 };
        let mut losses = [vec![0.0; interior], vec![0.0; interior]];
        losses[parameter - 3][node] = scale;
        return (scale, change.with_losses(losses));
    }
    let scale = if parameter == 0 { rho } else { rho * vp * vp };
    [&mut change.rho, &mut change.lambda, &mut change.mu][parameter][node] = scale;
    (scale, change)
}

/// What [`hessian_block`]'s gradient run left that every column reads: the gradient's sums,
/// and what a medium that attenuates has besides.
pub(crate) struct Kept<'a> {
    pub(crate) sums: &'a Sums,
    pub(crate) medium: Medium<(), KeptLosses<'a>>,
}

/// What [`Kept`] has besides in a medium that attenuates: the gradient's sums for 1/Q, and
/// the forward strain rates summed at the positions against the second derivative of the
/// adjoint strain's relaxations ([`crate::gradient::Lossy::curved`]).
#[derive(Clone, Copy)]
pub(crate) struct KeptLosses<'a> {
    pub(crate) losses: &'a Losses,
    pub(crate) curved: &'a [[f64; 5]],
}

/// A column's change ([`column_change`], without its size, which only the column's assembly
/// reads) and what it changes at the positions kept, which
/// its Born run scatters from: the material, eight values a position
/// ([`MaterialChange::at`]), and in a medium that attenuates 1/Q, five
/// ([`MaterialChange::loss_at`]), else none.
pub(crate) struct AtPositions {
    pub(crate) change: Change,
    pub(crate) material: Vec<[f32; 8]>,
    pub(crate) loss: Vec<[f32; 5]>,
}

/// What a column's Born run leaves, on whichever backend ran it: its sums against the
/// adjoint run at the positions, a position's in its place in the list, and in a medium that
/// attenuates its sums for 1/Q there (else none); and its traces.
pub(crate) struct BornAt {
    pub(crate) sums: Vec<[f64; 8]>,
    pub(crate) losses: Vec<[f64; 5]>,
    pub(crate) traces: Vec<Vec<f32>>,
    /// The most bytes the run held on the host at once, counted from its arrays.
    pub(crate) held: usize,
}

/// One column of [`hessian_block`], on the CPU or a device: its change and what that changes
/// at `points`, the positions kept ([`AtPositions`]), the backend's Born run of it (`born`),
/// and the column it leaves, against what the gradient run kept (`kept`). Refused where the
/// change moves the material beyond the positions.
pub(crate) fn block_column(
    forward: &Solver,
    nodes: &[usize],
    points: &[usize],
    kept: &Kept<'_>,
    column: usize,
    born: impl FnOnce(&AtPositions) -> Result<BornAt>,
) -> Result<Column> {
    let (scale, change) = column_change(forward, nodes, column);
    let whole = MaterialChange::new(forward, &change);
    let (changed, changing) = (change.memory_bytes(), whole.memory_bytes());
    let beyond = "a node's change moves the material beyond the positions kept";
    let Some(material) = whole.at(points) else {
        bail!(beyond);
    };
    let medium = forward.medium_with(kept.medium);
    let loss = match medium {
        Medium::Lossy(_) => match whole.loss_at(points) {
            Some(loss) => loss,
            None => bail!(beyond),
        },
        Medium::Elastic(()) => Vec::new(),
    };
    drop(whole);
    let at = AtPositions {
        change,
        material,
        loss,
    };
    let BornAt {
        sums,
        losses,
        traces,
        held,
    } = born(&at)?;
    // What the column holds at once: its change with the material's whole change; then
    // with what that changes at the positions and the Born run; then with the run's traces,
    // its sums on the grid and what the column makes of them.
    let at_positions = changed
        + std::mem::size_of_val(at.material.as_slice())
        + std::mem::size_of_val(at.loss.as_slice());
    let traced = 4 * traces.iter().map(Vec::len).sum::<usize>();
    let most = |column: Column, sums: usize| Column {
        held: (changed + changing)
            .max(at_positions + held)
            .max(at_positions + traced + sums + column.held),
        ..column
    };
    let len = forward.grid().padded_len();
    let mut born_sums: Sums = vec![[0.0; 8]; len];
    for (&p, sum) in points.iter().zip(sums) {
        born_sums[p] = sum;
    }
    let mut on_grid = std::mem::size_of_val(born_sums.as_slice());
    let Medium::Lossy((attenuating, lossy)) = medium else {
        let column = Column::new(
            forward, nodes, kept.sums, &at.change, scale, &born_sums, traces,
        );
        return Ok(most(column, on_grid));
    };
    let mut born_losses: Losses = vec![[0.0; 5]; len];
    for (&p, lost) in points.iter().zip(losses) {
        born_losses[p] = lost;
    }
    on_grid += std::mem::size_of_val(born_losses.as_slice());
    let column = Column::relaxed(
        forward,
        attenuating,
        nodes,
        [kept.sums, &born_sums],
        [lossy.losses, &born_losses],
        Changed {
            change: &at.change,
            points,
            loss: &at.loss,
            curved: lossy.curved,
        },
        scale,
        traces,
    );
    Ok(most(column, on_grid))
}

impl Column {
    /// What the Born run of `change` (of size `scale`, [`column_change`]) left: its sums
    /// `born_sums` against the adjoint run and its traces; `sums` the gradient's.
    pub(crate) fn new(
        forward: &Solver,
        nodes: &[usize],
        sums: &Sums,
        change: &Change,
        scale: f64,
        born_sums: &Sums,
        traces: Vec<Vec<f32>>,
    ) -> Self {
        let interior = forward.grid().interior_len();
        let scattered = to_nodes(forward, born_sums);
        let mut factors = Gradient {
            rho: vec![0.0; interior],
            lambda: vec![0.0; interior],
            mu: vec![0.0; interior],
            loss: None,
        };
        add_factors_change(forward, sums, change, &mut factors);
        let at_nodes = |g: &Gradient| -> Vec<f64> {
            [&g.rho, &g.lambda, &g.mu]
                .iter()
                .flat_map(|values| nodes.iter().map(|&m| values[m] / scale))
                .collect()
        };
        Self {
            scale,
            traces,
            scattered: at_nodes(&scattered),
            factors: at_nodes(&factors),
            held: scattered.memory_bytes() + factors.memory_bytes(),
        }
    }
}

/// The change of a column of [`hessian_block`] in a medium that attenuates, with what it takes
/// to say what the gradient's sums gain by it.
pub(crate) struct Changed<'a> {
    pub(crate) change: &'a Change,
    /// The positions kept, the change of 1/Q of the bulk modulus, of the three shear moduli
    /// and of the shear modulus's own at the node at each ([`MaterialChange::loss_at`]), and
    /// the forward strain rates summed there against the second derivative of the adjoint
    /// strain's relaxations ([`crate::gradient::Lossy::curved`]).
    pub(crate) points: &'a [usize],
    pub(crate) loss: &'a [[f32; 5]],
    pub(crate) curved: &'a [[f64; 5]],
}

impl Column {
    /// [`Column::new`] in a medium that attenuates, with the rows for 1/Qp and 1/Qs:
    /// `sums` and `losses` are the gradient's and then the Born run's, each with those for
    /// 1/Q. Besides δT S, the gradient's sums themselves change with the model, through 1/Q
    /// of the relaxations the adjoint strain went through: a modulus's sum gains δs times
    /// its sum for 1/Q, and that one δs times the strain rates summed against the
    /// relaxations' second derivative. Both are zero outside the positions, and go to the
    /// nodes as the sums do, into the same term: it is the Hessian's own, not the transpose
    /// of anything a Born run leaves. Twice the shear modulus's sum gains so only where the
    /// node's own 1/Qs changes.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn relaxed(
        forward: &Solver,
        medium: Attenuating<'_>,
        nodes: &[usize],
        sums: [&Sums; 2],
        losses: [&Losses; 2],
        changed: Changed<'_>,
        scale: f64,
        traces: Vec<Vec<f32>>,
    ) -> Self {
        let interior = forward.grid().interior_len();
        let to_nodes = |sums: &Sums, losses: &Losses| Gradient {
            loss: Some(losses_to_nodes(forward, medium, sums, losses)),
            ..relaxed_to_nodes(forward, medium, sums, losses)
        };
        let scattered = to_nodes(sums[1], losses[1]);
        let mut factors = Gradient {
            rho: vec![0.0; interior],
            lambda: vec![0.0; interior],
            mu: vec![0.0; interior],
            loss: None,
        };
        let change = changed.change;
        let for_losses =
            add_lossy_factors_changes(forward, medium, sums[0], losses[0], change, &mut factors);
        factors.loss = Some(for_losses);
        let mut gained: Sums = vec![[0.0; 8]; sums[0].len()];
        let mut gained_losses: Losses = vec![[0.0; 5]; losses[0].len()];
        let rows = changed
            .points
            .iter()
            .zip(changed.loss.iter().zip(changed.curved));
        for (&p, (ds, curved)) in rows {
            let ds = ds.map(f64::from);
            gained[p][4] = ds[0] * losses[0][p][0];
            gained_losses[p][0] = ds[0] * curved[0];
            for c in 0..3 {
                gained[p][5 + c] = ds[1 + c] * losses[0][p][2 + c];
                gained_losses[p][2 + c] = ds[1 + c] * curved[1 + c];
            }
            if ds[4] != 0.0 {
                gained[p][3] = ds[4] * losses[0][p][1];
                gained_losses[p][1] = ds[4] * curved[4];
            }
        }
        let gained_bytes = std::mem::size_of_val(gained.as_slice())
            + std::mem::size_of_val(gained_losses.as_slice());
        let gained = to_nodes(&gained, &gained_losses);
        let held = scattered.memory_bytes()
            + factors.memory_bytes()
            + gained_bytes
            + gained.memory_bytes();
        fn all_rows(g: &Gradient) -> [&Vec<f64>; 5] {
            let [p, s] = g.loss.as_ref().expect("rows for 1/Q");
            [&g.rho, &g.lambda, &g.mu, p, s]
        }
        let Gradient {
            rho,
            lambda,
            mu,
            loss,
        } = &mut factors;
        let [p, s] = loss.as_mut().expect("rows for 1/Q");
        for (factors, gained) in [rho, lambda, mu, p, s].into_iter().zip(all_rows(&gained)) {
            factors.iter_mut().zip(gained).for_each(|(f, g)| *f += g);
        }
        let at_nodes = |rows: [&Vec<f64>; 5]| -> Vec<f64> {
            rows.iter()
                .flat_map(|values| nodes.iter().map(|&m| values[m] / scale))
                .collect()
        };
        Self {
            scale,
            traces,
            scattered: at_nodes(all_rows(&scattered)),
            factors: at_nodes(all_rows(&factors)),
            held,
        }
    }
}

impl Block {
    /// The block between `nodes` from its columns in order, the gradient and the misfit;
    /// with the bytes the columns' traces held. Its `memory_bytes` is left at 0.
    pub(crate) fn assemble(
        nodes: &[usize],
        gradient: Gradient,
        misfit: f64,
        columns: Vec<Column>,
        curvature: impl Fn(&[Vec<f32>]) -> Result<Vec<Vec<f32>>>,
    ) -> Result<(Self, usize)> {
        let side = columns.len();
        let mut block = Block {
            nodes: nodes.to_vec(),
            gradient,
            misfit,
            jacobian: Vec::with_capacity(side),
            gauss_newton: vec![0.0; side * side],
            scattered: vec![0.0; side * side],
            factors: vec![0.0; side * side],
            memory_bytes: 0,
        };
        for (b, column) in columns.iter().enumerate() {
            let curved = curvature(&column.traces)?;
            let through: Vec<f64> = columns
                .par_iter()
                .map(|other| {
                    let dot: f64 = other
                        .traces
                        .iter()
                        .flatten()
                        .zip(curved.iter().flatten())
                        .map(|(&x, &y)| x as f64 * y as f64)
                        .sum();
                    dot / (other.scale * column.scale)
                })
                .collect();
            let rows = through.iter().zip(&column.scattered).zip(&column.factors);
            for (a, ((&through, &scattered), &factors)) in rows.enumerate() {
                block.gauss_newton[a * side + b] = through;
                block.scattered[a * side + b] = scattered;
                block.factors[a * side + b] = factors;
            }
        }
        let traces: usize = columns
            .iter()
            .flat_map(|c| &c.traces)
            .map(|t| 4 * t.len())
            .sum();
        for column in columns {
            let per_unit = (1.0 / column.scale) as f32;
            let mut traces = column.traces;
            traces.iter_mut().flatten().for_each(|t| *t *= per_unit);
            block.jacobian.push(traces);
        }
        Ok((block, traces))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    /// A small 2D run with a disc in a homogeneous solid: a force, two receivers.
    fn small(disc_vs: f64) -> Simulation {
        let cfg = Config::from_toml(&format!(
            r#"
            [grid]
            points = [40, 1, 36]
            spacing = 10.0
            [time]
            duration = 0.08
            dt = 0.001
            [boundary]
            pml_width = 6
            pml_vp_max = 2000.0
            free_surface = false
            [[model.layer]]
            top = 0.0
            vp = 2000.0
            vs = 1100.0
            rho = 2000.0
            [[model.sphere]]
            center = [200.0, 0.0, 220.0]
            radius = 40.0
            vp = 2000.0
            vs = {disc_vs}
            rho = 2000.0
            [[source]]
            position = [150.0, 0.0, 100.0]
            force = [0.0, 0.0, 1e9]
            wavelet = {{ kind = "ricker", frequency = 40.0 }}
            [receivers]
            components = ["vx", "vz"]
            [[receivers.point]]
            position = [120.0, 0.0, 90.0]
            [[receivers.point]]
            position = [260.0, 0.0, 90.0]
            "#
        ))
        .unwrap();
        Simulation::new(&cfg, std::path::Path::new(".")).unwrap()
    }

    /// Watching a product's wavefields changes no bit of it; the watcher sees each field at
    /// every step, the forward pair forward in time and the adjoint pair back; and with no
    /// residual it sees no adjoint field, while the Born field and the adjoint run's change
    /// (all Gauss–Newton then) are there.
    #[test]
    fn watching_a_product_changes_nothing_and_shows_every_step() {
        let mut observed = small(1000.0);
        observed.run(None, false).unwrap();
        let observed = observed.receivers.traces;
        let start = small(1100.0);
        let (steps, model) = (start.steps, start.solver.model().clone());
        let len = model.vs.len();
        let mut dvs = vec![0.0; len];
        dvs[start.solver.grid().interior_idx(25, 0, 12)] = 50.0;
        let zero = vec![0.0; len];
        let change = Change::from_velocities(&model, [&zero, &dvs, &zero]);
        let residuals = |r: &Receivers| {
            let res: Vec<Vec<f32>> = r
                .traces
                .iter()
                .zip(&observed)
                .map(|(s, d)| s.iter().zip(d).map(|(s, d)| s - d).collect())
                .collect();
            Ok((1.0, res))
        };
        let silent =
            |r: &Receivers| Ok((0.0, r.traces.iter().map(|t| vec![0.0; t.len()]).collect()));
        let curvature = |d: &[Vec<f32>]| Ok(d.to_vec());

        let plain =
            hessian_product(&mut small(1100.0), &change, residuals, curvature, None).unwrap();
        let mut seen: Vec<(Wavefield, usize, f32)> = Vec::new();
        let watched = hessian_product_watched(
            &mut small(1100.0),
            &change,
            residuals,
            curvature,
            None,
            |w, n, s| seen.push((w, n, s.peak_velocity())),
        )
        .unwrap();
        for (a, b) in [
            (&plain.product, &watched.product),
            (&plain.gradient, &watched.gradient),
        ] {
            assert_eq!(a.rho, b.rho);
            assert_eq!(a.lambda, b.lambda);
            assert_eq!(a.mu, b.mu);
        }
        let order = |which: Wavefield| -> Vec<usize> {
            seen.iter().filter(|s| s.0 == which).map(|s| s.1).collect()
        };
        let ahead: Vec<usize> = (0..steps).collect();
        let back: Vec<usize> = (0..steps).rev().collect();
        assert_eq!(order(Wavefield::Forward), ahead);
        assert_eq!(order(Wavefield::Born), ahead);
        assert_eq!(order(Wavefield::Adjoint), back);
        assert_eq!(order(Wavefield::ChangedAdjoint), back);
        let peak = |seen: &[(Wavefield, usize, f32)], which: Wavefield| {
            seen.iter()
                .filter(|s| s.0 == which)
                .fold(0.0f32, |m, s| m.max(s.2))
        };
        assert!(peak(&seen, Wavefield::Adjoint) > 0.0);

        let mut quiet = Vec::new();
        hessian_product_watched(
            &mut small(1100.0),
            &change,
            silent,
            curvature,
            None,
            |w, n, s| quiet.push((w, n, s.peak_velocity())),
        )
        .unwrap();
        assert_eq!(peak(&quiet, Wavefield::Adjoint), 0.0);
        assert!(peak(&quiet, Wavefield::Born) > 0.0);
        assert!(peak(&quiet, Wavefield::ChangedAdjoint) > 0.0);
    }

    /// [`small`] with a free surface, pressure recorded beside the velocities, and a medium
    /// that attenuates, the disc losing more than what is round it.
    fn small_lossy(disc_vs: f64) -> Simulation {
        small_lossy_for(disc_vs, 0.08)
    }

    /// [`small_lossy`] run for `duration` seconds.
    fn small_lossy_for(disc_vs: f64, duration: f64) -> Simulation {
        let cfg = Config::from_toml(&format!(
            r#"
            [grid]
            points = [40, 1, 36]
            spacing = 10.0
            [time]
            duration = {duration}
            dt = 0.001
            [boundary]
            pml_width = 6
            pml_vp_max = 2100.0
            [attenuation]
            band = [1.0, 100.0]
            reference_frequency = 40.0
            [[model.layer]]
            top = 0.0
            vp = 2000.0
            vs = 1100.0
            rho = 2000.0
            qp = 80.0
            qs = 50.0
            [[model.sphere]]
            center = [200.0, 0.0, 220.0]
            radius = 40.0
            vp = 2000.0
            vs = {disc_vs}
            rho = 2000.0
            qp = 40.0
            qs = 20.0
            [[source]]
            position = [150.0, 0.0, 100.0]
            force = [0.0, 0.0, 1e9]
            wavelet = {{ kind = "ricker", frequency = 40.0 }}
            [receivers]
            components = ["vx", "vz", "p"]
            [[receivers.point]]
            position = [120.0, 0.0, 0.0]
            [[receivers.point]]
            position = [260.0, 0.0, 90.0]
            "#
        ))
        .unwrap();
        Simulation::new(&cfg, std::path::Path::new(".")).unwrap()
    }

    /// In a medium that attenuates, under a free surface and with pressure residuals: a
    /// product is the same bit for bit however far apart its checkpoints lie, as each
    /// replayed step is the step first taken; and the gradient that comes with it is
    /// [`crate::gradient::gradient`]'s to round-off, the adjoint run's relaxed strain being
    /// summed here from each step's alone. Measured: 1.8e-8 of the gradient's largest value.
    #[test]
    fn a_product_in_a_medium_that_attenuates_is_the_same_from_any_checkpoints() {
        let mut observed = small_lossy(1000.0);
        observed.run(None, false).unwrap();
        let observed = observed.receivers.traces;
        let start = small_lossy(1100.0);
        assert!(start.solver.relaxation().is_some() && start.solver.free_surface());
        let model = start.solver.model().clone();
        let len = model.vs.len();
        let g = start.solver.grid();
        let (mut dvp, mut dvs) = (vec![0.0; len], vec![0.0; len]);
        for (i, k) in [(25, 12), (20, 22), (12, 0)] {
            dvp[g.interior_idx(i, 0, k)] = 40.0;
            dvs[g.interior_idx(i, 0, k)] = 50.0;
        }
        let zero = vec![0.0; len];
        let change = Change::from_velocities(&model, [&dvp, &dvs, &zero]);
        let residuals = |r: &Receivers| {
            let res: Vec<Vec<f32>> = r
                .traces
                .iter()
                .zip(&observed)
                .map(|(s, d)| s.iter().zip(d).map(|(s, d)| s - d).collect())
                .collect();
            Ok((1.0, res))
        };
        let curvature = |d: &[Vec<f32>]| Ok(d.to_vec());
        let product = |every: Option<usize>| {
            hessian_product(
                &mut small_lossy(1100.0),
                &change,
                residuals,
                curvature,
                every,
            )
            .unwrap()
        };
        let (by_default, close, once) = (product(None), product(Some(7)), product(Some(1000)));
        for other in [&close, &once] {
            for (a, b) in [
                (&by_default.product, &other.product),
                (&by_default.gradient, &other.gradient),
            ] {
                assert_eq!(a.rho, b.rho);
                assert_eq!(a.lambda, b.lambda);
                assert_eq!(a.mu, b.mu);
            }
        }
        assert!(by_default.product.mu.iter().any(|&v| v != 0.0));
        let gradient = crate::gradient::gradient(&mut small_lossy(1100.0), residuals, None)
            .unwrap()
            .gradient;
        let mut worst = 0.0f64;
        for (a, b) in [
            (&by_default.gradient.rho, &gradient.rho),
            (&by_default.gradient.lambda, &gradient.lambda),
            (&by_default.gradient.mu, &gradient.mu),
        ] {
            let peak = b.iter().fold(0.0f64, |m, v| m.max(v.abs()));
            let apart = a
                .iter()
                .zip(b)
                .fold(0.0f64, |m, (a, b)| m.max((a - b).abs()));
            worst = worst.max(apart / peak);
        }
        println!("the product's gradient against the gradient's own: {worst:.1e}");
        assert!(worst < 1e-6, "{worst}");
    }

    /// In a medium that attenuates, under a free surface and with pressure residuals, the
    /// Hessian between nodes is the products': each column, in ρ, λ, μ, 1/Qp and 1/Qs,
    /// against the product of a unit change of its parameter at its node, read at the nodes,
    /// and its Born-against-adjoint term against the product's; and its gradient, the one
    /// for 1/Q included, is [`crate::gradient::gradient`]'s bit for bit, the steps replayed
    /// keeping what their relaxations make being the steps first taken. The nodes: one on the surface, two
    /// neighbours inside the disc, which loses more than what is round it, one across a
    /// diagonal from them at its edge, and two apart. The misfit is a weighted L2 against 0.6
    /// of the traces themselves, pressure weighed down to the velocities' size, so that the
    /// residual is large and the second-order part with it.
    ///
    /// Every entry is taken per unit of the Gauss–Newton diagonal's root at its two ends
    /// (JᵀWJ's, from the block), which weighs the nodes alike: unscaled, the entries of a
    /// node next to a receiver are 10⁴ to 10¹² times the others', and those of ρ 10¹³ times
    /// those of λ and μ. Measured (2026-12-21), over the 30 × 30 matrix so scaled: block and
    /// products 1.6e-7 apart, their Born-against-adjoint terms 7.7e-8, and over the entries
    /// where 1/Qp or 1/Qs takes part 1.8e-7 and 8.5e-8; the products are 2.0e-7 from
    /// symmetric themselves and the block 1.9e-8; Gauss–Newton is 0.89 of the Hessian away.
    /// With the columns of ρ, λ and μ alone (2026-12-14) the first two were 1.0e-7 and
    /// 5.7e-10. Without what the gradient's sums gain as 1/Q changes with the model
    /// ([`Column::relaxed`]) that block was 5.6e-3 from the products and 6.7e-3 from
    /// symmetric, and without that gain's own change, the relaxations' second derivative,
    /// 2.0e-4 from the products. Nine faults in the rows and columns for 1/Q, each left in
    /// on purpose (the research log's 2026-12-21 entry), failed it: eight by 0.65 to 1.2
    /// where 1/Q takes part, and one, in what the block and the products share, by making
    /// both 0.52 from symmetric.
    #[test]
    fn the_block_in_a_medium_that_attenuates_is_the_products() {
        let run = || small_lossy_for(1100.0, 0.2);
        let start = run();
        let g = start.solver.grid();
        let nodes: Vec<usize> = [(17, 0), (20, 22), (21, 22), (22, 23), (17, 19), (28, 9)]
            .into_iter()
            .map(|(i, k)| g.interior_idx(i, 0, k))
            .collect();
        let weights = [1.0f32, 1.0, 1e-12];
        let weighted = |traces: &[Vec<f32>], by: f32| -> Vec<Vec<f32>> {
            let scaled = |(t, w): (&Vec<f32>, f32)| t.iter().map(|&x| by * w * x).collect();
            traces.iter().zip(weights).map(scaled).collect()
        };
        let residuals = |r: &Receivers| Ok((1.0, weighted(&r.traces, 0.4)));
        let curvature = |d: &[Vec<f32>]| Ok(weighted(d, 1.0));
        let block = hessian_block(&mut run(), &nodes, residuals, curvature, None, 2).unwrap();
        let gradient = crate::gradient::gradient(&mut run(), residuals, None)
            .unwrap()
            .gradient;
        assert_eq!(block.gradient.rho, gradient.rho);
        assert_eq!(block.gradient.lambda, gradient.lambda);
        assert_eq!(block.gradient.mu, gradient.mu);

        assert_eq!(block.gradient.loss, gradient.loss);

        let n = nodes.len();
        let side = block.side();
        assert_eq!(side, 5 * n);
        let hessian = block.hessian();
        let (mut products, mut terms) = (vec![0.0; side * side], vec![0.0; side * side]);
        for column in 0..side {
            let (scale, change) = column_change(&start.solver, &nodes, column);
            let product = hessian_product(&mut run(), &change, residuals, curvature, None).unwrap();
            let read = |of: &Gradient, at: &mut [f64]| {
                let [p, s] = of.loss.as_ref().expect("rows for 1/Q");
                for (q, values) in [&of.rho, &of.lambda, &of.mu, p, s].into_iter().enumerate() {
                    for (a, &node) in nodes.iter().enumerate() {
                        at[(q * n + a) * side + column] = values[node] / scale;
                    }
                }
            };
            read(&product.product, &mut products);
            read(&product.terms[0], &mut terms);
        }
        let root: Vec<f64> = (0..side)
            .map(|i| block.gauss_newton[i * side + i].sqrt())
            .collect();
        assert!(root.iter().all(|&r| r > 0.0));
        let scaled = |m: &[f64]| -> Vec<f64> {
            let per = |(i, &v): (usize, &f64)| v / (root[i / side] * root[i % side]);
            m.iter().enumerate().map(per).collect()
        };
        let norm = |m: &[f64]| m.iter().map(|x| x * x).sum::<f64>().sqrt();
        let apart = |ours: &[f64], theirs: &[f64]| {
            let (ours, theirs) = (scaled(ours), scaled(theirs));
            let diff: Vec<f64> = ours.iter().zip(&theirs).map(|(a, b)| a - b).collect();
            norm(&diff) / norm(&theirs)
        };
        let transposed = |m: &[f64]| -> Vec<f64> {
            (0..side * side)
                .map(|i| m[(i % side) * side + i / side])
                .collect()
        };
        let (whole, term) = (apart(&hessian, &products), apart(&block.scattered, &terms));
        let asymmetry = apart(&hessian, &transposed(&hessian));
        // The same over the entries where 1/Qp or 1/Qs takes part, the others zeroed.
        let speeds = 3 * n;
        let of_losses = |m: &[f64]| -> Vec<f64> {
            let keep = |i: usize| i / side >= speeds || i % side >= speeds;
            (m.iter().enumerate())
                .map(|(i, &v)| if keep(i) { v } else { 0.0 })
                .collect()
        };
        let for_q = apart(&of_losses(&hessian), &of_losses(&products));
        let term_for_q = apart(&of_losses(&block.scattered), &of_losses(&terms));
        println!(
            "the block with Q against the products: {whole:.1e}, their Born-against-adjoint \
             terms {term:.1e}; where 1/Q takes part {for_q:.1e} and {term_for_q:.1e}; the \
             block's asymmetry {asymmetry:.1e}, the products' {:.1e}; Gauss–Newton {:.1e} of \
             the Hessian apart",
            apart(&products, &transposed(&products)),
            apart(&block.gauss_newton, &hessian)
        );
        assert!(whole < 2e-6, "{whole}");
        assert!(term < 2e-6, "{term}");
        assert!(for_q < 2e-6, "{for_q}");
        assert!(term_for_q < 2e-6, "{term_for_q}");
        assert!(asymmetry < 2e-6, "{asymmetry}");
    }
}
