//! The analytic inversion in a medium that attenuates: `cargo test --release --test
//! analytic_inversion attenuating:: -- --ignored --skip lossless --skip quality --nocapture
//! --test-threads 1` (a study's name after `attenuating::` runs that one alone), which is
//! the report's experiment `attenuation/born-inversion`.
//!
//! The survey is the elastic study's (`super`), in a full space with Qp = 40 and Qs = 25
//! whose speeds are those at the wavelet's 10 Hz, and the unknowns are still the relative
//! changes of vs on the coarse lattice, the quality factors held. Born's approximation has a
//! closed form there too, a frequency at a time: by the correspondence principle the Green's
//! tensor is the elastic one with that frequency's complex speeds, and a node's change of vs
//! changes the complex moduli λ(ω) and μ(ω), so the scatterer's moment is δλ(ω) θ δᵢⱼ +
//! δμ(ω) (∂ᵢuⱼ + ∂ⱼuᵢ) of the forward field. With vp, Qp and Qs held, δμ(ω) = 2μ(ω) per unit
//! relative change of vs, and the bulk modulus moves through its unrelaxed value and through
//! its own 1/Q, which follows both speeds; both are taken here by differences of
//! `Mechanisms::unrelaxed` in double precision, not from the chain rule the solver's gradient
//! uses (`Mechanisms::sensitivity`), which a check sets them against. The moduli are those the
//! scheme steps with (`common::attenuating`), so what separates a run from these forms is the
//! error in space, as in the elastic study.
//!
//! A trace is a sum over frequencies, periodic in four times the record: every hat's column of
//! J is summed over the places as spectra and taken to the samples' times once, and Jᵀ of a
//! residual is taken at each place from the residual's spectra, exactly.
//!
//! Qp is not 2 Qs: the bulk modulus's 1/Q, (vp²/Qp − 4/3 vs²/Qs) / (vp² − 4/3 vs²), would be
//! 0.004 at the start and negative from +7% in vs, where the solver holds it at zero (no
//! passive medium amplifies) and the model's dependence on vs has a kink no linearisation
//! follows. At 40 and 25 it is 0.013 and stays positive to +19%.
//!
//! - `scattering_and_one_step`: the start's traces against Stokes's solution with complex
//!   speeds, what the loss does to Born's data and to JᵀJ, and the elastic study's
//!   `born_and_gauss_newton` with Q.
//! - `iterations_against_one_step`: its `lbfgs_against_gauss_newton` with Q.
//! - `an_elastic_model_of_data_that_attenuate`: the same data inverted by a medium without
//!   loss, against what Gauss–Newton with the elastic J makes of them.
//! - `products_against_born`: its `gauss_newton_products_against_born` with Q.
//!
//! `lossless::` holds the first, second and fourth again for the same survey without loss,
//! stepped by the same operator and set against the same sums over frequency with real
//! speeds: what the report sets the medium that attenuates beside (its experiment
//! `attenuation/born-inversion-elastic`), with the wavelet, the record and the time step the
//! same.
//!
//! `quality::` (`studies/analytic_quality.rs`) holds the speeds and takes the quality factors
//! as the unknowns, on the same survey: the report's experiment `attenuation/born-quality`,
//! which `attenuation/born-inversion` leaves out (`--skip quality`).

// The tensors' sums are written with their indices, as the formulas are.
#![allow(clippy::needless_range_loop)]

use std::f64::consts::PI;
use std::time::Instant;

use rayon::prelude::*;

use super::common::attenuating::{self as closed, spectrum};
use super::common::*;
use super::{
    BN, COARSE, DAMPING, EPS, F0, FORCE, H, HALF, ITERATIONS, Jacobian, K, Kind, PML, Place, REACH,
    Record, SIGMA, Survey, apply, centre, cosine, flatten, hats, iterations, model_of, nodal,
    norm2, normal_eigen, pc, places, products, receivers, relative, scattering, score, sources,
    transpose_apply, truth_coefficients,
};
use vibe_rations::attenuation::{Complex, Mechanisms};
use vibe_rations::config::Config;
use vibe_rations::model::Model;
use vibe_rations::simulation::Simulation;
use vibe_rations::source::Wavelet;

// Outside this directory, so that a change to it leaves the experiments here current.
#[path = "../analytic_quality.rs"]
mod quality;

/// The quality factors of P and S waves, held.
const QP: f64 = 40.0;
const QS: f64 = 25.0;
/// The band Q is held over, Hz.
const BAND: [f64; 2] = [0.5, 50.0];
/// The wavelet's centre: late enough to start from nothing (5e-10 of its peak), since a sum
/// over frequencies takes it from t = 0 on, as a run does.
const DELAY: f64 = 1.6 / F0;
/// The record: the elastic study's 0.75 s, and the wavelet's later start.
const RECORD: f64 = 0.79;
/// Where the sums over frequency end, Hz: the wavelet has 2e-14 of its peak there.
const F_MAX: f64 = 60.0;

const ZERO: Complex = Complex::new(0.0, 0.0);
const I: Complex = Complex::new(0.0, 1.0);

fn real(x: f64) -> Complex {
    Complex::new(x, 0.0)
}

/// The survey's configuration, in a medium of quality factors `quality` or one that loses
/// nothing; `pinned` gives dt, the band of the optimised coefficients and the layers' P
/// speed.
fn text(quality: Option<[f64; 2]>, pinned: Option<[f64; 3]>, iterations: usize) -> String {
    let n = (2.0 * HALF / H).round() as usize + 1 + 2 * PML;
    let (dt, band, layers) = match pinned {
        Some([dt, ppw, vp]) => (
            format!("dt = {dt:?}"),
            format!("optimised_for = {ppw:?}"),
            format!("pml_vp_max = {vp:?}"),
        ),
        None => Default::default(),
    };
    let (loss, table) = match quality {
        Some([qp, qs]) => (
            format!("qp = {qp:?}\nqs = {qs:?}"),
            format!("[attenuation]\nband = {BAND:?}\nreference_frequency = {F0:?}"),
        ),
        None => Default::default(),
    };
    let mut s = format!(
        r#"
        [grid]
        points = [{n}, {n}, {n}]
        spacing = {H:?}
        [time]
        duration = {RECORD:?}
        {dt}
        [boundary]
        pml_width = {PML}
        free_surface = false
        {layers}
        [scheme]
        {band}
        [[model.layer]]
        top = 0.0
        vp = {VP:?}
        vs = {VS:?}
        rho = {RHO:?}
        {loss}
        {table}
        [inversion]
        observed = "unused"
        parameters = ["vs"]
        balance = false
        iterations = {iterations}
        "#
    );
    for (x, axis) in sources() {
        let mut f = [0.0; 3];
        f[axis] = FORCE;
        s += &format!(
            "[[source]]\nposition = {x:?}\nforce = {f:?}\n\
             wavelet = {{ kind = \"ricker\", frequency = {F0:?}, delay = {DELAY:?} }}\n"
        );
    }
    s += "[receivers]\ncomponents = [\"vx\", \"vy\", \"vz\"]\n";
    for x in receivers() {
        s += &format!("[[receivers.point]]\nposition = {x:?}\n");
    }
    s
}

/// The survey in the medium that attenuates and in the same medium without loss, both
/// stepped by one operator: dt, the coefficients' band and the layers' P speed pinned at
/// those of the start that attenuates (whose unrelaxed P wave is the faster), as an inversion
/// pins them.
struct Twin {
    lossy: Survey,
    elastic: Survey,
    mechanisms: Mechanisms,
    dt: f64,
}

fn twin(iterations: usize) -> Twin {
    let quality = Some([QP, QS]);
    let first = setup(&text(quality, None, iterations));
    let mechanisms = first
        .solver
        .relaxation()
        .expect("a model that attenuates")
        .mechanisms
        .clone();
    let dt = first.solver.dt();
    let pinned = Some([
        dt,
        first.info.points_per_wavelength.max(2.0 / 0.9),
        mechanisms.unrelaxed(VP, VS, 1.0 / QP, 1.0 / QS).vp,
    ]);
    let times = first.sample_times();
    let survey = |quality: Option<[f64; 2]>| {
        let cfg = Config::from_toml(&text(quality, pinned, iterations)).expect("a configuration");
        let start = Model::homogeneous(Simulation::grid(&cfg).unwrap(), VP, VS, RHO);
        let start = match quality {
            Some([qp, qs]) => start.attenuating(Some(qp), Some(qs)).unwrap(),
            None => start,
        };
        Survey {
            cfg,
            start,
            times: times.clone(),
        }
    };
    Twin {
        lossy: survey(quality),
        elastic: survey(None),
        mechanisms,
        dt,
    }
}

impl Twin {
    /// The medium that attenuates, as the survey's runs step it, at the frequencies of sums
    /// over the survey's record.
    fn lossy_space(&self) -> Space {
        let end = *self.lossy.times.last().unwrap();
        Space::new(end, lossy(&self.mechanisms, self.dt))
    }

    fn elastic_space(&self) -> Space {
        Space::new(*self.elastic.times.last().unwrap(), elastic)
    }
}

/// One frequency of a sum.
struct Tone {
    /// Hz.
    f: f64,
    /// The complex P and S speeds there.
    speeds: [Complex; 2],
    /// What a unit relative change of vs at a node does to λ and μ there, Pa.
    change: [Complex; 2],
    /// The wavelet's spectrum there, times the frequency's weight in the sum.
    source: Complex,
}

impl Tone {
    fn omega(&self) -> f64 {
        2.0 * PI * self.f
    }
}

/// A homogeneous medium at the frequencies whose sum makes a trace of `end` seconds: every
/// multiple of 1/(4 `end`) up to [`F_MAX`], as `common::attenuating::synthesise` takes them.
/// The wavelet is the survey's, from t = 0 on.
struct Space {
    tones: Vec<Tone>,
}

impl Space {
    /// `medium` gives a trace frequency's complex speeds and a node's [`Tone::change`].
    fn new(end: f64, medium: impl Fn(f64) -> ([Complex; 2], [Complex; 2])) -> Self {
        let df = 1.0 / (4.0 * end);
        let step = 1.0 / (16.0 * F_MAX);
        let count = (end / step).ceil() as usize + 1;
        let wavelet = Wavelet::Ricker { f0: F0, t0: DELAY };
        let samples: Vec<f64> = (0..count).map(|j| wavelet.value(j as f64 * step)).collect();
        // No frequency zero: neither the wavelet nor a force's velocity has a mean.
        let tones = (1..=(F_MAX / df).ceil() as usize)
            .map(|k| {
                let f = k as f64 * df;
                let (speeds, change) = medium(f);
                Tone {
                    f,
                    speeds,
                    change,
                    source: spectrum(&samples, 0.0, step, f).scale(2.0 * df),
                }
            })
            .collect();
        Self { tones }
    }

    /// e^{2πift} for each tone and time, tone-major.
    fn phases(&self, times: &[f64]) -> Vec<Complex> {
        self.tones
            .iter()
            .flat_map(|tone| {
                times.iter().map(move |&t| {
                    let phase = 2.0 * PI * tone.f * t;
                    Complex::new(phase.cos(), phase.sin())
                })
            })
            .collect()
    }
}

/// Σ Re(c e^{2πift}) over the tones: the samples of the trace whose spectra are `spectra`,
/// at the times of `phases`.
fn summed(spectra: &[Complex], phases: &[Complex], samples: usize) -> Vec<f64> {
    let mut out = vec![0.0; samples];
    for (c, row) in spectra.iter().zip(phases.chunks_exact(samples)) {
        for (o, p) in out.iter_mut().zip(row) {
            *o += c.re * p.re - c.im * p.im;
        }
    }
    out
}

/// [`summed`]'s transpose: Σ x e^{2πift} over the samples, for each tone, so that the samples
/// of a trace of spectra c against x sum to Σ Re(c · this).
fn heard(samples: &[f64], phases: &[Complex]) -> Vec<Complex> {
    phases
        .chunks_exact(samples.len())
        .map(|row| {
            let mut sum = ZERO;
            for (&x, p) in samples.iter().zip(row) {
                sum = sum + p.scale(x);
            }
            sum
        })
        .collect()
}

/// A medium that loses nothing: real speeds, δμ = 2ρvs² and δλ = −2δμ.
fn elastic(_: f64) -> ([Complex; 2], [Complex; 2]) {
    let mu = RHO * VS * VS;
    ([real(VP), real(VS)], [real(-4.0 * mu), real(2.0 * mu)])
}

/// The start's medium as runs with the time step `dt` step it, and what a node's vs does to
/// its moduli with vp, Qp and Qs held: central differences of the medium's own complex
/// moduli, ρα² − 2ρβ² and ρβ², over a relative change of 1e-5 either way.
fn lossy(mechanisms: &Mechanisms, dt: f64) -> impl Fn(f64) -> ([Complex; 2], [Complex; 2]) {
    const STEP: f64 = 1e-5;
    let at = |vs: f64| closed::Medium::new(mechanisms.clone(), dt, [VP, vs, RHO], [QP, QS]);
    let (start, up, down) = (at(VS), at(VS * (1.0 + STEP)), at(VS * (1.0 - STEP)));
    move |f| {
        let moduli = |m: &closed::Medium| m.speeds(f).map(|c| (c * c).scale(RHO));
        let (above, below) = (moduli(&up), moduli(&down));
        let [dm, dmu] = [0, 1].map(|i| (above[i] - below[i]).scale(0.5 / STEP));
        (start.speeds(f), [dm - dmu.scale(2.0), dmu])
    }
}

/// A point force's displacement and its gradient, per unit force, at offset `d` and angular
/// frequency `w` in a full space of complex speeds `[alpha, beta]` and density `rho`: the
/// Green's tensor G (`[i][j]`: the displacement along i of a force along j) and ∂ₗG
/// (`[i][j][l]`), fields varying as e^{iωt}.
///
/// G = [k_β² g_β δᵢⱼ + ∂ᵢ∂ⱼ(g_β − g_α)] / (4πρω²) with g_c = e^{−iωr/c}/r, Stokes's solution a
/// frequency at a time (Aki & Richards 2002, eq. 4.23, transformed). With φ = g_β − g_α that
/// is A δᵢⱼ + B γᵢγⱼ, A = [k_β² g_β + φ′/r] / (4πρω²) and B = [φ″ − φ′/r] / (4πρω²), whose
/// gradient is A′ γₗ δᵢⱼ + B′ γₗ γᵢγⱼ + B (δᵢₗγⱼ + δⱼₗγᵢ − 2γᵢγⱼγₗ)/r.
fn green(
    d: [f64; 3],
    w: f64,
    [alpha, beta]: [Complex; 2],
    rho: f64,
) -> ([[Complex; 3]; 3], [[[Complex; 3]; 3]; 3]) {
    let r = norm(d);
    let g = d.map(|x| x / r);
    let r2 = 1.0 / (r * r);
    // g_c and its first three derivatives along r: with p = iω/c + 1/r, g′ = −p g,
    // g″ = (p² + 1/r²) g and g‴ = −(p³ + 3p/r² + 2/r³) g.
    let wave = |c: Complex| -> [Complex; 4] {
        let ik = I.scale(w) / c;
        let p = ik + real(1.0 / r);
        let e = closed::exp(ZERO - ik.scale(r)).scale(1.0 / r);
        [
            e,
            ZERO - p * e,
            (p * p + real(r2)) * e,
            ZERO - (p * p * p + p.scale(3.0 * r2) + real(2.0 * r2 / r)) * e,
        ]
    };
    let (p, s) = (wave(alpha), wave(beta));
    let phi: [Complex; 4] = std::array::from_fn(|n| s[n] - p[n]);
    let k2 = real(w * w) / (beta * beta);
    let c = 1.0 / (4.0 * PI * rho * w * w);
    let a = (k2 * s[0] + phi[1].scale(1.0 / r)).scale(c);
    let b = (phi[2] - phi[1].scale(1.0 / r)).scale(c);
    let da = (k2 * s[1] + phi[2].scale(1.0 / r) - phi[1].scale(r2)).scale(c);
    let db = (phi[3] - phi[2].scale(1.0 / r) + phi[1].scale(r2)).scale(c);
    let delta = |i: usize, j: usize| if i == j { 1.0 } else { 0.0 };
    let mut tensor = [[ZERO; 3]; 3];
    let mut gradient = [[[ZERO; 3]; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            let gg = g[i] * g[j];
            tensor[i][j] = a.scale(delta(i, j)) + b.scale(gg);
            for l in 0..3 {
                let turn = (delta(i, l) * g[j] + delta(j, l) * g[i] - 2.0 * gg * g[l]) / r;
                gradient[i][j][l] =
                    da.scale(g[l] * delta(i, j)) + db.scale(g[l] * gg) + b.scale(turn);
            }
        }
    }
    (tensor, gradient)
}

/// What a unit relative change of vs at `place` adds to each shot's records, as spectra:
/// Born's scattered velocity at every tone, the wavelet's spectrum and the tone's weight
/// included, laid out (((shot · 3 + component) · receivers + receiver) · tones + tone), as the
/// grid takes the place's terms and, for a node, as a point scatterer takes all of them.
/// The scattered displacement is h³ Σᵢⱼ ∂ⱼGₙᵢ mᵢⱼ with the moment m = δλ θ δᵢⱼ +
/// δμ (∂ᵢuⱼ + ∂ⱼuᵢ) of the forward field u, ∂ⱼ along the offset from scatterer to receiver
/// (`super::response`, a frequency at a time).
fn scattered(
    place: &Place,
    space: &Space,
    shots: &[([f64; 3], usize)],
    receivers: &[[f64; 3]],
) -> (Vec<Complex>, Vec<Complex>) {
    let (nr, nt) = (receivers.len(), space.tones.len());
    let len = shots.len() * 3 * nr * nt;
    let mut grid = vec![ZERO; len];
    let mut point = if place.point.is_empty() {
        Vec::new()
    } else {
        vec![ZERO; len]
    };
    let out: Vec<[f64; 3]> = receivers.iter().map(|&x| sub(x, place.x)).collect();
    for (q, tone) in space.tones.iter().enumerate() {
        let w = tone.omega();
        let to: Vec<_> = out
            .iter()
            .map(|&d| green(d, w, tone.speeds, RHO).1)
            .collect();
        let [dl, dm] = tone.change;
        // The cell's volume, the force and its wavelet, and iω for the velocity.
        let scale = (I * tone.source).scale(w * H * H * H * FORCE);
        for (shot, &(xs, force)) in shots.iter().enumerate() {
            let from = green(sub(place.x, xs), w, tone.speeds, RHO).1;
            // ∂ₗuₖ of the forward field, per unit force.
            let e = |k: usize, l: usize| from[k][force][l];
            let theta = e(0, 0) + e(1, 1) + e(2, 2);
            for (r, g) in to.iter().enumerate() {
                for n in 0..3 {
                    let at = ((shot * 3 + n) * nr + r) * nt + q;
                    match place.kind {
                        Kind::Node => {
                            let mut sum = ZERO;
                            for i in 0..3 {
                                sum = sum + g[n][i][i] * (dl * theta + dm * e(i, i).scale(2.0));
                            }
                            grid[at] = scale * sum;
                            if !point.is_empty() {
                                for i in 0..3 {
                                    for j in 0..3 {
                                        if i != j {
                                            sum = sum + g[n][i][j] * dm * (e(i, j) + e(j, i));
                                        }
                                    }
                                }
                                point[at] = scale * sum;
                            }
                        }
                        Kind::Edge(i, j) => {
                            let moment = dm * (e(i, j) + e(j, i));
                            grid[at] = scale * (g[n][i][j] + g[n][j][i]) * moment;
                        }
                    }
                }
            }
        }
    }
    (grid, point)
}

fn add_scaled(to: &mut [Complex], from: &[Complex], by: f64) {
    for (a, b) in to.iter_mut().zip(from) {
        *a = *a + b.scale(by);
    }
}

/// `super::jacobian` in the medium `space`: the Jacobian for the coarse hats at the survey's
/// sample times, as the grid samples the model and as point values at the nodes, and Jᵀ`data`
/// at each box node.
fn jacobian(s: &Survey, space: &Space, data: Option<&[f64]>) -> Jacobian {
    let (shots, rec) = (sources(), receivers());
    let (nt, ns) = (space.tones.len(), s.times.len());
    let traces = shots.len() * 3 * rec.len();
    let phases = space.phases(&s.times);
    // The data's spectra, trace by trace, laid out as `scattered` lays a place's out.
    let data: Option<Vec<Complex>> = data.map(|d| {
        d.par_chunks_exact(ns)
            .flat_map_iter(|trace| heard(trace, &phases))
            .collect()
    });
    let all = places(centre(), REACH, &hats);
    let threads = rayon::current_num_threads();
    let parts: Vec<(Vec<Complex>, Vec<Complex>, Vec<f64>)> = (0..threads)
        .into_par_iter()
        .map(|t| {
            let mut grid = vec![ZERO; K * traces * nt];
            let mut point = vec![ZERO; K * traces * nt];
            let mut at_nodes = vec![0.0; BN * BN * BN];
            for place in all.iter().skip(t).step_by(threads) {
                if place.grid.is_empty() && place.nodes.is_empty() {
                    continue;
                }
                let (g, p) = scattered(place, space, &shots, &rec);
                let column = |k: usize| k * traces * nt..(k + 1) * traces * nt;
                for &(k, w) in &place.grid {
                    add_scaled(&mut grid[column(k)], &g, w);
                }
                for &(k, w) in &place.point {
                    add_scaled(&mut point[column(k)], &p, w);
                }
                if let Some(d) = &data {
                    let dot: f64 = g.iter().zip(d).map(|(&a, &b)| (a * b).re).sum();
                    for &(q, w) in &place.nodes {
                        at_nodes[q] += w * dot;
                    }
                }
            }
            (grid, point, at_nodes)
        })
        .collect();
    let mut grid = vec![ZERO; K * traces * nt];
    let mut point = vec![ZERO; K * traces * nt];
    let mut at_nodes = vec![0.0; BN * BN * BN];
    for (g, p, n) in parts {
        add_scaled(&mut grid, &g, 1.0);
        add_scaled(&mut point, &p, 1.0);
        at_nodes.iter_mut().zip(n).for_each(|(a, b)| *a += b);
    }
    let in_time = |spectra: &[Complex]| -> Vec<f64> {
        spectra
            .par_chunks_exact(nt)
            .flat_map_iter(|trace| summed(trace, &phases, ns))
            .collect()
    };
    Jacobian {
        rows: traces * ns,
        grid: in_time(&grid),
        point: in_time(&point),
        nodal: at_nodes,
    }
}

/// The start's traces in the medium `space`, every shot's end to end as `flatten` lays a
/// record out: Stokes's solution with that medium's speeds, summed over frequency.
fn direct(s: &Survey, space: &Space) -> Vec<f64> {
    let phases = space.phases(&s.times);
    let rec = receivers();
    let mut out = Vec::new();
    for (xs, force) in sources() {
        for n in 0..3 {
            for &xr in &rec {
                let spectra: Vec<Complex> = space
                    .tones
                    .iter()
                    .map(|tone| {
                        let w = tone.omega();
                        let g = green(sub(xr, xs), w, tone.speeds, RHO).0[n][force];
                        (I * tone.source * g).scale(w * FORCE)
                    })
                    .collect();
                out.extend(summed(&spectra, &phases, s.times.len()));
            }
        }
    }
    out
}

/// The Green's tensor at complex speeds against the point force's velocity of
/// `common::attenuating`, written from Stokes's solution another way, and its gradient
/// against differences of the tensor.
#[test]
fn the_greens_tensor_is_stokes_solution_at_complex_speeds() {
    let mechanisms = Mechanisms::new(3, BAND, F0).unwrap();
    let medium = closed::Medium::new(mechanisms, 1.8e-3, [VP, VS, RHO], [QP, QS]);
    let largest = |x: &[Complex]| x.iter().fold(0.0f64, |m, c| m.max(c.abs()));
    let (mut worst, mut worst_gradient) = (0.0f64, 0.0f64);
    for f in [0.3, 3.0, 10.0, 28.0, 55.0] {
        let (w, speeds) = (2.0 * PI * f, medium.speeds(f));
        for d in [
            [200.0, 0.0, 0.0],
            [0.0, -165.0, 0.0],
            [90.0, -120.0, 150.0],
            [60.0, 60.0, 60.0],
        ] {
            let (g, dg) = green(d, w, speeds, RHO);
            let v = medium.force(d, f);
            let off: Vec<Complex> = (0..3).map(|i| (I * g[i][0]).scale(w) - v[i]).collect();
            worst = worst.max(largest(&off) / largest(&v));
            // Symmetric in its indices, as reciprocity has it.
            for i in 0..3 {
                for j in 0..3 {
                    assert_eq!(g[i][j], g[j][i]);
                }
            }
            let h = 2e-3;
            let (mut off, mut all) = (Vec::new(), Vec::new());
            for l in 0..3 {
                let moved = |sign: f64| {
                    let mut x = d;
                    x[l] += sign * h;
                    green(x, w, speeds, RHO).0
                };
                let (up, down) = (moved(1.0), moved(-1.0));
                for i in 0..3 {
                    for j in 0..3 {
                        let slope = (up[i][j] - down[i][j]).scale(0.5 / h);
                        off.push(dg[i][j][l] - slope);
                        all.push(dg[i][j][l]);
                    }
                }
            }
            worst_gradient = worst_gradient.max(largest(&off) / largest(&all));
        }
    }
    println!(
        "the Green's tensor against the force's velocity {worst:.1e}; its gradient against \
         differences {worst_gradient:.1e}"
    );
    assert!(worst < 1e-10, "{worst:e}");
    assert!(worst_gradient < 1e-6, "{worst_gradient:e}");
}

/// A node's change of vs moves the moduli as the solver's chain rule has it
/// (`Mechanisms::sensitivity`: the unrelaxed bulk modulus and its 1/Q, by vs²), which the
/// differences here don't use; the shear modulus by twice itself; and without loss both by
/// the elastic amounts.
#[test]
fn a_nodes_speed_moves_the_moduli_as_the_chain_rule_has_it() {
    let mechanisms = Mechanisms::new(3, BAND, F0).unwrap();
    let dt = 1.8e-3;
    let medium = lossy(&mechanisms, dt);
    let (lp, ls) = (1.0 / QP, 1.0 / QS);
    let u = mechanisms.unrelaxed(VP, VS, lp, ls);
    let chain = mechanisms.sensitivity(VP, VS, lp, ls);
    assert!(u.bulk > 0.0, "the bulk modulus is held lossless");
    let mut worst = [0.0f64; 3];
    for f in [0.5, 2.0, 10.0, 30.0, 60.0] {
        let met = vibe_rations::attenuation::stepped_frequency(f, dt, true);
        let ([_, beta], [dl, dmu]) = medium(f);
        let mu = (beta * beta).scale(RHO);
        worst[0] = worst[0].max((dmu - mu.scale(2.0)).abs() / mu.abs());
        // d/d ln vs = 2 vs² d/d(vs²): κ(ω) = κ_U m(s, ω), both κ_U and s moving.
        let kappa = u.vp * u.vp - 4.0 / 3.0 * u.vs * u.vs;
        let by = 2.0 * VS * VS * RHO;
        let dk = mechanisms.modulus(u.bulk, met).scale(by * chain.bulk[1])
            + mechanisms
                .modulus_slope(u.bulk, met)
                .scale(by * kappa * chain.bulk_loss[1]);
        let expected = dk - dmu.scale(2.0 / 3.0);
        worst[1] = worst[1].max((dl - expected).abs() / expected.abs());
        let (_, [el, em]) = elastic(f);
        worst[2] = worst[2].max(((dl - el).abs() / el.abs()).max((dmu - em).abs() / em.abs()));
    }
    println!(
        "a node's vs: δμ against 2μ {:.1e}, δλ against the chain rule's {:.1e}; from the \
         elastic amounts {:.1}%",
        worst[0],
        worst[1],
        100.0 * worst[2]
    );
    assert!(worst[0] < 1e-9 && worst[1] < 1e-8, "{worst:?}");
    assert!(worst[2] > 0.01, "nothing attenuates");
}

/// Born's response summed over frequency with real speeds against the elastic study's, which
/// convolves Stokes's solution in time (`super::response`): a node, as the grid takes it and
/// as a point scatterer, and the twelve shear positions around it, at every receiver. The
/// elastic study's wavelet is centred at 0.12 s and this one's at 0.16 s, so the sums are
/// taken 0.04 s later.
#[test]
fn the_sums_over_frequency_give_borns_response_in_time() {
    let times: Vec<f64> = (0..340).map(|j| (j as f64 + 0.5) * 2e-3).collect();
    let later: Vec<f64> = times.iter().map(|t| t + DELAY - super::T0).collect();
    let space = Space::new(*later.last().unwrap(), elastic);
    let phases = space.phases(&later);
    let rec = receivers();
    let (xs, force) = sources()[0];
    let at = [
        centre()[0] + 2.0 * H,
        centre()[1] - 3.0 * H,
        centre()[2] + H,
    ];
    let hat = |b: [i64; 3]| {
        if b == [0; 3] {
            vec![(0, 1.0)]
        } else {
            Vec::new()
        }
    };
    let (mut worst, mut worst_point) = (0.0f64, 0.0f64);
    let mut places_checked = 0;
    for place in places(at, 0, &hat) {
        if place.grid.is_empty() {
            continue;
        }
        places_checked += 1;
        let (grid, point) = super::response(&place, xs, force, &rec, &times);
        let (g, p) = scattered(&place, &space, &[(xs, force)], &rec);
        let in_time = |spectra: &[Complex]| -> Vec<f64> {
            spectra
                .chunks_exact(space.tones.len())
                .flat_map(|trace| summed(trace, &phases, later.len()))
                .collect()
        };
        worst = worst.max(relative(&in_time(&g), &grid));
        if !point.is_empty() {
            worst_point = worst_point.max(relative(&in_time(&p), &point));
        }
    }
    println!(
        "{places_checked} places: the sums over frequency against Stokes's solution in time \
         {worst:.1e}; as a point scatterer {worst_point:.1e}"
    );
    assert_eq!(places_checked, 13);
    assert!(worst < 1e-5 && worst_point < 1e-5 && worst_point > 0.0);
}

/// The start's traces, the loss's share of Born's data and of JᵀJ, and the elastic study's
/// `born_and_gauss_newton` in the medium that attenuates.
#[test]
#[ignore = "a study, not a check: run with `cargo test --release --test analytic_inversion -- --ignored`"]
fn scattering_and_one_step() {
    let twin = twin(0);
    let (space, without) = (twin.lossy_space(), twin.elastic_space());
    let s = &twin.lossy;
    let rec = Record::new("");
    survey_facts(&twin, &space, rec);
    println!(
        "Qp {QP}, Qs {QS}: {} mechanisms over {BAND:?} Hz, the speeds those at {F0} Hz; dt \
         {:.4} ms, {} tones to {F_MAX} Hz",
        twin.mechanisms.count(),
        1e3 * twin.dt,
        space.tones.len()
    );
    for (name, survey, medium) in [
        ("with Q", &twin.lossy, &space),
        ("without", &twin.elastic, &without),
    ] {
        let run = flatten(&survey.record(&survey.start));
        let exact = direct(survey, medium);
        println!(
            "  the start's traces {name}: {} from Stokes's solution at that medium's speeds",
            pc(relative(&run, &exact))
        );
        if name == "with Q" {
            let lost = direct(survey, &without);
            println!(
                "    and {} from the solution without loss (norm {} of its)",
                pc(relative(&run, &lost)),
                pc(norm2(&run) / norm2(&lost))
            );
            rec.percent("start", relative(&run, &exact));
            rec.percent("start_lost", relative(&run, &lost));
            rec.percent("start_norm", norm2(&run) / norm2(&lost));
        }
    }
    // What the loss does to the scattered waves and to what the data determine.
    let t = Instant::now();
    let j = jacobian(s, &space, None);
    let j0 = jacobian(&twin.elastic, &without, None);
    println!("J with Q and without in {:.0} s", t.elapsed().as_secs_f64());
    let truth = truth_coefficients(1.0);
    let (born, born0) = (
        apply(&j.grid, j.rows, &truth),
        apply(&j0.grid, j0.rows, &truth),
    );
    println!(
        "Born's data for the truth with Q: norm {} of those without, {} from them (cosine \
         {:.5})",
        pc(norm2(&born) / norm2(&born0)),
        pc(relative(&born, &born0)),
        cosine(&born, &born0)
    );
    let (eigen, eigen0) = (
        normal_eigen(&j.grid, j.rows),
        normal_eigen(&j0.grid, j0.rows),
    );
    println!(
        "JᵀJ's eigenvalues with Q over those without: largest {:.3}, median {:.3}, smallest \
         {:.3}; conditions {:.2e} and {:.2e}",
        eigen.values[0] / eigen0.values[0],
        eigen.values[K / 2] / eigen0.values[K / 2],
        eigen.values[K - 1] / eigen0.values[K - 1],
        eigen.values[0] / eigen.values[K - 1],
        eigen0.values[0] / eigen0.values[K - 1]
    );
    rec.percent("born_norm", norm2(&born) / norm2(&born0));
    rec.percent("born_apart", relative(&born, &born0));
    rec.value("born_cosine", cosine(&born, &born0));
    // JᵀJ's eigenvalues with Q and without, each over the largest without, and their ratio.
    let index: Vec<f64> = (1..=K).map(|k| k as f64).collect();
    let scaled = |v: &[f64]| -> Vec<f64> { v.iter().map(|l| l / eigen0.values[0]).collect() };
    let ratio: Vec<f64> = eigen
        .values
        .iter()
        .zip(&eigen0.values)
        .map(|(a, b)| a / b)
        .collect();
    rec.curves(
        "eigenvalues",
        &[
            ("index", &index),
            ("with_q", &scaled(&eigen.values)),
            ("without", &scaled(&eigen0.values)),
            ("ratio", &ratio),
        ],
    );
    for r in &ratio {
        rec.range("eigen_ratio", *r);
    }
    rec.value("eigen_ratio_largest", ratio[0]);
    rec.value("eigen_ratio_median", ratio[K / 2]);
    rec.value("condition_without", eigen0.values[0] / eigen0.values[K - 1]);
    scattering(s, &|s, d| jacobian(s, &space, d), rec);
}

/// What the report says of the survey, from the code: the grid, the medium, the record and
/// the sums over frequency.
fn survey_facts(twin: &Twin, space: &Space, rec: Record) {
    let g = twin.lossy.start.grid;
    rec.value("nodes", g.n[0]);
    rec.value("spacing", H);
    rec.value("layers", PML);
    rec.value("sources", sources().len());
    rec.value("receivers", receivers().len());
    rec.value("unknowns", K);
    rec.value("lattice", COARSE);
    rec.value("sigma", SIGMA);
    rec.value("change_percent", 100.0 * EPS);
    rec.value("iterations", ITERATIONS);
    rec.value("qp", QP);
    rec.value("qs", QS);
    rec.value("mechanisms", twin.mechanisms.count());
    rec.value("band_low", BAND[0]);
    rec.value("band_high", BAND[1]);
    rec.value("frequency", F0);
    rec.value("delay", DELAY);
    rec.value("record", RECORD);
    rec.value("dt_ms", 1e3 * twin.dt);
    rec.value("tones", space.tones.len());
    rec.value("highest_tone", F_MAX);
    // The bulk modulus's 1/Q at the start, which Qp = 2 Qs would bring to a third of this.
    let (a, b) = (VP * VP, 4.0 / 3.0 * VS * VS);
    rec.value("bulk_loss", (a / QP - b / QS) / (a - b));
}

/// The elastic study's `lbfgs_against_gauss_newton` in the medium that attenuates, its
/// quality factors held at the truth's.
#[test]
#[ignore = "a study, not a check: run with `cargo test --release --test analytic_inversion -- --ignored`"]
fn iterations_against_one_step() {
    let twin = twin(ITERATIONS);
    let space = twin.lossy_space();
    iterations(
        &twin.lossy,
        &|s, d| jacobian(s, &space, d),
        None,
        Record::new(""),
    );
}

/// The data of the medium that attenuates, inverted by a medium that loses nothing: what
/// Gauss–Newton with the elastic J makes of the closed forms' data and of the solver's, and
/// the elastic study's iterations against the solver's.
#[test]
#[ignore = "a study, not a check: run with `cargo test --release --test analytic_inversion -- --ignored`"]
fn an_elastic_model_of_data_that_attenuate() {
    let twin = twin(ITERATIONS);
    let (space, without) = (twin.lossy_space(), twin.elastic_space());
    let truth = truth_coefficients(EPS);
    let truth_nodal = nodal(&truth);
    let observed = twin.lossy.record(&model_of(&twin.lossy, &truth));
    let start = flatten(&twin.elastic.record(&twin.elastic.start));
    let delta: Vec<f64> = flatten(&observed)
        .iter()
        .zip(&start)
        .map(|(a, b)| a - b)
        .collect();
    // Theory's residual: the direct waves' loss and Born's scattered waves with Q.
    let j = jacobian(&twin.lossy, &space, None);
    let j0 = jacobian(&twin.elastic, &without, None);
    let born = apply(&j.grid, j.rows, &truth);
    let lost: Vec<f64> = direct(&twin.lossy, &space)
        .iter()
        .zip(direct(&twin.elastic, &without))
        .map(|(a, b)| a - b)
        .collect();
    let expected: Vec<f64> = lost.iter().zip(&born).map(|(a, b)| a + b).collect();
    // The report's names for this case start with `mismatch_`.
    let rec = Record::new("mismatch_");
    rec.percent("residual", norm2(&delta) / norm2(&start));
    rec.percent("direct", norm2(&lost) / norm2(&start));
    rec.percent("scattered", norm2(&born) / norm2(&start));
    rec.value("direct_over_scattered", norm2(&lost) / norm2(&born));
    rec.percent("closed", relative(&expected, &delta));
    println!(
        "The residual of the elastic start: {} of its traces' norm; the direct waves' loss \
         alone {}, Born's scattered waves {}; the closed forms' residual against the \
         solver's {}",
        pc(norm2(&delta) / norm2(&start)),
        pc(norm2(&lost) / norm2(&start)),
        pc(norm2(&born) / norm2(&start)),
        pc(relative(&expected, &delta))
    );
    let eigen = normal_eigen(&j0.grid, j0.rows);
    println!(
        "Gauss–Newton with the elastic J, by damping: error and cosine for the closed forms' \
         residual, for the solver's, and the two models apart; the loss's share alone"
    );
    for mu in DAMPING {
        let solve = |d: &[f64]| eigen.solve(&transpose_apply(&j0.grid, j0.rows, d), mu);
        let (theory, solver, phantom) = (solve(&expected), solve(&delta), solve(&lost));
        let (e, cos) = score(&nodal(&theory), &truth_nodal);
        let (e_solver, cos_solver) = score(&nodal(&solver), &truth_nodal);
        let peak = |c: &[f64]| nodal(c).iter().fold(0.0f64, |m, v| m.max(v.abs()));
        println!(
            "  {mu:>6.0e}: {} {cos:+.5} | {} {cos_solver:+.5} | {} | the loss alone: norm {} \
             of the truth's, largest change {}",
            pc(e),
            pc(e_solver),
            pc(relative(&nodal(&theory), &nodal(&solver))),
            pc(norm2(&nodal(&phantom)) / norm2(&truth_nodal)),
            pc(peak(&phantom))
        );
        let apart = relative(&nodal(&theory), &nodal(&solver));
        rec.row(
            "gauss_newton",
            &[
                ("damping", mu.into()),
                ("theory", e.into()),
                ("theory_cosine", cos.into()),
                ("solver", e_solver.into()),
                ("solver_cosine", cos_solver.into()),
                ("apart", apart.into()),
                ("largest", peak(&theory).into()),
            ],
        );
        rec.range("step_times", e);
        rec.report.worst("mismatch_apart_percent", 100.0 * apart);
        if mu == 0.0 {
            rec.percent("largest", peak(&theory));
        }
    }
    println!();
    iterations(
        &twin.elastic,
        &|s, d| jacobian(s, &without, d),
        Some(observed),
        rec,
    );
}

/// The elastic study's `gauss_newton_products_against_born` in the medium that attenuates.
#[test]
#[ignore]
fn products_against_born() {
    let twin = twin(1);
    let space = twin.lossy_space();
    products(&twin.lossy, &|s, d| jacobian(s, &space, d), Record::new(""));
}

/// The same survey without loss, stepped by the operator of the medium that attenuates: what
/// the report sets that medium beside. The Jacobian is the same sums over frequency with real
/// speeds, which `the_sums_over_frequency_give_borns_response_in_time` ties to the elastic
/// study's.
mod lossless {
    use super::*;

    #[test]
    #[ignore = "a study, not a check: run with `cargo test --release --test analytic_inversion -- --ignored`"]
    fn scattering_and_one_step() {
        let twin = twin(0);
        let space = twin.elastic_space();
        let s = &twin.elastic;
        let rec = Record::new("");
        let run = flatten(&s.record(&s.start));
        let exact = direct(s, &space);
        println!(
            "the start's traces without loss: {} from Stokes's solution",
            pc(relative(&run, &exact))
        );
        rec.percent("start", relative(&run, &exact));
        scattering(s, &|s, d| jacobian(s, &space, d), rec);
    }

    #[test]
    #[ignore = "a study, not a check: run with `cargo test --release --test analytic_inversion -- --ignored`"]
    fn iterations_against_one_step() {
        let twin = twin(ITERATIONS);
        let space = twin.elastic_space();
        iterations(
            &twin.elastic,
            &|s, d| jacobian(s, &space, d),
            None,
            Record::new(""),
        );
    }

    #[test]
    #[ignore]
    fn products_against_born() {
        let twin = twin(1);
        let space = twin.elastic_space();
        products(
            &twin.elastic,
            &|s, d| jacobian(s, &space, d),
            Record::new(""),
        );
    }
}
