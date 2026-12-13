//! Transmission against reflection on the disk: what wells add, and what the Hessian says about
//! it. `just transmission <case>` (`transmission::crosswell_20_lbfgs`, …; the research log's
//! "Transmission on the disk").
//!
//! `studies/hessian_disk.rs`'s disk, start, set-up and scores, and `studies/hessian_posterior.rs`'s
//! posterior, copied rather than shared because the report's `hessian/disk-*` and
//! `hessian/posterior-*` experiments depend on those files: a Poisson solid in 2D, 1.2 km square
//! at 10 m, with a disk 100 m in radius where vp is higher and vs lower by the same fraction and
//! ρ unchanged, so any change of ρ is cross-talk; inverted from the homogeneous start inside
//! 400 m of the disk's centre. The four lines lie 50 m inside the layers; a line with sources
//! has eight, 10 Hz Ricker forces along z and x in turn, and a line with receivers has one every
//! 20 m recording vx and vz, as there. The surveys differ only in which lines hold what:
//! - `top`: sources and receivers on the top line, the top absorbing: reflection alone (the
//!   disk study's `top_`, the same runs bit for bit);
//! - `vsp`: sources on the top line, receivers down the left line, a well 550 m from the disk's
//!   centre: a walkaway VSP, which sees the disk in transmission from the sources beyond it
//!   and in reflection from those on the well's side;
//! - `crosswell`: sources down the left line, receivers down the right: transmission alone,
//!   through the disk;
//! - `edges`: sources and receivers on all four lines (the disk study's `edges_`).
//!
//! Scattering by ρ at fixed speeds vanishes straight ahead (the impedance changes, the travel
//! time doesn't), so transmission alone should leave ρ nearly unseen, and VSP between the two.
//!
//! The cases, for each survey:
//! - `_20_lbfgs`, `_2_lbfgs`: L-BFGS for 200 iterations against the disk at 20% and 2%, as the
//!   disk study's `_lbfgs` cases;
//! - `_psf`: the 3 × 3 blocks between Gaussian bumps (σ = 10 m) of vp, vs and ρ at the disk's
//!   centre, its right and top edges and 250 m right of the centre: Gauss–Newton and full at
//!   the start, Gauss–Newton at the truth (20%), as the disk study's `_psf`;
//! - `_start`: the linearised posterior at the start, as `hessian_posterior`'s `_start`: the
//!   prior smoothed over 80 m with σ = 0.1, a randomised Nyström approximation of the whitened
//!   Gauss–Newton Hessian (at most 384 products, 768 for `edges`), error bars, correlations,
//!   degrees of freedom by parameter, and the resolution R a of the 20% disk;
//! - `_final`: the same at L-BFGS's model after 200 iterations (20%), with its actual error
//!   against the error bars.
//!
//! Each case writes `out/transmission/<case>/` (`<case>/` under `VIBE_RATIONS_REPORT_RAW`
//! where that is set, as the report's `hessian/transmission-*` experiments set it):
//! `history.jsonl` and models (`_lbfgs`),
//! `blocks.json` (`_psf`), `posterior.json`, `nystrom.jsonl`, `spectrum.csv` and maps on the
//! interior grid, (nz, nx), NaN off the free nodes (`_start`, `_final`), named as the disk
//! study and `hessian_posterior` name theirs. `DISK_QUICK=1` shrinks a case to two shots a line,
//! two iterations, two blocks and three products a solve, to try it. `POSTERIOR_DEVICE=cuda`
//! (or `opencl`) steps every run on the GPU with the CPU's bits, `POSTERIOR_STREAMS` products
//! at a time.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rayon::prelude::*;
use serde_json::json;
use vibe_rations::config::{Config, Parameter};
use vibe_rations::inversion::{Compute, Curvature, Inversion, Observed, shared_operator};
use vibe_rations::maths;
use vibe_rations::model::Model;
use vibe_rations::npy;
use vibe_rations::simulation::Simulation;

#[path = "../posterior/mod.rs"]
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
const DURATION: f64 = 1.1;
/// Receivers on a horizontal line, and on a vertical one (which stops short of the corners).
const ACROSS: usize = 56;
const DOWN: usize = 54;

/// The posterior's prior: its smoothing's σ (m) and standard deviation, as `hessian_posterior`.
const SMOOTHING: f64 = 80.0;
const PRIOR_STD: f64 = 0.1;
/// The contrast the posterior's resolution and `_final` take.
const CONTRAST: f64 = 0.2;
const NOISE: [f64; 5] = [0.01, 0.03, 0.1, 0.3, 1.0];
const STOP_NOISE: f64 = 0.03;
const BAND: f64 = 25.0;
const RESOLVE_PRODUCTS: usize = 40;
const CHECKED: [usize; 16] = [0, 1, 2, 3, 5, 7, 11, 15, 23, 31, 47, 63, 95, 127, 191, 255];
const PARAMETERS: [Parameter; 3] = [Parameter::Vp, Parameter::Vs, Parameter::Rho];

fn quick() -> bool {
    std::env::var("DISK_QUICK").is_ok_and(|v| v == "1")
}

/// One of the four lines 50 m inside the layers.
#[derive(Clone, Copy, PartialEq)]
enum Line {
    Top,
    Bottom,
    Left,
    Right,
}

impl Line {
    /// The line as (its fixed coordinate's axis, that coordinate).
    fn at(self) -> (usize, f64) {
        let (near, far) = (
            LAYERS as f64 * H + CLEAR,
            (LAYERS + INSIDE - 1) as f64 * H - CLEAR,
        );
        match self {
            Line::Top => (2, near),
            Line::Bottom => (2, far),
            Line::Left => (0, near),
            Line::Right => (0, far),
        }
    }

    fn receivers(self) -> usize {
        if self.at().0 == 2 { ACROSS } else { DOWN }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Survey {
    Top,
    Vsp,
    Crosswell,
    Edges,
}

const ALL: [Line; 4] = [Line::Top, Line::Bottom, Line::Left, Line::Right];

impl Survey {
    /// The lines with sources, in the disk study's order.
    fn sources(self) -> &'static [Line] {
        match self {
            Survey::Top | Survey::Vsp => &[Line::Top],
            Survey::Crosswell => &[Line::Left],
            Survey::Edges => &ALL,
        }
    }

    /// The lines with receivers, in the disk study's order.
    fn receivers(self) -> &'static [Line] {
        match self {
            Survey::Top => &[Line::Top],
            Survey::Vsp => &[Line::Left],
            Survey::Crosswell => &[Line::Right],
            Survey::Edges => &ALL,
        }
    }

    fn receiver_count(self) -> usize {
        self.receivers().iter().map(|l| l.receivers()).sum()
    }

    /// The most products the posterior's approximation may take: `POSTERIOR_RANK` if set.
    fn max_rank(self) -> usize {
        if let Some(r) = std::env::var("POSTERIOR_RANK")
            .ok()
            .and_then(|r| r.parse().ok())
        {
            return r;
        }
        match (quick(), self) {
            (true, _) => 2 * BLOCK,
            (false, Survey::Edges) => 768,
            (false, _) => 384,
        }
    }

    /// The posterior's random seed: `hessian_posterior`'s for the surveys it has.
    fn seed(self) -> u64 {
        match self {
            Survey::Edges => 0x5eed_0001,
            Survey::Top => 0x5eed_0002,
            Survey::Vsp => 0x5eed_0005,
            Survey::Crosswell => 0x5eed_0006,
        }
    }
}

/// The configuration: the homogeneous start, or with `contrast` the truth with its disk. As
/// `studies/hessian_disk.rs` writes it for its two surveys.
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
    for line in survey.sources() {
        let (axis, at) = line.at();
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
    for line in survey.receivers() {
        let (axis, at) = line.at();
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

/// As the disk study sets an inversion up: the operator shared between the start and the
/// truth, the observed traces from the truth, the free nodes inside `FREE_RADIUS`; the runs
/// where `POSTERIOR_DEVICE` says.
fn setup(survey: Survey, contrast: f64) -> Setup {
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
    let truth = Model::from_config(grid, &truth_cfg.model, base).unwrap();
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
        "{} shots, {} receivers, Δt {:.4e} s, {} unknowns, misfit {:.6e}",
        inversion.shots().len(),
        survey.receiver_count(),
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

/// The free nodes, the same for every parameter.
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

/// The disk study's scores for unknowns `r` against the truth's `a`, over the free nodes
/// within `within` of the centre: the error ratio ‖r - a‖/‖a‖ and the cosine of r with a for
/// vp and vs, and ‖r_ρ‖/‖a_vp‖, ρ's cross-talk.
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

fn out_dir(case: &str) -> PathBuf {
    let base = std::env::var_os("VIBE_RATIONS_REPORT_RAW")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("out/transmission"));
    let dir = base.join(case);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn mkdir(dir: &Path) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    dir.to_path_buf()
}

/// Whether to keep the model after iteration `i`, as the disk study does.
fn keep(i: usize) -> bool {
    matches!(i, 0..=3 | 5 | 8 | 12 | 20 | 30 | 50 | 75 | 100 | 150 | 200)
}

/// L-BFGS for 200 iterations, as the disk study's `_lbfgs` cases, with the same history.
fn invert(case: &str, survey: Survey, contrast: f64) {
    let dir = out_dir(case);
    let clock = Instant::now();
    let mut s = setup(survey, contrast);
    let shots = s.inversion.shots().len();
    let a = unknowns_of(&s, &s.truth);
    let mut log = File::create(dir.join("history.jsonl")).unwrap();
    // The observed traces and the start's gradient, twice (hold evaluates again).
    let (mut forward, mut gradient) = (shots, 2 * shots);
    let mut record = |s: &Setup, i: usize, extra: serde_json::Value, f: usize, g: usize| {
        let x = unknowns_of(s, s.inversion.model());
        let line = json!({
            "iteration": i,
            "misfit": s.inversion.misfit(),
            "seconds": clock.elapsed().as_secs_f64(),
            "work": {"forward": f, "gradient": g, "gauss_newton": 0, "full": 0},
            "target": scores(s, &x, &a, TARGET_RADIUS),
            "free": scores(s, &x, &a, FREE_RADIUS),
            "extra": extra,
        });
        writeln!(log, "{line}").unwrap();
        log.flush().unwrap();
        println!(
            "{i:4} misfit {:.4e} target {} {:.0} s",
            s.inversion.misfit(),
            line["target"],
            clock.elapsed().as_secs_f64()
        );
    };
    record(&s, 0, json!({}), forward, gradient);
    s.inversion
        .model()
        .write(&mkdir(&dir.join("model-0")))
        .unwrap();
    let iterations = if quick() { 2 } else { 200 };
    for i in 1..=iterations {
        let Some(it) = s.inversion.iterate().unwrap() else {
            println!("no step lowers the misfit after {} iterations", i - 1);
            break;
        };
        forward += it.trials * shots;
        gradient += shots;
        record(
            &s,
            i,
            json!({"iteration": it, "more": {}}),
            forward,
            gradient,
        );
        if keep(i) || i == iterations {
            s.inversion
                .model()
                .write(&mkdir(&dir.join(format!("model-{i}"))))
                .unwrap();
        }
    }
}

/// A relative change of `p`, a Gaussian of σ = 10 m about (x, z), cut at 3σ, in the unknowns.
fn bump(s: &Setup, p: Parameter, x: f64, z: f64) -> Vec<f64> {
    let mut v = vec![0.0; s.inversion.unknowns()];
    let g = s.start.grid;
    let nx = g.n[0];
    let mut offset = 0;
    for (q, nodes) in s.inversion.free() {
        if *q == p {
            for (i, &n) in nodes.iter().enumerate() {
                let pos = g.position([n % nx, 0, n / nx]);
                let r2 = (pos[0] - x).powi(2) + (pos[2] - z).powi(2);
                if r2 <= 900.0 {
                    v[offset + i] = maths::exp(-r2 / 200.0);
                }
            }
        }
        offset += nodes.len();
    }
    v
}

/// The Hessian's columns for each parameter's bump at four points, and the 3 × 3 blocks they
/// span, as the disk study's `_psf`.
fn point_spread(case: &str, survey: Survey) {
    let dir = out_dir(case);
    let clock = Instant::now();
    let s = setup(survey, CONTRAST);
    let points = [
        ("centre", CENTRE, CENTRE),
        ("right", CENTRE + RADIUS, CENTRE),
        ("top", CENTRE, CENTRE - RADIUS),
        ("outside", CENTRE + 250.0, CENTRE),
    ];
    let points = if quick() { &points[..1] } else { &points[..] };
    let mut blocks = serde_json::Map::new();
    let at = [("start", &s.start), ("truth", &s.truth)];
    for (model_name, model) in at {
        let kinds: &[Curvature] = if model_name == "start" {
            &[Curvature::GaussNewton, Curvature::Full]
        } else {
            &[Curvature::GaussNewton]
        };
        for &kind in kinds {
            let kind_name = match kind {
                Curvature::GaussNewton => "gn",
                Curvature::Full => "full",
            };
            for &(point, x, z) in points {
                let bumps: Vec<Vec<f64>> = PARAMETERS.iter().map(|&p| bump(&s, p, x, z)).collect();
                let columns: Vec<Vec<f64>> = on_products(|| {
                    bumps
                        .par_iter()
                        .map(|b| {
                            match kind {
                                Curvature::GaussNewton => {
                                    s.inversion.gauss_newton_product(model, b)
                                }
                                Curvature::Full => s.inversion.hessian_product(model, b),
                            }
                            .unwrap()
                        })
                        .collect()
                });
                let mut block = [[0.0; 3]; 3];
                for (a, p) in PARAMETERS.iter().enumerate() {
                    for b in 0..3 {
                        block[a][b] = dot(&bumps[b], &columns[a]);
                    }
                    let name = format!("{model_name}-{kind_name}-{point}-{}.npy", p.name());
                    let values: Vec<f32> = columns[a].iter().map(|&v| v as f32).collect();
                    npy::write(&dir.join(name), &[values.len()], &values).unwrap();
                }
                let key = format!("{model_name}-{kind_name}-{point}");
                println!("{key}: {block:?} ({:.0} s)", clock.elapsed().as_secs_f64());
                blocks.insert(key, json!(block));
            }
        }
    }
    // Where each unknown lies, to put the columns back on the grid.
    let g = s.start.grid;
    let mut layout = Vec::new();
    for (p, nodes) in s.inversion.free() {
        for &n in nodes {
            layout.push(json!([p.name(), n % g.n[0], n / g.n[0]]));
        }
    }
    let out = json!({"blocks": blocks, "unknowns": layout, "grid": [g.n[0], g.n[2]]});
    fs::write(dir.join("blocks.json"), out.to_string()).unwrap();
}

/// The data's weight c = N/η² for noise level `eta`: 2BT independent samples a trace, as
/// `hessian_posterior` has it.
fn data_weight(survey: Survey, eta: f64) -> f64 {
    survey.receiver_count() as f64 * 2.0 * BAND * DURATION / (eta * eta)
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

/// `hessian_posterior`'s `posterior` for the disk truth, at the start or after 200 iterations
/// of L-BFGS.
fn posterior(case: &str, survey: Survey, at_final: bool) {
    let dir = out_dir(case);
    let clock = Instant::now();
    let sigma = PRIOR_STD;
    let mut s = setup(survey, CONTRAST);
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
    out.insert("truth".into(), json!("disk"));
    out.insert(
        "model_scores".into(),
        json!({"target": scores(&s, &x, &a, TARGET_RADIUS),
               "free": scores(&s, &x, &a, FREE_RADIUS)}),
    );
    let grid = s.start.grid;
    let prior = Prior::new(grid.n[0], grid.n[2], nodes(&s).to_vec(), H, SMOOTHING);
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
        survey.seed(),
        stop,
        survey.max_rank(),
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
    out.insert("smoothing".into(), json!(SMOOTHING));
    out.insert("receivers".into(), json!(survey.receiver_count()));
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
        }
    }
    let target: Vec<bool> = prior
        .nodes
        .iter()
        .map(|&m| distance(&s.start, m) <= TARGET_RADIUS)
        .collect();
    let resolve_products = if quick() { 3 } else { RESOLVE_PRODUCTS };
    let resolutions: Option<Vec<(Vec<f64>, usize, f64)>> = resolution_source.as_ref().map(|g| {
        on_products(|| {
            NOISE
                .par_iter()
                .map(|&eta| {
                    let sc = sigma * sigma * data_weight(survey, eta);
                    resolve(&product, &low, g, sc, resolve_products)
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

macro_rules! cases {
    ($($name:ident: $survey:ident, $kind:tt;)*) => {$(
        #[test]
        #[ignore]
        fn $name() {
            cases!(@run $name, $survey, $kind);
        }
    )*};
    (@run $name:ident, $survey:ident, lbfgs20) => {
        invert(stringify!($name), Survey::$survey, 0.2)
    };
    (@run $name:ident, $survey:ident, lbfgs2) => {
        invert(stringify!($name), Survey::$survey, 0.02)
    };
    (@run $name:ident, $survey:ident, psf) => {
        point_spread(stringify!($name), Survey::$survey)
    };
    (@run $name:ident, $survey:ident, start) => {
        posterior(stringify!($name), Survey::$survey, false)
    };
    (@run $name:ident, $survey:ident, last) => {
        posterior(stringify!($name), Survey::$survey, true)
    };
}

cases! {
    top_20_lbfgs: Top, lbfgs20;
    top_2_lbfgs: Top, lbfgs2;
    top_psf: Top, psf;
    top_start: Top, start;
    top_final: Top, last;
    vsp_20_lbfgs: Vsp, lbfgs20;
    vsp_2_lbfgs: Vsp, lbfgs2;
    vsp_psf: Vsp, psf;
    vsp_start: Vsp, start;
    vsp_final: Vsp, last;
    crosswell_20_lbfgs: Crosswell, lbfgs20;
    crosswell_2_lbfgs: Crosswell, lbfgs2;
    crosswell_psf: Crosswell, psf;
    crosswell_start: Crosswell, start;
    crosswell_final: Crosswell, last;
    edges_20_lbfgs: Edges, lbfgs20;
    edges_2_lbfgs: Edges, lbfgs2;
    edges_psf: Edges, psf;
    edges_start: Edges, start;
    edges_final: Edges, last;
}
