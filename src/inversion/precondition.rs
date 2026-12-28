//! What the inversion divides its directions by: the illumination, the receivers' side of
//! it, or the Gauss–Newton Hessian's diagonal, each parameter's factor and the taper at the
//! sources.

use anyhow::Result;

use crate::gradient::illuminate;
use crate::grid::Grid;
use crate::maths;
use crate::model::Model;
use crate::shots::gradient_here;
use crate::simulation::Simulation;
use crate::speed::{self};

use super::*;

/// The next number of a SplitMix64 sequence (Steele, Lea & Flood 2014): reproducible signs
/// without a dependency.
pub(super) fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Smooths `values`, one for each of `nodes` (interior indices), with a Gaussian of width
/// `sigma` metres along every axis, within those nodes: the smoothed values over the smoothed
/// indicator, so that the region's edges aren't pulled towards the zeros outside it.
pub(super) fn smooth_within(grid: &Grid, nodes: &[usize], values: &mut [f64], sigma: f64) {
    let n = grid.interior_len();
    let mut sums = vec![0.0; n];
    let mut weights = vec![0.0; n];
    for (&node, &v) in nodes.iter().zip(values.iter()) {
        sums[node] = v;
        weights[node] = 1.0;
    }
    let [nx, ny, _] = grid.n;
    let mut line = Vec::new();
    for axis in 0..3 {
        let len = grid.n[axis];
        let stride = [1, nx, nx * ny][axis];
        let reach = ((3.0 * sigma / grid.h[axis]).ceil() as usize).min(len.saturating_sub(1));
        let kernel: Vec<f64> = (0..=reach)
            .map(|j| maths::exp(-0.5 * (j as f64 * grid.h[axis] / sigma).powi(2)))
            .collect();
        for field in [&mut sums, &mut weights] {
            for first in (0..n).filter(|&i| (i / stride) % len == 0) {
                line.clear();
                line.extend((0..len).map(|i| field[first + i * stride]));
                for i in 0..len {
                    let (lo, hi) = (i.saturating_sub(reach), (i + reach).min(len - 1));
                    field[first + i * stride] =
                        (lo..=hi).map(|j| kernel[i.abs_diff(j)] * line[j]).sum();
                }
            }
        }
    }
    for (&node, v) in nodes.iter().zip(values.iter_mut()) {
        *v = sums[node] / weights[node];
    }
}

/// What the inversion multiplies its directions by, and what that is made of.
pub(super) struct Preconditioner {
    /// The water level of the illumination, if the inversion divides by it.
    pub(super) water_level: Option<f64>,
    /// Each free parameter's factor (`[inversion] scale`).
    pub(super) scale: Vec<f64>,
    /// Runs that estimate the receivers' side of the illumination at each stage's start, and
    /// that estimate (Σₜ |v|² at every interior node), if there are any.
    pub(super) receiver_runs: usize,
    pub(super) receiver_side: Option<Vec<f64>>,
    /// The Gauss–Newton Hessian's diagonal for every unknown, estimated at each stage's start
    /// if the inversion divides by it (`hessian_probes`).
    pub(super) hessian_diagonal: Option<Vec<f64>>,
    /// The diagonal itself, for every unknown, if there is one.
    pub(super) values: Option<Vec<f64>>,
}

impl Preconditioner {
    /// As `settings` asks, nothing estimated yet.
    pub(super) fn new(settings: &InversionConfig) -> Self {
        Self {
            water_level: settings.precondition.then_some(settings.water_level),
            scale: settings
                .parameters
                .iter()
                .map(|&p| settings.scale.of(p))
                .collect(),
            receiver_runs: settings.receiver_runs,
            receiver_side: None,
            hessian_diagonal: None,
            values: None,
        }
    }

    /// Bytes its arrays hold: the receivers' side, the Hessian's diagonal and the diagonal.
    pub(super) fn memory_bytes(&self) -> usize {
        let len = |v: &Option<Vec<f64>>| v.as_ref().map_or(0, Vec::len);
        8 * (len(&self.receiver_side) + len(&self.hessian_diagonal) + len(&self.values))
    }

    /// For each unknown, its parameter's factor w divided by (I / I_max + water level), I the
    /// energy at its node, or its Gauss–Newton diagonal if that was estimated (I_max then its
    /// parameter's largest with `hessian_balance`), if the inversion divides by it; w alone if
    /// not, and none if every w is 1 too.
    ///
    /// L-BFGS with an initial matrix γ D² P is L-BFGS with γ P on the unknowns scaled by D⁻¹,
    /// D = diag(√w): the pairs (s, y) and the products sᵀy, the Armijo test and the step
    /// limits are unchanged, so a factor is a change of variables for its parameter (the
    /// pairs would stay valid if the factors changed; they are fixed for the inversion). Only
    /// their ratios matter: γ and the first step's scaling to `initial_step` absorb a common
    /// factor. With `source_taper` each also takes its node's taper ([`taper`]),
    /// another such factor, which does matter.
    pub(super) fn of(
        &self,
        unknowns: &Unknowns,
        shots: &[Shot],
        settings: &InversionConfig,
        illumination: &[f64],
    ) -> Option<Vec<f64>> {
        let mut p = self.untapered(unknowns, settings, illumination);
        if let (Some(p), Some(r)) = (p.as_mut(), settings.source_taper) {
            taper(unknowns, shots, p, r);
        }
        p
    }

    /// [`Preconditioner::of`] without the taper.
    fn untapered(
        &self,
        unknowns: &Unknowns,
        settings: &InversionConfig,
        illumination: &[f64],
    ) -> Option<Vec<f64>> {
        let unit = self.scale.iter().all(|&w| w == 1.0) && settings.source_taper.is_none();
        // Each unknown's parameter factor and what it is divided by: the diagonal, or the
        // source side of its node's illumination times, if it was estimated, the receivers'.
        let both = |n: usize| illumination[n] * self.receiver_side.as_ref().map_or(1.0, |r| r[n]);
        let energy: Vec<f64> = match &self.hessian_diagonal {
            Some(d) => d.clone(),
            None => unknowns
                .free
                .iter()
                .flat_map(|(_, nodes)| nodes.iter().map(|&n| both(n)))
                .collect(),
        };
        let factors = || {
            unknowns
                .free
                .iter()
                .zip(&self.scale)
                .flat_map(|((_, nodes), &w)| std::iter::repeat_n(w, nodes.len()))
        };
        let max = energy.iter().copied().fold(0.0, f64::max);
        // What each unknown's energy is taken relative to: the largest of all, or with
        // `hessian_balance` its parameter's largest.
        let mut maxima = Vec::with_capacity(energy.len());
        let balance = self.hessian_diagonal.is_some() && settings.hessian_balance;
        for (_, nodes, range) in unknowns.parts() {
            let own = energy[range].iter().copied().fold(0.0, f64::max);
            let m = if balance && own > 0.0 { own } else { max };
            maxima.extend(std::iter::repeat_n(m, nodes.len()));
        }
        match self.water_level {
            Some(level) if max > 0.0 => Some(
                factors()
                    .zip(energy.iter().zip(&maxima))
                    .map(|(w, (e, max))| w * (1.0 / (e / max + level)))
                    .collect(),
            ),
            _ if !unit => Some(factors().collect()),
            _ => None,
        }
    }
}

/// Multiplies each unknown's `p` by sin²(π d / 2r) for each source whose distance d from
/// its node is less than `r`, a position several shots share counted once. Only the
/// nodes within `r` of a source are visited.
fn taper(unknowns: &Unknowns, shots: &[Shot], p: &mut [f64], r: f64) {
    let mut sources: Vec<[f64; 3]> = Vec::new();
    for shot in shots {
        for source in &shot.config.sources {
            if !sources.contains(&source.position) {
                sources.push(source.position);
            }
        }
    }
    let g = unknowns.start.grid;
    // The nodes along an axis within `r` of `c`; the sources lie on the grid.
    let span = |c: f64, a: usize| {
        let lo = ((c - r) / g.h[a]).ceil().max(0.0);
        let hi = ((c + r) / g.h[a]).floor().min((g.n[a] - 1) as f64);
        (lo as usize)..=(hi as usize)
    };
    let parts: Vec<(&[usize], usize)> = unknowns
        .parts()
        .map(|(_, nodes, range)| (nodes, range.start))
        .collect();
    for s in &sources {
        for k in span(s[2], 2) {
            for j in span(s[1], 1) {
                for i in span(s[0], 0) {
                    let d = [i, j, k]
                        .iter()
                        .enumerate()
                        .map(|(a, &n)| (n as f64 * g.h[a] - s[a]).powi(2))
                        .sum::<f64>()
                        .sqrt();
                    if d >= r {
                        continue;
                    }
                    let t = maths::sin(std::f64::consts::FRAC_PI_2 * d / r).powi(2);
                    let n = g.interior_idx(i, j, k);
                    // Each parameter's free nodes are in the nodes' order.
                    for (nodes, start) in &parts {
                        if let Ok(at) = nodes.binary_search(&n) {
                            p[start + at] *= t;
                        }
                    }
                }
            }
        }
    }
}

impl Inversion {
    /// The preconditioner afresh, `illumination` the forward wavefields' energy at every node.
    pub(super) fn precondition(&mut self, illumination: &[f64]) {
        let p = &self.preconditioner;
        self.preconditioner.values =
            p.of(&self.unknowns, &self.shots, &self.settings, illumination);
    }

    /// Estimates the Gauss–Newton Hessian's diagonal in the model as it stands, if the
    /// inversion divides by it, with signs drawn from `seed`.
    pub(super) fn estimate_hessian_diagonal(&mut self, seed: u64) -> Result<()> {
        let probes = self.settings.hessian_probes;
        if probes == 0 || self.preconditioner.water_level.is_none() {
            return Ok(());
        }
        self.preconditioner.hessian_diagonal = None;
        let (diagonal, peak) = self.gauss_newton_diagonal(&self.model, probes, seed)?;
        self.memory_bytes = self.memory_bytes.max(peak);
        self.preconditioner.hessian_diagonal = Some(diagonal);
        Ok(())
    }

    /// The Gauss–Newton Hessian's diagonal, JᵀWJ's, for every unknown in `model`, estimated
    /// from `probes` gradient runs per shot, each driven by [`Misfit::probe`]'s random adjoint
    /// sources (signs drawn from `seed`): E[(Jᵀz)²] = diag(JᵀWJ), the shots' draws being
    /// independent (Bekas, Kokiopoulou & Saad 2007). Then smoothed by `hessian_smoothing`
    /// within each parameter's free nodes. With the most memory held meanwhile.
    ///
    /// Unlike the illumination, the same for every parameter, it weighs each parameter at
    /// each node by its own sensitivity, source and receivers' sides together, and is
    /// exact in expectation for L2; a node's estimate scatters by about √(2/probes) of its
    /// value, about 35% for 16.
    pub fn gauss_newton_diagonal(
        &self,
        model: &Model,
        probes: usize,
        seed: u64,
    ) -> Result<(Vec<f64>, usize)> {
        let mut rng = seed;
        let mut draw = move || {
            if splitmix64(&mut rng) >> 63 == 0 {
                1.0
            } else {
                -1.0
            }
        };
        self.gauss_newton_diagonal_with(model, probes, &mut draw)
    }

    /// [`Inversion::gauss_newton_diagonal`] with the probes' values from `draw`: shot by shot
    /// within a probe, and within a shot as [`Misfit::probe`] takes them.
    pub(super) fn gauss_newton_diagonal_with(
        &self,
        model: &Model,
        probes: usize,
        draw: &mut dyn FnMut() -> f64,
    ) -> Result<(Vec<f64>, usize)> {
        let clock = speed::clock();
        let n = model.grid.interior_len();
        let mut diagonal = vec![0.0; self.x.len()];
        // Besides the inversion: the diagonal and one probe's sums over the shots.
        let held = self.memory_held() + 8 * diagonal.len() + 8 * self.unknowns.summed() * n;
        let mut peak = held;
        for _ in 0..probes {
            let mut sums = self.unknowns.zeros(n);
            for shot in &self.shots {
                // A gradient run as a shot's own, on the same device and with the forward
                // wavefield got back the same way, driven by the probe instead of a residual.
                let run = gradient_here(
                    self.runner.compute,
                    &shot.config,
                    model,
                    |_| Ok((0.0, shot.misfit.probe(draw))),
                    self.strategy(),
                )?;
                peak = peak.max(held + run.memory_bytes);
                sums.add(&run.velocities, run.loss.as_ref())?;
            }
            let probe = self.unknowns.unknowns_of(model, &sums);
            for (d, g) in diagonal.iter_mut().zip(probe) {
                *d += g * g / probes as f64;
            }
        }
        self.runner.worked(clock, 0, probes * self.shots.len());
        let sigma = self.settings.hessian_smoothing;
        if sigma > 0.0 {
            // The values, the region's indicator and a row's worth of scratch, on the grid.
            peak = peak.max(self.memory_held() + 8 * diagonal.len() + 8 * 2 * n);
            for (_, nodes, range) in self.unknowns.parts() {
                smooth_within(&model.grid, nodes, &mut diagonal[range], sigma);
            }
        }
        Ok((diagonal, peak))
    }

    /// Estimates the receivers' side of the illumination in the model as it stands, if the
    /// inversion asks for it, with signs drawn from `seed`.
    pub(super) fn illuminate_from_receivers(&mut self, seed: u64) -> Result<()> {
        if self.preconditioner.receiver_runs == 0 || self.preconditioner.water_level.is_none() {
            return Ok(());
        }
        let mut rng = seed;
        let mut sign = move |_: usize, _: usize, _: usize| {
            if splitmix64(&mut rng) >> 63 == 0 {
                1.0
            } else {
                -1.0
            }
        };
        let (energy, peak) =
            self.receiver_energy(&self.model, self.preconditioner.receiver_runs, &mut sign)?;
        self.memory_bytes = self.memory_bytes.max(peak);
        self.preconditioner.receiver_side = Some(energy);
        Ok(())
    }

    /// Σₜ |v|² at every interior node of waves sent out from every receiver of the first shot
    /// at once, averaged over `runs` runs, and the most memory held meanwhile. Each receiver
    /// component sends the first source's wavelet times √(its weight,
    /// [`Misfit::receiver_weights`], relative to the shot's largest, averaged over the
    /// shots), times `sign(run, receiver, component)`, injected as the adjoint run injects
    /// residuals (`Solver::adjoint_op`), so velocity and pressure receivers count about as
    /// they do in the gradient: exactly for the L2 misfit without mutes (with them, by each
    /// trace's mean squared mute weight), by each trace's observed energy for the
    /// trace-by-trace ones.
    ///
    /// With independent random signs its expectation is Σₐ wₐ Σₜ |Gₐ|², Gₐ the waves from
    /// receiver component a alone: the receivers' side of the Gauss–Newton Hessian's diagonal,
    /// which the source side's energy multiplies (Shin et al. 2001; Plessix & Mulder 2004).
    /// Firing them all at once with random signs, as encoded simultaneous sources (Krebs et
    /// al. 2009), costs a forward run per run instead of one per receiver component; the cross
    /// terms only average out, so a few runs give a rough estimate, enough for a
    /// preconditioner.
    pub(super) fn receiver_energy(
        &self,
        model: &Model,
        runs: usize,
        sign: &mut dyn FnMut(usize, usize, usize) -> f64,
    ) -> Result<(Vec<f64>, usize)> {
        use crate::receiver::Component;
        let clock = speed::clock();
        let shot = &self.shots[0];
        let wavelet = shot.config.sources[0].wavelet.wavelet()?;
        let mut weights: Vec<Vec<f64>> = Vec::new();
        for s in &self.shots {
            let w = s.misfit.receiver_weights();
            let max = w.iter().flatten().fold(0.0f64, |m, &v| m.max(v));
            if weights.is_empty() {
                weights = w.iter().map(|c| vec![0.0; c.len()]).collect();
            }
            if max > 0.0 {
                for (a, b) in weights.iter_mut().flatten().zip(w.iter().flatten()) {
                    *a += b / max;
                }
            }
        }
        let n = model.grid.interior_len();
        let mut energy = vec![0.0f64; n];
        let held = self.memory_held() + 8 * n;
        let mut peak = held;
        for run in 0..runs.max(1) {
            let mut sim = Simulation::with_model(&shot.config, model.clone())?;
            peak = peak.max(held + sim.memory_bytes());
            let mut forces = Vec::new();
            let mut stresses = Vec::new();
            for (c, (&component, w)) in shot.components.iter().zip(&weights).enumerate() {
                for (r, (&point, &w)) in sim.receivers.points.iter().zip(w).enumerate() {
                    if w <= 0.0 {
                        continue;
                    }
                    let op = sim.solver.adjoint_op(component, point);
                    let amplitude = sign(run, r, c) * (w / self.shots.len() as f64).sqrt();
                    match component {
                        Component::P => stresses.push((op, amplitude)),
                        _ => forces.push((op, amplitude)),
                    }
                }
            }
            for _ in 0..sim.steps {
                let send = |ops: &[(crate::solver::PointOp, f64)],
                            fields: &mut crate::solver::Fields,
                            t: f64| {
                    let w = wavelet.value(t);
                    for (op, a) in ops {
                        op.inject(fields, (a * w) as f32);
                    }
                };
                sim.solver
                    .step_with(|f, t| send(&forces, f, t), |f, t| send(&stresses, f, t));
                illuminate(
                    &sim.solver.grid(),
                    &mut energy,
                    sim.solver.fields.velocities(),
                );
            }
        }
        energy.iter_mut().for_each(|e| *e /= runs.max(1) as f64);
        self.runner.worked(clock, runs.max(1), 0);
        Ok((energy, peak))
    }
}
