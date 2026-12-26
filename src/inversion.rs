//! Full waveform inversion: L-BFGS (Nocedal 1980; Liu & Nocedal 1989) on the gradients of
//! the `gradient` module, as Fichtner (2011, ch. 7) describes it for seismic models.
//!
//! The unknowns are relative changes, x = m/m₀ - 1 for each inverted parameter at each free
//! node, so that vp, vs and ρ share a scale; the gradient with respect to x is m₀ ∂χ/∂m. Free
//! nodes are those outside the absorbing layers, where the gradient is exact, below
//! `fixed_above` and above `fixed_below`; vs stays zero where it starts at zero, so fluids stay
//! fluid, and with `fixed_fluids` they stay as they start. `source_taper` tapers the update
//! to nothing at the sources.
//!
//! In a model that attenuates the quality factors can be unknowns too (`qp`, `qs`), as the
//! change of 1/Q itself, x = 1/Q - 1/Q₀: 1/Q is the imaginary part of a modulus over its real
//! part, a relative change already, and the data feel a change of it about as they feel a
//! relative change of a speed half as large, so it shares the others' scale as it is, where
//! a relative change of 1/Q would be some hundred times weaker than theirs. A node that
//! loses nothing at the start can so come to lose. The bulk modulus's own 1/Q stays at or
//! above zero, and vp below what the time step allows at the smallest Q the bounds admit.
//!
//! The time step, the layers' damping and the optimised coefficients' band are fixed at the
//! starting model's (`[time] dt`, `[boundary] pml_vp_max`, `[scheme] optimised_for`), so the
//! misfit is a smooth function of the model and the gradient is exactly its derivative. vp is
//! kept below what that time step allows with that operator.
//!
//! Each iteration: the L-BFGS direction (the two-loop recursion), scaled so that no value
//! changes by more than `initial_step` when there are no model and gradient changes to learn
//! the scale from, and by more than `max_step` ever; trial models projected onto the bounds;
//! Armijo backtracking with misfit-only forward runs, shortening the step by quadratic
//! interpolation; then the gradient at the accepted model, whose change is remembered if it
//! has positive curvature (sᵀy > 0). A step scaled by such changes is mostly taken whole, so
//! its first trial is a gradient run at once, which is the iteration's gradient if the step
//! is taken ([`Inversion::iterate`]).

use std::collections::VecDeque;
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;

use crate::attenuation::{BULK_LOSS_SLACK, MIN_Q};
use crate::born::{Change, born};
use crate::config::{Coefficients, Config, InversionConfig, Parameter, StageConfig, shot_dir};
use crate::gradient::{Strategy, illuminate};
use crate::grid::Grid;
use crate::hessian::hessian_product;
use crate::maths;
use crate::memory::extremes;
use crate::misfit::{Measure, Misfit};
use crate::model::{Files, Model};
use crate::npy;
use crate::parametrisation::Family;
use crate::shots::{Pace, ShotGradient, Worker, gradient_here, spread};
use crate::simd::{Kernels, Subnormals};
use crate::simulation::{Simulation, stable_dt, timing};
use crate::solver::Solver;
use crate::speed::{self, Speed};

/// The limited-memory BFGS approximation of the inverse Hessian: the last few changes of the
/// unknowns (s) and of the gradient (y).
#[derive(Clone, Debug, Default)]
pub struct Lbfgs {
    memory: usize,
    pairs: VecDeque<(Vec<f64>, Vec<f64>)>,
}

impl Lbfgs {
    pub fn new(memory: usize) -> Self {
        Self {
            memory,
            pairs: VecDeque::with_capacity(memory),
        }
    }

    /// Pairs remembered.
    pub fn len(&self) -> usize {
        self.pairs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }

    pub fn clear(&mut self) {
        self.pairs.clear();
    }

    /// Bytes its pairs hold.
    pub fn memory_bytes(&self) -> usize {
        8 * self
            .pairs
            .iter()
            .map(|(s, y)| s.len() + y.len())
            .sum::<usize>()
    }

    /// -H g by the two-loop recursion (Nocedal & Wright 2006, algorithm 7.4), with the initial
    /// inverse Hessian γP: P the diagonal `preconditioner` (or the identity), γ = sᵀy / yᵀPy of
    /// the newest pair, or 1 if there are none.
    pub fn direction(&self, g: &[f64], preconditioner: Option<&[f64]>) -> Vec<f64> {
        let mut q = g.to_vec();
        let mut alphas = Vec::with_capacity(self.pairs.len());
        for (s, y) in self.pairs.iter().rev() {
            let rho = 1.0 / dot(y, s);
            let a = rho * dot(s, &q);
            axpy(&mut q, -a, y);
            alphas.push(a);
        }
        let apply = |v: &mut [f64]| {
            if let Some(p) = preconditioner {
                v.iter_mut().zip(p).for_each(|(v, p)| *v *= p);
            }
        };
        if let Some((s, y)) = self.pairs.back() {
            let mut py = y.clone();
            apply(&mut py);
            let gamma = dot(s, y) / dot(y, &py);
            q.iter_mut().for_each(|v| *v *= gamma);
        }
        apply(&mut q);
        for ((s, y), a) in self.pairs.iter().zip(alphas.iter().rev()) {
            let rho = 1.0 / dot(y, s);
            let b = rho * dot(y, &q);
            axpy(&mut q, a - b, s);
        }
        q.iter_mut().for_each(|v| *v = -*v);
        q
    }

    /// Remembers the change `s` of the unknowns and `y` of the gradient, forgetting the oldest
    /// pair beyond the memory, unless the curvature sᵀy isn't clearly positive (then the BFGS
    /// update would not stay positive definite); says whether it did.
    pub fn update(&mut self, s: Vec<f64>, y: Vec<f64>) -> bool {
        let sy = dot(&s, &y);
        // Written so that a NaN curvature counts as not positive.
        let positive = sy > 1e-12 * norm(&s) * norm(&y);
        if !positive || self.memory == 0 {
            return false;
        }
        if self.pairs.len() == self.memory {
            self.pairs.pop_front();
        }
        self.pairs.push_back((s, y));
        true
    }
}

/// A parameter's value where it starts at `m0` and its unknown is `x`: m₀ (1 + x) for vp, vs
/// and ρ, and m₀ + x for a quality factor, whose value is 1/Q.
fn value_at(p: Parameter, m0: f64, x: f64) -> f64 {
    match p.loss() {
        Some(_) => m0 + x,
        None => m0 * (1.0 + x),
    }
}

/// The unknown that gives a parameter starting at `m0` the value `v` ([`value_at`]).
fn unknown_of(p: Parameter, m0: f64, v: f64) -> f64 {
    match p.loss() {
        Some(_) => v - m0,
        None => v / m0 - 1.0,
    }
}

/// Values at the nodes for what the unknowns are of: a change of the model, or a derivative
/// summed over the shots.
struct AtNodes {
    /// For vp, vs and ρ, in the order of `Parameter::ALL`.
    speeds: [Vec<f64>; 3],
    /// For 1/Qp and 1/Qs, in the order of `Parameter::LOSSES`, where a quality factor is an
    /// unknown.
    losses: Option<[Vec<f64>; 2]>,
}

impl AtNodes {
    /// Zeros at `n` nodes, for the quality factors too if `losses`.
    fn zeros(n: usize, losses: bool) -> Self {
        Self {
            speeds: [vec![0.0; n], vec![0.0; n], vec![0.0; n]],
            losses: losses.then(|| [vec![0.0; n], vec![0.0; n]]),
        }
    }

    /// Adds a run's derivative, which must have the quality factors' where they are summed.
    fn add(&mut self, speeds: &[Vec<f64>; 3], losses: Option<&[Vec<f64>; 2]>) -> Result<()> {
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
    fn of(&self, p: Parameter) -> &[f64] {
        match (p.loss(), &self.losses) {
            (Some(which), Some(losses)) => &losses[which],
            _ => &self.speeds[p as usize],
        }
    }

    /// [`AtNodes::of`], to write them.
    fn of_mut(&mut self, p: Parameter) -> &mut [f64] {
        match (p.loss(), &mut self.losses) {
            (Some(which), Some(losses)) => &mut losses[which],
            _ => &mut self.speeds[p as usize],
        }
    }
}

/// A parameter's change per unit of its unknown, ∂m/∂x, where it starts at `m0`.
fn per_unknown(p: Parameter, m0: f64) -> f64 {
    match p.loss() {
        Some(_) => 1.0,
        None => m0,
    }
}

/// How far a step may go.
#[derive(Clone, Copy, Debug)]
pub struct StepLimits {
    /// The largest change of any unknown when L-BFGS has nothing to scale its direction by.
    pub initial: f64,
    /// The largest change of any unknown, ever.
    pub max: f64,
}

/// A step L-BFGS took.
#[derive(Clone, Debug)]
pub struct Step {
    pub x: Vec<f64>,
    pub value: f64,
    /// The fraction of the (scaled) direction taken.
    pub length: f64,
    /// Values computed to find it.
    pub trials: usize,
    /// Whether the memory was dropped because its direction didn't go downhill.
    pub restarted: bool,
}

/// Looks for a step from `x` (value `f`, gradient `g`) along the L-BFGS direction (with the
/// diagonal `preconditioner`), scaled to `limits` and projected by `project`, shortened until
/// the value (from `value`) falls by at least 10⁻⁴ of what the gradient predicts for the
/// projected step (Armijo).
///
/// Unknowns held at a bound that the gradient pushes against are left out of the direction,
/// so that the search runs along the bound's face instead of into it (projected gradient). A
/// trial `value` can't compute, or whose value isn't finite, counts as too long a step. If the
/// L-BFGS direction finds no step in eight tries, the memory is dropped and steepest descent
/// tried; None if that fails too. An error only if every trial was one.
#[allow(clippy::too_many_arguments)]
pub fn line_search(
    lbfgs: &mut Lbfgs,
    x: &[f64],
    f: f64,
    g: &[f64],
    preconditioner: Option<&[f64]>,
    limits: StepLimits,
    project: impl Fn(&mut [f64]),
    mut value: impl FnMut(&[f64]) -> Result<f64>,
) -> Result<Option<Step>> {
    let Some(pinned) = pinned_unknowns(x, g, &project) else {
        return Ok(None);
    };

    let mut restarted = false;
    let mut last_error = None;
    let mut errors = 0;
    let mut trials = 0;
    loop {
        // The gradient without the pinned unknowns is held no longer than the direction
        // takes: the trials' runs are what an inversion's memory peaks in ([`search_bytes`]).
        let (mut d, uphill) = {
            let reduced: Vec<f64> = g
                .iter()
                .zip(&pinned)
                .map(|(&g, &p)| if p { 0.0 } else { g })
                .collect();
            let mut d = lbfgs.direction(&reduced, preconditioner);
            if dot(&reduced, &d) >= 0.0 && !lbfgs.is_empty() {
                lbfgs.clear();
                restarted = true;
                d = lbfgs.direction(&reduced, preconditioner);
            }
            d.iter_mut()
                .zip(&pinned)
                .filter(|(_, p)| **p)
                .for_each(|(d, _)| *d = 0.0);
            let uphill = dot(&reduced, &d) >= 0.0;
            (d, uphill)
        };
        let largest = d.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        if largest == 0.0 || uphill {
            return Ok(None);
        }
        let cap = if lbfgs.is_empty() {
            limits.initial
        } else {
            limits.max
        };
        if largest > cap || lbfgs.is_empty() {
            let scale = cap / largest;
            d.iter_mut().for_each(|v| *v *= scale);
        }
        let mut tries = Tries::default();
        if let Some((t, value, length)) = armijo(x, f, g, &d, &project, &mut value, &mut tries) {
            trials += tries.trials;
            return Ok(Some(Step {
                x: t,
                value,
                length,
                trials,
                restarted,
            }));
        }
        trials += tries.trials;
        errors += tries.errors;
        if tries.last_error.is_some() {
            last_error = tries.last_error;
        }
        if lbfgs.is_empty() {
            break;
        }
        lbfgs.clear();
        restarted = true;
    }
    match last_error {
        Some(e) if errors == trials => Err(e),
        _ => Ok(None),
    }
}

/// Bytes a search over `n` unknowns holds while it asks for a trial's value: its direction,
/// the trial, and which unknowns a bound holds.
fn search_bytes(n: usize) -> usize {
    (8 + 8 + 1) * n
}

/// What a search along one direction tried.
#[derive(Default)]
struct Tries {
    trials: usize,
    errors: usize,
    last_error: Option<anyhow::Error>,
}

/// Unknowns a small step down the gradient `g` leaves where they are at `x`: pinned to a bound.
/// None if the gradient vanishes.
fn pinned_unknowns(x: &[f64], g: &[f64], project: impl Fn(&mut [f64])) -> Option<Vec<bool>> {
    let largest_g = g.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    if largest_g == 0.0 {
        return None;
    }
    let mut probe: Vec<f64> = x
        .iter()
        .zip(g)
        .map(|(x, g)| x - 1e-6 * g / largest_g)
        .collect();
    project(&mut probe);
    // (A zero gradient also leaves an unknown in place, but no bound holds it there.)
    Some(
        probe
            .iter()
            .zip(x)
            .zip(g)
            .map(|((p, x), g)| p == x && *g != 0.0)
            .collect(),
    )
}

/// Armijo backtracking from `x` (value `f`, gradient `g`) along `d`, its trials projected by
/// `project`: up to eight, each shortened by quadratic interpolation. The point, its value and
/// the fraction of `d` taken, or None.
fn armijo(
    x: &[f64],
    f: f64,
    g: &[f64],
    d: &[f64],
    project: impl Fn(&mut [f64]),
    mut value: impl FnMut(&[f64]) -> Result<f64>,
    tries: &mut Tries,
) -> Option<(Vec<f64>, f64, f64)> {
    const ARMIJO: f64 = 1e-4;
    let mut alpha = 1.0;
    for _ in 0..8 {
        tries.trials += 1;
        let mut t: Vec<f64> = x.iter().zip(d).map(|(a, b)| a + alpha * b).collect();
        project(&mut t);
        // What the gradient predicts for the step actually taken, after projection.
        let predicted = {
            let s: Vec<f64> = t.iter().zip(x).map(|(a, b)| a - b).collect();
            dot(g, &s)
        };
        let ft = match value(&t) {
            Ok(v) if v.is_finite() => v,
            Ok(_) => {
                alpha *= 0.5;
                continue;
            }
            Err(e) => {
                tries.errors += 1;
                tries.last_error = Some(e);
                alpha *= 0.5;
                continue;
            }
        };
        if predicted < 0.0 && ft <= f + ARMIJO * predicted {
            return Some((t, ft, alpha));
        }
        // The minimum of the parabola through f, its slope and ft, kept within [0.1, 0.5]
        // of the step that failed.
        let slope = predicted / alpha;
        let curvature = ft - f - slope * alpha;
        let next = if curvature > 0.0 && slope < 0.0 {
            -slope * alpha * alpha / (2.0 * curvature)
        } else {
            0.5 * alpha
        };
        alpha = next.clamp(0.1 * alpha, 0.5 * alpha);
    }
    None
}

/// Which Hessian a truncated Newton step solves with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Curvature {
    /// JᵀWJ ([`Inversion::gauss_newton_product`]): positive semi-definite.
    GaussNewton,
    /// The whole Hessian, its second-order terms included ([`Inversion::hessian_product`]).
    Full,
}

/// A truncated Newton step's inner solve: the direction and how it was found.
#[derive(Clone, Debug, Serialize)]
pub struct Inner {
    #[serde(skip)]
    pub direction: Vec<f64>,
    /// Hessian products computed.
    pub products: usize,
    /// √(rᵀPr / gᵀPg) at the end, r = Hd + g.
    pub residual: f64,
    /// Whether it stopped on a direction of zero or negative curvature.
    pub negative_curvature: bool,
    /// pᵀHp / pᵀp for each search direction p: Rayleigh quotients of the Hessian.
    pub curvatures: Vec<f64>,
    /// The quadratic model's change for the direction, gᵀd + ½dᵀHd.
    pub predicted: f64,
}

/// Solves H d = -g approximately by preconditioned conjugate gradients from d = 0 (Nocedal &
/// Wright 2006, algorithm 7.1, with a preconditioner; Métivier et al. 2013), `product`
/// applying H. `pinned` unknowns are held at zero in every direction and product, so the
/// solve is on the free ones. It stops when √(rᵀPr) falls below `tolerance` times √(gᵀPg),
/// after `max_products` products, or on a direction p with pᵀHp ≤ 0: then the direction
/// found so far, or -Pg if that is the first.
pub fn truncated_cg(
    g: &[f64],
    pinned: &[bool],
    preconditioner: Option<&[f64]>,
    max_products: usize,
    tolerance: f64,
    mut product: impl FnMut(&[f64]) -> Result<Vec<f64>>,
) -> Result<Inner> {
    let n = g.len();
    let free = |v: &mut [f64]| {
        v.iter_mut()
            .zip(pinned)
            .filter(|(_, p)| **p)
            .for_each(|(v, _)| *v = 0.0);
    };
    let precondition = |v: &[f64]| -> Vec<f64> {
        let mut z = v.to_vec();
        if let Some(p) = preconditioner {
            z.iter_mut().zip(p).for_each(|(z, p)| *z *= p);
        }
        free(&mut z);
        z
    };
    let mut r = g.to_vec();
    free(&mut r);
    let mut z = precondition(&r);
    let mut rz = dot(&r, &z);
    let start = rz.sqrt();
    let mut d = vec![0.0; n];
    let mut dhd = 0.0;
    let mut p: Vec<f64> = z.iter().map(|z| -z).collect();
    let mut inner = Inner {
        direction: Vec::new(),
        products: 0,
        residual: 1.0,
        negative_curvature: false,
        curvatures: Vec::new(),
        predicted: 0.0,
    };
    while start > 0.0 && inner.products < max_products {
        let mut hp = product(&p)?;
        free(&mut hp);
        inner.products += 1;
        let php = dot(&p, &hp);
        inner.curvatures.push(php / dot(&p, &p));
        if php <= 0.0 {
            inner.negative_curvature = true;
            if inner.products == 1 {
                d = p;
            }
            break;
        }
        let alpha = rz / php;
        // dᵀHd for the new d, from the old one: p is H-conjugate to d.
        dhd += alpha * alpha * php;
        axpy(&mut d, alpha, &p);
        axpy(&mut r, alpha, &hp);
        z = precondition(&r);
        let rz_new = dot(&r, &z);
        inner.residual = rz_new.max(0.0).sqrt() / start;
        if inner.residual <= tolerance {
            break;
        }
        let beta = rz_new / rz;
        rz = rz_new;
        p.iter_mut().zip(&z).for_each(|(p, z)| *p = -z + beta * *p);
    }
    inner.predicted = dot(g, &d) + 0.5 * dhd;
    inner.direction = d;
    Ok(inner)
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn norm(a: &[f64]) -> f64 {
    dot(a, a).sqrt()
}

fn axpy(y: &mut [f64], a: f64, x: &[f64]) {
    y.iter_mut().zip(x).for_each(|(y, x)| *y += a * x);
}

/// What a synthetic inversion's two runs must share so that the observed traces (from the true
/// model) and the synthetic ones (from the models tried) are sampled alike and computed by the
/// same operator: the time step, the P speed that sets the layers' damping, and the band the
/// optimised coefficients are designed for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Operator {
    pub dt: f64,
    pub pml_vp_max: f64,
    /// None for Taylor coefficients.
    pub optimised_for: Option<f64>,
}

/// The operator for both `start` and `truth` (configurations on one grid that differ in their
/// models): what `start` pins, and otherwise the time step and layers the faster of the two
/// models needs and the band the slower one does. Worked out from the models' extremes,
/// without setting either run up; where a model attenuates its fastest wave is the one the
/// scheme steps, of infinite frequency, as a run of it takes its time step.
pub fn shared_operator(start: &Config, truth: &Config, base: &Path) -> Result<Operator> {
    let grid = Simulation::grid(start)?;
    ensure!(
        Simulation::grid(truth)? == grid,
        "the true model must be on the start's grid"
    );
    let files = || Files::Dir(base);
    let [vp_s, slow_s] = extremes(start, grid, files())?;
    let [vp_t, slow_t] = extremes(truth, grid, files()).context("in the true model")?;
    let (vp_max, slowest) = (vp_s.max(vp_t), slow_s.min(slow_t));
    let mut fixed = start.clone();
    if start.scheme.coefficients == Coefficients::Optimised && start.scheme.optimised_for.is_none()
    {
        // As Inversion::new pins it, with the band capped at 0.9π.
        let ppw = timing(start, &grid, vp_max, slowest)?.ppw;
        fixed.scheme.optimised_for = Some(ppw.max(2.0 / 0.9));
    }
    let t = timing(&fixed, &grid, vp_max, slowest)?;
    Ok(Operator {
        dt: t.dt,
        pml_vp_max: start.boundary.pml_vp_max.unwrap_or(vp_max),
        optimised_for: match fixed.scheme.coefficients {
            Coefficients::Optimised => fixed.scheme.optimised_for,
            Coefficients::Taylor => None,
        },
    })
}

/// One shot of the survey: its configuration (one source, the inversion's time step and
/// layers) and observed traces, with the misfit the current stage measures them by.
#[derive(Clone, Debug)]
pub struct Shot {
    /// Which of the configuration's sources this shot fires, counting from 0.
    pub index: usize,
    pub config: Config,
    pub observed: Arc<Vec<Vec<f32>>>,
    pub misfit: Misfit,
    /// The receivers' components, samples per trace and sample interval.
    components: Vec<crate::receiver::Component>,
    samples: usize,
    interval: f64,
}

impl Shot {
    /// This shot's misfit as `measure` takes it.
    fn measured(&self, measure: Measure) -> Result<Misfit> {
        shot_misfit(
            measure,
            self.index,
            &self.config,
            &self.observed,
            &self.components,
            self.samples,
            self.interval,
        )
    }
}

/// The misfit, its gradient with respect to the unknowns, and the forward wavefields' energy
/// at every interior node, all summed over the shots.
pub struct Evaluation {
    pub misfit: f64,
    pub gradient: Vec<f64>,
    pub illumination: Vec<f64>,
    /// The most memory held at once while it was computed: the inversion's own arrays, the
    /// sums over the shots and one shot's gradient run ([`crate::gradient::Run::memory_bytes`]).
    pub memory_bytes: usize,
}

/// What an iteration did.
#[derive(Clone, Debug, Serialize)]
pub struct Iteration {
    pub iteration: usize,
    /// The stage it belongs to, counted from 0.
    pub stage: usize,
    pub misfit: f64,
    /// The fraction of the scaled L-BFGS direction taken.
    pub step: f64,
    /// Points tried to find the step, each a run per shot.
    pub trials: usize,
    /// The largest relative change of any value (of a quality factor, the largest change of
    /// 1/Q itself).
    pub largest_change: f64,
    /// Pairs L-BFGS remembers after it.
    pub memory: usize,
    pub restarted: bool,
}

/// Where an inversion's forward and gradient runs step.
#[derive(Clone, Copy, Debug, Default)]
pub enum Compute {
    /// This machine's CPU.
    #[default]
    Cpu,
    /// A device that each run opens afresh (crate::cuda), such as a GPU: its gradient runs,
    /// the Hessian's probes among them, replay checkpoints unless `reconstruct = true` is
    /// written, and every run is the CPU's bit for bit unless the device fuses products into
    /// sums. That includes the Hessian's products, Gauss–Newton's and the full one's, which
    /// replay checkpoints whatever `reconstruct` says; the receivers' runs still step on the
    /// CPU.
    #[cfg(unix)]
    Device(fn() -> Result<Box<dyn crate::cuda::Device>>),
}

/// An inversion in progress.
pub struct Inversion {
    shots: Vec<Shot>,
    /// The model as it now stands.
    model: Model,
    start: Model,
    /// The inverted parameters and, for each, the nodes (interior indices) it may change at.
    free: Vec<(Parameter, Vec<usize>)>,
    /// What the speeds' unknowns are of: vp and vs, the impedances or the Lamé parameters,
    /// each with ρ ([`Parameter::family`]).
    family: Family,
    /// Each free parameter's bounds; of an impedance or a Lamé parameter, its place's in the
    /// model ([`Parameter::held_as`]).
    bounds: Vec<[f64; 2]>,
    limits: StepLimits,
    /// The stages, each with its misfit, and the one under way.
    stages: Vec<StageConfig>,
    stage: usize,
    /// The sources' dominant frequency, Hz: the phase misfit's scale on unfiltered traces.
    source_frequency: f64,
    /// The misfit at the start of each stage begun, as that stage measures it.
    stage_misfits: Vec<f64>,
    settings: InversionConfig,
    /// The water level of the illumination, if the inversion divides by it.
    water_level: Option<f64>,
    /// Each free parameter's factor on the preconditioner (`[inversion] scale`).
    scale: Vec<f64>,
    /// Runs that estimate the receivers' side of the illumination at each stage's start, and
    /// that estimate (Σₜ |v|² at every interior node), if there are any.
    receiver_runs: usize,
    receiver_side: Option<Vec<f64>>,
    /// The Gauss–Newton Hessian's diagonal for every unknown, estimated at each stage's start
    /// if the inversion divides by it (`hessian_probes`).
    hessian_diagonal: Option<Vec<f64>>,
    preconditioner: Option<Vec<f64>>,
    lbfgs: Lbfgs,
    /// Whether the last step L-BFGS scaled by its pairs was taken whole, at its first trial,
    /// as before any in a stage: the next such step's first trial is then a gradient run
    /// ([`Inversion::iterate`]).
    full_steps: bool,
    x: Vec<f64>,
    misfit: f64,
    g: Vec<f64>,
    /// Iterations done.
    iteration: usize,
    history: Vec<Iteration>,
    /// The most memory held at once so far, counted from the arrays
    /// ([`crate::memory::Plan::inversion_memory`] works it out beforehand).
    memory_bytes: usize,
    /// Where the runs step, and the device's name if not on the CPU.
    compute: Compute,
    device: Option<String>,
    /// Workers that take shots of the forward and gradient runs alongside `compute`
    /// ([`crate::shots`]), and a count that names each model they are sent.
    others: Vec<Worker>,
    generation: AtomicU64,
    /// How long each worker took over its last shot, to share the next ones by.
    pace: Pace,
    /// Its runs so far and the time they took, for its speed (`inversion.json`).
    work: Mutex<Work>,
    /// What its speed is read with: the seconds it took to set up before its first runs, a
    /// forward run's cell updates, and its runs' stencil order, grid and update loops.
    setup_seconds: Option<f64>,
    cell_updates: u64,
    order: usize,
    points: [usize; 3],
    kernels: Kernels,
    subnormals: Subnormals,
}

/// An inversion's runs so far, and the seconds they took, each run's set-up included (none
/// without a clock, WebAssembly): its own runs', not the time between them, which a run
/// server's inversion may spend paused.
#[derive(Default)]
struct Work {
    forward: usize,
    gradients: usize,
    seconds: Option<f64>,
    /// Other work stepped on the CPU meanwhile ([`Inversion::shared_cpu`]).
    shared: bool,
}

/// What [`Inversion::new`] refuses in an `[inversion]` section alone, for a configuration of
/// `sources` sources (each a shot), and its stages: shared with [`crate::memory::preview`], so
/// that a plan refuses an inversion where setting it up would.
pub(crate) fn check_settings(
    settings: &InversionConfig,
    sources: usize,
) -> Result<Vec<StageConfig>> {
    ensure!(!settings.parameters.is_empty(), "nothing to invert for");
    if let Some(bottom) = settings.fixed_below {
        let top = settings.fixed_above.unwrap_or(f64::NEG_INFINITY);
        ensure!(
            bottom > top,
            "fixed_below ({bottom} m) must lie below fixed_above ({top} m), or nothing is free"
        );
    }
    if let Some(r) = settings.source_taper {
        ensure!(
            r.is_finite() && r > 0.0,
            "source_taper must be a positive distance in metres, not {r}"
        );
    }
    for &p in &settings.parameters {
        let w = settings.scale.of(p);
        ensure!(
            w.is_finite() && w > 0.0,
            "[inversion.scale] {} must be positive, not {w}",
            p.name()
        );
    }
    for (i, p) in settings.parameters.iter().enumerate() {
        ensure!(
            !settings.parameters[..i].contains(p),
            "{} is listed twice",
            p.name()
        );
    }
    // One parametrisation at a time; other than vp and vs, both of its speeds and no
    // quality factor.
    let names = || {
        let names: Vec<&str> = settings.parameters.iter().map(|p| p.name()).collect();
        names.join(", ")
    };
    let mut families = settings.parameters.iter().filter_map(|p| p.family());
    if let Some(family) = families.next() {
        ensure!(
            families.all(|f| f == family),
            "[{}] mixes parametrisations: invert vp and vs, ip and is, or lambda and mu",
            names()
        );
        if family != Family::Velocities {
            let speeds = settings.parameters.iter().filter(|p| p.family().is_some());
            ensure!(
                speeds.count() == 2,
                "[{}]: {} and {} are inverted together, with rho or without it",
                names(),
                family.parameters()[0],
                family.parameters()[1]
            );
            ensure!(
                settings.parameters.iter().all(|p| p.loss().is_none()),
                "[{}]: the quality factors are inverted beside vp, vs and rho only",
                names()
            );
        }
    }
    ensure!(
        settings.initial_step > 0.0 && settings.max_step >= settings.initial_step,
        "the steps must be positive, with max_step at least initial_step"
    );
    let stages = settings.stages()?;
    for mute in settings
        .mutes
        .iter()
        .chain(stages.iter().flat_map(|s| &s.mutes))
    {
        ensure!(
            mute.shot.is_none_or(|s| s < sources),
            "a mute is for shot {}, and there are {sources} (counting from 0)",
            mute.shot.unwrap_or_default(),
        );
    }
    ensure!(
        settings.water_level > 0.0,
        "the water level must be positive"
    );
    ensure!(
        settings.hessian_probes == 0 || settings.receiver_runs == 0,
        "hessian_probes and receiver_runs exclude each other: the Gauss–Newton diagonal holds \
         the receivers' side already"
    );
    ensure!(
        settings.hessian_smoothing.is_finite() && settings.hessian_smoothing >= 0.0,
        "hessian_smoothing must be a width in metres, 0 or more"
    );
    Ok(stages)
}

/// Where an inversion's forward and gradient runs step: on `compute`, with `others` taking
/// shots beside it, each the next shot whenever it is free ([`crate::shots`]). Every gradient
/// run then replays checkpoints, and the results are those on `compute` alone, bit for bit,
/// as far as the workers set runs up alike. The Hessian's products and probes and the
/// receivers' runs stay on `compute`. The default is this machine's CPU alone.
#[derive(Default)]
pub struct Placement {
    pub compute: Compute,
    pub others: Vec<Worker>,
}

impl From<Compute> for Placement {
    /// On `compute` alone.
    fn from(compute: Compute) -> Self {
        Self {
            compute,
            others: Vec::new(),
        }
    }
}

impl Inversion {
    /// Sets up an inversion from a configuration with an `[inversion]` section, its own
    /// model to start from and the observed traces under `base`, as `invert` does, its runs
    /// stepping where `placement` says (a [`Compute`] alone, or a [`Placement`] with workers).
    pub fn from_config(cfg: &Config, base: &Path, placement: impl Into<Placement>) -> Result<Self> {
        let settings = cfg
            .inversion
            .clone()
            .context("the configuration has no [inversion] section")?;
        let model = Model::from_config(Simulation::grid(cfg)?, &cfg.model, base)?;
        let dir = base.join(&settings.observed);
        let observed = (0..cfg.sources.len())
            .map(|s| {
                // run --shots writes shot-NNN/ even for one source; a plain run doesn't.
                let shot = dir.join(shot_dir(s));
                let shot = if shot.is_dir() || cfg.sources.len() > 1 {
                    shot
                } else {
                    dir.clone()
                };
                Observed::load(cfg, &shot)
            })
            .collect::<Result<Vec<_>>>()?;
        Self::new(cfg, model, observed, &settings, placement)
    }

    /// Sets up an inversion of `start` against `observed` traces, one set per source of `cfg`
    /// (each source a shot), its runs stepping where `placement` says (a [`Compute`] alone,
    /// or a [`Placement`] with workers).
    pub fn new(
        cfg: &Config,
        start: Model,
        observed: Vec<Observed>,
        settings: &InversionConfig,
        placement: impl Into<Placement>,
    ) -> Result<Self> {
        let clock = speed::clock();
        let Placement { compute, others } = placement.into();
        // Open the device once first, so that a machine without one fails before the work.
        let device = match compute {
            Compute::Cpu => None,
            #[cfg(unix)]
            Compute::Device(open) => Some(open()?.name()),
        };
        ensure!(
            observed.len() == cfg.sources.len(),
            "{} sets of observed traces for {} sources",
            observed.len(),
            cfg.sources.len()
        );
        let stages = check_settings(settings, cfg.sources.len())?;
        // A model that attenuates: its gradients replay checkpoints, on the CPU and on a
        // device, as a step there can't be taken back.
        if start.loss.is_some() && settings.reconstruct == Some(true) {
            return Err(crate::attenuation::not_rebuilt());
        }
        let start = if let Some(q) = settings.parameters.iter().find(|p| p.loss().is_some()) {
            ensure!(
                start.loss.is_some(),
                "{} is to be inverted for, and the model doesn't attenuate: give it qp or qs \
                 to start from",
                q.name()
            );
            onto_the_edge(start)
        } else {
            start
        };

        let (fixed, first) = fixed_operator(cfg, &start)?;
        let dt = first.solver.dt();
        let source_frequency = Measure::source_frequency(cfg)?;
        let measure = Measure::of(&stages[0], settings, source_frequency);
        let shots = set_up_shots(&fixed, &start, observed, &measure)?;
        // Every stage's filter must suit the traces before the first one starts.
        for stage in &stages[1..] {
            shots[0].measured(Measure::of(stage, settings, source_frequency))?;
        }

        let free = free_nodes(settings, &start, &first.solver)?;

        // Bounds; vp also below what the time step allows with this operator (with a margin
        // for rounding). Where the model attenuates the scheme steps waves of infinite
        // frequency, a little faster than the model's vp, and the bound is as much lower: by
        // the most the model stiffens the scheme's medium, with the quality factors as they
        // are or, where they are unknowns, as small as their bounds admit.
        let mechanisms = first.solver.relaxation().map(|r| &r.mechanisms);
        let mut most_loss = [None; 2];
        for (p, _) in &free {
            if let Some(which) = p.loss() {
                most_loss[which] = Some(loss_range(settings, &start, *p)?[1]);
            }
        }
        let vp_limit = 0.999 * stable_dt(&start.grid, 1.0, first.solver.stencil())
            / dt
            / start.stiffening_up_to(mechanisms, most_loss);
        if most_loss.iter().any(Option::is_some) {
            let fastest = start.vp_range()[1];
            ensure!(
                fastest <= vp_limit * (1.0 + 2e-3),
                "with quality factors as small as their bounds admit, the time step allows vp \
                 up to {vp_limit:.0} m/s and the model has {fastest:.0}: raise the smallest Q \
                 of qp_range or qs_range, or lower the Courant number"
            );
        }
        let cell_updates = first.solver.grid().interior_len() as u64 * first.steps as u64;
        let (order, points, kernels) = (first.info.order, first.info.points, first.info.kernels);
        let subnormals = first.info.subnormals;
        // Its memory would only add to the first gradient run's.
        drop(first);
        let bounds = bounds(settings, &start, &free, vp_limit)?;

        let n: usize = free.iter().map(|(_, nodes)| nodes.len()).sum();
        let mut inversion = Self {
            shots,
            model: start.clone(),
            start,
            family: settings
                .parameters
                .iter()
                .find_map(|p| p.family())
                .unwrap_or(Family::Velocities),
            free,
            bounds,
            limits: StepLimits {
                initial: settings.initial_step,
                max: settings.max_step,
            },
            stages,
            stage: 0,
            source_frequency,
            stage_misfits: Vec::new(),
            settings: settings.clone(),
            water_level: settings.precondition.then_some(settings.water_level),
            scale: settings
                .parameters
                .iter()
                .map(|&p| settings.scale.of(p))
                .collect(),
            receiver_runs: settings.receiver_runs,
            receiver_side: None,
            hessian_diagonal: None,
            preconditioner: None,
            lbfgs: Lbfgs::new(settings.memory),
            full_steps: true,
            x: vec![0.0; n],
            misfit: 0.0,
            g: vec![0.0; n],
            iteration: 0,
            history: Vec::new(),
            memory_bytes: 0,
            compute,
            device,
            others,
            generation: AtomicU64::new(0),
            pace: Pace::default(),
            work: Mutex::new(Work::default()),
            setup_seconds: None,
            cell_updates,
            order,
            points,
            kernels,
            subnormals,
        };
        inversion.setup_seconds = speed::since(clock);
        inversion.start_stage()?;
        Ok(inversion)
    }

    /// The shots, one per source.
    pub fn shots(&self) -> &[Shot] {
        &self.shots
    }

    /// The model as it now stands.
    pub fn model(&self) -> &Model {
        &self.model
    }

    /// The misfit at the start of each stage begun, as that stage measures it.
    pub fn stage_misfits(&self) -> &[f64] {
        &self.stage_misfits
    }

    /// Iterations done.
    pub fn iteration(&self) -> usize {
        self.iteration
    }

    /// Each iteration's record.
    pub fn history(&self) -> &[Iteration] {
        &self.history
    }

    /// The most memory held at once so far, counted from the arrays
    /// ([`crate::memory::Plan::inversion_memory`] works it out beforehand).
    pub fn memory_bytes(&self) -> usize {
        self.memory_bytes
    }

    /// The device the runs step on, if not the CPU: its name.
    pub fn device(&self) -> Option<&str> {
        self.device.as_deref()
    }

    /// The stages, each with its misfit.
    pub fn stages(&self) -> &[StageConfig] {
        &self.stages
    }

    /// The stage under way, counted from 0.
    pub fn stage(&self) -> usize {
        self.stage
    }

    /// Starts stage `s` from the model as it stands: each shot's misfit as the stage measures
    /// it, and L-BFGS afresh, since the pairs it learnt describe another misfit.
    pub fn begin_stage(&mut self, s: usize) -> Result<()> {
        ensure!(
            s < self.stages.len(),
            "there is no stage {s}; the inversion has {}",
            self.stages.len()
        );
        let measure = Measure::of(&self.stages[s], &self.settings, self.source_frequency);
        for shot in &mut self.shots {
            shot.misfit = shot.measured(measure.clone())?;
        }
        self.stage = s;
        self.lbfgs.clear();
        self.start_stage()
    }

    /// The misfit, gradient and preconditioner the stage under way starts from, at the model
    /// as it stands.
    fn start_stage(&mut self) -> Result<()> {
        let s = self.stage;
        self.illuminate_from_receivers(s as u64)?;
        self.estimate_hessian_diagonal(s as u64)?;
        let e = self.evaluate(&self.model)?;
        self.memory_bytes = self.memory_bytes.max(e.memory_bytes);
        ensure!(
            e.misfit.is_finite(),
            "the misfit isn't finite at the start of stage {s}"
        );
        self.misfit = e.misfit;
        self.g = e.gradient;
        self.preconditioner = self.preconditioner_for(&e.illumination);
        self.stage_misfits.push(e.misfit);
        // None of this stage's steps has been shortened yet.
        self.full_steps = true;
        Ok(())
    }

    /// The misfit of the model as it now stands.
    pub fn misfit(&self) -> f64 {
        self.misfit
    }

    /// The gradient of the misfit with respect to `p`'s relative change, m₀ ∂χ/∂m, at every
    /// interior node (for a quality factor with respect to 1/Q itself): zero where `p` may
    /// not change, None if it isn't inverted.
    pub fn gradient_of(&self, p: Parameter) -> Option<Vec<f32>> {
        let (_, nodes, range) = self.parts().find(|(q, ..)| *q == p)?;
        let mut g = vec![0.0; self.model.grid.interior_len()];
        for (&n, of) in nodes.iter().zip(&self.g[range]) {
            g[n] = *of as f32;
        }
        Some(g)
    }

    /// Unknowns: the inverted parameters at their free nodes.
    pub fn unknowns(&self) -> usize {
        self.x.len()
    }

    /// The inverted parameters and, for each, the nodes (interior indices) it may change at:
    /// the unknowns, in their order.
    pub fn free(&self) -> &[(Parameter, Vec<usize>)] {
        &self.free
    }

    /// Each inverted parameter with its free nodes and where its unknowns lie among them all.
    fn parts(&self) -> impl Iterator<Item = (Parameter, &[usize], Range<usize>)> {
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
    fn speeds_at(&self) -> impl Iterator<Item = (usize, [Option<usize>; 3])> + '_ {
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
    fn family_at(&self, n: usize, at: [Option<usize>; 3], x: &[f64]) -> ([f64; 3], [f64; 3]) {
        let q0 = self.family.of(self.start.medium(n));
        (q0, at.map(|a| a.map_or(0.0, |a| x[a])))
    }

    /// The model the unknowns `x` describe, within the bounds.
    pub fn model_at(&self, x: &[f64]) -> Model {
        let mut m = self.model.clone();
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
    /// last ([`Inversion::project_losses`]).
    fn project(&self, x: &mut [f64]) {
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
                            None => self.model.vp[n] as f64,
                        };
                        v = v.min(vp_n / 2f64.sqrt());
                    }
                    Parameter::Vp => {
                        let vs_free = vs.is_some_and(|v| self.free[v].1.binary_search(&n).is_ok());
                        if !vs_free {
                            let floor = 2f64.sqrt() * self.model.vs[n] as f64;
                            v = v.max(floor.min(m0).min(hi));
                        }
                    }
                    // (The impedances and Lamé parameters are projected as a family.)
                    _ => {}
                }
                x[offsets[f] + i] = v / m0 - 1.0;
            }
        }
        self.project_losses(x, &offsets);
    }

    /// [`Inversion::project`] for the impedances or the Lamé parameters: the bounds stay in
    /// vp, vs and ρ ([`Parameter::held_as`]). At each node the model the unknowns describe
    /// is put within them as vp, vs and ρ are, vp first, then ρ, then vs, and vs at or below
    /// the projected vp/√2; where that moves the model, the unknowns are those of the model
    /// projected, and elsewhere they stay as they are, bit for bit, so that an unknown a bound
    /// doesn't hold isn't moved by rounding. Both speeds are free where vs is (check_settings),
    /// and ρ is held at its start or free, so every model projected has unknowns.
    fn project_family(&self, x: &mut [f64]) {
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
    fn project_losses(&self, x: &mut [f64], offsets: &[usize]) {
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
            None => self.model.values(p)[n] as f64,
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

    /// The misfit of `model`, summed over the shots: a forward run each.
    pub fn misfit_of(&self, model: &Model) -> Result<f64> {
        let clock = speed::clock();
        let here = Worker::Here(self.compute);
        let generation = self.generation.fetch_add(1, Ordering::Relaxed);
        let mut total = 0.0;
        spread(
            &self.workers(&here),
            self.shots.len(),
            "forward",
            &self.pace,
            |worker, _, s| {
                let shot = &self.shots[s];
                let traces = worker.forward(&shot.config, model, generation)?;
                shot.misfit.value(&traces)
            },
            |_, _, misfit| {
                total += misfit;
                Ok(())
            },
        )?;
        self.worked(clock, self.shots.len(), 0);
        Ok(total)
    }

    /// Counts `forward` forward runs and `gradients` gradient runs done since `clock`.
    fn worked(&self, clock: Option<Instant>, forward: usize, gradients: usize) {
        let mut work = self.work.lock().unwrap_or_else(PoisonError::into_inner);
        work.forward += forward;
        work.gradients += gradients;
        if let Some(seconds) = speed::since(clock) {
            *work.seconds.get_or_insert(0.0) += seconds;
        }
    }

    /// How fast its runs went so far, once there is a clock to say: their time and their
    /// work in forward runs, a gradient counted as [`speed::gradient_runs`] says for where
    /// the inversion's own runs step. Spread over workers, it is all of theirs together.
    pub fn speed(&self) -> Option<Speed> {
        let work = self.work.lock().unwrap_or_else(PoisonError::into_inner);
        let gradient = speed::gradient_runs(self.device.is_some(), &self.strategy());
        let runs = work.forward as f64 + work.gradients as f64 * gradient;
        Some(Speed {
            shared: work.shared,
            ..Speed::new(work.seconds?, self.cell_updates, runs)
        })
    }

    /// Says that other work stepped on the machine's CPU while its runs were timed (a run
    /// server's other runs), so that its speed says so ([`Speed::shared`]).
    pub fn shared_cpu(&self) {
        self.work
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .shared = true;
    }

    /// The shots spread over workers since this was last asked: which took which, and how
    /// long it took (none on a single worker).
    pub fn shots_taken(&self) -> Vec<crate::shots::Taken> {
        self.pace.drain()
    }

    /// The workers the shots spread over: `here`, the inversion's own, first.
    fn workers<'a>(&'a self, here: &'a Worker) -> Vec<&'a Worker> {
        std::iter::once(here).chain(&self.others).collect()
    }

    /// The misfit of `model`, its gradient with respect to the unknowns and the forward
    /// wavefields' energy at every node, summed over the shots.
    pub fn evaluate(&self, model: &Model) -> Result<Evaluation> {
        self.evaluate_holding(model, 0)
    }

    /// [`Inversion::evaluate`], while the caller holds `extra` bytes besides the inversion.
    fn evaluate_holding(&self, model: &Model, extra: usize) -> Result<Evaluation> {
        let clock = speed::clock();
        let n = model.grid.interior_len();
        let mut total = 0.0;
        let mut sums = self.zeros(n);
        let mut illumination = vec![0.0; n];
        let held = self.memory_held() + extra + 8 * (self.summed() + 1) * n;
        let here = Worker::Here(self.compute);
        let workers = self.workers(&here);
        // The most each worker here held in a run; they may all hold it at once.
        let mut largest = vec![0; workers.len()];
        let strategy = self.strategy();
        let generation = self.generation.fetch_add(1, Ordering::Relaxed);
        spread(
            &workers,
            self.shots.len(),
            "gradient",
            &self.pace,
            |worker, _, s| {
                let shot = &self.shots[s];
                let adjoint_source = |traces: &[Vec<f32>]| shot.misfit.evaluate(traces);
                worker.gradient(&shot.config, model, generation, adjoint_source, strategy)
            },
            |_, w, run: ShotGradient| {
                total += run.misfit;
                largest[w] = largest[w].max(run.memory_bytes);
                illumination
                    .iter_mut()
                    .zip(&run.illumination)
                    .for_each(|(a, b)| *a += b);
                sums.add(&run.velocities, run.loss.as_ref())
            },
        )?;
        self.worked(clock, 0, self.shots.len());
        Ok(Evaluation {
            misfit: total,
            gradient: self.unknowns_of(model, &sums),
            illumination,
            memory_bytes: held + largest.iter().sum::<usize>(),
        })
    }

    /// The largest relative change of any value from the unknowns as they stand to `x`; of a
    /// quality factor, the largest change of 1/Q itself.
    fn largest_change(&self, x: &[f64]) -> f64 {
        let mut largest = 0.0f64;
        for (p, _, range) in self.parts() {
            for (a, b) in x[range.clone()].iter().zip(&self.x[range]) {
                largest = largest.max(match p.loss() {
                    Some(_) => (a - b).abs(),
                    None => ((1.0 + a) / (1.0 + b) - 1.0).abs(),
                });
            }
        }
        largest
    }

    /// Whether a quality factor is among the unknowns.
    fn inverts_losses(&self) -> bool {
        self.free.iter().any(|(p, _)| p.loss().is_some())
    }

    /// Arrays on the nodes that hold what the unknowns are of ([`AtNodes`]): for vp, vs and ρ,
    /// and for 1/Qp and 1/Qs where a quality factor is an unknown.
    fn summed(&self) -> usize {
        if self.inverts_losses() { 5 } else { 3 }
    }

    /// Zeros at `n` nodes for what the unknowns are of.
    fn zeros(&self, n: usize) -> AtNodes {
        AtNodes::zeros(n, self.inverts_losses())
    }

    /// How a gradient run gets each shot's forward wavefield back (`[inversion] reconstruct`:
    /// left out, rebuilt from the band alone on the CPU and replayed from checkpoints on a
    /// device or spread over workers; always replayed in a model that attenuates). Every
    /// worker takes the same, so their gradients are alike bit for bit.
    pub fn strategy(&self) -> Strategy {
        let alone = self.device.is_none() && self.others.is_empty();
        if self.start.loss.is_none() && self.settings.reconstructs(alone) {
            Strategy::Reconstruct { segment: None }
        } else {
            Strategy::default()
        }
    }

    /// Bytes the inversion's own arrays hold: the observed traces, the model as it stands and
    /// the start, the free nodes, the unknowns, their gradient, the preconditioner and L-BFGS's
    /// pairs.
    fn memory_held(&self) -> usize {
        let observed: usize = self
            .shots
            .iter()
            .flat_map(|s| s.observed.iter())
            .map(Vec::len)
            .sum();
        let misfits: usize = self.shots.iter().map(|s| s.misfit.memory_bytes()).sum();
        let receiver_side = 8 * self.receiver_side.as_ref().map_or(0, Vec::len);
        let diagonal = 8 * self.hessian_diagonal.as_ref().map_or(0, Vec::len);
        let free: usize = self.free.iter().map(|(_, nodes)| nodes.len()).sum();
        4 * observed
            + misfits
            + receiver_side
            + diagonal
            + self.model.memory_bytes()
            + self.start.memory_bytes()
            + std::mem::size_of::<usize>() * free
            + 8 * (self.x.len() + self.g.len() + self.preconditioner.as_ref().map_or(0, Vec::len))
            + self.lbfgs.memory_bytes()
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
    /// factor. With `source_taper` each also takes its node's taper ([`Inversion::taper`]),
    /// another such factor, which does matter.
    fn preconditioner_for(&self, illumination: &[f64]) -> Option<Vec<f64>> {
        let mut p = self.untapered_preconditioner(illumination);
        if let (Some(p), Some(r)) = (p.as_mut(), self.settings.source_taper) {
            self.taper(p, r);
        }
        p
    }

    /// Multiplies each unknown's `p` by sin²(π d / 2r) for each source whose distance d from
    /// its node is less than `r`, a position several shots share counted once. Only the
    /// nodes within `r` of a source are visited.
    fn taper(&self, p: &mut [f64], r: f64) {
        let mut sources: Vec<[f64; 3]> = Vec::new();
        for shot in &self.shots {
            for source in &shot.config.sources {
                if !sources.contains(&source.position) {
                    sources.push(source.position);
                }
            }
        }
        let g = self.start.grid;
        // The nodes along an axis within `r` of `c`; the sources lie on the grid.
        let span = |c: f64, a: usize| {
            let lo = ((c - r) / g.h[a]).ceil().max(0.0);
            let hi = ((c + r) / g.h[a]).floor().min((g.n[a] - 1) as f64);
            (lo as usize)..=(hi as usize)
        };
        let parts: Vec<(&[usize], usize)> = self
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

    /// [`Inversion::preconditioner_for`] without the taper.
    fn untapered_preconditioner(&self, illumination: &[f64]) -> Option<Vec<f64>> {
        let unit = self.scale.iter().all(|&w| w == 1.0) && self.settings.source_taper.is_none();
        // Each unknown's parameter factor and what it is divided by: the diagonal, or the
        // source side of its node's illumination times, if it was estimated, the receivers'.
        let both = |n: usize| illumination[n] * self.receiver_side.as_ref().map_or(1.0, |r| r[n]);
        let energy: Vec<f64> = match &self.hessian_diagonal {
            Some(d) => d.clone(),
            None => self
                .free
                .iter()
                .flat_map(|(_, nodes)| nodes.iter().map(|&n| both(n)))
                .collect(),
        };
        let factors = || {
            self.free
                .iter()
                .zip(&self.scale)
                .flat_map(|((_, nodes), &w)| std::iter::repeat_n(w, nodes.len()))
        };
        let max = energy.iter().copied().fold(0.0, f64::max);
        // What each unknown's energy is taken relative to: the largest of all, or with
        // `hessian_balance` its parameter's largest.
        let mut maxima = Vec::with_capacity(energy.len());
        let balance = self.hessian_diagonal.is_some() && self.settings.hessian_balance;
        for (_, nodes, range) in self.parts() {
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

    /// The Gauss–Newton Hessian of the misfit with respect to the unknowns at `model`, applied
    /// to `v`: JᵀWJ v summed over the shots, exact for the L2 misfit, to round-off. Per shot a
    /// Born run of the model change `v` describes ([`crate::born`]) and a gradient run driven
    /// by its traces weighed by the misfit's Hessian ([`Misfit::gauss_newton_source`]). Where
    /// the residuals vanish, it is the Hessian itself. The gradient run replays the forward
    /// wavefield from checkpoints whatever `reconstruct` says, as [`Inversion::hessian_product`]
    /// does: rebuilt backwards, its drift made the products 1.4·10⁻⁵ asymmetric, against
    /// 1.5·10⁻⁶ replayed.
    pub fn gauss_newton_product(&self, model: &Model, v: &[f64]) -> Result<Vec<f64>> {
        let AtNodes { speeds, losses } = self.change_of(model, v)?;
        let mut change = Change::from_velocities(model, speeds.each_ref().map(Vec::as_slice));
        change.loss = losses;
        let mut sums = self.zeros(model.grid.interior_len());
        for shot in &self.shots {
            let mut sim = Simulation::with_model(&shot.config, model.clone())?;
            let scattered = match self.compute {
                Compute::Cpu => born(&mut sim, &change)?,
                #[cfg(unix)]
                Compute::Device(open) => crate::cuda::born(&mut sim, &change, open()?)?,
            };
            let source = shot.misfit.gauss_newton_source(&scattered.traces)?;
            let adjoint_source = |_: &[Vec<f32>]| Ok((0.0, source));
            let replayed = Strategy::default();
            let run = gradient_here(self.compute, &shot.config, model, adjoint_source, replayed)?;
            sums.add(&run.velocities, run.loss.as_ref())?;
        }
        Ok(self.unknowns_of(model, &sums))
    }

    /// The Hessian of the misfit with respect to the unknowns at `model`, applied to `v`, the
    /// second-order terms included ([`crate::hessian`]): exact for the L2 misfit, to
    /// round-off, at any residual. Per shot a forward, a Born and two adjoint runs, the
    /// forward wavefields replayed from checkpoints whatever `reconstruct` says. At zero
    /// residual it is [`Inversion::gauss_newton_product`].
    pub fn hessian_product(&self, model: &Model, v: &[f64]) -> Result<Vec<f64>> {
        let AtNodes { speeds, losses } = self.change_of(model, v)?;
        let speeds = speeds.each_ref().map(Vec::as_slice);
        let mut change = Change::from_velocities(model, speeds);
        change.loss = losses;
        let mut sums = self.zeros(model.grid.interior_len());
        // Where the unknowns aren't vp and vs, the gradient in vp, vs and ρ too, for the
        // change of variables' own curvature.
        let mut gradient = (self.family != Family::Velocities)
            .then(|| AtNodes::zeros(model.grid.interior_len(), false));
        for shot in &self.shots {
            let mut sim = Simulation::with_model(&shot.config, model.clone())?;
            let adjoint_source = |r: &crate::receiver::Receivers| shot.misfit.evaluate(&r.traces);
            let curvature = |d: &[Vec<f32>]| shot.misfit.gauss_newton_source(d);
            let product = match self.compute {
                Compute::Cpu => {
                    hessian_product(&mut sim, &change, adjoint_source, curvature, None)?
                }
                #[cfg(unix)]
                Compute::Device(open) => crate::cuda::hessian_product(
                    &mut sim,
                    &change,
                    adjoint_source,
                    curvature,
                    None,
                    open()?,
                )?,
            };
            sums.add(&product.velocities(model, speeds), product.losses())?;
            if let Some(g) = &mut gradient {
                g.add(&product.gradient.velocities(model), None)?;
            }
        }
        let mut out = self.unknowns_of(model, &sums);
        if let Some(g) = gradient {
            self.add_curvature(model, &g, v, &mut out);
        }
        Ok(out)
    }

    /// Adds to the product `out` of the Hessian in the impedances or the Lamé parameters with
    /// `v` what the change of variables' second derivatives make of the gradient `g` in vp,
    /// vs and ρ at `model`'s nodes: Σᵢ gᵢ ∂²vᵢ/∂yⱼ∂yₖ vⱼ for the unknowns y = q/q₀ - 1, as
    /// [`crate::hessian::Product::velocities`] adds the conversion from ρ, λ and μ.
    fn add_curvature(&self, model: &Model, g: &AtNodes, v: &[f64], out: &mut [f64]) {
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
    fn change_of(&self, model: &Model, v: &[f64]) -> Result<AtNodes> {
        ensure!(
            v.len() == self.x.len(),
            "{} values for {} unknowns",
            v.len(),
            self.x.len()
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
    /// [`Inversion::change_of`].
    fn unknowns_of(&self, model: &Model, derivative: &AtNodes) -> Vec<f64> {
        if self.family != Family::Velocities {
            let mut out = vec![0.0; self.x.len()];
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
        let mut out = Vec::with_capacity(self.x.len());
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

    /// Estimates the Gauss–Newton Hessian's diagonal in the model as it stands, if the
    /// inversion divides by it, with signs drawn from `seed`.
    fn estimate_hessian_diagonal(&mut self, seed: u64) -> Result<()> {
        let probes = self.settings.hessian_probes;
        if probes == 0 || self.water_level.is_none() {
            return Ok(());
        }
        self.hessian_diagonal = None;
        let (diagonal, peak) = self.gauss_newton_diagonal(&self.model, probes, seed)?;
        self.memory_bytes = self.memory_bytes.max(peak);
        self.hessian_diagonal = Some(diagonal);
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
    fn gauss_newton_diagonal_with(
        &self,
        model: &Model,
        probes: usize,
        draw: &mut dyn FnMut() -> f64,
    ) -> Result<(Vec<f64>, usize)> {
        let clock = speed::clock();
        let n = model.grid.interior_len();
        let mut diagonal = vec![0.0; self.x.len()];
        // Besides the inversion: the diagonal and one probe's sums over the shots.
        let held = self.memory_held() + 8 * diagonal.len() + 8 * self.summed() * n;
        let mut peak = held;
        for _ in 0..probes {
            let mut sums = self.zeros(n);
            for shot in &self.shots {
                // A gradient run as a shot's own, on the same device and with the forward
                // wavefield got back the same way, driven by the probe instead of a residual.
                let run = gradient_here(
                    self.compute,
                    &shot.config,
                    model,
                    |_| Ok((0.0, shot.misfit.probe(draw))),
                    self.strategy(),
                )?;
                peak = peak.max(held + run.memory_bytes);
                sums.add(&run.velocities, run.loss.as_ref())?;
            }
            let probe = self.unknowns_of(model, &sums);
            for (d, g) in diagonal.iter_mut().zip(probe) {
                *d += g * g / probes as f64;
            }
        }
        self.worked(clock, 0, probes * self.shots.len());
        let sigma = self.settings.hessian_smoothing;
        if sigma > 0.0 {
            // The values, the region's indicator and a row's worth of scratch, on the grid.
            peak = peak.max(self.memory_held() + 8 * diagonal.len() + 8 * 2 * n);
            for (_, nodes, range) in self.parts() {
                smooth_within(&model.grid, nodes, &mut diagonal[range], sigma);
            }
        }
        Ok((diagonal, peak))
    }

    /// Estimates the receivers' side of the illumination in the model as it stands, if the
    /// inversion asks for it, with signs drawn from `seed`.
    fn illuminate_from_receivers(&mut self, seed: u64) -> Result<()> {
        if self.receiver_runs == 0 || self.water_level.is_none() {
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
        let (energy, peak) = self.receiver_energy(&self.model, self.receiver_runs, &mut sign)?;
        self.memory_bytes = self.memory_bytes.max(peak);
        self.receiver_side = Some(energy);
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
    fn receiver_energy(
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
        self.worked(clock, runs.max(1), 0);
        Ok((energy, peak))
    }

    /// One iteration, or None if no step along the L-BFGS direction (or, after a restart,
    /// down the gradient) lowers the misfit.
    ///
    /// A trial of the search is a forward run per shot, and the gradient at the step taken a
    /// gradient run per shot, whose forward part is the trial's run again. A step L-BFGS
    /// scales by its pairs is mostly taken whole, so its first trial is a gradient run at
    /// once: taken, it is the iteration's gradient, and the trial's runs are saved, a forward
    /// run in the five or six a gradient run costs ([`speed::gradient_runs`]); shortened, the
    /// gradient run's way back was for nothing, so the searches after it start with a forward
    /// run again until such a step is taken whole. A stage's first step, the gradient scaled
    /// to `initial_step`, is a guess, tried with a forward run. The misfits, steps and models
    /// are the same bits either way, a gradient run's misfit being its forward run's.
    pub fn iterate(&mut self) -> Result<Option<Iteration>> {
        let mut lbfgs = std::mem::take(&mut self.lbfgs);
        // Whether L-BFGS scales this step by its pairs, and whether its first trial is then
        // a gradient run.
        let scaled = !lbfgs.is_empty();
        let eager = scaled && self.full_steps;
        // What an eager first trial holds besides the inversion, whose L-BFGS pairs are out
        // of it for the search; the trial's model and gradient while its step may be taken;
        // and the most memory that run held.
        let searching = lbfgs.memory_bytes() + search_bytes(self.x.len());
        let mut first: Option<(Model, Evaluation)> = None;
        let mut peak = 0;
        let mut tried = 0;
        let step = {
            let this = &*self;
            line_search(
                &mut lbfgs,
                &this.x,
                this.misfit,
                &this.g,
                this.preconditioner.as_deref(),
                this.limits,
                |t| this.project(t),
                |t| {
                    tried += 1;
                    // A trial that wasn't taken: nothing of it is held through another's run.
                    first = None;
                    let model = this.model_at(t);
                    if tried == 1 && eager {
                        let extra = searching + model.memory_bytes();
                        // A gradient run that fails is left to the forward run to speak
                        // for, as a search without it would have.
                        if let Ok(e) = this.evaluate_holding(&model, extra) {
                            let misfit = e.misfit;
                            peak = e.memory_bytes;
                            first = Some((model, e));
                            return Ok(misfit);
                        }
                    }
                    this.misfit_of(&model)
                },
            )
        };
        self.lbfgs = lbfgs;
        self.memory_bytes = self.memory_bytes.max(peak);
        let Some(step) = step? else {
            return Ok(None);
        };
        let (model, evaluation) = match first {
            // The step is the first trial, whose gradient is made.
            Some(taken) if step.trials == 1 => taken,
            _ => {
                let model = self.model_at(&step.x);
                // Besides the inversion: the step and the model it leads to.
                let extra = 8 * step.x.len() + model.memory_bytes();
                let evaluation = self.evaluate_holding(&model, extra)?;
                (model, evaluation)
            }
        };
        // A search that dropped the pairs took a guess's step, which says nothing of theirs.
        let whole = (scaled && !step.restarted).then_some(step.trials == 1);
        let it = self.take(step, model, evaluation, true)?;
        if let Some(whole) = whole {
            self.full_steps = whole;
        }
        Ok(Some(it))
    }

    /// Moves to `step`, `model` its model and `evaluation` its misfit and gradient there, and
    /// records the iteration. `remember`: whether L-BFGS learns from the change.
    fn take(
        &mut self,
        step: Step,
        model: Model,
        evaluation: Evaluation,
        remember: bool,
    ) -> Result<Iteration> {
        let Evaluation {
            misfit,
            gradient,
            illumination,
            memory_bytes,
        } = evaluation;
        self.memory_bytes = self.memory_bytes.max(memory_bytes);
        ensure!(
            misfit.is_finite(),
            "the misfit isn't finite after iteration {}",
            self.iteration + 1
        );
        let largest_change = self.largest_change(&step.x);
        if remember {
            let s: Vec<f64> = step.x.iter().zip(&self.x).map(|(a, b)| a - b).collect();
            let y: Vec<f64> = gradient.iter().zip(&self.g).map(|(a, b)| a - b).collect();
            self.lbfgs.update(s, y);
        }
        self.preconditioner = self.preconditioner_for(&illumination);
        self.x = step.x;
        self.g = gradient;
        self.misfit = misfit;
        self.model = model;
        self.iteration += 1;
        let it = Iteration {
            iteration: self.iteration,
            stage: self.stage,
            misfit,
            step: step.length,
            trials: step.trials,
            largest_change,
            memory: self.lbfgs.len(),
            restarted: step.restarted,
        };
        self.history.push(it.clone());
        Ok(it)
    }

    /// One truncated Newton iteration in place of L-BFGS's: the direction from
    /// [`truncated_cg`] on `curvature`'s Hessian products at the model as it stands (at most
    /// `max_products`, to a relative residual of `tolerance`), preconditioned as L-BFGS's,
    /// scaled so that no value changes by more than `max_step`; Armijo backtracking along it
    /// from the whole step; then the gradient at the accepted model. L-BFGS's memory is left
    /// alone. None if no step lowers the misfit, with the inner solve.
    pub fn newton_iterate(
        &mut self,
        curvature: Curvature,
        max_products: usize,
        tolerance: f64,
    ) -> Result<(Option<Iteration>, Inner)> {
        let project = |t: &mut [f64]| self.project(t);
        let Some(pinned) = pinned_unknowns(&self.x, &self.g, project) else {
            let inner = truncated_cg(&self.g, &[], None, 0, tolerance, |_| unreachable!())?;
            return Ok((None, inner));
        };
        let model = self.model.clone();
        let inner = truncated_cg(
            &self.g,
            &pinned,
            self.preconditioner.as_deref(),
            max_products,
            tolerance,
            |v| match curvature {
                Curvature::GaussNewton => self.gauss_newton_product(&model, v),
                Curvature::Full => self.hessian_product(&model, v),
            },
        )?;
        let mut d = inner.direction.clone();
        let largest = d.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        if largest == 0.0 || dot(&self.g, &d) >= 0.0 {
            return Ok((None, inner));
        }
        if largest > self.limits.max {
            let scale = self.limits.max / largest;
            d.iter_mut().for_each(|v| *v *= scale);
        }
        let mut tries = Tries::default();
        let found = {
            let this = &*self;
            armijo(
                &this.x,
                this.misfit,
                &this.g,
                &d,
                |t| this.project(t),
                |t| this.misfit_of(&this.model_at(t)),
                &mut tries,
            )
        };
        let Some((x, value, length)) = found else {
            return match tries.last_error {
                Some(e) if tries.errors == tries.trials => Err(e),
                _ => Ok((None, inner)),
            };
        };
        let model = self.model_at(&x);
        let extra = 8 * x.len() + model.memory_bytes();
        let evaluation = self.evaluate_holding(&model, extra)?;
        let step = Step {
            x,
            value,
            length,
            trials: tries.trials,
            restarted: false,
        };
        let it = self.take(step, model, evaluation, false)?;
        Ok((Some(it), inner))
    }

    /// Holds the model fixed at every node `keep` turns down, besides those `fixed_above` and
    /// `fixed_below` hold: for a study whose free region isn't a range of depths. Then the
    /// gradient and preconditioner afresh for the unknowns left (one gradient run per shot),
    /// and L-BFGS's memory dropped. The model must not have moved from the start.
    pub fn hold(&mut self, keep: impl Fn(usize) -> bool) -> Result<()> {
        ensure!(
            self.iteration == 0,
            "the free nodes change only before the first iteration"
        );
        let mut mask = Vec::with_capacity(self.x.len());
        for (_, nodes) in &mut self.free {
            mask.extend(nodes.iter().map(|&n| keep(n)));
            nodes.retain(|&n| keep(n));
        }
        let mut kept = mask.iter();
        self.x.retain(|_| *kept.next().unwrap());
        if let Some(h) = &mut self.hessian_diagonal {
            let mut kept = mask.iter();
            h.retain(|_| *kept.next().unwrap());
        }
        self.lbfgs.clear();
        let e = self.evaluate(&self.model)?;
        self.memory_bytes = self.memory_bytes.max(e.memory_bytes);
        self.misfit = e.misfit;
        self.g = e.gradient;
        self.preconditioner = self.preconditioner_for(&e.illumination);
        Ok(())
    }

    /// The gradient with respect to the unknowns at the model as it stands.
    pub fn gradient(&self) -> &[f64] {
        &self.g
    }

    /// The diagonal preconditioner the directions are multiplied by, if any.
    pub fn preconditioner(&self) -> Option<&[f64]> {
        self.preconditioner.as_deref()
    }

    /// What `invert` writes after each iteration, into `out`: the model as it stands
    /// ([`Model::write`]) and `inversion.json`, with the settings, every stage begun and the
    /// misfit it started from, every iteration, the most memory held so far, why the
    /// inversion stopped early (`stopped`), if it did, and how fast its runs went so far
    /// ([`Inversion::speed`]).
    pub fn write_outputs(&self, out: &Path, stopped: Option<&str>) -> Result<()> {
        std::fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
        self.model.write(out)?;
        let stages: Vec<serde_json::Value> = self
            .stages
            .iter()
            .zip(&self.stage_misfits)
            .map(|(stage, misfit)| {
                serde_json::json!({
                    "max_frequency": stage.max_frequency,
                    "misfit": stage.misfit,
                    "iterations": stage.iterations,
                    "starting_misfit": misfit,
                })
            })
            .collect();
        let mut summary = serde_json::json!({
            "settings": self.settings,
            "unknowns": self.unknowns(),
            "starting_misfit": self.stage_misfits[0],
            "stages": stages,
            "iterations": self.history,
            "memory_bytes": self.memory_bytes,
            "device": self.device,
            "stopped": stopped,
            "points": self.points,
            "order": self.order,
            "kernels": self.kernels,
            "setup_seconds": self.setup_seconds,
        });
        if !self.subnormals.kept() {
            summary["subnormals"] = serde_json::json!(self.subnormals);
        }
        if let Some(speed) = self.speed() {
            speed::merge(&mut summary, &speed);
        }
        std::fs::write(
            out.join("inversion.json"),
            serde_json::to_string_pretty(&summary)? + "\n",
        )?;
        Ok(())
    }
}

/// The run `cfg` describes with its operator, time step and layers held at the starting
/// model `start`'s, and that run set up on `start`.
fn fixed_operator(cfg: &Config, start: &Model) -> Result<(Config, Simulation)> {
    // Optimised coefficients follow the model's slowest wave unless pinned; pin them where
    // the start puts them (the band is capped at 0.9π, which 2/0.9 points per wavelength gives).
    let mut fixed = cfg.clone();
    if cfg.scheme.coefficients == Coefficients::Optimised && cfg.scheme.optimised_for.is_none() {
        let unpinned = Simulation::with_model(cfg, start.clone())?;
        fixed.scheme.optimised_for = Some(unpinned.info.points_per_wavelength.max(2.0 / 0.9));
    }
    // Where the model attenuates, the mechanisms too: left to each shot they would follow
    // its own wavelet, and with them what the model's speeds mean.
    if start.loss.is_some() {
        fixed.pin_attenuation()?;
    }
    let first = Simulation::with_model(&fixed, start.clone())?;
    let dt = first.solver.dt();
    fixed.time.dt = Some(dt);
    fixed.time.courant = None;
    // The fastest wave the scheme steps: the model's, or where it attenuates that of infinite
    // frequency, as a run of the start damps its layers.
    let mechanisms = first.solver.relaxation().map(|r| &r.mechanisms);
    fixed.boundary.pml_vp_max = Some(
        cfg.boundary
            .pml_vp_max
            .unwrap_or_else(|| start.fastest(mechanisms)),
    );
    Ok((fixed, first))
}

/// Each shot of the run `fixed` on the starting model `start`, against its `observed` traces
/// as `measure` measures the misfit.
fn set_up_shots(
    fixed: &Config,
    start: &Model,
    observed: Vec<Observed>,
    measure: &Measure,
) -> Result<Vec<Shot>> {
    let mut shots = Vec::with_capacity(observed.len());
    for (s, observed) in observed.into_iter().enumerate() {
        let config = fixed.shot(s)?;
        let sim = Simulation::with_model(&config, start.clone())?;
        let r = &sim.receivers;
        observed.check(&sim).with_context(|| format!("shot {s}"))?;
        let observed = Arc::new(observed.traces);
        let (components, samples) = (r.components.clone(), r.samples);
        let interval = sim.info.sample_interval;
        let misfit = shot_misfit(
            measure.clone(),
            s,
            &config,
            &observed,
            &components,
            samples,
            interval,
        )
        .with_context(|| format!("shot {s}"))?;
        shots.push(Shot {
            index: s,
            config,
            observed,
            misfit,
            components,
            samples,
            interval,
        });
    }
    Ok(shots)
}

/// The nodes each of `settings`'s parameters may change at, outside the layers of `solver`
/// (set up on `start`) and between the fixed depths; vs and Qs not where `start` is fluid,
/// and nothing there with `fixed_fluids`.
fn free_nodes(
    settings: &InversionConfig,
    start: &Model,
    solver: &Solver,
) -> Result<Vec<(Parameter, Vec<usize>)>> {
    // The nodes each parameter may change at.
    let g = start.grid;
    let [nx, ny, nz] = g.n;
    let fixed_depth = settings.fixed_above.unwrap_or(f64::NEG_INFINITY);
    let fixed_bottom = settings.fixed_below.unwrap_or(f64::INFINITY);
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
                    let held = start.vs[n] == 0.0 && (shear || settings.fixed_fluids);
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
fn bounds(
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
fn onto_the_edge(mut start: Model) -> Model {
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
fn loss_range(settings: &InversionConfig, start: &Model, p: Parameter) -> Result<[f64; 2]> {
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

/// The misfit `measure` sets up for shot `shot`, run as `config` says, with the receivers'
/// offsets from its source and the mutes as that shot applies them, if it mutes.
fn shot_misfit(
    mut measure: Measure,
    shot: usize,
    config: &Config,
    observed: &Arc<Vec<Vec<f32>>>,
    components: &[crate::receiver::Component],
    samples: usize,
    interval: f64,
) -> Result<Misfit> {
    let offsets = if measure.mutes.is_empty() {
        Vec::new()
    } else {
        measure.mutes = crate::misfit::for_shot(&measure.mutes, shot);
        crate::misfit::offsets(config)?
    };
    Misfit::new(measure, observed, components, samples, interval, &offsets)
}

/// The next number of a SplitMix64 sequence (Steele, Lea & Flood 2014): reproducible signs
/// without a dependency.
fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Smooths `values`, one for each of `nodes` (interior indices), with a Gaussian of width
/// `sigma` metres along every axis, within those nodes: the smoothed values over the smoothed
/// indicator, so that the region's edges aren't pulled towards the zeros outside it.
fn smooth_within(grid: &Grid, nodes: &[usize], values: &mut [f64], sigma: f64) {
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

/// One shot's observed traces, in the layout of [`crate::receiver::Receivers::traces`], with
/// what is known of how they were recorded.
#[derive(Clone, Debug, Default)]
pub struct Observed {
    pub traces: Vec<Vec<f32>>,
    /// Each component's array shape, (receivers, samples), if it came from a file.
    pub shapes: Option<Vec<Vec<usize>>>,
    /// The sample times, if known (`time.npy`).
    pub times: Option<Vec<f32>>,
}

impl From<Vec<Vec<f32>>> for Observed {
    fn from(traces: Vec<Vec<f32>>) -> Self {
        Self {
            traces,
            ..Self::default()
        }
    }
}

impl Observed {
    /// The traces `run` wrote into `dir`: `<component>.npy` for every component the
    /// configuration records, and `time.npy` if it is there.
    pub fn load(cfg: &Config, dir: &Path) -> Result<Self> {
        let mut traces = Vec::new();
        let mut shapes = Vec::new();
        for c in &cfg.receivers.components {
            let path = dir.join(format!("{}.npy", c.name()));
            let (shape, data) =
                npy::read(&path).with_context(|| format!("reading {}", path.display()))?;
            traces.push(data);
            shapes.push(shape);
        }
        let time = dir.join("time.npy");
        let times = if time.is_file() {
            Some(npy::read(&time)?.1)
        } else {
            None
        };
        Ok(Self {
            traces,
            shapes: Some(shapes),
            times,
        })
    }

    /// Fails unless these traces fit `sim`'s receivers: every component, each (receivers,
    /// samples), sampled at the same times.
    pub fn check(&self, sim: &Simulation) -> Result<()> {
        let r = &sim.receivers;
        let want = [r.points.len(), r.samples];
        let hint = "observed and synthetic traces must share their sampling: give both runs \
                    the same [time] dt and record_every";
        ensure!(
            self.traces.len() == r.components.len(),
            "{} observed components for the {} recorded",
            self.traces.len(),
            r.components.len()
        );
        for (c, t) in r.components.iter().zip(&self.traces) {
            ensure!(
                t.len() == want[0] * want[1],
                "{} holds {} values for {} receivers × {} samples; {hint}",
                c.name(),
                t.len(),
                want[0],
                want[1]
            );
        }
        if let Some(shapes) = &self.shapes {
            for (c, shape) in r.components.iter().zip(shapes) {
                ensure!(
                    shape[..] == want[..],
                    "{}.npy has shape {shape:?}, not (receivers, samples) = {want:?}",
                    c.name()
                );
            }
        }
        if let Some(times) = &self.times {
            let synthetic = sim.sample_times();
            let off = times.len() != synthetic.len()
                || times.iter().zip(&synthetic).any(|(&a, &b)| {
                    (a as f64 - b).abs() > 1e-6 * sim.info.duration.max(1.0) + 1e-5 * b.abs()
                });
            ensure!(
                !off,
                "the observed traces are sampled at other times; {hint}"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Truncated conjugate gradients: on a positive definite matrix, preconditioned or not,
    /// they solve H d = -g in at most n products, with the quadratic model's change ½gᵀd; with
    /// unknowns pinned they solve on the others and leave those at zero; on an indefinite
    /// matrix whose first direction has negative curvature they return -Pg, flagged.
    #[test]
    fn truncated_conjugate_gradients_solve_newtons_equations() {
        let h = [
            [4.0, 1.0, 0.5, 0.0],
            [1.0, 3.0, 0.2, 0.1],
            [0.5, 0.2, 2.0, 0.3],
            [0.0, 0.1, 0.3, 1.0],
        ];
        let apply = |h: [[f64; 4]; 4], v: &[f64]| -> Result<Vec<f64>> {
            Ok(h.iter().map(|row| dot(row, v)).collect())
        };
        let g = [1.0, -2.0, 0.5, 3.0];
        for p in [None, Some([0.25, 0.5, 1.0, 2.0])] {
            let inner = truncated_cg(
                &g,
                &[false; 4],
                p.as_ref().map(|p| &p[..]),
                10,
                1e-12,
                |v| apply(h, v),
            )
            .unwrap();
            let hd = apply(h, &inner.direction).unwrap();
            let r: f64 = hd.iter().zip(&g).map(|(a, b)| (a + b).abs()).sum();
            assert!(r < 1e-10, "{r}");
            assert!(inner.products <= 4 && !inner.negative_curvature);
            assert!((inner.predicted - 0.5 * dot(&g, &inner.direction)).abs() < 1e-12);
        }
        let pinned = [false, true, false, false];
        let inner = truncated_cg(&g, &pinned, None, 10, 1e-12, |v| apply(h, v)).unwrap();
        assert_eq!(inner.direction[1], 0.0);
        let hd = apply(h, &inner.direction).unwrap();
        for i in [0, 2, 3] {
            assert!((hd[i] + g[i]).abs() < 1e-10, "{i}: {}", hd[i] + g[i]);
        }
        let mut indefinite = h;
        indefinite[0][0] = -40.0;
        let p = [0.5, 0.5, 0.5, 0.5];
        let inner = truncated_cg(
            &[1.0, 0.0, 0.0, 0.0],
            &[false; 4],
            Some(&p),
            10,
            1e-12,
            |v| apply(indefinite, v),
        )
        .unwrap();
        assert!(inner.negative_curvature && inner.products == 1);
        assert_eq!(inner.direction, vec![-0.5, 0.0, 0.0, 0.0]);
    }

    /// Minimises with L-BFGS and the line search as Inversion does, from `x`, returning the
    /// end point and the iterations it took.
    fn minimise(
        mut x: Vec<f64>,
        f: impl Fn(&[f64]) -> (f64, Vec<f64>),
        project: impl Fn(&mut [f64]),
        limits: StepLimits,
        tolerance: f64,
    ) -> (Vec<f64>, usize) {
        let mut lbfgs = Lbfgs::new(5);
        let (mut value, mut g) = f(&x);
        for it in 0..500 {
            if norm(&g) < tolerance {
                return (x, it);
            }
            let Some(step) = line_search(&mut lbfgs, &x, value, &g, None, limits, &project, |t| {
                Ok(f(t).0)
            })
            .unwrap() else {
                return (x, it);
            };
            let (v, g_new) = f(&step.x);
            assert_eq!(v, step.value);
            let s = step.x.iter().zip(&x).map(|(a, b)| a - b).collect();
            let y = g_new.iter().zip(&g).map(|(a, b)| a - b).collect();
            lbfgs.update(s, y);
            (x, value, g) = (step.x, v, g_new);
        }
        (x, 500)
    }

    const FREE: StepLimits = StepLimits {
        initial: 0.5,
        max: 10.0,
    };

    /// On a quadratic, L-BFGS with enough memory finds the minimum in few iterations.
    #[test]
    fn minimises_a_quadratic() {
        // f = ½ xᵀ A x - bᵀ x with A = diag(1..5) plus a coupling, minimum A⁻¹ b.
        let a = |x: &[f64]| -> Vec<f64> {
            (0..5)
                .map(|i| {
                    (i + 1) as f64 * x[i]
                        + 0.3 * if i > 0 { x[i - 1] } else { 0.0 }
                        + 0.3 * if i < 4 { x[i + 1] } else { 0.0 }
                })
                .collect()
        };
        let b = [1.0, -2.0, 0.5, 3.0, 1.0];
        let f = |x: &[f64]| {
            let ax = a(x);
            (
                0.5 * dot(x, &ax) - dot(&b, x),
                ax.iter().zip(&b).map(|(p, q)| p - q).collect(),
            )
        };
        let (x, its) = minimise(vec![0.0; 5], f, |_| {}, FREE, 1e-10);
        let residual: Vec<f64> = a(&x).iter().zip(&b).map(|(p, q)| p - q).collect();
        assert!(norm(&residual) < 1e-10, "{residual:?}");
        assert!(its < 20, "{its} iterations");
    }

    /// The Rosenbrock valley defeats steepest descent; L-BFGS gets to (1, 1).
    #[test]
    fn minimises_rosenbrock() {
        let f = |x: &[f64]| {
            let (a, b) = (x[0], x[1]);
            (
                (1.0 - a).powi(2) + 100.0 * (b - a * a).powi(2),
                vec![
                    -2.0 * (1.0 - a) - 400.0 * a * (b - a * a),
                    200.0 * (b - a * a),
                ],
            )
        };
        let (x, its) = minimise(vec![-1.2, 1.0], f, |_| {}, FREE, 1e-8);
        assert!(
            (x[0] - 1.0).abs() < 1e-6 && (x[1] - 1.0).abs() < 1e-6,
            "{x:?} after {its}"
        );
        assert!(its < 100, "{its} iterations");
    }

    /// With the minimum outside a box, the projected iterations end on the box's face.
    #[test]
    fn stays_within_bounds() {
        let f = |x: &[f64]| {
            let target = [2.0, -3.0];
            (
                (x[0] - target[0]).powi(2) + (x[1] - target[1]).powi(2),
                vec![2.0 * (x[0] - target[0]), 2.0 * (x[1] - target[1])],
            )
        };
        let project = |x: &mut [f64]| x.iter_mut().for_each(|v| *v = v.clamp(-1.0, 1.0));
        let (x, _) = minimise(vec![0.0, 0.0], f, project, FREE, 1e-12);
        assert!(
            (x[0] - 1.0).abs() < 1e-9 && (x[1] + 1.0).abs() < 1e-9,
            "{x:?}"
        );
    }

    /// The first step, with nothing to scale it by, changes no unknown by more than the
    /// initial limit; later ones by no more than the maximum.
    #[test]
    fn steps_within_their_limits() {
        let mut lbfgs = Lbfgs::new(3);
        let x = [0.0, 0.0];
        let g = [4.0, -1.0];
        let limits = StepLimits {
            initial: 0.02,
            max: 0.1,
        };
        let step = line_search(
            &mut lbfgs,
            &x,
            1.0,
            &g,
            None,
            limits,
            |_| {},
            |t| Ok(1.0 + dot(&g, t)),
        )
        .unwrap()
        .unwrap();
        assert!((step.x[0] + 0.02).abs() < 1e-15 && (step.x[1] - 0.005).abs() < 1e-15);
        // A pair that says the curvature is tiny asks for a huge step: capped at max.
        assert!(lbfgs.update(vec![1.0, 0.0], vec![1e-6, 0.0]));
        let step = line_search(
            &mut lbfgs,
            &x,
            1.0,
            &g,
            None,
            limits,
            |_| {},
            |t| Ok(1.0 + dot(&g, t)),
        )
        .unwrap()
        .unwrap();
        let largest = step.x.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        assert!((largest - 0.1).abs() < 1e-12, "{:?}", step.x);
    }

    #[test]
    fn keeps_only_pairs_with_positive_curvature() {
        let mut lbfgs = Lbfgs::new(2);
        assert!(!lbfgs.update(vec![1.0, 0.0], vec![-1.0, 0.0]));
        assert!(!lbfgs.update(vec![1.0, 0.0], vec![0.0, 1.0]));
        for i in 0..3 {
            assert!(lbfgs.update(vec![1.0, i as f64], vec![2.0, i as f64]));
        }
        assert_eq!(lbfgs.len(), 2);
        // Without pairs the direction is steepest descent.
        assert_eq!(Lbfgs::new(2).direction(&[1.0, -2.0], None), vec![-1.0, 2.0]);
        // And with a preconditioner, the preconditioned steepest descent.
        assert_eq!(
            Lbfgs::new(2).direction(&[1.0, -2.0], Some(&[0.5, 2.0])),
            vec![-0.5, 4.0]
        );
    }

    /// The oldest pair goes first; NaN or non-positive curvature, or no memory, keeps none;
    /// with one pair and a preconditioner the direction is the two-loop recursion by hand.
    #[test]
    fn remembers_the_newest_pairs_and_scales_by_the_preconditioner() {
        let pairs = [
            (vec![1.0, 0.0], vec![2.0, 0.5]),
            (vec![0.0, 1.0], vec![0.3, 3.0]),
            (vec![1.0, 1.0], vec![1.5, 1.0]),
        ];
        let mut three = Lbfgs::new(2);
        for (s, y) in pairs.clone() {
            assert!(three.update(s, y));
        }
        let mut last_two = Lbfgs::new(2);
        for (s, y) in pairs[1..].iter().cloned() {
            last_two.update(s, y);
        }
        let g = [0.7, -1.1];
        assert_eq!(three.direction(&g, None), last_two.direction(&g, None));
        assert!(!three.update(vec![f64::NAN, 1.0], vec![1.0, 1.0]));
        assert!(!Lbfgs::new(0).update(vec![1.0], vec![1.0]));

        let (s, y) = (vec![1.0, 2.0], vec![3.0, 1.0]);
        let p = [0.5, 4.0];
        let mut one = Lbfgs::new(3);
        one.update(s.clone(), y.clone());
        let rho = 1.0 / dot(&y, &s);
        let a = rho * dot(&s, &g);
        let q: Vec<f64> = g.iter().zip(&y).map(|(g, y)| g - a * y).collect();
        let py: Vec<f64> = y.iter().zip(&p).map(|(y, p)| y * p).collect();
        let gamma = dot(&s, &y) / dot(&y, &py);
        let r: Vec<f64> = q.iter().zip(&p).map(|(q, p)| gamma * p * q).collect();
        let b = rho * dot(&y, &r);
        let want: Vec<f64> = r.iter().zip(&s).map(|(r, s)| -(r + s * (a - b))).collect();
        let got = one.direction(&g, Some(&p));
        assert!(
            got.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-12),
            "{got:?}"
        );
    }

    /// A factor w on the preconditioner is a change of variables x = D z, D = diag(√w): the
    /// direction with γ D² P and pairs (s, y) is D times the direction for z, with pairs
    /// (D⁻¹ s, D y), gradient D g and γ P.
    #[test]
    fn preconditioner_factors_change_variables() {
        let pairs = [
            (vec![0.3, -0.2, 0.5], vec![1.1, -0.4, 0.9]),
            (vec![-0.1, 0.4, 0.2], vec![0.2, 1.3, 0.1]),
        ];
        let g = [0.7, -1.1, 0.4];
        let p = [0.5, 4.0, 1.5];
        let w = [1.0, 0.09, 2.5];
        let d: Vec<f64> = w.iter().map(|w: &f64| w.sqrt()).collect();
        let (mut x, mut z) = (Lbfgs::new(5), Lbfgs::new(5));
        for (s, y) in &pairs {
            x.update(s.clone(), y.clone());
            z.update(
                s.iter().zip(&d).map(|(s, d)| s / d).collect(),
                y.iter().zip(&d).map(|(y, d)| y * d).collect(),
            );
        }
        let wp: Vec<f64> = w.iter().zip(&p).map(|(w, p)| w * p).collect();
        let dg: Vec<f64> = g.iter().zip(&d).map(|(g, d)| g * d).collect();
        let direct = x.direction(&g, Some(&wp));
        let changed = z.direction(&dg, Some(&p));
        for ((a, b), d) in direct.iter().zip(&changed).zip(&d) {
            assert!((a - b * d).abs() < 1e-14, "{direct:?} {changed:?}");
        }
    }

    /// Trials that can't be computed count as too long; only if every one fails is that an
    /// error.
    #[test]
    fn shortens_steps_it_cannot_compute() {
        let mut lbfgs = Lbfgs::new(2);
        let g = [1.0];
        let step = line_search(
            &mut lbfgs,
            &[0.0],
            1.0,
            &g,
            None,
            FREE,
            |_| {},
            |t| {
                if t[0] < -0.2 {
                    bail!("unphysical")
                } else {
                    Ok(1.0 + t[0])
                }
            },
        )
        .unwrap()
        .unwrap();
        assert!(
            step.x[0] >= -0.2 && step.x[0] < 0.0 && step.trials > 1,
            "{step:?}"
        );
        let e = line_search(
            &mut lbfgs,
            &[0.0],
            1.0,
            &g,
            None,
            FREE,
            |_| {},
            |_| bail!("no disk"),
        );
        assert!(e.is_err());
        let nan = line_search(
            &mut lbfgs,
            &[0.0],
            1.0,
            &g,
            None,
            FREE,
            |_| {},
            |_| Ok(f64::NAN),
        );
        assert!(nan.unwrap().is_none());
    }

    /// With the minimum on a face of the box, the search slides along the face to it rather
    /// than stopping where the gradient first points out of the box.
    #[test]
    fn slides_along_a_bound() {
        let f = |x: &[f64]| {
            let target = [2.0, 0.3];
            (
                (x[0] - target[0]).powi(2) + 4.0 * (x[1] - target[1]).powi(2),
                vec![2.0 * (x[0] - target[0]), 8.0 * (x[1] - target[1])],
            )
        };
        let project = |x: &mut [f64]| x.iter_mut().for_each(|v| *v = v.clamp(-1.0, 1.0));
        let (x, _) = minimise(vec![0.9, -0.8], f, project, FREE, 1e-12);
        assert!(
            (x[0] - 1.0).abs() < 1e-12 && (x[1] - 0.3).abs() < 1e-6,
            "{x:?}"
        );
    }

    /// A direction from a memory that misleads: the search drops it and goes downhill.
    #[test]
    fn falls_back_to_steepest_descent() {
        // The value rises steeply as soon as x₀ moves, which the gradient (0 along x₀) can't
        // tell; the remembered pair mixes x₀ into the direction, so only steepest descent,
        // along x₁ alone, finds a lower value.
        let value = |t: &[f64]| 1.0 + 1e3 * t[0].abs() + t[1];
        let mut lbfgs = Lbfgs::new(2);
        assert!(lbfgs.update(vec![1.0, 1.0], vec![1.0, 2.0]));
        let d = lbfgs.direction(&[0.0, 1.0], None);
        assert!(d[0] != 0.0 && d[1] < 0.0, "{d:?}");
        let step = line_search(
            &mut lbfgs,
            &[0.0, 0.0],
            1.0,
            &[0.0, 1.0],
            None,
            FREE,
            |_| {},
            |t| Ok(value(t)),
        )
        .unwrap()
        .unwrap();
        assert!(step.value < 1.0 && step.x[0] == 0.0, "{step:?}");
        assert!(step.restarted && lbfgs.is_empty() && step.trials > 8);
    }

    /// A direction that doesn't go downhill and a value that never falls: no step.
    #[test]
    fn gives_up_when_nothing_lowers_the_value() {
        let mut lbfgs = Lbfgs::new(2);
        let step = line_search(
            &mut lbfgs,
            &[0.0],
            1.0,
            &[1.0],
            None,
            FREE,
            |_| {},
            |_| Ok(2.0),
        );
        assert!(step.unwrap().is_none());
        assert!(
            line_search(
                &mut lbfgs,
                &[0.0],
                1.0,
                &[0.0],
                None,
                FREE,
                |_| {},
                |_| Ok(0.0)
            )
            .unwrap()
            .is_none()
        );
    }

    use crate::config::{Config, MisfitKind};
    use crate::model::Model;

    /// A small survey: one explosion, two receivers on the free surface.
    fn survey(layers: &str, extra: &str) -> Config {
        Config::from_toml(&format!(
            r#"
            [grid]
            points = [16, 16, 14]
            spacing = 10.0
            [time]
            duration = 0.03
            dt = 1e-3
            [boundary]
            pml_width = 4
            {layers}
            [[source]]
            position = [80.0, 80.0, 60.0]
            explosion = 1e12
            wavelet = {{ kind = "ricker", frequency = 25.0 }}
            [receivers]
            components = ["vx", "vz"]
            [[receivers.point]]
            position = [60.0, 80.0, 0.0]
            [[receivers.point]]
            position = [100.0, 80.0, 0.0]
            [inversion]
            observed = "observed"
            {extra}
            "#
        ))
        .unwrap()
    }

    const SOLID: &str = "[[model.layer]]\ntop = 0.0\nvp = 2000.0\nvs = 1300.0\nrho = 2000.0";

    fn start(cfg: &Config) -> Model {
        Model::from_config(Simulation::grid(cfg).unwrap(), &cfg.model, Path::new(".")).unwrap()
    }

    /// The traces the configuration's own model records, shaped and timed as run writes them.
    fn recorded(cfg: &Config) -> Observed {
        let mut sim = Simulation::new(cfg, Path::new(".")).unwrap();
        sim.run(None, false).unwrap();
        let r = &sim.receivers;
        Observed {
            shapes: Some(vec![vec![r.points.len(), r.samples]; r.components.len()]),
            times: Some(sim.sample_times().iter().map(|&t| t as f32).collect()),
            traces: sim.receivers.traces,
        }
    }

    fn setup(cfg: &Config) -> Result<Inversion> {
        let settings = cfg.inversion.clone().unwrap();
        Inversion::new(
            cfg,
            start(cfg),
            vec![recorded(cfg)],
            &settings,
            Compute::Cpu,
        )
    }

    /// An inversion counts its runs in forward runs as the planner does, a gradient as
    /// `speed::gradient_runs`: the preconditioner's runs at the start (the receivers' forward
    /// runs, or a gradient run per probe and shot), the start's gradient per shot, and each
    /// forward run of the line search.
    #[test]
    fn counts_its_runs_in_forward_runs() {
        let cfg = survey(SOLID, "receiver_runs = 3\nparameters = [\"vs\"]");
        let inv = setup(&cfg).unwrap();
        let gradient = speed::gradient_runs(false, &inv.strategy());
        assert_eq!(inv.strategy(), Strategy::Reconstruct { segment: None });
        let s = inv.speed().unwrap();
        assert_eq!(s.forward_runs, 3.0 + gradient);
        assert_eq!(s.cell_updates, 16 * 16 * 14 * 30);
        assert!(s.wall_seconds > 0.0 && inv.setup_seconds.unwrap() > 0.0);
        inv.misfit_of(&inv.model.clone()).unwrap();
        let more = inv.speed().unwrap();
        assert_eq!(more.forward_runs, 4.0 + gradient);
        assert!(more.wall_seconds > s.wall_seconds);
        let probed = setup(&survey(SOLID, "hessian_probes = 2\nreconstruct = false")).unwrap();
        let gradient = speed::gradient_runs(false, &Strategy::default());
        assert_eq!(probed.speed().unwrap().forward_runs, 3.0 * gradient);
    }

    /// A search's first trial made as a gradient run changes the runs and nothing else. An
    /// inversion whose searches all start with a forward run, one that follows the rule, and
    /// one that makes the first trial a gradient run wherever L-BFGS has pairs, have the same
    /// misfits, steps, gradients and models, bit for bit. A first trial taken saves the
    /// trial's forward run; one shortened costs a gradient run more, and the rule's next
    /// search then starts with a forward run. A stage's first search, a guess's, starts with
    /// a forward run whatever.
    #[test]
    fn a_first_trial_as_the_gradient_run_changes_the_runs_and_nothing_else() {
        let truth = survey(&SOLID.replace("1300.0", "1350.0"), "");
        // A first step too long for the misfit to fall, so that the first search shortens it.
        let cfg = survey(SOLID, "initial_step = 0.2\nmax_step = 0.2");
        let settings = cfg.inversion.clone().unwrap();
        let make = || {
            let observed = vec![recorded(&truth)];
            Inversion::new(&cfg, start(&cfg), observed, &settings, Compute::Cpu).unwrap()
        };
        let runs = |inv: &Inversion| {
            let work = inv.work.lock().unwrap();
            (work.forward, work.gradients)
        };
        let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        let state = |inv: &Inversion| {
            let m = &inv.model;
            let model: Vec<u32> = [&m.vp, &m.vs, &m.rho]
                .into_iter()
                .flatten()
                .map(|v| v.to_bits())
                .collect();
            let pairs: Vec<_> = inv
                .lbfgs
                .pairs
                .iter()
                .map(|(s, y)| (bits(s), bits(y)))
                .collect();
            let preconditioner = inv.preconditioner.as_deref().map(bits);
            let history = format!("{:?}", inv.history);
            (
                (bits(&inv.x), bits(&inv.g), inv.misfit.to_bits()),
                (model, pairs, preconditioner, history),
            )
        };
        // Whether the next search's first trial is a gradient run.
        let eager = |inv: &Inversion| inv.full_steps && !inv.lbfgs.is_empty();
        let (mut plain, mut ruled, mut always) = (make(), make(), make());
        assert!(ruled.full_steps && !eager(&ruled));
        let (mut saved, mut spent, mut held_back) = (0, 0, 0);
        for _ in 0..7 {
            plain.full_steps = false;
            always.full_steps = true;
            let (scaled, was, held) = (!ruled.lbfgs.is_empty(), eager(&ruled), ruled.full_steps);
            assert_eq!(eager(&always), scaled);
            let before = [runs(&plain), runs(&ruled), runs(&always)];
            let it = plain.iterate().unwrap().expect("a step");
            ruled.iterate().unwrap().expect("a step");
            always.iterate().unwrap().expect("a step");
            assert!(state(&plain) == state(&ruled), "iteration {}", it.iteration);
            assert!(
                state(&plain) == state(&always),
                "iteration {}",
                it.iteration
            );
            let since = |inv: &Inversion, before: (usize, usize)| {
                let now = runs(inv);
                (now.0 - before.0, now.1 - before.1)
            };
            // A forward run a trial and the gradient where the search ends; with the first
            // trial a gradient run, its forward run saved, or a gradient run more.
            let took = |eager: bool| match (eager, it.trials) {
                (false, trials) => (trials, 1),
                (true, 1) => (0, 1),
                (true, trials) => (trials - 1, 2),
            };
            assert_eq!(since(&plain, before[0]), took(false));
            assert_eq!(since(&always, before[2]), took(scaled));
            assert_eq!(since(&ruled, before[1]), took(was));
            // The rule learns from the steps the pairs scaled alone.
            let learnt = if scaled && !it.restarted {
                it.trials == 1
            } else {
                held
            };
            assert_eq!(ruled.full_steps, learnt, "iteration {}", it.iteration);
            saved += usize::from(was && it.trials == 1);
            spent += usize::from(was && it.trials > 1);
            held_back += usize::from(scaled && !was);
        }
        assert!(
            saved > 0 && spent > 0 && held_back > 0,
            "{saved} saved, {spent} spent, {held_back} held back: {:?}",
            plain.history
        );
        // A new stage starts from a guess, with none of its steps shortened.
        assert!(!ruled.lbfgs.is_empty());
        ruled.full_steps = false;
        ruled.begin_stage(0).unwrap();
        assert!(ruled.full_steps && !eager(&ruled));
    }

    /// vs stays zero in a water layer; the time step and the layers are fixed at the start's;
    /// the illumination preconditions every unknown.
    #[test]
    fn keeps_fluids_fluid_and_the_time_step_and_layers_fixed() {
        let water = "[[model.layer]]\ntop = 0.0\nvp = 1500.0\nvs = 0.0\nrho = 1000.0\n\
                     [[model.layer]]\ntop = 30.0\nvp = 2000.0\nvs = 1300.0\nrho = 2000.0";
        let cfg = survey(water, r#"parameters = ["vs", "vp"]"#);
        let inv = setup(&cfg).unwrap();
        let interior = 8 * 8 * 10; // 16 - 2·4 by 16 - 2·4 by 14 - 4 nodes
        let fluid = 8 * 8 * 3; // z = 0, 10, 20 m
        assert_eq!(inv.unknowns(), (interior - fluid) + interior);
        let shot = &inv.shots[0].config;
        assert_eq!(shot.time.dt, Some(1e-3));
        // The start's fastest node: band-limited layers overshoot past the rock's 2000 m/s
        // beside the water.
        let fastest = start(&cfg).vp_range()[1];
        assert!(fastest > 2000.0, "{fastest}");
        assert_eq!(shot.boundary.pml_vp_max, Some(fastest));
        let p = inv.preconditioner.as_ref().unwrap();
        assert_eq!(p.len(), inv.unknowns());
        assert!(p.iter().all(|&v| v.is_finite() && v > 0.0));
        // Pushed hard, vs in the fluid stays 0 and the model stays valid.
        let mut x = vec![0.5; inv.unknowns()];
        inv.project(&mut x);
        let m = inv.model_at(&x);
        assert!(m.vs[..16 * 16 * 3].iter().all(|&v| v == 0.0));
        m.validate().unwrap();
    }

    /// With `fixed_fluids` nothing changes in the water, however deep, and the rock's
    /// unknowns are those it had.
    #[test]
    fn fixed_fluids_hold_the_water() {
        let water = "[[model.layer]]\ntop = 0.0\nvp = 1500.0\nvs = 0.0\nrho = 1000.0\n\
                     [[model.layer]]\ntop = 30.0\nvp = 2000.0\nvs = 1300.0\nrho = 2000.0";
        let parameters = r#"parameters = ["vs", "vp", "rho"]"#;
        let free = setup(&survey(water, parameters)).unwrap();
        let cfg = survey(water, &format!("{parameters}\nfixed_fluids = true"));
        let inv = setup(&cfg).unwrap();
        let interior = 8 * 8 * 10;
        let fluid = 8 * 8 * 3; // z = 0, 10, 20 m
        assert_eq!(free.unknowns(), (interior - fluid) + 2 * interior);
        assert_eq!(inv.unknowns(), 3 * (interior - fluid));
        let mut x = vec![0.5; inv.unknowns()];
        inv.project(&mut x);
        let m = inv.model_at(&x);
        let water = 16 * 16 * 3;
        let s = start(&cfg);
        assert_eq!(m.vp[..water], s.vp[..water]);
        assert_eq!(m.rho[..water], s.rho[..water]);
        assert!(m.vs[..water].iter().all(|&v| v == 0.0));
        assert!(
            m.vp[water..]
                .iter()
                .zip(&s.vp[water..])
                .any(|(a, b)| a != b)
        );
        m.validate().unwrap();
    }

    /// `source_taper` multiplies each unknown's preconditioner by sin²(π d / 2r) within r of
    /// the source, d the node's distance from it: nothing at the source's own node, the
    /// preconditioner as it was from r out. Without other factors the preconditioner is the
    /// taper alone.
    #[test]
    fn the_source_taper_tapers_the_preconditioner() {
        let r = 30.0;
        let taper = |n: usize| {
            let [i, j, k] = [n % 16, (n / 16) % 16, n / (16 * 16)];
            let d = ((i as f64 * 10.0 - 80.0).powi(2)
                + (j as f64 * 10.0 - 80.0).powi(2)
                + (k as f64 * 10.0 - 60.0).powi(2))
            .sqrt();
            if d < r {
                maths::sin(std::f64::consts::FRAC_PI_2 * d / r).powi(2)
            } else {
                1.0
            }
        };
        let parameters = r#"parameters = ["vs", "rho"]"#;
        let lit = setup(&survey(SOLID, parameters)).unwrap();
        let tapered = format!("{parameters}\nsource_taper = {r}");
        let inv = setup(&survey(SOLID, &tapered)).unwrap();
        let bare = setup(&survey(SOLID, &format!("{tapered}\nprecondition = false"))).unwrap();
        assert!(
            setup(&survey(
                SOLID,
                &format!("{parameters}\nprecondition = false")
            ))
            .unwrap()
            .preconditioner
            .is_none()
        );
        let (p, q, t) = (
            lit.preconditioner.as_ref().unwrap(),
            inv.preconditioner.as_ref().unwrap(),
            bare.preconditioner.as_ref().unwrap(),
        );
        let (mut at_source, mut inside, mut outside) = (0, 0, 0);
        for (_, nodes, range) in inv.parts() {
            for (&n, u) in nodes.iter().zip(range) {
                let w = taper(n);
                assert!((t[u] - w).abs() <= 1e-15, "{n}: {} {w}", t[u]);
                assert!(
                    (q[u] - p[u] * w).abs() <= 1e-12 * p[u],
                    "{n}: {} {}",
                    q[u],
                    p[u]
                );
                if w == 0.0 {
                    at_source += 1;
                } else if w == 1.0 {
                    outside += 1;
                } else {
                    inside += 1;
                }
            }
        }
        // Two parameters, each at the source's node and at the 92 nodes less than three
        // spacings from it: 6 at one, 12 at √2, 8 at √3, 6 at 2, 24 at √5, 24 at √6 and 12 at
        // √8 spacings, all of them free.
        assert_eq!(
            (at_source, inside),
            (2, 2 * (6 + 12 + 8 + 6 + 24 + 24 + 12))
        );
        assert!(outside > inside);
        let refused = setup(&survey(SOLID, "source_taper = 0.0")).err().unwrap();
        assert!(refused.to_string().contains("source_taper"), "{refused}");
    }

    /// Only the depths from `fixed_above` down to `fixed_below` are free, `fixed_below`'s own
    /// excluded; a `fixed_below` that leaves nothing free is refused.
    #[test]
    fn frees_only_the_depths_between_the_fixed_ones() {
        let cfg = survey(
            SOLID,
            "parameters = [\"vs\"]\nfixed_above = 20.0\nfixed_below = 50.0",
        );
        let inv = setup(&cfg).unwrap();
        assert_eq!(inv.unknowns(), 8 * 8 * 3); // z = 20, 30 and 40 m
        let (_, nodes) = &inv.free[0];
        assert!(nodes.iter().all(|&n| (2..5).contains(&(n / (16 * 16)))));
        let none = survey(SOLID, "fixed_above = 50.0\nfixed_below = 50.0");
        let msg = format!("{:#}", setup(&none).err().unwrap());
        assert!(msg.contains("nothing is free"), "{msg}");
    }

    /// The gradient on the grid: the unknowns' gradient at the free nodes, zero elsewhere, and
    /// nothing for a parameter that isn't inverted.
    #[test]
    fn puts_the_gradient_on_the_grid() {
        let cfg = survey(SOLID, r#"parameters = ["vs"]"#);
        let truth = survey(&SOLID.replace("1300.0", "1350.0"), "");
        let settings = cfg.inversion.clone().unwrap();
        let inv = Inversion::new(
            &cfg,
            start(&cfg),
            vec![recorded(&truth)],
            &settings,
            Compute::Cpu,
        )
        .unwrap();
        let g = inv.gradient_of(Parameter::Vs).unwrap();
        assert_eq!(g.len(), inv.model.grid.interior_len());
        let (_, nodes) = &inv.free[0];
        let free: f64 = nodes.iter().map(|&n| (g[n] as f64).abs()).sum();
        assert!(free > 0.0);
        let outside: f32 = (0..g.len())
            .filter(|n| nodes.binary_search(n).is_err())
            .map(|n| g[n].abs())
            .sum();
        assert_eq!(outside, 0.0);
        for (i, &n) in nodes.iter().enumerate() {
            assert_eq!(g[n], inv.g[i] as f32);
        }
        assert!(inv.gradient_of(Parameter::Vp).is_none());
    }

    /// The Hessian's products, Gauss–Newton's and the full one's at a residual, and the
    /// Gauss–Newton diagonal's probes on a device are the CPU's bit for bit, with checkpoints
    /// replayed on both, in a model that attenuates too; and so are the probes with the
    /// forward wavefield rebuilt on both, where `reconstruct = true` is written: they are
    /// gradient runs as the shots' are. (Until 2026-12-22 a device's probes replayed whatever
    /// it said, so its preconditioner then wasn't the CPU's.)
    #[cfg(unix)]
    #[test]
    fn the_hessians_products_and_probes_on_the_kernels_are_the_cpus_bit_for_bit() {
        for quality in ["", "\nqp = 50.0\nqs = 30.0"] {
            let cfg = survey(
                &format!("{SOLID}{quality}\n[scheme]\norder = 4"),
                "parameters = [\"vp\", \"vs\", \"rho\"]\nfixed_above = 20.0\nreconstruct = false",
            );
            let mut model = start(&cfg);
            model.vs.iter_mut().for_each(|v| *v *= 0.95);
            model.rho.iter_mut().for_each(|v| *v *= 0.97);
            fn host() -> Result<Box<dyn crate::cuda::Device>> {
                Ok(Box::new(crate::cuda::Host::build()?))
            }
            let settings = cfg.inversion.clone().unwrap();
            let on = |compute, settings: &InversionConfig| {
                Inversion::new(&cfg, model.clone(), vec![recorded(&cfg)], settings, compute)
                    .unwrap()
            };
            let (cpu, device) = (
                on(Compute::Cpu, &settings),
                on(Compute::Device(host), &settings),
            );
            let mut rng = 5u64;
            let u: Vec<f64> = (0..cpu.unknowns())
                .map(|_| (splitmix64(&mut rng) >> 11) as f64 / (1u64 << 53) as f64)
                .collect();
            let bits = |v: Vec<f64>| v.into_iter().map(f64::to_bits).collect::<Vec<_>>();
            let gauss_newton =
                |inv: &Inversion| bits(inv.gauss_newton_product(&inv.model, &u).unwrap());
            let full = |inv: &Inversion| bits(inv.hessian_product(&inv.model, &u).unwrap());
            let diagonal =
                |inv: &Inversion| bits(inv.gauss_newton_diagonal(&inv.model, 2, 3).unwrap().0);
            assert!(
                gauss_newton(&cpu) == gauss_newton(&device),
                "Gauss–Newton's products{quality}"
            );
            let product = full(&cpu);
            assert!(product != gauss_newton(&cpu), "no residual to compare with");
            assert!(product == full(&device), "the full products{quality}");
            let replayed = diagonal(&cpu);
            assert!(
                replayed == diagonal(&device),
                "the probes' diagonal{quality}"
            );
            // A step back has no mechanisms' memory to undo, so only without attenuation.
            if quality.is_empty() {
                let rebuilding = InversionConfig {
                    reconstruct: Some(true),
                    ..settings.clone()
                };
                let (cpu, device) = (
                    on(Compute::Cpu, &rebuilding),
                    on(Compute::Device(host), &rebuilding),
                );
                assert_eq!(device.strategy(), Strategy::Reconstruct { segment: None });
                let rebuilt = diagonal(&cpu);
                assert!(rebuilt != replayed, "no drift to tell the two ways apart");
                assert!(
                    rebuilt == diagonal(&device),
                    "the probes' diagonal, rebuilt"
                );
            }
        }
    }

    /// On a device the inversion takes the CPU's steps bit for bit: the misfits, the
    /// gradients and the models, here on the GPU's kernels run by this CPU and, where there
    /// is one, by an OpenCL driver, with water so the free surface, the fluid and the sponge
    /// all act. On a device the gradient runs replay checkpoints unless `reconstruct = true`
    /// is written, and then they rebuild from the band as the CPU's do by default, bit for
    /// bit.
    #[cfg(unix)]
    #[test]
    fn an_inversion_on_the_kernels_is_the_cpus_bit_for_bit() {
        let water = |vs: &str| {
            format!(
                "[[model.layer]]\ntop = 0.0\nvp = 1500.0\nvs = 0.0\nrho = 1000.0\n\
                 [[model.layer]]\ntop = 30.0\nvp = 2000.0\nvs = {vs}\nrho = 2000.0"
            )
        };
        let truth = survey(&water("1350.0"), "");
        let run = |compute: Compute, extra: &str| {
            let cfg = survey(
                &water("1300.0"),
                &format!("parameters = [\"vp\", \"vs\"]\n{extra}"),
            );
            let settings = cfg.inversion.clone().unwrap();
            let mut inv = Inversion::new(
                &cfg,
                start(&cfg),
                vec![recorded(&truth)],
                &settings,
                compute,
            )
            .unwrap();
            let mut misfits = vec![inv.misfit()];
            for _ in 0..2 {
                misfits.push(inv.iterate().unwrap().expect("a step").misfit);
            }
            let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
            let g: Vec<u64> = inv.g.iter().map(|x| x.to_bits()).collect();
            (
                inv.strategy(),
                misfits,
                g,
                bits(&inv.model.vp),
                bits(&inv.model.vs),
            )
        };
        fn host() -> Result<Box<dyn crate::cuda::Device>> {
            Ok(Box::new(crate::cuda::Host::build()?))
        }
        let (on_cpu, misfits, g, vp, vs) = run(Compute::Cpu, "reconstruct = false");
        let (on_device, misfits_d, g_d, vp_d, vs_d) = run(Compute::Device(host), "");
        assert_eq!(on_cpu, Strategy::Checkpoints { every: None });
        assert_eq!(on_device, on_cpu);
        assert!(misfits[2] < misfits[0], "{misfits:?}");
        assert_eq!(misfits, misfits_d);
        assert!(g == g_d && vp == vp_d && vs == vs_d);
        let (rebuilt, misfits_r, g_r, vp_r, vs_r) = run(Compute::Cpu, "");
        let (rebuilt_d, misfits_rd, g_rd, vp_rd, vs_rd) =
            run(Compute::Device(host), "reconstruct = true");
        assert_eq!(rebuilt, Strategy::Reconstruct { segment: None });
        assert_eq!(rebuilt_d, rebuilt);
        assert_eq!(misfits_r, misfits_rd);
        assert!(g_r == g_rd && vp_r == vp_rd && vs_r == vs_rd);
        // And through an OpenCL driver, where one computes in double precision.
        fn opencl() -> Result<Box<dyn crate::cuda::Device>> {
            Ok(Box::new(crate::cuda::OpenCl::open_any()?))
        }
        let required = std::env::var_os(crate::cuda::REQUIRE_OPENCL).is_some();
        match crate::cuda::OpenCl::open_any() {
            Ok(device) if crate::cuda::Device::doubles(&device) && device.exact() => {
                eprintln!("and on {}", crate::cuda::Device::name(&device));
                drop(device);
                let (_, misfits_o, g_o, vp_o, vs_o) = run(Compute::Device(opencl), "");
                assert_eq!(misfits, misfits_o);
                assert!(g == g_o && vp == vp_o && vs == vs_o);
            }
            Ok(device) => eprintln!(
                "{} can't make the CPU's bits, skipped",
                crate::cuda::Device::name(&device)
            ),
            Err(e) if required => panic!("no OpenCL: {e:#}"),
            Err(e) => eprintln!("no OpenCL device to test on, skipped: {e:#}"),
        }
    }

    /// On a device an inversion holds at most one shot's gradient at a time, as its memory
    /// plan says ([`crate::memory::Inversions::gpu_device`]): each run, a gradient or a
    /// line-search trial, opens the device afresh and lets it go when done. Counted here on
    /// the GPU's kernels run by this CPU, less the operators' weights and readings the plan
    /// leaves out ([`crate::cuda::unplanned_gradient_bytes`]).
    #[cfg(unix)]
    #[test]
    fn an_inversion_holds_a_shots_gradient_at_a_time_on_the_device() {
        use std::sync::Mutex;
        use std::sync::atomic::AtomicUsize;
        static RUNS: Mutex<Vec<Arc<AtomicUsize>>> = Mutex::new(Vec::new());
        fn counted() -> Result<Box<dyn crate::cuda::Device>> {
            let bytes = Arc::new(AtomicUsize::new(0));
            RUNS.lock().unwrap().push(bytes.clone());
            let device = crate::cuda::Host::build()?;
            Ok(Box::new(crate::cuda::Counting {
                device,
                bytes,
                capacity: None,
            }))
        }
        // Without attenuation and with it, where the adjoint run keeps its relaxed strain
        // on the device besides.
        for (qp, qs) in [("", ""), ("qp = 300.0\n", "qp = 50.0\nqs = 35.0\n")] {
            let layers = |vs: &str| {
                format!(
                    "[[model.layer]]\ntop = 0.0\nvp = 1500.0\nvs = 0.0\nrho = 1000.0\n{qp}\
                     [[model.layer]]\ntop = 30.0\nvp = 2000.0\nvs = {vs}\nrho = 2000.0\n{qs}\
                     [[source]]\nposition = [60.0, 70.0, 60.0]\nexplosion = 1e12\n\
                     wavelet = {{ kind = \"ricker\", frequency = 25.0 }}"
                )
            };
            RUNS.lock().unwrap().clear();
            let truth = survey(&layers("1350.0"), "");
            let observed = (0..2).map(|s| recorded(&truth.shot(s).unwrap())).collect();
            let cfg = survey(&layers("1300.0"), "parameters = [\"vp\", \"vs\"]");
            let settings = cfg.inversion.clone().unwrap();
            let compute = Compute::Device(counted);
            let mut inv = Inversion::new(&cfg, start(&cfg), observed, &settings, compute).unwrap();
            inv.iterate().unwrap().expect("a step");
            let planned = crate::memory::preview(&cfg, crate::model::Files::Dir(Path::new(".")))
                .unwrap()
                .memory
                .invert
                .unwrap()
                .gpu_device;
            let unplanned: Vec<_> = inv
                .shots
                .iter()
                .map(|shot| {
                    let sim = Simulation::with_model(&shot.config, inv.model.clone()).unwrap();
                    crate::cuda::unplanned_gradient_bytes(&sim)
                })
                .collect();
            assert_eq!(unplanned[0], unplanned[1], "the shots' operators differ");
            let (weights, readings) = unplanned[0];
            let runs: Vec<usize> = RUNS
                .lock()
                .unwrap()
                .iter()
                .map(|b| b.load(Ordering::Relaxed))
                .collect();
            // The device opened to name it, the start's two gradients, a trial and two more.
            assert!(runs.len() >= 6, "{runs:?}");
            let most = runs.iter().max().unwrap();
            let receivers = crate::memory::GPU_RECEIVER_BUFFER as usize;
            assert_eq!(
                most - weights - readings + receivers,
                planned as usize,
                "{qs:?}"
            );
        }
    }

    /// Shots spread over workers give the inversion on one bit for bit, whichever worker
    /// takes which shot: here the CPU, the GPU's kernels run by this CPU, and a worker
    /// answering through pipes as `vibe-rations worker` does. A worker's failed job leaves it
    /// ready for the next.
    #[cfg(unix)]
    #[test]
    fn shots_spread_over_workers_invert_as_on_one_bit_for_bit() {
        use crate::shots::{Remote, serve};
        let layers = |vs: &str| {
            format!(
                "[[model.layer]]\ntop = 0.0\nvp = 1500.0\nvs = 0.0\nrho = 1000.0\n\
                 [[model.layer]]\ntop = 30.0\nvp = 2000.0\nvs = {vs}\nrho = 2000.0\n\
                 [[source]]\nposition = [60.0, 70.0, 60.0]\nexplosion = 1e12\n\
                 wavelet = {{ kind = \"ricker\", frequency = 25.0 }}\n\
                 [[source]]\nposition = [100.0, 90.0, 70.0]\nexplosion = 1e12\n\
                 wavelet = {{ kind = \"ricker\", frequency = 25.0 }}"
            )
        };
        let truth = survey(&layers("1350.0"), "");
        let observed = || (0..3).map(|s| recorded(&truth.shot(s).unwrap())).collect();
        fn host() -> Result<Box<dyn crate::cuda::Device>> {
            Ok(Box::new(crate::cuda::Host::build()?))
        }
        let piped = || {
            let (from_worker, to_inversion) = std::io::pipe().unwrap();
            let (from_inversion, to_worker) = std::io::pipe().unwrap();
            std::thread::spawn(move || {
                serve(from_inversion, to_inversion, Compute::Cpu, "a thread").unwrap()
            });
            let remote = Remote::over("a thread", Box::new(from_worker), Box::new(to_worker));
            remote.unwrap()
        };
        let run = |compute: Compute, others: Vec<Worker>, extra: &str| {
            let cfg = survey(
                &layers("1300.0"),
                &format!("parameters = [\"vp\", \"vs\"]\n{extra}"),
            );
            let settings = cfg.inversion.clone().unwrap();
            let mut inv = Inversion::new(
                &cfg,
                start(&cfg),
                observed(),
                &settings,
                Placement { compute, others },
            )
            .unwrap();
            let mut misfits = vec![inv.misfit()];
            for _ in 0..2 {
                misfits.push(inv.iterate().unwrap().expect("a step").misfit);
            }
            let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
            let g: Vec<u64> = inv.g.iter().map(|x| x.to_bits()).collect();
            let strategy = inv.strategy();
            (
                strategy,
                misfits,
                g,
                bits(&inv.model.vp),
                bits(&inv.model.vs),
            )
        };
        let alone = run(Compute::Cpu, Vec::new(), "reconstruct = false");
        assert!(alone.1[2] < alone.1[0], "{:?}", alone.1);
        let device = Worker::Here(Compute::Device(host));
        let spread = run(
            Compute::Cpu,
            vec![device, Worker::Process(Box::new(piped()))],
            "",
        );
        assert_eq!(spread, alone);
        let cpu = Worker::Here(Compute::Cpu);
        let spread = run(
            Compute::Device(host),
            vec![Worker::Process(Box::new(piped())), cpu],
            "",
        );
        assert_eq!(spread, alone);

        // A job that fails, here for a grid that isn't the model's, is reported, and the
        // worker takes the next.
        let worker = Worker::Process(Box::new(piped()));
        let shot = truth.shot(1).unwrap();
        let model = start(&shot);
        let mut wrong = shot.clone();
        wrong.grid.points[0] += 1;
        let e = worker.forward(&wrong, &model, 7).unwrap_err();
        assert!(format!("{e:#}").contains("grid"), "{e:#}");
        let traces = worker.forward(&shot, &model, 7).unwrap();
        let here = Worker::Here(Compute::Cpu)
            .forward(&shot, &model, 0)
            .unwrap();
        assert_eq!(traces, here);
    }

    /// A model that attenuates is inverted with Qp and Qs held: its gradient runs replay
    /// checkpoints whatever else runs beside them (a step there can't be taken back, so
    /// `reconstruct = true` is refused in words), the misfit falls, and spread over the CPU
    /// and a worker answering through pipes, which is sent what the model loses with its
    /// speeds, it is the inversion on one bit for bit; and so it is on the GPU's kernels,
    /// run here by this CPU, alone or beside the CPU.
    #[cfg(unix)]
    #[test]
    fn a_model_that_attenuates_is_inverted_replayed_and_over_workers_bit_for_bit() {
        use crate::shots::{Remote, serve};
        let layers = |vs: &str| {
            format!(
                "[[model.layer]]\ntop = 0.0\nvp = 1500.0\nvs = 0.0\nrho = 1000.0\nqp = 300.0\n\
                 [[model.layer]]\ntop = 30.0\nvp = 2000.0\nvs = {vs}\nrho = 2000.0\n\
                 qp = 50.0\nqs = 35.0\n\
                 [[source]]\nposition = [60.0, 70.0, 60.0]\nexplosion = 1e12\n\
                 wavelet = {{ kind = \"ricker\", frequency = 25.0 }}\n\
                 [[source]]\nposition = [100.0, 90.0, 70.0]\nexplosion = 1e12\n\
                 wavelet = {{ kind = \"ricker\", frequency = 18.0 }}"
            )
        };
        let truth = survey(&layers("1350.0"), "");
        let observed = || (0..3).map(|s| recorded(&truth.shot(s).unwrap())).collect();
        let piped = || {
            let (from_worker, to_inversion) = std::io::pipe().unwrap();
            let (from_inversion, to_worker) = std::io::pipe().unwrap();
            std::thread::spawn(move || {
                serve(from_inversion, to_inversion, Compute::Cpu, "a thread").unwrap()
            });
            let remote = Remote::over("a thread", Box::new(from_worker), Box::new(to_worker));
            remote.unwrap()
        };
        let set_up = |compute: Compute, others: Vec<Worker>, extra: &str| {
            let cfg = survey(
                &layers("1300.0"),
                &format!("parameters = [\"vp\", \"vs\"]\n{extra}"),
            );
            let settings = cfg.inversion.clone().unwrap();
            Inversion::new(
                &cfg,
                start(&cfg),
                observed(),
                &settings,
                Placement { compute, others },
            )
        };
        let run = |compute: Compute, others: Vec<Worker>| {
            let mut inv = set_up(compute, others, "").unwrap();
            assert_eq!(inv.strategy(), Strategy::Checkpoints { every: None });
            // Every shot steps the survey's medium, whatever its own wavelet.
            let (band, reference) = inv.shots[0].config.attenuation_band().unwrap();
            assert!(band[1] > 60.0 && reference == 25.0, "{band:?}, {reference}");
            for shot in &inv.shots {
                assert_eq!(shot.config.attenuation_band().unwrap(), (band, reference));
            }
            assert!(inv.model.loss.is_some());
            let mut misfits = vec![inv.misfit()];
            for _ in 0..2 {
                misfits.push(inv.iterate().unwrap().expect("a step").misfit);
            }
            // What the model loses is held, not inverted.
            assert_eq!(inv.model.loss, inv.start.loss);
            let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
            let g: Vec<u64> = inv.g.iter().map(|x| x.to_bits()).collect();
            (misfits, g, bits(&inv.model.vp), bits(&inv.model.vs))
        };
        let alone = run(Compute::Cpu, Vec::new());
        assert!(
            alone.0[2] < alone.0[1] && alone.0[1] < alone.0[0],
            "{:?}",
            alone.0
        );
        let cpu = || Worker::Here(Compute::Cpu);
        let spread = run(
            Compute::Cpu,
            vec![Worker::Process(Box::new(piped())), cpu()],
        );
        assert_eq!(spread, alone);
        fn host() -> Result<Box<dyn crate::cuda::Device>> {
            Ok(Box::new(crate::cuda::Host::build()?))
        }
        assert_eq!(run(Compute::Device(host), Vec::new()), alone);
        assert_eq!(run(Compute::Device(host), vec![cpu()]), alone);

        let refused = |inversion: Result<Inversion>| format!("{:#}", inversion.err().unwrap());
        for compute in [Compute::Cpu, Compute::Device(host)] {
            let rebuilt = refused(set_up(compute, Vec::new(), "reconstruct = true"));
            assert!(rebuilt.contains("can't be taken back"), "{rebuilt}");
            assert!(rebuilt.contains("reconstruct = true"), "{rebuilt}");
        }
    }

    /// The quality factors as unknowns beside the speeds, in a model whose solid starts with
    /// other Qp and Qs than the data's: the misfit falls, what the model loses moves, and
    /// the inversion is the same bit for bit alone on the CPU, spread over the CPU and a
    /// worker answering through pipes (which sends the gradient for 1/Qp and 1/Qs back with
    /// the rest), and on the GPU's kernels, run here by this CPU.
    #[cfg(unix)]
    #[test]
    fn the_quality_factors_are_inverted_over_workers_and_on_the_kernels_bit_for_bit() {
        use crate::shots::{Remote, serve};
        let layers = |vs: &str, qp: &str, qs: &str| {
            format!(
                "[[model.layer]]\ntop = 0.0\nvp = 1500.0\nvs = 0.0\nrho = 1000.0\nqp = 300.0\n\
                 [[model.layer]]\ntop = 30.0\nvp = 2000.0\nvs = {vs}\nrho = 2000.0\n\
                 qp = {qp}\nqs = {qs}\n\
                 [[source]]\nposition = [60.0, 70.0, 60.0]\nexplosion = 1e12\n\
                 wavelet = {{ kind = \"ricker\", frequency = 25.0 }}\n\
                 [[source]]\nposition = [100.0, 90.0, 70.0]\nexplosion = 1e12\n\
                 wavelet = {{ kind = \"ricker\", frequency = 18.0 }}"
            )
        };
        let truth = survey(&layers("1350.0", "30.0", "20.0"), "");
        let observed = || (0..3).map(|s| recorded(&truth.shot(s).unwrap())).collect();
        let piped = || {
            let (from_worker, to_inversion) = std::io::pipe().unwrap();
            let (from_inversion, to_worker) = std::io::pipe().unwrap();
            std::thread::spawn(move || {
                serve(from_inversion, to_inversion, Compute::Cpu, "a thread").unwrap()
            });
            let remote = Remote::over("a thread", Box::new(from_worker), Box::new(to_worker));
            remote.unwrap()
        };
        let run = |compute: Compute, others: Vec<Worker>| {
            let cfg = survey(
                &layers("1300.0", "50.0", "35.0"),
                "parameters = [\"vp\", \"vs\", \"qp\", \"qs\"]",
            );
            let settings = cfg.inversion.clone().unwrap();
            let mut inv = Inversion::new(
                &cfg,
                start(&cfg),
                observed(),
                &settings,
                Placement { compute, others },
            )
            .unwrap();
            assert_eq!(inv.strategy(), Strategy::Checkpoints { every: None });
            // Qs has no unknown in the water, Qp has one at every free node.
            let nodes = |p: Parameter| inv.free.iter().find(|(q, _)| *q == p).unwrap().1.len();
            assert!(nodes(Parameter::Qs) < nodes(Parameter::Qp));
            assert_eq!(nodes(Parameter::Qs), nodes(Parameter::Vs));
            let mut misfits = vec![inv.misfit()];
            for _ in 0..2 {
                misfits.push(inv.iterate().unwrap().expect("a step").misfit);
            }
            let (now, before) = (
                inv.model.loss.clone().unwrap(),
                inv.start.loss.clone().unwrap(),
            );
            assert!(now.p != before.p && now.s != before.s);
            inv.model.validate().unwrap();
            let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
            let g: Vec<u64> = inv.g.iter().map(|x| x.to_bits()).collect();
            (
                misfits,
                g,
                [&inv.model.vp, &inv.model.vs, &now.p, &now.s].map(|v| bits(v)),
            )
        };
        let alone = run(Compute::Cpu, Vec::new());
        assert!(
            alone.0[2] < alone.0[1] && alone.0[1] < alone.0[0],
            "{:?}",
            alone.0
        );
        let cpu = || Worker::Here(Compute::Cpu);
        let spread = run(
            Compute::Cpu,
            vec![Worker::Process(Box::new(piped())), cpu()],
        );
        assert_eq!(spread, alone);
        fn host() -> Result<Box<dyn crate::cuda::Device>> {
            Ok(Box::new(crate::cuda::Host::build()?))
        }
        assert_eq!(run(Compute::Device(host), Vec::new()), alone);
        assert_eq!(run(Compute::Device(host), vec![cpu()]), alone);
    }

    /// What a quality factor as an unknown needs is asked for in words before any wave is
    /// computed: a model that attenuates, a range of Q from 5 up with the start inside it,
    /// a range where the start loses nothing; and the Hessian's products and probes, made
    /// for vp, vs and ρ, refuse it.
    #[test]
    fn refuses_what_the_quality_factors_cannot_have() {
        let lossy = format!("{SOLID}\nqp = 60.0\nqs = 40.0");
        let e = |layers: &str, extra: &str| {
            format!("{:#}", setup(&survey(layers, extra)).err().unwrap())
        };
        let msg = e(SOLID, r#"parameters = ["vs", "qs"]"#);
        assert!(msg.contains("doesn't attenuate"), "{msg}");
        let msg = e(&lossy, "parameters = [\"qp\"]\nqp_range = [3.0, 100.0]");
        assert!(msg.contains("5 or more"), "{msg}");
        let msg = e(&lossy, "parameters = [\"qp\"]\nqp_range = [80.0, inf]");
        assert!(msg.contains("outside [80, inf]"), "{msg}");
        let msg = e(&lossy, "parameters = [\"qs\"]\nqs_range = [50.0, 20.0]");
        assert!(msg.contains("smallest quality factor"), "{msg}");
        let msg = e(
            &format!("{SOLID}\nqp = 60.0"),
            "parameters = [\"qp\", \"qs\"]",
        );
        assert!(msg.contains("loses nothing through qs"), "{msg}");
        // Given a range, shear may come to lose where it lost nothing.
        let inv = setup(&survey(
            &format!("{SOLID}\nqp = 60.0"),
            "parameters = [\"qs\"]\nqs_range = [20.0, inf]",
        ))
        .unwrap();
        assert_eq!(inv.bounds, vec![[0.0, 0.05]]);
    }

    /// The impedances or the Lamé parameters as unknowns, with ρ or without it: the model
    /// they describe is their family's ([`Family::velocities`]), the start's bit for bit at
    /// zero; the gradient is the derivative of the misfit; the Gauss–Newton product is the
    /// velocities' through the change of variables, Rᵀ H R with R its relative Jacobian at
    /// each node; and the full product is the gradient's derivative, which needs the change
    /// of variables' own curvature. The start differs from the model that recorded the data,
    /// so the residual and the gradient aren't zero.
    ///
    /// Measured (2026-12-22): the gradient within 7.6e-7 (Ip, Is, ρ), 4.9e-6 (λ, μ, ρ) and
    /// 7.4e-6 (Ip, Is) of extrapolated differences at h = 1e-2; the Gauss–Newton product the
    /// velocities' through R to 2e-16, the Born runs' sources being the same numbers; the
    /// full product the gradient's extrapolated differences to 4.1e-6, 8.5e-6 and 6.9e-6, and
    /// without the change of variables' curvature 2.9e-2 (Ip, Is, ρ).
    #[test]
    fn inverts_the_impedances_and_the_lame_parameters() {
        let layers = format!("{SOLID}\n[scheme]\norder = 4");
        let settings = |parameters: &str| {
            format!("parameters = {parameters}\nfixed_above = 20.0\nreconstruct = false")
        };
        let cfg = survey(&layers, &settings(r#"["vp", "vs", "rho"]"#));
        let mut model = start(&cfg);
        model.vp.iter_mut().for_each(|v| *v *= 0.98);
        model.vs.iter_mut().for_each(|v| *v *= 0.95);
        model.rho.iter_mut().for_each(|v| *v *= 0.97);
        let observed = recorded(&cfg);
        let new = |cfg: &Config| {
            let settings = cfg.inversion.clone().unwrap();
            Inversion::new(
                cfg,
                model.clone(),
                vec![observed.clone()],
                &settings,
                Compute::Cpu,
            )
            .unwrap()
        };
        let speeds = new(&cfg);
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        let apart = |a: &[f64], b: &[f64]| {
            let d: Vec<f64> = a.iter().zip(b).map(|(a, b)| a - b).collect();
            (dot(&d, &d) / dot(b, b)).sqrt()
        };
        for parameters in [
            r#"["ip", "is", "rho"]"#,
            r#"["lambda", "mu", "rho"]"#,
            r#"["ip", "is"]"#,
        ] {
            let inv = new(&survey(&layers, &settings(parameters)));
            let family = inv.family;
            assert_ne!(family, Family::Velocities);
            let n = inv.unknowns();
            assert_eq!(n % speeds.free[0].1.len(), 0);
            // Zero is the start, and elsewhere the model is the family's.
            let at_zero = inv.model_at(&vec![0.0; n]);
            assert_eq!(
                (&at_zero.vp, &at_zero.vs, &at_zero.rho),
                (&model.vp, &model.vs, &model.rho)
            );
            let x: Vec<f64> = (0..n).map(|i| 0.01 * ((i % 7) as f64 - 3.0)).collect();
            let moved = inv.model_at(&x);
            for (node, at) in inv.speeds_at() {
                let (q0, y) = inv.family_at(node, at, &x);
                let v = family.velocities([0, 1, 2].map(|k| q0[k] * (1.0 + y[k])));
                assert_eq!(
                    moved.medium(node),
                    v.map(|v| v as f32 as f64),
                    "{parameters}"
                );
            }

            // The gradient, down itself, against extrapolated differences of the misfit.
            let g = inv.evaluate(&model).unwrap().gradient;
            let largest = g.iter().fold(0.0f64, |m, v| m.max(v.abs()));
            let u: Vec<f64> = g.iter().map(|v| -v / largest).collect();
            let along = |h: f64| {
                let x: Vec<f64> = u.iter().map(|u| h * u).collect();
                inv.model_at(&x)
            };
            let misfit = |h: f64| inv.misfit_of(&along(h)).unwrap();
            let h = 1e-2;
            let [coarse, fine] = [h, h / 2.0].map(|h| (misfit(h) - misfit(-h)) / (2.0 * h));
            let predicted = dot(&g, &u);
            let gradient_error = ((4.0 * fine - coarse) / 3.0 - predicted).abs() / predicted.abs();

            // The Gauss–Newton product, through the change of variables, R v at each node.
            let three = parameters.contains("rho");
            let gauss_newton_error = if three {
                let mut w = vec![0.0; speeds.unknowns()];
                for (node, at) in inv.speeds_at() {
                    let r = family.relative_jacobian(model.medium(node), model.medium(node));
                    let (_, v) = inv.family_at(node, at, &u);
                    let (_, into) = speeds.speeds_at().find(|(n, _)| *n == node).unwrap();
                    for (i, row) in r.iter().enumerate() {
                        w[into[i].unwrap()] = dot(row, &v);
                    }
                }
                let hw = speeds.gauss_newton_product(&model, &w).unwrap();
                let mut through = vec![0.0; n];
                for (node, at) in inv.speeds_at() {
                    let r = family.relative_jacobian(model.medium(node), model.medium(node));
                    let (_, from) = speeds.speeds_at().find(|(n, _)| *n == node).unwrap();
                    let hw = from.map(|a| hw[a.unwrap()]);
                    for (k, a) in at.iter().enumerate() {
                        if let Some(a) = a {
                            through[*a] = (0..3).map(|i| r[i][k] * hw[i]).sum();
                        }
                    }
                }
                apart(&inv.gauss_newton_product(&model, &u).unwrap(), &through)
            } else {
                0.0
            };

            // The full product against the gradient's extrapolated differences.
            let gradient_at = |h: f64| inv.evaluate(&along(h)).unwrap().gradient;
            let difference = |h: f64| -> Vec<f64> {
                let (plus, minus) = (gradient_at(h), gradient_at(-h));
                plus.iter()
                    .zip(&minus)
                    .map(|(p, m)| (p - m) / (2.0 * h))
                    .collect()
            };
            let (coarse, fine) = (difference(h), difference(h / 2.0));
            let extrapolated: Vec<f64> = fine
                .iter()
                .zip(&coarse)
                .map(|(f, c)| (4.0 * f - c) / 3.0)
                .collect();
            let product_error = apart(&inv.hessian_product(&model, &u).unwrap(), &extrapolated);
            println!(
                "{parameters}: gradient {gradient_error:.1e}, Gauss–Newton through R \
                 {gauss_newton_error:.1e}, full product {product_error:.1e}"
            );
            assert!(gradient_error < 3e-5, "{parameters}: {gradient_error}");
            assert!(
                gauss_newton_error < 1e-6,
                "{parameters}: {gauss_newton_error}"
            );
            assert!(product_error < 1e-4, "{parameters}: {product_error}");
        }
    }

    /// The bounds stay in vp, vs and ρ where the unknowns are another family's: a step past
    /// vp's bound puts vp on it, with vs at or below vp/√2, and the unknowns of every other
    /// node stay as they were, bit for bit. And the settings refuse what isn't one family's.
    #[test]
    fn bounds_the_impedances_and_lame_parameters_in_vp_vs_and_rho() {
        for parameters in [r#"["ip", "is", "rho"]"#, r#"["lambda", "mu"]"#] {
            let cfg = survey(
                SOLID,
                &format!("parameters = {parameters}\nvp_range = [1500.0, 2200.0]"),
            );
            let inv = setup(&cfg).unwrap();
            let n = inv.unknowns();
            let mut x: Vec<f64> = (0..n).map(|i| 1e-3 * ((i % 5) as f64 - 2.0)).collect();
            let (node, at) = inv.speeds_at().nth(3).unwrap();
            x[at[0].unwrap()] = 2.0;
            let before = x.clone();
            inv.project(&mut x);
            let model = inv.model_at(&x);
            let [vp, vs, _] = model.medium(node);
            assert!((vp - 2200.0).abs() < 1e-3, "{parameters}: {vp}");
            assert!(vs <= vp / 2f64.sqrt() * (1.0 + 1e-6), "{parameters}: {vs}");
            for (other, at) in inv.speeds_at() {
                if other != node {
                    for a in at.into_iter().flatten() {
                        assert_eq!(x[a].to_bits(), before[a].to_bits(), "{parameters}");
                    }
                }
            }
        }
        let e = |parameters: &str| {
            let cfg = survey(SOLID, &format!("parameters = {parameters}"));
            format!("{:#}", setup(&cfg).err().unwrap())
        };
        let msg = e(r#"["vp", "is", "rho"]"#);
        assert!(msg.contains("mixes parametrisations"), "{msg}");
        let msg = e(r#"["ip", "rho"]"#);
        assert!(msg.contains("ip and is are inverted together"), "{msg}");
        let msg = e(r#"["lambda", "mu", "qs"]"#);
        assert!(msg.contains("beside vp, vs and rho only"), "{msg}");
    }

    /// With `reconstruct` (the default) the gradient runs rebuild each forward wavefield
    /// backwards instead of replaying it from checkpoints (`reconstruct = false`): the misfit is the same bit for bit (the forward runs are), and the
    /// gradient and the step it leads to are the replay's up to single-precision round-off
    /// (here 2.6 × 10⁻⁶ of the gradient's norm, 5.5 × 10⁻⁶ of the misfit after the step, and
    /// at most 9.4 × 10⁻⁸ of a value of vs).
    #[test]
    fn rebuilding_the_wavefield_inverts_alike() {
        let truth = survey(&SOLID.replace("1300.0", "1350.0"), "");
        let run = |extra: &str| {
            let cfg = survey(SOLID, extra);
            let settings = cfg.inversion.clone().unwrap();
            let mut inv = Inversion::new(
                &cfg,
                start(&cfg),
                vec![recorded(&truth)],
                &settings,
                Compute::Cpu,
            )
            .unwrap();
            let (misfit, g) = (inv.misfit(), inv.g.clone());
            let it = inv.iterate().unwrap().expect("a step");
            (inv.strategy(), misfit, g, it.misfit, inv.model.vs.clone())
        };
        let (replayed, misfit, g, stepped, vs) = run("reconstruct = false");
        let (rebuilt, misfit_r, g_r, stepped_r, vs_r) = run("");
        assert_eq!(replayed, Strategy::Checkpoints { every: None });
        assert_eq!(rebuilt, Strategy::Reconstruct { segment: None });
        assert_eq!(misfit, misfit_r);
        let norm = |v: &mut dyn Iterator<Item = f64>| v.map(|x| x * x).sum::<f64>().sqrt();
        let off = norm(&mut g.iter().zip(&g_r).map(|(a, b)| a - b)) / norm(&mut g.iter().copied());
        assert!(off > 0.0 && off < 1e-5, "the gradients differ by {off:e}");
        assert!(
            ((stepped_r - stepped) / stepped).abs() < 2e-5,
            "{stepped} against {stepped_r}"
        );
        let largest = vs
            .iter()
            .zip(&vs_r)
            .map(|(a, b)| ((a - b) / a).abs())
            .fold(0.0f32, f32::max);
        assert!(largest < 1e-5, "vs differs by up to {largest:e}");
    }

    /// A start and a true model share the operator the faster and the slower of them need,
    /// unless the start pins it.
    #[test]
    fn shares_an_operator_between_two_models() {
        let unpinned = |layers: &str| {
            let mut c = survey(layers, "");
            c.time.dt = None;
            c
        };
        let slow = unpinned(SOLID);
        let fast = unpinned(&SOLID.replace("vp = 2000.0", "vp = 2600.0"));
        let soft = unpinned(&SOLID.replace("vs = 1300.0", "vs = 900.0"));
        let base = Path::new(".");
        let own = |c: &Config| {
            let sim = Simulation::new(c, base).unwrap();
            (sim.solver.dt(), sim.info.points_per_wavelength)
        };
        // The faster model sets the time step and the layers, the softer one the band.
        let op = shared_operator(&slow, &fast, base).unwrap();
        assert_eq!(op.pml_vp_max, 2600.0);
        let mut pinned = fast.clone();
        pinned.scheme.optimised_for = op.optimised_for;
        assert!((op.dt - Simulation::new(&pinned, base).unwrap().solver.dt()).abs() < 1e-15);
        assert!(op.dt < own(&slow).0);
        let op = shared_operator(&slow, &soft, base).unwrap();
        assert_eq!(op.optimised_for, Some(own(&soft).1.max(2.0 / 0.9)));
        assert_eq!(op.pml_vp_max, 2000.0);
        // What the start pins stays.
        let mut fixed = slow.clone();
        fixed.time.dt = Some(5e-4);
        fixed.boundary.pml_vp_max = Some(3000.0);
        fixed.scheme.coefficients = Coefficients::Taylor;
        let op = shared_operator(&fixed, &fast, base).unwrap();
        assert_eq!(
            op,
            Operator {
                dt: 5e-4,
                pml_vp_max: 3000.0,
                optimised_for: None
            }
        );
        let mut other = fast.clone();
        other.grid.points = [16, 16, 16];
        assert!(shared_operator(&slow, &other, base).is_err());
    }

    /// Stages run in turn: each measures the misfit its own way, on its own filtered traces,
    /// and starts L-BFGS afresh; iterations say which stage they belong to.
    #[test]
    fn stages_change_the_misfit_and_restart_lbfgs() {
        let truth = survey(
            "[[model.layer]]\ntop = 0.0\nvp = 2200.0\nvs = 1400.0\nrho = 2000.0",
            "",
        );
        let cfg = survey(
            SOLID,
            "parameters = [\"vs\"]\n\
             [[inversion.stage]]\nmax_frequency = 30.0\niterations = 1\nmisfit = \"traveltime\"\n\
             [[inversion.stage]]\niterations = 1",
        );
        let settings = cfg.inversion.clone().unwrap();
        let mut inv = Inversion::new(
            &cfg,
            start(&cfg),
            vec![recorded(&truth)],
            &settings,
            Compute::Cpu,
        )
        .unwrap();
        assert_eq!(inv.stages().len(), 2);
        assert_eq!(inv.stages()[1].misfit, Some(MisfitKind::L2));
        // The first stage measures time shifts of filtered traces.
        let shot = &inv.shots[0];
        let traveltime = Misfit::new(
            Measure::of(&inv.stages()[0], &settings, inv.source_frequency),
            &shot.observed,
            &shot.components,
            shot.samples,
            shot.interval,
            &[],
        )
        .unwrap();
        let mut sim = Simulation::with_model(&shot.config, inv.model.clone()).unwrap();
        sim.run(None, false).unwrap();
        assert_eq!(
            inv.misfit(),
            traveltime.value(&sim.receivers.traces).unwrap()
        );
        let it = inv.iterate().unwrap().expect("a step");
        assert_eq!(it.stage, 0);
        let n = inv.unknowns();
        assert!(inv.lbfgs.update(vec![1.0; n], vec![1.0; n]));

        inv.begin_stage(1).unwrap();
        assert_eq!((inv.stage(), inv.lbfgs.len()), (1, 0));
        let l2 = Misfit::new(
            Measure::l2(true),
            &inv.shots[0].observed,
            &inv.shots[0].components,
            inv.shots[0].samples,
            inv.shots[0].interval,
            &[],
        )
        .unwrap();
        assert_eq!(inv.misfit_of(&inv.model).unwrap(), inv.misfit());
        let mut sim = Simulation::with_model(&inv.shots[0].config, inv.model.clone()).unwrap();
        sim.run(None, false).unwrap();
        assert_eq!(inv.misfit(), l2.value(&sim.receivers.traces).unwrap());
        assert_eq!(inv.stage_misfits.len(), 2);
        let it = inv.iterate().unwrap().expect("a step");
        assert_eq!(it.stage, 1);
        assert!(inv.begin_stage(2).is_err());

        // Iterations go with the stages when there are any.
        let both = survey(SOLID, "iterations = 3\n[[inversion.stage]]\niterations = 1");
        assert!(setup(&both).is_err());
        // A corner above the traces' Nyquist frequency is refused before anything runs.
        let high = survey(
            SOLID,
            "[[inversion.stage]]\niterations = 1\n[[inversion.stage]]\nmax_frequency = 900.0\niterations = 1",
        );
        let e = setup(&high).err().expect("refused").to_string();
        assert!(e.contains("Nyquist"), "{e}");
    }

    /// `[inversion.scale]` multiplies each parameter's part of the preconditioner, and alone
    /// makes one; with every factor 1 nothing changes.
    #[test]
    fn scale_multiplies_each_parameters_preconditioner() {
        let plain = setup(&survey(SOLID, r#"parameters = ["vs", "rho"]"#)).unwrap();
        let scaled = setup(&survey(
            SOLID,
            "parameters = [\"vs\", \"rho\"]\n[inversion.scale]\nrho = 0.25\nvp = 7.0",
        ))
        .unwrap();
        let (p, q) = (
            plain.preconditioner.as_ref().unwrap(),
            scaled.preconditioner.as_ref().unwrap(),
        );
        let half = plain.unknowns() / 2;
        assert_eq!(p[..half], q[..half]);
        assert!(
            p[half..]
                .iter()
                .zip(&q[half..])
                .all(|(a, b)| *b == 0.25 * a)
        );
        let alone = setup(&survey(
            SOLID,
            "parameters = [\"vs\", \"rho\"]\nprecondition = false\n[inversion.scale]\nrho = 0.25",
        ))
        .unwrap();
        let r = alone.preconditioner.as_ref().unwrap();
        assert!(r[..half].iter().all(|&v| v == 1.0) && r[half..].iter().all(|&v| v == 0.25));
        let none = setup(&survey(SOLID, "precondition = false")).unwrap();
        assert!(none.preconditioner.is_none());
        // Factors must be positive where they act; elsewhere they are ignored.
        for bad in ["0.0", "-0.5", "nan"] {
            let cfg = survey(
                SOLID,
                &format!("parameters = [\"vs\"]\n[inversion.scale]\nvs = {bad}"),
            );
            assert!(setup(&cfg).is_err(), "{bad}");
        }
        let cfg = survey(SOLID, "parameters = [\"vs\"]\n[inversion.scale]\nvp = -1.0");
        assert!(setup(&cfg).is_ok());
    }

    /// Probes that each send one sample alone sum to the Gauss–Newton diagonal exactly; the
    /// Gauss–Newton product with a unit vector, from a Born and a gradient run, is that
    /// diagonal's column; and at zero residual it is the Hessian's, which central differences
    /// of the gradient give (extrapolated in the step): the relative unknowns' scaling, the
    /// parameters' order and the sum over the shots included. Measured, with the forward
    /// wavefield replayed: the diagonal entries agree to 10⁻⁸ of the largest; against the
    /// differences, the entries to 1.4·10⁻⁵–1.7·10⁻⁴ and the columns between the source and
    /// the receivers to 1.5·10⁻⁵–5.5·10⁻⁴ (ρ's).
    #[test]
    fn unit_probes_and_born_runs_give_the_hessian() {
        let cfg = survey(
            &format!("{SOLID}\n[scheme]\norder = 4"),
            "parameters = [\"vp\", \"vs\", \"rho\"]\nfixed_above = 20.0\nreconstruct = false",
        );
        let inv = setup(&cfg).unwrap();
        let samples: usize = inv.shots[0].observed.iter().map(Vec::len).sum();
        let mut count = 0;
        let mut probe = 0;
        let mut draw = || {
            let one = count == probe * samples + probe;
            count += 1;
            if count % samples == 0 {
                probe += 1;
            }
            if one { 1.0 } else { 0.0 }
        };
        let (diagonal, _) = inv
            .gauss_newton_diagonal_with(&inv.model, samples, &mut draw)
            .unwrap();
        let largest = diagonal.iter().fold(0.0f64, |m, &d| m.max(d)) * samples as f64;
        let g = inv.model.grid;
        let [nx, ny, _] = g.n;
        let gradient_at = |h: f64, i: usize| {
            let mut x = inv.x.clone();
            x[i] += h;
            inv.evaluate(&inv.model_at(&x)).unwrap().gradient
        };
        // A node between the source and the receivers, and one off to the side.
        for node in [[7, 8, 4], [10, 6, 3]] {
            let n = node[0] + nx * (node[1] + ny * node[2]);
            for (p, nodes, range) in inv.parts() {
                let i = range.start + nodes.binary_search(&n).unwrap();
                let exact = diagonal[i] * samples as f64;
                let mut unit = vec![0.0; inv.unknowns()];
                unit[i] = 1.0;
                let column = inv.gauss_newton_product(&inv.model, &unit).unwrap();
                // Both exact, to single precision's round-off relative to the largest value.
                let born = (column[i] - exact).abs() / largest;
                assert!(
                    born < 1e-6,
                    "{p:?} at {node:?}: {} against {exact}",
                    column[i]
                );
                // Differences resolve entries down to about 10⁻⁴ of the largest: the second node's
                // ρ, 10⁻⁶ of it, is 5·10⁻³ off at order 4.
                if exact < 1e-4 * largest {
                    continue;
                }
                let difference = |h: f64| -> Vec<f64> {
                    let (a, b) = (gradient_at(h, i), gradient_at(-h, i));
                    a.iter().zip(&b).map(|(a, b)| (a - b) / (2.0 * h)).collect()
                };
                // Smaller steps sit on single precision's round-off.
                let h = 2e-2;
                let (coarse, fine) = (difference(h), difference(h / 2.0));
                let extrapolated: Vec<f64> = coarse
                    .iter()
                    .zip(&fine)
                    .map(|(c, f)| (4.0 * f - c) / 3.0)
                    .collect();
                let error = (extrapolated[i] - exact).abs() / exact;
                assert!(
                    error < 1e-3,
                    "{p:?} at {node:?}: {exact} against {} ({error})",
                    extrapolated[i]
                );
                // The whole column, relative to its size, where it is large: off to the side the
                // differences of the small entries sit on round-off (vp's column there 3.5·10⁻³).
                if node != [7, 8, 4] {
                    continue;
                }
                let size = column.iter().map(|v| v * v).sum::<f64>().sqrt();
                let off = column
                    .iter()
                    .zip(&extrapolated)
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f64>()
                    .sqrt()
                    / size;
                assert!(off < 1e-3, "{p:?} at {node:?}: column off by {off}");
            }
        }
    }

    /// The Gauss–Newton products are symmetric, u·Hv = v·Hu for random positive u and v, and
    /// positive, with a mute and a filter in the misfit, when the gradient replays the forward
    /// wavefield exactly. At order 4, so that no receiver reads into the layers, where the
    /// adjoint is only nearly the transpose. Measured 1.5·10⁻⁶ (the bound's scale). Rebuilt
    /// backwards instead, the forward field's drift near the source (3–9·10⁻⁶ of the largest
    /// gradient at a node here) put u·Hv 1.4·10⁻⁵ off ⟨Ju, WJv⟩, and 2.3·10⁻³ with the time
    /// error kept (C = 0.3, three times the steps), so the products replay checkpoints even
    /// where the inversion rebuilds: the same bit for bit with `reconstruct = true`.
    #[test]
    fn gauss_newton_products_are_symmetric() {
        let cfg = survey(
            &format!("{SOLID}\n[scheme]\norder = 4"),
            "parameters = [\"vs\", \"rho\"]\nfixed_above = 20.0\nreconstruct = false\n\
             [[inversion.stage]]\nmax_frequency = 40.0\niterations = 1\n\
             [[inversion.mute]]\nkeep = \"before\"\nvelocity = 1000.0\ndelay = 0.01\ntaper = 0.005",
        );
        let inv = setup(&cfg).unwrap();
        let sim = Simulation::with_model(&inv.shots[0].config, inv.model.clone()).unwrap();
        assert_eq!(sim.receivers_next_to_layers(), 0);
        let mut rng = 7u64;
        let mut random = |n: usize| -> Vec<f64> {
            (0..n)
                .map(|_| (splitmix64(&mut rng) >> 11) as f64 / (1u64 << 53) as f64)
                .collect()
        };
        let (u, v) = (random(inv.unknowns()), random(inv.unknowns()));
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        let (hu, hv) = (
            inv.gauss_newton_product(&inv.model, &u).unwrap(),
            inv.gauss_newton_product(&inv.model, &v).unwrap(),
        );
        let (a, b) = (dot(&u, &hv), dot(&v, &hu));
        // Positive semidefinite, vᵀHv = ‖√W J v‖² ≥ 0, so |uᵀHv| ≤ √(uᵀHu vᵀHv), the scale of
        // the difference.
        let (uu, vv) = (dot(&u, &hu), dot(&v, &hv));
        assert!(uu > 0.0 && vv > 0.0);
        let asymmetry = (a - b).abs() / (uu * vv).sqrt();
        assert!(asymmetry < 1e-6, "{a} against {b}: {asymmetry}");
        let mut settings = cfg.inversion.clone().unwrap();
        settings.reconstruct = Some(true);
        let rebuilding = Inversion::new(
            &cfg,
            start(&cfg),
            vec![recorded(&cfg)],
            &settings,
            Compute::Cpu,
        )
        .unwrap();
        assert_eq!(
            rebuilding.strategy(),
            Strategy::Reconstruct { segment: None }
        );
        assert_eq!(rebuilding.gauss_newton_product(&inv.model, &u).unwrap(), hu);
    }

    /// The full Hessian's products: at zero residual the Gauss–Newton products, to round-off
    /// (the second-order terms vanish with the adjoint wavefield); with a residual, from a
    /// start 5% slower in vs and 3% lighter than the data's model, symmetric, and apart from
    /// the Gauss–Newton products. Measured: the same bit for bit at zero residual; with the
    /// residual, u·Hv and v·Hu agree to 1.3·10⁻⁸, and Hu is 1.9·10⁻² from the Gauss–Newton
    /// product.
    #[test]
    fn full_hessian_products_are_symmetric_and_gauss_newton_at_zero_residual() {
        let cfg = survey(
            &format!("{SOLID}\n[scheme]\norder = 4"),
            "parameters = [\"vp\", \"vs\", \"rho\"]\nfixed_above = 20.0\nreconstruct = false",
        );
        let inv = setup(&cfg).unwrap();
        let mut rng = 11u64;
        let mut random = |n: usize| -> Vec<f64> {
            (0..n)
                .map(|_| (splitmix64(&mut rng) >> 11) as f64 / (1u64 << 53) as f64)
                .collect()
        };
        let (u, v) = (random(inv.unknowns()), random(inv.unknowns()));
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        let norm = |a: &[f64]| dot(a, a).sqrt();
        let apart = |a: &[f64], b: &[f64]| {
            let d: Vec<f64> = a.iter().zip(b).map(|(a, b)| a - b).collect();
            norm(&d) / norm(b)
        };
        let full = inv.hessian_product(&inv.model, &u).unwrap();
        let gauss_newton = inv.gauss_newton_product(&inv.model, &u).unwrap();
        let at_zero = apart(&full, &gauss_newton);
        println!("zero residual: full against Gauss–Newton {at_zero:.1e}");
        assert!(at_zero < 1e-12, "{at_zero}");

        let mut model = start(&cfg);
        model.vs.iter_mut().for_each(|v| *v *= 0.95);
        model.rho.iter_mut().for_each(|v| *v *= 0.97);
        let settings = cfg.inversion.clone().unwrap();
        let inv =
            Inversion::new(&cfg, model, vec![recorded(&cfg)], &settings, Compute::Cpu).unwrap();
        let (hu, hv) = (
            inv.hessian_product(&inv.model, &u).unwrap(),
            inv.hessian_product(&inv.model, &v).unwrap(),
        );
        let (a, b) = (dot(&u, &hv), dot(&v, &hu));
        let (uu, vv) = (dot(&u, &hu), dot(&v, &hv));
        let asymmetry = (a - b).abs() / (uu.abs() * vv.abs()).sqrt();
        let gauss_newton = inv.gauss_newton_product(&inv.model, &u).unwrap();
        let second_order = apart(&hu, &gauss_newton);
        println!(
            "with a residual: u·Hv {a:.6e}, v·Hu {b:.6e}, asymmetry {asymmetry:.1e}; \
             full against Gauss–Newton {second_order:.1e}"
        );
        assert!(asymmetry < 1e-6, "{a} against {b}: {asymmetry}");
        assert!(second_order > 1e-3, "{second_order}");
    }

    /// [`full_hessian_products_are_symmetric_and_gauss_newton_at_zero_residual`] in a model
    /// that attenuates, Qp and Qs differing between two layers, held and then unknowns beside
    /// vs and ρ: both products take it, each shot's runs keeping what their relaxations make
    /// of the strains. At
    /// zero residual the full product is the Gauss–Newton one, to round-off; with a
    /// residual it is symmetric and apart from it. Measured: the same bit for bit at zero
    /// residual, where the Gauss–Newton products' u·Hv and v·Hu agree to 1.2·10⁻⁷; with the
    /// residual, to 1.8·10⁻⁷, Hu 7.7·10⁻² from the Gauss–Newton product. The symmetry is
    /// what tells the terms of 1/Q's change apart: without its share in what the changed
    /// adjoint run keeps, or without the second derivatives of the unrelaxed bulk modulus
    /// and its 1/Q in the chain rule, either alone, 5.5·10⁻⁵. With 1/Qp and 1/Qs unknowns
    /// as well: 1.3·10⁻⁷ at zero residual; 4.2·10⁻⁷ with the residual, Hu 0.10 from the
    /// Gauss–Newton product.
    #[test]
    fn hessian_products_are_symmetric_in_a_model_that_attenuates() {
        let layers = "[[model.layer]]\ntop = 0.0\nvp = 2000.0\nvs = 1300.0\nrho = 2000.0\n\
                      qp = 50.0\nqs = 35.0\n\
                      [[model.layer]]\ntop = 70.0\nvp = 2300.0\nvs = 1400.0\nrho = 2100.0\n\
                      qp = 90.0\nqs = 60.0";
        for parameters in [r#"["vp", "vs", "rho"]"#, r#"["vs", "rho", "qp", "qs"]"#] {
            products_are_symmetric_in(layers, parameters);
        }
    }

    fn products_are_symmetric_in(layers: &str, parameters: &str) {
        let cfg = survey(
            &format!("{layers}\n[scheme]\norder = 4"),
            &format!("parameters = {parameters}\nfixed_above = 20.0"),
        );
        let inv = setup(&cfg).unwrap();
        assert!(inv.model.loss.is_some());
        let mut rng = 13u64;
        let mut random = |n: usize| -> Vec<f64> {
            (0..n)
                .map(|_| (splitmix64(&mut rng) >> 11) as f64 / (1u64 << 53) as f64)
                .collect()
        };
        let (u, v) = (random(inv.unknowns()), random(inv.unknowns()));
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        let norm = |a: &[f64]| dot(a, a).sqrt();
        let apart = |a: &[f64], b: &[f64]| {
            let d: Vec<f64> = a.iter().zip(b).map(|(a, b)| a - b).collect();
            norm(&d) / norm(b)
        };
        let full = inv.hessian_product(&inv.model, &u).unwrap();
        let gauss_newton = inv.gauss_newton_product(&inv.model, &u).unwrap();
        let at_zero = apart(&full, &gauss_newton);
        let other = inv.gauss_newton_product(&inv.model, &v).unwrap();
        let (a, b) = (dot(&u, &other), dot(&v, &gauss_newton));
        let scale = (dot(&u, &gauss_newton) * dot(&v, &other)).sqrt();
        println!(
            "with Q, {parameters}, zero residual: full against Gauss–Newton {at_zero:.1e}; \
             Gauss–Newton's asymmetry {:.1e}",
            (a - b).abs() / scale
        );
        assert!(at_zero < 1e-12, "{at_zero}");
        assert!((a - b).abs() / scale < 1e-6, "{a} against {b}");

        let mut model = start(&cfg);
        model.vs.iter_mut().for_each(|v| *v *= 0.95);
        model.rho.iter_mut().for_each(|v| *v *= 0.97);
        let settings = cfg.inversion.clone().unwrap();
        let inv =
            Inversion::new(&cfg, model, vec![recorded(&cfg)], &settings, Compute::Cpu).unwrap();
        let (hu, hv) = (
            inv.hessian_product(&inv.model, &u).unwrap(),
            inv.hessian_product(&inv.model, &v).unwrap(),
        );
        let (a, b) = (dot(&u, &hv), dot(&v, &hu));
        let (uu, vv) = (dot(&u, &hu), dot(&v, &hv));
        let asymmetry = (a - b).abs() / (uu.abs() * vv.abs()).sqrt();
        let gauss_newton = inv.gauss_newton_product(&inv.model, &u).unwrap();
        let second_order = apart(&hu, &gauss_newton);
        println!(
            "with Q, {parameters}, and a residual: u·Hv {a:.6e}, v·Hu {b:.6e}, asymmetry \
             {asymmetry:.1e}; full against Gauss–Newton {second_order:.1e}"
        );
        assert!(asymmetry < 1e-6, "{a} against {b}: {asymmetry}");
        assert!(second_order > 1e-3, "{second_order}");
    }

    /// With the quality factors among the unknowns the Gauss–Newton diagonal's probes and a
    /// truncated Newton step take them as they take the speeds. Unit probes give the
    /// diagonal of 1/Qp and 1/Qs that the products give, to round-off, as
    /// [`unit_probes_and_born_runs_give_the_hessian`] has it for the speeds; and from a start
    /// that loses less in shear than the data's model, a step on either curvature lowers the
    /// misfit. Measured: the diagonals 2.2·10⁻⁸ apart, relative to each parameter's
    /// largest; four products each, the misfit to 7.6% of the start's by Gauss–Newton's
    /// step and to 7.7% by the full Hessian's.
    #[test]
    fn probes_and_newton_steps_take_the_quality_factors() {
        let layers = |qs: [f64; 2]| {
            format!(
                "[[model.layer]]\ntop = 0.0\nvp = 2000.0\nvs = 1300.0\nrho = 2000.0\n\
                 qp = 50.0\nqs = {}\n\
                 [[model.layer]]\ntop = 70.0\nvp = 2300.0\nvs = 1400.0\nrho = 2100.0\n\
                 qp = 90.0\nqs = {}\n[scheme]\norder = 4",
                qs[0], qs[1]
            )
        };
        let cfg = survey(
            &layers([35.0, 60.0]),
            "parameters = [\"vs\", \"qp\", \"qs\"]\nfixed_above = 20.0",
        );
        let inv = setup(&cfg).unwrap();
        let samples: usize = inv.shots[0].observed.iter().map(Vec::len).sum();
        let mut count = 0;
        let mut probe = 0;
        let mut draw = || {
            let one = count == probe * samples + probe;
            count += 1;
            if count % samples == 0 {
                probe += 1;
            }
            if one { 1.0 } else { 0.0 }
        };
        let (diagonal, _) = inv
            .gauss_newton_diagonal_with(&inv.model, samples, &mut draw)
            .unwrap();
        let g = inv.model.grid;
        let [nx, ny, _] = g.n;
        let mut worst = 0.0f64;
        for (p, nodes, range) in inv.parts() {
            let largest = diagonal[range.clone()]
                .iter()
                .fold(0.0f64, |m, &d| m.max(d));
            for node in [[7, 8, 4], [10, 6, 3]] {
                let n = node[0] + nx * (node[1] + ny * node[2]);
                let i = range.start + nodes.binary_search(&n).unwrap();
                let mut unit = vec![0.0; inv.unknowns()];
                unit[i] = 1.0;
                let column = inv.gauss_newton_product(&inv.model, &unit).unwrap();
                let apart =
                    (column[i] - diagonal[i] * samples as f64).abs() / (largest * samples as f64);
                assert!(apart < 1e-6, "{p:?} at {node:?}: {apart}");
                worst = worst.max(apart);
            }
        }
        println!("with Q, unit probes against the products' diagonal: {worst:.1e}");

        let truth = survey(&layers([35.0, 60.0]), "");
        let cfg = survey(
            &layers([50.0, 80.0]),
            "parameters = [\"qs\"]\nfixed_above = 20.0",
        );
        let settings = cfg.inversion.clone().unwrap();
        for curvature in [Curvature::GaussNewton, Curvature::Full] {
            let mut inv = Inversion::new(
                &cfg,
                start(&cfg),
                vec![recorded(&truth)],
                &settings,
                Compute::Cpu,
            )
            .unwrap();
            let before = inv.misfit();
            let (it, inner) = inv.newton_iterate(curvature, 4, 1e-2).unwrap();
            let it = it.expect("a step");
            println!(
                "with Q, a {curvature:?} step for 1/Qs: misfit {before:.4e} to {:.4e} after {} \
                 products",
                it.misfit, inner.products
            );
            assert!(it.misfit < before, "{curvature:?}");
        }
    }

    /// The estimate divides each parameter by its own diagonal, so their preconditioners
    /// differ (the illumination's are the same); the same seed gives the same, and the
    /// receivers' side, which the diagonal holds, can't be asked for as well.
    #[test]
    fn the_hessians_diagonal_preconditions_each_parameter() {
        let extra = "parameters = [\"vs\", \"rho\"]\nhessian_probes = 2\nhessian_smoothing = 15.0";
        let a = setup(&survey(SOLID, extra)).unwrap();
        let b = setup(&survey(SOLID, extra)).unwrap();
        let (p, q) = (
            a.preconditioner.as_ref().unwrap(),
            b.preconditioner.as_ref().unwrap(),
        );
        assert_eq!(p, q);
        assert!(p.iter().all(|&v| v.is_finite() && v > 0.0));
        let half = a.unknowns() / 2;
        assert_ne!(p[..half], p[half..]);
        let illumination = setup(&survey(SOLID, "parameters = [\"vs\", \"rho\"]")).unwrap();
        let r = illumination.preconditioner.as_ref().unwrap();
        assert_eq!(r[..half], r[half..]);
        let both = survey(SOLID, "hessian_probes = 2\nreceiver_runs = 2");
        assert!(setup(&both).is_err());
        let bad = survey(SOLID, "hessian_probes = 2\nhessian_smoothing = -1.0");
        assert!(setup(&bad).is_err());
    }

    /// Smoothing within a region keeps a constant constant up to the region's edges, and
    /// spreads a spike as the Gaussian does, by each axis's spacing.
    #[test]
    fn smooths_within_a_region() {
        let g = Grid::new([12, 10, 20], [10.0, 10.0, 5.0]);
        let index = |[i, j, k]: [usize; 3]| i + 12 * (j + 10 * k);
        // Every node at depth index 2 and below.
        let nodes: Vec<usize> = (index([0, 0, 2])..g.interior_len()).collect();
        let mut constant = vec![3.0; nodes.len()];
        smooth_within(&g, &nodes, &mut constant, 12.0);
        assert!(constant.iter().all(|v| (v - 3.0).abs() < 1e-12));
        let mut spike = vec![0.0; nodes.len()];
        let centre = index([6, 5, 9]) - nodes[0];
        spike[centre] = 1.0;
        smooth_within(&g, &nodes, &mut spike, 10.0);
        // One node along x is σ away, and so are two along z (5 m apart); the kernels there
        // lie wholly inside the region, so the indicator's smoothing is the same.
        let ratio = |at: [usize; 3]| spike[index(at) - nodes[0]] / spike[centre];
        let expect = (-0.5f64).exp();
        assert!(
            (ratio([7, 5, 9]) - expect).abs() < 1e-12,
            "{}",
            ratio([7, 5, 9])
        );
        assert!(
            (ratio([6, 5, 11]) - expect).abs() < 1e-12,
            "{}",
            ratio([6, 5, 11])
        );
        assert!(spike.iter().all(|v| v.is_finite() && *v >= 0.0));
    }

    /// Sending from every receiver component at once with the signs of a Hadamard matrix's
    /// rows, as many runs as components, gives on average exactly the energy of each
    /// component sent alone, summed: the cross terms cancel. Random signs only cancel them on
    /// average; the inversion then divides by both sides of the illumination.
    #[test]
    fn the_receivers_side_adds_each_receivers_energy() {
        let cfg = survey(SOLID, "receiver_runs = 3\nparameters = [\"vs\"]");
        let inv = setup(&cfg).unwrap();
        // Two receivers, vx and vz: four sources in all, (receiver, component) → 2r + c.
        let hadamard = [
            [1.0, 1.0, 1.0, 1.0],
            [1.0, -1.0, 1.0, -1.0],
            [1.0, 1.0, -1.0, -1.0],
            [1.0, -1.0, -1.0, 1.0],
        ];
        let (coded, _) = inv
            .receiver_energy(&inv.model, 4, &mut |k, r, c| hadamard[k][2 * r + c])
            .unwrap();
        let (alone, _) = inv
            .receiver_energy(&inv.model, 4, &mut |k, r, c| {
                if 2 * r + c == k { 1.0 } else { 0.0 }
            })
            .unwrap();
        let max = alone.iter().fold(0.0f64, |m, &v| m.max(v));
        assert!(max > 0.0);
        // Four single runs averaged: a quarter of the sum.
        let worst = coded
            .iter()
            .zip(&alone)
            .fold(0.0f64, |m, (a, b)| m.max((a - 4.0 * b).abs()));
        assert!(worst < 1e-5 * 4.0 * max, "{worst} of {}", 4.0 * max);
        // The inversion's own estimate multiplies the source side.
        let plain = setup(&survey(SOLID, "parameters = [\"vs\"]")).unwrap();
        let (p, q) = (
            plain.preconditioner.as_ref().unwrap(),
            inv.preconditioner.as_ref().unwrap(),
        );
        assert!(inv.receiver_side.is_some() && p != q);
        assert!(q.iter().all(|&v| v.is_finite() && v > 0.0));
    }

    /// λ ≥ 0 survives projection in every case: vp inverted alone (vp held above √2 vs), and
    /// vs listed before vp (vs capped at the projected vp).
    #[test]
    fn projection_keeps_lambda_non_negative() {
        let inv = setup(&survey(SOLID, r#"parameters = ["vp"]"#)).unwrap();
        let mut x = vec![-0.4; inv.unknowns()];
        inv.project(&mut x);
        let m = inv.model_at(&x);
        m.validate().unwrap();
        let n = inv.free[0].1[0];
        assert!(
            (m.vp[n] as f64 - 2f64.sqrt() * 1300.0).abs() < 1e-2,
            "{}",
            m.vp[n]
        );

        let inv = setup(&survey(
            SOLID,
            "parameters = [\"vs\", \"vp\"]\nvp_range = [1500.0, 2100.0]",
        ))
        .unwrap();
        let half = inv.unknowns() / 2;
        let mut x: Vec<f64> = (0..inv.unknowns())
            .map(|i| if i < half { 0.3 } else { 0.15 })
            .collect();
        inv.project(&mut x);
        let m = inv.model_at(&x);
        for &n in &inv.free[0].1 {
            assert!(m.vp[n] <= 2100.0 + 1e-3);
            assert!(2.0 * (m.vs[n] as f64).powi(2) <= (m.vp[n] as f64).powi(2) * (1.0 + 1e-6));
        }
    }

    /// The quality factors' unknowns are changes of 1/Q itself, projected into their ranges
    /// and onto a bulk modulus that loses nothing or more, vp²/Qp ≥ 4/3 vs²/Qs: with both
    /// free 1/Qp rises to it, and where its range ends 1/Qs falls for the rest; with one
    /// free that one moves; and the speeds are taken as projected, so a faster vs raises
    /// 1/Qp with it.
    #[test]
    fn projection_keeps_the_bulk_modulus_from_gaining() {
        let lossy = format!("{SOLID}\nqp = 60.0\nqs = 40.0");
        let share = 4.0 / 3.0 * (1300.0f64 / 2000.0).powi(2);
        let (p0, s0) = (1.0 / 60.0f32 as f64, 1.0 / 40.0f32 as f64);
        let close = |a: f64, b: f64| (a - b).abs() < 1e-7;
        let ranges = "qp_range = [20.0, inf]\nqs_range = [10.0, inf]";
        let inv = setup(&survey(
            &lossy,
            &format!("parameters = [\"qp\", \"qs\"]\n{ranges}"),
        ))
        .unwrap();
        assert_eq!(inv.bounds, vec![[0.0, 0.05], [0.0, 0.1]]);
        let n = inv.unknowns() / 2;
        let mut x = vec![0.0; 2 * n];
        // P waves asked to lose less than their shear part; more than the range has; shear
        // asked to lose more than its range has, and more than P waves can follow; and less
        // than nothing.
        (x[0], x[1], x[n + 2], x[n + 3]) = (-0.01, 1.0, 0.5, -1.0);
        inv.project(&mut x);
        assert!(close(x[0] + p0, share * s0), "{}", x[0] + p0);
        assert!(close(x[1] + p0, 0.05), "{}", x[1] + p0);
        assert!(close(x[2] + p0, 0.05), "{}", x[2] + p0);
        assert!(close(x[n + 2] + s0, 0.05 / share), "{}", x[n + 2] + s0);
        assert!(close(x[n + 3] + s0, 0.0), "{}", x[n + 3] + s0);
        assert!(x[3] == 0.0 && x[n] == 0.0 && x[n + 1] == 0.0 && x[4..n].iter().all(|&v| v == 0.0));
        let m = inv.model_at(&x);
        m.validate().unwrap();
        let loss = m.loss.as_ref().unwrap();
        for &node in &inv.free[0].1 {
            let (p, s) = (loss.p[node] as f64, loss.s[node] as f64);
            assert!(p >= share * s * (1.0 - 1e-6), "{p} {s}");
        }
        // Projecting again changes nothing: a bound holds what it held.
        let again = {
            let mut again = x.clone();
            inv.project(&mut again);
            again
        };
        assert_eq!(again, x);

        // Qs alone: it gives way. Qp alone: it rises.
        let inv = setup(&survey(&lossy, &format!("parameters = [\"qs\"]\n{ranges}"))).unwrap();
        let mut x = vec![0.0; inv.unknowns()];
        x[2] = 0.5;
        inv.project(&mut x);
        assert!(close(x[2] + s0, p0 / share), "{}", x[2] + s0);
        let inv = setup(&survey(&lossy, &format!("parameters = [\"qp\"]\n{ranges}"))).unwrap();
        let mut x = vec![0.0; inv.unknowns()];
        x[0] = -0.01;
        inv.project(&mut x);
        assert!(close(x[0] + p0, share * s0), "{}", x[0] + p0);

        // A faster vs takes more of P waves' loss through shear.
        let lossy = format!("{SOLID}\nqp = 70.0\nqs = 40.0");
        let inv = setup(&survey(
            &lossy,
            &format!("parameters = [\"qp\", \"vs\"]\n{ranges}"),
        ))
        .unwrap();
        let n = inv.unknowns() / 2;
        let mut x = vec![0.0; 2 * n];
        x[n] = 0.05;
        inv.project(&mut x);
        let faster = 4.0 / 3.0 * (1.05 * 1300.0f64 / 2000.0).powi(2);
        let p0 = 1.0 / 70.0f32 as f64;
        assert!(
            faster * s0 > p0 && close(x[0] + p0, faster * s0),
            "{}",
            x[0] + p0
        );
        assert!(x[1] == 0.0 && close(x[n], 0.05));
    }

    /// By default vs may fall to half the smallest non-zero vs, not to 0.
    #[test]
    fn vs_stays_above_half_its_smallest() {
        let inv = setup(&survey(SOLID, r#"parameters = ["vs"]"#)).unwrap();
        let mut x = vec![-0.9; inv.unknowns()];
        inv.project(&mut x);
        let m = inv.model_at(&x);
        let n = inv.free[0].1[0];
        assert!((m.vs[n] - 650.0).abs() < 1e-3, "{}", m.vs[n]);
    }

    /// Ranges the time step can't run, empty ranges and a start outside them are refused
    /// before any wave is computed.
    #[test]
    fn refuses_impossible_bounds() {
        let e = |extra: &str| format!("{:#}", setup(&survey(SOLID, extra)).err().unwrap());
        let msg = e("vp_range = [6000.0, 9000.0]");
        assert!(msg.contains("time step allows"), "{msg}");
        let msg = e("vs_range = [1000.0, 900.0]");
        assert!(msg.contains("empty"), "{msg}");
        let msg = e("rho_range = [2500.0, 3000.0]\nparameters = [\"rho\"]");
        assert!(msg.contains("outside"), "{msg}");
        let lambda = "[[model.layer]]\ntop = 0.0\nvp = 2000.0\nvs = 1500.0\nrho = 2000.0";
        let msg = format!("{:#}", setup(&survey(lambda, "")).err().unwrap());
        assert!(msg.contains("λ < 0"), "{msg}");
    }

    /// Observed traces must have the receivers' shape and sampling; a one-source survey reads
    /// shot-000/ if run --shots wrote it, the directory itself if not.
    #[test]
    fn reads_and_checks_the_observed_traces() {
        let cfg = survey(SOLID, "iterations = 1");
        let good = recorded(&cfg);
        let settings = cfg.inversion.clone().unwrap();
        let try_with = |o: Observed| {
            Inversion::new(&cfg, start(&cfg), vec![o], &settings, Compute::Cpu)
                .err()
                .map(|e| format!("{e:#}"))
        };
        assert_eq!(try_with(good.clone()), None);
        let samples = good.traces[0].len() / 2;
        let transposed = Observed {
            shapes: Some(vec![vec![samples, 2]; 2]),
            ..good.clone()
        };
        assert!(try_with(transposed).unwrap().contains("shape"));
        let shifted = Observed {
            times: good
                .times
                .as_ref()
                .map(|t| t.iter().map(|&t| 1.5 * t).collect()),
            ..good.clone()
        };
        assert!(
            try_with(shifted)
                .unwrap()
                .contains("sampled at other times")
        );
        let short = Observed::from(vec![good.traces[0][1..].to_vec(), good.traces[1].clone()]);
        assert!(try_with(short).unwrap().contains("[time] dt"));

        // Laid out as files.
        let dir =
            std::env::temp_dir().join(format!("vibe-rations-observed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let write = |into: &Path| {
            std::fs::create_dir_all(into).unwrap();
            for (c, t) in cfg.receivers.components.iter().zip(&good.traces) {
                npy::write(&into.join(format!("{}.npy", c.name())), &[2, samples], t).unwrap();
            }
            let times = good.times.clone().unwrap();
            npy::write(&into.join("time.npy"), &[times.len()], &times).unwrap();
        };
        let toml_dir = |cfg: &Config| {
            let mut c = cfg.clone();
            c.inversion.as_mut().unwrap().observed = dir.join("observed");
            c
        };
        write(&dir.join("observed"));
        Inversion::from_config(&toml_dir(&cfg), &dir, Compute::Cpu).unwrap();
        std::fs::remove_dir_all(dir.join("observed")).unwrap();
        write(&dir.join("observed").join(shot_dir(0)));
        Inversion::from_config(&toml_dir(&cfg), &dir, Compute::Cpu).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
