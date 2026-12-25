//! Truncated Newton against L-BFGS where waves scatter many times: `just hessian-contrast
//! <case>` (`contrast::edges_pair_100_newton`, …; the research log's "Newton where the waves
//! scatter many times").
//!
//! The disk study (`studies/hessian_disk.rs`) found L-BFGS ahead of truncated Gauss–Newton and
//! full Newton at equal work, on one disk 20% from the background at most, which scatters
//! weakly. Métivier et al. (2013) found the opposite on two concrete foundations, 4000 m/s in
//! soil of 300 m/s, seen from all sides: only full Newton converged, as the waves the
//! foundations scatter back and forth make the full Hessian indefinite, which neither L-BFGS's
//! curvature nor Gauss–Newton's can be. This study asks the disk study's question of a target
//! like theirs, with everything else the disk study's: the Poisson solid (vp 3000 m/s, vs
//! 1732 m/s, ρ 2500 kg/m³), the 1.2 km square at 10 m, the shots and receivers, the free
//! circle 400 m in radius, the misfit, the preconditioner and the cost of each kind of run.
//!
//! The target (`Target::Pair`): two disks 60 m in radius whose centres lie 100 m left and right
//! of the square's centre, 80 m of background between them, faster in vp and vs by the same
//! fraction (`_50`: by half, `_100`: twice as fast) and ρ unchanged, so that ρ's change is
//! cross-talk alone. `Target::Disk` is the disk study's disk (vp up, vs down), for comparison.
//! The pair's inversions may take vp and vs to 2.5 times the background (vp no faster than
//! the time step allows), ρ from half to twice it.
//!
//! The cases:
//! - `nonlinearity_disk_20`, `nonlinearity_pair_{20,50,100}`: how far each target's data are
//!   from linear in the model, from all four sides and from the top. The Born error
//!   ‖Δd - J Δm‖/‖Δd‖ over every trace of every shot, Δm the truth less the start and Δd the
//!   truth's traces less the start's; the misfit along the straight path from the start
//!   (t = 0) to the truth (t = 1); and the curvature along it, aᵀGa and aᵀHa for the truth's
//!   unknowns a, with what the quadratic models f₀ + t gᵀa + ½ t² aᵀHa predict at the truth,
//!   where the misfit is 0, and the t where they put their least.
//! - `{edges,top}_pair_{50,100}_{lbfgs,gn,newton}`: L-BFGS as `invert` runs it, or truncated
//!   Newton steps on Gauss–Newton's or the full Hessian's products (`Inversion::newton_iterate`,
//!   at most 10 products a step to a relative residual of 0.1, as the disk study's `_gn` and
//!   `_newton`), until the work reaches `CONTRAST_WORK` gradient runs per shot (250 by
//!   default, about what the disk study's 200 iterations of L-BFGS cost). The models' 3 × 3
//!   blocks of both Hessians between bumps of vp, vs and ρ at each disk's centre, the gap
//!   between them and 250 m outside, at the start and at the end, are not counted in the work.
//!
//! Out: `out/hessian-contrast/<case>/`: for the nonlinearity cases `nonlinearity.json`; for the
//! inversions `history.jsonl` (per iteration the misfit, the work in gradient runs per shot,
//! the inner solve, and the scores over the target, within 200 m of the centre, and over every
//! free node: vp's and vs's error ratio ‖r - a‖/‖a‖ and cosine with a, ρ's cross-talk
//! ‖r_ρ‖/‖a_vp‖, and inside the disks the fraction of the truth's mean change vp and vs
//! recover, with r = m/m₀ - 1), models after chosen iterations and `blocks.json`.
//! `CONTRAST_QUICK=1` shrinks a case to two shots a side, two iterations or a work of 30, and
//! one point's blocks, to try it.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::json;
use vibe_rations::born::{Change, born};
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
/// Sources and receivers lie this far inside the layers.
const CLEAR: f64 = 50.0;
const FREE_RADIUS: f64 = 400.0;
const TARGET_RADIUS: f64 = 200.0;
const BACKGROUND: [f64; 3] = [3000.0, 1732.0, 2500.0];
/// The disk study's disk.
const DISK_RADIUS: f64 = 100.0;
/// Each of the pair's disks, and how far its centre lies from the square's.
const PAIR_RADIUS: f64 = 60.0;
const PAIR_OFFSET: f64 = 100.0;
/// How far the pair's inversions may take vp and vs, as multiples of the background.
const PAIR_RANGE: f64 = 2.5;
/// Each kind of run's cost in gradient runs (the disk study's `disk_costs`, in the report's
/// `hessian/disk-edges`), as `disk_probe` counts them.
const COST_FORWARD: f64 = 0.2508;
const COST_GAUSS_NEWTON: f64 = 1.702;
const COST_FULL: f64 = 2.878;
/// Each case's work, in gradient runs per shot, unless `CONTRAST_WORK` says otherwise.
const WORK: f64 = 250.0;

#[derive(Clone, Copy, PartialEq)]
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

#[derive(Clone, Copy, PartialEq)]
enum Target {
    /// The disk study's disk: vp faster and vs slower by the fraction, ρ unchanged.
    Disk(f64),
    /// Two disks faster in vp and vs by the fraction, ρ unchanged.
    Pair(f64),
}

impl Target {
    /// The disks, as (x, z, radius), and the truth's vp and vs there.
    fn disks(self) -> (Vec<[f64; 3]>, [f64; 2]) {
        let [vp, vs, _] = BACKGROUND;
        match self {
            Target::Disk(c) => (
                vec![[CENTRE, CENTRE, DISK_RADIUS]],
                [vp * (1.0 + c), vs * (1.0 - c)],
            ),
            Target::Pair(c) => (
                vec![
                    [CENTRE - PAIR_OFFSET, CENTRE, PAIR_RADIUS],
                    [CENTRE + PAIR_OFFSET, CENTRE, PAIR_RADIUS],
                ],
                [vp * (1.0 + c), vs * (1.0 + c)],
            ),
        }
    }

    /// Whether (x, z) lies inside one of the disks.
    fn inside(self, x: f64, z: f64) -> bool {
        self.disks()
            .0
            .iter()
            .any(|&[cx, cz, r]| (x - cx).powi(2) + (z - cz).powi(2) <= r * r)
    }
}

fn quick() -> bool {
    std::env::var("CONTRAST_QUICK").is_ok_and(|v| v == "1")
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

/// The configuration: the homogeneous start, or with `target` the truth. The disk study's,
/// but for the target and, for the pair, the bounds.
fn config(survey: Survey, target: Target, truth: bool) -> String {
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
    if truth {
        let (disks, [vp, vs]) = target.disks();
        for [x, z, r] in disks {
            s += &format!(
                "[[model.sphere]]\ncenter = [{x}, 0.0, {z}]\nradius = {r}\n\
                 vp = {vp}\nvs = {vs}\nrho = {rho}\n"
            );
        }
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
    if let Target::Pair(_) = target {
        s += &format!(
            "vp_range = [{}, {}]\nvs_range = [{}, {}]\nrho_range = [{}, {}]\n",
            0.5 * vp,
            PAIR_RANGE * vp,
            0.5 * vs,
            PAIR_RANGE * vs,
            0.5 * rho,
            2.0 * rho
        );
    }
    s
}

/// Interior node `n`'s position, (x, z).
fn position(model: &Model, n: usize) -> [f64; 2] {
    let g = model.grid;
    let nx = g.n[0];
    let p = g.position([n % nx, 0, n / nx]);
    [p[0], p[2]]
}

/// Interior node `n`'s distance from the square's centre.
fn distance(model: &Model, n: usize) -> f64 {
    let [x, z] = position(model, n);
    ((x - CENTRE).powi(2) + (z - CENTRE).powi(2)).sqrt()
}

struct Setup {
    target: Target,
    inversion: Inversion,
    start: Model,
    truth: Model,
    dt: f64,
}

/// The start, the truth (sharing Δt, the layers' damping and the coefficients' band, as the
/// disk study's do), the truth's traces, and the inversion with the nodes inside
/// `FREE_RADIUS` free.
fn setup(survey: Survey, target: Target) -> Setup {
    let base = Path::new(".");
    let mut start_cfg = Config::from_toml(&config(survey, target, false)).unwrap();
    let mut truth_cfg = Config::from_toml(&config(survey, target, true)).unwrap();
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
        target,
        inversion,
        start,
        truth,
        dt: op.dt,
    }
}

/// The truth in the unknowns: m/m₀ - 1 at every free node.
fn truth_unknowns(s: &Setup) -> Vec<f64> {
    let mut a = Vec::with_capacity(s.inversion.unknowns());
    for (p, nodes) in s.inversion.free() {
        let (v, v0) = (s.truth.values(*p), s.start.values(*p));
        a.extend(nodes.iter().map(|&n| v[n] as f64 / v0[n] as f64 - 1.0));
    }
    a
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// The scores of `model` over the free nodes `within` the radius: vp's and vs's error ratios
/// and cosines with the truth, ρ's cross-talk, the cosines of r_ρ with vp's and vs's errors
/// (near ±1 where ρ took up what the other missed), and the fraction of the truth's mean
/// change inside the disks that vp and vs recover there.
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
    let norm = |a: &[f64]| dot(a, a).sqrt();
    let cosine = |a: &[f64], b: &[f64]| dot(a, b) / (norm(a) * norm(b)).max(f64::MIN_POSITIVE);
    let inside: Vec<bool> = nodes
        .iter()
        .map(|&n| {
            let [x, z] = position(&s.start, n);
            s.target.inside(x, z)
        })
        .collect();
    let mean_inside = |r: &[f64]| {
        let (sum, count) = r
            .iter()
            .zip(&inside)
            .filter(|(_, i)| **i)
            .fold((0.0, 0usize), |(s, c), (r, _)| (s + r, c + 1));
        sum / count.max(1) as f64
    };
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
        out.insert(
            format!("{}_recovered", p.name()),
            json!(mean_inside(&r) / mean_inside(&a)),
        );
    }
    out.insert("rho_crosstalk".into(), json!(norm(&r_rho) / norm(&a_vp)));
    serde_json::Value::Object(out)
}

fn out_dir(case: &str) -> PathBuf {
    let dir = PathBuf::from("out/hessian-contrast").join(case);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn mkdir(dir: &Path) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    dir.to_path_buf()
}

/// How far a target's data are from linear in the model, from one survey.
fn nonlinear(survey: Survey, target: Target) -> serde_json::Value {
    let clock = Instant::now();
    let s = setup(survey, target);
    let f0 = s.inversion.misfit();
    let a = truth_unknowns(&s);

    // The Born error: the truth's traces less the start's against J Δm, over every shot.
    let n = s.start.vp.len();
    let change = |p: Parameter| -> Vec<f64> {
        let (v, v0) = (s.truth.values(p), s.start.values(p));
        (0..n).map(|i| v[i] as f64 - v0[i] as f64).collect()
    };
    let (dvp, dvs, drho) = (
        change(Parameter::Vp),
        change(Parameter::Vs),
        change(Parameter::Rho),
    );
    let change = Change::from_velocities(&s.start, [&dvp, &dvs, &drho]);
    let (mut scattered, mut left) = (0.0f64, 0.0f64);
    for shot in s.inversion.shots() {
        let mut sim = Simulation::with_model(&shot.config, s.start.clone()).unwrap();
        let linear = born(&mut sim, &change).unwrap();
        let traces = shot
            .observed
            .iter()
            .zip(&sim.receivers.traces)
            .zip(&linear.traces);
        for ((observed, start), linear) in traces {
            for ((&d, &d0), &j) in observed.iter().zip(start).zip(linear) {
                let delta = d as f64 - d0 as f64;
                scattered += delta * delta;
                left += (delta - j as f64).powi(2);
            }
        }
    }
    let born_error = (left / scattered).sqrt();
    println!(
        "{} Born error {born_error:.4} ({:.0} s)",
        survey.name(),
        clock.elapsed().as_secs_f64()
    );

    // The misfit along the straight path from the start to the truth.
    let path: Vec<[f64; 2]> = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 1.0, 1.2]
        .iter()
        .map(|&t| {
            let x: Vec<f64> = a.iter().map(|v| t * v).collect();
            let f = s.inversion.misfit_of(&s.inversion.model_at(&x)).unwrap();
            println!("{} t {t:.1}: misfit {:.4e}", survey.name(), f / f0);
            [t, f / f0]
        })
        .collect();

    // The curvature along it, and what the quadratic models predict.
    let ga = dot(s.inversion.gradient(), &a);
    let gauss_newton = dot(&a, &s.inversion.gauss_newton_product(&s.start, &a).unwrap());
    let full = dot(&a, &s.inversion.hessian_product(&s.start, &a).unwrap());
    let quadratic = |curvature: f64| {
        json!({
            "curvature": curvature / f0,
            "at_truth": (f0 + ga + 0.5 * curvature) / f0,
            "least_at": if curvature > 0.0 { json!(-ga / curvature) } else { json!(null) },
        })
    };
    let out = json!({
        "survey": survey.name(),
        "dt": s.dt,
        "misfit": f0,
        "born_error": born_error,
        "path": path,
        "slope": ga / f0,
        "gauss_newton": quadratic(gauss_newton),
        "full": quadratic(full),
        "seconds": clock.elapsed().as_secs_f64(),
    });
    println!("{out}");
    out
}

fn nonlinearity(case: &str, target: Target) {
    let dir = out_dir(case);
    let surveys = [Survey::Edges, Survey::Top];
    let out: Vec<serde_json::Value> = surveys.iter().map(|&s| nonlinear(s, target)).collect();
    fs::write(dir.join("nonlinearity.json"), json!(out).to_string()).unwrap();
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
    /// In gradient runs per shot.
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
    fn record(&mut self, s: &Setup, i: usize, work: Work, extra: serde_json::Value) {
        let model = s.inversion.model();
        let shots = s.inversion.shots().len();
        let target = scores(s, model, TARGET_RADIUS);
        let line = json!({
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
            "{i:4} work {:.1} misfit {:.4e} vp {:.4} ({:.3}) vs {:.4} ({:.3}) rho {:.4} {:.0} s",
            work.gradients(shots),
            s.inversion.misfit() / self.first,
            target["vp_error"].as_f64().unwrap(),
            target["vp_recovered"].as_f64().unwrap(),
            target["vs_error"].as_f64().unwrap(),
            target["vs_recovered"].as_f64().unwrap(),
            target["rho_crosstalk"].as_f64().unwrap(),
            self.clock.elapsed().as_secs_f64()
        );
    }
}

/// A relative change of `p`, a Gaussian of σ = 10 m about (x, z), cut at 3σ, in the unknowns.
fn bump(s: &Setup, p: Parameter, x: f64, z: f64) -> Vec<f64> {
    let mut v = vec![0.0; s.inversion.unknowns()];
    let mut offset = 0;
    for (q, nodes) in s.inversion.free() {
        if *q == p {
            for (i, &n) in nodes.iter().enumerate() {
                let [px, pz] = position(&s.start, n);
                let r2 = (px - x).powi(2) + (pz - z).powi(2);
                if r2 <= 900.0 {
                    v[offset + i] = maths::exp(-r2 / 200.0);
                }
            }
        }
        offset += nodes.len();
    }
    v
}

/// The 3 × 3 blocks between the bumps of vp, vs and ρ at each disk's centre, midway between
/// them and 250 m right of the square's centre, Gauss–Newton's and the full Hessian's, at the
/// model as it stands, and their correlations C_ab / √|C_aa C_bb|.
fn blocks(s: &Setup) -> serde_json::Value {
    let points = [
        ("left", CENTRE - PAIR_OFFSET, CENTRE),
        ("gap", CENTRE, CENTRE),
        ("right", CENTRE + PAIR_OFFSET, CENTRE),
        ("outside", CENTRE + 250.0, CENTRE),
    ];
    let points = if quick() { &points[..1] } else { &points[..] };
    let parameters = [Parameter::Vp, Parameter::Vs, Parameter::Rho];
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
                "{name} {point}: diagonal {:.3e} {:.3e} {:.3e}, vp-vs {:+.3} vp-rho {:+.3} \
                 vs-rho {:+.3}",
                block[0][0],
                block[1][1],
                block[2][2],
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

/// Whether to keep the model after iteration `i`.
fn keep(i: usize) -> bool {
    matches!(i, 0..=3 | 5 | 8 | 12 | 20 | 30 | 50 | 75 | 100 | 150 | 200)
}

fn invert(case: &str, survey: Survey, target: Target, method: Option<Curvature>) {
    let dir = out_dir(case);
    let mut s = setup(survey, target);
    let shots = s.inversion.shots().len();
    let mut log = Log {
        file: File::create(dir.join("history.jsonl")).unwrap(),
        clock: Instant::now(),
        first: s.inversion.misfit(),
    };
    let mut work = Work::default();
    log.record(&s, 0, work, json!({}));
    s.inversion
        .model()
        .write(&mkdir(&dir.join("model-0")))
        .unwrap();
    let mut all_blocks = serde_json::Map::new();
    if method == Some(Curvature::Full) && !quick() {
        all_blocks.insert("model-0".into(), blocks(&s));
    }
    let budget = setting("CONTRAST_WORK", if quick() { 30.0 } else { WORK });
    let mut i = 0;
    let mut stopped = None;
    while work.gradients(shots) < budget {
        i += 1;
        let (it, extra) = match method {
            None => (s.inversion.iterate().unwrap(), json!({})),
            Some(curvature) => {
                let before = s.inversion.misfit();
                let (it, inner) = s.inversion.newton_iterate(curvature, 10, 0.1).unwrap();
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
        log.record(&s, i, work, json!({"iteration": it, "more": extra}));
        if keep(i) {
            s.inversion
                .model()
                .write(&mkdir(&dir.join(format!("model-{i}"))))
                .unwrap();
        }
    }
    let last = stopped.unwrap_or(i);
    s.inversion
        .model()
        .write(&mkdir(&dir.join(format!("model-{last}"))))
        .unwrap();
    all_blocks.insert(format!("model-{last}"), blocks(&s));
    fs::write(
        dir.join("blocks.json"),
        json!({"blocks": all_blocks}).to_string(),
    )
    .unwrap();
}

macro_rules! cases {
    ($($name:ident: $survey:ident, $contrast:expr, $method:expr;)*) => {$(
        #[test]
        #[ignore]
        fn $name() {
            invert(stringify!($name), Survey::$survey, Target::Pair($contrast), $method);
        }
    )*};
}

cases! {
    edges_pair_50_lbfgs: Edges, 0.5, None;
    edges_pair_50_gn: Edges, 0.5, Some(Curvature::GaussNewton);
    edges_pair_50_newton: Edges, 0.5, Some(Curvature::Full);
    edges_pair_100_lbfgs: Edges, 1.0, None;
    edges_pair_100_gn: Edges, 1.0, Some(Curvature::GaussNewton);
    edges_pair_100_newton: Edges, 1.0, Some(Curvature::Full);
    top_pair_50_lbfgs: Top, 0.5, None;
    top_pair_50_gn: Top, 0.5, Some(Curvature::GaussNewton);
    top_pair_50_newton: Top, 0.5, Some(Curvature::Full);
    top_pair_100_lbfgs: Top, 1.0, None;
    top_pair_100_gn: Top, 1.0, Some(Curvature::GaussNewton);
    top_pair_100_newton: Top, 1.0, Some(Curvature::Full);
}

#[test]
#[ignore]
fn nonlinearity_disk_20() {
    nonlinearity("nonlinearity_disk_20", Target::Disk(0.2));
}

#[test]
#[ignore]
fn nonlinearity_pair_20() {
    nonlinearity("nonlinearity_pair_20", Target::Pair(0.2));
}

#[test]
#[ignore]
fn nonlinearity_pair_50() {
    nonlinearity("nonlinearity_pair_50", Target::Pair(0.5));
}

#[test]
#[ignore]
fn nonlinearity_pair_100() {
    nonlinearity("nonlinearity_pair_100", Target::Pair(1.0));
}
