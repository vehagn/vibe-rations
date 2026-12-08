//! What the Hessian adds, on a disk: `just hessian-disk <case>` (the research log's "What the
//! Hessian adds: a disk").
//!
//! A homogeneous Poisson solid (vp 3000 m/s, vs 1732 m/s, ρ 2500 kg/m³) in 2D, 1.2 km square
//! outside its layers at 10 m, with a disk 100 m in radius at the centre where vp is higher
//! and vs lower by the same fraction (`_2`: 2%, `_20`: 20%) and ρ unchanged. The inversion
//! starts from the homogeneous background and inverts vp, vs and ρ inside a circle 400 m in
//! radius about the disk (held fixed elsewhere, clear of the sources and receivers), so ρ's
//! change is cross-talk alone. Sources are 10 Hz Ricker forces, along x and z in turn, eight
//! a side, 50 m inside the layers; two-component receivers every 20 m on the same lines.
//! `edges_`: shots and receivers on all four sides. `top_`: on the top side alone, the top
//! still absorbing, so the two differ in aperture alone.
//!
//! The cases, for each survey and contrast:
//! - `_lbfgs`: L-BFGS as `invert` runs it, 200 iterations;
//! - `_gn`, `_newton`: truncated Newton on Gauss–Newton or full Hessian products
//!   (`Inversion::newton_iterate`), 12 iterations of at most 10 products each, to a relative
//!   residual of 0.1;
//! - `_gn5`, `_newton5`: the same, 24 iterations of at most 5 products each, to Eisenstat and
//!   Walker's adaptive tolerance (`Budget::Adaptive`);
//! - `_psf`: Hessian columns for Gaussian bumps (σ = 10 m) of each parameter at the disk's
//!   centre, its right and top edges and 250 m right of the centre: Gauss–Newton and full at
//!   the start, Gauss–Newton at the truth (no residual there, so the full one is the same).
//!   The 3 × 3 blocks between the parameters' bumps at each point say how they couple;
//! - `costs`: one forward run, gradient and product of each kind over the edges' shots, timed,
//!   to put the cases' work on one scale.
//!
//! Each case writes `out/hessian-disk/<case>/` (under `$VIBE_RATIONS_REPORT_RAW` when the
//! report's generator runs it): `history.jsonl` (per iteration: misfit, the
//! scores below, the work done so far, the inner solve), models after chosen iterations, and
//! for `_psf` the columns as `.npy` and `blocks.json`. Scores, over the disk and a 100 m margin
//! (`target`) and over every free node (`free`), with r = m/m₀ - 1 and the truth's a: the error
//! ratio ‖r - a‖/‖a‖ and cosine of r with a for vp and vs, and for ρ ‖r‖/‖a_vp‖.
//!
//! `DISK_QUICK=1` shrinks a case to two shots a side and two iterations, to try it.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::json;
use vibe_rations::config::{Config, Parameter};
use vibe_rations::inversion::{Compute, Curvature, Inversion, Observed, shared_operator};
use vibe_rations::maths;
use vibe_rations::model::Model;
use vibe_rations::npy;
use vibe_rations::simulation::Simulation;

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

#[derive(Clone, Copy, PartialEq)]
enum Survey {
    Edges,
    Top,
}

fn quick() -> bool {
    std::env::var("DISK_QUICK").is_ok_and(|v| v == "1")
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

/// The configuration: the homogeneous start, or with `contrast` the truth with its disk.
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
        duration = 1.1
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
        // The sides' lines stop a receiver short of the corners, which the top and bottom hold.
        let (from, to, count) = if axis == 2 {
            (near, far, 56)
        } else {
            (near + 20.0, far - 20.0, 54)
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

/// The start, the truth (with Δt, the layers' damping and the coefficients' band shared, as the
/// web page's synthetic inversions share them), the observed traces from the truth, and the
/// inversion from the start with the free nodes inside `FREE_RADIUS`.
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
        Inversion::new(&start_cfg, start.clone(), observed, &settings, Compute::Cpu).unwrap();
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

/// The scores of `model` over the nodes `within` the radius, among the free ones.
fn scores(s: &Setup, model: &Model, within: f64) -> serde_json::Value {
    let nodes: Vec<usize> = s.inversion.free()[0]
        .1
        .iter()
        .copied()
        .filter(|&n| distance(&s.start, n) <= within)
        .collect();
    let rel = |m: &Model, p: Parameter| -> Vec<f64> {
        let (v, v0) = (m.values(p), s.start.values(p));
        nodes
            .iter()
            .map(|&n| v[n] as f64 / v0[n] as f64 - 1.0)
            .collect()
    };
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let norm = |a: &[f64]| dot(a, a).sqrt();
    let mut out = serde_json::Map::new();
    let a_vp = rel(&s.truth, Parameter::Vp);
    for p in [Parameter::Vp, Parameter::Vs] {
        let (r, a) = (rel(model, p), rel(&s.truth, p));
        let e: Vec<f64> = r.iter().zip(&a).map(|(r, a)| r - a).collect();
        out.insert(format!("{}_error", p.name()), json!(norm(&e) / norm(&a)));
        let c = dot(&r, &a) / (norm(&r) * norm(&a)).max(f64::MIN_POSITIVE);
        out.insert(format!("{}_cosine", p.name()), json!(c));
    }
    out.insert(
        "rho_crosstalk".into(),
        json!(norm(&rel(model, Parameter::Rho)) / norm(&a_vp)),
    );
    serde_json::Value::Object(out)
}

/// `out/hessian-disk/<case>`, or under the report's raw directory when its generator runs it.
fn out_dir(case: &str) -> PathBuf {
    let base = std::env::var_os("VIBE_RATIONS_REPORT_RAW")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("out/hessian-disk"));
    let dir = base.join(case);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Shot runs of each kind spent so far.
#[derive(Default, Clone, Copy)]
struct Work {
    forward: usize,
    gradient: usize,
    gauss_newton: usize,
    full: usize,
}

impl Work {
    fn json(&self) -> serde_json::Value {
        json!({"forward": self.forward, "gradient": self.gradient,
               "gauss_newton": self.gauss_newton, "full": self.full})
    }
}

fn record(
    log: &mut File,
    s: &Setup,
    iteration: usize,
    seconds: f64,
    work: Work,
    extra: serde_json::Value,
) {
    let model = s.inversion.model();
    let line = json!({
        "iteration": iteration,
        "misfit": s.inversion.misfit(),
        "seconds": seconds,
        "work": work.json(),
        "target": scores(s, model, TARGET_RADIUS),
        "free": scores(s, model, FREE_RADIUS),
        "extra": extra,
    });
    writeln!(log, "{line}").unwrap();
    log.flush().unwrap();
    println!(
        "{iteration:4} misfit {:.4e} target {} {:.0} s",
        s.inversion.misfit(),
        line["target"],
        seconds
    );
}

/// Whether to keep the model after iteration `i`.
fn keep(i: usize) -> bool {
    matches!(i, 0..=3 | 5 | 8 | 12 | 20 | 30 | 50 | 75 | 100 | 150 | 200)
}

/// How hard each truncated Newton step solves its equations.
#[derive(Clone, Copy)]
enum Budget {
    /// At most 10 products, to a relative residual of 0.1, for 12 steps.
    Fixed,
    /// At most 5 products, to Eisenstat and Walker's (1996, `eisenstat1996`) second forcing
    /// term: the tolerance 0.9 (‖g‖/‖g′‖)² from the preconditioned norms of this step's
    /// gradient g and the last one's g′, safeguarded by 0.9 η′² and capped at 0.9, starting at
    /// 0.5; for 24 steps.
    Adaptive,
}

/// The gradient's norm in the preconditioner's metric, as `truncated_cg` measures residuals.
fn preconditioned_norm(inversion: &Inversion) -> f64 {
    let g = inversion.gradient();
    match inversion.preconditioner() {
        Some(p) => g.iter().zip(p).map(|(g, p)| g * g * p).sum::<f64>().sqrt(),
        None => g.iter().map(|g| g * g).sum::<f64>().sqrt(),
    }
}

fn invert(case: &str, survey: Survey, contrast: f64, method: Option<(Curvature, Budget)>) {
    let dir = out_dir(case);
    let clock = Instant::now();
    let mut s = setup(survey, contrast);
    let shots = s.inversion.shots().len();
    let mut log = File::create(dir.join("history.jsonl")).unwrap();
    // The observed traces and the start's gradient, twice (hold evaluates again).
    let mut work = Work {
        forward: shots,
        gradient: 2 * shots,
        ..Work::default()
    };
    record(
        &mut log,
        &s,
        0,
        clock.elapsed().as_secs_f64(),
        work,
        json!({}),
    );
    s.inversion
        .model()
        .write(&mkdir(&dir.join("model-0")))
        .unwrap();
    let iterations = match (quick(), method) {
        (true, _) => 2,
        (false, None) => 200,
        (false, Some((_, Budget::Fixed))) => 12,
        (false, Some((_, Budget::Adaptive))) => 24,
    };
    let (mut forcing, mut last_norm) = (0.5, preconditioned_norm(&s.inversion));
    for i in 1..=iterations {
        let (it, extra) = match method {
            None => (s.inversion.iterate().unwrap(), json!({})),
            Some((curvature, budget)) => {
                let before = s.inversion.misfit();
                let (products, tolerance) = match budget {
                    Budget::Fixed => (10, 0.1),
                    Budget::Adaptive => {
                        let norm = preconditioned_norm(&s.inversion);
                        if i > 1 {
                            let floor = 0.9 * forcing * forcing;
                            let next = 0.9 * (norm / last_norm).powi(2);
                            forcing = (if floor > 0.1 { next.max(floor) } else { next }).min(0.9);
                        }
                        last_norm = norm;
                        (5, forcing)
                    }
                };
                let (it, inner) = s
                    .inversion
                    .newton_iterate(curvature, products, tolerance)
                    .unwrap();
                match curvature {
                    Curvature::GaussNewton => work.gauss_newton += inner.products * shots,
                    Curvature::Full => work.full += inner.products * shots,
                }
                let actual = s.inversion.misfit() - before;
                (
                    it,
                    json!({"inner": inner, "actual": actual, "tolerance": tolerance}),
                )
            }
        };
        let Some(it) = it else {
            println!("no step lowers the misfit after {} iterations", i - 1);
            writeln!(log, "{}", json!({"stopped": i - 1, "extra": extra})).unwrap();
            break;
        };
        work.forward += it.trials * shots;
        work.gradient += shots;
        let extra = json!({"iteration": it, "more": extra});
        record(&mut log, &s, i, clock.elapsed().as_secs_f64(), work, extra);
        if keep(i) || i == iterations {
            s.inversion
                .model()
                .write(&mkdir(&dir.join(format!("model-{i}"))))
                .unwrap();
        }
    }
}

fn mkdir(dir: &Path) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    dir.to_path_buf()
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

fn point_spread(case: &str, survey: Survey, contrast: f64) {
    let dir = out_dir(case);
    let clock = Instant::now();
    let s = setup(survey, contrast);
    let points = [
        ("centre", CENTRE, CENTRE),
        ("right", CENTRE + RADIUS, CENTRE),
        ("top", CENTRE, CENTRE - RADIUS),
        ("outside", CENTRE + 250.0, CENTRE),
    ];
    let points = if quick() { &points[..1] } else { &points[..] };
    let parameters = [Parameter::Vp, Parameter::Vs, Parameter::Rho];
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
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
                let bumps: Vec<Vec<f64>> = parameters.iter().map(|&p| bump(&s, p, x, z)).collect();
                let mut block = [[0.0; 3]; 3];
                for (a, p) in parameters.iter().enumerate() {
                    let column = match kind {
                        Curvature::GaussNewton => {
                            s.inversion.gauss_newton_product(model, &bumps[a])
                        }
                        Curvature::Full => s.inversion.hessian_product(model, &bumps[a]),
                    }
                    .unwrap();
                    for b in 0..3 {
                        block[a][b] = dot(&bumps[b], &column);
                    }
                    let name = format!("{model_name}-{kind_name}-{point}-{}.npy", p.name());
                    let values: Vec<f32> = column.iter().map(|&v| v as f32).collect();
                    npy::write(&dir.join(name), &[values.len()], &values).unwrap();
                    println!(
                        "{model_name} {kind_name} {point} {}: {:.0} s",
                        p.name(),
                        clock.elapsed().as_secs_f64()
                    );
                }
                let key = format!("{model_name}-{kind_name}-{point}");
                println!("{key}: {block:?}");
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

fn costs() {
    let dir = out_dir("costs");
    let s = setup(Survey::Edges, 0.02);
    let model = s.start.clone();
    let v = bump(&s, Parameter::Vs, CENTRE, CENTRE);
    let time = |f: &dyn Fn()| {
        let t = Instant::now();
        f();
        t.elapsed().as_secs_f64()
    };
    let forward = time(&|| {
        s.inversion.misfit_of(&model).unwrap();
    });
    let gradient = time(&|| {
        s.inversion.evaluate(&model).unwrap();
    });
    let gauss_newton = time(&|| {
        s.inversion.gauss_newton_product(&model, &v).unwrap();
    });
    let full = time(&|| {
        s.inversion.hessian_product(&model, &v).unwrap();
    });
    let shots = s.inversion.shots().len() as f64;
    let out = json!({"forward": forward / shots, "gradient": gradient / shots,
                     "gauss_newton": gauss_newton / shots, "full": full / shots,
                     "threads": rayon::current_num_threads()});
    println!("seconds per shot: {out}");
    fs::write(dir.join("costs.json"), out.to_string()).unwrap();
}

macro_rules! cases {
    ($($name:ident: $survey:ident, $contrast:expr, $kind:tt;)*) => {$(
        #[test]
        #[ignore]
        fn $name() {
            cases!(@run $name, $survey, $contrast, $kind);
        }
    )*};
    (@run $name:ident, $survey:ident, $contrast:expr, lbfgs) => {
        invert(stringify!($name), Survey::$survey, $contrast, None)
    };
    (@run $name:ident, $survey:ident, $contrast:expr, gn) => {
        invert(stringify!($name), Survey::$survey, $contrast,
               Some((Curvature::GaussNewton, Budget::Fixed)))
    };
    (@run $name:ident, $survey:ident, $contrast:expr, gn5) => {
        invert(stringify!($name), Survey::$survey, $contrast,
               Some((Curvature::GaussNewton, Budget::Adaptive)))
    };
    (@run $name:ident, $survey:ident, $contrast:expr, newton) => {
        invert(stringify!($name), Survey::$survey, $contrast,
               Some((Curvature::Full, Budget::Fixed)))
    };
    (@run $name:ident, $survey:ident, $contrast:expr, newton5) => {
        invert(stringify!($name), Survey::$survey, $contrast,
               Some((Curvature::Full, Budget::Adaptive)))
    };
    (@run $name:ident, $survey:ident, $contrast:expr, psf) => {
        point_spread(stringify!($name), Survey::$survey, $contrast)
    };
}

cases! {
    edges_2_lbfgs: Edges, 0.02, lbfgs;
    edges_2_gn: Edges, 0.02, gn;
    edges_2_newton: Edges, 0.02, newton;
    edges_2_psf: Edges, 0.02, psf;
    edges_2_gn5: Edges, 0.02, gn5;
    edges_2_newton5: Edges, 0.02, newton5;
    edges_20_lbfgs: Edges, 0.2, lbfgs;
    edges_20_gn: Edges, 0.2, gn;
    edges_20_newton: Edges, 0.2, newton;
    edges_20_psf: Edges, 0.2, psf;
    edges_20_gn5: Edges, 0.2, gn5;
    edges_20_newton5: Edges, 0.2, newton5;
    top_2_lbfgs: Top, 0.02, lbfgs;
    top_2_gn: Top, 0.02, gn;
    top_2_newton: Top, 0.02, newton;
    top_2_psf: Top, 0.02, psf;
    top_2_gn5: Top, 0.02, gn5;
    top_2_newton5: Top, 0.02, newton5;
    top_20_lbfgs: Top, 0.2, lbfgs;
    top_20_gn: Top, 0.2, gn;
    top_20_newton: Top, 0.2, newton;
    top_20_psf: Top, 0.2, psf;
    top_20_gn5: Top, 0.2, gn5;
    top_20_newton5: Top, 0.2, newton5;
}

#[test]
#[ignore]
fn disk_costs() {
    costs();
}
