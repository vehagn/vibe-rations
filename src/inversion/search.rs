//! The optimiser's tools: L-BFGS's pairs and direction, the line search that takes a step
//! along it, and the truncated conjugate gradients of a Newton step.

use std::collections::VecDeque;

use anyhow::Result;
use rayon::prelude::*;
use serde::Serialize;

use crate::grid::Grid;
use crate::maths;

/// The limited-memory BFGS approximation of the inverse Hessian: the last few changes of the
/// unknowns (s) and of the gradient (y).
#[derive(Clone, Debug, Default)]
pub struct Lbfgs {
    memory: usize,
    pub(super) pairs: VecDeque<(Vec<f64>, Vec<f64>)>,
    /// The smoothing in its initial inverse Hessian, if any ([`Lbfgs::smoothing`]).
    smoothing: Option<Smoothing>,
}

impl Lbfgs {
    pub fn new(memory: usize) -> Self {
        Self {
            memory,
            pairs: VecDeque::with_capacity(memory),
            smoothing: None,
        }
    }

    /// With `smoothing` G in the initial inverse Hessian: G P G in place of the diagonal P
    /// ([`Lbfgs::direction`]), kept through [`Lbfgs::clear`].
    pub fn smoothing(mut self, smoothing: Smoothing) -> Self {
        self.smoothing = Some(smoothing);
        self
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

    /// Bytes its pairs hold, and its smoothing's copy of the free nodes' indices.
    pub fn memory_bytes(&self) -> usize {
        8 * self
            .pairs
            .iter()
            .map(|(s, y)| s.len() + y.len())
            .sum::<usize>()
            + self.smoothing.as_ref().map_or(0, Smoothing::memory_bytes)
    }

    /// -H g by the two-loop recursion (Nocedal & Wright 2006, algorithm 7.4), with the initial
    /// inverse Hessian γP: P the diagonal `preconditioner` (or the identity), γ = sᵀy / yᵀPy of
    /// the newest pair, or 1 if there are none. With a [`Smoothing`] G, P becomes G P G,
    /// symmetric and positive semi-definite as an initial matrix must be, and every step
    /// ends smoothed.
    pub fn direction(&self, g: &[f64], preconditioner: Option<&[f64]>) -> Vec<f64> {
        let mut q = g.to_vec();
        let mut alphas = Vec::with_capacity(self.pairs.len());
        for (s, y) in self.pairs.iter().rev() {
            let rho = 1.0 / dot(y, s);
            let a = rho * dot(s, &q);
            axpy(&mut q, -a, y);
            alphas.push(a);
        }
        let apply = |v: &mut [f64]| match &self.smoothing {
            None => {
                if let Some(p) = preconditioner {
                    v.iter_mut().zip(p).for_each(|(v, p)| *v *= p);
                }
            }
            Some(smoothing) => {
                smoothing.apply(v);
                if let Some(p) = preconditioner {
                    v.iter_mut().zip(p).for_each(|(v, p)| *v *= p);
                }
                smoothing.apply(v);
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

/// A Gaussian smoothing G of each parameter's unknowns, for L-BFGS's initial inverse
/// Hessian G P G: the unknowns of one parameter put on the grid (zero elsewhere), convolved
/// with a Gaussian of width σ/√2 along every axis whose weights sum to one (zero beyond the
/// grid's edges), and read back. G is a symmetric matrix, so G P G = (√P G)ᵀ (√P G) is
/// positive semi-definite for any diagonal P ≥ 0, exactly, and where P is even G P G
/// smooths by a Gaussian of σ. Smoothing through the fixed nodes between the free ones
/// (water, a fixed top) keeps it symmetric; the parameters don't mix. Smoothing the
/// preconditioned gradient alone, S P g, would not be symmetric, and L-BFGS's pairs would
/// then no longer describe one matrix.
#[derive(Clone, Debug)]
pub struct Smoothing {
    /// The grid's interior nodes along each axis.
    n: [usize; 3],
    /// Each axis's weights from the centre out, for G (none along an axis one node across).
    kernels: [Vec<f64>; 3],
    /// Each parameter's free nodes (interior indices), in the unknowns' order.
    parts: Vec<Vec<usize>>,
}

impl Smoothing {
    /// Width `sigma` (metres) on `grid`, for unknowns made of `parts`, each parameter's free
    /// nodes in order.
    pub fn new(grid: &Grid, parts: Vec<Vec<usize>>, sigma: f64) -> Self {
        let width = sigma / std::f64::consts::SQRT_2;
        let kernels = std::array::from_fn(|axis| {
            let len = grid.n[axis];
            if len < 2 {
                return Vec::new();
            }
            let reach = ((3.0 * width / grid.h[axis]).ceil() as usize).min(len - 1);
            let raw: Vec<f64> = (0..=reach)
                .map(|j| maths::exp(-0.5 * (j as f64 * grid.h[axis] / width).powi(2)))
                .collect();
            let total = raw[0] + 2.0 * raw[1..].iter().sum::<f64>();
            raw.iter().map(|w| w / total).collect()
        });
        Self {
            n: grid.n,
            kernels,
            parts,
        }
    }

    /// Bytes it holds: the free nodes' indices. The two fields on the grid that [`Smoothing::apply`]
    /// convolves are held only while a direction is computed, between a search's trials.
    pub fn memory_bytes(&self) -> usize {
        std::mem::size_of::<usize>() * self.parts.iter().map(Vec::len).sum::<usize>()
    }

    /// G applied to `v`, the unknowns, in place.
    pub fn apply(&self, v: &mut [f64]) {
        let len: usize = self.n.iter().product();
        let mut field = vec![0.0; len];
        let mut other = vec![0.0; len];
        let mut start = 0;
        for nodes in &self.parts {
            let part = &mut v[start..start + nodes.len()];
            start += nodes.len();
            field.iter_mut().for_each(|f| *f = 0.0);
            for (&node, &x) in nodes.iter().zip(part.iter()) {
                field[node] = x;
            }
            for (axis, kernel) in self.kernels.iter().enumerate() {
                if !kernel.is_empty() {
                    convolve(&field, &mut other, self.n, axis, kernel);
                    std::mem::swap(&mut field, &mut other);
                }
            }
            for (&node, x) in nodes.iter().zip(part.iter_mut()) {
                *x = field[node];
            }
        }
    }
}

/// `src` (interior nodes, x fastest) convolved along `axis` with the symmetric `kernel`
/// (weights from the centre out) into `dst`, nothing beyond the grid's edges.
fn convolve(src: &[f64], dst: &mut [f64], n: [usize; 3], axis: usize, kernel: &[f64]) {
    let [nx, ny, _] = n;
    let stride = [1, nx, nx * ny][axis];
    let len = n[axis];
    let reach = kernel.len() - 1;
    dst.par_chunks_mut(nx * ny)
        .enumerate()
        .for_each(|(k, plane)| {
            for (q, out) in plane.iter_mut().enumerate() {
                let i = [q % nx, q / nx, k][axis];
                let base = k * nx * ny + q - i * stride;
                let (lo, hi) = (i.saturating_sub(reach), (i + reach).min(len - 1));
                *out = (lo..=hi)
                    .map(|j| kernel[i.abs_diff(j)] * src[base + j * stride])
                    .sum();
            }
        });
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
pub(super) fn search_bytes(n: usize) -> usize {
    (8 + 8 + 1) * n
}

/// What a search along one direction tried.
#[derive(Default)]
pub(super) struct Tries {
    pub(super) trials: usize,
    pub(super) errors: usize,
    pub(super) last_error: Option<anyhow::Error>,
}

/// Unknowns a small step down the gradient `g` leaves where they are at `x`: pinned to a bound.
/// None if the gradient vanishes.
pub(super) fn pinned_unknowns(
    x: &[f64],
    g: &[f64],
    project: impl Fn(&mut [f64]),
) -> Option<Vec<bool>> {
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
pub(super) fn armijo(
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

pub(super) fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

pub(super) fn norm(a: &[f64]) -> f64 {
    dot(a, a).sqrt()
}

pub(super) fn axpy(y: &mut [f64], a: f64, x: &[f64]) {
    y.iter_mut().zip(x).for_each(|(y, x)| *y += a * x);
}
