//! Closed forms in a homogeneous full space that attenuates, as a run steps it.
//!
//! By the correspondence principle a visco-elastic medium's response at a frequency is the
//! elastic one with that frequency's complex moduli, so the full-space solutions of Aki &
//! Richards (2002, §4.2–4.3) hold frequency by frequency with complex speeds α(ω), β(ω). A
//! trace is then a sum over frequencies of the source's spectrum times such a response
//! ([`synthesise`]); fields vary as e^{iωt}.
//!
//! The moduli are those the scheme steps with, which are known in closed form: the
//! mechanisms' recursion is exactly the generalised standard linear solid's modulus at a
//! warped frequency (`attenuation::stepped_frequency`), and with leapfrog's time error
//! removed from the traces a trace's frequency f meets the moduli of f/√(1 − (πfΔt)²). So
//! what is left between a run and these forms is the error in space, as for an elastic run.

use std::f64::consts::PI;

use vibe_rations::attenuation::{Complex, Mechanisms, Unrelaxed, stepped_frequency};
use vibe_rations::simulation::Simulation;
use vibe_rations::source::Wavelet;

/// e^z.
pub fn exp(z: Complex) -> Complex {
    let e = z.re.exp();
    Complex::new(e * z.im.cos(), e * z.im.sin())
}

const I: Complex = Complex { re: 0.0, im: 1.0 };

fn real(x: f64) -> Complex {
    Complex::new(x, 0.0)
}

/// A homogeneous medium that attenuates, as a run with the time step `dt` steps it.
#[derive(Clone, Debug)]
pub struct Medium {
    pub mechanisms: Mechanisms,
    pub unrelaxed: Unrelaxed,
    pub rho: f64,
    pub dt: f64,
    /// Whether the moduli are taken at the frequency the scheme steps them at (the default)
    /// or at the trace's own, as a medium stepped exactly would have them.
    pub stepped: bool,
}

impl Medium {
    /// The medium of speeds `vp`, `vs` at the mechanisms' reference frequency and quality
    /// factors `qp`, `qs`, with `sim`'s mechanisms and time step. The run must remove
    /// leapfrog's time error from its traces: these forms have none.
    pub fn of(sim: &Simulation, [vp, vs, rho]: [f64; 3], [qp, qs]: [f64; 2]) -> Self {
        assert!(sim.info.remove_time_dispersion);
        let relaxation = sim.solver.relaxation().expect("a model that attenuates");
        Self::new(
            relaxation.mechanisms.clone(),
            sim.solver.dt(),
            [vp, vs, rho],
            [qp, qs],
        )
    }

    pub fn new(
        mechanisms: Mechanisms,
        dt: f64,
        [vp, vs, rho]: [f64; 3],
        [qp, qs]: [f64; 2],
    ) -> Self {
        let unrelaxed = mechanisms.unrelaxed(vp, vs, 1.0 / qp, 1.0 / qs);
        Self {
            mechanisms,
            unrelaxed,
            rho,
            dt,
            stepped: true,
        }
    }

    /// The same medium with its moduli at each trace frequency itself.
    pub fn exactly_stepped(&self) -> Self {
        Self {
            stepped: false,
            ..self.clone()
        }
    }

    /// The complex P and S speeds that a trace's frequency `f` (Hz) meets.
    pub fn speeds(&self, f: f64) -> [Complex; 2] {
        let met = match self.stepped {
            true => stepped_frequency(f, self.dt, true),
            false => f,
        };
        self.mechanisms.speeds(&self.unrelaxed, met)
    }

    /// The quality factors of P and S waves at a trace's frequency `f`: Re M / Im M of ρc².
    pub fn quality(&self, f: f64) -> [f64; 2] {
        self.speeds(f).map(|c| {
            let m = c * c;
            m.re / m.im
        })
    }

    /// The radial velocity at distance `r` from an explosion of unit moment rate at
    /// frequency `f`: e^{−iωr/α} (1/r² + iω/(αr)) / (4πρα²).
    pub fn explosion(&self, r: f64, f: f64) -> Complex {
        let [alpha, _] = self.speeds(f);
        let w = 2.0 * PI * f;
        let phase = exp((I * real(-w * r)) / alpha);
        let spread = real(1.0 / (r * r)) + (I * real(w / r)) / alpha;
        (phase * spread) / (alpha * alpha).scale(4.0 * PI * self.rho)
    }

    /// The velocity at offset `d` from a unit point force along x at frequency `f`: iω times
    /// Stokes's displacement,
    /// [(3γγ − δ)/r³ ∫ τ e^{−iωτ} dτ + γγ e^{−iωr/α}/(α²r) − (γγ − δ) e^{−iωr/β}/(β²r)] / (4πρ),
    /// the integral from r/α to r/β, which is F(r/β) − F(r/α) with
    /// F(τ) = e^{−iωτ}(iτ/ω + 1/ω²) and holds for complex speeds as written.
    pub fn force(&self, d: [f64; 3], f: f64) -> [Complex; 3] {
        if f == 0.0 {
            return [real(0.0); 3];
        }
        let [alpha, beta] = self.speeds(f);
        let w = 2.0 * PI * f;
        let r = d.iter().map(|x| x * x).sum::<f64>().sqrt();
        let g = d.map(|x| x / r);
        let arrival = |c: Complex| exp((I * real(-w * r)) / c);
        let primitive = |c: Complex| {
            let tau = real(r) / c;
            arrival(c) * ((I * tau).scale(1.0 / w) + real(1.0 / (w * w)))
        };
        let near = primitive(beta) - primitive(alpha);
        let far_p = arrival(alpha) / (alpha * alpha).scale(r);
        let far_s = arrival(beta) / (beta * beta).scale(r);
        std::array::from_fn(|i| {
            let delta = if i == 0 { 1.0 } else { 0.0 };
            let gg = g[i] * g[0];
            let u = near.scale((3.0 * gg - delta) / r.powi(3)) + far_p.scale(gg)
                - far_s.scale(gg - delta);
            (I * u).scale(w / (4.0 * PI * self.rho))
        })
    }

    /// The velocity a distance `z` along a plane wave's path from a plane of sources of unit
    /// strength per area at frequency `f`: a plane of moment rate sends
    /// v = e^{−iωz/α} / (2ρα²), a plane of force along the plane v = e^{−iωz/β} / (2ρβ).
    pub fn plane(&self, shear: bool, z: f64, f: f64) -> Complex {
        let [alpha, beta] = self.speeds(f);
        let w = 2.0 * PI * f;
        match shear {
            false => exp((I * real(-w * z)) / alpha) / (alpha * alpha).scale(2.0 * self.rho),
            true => exp((I * real(-w * z)) / beta) / beta.scale(2.0 * self.rho),
        }
    }
}

/// Σ_j x(t_j) e^{−2πi f t_j} δt: a sampled signal's spectrum at `f`, the samples `step`
/// apart from `start`, the first and last weighing half.
pub fn spectrum(samples: &[f64], start: f64, step: f64, f: f64) -> Complex {
    let last = samples.len() - 1;
    let mut sum = real(0.0);
    for (j, &x) in samples.iter().enumerate() {
        let weight = if j == 0 || j == last { 0.5 } else { 1.0 };
        let phase = -2.0 * PI * f * (start + j as f64 * step);
        sum = sum + Complex::new(phase.cos(), phase.sin()).scale(weight * x * step);
    }
    sum
}

/// The trace at `times` of a source whose time function is `wavelet` from t = 0 on (zero
/// before, as a run's), through `response` (per unit source at a frequency in Hz): the
/// wavelet's spectrum times the response, summed over frequencies up to `f_max`. The sum is
/// periodic in time, with a period of four times the last of `times`, so whatever arrives
/// must have passed within that.
pub fn synthesise(
    wavelet: &Wavelet,
    times: &[f64],
    f_max: f64,
    response: impl Fn(f64) -> Complex,
) -> Vec<f64> {
    let end = times.last().copied().expect("times");
    let period = 4.0 * end;
    let df = 1.0 / period;
    // The wavelet eight times finer than its highest frequency needs, up to the record's end:
    // later values reach no time in the record.
    let step = 1.0 / (16.0 * f_max);
    let count = (end / step).ceil() as usize + 1;
    let source: Vec<f64> = (0..count).map(|j| wavelet.value(j as f64 * step)).collect();
    let terms: Vec<(f64, Complex)> = (0..=(f_max / df).ceil() as usize)
        .map(|k| {
            let f = k as f64 * df;
            let weight = if k == 0 { df } else { 2.0 * df };
            (
                f,
                (spectrum(&source, 0.0, step, f) * response(f)).scale(weight),
            )
        })
        .collect();
    times
        .iter()
        .map(|&t| {
            terms
                .iter()
                .map(|&(f, c)| {
                    let phase = 2.0 * PI * f * t;
                    c.re * phase.cos() - c.im * phase.sin()
                })
                .sum()
        })
        .collect()
}

/// The complex slowness (s/m) at frequency `f` of a wave that crosses `distance` between
/// the records `near` and `far`, both sampled at `times`: with far/near = e^{−iωds},
/// s = i ln(far/near) / (ωd), the phase taken on the turn nearest a wave of speed `expected`.
/// Its imaginary part is negative where the wave loses amplitude.
pub fn slowness(
    near: &[f64],
    far: &[f64],
    times: &[f64],
    distance: f64,
    f: f64,
    expected: f64,
) -> Complex {
    let step = times[1] - times[0];
    let ratio = spectrum(far, times[0], step, f) / spectrum(near, times[0], step, f);
    let turn = 2.0 * PI;
    let w = turn * f;
    let angle = ratio.im.atan2(ratio.re);
    let turns = ((-w * distance / expected - angle) / turn).round();
    Complex::new(
        -(angle + turn * turns) / (w * distance),
        ratio.abs().ln() / (w * distance),
    )
}

/// The quality factor Re M / Im M of the modulus ρ/s² a complex slowness `s` stands for,
/// and its wave's phase speed 1/Re s.
pub fn quality_and_speed(s: Complex) -> [f64; 2] {
    let c = s.recip();
    let m = c * c;
    [m.re / m.im, 1.0 / s.re]
}
