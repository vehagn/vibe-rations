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

use anyhow::{Result, bail, ensure};

use rayon::prelude::*;

use crate::adjoint::Adjoint;
use crate::born::{Change, MaterialChange, Scattering, add_stress_at, add_velocity_at, unwarped};
use crate::gradient::{
    Gradient, PressureResiduals, Sums, checkpoint_interval, correlate, correlate_at, to_nodes,
    velocities,
};
use crate::grid::Grid;
use crate::model::Model;
use crate::receiver::Receivers;
use crate::replay;
use crate::simulation::Simulation;
use crate::solver::{Solver, State};

/// What a Hessian product found.
pub struct Product {
    /// The gradient, as [`crate::gradient::gradient`] gives it with the same checkpoints.
    pub gradient: Gradient,
    /// H δm: the change of the gradient, in ρ, λ and μ, for the change of the model.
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
    sim.solver.refuse_attenuation("the Hessian")?;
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
    let [sums, born_sums, changed_sums] = &c.sums;
    Ok(Product::new(
        &sim.solver,
        change,
        [sums, born_sums, changed_sums],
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
        let six = || std::array::from_fn::<_, 6, _>(|_| vec![0.0f32; len]);
        let c = ProductCorrelator {
            scattering,
            adjoints,
            strain: six(),
            born_strain: six(),
            adjoint_step: six(),
            ahead: std::array::from_fn(|_| vec![0.0f32; len]),
            sums: std::array::from_fn(|_| vec![[0.0; 8]; len]),
            unused: vec![0.0f64; g.interior_len()],
            watch,
        };
        let a = &c.adjoints;
        let fixed = sim.memory_bytes()
            + c.scattering.memory_bytes()
            + a.adjoint.memory_bytes()
            + a.changed.memory_bytes()
            + a.pressure.memory_bytes()
            + a.changed_pressure.memory_bytes()
            + 3 * std::mem::size_of_val(c.sums[0].as_slice())
            + std::mem::size_of_val(c.unused.as_slice())
            + 4 * len * (5 * 6 + 3)
            + held;
        Self {
            c,
            segment: Vec::with_capacity(every + 1),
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
        Ok(())
    }

    fn replay(&mut self, sim: &mut Simulation, slot: usize) -> Result<()> {
        debug_assert_eq!(slot, self.segment.len());
        self.c.scattering.advance(sim, false);
        self.keep(sim);
        let len = sim.solver.grid().padded_len();
        self.peak = self.peak.max(self.fixed + 4 * 6 * len * self.segment.len());
        Ok(())
    }

    fn step_back(&mut self, sim: &Simulation, n: usize, before: usize) -> Result<()> {
        let [before, after] = [before, before + 1].map(|i| {
            self.segment[i]
                .each_ref()
                .map(|v| v.each_ref().map(Vec::as_slice))
        });
        replay::product_step(&mut self.c, &sim.solver, n, before, after)
    }

    fn finite(&mut self) -> Result<bool> {
        let a = &self.c.adjoints;
        Ok(a.adjoint.solver.peak_velocity().is_finite()
            && a.changed.solver.peak_velocity().is_finite())
    }
}

/// The adjoint runs of a Hessian product on the CPU and what they are correlated into.
struct ProductCorrelator<W> {
    /// The Born run, and the material's change it scatters off.
    scattering: Scattering,
    adjoints: Adjoints,
    /// The forward and Born strain rates, and ε̃⁽ⁿ⁾ - ε̃⁽ⁿ⁺¹⁾.
    strain: [Vec<f32>; 6],
    born_strain: [Vec<f32>; 6],
    adjoint_step: [Vec<f32>; 6],
    /// The adjoint velocities before the step under way.
    ahead: [Vec<f32>; 3],
    /// S(u, ũ), S(δu, ũ) and S(u, δũ).
    sums: [Sums; 3],
    /// The illumination, which a product doesn't use.
    unused: Vec<f64>,
    watch: W,
}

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
        Ok(())
    }

    fn adjoint_step(&mut self) -> Result<Option<usize>> {
        let adjoint = &mut self.adjoints.adjoint;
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
        let a = &self.adjoints;
        forward.strain_rate(a.adjoint.solver.fields.velocities(), &mut self.adjoint_step);
        a.pressure.add(&mut self.adjoint_step, n);
        Ok(())
    }

    fn changed_step(&mut self, forward: &Solver) -> Result<()> {
        let Adjoints {
            adjoint, changed, ..
        } = &mut self.adjoints;
        let (material, ahead, step) = (&self.scattering.material, &self.ahead, &self.adjoint_step);
        let back = adjoint.solver.fields.velocities();
        changed.step_adding(
            |f| material.add_velocity(f, ahead, back),
            |f| material.add_stress(forward, f, step),
        );
        Ok(())
    }

    fn show(&mut self, n: usize) {
        let a = &self.adjoints;
        (self.watch)(Wavefield::Adjoint, n, &a.adjoint.solver);
        (self.watch)(Wavefield::ChangedAdjoint, n, &a.changed.solver);
    }

    fn correlate(
        &mut self,
        forward: &Solver,
        term: replay::Term,
        [before, born_before]: Self::Velocities<'_>,
        [after, born_after]: Self::Velocities<'_>,
    ) -> Result<()> {
        let a = &self.adjoints;
        let [sums, born_sums, changed_sums] = &mut self.sums;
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
        let a = &mut self.adjoints;
        let (on, strain, pressure) = match run {
            replay::Adjoint::Adjoint => (&a.adjoint, &mut a.adjoint_strain, &a.pressure),
            replay::Adjoint::Changed => (
                &a.changed,
                &mut a.changed_adjoint_strain,
                &a.changed_pressure,
            ),
        };
        on.solver
            .add_strain_rate(on.solver.fields.velocities(), strain);
        pressure.add(strain, n);
        Ok(())
    }
}

/// The adjoint runs of a Hessian product, at their start ([`hessian_product`]'s): the
/// pressure residuals and their change, the adjoint run and its change, and the adjoint
/// strains ε̃ᴺ and δε̃ᴺ they start from, the changed run starting with δM ε̃ᴺ besides its own
/// residuals.
pub(crate) struct Adjoints {
    pub(crate) pressure: PressureResiduals,
    pub(crate) changed_pressure: PressureResiduals,
    pub(crate) adjoint: Adjoint,
    pub(crate) changed: Adjoint,
    pub(crate) adjoint_strain: [Vec<f32>; 6],
    pub(crate) changed_adjoint_strain: [Vec<f32>; 6],
}

impl Adjoints {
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
        let adjoint = Adjoint::new(sim, residuals)?;
        let mut changed = Adjoint::new(sim, changes)?;
        let len = sim.solver.grid().padded_len();
        let six = || std::array::from_fn::<_, 6, _>(|_| vec![0.0f32; len]);
        let (mut adjoint_strain, mut changed_adjoint_strain) = (six(), six());
        pressure.add(&mut adjoint_strain, sim.steps);
        changed_pressure.add(&mut changed_adjoint_strain, sim.steps);
        let forward = &sim.solver;
        changed.add_to_start(|f| material.add_stress(forward, f, &adjoint_strain));
        Ok(Self {
            pressure,
            changed_pressure,
            adjoint,
            changed,
            adjoint_strain,
            changed_adjoint_strain,
        })
    }
}

impl Product {
    /// From the sums S(u, ũ), S(δu, ũ) and S(u, δũ) of a run of `s` and the model change
    /// `change`: [`to_nodes`] of each, and δT S(u, ũ).
    pub(crate) fn new(
        s: &Solver,
        change: &Change,
        [sums, born_sums, changed_sums]: [&Sums; 3],
        misfit: f64,
        memory_bytes: usize,
    ) -> Self {
        let gradient = to_nodes(s, sums);
        let terms = [to_nodes(s, born_sums), to_nodes(s, changed_sums)];
        let [scattered, changed] = &terms;
        let add = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x + y).collect();
        let mut product = Gradient {
            rho: add(&changed.rho, &scattered.rho),
            lambda: add(&changed.lambda, &scattered.lambda),
            mu: add(&changed.mu, &scattered.mu),
        };
        add_factors_change(s, sums, change, &mut product);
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

/// The Hessian between a set of nodes, entry by entry, in ρ, λ and μ ([`hessian_block`]).
///
/// Each matrix is 3n × 3n for n nodes, row-major, a parameter's nodes together: the entry
/// of parameter p (ρ, λ, μ: 0, 1, 2) at the a-th node against parameter q at the b-th is at
/// `(p * n + a) * 3 * n + q * n + b`.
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
    pub factors: Vec<f64>,
    /// The most memory held at once, counted from its arrays: the gradient run's, or the
    /// Born runs under way with every column's traces.
    pub memory_bytes: usize,
}

impl Block {
    /// The matrices' side: three parameters at each node.
    pub fn side(&self) -> usize {
        3 * self.nodes.len()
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

    /// The Hessian between the nodes, in ρ, λ and μ.
    pub fn hessian(&self) -> Vec<f64> {
        let mut h = self.second_order();
        h.iter_mut()
            .zip(&self.gauss_newton)
            .for_each(|(h, g)| *h += g);
        h
    }

    /// `matrix`, between the nodes in ρ, λ and μ, taken to vp, vs and ρ (0, 1, 2, as
    /// [`Gradient::velocities`] orders them) at the nodes of `model`: CᵀMC, with C the
    /// derivative of ρ, λ = ρ(vp² - 2vs²) and μ = ρ vs² in vp, vs and ρ at each node.
    pub fn in_velocities(&self, model: &Model, matrix: &[f64]) -> Vec<f64> {
        let n = self.nodes.len();
        let side = 3 * n;
        let jacobians: Vec<[[f64; 3]; 3]> = self
            .nodes
            .iter()
            .map(|&i| {
                let (a, b, r) = (model.vp[i] as f64, model.vs[i] as f64, model.rho[i] as f64);
                [
                    [0.0, 0.0, 1.0],
                    [2.0 * r * a, -4.0 * r * b, a * a - 2.0 * b * b],
                    [0.0, 2.0 * r * b, b * b],
                ]
            })
            .collect();
        let mut out = vec![0.0; side * side];
        for (i, out) in out.iter_mut().enumerate() {
            let (row, column) = (i / side, i % side);
            let (v, a, w, b) = (row / n, row % n, column / n, column % n);
            for p in 0..3 {
                for q in 0..3 {
                    *out += jacobians[a][p][v]
                        * matrix[(p * n + a) * side + q * n + b]
                        * jacobians[b][q][w];
                }
            }
        }
        out
    }

    /// [`Block::jacobian`] for unit changes of vp, vs and ρ (the columns in that order, a
    /// parameter's nodes together) at the nodes of `model`: J C.
    pub fn jacobian_in_velocities(&self, model: &Model) -> Vec<Vec<Vec<f32>>> {
        let n = self.nodes.len();
        (0..3 * n)
            .map(|column| {
                let (v, b) = (column / n, column % n);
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
        let side = 3 * n;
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
    /// T S(δu, ũ) and δT S(u, ũ) at the nodes: ρ, λ, μ, a parameter's nodes together.
    scattered: Vec<f64>,
    factors: Vec<f64>,
}

/// The Hessian's entries between the nodes `nodes` (interior indices, each once), in ρ, λ and
/// μ, from one forward and one adjoint run of `sim` (fresh, at step 0) and one Born run per
/// node and parameter (the module's text): the gradient run of
/// [`crate::gradient::gradient`] with checkpoints every `checkpoint_every` steps, keeping
/// both wavefields' values at the positions around the nodes for every step (36 bytes per
/// position and step), then the Born runs, `at_once` of them side by side (1 unless the grid
/// is too small to keep the threads busy; each holds a solver of its own). `adjoint_source`
/// and `curvature` are [`hessian_product`]'s; `curvature` is called once per column.
///
/// Exact as the products are, where the gradient is: nodes inside the absorbing layers, or
/// near enough for their positions to lie there, get entries that mean nothing.
pub fn hessian_block(
    sim: &mut Simulation,
    nodes: &[usize],
    adjoint_source: impl FnOnce(&Receivers) -> Result<(f64, Vec<Vec<f32>>)>,
    curvature: impl Fn(&[Vec<f32>]) -> Result<Vec<Vec<f32>>>,
    checkpoint_every: Option<usize>,
    at_once: usize,
) -> Result<Block> {
    sim.solver.refuse_attenuation("the Hessian")?;
    let steps = sim.steps;
    let every = checkpoint_interval(steps, checkpoint_every, sim.solver.mechanisms());
    let g = sim.solver.grid();
    let len = g.padded_len();
    let interior = g.interior_len();
    let points = positions_of(&g, nodes)?;
    let np = points.len();

    // The gradient run, as `gradient_with` replays it from checkpoints, keeping the values
    // at the positions.
    let crate::gradient::Replayed {
        run,
        sums,
        kept: [forward_kept, adjoint_kept],
    } = crate::gradient::replay(sim, adjoint_source, every, &points)?;
    let kept = std::mem::size_of_val(forward_kept.as_slice())
        + std::mem::size_of_val(adjoint_kept.as_slice());
    let (gradient, misfit, peak_bytes) = (run.gradient, run.misfit, run.memory_bytes);

    // The Born runs: per column the solver's step on δv, δσ with the kept forward values as
    // its sources, correlated with the kept adjoint values where they were kept.
    let n = nodes.len();
    let side = 3 * n;
    let sim = &*sim;
    let forward = &sim.solver;
    let plane = g.plane_len();
    let run = |column: usize| -> Result<Column> {
        let (scale, change) = column_change(forward, nodes, column);
        let Some(material) = MaterialChange::new(forward, &change).at(&points) else {
            bail!("a node's change moves the material beyond the positions kept");
        };
        let mut solver = forward.at_rest();
        let r = &sim.receivers;
        let mut receivers =
            Receivers::new(&solver, r.points.clone(), r.components.clone(), r.samples);
        let mut born_sums: Sums = vec![[0.0; 8]; len];
        let mut before = vec![[0.0f32; 3]; np];
        for step in 0..steps {
            let kept = &forward_kept[step * np..(step + 1) * np];
            let v = solver.fields.velocities();
            for (b, &p) in before.iter_mut().zip(&points) {
                *b = [v[0][p], v[1][p], v[2][p]];
            }
            solver.step_with(
                |f, _| add_velocity_at(f, &points, &material, kept),
                |f, _| add_stress_at(forward, f, &points, &material, kept),
            );
            if step.is_multiple_of(sim.record_every) {
                receivers.record(&solver);
            }
            let v = solver.fields.velocities();
            let adjoint = &adjoint_kept[step * np..(step + 1) * np];
            for ((&p, a), b) in points.iter().zip(adjoint).zip(&before) {
                let k = p / plane - g.halo;
                correlate_at(
                    forward,
                    k,
                    &mut born_sums[p],
                    a,
                    forward.strain_rate_at(v, p, k),
                    std::array::from_fn(|c| v[c][p] - b[c]),
                );
            }
        }
        ensure!(
            solver.peak_velocity().is_finite(),
            "a Born wavefield blew up"
        );
        let traces = unwarped(sim, &receivers);
        Ok(Column::new(
            forward, nodes, &sums, &change, scale, &born_sums, traces,
        ))
    };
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

    let (mut block, traces) = Block::assemble(nodes, gradient, misfit, columns, curvature)?;
    // A Born run under way: its solver, the material's change and the sums, the change and
    // two kernels at the nodes.
    let born = forward.memory_bytes() + 4 * len * 8 + 64 * len + 8 * interior * 9;
    let second = sim.memory_bytes()
        + std::mem::size_of_val(sums.as_slice())
        + kept
        + at_once * born
        + 2 * traces
        + 3 * 8 * side * side;
    block.memory_bytes = peak_bytes.max(second);
    Ok(block)
}

/// The change [`hessian_block`] makes for its column `column` (a parameter's nodes together):
/// its parameter at its node changed by the size of the node's own value, for a Born
/// wavefield about the forward one's size in single precision; and that size.
pub(crate) fn column_change(forward: &Solver, nodes: &[usize], column: usize) -> (f64, Change) {
    let n = nodes.len();
    let interior = forward.grid().interior_len();
    let (parameter, node) = (column / n, nodes[column % n]);
    let model = forward.model();
    let (rho, vp) = (model.rho[node] as f64, model.vp[node] as f64);
    let scale = if parameter == 0 { rho } else { rho * vp * vp };
    let mut change = Change {
        rho: vec![0.0; interior],
        lambda: vec![0.0; interior],
        mu: vec![0.0; interior],
    };
    [&mut change.rho, &mut change.lambda, &mut change.mu][parameter][node] = scale;
    (scale, change)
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
        let side = 3 * nodes.len();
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
}
