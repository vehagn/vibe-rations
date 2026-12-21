//! Attenuation: a visco-elastic medium as a generalised standard linear solid.
//!
//! A modulus relaxes through a few mechanisms (Emmerich & Korn 1987; the generalised Maxwell
//! body which Moczo, Robertsson & Eisner 2007 show is the generalised Zener body too):
//!
//!   M(ω) = M_U [1 − Σ_l Y_l ω_l / (ω_l + iω)],   1/Q(ω) = Im M / Re M,
//!
//! where M_U is the unrelaxed modulus, the one a wave of infinite frequency meets, ω_l are
//! the relaxation frequencies, spread evenly in log ω over the band a run carries, and the
//! weights Y_l make Q nearly the same across that band (a field varying as e^{iωt}, so a
//! modulus that attenuates has a positive imaginary part). Bulk and shear moduli relax
//! apart, each with its own Q, which keeps the medium passive and its adjoint the forward
//! solver run backwards.
//!
//! In time, σ̇ = M_U (ė + Σ_l ζ_l) with a memory variable per mechanism,
//! ζ̇_l = −ω_l ζ_l − Y_l ω_l ė. A step holds the strain rate d and takes the memory's mean
//! over the step by the trapezoid rule, which is the absorbing layers' recursion
//! (`cpml::update`) with other coefficients:
//!
//!   ψ_l ← b_l ψ_l + a_l d,   R(d) = k d + Σ_l ψ_l,   σ ← σ + Δt M_U R(d),
//!
//! b_l = (2 − ω_l Δt) / (2 + ω_l Δt), a_l = −(1 − b_l)(1 + b_l) Y_l / (2 b_l) and
//! k = 1 + Σ_l (1 − b_l) Y_l / (2 b_l). For a strain rate e^{iωt} that is exactly the modulus
//! above at the frequency (2/Δt) tan(ωΔt/2) ([`stepped_frequency`]), so the scheme's own
//! modulus is known in closed form. The layers' own coefficients (the memory at the step's
//! end, k = 1) would be first order in Δt.
//!
//! The weights are a cubic in s = 1/Q with one set of coefficients for the whole model,
//! Y_l(s) = p_l1 s + p_l2 s² + p_l3 s³, so a node stores its s and nothing else: a single
//! shape scaled by s (the τ-method of Blanch et al. 1995) is 10–13% off in Q at Q from 100
//! to 1000, and the cubic within 0.1% of weights fitted for each Q by itself.

use crate::maths;
use anyhow::{Result, anyhow, ensure};
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

/// The most mechanisms a run may have. Three keep Q within 5% over two decades.
pub const MAX_MECHANISMS: usize = 5;

/// The smallest Q a node may have: the weights are fitted from here up.
pub const MIN_Q: f64 = 5.0;

/// How far below its shear part P waves' loss may be asked to lie, as a fraction of itself,
/// and the bulk modulus still count as just lossless and not as held there: more than the
/// rounding of 1/Qp and 1/Qs stored in single precision.
pub const BULK_LOSS_SLACK: f64 = 1e-5;

/// The terms of a weight's polynomial in 1/Q.
pub const TERMS: usize = 3;

/// The values of 1/Q the weights are fitted at, from 1/`MIN_Q` down over three decades.
const LOSSES: usize = 48;

/// The frequencies across the band at which a fit's error is measured.
const SAMPLES: usize = 64;

/// A complex number, for moduli and speeds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Complex {
    pub re: f64,
    pub im: f64,
}

impl Complex {
    pub const fn new(re: f64, im: f64) -> Self {
        Self { re, im }
    }

    pub fn abs(self) -> f64 {
        maths::hypot(self.re, self.im)
    }

    pub fn scale(self, by: f64) -> Self {
        Self::new(by * self.re, by * self.im)
    }

    /// The reciprocal.
    pub fn recip(self) -> Self {
        let d = self.re * self.re + self.im * self.im;
        Self::new(self.re / d, -self.im / d)
    }

    /// The square root in the right half plane.
    pub fn sqrt(self) -> Self {
        let r = self.abs();
        if r == 0.0 {
            return Self::new(0.0, 0.0);
        }
        // The larger of the two parts first, so nothing cancels.
        let a = ((r + self.re.abs()) / 2.0).sqrt();
        let b = self.im / (2.0 * a);
        if self.re >= 0.0 {
            Self::new(a, b)
        } else {
            Self::new(b.abs(), a.copysign(self.im))
        }
    }
}

impl std::ops::Add for Complex {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self::new(self.re + o.re, self.im + o.im)
    }
}

impl std::ops::Sub for Complex {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self::new(self.re - o.re, self.im - o.im)
    }
}

impl std::ops::Mul for Complex {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        Self::new(
            self.re * o.re - self.im * o.im,
            self.re * o.im + self.im * o.re,
        )
    }
}

impl std::ops::Div for Complex {
    type Output = Self;
    #[allow(clippy::suspicious_arithmetic_impl)]
    fn div(self, o: Self) -> Self {
        self * o.recip()
    }
}

/// The relaxation mechanisms every node of a model shares: their frequencies and what their
/// weights are for a given 1/Q.
#[derive(Clone, Debug, PartialEq)]
pub struct Mechanisms {
    /// The relaxation frequencies ω_l, in rad/s, rising.
    omega: Vec<f64>,
    /// Each weight's polynomial in s = 1/Q: Y_l = p[0] s + p[1] s² + p[2] s³.
    weights: Vec<[f64; TERMS]>,
    /// The band Q is fitted over, in Hz.
    band: [f64; 2],
    /// The frequency a model's speeds are given at, in Hz.
    reference: f64,
}

/// A node's medium as the scheme takes it: the speeds of a wave of infinite frequency, which
/// give the unrelaxed moduli, and the losses 1/Q of the bulk and shear moduli.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Unrelaxed {
    pub vp: f64,
    pub vs: f64,
    /// 1/Q of the bulk modulus.
    pub bulk: f64,
    /// 1/Q of the shear modulus.
    pub shear: f64,
}

/// How the medium the scheme steps ([`Unrelaxed`]) follows the model's speeds at a node whose
/// quality factors are held: what a gradient with Q known takes back to the model
/// ([`Mechanisms::sensitivity`]). Moduli are over density, so the derivatives are with
/// respect to vp² and vs², in that order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sensitivity {
    /// Of the unrelaxed bulk modulus over density.
    pub bulk: [f64; 2],
    /// Of the unrelaxed shear modulus over density with respect to vs²: its stiffening.
    pub shear: f64,
    /// Of 1/Q of the bulk modulus, which depends on both speeds unless P and S waves lose
    /// alike.
    pub bulk_loss: [f64; 2],
}

/// How the medium the scheme steps ([`Unrelaxed`]) follows a node's own 1/Qp and 1/Qs, its
/// speeds held: what a gradient for the quality factors takes back to the model
/// ([`Mechanisms::loss_sensitivity`]). Moduli are over density, and the derivatives are with
/// respect to 1/Qp and 1/Qs, in that order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LossSensitivity {
    /// Of the unrelaxed bulk modulus over density: a medium that loses more is stiffer at
    /// infinite frequency for the same speeds at the reference frequency.
    pub bulk: [f64; 2],
    /// Of the unrelaxed shear modulus over density with respect to 1/Qs.
    pub shear: f64,
    /// Of 1/Q of the bulk modulus, which takes P waves' loss less their shear part's.
    pub bulk_loss: [f64; 2],
}

/// How [`Sensitivity`] itself changes with the model's speeds: the second derivatives of the
/// unrelaxed bulk modulus over density and of the bulk modulus's 1/Q with respect to vp² and
/// vs² (each [vp² vp², vp² vs², vs² vs²]), which a Hessian's product with Q known needs
/// ([`Mechanisms::curvature`]). The shear modulus's stiffening is constant.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curvature {
    pub bulk: [f64; 3],
    pub bulk_loss: [f64; 3],
}

/// How [`Sensitivity`] and [`LossSensitivity`] change with a node's own 1/Qp and 1/Qs: the
/// second derivatives a Hessian's product needs where the quality factors are among the
/// unknowns ([`Mechanisms::loss_curvature`]), beside [`Curvature`]'s. Moduli are over
/// density, the speeds enter squared, and the 1/Q are in the order 1/Qp, 1/Qs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LossCurvature {
    /// Of the unrelaxed bulk modulus over density, once by a speed squared (vp², then vs²)
    /// and once by a 1/Q.
    pub bulk_mixed: [[f64; 2]; 2],
    /// Of the same by the two 1/Q: [1/Qp 1/Qp, 1/Qp 1/Qs, 1/Qs 1/Qs].
    pub bulk: [f64; 3],
    /// Of 1/Q of the bulk modulus, once by a speed squared and once by a 1/Q. It is linear
    /// in the two 1/Q, so it has no second derivative in them alone.
    pub bulk_loss_mixed: [[f64; 2]; 2],
    /// The shear modulus's stiffening's first and second derivatives in 1/Qs: the unrelaxed
    /// shear modulus over density is vs² times the stiffening. Zero in a fluid.
    pub stiffer: [f64; 2],
}

/// The coefficients of a step: ψ_l ← b_l ψ_l + a_l(s) d and R(d) = (1 + k(s)) d + Σ_l ψ_l,
/// where a node whose modulus has 1/Q = s takes a_l(s) = a[l][0] s + a[l][1] s² + a[l][2] s³
/// and k(s) likewise.
#[derive(Clone, Debug, PartialEq)]
pub struct Stepping {
    pub b: Vec<f32>,
    pub a: Vec<[f32; TERMS]>,
    pub k: [f32; TERMS],
}

/// `count` frequencies evenly spaced in their logarithm from `band[0]` to `band[1]`, ends
/// included, in rad/s; one alone at the band's geometric centre.
fn spread(count: usize, band: [f64; 2]) -> Vec<f64> {
    let (lo, hi) = (maths::ln(band[0]), maths::ln(band[1]));
    (0..count)
        .map(|i| {
            let t = if count == 1 {
                0.5
            } else {
                i as f64 / (count - 1) as f64
            };
            2.0 * PI * maths::exp(lo + t * (hi - lo))
        })
        .collect()
}

/// The least-squares solution of `rows` x = `rhs`, by Householder reflections: sums,
/// products, quotients and square roots only, so the same bits on every machine.
fn least_squares(mut rows: Vec<Vec<f64>>, mut rhs: Vec<f64>) -> Result<Vec<f64>> {
    let (m, n) = (rows.len(), rows[0].len());
    ensure!(m >= n, "a fit with fewer equations than unknowns");
    for k in 0..n {
        let norm = rows[k..].iter().map(|r| r[k] * r[k]).sum::<f64>().sqrt();
        ensure!(norm > 0.0, "a fit whose unknowns aren't independent");
        let alpha = if rows[k][k] > 0.0 { -norm } else { norm };
        let mut v: Vec<f64> = rows[k..].iter().map(|r| r[k]).collect();
        v[0] -= alpha;
        let vv: f64 = v.iter().map(|x| x * x).sum();
        for j in k..=n {
            let column = |r: &mut Vec<f64>, b: &mut f64, f: &mut dyn FnMut(&mut f64)| {
                if j < n { f(&mut r[j]) } else { f(b) }
            };
            let mut dot = 0.0;
            for (i, (r, b)) in rows[k..].iter_mut().zip(&mut rhs[k..]).enumerate() {
                column(r, b, &mut |x| dot += v[i] * *x);
            }
            let f = 2.0 * dot / vv;
            for (i, (r, b)) in rows[k..].iter_mut().zip(&mut rhs[k..]).enumerate() {
                column(r, b, &mut |x| *x -= f * v[i]);
            }
        }
    }
    let mut x = vec![0.0; n];
    for k in (0..n).rev() {
        let tail: f64 = (k + 1..n).map(|j| rows[k][j] * x[j]).sum();
        x[k] = (rhs[k] - tail) / rows[k][k];
    }
    Ok(x)
}

/// What mechanism `l`'s weight contributes to 1/Q at `w`, per unit weight, when 1/Q should
/// be `s` there: Emmerich & Korn's (1987) linear equation for the weights, Σ_l Y_l (ω_l w +
/// ω_l² s) / (ω_l² + w²) = s, which is Im M = s Re M.
fn share(omega: f64, w: f64, s: f64) -> f64 {
    (omega * w + omega * omega * s) / (omega * omega + w * w)
}

impl Mechanisms {
    /// `count` mechanisms that keep Q constant over `band` (Hz), for a model whose speeds are
    /// those of waves at `reference` (Hz).
    ///
    /// The relaxation frequencies are spread over the band, its ends included, and the weights
    /// are least squares over 2 `count` − 1 frequencies spread likewise (Emmerich & Korn 1987,
    /// as Petersson & Sjögreen 2012 take them), for every 1/Q up to 1/`MIN_Q` at once: the
    /// unknowns are the cubics' coefficients, and each equation is divided by its 1/Q so that
    /// every Q counts alike.
    pub fn new(count: usize, band: [f64; 2], reference: f64) -> Result<Self> {
        ensure!(
            (1..=MAX_MECHANISMS).contains(&count),
            "attenuation takes 1 to {MAX_MECHANISMS} mechanisms, not {count}"
        );
        ensure!(
            band[0].is_finite() && band[1].is_finite() && band[0] > 0.0 && band[1] > band[0],
            "attenuation's band must run from a positive frequency to a higher one, not from \
             {} to {} Hz",
            band[0],
            band[1]
        );
        ensure!(
            reference.is_finite() && reference > 0.0,
            "attenuation's reference frequency must be positive, not {reference} Hz"
        );
        let omega = spread(count, band);
        let fitted = spread(2 * count - 1, band);
        let largest = 1.0 / MIN_Q;
        // 1/Q as a fraction of the largest, so the cubic's columns are all of order one.
        let fractions: Vec<f64> = (0..LOSSES)
            .map(|i| maths::exp(-maths::ln(1e3) * i as f64 / (LOSSES - 1) as f64))
            .collect();
        let mut rows = Vec::with_capacity(LOSSES * fitted.len());
        for &t in &fractions {
            let s = t * largest;
            for &w in &fitted {
                let mut row = Vec::with_capacity(TERMS * count);
                for &o in &omega {
                    let share = share(o, w, s) / s;
                    row.extend([share * t, share * t * t, share * t * t * t]);
                }
                rows.push(row);
            }
        }
        let rhs = vec![1.0; rows.len()];
        let x = least_squares(rows, rhs)?;
        let weights: Vec<[f64; TERMS]> = x
            .as_chunks::<TERMS>()
            .0
            .iter()
            .map(|c| {
                [
                    c[0] / largest,
                    c[1] / (largest * largest),
                    c[2] / (largest * largest * largest),
                ]
            })
            .collect();
        let mechanisms = Self {
            omega,
            weights,
            band,
            reference,
        };
        // Mechanisms closer than about a factor of three fit Q better with weights of both
        // signs, and a mechanism with a negative weight feeds the wave instead of damping it.
        for &t in &fractions {
            let y = mechanisms.weights(t * largest);
            ensure!(
                y[..count].iter().all(|&y| y > 0.0) && y[..count].iter().sum::<f64>() < 1.0,
                "{count} mechanisms are too many for attenuation over {} to {} Hz: the fit \
                 gives one a negative weight, which would amplify. Take fewer, or a band \
                 whose ends are at least {:.0} times apart",
                band[0],
                band[1],
                maths::powf(3.2, (count - 1) as f64)
            );
        }
        Ok(mechanisms)
    }

    /// How many mechanisms there are.
    pub fn count(&self) -> usize {
        self.omega.len()
    }

    /// The band Q is fitted over, in Hz.
    pub fn band(&self) -> [f64; 2] {
        self.band
    }

    /// The frequency a model's speeds are given at, in Hz.
    pub fn reference(&self) -> f64 {
        self.reference
    }

    /// What a run says of them.
    pub fn summary(&self) -> Summary {
        Summary {
            mechanisms: self.count(),
            band: self.band,
            reference_frequency: self.reference,
            relaxation_frequencies: self.frequencies(),
            q_error: self.misfit(1e-3),
            q_error_at_least: self.misfit(1.0 / MIN_Q),
        }
    }

    /// The relaxation frequencies, in Hz.
    pub fn frequencies(&self) -> Vec<f64> {
        self.omega.iter().map(|w| w / (2.0 * PI)).collect()
    }

    /// The weights Y_l of a modulus whose 1/Q is `loss`; those past the count are zero.
    pub fn weights(&self, loss: f64) -> [f64; MAX_MECHANISMS] {
        let mut y = [0.0; MAX_MECHANISMS];
        for (y, p) in y.iter_mut().zip(&self.weights) {
            *y = ((p[2] * loss + p[1]) * loss + p[0]) * loss;
        }
        y
    }

    /// A modulus whose 1/Q is `loss`, over its unrelaxed value, at `frequency` (Hz).
    pub fn modulus(&self, loss: f64, frequency: f64) -> Complex {
        let w = 2.0 * PI * frequency;
        let y = self.weights(loss);
        let (mut re, mut im) = (1.0, 0.0);
        for (&o, y) in self.omega.iter().zip(y) {
            let d = o * o + w * w;
            re -= y * o * o / d;
            im += y * o * w / d;
        }
        Complex::new(re, im)
    }

    /// [`Self::modulus`]'s derivative with respect to `loss`.
    pub fn modulus_slope(&self, loss: f64, frequency: f64) -> Complex {
        let w = 2.0 * PI * frequency;
        let (mut re, mut im) = (0.0, 0.0);
        for (&o, p) in self.omega.iter().zip(&self.weights) {
            let y = (3.0 * p[2] * loss + 2.0 * p[1]) * loss + p[0];
            let d = o * o + w * w;
            re -= y * o * o / d;
            im += y * o * w / d;
        }
        Complex::new(re, im)
    }

    /// [`Self::modulus`]'s second derivative with respect to `loss`.
    pub fn modulus_curve(&self, loss: f64, frequency: f64) -> Complex {
        let w = 2.0 * PI * frequency;
        let (mut re, mut im) = (0.0, 0.0);
        for (&o, p) in self.omega.iter().zip(&self.weights) {
            let y = 6.0 * p[2] * loss + 2.0 * p[1];
            let d = o * o + w * w;
            re -= y * o * o / d;
            im += y * o * w / d;
        }
        Complex::new(re, im)
    }

    /// The Q a modulus whose 1/Q should be `loss` has at `frequency` (Hz).
    pub fn quality(&self, loss: f64, frequency: f64) -> f64 {
        let m = self.modulus(loss, frequency);
        m.re / m.im
    }

    /// The largest relative error of Q over the band, for a modulus whose 1/Q should be
    /// `loss`.
    pub fn misfit(&self, loss: f64) -> f64 {
        spread(SAMPLES, self.band)
            .into_iter()
            .map(|w| (self.quality(loss, w / (2.0 * PI)) * loss - 1.0).abs())
            .fold(0.0, f64::max)
    }

    /// An unrelaxed modulus over ρc², for a wave whose phase speed at the reference frequency
    /// is c and whose modulus has 1/Q = `loss`: the phase speed is 1 / Re(1/√(M/ρ)).
    pub fn stiffening(&self, loss: f64) -> f64 {
        if loss == 0.0 {
            return 1.0;
        }
        let slowness = self.modulus(loss, self.reference).sqrt().recip().re;
        slowness * slowness
    }

    /// 1/Q of the bulk modulus, for P and S waves of speeds `vp` and `vs` with 1/Q of
    /// `loss_p` and `loss_s`: (vp²/Qp − 4/3 vs²/Qs) / (vp² − 4/3 vs²). Negative when P waves
    /// are to lose less than their shear part alone takes, which no passive medium does.
    pub fn bulk_loss(vp: f64, vs: f64, loss_p: f64, loss_s: f64) -> f64 {
        let (p, s) = (vp * vp, 4.0 / 3.0 * vs * vs);
        (p * loss_p - s * loss_s) / (p - s)
    }

    /// The medium the scheme steps for a node whose P and S waves run at `vp` and `vs` at the
    /// reference frequency with 1/Q of `loss_p` and `loss_s` there. A bulk modulus that would
    /// amplify is taken as lossless ([`Self::bulk_loss`]: check it first where it matters).
    ///
    /// The shear modulus is stiffened by [`Self::stiffening`]; the bulk modulus is then the
    /// one that gives P waves their speed at the reference frequency, found by Newton's
    /// method, since the P modulus relaxes as the sum of two.
    pub fn unrelaxed(&self, vp: f64, vs: f64, loss_p: f64, loss_s: f64) -> Unrelaxed {
        let shear = if vs > 0.0 { loss_s } else { 0.0 };
        let bulk = Self::bulk_loss(vp, vs, loss_p, shear).max(0.0);
        if bulk == 0.0 && shear == 0.0 {
            return Unrelaxed {
                vp,
                vs,
                bulk,
                shear,
            };
        }
        // Moduli over density.
        let mu = vs * vs * self.stiffening(shear);
        let from_shear = self.modulus(shear, self.reference).scale(4.0 / 3.0 * mu);
        let relaxing = self.modulus(bulk, self.reference);
        let mut kappa = (vp * vp - 4.0 / 3.0 * vs * vs) * self.stiffening(bulk);
        for _ in 0..50 {
            // Re(z^(-1/2)) = 1/vp for z = κ m_κ + 4/3 μ m_μ; its derivative is Re(−z^(-3/2) m_κ / 2).
            let root = (relaxing.scale(kappa) + from_shear).sqrt().recip();
            let slope = (root * root * root * relaxing).scale(-0.5).re;
            let step = (root.re - 1.0 / vp) / slope;
            kappa -= step;
            if step.abs() <= 1e-15 * kappa {
                break;
            }
        }
        Unrelaxed {
            vp: (kappa + 4.0 / 3.0 * mu).sqrt(),
            vs: mu.sqrt(),
            bulk,
            shear,
        }
    }

    /// How [`Self::unrelaxed`]'s medium changes with vp² and vs², the node's 1/Q held.
    ///
    /// The shear modulus is the model's times its stiffening. The bulk modulus κ solves
    /// Re z^(-1/2) = 1/vp for z = κ m_κ + 4/3 μ m_μ, m the relaxing moduli at the reference
    /// frequency, and m_κ moves with the bulk modulus's 1/Q, which follows both speeds
    /// ([`Self::bulk_loss`]): differentiating the condition gives dκ from d(vp²), d(vs²)
    /// and that 1/Q's change. Where the bulk modulus is held lossless, its 1/Q stays zero.
    pub fn sensitivity(&self, vp: f64, vs: f64, loss_p: f64, loss_s: f64) -> Sensitivity {
        let u = self.unrelaxed(vp, vs, loss_p, loss_s);
        if u.bulk == 0.0 && u.shear == 0.0 {
            return Sensitivity {
                bulk: [1.0, -4.0 / 3.0],
                shear: 1.0,
                bulk_loss: [0.0; 2],
            };
        }
        let (p, s) = (vp * vp, 4.0 / 3.0 * vs * vs);
        let bulk_loss = if u.bulk > 0.0 {
            let d = (p - s) * (p - s);
            [
                s * (u.shear - loss_p) / d,
                4.0 / 3.0 * p * (loss_p - u.shear) / d,
            ]
        } else {
            [0.0; 2]
        };
        let stiffening = self.stiffening(u.shear);
        let kappa = u.vp * u.vp - 4.0 / 3.0 * u.vs * u.vs;
        let (of_bulk, of_shear) = (
            self.modulus(u.bulk, self.reference),
            self.modulus(u.shear, self.reference),
        );
        let z = of_bulk.scale(kappa) + of_shear.scale(4.0 / 3.0 * u.vs * u.vs);
        // z^(-3/2): d Re z^(-1/2) = Re(-z^(-3/2) dz / 2), and d(1/vp) = -d(vp²) / (2 vp³).
        let root = z.sqrt().recip();
        let cube = root * root * root;
        let a = (cube * of_bulk).re;
        let b = (cube * self.modulus_slope(u.bulk, self.reference)).re * kappa;
        let c = (cube * of_shear).re * 4.0 / 3.0 * stiffening;
        let slow = 1.0 / (vp * vp * vp);
        Sensitivity {
            bulk: [(slow - b * bulk_loss[0]) / a, (-b * bulk_loss[1] - c) / a],
            shear: stiffening,
            bulk_loss,
        }
    }

    /// [`Self::stiffening`]'s derivative with respect to `loss`: with m the relaxing modulus
    /// at the reference frequency, the stiffening is (Re m^(-1/2))², so its slope is
    /// −Re m^(-1/2) Re(m^(-3/2) m′).
    pub fn stiffening_slope(&self, loss: f64) -> f64 {
        let root = self.modulus(loss, self.reference).sqrt().recip();
        let slope = self.modulus_slope(loss, self.reference);
        -root.re * (root * root * root * slope).re
    }

    /// [`Self::stiffening_slope`]'s own derivative with respect to `loss`: with r = m^(-1/2),
    /// the stiffening is (Re r)², so its second derivative is 2 (Re r′)² + 2 Re r Re r″,
    /// where r′ = −m^(-3/2) m′ / 2 and r″ = 3/4 m^(-5/2) m′² − m^(-3/2) m″ / 2.
    pub fn stiffening_curve(&self, loss: f64) -> f64 {
        let root = self.modulus(loss, self.reference).sqrt().recip();
        let slope = self.modulus_slope(loss, self.reference);
        let curve = self.modulus_curve(loss, self.reference);
        let cube = root * root * root;
        let first = (cube * slope).scale(-0.5);
        let second = (cube * root * root * slope * slope).scale(0.75) - (cube * curve).scale(0.5);
        2.0 * first.re * first.re + 2.0 * root.re * second.re
    }

    /// How [`Self::unrelaxed`]'s medium changes with the node's 1/Qp and 1/Qs, `loss_p` and
    /// `loss_s`, its speeds at the reference frequency held.
    ///
    /// The shear modulus is the model's times its stiffening, which grows with 1/Qs. The bulk
    /// modulus's 1/Q is (vp²/Qp − 4/3 vs²/Qs) / (vp² − 4/3 vs²), linear in both. The bulk
    /// modulus κ solves Re z^(-1/2) = 1/vp for z = κ m_κ + 4/3 μ m_μ, and with the speeds
    /// held Re(z^(-3/2) dz) = 0, where dz has κ's change, m_κ's through the bulk modulus's
    /// 1/Q, and the shear modulus's and m_μ's through 1/Qs. Where the bulk modulus is held
    /// lossless (P waves asked to lose less than their shear part does), it doesn't feel
    /// 1/Qp at all and its 1/Q stays zero; in a fluid nothing follows 1/Qs.
    ///
    /// Just where its 1/Q reaches zero the bulk modulus still follows both, as it does for
    /// every change that keeps its 1/Q at zero or above: the derivative on the side an
    /// inversion's bounds keep a model on ([`BULK_LOSS_SLACK`] allows a model stored in
    /// single precision its rounding).
    pub fn loss_sensitivity(&self, vp: f64, vs: f64, loss_p: f64, loss_s: f64) -> LossSensitivity {
        let u = self.unrelaxed(vp, vs, loss_p, loss_s);
        let (p, s) = (vp * vp, 4.0 / 3.0 * vs * vs);
        let solid = vs > 0.0;
        let held = p * loss_p - s * loss_s < -BULK_LOSS_SLACK * p * loss_p;
        let bulk_loss = if held {
            [0.0; 2]
        } else {
            [p / (p - s), -s / (p - s)]
        };
        let stiffening = self.stiffening(u.shear);
        let stiffer = if solid {
            self.stiffening_slope(u.shear)
        } else {
            0.0
        };
        let kappa = u.vp * u.vp - 4.0 / 3.0 * u.vs * u.vs;
        let (of_bulk, of_shear) = (
            self.modulus(u.bulk, self.reference),
            self.modulus(u.shear, self.reference),
        );
        let z = of_bulk.scale(kappa) + of_shear.scale(4.0 / 3.0 * u.vs * u.vs);
        let root = z.sqrt().recip();
        let cube = root * root * root;
        // Re(cube dz) = 0 with dz = m_κ dκ + κ m_κ′ ds_κ + 4/3 vs² (σ′ m_μ + σ m_μ′) ds_s.
        let held = (cube * of_bulk).re;
        let by_its_loss = -(cube * self.modulus_slope(u.bulk, self.reference)).re * kappa / held;
        let by_shear = if solid {
            let relaxing = of_shear.scale(stiffer)
                + self
                    .modulus_slope(u.shear, self.reference)
                    .scale(stiffening);
            -(cube * relaxing).re * s / held
        } else {
            0.0
        };
        LossSensitivity {
            bulk: [
                by_its_loss * bulk_loss[0],
                by_its_loss * bulk_loss[1] + by_shear,
            ],
            shear: vs * vs * stiffer,
            bulk_loss,
        }
    }

    /// How [`Self::sensitivity`] changes with vp² and vs², the node's 1/Q held: the second
    /// derivatives of the unrelaxed bulk modulus κ and of its 1/Q, s.
    ///
    /// With a = vp², b = vs² and z = κ m_κ(s) + 4/3 b σ m_μ (σ the shear modulus's
    /// stiffening), κ solves Re z^(-1/2) = a^(-1/2), so Re(z^(-3/2) z_a) = a^(-3/2) and
    /// Re(z^(-3/2) z_b) = 0 for the total derivatives z_a = m_κ κ_a + κ m_κ′ s_a and z_b =
    /// m_κ κ_b + κ m_κ′ s_b + 4/3 σ m_μ. Differentiating those once more gives κ's second
    /// derivatives from the first: Re(z^(-3/2) z_xy) = 3/2 Re(z^(-5/2) z_x z_y), less
    /// 3/2 a^(-5/2) for x = y = a, with z_xy = m_κ κ_xy + m_κ′ (s_x κ_y + s_y κ_x) +
    /// κ (m_κ″ s_x s_y + m_κ′ s_xy).
    pub fn curvature(&self, vp: f64, vs: f64, loss_p: f64, loss_s: f64) -> Curvature {
        let u = self.unrelaxed(vp, vs, loss_p, loss_s);
        if u.bulk == 0.0 && u.shear == 0.0 {
            return Curvature {
                bulk: [0.0; 3],
                bulk_loss: [0.0; 3],
            };
        }
        let first = self.sensitivity(vp, vs, loss_p, loss_s);
        let (a, third) = (vp * vp, 4.0 / 3.0);
        let s = third * vs * vs;
        // s = (a lp − 4/3 b ls) / (a − 4/3 b), where it is not held at zero.
        let bulk_loss = if u.bulk > 0.0 {
            let d = (a - s) * (a - s) * (a - s);
            let apart = u.shear - loss_p;
            [
                -2.0 * s * apart / d,
                third * apart * (a + s) / d,
                -2.0 * third * third * a * apart / d,
            ]
        } else {
            [0.0; 3]
        };
        let stiffening = self.stiffening(u.shear);
        let kappa = u.vp * u.vp - third * u.vs * u.vs;
        let of_shear = self.modulus(u.shear, self.reference);
        let (m, slope, curve) = (
            self.modulus(u.bulk, self.reference),
            self.modulus_slope(u.bulk, self.reference),
            self.modulus_curve(u.bulk, self.reference),
        );
        let z = m.scale(kappa) + of_shear.scale(third * u.vs * u.vs);
        let root = z.sqrt().recip();
        let cube = root * root * root;
        let fifth = cube * root * root;
        // κ's and s's first derivatives by a and b, and z's total ones.
        let (k, l) = (first.bulk, first.bulk_loss);
        let z_by = [
            m.scale(k[0]) + slope.scale(kappa * l[0]),
            m.scale(k[1]) + slope.scale(kappa * l[1]) + of_shear.scale(third * stiffening),
        ];
        let held = (cube * m).re;
        let second = |x: usize, y: usize, ls: f64, flat: f64| {
            let rest = slope.scale(l[x] * k[y] + l[y] * k[x])
                + (curve.scale(l[x] * l[y]) + slope.scale(ls)).scale(kappa);
            (1.5 * (fifth * z_by[x] * z_by[y]).re - flat - (cube * rest).re) / held
        };
        Curvature {
            bulk: [
                second(0, 0, bulk_loss[0], 1.5 / (a * a * vp)),
                second(0, 1, bulk_loss[1], 0.0),
                second(1, 1, bulk_loss[2], 0.0),
            ],
            bulk_loss,
        }
    }

    /// How [`Self::sensitivity`] and [`Self::loss_sensitivity`] change with the node's 1/Qp
    /// and 1/Qs: the second derivatives of the unrelaxed bulk modulus κ and of its 1/Q, s,
    /// that [`Self::curvature`] leaves out, and the stiffening's.
    ///
    /// As there, κ solves Re z^(-1/2) = a^(-1/2) for z = κ m_κ(s) + 4/3 b N(1/Qs), with a =
    /// vp², b = vs² and N = σ m_μ the shear modulus's stiffening times its relaxing modulus.
    /// Every first derivative has Re(z^(-3/2) z_x) = a^(-3/2) or 0, so for any two of the
    /// four variables but a with itself, Re(z^(-3/2) z_xy) = 3/2 Re(z^(-5/2) z_x z_y), where
    /// z_xy = m_κ κ_xy + m_κ′ (s_x κ_y + s_y κ_x) + κ (m_κ″ s_x s_y + m_κ′ s_xy) and, for the
    /// shear part, 4/3 N′ once by b and once by 1/Qs, and 4/3 b N″ twice by 1/Qs. The first
    /// derivatives are the two functions' own, so on the edge where the bulk modulus stops
    /// losing each keeps its side. Where it is held lossless its 1/Q follows nothing.
    pub fn loss_curvature(&self, vp: f64, vs: f64, loss_p: f64, loss_s: f64) -> LossCurvature {
        let u = self.unrelaxed(vp, vs, loss_p, loss_s);
        let first = self.sensitivity(vp, vs, loss_p, loss_s);
        let losing = self.loss_sensitivity(vp, vs, loss_p, loss_s);
        let (a, third) = (vp * vp, 4.0 / 3.0);
        let t = third * vs * vs;
        let solid = vs > 0.0;
        let held = a * loss_p - t * loss_s < -BULK_LOSS_SLACK * a * loss_p;
        // s = (a lp − 4/3 b ls) / (a − 4/3 b): by a or b, then by lp or ls.
        let bulk_loss_mixed = if held {
            [[0.0; 2]; 2]
        } else {
            let d = (a - t) * (a - t);
            let by_shear = |x: f64| if solid { x } else { 0.0 };
            [
                [-t / d, by_shear(t / d)],
                [third * a / d, by_shear(-third * a / d)],
            ]
        };
        let stiffening = self.stiffening(u.shear);
        let stiffer = if solid {
            [
                self.stiffening_slope(u.shear),
                self.stiffening_curve(u.shear),
            ]
        } else {
            [0.0; 2]
        };
        let kappa = u.vp * u.vp - third * u.vs * u.vs;
        let (m, slope, curve) = (
            self.modulus(u.bulk, self.reference),
            self.modulus_slope(u.bulk, self.reference),
            self.modulus_curve(u.bulk, self.reference),
        );
        let (of_shear, shear_slope, shear_curve) = (
            self.modulus(u.shear, self.reference),
            self.modulus_slope(u.shear, self.reference),
            self.modulus_curve(u.shear, self.reference),
        );
        // N′ and N″ for N = σ m_μ.
        let relaxing = [
            of_shear.scale(stiffer[0]) + shear_slope.scale(stiffening),
            of_shear.scale(stiffer[1])
                + shear_slope.scale(2.0 * stiffer[0])
                + shear_curve.scale(stiffening),
        ];
        let z = m.scale(kappa) + of_shear.scale(third * u.vs * u.vs);
        let root = z.sqrt().recip();
        let cube = root * root * root;
        let fifth = cube * root * root;
        // κ's and s's first derivatives by a, b, 1/Qp and 1/Qs, and z's total ones.
        let k = [first.bulk[0], first.bulk[1], losing.bulk[0], losing.bulk[1]];
        let l = [
            first.bulk_loss[0],
            first.bulk_loss[1],
            losing.bulk_loss[0],
            losing.bulk_loss[1],
        ];
        let nothing = Complex::new(0.0, 0.0);
        let own = [
            nothing,
            of_shear.scale(third * stiffening),
            nothing,
            if solid { relaxing[0].scale(t) } else { nothing },
        ];
        let z_by: [Complex; 4] =
            std::array::from_fn(|x| m.scale(k[x]) + slope.scale(kappa * l[x]) + own[x]);
        let held = (cube * m).re;
        let second = |x: usize, y: usize, ls: f64, shear: Complex| {
            let rest = slope.scale(l[x] * k[y] + l[y] * k[x])
                + (curve.scale(l[x] * l[y]) + slope.scale(ls)).scale(kappa)
                + shear;
            (1.5 * (fifth * z_by[x] * z_by[y]).re - (cube * rest).re) / held
        };
        let by_shear = |c: Complex| if solid { c } else { nothing };
        LossCurvature {
            bulk_mixed: [
                [
                    second(0, 2, bulk_loss_mixed[0][0], nothing),
                    second(0, 3, bulk_loss_mixed[0][1], nothing),
                ],
                [
                    second(1, 2, bulk_loss_mixed[1][0], nothing),
                    second(
                        1,
                        3,
                        bulk_loss_mixed[1][1],
                        by_shear(relaxing[0].scale(third)),
                    ),
                ],
            ],
            bulk: [
                second(2, 2, 0.0, nothing),
                second(2, 3, 0.0, nothing),
                second(3, 3, 0.0, by_shear(relaxing[1].scale(t))),
            ],
            bulk_loss_mixed,
            stiffer,
        }
    }

    /// The complex speeds of P and S waves at `frequency` (Hz) in the medium `m`; a wave
    /// e^{iω(t − x/c)} with Im c > 0 decays as it runs.
    pub fn speeds(&self, m: &Unrelaxed, frequency: f64) -> [Complex; 2] {
        let mu = self.modulus(m.shear, frequency).scale(m.vs * m.vs);
        let kappa = self
            .modulus(m.bulk, frequency)
            .scale(m.vp * m.vp - 4.0 / 3.0 * m.vs * m.vs);
        [(kappa + mu.scale(4.0 / 3.0)).sqrt(), mu.sqrt()]
    }

    /// The step's coefficients for a time step `dt`.
    pub fn stepping(&self, dt: f64) -> Result<Stepping> {
        let mut stepping = Stepping {
            b: Vec::with_capacity(self.count()),
            a: Vec::with_capacity(self.count()),
            k: [0.0; TERMS],
        };
        let mut k = [0.0; TERMS];
        for (&o, p) in self.omega.iter().zip(&self.weights) {
            let y = o * dt;
            ensure!(
                y < 1.0,
                "attenuation's highest relaxation frequency, {:.3} Hz, is too high for a \
                 time step of {dt} s",
                o / (2.0 * PI)
            );
            let b = (2.0 - y) / (2.0 + y);
            let (alpha, beta) = ((1.0 - b) * (1.0 + b) / (2.0 * b), (1.0 - b) / (2.0 * b));
            stepping.b.push(b as f32);
            stepping.a.push(p.map(|p| (-alpha * p) as f32));
            for (k, p) in k.iter_mut().zip(p) {
                *k += beta * p;
            }
        }
        stepping.k = k.map(|k| k as f32);
        Ok(stepping)
    }
}

/// What a run says of its attenuation (`run.json`, `plan --json`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    /// Relaxation mechanisms of each modulus.
    pub mechanisms: usize,
    /// The band Q is fitted over, Hz.
    pub band: [f64; 2],
    /// The frequency the model's velocities are those of, Hz.
    pub reference_frequency: f64,
    /// The mechanisms' relaxation frequencies, Hz.
    pub relaxation_frequencies: Vec<f64>,
    /// The largest relative error of Q over the band where Q is large (1000), and at the
    /// smallest Q a node may have ([`MIN_Q`]).
    pub q_error: f64,
    pub q_error_at_least: f64,
}

impl Summary {
    /// A line for people.
    pub fn line(&self) -> String {
        let hz = |f: f64| {
            let digits = match f {
                f if f >= 100.0 => 0,
                f if f >= 10.0 => 1,
                f if f >= 1.0 => 2,
                _ => 3,
            };
            let s = format!("{f:.digits$}");
            match s.contains('.') {
                true => s.trim_end_matches('0').trim_end_matches('.').to_string(),
                false => s,
            }
        };
        let at: Vec<String> = self.relaxation_frequencies.iter().map(|&f| hz(f)).collect();
        format!(
            "Q within {:.1}% of the model's over {}–{} Hz ({:.1}% at Q = {MIN_Q}), from {} \
             mechanism(s) at {} Hz; the velocities are those at {} Hz",
            100.0 * self.q_error,
            hz(self.band[0]),
            hz(self.band[1]),
            100.0 * self.q_error_at_least,
            self.mechanisms,
            at.join(", "),
            hz(self.reference_frequency)
        )
    }
}

/// The error of a gradient asked to rebuild the forward wavefield backwards in a model that
/// attenuates: what a mechanism forgot in a step can't be had back.
pub fn not_rebuilt() -> anyhow::Error {
    anyhow!(
        "the model attenuates (qp, qs), and a step in such a medium can't be taken back: its \
         gradients replay checkpoints (leave out --reconstruct, --surface and reconstruct = \
         true)"
    )
}

impl Stepping {
    /// A cubic without a constant, as the update loops evaluate it.
    #[inline(always)]
    pub fn cubic(c: &[f32; TERMS], s: f32) -> f32 {
        ((c[2] * s + c[1]) * s + c[0]) * s
    }
}

/// The frequency (Hz) at which a run stepped at `dt` meets its moduli, for a frequency of its
/// traces: the memory's trapezoid rule sees (2/Δt) tan(ωΔt/2) where the solver's clock shows
/// ω. With the time error removed from the traces (`transformed`), a trace's frequency ω̃ is
/// (2/Δt) sin(ωΔt/2) of the solver's, so the moduli are met at ω̃ / √(1 − (ω̃Δt/2)²): 0.3%
/// higher at a tenth of the Nyquist frequency, where Q is flat and the speed moves by
/// ln(1.003) / (πQ).
pub fn stepped_frequency(frequency: f64, dt: f64, transformed: bool) -> f64 {
    let half = PI * frequency * dt;
    if transformed {
        frequency / (1.0 - half * half).sqrt()
    } else {
        maths::tan(half) / (PI * dt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Weights fitted for one Q alone, as Emmerich & Korn's.
    fn fitted_alone(m: &Mechanisms, loss: f64) -> Vec<f64> {
        let rows: Vec<Vec<f64>> = spread(2 * m.count() - 1, m.band)
            .iter()
            .map(|&w| m.omega.iter().map(|&o| share(o, w, loss)).collect())
            .collect();
        let rhs = vec![loss; rows.len()];
        least_squares(rows, rhs).unwrap()
    }

    /// The largest relative error of Q over the band with the weights `y`.
    fn misfit_with(m: &Mechanisms, y: &[f64], loss: f64) -> f64 {
        spread(SAMPLES, m.band)
            .into_iter()
            .map(|w| {
                let (mut re, mut im) = (1.0, 0.0);
                for (&o, y) in m.omega.iter().zip(y) {
                    re -= y * o * o / (o * o + w * w);
                    im += y * o * w / (o * o + w * w);
                }
                (re / im * loss - 1.0).abs()
            })
            .fold(0.0, f64::max)
    }

    #[test]
    fn least_squares_solves_a_small_system() {
        // Three points on a line and one off it: the fit is the textbook's.
        let rows = vec![
            vec![1.0, 0.0],
            vec![1.0, 1.0],
            vec![1.0, 2.0],
            vec![1.0, 3.0],
        ];
        let x = least_squares(rows, vec![1.0, 3.0, 5.0, 8.0]).unwrap();
        assert!(
            (x[0] - 0.8).abs() < 1e-14 && (x[1] - 2.3).abs() < 1e-14,
            "{x:?}"
        );
        assert!(least_squares(vec![vec![1.0, 1.0], vec![2.0, 2.0]], vec![1.0, 2.0]).is_err());
    }

    #[test]
    fn complex_roots_square_back() {
        for z in [
            Complex::new(3.0, 4.0),
            Complex::new(-3.0, 4.0),
            Complex::new(-3.0, -4.0),
            Complex::new(2.0, 0.0),
            Complex::new(-2.0, 0.0),
        ] {
            let r = z.sqrt();
            assert!(r.re >= 0.0);
            let back = r * r;
            assert!((back - z).abs() < 1e-14, "{z:?} {r:?}");
            assert!((z / z - Complex::new(1.0, 0.0)).abs() < 1e-15);
        }
    }

    #[test]
    fn relaxation_frequencies_span_the_band() {
        let m = Mechanisms::new(3, [0.15, 15.0], 2.5).unwrap();
        let f = m.frequencies();
        assert!((f[0] - 0.15).abs() < 1e-12 && (f[1] - 1.5).abs() < 1e-12);
        assert!((f[2] - 15.0).abs() < 1e-11);
        let one = Mechanisms::new(1, [1.0, 4.0], 2.0).unwrap();
        assert!((one.frequencies()[0] - 2.0).abs() < 1e-12);
    }

    /// The numbers of the design's prototype (the log's "Visco-elastic attenuation").
    #[test]
    fn three_mechanisms_keep_q_within_five_percent_over_two_decades() {
        let two = Mechanisms::new(3, [0.15, 15.0], 2.5).unwrap();
        let one = Mechanisms::new(3, [1.0, 10.0], 2.5).unwrap();
        for (q, over_two, over_one) in [
            (5.0, 0.063, 0.041),
            (10.0, 0.058, 0.031),
            (40.0, 0.050, 0.025),
            (155.9, 0.049, 0.024),
            (1000.0, 0.049, 0.024),
            (1e6, 0.049, 0.024),
        ] {
            let (a, b) = (two.misfit(1.0 / q), one.misfit(1.0 / q));
            assert!(a < over_two && a > 0.8 * over_two, "Q {q}: {a}");
            assert!(b < over_one && b > 0.8 * over_one, "Q {q}: {b}");
        }
        // Fewer don't span two decades, more gain little.
        let q = 1.0 / 40.0;
        assert!(Mechanisms::new(2, [0.15, 15.0], 2.5).unwrap().misfit(q) > 1.0);
        let four = Mechanisms::new(4, [0.15, 15.0], 2.5).unwrap().misfit(q);
        let five = Mechanisms::new(5, [0.15, 15.0], 2.5).unwrap().misfit(q);
        assert!(four < 0.034 && five < 0.029 && five > 0.02, "{four} {five}");
    }

    #[test]
    fn the_cubic_is_as_good_as_weights_fitted_for_each_q() {
        for (count, band) in [
            (2, [1.0, 10.0]),
            (3, [0.15, 15.0]),
            (3, [1.0, 10.0]),
            (4, [0.15, 15.0]),
            (5, [0.015, 15.0]),
        ] {
            let m = Mechanisms::new(count, band, 1.0).unwrap();
            for q in [5.0, 8.0, 20.0, 69.3, 120.0, 500.0, 5000.0, 1e5] {
                let loss = 1.0 / q;
                let alone = misfit_with(&m, &fitted_alone(&m, loss), loss);
                let cubic = m.misfit(loss);
                assert!(
                    (cubic - alone).abs() < 4e-3,
                    "{count} over {band:?}, Q {q}: {cubic} against {alone}"
                );
            }
        }
    }

    /// The medium the scheme steps follows the model's speeds as [`Mechanisms::sensitivity`]
    /// says: against central differences of [`Mechanisms::unrelaxed`] in vp² and vs², where
    /// P and S waves lose differently (the bulk modulus's 1/Q then moves with both), alike,
    /// where the bulk modulus is held lossless, in a fluid and with no loss at all.
    #[test]
    fn the_unrelaxed_medium_follows_the_speeds_as_its_sensitivity_says() {
        let m = Mechanisms::new(3, [0.5, 50.0], 12.0).unwrap();
        let of = |p: f64, s: f64, lp: f64, ls: f64| {
            let u = m.unrelaxed(p.sqrt(), s.sqrt(), lp, ls);
            [u.vp * u.vp - 4.0 / 3.0 * u.vs * u.vs, u.vs * u.vs, u.bulk]
        };
        for (vp, vs, lp, ls) in [
            (2200.0f64, 1100.0f64, 1.0 / 60.0, 1.0 / 30.0),
            (3500.0, 2000.0, 1.0 / 120.0, 1.0 / 80.0),
            (1800.0, 900.0, 1.0 / 40.0, 1.0 / 15.0),
            (2000.0, 1000.0, 1.0 / 25.0, 1.0 / 25.0),
            // P waves asked to lose less than their shear part does: no bulk loss.
            (2000.0, 1000.0, 1.0 / 200.0, 1.0 / 20.0),
            (1500.0, 0.0, 1.0 / 300.0, 1.0 / 50.0),
            (2500.0, 1400.0, 0.0, 0.0),
        ] {
            let (p, s) = (vp * vp, vs * vs);
            let got = m.sensitivity(vp, vs, lp, ls);
            let h = 1e-5;
            let by_p: [f64; 3] = std::array::from_fn(|i| {
                (of(p * (1.0 + h), s, lp, ls)[i] - of(p * (1.0 - h), s, lp, ls)[i]) / (2.0 * h * p)
            });
            let close = |a: f64, b: f64, scale: f64| (a - b).abs() <= 1e-7 * scale;
            let case = format!("vp {vp}, vs {vs}, 1/Q {lp} and {ls}: {got:?}");
            assert!(close(got.bulk[0], by_p[0], 1.0), "{case}, {by_p:?}");
            assert!(by_p[1].abs() < 1e-9, "{case}");
            assert!(
                close(got.bulk_loss[0], by_p[2], lp.max(ls) / p),
                "{case}, {by_p:?}"
            );
            if vs == 0.0 {
                continue;
            }
            let by_s: [f64; 3] = std::array::from_fn(|i| {
                (of(p, s * (1.0 + h), lp, ls)[i] - of(p, s * (1.0 - h), lp, ls)[i]) / (2.0 * h * s)
            });
            assert!(close(got.bulk[1], by_s[0], 1.0), "{case}, {by_s:?}");
            assert!(close(got.shear, by_s[1], 1.0), "{case}, {by_s:?}");
            assert!(
                close(got.bulk_loss[1], by_s[2], lp.max(ls) / s),
                "{case}, {by_s:?}"
            );
        }
        // The cases above do move the bulk modulus's 1/Q, and stiffen.
        let lossy = m.sensitivity(2200.0, 1100.0, 1.0 / 60.0, 1.0 / 30.0);
        assert!(lossy.bulk_loss[0] > 0.0 && lossy.bulk_loss[1] < 0.0 && lossy.shear > 1.01);
        assert_eq!(
            m.sensitivity(2500.0, 1400.0, 0.0, 0.0).bulk,
            [1.0, -4.0 / 3.0]
        );
    }

    /// The medium the scheme steps follows a node's 1/Qp and 1/Qs as
    /// [`Mechanisms::loss_sensitivity`] says: against central differences of
    /// [`Mechanisms::unrelaxed`], where P and S waves lose differently, alike, where the bulk
    /// modulus is held lossless (it then feels neither), in a fluid and with nearly no loss.
    #[test]
    fn the_unrelaxed_medium_follows_the_losses_as_its_sensitivity_says() {
        let m = Mechanisms::new(3, [0.5, 50.0], 12.0).unwrap();
        let of = |vp: f64, vs: f64, lp: f64, ls: f64| {
            let u = m.unrelaxed(vp, vs, lp, ls);
            [u.vp * u.vp - 4.0 / 3.0 * u.vs * u.vs, u.vs * u.vs, u.bulk]
        };
        for (vp, vs, lp, ls) in [
            (2200.0f64, 1100.0f64, 1.0 / 60.0, 1.0 / 30.0),
            (3500.0, 2000.0, 1.0 / 120.0, 1.0 / 80.0),
            (1800.0, 900.0, 1.0 / 40.0, 1.0 / 15.0),
            (2000.0, 1000.0, 1.0 / 25.0, 1.0 / 25.0),
            (2000.0, 1000.0, 1.0 / 200.0, 1.0 / 20.0),
            (1500.0, 0.0, 1.0 / 300.0, 1.0 / 50.0),
            (2500.0, 1400.0, 1e-4, 1e-4),
        ] {
            let got = m.loss_sensitivity(vp, vs, lp, ls);
            let h = 1e-6;
            let by_p: [f64; 3] = std::array::from_fn(|i| {
                (of(vp, vs, lp + h, ls)[i] - of(vp, vs, lp - h, ls)[i]) / (2.0 * h)
            });
            let by_s: [f64; 3] = std::array::from_fn(|i| {
                (of(vp, vs, lp, ls + h)[i] - of(vp, vs, lp, ls - h)[i]) / (2.0 * h)
            });
            // Moduli over density against vp², their 1/Q against one.
            let close = |a: f64, b: f64, scale: f64| (a - b).abs() <= 1e-7 * scale;
            let case = format!("vp {vp}, vs {vs}, 1/Q {lp} and {ls}: {got:?}, {by_p:?}, {by_s:?}");
            assert!(close(got.bulk[0], by_p[0], vp * vp), "{case}");
            assert!(close(got.bulk[1], by_s[0], vp * vp), "{case}");
            assert!(by_p[1].abs() <= 1e-7 * vp * vp, "{case}");
            assert!(close(got.shear, by_s[1], vp * vp), "{case}");
            assert!(close(got.bulk_loss[0], by_p[2], 1.0), "{case}");
            assert!(close(got.bulk_loss[1], by_s[2], 1.0), "{case}");
        }
        // More loss stiffens both moduli; the bulk modulus's 1/Q takes 1/Qp less the shear
        // part's, more than one for one.
        let lossy = m.loss_sensitivity(2200.0, 1100.0, 1.0 / 60.0, 1.0 / 30.0);
        assert!(lossy.shear > 0.0 && lossy.bulk[0] > 0.0, "{lossy:?}");
        assert!(
            lossy.bulk_loss[0] > 1.0 && lossy.bulk_loss[1] < 0.0,
            "{lossy:?}"
        );
        // Held lossless, the bulk modulus feels 1/Qp not at all; a fluid no 1/Qs.
        let held = m.loss_sensitivity(2000.0, 1000.0, 1.0 / 200.0, 1.0 / 20.0);
        assert_eq!((held.bulk[0], held.bulk_loss), (0.0, [0.0; 2]));
        assert!(held.bulk[1] != 0.0 && held.shear > 0.0, "{held:?}");
        let fluid = m.loss_sensitivity(1500.0, 0.0, 1.0 / 300.0, 1.0 / 50.0);
        assert_eq!((fluid.bulk[1], fluid.shear), (0.0, 0.0));
        assert_eq!(fluid.bulk_loss, [1.0, 0.0]);
        // Just lossless (P waves lose their shear part and no more, as a layer without qp
        // has it, here a single-precision rounding below too), the bulk modulus follows
        // 1/Qp as it does from there up: against a difference taken upwards.
        let (vp, vs, ls) = (2000.0f64, 1000.0f64, 1.0 / 20.0);
        let shear_part = 4.0 / 3.0 * (vs * vs) / (vp * vp) * ls;
        for lp in [shear_part, shear_part * (1.0 - 1e-7)] {
            let edge = m.loss_sensitivity(vp, vs, lp, ls);
            let h = 1e-6;
            let (up, at) = (of(vp, vs, shear_part + h, ls), of(vp, vs, shear_part, ls));
            let by_p: [f64; 3] = std::array::from_fn(|i| (up[i] - at[i]) / h);
            assert!(at[2].abs() < 1e-12, "{at:?}");
            assert!(
                (edge.bulk[0] - by_p[0]).abs() <= 1e-5 * vp * vp && edge.bulk[0] > 0.0,
                "{edge:?}, {by_p:?}"
            );
            assert!((edge.bulk_loss[0] - by_p[2]).abs() <= 1e-9, "{edge:?}");
            assert!(edge.bulk_loss[1] < 0.0, "{edge:?}");
        }
        // The stiffening's slope against its own differences.
        for loss in [1e-4, 1.0 / 80.0, 1.0 / 15.0] {
            let h = 1e-6;
            let by = (m.stiffening(loss + h) - m.stiffening(loss - h)) / (2.0 * h);
            assert!((m.stiffening_slope(loss) - by).abs() < 1e-8, "{loss}");
        }
    }

    /// [`Mechanisms::curvature`] against central differences of [`Mechanisms::sensitivity`]
    /// in vp² and vs², in the cases of the test above; the mixed derivative from either.
    #[test]
    fn the_sensitivity_changes_with_the_speeds_as_its_curvature_says() {
        let m = Mechanisms::new(3, [0.5, 50.0], 12.0).unwrap();
        let of = |p: f64, s: f64, lp: f64, ls: f64| m.sensitivity(p.sqrt(), s.sqrt(), lp, ls);
        for (vp, vs, lp, ls) in [
            (2200.0f64, 1100.0f64, 1.0 / 60.0, 1.0 / 30.0),
            (3500.0, 2000.0, 1.0 / 120.0, 1.0 / 80.0),
            (1800.0, 900.0, 1.0 / 40.0, 1.0 / 15.0),
            (2000.0, 1000.0, 1.0 / 25.0, 1.0 / 25.0),
            (2000.0, 1000.0, 1.0 / 200.0, 1.0 / 20.0),
            (2500.0, 1400.0, 0.0, 0.0),
        ] {
            let (p, s) = (vp * vp, vs * vs);
            let got = m.curvature(vp, vs, lp, ls);
            let h = 1e-5;
            let (up, down) = (of(p * (1.0 + h), s, lp, ls), of(p * (1.0 - h), s, lp, ls));
            let by_p = |f: &dyn Fn(&Sensitivity) -> f64| (f(&up) - f(&down)) / (2.0 * h * p);
            let (up, down) = (of(p, s * (1.0 + h), lp, ls), of(p, s * (1.0 - h), lp, ls));
            let by_s = |f: &dyn Fn(&Sensitivity) -> f64| (f(&up) - f(&down)) / (2.0 * h * s);
            let case = format!("vp {vp}, vs {vs}, 1/Q {lp} and {ls}: {got:?}");
            // The moduli's are of the size of 1/speed², the 1/Q's of 1/Q over speed⁴.
            let close = |a: f64, b: f64, scale: f64| (a - b).abs() <= 1e-6 * scale;
            let (modulus, loss) = (1.0 / s, lp.max(ls) / (s * s));
            for (got, fd) in [
                (got.bulk[0], by_p(&|f| f.bulk[0])),
                (got.bulk[1], by_p(&|f| f.bulk[1])),
                (got.bulk[1], by_s(&|f| f.bulk[0])),
                (got.bulk[2], by_s(&|f| f.bulk[1])),
            ] {
                assert!(close(got, fd, modulus), "{case}: {got} against {fd}");
            }
            for (got, fd) in [
                (got.bulk_loss[0], by_p(&|f| f.bulk_loss[0])),
                (got.bulk_loss[1], by_p(&|f| f.bulk_loss[1])),
                (got.bulk_loss[1], by_s(&|f| f.bulk_loss[0])),
                (got.bulk_loss[2], by_s(&|f| f.bulk_loss[1])),
            ] {
                assert!(close(got, fd, loss), "{case}: {got} against {fd}");
            }
            assert!(by_s(&|f| f.shear).abs() < 1e-12 && by_p(&|f| f.shear).abs() < 1e-12);
        }
        // Where the two waves lose differently the unrelaxed bulk modulus does curve.
        let lossy = m.curvature(2200.0, 1100.0, 1.0 / 60.0, 1.0 / 30.0);
        assert!(lossy.bulk.iter().all(|c| c.abs() > 1e-12), "{lossy:?}");
        assert_eq!(m.curvature(2500.0, 1400.0, 0.0, 0.0).bulk, [0.0; 3]);
    }

    /// [`Mechanisms::loss_curvature`] against central differences in 1/Qp and 1/Qs of
    /// [`Mechanisms::sensitivity`] and of [`Mechanisms::loss_sensitivity`], and each mixed
    /// derivative from the other end too, by differences of the losses' sensitivity in vp²
    /// and vs²: where P and S waves lose differently, alike, where the bulk modulus is held
    /// lossless, in a fluid and with nearly no loss.
    #[test]
    fn the_sensitivities_change_with_the_losses_as_their_curvature_says() {
        let m = Mechanisms::new(3, [0.5, 50.0], 12.0).unwrap();
        for (vp, vs, lp, ls) in [
            (2200.0f64, 1100.0f64, 1.0 / 60.0, 1.0 / 30.0),
            (3500.0, 2000.0, 1.0 / 120.0, 1.0 / 80.0),
            (1800.0, 900.0, 1.0 / 40.0, 1.0 / 15.0),
            (2000.0, 1000.0, 1.0 / 25.0, 1.0 / 25.0),
            (2000.0, 1000.0, 1.0 / 200.0, 1.0 / 20.0),
            (1500.0, 0.0, 1.0 / 300.0, 1.0 / 50.0),
            (2500.0, 1400.0, 1e-4, 1e-4),
        ] {
            let (p, s) = (vp * vp, vs * vs);
            let got = m.loss_curvature(vp, vs, lp, ls);
            let case = format!("vp {vp}, vs {vs}, 1/Q {lp} and {ls}: {got:?}");
            let h = 1e-6;
            // By 1/Qp (0) or 1/Qs (1), of a value of either sensitivity.
            let losses = |by: usize, d: f64| if by == 0 { (lp + d, ls) } else { (lp, ls + d) };
            let of_speeds = |by: usize, f: &dyn Fn(&Sensitivity) -> f64| {
                let ((lp, ls), (lq, lt)) = (losses(by, h), losses(by, -h));
                (f(&m.sensitivity(vp, vs, lp, ls)) - f(&m.sensitivity(vp, vs, lq, lt))) / (2.0 * h)
            };
            let of_losses = |by: usize, f: &dyn Fn(&LossSensitivity) -> f64| {
                let ((lp, ls), (lq, lt)) = (losses(by, h), losses(by, -h));
                let (up, down) = (
                    m.loss_sensitivity(vp, vs, lp, ls),
                    m.loss_sensitivity(vp, vs, lq, lt),
                );
                (f(&up) - f(&down)) / (2.0 * h)
            };
            // By vp² (0) or vs² (1), of a value of the losses' sensitivity.
            let e = 1e-5;
            let by_speed = |by: usize, f: &dyn Fn(&LossSensitivity) -> f64| {
                let at = |d: f64| {
                    let (p, s) = if by == 0 {
                        (p * (1.0 + d), s)
                    } else {
                        (p, s * (1.0 + d))
                    };
                    f(&m.loss_sensitivity(p.sqrt(), s.sqrt(), lp, ls))
                };
                (at(e) - at(-e)) / (2.0 * e * [p, s][by])
            };
            // Moduli over density by a 1/Q are of the size of vp², so by a speed squared
            // too of the size of one, and twice by 1/Q of vp² again.
            let close = |a: f64, b: f64, scale: f64| (a - b).abs() <= 2e-6 * scale;
            for x in 0..2 {
                for q in 0..2 {
                    let fd = of_speeds(q, &|f| f.bulk[x]);
                    assert!(close(got.bulk_mixed[x][q], fd, 1.0), "{case}: {x} {q} {fd}");
                    let fd = of_speeds(q, &|f| f.bulk_loss[x]);
                    let scale = 1.0 / p;
                    assert!(
                        close(got.bulk_loss_mixed[x][q], fd, scale),
                        "{case}: {x} {q} {fd}"
                    );
                    if vs > 0.0 {
                        let fd = by_speed(x, &|f| f.bulk[q]);
                        assert!(close(got.bulk_mixed[x][q], fd, 1.0), "{case}: {x} {q} {fd}");
                        let fd = by_speed(x, &|f| f.bulk_loss[q]);
                        assert!(
                            close(got.bulk_loss_mixed[x][q], fd, scale),
                            "{case}: {x} {q} {fd}"
                        );
                    }
                }
            }
            for (got, fd) in [
                (got.bulk[0], of_losses(0, &|f| f.bulk[0])),
                (got.bulk[1], of_losses(1, &|f| f.bulk[0])),
                (got.bulk[1], of_losses(0, &|f| f.bulk[1])),
                (got.bulk[2], of_losses(1, &|f| f.bulk[1])),
            ] {
                assert!(close(got, fd, p), "{case}: {got} against {fd}");
            }
            // The stiffening's two derivatives: the shear modulus over density is vs² times it.
            if vs > 0.0 {
                let fd = of_losses(1, &|f| f.shear) / s;
                assert!(close(got.stiffer[1], fd, 1.0), "{case}: {fd}");
                let fd = of_speeds(1, &|f| f.shear);
                assert!(close(got.stiffer[0], fd, 1.0), "{case}: {fd}");
            } else {
                assert_eq!(got.stiffer, [0.0; 2], "{case}");
            }
        }
        // Where the two waves lose differently everything curves; held lossless, the bulk
        // modulus's 1/Q follows nothing and 1/Qp moves nothing.
        let lossy = m.loss_curvature(2200.0, 1100.0, 1.0 / 60.0, 1.0 / 30.0);
        assert!(lossy.bulk.iter().all(|c| c.abs() > 1.0), "{lossy:?}");
        assert!(
            lossy.bulk_mixed.iter().flatten().all(|c| c.abs() > 1e-6),
            "{lossy:?}"
        );
        let held = m.loss_curvature(2000.0, 1000.0, 1.0 / 200.0, 1.0 / 20.0);
        assert_eq!(held.bulk_loss_mixed, [[0.0; 2]; 2]);
        assert_eq!((held.bulk[0], held.bulk[1]), (0.0, 0.0), "{held:?}");
        assert!(held.bulk[2] != 0.0, "{held:?}");
    }

    #[test]
    fn mechanisms_too_close_are_refused() {
        // A decade holds three; a fourth gets a negative weight.
        assert!(Mechanisms::new(3, [1.0, 10.0], 1.0).is_ok());
        let e = Mechanisms::new(4, [1.0, 10.0], 1.0)
            .unwrap_err()
            .to_string();
        assert!(e.contains("too many") && e.contains("33 times"), "{e}");
        assert!(Mechanisms::new(3, [2.0, 6.0], 1.0).is_err());
        assert!(Mechanisms::new(2, [2.0, 6.0], 1.0).is_ok());
        assert!(Mechanisms::new(0, [1.0, 10.0], 1.0).is_err());
        assert!(Mechanisms::new(6, [1e-3, 1e3], 1.0).is_err());
        assert!(Mechanisms::new(3, [10.0, 1.0], 1.0).is_err());
        assert!(Mechanisms::new(3, [0.0, 1.0], 1.0).is_err());
        assert!(Mechanisms::new(3, [1.0, 10.0], 0.0).is_err());
    }

    #[test]
    fn speeds_at_the_reference_frequency_are_the_models() {
        let m = Mechanisms::new(3, [0.15, 15.0], 2.5).unwrap();
        // LOH.3's layer and half-space (Day et al. 2003), a soft sediment, water.
        for (vp, vs, qp, qs) in [
            (4000.0, 2000.0, 120.0, 40.0),
            (6000.0, 3464.0, 155.9, 69.3),
            (1600.0, 300.0, 50.0, 10.0),
            (1500.0, 0.0, 1000.0, 7.0),
            (3000.0, 1500.0, 80.0, f64::INFINITY),
        ] {
            let u = m.unrelaxed(vp, vs, 1.0 / qp, 1.0 / qs);
            let [p, s] = m.speeds(&u, m.reference());
            let phase = |c: Complex| 1.0 / c.recip().re;
            assert!((phase(p) / vp - 1.0).abs() < 1e-13, "{vp}: {}", phase(p));
            if vs > 0.0 {
                assert!((phase(s) / vs - 1.0).abs() < 1e-13, "{vs}: {}", phase(s));
                // Q of both waves at the reference frequency, within the fit's error.
                let q = |c: Complex| (c * c).re / (c * c).im;
                assert!(
                    (q(s) / qs - 1.0).abs() < 0.06 || qs.is_infinite(),
                    "{}",
                    q(s)
                );
                assert!((q(p) / qp - 1.0).abs() < 0.06, "Qp {qp}: {}", q(p));
            } else {
                assert_eq!((u.vs, u.shear), (0.0, 0.0));
            }
            // Waves of infinite frequency are the fastest.
            assert!(u.vp > vp && u.vs >= vs && u.vp < 1.2 * vp);
        }
    }

    #[test]
    fn unrelaxed_speeds_match_the_prototypes() {
        let m = Mechanisms::new(3, [0.15, 15.0], 2.5).unwrap();
        for (q, ratio) in [
            (20.0, 1.0520),
            (40.0, 1.0259),
            (69.3, 1.0149),
            (120.0, 1.0086),
            (155.9, 1.0066),
        ] {
            let stiff = m.stiffening(1.0 / q).sqrt();
            assert!((stiff - ratio).abs() < 2e-4, "Q {q}: {stiff}");
        }
        assert_eq!(m.stiffening(0.0), 1.0);
        // LOH.3's layer: Qp = 3/4 (vp/vs)² Qs, so the bulk modulus loses nothing.
        let u = m.unrelaxed(4000.0, 2000.0, 1.0 / 120.0, 1.0 / 40.0);
        assert!(u.bulk.abs() < 1e-17, "{}", u.bulk);
        assert!((u.vs / 2000.0 - 1.0259).abs() < 2e-4);
        // A medium without loss is left exactly as it is.
        let e = m.unrelaxed(4000.0, 2000.0, 0.0, 0.0);
        assert_eq!((e.vp, e.vs, e.bulk, e.shear), (4000.0, 2000.0, 0.0, 0.0));
        // P waves that should lose less than their shear part does: no such passive medium.
        assert!(Mechanisms::bulk_loss(4000.0, 2000.0, 1.0 / 200.0, 1.0 / 40.0) < 0.0);
        assert_eq!(
            m.unrelaxed(4000.0, 2000.0, 1.0 / 200.0, 1.0 / 40.0).bulk,
            0.0
        );
    }

    /// The recursion driven by a strain rate e^{iωt}, a step at a time, has the modulus of
    /// the continuous medium at (2/Δt) tan(ωΔt/2).
    #[test]
    fn a_stepped_modulus_is_the_mediums_at_the_warped_frequency() {
        let m = Mechanisms::new(3, [0.15, 15.0], 2.5).unwrap();
        for dt in [1e-3, 8e-3] {
            let stepping = m.stepping(dt).unwrap();
            for q in [5.0, 40.0, 155.9] {
                let s = (1.0 / q) as f32;
                let a: Vec<f64> = stepping
                    .a
                    .iter()
                    .map(|a| Stepping::cubic(a, s) as f64)
                    .collect();
                let k = 1.0 + Stepping::cubic(&stepping.k, s) as f64;
                for f in [0.3, 2.5, 12.0] {
                    let x = 2.0 * PI * f * dt;
                    // Both phases of the strain rate at once: d = e^{ix(n + 1/2)}.
                    let mut psi = vec![Complex::new(0.0, 0.0); m.count()];
                    let steps = (40.0 / (2.0 * PI * 0.15 * dt)) as usize;
                    let mut response = Complex::new(0.0, 0.0);
                    for n in 0..steps {
                        let phase = x * (n as f64 + 0.5);
                        let d = Complex::new(maths::cos(phase), maths::sin(phase));
                        let mut r = d.scale(k);
                        for ((psi, &b), &a) in psi.iter_mut().zip(&stepping.b).zip(&a) {
                            *psi = psi.scale(b as f64) + d.scale(a);
                            r = r + *psi;
                        }
                        response = r / d;
                    }
                    let exact = m.modulus(s as f64, stepped_frequency(f, dt, false));
                    assert!(
                        (response - exact).abs() < 2e-6,
                        "dt {dt}, Q {q}, {f} Hz: {response:?} against {exact:?}"
                    );
                    // The medium's at the frequency itself is close, not equal: the warp is
                    // 3% at 12 Hz with the longer step.
                    let unwarped = (m.modulus(s as f64, f) - exact).abs();
                    assert!(unwarped < 6e-3 && unwarped > 0.0, "{unwarped}");
                }
            }
        }
        // A step so long the highest mechanism would overshoot is refused.
        assert!(m.stepping(0.02).is_err());
    }

    #[test]
    fn frequencies_met_by_the_memory() {
        let dt = 2e-3;
        // The solver's clock at the frequency whose trace, un-warped, shows 10 Hz.
        let solver = (PI * 10.0 * dt).asin() / (PI * dt);
        let met = stepped_frequency(solver, dt, false);
        assert!((stepped_frequency(10.0, dt, true) / met - 1.0).abs() < 1e-14);
        assert!(met > 10.0 && met < 10.03 && solver > 10.0);
    }
}
