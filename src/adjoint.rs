//! The adjoint wavefield: residuals at the receivers, propagated backwards in time
//! (Tarantola 1984; Tromp, Tape & Liu 2005; Fichtner et al. 2006).
//!
//! The adjoint run is the forward solver itself, stepped from rest in reversed order, with each
//! residual entering through the transpose of the receiver that recorded it
//! ([`Solver::adjoint_op`]). That is the exact transpose of the discrete forward scheme, not
//! only of the wave equation, wherever the scheme is self-adjoint: everywhere outside the
//! absorbing layers. Why, in brief:
//!
//! One forward step n is v⁽ⁿ⁺½⁾ = v⁽ⁿ⁻½⁾ + B D σ⁽ⁿ⁾ + B f⁽ⁿ⁾, then σ⁽ⁿ⁺¹⁾ = σ⁽ⁿ⁾ + M D′ v⁽ⁿ⁺½⁾ + g⁽ⁿ⁾,
//! with B = dt/ρ, M = dt·C, and D′ = -W_σ⁻¹ Dᵀ W_v for the cell weights W (volume times the
//! cell's share, half on the free surface): the staggered derivatives are negative adjoints of
//! each other, which is also what makes the scheme conserve energy. Scaling each row by W B⁻¹
//! or W M⁻¹ makes the stepping symmetric except for the time differences, and transposing it
//! turns them round: the adjoint variables λ obey
//!
//! λv⁽ⁿ⁺½⁾ = λv⁽ⁿ⁺³ᐟ²⁾ - B D λσ⁽ⁿ⁺¹⁾ + B W_v⁻¹ rᵥ⁽ⁿ⁾,
//! λσ⁽ⁿ⁾ = λσ⁽ⁿ⁺¹⁾ - M D′ λv⁽ⁿ⁺½⁾ + M W_σ⁻¹ r_σ⁽ⁿ⁾,
//!
//! where r is the derivative of the misfit with respect to what the receivers read, Rᵀ times
//! the residuals. With ṽ = λv and σ̃ = -λσ this is the forward step again, taken backwards:
//! adjoint step m = N - 1 - n reads σ̃ at n + 1, writes ṽ at n + ½ and σ̃ at n, and injects a
//! velocity residual recorded after forward step n as a unit force (B W_v⁻¹ Rᵀ), and a pressure
//! residual, which the forward run read from σ⁽ⁿ⁺¹⁾, one step earlier as an isotropic stress
//! source (-M W_σ⁻¹ Rᵀ). A pressure sample from the last forward step is the adjoint run's
//! initial state.
//!
//! So after adjoint step m, the adjoint velocities pair with the forward velocities after
//! forward step n = N - 1 - m, at (n + ½)·dt, and the adjoint stresses (with their sign
//! flipped) with the forward stresses before it, at n·dt. The derivative of the misfit with
//! respect to a force f⁽ⁿ⁾ at a node is the adjoint velocity read there by the receiver's
//! operator after adjoint step m.
//!
//! In a medium that attenuates (`crate::attenuation`) the stresses' update is
//! σ⁽ⁿ⁺¹⁾ = σ⁽ⁿ⁾ + M R(D′ v⁽ⁿ⁺½⁾), R each modulus's relaxation: a filter over the strain rates
//! so far, the same at every step. The bulk and the shear modulus relax apart, so each R
//! commutes with its modulus, and the transpose is again the same step taken backwards, its
//! mechanisms' memory starting at rest and filtering the adjoint run's own strain rates:
//! λσ = -W ε̃ with ε̃ the adjoint strain before the relaxations, and σ̃ = M R(ε̃). A pressure
//! residual is a change of ε̃, so there it enters as a strain that the relaxations take
//! (`Solver::add_strain`) and not as a stress, and the gradient reads R(ε̃), which the run
//! keeps as it steps ([`Relaxed`]). On a free surface both runs fix ∂z vz so that σzz stays
//! zero through the memory, and the pair still transposes (`tests/physics.rs`).
//!
//! The absorbing layers are not self-adjoint in themselves: the CPML's memory variables and the
//! sponge transpose into something else. Seen from outside them, they nearly are: with the
//! source and receivers clear of the layers, the dot-product test in `tests/physics.rs` holds
//! to single-precision round-off (below 1e-7), as it does with rigid walls. A receiver inside
//! a layer breaks it by up to 1.4e-3, and so does, less, a velocity receiver on the first node
//! outside one, whose interpolation reaches into the layer
//! ([`Simulation::receivers_next_to_layers`]; docs/research-log.md).

use anyhow::{Result, bail, ensure};

use crate::medium::Medium;
use crate::receiver::Component;
use crate::simulation::Simulation;
use crate::solver::{Fields, PointOp, Relaxation, Relaxed, Solver, StrainOp};

/// A run of the adjoint wavefield for a forward [`Simulation`]'s receivers.
pub struct Adjoint {
    /// The solver, holding the adjoint wavefield.
    pub solver: Solver,
    /// Steps of the forward run, which the adjoint run retraces in reverse.
    pub steps: usize,
    record_every: usize,
    samples: usize,
    components: Vec<Component>,
    /// How each residual enters: component-major, like the receivers' traces.
    ops: Vec<Vec<PointOp>>,
    /// How each pressure residual enters a medium that attenuates, as a strain the
    /// relaxations take ([`Solver::add_strain`]); empty in an elastic one, where `ops` has
    /// them as stresses.
    strains: Vec<StrainOp>,
    residuals: Vec<Vec<f32>>,
    /// What the gradient needs of the relaxations in a medium that attenuates, where the run
    /// keeps it ([`Adjoint::keeping`], which alone sets it).
    relaxed: Option<Relaxed>,
}

impl Adjoint {
    /// Bytes its solver and residuals hold, and what it keeps of the relaxations.
    pub fn memory_bytes(&self) -> usize {
        self.solver.memory_bytes()
            + 4 * self.residuals.iter().map(Vec::len).sum::<usize>()
            + self.relaxed.as_ref().map_or(0, Relaxed::memory_bytes)
    }

    /// Sets up the adjoint run for `sim`'s receivers, at rest, with `residuals` in the layout
    /// of [`crate::receiver::Receivers::traces`]: one array per recorded component,
    /// (receivers, samples), each the derivative of the misfit with respect to that sample as
    /// the solver recorded it. For a misfit of un-warped traces (time dispersion removed),
    /// pass them through [`Simulation::recorded_residuals`] first.
    pub fn new(sim: &Simulation, residuals: Vec<Vec<f32>>) -> Result<Self> {
        Self::set_up(sim, residuals, false)
    }

    /// [`Adjoint::new`] in a medium that attenuates, keeping what a gradient needs of the
    /// relaxations ([`Relaxed`], [`Keeping::kept`]) from the run's start on.
    pub fn keeping(sim: &Simulation, residuals: Vec<Vec<f32>>) -> Result<Keeping> {
        Self::set_up(sim, residuals, true).map(Keeping)
    }

    /// The adjoint run a gradient takes in `sim`'s medium: [`Adjoint::new`] where it is
    /// elastic, [`Adjoint::keeping`] where it attenuates.
    pub fn in_medium(
        sim: &Simulation,
        residuals: Vec<Vec<f32>>,
    ) -> Result<Medium<Adjoint, Keeping>> {
        match sim.solver.medium() {
            Medium::Elastic(()) => Self::new(sim, residuals).map(Medium::Elastic),
            Medium::Lossy(_) => Self::keeping(sim, residuals).map(Medium::Lossy),
        }
    }

    fn set_up(sim: &Simulation, residuals: Vec<Vec<f32>>, keep: bool) -> Result<Self> {
        let r = &sim.receivers;
        ensure!(
            residuals.len() == r.components.len(),
            "{} residual arrays for {} recorded components",
            residuals.len(),
            r.components.len()
        );
        for (c, res) in r.components.iter().zip(&residuals) {
            ensure!(
                res.len() == r.points.len() * r.samples,
                "the {} residuals hold {} values; {} receivers × {} samples need {}",
                c.name(),
                res.len(),
                r.points.len(),
                r.samples,
                r.points.len() * r.samples
            );
        }
        let solver = sim.solver.at_rest();
        let relaxes = solver.relaxation().is_some();
        ensure!(
            relaxes || !keep,
            "only a medium that attenuates keeps its relaxed strain"
        );
        // In a medium that attenuates a pressure residual is a strain, not a stress.
        let ops = r
            .components
            .iter()
            .map(|&c| {
                let points = r.points.iter();
                if relaxes && c == Component::P {
                    points.map(|_| PointOp::default()).collect()
                } else {
                    points.map(|&p| solver.adjoint_op(c, p)).collect()
                }
            })
            .collect();
        let strains = if relaxes && r.components.contains(&Component::P) {
            r.points
                .iter()
                .map(|&p| solver.adjoint_strain_op(p))
                .collect()
        } else {
            Vec::new()
        };
        let relaxed = keep.then(|| Relaxed::zeros(solver.grid().padded_len()));
        let mut adjoint = Self {
            solver,
            steps: sim.steps,
            record_every: sim.record_every,
            samples: r.samples,
            components: r.components.clone(),
            ops,
            strains,
            residuals,
            relaxed,
        };
        // Stresses recorded after the last forward step have nothing after them to pass
        // through: they are where the adjoint run starts.
        if let Some(last) = adjoint.steps.checked_sub(1) {
            let (solver, at, relaxed) = adjoint.parts();
            at.inject(&mut solver.fields, last, true);
            at.strain(solver, relaxed, last);
            if solver.free_surface() {
                solver.mirror_stress();
            }
        }
        Ok(adjoint)
    }

    /// The forward step the wavefield now pairs with, if a step has been taken: its velocities
    /// are the adjoint of the forward velocities after forward step n, at (n + ½)·dt, and its
    /// stresses, with their sign flipped, the adjoint of the forward stresses at n·dt.
    pub fn forward_step(&self) -> Option<usize> {
        let m = self.solver.step.checked_sub(1)?;
        self.steps.checked_sub(m + 1)
    }

    /// The forward step the next step back pairs with, if one is left to take.
    pub(crate) fn pairing(&self) -> Option<usize> {
        self.steps.checked_sub(self.solver.step + 1)
    }

    /// Steps still to take.
    pub fn remaining(&self) -> usize {
        self.steps.saturating_sub(self.solver.step)
    }

    /// Takes the next step back.
    pub fn step(&mut self) {
        self.step_adding(|_| {}, |_| {});
    }

    /// Takes the next step back, `velocity` and `stress` adding sources of their own after
    /// the residuals: the scattering the change of a model makes in an adjoint run of its
    /// own (`crate::hessian`).
    pub(crate) fn step_adding(
        &mut self,
        velocity: impl FnOnce(&mut Fields),
        stress: impl FnOnce(&mut Fields),
    ) {
        self.step_velocity_adding(velocity);
        self.step_stress_adding(stress);
    }

    /// The first half of [`Adjoint::step_adding`]: the velocities, with their residuals.
    /// A gradient in a medium that attenuates correlates between the halves, when the
    /// velocities are the step's and what is kept of the strain ([`Relaxed`]) still the
    /// step before's.
    pub(crate) fn step_velocity_adding(&mut self, velocity: impl FnOnce(&mut Fields)) {
        assert!(self.remaining() > 0, "the adjoint run is over");
        let n = self.steps - 1 - self.solver.step;
        let (solver, at, _) = self.parts();
        solver.step_velocity_with(|f, _| {
            at.inject(f, n, false);
            velocity(f);
        });
    }

    /// The second half of [`Adjoint::step_adding`]: the stresses, with the pressure
    /// residuals; it counts the step.
    pub(crate) fn step_stress_adding(&mut self, stress: impl FnOnce(&mut Fields)) {
        let n = self.steps - 1 - self.solver.step;
        let (solver, at, relaxed) = self.parts();
        if solver.relaxation().is_none() {
            return solver.step_stress_with(|f, _| {
                if let Some(earlier) = n.checked_sub(1) {
                    at.inject(f, earlier, true);
                }
                stress(f);
            });
        }
        solver.step_stress_keeping(relaxed, None, |solver, relaxed, _| {
            if let Some(earlier) = n.checked_sub(1) {
                at.inject(&mut solver.fields, earlier, true);
                at.strain(solver, relaxed, earlier);
            }
            stress(&mut solver.fields);
        });
    }

    /// What the run injects, as a GPU takes it (crate::cuda): the operators of the velocity
    /// residuals, which enter with the velocities, then those of the pressure residuals, which
    /// enter with the stresses, each in the order [`Adjoint::step`] adds them; and for each
    /// step, a row of their values, zero where nothing enters (a zero adds nothing).
    #[cfg(unix)]
    pub(crate) fn injections(&self) -> ([Vec<&PointOp>; 2], Vec<f32>) {
        let mut ops: [Vec<&PointOp>; 2] = [Vec::new(), Vec::new()];
        // Which residual array and receiver each column takes.
        let mut columns: [Vec<(usize, usize)>; 2] = [Vec::new(), Vec::new()];
        for stress in [false, true] {
            for (c, (&component, of)) in self.components.iter().zip(&self.ops).enumerate() {
                if (component == Component::P) != stress {
                    continue;
                }
                for (r, op) in of.iter().enumerate() {
                    ops[stress as usize].push(op);
                    columns[stress as usize].push((c, r));
                }
            }
        }
        let sample = |n: usize| {
            (n.is_multiple_of(self.record_every) && n / self.record_every < self.samples)
                .then_some(n / self.record_every)
        };
        let width = columns[0].len() + columns[1].len();
        let mut values = vec![0.0f32; self.steps * width];
        for (m, row) in values.chunks_mut(width.max(1)).enumerate().take(self.steps) {
            let n = self.steps - 1 - m;
            // Velocities recorded after forward step n; pressure after step n - 1.
            let at = [Some(n).and_then(sample), n.checked_sub(1).and_then(sample)];
            let cells = row.iter_mut();
            for ((&(c, r), at), cell) in (columns[0].iter().map(|x| (x, at[0])))
                .chain(columns[1].iter().map(|x| (x, at[1])))
                .zip(cells)
            {
                if let Some(s) = at {
                    *cell = self.residuals[c][r * self.samples + s];
                }
            }
        }
        (ops, values)
    }

    /// How each receiver's pressure residual enters a medium that attenuates, as a strain
    /// ([`Solver::add_strain`]): beside the pressure residuals' columns of
    /// [`Adjoint::injections`], whose operators are then empty. None in an elastic medium.
    #[cfg(unix)]
    pub(crate) fn strains(&self) -> &[StrainOp] {
        &self.strains
    }

    /// Adds to the stresses the run starts from, before its first step, and mirrors them
    /// again across a free surface.
    pub(crate) fn add_to_start(&mut self, add: impl FnOnce(&mut Fields)) {
        assert_eq!(self.solver.step, 0, "the adjoint run has started");
        add(&mut self.solver.fields);
        if self.solver.free_surface() {
            self.solver.mirror_stress();
        }
    }

    /// The solver, the residuals borrowed apart from it, and what is kept of the
    /// relaxations.
    fn parts(&mut self) -> (&mut Solver, Samples<'_>, Option<&mut Relaxed>) {
        let Self {
            solver,
            record_every,
            samples,
            components,
            ops,
            strains,
            residuals,
            relaxed,
            ..
        } = self;
        let at = Samples {
            record_every: *record_every,
            samples: *samples,
            components,
            ops,
            strains,
            residuals,
        };
        (solver, at, relaxed.as_mut())
    }

    /// Takes every remaining step, calling `after` with the forward step the wavefield then
    /// pairs with ([`Adjoint::forward_step`]) and the solver.
    pub fn run(&mut self, mut after: impl FnMut(usize, &Solver)) -> Result<()> {
        while self.remaining() > 0 {
            self.step();
            let n = self.forward_step().expect("a step was taken");
            if self.solver.step.is_multiple_of(100) || n == 0 {
                let peak = self.solver.peak_velocity();
                if !peak.is_finite() {
                    bail!("the adjoint wavefield blew up by step {}", self.solver.step);
                }
            }
            after(n, &self.solver);
        }
        Ok(())
    }
}

/// An adjoint run in a medium that attenuates that keeps what its relaxations make of its
/// strain, from its start on ([`Adjoint::keeping`]): what a gradient's correlations read
/// there in the adjoint strain's place. It steps as an [`Adjoint`] does, keeping as it goes.
pub struct Keeping(Adjoint);

impl Keeping {
    /// What the run's relaxations have made of its strain so far.
    pub fn kept(&self) -> &Relaxed {
        // Only `Adjoint::keeping` makes one, and it sets the run keeping.
        self.0.relaxed.as_ref().expect("a run made keeping keeps")
    }

    pub(crate) fn kept_mut(&mut self) -> &mut Relaxed {
        self.0.relaxed.as_mut().expect("a run made keeping keeps")
    }

    /// How its solver's moduli relax.
    pub fn relaxation(&self) -> &Relaxation {
        // `Adjoint::keeping` refuses a medium that doesn't attenuate.
        (self.0.solver.relaxation()).expect("a run that keeps relaxes")
    }

    /// [`Adjoint::step_stress_adding`], `scatter` given the solver and what the run keeps of
    /// its relaxations after the residuals have entered: what a change of the model scatters
    /// there changes both (`crate::hessian`).
    pub(crate) fn step_stress_scattering(
        &mut self,
        scatter: impl FnOnce(&mut Solver, &mut Relaxed),
    ) {
        let n = self.steps - 1 - self.solver.step;
        let (solver, at, relaxed) = self.0.parts();
        solver.step_stress_keeping(relaxed, None, |solver, relaxed, _| {
            let relaxed = relaxed.expect("a run made keeping keeps");
            if let Some(earlier) = n.checked_sub(1) {
                at.inject(&mut solver.fields, earlier, true);
                at.strain(solver, Some(&mut *relaxed), earlier);
            }
            scatter(solver, relaxed);
        });
    }

    /// [`Adjoint::add_to_start`], `add` given the solver and what the run keeps of its
    /// relaxations ([`Keeping::step_stress_scattering`]).
    pub(crate) fn scatter_to_start(&mut self, add: impl FnOnce(&mut Solver, &mut Relaxed)) {
        let run = &mut self.0;
        assert_eq!(run.solver.step, 0, "the adjoint run has started");
        add(
            &mut run.solver,
            run.relaxed.as_mut().expect("a run made keeping keeps"),
        );
        if run.solver.free_surface() {
            run.solver.mirror_stress();
        }
    }
}

impl std::ops::Deref for Keeping {
    type Target = Adjoint;

    fn deref(&self) -> &Adjoint {
        &self.0
    }
}

impl std::ops::DerefMut for Keeping {
    fn deref_mut(&mut self) -> &mut Adjoint {
        &mut self.0
    }
}

impl Medium<Adjoint, Keeping> {
    /// The run, whichever the medium.
    pub fn run(&self) -> &Adjoint {
        match self {
            Medium::Elastic(run) => run,
            Medium::Lossy(run) => run,
        }
    }
}

/// The residuals, borrowed apart from the solver so they can be injected during its step.
struct Samples<'a> {
    record_every: usize,
    samples: usize,
    components: &'a [Component],
    ops: &'a [Vec<PointOp>],
    strains: &'a [StrainOp],
    residuals: &'a [Vec<f32>],
}

impl Samples<'_> {
    /// Adds the residuals of the samples recorded after forward step `n`, if it recorded any:
    /// those of the stress components (`stress`) or of the velocity components.
    fn inject(&self, fields: &mut Fields, n: usize, stress: bool) {
        if !n.is_multiple_of(self.record_every) {
            return;
        }
        let s = n / self.record_every;
        if s >= self.samples {
            return;
        }
        for ((&c, ops), res) in self.components.iter().zip(self.ops).zip(self.residuals) {
            if (c == Component::P) != stress {
                continue;
            }
            for (r, op) in ops.iter().enumerate() {
                let value = res[r * self.samples + s];
                if value != 0.0 {
                    op.inject(fields, value);
                }
            }
        }
    }

    /// Adds the pressure residuals of the samples recorded after forward step `n`, if it
    /// recorded any, to a medium that attenuates, as strains ([`Solver::add_strain`]).
    fn strain(&self, solver: &mut Solver, mut relaxed: Option<&mut Relaxed>, n: usize) {
        if self.strains.is_empty() || !n.is_multiple_of(self.record_every) {
            return;
        }
        let s = n / self.record_every;
        if s >= self.samples {
            return;
        }
        for (&c, res) in self.components.iter().zip(self.residuals) {
            if c != Component::P {
                continue;
            }
            for (r, op) in self.strains.iter().enumerate() {
                let value = res[r * self.samples + s];
                if value != 0.0 {
                    solver.add_strain(op, value, relaxed.as_deref_mut());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    use crate::config::Config;
    use crate::solver::Field;
    use crate::source::{Mechanism, Source, Wavelet};

    const BASE: &str = r#"
        [grid]
        points = [24, 22, 20]
        spacing = 10.0
        [time]
        duration = 0.02
        [boundary]
        pml_width = 0
        [[model.layer]]
        top = 0.0
        vp = 2000.0
        vs = 1000.0
        rho = 2000.0
        [[source]]
        position = [100.0, 100.0, 100.0]
        force = [0.0, 0.0, 1.0]
        wavelet = { kind = "ricker", frequency = 20.0 }
        [receivers]
        components = ["vx", "vz", "p"]
        [[receivers.point]]
        position = [120.0, 110.0, 90.0]
        [[receivers.point]]
        position = [80.0, 100.0, 0.0]
    "#;

    fn setup(text: &str) -> Simulation {
        Simulation::new(&Config::from_toml(text).unwrap(), Path::new(".")).unwrap()
    }

    fn zeros(sim: &Simulation) -> Vec<Vec<f32>> {
        let r = &sim.receivers;
        vec![vec![0.0; r.points.len() * r.samples]; r.components.len()]
    }

    /// In a medium that attenuates, what the adjoint run keeps of its strain is what its
    /// stresses come from: each stress is its modulus times the strain as the relaxations
    /// left it, the pressure residuals' strains included, on the free surface too, where
    /// σzz = κ Θ − 2μ (X + Y) = 0. The two are summed apart, a step at a time, so they agree
    /// to round-off only: 2.2e-6 of the largest stress here, at the node a pressure residual
    /// enters at every step.
    #[test]
    fn what_is_kept_of_the_strain_is_what_the_stresses_come_from() {
        let text = BASE
            .replace("duration = 0.02", "duration = 0.1")
            .replace("rho = 2000.0", "rho = 2000.0\nqp = 60.0\nqs = 25.0")
            + "[attenuation]\nband = [1.0, 60.0]\n";
        let sim = setup(&text);
        assert!(sim.solver.relaxation().is_some() && sim.solver.free_surface());
        // Residuals in every component at every sample, of the same size once through their
        // operators: pressure is about 10⁶ times velocity.
        let mut residuals = zeros(&sim);
        for (c, res) in residuals.iter_mut().enumerate() {
            for (i, r) in res.iter_mut().enumerate() {
                let scale = if c == 2 { 1e-6 } else { 1.0 };
                *r = scale * (((7 * i + 3 * c) % 11) as f32 - 5.0);
            }
        }
        assert!(Adjoint::keeping(&setup(BASE), zeros(&sim)).is_err());
        let mut adjoint = Adjoint::keeping(&sim, residuals).unwrap();
        adjoint.run(|_, _| {}).unwrap();
        let (s, kept) = (&adjoint.solver, adjoint.kept());
        let (g, m, f) = (s.grid(), s.material(), &s.fields);
        let [nx, ny, nz] = g.n;
        let peak = |v: &[f32]| v.iter().fold(0.0f32, |a, x| a.max(x.abs()));
        let scale = peak(&f.sxx).max(peak(&f.sxy));
        assert!(scale > 0.0 && kept.loss.iter().all(|l| peak(l) > 0.0));
        let mut worst = 0.0f32;
        for k in 0..nz {
            for j in 0..ny {
                for i in 0..nx {
                    let p = g.idx(i, j, k);
                    let two_mu = m.l2m[p] - m.lam[p];
                    let kappa = two_mu / 3.0 + m.lam[p];
                    let [t, x, y, xy, xz, yz] = std::array::from_fn(|c| kept.strain[c][p]);
                    for (stress, made) in [
                        (f.sxx[p], kappa * t + two_mu * x),
                        (f.syy[p], kappa * t + two_mu * y),
                        (f.szz[p], kappa * t - two_mu * (x + y)),
                        (f.sxy[p], m.mxy[p] * xy),
                        (f.sxz[p], m.mxz[p] * xz),
                        (f.syz[p], m.myz[p] * yz),
                    ] {
                        worst = worst.max((stress - made).abs() / scale);
                    }
                }
            }
        }
        assert!(worst < 1e-5, "{worst}");
    }

    #[test]
    fn rejects_residuals_that_do_not_fit_the_receivers() {
        let sim = setup(BASE);
        let mut res = zeros(&sim);
        res.pop();
        assert!(Adjoint::new(&sim, res).is_err());
        let mut res = zeros(&sim);
        res[1].push(0.0);
        let e = format!("{:#}", Adjoint::new(&sim, res).err().unwrap());
        assert!(e.contains("vz residuals"), "{e}");
    }

    #[test]
    fn a_velocity_residual_is_a_unit_force() {
        let sim = setup(BASE);
        let wavelet = Wavelet::Ricker { f0: 1.0, t0: 0.0 };
        for (c, f) in [
            (Component::Vx, [1.0, 0.0, 0.0]),
            (Component::Vz, [0.0, 0.0, 1.0]),
        ] {
            for node in [[12, 11, 9], [8, 10, 0]] {
                let force = Source::new(&sim.solver, node, Mechanism::Force(f), wavelet).op;
                let op = sim.solver.adjoint_op(c, node);
                assert_eq!(op.terms.len(), force.terms.len());
                for (a, b) in op.terms.iter().zip(&force.terms) {
                    assert_eq!((a.0, a.1), (b.0, b.1));
                    assert!((a.2 - b.2).abs() <= 1e-6 * b.2.abs(), "{c:?} at {node:?}");
                }
            }
        }
    }

    /// Below the surface a pressure residual loads the normal stresses with dt·K/V; on it, σxx
    /// and σyy with the plane-stress modulus over half a cell, and σzz, which stays zero, not.
    #[test]
    fn a_pressure_residual_is_an_isotropic_stress_source() {
        let sim = setup(BASE);
        let s = &sim.solver;
        let (dt, volume) = (s.dt(), 1000.0);
        let (l2m, lam) = (8e9, 4e9);
        let close = |a: f32, b: f64| ((a as f64 - b) / b).abs() < 1e-6;
        let op = s.adjoint_op(Component::P, [12, 11, 9]);
        let k = lam + 2.0 * 2e9 / 3.0;
        assert_eq!(op.terms.len(), 3);
        assert!(
            op.terms.iter().all(|t| close(t.2, dt * k / volume)),
            "{op:?}"
        );
        let op = s.adjoint_op(Component::P, [8, 10, 0]);
        let q = lam * lam / l2m;
        let horizontal = (l2m - q) + (lam - q);
        assert_eq!(
            op.terms.iter().map(|t| t.0).collect::<Vec<_>>(),
            vec![Field::Sxx, Field::Syy]
        );
        assert!(
            op.terms
                .iter()
                .all(|t| close(t.2, dt * horizontal / (3.0 * 0.5 * volume))),
            "{op:?}"
        );
    }

    /// Adjoint steps taken when the residual of sample `s` of component `c` has entered, 0 if
    /// it is the initial state.
    fn entered(sim: &Simulation, c: usize, s: usize) -> usize {
        let mut res = zeros(sim);
        res[c][s] = 1.0;
        let mut adjoint = Adjoint::new(sim, res).unwrap();
        let quiet = |f: &Fields| {
            [Field::Vx, Field::Vz, Field::Sxx]
                .iter()
                .all(|&k| f.get(k).iter().all(|&x| x == 0.0))
        };
        while quiet(&adjoint.solver.fields) {
            adjoint.step();
        }
        adjoint.solver.step
    }

    /// A velocity sample from forward step n enters during adjoint step N - 1 - n; a pressure
    /// sample, read from the stresses after step n, one adjoint step earlier, so one from the
    /// last forward step is the initial state.
    #[test]
    fn residuals_enter_in_reverse_order() {
        for every in [1, 3] {
            let sim = setup(&format!("{BASE}\n[output]\nrecord_every = {every}"));
            let steps = sim.steps;
            for s in [0, 1, sim.receivers.samples - 1] {
                let n = every * s;
                // Components: vx, vz, p.
                assert_eq!(
                    entered(&sim, 0, s),
                    steps - n,
                    "vx sample {s}, every {every}"
                );
                assert_eq!(
                    entered(&sim, 2, s),
                    steps - 1 - n,
                    "p sample {s}, every {every}"
                );
            }
        }
    }

    #[test]
    fn pairs_each_step_with_the_forward_step_it_retraces() {
        let sim = setup(BASE);
        let mut adjoint = Adjoint::new(&sim, zeros(&sim)).unwrap();
        assert_eq!(adjoint.forward_step(), None);
        let mut seen = Vec::new();
        adjoint.run(|n, _| seen.push(n)).unwrap();
        let want: Vec<usize> = (0..sim.steps).rev().collect();
        assert_eq!(seen, want);
        assert_eq!(adjoint.remaining(), 0);
    }
}
