//! Newton's steps after L-BFGS's on the disk: do they take ρ's cross-talk out? `just
//! hessian-probe <case>` (`disk_probe::top_20_newton`, …; the research log's "Newton after
//! L-BFGS on the disk").
//!
//! `studies/hessian_disk.rs`'s disk, surveys, set-up and scores, copied rather than shared
//! because that file is what the report's `hessian/disk-*` experiments depend on: a vp and vs
//! anomaly of opposite signs and no ρ, so any change of ρ is cross-talk, inverted inside 400 m
//! from shots on all four sides (`edges_`) or the top alone (`top_`).
//!
//! Each case runs L-BFGS for 200 iterations, as that study's `_lbfgs` cases do (the same
//! models, which the case checks against the history it is given in `PROBE_CHECK`, if any),
//! and then spends the same work again in one of three ways, `PROBE_WORK` gradient runs over
//! the shots (480 by default):
//! - `_lbfgs`: more L-BFGS, the control;
//! - `_newton`: truncated Newton steps on the full Hessian's products, each with at most
//!   `PROBE_PRODUCTS` of them (20) to a relative residual of `PROBE_TOLERANCE` (0.01), from
//!   L-BFGS's model (`Inversion::newton_iterate`, which leaves L-BFGS's memory alone);
//! - `_gn`: the same on Gauss–Newton's products.
//!
//! A forward run costs 0.2508 of a gradient, a Gauss–Newton product 1.702 and a full one
//! 2.878 (the disk study's `disk_costs`, in the report's `hessian/disk-edges`). Every case
//! also writes the 3 × 3 blocks of the Hessian between Gaussian bumps of vp, vs and ρ at the
//! disk's centre, its right and top edges and 250 m right of the centre, Gauss–Newton and
//! full, at its last model (and `_newton` at L-BFGS's too): how the parameters couple where
//! the continuation starts and where it ends. They are not counted in the work.
//!
//! Out: `out/hessian-probe/<case>/` with `history.jsonl` (per iteration, as the disk study's,
//! with the phase, the work in gradients since the start and, among the scores, how ρ's
//! change lines up with vp's and vs's errors), the models after iterations 0, 200 and the
//! last, and `blocks.json`. `DISK_QUICK=1` shrinks a case to two shots a side, two
//! iterations of L-BFGS, a budget of 10 and one point's blocks, to try it.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::json;
use vibe_rations::config::{Config, Parameter};
use vibe_rations::inversion::{Compute, Curvature, Inversion, Observed, shared_operator};
use vibe_rations::maths;
use vibe_rations::model::Model;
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
/// L-BFGS's iterations before the continuation, as the disk study's `_lbfgs` cases.
const LBFGS: usize = 200;
/// Each kind of run's cost in gradient runs (the disk study's `disk_costs`).
const COST_FORWARD: f64 = 0.2508;
const COST_GAUSS_NEWTON: f64 = 1.702;
const COST_FULL: f64 = 2.878;

#[derive(Clone, Copy, PartialEq)]
enum Survey {
    Edges,
    Top,
}

fn quick() -> bool {
    std::env::var("DISK_QUICK").is_ok_and(|v| v == "1")
}

fn setting(name: &str, default: f64) -> f64 {
    std::env::var(name)
        .ok()
        .map(|v| {
            v.parse()
                .unwrap_or_else(|_| panic!("{name}={v} isn't a number"))
        })
        .unwrap_or(default)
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
/// `studies/hessian_disk.rs`'s, character for character.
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

/// The disk study's set-up: start, truth (sharing Δt, the layers' damping and the
/// coefficients' band), the truth's traces, and the inversion with the nodes inside
/// `FREE_RADIUS` free.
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

/// The disk study's scores of `model` over the free nodes `within` the radius, and how ρ's
/// change lines up with the errors of vp and vs: the cosines of r_ρ with r_vp - a_vp and with
/// r_vs - a_vs (r = m/m₀ - 1, a the truth's), near ±1 where ρ took up what the other missed.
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
    let cosine = |a: &[f64], b: &[f64]| dot(a, b) / (norm(a) * norm(b)).max(f64::MIN_POSITIVE);
    let mut out = serde_json::Map::new();
    let a_vp = rel(&s.truth, Parameter::Vp);
    let r_rho = rel(model, Parameter::Rho);
    for p in [Parameter::Vp, Parameter::Vs] {
        let (r, a) = (rel(model, p), rel(&s.truth, p));
        let e: Vec<f64> = r.iter().zip(&a).map(|(r, a)| r - a).collect();
        out.insert(format!("{}_error", p.name()), json!(norm(&e) / norm(&a)));
        out.insert(format!("{}_cosine", p.name()), json!(cosine(&r, &a)));
        out.insert(
            format!("rho_{}_error_cosine", p.name()),
            json!(cosine(&r_rho, &e)),
        );
    }
    out.insert("rho_crosstalk".into(), json!(norm(&r_rho) / norm(&a_vp)));
    serde_json::Value::Object(out)
}

fn out_dir(case: &str) -> PathBuf {
    let dir = PathBuf::from("out/hessian-probe").join(case);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn mkdir(dir: &Path) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    dir.to_path_buf()
}

/// Shot runs of each kind spent since the start's gradient (the observed traces and the
/// start's two gradients left out, as the report's `disk.py` leaves them out).
#[derive(Default, Clone, Copy)]
struct Work {
    forward: usize,
    gradient: usize,
    gauss_newton: usize,
    full: usize,
}

impl Work {
    /// In gradient runs over all the shots.
    fn gradients(&self, shots: usize) -> f64 {
        (self.forward as f64 * COST_FORWARD
            + self.gradient as f64
            + self.gauss_newton as f64 * COST_GAUSS_NEWTON
            + self.full as f64 * COST_FULL)
            / shots as f64
    }

    fn json(&self, shots: usize) -> serde_json::Value {
        json!({"forward": self.forward, "gradient": self.gradient,
               "gauss_newton": self.gauss_newton, "full": self.full,
               "gradients": self.gradients(shots)})
    }
}

struct Log {
    file: File,
    clock: Instant,
    first: f64,
}

impl Log {
    fn record(&mut self, s: &Setup, phase: &str, i: usize, work: Work, extra: serde_json::Value) {
        let model = s.inversion.model();
        let shots = s.inversion.shots().len();
        let target = scores(s, model, TARGET_RADIUS);
        let line = json!({
            "phase": phase,
            "iteration": i,
            "misfit": s.inversion.misfit(),
            "relative_misfit": s.inversion.misfit() / self.first,
            "seconds": self.clock.elapsed().as_secs_f64(),
            "work": work.json(shots),
            "target": target,
            "free": scores(s, model, FREE_RADIUS),
            "extra": extra,
        });
        writeln!(self.file, "{line}").unwrap();
        self.file.flush().unwrap();
        println!(
            "{phase} {i:4} work {:.1} misfit {:.4e} vp {:.4} vs {:.4} rho {:.4} {:.0} s",
            work.gradients(shots),
            s.inversion.misfit() / self.first,
            target["vp_error"].as_f64().unwrap(),
            target["vs_error"].as_f64().unwrap(),
            target["rho_crosstalk"].as_f64().unwrap(),
            self.clock.elapsed().as_secs_f64()
        );
    }
}

/// L-BFGS's misfits relative to the start's, one per line, from a column `misfit` of a CSV
/// such as the report's `top_20_lbfgs.csv`: the run to check this one's first iterations by.
fn check_against() -> Option<Vec<f64>> {
    let path = std::env::var_os("PROBE_CHECK")?;
    let text = fs::read_to_string(&path).unwrap();
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().unwrap().split(',').collect();
    let column = header.iter().position(|h| *h == "misfit").unwrap();
    Some(
        lines
            .map(|l| l.split(',').nth(column).unwrap().parse().unwrap())
            .collect(),
    )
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

/// The 3 × 3 blocks between the bumps of vp, vs and ρ at four points, Gauss–Newton's and the
/// full Hessian's, at the model as it stands, and their correlations C_ab / √(C_aa C_bb).
fn blocks(s: &Setup) -> serde_json::Value {
    let points = [
        ("centre", CENTRE, CENTRE),
        ("right", CENTRE + RADIUS, CENTRE),
        ("top", CENTRE, CENTRE - RADIUS),
        ("outside", CENTRE + 250.0, CENTRE),
    ];
    let points = if quick() { &points[..1] } else { &points[..] };
    let parameters = [Parameter::Vp, Parameter::Vs, Parameter::Rho];
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let model = s.inversion.model();
    let mut out = serde_json::Map::new();
    for kind in [Curvature::GaussNewton, Curvature::Full] {
        let name = match kind {
            Curvature::GaussNewton => "gn",
            Curvature::Full => "full",
        };
        for &(point, x, z) in points {
            let bumps: Vec<Vec<f64>> = parameters.iter().map(|&p| bump(s, p, x, z)).collect();
            let mut block = [[0.0; 3]; 3];
            for a in 0..3 {
                let column = match kind {
                    Curvature::GaussNewton => s.inversion.gauss_newton_product(model, &bumps[a]),
                    Curvature::Full => s.inversion.hessian_product(model, &bumps[a]),
                }
                .unwrap();
                for b in 0..3 {
                    block[a][b] = dot(&bumps[b], &column);
                }
            }
            let correlation = |a: usize, b: usize| {
                let c = 0.5 * (block[a][b] + block[b][a]);
                c / (block[a][a] * block[b][b]).abs().sqrt()
            };
            println!(
                "{name} {point}: vp-vs {:+.3} vp-rho {:+.3} vs-rho {:+.3}",
                correlation(0, 1),
                correlation(0, 2),
                correlation(1, 2)
            );
            out.insert(
                format!("{name}-{point}"),
                json!({"block": block, "vp_vs": correlation(0, 1),
                       "vp_rho": correlation(0, 2), "vs_rho": correlation(1, 2)}),
            );
        }
    }
    serde_json::Value::Object(out)
}

fn probe(case: &str, survey: Survey, contrast: f64, method: Option<Curvature>) {
    let dir = out_dir(case);
    let mut s = setup(survey, contrast);
    let shots = s.inversion.shots().len();
    let mut log = Log {
        file: File::create(dir.join("history.jsonl")).unwrap(),
        clock: Instant::now(),
        first: s.inversion.misfit(),
    };
    let mut work = Work::default();
    log.record(&s, "lbfgs", 0, work, json!({}));
    let lbfgs = if quick() { 2 } else { LBFGS };
    let check = check_against();
    for i in 1..=lbfgs {
        let it = s
            .inversion
            .iterate()
            .unwrap()
            .expect("L-BFGS stopped early");
        work.forward += it.trials * shots;
        work.gradient += shots;
        log.record(&s, "lbfgs", i, work, json!({"iteration": it}));
        if let Some(expected) = check.as_ref().and_then(|c| c.get(i)) {
            let got = s.inversion.misfit() / log.first;
            // The report's CSVs keep six significant digits.
            assert!(
                ((got - expected) / expected).abs() < 1e-5,
                "iteration {i}: misfit {got:.6e} against {expected:.6e} in PROBE_CHECK"
            );
        }
    }
    s.inversion
        .model()
        .write(&mkdir(&dir.join(format!("model-{lbfgs}"))))
        .unwrap();
    // The blocks are a probe, not part of the work; L-BFGS's model is the same in every case,
    // so only the Newton case takes them there.
    let mut all_blocks = serde_json::Map::new();
    if method == Some(Curvature::Full) {
        all_blocks.insert(format!("model-{lbfgs}"), blocks(&s));
    }
    let budget = work.gradients(shots) + setting("PROBE_WORK", if quick() { 10.0 } else { 480.0 });
    let products = setting("PROBE_PRODUCTS", 20.0) as usize;
    let tolerance = setting("PROBE_TOLERANCE", 0.01);
    let phase = match method {
        None => "lbfgs",
        Some(Curvature::GaussNewton) => "gn",
        Some(Curvature::Full) => "newton",
    };
    let mut i = lbfgs;
    let mut stopped = None;
    while work.gradients(shots) < budget {
        i += 1;
        let (it, extra) = match method {
            None => (s.inversion.iterate().unwrap(), json!({})),
            Some(curvature) => {
                let before = s.inversion.misfit();
                let (it, inner) = s
                    .inversion
                    .newton_iterate(curvature, products, tolerance)
                    .unwrap();
                match curvature {
                    Curvature::GaussNewton => work.gauss_newton += inner.products * shots,
                    Curvature::Full => work.full += inner.products * shots,
                }
                let actual = s.inversion.misfit() - before;
                (it, json!({"inner": inner, "actual": actual}))
            }
        };
        let Some(it) = it else {
            println!("no step lowers the misfit after iteration {}", i - 1);
            stopped = Some(i - 1);
            writeln!(log.file, "{}", json!({"stopped": i - 1, "extra": extra})).unwrap();
            break;
        };
        work.forward += it.trials * shots;
        work.gradient += shots;
        log.record(&s, phase, i, work, json!({"iteration": it, "more": extra}));
    }
    s.inversion
        .model()
        .write(&mkdir(&dir.join(format!("model-{i}"))))
        .unwrap();
    all_blocks.insert(format!("model-{}", stopped.unwrap_or(i)), blocks(&s));
    let out = json!({"blocks": all_blocks, "products": products, "tolerance": tolerance});
    fs::write(dir.join("blocks.json"), out.to_string()).unwrap();
}

macro_rules! cases {
    ($($name:ident: $survey:ident, $contrast:expr, $method:expr;)*) => {$(
        #[test]
        #[ignore]
        fn $name() {
            probe(stringify!($name), Survey::$survey, $contrast, $method);
        }
    )*};
}

cases! {
    top_20_lbfgs: Top, 0.2, None;
    top_20_newton: Top, 0.2, Some(Curvature::Full);
    top_20_gn: Top, 0.2, Some(Curvature::GaussNewton);
    edges_20_lbfgs: Edges, 0.2, None;
    edges_20_newton: Edges, 0.2, Some(Curvature::Full);
    edges_20_gn: Edges, 0.2, Some(Curvature::GaussNewton);
}
