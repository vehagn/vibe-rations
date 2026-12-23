//! Whether the Hessian's error bars cover the errors they claim to: a calibration of
//! `studies/hessian_posterior.rs`'s posterior on its disk (`just posterior-calibration
//! <case>`; the research log's "Calibrating the Hessian's error bars").
//!
//! That study's posterior, C = σ² L (σ² c LᵀGL + I)⁻¹ Lᵀ, claims each unknown's error has a
//! standard deviation, for noise of rms η times each component's in the data's band. It was
//! never tested against errors: its data held no noise, its `_drawn` cases set an L-BFGS
//! model with no prior, 200 iterations from noise-free data, against error bars for noise it
//! never drew. Here each draw is the experiment the posterior describes, repeated:
//!
//! 1. a truth x = σ L z drawn from the prior itself (σ = 0.04, as `_drawn`'s), z white and
//!    seeded by the draw alone;
//! 2. its traces, on the inversion's grid or (`_fine`) on one of half the spacing, sampled at
//!    the inversion's times, with noise added: Gaussian, white below the band's top (25 Hz)
//!    and nothing above it (a wall in the frequency domain, so that a trace's noise has the
//!    2BT independent values the posterior counts), each trace's seeded by the draw, shot,
//!    component and receiver alone, its rms per sample η times the start's traces' rms over
//!    the whole survey: one level, fixed before any data are seen. The misfit is then the
//!    plain L2 one (`balance = false`) and c = 2BT/(S s²) for s that rms and S samples a
//!    trace. Not the balanced misfit of `studies/hessian_posterior.rs`, whose noise is η
//!    times each component's rms in each shot of the observed traces: that noise depends
//!    on the truth, wildly where a component is weak (a vertical force's vx along the line
//!    of receivers through it is nearly all the target's own scattering, so a draw's weight
//!    for it was half the start's to a fifth of it), and no posterior made once holds it;
//! 3. the posterior's mean, the minimum of Φ(z) = c χ(σ L z) + ½‖z‖², by L-BFGS in the
//!    whitened unknowns with the approximation's inverse (σ²c Â + I)⁻¹ as its first inverse
//!    Hessian, until the Newton decrement ∇Φᵀ(σ²c Â + I)⁻¹∇Φ is below `DECREMENT`. Not an
//!    L-BFGS model without the prior: the posterior is about this minimum, and an inversion
//!    stopped elsewhere has errors of its own that no posterior holds;
//! 4. its error against the claim, two ways. Along each eigenvector u_i of the
//!    approximation Â = U diag(μ) Uᵀ ≈ LᵀGL, t_i = u_iᵀ(z_MAP − z) √(1 + σ²c μ_i) is a standard
//!    normal number, independent of the others, if the error bars are right: its mean square
//!    by the data's share of the direction, σ²cμ/(1 + σ²cμ), says where they are not. And at
//!    each free node the error over the posterior's standard deviation there, whose share
//!    within 1 and 2 should be 68.3% and 95.4%, from directions the approximation missed
//!    too (which it counts as unresolved, so that the error bars err large there).
//!
//! The approximation is the start's, the homogeneous model's (the prior's mean): one for every
//! draw, level and grid, as the start's Gauss–Newton Hessian, the plain misfit's, depends on
//! neither the truth nor the noise. The eigenpairs are kept in
//! `out/posterior-calibration/start-<survey>-r<cap>/` and read back by every case.
//!
//! On the same grid as the inversion (the inverse crime) the misfit at the truth is the
//! noise's alone, c·2χ = N exactly; on the finer grid c·2χ − N is the coarse grid's
//! modelling error in units of the noise's variance (`truth_excess`), which the posterior
//! doesn't hold.
//!
//! The cases are `<survey>_<η%>` and `<survey>_<η%>_fine`, for the surveys `top` and
//! `edges`: `top_30`, `top_10`, `top_3`, their `_fine` twins, `edges_30` and the rest. A
//! `_map` case (`top_3_map`, `edges_10_map`) also judges each draw against the posterior
//! linearised at its own mean, as a Laplace approximation is made (`MEAN_RANK` products more
//! a draw, kept in `mean-<k>/`, the t_i in `tm-<k>.csv`), to tell the start's linearisation
//! from the rest.
//! `CALIBRATION_DRAWS` (default 8) and `CALIBRATION_FIRST` (default 0) choose the draws, so
//! machines can share a case; each draw writes `draw-<k>.json` and `t-<k>.csv` into
//! `out/posterior-calibration/<case>/`, and `summary.json` pools every draw the directory
//! holds (`just posterior-calibration summarise_again`, with `CALIBRATION_CASE`, pools again).
//! `POSTERIOR_RANK` caps the approximation (768 for edges, 384 for top), `POSTERIOR_DEVICE`
//! steps the runs on a GPU, as for `studies/hessian_posterior.rs`.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use rayon::prelude::*;
use serde_json::json;
use vibe_rations::config::{Config, Parameter};
use vibe_rations::fft::Fft;
use vibe_rations::inversion::{Inversion, Observed, shared_operator};
use vibe_rations::model::Model;
use vibe_rations::npy;
use vibe_rations::simulation::Simulation;

mod posterior;
use posterior::*;

// The disk's survey, as `studies/hessian_posterior.rs` sets it up.
const H: f64 = 10.0;
const LAYERS: usize = 20;
/// Interior nodes along each side, outside the layers.
const INSIDE: usize = 121;
const CENTRE: f64 = (LAYERS + INSIDE / 2) as f64 * H;
const RADIUS: f64 = 100.0;
/// Sources and receivers lie this far inside the layers.
const CLEAR: f64 = 50.0;
const FREE_RADIUS: f64 = 400.0;
const TARGET_RADIUS: f64 = 200.0;
const BACKGROUND: [f64; 3] = [3000.0, 1732.0, 2500.0];
/// The disk's contrast, which sets the operator (time step and band) every draw shares.
const CONTRAST: f64 = 0.2;
const DURATION: f64 = 1.1;
const ACROSS: usize = 56;
const DOWN: usize = 54;
const SMOOTHING: f64 = 80.0;
/// The data's band, to 2.5 f₀.
const BAND: f64 = 25.0;

/// The prior's standard deviation, as `_drawn`'s: a draw stays within the disk's operator.
const PRIOR_STD: f64 = 0.04;
/// The level the approximation is asked to hold to, as in `studies/hessian_posterior.rs`.
const STOP_NOISE: f64 = 0.03;
const DRAWS: usize = 8;
/// The posterior's mean is reached when the Newton decrement falls below this: it is the sum
/// over every direction of the squared distance from the minimum in units of the posterior's
/// standard deviation there, so 1 spread over hundreds of directions moves a t_i by a few
/// hundredths. Single-precision wavefields hold it near 0.3 at best.
const DECREMENT: f64 = 1.0;
const MAP_ITERATIONS: usize = 60;
const PAIRS: usize = 30;
/// A draw whose vp/vs falls below this anywhere is set aside, as λ ≥ 0 needs √2.
const LEAST_RATIO: f32 = 1.45;
/// The products an approximation at the posterior's mean may take (`_map` cases), a third
/// of the start's: at 3% the start's first 105 directions are those the data hold more than
/// half of, and the first 55 those they hold nine tenths of, where the start's error bars
/// came out too narrow.
const MEAN_RANK: usize = 128;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Survey {
    Edges,
    Top,
}

impl Survey {
    fn name(self) -> &'static str {
        match self {
            Survey::Edges => "edges",
            Survey::Top => "top",
        }
    }
}

fn receivers(survey: Survey) -> usize {
    match survey {
        Survey::Top => ACROSS,
        Survey::Edges => 2 * ACROSS + 2 * DOWN,
    }
}

fn max_rank(survey: Survey) -> usize {
    if let Some(r) = env("POSTERIOR_RANK") {
        return r;
    }
    match survey {
        Survey::Edges => 768,
        Survey::Top => 384,
    }
}

fn env(name: &str) -> Option<usize> {
    std::env::var(name).ok().and_then(|v| v.parse().ok())
}

/// The lines as (fixed coordinate's axis, its value): z = top, z = bottom, x = left, x = right.
fn sides(survey: Survey) -> Vec<(usize, f64)> {
    let (near, far) = (
        LAYERS as f64 * H + CLEAR,
        (LAYERS + INSIDE - 1) as f64 * H - CLEAR,
    );
    match survey {
        Survey::Top => vec![(2, near)],
        Survey::Edges => vec![(2, near), (2, far), (0, near), (0, far)],
    }
}

/// The configuration of `studies/hessian_posterior.rs`, on its grid (`refine` 1) or on one
/// `refine` times finer over the same ground, layers as wide in metres, the same sources and
/// receivers: the homogeneous start, or with `contrast` the disk that sets the operator.
fn config(survey: Survey, refine: usize, contrast: Option<f64>) -> String {
    let h = H / refine as f64;
    let points = (INSIDE - 1) * refine + 1 + 2 * LAYERS * refine;
    let layers = LAYERS * refine;
    let (near, far) = (
        LAYERS as f64 * H + CLEAR,
        (LAYERS + INSIDE - 1) as f64 * H - CLEAR,
    );
    let [vp, vs, rho] = BACKGROUND;
    let mut s = format!(
        r#"
        [grid]
        points = [{points}, 1, {points}]
        spacing = {h}
        [time]
        duration = {DURATION}
        [boundary]
        pml_width = {layers}
        free_surface = false
        [[model.layer]]
        top = 0.0
        vp = {vp}
        vs = {vs}
        rho = {rho}
        "#
    );
    if let Some(c) = contrast {
        s += &format!(
            "[[model.sphere]]\ncenter = [{CENTRE}, 0.0, {CENTRE}]\nradius = {RADIUS}\n\
             vp = {}\nvs = {}\nrho = {rho}\n",
            vp * (1.0 + c),
            vs * (1.0 - c)
        );
    }
    let per_side = 8;
    let span = far - near;
    for (axis, at) in sides(survey) {
        for i in 0..per_side {
            let along = near + span * (i as f64 + 0.5) / per_side as f64;
            let along = (along / H).round() * H;
            let [x, z] = if axis == 2 { [along, at] } else { [at, along] };
            let force = if i % 2 == 0 {
                "[0.0, 0.0, 1e9]"
            } else {
                "[1e9, 0.0, 0.0]"
            };
            s += &format!(
                "[[source]]\nposition = [{x}, 0.0, {z}]\nforce = {force}\n\
                 wavelet = {{ kind = \"ricker\", frequency = 10.0 }}\n"
            );
        }
    }
    s += "[receivers]\ncomponents = [\"vx\", \"vz\"]\n";
    for (axis, at) in sides(survey) {
        let (from, to, count) = if axis == 2 {
            (near, far, ACROSS)
        } else {
            (near + 20.0, far - 20.0, DOWN)
        };
        let ([x0, z0], [x1, z1]) = if axis == 2 {
            ([from, at], [to, at])
        } else {
            ([at, from], [at, to])
        };
        s += &format!(
            "[[receivers.line]]\nfrom = [{x0}, 0.0, {z0}]\nto = [{x1}, 0.0, {z1}]\ncount = {count}\n"
        );
    }
    s += r#"
        [inversion]
        observed = "unused"
        parameters = ["vp", "vs", "rho"]
        iterations = 1
        max_step = 0.25
        reconstruct = false
        balance = false
        "#;
    s
}

/// Interior node `n`'s distance from the disk's centre.
fn distance(model: &Model, n: usize) -> f64 {
    let g = model.grid;
    let nx = g.n[0];
    let p = g.position([n % nx, 0, n / nx]);
    ((p[0] - CENTRE).powi(2) + (p[2] - CENTRE).powi(2)).sqrt()
}

const PARAMETERS: [Parameter; 3] = [Parameter::Vp, Parameter::Vs, Parameter::Rho];

/// A stream's seed from its parts: SplitMix64's finaliser over each in turn.
fn stream(parts: &[u64]) -> u64 {
    let mut h = 0x243f_6a88_85a3_08d3u64;
    for &p in parts {
        h ^= p;
        h = h.wrapping_add(0x9e37_79b9_7f4a_7c15);
        h = (h ^ (h >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        h = (h ^ (h >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        h ^= h >> 31;
    }
    h
}

/// The inversion's set-up: its configuration (operator pinned), the start, the prior on the
/// free nodes and the finer grid's configuration if the data come from it.
struct Survey2 {
    survey: Survey,
    start_cfg: Config,
    fine_cfg: Option<Config>,
    start: Model,
    free: Vec<usize>,
    prior: Prior,
    /// Samples a trace and their interval (s).
    samples: usize,
    interval: f64,
    /// The start's noise-free traces' rms over every shot, component and receiver: the
    /// unit of the noise's level.
    rms: f64,
}

fn survey_setup(survey: Survey, fine: bool) -> Survey2 {
    let base = Path::new(".");
    let mut start_cfg = Config::from_toml(&config(survey, 1, None)).unwrap();
    let disk_cfg = Config::from_toml(&config(survey, 1, Some(CONTRAST))).unwrap();
    let op = shared_operator(&start_cfg, &disk_cfg, base).unwrap();
    start_cfg.time.dt = Some(op.dt);
    start_cfg.boundary.pml_vp_max = Some(op.pml_vp_max);
    start_cfg.scheme.optimised_for = op.optimised_for;
    let fine_cfg = fine.then(|| {
        let mut f = Config::from_toml(&config(survey, 2, None)).unwrap();
        let disk = Config::from_toml(&config(survey, 2, Some(CONTRAST))).unwrap();
        let own = shared_operator(&f, &disk, base).unwrap();
        assert!(
            op.dt / 2.0 <= own.dt * (1.0 + 1e-9),
            "half the coarse time step {} is beyond the fine grid's {}",
            op.dt / 2.0,
            own.dt
        );
        f.time.dt = Some(op.dt / 2.0);
        f.boundary.pml_vp_max = Some(op.pml_vp_max);
        f.scheme.optimised_for = own.optimised_for;
        f
    });
    let grid = Simulation::grid(&start_cfg).unwrap();
    let start = Model::from_config(grid, &start_cfg.model, base).unwrap();
    let (nx, nz) = (grid.n[0], grid.n[2]);
    let free: Vec<usize> = (0..nx * nz)
        .filter(|&n| distance(&start, n) <= FREE_RADIUS)
        .collect();
    let prior = Prior::new(nx, nz, free.clone(), H, SMOOTHING);
    let mut s = Survey2 {
        survey,
        start_cfg,
        fine_cfg,
        start,
        free,
        prior,
        samples: 0,
        interval: 0.0,
        rms: 0.0,
    };
    let probe = Simulation::with_model(&s.start_cfg.shot(0).unwrap(), s.start.clone()).unwrap();
    (s.samples, s.interval) = (probe.receivers.samples, probe.info.sample_interval);
    drop(probe);
    let clean = s.coarse_traces(&vec![0.0; 3 * s.free.len()]);
    let values: usize = clean.iter().flatten().map(Vec::len).sum();
    s.rms = (energies(&clean).iter().sum::<f64>() / values as f64).sqrt();
    println!(
        "{} survey: Δt {:.4e} s, {} samples a trace, rms {:.4e} m/s, {} free nodes, {} white \
         values{}",
        survey.name(),
        op.dt,
        s.samples,
        s.rms,
        s.free.len(),
        s.prior.len(),
        if fine { ", data on a 5 m grid" } else { "" }
    );
    s
}

impl Survey2 {
    fn shots(&self) -> usize {
        self.start_cfg.sources.len()
    }

    /// An inversion of `observed`, free inside `FREE_RADIUS`, as the posterior's study holds it.
    fn inversion(&self, observed: Vec<Observed>) -> Inversion {
        let settings = self.start_cfg.inversion.clone().unwrap();
        let mut inversion = Inversion::new(
            &self.start_cfg,
            self.start.clone(),
            observed,
            &settings,
            compute(),
        )
        .unwrap();
        let s = self.start.clone();
        inversion.hold(|n| distance(&s, n) <= FREE_RADIUS).unwrap();
        let free = inversion.free();
        for (p, (q, nodes)) in PARAMETERS.iter().zip(free) {
            assert!(p == q && *nodes == self.free, "the free nodes differ");
        }
        inversion
    }

    /// The model x describes (relative changes at the free nodes) on the inversion's grid.
    fn model_of(&self, x: &[f64]) -> Model {
        let nn = self.free.len();
        let mut m = self.start.clone();
        for (p, q) in PARAMETERS.iter().enumerate() {
            let values = m.values_mut(*q);
            for (i, &n) in self.free.iter().enumerate() {
                values[n] = (values[n] as f64 * (1.0 + x[p * nn + i])) as f32;
            }
        }
        m
    }

    /// The same model on the finer grid: x interpolated bilinearly between the coarse nodes
    /// (zero off the free ones), so the fine grid holds the coarse model's values where its
    /// nodes coincide with the coarse ones and a smooth field between them.
    fn fine_model_of(&self, x: &[f64]) -> Model {
        let cfg = self.fine_cfg.as_ref().unwrap();
        let base = Path::new(".");
        let grid = Simulation::grid(cfg).unwrap();
        let mut m = Model::from_config(grid, &cfg.model, base).unwrap();
        let (cx, cz) = (self.start.grid.n[0], self.start.grid.n[2]);
        let (fx, fz) = (grid.n[0], grid.n[2]);
        assert_eq!((fx, fz), (2 * cx - 1, 2 * cz - 1));
        let nn = self.free.len();
        for (p, q) in PARAMETERS.iter().enumerate() {
            let mut coarse = vec![0.0f64; cx * cz];
            for (i, &n) in self.free.iter().enumerate() {
                coarse[n] = x[p * nn + i];
            }
            let values = m.values_mut(*q);
            for k in 0..fz {
                for i in 0..fx {
                    let (i0, k0) = (i / 2, k / 2);
                    let (i1, k1) = ((i0 + i % 2).min(cx - 1), (k0 + k % 2).min(cz - 1));
                    let r = 0.25
                        * (coarse[i0 + cx * k0]
                            + coarse[i1 + cx * k0]
                            + coarse[i0 + cx * k1]
                            + coarse[i1 + cx * k1]);
                    let n = i + fx * k;
                    values[n] = (values[n] as f64 * (1.0 + r)) as f32;
                }
            }
        }
        m
    }

    /// The traces of `x`'s model on the inversion's grid, shot by shot.
    fn coarse_traces(&self, x: &[f64]) -> Vec<Vec<Vec<f32>>> {
        let model = self.model_of(x);
        (0..self.shots())
            .map(|s| {
                let cfg = self.start_cfg.shot(s).unwrap();
                let mut sim = Simulation::with_model(&cfg, model.clone()).unwrap();
                sim.run(None, false).unwrap();
                sim.finish();
                sim.receivers.traces
            })
            .collect()
    }

    /// The traces of `x`'s model, shot by shot, at the inversion's sample times: on the
    /// finer grid if the data come from it.
    fn traces(&self, x: &[f64]) -> Vec<Vec<Vec<f32>>> {
        match &self.fine_cfg {
            None => self.coarse_traces(x),
            Some(fine) => {
                let model = self.fine_model_of(x);
                let samples = self.samples;
                (0..self.shots())
                    .map(|s| {
                        let cfg = fine.shot(s).unwrap();
                        let mut sim = Simulation::with_model(&cfg, model.clone()).unwrap();
                        sim.run(None, false).unwrap();
                        sim.finish();
                        let from = sim.receivers.samples;
                        sim.receivers
                            .traces
                            .iter()
                            .map(|c| halve(c, from, samples))
                            .collect()
                    })
                    .collect()
            }
        }
    }
}

/// Traces recorded every half step (from a quarter of the coarse step, as the fine grid's
/// velocities are read at (n + ½) Δt/2) read at the coarse grid's times (m + ½) Δt, midway
/// between the fine samples 2m and 2m + 1: cubic Lagrange there, linear at the ends.
fn halve(fine: &[f32], from: usize, to: usize) -> Vec<f32> {
    let receivers = fine.len() / from;
    let mut out = Vec::with_capacity(receivers * to);
    for r in 0..receivers {
        let f = &fine[r * from..(r + 1) * from];
        for m in 0..to {
            let (a, b) = (2 * m, 2 * m + 1);
            let v = if a >= 1 && b + 1 < from {
                (-f[a - 1] as f64 + 9.0 * f[a] as f64 + 9.0 * f[b] as f64 - f[b + 1] as f64) / 16.0
            } else if b < from {
                0.5 * (f[a] as f64 + f[b] as f64)
            } else {
                f[a.min(from - 1)] as f64
            };
            out.push(v as f32);
        }
    }
    out
}

/// One shot's noise, as the module's header says: each trace's Gaussian noise white below
/// `BAND` and nothing above, `level` its rms per sample. Returns the noisy traces.
fn noisy(
    traces: &[Vec<f32>],
    samples: usize,
    interval: f64,
    level: f64,
    draw: u64,
    shot: usize,
) -> Vec<Vec<f32>> {
    let n = (2 * samples).next_power_of_two();
    let fft = Fft::new(n);
    // Bins k and n − k (k ≤ n/2) are at k/(n Δt) Hz.
    let top = (BAND * n as f64 * interval).floor() as usize;
    // White noise of unit variance keeps (2 top + 1)/n of it in the band.
    let scale = level / ((2 * top + 1) as f64 / n as f64).sqrt();
    traces
        .iter()
        .enumerate()
        .map(|(c, d)| {
            let receivers = d.len() / samples;
            let u: Vec<f64> = (0..receivers)
                .into_par_iter()
                .flat_map_iter(|r| {
                    let mut normal = Normal(stream(&[
                        0xca1b_0002,
                        draw,
                        shot as u64,
                        c as u64,
                        r as u64,
                    ]));
                    let mut x: Vec<(f64, f64)> = (0..n).map(|_| (normal.sample(), 0.0)).collect();
                    fft.forward(&mut x);
                    for (k, v) in x.iter_mut().enumerate() {
                        if k.min(n - k) > top {
                            *v = (0.0, 0.0);
                        }
                    }
                    fft.inverse(&mut x);
                    x.into_iter().take(samples).map(|v| v.0).collect::<Vec<_>>()
                })
                .collect();
            d.iter()
                .zip(&u)
                .map(|(&d, u)| (d as f64 + scale * u) as f32)
                .collect()
        })
        .collect()
}

/// Each component's energy in each shot: the inverse of the balanced misfit's weight.
fn energies(traces: &[Vec<Vec<f32>>]) -> Vec<f64> {
    traces
        .iter()
        .flat_map(|shot| {
            shot.iter()
                .map(|c| c.iter().map(|&v| (v as f64).powi(2)).sum::<f64>())
        })
        .collect()
}

fn out_root() -> PathBuf {
    PathBuf::from("out/posterior-calibration")
}

fn write_f64(path: &Path, values: &[f64]) {
    let mut bytes = Vec::with_capacity(8 * values.len());
    for v in values {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    fs::write(path, bytes).unwrap();
}

fn read_f64(path: &Path) -> Option<Vec<f64>> {
    let mut bytes = Vec::new();
    File::open(path).ok()?.read_to_end(&mut bytes).ok()?;
    Some(
        bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|b| f64::from_le_bytes(*b))
            .collect(),
    )
}

/// The start's approximation of LᵀGL, with the trace it leaves out (the last held-out
/// block's estimate, which bounds the largest eigenvalue it missed): read from its directory
/// if an earlier case made it (for the same start's traces), else made and kept there.
fn start_approximation(s: &Survey2) -> (LowRank, f64) {
    let cap = max_rank(s.survey);
    let dir = out_root().join(format!("start-{}-r{cap}", s.survey.name()));
    assert!(
        !s.start_cfg.inversion.as_ref().unwrap().balance,
        "the balanced misfit's Hessian depends on the observed traces"
    );
    fs::create_dir_all(&dir).unwrap();
    let n = s.prior.len();
    // On the coarse grid whatever the case: the posterior is the inversion's.
    let coarse = s.coarse_traces(&vec![0.0; 3 * s.free.len()]);
    let reference = energies(&coarse);
    if let (Some(values), Some(flat), Some(kept)) = (
        read_f64(&dir.join("values.bin")),
        read_f64(&dir.join("vectors.bin")),
        read_f64(&dir.join("energies.bin")),
    ) {
        assert_eq!(
            kept, reference,
            "the kept approximation weighs other traces"
        );
        assert_eq!(flat.len(), values.len() * n);
        println!(
            "the start's approximation: {} eigenpairs kept",
            values.len()
        );
        let vectors = flat.chunks(n).map(<[f64]>::to_vec).collect();
        let kept: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.join("approximation.json")).unwrap())
                .unwrap();
        let left_out = kept["left_out_trace"].as_f64().unwrap_or(0.0);
        return (
            LowRank {
                values,
                vectors,
                shift: 0.0,
            },
            left_out,
        );
    }
    let coarse: Vec<Observed> = coarse.into_iter().map(Observed::from).collect();
    let inversion = s.inversion(coarse);
    let model = s.start.clone();
    let product = |v: &[f64]| -> Vec<f64> {
        let g = inversion
            .gauss_newton_product(&model, &s.prior.apply(v))
            .unwrap();
        s.prior.transpose(&g)
    };
    let stop = PRIOR_STD * PRIOR_STD * data_weight(s, STOP_NOISE * s.rms);
    let a = approximate(
        &product,
        n,
        stream(&[0xca1b_0001, s.survey as u64]),
        stop,
        cap,
        &dir.join("nystrom.jsonl"),
    );
    write_f64(&dir.join("values.bin"), &a.low.values);
    write_f64(&dir.join("vectors.bin"), &a.low.vectors.concat());
    write_f64(&dir.join("energies.bin"), &reference);
    fs::write(
        dir.join("approximation.json"),
        serde_json::to_string_pretty(&json!({
            "products": a.rank, "kept": a.kept, "left_out_trace": a.left_out,
            "seconds": a.seconds, "shift": a.low.shift, "threads": rayon::current_num_threads(),
        }))
        .unwrap(),
    )
    .unwrap();
    (a.low, a.left_out.unwrap_or(0.0))
}

/// c = 2BT/(S s²) for noise of rms `level` per sample: the plain misfit's ½‖r‖² over the
/// variance of noise white across the whole band that holds as much in the data's, whose
/// 2BT values a trace are independent.
fn data_weight(s: &Survey2, level: f64) -> f64 {
    2.0 * BAND * DURATION / (s.samples as f64 * level * level)
}

/// The independent noise values of the whole survey: N for every shot and component.
fn noise_values(s: &Survey2) -> f64 {
    receivers(s.survey) as f64 * 2.0 * BAND * DURATION * (2 * s.shots()) as f64
}

/// Φ(z) = c χ(σ L z) + ½‖z‖² and its gradient, with χ; a gradient run a shot. Fails where
/// the model leaves the disk's operator or turns unphysical, which the search then backs off
/// from.
fn objective(
    s: &Survey2,
    inversion: &Inversion,
    c: f64,
    z: &[f64],
) -> anyhow::Result<(f64, Vec<f64>, f64)> {
    let x: Vec<f64> = s.prior.apply(z).iter().map(|v| PRIOR_STD * v).collect();
    let largest = x.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    anyhow::ensure!(
        largest < CONTRAST,
        "a change of {largest}, beyond the operator's"
    );
    let e = inversion.evaluate(&s.model_of(&x))?;
    let lt = s.prior.transpose(&e.gradient);
    let grad: Vec<f64> = lt
        .iter()
        .zip(z)
        .map(|(g, z)| PRIOR_STD * c * g + z)
        .collect();
    Ok((c * e.misfit + 0.5 * dot(z, z), grad, e.misfit))
}

/// (σ²c Â + I)⁻¹ v, the tail beyond the approximation taken at `tail`'s curvature,
/// 1/(1 + σ²c μ_tail): `tail` 1 is the approximation's own inverse, which takes A as nothing
/// beyond its eigenvectors.
fn precondition(low: &LowRank, sc: f64, tail: f64, v: &[f64]) -> Vec<f64> {
    let coefficients: Vec<f64> = low.vectors.par_iter().map(|u| dot(u, v)).collect();
    let mut out: Vec<f64> = v.iter().map(|v| tail * v).collect();
    for ((m, u), c) in low.values.iter().zip(&low.vectors).zip(coefficients) {
        axpy(c * (1.0 / (1.0 + sc * m) - tail), u, &mut out);
    }
    out
}

/// The posterior's mean: L-BFGS on Φ from z = 0. Its first inverse Hessian is the
/// approximation's inverse on its eigenvectors and, beyond them, the inverse of the largest
/// curvature A's tail may have, 1 + σ²c tr(A − Â) from the trace left out (`left_out`): so a
/// first step there falls short rather than overshoots, as with the approximation's own
/// inverse it does wherever the data still resolve directions it missed (by 48 times at 64
/// products of the balanced misfit at 30%, which sent vp below vs). Not the smallest
/// eigenvalue kept: the last of 384 are round-off, 10⁻⁸ of the largest. It stops once the
/// Newton decrement, measured with the approximation's own inverse (which overstates it
/// beyond the eigenvectors), is below `DECREMENT`. Returns z, Φ, χ and what it took.
fn mean(
    s: &Survey2,
    inversion: &Inversion,
    low: &LowRank,
    left_out: f64,
    sc: f64,
    c: f64,
) -> (Vec<f64>, f64, f64, serde_json::Value) {
    let n = s.prior.len();
    let tail = 1.0 / (1.0 + sc * left_out.max(low.values.last().copied().unwrap_or(0.0)));
    let mut z = vec![0.0; n];
    let (mut phi, mut g, mut chi) = {
        let lt = s.prior.transpose(inversion.gradient());
        let g: Vec<f64> = lt.iter().map(|g| PRIOR_STD * c * g).collect();
        (c * inversion.misfit(), g, inversion.misfit())
    };
    let mut pairs: Vec<(Vec<f64>, Vec<f64>, f64)> = Vec::new();
    let mut history = Vec::new();
    let mut evaluations = 0;
    let mut decrement = dot(&g, &precondition(low, sc, 1.0, &g));
    for iteration in 1..=MAP_ITERATIONS {
        if decrement < DECREMENT {
            break;
        }
        // The two loops.
        let mut q = g.clone();
        let mut alphas = Vec::with_capacity(pairs.len());
        for (sv, yv, rho) in pairs.iter().rev() {
            let alpha = rho * dot(sv, &q);
            axpy(-alpha, yv, &mut q);
            alphas.push(alpha);
        }
        let mut r = precondition(low, sc, tail, &q);
        for ((sv, yv, rho), alpha) in pairs.iter().zip(alphas.iter().rev()) {
            let beta = rho * dot(yv, &r);
            axpy(alpha - beta, sv, &mut r);
        }
        let p: Vec<f64> = r.iter().map(|v| -v).collect();
        let slope = dot(&g, &p);
        let mut step = 1.0;
        let accepted = loop {
            let trial: Vec<f64> = z.iter().zip(&p).map(|(z, p)| z + step * p).collect();
            let result = objective(s, inversion, c, &trial);
            evaluations += 1;
            match result {
                Ok((phi_t, g_t, chi_t)) if phi_t <= phi + 1e-4 * step * slope => {
                    break Some((trial, phi_t, g_t, chi_t));
                }
                Ok(_) | Err(_) if step > 1e-3 => step *= 0.5,
                _ => break None,
            }
        };
        let Some((trial, phi_t, g_t, chi_t)) = accepted else {
            println!("  no step lowers Φ");
            break;
        };
        let sv: Vec<f64> = trial.iter().zip(&z).map(|(a, b)| a - b).collect();
        let yv: Vec<f64> = g_t.iter().zip(&g).map(|(a, b)| a - b).collect();
        let sy = dot(&sv, &yv);
        if sy > 0.0 {
            pairs.push((sv, yv, 1.0 / sy));
            if pairs.len() > PAIRS {
                pairs.remove(0);
            }
        }
        let fell = phi - phi_t;
        (z, phi, g, chi) = (trial, phi_t, g_t, chi_t);
        decrement = dot(&g, &precondition(low, sc, 1.0, &g));
        let line = json!({"iteration": iteration, "step": step, "phi": phi, "fell": fell,
                          "decrement": decrement, "misfit": chi});
        println!("  {line}");
        history.push(line);
    }
    let took = json!({"evaluations": evaluations, "decrement": decrement, "tail": tail,
                      "history": history});
    (z, phi, chi, took)
}

/// Each parameter's share of [the free nodes, the target] within 1 and 2 of its z-scores,
/// and their rms.
fn coverage(z: &[f64], nn: usize, target: &[bool]) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    for (p, q) in PARAMETERS.iter().enumerate() {
        for (region, all) in [("free", true), ("target", false)] {
            let zs: Vec<f64> = (0..nn)
                .filter(|&i| all || target[i])
                .map(|i| z[p * nn + i])
                .collect();
            let within =
                |k: f64| zs.iter().filter(|z| z.abs() <= k).count() as f64 / zs.len() as f64;
            let rms = (zs.iter().map(|z| z * z).sum::<f64>() / zs.len() as f64).sqrt();
            out.insert(
                format!("{}_{region}", q.name()),
                json!({"within_1": within(1.0), "within_2": within(2.0), "rms": rms,
                       "count": zs.len()}),
            );
        }
    }
    serde_json::Value::Object(out)
}

/// What an approximation `low` of LᵀGL claims, held against an error: the t_i along its
/// eigenvectors, the data's share of each direction, and at the free nodes the error in x
/// over the posterior's standard deviation there, with the variance the data take off
/// the prior's at each.
struct Judged {
    ts: Vec<f64>,
    shares: Vec<f64>,
    zs: Vec<f64>,
    reduction: Vec<f64>,
}

fn judge(s: &Survey2, low: &LowRank, sc: f64, error_z: &[f64], error_x: &[f64]) -> Judged {
    let nn = s.free.len();
    let shares: Vec<f64> = low.values.iter().map(|m| sc * m / (1.0 + sc * m)).collect();
    let ts: Vec<f64> = low
        .vectors
        .par_iter()
        .zip(&low.values)
        .map(|(u, m)| dot(u, error_z) * (1.0 + sc * m).sqrt())
        .collect();
    let w: Vec<Vec<f64>> = low.vectors.par_iter().map(|u| s.prior.apply(u)).collect();
    let reduction: Vec<f64> = (0..3 * nn)
        .into_par_iter()
        .map(|j| shares.iter().zip(&w).map(|(d, w)| d * w[j] * w[j]).sum())
        .collect();
    let zs: Vec<f64> = (0..3 * nn)
        .map(|j| {
            let var = (s.prior.variance[j % nn] - reduction[j]).max(0.0);
            error_x[j] / (PRIOR_STD * var.sqrt()).max(f64::MIN_POSITIVE)
        })
        .collect();
    Judged {
        ts,
        shares,
        zs,
        reduction,
    }
}

/// Writes the t_i with their eigenvalues and the data's shares.
fn write_ts(path: &Path, low: &LowRank, judged: &Judged) {
    let mut file = File::create(path).unwrap();
    writeln!(file, "rank,mu,share,t").unwrap();
    for (i, ((m, d), t)) in low
        .values
        .iter()
        .zip(&judged.shares)
        .zip(&judged.ts)
        .enumerate()
    {
        writeln!(file, "{},{m:e},{d:.6},{t:.6}", i + 1).unwrap();
    }
}

/// LᵀGL approximated at a draw's posterior mean `x` rather than at the start, as a Laplace
/// approximation is made: up to `MEAN_RANK` products, until what it leaves out is under a
/// degree of freedom at the case's σ²c, kept in `dir` and read back from there.
fn mean_approximation(
    s: &Survey2,
    inversion: &Inversion,
    x: &[f64],
    sc: f64,
    seed: u64,
    dir: &Path,
) -> (LowRank, Option<f64>) {
    let n = s.prior.len();
    fs::create_dir_all(dir).unwrap();
    if let (Some(values), Some(flat), Ok(text)) = (
        read_f64(&dir.join("values.bin")),
        read_f64(&dir.join("vectors.bin")),
        fs::read_to_string(dir.join("approximation.json")),
    ) {
        let kept: serde_json::Value = serde_json::from_str(&text).unwrap();
        let vectors = flat.chunks(n).map(<[f64]>::to_vec).collect();
        return (
            LowRank {
                values,
                vectors,
                shift: 0.0,
            },
            kept["left_out_trace"].as_f64(),
        );
    }
    let model = s.model_of(x);
    let product = |v: &[f64]| -> Vec<f64> {
        let g = inversion
            .gauss_newton_product(&model, &s.prior.apply(v))
            .unwrap();
        s.prior.transpose(&g)
    };
    let a = approximate(&product, n, seed, sc, MEAN_RANK, &dir.join("nystrom.jsonl"));
    write_f64(&dir.join("values.bin"), &a.low.values);
    write_f64(&dir.join("vectors.bin"), &a.low.vectors.concat());
    fs::write(
        dir.join("approximation.json"),
        serde_json::to_string_pretty(&json!({
            "products": a.rank, "kept": a.kept, "left_out_trace": a.left_out,
            "seconds": a.seconds, "shift": a.low.shift, "threads": rayon::current_num_threads(),
        }))
        .unwrap(),
    )
    .unwrap();
    (a.low, a.left_out)
}

/// The data's share bins the t_i are pooled in.
const SHARES: [(f64, f64); 4] = [(0.0, 0.1), (0.1, 0.5), (0.5, 0.9), (0.9, 1.0)];

fn run_case(case: &str) {
    let parts: Vec<&str> = case.split('_').collect();
    let survey = match parts[0] {
        "top" => Survey::Top,
        "edges" => Survey::Edges,
        other => panic!("{other}: top or edges"),
    };
    let eta = parts[1].parse::<f64>().unwrap() / 100.0;
    let fine = parts[2..].contains(&"fine");
    let at_mean = parts[2..].contains(&"map");
    let dir = out_root().join(case);
    fs::create_dir_all(&dir).unwrap();
    let clock = Instant::now();
    let s = survey_setup(survey, fine);
    let (low, left_out) = start_approximation(&s);
    let nn = s.free.len();
    let level = eta * s.rms;
    let c = data_weight(&s, level);
    let sc = PRIOR_STD * PRIOR_STD * c;
    let target: Vec<bool> = s
        .free
        .iter()
        .map(|&n| distance(&s.start, n) <= TARGET_RADIUS)
        .collect();
    let first = env("CALIBRATION_FIRST").unwrap_or(0);
    let draws = env("CALIBRATION_DRAWS").unwrap_or(DRAWS);
    for k in first..first + draws {
        let draw_clock = Instant::now();
        println!("draw {k}");
        let mut normal = Normal(stream(&[0xca1b_0003, survey as u64, k as u64]));
        let z_true: Vec<f64> = (0..s.prior.len()).map(|_| normal.sample()).collect();
        let x_true: Vec<f64> = s
            .prior
            .apply(&z_true)
            .iter()
            .map(|v| PRIOR_STD * v)
            .collect();
        let truth = s.model_of(&x_true);
        let ratio = s
            .free
            .iter()
            .map(|&n| truth.vp[n] / truth.vs[n])
            .fold(f32::INFINITY, f32::min);
        let largest = x_true.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        if ratio < LEAST_RATIO || largest >= CONTRAST {
            println!("  set aside: vp/vs {ratio}, largest change {largest}");
            fs::write(
                dir.join(format!("draw-{k}.json")),
                json!({"draw": k, "set_aside": true, "ratio": ratio, "largest": largest})
                    .to_string(),
            )
            .unwrap();
            continue;
        }
        let clean = s.traces(&x_true);
        let observed: Vec<Vec<Vec<f32>>> = clean
            .iter()
            .enumerate()
            .map(|(shot, t)| noisy(t, s.samples, s.interval, level, k as u64, shot))
            .collect();
        let inversion = s.inversion(observed.into_iter().map(Observed::from).collect());
        // The misfit at the truth: the noise's alone on the inversion's grid.
        let chi_truth = inversion.misfit_of(&truth).unwrap();
        let phi_truth = c * chi_truth + 0.5 * dot(&z_true, &z_true);
        let (z_map, phi, chi, took) = mean(&s, &inversion, &low, left_out, sc, c);
        // Along the eigenvectors, and at the nodes.
        let error_z: Vec<f64> = z_map.iter().zip(&z_true).map(|(a, b)| a - b).collect();
        let x_map: Vec<f64> = s
            .prior
            .apply(&z_map)
            .iter()
            .map(|v| PRIOR_STD * v)
            .collect();
        let error_x: Vec<f64> = x_map.iter().zip(&x_true).map(|(a, b)| a - b).collect();
        let judged = judge(&s, &low, sc, &error_z, &error_x);
        write_ts(&dir.join(format!("t-{k}.csv")), &low, &judged);
        let Judged {
            ts,
            shares: d,
            zs,
            reduction,
        } = judged;
        // Linearised at the mean instead, as a Laplace approximation is.
        let at_mean = at_mean.then(|| {
            let clock = Instant::now();
            let seed = stream(&[0xca1b_0004, survey as u64, k as u64]);
            let place = dir.join(format!("mean-{k}"));
            let (low_m, left) = mean_approximation(&s, &inversion, &x_map, sc, seed, &place);
            let judged = judge(&s, &low_m, sc, &error_z, &error_x);
            write_ts(&dir.join(format!("tm-{k}.csv")), &low_m, &judged);
            json!({
                "rank": low_m.values.len(),
                "left_out_dof": left.map(|t| sc * t),
                "dof": judged.shares.iter().sum::<f64>(),
                "largest": low_m.values.first(),
                "t_by_share": t_by_share(&judged.ts, &judged.shares),
                "t_squares": judged.ts.iter().map(|t| t * t).sum::<f64>(),
                "coverage": coverage(&judged.zs, nn, &target),
                "seconds": clock.elapsed().as_secs_f64(),
            })
        });
        if k == first {
            for (p, q) in PARAMETERS.iter().enumerate() {
                let part = |v: &[f64]| v[p * nn..(p + 1) * nn].to_vec();
                let std: Vec<f64> = (0..nn)
                    .map(|i| {
                        let j = p * nn + i;
                        PRIOR_STD * (s.prior.variance[i] - reduction[j]).max(0.0).sqrt()
                    })
                    .collect();
                for (name, v) in [
                    ("truth", part(&x_true)),
                    ("mean", part(&x_map)),
                    ("std", std),
                ] {
                    write_map(&dir, &format!("{name}-{k}-{}.npy", q.name()), &s.prior, &v);
                }
            }
        }
        let summary = json!({
            "draw": k,
            "eta": eta,
            "fine": fine,
            "c": c,
            "level": level,
            "noise_values": noise_values(&s),
            "truth_misfit": chi_truth,
            "truth_excess": 2.0 * c * chi_truth - noise_values(&s),
            "phi_truth": phi_truth,
            "phi_mean": phi,
            "mean_misfit": chi,
            "residual_values": 2.0 * c * chi,
            // Linear and Gaussian, E[2cχ] at the posterior's mean is N less its dof.
            "residual_excess": 2.0 * c * chi - noise_values(&s) + d.iter().sum::<f64>(),
            "dof": d.iter().sum::<f64>(),
            "map": took,
            "t_by_share": t_by_share(&ts, &d),
            "t_squares": ts.iter().map(|t| t * t).sum::<f64>(),
            "rank": ts.len(),
            "coverage": coverage(&zs, nn, &target),
            "at_mean": at_mean,
            "seconds": draw_clock.elapsed().as_secs_f64(),
        });
        println!("  {summary}");
        fs::write(
            dir.join(format!("draw-{k}.json")),
            serde_json::to_string_pretty(&summary).unwrap(),
        )
        .unwrap();
    }
    summarise(&dir);
    println!("{case}: {:.0} s", clock.elapsed().as_secs_f64());
}

/// The mean square of the t_i in each bin of the data's share, with how many.
fn t_by_share(ts: &[f64], d: &[f64]) -> serde_json::Value {
    SHARES
        .iter()
        .map(|&(lo, hi)| {
            let inside: Vec<f64> = ts
                .iter()
                .zip(d)
                .filter(|(_, d)| **d >= lo && (**d < hi || hi == 1.0))
                .map(|(t, _)| t * t)
                .collect();
            json!({"share": [lo, hi], "count": inside.len(),
                   "mean_square": inside.iter().sum::<f64>() / inside.len().max(1) as f64})
        })
        .collect()
}

/// The t_i's mean square in each bin of the data's share, with the 95% range a mean of that
/// many squares of standard normals allows, 1 ± 1.96 √(2/n).
fn pooled_bins(ts: &[(f64, f64)]) -> Vec<serde_json::Value> {
    SHARES
        .iter()
        .map(|&(lo, hi)| {
            let inside: Vec<f64> = ts
                .iter()
                .filter(|(d, _)| *d >= lo && (*d < hi || hi == 1.0))
                .map(|(_, t)| t * t)
                .collect();
            let n = inside.len().max(1) as f64;
            let ms = inside.iter().sum::<f64>() / n;
            let half = 1.96 * (2.0 / n).sqrt();
            json!({"share": [lo, hi], "count": inside.len(), "mean_square": ms,
                   "expected_range": [1.0 - half, 1.0 + half]})
        })
        .collect()
}

/// The coverage at the nodes, each draw weighed alike, from the draws' `coverage` objects.
fn pooled_coverage(coverages: &[&serde_json::Value]) -> serde_json::Value {
    let mut pooled = serde_json::Map::new();
    if let Some(first) = coverages.first() {
        for key in first.as_object().unwrap().keys() {
            let each = |field: &str| -> Vec<f64> {
                coverages
                    .iter()
                    .map(|c| c[key][field].as_f64().unwrap())
                    .collect()
            };
            let mean = |field: &str| each(field).iter().sum::<f64>() / coverages.len() as f64;
            pooled.insert(
                key.clone(),
                json!({"within_1": mean("within_1"), "within_2": mean("within_2"),
                       "rms": mean("rms"), "within_1_each": each("within_1")}),
            );
        }
    }
    serde_json::Value::Object(pooled)
}

/// Pools every draw in `dir`: the t_i by share and the coverage at the nodes, against the
/// start's approximation and, in `_map` cases, against the one at each draw's mean.
fn summarise(dir: &Path) {
    let mut ts: Vec<(f64, f64)> = Vec::new();
    let mut ts_at_mean: Vec<(f64, f64)> = Vec::new();
    let mut draws = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        let read = |into: &mut Vec<(f64, f64)>| {
            for line in fs::read_to_string(&path).unwrap().lines().skip(1) {
                let f: Vec<f64> = line.split(',').map(|v| v.parse().unwrap()).collect();
                into.push((f[2], f[3]));
            }
        };
        if name.ends_with(".csv") && name.starts_with("t-") {
            read(&mut ts);
        }
        if name.ends_with(".csv") && name.starts_with("tm-") {
            read(&mut ts_at_mean);
        }
        if name.starts_with("draw-") && name.ends_with(".json") {
            let v: serde_json::Value =
                serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
            if v.get("set_aside").is_none() {
                draws.push(v);
            }
        }
    }
    // A directory's order is the file system's; the lists by draw go in the draws' order.
    draws.sort_by_key(|d| d["draw"].as_u64());
    let coverages: Vec<&serde_json::Value> = draws.iter().map(|d| &d["coverage"]).collect();
    let at_mean: Vec<&serde_json::Value> = draws
        .iter()
        .filter(|d| d["at_mean"].is_object())
        .map(|d| &d["at_mean"]["coverage"])
        .collect();
    let total = |field: &str| {
        draws
            .iter()
            .map(|d| d[field].as_f64().unwrap())
            .sum::<f64>()
    };
    let summary = json!({
        "draws": draws.len(),
        "t_by_share": pooled_bins(&ts),
        "coverage": pooled_coverage(&coverages),
        "at_mean": (!at_mean.is_empty()).then(|| json!({
            "draws": at_mean.len(),
            "t_by_share": pooled_bins(&ts_at_mean),
            "coverage": pooled_coverage(&at_mean),
        })),
        "t_squares": total("t_squares"),
        "t_count": ts.len(),
        "truth_excess_mean": total("truth_excess") / draws.len().max(1) as f64,
        "residual_excess_mean": total("residual_excess") / draws.len().max(1) as f64,
        "residual_excess_spread": (2.0 * draws.first().map_or(0.0, |d| d["noise_values"].as_f64().unwrap())).sqrt(),
        "evaluations": draws.iter().map(|d| d["map"]["evaluations"].clone()).collect::<Vec<_>>(),
        "decrements": draws.iter().map(|d| d["map"]["decrement"].clone()).collect::<Vec<_>>(),
        "phi_mean_below_truth": draws.iter()
            .map(|d| d["phi_mean"].as_f64().unwrap() <= d["phi_truth"].as_f64().unwrap())
            .collect::<Vec<_>>(),
    });
    println!("summary: {summary}");
    fs::write(
        dir.join("summary.json"),
        serde_json::to_string_pretty(&summary).unwrap(),
    )
    .unwrap();
}

/// Writes one parameter's part of the unknowns `v` as a map on the interior grid, NaN off
/// the free nodes.
fn write_map(dir: &Path, name: &str, prior: &Prior, v: &[f64]) {
    let mut field = vec![f32::NAN; prior.nx * prior.nz];
    for (&n, &v) in prior.nodes.iter().zip(v) {
        field[n] = v as f32;
    }
    npy::write(&dir.join(name), &[prior.nz, prior.nx], &field).unwrap();
}

#[test]
#[ignore]
fn top_30() {
    run_case("top_30");
}

#[test]
#[ignore]
fn top_10() {
    run_case("top_10");
}

#[test]
#[ignore]
fn top_3() {
    run_case("top_3");
}

#[test]
#[ignore]
fn top_3_fine() {
    run_case("top_3_fine");
}

#[test]
#[ignore]
fn top_30_fine() {
    run_case("top_30_fine");
}

#[test]
#[ignore]
fn top_10_fine() {
    run_case("top_10_fine");
}

#[test]
#[ignore]
fn top_3_map() {
    run_case("top_3_map");
}

#[test]
#[ignore]
fn top_10_map() {
    run_case("top_10_map");
}

/// Pools the draws of `CALIBRATION_CASE`'s directory again, as when machines shared a case.
#[test]
#[ignore]
fn summarise_again() {
    let case = std::env::var("CALIBRATION_CASE").expect("CALIBRATION_CASE names the case");
    summarise(&out_root().join(case));
}

#[test]
#[ignore]
fn edges_30() {
    run_case("edges_30");
}

#[test]
#[ignore]
fn edges_10() {
    run_case("edges_10");
}

#[test]
#[ignore]
fn edges_30_fine() {
    run_case("edges_30_fine");
}

#[test]
#[ignore]
fn edges_10_map() {
    run_case("edges_10_map");
}

/// How far the 5 m grid's traces of the start lie from the inversion's grid's, by offset:
/// the error a `_fine` case's data carry that the posterior holds nothing of, in units of the
/// noise's variance at 10%, as `truth_excess` counts it, and as the rms of the difference over
/// the traces'.
#[test]
#[ignore]
fn grids_apart() {
    let s = survey_setup(Survey::Top, true);
    let zero = vec![0.0; 3 * s.free.len()];
    let (coarse, fine) = (s.coarse_traces(&zero), s.traces(&zero));
    let (near, far) = (
        LAYERS as f64 * H + CLEAR,
        (LAYERS + INSIDE - 1) as f64 * H - CLEAR,
    );
    let span = far - near;
    let edges = [0.0, 15.0, 35.0, 75.0, 155.0, 315.0, 635.0, 2000.0];
    let mut apart = vec![(0usize, 0.0f64, 0.0f64); edges.len() - 1];
    let shots = coarse.len();
    for (shot, (c_shot, f_shot)) in coarse.iter().zip(&fine).enumerate() {
        let source = ((near + span * (shot as f64 + 0.5) / shots as f64) / H).round() * H;
        for (c, f) in c_shot.iter().zip(f_shot) {
            for r in 0..ACROSS {
                let x = near + span * r as f64 / (ACROSS - 1) as f64;
                let offset = (x - source).abs();
                let bin = edges.windows(2).position(|w| offset < w[1]).unwrap();
                let at = r * s.samples..(r + 1) * s.samples;
                let (d, e) = c[at.clone()]
                    .iter()
                    .zip(&f[at])
                    .fold((0.0, 0.0), |(d, e), (a, b)| {
                        (d + (*a as f64 - *b as f64).powi(2), e + (*b as f64).powi(2))
                    });
                apart[bin] = (apart[bin].0 + 1, apart[bin].1 + d, apart[bin].2 + e);
            }
        }
    }
    let level = 0.1 * s.rms;
    let unit = 2.0 * BAND * DURATION / (s.samples as f64 * level * level);
    let mut total = 0.0;
    for (w, (n, d, e)) in edges.windows(2).zip(&apart) {
        total += unit * d;
        println!(
            "offsets {:>4}-{:<4} m: {n:>3} traces, excess at 10% {:>9.0}, rms apart {:.4}",
            w[0],
            w[1],
            unit * d,
            (d / e).sqrt()
        );
    }
    println!(
        "in all: excess at 10% {total:.0}, against {:.0} noise values",
        noise_values(&s)
    );
}

/// How far the start's approximation lies from those at a `_map` case's means
/// (`CALIBRATION_CASE`, `top_3_map` if unset): along the start's best-resolved eigenvectors
/// (share 0.9 or more) the curvature at the mean over the start's; the cosines of the
/// principal angles between as many of each's leading directions; and the mean square each
/// t_i along the start's directions would have if the errors followed the posterior at the
/// mean, (1 + σ²cμ_i) u_iᵀ(σ²c Â + I)⁻¹u_i, by the data's share as the t_i are pooled. The
/// mean's approximation leaves directions out, which it counts as unresolved, so that last
/// errs large where the start's directions reach past it. Into `turn.json` beside the draws.
#[test]
#[ignore]
fn start_against_mean() {
    let case = std::env::var("CALIBRATION_CASE").unwrap_or_else(|_| "top_3_map".into());
    let survey = if case.starts_with("edges") {
        Survey::Edges
    } else {
        Survey::Top
    };
    let start_dir = out_root().join(format!("start-{}-r{}", survey.name(), max_rank(survey)));
    let values = read_f64(&start_dir.join("values.bin")).expect("the start's approximation");
    let flat = read_f64(&start_dir.join("vectors.bin")).unwrap();
    let n = flat.len() / values.len();
    let start: Vec<&[f64]> = flat.chunks(n).collect();
    let dir = out_root().join(&case);
    let (mut pooled, mut pooled_shares) = (Vec::new(), Vec::new());
    let mut draws = Vec::new();
    for k in 0.. {
        let at = dir.join(format!("mean-{k}"));
        let (Some(mean_values), Some(mean_flat)) = (
            read_f64(&at.join("values.bin")),
            read_f64(&at.join("vectors.bin")),
        ) else {
            break;
        };
        let draw: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.join(format!("draw-{k}.json"))).unwrap())
                .unwrap();
        let sc = PRIOR_STD * PRIOR_STD * draw["c"].as_f64().unwrap();
        let share = |m: &f64| sc * m / (1.0 + sc * m);
        // p[j][i] = v_jᵀu_i, the mean's j-th direction against the start's i-th.
        let p: Vec<Vec<f64>> = mean_flat
            .par_chunks(n)
            .map(|v| start.iter().map(|u| dot(v, u)).collect())
            .collect();
        let shares: Vec<f64> = values.iter().map(share).collect();
        let mean_shares: Vec<f64> = mean_values.iter().map(share).collect();
        let resolved = shares.iter().filter(|&&d| d >= 0.9).count();
        let mut curvature: Vec<f64> = (0..resolved)
            .map(|i| {
                let along: f64 = mean_values
                    .iter()
                    .zip(&p)
                    .map(|(m, p)| m * p[i] * p[i])
                    .sum();
                along / values[i]
            })
            .collect();
        let expected: Vec<f64> = (0..values.len())
            .map(|i| {
                let reduced: f64 = mean_shares
                    .iter()
                    .zip(&p)
                    .map(|(d, p)| d * p[i] * p[i])
                    .sum();
                ((1.0 + sc * values[i]) * (1.0 - reduced)).max(0.0).sqrt()
            })
            .collect();
        let r = resolved.min(p.len());
        let overlap: Vec<f64> = (0..r * r)
            .map(|ac| (0..r).map(|j| p[j][ac / r] * p[j][ac % r]).sum())
            .collect();
        let mut cosines: Vec<f64> = eigen(overlap, r)
            .0
            .iter()
            .map(|c| c.max(0.0).sqrt().min(1.0))
            .collect();
        curvature.sort_by(f64::total_cmp);
        cosines.sort_by(f64::total_cmp);
        let middle = |v: &[f64]| v[v.len() / 2];
        let summary = json!({
            "draw": k, "resolved": resolved,
            "curvature": {"smallest": curvature[0], "median": middle(&curvature),
                          "largest": curvature[curvature.len() - 1]},
            "cosines": {"smallest": cosines[0], "median": middle(&cosines)},
            "predicted_t_by_share": t_by_share(&expected, &shares),
        });
        println!("{summary}");
        draws.push(summary);
        pooled.extend(expected);
        pooled_shares.extend(shares);
    }
    let all = json!({"case": case, "draws": draws,
                     "predicted_t_by_share": t_by_share(&pooled, &pooled_shares)});
    println!("pooled: {}", all["predicted_t_by_share"]);
    fs::write(
        dir.join("turn.json"),
        serde_json::to_string_pretty(&all).unwrap(),
    )
    .unwrap();
}

/// Times a forward run, a gradient evaluation and a Gauss–Newton product on the top survey.
#[test]
#[ignore]
fn costs() {
    let s = survey_setup(Survey::Top, false);
    let zero = vec![0.0; 3 * s.free.len()];
    let clock = Instant::now();
    let clean = s.traces(&zero);
    println!(
        "forward runs: {:.2} s for {}",
        clock.elapsed().as_secs_f64(),
        s.shots()
    );
    let clock = Instant::now();
    let inversion = s.inversion(clean.into_iter().map(Observed::from).collect());
    println!(
        "set-up (two evaluations): {:.2} s",
        clock.elapsed().as_secs_f64()
    );
    let mut normal = Normal(1);
    let v: Vec<f64> = (0..3 * s.free.len())
        .map(|_| 0.01 * normal.sample())
        .collect();
    let clock = Instant::now();
    let _ = inversion.evaluate(&s.model_of(&v)).unwrap();
    println!("evaluation: {:.2} s", clock.elapsed().as_secs_f64());
    let clock = Instant::now();
    let _ = inversion.gauss_newton_product(&s.start, &v).unwrap();
    println!("product: {:.2} s", clock.elapsed().as_secs_f64());
    let s = survey_setup(Survey::Top, true);
    let clock = Instant::now();
    let _ = s.traces(&v);
    println!("fine forward runs: {:.2} s", clock.elapsed().as_secs_f64());
}

/// The noise is white below the band's top and nothing above it, its rms per sample the level
/// asked, and the same for the same draw.
#[test]
fn noise_lies_in_the_band_at_its_level() {
    let samples = 1100;
    let interval = 1e-3;
    let receivers = 64;
    let d: Vec<f32> = (0..receivers * samples)
        .map(|i| (0.01 * i as f64).sin() as f32)
        .collect();
    let traces = vec![d.clone(), d.iter().map(|v| 2.0 * v).collect()];
    let a = noisy(&traces, samples, interval, 0.3, 7, 2);
    assert_eq!(a, noisy(&traces, samples, interval, 0.3, 7, 2));
    assert_ne!(a, noisy(&traces, samples, interval, 0.3, 8, 2));
    for (noisy, clean) in a.iter().zip(&traces) {
        let n: Vec<f64> = noisy
            .iter()
            .zip(clean)
            .map(|(a, b)| *a as f64 - *b as f64)
            .collect();
        // 2BT = 55 independent values a trace: the rms of 64 traces' to about 1%.
        let rms = (n.iter().map(|v| v * v).sum::<f64>() / n.len() as f64).sqrt();
        assert!((rms / 0.3 - 1.0).abs() < 0.04, "rms {rms}");
        // A trace's spectrum above the band holds next to nothing.
        let fft = Fft::new(2048);
        let x = fft.of_real(&n[..samples]);
        let power = |k: usize| x[k].0 * x[k].0 + x[k].1 * x[k].1;
        let df = 1.0 / (2048.0 * interval);
        let below: f64 = (1..(20.0 / df) as usize).map(power).sum();
        let above: f64 = ((40.0 / df) as usize..1024).map(power).sum();
        assert!(above < 1e-2 * below, "{above} above against {below} below");
    }
}
