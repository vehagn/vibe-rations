//! The unknowns: the parameters inverted and the nodes each may change at, their bounds,
//! the model they describe and its projection onto those bounds, and the change of
//! variables between them and vp, vs, ρ and 1/Q at the nodes.

use std::ops::Range;

use anyhow::{Context, Result, bail, ensure};

use crate::attenuation::{BULK_LOSS_SLACK, MIN_Q};
use crate::config::{InversionConfig, Parameter};
use crate::model::Model;
use crate::parametrisation::Family;
use crate::solver::Solver;

/// A parameter's value where it starts at `m0` and its unknown is `x`: m₀ (1 + x) for vp, vs
/// and ρ, and m₀ + x for a quality factor, whose value is 1/Q.
pub(super) fn value_at(p: Parameter, m0: f64, x: f64) -> f64 {
    match p.loss() {
        Some(_) => m0 + x,
        None => m0 * (1.0 + x),
    }
}

/// The unknown that gives a parameter starting at `m0` the value `v` ([`value_at`]).
pub(super) fn unknown_of(p: Parameter, m0: f64, v: f64) -> f64 {
    match p.loss() {
        Some(_) => v - m0,
        None => v / m0 - 1.0,
    }
}

/// Values at the nodes for what the unknowns are of: a change of the model, or a derivative
/// summed over the shots.
pub(super) struct AtNodes {
    /// For vp, vs and ρ, in the order of `Parameter::ALL`.
    pub(super) speeds: [Vec<f64>; 3],
    /// For 1/Qp and 1/Qs, in the order of `Parameter::LOSSES`, where a quality factor is an
    /// unknown.
    pub(super) losses: Option<[Vec<f64>; 2]>,
}

impl AtNodes {
    /// Zeros at `n` nodes, for the quality factors too if `losses`.
    pub(super) fn zeros(n: usize, losses: bool) -> Self {
        Self {
            speeds: [vec![0.0; n], vec![0.0; n], vec![0.0; n]],
            losses: losses.then(|| [vec![0.0; n], vec![0.0; n]]),
        }
    }

    /// Adds a run's derivative, which must have the quality factors' where they are summed.
    pub(super) fn add(
        &mut self,
        speeds: &[Vec<f64>; 3],
        losses: Option<&[Vec<f64>; 2]>,
    ) -> Result<()> {
        for (s, g) in self.speeds.iter_mut().zip(speeds) {
            s.iter_mut().zip(g).for_each(|(s, g)| *s += g);
        }
        if let Some(sums) = &mut self.losses {
            let losses = losses.context("a run gave nothing for the quality factors")?;
            for (s, g) in sums.iter_mut().zip(losses) {
                s.iter_mut().zip(g).for_each(|(s, g)| *s += g);
            }
        }
        Ok(())
    }

    /// The values `p`'s unknowns are of.
    pub(super) fn of(&self, p: Parameter) -> &[f64] {
        match (p.loss(), &self.losses) {
            (Some(which), Some(losses)) => &losses[which],
            _ => &self.speeds[p as usize],
        }
    }

    /// [`AtNodes::of`], to write them.
    pub(super) fn of_mut(&mut self, p: Parameter) -> &mut [f64] {
        match (p.loss(), &mut self.losses) {
            (Some(which), Some(losses)) => &mut losses[which],
            _ => &mut self.speeds[p as usize],
        }
    }
}

/// A parameter's change per unit of its unknown, ∂m/∂x, where it starts at `m0`.
pub(super) fn per_unknown(p: Parameter, m0: f64) -> f64 {
    match p.loss() {
        Some(_) => 1.0,
        None => m0,
    }
}

/// The nodes each of `settings`'s parameters may change at, outside the layers of `solver`
/// (set up on `start`) and between the fixed depths; vs and Qs not where `start` is fluid,
/// nothing there with `fixed_fluids`, and nothing at a solid node with a fluid one of its
/// column within `fixed_under_fluids` above it.
pub(super) fn free_nodes(
    settings: &InversionConfig,
    start: &Model,
    solver: &Solver,
) -> Result<Vec<(Parameter, Vec<usize>)>> {
    // The nodes each parameter may change at.
    let g = start.grid;
    let [nx, ny, nz] = g.n;
    let fixed_depth = settings.fixed_above.unwrap_or(f64::NEG_INFINITY);
    let fixed_bottom = settings.fixed_below.unwrap_or(f64::INFINITY);
    // How many nodes above a solid one may be fluid for it to be held: the rows within
    // `fixed_under_fluids`, a node exactly that far up included.
    let rows_under = settings
        .fixed_under_fluids
        .map_or(0, |d| (d / g.h[2] * (1.0 + 1e-9)).floor() as usize);
    let under_fluid = |i: usize, j: usize, k: usize| {
        (k.saturating_sub(rows_under)..k).any(|above| start.vs[g.interior_idx(i, j, above)] == 0.0)
    };
    let mut free = Vec::new();
    for &p in &settings.parameters {
        let mut nodes = Vec::new();
        for k in 0..nz {
            let z = (k as f64) * g.h[2];
            if z < fixed_depth || z >= fixed_bottom {
                continue;
            }
            for j in 0..ny {
                for i in 0..nx {
                    let n = g.interior_idx(i, j, k);
                    // Shear, and what it loses, only where there is some.
                    let shear = p.slot() == Some(1) || p == Parameter::Qs;
                    let held = if start.vs[n] == 0.0 {
                        shear || settings.fixed_fluids
                    } else {
                        under_fluid(i, j, k)
                    };
                    if !solver.in_layers([i, j, k]) && !held {
                        nodes.push(n);
                    }
                }
            }
        }
        ensure!(!nodes.is_empty(), "no node is free to change {}", p.name());
        free.push((p, nodes));
    }
    Ok(free)
}

/// Each free parameter's bounds, from `settings` or around `start`'s values, with vp's below
/// `vp_limit`; the start must lie within them and keep λ ≥ 0 where vp or vs is free.
pub(super) fn bounds(
    settings: &InversionConfig,
    start: &Model,
    free: &[(Parameter, Vec<usize>)],
    vp_limit: f64,
) -> Result<Vec<[f64; 2]>> {
    let around = |range: [f64; 2]| [0.5 * range[0], 2.0 * range[1]];
    let smallest_vs = start
        .vs
        .iter()
        .filter(|&&v| v > 0.0)
        .fold(f64::INFINITY, |m, &v| m.min(v as f64));
    let mut bounds = Vec::with_capacity(free.len());
    for (p, nodes) in free {
        // An impedance's or a Lamé parameter's are its place's in the model: the bounds stay
        // in vp, vs and ρ.
        let p = &p.held_as();
        let [lo, hi] = match p {
            Parameter::Vp => settings
                .vp_range
                .unwrap_or_else(|| around(start.vp_range())),
            Parameter::Vs => settings
                .vs_range
                .unwrap_or_else(|| [0.5 * smallest_vs, 2.0 * start.vs_range()[1]]),
            Parameter::Rho => settings
                .rho_range
                .unwrap_or_else(|| around(start.rho_range())),
            Parameter::Qp | Parameter::Qs => loss_range(settings, start, *p)?,
            Parameter::Ip | Parameter::Is | Parameter::Lambda | Parameter::Mu => {
                unreachable!("held as vp, vs or ρ")
            }
        };
        ensure!(
            lo >= 0.0 && lo < hi,
            "the {} range [{lo}, {hi}] is empty",
            p.name()
        );
        let hi = if *p == Parameter::Vp {
            ensure!(
                lo < vp_limit,
                "vp_range starts at {lo} m/s, above the {vp_limit:.0} m/s the time step allows"
            );
            hi.min(vp_limit)
        } else {
            hi
        };
        let values = start.values(*p);
        // A little slack: the default vp limit sits 0.1% below the stability limit.
        if let Some(&n) = nodes.iter().find(|&&n| {
            let v = values[n] as f64;
            v < lo * (1.0 - 1e-6) || v > hi * (1.0 + 2e-3)
        }) {
            // A quality factor's bounds are of 1/Q; said as Q, as they are given.
            let q = |loss: f64| (1e6 / loss).round() / 1e6;
            match p.loss() {
                Some(_) => bail!(
                    "the starting model's {} at node {n} ({}) is outside [{}, {}]",
                    p.name(),
                    q(values[n] as f64),
                    q(hi),
                    q(lo)
                ),
                None => bail!(
                    "the starting model's {} at node {n} ({}) is outside [{lo}, {hi}]",
                    p.name(),
                    values[n]
                ),
            }
        }
        bounds.push([lo, hi]);
    }
    // And the bulk modulus's own 1/Q at or above zero, where a quality factor is free.
    for (p, nodes) in free {
        if p.loss().is_some()
            && let Some(loss) = &start.loss
            && let Some(&n) = nodes.iter().find(|&&n| {
                let share = 4.0 / 3.0 * (start.vs[n] as f64 / start.vp[n] as f64).powi(2);
                (loss.p[n] as f64) < share * loss.s[n] as f64 * (1.0 - BULK_LOSS_SLACK)
            })
        {
            bail!(
                "the starting model's bulk modulus would gain energy at node {n} (1/Qp {} \
                 below the share of 1/Qs {} that P waves lose through shear), which the \
                 inversion's bounds exclude",
                loss.p[n],
                loss.s[n]
            );
        }
    }
    // λ ≥ 0 (vs ≤ vp/√2) is a bound too: the start must keep it where either is free.
    for (p, nodes) in free {
        if matches!(p.held_as(), Parameter::Vp | Parameter::Vs)
            && let Some(&n) = nodes.iter().find(|&&n| {
                2.0 * (start.vs[n] as f64).powi(2) > (start.vp[n] as f64).powi(2) * (1.0 + 1e-6)
            })
        {
            bail!(
                "the starting model has vs > vp/√2 (λ < 0) at node {n}, which the \
                 inversion's bounds exclude"
            );
        }
    }
    Ok(bounds)
}

/// `start` with 1/Qp raised to what P waves lose through shear alone, 4/3 (vs/vp)² / Qs,
/// wherever it asks for less: the scheme holds the bulk modulus lossless there
/// ([`crate::attenuation::Mechanisms::unrelaxed`]), so the medium it steps is the same, and
/// an inversion for the quality factors starts on the edge of what its bounds allow, not
/// beyond it, where the misfit doesn't feel 1/Qp at all. A layer without `qp` is there, and
/// so are the nodes of an interface between water and rock, whose 1/Q are the layers' means.
pub(super) fn onto_the_edge(mut start: Model) -> Model {
    let Some(loss) = &mut start.loss else {
        return start;
    };
    for n in 0..loss.p.len() {
        let share = 4.0 / 3.0 * (start.vs[n] as f64 / start.vp[n] as f64).powi(2);
        let least = (share * loss.s[n] as f64) as f32;
        loss.p[n] = loss.p[n].max(least);
    }
    start
}

/// The bounds on an inverted quality factor `p`, as 1/Q: `settings`'s, which are given as Q
/// (the smallest, [`MIN_Q`] or more, then the largest, `inf` for nothing lost), or from
/// nothing lost up to twice the most `start` loses, [`MIN_Q`] at the least.
pub(super) fn loss_range(
    settings: &InversionConfig,
    start: &Model,
    p: Parameter,
) -> Result<[f64; 2]> {
    let given = match p {
        Parameter::Qp => settings.qp_range,
        _ => settings.qs_range,
    };
    match given {
        Some([lo, hi]) => {
            ensure!(
                lo >= MIN_Q && lo < hi,
                "{}_range [{lo}, {hi}] must run from the smallest quality factor, {MIN_Q} or \
                 more, to the largest (inf where a node may lose nothing)",
                p.name()
            );
            Ok([1.0 / hi, 1.0 / lo])
        }
        None => {
            let most = start.values(p).iter().fold(0.0f64, |m, &v| m.max(v as f64));
            ensure!(
                most > 0.0,
                "the starting model loses nothing through {0}: give {0}_range, the quality \
                 factors it may take",
                p.name()
            );
            Ok([0.0, (2.0 * most).min(1.0 / MIN_Q)])
        }
    }
}

/// The unknowns: the parameters inverted and the nodes each may change at, their bounds, and
/// the model they are relative to.
pub(super) struct Unknowns {
    /// The model the inversion started from, which the unknowns are changes of.
    pub(super) start: Model,
    /// The inverted parameters and, for each, the nodes (interior indices) it may change at.
    pub(super) free: Vec<(Parameter, Vec<usize>)>,
    /// What the speeds' unknowns are of: vp and vs, the impedances or the Lamé parameters,
    /// each with ρ ([`Parameter::family`]).
    pub(super) family: Family,
    /// Each free parameter's bounds; of an impedance or a Lamé parameter, its place's in the
    /// model ([`Parameter::held_as`]).
    pub(super) bounds: Vec<[f64; 2]>,
}

impl Unknowns {
    /// How many there are: the inverted parameters at their free nodes.
    pub(super) fn len(&self) -> usize {
        self.free.iter().map(|(_, nodes)| nodes.len()).sum()
    }

    /// Bytes they hold: the start and the free nodes.
    pub(super) fn memory_bytes(&self) -> usize {
        self.start.memory_bytes() + std::mem::size_of::<usize>() * self.len()
    }

    /// Each inverted parameter with its free nodes and where its unknowns lie among them all.
    pub(super) fn parts(&self) -> impl Iterator<Item = (Parameter, &[usize], Range<usize>)> {
        let mut end = 0;
        self.free.iter().map(move |(p, nodes)| {
            let range = end..end + nodes.len();
            end = range.end;
            (*p, nodes.as_slice(), range)
        })
    }

    /// Each node where one of the speeds' or ρ's unknowns is free, with where each of the
    /// family's three has its unknown there, if it does, in the nodes' order (each
    /// parameter's free nodes are listed in it).
    pub(super) fn speeds_at(&self) -> impl Iterator<Item = (usize, [Option<usize>; 3])> + '_ {
        let parts: Vec<(usize, &[usize], usize)> = self
            .parts()
            .filter_map(|(p, nodes, range)| Some((p.slot()?, nodes, range.start)))
            .collect();
        let mut next = vec![0; parts.len()];
        std::iter::from_fn(move || {
            let node = parts
                .iter()
                .zip(&next)
                .filter_map(|((_, nodes, _), &i)| nodes.get(i).copied())
                .min()?;
            let mut at = [None; 3];
            for ((slot, nodes, start), i) in parts.iter().zip(&mut next) {
                if nodes.get(*i) == Some(&node) {
                    at[*slot] = Some(start + *i);
                    *i += 1;
                }
            }
            Some((node, at))
        })
    }

    /// The family's parameters at node `n` of the start, q₀, and their relative changes there
    /// for unknowns `x` (0 where held).
    pub(super) fn family_at(
        &self,
        n: usize,
        at: [Option<usize>; 3],
        x: &[f64],
    ) -> ([f64; 3], [f64; 3]) {
        let q0 = self.family.of(self.start.medium(n));
        (q0, at.map(|a| a.map_or(0.0, |a| x[a])))
    }

    /// The model the unknowns `x` describe, within the bounds: `model`, the model as it
    /// stands, at their free nodes.
    pub(super) fn model_at(&self, model: &Model, x: &[f64]) -> Model {
        let mut m = model.clone();
        if self.family != Family::Velocities {
            for (n, at) in self.speeds_at() {
                let (q0, y) = self.family_at(n, at, x);
                let v = if y == [0.0; 3] {
                    self.start.medium(n)
                } else {
                    self.family
                        .velocities([0, 1, 2].map(|k| q0[k] * (1.0 + y[k])))
                };
                [m.vp[n], m.vs[n], m.rho[n]] = v.map(|v| v as f32);
            }
            return m;
        }
        for (p, nodes, range) in self.parts() {
            let (now, start) = (m.values_mut(p), self.start.values(p));
            for (&n, &x) in nodes.iter().zip(&x[range]) {
                now[n] = value_at(p, start[n] as f64, x) as f32;
            }
        }
        m
    }

    /// Projects unknowns onto the bounds: each value into its range, and λ ≥ 0. vp goes first,
    /// whatever order the parameters are listed in, so vs is capped at the projected vp/√2;
    /// where vs isn't inverted, vp is kept at or above √2 vs instead. The quality factors go
    /// last ([`Unknowns::project_losses`]). Where a parameter isn't free, `model`, the model as
    /// it stands, says what it is.
    pub(super) fn project(&self, model: &Model, x: &mut [f64]) {
        if self.family != Family::Velocities {
            return self.project_family(x);
        }
        let offsets: Vec<usize> = self.parts().map(|(.., range)| range.start).collect();
        let find = |p: Parameter| self.free.iter().position(|(q, _)| *q == p);
        let (vp, vs) = (find(Parameter::Vp), find(Parameter::Vs));
        let order = [Parameter::Vp, Parameter::Rho, Parameter::Vs]
            .into_iter()
            .filter_map(find);
        for f in order {
            let (p, nodes) = &self.free[f];
            let [lo, hi] = self.bounds[f];
            let start = self.start.values(*p);
            for (i, &n) in nodes.iter().enumerate() {
                let m0 = start[n] as f64;
                let mut v = (m0 * (1.0 + x[offsets[f] + i])).clamp(lo, hi);
                match p {
                    Parameter::Vs => {
                        let vp_n = match vp
                            .and_then(|v| self.free[v].1.binary_search(&n).ok().map(|i| (v, i)))
                        {
                            Some((v, i)) => self.start.vp[n] as f64 * (1.0 + x[offsets[v] + i]),
                            None => model.vp[n] as f64,
                        };
                        v = v.min(vp_n / 2f64.sqrt());
                    }
                    Parameter::Vp => {
                        let vs_free = vs.is_some_and(|v| self.free[v].1.binary_search(&n).is_ok());
                        if !vs_free {
                            let floor = 2f64.sqrt() * model.vs[n] as f64;
                            v = v.max(floor.min(m0).min(hi));
                        }
                    }
                    // (The impedances and Lamé parameters are projected as a family.)
                    _ => {}
                }
                x[offsets[f] + i] = v / m0 - 1.0;
            }
        }
        self.project_losses(model, x, &offsets);
    }

    /// [`Unknowns::project`] for the impedances or the Lamé parameters: the bounds stay in
    /// vp, vs and ρ ([`Parameter::held_as`]). At each node the model the unknowns describe
    /// is put within them as vp, vs and ρ are, vp first, then ρ, then vs, and vs at or below
    /// the projected vp/√2; where that moves the model, the unknowns are those of the model
    /// projected, and elsewhere they stay as they are, bit for bit, so that an unknown a bound
    /// doesn't hold isn't moved by rounding. Both speeds are free where vs is (check_settings),
    /// and ρ is held at its start or free, so every model projected has unknowns.
    pub(super) fn project_family(&self, x: &mut [f64]) {
        let bound = |slot: usize| {
            self.free
                .iter()
                .position(|(p, _)| p.slot() == Some(slot))
                .map(|f| self.bounds[f])
        };
        let ([lo_p, hi_p], rho, vs) = (bound(0).expect("vp's place is free"), bound(2), bound(1));
        for (n, at) in self.speeds_at() {
            let (q0, y) = self.family_at(n, at, x);
            let v = self
                .family
                .velocities([0, 1, 2].map(|k| q0[k] * (1.0 + y[k])));
            let mut w = v;
            w[0] = w[0].clamp(lo_p, hi_p);
            if let (Some([lo, hi]), Some(_)) = (rho, at[2]) {
                w[2] = w[2].clamp(lo, hi);
            }
            if let (Some([lo, hi]), Some(_)) = (vs, at[1]) {
                w[1] = w[1].clamp(lo, hi).min(w[0] / 2f64.sqrt());
            }
            if w != v {
                let q = self.family.of(w);
                for (k, a) in at.iter().enumerate() {
                    if let Some(a) = a {
                        x[*a] = q[k] / q0[k] - 1.0;
                    }
                }
            }
        }
    }

    /// Projects the quality factors' unknowns, the speeds' already projected: each 1/Q into
    /// its range, and the bulk modulus's own 1/Q at or above zero, vp²/Qp ≥ 4/3 vs²/Qs. Where
    /// that fails 1/Qp is raised as far as its range goes and 1/Qs lowered for the rest;
    /// where only one of the two is free at a node, that one moves.
    ///
    /// Below zero the scheme holds the bulk modulus lossless
    /// ([`crate::attenuation::Mechanisms::unrelaxed`]), a kink in what the misfit depends on,
    /// which the bound keeps the model on the smooth side of.
    pub(super) fn project_losses(&self, model: &Model, x: &mut [f64], offsets: &[usize]) {
        let find = |p: Parameter| self.free.iter().position(|(q, _)| *q == p);
        let (qp, qs) = (find(Parameter::Qp), find(Parameter::Qs));
        if qp.is_none() && qs.is_none() {
            return;
        }
        // Where a parameter's unknown at a node is, if it is free there.
        let place = |f: Option<usize>, n: usize| {
            let f = f?;
            let i = self.free[f].1.binary_search(&n).ok()?;
            Some((f, offsets[f] + i))
        };
        // A parameter's value at a node as the unknowns have it, or as the model stands.
        let value = |x: &[f64], p: Parameter, n: usize| match place(find(p), n) {
            Some((_, at)) => value_at(p, self.start.values(p)[n] as f64, x[at]),
            None => model.values(p)[n] as f64,
        };
        let empty = Vec::new();
        let nodes_of = |f: Option<usize>| f.map_or(&empty, |f| &self.free[f].1);
        // Every node where either is free, once: Qp's, then Qs's that Qp hasn't.
        let both = nodes_of(qp).iter().chain(
            nodes_of(qs)
                .iter()
                .filter(|n| nodes_of(qp).binary_search(n).is_err()),
        );
        for &n in both {
            let (of_p, of_s) = (place(qp, n), place(qs, n));
            let range = |at: Option<(usize, usize)>| at.map(|(f, _)| self.bounds[f]);
            let mut p = value(x, Parameter::Qp, n);
            let mut s = value(x, Parameter::Qs, n);
            if let Some([lo, hi]) = range(of_p) {
                p = p.clamp(lo, hi);
            }
            if let Some([lo, hi]) = range(of_s) {
                s = s.clamp(lo, hi);
            }
            let (vp, vs) = (value(x, Parameter::Vp, n), value(x, Parameter::Vs, n));
            // What P waves lose through shear alone, a unit of 1/Qs.
            let share = 4.0 / 3.0 * (vs * vs) / (vp * vp);
            if p < share * s {
                match (range(of_p), of_s) {
                    (Some([_, hi]), Some(_)) => {
                        p = (share * s).min(hi);
                        s = s.min(p / share);
                    }
                    (Some([_, hi]), None) => p = (share * s).min(hi),
                    (None, _) => s = p / share,
                }
            }
            if let Some((_, at)) = of_p {
                x[at] = unknown_of(Parameter::Qp, self.start.values(Parameter::Qp)[n] as f64, p);
            }
            if let Some((_, at)) = of_s {
                x[at] = unknown_of(Parameter::Qs, self.start.values(Parameter::Qs)[n] as f64, s);
            }
        }
    }

    /// The largest relative change of any value from the unknowns `from` to `x`; of a
    /// quality factor, the largest change of 1/Q itself.
    pub(super) fn largest_change(&self, from: &[f64], x: &[f64]) -> f64 {
        let mut largest = 0.0f64;
        for (p, _, range) in self.parts() {
            for (a, b) in x[range.clone()].iter().zip(&from[range]) {
                largest = largest.max(match p.loss() {
                    Some(_) => (a - b).abs(),
                    None => ((1.0 + a) / (1.0 + b) - 1.0).abs(),
                });
            }
        }
        largest
    }

    /// Whether a quality factor is among the unknowns.
    pub(super) fn inverts_losses(&self) -> bool {
        self.free.iter().any(|(p, _)| p.loss().is_some())
    }

    /// Arrays on the nodes that hold what the unknowns are of ([`AtNodes`]): for vp, vs and ρ,
    /// and for 1/Qp and 1/Qs where a quality factor is an unknown.
    pub(super) fn summed(&self) -> usize {
        if self.inverts_losses() { 5 } else { 3 }
    }

    /// Zeros at `n` nodes for what the unknowns are of.
    pub(super) fn zeros(&self, n: usize) -> AtNodes {
        AtNodes::zeros(n, self.inverts_losses())
    }

    /// Adds to the product `out` of the Hessian in the impedances or the Lamé parameters with
    /// `v` what the change of variables' second derivatives make of the gradient `g` in vp,
    /// vs and ρ at `model`'s nodes: Σᵢ gᵢ ∂²vᵢ/∂yⱼ∂yₖ vⱼ for the unknowns y = q/q₀ - 1, as
    /// [`crate::hessian::Product::velocities`] adds the conversion from ρ, λ and μ.
    pub(super) fn add_curvature(&self, model: &Model, g: &AtNodes, v: &[f64], out: &mut [f64]) {
        for (n, at) in self.speeds_at() {
            let (q0, v) = self.family_at(n, at, v);
            let c = self.family.curvature(self.family.of(model.medium(n)));
            for (k, a) in at.iter().enumerate() {
                if let Some(a) = a {
                    let mut sum = 0.0;
                    for (i, c) in c.iter().enumerate() {
                        for j in 0..3 {
                            sum += g.speeds[i][n] * c[j][k] * q0[j] * v[j];
                        }
                    }
                    out[*a] += sum * q0[k];
                }
            }
        }
    }

    /// δvp, δvs and δρ at the nodes for a change `v` of the unknowns, x = m/m₀ - 1, so
    /// δm = m₀ v; and, where a quality factor is an unknown, δ(1/Qp) and δ(1/Qs), whose
    /// unknown is the change itself ([`per_unknown`]).
    pub(super) fn change_of(&self, model: &Model, v: &[f64]) -> Result<AtNodes> {
        ensure!(
            v.len() == self.len(),
            "{} values for {} unknowns",
            v.len(),
            self.len()
        );
        let mut change = self.zeros(model.grid.interior_len());
        if self.family != Family::Velocities {
            // δv = J diag(q₀) v, J = ∂v/∂q at the model.
            for (n, at) in self.speeds_at() {
                let (q0, v) = self.family_at(n, at, v);
                let j = self.family.jacobian(self.family.of(model.medium(n)));
                for (i, row) in j.iter().enumerate() {
                    change.speeds[i][n] = (0..3).map(|k| row[k] * q0[k] * v[k]).sum();
                }
            }
            return Ok(change);
        }
        for (p, nodes, range) in self.parts() {
            let (values, start) = (change.of_mut(p), self.start.values(p));
            for (&node, v) in nodes.iter().zip(&v[range]) {
                values[node] = v * per_unknown(p, start[node] as f64);
            }
        }
        Ok(change)
    }

    /// The unknowns' share of a derivative in vp, vs and ρ at the nodes of `model`, and in
    /// 1/Qp and 1/Qs where a quality factor is an unknown: the transpose of
    /// [`Unknowns::change_of`].
    pub(super) fn unknowns_of(&self, model: &Model, derivative: &AtNodes) -> Vec<f64> {
        if self.family != Family::Velocities {
            let mut out = vec![0.0; self.len()];
            for (n, at) in self.speeds_at() {
                let q0 = self.family.of(self.start.medium(n));
                let j = self.family.jacobian(self.family.of(model.medium(n)));
                for (k, a) in at.iter().enumerate() {
                    if let Some(a) = a {
                        let d: f64 = (0..3).map(|i| derivative.speeds[i][n] * j[i][k]).sum();
                        out[*a] = d * q0[k];
                    }
                }
            }
            return out;
        }
        let mut out = Vec::with_capacity(self.len());
        for (p, nodes) in &self.free {
            let (values, start) = (derivative.of(*p), self.start.values(*p));
            out.extend(
                nodes
                    .iter()
                    .map(|&node| values[node] * per_unknown(*p, start[node] as f64)),
            );
        }
        out
    }
}
