//! The checkpointed replay that a gradient run and a Hessian product share, and the order of
//! each step back, written once for the CPU's solver and a device's kernels
//! ([`crate::cuda`]), which must give the same bits.
//!
//! On the way forward the runs keep their state at the start of every segment of `every`
//! steps ([`run_forward`]). On the way back each segment is replayed from its checkpoint, its
//! velocities kept a step at a time, and the adjoint runs step back through it, each step
//! paired with the forward step it undoes ([`run_back`]). What a step back does, and in what
//! order, is [`gradient_step`]'s and [`product_step`]'s; a backend ([`Correlate`],
//! [`ProductCorrelate`]) only does each operation, on its own arrays.

use anyhow::{Result, bail, ensure};

use crate::simulation::Simulation;

/// The forward runs of a replay on their way forward: the forward run, or it and a Born run
/// beside it, on the CPU or a device.
pub(crate) trait Forward {
    /// The runs' states at a segment's start.
    type Checkpoint;
    /// The runs, as the message names them when one blows up.
    const WAVEFIELDS: &'static str;
    /// The runs' states now.
    fn checkpoint(&mut self, sim: &Simulation) -> Result<Self::Checkpoint>;
    /// Takes forward step `n`, recording the receivers if it is one to record.
    fn advance(&mut self, sim: &mut Simulation, n: usize) -> Result<()>;
    /// Whether every run's velocities are finite.
    fn finite(&mut self, sim: &Simulation) -> Result<bool>;
}

/// Runs `runs` forward from rest over `sim`'s steps, keeping their states at the start of
/// every `every` steps.
pub(crate) fn run_forward<F: Forward>(
    sim: &mut Simulation,
    runs: &mut F,
    every: usize,
) -> Result<Vec<F::Checkpoint>> {
    let steps = sim.steps;
    let mut checkpoints = Vec::with_capacity(steps.div_ceil(every));
    for n in 0..steps {
        if n.is_multiple_of(every) {
            checkpoints.push(runs.checkpoint(sim)?);
        }
        runs.advance(sim, n)?;
        if (n.is_multiple_of(100) || n + 1 == steps) && !runs.finite(sim)? {
            bail!("the {} wavefield blew up by step {}", F::WAVEFIELDS, n + 1);
        }
    }
    Ok(checkpoints)
}

/// The way back through a replay's segments: the forward runs replayed from their
/// checkpoints, a segment's velocities kept, and the adjoint runs stepping back through it.
pub(crate) trait Back {
    /// The forward runs' states at a segment's start ([`Forward::Checkpoint`]).
    type Checkpoint;
    /// The adjoint runs, as the message names them when one blows up.
    const WAVEFIELDS: &'static str;
    /// Returns the forward runs to `checkpoint`, keeping their velocities as the segment's
    /// first.
    fn restore(&mut self, sim: &mut Simulation, checkpoint: &Self::Checkpoint) -> Result<()>;
    /// Replays a forward step, recording nothing, and keeps the velocities after it as the
    /// segment's `slot`th.
    fn replay(&mut self, sim: &mut Simulation, slot: usize) -> Result<()>;
    /// Takes the step back that pairs with forward step `n`, whose velocities before and
    /// after it the segment keeps as its `before`th and the next, and correlates the runs.
    fn step_back(&mut self, sim: &Simulation, n: usize, before: usize) -> Result<()>;
    /// Whether every adjoint run's velocities are finite.
    fn finite(&mut self) -> Result<bool>;
}

/// Steps `back` back through every segment of `every` steps, last first, each replayed from
/// its checkpoint in `checkpoints` ([`run_forward`]'s).
pub(crate) fn run_back<B: Back>(
    sim: &mut Simulation,
    back: &mut B,
    checkpoints: &[B::Checkpoint],
    every: usize,
) -> Result<()> {
    let steps = sim.steps;
    for (s, checkpoint) in checkpoints.iter().enumerate().rev() {
        let start = s * every;
        let end = (start + every).min(steps);
        // The velocities before the segment's first step, then after each of its steps.
        back.restore(sim, checkpoint)?;
        for i in 0..end - start {
            back.replay(sim, i + 1)?;
        }
        for n in (start..end).rev() {
            back.step_back(sim, n, n - start)?;
        }
        ensure!(back.finite()?, "{} blew up", B::WAVEFIELDS);
    }
    Ok(())
}

/// The operations of a gradient's step back, on the CPU or a device, whose order
/// [`gradient_step`] fixes: the adjoint run, its strain ε̃, the pressure residuals, and the
/// sums the forward and adjoint runs are correlated into.
pub(crate) trait Correlate {
    /// The forward run.
    type Forward;
    /// The forward velocities before or after a step: their arrays on the CPU, a segment's
    /// slot on a device.
    type Velocities<'a>: Copy;
    /// The forward run's strain rate of its velocities `after` a step.
    fn strain_rate(&mut self, forward: &Self::Forward, after: Self::Velocities<'_>) -> Result<()>;
    /// Takes the adjoint run's next step; the forward step it pairs with.
    fn adjoint_step(&mut self) -> Result<Option<usize>>;
    /// Adds the correlations of the forward step from `before` to `after` with the adjoint
    /// step just taken, and their share of the illumination.
    fn correlate(
        &mut self,
        forward: &Self::Forward,
        before: Self::Velocities<'_>,
        after: Self::Velocities<'_>,
    ) -> Result<()>;
    /// Keeps forward step `n`'s values at the positions asked for, if any: the forward
    /// velocities' change and strain rate, and the adjoint velocities and strain, as the
    /// correlations read them.
    fn keep(
        &mut self,
        n: usize,
        before: Self::Velocities<'_>,
        after: Self::Velocities<'_>,
    ) -> Result<()>;
    /// Adds the strain rate of the adjoint velocities to the adjoint strain.
    fn add_adjoint_strain_rate(&mut self) -> Result<()>;
    /// Adds the pressure residuals of forward step `n` to the adjoint strain.
    fn add_pressure(&mut self, n: usize) -> Result<()>;
    /// Whether the medium attenuates: the adjoint run's stress update then keeps the strain
    /// the correlations read, and its step is taken in two halves round them
    /// ([`gradient_step`]).
    fn relaxes(&self) -> bool {
        false
    }
    /// In a medium that attenuates, the first half of the adjoint run's next step, its
    /// velocities; the forward step it pairs with.
    fn adjoint_velocities(&mut self) -> Result<Option<usize>> {
        unreachable!("only a medium that attenuates steps back in halves")
    }
    /// In a medium that attenuates, the second half of that step: the stresses, the
    /// relaxations keeping what they make of its strain rates and of forward step `n`'s
    /// pressure residuals.
    fn adjoint_stresses(&mut self) -> Result<()> {
        unreachable!("only a medium that attenuates steps back in halves")
    }
}

/// A gradient's step back: the adjoint step that pairs with forward step `n`, whose
/// velocities were `before` and `after` it, correlated with it.
pub(crate) fn gradient_step<C: Correlate>(
    c: &mut C,
    forward: &C::Forward,
    n: usize,
    before: C::Velocities<'_>,
    after: C::Velocities<'_>,
) -> Result<()> {
    // λ̂σ⁽ⁿ⁺¹⁾ = -W ε̃⁽ⁿ⁺¹⁾ with the forward strain rate at n + ½.
    c.strain_rate(forward, after)?;
    if c.relaxes() {
        // The same pairs, but ε̃ is what the adjoint run's relaxations have made of its
        // strain rates, kept by its stress update: ṽ⁽ⁿ⁺½⁾ first, the correlations while that
        // strain is still at n + 1, then the stresses, which take it to n.
        ensure!(
            c.adjoint_velocities()? == Some(n),
            "adjoint and forward out of step"
        );
        c.correlate(forward, before, after)?;
        c.keep(n, before, after)?;
        return c.adjoint_stresses();
    }
    // ṽ⁽ⁿ⁺½⁾ with the forward velocity change over step n.
    ensure!(
        c.adjoint_step()? == Some(n),
        "adjoint and forward out of step"
    );
    // Both, and the illumination, in one pass over the sums: the adjoint step leaves ε̃⁽ⁿ⁺¹⁾
    // as it was.
    c.correlate(forward, before, after)?;
    c.keep(n, before, after)?;
    // ε̃⁽ⁿ⁾ = ε̃⁽ⁿ⁺¹⁾ + e(ṽ⁽ⁿ⁺½⁾) - W⁻¹ r_σ⁽ⁿ⁾.
    c.add_adjoint_strain_rate()?;
    c.add_pressure(n)
}

/// A Hessian product's sums: which runs are correlated into each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Term {
    /// S(u, ũ): the forward run with the adjoint run, as the gradient takes it.
    Gradient,
    /// S(u, δũ): the forward run with the adjoint run's change.
    Changed,
    /// S(δu, ũ): the Born run with the adjoint run.
    Born,
}

/// Which adjoint run of a Hessian product.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Adjoint {
    /// ũ, the residuals sent back.
    Adjoint,
    /// δũ, its change.
    Changed,
}

/// The operations of a Hessian product's step back, on the CPU or a device, whose order
/// [`product_step`] fixes: the adjoint run and its change, their strains ε̃ and δε̃, the
/// pressure residuals and their change, and the three sums.
pub(crate) trait ProductCorrelate {
    /// The forward run.
    type Forward;
    /// The forward and Born runs' velocities before or after a step: their arrays on the
    /// CPU, a segment's slot on a device.
    type Velocities<'a>: Copy;
    /// The forward and Born runs' strain rates of their velocities `after` a step.
    fn strain_rates(&mut self, forward: &Self::Forward, after: Self::Velocities<'_>) -> Result<()>;
    /// Takes the adjoint run's next step, keeping its velocities before it; the forward
    /// step it pairs with.
    fn adjoint_step(&mut self) -> Result<Option<usize>>;
    /// e(ṽ⁽ⁿ⁺½⁾) - W⁻¹ r_σ⁽ⁿ⁾ of the adjoint step just taken, the pair of forward step `n`:
    /// what M multiplied in the step's stresses, residuals included, as in the adjoint
    /// strain's update.
    fn adjoint_step_strain(&mut self, forward: &Self::Forward, n: usize) -> Result<()>;
    /// Takes the changed run's next step, its residuals' change entering as residuals do and
    /// the adjoint step scattered off the model's change as the Born run scatters the
    /// forward one.
    fn changed_step(&mut self, forward: &Self::Forward) -> Result<()>;
    /// Shows both adjoint runs after the steps that pair with forward step `n`, where
    /// something watches them.
    fn show(&mut self, _n: usize) {}
    /// Adds the correlations of `term`'s runs over the forward step from `before` to
    /// `after`.
    fn correlate(
        &mut self,
        forward: &Self::Forward,
        term: Term,
        before: Self::Velocities<'_>,
        after: Self::Velocities<'_>,
    ) -> Result<()>;
    /// Adds the strain rate of `run`'s velocities and its pressure residuals of forward step
    /// `n` to its strain.
    fn add_adjoint_strain(&mut self, run: Adjoint, n: usize) -> Result<()>;
    /// Whether the medium attenuates: both adjoint runs' stress updates then keep the
    /// strains the correlations read, and their steps are taken in two halves round them
    /// ([`product_step`]).
    fn relaxes(&self) -> bool {
        false
    }
    /// In a medium that attenuates, the first half of the adjoint run's next step, its
    /// velocities, keeping those before it; the forward step it pairs with.
    fn adjoint_velocities(&mut self) -> Result<Option<usize>> {
        unreachable!("only a medium that attenuates steps back in halves")
    }
    /// In a medium that attenuates, the first half of the changed run's next step: its
    /// velocities, the adjoint velocities' change scattered off the model's change.
    fn changed_velocities(&mut self) -> Result<()> {
        unreachable!("only a medium that attenuates steps back in halves")
    }
    /// In a medium that attenuates, the second half of the adjoint run's step: its
    /// stresses, the relaxations keeping what they make of this step's strain rates and
    /// pressure residuals alone, which its sum over the steps then gains.
    fn adjoint_stresses(&mut self) -> Result<()> {
        unreachable!("only a medium that attenuates steps back in halves")
    }
    /// In a medium that attenuates, the second half of the changed run's step: its
    /// stresses, its residuals' change entering as residuals do and what the adjoint
    /// step's relaxations kept scattered off the change of the moduli and of their 1/Q.
    fn changed_stresses(&mut self) -> Result<()> {
        unreachable!("only a medium that attenuates steps back in halves")
    }
}

/// A Hessian product's step back: the adjoint run's step that pairs with forward step `n`,
/// and its change's, the forward and Born runs' velocities `before` and `after` it,
/// correlated three ways.
pub(crate) fn product_step<P: ProductCorrelate>(
    p: &mut P,
    forward: &P::Forward,
    n: usize,
    before: P::Velocities<'_>,
    after: P::Velocities<'_>,
) -> Result<()> {
    p.strain_rates(forward, after)?;
    if p.relaxes() {
        // The same three sums, but ε̃ and δε̃ are what each adjoint run's relaxations have
        // made of its strain rates, kept by its stress update ([`gradient_step`]): both
        // runs' velocities first, the correlations while those strains are still at n + 1,
        // then both runs' stresses, the adjoint run's before its change's, which scatters
        // what that step kept.
        ensure!(
            p.adjoint_velocities()? == Some(n),
            "adjoint and forward out of step"
        );
        p.changed_velocities()?;
        for term in [Term::Gradient, Term::Changed, Term::Born] {
            p.correlate(forward, term, before, after)?;
        }
        p.adjoint_stresses()?;
        p.changed_stresses()?;
        p.show(n);
        return Ok(());
    }
    ensure!(
        p.adjoint_step()? == Some(n),
        "adjoint and forward out of step"
    );
    p.adjoint_step_strain(forward, n)?;
    p.changed_step(forward)?;
    p.show(n);
    // S(u, ũ), as the gradient takes it; S(u, δũ); S(δu, ũ).
    for term in [Term::Gradient, Term::Changed, Term::Born] {
        p.correlate(forward, term, before, after)?;
    }
    // ε̃⁽ⁿ⁾ and δε̃⁽ⁿ⁾, as the gradient sums ε̃.
    for run in [Adjoint::Adjoint, Adjoint::Changed] {
        p.add_adjoint_strain(run, n)?;
    }
    Ok(())
}
