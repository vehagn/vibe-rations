//! The Born run: the change of a run's traces for a small change of its model, J δm, from a
//! second solver stepped beside the forward one (the tangent-linear model of the discrete run;
//! Tarantola 1984's Born approximation, Fichtner & Trampert 2011's scattered field δ₁u).
//!
//! With the forward equations written as in the `gradient` module, v⁽ⁿ⁺½⁾ - v⁽ⁿ⁻½⁾ =
//! B (D σ⁽ⁿ⁾ + f⁽ⁿ⁾) and σ⁽ⁿ⁺¹⁾ - σ⁽ⁿ⁾ = M e⁽ⁿ⁺½⁾ + g⁽ⁿ⁾, a change δB, δM of the staggered
//! material changes the fields by δv, δσ with
//!
//! δv⁽ⁿ⁺½⁾ - δv⁽ⁿ⁻½⁾ = B D δσ⁽ⁿ⁾ + (δB / B) (v⁽ⁿ⁺½⁾ - v⁽ⁿ⁻½⁾),
//! δσ⁽ⁿ⁺¹⁾ - δσ⁽ⁿ⁾ = M e(δv⁽ⁿ⁺½⁾) + δM e⁽ⁿ⁺½⁾:
//!
//! the solver's own step on δv and δσ, with the forward run's velocity change and strain rate
//! as sources, which its layers, sponge and free surface then treat as they treat the
//! forward run's. Receivers read δv and δσ as they read the forward fields, and the
//! time-dispersion transform, linear, un-warps them alike. The sources are the gradient's
//! terms (`gradient::correlate`) untransposed, through the same averaging and the same
//! plane-stress moduli on the free surface, so the Born run and the gradient are each
//! other's transposes: ⟨J δm, r⟩ = ⟨δm, Jᵀ r⟩ to single-precision round-off, wherever the
//! gradient is exact (outside the absorbing layers).
//!
//! With the gradient it gives the Gauss–Newton Hessian's products, JᵀWJ δm: the Born traces,
//! weighed by the misfit's Hessian in the samples (`Misfit::gauss_newton_source`), are the
//! adjoint source of a gradient run.
//!
//! In a medium that attenuates (crate::attenuation) the stress update is σ⁽ⁿ⁺¹⁾ - σ⁽ⁿ⁾ =
//! M (R e)⁽ⁿ⁺½⁾, with M the unrelaxed moduli and R the relaxations, which depend on 1/Q of
//! each modulus where it acts, s. Both follow the model: with Qp and Qs held, a change of ρ,
//! λ and μ changes M and, where the bulk modulus acts and between nodes, s. So
//!
//! δσ⁽ⁿ⁺¹⁾ - δσ⁽ⁿ⁾ = M R e(δv⁽ⁿ⁺½⁾) + δM (R e)⁽ⁿ⁺½⁾ + M δs (∂R/∂s e)⁽ⁿ⁺½⁾:
//!
//! still the solver's own step on δv and δσ, its own mechanisms' memory starting at rest,
//! with sources made of what the forward step's relaxations made of its strain rates and of
//! that's derivative with respect to 1/Q, both of which the forward step keeps
//! ([`Relaxed`]), so the forward run's memory is not read. On a free surface σzz stays zero,
//! and the sources' share of it is taken up by the ∂z vz that cancels it
//! ([`Solver::hold_surface`]), as the stress update takes up its own.

use anyhow::{Result, ensure};
use rayon::prelude::*;

use crate::medium::{Attenuating, Medium};
use crate::model::Model;
use crate::receiver::Receivers;
use crate::simulation::Simulation;
use crate::solver::{Fields, Relaxation, Relaxed, Solver};

/// A change of the model at every interior node (x fastest, like [`Model`]), in the
/// parameters the solver's material is made of.
#[derive(Clone, Debug)]
pub struct Change {
    /// δρ, kg/m³.
    pub rho: Vec<f64>,
    /// δλ, Pa.
    pub lambda: Vec<f64>,
    /// δμ, Pa.
    pub mu: Vec<f64>,
    /// In a medium that attenuates, δ(1/Qp) and δ(1/Qs), the density and the speeds at the
    /// reference frequency held, as [`crate::gradient::Gradient::loss`] is the derivative
    /// with respect to them. `None` holds the quality factors.
    pub loss: Option<[Vec<f64>; 2]>,
}

impl Change {
    /// Bytes its arrays hold.
    pub(crate) fn memory_bytes(&self) -> usize {
        let arrays = [&self.rho, &self.lambda, &self.mu].into_iter();
        arrays
            .chain(self.loss.iter().flatten())
            .map(|a| std::mem::size_of_val(a.as_slice()))
            .sum()
    }

    /// The change of ρ, λ and μ for changes of vp, vs and ρ (`speeds`, in that order) at the
    /// nodes of `model`, to first order: with λ = ρ(vp² - 2vs²) and μ = ρ vs², δλ = (vp² -
    /// 2vs²) δρ + 2ρ vp δvp - 4ρ vs δvs and δμ = vs² δρ + 2ρ vs δvs. The transpose of
    /// [`crate::gradient::Gradient::velocities`].
    pub fn from_velocities(model: &Model, speeds: [&[f64]; 3]) -> Self {
        let [dvp, dvs, drho] = speeds;
        let n = model.vp.len();
        let (mut rho, mut lambda, mut mu) = (vec![0.0; n], vec![0.0; n], vec![0.0; n]);
        for i in 0..n {
            let (a, b, r) = (model.vp[i] as f64, model.vs[i] as f64, model.rho[i] as f64);
            rho[i] = drho[i];
            lambda[i] =
                (a * a - 2.0 * b * b) * drho[i] + 2.0 * r * a * dvp[i] - 4.0 * r * b * dvs[i];
            mu[i] = b * b * drho[i] + 2.0 * r * b * dvs[i];
        }
        Self {
            rho,
            lambda,
            mu,
            loss: None,
        }
    }

    /// The same change with the quality factors' besides: δ(1/Qp) and δ(1/Qs) at the nodes.
    pub fn with_losses(mut self, losses: [Vec<f64>; 2]) -> Self {
        self.loss = Some(losses);
        self
    }

    /// Σ δm · g over the nodes, for a gradient `g` in the same parameters: the change of the
    /// misfit the gradient predicts.
    pub fn dot(&self, g: &crate::gradient::Gradient) -> f64 {
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
        let losses = match (&self.loss, &g.loss) {
            (Some(d), Some(g)) => dot(&d[0], &g[0]) + dot(&d[1], &g[1]),
            _ => 0.0,
        };
        dot(&self.rho, &g.rho) + dot(&self.lambda, &g.lambda) + dot(&self.mu, &g.mu) + losses
    }
}

/// The change of the solver's staggered material ([`crate::solver::Material`]), padded like
/// it: δB/B at the velocity positions, dt δ(λ + 2μ) and dt δλ at the nodes (on the free
/// surface the plane-stress moduli's changes instead), and dt δμ̄ at the shear positions.
pub(crate) struct MaterialChange {
    /// δB/B at the vx, vy and vz positions.
    b: [Vec<f32>; 3],
    l2m: Vec<f32>,
    lam: Vec<f32>,
    /// At the σxy, σxz and σyz positions.
    shear: [Vec<f32>; 3],
    /// In a medium that attenuates, the change of 1/Q where a modulus acts; the moduli's
    /// changes above are then the unrelaxed ones'.
    loss: Option<LossChange>,
}

/// The change of 1/Q of the moduli for a change of the model, padded like the material: the
/// bulk modulus's at the nodes, which follows both speeds and both quality factors, and
/// the shear modulus's at the σxy, σxz and σyz positions, a mean of four nodes' weighted by
/// compliance. The shear modulus's own at a node is 1/Qs: `deviator` holds its change where
/// the quality factors change, and is `None` where they are held, so that such a change
/// takes the operations it took.
struct LossChange {
    bulk: Vec<f32>,
    shear: [Vec<f32>; 3],
    deviator: Option<Vec<f32>>,
}

impl MaterialChange {
    /// Forward differentiation of `Material::new` (the free surface's moduli as the stress
    /// update forms them), node by node as `gradient::to_nodes` transposes it.
    pub(crate) fn new(s: &Solver, change: &Change) -> Self {
        if let Medium::Lossy(medium) = s.medium() {
            return Self::relaxing(s, medium, change);
        }
        let g = s.grid();
        let [nx, ny, nz] = g.n;
        let len = g.padded_len();
        let dt = s.dt();
        let model = s.model();
        let m = s.material();
        let mut out = Self {
            b: std::array::from_fn(|_| vec![0.0; len]),
            l2m: vec![0.0; len],
            lam: vec![0.0; len],
            shear: std::array::from_fn(|_| vec![0.0; len]),
            loss: None,
        };
        let node = |i: usize, j: usize, k: usize| {
            g.interior_idx(i.min(nx - 1), j.min(ny - 1), k.min(nz - 1))
        };
        let mu_at = |q: usize| model.rho[q] as f64 * (model.vs[q] as f64).powi(2);
        for k in 0..nz {
            for j in 0..ny {
                for i in 0..nx {
                    let p = g.idx(i, j, k);
                    let here = node(i, j, k);
                    // B = 2dt/(ρ₁ + ρ₂): δB/B = -(δρ₁ + δρ₂)/(ρ₁ + ρ₂).
                    for c in 0..3 {
                        let mut next = [i, j, k];
                        next[c] += 1;
                        let there = node(next[0], next[1], next[2]);
                        let sum = model.rho[here] as f64 + model.rho[there] as f64;
                        out.b[c][p] = (-(change.rho[here] + change.rho[there]) / sum) as f32;
                    }
                    let (dl2m, dlam) = (
                        dt * (change.lambda[here] + 2.0 * change.mu[here]),
                        dt * change.lambda[here],
                    );
                    if s.free_surface() && k == 0 {
                        // a = l2m - lam²/l2m and b = lam - lam²/l2m.
                        let (l2, l) = (m.l2m[p] as f64, m.lam[p] as f64);
                        let r = if l2 > 0.0 { l / l2 } else { 0.0 };
                        out.l2m[p] = ((1.0 + r * r) * dl2m - 2.0 * r * dlam) as f32;
                        out.lam[p] = (r * r * dl2m + (1.0 - 2.0 * r) * dlam) as f32;
                    } else {
                        out.l2m[p] = dl2m as f32;
                        out.lam[p] = dlam as f32;
                    }
                    // dt × the harmonic mean H of μ at four nodes, ∂H/∂μ_q = H²/(4 μ_q²).
                    for (c, axes) in [[0, 1], [0, 2], [1, 2]].into_iter().enumerate() {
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
                        let d: f64 = corners
                            .iter()
                            .zip(&mus)
                            .map(|(&q, &mu)| h * h / (4.0 * mu * mu) * change.mu[q])
                            .sum();
                        out.shear[c][p] = (dt * d) as f32;
                    }
                }
            }
        }
        out
    }

    /// [`MaterialChange::new`] in a medium that attenuates: `gradient::relaxed_to_nodes`
    /// untransposed and, where the quality factors change, `gradient::losses_to_nodes`. At
    /// a node the unrelaxed shear modulus is the model's times its stiffening, and the
    /// unrelaxed bulk modulus and its 1/Q follow both of the model's moduli
    /// ([`crate::attenuation::Mechanisms::sensitivity`]); at a shear position the modulus is
    /// the harmonic mean H of four nodes' unrelaxed μ and its 1/Q their mean s̄ weighted by
    /// compliance, ∂H/∂μ_q = H²/(4 μ_q²) and ∂s̄/∂μ_q = (s̄ − s_q) / (μ_q² Σ 1/μ). The free
    /// surface needs no moduli of its own: the stress update's condition there is the Born
    /// run's too.
    ///
    /// A node's 1/Qp and 1/Qs move the same things with the speeds held
    /// ([`crate::attenuation::Mechanisms::loss_sensitivity`]): the unrelaxed moduli stiffen,
    /// μ_q′ = μ σ′(1/Qs) for the shear modulus, the bulk modulus's 1/Q is theirs combined,
    /// the shear modulus's at the node is 1/Qs itself, and at a shear position ∂H/∂s_q =
    /// H²/(4 μ_q²) μ_q′ and ∂s̄/∂s_q = 1/(μ_q Σ 1/μ) + (s̄ − s_q)/(μ_q² Σ 1/μ) μ_q′.
    fn relaxing(s: &Solver, attenuating: Attenuating<'_>, change: &Change) -> Self {
        let g = s.grid();
        let [nx, ny, nz] = g.n;
        let len = g.padded_len();
        let dt = s.dt();
        let model = s.model();
        let (mechanisms, lost) = (&attenuating.relaxation.mechanisms, attenuating.loss);
        let mut out = Self {
            b: std::array::from_fn(|_| vec![0.0; len]),
            l2m: vec![0.0; len],
            lam: vec![0.0; len],
            shear: std::array::from_fn(|_| vec![0.0; len]),
            loss: None,
        };
        let mut loss = LossChange {
            bulk: vec![0.0; len],
            shear: std::array::from_fn(|_| vec![0.0; len]),
            deviator: change.loss.as_ref().map(|_| vec![0.0; len]),
        };
        let node = |i: usize, j: usize, k: usize| {
            g.interior_idx(i.min(nx - 1), j.min(ny - 1), k.min(nz - 1))
        };
        // A node's shear modulus stiffened, its stiffening and its 1/Q, as the gradient's
        // chain rule takes them; most nodes lose what their neighbour does.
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
        // How a node's unrelaxed shear modulus grows with its 1/Qs, μ σ′, kept likewise.
        let slope = std::cell::Cell::new((f32::NAN, 0.0f64));
        let stiffer_at = |q: usize| {
            let mu = model.rho[q] as f64 * (model.vs[q] as f64).powi(2);
            let loss = lost.s[q];
            if mu == 0.0 {
                return 0.0;
            }
            if slope.get().0 != loss {
                slope.set((loss, mechanisms.stiffening_slope(loss as f64)));
            }
            mu * slope.get().1
        };
        let mut medium = ([0.0f32; 4], None);
        let mut lossy = ([0.0f32; 4], None);
        for k in 0..nz {
            for j in 0..ny {
                for i in 0..nx {
                    let p = g.idx(i, j, k);
                    let here = node(i, j, k);
                    for c in 0..3 {
                        let mut next = [i, j, k];
                        next[c] += 1;
                        let there = node(next[0], next[1], next[2]);
                        let sum = model.rho[here] as f64 + model.rho[there] as f64;
                        out.b[c][p] = (-(change.rho[here] + change.rho[there]) / sum) as f32;
                    }
                    let values = [model.vp[here], model.vs[here], lost.p[here], lost.s[here]];
                    if medium.0 != values || medium.1.is_none() {
                        let [vp, vs, lp, ls] = values.map(f64::from);
                        medium = (values, Some(mechanisms.sensitivity(vp, vs, lp, ls)));
                    }
                    let follows = medium.1.expect("just set");
                    // The model's P modulus and shear modulus change; the unrelaxed bulk
                    // modulus, twice the unrelaxed shear modulus and the bulk modulus's 1/Q
                    // follow.
                    let (d_p, d_mu) =
                        (change.lambda[here] + 2.0 * change.mu[here], change.mu[here]);
                    let mut d_kappa = dt * (follows.bulk[0] * d_p + follows.bulk[1] * d_mu);
                    let mut d_two_mu = 2.0 * dt * follows.shear * d_mu;
                    let mut d_bulk_loss = (follows.bulk_loss[0] * d_p
                        + follows.bulk_loss[1] * d_mu)
                        / model.rho[here] as f64;
                    if let (Some([of_p, of_s]), Some(deviator)) = (&change.loss, &mut loss.deviator)
                    {
                        // The node's own 1/Qp and 1/Qs change: the unrelaxed moduli over
                        // density follow, and so do the two moduli's 1/Q.
                        let (ds_p, ds_s) = (of_p[here], of_s[here]);
                        if ds_p != 0.0 || ds_s != 0.0 {
                            if lossy.0 != values || lossy.1.is_none() {
                                let [vp, vs, lp, ls] = values.map(f64::from);
                                lossy = (values, Some(mechanisms.loss_sensitivity(vp, vs, lp, ls)));
                            }
                            let losing = lossy.1.expect("just set");
                            let rho = model.rho[here] as f64;
                            d_kappa += dt * rho * (losing.bulk[0] * ds_p + losing.bulk[1] * ds_s);
                            d_two_mu += 2.0 * dt * rho * losing.shear * ds_s;
                            d_bulk_loss += losing.bulk_loss[0] * ds_p + losing.bulk_loss[1] * ds_s;
                            if model.vs[here] > 0.0 {
                                deviator[p] = ds_s as f32;
                            }
                        }
                    }
                    out.lam[p] = (d_kappa - d_two_mu / 3.0) as f32;
                    out.l2m[p] = (d_kappa + 2.0 / 3.0 * d_two_mu) as f32;
                    loss.bulk[p] = d_bulk_loss as f32;
                    for (c, axes) in [[0, 1], [0, 2], [1, 2]].into_iter().enumerate() {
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
                        let (mut d_h, mut d_mean) = (0.0, 0.0);
                        for (&q, &(mu, stiffening, s)) in corners.iter().zip(&shears) {
                            let d = stiffening * change.mu[q];
                            d_h += h * h / (4.0 * mu * mu) * d;
                            d_mean += (mean - s) / (mu * mu * compliance) * d;
                        }
                        if let Some([_, d_s]) = &change.loss {
                            for (&q, &(mu, _, s)) in corners.iter().zip(&shears) {
                                if d_s[q] == 0.0 {
                                    continue;
                                }
                                // The corner's unrelaxed modulus stiffens, and its 1/Qs
                                // is one of the mean's four.
                                let d = stiffer_at(q) * d_s[q];
                                d_h += h * h / (4.0 * mu * mu) * d;
                                d_mean += (mean - s) / (mu * mu * compliance) * d
                                    + d_s[q] / (mu * compliance);
                            }
                        }
                        out.shear[c][p] = (dt * d_h) as f32;
                        loss.shear[c][p] = d_mean as f32;
                    }
                }
            }
        }
        out.loss = Some(loss);
        out
    }

    /// Adds δM (R e) + M δs (∂R/∂s e) to the stresses of `born`, a Born run in a medium that
    /// attenuates, `relaxed` holding what the forward step's relaxations made of its strain
    /// rates and that's derivative with respect to 1/Q ([`Relaxed`], of that step alone).
    /// The normal stresses take them as the update does: the bulk modulus's with the
    /// dilatation, twice the shear modulus's with the deviators, whose 1/Q at a node is
    /// 1/Qs and changes only where the quality factors do. On a free surface σzz stays
    /// zero: what it would have gained is taken up by the strain that cancels it
    /// ([`Solver::hold_surface`]).
    pub(crate) fn add_relaxed_stress(
        &self,
        born: &mut Solver,
        relaxed: &Relaxed,
        kept: Option<&mut Relaxed>,
        noted: Option<&mut [f32]>,
    ) {
        let loss = self.loss.as_ref().expect("a medium that attenuates");
        let g = born.grid();
        let [nx, ny, nz] = g.n;
        let plane = g.plane_len();
        let halo = g.halos()[2];
        let surface = born.free_surface();
        let mut pull = vec![0.0f32; if surface { nx * ny } else { 0 }];
        let (m, f) = born.material_and_fields();
        let [of_theta, of_xx, of_yy, of_xy, of_xz, of_yz] = &relaxed.strain;
        let [lost_theta, lost_xx, lost_yy, lost_xy, lost_xz, lost_yz] = &relaxed.loss;
        // Where the node's own 1/Qs changes, the deviators gain twice the shear modulus
        // times that change times their ∂R/∂s.
        let own = |p: usize| loss.deviator.as_ref().map(|d| d[p]).filter(|&d| d != 0.0);
        let rows = halo * plane..(halo + nz) * plane;
        f.sxx[rows.clone()]
            .par_chunks_mut(plane)
            .zip(f.syy[rows.clone()].par_chunks_mut(plane))
            .zip(f.szz[rows.clone()].par_chunks_mut(plane))
            .enumerate()
            .for_each(|(k, ((xx, yy), zz))| {
                for j in 0..ny {
                    let row = g.idx(0, j, k);
                    let local = row - (halo + k) * plane;
                    for i in 0..nx {
                        let (p, q) = (row + i, local + i);
                        let two_mu = m.l2m[p] - m.lam[p];
                        let kappa = two_mu * THIRD + m.lam[p];
                        let d_two_mu = self.l2m[p] - self.lam[p];
                        let d_kappa = d_two_mu * THIRD + self.lam[p];
                        let pressure =
                            d_kappa * of_theta[p] + kappa * (loss.bulk[p] * lost_theta[p]);
                        let (mut x, mut y) = (d_two_mu * of_xx[p], d_two_mu * of_yy[p]);
                        if let Some(d) = own(p) {
                            x += two_mu * (d * lost_xx[p]);
                            y += two_mu * (d * lost_yy[p]);
                        }
                        xx[q] += x + pressure;
                        yy[q] += y + pressure;
                        if !(surface && k == 0) {
                            zz[q] += pressure - (x + y);
                        }
                    }
                }
            });
        if surface {
            for j in 0..ny {
                let row = g.idx(0, j, 0);
                for i in 0..nx {
                    let p = row + i;
                    let d_two_mu = self.l2m[p] - self.lam[p];
                    let d_kappa = d_two_mu * THIRD + self.lam[p];
                    let two_mu = m.l2m[p] - m.lam[p];
                    let kappa = two_mu * THIRD + m.lam[p];
                    let pressure = d_kappa * of_theta[p] + kappa * (loss.bulk[p] * lost_theta[p]);
                    let (mut x, mut y) = (d_two_mu * of_xx[p], d_two_mu * of_yy[p]);
                    if let Some(d) = own(p) {
                        x += two_mu * (d * lost_xx[p]);
                        y += two_mu * (d * lost_yy[p]);
                    }
                    pull[j * nx + i] = pressure - (x + y);
                }
            }
        }
        for (c, (sigma, modulus)) in [
            (&mut f.sxy, &m.mxy),
            (&mut f.sxz, &m.mxz),
            (&mut f.syz, &m.myz),
        ]
        .into_iter()
        .enumerate()
        {
            let (of, lost) = [(of_xy, lost_xy), (of_xz, lost_xz), (of_yz, lost_yz)][c];
            let (change, its_loss) = (&self.shear[c], &loss.shear[c]);
            sigma[rows.clone()]
                .par_iter_mut()
                .enumerate()
                .for_each(|(q, v)| {
                    let p = rows.start + q;
                    *v += change[p] * of[p] + modulus[p] * (its_loss[p] * lost[p]);
                });
        }
        if surface {
            born.hold_surface(&pull, kept, noted);
        }
    }

    /// For the change of an adjoint run in a medium that attenuates (`crate::hessian`):
    /// adds to `total`, what that run keeps of its relaxations, the share that the change
    /// of 1/Q has in what the adjoint run `adjoint` keeps, whose moduli relax as
    /// `relaxation` says. The relaxations' sum gains δs
    /// times its derivative with respect to 1/Q, which `step` holds for the adjoint step
    /// just taken, and that derivative δs times the second, ∂²R/∂s² e = k″(s) e + Σ
    /// (a″(s)/a(s)) ψ, worked out here from the step's relaxed strain, R e = (1 + k(s)) e +
    /// Σ ψ, and the mechanisms' memory ψ as the step left it. Where a modulus's 1/Q is held
    /// (the shear modulus's at a node, unless the quality factors change) there is nothing
    /// to add.
    pub(crate) fn add_loss_change(
        &self,
        adjoint: &Solver,
        relaxation: &Relaxation,
        step: &Relaxed,
        total: &mut Relaxed,
    ) {
        let loss = self.loss.as_ref().expect("a medium that attenuates");
        let stepping = &relaxation.stepping;
        let memory = adjoint.relaxing();
        let g = adjoint.grid();
        let [nx, ny, nz] = g.n;
        let len = g.interior_len();
        // Which of the six strains, the change of its modulus's 1/Q and that 1/Q.
        let mut of = vec![
            (0, &loss.bulk, &relaxation.bulk),
            (3, &loss.shear[0], &relaxation.sxy),
            (4, &loss.shear[1], &relaxation.sxz),
            (5, &loss.shear[2], &relaxation.syz),
        ];
        if let Some(deviator) = &loss.deviator {
            of.extend([
                (1, deviator, &relaxation.shear),
                (2, deviator, &relaxation.shear),
            ]);
        }
        for (c, change, s) in of {
            let (sum, lost) = (&mut total.strain[c], &mut total.loss[c]);
            for k in 0..nz {
                for j in 0..ny {
                    let (row, at) = (g.idx(0, j, k), g.interior_idx(0, j, k));
                    for i in 0..nx {
                        let (p, at) = (row + i, at + i);
                        let ds = change[p];
                        if ds == 0.0 {
                            continue;
                        }
                        sum[p] += ds * step.loss[c][p];
                        let of = step.strain[c][p];
                        lost[p] += ds * curved_loss(stepping, &memory[c], len, at, s[p], of);
                    }
                }
            }
        }
    }

    /// Adds (δB/B) (v⁽ⁿ⁺½⁾ - v⁽ⁿ⁻½⁾) to the Born run's velocities.
    pub(crate) fn add_velocity(&self, f: &mut Fields, before: &[Vec<f32>; 3], after: [&[f32]; 3]) {
        let [vx, vy, vz] = [&mut f.vx, &mut f.vy, &mut f.vz];
        for (c, v) in [vx, vy, vz].into_iter().enumerate() {
            v.par_iter_mut()
                .zip(&self.b[c])
                .zip(after[c].par_iter().zip(&before[c]))
                .for_each(|((v, &b), (&a, &p))| *v += b * (a - p));
        }
    }

    /// Adds δM e to the Born run's stresses, `e` the forward strain rates
    /// ([`Solver::strain_rate`]), or any strain at the stresses' positions. On a free surface
    /// the plane-stress moduli act on εxx and εyy alone, as the stress update's do, and σzz
    /// stays zero.
    pub(crate) fn add_stress(&self, s: &Solver, f: &mut Fields, e: &[Vec<f32>; 6]) {
        let [exx, eyy, ezz, exy, exz, eyz] = e;
        let g = s.grid();
        // The surface plane's padded indices, if there is a free surface.
        let plane = g.plane_len();
        let surface = s
            .free_surface()
            .then(|| g.halo * plane..(g.halo + 1) * plane);
        f.sxx
            .par_iter_mut()
            .zip(f.syy.par_iter_mut())
            .zip(f.szz.par_iter_mut())
            .enumerate()
            .for_each(|(p, ((xx, yy), zz))| {
                let (l2, l) = (self.l2m[p], self.lam[p]);
                if surface.as_ref().is_some_and(|r| r.contains(&p)) {
                    *xx += l2 * exx[p] + l * eyy[p];
                    *yy += l2 * eyy[p] + l * exx[p];
                } else {
                    *xx += l2 * exx[p] + l * (eyy[p] + ezz[p]);
                    *yy += l2 * eyy[p] + l * (exx[p] + ezz[p]);
                    *zz += l2 * ezz[p] + l * (exx[p] + eyy[p]);
                }
            });

        for (sigma, (m, e)) in [&mut f.sxy, &mut f.sxz, &mut f.syz]
            .into_iter()
            .zip(self.shear.iter().zip([exy, exz, eyz]))
        {
            sigma
                .par_iter_mut()
                .zip(m)
                .zip(e)
                .for_each(|((v, &m), &e)| *v += m * e);
        }
        if s.free_surface() {
            let g = s.grid();
            for j in 0..g.n[1] {
                let row = g.idx(0, j, 0);
                f.szz[row..row + g.n[0]].fill(0.0);
            }
        }
    }

    /// The change at the positions `points` (padded indices) alone, for a change of a few
    /// nodes: per position δB/B for vx, vy and vz, the two normal moduli's changes and the
    /// three shear moduli's. `None` if it is not zero everywhere else.
    pub(crate) fn at(&self, points: &[usize]) -> Option<Vec<[f32; 8]>> {
        let arrays = [
            &self.b[0],
            &self.b[1],
            &self.b[2],
            &self.l2m,
            &self.lam,
            &self.shear[0],
            &self.shear[1],
            &self.shear[2],
        ];
        let count = |values: &mut dyn Iterator<Item = f32>| values.filter(|&v| v != 0.0).count();
        let all: usize = arrays.iter().map(|a| count(&mut a.iter().copied())).sum();
        let here: Vec<[f32; 8]> = points.iter().map(|&p| arrays.map(|a| a[p])).collect();
        (count(&mut here.iter().flatten().copied()) == all).then_some(here)
    }

    /// The change of 1/Q at the positions `points` alone, in a medium that attenuates: per
    /// position the bulk modulus's, the three shear moduli's and the shear modulus's own at
    /// the node, zero where the quality factors are held ([`MaterialChange::at`]'s
    /// companion). `None` if it is not zero everywhere else.
    pub(crate) fn loss_at(&self, points: &[usize]) -> Option<Vec<[f32; 5]>> {
        let loss = self.loss.as_ref().expect("a medium that attenuates");
        let mut arrays = vec![&loss.bulk, &loss.shear[0], &loss.shear[1], &loss.shear[2]];
        arrays.extend(&loss.deviator);
        let count = |values: &mut dyn Iterator<Item = f32>| values.filter(|&v| v != 0.0).count();
        let all: usize = arrays.iter().map(|a| count(&mut a.iter().copied())).sum();
        let at = |p: usize| std::array::from_fn(|c| arrays.get(c).map_or(0.0, |a| a[p]));
        let here: Vec<[f32; 5]> = points.iter().map(|&p| at(p)).collect();
        (count(&mut here.iter().flatten().copied()) == all).then_some(here)
    }

    /// Its arrays in the order of the material's own (`Material`, and so a GPU's): δB/B
    /// for vx, vy and vz, then the changes of lam and l2m, then of the three shear moduli.
    #[cfg(unix)]
    pub(crate) fn arrays(&self) -> [&[f32]; 8] {
        [
            &self.b[0],
            &self.b[1],
            &self.b[2],
            &self.lam,
            &self.l2m,
            &self.shear[0],
            &self.shear[1],
            &self.shear[2],
        ]
    }

    /// In a medium that attenuates, what the stress update's share of the change is made
    /// of, as a GPU takes it (`moved` in `cuda/kernels.cu`): ten values a padded node, the
    /// changes of lam, of l2m and of the three shear moduli, then of 1/Q of the bulk
    /// modulus at the node, of the shear modulus at the three shear positions and of its
    /// own at the node, 1/Qs, zero where the quality factors are held.
    #[cfg(unix)]
    pub(crate) fn relaxed_arrays(&self) -> Option<Vec<f32>> {
        let loss = self.loss.as_ref()?;
        let [xy, xz, yz] = &self.shear;
        let [lost_xy, lost_xz, lost_yz] = &loss.shear;
        let arrays = [
            &self.lam, &self.l2m, xy, xz, yz, &loss.bulk, lost_xy, lost_xz, lost_yz,
        ];
        let mut of_nodes = vec![0.0f32; 10 * self.lam.len()];
        let deviator = loss.deviator.iter().map(|d| (9, d));
        for (c, values) in arrays.into_iter().enumerate().chain(deviator) {
            for (node, &v) in of_nodes.as_chunks_mut::<10>().0.iter_mut().zip(values) {
                node[c] = v;
            }
        }
        Some(of_nodes)
    }

    pub(crate) fn memory_bytes(&self) -> usize {
        let loss = self
            .loss
            .iter()
            .flat_map(|l| l.shear.iter().chain([&l.bulk]).chain(&l.deviator));
        4 * self
            .b
            .iter()
            .chain(&self.shear)
            .chain([&self.l2m, &self.lam])
            .chain(loss)
            .map(Vec::len)
            .sum::<usize>()
    }
}

/// A third, written out as the solver's stress update has it.
const THIRD: f32 = 1.0 / 3.0;

/// What the second derivative with respect to 1/Q of a relaxation makes of a step's strain
/// rate e, ∂²R/∂s² e = k″(s) e + Σ (a″(s)/a(s)) ψ: from what the relaxation itself made of it,
/// `relaxed` = (1 + k(s)) e + Σ ψ, and the mechanisms' memory ψ of that strain, `memory`
/// (a mechanism after another, `len` interior nodes each), at the interior node `at` as the
/// step left it; `s` is the modulus's 1/Q there.
pub(crate) fn curved_loss(
    stepping: &crate::attenuation::Stepping,
    memory: &[f32],
    len: usize,
    at: usize,
    s: f32,
    relaxed: f32,
) -> f32 {
    let cubic = crate::attenuation::Stepping::cubic;
    let curve = |c: &[f32; 3], s: f32| 6.0 * c[2] * s + 2.0 * c[1];
    let (mut held, mut curved) = (0.0f32, 0.0f32);
    for (l, a) in stepping.a.iter().enumerate() {
        let psi = memory[l * len + at];
        held += psi;
        let weight = cubic(a, s);
        if weight != 0.0 {
            curved += curve(a, s) / weight * psi;
        }
    }
    let e = (relaxed - held) / (1.0 + cubic(&stepping.k, s));
    curve(&stepping.k, s) * e + curved
}

/// [`MaterialChange::add_velocity`] for a change that is zero outside `points`
/// ([`MaterialChange::at`]), `forward` holding, per position, the forward velocities' change
/// over the step first: the same additions, so the same Born run bit for bit.
pub(crate) fn add_velocity_at(
    f: &mut Fields,
    points: &[usize],
    change: &[[f32; 8]],
    forward: &[[f32; 9]],
) {
    for ((&p, m), u) in points.iter().zip(change).zip(forward) {
        f.vx[p] += m[0] * u[0];
        f.vy[p] += m[1] * u[1];
        f.vz[p] += m[2] * u[2];
    }
}

/// [`MaterialChange::add_stress`] likewise, `forward` holding the forward strain rates after
/// the velocities' change.
pub(crate) fn add_stress_at(
    s: &Solver,
    f: &mut Fields,
    points: &[usize],
    change: &[[f32; 8]],
    forward: &[[f32; 9]],
) {
    let g = s.grid();
    let plane = g.plane_len();
    let surface = s
        .free_surface()
        .then(|| g.halo * plane..(g.halo + 1) * plane);
    for ((&p, m), u) in points.iter().zip(change).zip(forward) {
        let (l2, l) = (m[3], m[4]);
        let [exx, eyy, ezz, exy, exz, eyz] = [u[3], u[4], u[5], u[6], u[7], u[8]];
        if surface.as_ref().is_some_and(|r| r.contains(&p)) {
            f.sxx[p] += l2 * exx + l * eyy;
            f.syy[p] += l2 * eyy + l * exx;
        } else {
            f.sxx[p] += l2 * exx + l * (eyy + ezz);
            f.syy[p] += l2 * eyy + l * (exx + ezz);
            f.szz[p] += l2 * ezz + l * (exx + eyy);
        }
        f.sxy[p] += m[5] * exy;
        f.sxz[p] += m[6] * exz;
        f.syz[p] += m[7] * eyz;
    }
    if s.free_surface() {
        for j in 0..g.n[1] {
            let row = g.idx(0, j, 0);
            f.szz[row..row + g.n[0]].fill(0.0);
        }
    }
}

/// [`MaterialChange::add_relaxed_stress`] for a change that is zero outside `points`
/// ([`MaterialChange::at`] and [`MaterialChange::loss_at`]: `change` and `loss`), in a medium
/// that attenuates: `forward` holds, per position, after the velocities' change, what the
/// forward step's relaxations made of its strain rates (the dilatation's, the xx and yy
/// deviators', the three shears'), and `lost` that's derivative with respect to 1/Q for the
/// six strains in the order of [`crate::gradient::LOSSY`]. The same additions, so the same
/// Born run bit for bit; `noted` gains the strain a free surface takes up, as there.
pub(crate) fn add_relaxed_stress_at(
    born: &mut Solver,
    points: &[usize],
    change: &[[f32; 8]],
    loss: &[[f32; 5]],
    forward: &[[f32; 9]],
    lost: &[[f32; 6]],
    noted: Option<&mut [f32]>,
) {
    let g = born.grid();
    let [nx, ny, _] = g.n;
    let [hx, hy, hz] = g.halos();
    let [_, sy, sz] = g.strides();
    let surface = born.free_surface();
    let mut pull = vec![0.0f32; if surface { nx * ny } else { 0 }];
    let (m, f) = born.material_and_fields();
    let rows = points.iter().zip(change.iter().zip(loss));
    for ((&p, (d, ds)), (u, lost)) in rows.zip(forward.iter().zip(lost)) {
        let two_mu = m.l2m[p] - m.lam[p];
        let kappa = two_mu * THIRD + m.lam[p];
        let d_two_mu = d[3] - d[4];
        let d_kappa = d_two_mu * THIRD + d[4];
        let pressure = d_kappa * u[3] + kappa * (ds[0] * lost[0]);
        let (mut x, mut y) = (d_two_mu * u[4], d_two_mu * u[5]);
        if ds[4] != 0.0 {
            x += two_mu * (ds[4] * lost[4]);
            y += two_mu * (ds[4] * lost[5]);
        }
        f.sxx[p] += x + pressure;
        f.syy[p] += y + pressure;
        if surface && p / sz == hz {
            let (i, j) = (p % sy - hx, (p % sz) / sy - hy);
            pull[j * nx + i] = pressure - (x + y);
        } else {
            f.szz[p] += pressure - (x + y);
        }
        f.sxy[p] += d[5] * u[6] + m.mxy[p] * (ds[1] * lost[1]);
        f.sxz[p] += d[6] * u[7] + m.mxz[p] * (ds[2] * lost[2]);
        f.syz[p] += d[7] * u[8] + m.myz[p] * (ds[3] * lost[3]);
    }
    if surface {
        born.hold_surface(&pull, None, noted);
    }
}

/// A Born run's traces as `receivers` recorded them, un-warped as `sim`'s are once it has
/// finished.
pub(crate) fn unwarped(sim: &Simulation, receivers: &Receivers) -> Vec<Vec<f32>> {
    let samples = receivers.samples;
    let mut traces = receivers.traces.clone();
    for (&c, data) in receivers.components.iter().zip(&mut traces) {
        if let Some(warp) = sim.trace_warp(c).filter(|_| sim.traces_unwarped()) {
            data.par_chunks_mut(samples).for_each(|trace| {
                let x: Vec<f64> = trace.iter().map(|&v| v as f64).collect();
                for (t, y) in trace.iter_mut().zip(warp.apply(&x)) {
                    *t = y as f32;
                }
            });
        }
    }
    traces
}

/// The Born run beside a forward run: the change of the material, the solver holding δv and
/// δσ, and what it records.
pub(crate) struct Scattering {
    pub(crate) material: MaterialChange,
    pub(crate) solver: Solver,
    pub(crate) receivers: Receivers,
    /// The forward velocities before the step under way.
    before: [Vec<f32>; 3],
    /// The forward step's strain rates after it; in a medium that attenuates, what its
    /// relaxations made of them in their place.
    after: Medium<[Vec<f32>; 6], Relaxed>,
}

impl Scattering {
    /// At rest beside `sim`, which must be too, for the model change `change`.
    pub(crate) fn new(sim: &Simulation, change: &Change) -> Result<Self> {
        ensure!(sim.solver.step == 0, "the forward run must start at rest");
        let n = sim.solver.grid().interior_len();
        ensure!(
            change.rho.len() == n && change.lambda.len() == n && change.mu.len() == n,
            "the change has {} values, the grid {n} nodes",
            change.rho.len()
        );
        let solver = sim.solver.at_rest();
        let r = &sim.receivers;
        let receivers = Receivers::new(&solver, r.points.clone(), r.components.clone(), r.samples);
        let len = sim.solver.grid().padded_len();
        let material = MaterialChange::new(&sim.solver, change);
        let after = sim.solver.medium().map(
            |()| std::array::from_fn(|_| vec![0.0; len]),
            |_| Relaxed::zeros(len),
        );
        Ok(Self {
            material,
            solver,
            receivers,
            before: std::array::from_fn(|_| vec![0.0; len]),
            after,
        })
    }

    /// Advances the forward run a step and the Born run with it, recording both if `record`
    /// and the step is one to record ([`Simulation::advance`]); without, as
    /// [`Simulation::step`] replays.
    pub(crate) fn advance(&mut self, sim: &mut Simulation, record: bool) {
        self.advance_noting(sim, record, None);
    }

    /// [`Scattering::advance`], noting in `surfaces` ∂z vz as the free surface fixed it in
    /// this step, the forward run's and the Born run's, a value a node of the surface's
    /// plane each ([`Solver::step_noting`]): what a Hessian's correlations need there in a
    /// medium that attenuates, which alone has them noted. The Born run's holds what the
    /// surface took up of its sources too ([`Solver::hold_surface`]).
    pub(crate) fn advance_noting(
        &mut self,
        sim: &mut Simulation,
        record: bool,
        surfaces: Option<[&mut [f32]; 2]>,
    ) {
        let n = sim.solver.step;
        for (b, v) in self.before.iter_mut().zip(sim.solver.fields.velocities()) {
            b.copy_from_slice(v);
        }
        match &mut self.after {
            Medium::Lossy(relaxed) => {
                let [forward, born] = match surfaces {
                    Some([forward, born]) => [Some(forward), Some(born)],
                    None => [None, None],
                };
                relaxed.clear();
                sim.step_keeping(relaxed, forward);
                if record && n.is_multiple_of(sim.record_every) {
                    sim.receivers.record(&sim.solver);
                }
                let after = sim.solver.fields.velocities();
                let (material, before) = (&self.material, &self.before);
                self.solver
                    .step_velocity_with(|f, _| material.add_velocity(f, before, after));
                self.solver.step_stress_keeping(None, born, |s, _, noted| {
                    material.add_relaxed_stress(s, relaxed, None, noted)
                });
            }
            Medium::Elastic(strain) => {
                if record {
                    sim.advance();
                } else {
                    sim.step();
                }
                let after = sim.solver.fields.velocities();
                sim.solver.strain_rate(after, strain);
                let (forward, material, before) = (&sim.solver, &self.material, &self.before);
                self.solver.step_with(
                    |f, _| material.add_velocity(f, before, after),
                    |f, _| material.add_stress(forward, f, strain),
                );
            }
        }
        if record && n.is_multiple_of(sim.record_every) {
            self.receivers.record(&self.solver);
        }
    }

    /// The Born traces, un-warped as `sim`'s are once it has finished.
    pub(crate) fn traces(&mut self, sim: &Simulation) -> Result<Vec<Vec<f32>>> {
        ensure!(
            self.solver.peak_velocity().is_finite(),
            "the Born wavefield blew up"
        );
        Ok(unwarped(sim, &self.receivers))
    }

    /// Bytes it holds.
    pub(crate) fn memory_bytes(&self) -> usize {
        let traces: usize = self.receivers.traces.iter().map(Vec::len).sum();
        let (strain, relaxed) = match &self.after {
            Medium::Elastic(strain) => (strain.iter().map(Vec::len).sum(), 0),
            Medium::Lossy(relaxed) => (0, relaxed.memory_bytes()),
        };
        let scratch: usize = self.before.iter().map(Vec::len).sum::<usize>() + strain;
        self.solver.memory_bytes() + self.material.memory_bytes() + relaxed + 4 * (scratch + traces)
    }
}

/// What a Born run found.
pub struct Born {
    /// The change of the traces, in the layout of [`Receivers::traces`], un-warped like the
    /// forward run's.
    pub traces: Vec<Vec<f32>>,
    /// The most memory held at once besides the forward run's own.
    pub memory_bytes: usize,
}

/// Runs `sim` from rest with a Born run beside it: the change of its traces for the model
/// change `change`, to first order. `sim` ends as [`Simulation::run`] leaves it, its traces
/// finished.
pub fn born(sim: &mut Simulation, change: &Change) -> Result<Born> {
    let mut scattering = Scattering::new(sim, change)?;
    for _ in 0..sim.steps {
        scattering.advance(sim, true);
    }
    sim.finish();
    Ok(Born {
        traces: scattering.traces(sim)?,
        memory_bytes: scattering.memory_bytes(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    /// A small model of two layers that attenuate, every 1/Q `scale` times its own.
    fn layered(scale: f64) -> Simulation {
        let q = |q: f64| q / scale;
        let cfg = Config::from_toml(&format!(
            r#"
            [grid]
            points = [18, 16, 16]
            spacing = 10.0
            [time]
            duration = 0.02
            dt = 1e-3
            [boundary]
            pml_width = 3
            pml_vp_max = 2700.0
            free_surface = false
            [attenuation]
            band = [1.0, 100.0]
            reference_frequency = 25.0
            [[model.layer]]
            top = 0.0
            vp = 2000.0
            vs = 1100.0
            rho = 2000.0
            qp = {}
            qs = {}
            [[model.layer]]
            top = 80.0
            vp = 2600.0
            vs = 1500.0
            rho = 2300.0
            qp = {}
            qs = {}
            [[source]]
            position = [90.0, 80.0, 60.0]
            force = [0.0, 0.0, 1e9]
            wavelet = {{ kind = "ricker", frequency = 40.0 }}
            [receivers]
            components = ["vz"]
            [[receivers.point]]
            position = [60.0, 80.0, 50.0]
            "#,
            q(40.0),
            q(20.0),
            q(90.0),
            q(45.0)
        ))
        .unwrap();
        Simulation::new(&cfg, std::path::Path::new(".")).unwrap()
    }

    /// What a run's relaxations keep of its strain rates changes with their 1/Q as
    /// [`MaterialChange::add_loss_change`] adds it, the second derivative included: three
    /// solvers, every 1/Q of the model 0.8, 1 and 1.2 times its own, are given the same
    /// velocities step after step, so that only the relaxations differ; the difference of
    /// what the outer two keep over the steps (the sum R e and its derivative ∂R/∂s e) is
    /// what the change adds from the middle one's steps, for the difference of 1/Q where
    /// each modulus acts. Central differences, so to the third order of the fifth that 1/Q
    /// moves. Measured, the largest over the bulk modulus's and the three shear positions':
    /// the sum 7.1e-5 of its change, its derivative 4.7e-5. A Hessian's product can't show
    /// the second derivative's share, which is of second order in the change of 1/Q:
    /// leaving it out moved the product's check against differences of the gradient by
    /// under 1e-6, and its symmetry not at all.
    #[test]
    fn what_the_relaxations_keep_changes_with_their_loss_as_the_change_adds() {
        let mut runs = [0.8, 1.0, 1.2].map(layered);
        let g = runs[1].solver.grid();
        let len = g.padded_len();
        let lost = |i: usize| runs[i].solver.relaxation().unwrap().clone();
        let (below, above) = (lost(0), lost(2));
        let apart =
            |a: &[f32], b: &[f32]| -> Vec<f32> { a.iter().zip(b).map(|(a, b)| a - b).collect() };
        let zeros = || vec![0.0f32; len];
        let change = MaterialChange {
            b: std::array::from_fn(|_| zeros()),
            l2m: zeros(),
            lam: zeros(),
            shear: std::array::from_fn(|_| zeros()),
            loss: Some(LossChange {
                bulk: apart(&above.bulk, &below.bulk),
                shear: [
                    apart(&above.sxy, &below.sxy),
                    apart(&above.sxz, &below.sxz),
                    apart(&above.syz, &below.syz),
                ],
                deviator: Some(apart(&above.shear, &below.shear)),
            }),
        };
        assert!(change.loss.as_ref().unwrap().bulk.iter().any(|&d| d > 0.0));
        let mut kept: [Relaxed; 3] = std::array::from_fn(|_| Relaxed::zeros(len));
        let mut total = Relaxed::zeros(len);
        for step in 0..12 {
            for (run, kept) in runs.iter_mut().zip(&mut kept) {
                let f = &mut run.solver.fields;
                for (c, v) in [&mut f.vx, &mut f.vy, &mut f.vz].into_iter().enumerate() {
                    for (p, v) in v.iter_mut().enumerate() {
                        let phase = 0.37 * p as f32 + 1.3 * step as f32 + 2.1 * c as f32;
                        *v = phase.sin() + 0.5 * (0.011 * p as f32 * (step + 1) as f32).cos();
                    }
                }
                run.solver
                    .step_stress_keeping(Some(kept), None, |_, _, _| {});
            }
            // The middle run's step alone, as an adjoint run of a product keeps it.
            let [_, middle, _] = &mut kept;
            let relaxation = runs[1].solver.relaxation().unwrap();
            change.add_loss_change(&runs[1].solver, relaxation, middle, &mut total);
            middle.clear();
        }
        let [below, _, above] = &kept;
        let mut worst = [0.0f64; 2];
        for c in 0..6 {
            let pairs = [
                (&above.strain[c], &below.strain[c], &total.strain[c]),
                (&above.loss[c], &below.loss[c], &total.loss[c]),
            ];
            for (worst, (above, below, added)) in worst.iter_mut().zip(pairs) {
                let (mut diff, mut size) = (0.0f64, 0.0f64);
                for k in 0..g.n[2] {
                    for j in 0..g.n[1] {
                        for i in 0..g.n[0] {
                            let p = g.idx(i, j, k);
                            let d = (above[p] - below[p]) as f64;
                            diff += (d - added[p] as f64).powi(2);
                            size += d * d;
                        }
                    }
                }
                assert!(size > 0.0, "{c}: nothing changed");
                *worst = worst.max((diff / size).sqrt());
            }
        }
        println!(
            "the relaxations' sum {:.1e} of its change, its derivative {:.1e}",
            worst[0], worst[1]
        );
        assert!(worst[0] < 5e-4 && worst[1] < 5e-4, "{worst:?}");
    }
}
