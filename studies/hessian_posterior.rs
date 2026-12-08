//! Error bars and cross-talk from the Hessian, on the disk of `studies/hessian_disk.rs`:
//! `just hessian-posterior <case>` (the research log's "Error bars and cross-talk from the
//! Hessian").
//!
//! The same surveys, start and truth as the disk study at 20%, whose set-up this copies so that
//! a change to either leaves the other's report data current. Linearised about a model, with a
//! Gaussian prior on the relative unknowns x = m/m₀ − 1 and Gaussian noise in the data, the
//! posterior covariance is
//!
//!   C = σ² L (σ² Lᵀ c G L + I)⁻¹ Lᵀ,
//!
//! with G the Gauss–Newton Hessian of the balanced L2 misfit, L = R S a white field on the
//! whole grid smoothed by a Gaussian (σ_s = 80 m, Σk² = 1, each parameter apart) and read at
//! the free nodes, so that the prior is a stationary field whose correlation falls to 1/e at
//! 160 m, about an S wavelength, σ = 0.1 the prior's standard deviation, and c = N/η² the
//! data's weight. For noise in the data's band (to 2.5 f₀ = 25 Hz) whose rms is η
//! times each component's, N = 2 · 25 Hz · 1.1 s per receiver: the misfit weighs a component
//! by 1/‖d‖², and its noise's variance per sample is η²‖d‖²/(receivers × samples), so the
//! band's 2BT independent samples a trace give the Fisher information (N/η²) G. Only σ²N/η²
//! enters the posterior relative to the prior, so a level η stands for every σ/η alike.
//!
//! A = Lᵀ G L is approximated by a randomised Nyström eigen-decomposition (Tropp et al. 2017's
//! single pass with a shift): products with blocks of 32 orthonormalised Gaussian vectors, side
//! by side, until a new block, held out before it joins, says that what A has left beyond the
//! approximation, tr(A − Â) estimated from it, weighs less than one degree of freedom at 3%
//! noise (`STOP_NOISE`), or for at most 768 products (`max_rank`). Directions it misses count
//! as unresolved, so the error bars err large; `nystrom.jsonl` says by how much at each level.
//! A has a long tail: on the quick survey the trace it left out fell only about threefold for
//! every 64 products past the first 128.
//!
//! The cases, for each survey (`edges_`, `top_`):
//! - `_start`: at the homogeneous start, where Gauss–Newton is independent of the contrast;
//!   with the resolution R a = C c G a of the truth's anomaly a, the linear prediction of what
//!   an inversion recovers, ρ's cross-talk included (a product more, and for each level a
//!   solve by conjugate gradients on exact products, at most 40);
//! - `_final`: at the model L-BFGS reaches after 200 iterations (`studies/hessian_disk.rs`'s
//!   `_20_lbfgs`, bit for bit), with its actual error against the error bars;
//! - `_drawn`: the same at the model L-BFGS reaches after 200 iterations towards a truth
//!   drawn from the prior itself (`DRAWN_STD`), which tests the error bars where the prior is
//!   right, as the disk's sharp edge, which the prior holds all but impossible, can't.
//!
//! Both also take Gauss–Newton and full Hessian products along 16 of the eigenvectors (L u),
//! to see whether the second-order part changes the curvature where the data resolve the
//! model.
//!
//! Each case writes `out/hessian-posterior/<case>/` (under `$VIBE_RATIONS_REPORT_RAW` when
//! the report's generator runs it): `nystrom.jsonl` (per block: rank, held-out error, time),
//! `spectrum.csv` (each eigenvalue μ of A with its eigenvector's shares in vp, vs and ρ, as
//! L u), `posterior.json`, and maps on the interior grid, (nz, nx), NaN off the free nodes:
//! `std-<η%>-<p>.npy` the posterior's standard deviation over the prior's, `corr-<η%>-<p>-<q>`
//! the correlation between p and q at the same node, `resolved-<η%>-<p>.npy` R a (`_start`),
//! `error-<p>.npy` the inversion's error (`_final`), `eigen-<i>-<p>.npy` the first
//! eigenvectors.
//!
//! `DISK_QUICK=1` shrinks a case to two shots a side, two iterations, two blocks and three
//! products a solve, to try it. `POSTERIOR_DEVICE=cuda` (or `opencl`) steps every run on the
//! GPU, with the CPU's bits, `POSTERIOR_STREAMS` products at a time (default 1); `host` runs
//! the GPU's kernels on the CPU, to check that. The machinery the LOH.1 section shares is in
//! `studies/posterior/`.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rayon::prelude::*;
use serde_json::json;
use vibe_rations::config::{Config, Parameter};
use vibe_rations::inversion::{Compute, Inversion, Observed, shared_operator};
use vibe_rations::model::Model;
use vibe_rations::npy;
use vibe_rations::simulation::Simulation;

mod posterior;
use posterior::*;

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
const CONTRAST: f64 = 0.2;
const DURATION: f64 = 1.1;
/// Receivers on the top and bottom lines, and on each side's (which stop short of the corners).
const ACROSS: usize = 56;
const DOWN: usize = 54;

/// The prior: its smoothing's σ (m) and its standard deviation.
const SMOOTHING: f64 = 80.0;
const PRIOR_STD: f64 = 0.1;
/// The prior's standard deviation for `_drawn`, whose truth is drawn from it. At 0.1, vp and vs
/// drawn apart would put vp/vs below √2 at a few per cent of the nodes; at 0.04 a draw stays
/// within the disk's ±20% (and so its time step and band) and its vp/vs above 1.45.
const DRAWN_STD: f64 = 0.04;
/// The noise levels, relative to each component's rms, that the posterior is written for.
const NOISE: [f64; 5] = [0.01, 0.03, 0.1, 0.3, 1.0];
/// The level the approximation must hold to: what it leaves out weighs less than one degree
/// of freedom there.
const STOP_NOISE: f64 = 0.03;
/// The data's band, to 2.5 f₀.
const BAND: f64 = 25.0;
/// The most products each of the resolution's solves may take.
const RESOLVE_PRODUCTS: usize = 40;
/// Eigenvectors whose curvature the full Hessian checks, by rank.
const CHECKED: [usize; 16] = [0, 1, 2, 3, 5, 7, 11, 15, 23, 31, 47, 63, 95, 127, 191, 255];

#[derive(Clone, Copy, PartialEq)]
enum Survey {
    Edges,
    Top,
}

fn quick() -> bool {
    std::env::var("DISK_QUICK").is_ok_and(|v| v == "1")
}

/// The most products a resolution solve may take: fewer to try a case.
fn resolve_products() -> usize {
    if quick() { 3 } else { RESOLVE_PRODUCTS }
}

/// The prior's smoothing: `POSTERIOR_SMOOTHING` (m) if set, to try others.
fn smoothing() -> f64 {
    std::env::var("POSTERIOR_SMOOTHING")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(SMOOTHING)
}

/// The most products the approximation may take: `POSTERIOR_RANK` if set.
fn max_rank(survey: Survey) -> usize {
    if let Some(r) = std::env::var("POSTERIOR_RANK")
        .ok()
        .and_then(|r| r.parse().ok())
    {
        return r;
    }
    match (quick(), survey) {
        (true, _) => 2 * BLOCK,
        (false, Survey::Edges) => 768,
        (false, Survey::Top) => 384,
    }
}

fn receivers(survey: Survey) -> usize {
    match survey {
        Survey::Top => ACROSS,
        Survey::Edges => 2 * ACROSS + 2 * DOWN,
    }
}

/// The four lines, as (fixed coordinate's axis, its value): z = top, z = bottom, x = left,
/// x = right.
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

/// The configuration: the homogeneous start, or with `contrast` the truth with its disk. As
/// `studies/hessian_disk.rs` writes it.
fn config(survey: Survey, contrast: Option<f64>) -> String {
    let points = INSIDE + 2 * LAYERS;
    let (near, far) = (
        LAYERS as f64 * H + CLEAR,
        (LAYERS + INSIDE - 1) as f64 * H - CLEAR,
    );
    let [vp, vs, rho] = BACKGROUND;
    let mut s = format!(
        r#"
        [grid]
        points = [{points}, 1, {points}]
        spacing = {H}
        [time]
        duration = {DURATION}
        [boundary]
        pml_width = {LAYERS}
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
    let per_side = if quick() { 2 } else { 8 };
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

struct Setup {
    inversion: Inversion,
    start: Model,
    truth: Model,
}

/// As `studies/hessian_disk.rs` sets an inversion up: the operator shared between the start and
/// the truth, the observed traces from the truth, the free nodes inside `FREE_RADIUS`.
fn setup(survey: Survey, contrast: f64, truth: Truth) -> Setup {
    let base = Path::new(".");
    let mut start_cfg = Config::from_toml(&config(survey, None)).unwrap();
    let mut truth_cfg = Config::from_toml(&config(survey, Some(contrast))).unwrap();
    let op = shared_operator(&start_cfg, &truth_cfg, base).unwrap();
    for c in [&mut start_cfg, &mut truth_cfg] {
        c.time.dt = Some(op.dt);
        c.boundary.pml_vp_max = Some(op.pml_vp_max);
        c.scheme.optimised_for = op.optimised_for;
    }
    let grid = Simulation::grid(&start_cfg).unwrap();
    let start = Model::from_config(grid, &start_cfg.model, base).unwrap();
    let truth = match truth {
        Truth::Disk => Model::from_config(grid, &truth_cfg.model, base).unwrap(),
        Truth::Drawn => drawn(&start, survey),
    };
    let observed: Vec<Observed> = (0..start_cfg.sources.len())
        .map(|s| {
            let mut sim =
                Simulation::with_model(&start_cfg.shot(s).unwrap(), truth.clone()).unwrap();
            sim.run(None, false).unwrap();
            sim.finish();
            sim.receivers.traces.into()
        })
        .collect();
    let settings = start_cfg.inversion.clone().unwrap();
    let mut inversion =
        Inversion::new(&start_cfg, start.clone(), observed, &settings, compute()).unwrap();
    let s = start.clone();
    inversion.hold(|n| distance(&s, n) <= FREE_RADIUS).unwrap();
    println!(
        "{} shots, Δt {:.4e} s, {} unknowns, misfit {:.6e}",
        inversion.shots().len(),
        op.dt,
        inversion.unknowns(),
        inversion.misfit()
    );
    Setup {
        inversion,
        start,
        truth,
    }
}

const PARAMETERS: [Parameter; 3] = [Parameter::Vp, Parameter::Vs, Parameter::Rho];

/// What the observed traces come from: the disk, or a draw from the prior.
#[derive(Clone, Copy, PartialEq)]
enum Truth {
    Disk,
    Drawn,
}

/// The start with x = `DRAWN_STD` L z at the free nodes, z white: a draw from the prior of
/// `_drawn`, the same on every machine.
fn drawn(start: &Model, survey: Survey) -> Model {
    let (nx, nz) = (start.grid.n[0], start.grid.n[2]);
    let free: Vec<usize> = (0..nx * nz)
        .filter(|&n| distance(start, n) <= FREE_RADIUS)
        .collect();
    let prior = Prior::new(nx, nz, free.clone(), H, smoothing());
    let mut normal = Normal(match survey {
        Survey::Edges => 0x5eed_0003,
        Survey::Top => 0x5eed_0004,
    });
    let z: Vec<f64> = (0..prior.len()).map(|_| normal.sample()).collect();
    let x = prior.apply(&z);
    let mut truth = start.clone();
    for (p, values) in [&mut truth.vp, &mut truth.vs, &mut truth.rho]
        .into_iter()
        .enumerate()
    {
        for (i, &n) in free.iter().enumerate() {
            let r = DRAWN_STD * x[p * free.len() + i];
            assert!(r.abs() < CONTRAST, "a draw beyond the disk's operator");
            values[n] = (values[n] as f64 * (1.0 + r)) as f32;
        }
    }
    let ratio = free
        .iter()
        .map(|&n| truth.vp[n] / truth.vs[n])
        .fold(f32::INFINITY, f32::min);
    assert!(ratio > 1.45, "vp/vs falls to {ratio}");
    truth
}

/// The free nodes, the same for every parameter, and their count.
fn nodes(s: &Setup) -> &[usize] {
    let free = s.inversion.free();
    assert_eq!(free.len(), 3);
    for (p, (q, n)) in PARAMETERS.iter().zip(free) {
        assert!(
            p == q && *n == free[0].1,
            "the parameters' free nodes differ"
        );
    }
    &free[0].1
}

/// A model's relative change from the start at the free nodes, as unknowns.
fn unknowns_of(s: &Setup, model: &Model) -> Vec<f64> {
    let mut x = Vec::with_capacity(s.inversion.unknowns());
    for p in PARAMETERS {
        let (v, v0) = (model.values(p), s.start.values(p));
        x.extend(nodes(s).iter().map(|&n| v[n] as f64 / v0[n] as f64 - 1.0));
    }
    x
}

/// The scores of `studies/hessian_disk.rs` for unknowns `r` against the truth's `a`, over the
/// free nodes within `within` of the centre.
fn scores(s: &Setup, r: &[f64], a: &[f64], within: f64) -> serde_json::Value {
    let nn = nodes(s).len();
    let keep: Vec<usize> = (0..nn)
        .filter(|&i| distance(&s.start, nodes(s)[i]) <= within)
        .collect();
    let part = |v: &[f64], p: usize| -> Vec<f64> { keep.iter().map(|&i| v[p * nn + i]).collect() };
    let mut out = serde_json::Map::new();
    for (k, name) in [(0, "vp"), (1, "vs")] {
        let (r, a) = (part(r, k), part(a, k));
        let e: Vec<f64> = r.iter().zip(&a).map(|(r, a)| r - a).collect();
        out.insert(format!("{name}_error"), json!(norm(&e) / norm(&a)));
        let c = dot(&r, &a) / (norm(&r) * norm(&a)).max(f64::MIN_POSITIVE);
        out.insert(format!("{name}_cosine"), json!(c));
    }
    out.insert(
        "rho_crosstalk".into(),
        json!(norm(&part(r, 2)) / norm(&part(a, 0))),
    );
    serde_json::Value::Object(out)
}

/// The data's weight c = N/η² for noise level `eta`.
fn data_weight(survey: Survey, eta: f64) -> f64 {
    receivers(survey) as f64 * 2.0 * BAND * DURATION / (eta * eta)
}

/// `out/hessian-posterior/<case>`, or under the report's raw directory when its generator
/// runs it.
fn out_dir(case: &str) -> PathBuf {
    let base = std::env::var_os("VIBE_RATIONS_REPORT_RAW")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("out/hessian-posterior"));
    let dir = base.join(case);
    fs::create_dir_all(&dir).unwrap();
    dir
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

fn percent(eta: f64) -> String {
    format!("{}", (eta * 100.0).round())
}

fn posterior(case: &str, survey: Survey, at_final: bool, truth: Truth) {
    let dir = out_dir(case);
    let clock = Instant::now();
    let sigma = match truth {
        Truth::Disk => PRIOR_STD,
        Truth::Drawn => DRAWN_STD,
    };
    let mut s = setup(survey, CONTRAST, truth);
    let a = unknowns_of(&s, &s.truth);
    let mut out = serde_json::Map::new();
    if at_final {
        let iterations = if quick() { 2 } else { 200 };
        for i in 1..=iterations {
            if s.inversion.iterate().unwrap().is_none() {
                println!("no step lowers the misfit after {} iterations", i - 1);
                break;
            }
        }
        println!(
            "L-BFGS: misfit {:.4e} after {:.0} s",
            s.inversion.misfit(),
            clock.elapsed().as_secs_f64()
        );
        out.insert("lbfgs_seconds".into(), json!(clock.elapsed().as_secs_f64()));
    }
    let model = s.inversion.model().clone();
    let x = unknowns_of(&s, &model);
    out.insert("misfit".into(), json!(s.inversion.misfit()));
    out.insert(
        "truth".into(),
        json!(if truth == Truth::Drawn {
            "drawn"
        } else {
            "disk"
        }),
    );
    out.insert(
        "model_scores".into(),
        json!({"target": scores(&s, &x, &a, TARGET_RADIUS),
               "free": scores(&s, &x, &a, FREE_RADIUS)}),
    );
    let grid = s.start.grid;
    let prior = Prior::new(grid.n[0], grid.n[2], nodes(&s).to_vec(), H, smoothing());
    let n = prior.len();
    let nn = prior.nodes.len();
    let product = |v: &[f64]| -> Vec<f64> {
        let g = s
            .inversion
            .gauss_newton_product(&model, &prior.apply(v))
            .unwrap();
        prior.transpose(&g)
    };

    // The low-rank approximation, a block at a time.
    let seed = match survey {
        Survey::Edges => 0x5eed_0001,
        Survey::Top => 0x5eed_0002,
    };
    let stop = sigma * sigma * data_weight(survey, STOP_NOISE);
    let Approximation {
        low,
        rank,
        kept,
        left_out: last_left_out,
        seconds: products_seconds,
    } = approximate(
        &product,
        n,
        seed,
        stop,
        max_rank(survey),
        &dir.join("nystrom.jsonl"),
    );
    out.insert("rank".into(), json!(rank));
    out.insert("kept".into(), json!(kept));
    out.insert("products".into(), json!(rank));
    out.insert("products_seconds".into(), json!(products_seconds));
    out.insert("shift".into(), json!(low.shift));
    out.insert("unknowns".into(), json!(s.inversion.unknowns()));
    out.insert("whitened".into(), json!(n));
    out.insert("prior_std".into(), json!(sigma));
    out.insert("smoothing".into(), json!(smoothing()));
    out.insert("receivers".into(), json!(receivers(survey)));
    out.insert("shots".into(), json!(s.inversion.shots().len()));
    out.insert("threads".into(), json!(rayon::current_num_threads()));
    out.insert(
        "device".into(),
        json!(match compute() {
            Compute::Cpu => "CPU".to_string(),
            #[cfg(unix)]
            Compute::Device(open) => open().unwrap().name(),
        }),
    );

    // The eigenvectors as model changes, L u, and their make-up.
    let w: Vec<Vec<f64>> = low.vectors.par_iter().map(|u| prior.apply(u)).collect();
    let mut spectrum = File::create(dir.join("spectrum.csv")).unwrap();
    writeln!(spectrum, "rank,mu,vp,vs,rho").unwrap();
    let shares: Vec<[f64; 3]> = w
        .iter()
        .map(|w| {
            let parts = [0, 1, 2].map(|p| norm(&w[p * nn..(p + 1) * nn]).powi(2));
            let total: f64 = parts.iter().sum();
            parts.map(|x| x / total)
        })
        .collect();
    for (i, (mu, f)) in low.values.iter().zip(&shares).enumerate() {
        writeln!(
            spectrum,
            "{},{mu:e},{:.6},{:.6},{:.6}",
            i + 1,
            f[0],
            f[1],
            f[2]
        )
        .unwrap();
    }
    for (i, w) in w.iter().take(4).enumerate() {
        for (p, q) in PARAMETERS.iter().enumerate() {
            let name = format!("eigen-{}-{}.npy", i + 1, q.name());
            write_map(&dir, &name, &prior, &w[p * nn..(p + 1) * nn]);
        }
    }

    // For the start, the resolution of the truth's anomaly: one product more.
    let resolution_source = (!at_final).then(|| {
        let ga = s.inversion.gauss_newton_product(&model, &a).unwrap();
        prior.transpose(&ga)
    });
    let error: Vec<f64> = x.iter().zip(&a).map(|(x, a)| x - a).collect();
    if at_final {
        for (p, q) in PARAMETERS.iter().enumerate() {
            let name = format!("error-{}.npy", q.name());
            write_map(&dir, &name, &prior, &error[p * nn..(p + 1) * nn]);
            if truth == Truth::Drawn {
                let name = format!("truth-{}.npy", q.name());
                write_map(&dir, &name, &prior, &a[p * nn..(p + 1) * nn]);
            }
        }
    }
    let target: Vec<bool> = prior
        .nodes
        .iter()
        .map(|&m| distance(&s.start, m) <= TARGET_RADIUS)
        .collect();
    // R a = L (σ²c A + I)⁻¹ σ²c Lᵀ G a, solved for each level by conjugate gradients on the
    // exact products, preconditioned by the approximation. Read off the eigenpairs alone,
    // through Uᵀ Lᵀ G a = M Uᵀ z (L z = a), it divides the tail's errors by small μ, and at 1%
    // a sharp disk under this prior came out 2.7 times too large.
    let resolutions: Option<Vec<(Vec<f64>, usize, f64)>> = resolution_source.as_ref().map(|g| {
        on_products(|| {
            NOISE
                .par_iter()
                .map(|&eta| {
                    let sc = sigma * sigma * data_weight(survey, eta);
                    resolve(&product, &low, g, sc, resolve_products())
                })
                .collect()
        })
    });
    let mut levels = serde_json::Map::new();
    for (level_index, eta) in NOISE.into_iter().enumerate() {
        let sc = sigma * sigma * data_weight(survey, eta);
        let d: Vec<f64> = low.values.iter().map(|m| sc * m / (1.0 + sc * m)).collect();
        let reduction: Vec<f64> = (0..3 * nn)
            .into_par_iter()
            .map(|j| d.iter().zip(&w).map(|(d, w)| d * w[j] * w[j]).sum())
            .collect();
        let variance: Vec<f64> = (0..3 * nn)
            .map(|j| (prior.variance[j % nn] - reduction[j]).max(0.0))
            .collect();
        let tag = percent(eta);
        let mut level = serde_json::Map::new();
        level.insert("weight".into(), json!(sc));
        // At most this many degrees of freedom lie beyond the approximation, by the last
        // held-out block's trace.
        level.insert(
            "left_out_dof".into(),
            json!(last_left_out.map(|t: f64| t * sc)),
        );
        level.insert("dof".into(), json!(d.iter().sum::<f64>()));
        for (p, q) in PARAMETERS.iter().enumerate() {
            let dof: f64 = d.iter().zip(&shares).map(|(d, f)| d * f[p]).sum();
            level.insert(format!("dof_{}", q.name()), json!(dof));
            let ratio: Vec<f64> = (0..nn)
                .map(|i| (variance[p * nn + i] / prior.variance[i]).sqrt())
                .collect();
            let mean = |keep: &dyn Fn(usize) -> bool| {
                let v: Vec<f64> = (0..nn).filter(|&i| keep(i)).map(|i| ratio[i]).collect();
                v.iter().sum::<f64>() / v.len() as f64
            };
            level.insert(
                format!("std_{}_target", q.name()),
                json!(mean(&|i| target[i])),
            );
            level.insert(format!("std_{}_free", q.name()), json!(mean(&|_| true)));
            write_map(&dir, &format!("std-{tag}-{}.npy", q.name()), &prior, &ratio);
        }
        for (p, q) in [(0, 1), (0, 2), (1, 2)] {
            let corr: Vec<f64> = (0..nn)
                .map(|i| {
                    let (jp, jq) = (p * nn + i, q * nn + i);
                    let cov = -d
                        .iter()
                        .zip(&w)
                        .map(|(d, w)| d * w[jp] * w[jq])
                        .sum::<f64>();
                    cov / (variance[jp] * variance[jq]).sqrt().max(f64::MIN_POSITIVE)
                })
                .collect();
            let name = format!("{}_{}", PARAMETERS[p].name(), PARAMETERS[q].name());
            let at_target: Vec<f64> = (0..nn).filter(|&i| target[i]).map(|i| corr[i]).collect();
            level.insert(
                format!("corr_{name}_target"),
                json!(at_target.iter().sum::<f64>() / at_target.len() as f64),
            );
            let file = format!(
                "corr-{tag}-{}-{}.npy",
                PARAMETERS[p].name(),
                PARAMETERS[q].name()
            );
            write_map(&dir, &file, &prior, &corr);
        }
        if let Some(solved) = &resolutions {
            let (y, products, residual) = &solved[level_index];
            let resolved = prior.apply(y);
            level.insert("resolved_products".into(), json!(products));
            level.insert("resolved_residual".into(), json!(residual));
            level.insert(
                "resolved".into(),
                json!({"target": scores(&s, &resolved, &a, TARGET_RADIUS),
                       "free": scores(&s, &resolved, &a, FREE_RADIUS)}),
            );
            for (p, q) in PARAMETERS.iter().enumerate() {
                let scaled: Vec<f64> = resolved[p * nn..(p + 1) * nn]
                    .iter()
                    .map(|r| r / CONTRAST)
                    .collect();
                write_map(
                    &dir,
                    &format!("resolved-{tag}-{}.npy", q.name()),
                    &prior,
                    &scaled,
                );
            }
        }
        if at_final {
            // The actual error in units of the posterior's standard deviation.
            let mut z = serde_json::Map::new();
            for (p, q) in PARAMETERS.iter().enumerate() {
                for (region, keep) in [("target", true), ("free", false)] {
                    let zs: Vec<f64> = (0..nn)
                        .filter(|&i| !keep || target[i])
                        .map(|i| {
                            let j = p * nn + i;
                            error[j] / (sigma * variance[j].sqrt()).max(f64::MIN_POSITIVE)
                        })
                        .collect();
                    let within = |k: f64| {
                        zs.iter().filter(|z| z.abs() <= k).count() as f64 / zs.len() as f64
                    };
                    let rms = (zs.iter().map(|z| z * z).sum::<f64>() / zs.len() as f64).sqrt();
                    z.insert(
                        format!("{}_{region}", q.name()),
                        json!({"rms": rms, "within_1": within(1.0), "within_2": within(2.0)}),
                    );
                }
            }
            level.insert("z".into(), serde_json::Value::Object(z));
        }
        println!("η {tag}%: {}", serde_json::Value::Object(level.clone()));
        levels.insert(tag, serde_json::Value::Object(level));
    }
    out.insert("levels".into(), serde_json::Value::Object(levels));

    // The full Hessian against Gauss–Newton's along some of the eigenvectors.
    let checked: Vec<usize> = CHECKED
        .iter()
        .copied()
        .filter(|&i| i < low.values.len())
        .take(if quick() { 2 } else { CHECKED.len() })
        .collect();
    let curvatures: Vec<serde_json::Value> = on_products(|| {
        checked
            .par_iter()
            .map(|&i| {
                let t = &w[i];
                let gn = dot(t, &s.inversion.gauss_newton_product(&model, t).unwrap());
                let full = dot(t, &s.inversion.hessian_product(&model, t).unwrap());
                json!({"rank": i + 1, "mu": low.values[i], "gauss_newton": gn, "full": full})
            })
            .collect()
    });
    for c in &curvatures {
        println!("{c}");
    }
    out.insert("curvature".into(), json!(curvatures));
    out.insert("seconds".into(), json!(clock.elapsed().as_secs_f64()));
    fs::write(
        dir.join("posterior.json"),
        serde_json::to_string_pretty(&serde_json::Value::Object(out)).unwrap(),
    )
    .unwrap();
}

#[test]
#[ignore]
fn edges_start() {
    posterior("edges_start", Survey::Edges, false, Truth::Disk);
}

#[test]
#[ignore]
fn edges_final() {
    posterior("edges_final", Survey::Edges, true, Truth::Disk);
}

#[test]
#[ignore]
fn top_start() {
    posterior("top_start", Survey::Top, false, Truth::Disk);
}

#[test]
#[ignore]
fn edges_drawn() {
    posterior("edges_drawn", Survey::Edges, true, Truth::Drawn);
}

#[test]
#[ignore]
fn top_drawn() {
    posterior("top_drawn", Survey::Top, true, Truth::Drawn);
}

#[test]
#[ignore]
fn top_final() {
    posterior("top_final", Survey::Top, true, Truth::Disk);
}

/// The linear algebra on a small matrix with a known spectrum: Nyström from enough random
/// products returns its eigenvalues; the eigen-decomposition and the prior behave.
#[test]
fn nystrom_recovers_a_known_spectrum() {
    let (n, rank) = (60, 8);
    let mut normal = Normal(7);
    let mut basis: Vec<Vec<f64>> = (0..rank)
        .map(|_| (0..n).map(|_| normal.sample()).collect())
        .collect();
    orthonormalize(&[], &mut basis);
    let values: Vec<f64> = (0..rank).map(|i| 10f64.powi(-i)).collect();
    let apply = |v: &[f64]| -> Vec<f64> {
        let mut out = vec![0.0; n];
        for (m, u) in values.iter().zip(&basis) {
            axpy(m * dot(u, v), u, &mut out);
        }
        out
    };
    let mut omega: Vec<Vec<f64>> = (0..12)
        .map(|_| (0..n).map(|_| normal.sample()).collect())
        .collect();
    orthonormalize(&[], &mut omega);
    for (i, a) in omega.iter().enumerate() {
        for (j, b) in omega.iter().enumerate() {
            let expected = if i == j { 1.0 } else { 0.0 };
            assert!((dot(a, b) - expected).abs() < 1e-12);
        }
    }
    let y: Vec<Vec<f64>> = omega.iter().map(|w| apply(w)).collect();
    let low = nystrom(&omega, &y);
    for (i, m) in values.iter().enumerate().take(6) {
        let got = low.values[i];
        assert!((got - m).abs() < 1e-5 * values[0], "μ{i} {got} against {m}");
        // Its eigenvector up to sign, turned by the shift where μ is small.
        let c = dot(&low.vectors[i], &basis[i]).abs();
        assert!(c > 1.0 - 1e-4 || *m < 1e-2, "eigenvector {i}: {c}");
    }
    // Held out, a new direction finds what is left.
    let mut more: Vec<Vec<f64>> = (0..4)
        .map(|_| (0..n).map(|_| normal.sample()).collect())
        .collect();
    orthonormalize(&omega, &mut more);
    let left = low.left_out(&more, &more.iter().map(|w| apply(w)).collect::<Vec<_>>());
    assert!(left.iter().all(|l| l.abs() < 1e-5), "{left:?}");

    // The resolution's solve against the exact one, with an approximation that misses some.
    let g: Vec<f64> = (0..n).map(|_| normal.sample()).collect();
    let sc = 1e3;
    let mut exact: Vec<f64> = g.iter().map(|g| sc * g).collect();
    for (m, u) in values.iter().zip(&basis) {
        axpy((sc / (1.0 + sc * m) - sc) * dot(u, &g), u, &mut exact);
    }
    let rough = LowRank {
        values: low.values[..1].to_vec(),
        vectors: low.vectors[..1].to_vec(),
        shift: low.shift,
    };
    let (y, products, residual) = resolve(&apply, &rough, &g, sc, RESOLVE_PRODUCTS);
    let error: Vec<f64> = y.iter().zip(&exact).map(|(y, e)| y - e).collect();
    assert!(
        norm(&error) < 1e-3 * norm(&exact),
        "{residual} after {products}"
    );
    assert!(
        (2..RESOLVE_PRODUCTS).contains(&products),
        "{products} products"
    );

    // The prior's square root and its transpose, and a unit variance far from the edges.
    let (nx, nz) = (101, 91);
    let nodes: Vec<usize> = (0..nx * nz).filter(|n| (n * 7) % 5 < 2).collect();
    let prior = Prior::new(nx, nz, nodes, H, smoothing());
    let z: Vec<f64> = (0..prior.len()).map(|_| normal.sample()).collect();
    let x: Vec<f64> = (0..3 * prior.nodes.len())
        .map(|_| normal.sample())
        .collect();
    let (lz, ltx) = (dot(&prior.apply(&z), &x), dot(&z, &prior.transpose(&x)));
    assert!(
        (lz - ltx).abs() < 1e-12 * lz.abs().max(1.0),
        "{lz} against {ltx}"
    );
    let centre = prior.nodes.iter().position(|&n| n == 45 * nx + 50).unwrap();
    assert!((prior.variance[centre] - 1.0).abs() < 1e-9);
    assert!(prior.variance[0] < 0.5);

    let (squares, v) = eigen(vec![2.0, 1.0, 1.0, 2.0], 2);
    assert!((squares[0] - 3.0).abs() < 1e-14 && (squares[1] - 1.0).abs() < 1e-14);
    assert!((v[0].abs() - 0.5f64.sqrt()).abs() < 1e-14);
    let l = cholesky(&[4.0, 2.0, 2.0, 5.0], 2).unwrap();
    assert_eq!(l, vec![2.0, 0.0, 1.0, 2.0]);
    assert!(cholesky(&[1.0, 2.0, 2.0, 1.0], 2).is_none());
}
