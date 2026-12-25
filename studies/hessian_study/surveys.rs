//! The disk under six surveys, for coupling and error bars by survey geometry: `just surveys
//! <case>` (`surveys::seabed_psf`, …; the research log's "The disk under a free surface and
//! under water").
//!
//! `studies/hessian_study/transmission.rs`'s disk, start, scores, blocks and posterior, copied
//! rather than shared because the report's `hessian/transmission-*` experiments depend on that
//! file: a Poisson solid in 2D (vp 3000 m/s, vs 1732 m/s, ρ 2500 kg/m³) at 10 m, with a disk
//! 100 m in radius where vp is higher and vs lower by the same fraction and ρ unchanged, so any
//! change of ρ is cross-talk; inverted from the homogeneous start inside 400 m of the disk's
//! centre. Sources are 10 Hz Ricker wavelets, eight a line, and receivers record vx and vz,
//! 56 along a horizontal line and 54 down a vertical one. The surveys:
//! - `edges`, `top`, `vsp`, `crosswell`: transmission's, the grid absorbing on all four sides
//!   and the lines 50 m inside the layers, forces along z and x in turn. Their runs are
//!   transmission's bit for bit;
//! - `surface`: `top` with a free surface in place of the absorbing layer 50 m above the line,
//!   the line and the disk where they were relative to each other (the disk's centre 550 m
//!   below the line): a land survey whose sources and receivers are buried 50 m, so the two
//!   differ in the top boundary alone, and the free surface adds its ghosts and the Rayleigh
//!   waves the forces send along it;
//! - `seabed`: an ocean-bottom survey. 255 m of water (vp 1500 m/s, ρ 1000 kg/m³) under a free
//!   sea surface over the same solid, explosions 10 m below the sea surface along the top
//!   line's positions, and the receivers on the seabed's first solid nodes, 5 m below it,
//!   with the disk's centre 550 m below them. Its sources send P alone, so S reaches the disk
//!   only through conversions at the seabed; the water's reverberations, the direct wave in
//!   the water and the Scholte waves along the seabed come with it. The record is 1.3 s, the
//!   others' 1.1 s, for the water's 0.2 s more.
//!
//! The free surface's side layers take no plain damping (`pml_sponge = 0`), which reflects
//! waves trapped along a surface (LOH.1's lesson); a run of 6 s drains with it off, in both.
//! The water is held: the free nodes lie 155 m below the seabed at least.
//!
//! The cases, for each survey (`<survey>_…`), as transmission's:
//! - `_20_lbfgs`, `_2_lbfgs`: L-BFGS for 200 iterations against the disk at 20% and 2%;
//! - `_psf`: the 3 × 3 blocks between Gaussian bumps (σ = 10 m) of vp, vs and ρ at the disk's
//!   centre, its right and top edges and 250 m right of the centre: Gauss–Newton and full at
//!   the start, Gauss–Newton at the truth (20%); and the same in (Ip, Is, ρ) and (λ, μ, ρ),
//!   exact at every node (`point_spread`);
//! - `_start`: the linearised posterior at the start: the prior smoothed over 80 m with
//!   σ = 0.1, a randomised Nyström approximation of the whitened Gauss–Newton Hessian (at most
//!   384 products, 768 for `edges`), error bars, correlations, degrees of freedom by parameter,
//!   and the resolution R a of the 20% disk;
//! - `_final`: the same at L-BFGS's model after 200 iterations (20%), with its actual error
//!   against the error bars;
//! - `_20_lbfgs_n<η%>`, `_final_n<η%>`: `_20_lbfgs` and `_final` with Gaussian noise in the
//!   observed data (`vibe_rations::noise`), white to 25 Hz, its rms η times each component's in
//!   each shot: the noise the posterior's error bars assume. The history's first line has the
//!   misfit at the truth, the noise's own, below which L-BFGS fits noise. Every level of a
//!   draw is the same noise scaled; `NOISE_DRAW=<n>` draws another;
//! - `_20_lbfgs_impedances`, `_20_lbfgs_lame`: `_20_lbfgs` with (Ip, Is, ρ) or (λ, μ, ρ) as
//!   the unknowns (`[inversion] parameters`), scored in vp, vs and ρ as the rest are.
//!
//! The data's weight in the posterior is c = N/η², N = 2BT per receiver with the survey's own
//! record length T (`hessian_posterior`'s text has why). A noise level is relative to each
//! component's rms, all of the data: where a free surface or the water adds waves the disk
//! doesn't scatter, the same η is more noise against what it does.
//!
//! Each case writes `out/surveys/<case>/` (`<case>/` under `VIBE_RATIONS_REPORT_RAW` where
//! that is set), named as transmission's. `DISK_QUICK=1` shrinks a case to two shots a line,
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
use vibe_rations::noise::Noise;
use vibe_rations::npy;
use vibe_rations::parametrisation::Family;
use vibe_rations::simulation::Simulation;

// transmission.rs loads the same file, privately; a second copy is the price of leaving that
// file, which report experiments depend on, as it is.
#[allow(clippy::duplicate_mod)]
#[path = "../posterior/mod.rs"]
mod posterior;
use posterior::*;

const H: f64 = 10.0;
const LAYERS: usize = 20;
/// Interior nodes across, outside the layers, and down for the surveys inside layers on every
/// side and for `surface`.
const INSIDE: usize = 121;
/// The disk's centre across, as transmission's.
const CENTRE_X: f64 = (LAYERS + INSIDE / 2) as f64 * H;
/// The disk's centre below the line its receivers are on, as in transmission's.
const DISK_BELOW: f64 = CENTRE_X - (LAYERS as f64 * H + CLEAR);
const RADIUS: f64 = 100.0;
/// Sources and receivers lie this far inside the layers, and below a free surface.
const CLEAR: f64 = 50.0;
const FREE_RADIUS: f64 = 400.0;
const TARGET_RADIUS: f64 = 200.0;
const BACKGROUND: [f64; 3] = [3000.0, 1732.0, 2500.0];
const WATER: [f64; 3] = [1500.0, 0.0, 1000.0];
/// `seabed`'s water depth, midway between two nodes, and its receivers' depth, the first solid
/// nodes'.
const SEABED: f64 = 255.0;
const ON_THE_SEABED: f64 = 260.0;
/// `seabed`'s sources' depth below the sea surface: a node.
const SOURCE_DEPTH: f64 = 10.0;
/// `seabed`'s nodes down: as far below the free nodes as in the other surveys, 200 m.
const SEABED_DOWN: usize = 142;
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

/// The unknowns of an inversion in `family`'s parameters, in their places.
fn unknowns_in(family: Family) -> [Parameter; 3] {
    match family {
        Family::Velocities => PARAMETERS,
        Family::Impedances => [Parameter::Ip, Parameter::Is, Parameter::Rho],
        Family::Lame => [Parameter::Lambda, Parameter::Mu, Parameter::Rho],
    }
}

fn quick() -> bool {
    std::env::var("DISK_QUICK").is_ok_and(|v| v == "1")
}

/// One of the four lines 50 m inside the layers (or below a free surface).
#[derive(Clone, Copy, PartialEq)]
enum Line {
    Top,
    Bottom,
    Left,
    Right,
}

const ALL: [Line; 4] = [Line::Top, Line::Bottom, Line::Left, Line::Right];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Survey {
    Edges,
    Top,
    Vsp,
    Crosswell,
    Surface,
    Seabed,
}

/// A source: where, and whether a force (along z or x) or an explosion.
struct Source {
    x: f64,
    z: f64,
    kind: &'static str,
}

impl Survey {
    fn free_surface(self) -> bool {
        matches!(self, Survey::Surface | Survey::Seabed)
    }

    /// The interior's top: the top layer's inner edge, or the free surface.
    fn top(self) -> f64 {
        if self.free_surface() {
            0.0
        } else {
            LAYERS as f64 * H
        }
    }

    /// Interior nodes down.
    fn down(self) -> usize {
        match self {
            Survey::Seabed => SEABED_DOWN,
            _ => INSIDE,
        }
    }

    /// The span of the lines across (x) and down (z): 50 m inside the interior's edges.
    fn span(self, axis: usize) -> (f64, f64) {
        if axis == 0 {
            (
                LAYERS as f64 * H + CLEAR,
                (LAYERS + INSIDE - 1) as f64 * H - CLEAR,
            )
        } else {
            (
                self.top() + CLEAR,
                self.top() + (self.down() - 1) as f64 * H - CLEAR,
            )
        }
    }

    /// The line as (its fixed coordinate's axis, that coordinate).
    fn line(self, line: Line) -> (usize, f64) {
        match line {
            Line::Top => (2, self.span(2).0),
            Line::Bottom => (2, self.span(2).1),
            Line::Left => (0, self.span(0).0),
            Line::Right => (0, self.span(0).1),
        }
    }

    /// The disk's centre, (x, z).
    fn centre(self) -> (f64, f64) {
        let receivers = match self {
            Survey::Seabed => ON_THE_SEABED,
            _ => self.span(2).0,
        };
        (CENTRE_X, receivers + DISK_BELOW)
    }

    fn duration(self) -> f64 {
        match self {
            Survey::Seabed => 1.3,
            _ => 1.1,
        }
    }

    /// The lines with sources, in the disk study's order.
    fn source_lines(self) -> &'static [Line] {
        match self {
            Survey::Top | Survey::Vsp | Survey::Surface | Survey::Seabed => &[Line::Top],
            Survey::Crosswell => &[Line::Left],
            Survey::Edges => &ALL,
        }
    }

    /// The lines with receivers, in the disk study's order.
    fn receiver_lines(self) -> &'static [Line] {
        match self {
            Survey::Top | Survey::Surface | Survey::Seabed => &[Line::Top],
            Survey::Vsp => &[Line::Left],
            Survey::Crosswell => &[Line::Right],
            Survey::Edges => &ALL,
        }
    }

    /// The sources: eight a line, along it as the disk study spreads them; forces along z and
    /// x in turn, but at sea explosions 10 m below the sea surface.
    fn sources(self) -> Vec<Source> {
        let per_side = if quick() { 2 } else { 8 };
        let mut out = Vec::new();
        for &line in self.source_lines() {
            let (axis, at) = self.line(line);
            let along_axis = if axis == 2 { 0 } else { 2 };
            let (near, far) = self.span(along_axis);
            for i in 0..per_side {
                let along = near + (far - near) * (i as f64 + 0.5) / per_side as f64;
                let along = (along / H).round() * H;
                let (x, z) = if axis == 2 { (along, at) } else { (at, along) };
                let (z, kind) = match self {
                    Survey::Seabed => (SOURCE_DEPTH, "explosion = 1e9"),
                    _ if i % 2 == 0 => (z, "force = [0.0, 0.0, 1e9]"),
                    _ => (z, "force = [1e9, 0.0, 0.0]"),
                };
                out.push(Source { x, z, kind });
            }
        }
        out
    }

    /// The receiver lines: from, to and count.
    fn receivers(self) -> Vec<([f64; 2], [f64; 2], usize)> {
        self.receiver_lines()
            .iter()
            .map(|&line| {
                let (axis, at) = self.line(line);
                let at = if self == Survey::Seabed {
                    ON_THE_SEABED
                } else {
                    at
                };
                if axis == 2 {
                    let (from, to) = self.span(0);
                    ([from, at], [to, at], ACROSS)
                } else {
                    let (from, to) = self.span(2);
                    ([at, from + 20.0], [at, to - 20.0], DOWN)
                }
            })
            .collect()
    }

    fn receiver_count(self) -> usize {
        self.receivers().iter().map(|r| r.2).sum()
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

    /// The posterior's random seed: transmission's for the surveys it has.
    fn seed(self) -> u64 {
        match self {
            Survey::Edges => 0x5eed_0001,
            Survey::Top => 0x5eed_0002,
            Survey::Vsp => 0x5eed_0005,
            Survey::Crosswell => 0x5eed_0006,
            Survey::Surface => 0x5eed_0007,
            Survey::Seabed => 0x5eed_0008,
        }
    }
}

/// The configuration: the homogeneous start, or with `contrast` the truth with its disk. For
/// `edges`, `top`, `vsp` and `crosswell` as transmission's writes it, to the character.
fn config(survey: Survey, contrast: Option<f64>) -> String {
    let nx = INSIDE + 2 * LAYERS;
    let nz = survey.down() + if survey.free_surface() { 1 } else { 2 } * LAYERS;
    let points = if nx == nz {
        format!("[{nx}, 1, {nx}]")
    } else {
        format!("[{nx}, 1, {nz}]")
    };
    let [vp, vs, rho] = BACKGROUND;
    let duration = survey.duration();
    let boundary = if survey.free_surface() {
        "free_surface = true\n        pml_sponge = 0.0"
    } else {
        "free_surface = false"
    };
    let mut s = format!(
        r#"
        [grid]
        points = {points}
        spacing = {H}
        [time]
        duration = {duration}
        [boundary]
        pml_width = {LAYERS}
        {boundary}
        "#
    );
    if survey == Survey::Seabed {
        let [wp, ws, wr] = WATER;
        s += &format!(
            "[[model.layer]]\ntop = 0.0\nvp = {wp}\nvs = {ws}\nrho = {wr}\n\
             [[model.layer]]\ntop = {SEABED}\nvp = {vp}\nvs = {vs}\nrho = {rho}\n"
        );
    } else {
        s += &format!(
            "[[model.layer]]\n        top = 0.0\n        vp = {vp}\n        vs = {vs}\n        \
             rho = {rho}\n        "
        );
    }
    if let Some(c) = contrast {
        let (cx, cz) = survey.centre();
        s += &format!(
            "[[model.sphere]]\ncenter = [{cx}, 0.0, {cz}]\nradius = {RADIUS}\n\
             vp = {}\nvs = {}\nrho = {rho}\n",
            vp * (1.0 + c),
            vs * (1.0 - c)
        );
    }
    for Source { x, z, kind } in survey.sources() {
        s += &format!(
            "[[source]]\nposition = [{x}, 0.0, {z}]\n{kind}\n\
             wavelet = {{ kind = \"ricker\", frequency = 10.0 }}\n"
        );
    }
    s += "[receivers]\ncomponents = [\"vx\", \"vz\"]\n";
    for ([x0, z0], [x1, z1], count) in survey.receivers() {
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
fn distance(survey: Survey, model: &Model, n: usize) -> f64 {
    let g = model.grid;
    let nx = g.n[0];
    let p = g.position([n % nx, 0, n / nx]);
    let (cx, cz) = survey.centre();
    ((p[0] - cx).powi(2) + (p[2] - cz).powi(2)).sqrt()
}

struct Setup {
    survey: Survey,
    inversion: Inversion,
    start: Model,
    truth: Model,
    /// With noise in the data, the misfit at the truth: the noise's own, below which a model
    /// fits the noise.
    truth_misfit: Option<f64>,
}

impl Setup {
    fn distance(&self, n: usize) -> f64 {
        distance(self.survey, &self.start, n)
    }
}

/// The noise's seed: the survey's, and `NOISE_DRAW` (1 if not set) for another draw. Every
/// level of a draw has the same noise, scaled.
fn noise_seed(survey: Survey) -> u64 {
    let draw: u64 = std::env::var("NOISE_DRAW")
        .ok()
        .and_then(|d| d.parse().ok())
        .unwrap_or(1);
    survey.seed().wrapping_add(draw << 32)
}

/// As the disk study sets an inversion up: the operator shared between the start and the
/// truth, the observed traces from the truth, the free nodes inside `FREE_RADIUS`; the runs
/// where `POSTERIOR_DEVICE` says. With `noise`, Gaussian noise in the data's band whose rms
/// is that fraction of each component's in each shot ([`Noise`]), which the posterior's
/// error bars assume.
fn setup(survey: Survey, contrast: f64, noise: Option<f64>, family: Family) -> Setup {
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
            let mut traces = sim.receivers.traces;
            if let Some(level) = noise {
                Noise {
                    level,
                    band: Some(BAND),
                    seed: noise_seed(survey),
                }
                .add(
                    s,
                    &mut traces,
                    sim.receivers.samples,
                    sim.info.sample_interval,
                )
                .unwrap();
            }
            traces.into()
        })
        .collect();
    let mut settings = start_cfg.inversion.clone().unwrap();
    settings.parameters = unknowns_in(family).to_vec();
    let truth_misfit = noise.map(|_| {
        Inversion::new(
            &start_cfg,
            truth.clone(),
            observed.clone(),
            &settings,
            compute(),
        )
        .unwrap()
        .misfit()
    });
    let mut inversion =
        Inversion::new(&start_cfg, start.clone(), observed, &settings, compute()).unwrap();
    let s = start.clone();
    inversion
        .hold(|n| distance(survey, &s, n) <= FREE_RADIUS)
        .unwrap();
    println!(
        "{survey:?}: {} shots, {} receivers, Δt {:.4e} s, {} unknowns, misfit {:.6e}, \
         at the truth {truth_misfit:?}",
        inversion.shots().len(),
        survey.receiver_count(),
        op.dt,
        inversion.unknowns(),
        inversion.misfit()
    );
    Setup {
        survey,
        inversion,
        start,
        truth,
        truth_misfit,
    }
}

/// The free nodes, the same for every parameter.
fn nodes(s: &Setup) -> &[usize] {
    let free = s.inversion.free();
    assert_eq!(free.len(), 3);
    for (slot, (q, n)) in free.iter().enumerate() {
        assert!(
            q.slot() == Some(slot) && *n == free[0].1,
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
        .filter(|&i| s.distance(nodes(s)[i]) <= within)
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
        .unwrap_or_else(|| PathBuf::from("out/surveys"));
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

/// L-BFGS for 200 iterations, as the disk study's `_lbfgs` cases, with the same history; with
/// `noise`, of data with that much noise ([`setup`]), the history's first line saying the
/// misfit at the truth.
fn invert(case: &str, survey: Survey, contrast: f64, noise: Option<f64>, family: Family) {
    let dir = out_dir(case);
    let clock = Instant::now();
    let mut s = setup(survey, contrast, noise, family);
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
    let mut start = match noise {
        Some(level) => json!({"noise": level, "noise_seed": noise_seed(survey),
                              "truth_misfit": s.truth_misfit}),
        None => json!({}),
    };
    start["parametrisation"] = family.name().into();
    record(&s, 0, start, forward, gradient);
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

/// A node's vp, vs and ρ.
fn medium(model: &Model, n: usize) -> [f64; 3] {
    [model.vp[n] as f64, model.vs[n] as f64, model.rho[n] as f64]
}

/// The Hessian's columns for each parameter's bump at four points, and the 3 × 3 blocks they
/// span, as the disk study's `_psf`; and the same in impedances (Ip, Is, ρ) and the Lamé
/// parameters (λ, μ, ρ), as relative changes from the start.
///
/// A family's bump b_k (the same Gaussian, of q_k/q_k⁰ - 1) is the change u_k = J b_k of the
/// inversion's unknowns, J = dx/dy the change of variables at each node
/// ([`Family::relative_jacobian`]); its column is Jᵀ H u_k node by node, and for the full
/// Hessian also Σ_i g_i ∂²x_i/∂y_j∂y_k b_k, g the misfit's gradient in the unknowns, which
/// Gauss–Newton's hasn't. So each family's block is exact at every node, the truth's disk
/// included, where J differs from the background's. In (vp, vs, ρ) J is the identity and the
/// products are those transmission's `_psf` takes, bit for bit.
fn point_spread(case: &str, survey: Survey) {
    let dir = out_dir(case);
    let clock = Instant::now();
    let s = setup(survey, CONTRAST, None, Family::Velocities);
    let (cx, cz) = survey.centre();
    let points = [
        ("centre", cx, cz),
        ("right", cx + RADIUS, cz),
        ("top", cx, cz - RADIUS),
        ("outside", cx + 250.0, cz),
    ];
    let points = if quick() { &points[..1] } else { &points[..] };
    let free = nodes(&s);
    let nn = free.len();
    let mut blocks = serde_json::Map::new();
    let mut families = serde_json::Map::new();
    let at = [("start", &s.start), ("truth", &s.truth)];
    for (model_name, model) in at {
        let kinds: &[Curvature] = if model_name == "start" {
            &[Curvature::GaussNewton, Curvature::Full]
        } else {
            &[Curvature::GaussNewton]
        };
        // Each family's change of variables at each free node, in this model.
        let jacobians: Vec<Vec<[[f64; 3]; 3]>> = Family::ALL
            .iter()
            .map(|f| {
                free.iter()
                    .map(|&n| f.relative_jacobian(medium(&s.start, n), medium(model, n)))
                    .collect()
            })
            .collect();
        for &kind in kinds {
            let kind_name = match kind {
                Curvature::GaussNewton => "gn",
                Curvature::Full => "full",
            };
            // The full Hessian's term from the change of variables' curvature needs the
            // gradient.
            let gradient = matches!(kind, Curvature::Full)
                .then(|| s.inversion.evaluate(model).unwrap().gradient);
            for &(point, x, z) in points {
                let shape = bump(&s, Parameter::Vp, x, z)[..nn].to_vec();
                for (family, jacobian) in Family::ALL.iter().zip(&jacobians) {
                    let changes: Vec<Vec<f64>> = (0..3)
                        .map(|k| {
                            let mut u = vec![0.0; 3 * nn];
                            for (i, (b, j)) in shape.iter().zip(jacobian).enumerate() {
                                if *b != 0.0 {
                                    for p in 0..3 {
                                        u[p * nn + i] = j[p][k] * b;
                                    }
                                }
                            }
                            u
                        })
                        .collect();
                    let products: Vec<Vec<f64>> = on_products(|| {
                        changes
                            .par_iter()
                            .map(|u| {
                                match kind {
                                    Curvature::GaussNewton => {
                                        s.inversion.gauss_newton_product(model, u)
                                    }
                                    Curvature::Full => s.inversion.hessian_product(model, u),
                                }
                                .unwrap()
                            })
                            .collect()
                    });
                    let mut block = [[0.0; 3]; 3];
                    for (k, product) in products.iter().enumerate() {
                        let mut column = vec![0.0; 3 * nn];
                        for (i, j) in jacobian.iter().enumerate() {
                            for q in 0..3 {
                                column[q * nn + i] = if *family == Family::Velocities {
                                    product[q * nn + i]
                                } else {
                                    (0..3).map(|p| j[p][q] * product[p * nn + i]).sum()
                                };
                            }
                        }
                        if let Some(g) = gradient.as_ref().filter(|_| *family != Family::Velocities)
                        {
                            for (i, &n) in free.iter().enumerate() {
                                if shape[i] == 0.0 {
                                    continue;
                                }
                                let c = family
                                    .relative_curvature(medium(&s.start, n), medium(model, n));
                                for q in 0..3 {
                                    let term: f64 =
                                        (0..3).map(|p| g[p * nn + i] * c[p][q][k]).sum();
                                    column[q * nn + i] += term * shape[i];
                                }
                            }
                        }
                        for q in 0..3 {
                            block[k][q] = dot(&shape, &column[q * nn..(q + 1) * nn]);
                        }
                        let parameter = family.parameters()[k];
                        let name = match family {
                            Family::Velocities => {
                                format!("{model_name}-{kind_name}-{point}-{parameter}.npy")
                            }
                            _ => format!(
                                "{}-{model_name}-{kind_name}-{point}-{parameter}.npy",
                                family.name()
                            ),
                        };
                        let values: Vec<f32> = column.iter().map(|&v| v as f32).collect();
                        npy::write(&dir.join(name), &[values.len()], &values).unwrap();
                    }
                    let key = format!("{model_name}-{kind_name}-{point}");
                    let coupling =
                        |a: usize, b: usize| block[a][b] / (block[a][a] * block[b][b]).abs().sqrt();
                    println!(
                        "{} {key}: {}-ρ {:+.3}, {}-ρ {:+.3}, {}-{} {:+.3} ({:.0} s)",
                        family.name(),
                        family.parameters()[0],
                        coupling(0, 2),
                        family.parameters()[1],
                        coupling(1, 2),
                        family.parameters()[0],
                        family.parameters()[1],
                        coupling(0, 1),
                        clock.elapsed().as_secs_f64()
                    );
                    if *family == Family::Velocities {
                        blocks.insert(key, json!(block));
                    } else {
                        families
                            .entry(family.name())
                            .or_insert_with(|| json!({}))
                            .as_object_mut()
                            .unwrap()
                            .insert(key, json!(block));
                    }
                }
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
    let out = json!({"blocks": blocks, "families": families, "unknowns": layout,
                     "grid": [g.n[0], g.n[2]]});
    fs::write(dir.join("blocks.json"), out.to_string()).unwrap();
}

/// The data's weight c = N/η² for noise level `eta`: 2BT independent samples a trace, as
/// `hessian_posterior` has it.
fn data_weight(survey: Survey, eta: f64) -> f64 {
    survey.receiver_count() as f64 * 2.0 * BAND * survey.duration() / (eta * eta)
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
/// of L-BFGS; with `noise`, of data with that much noise, so that the actual error can be set
/// beside the error bars at that level.
fn posterior(case: &str, survey: Survey, at_final: bool, noise: Option<f64>) {
    let dir = out_dir(case);
    let clock = Instant::now();
    let sigma = PRIOR_STD;
    let mut s = setup(survey, CONTRAST, noise, Family::Velocities);
    let a = unknowns_of(&s, &s.truth);
    let mut out = serde_json::Map::new();
    if let Some(level) = noise {
        out.insert("noise".into(), json!(level));
        out.insert("noise_seed".into(), json!(noise_seed(survey)));
        out.insert("truth_misfit".into(), json!(s.truth_misfit));
    }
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
    out.insert("duration".into(), json!(survey.duration()));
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
        .map(|&m| s.distance(m) <= TARGET_RADIUS)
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

/// How long a survey's start rings on after its sources: a forward run of `seconds` through
/// the truth, its traces' largest velocity in each tenth of a second, to see the free surface's
/// side layers drain without their plain damping.
fn ring(case: &str, survey: Survey, seconds: f64) {
    let dir = out_dir(case);
    let text = config(survey, Some(CONTRAST)).replacen(
        &format!("duration = {}", survey.duration()),
        &format!("duration = {seconds}"),
        1,
    );
    let mut cfg = Config::from_toml(&text).unwrap();
    cfg.sources.truncate(1);
    let mut sim = Simulation::new(&cfg, Path::new(".")).unwrap();
    let dt = sim.solver.dt();
    let every = (0.1 / dt).round() as usize;
    let mut peaks = Vec::new();
    let mut peak = 0.0f32;
    for step in 0..sim.steps {
        sim.step();
        peak = peak.max(sim.solver.peak_velocity());
        if (step + 1) % every == 0 {
            peaks.push(peak);
            peak = 0.0;
        }
    }
    let largest = peaks.iter().copied().fold(0.0f32, f32::max);
    let mut csv = File::create(dir.join("ring.csv")).unwrap();
    writeln!(csv, "time,peak,relative").unwrap();
    for (i, p) in peaks.iter().enumerate() {
        writeln!(csv, "{:.1},{p:e},{:e}", (i + 1) as f64 * 0.1, p / largest).unwrap();
    }
    println!(
        "{survey:?}: largest {largest:e} m/s, last tenth {:e} of it",
        peaks.last().unwrap() / largest
    );
}

macro_rules! cases {
    ($($name:ident: $survey:ident, $kind:tt, $noise:expr;)*) => {$(
        #[test]
        #[ignore]
        fn $name() {
            cases!(@run $name, $survey, $kind, $noise);
        }
    )*};
    (@run $name:ident, $survey:ident, lbfgs20, $noise:expr) => {
        invert(stringify!($name), Survey::$survey, 0.2, $noise, Family::Velocities)
    };
    (@run $name:ident, $survey:ident, lbfgs2, $noise:expr) => {
        invert(stringify!($name), Survey::$survey, 0.02, $noise, Family::Velocities)
    };
    (@run $name:ident, $survey:ident, impedances, $noise:expr) => {
        invert(stringify!($name), Survey::$survey, 0.2, $noise, Family::Impedances)
    };
    (@run $name:ident, $survey:ident, lame, $noise:expr) => {
        invert(stringify!($name), Survey::$survey, 0.2, $noise, Family::Lame)
    };
    (@run $name:ident, $survey:ident, psf, $noise:expr) => {
        point_spread(stringify!($name), Survey::$survey)
    };
    (@run $name:ident, $survey:ident, start, $noise:expr) => {
        posterior(stringify!($name), Survey::$survey, false, $noise)
    };
    (@run $name:ident, $survey:ident, last, $noise:expr) => {
        posterior(stringify!($name), Survey::$survey, true, $noise)
    };
    (@run $name:ident, $survey:ident, ring, $noise:expr) => {
        ring(stringify!($name), Survey::$survey, 6.0)
    };
}

cases! {
    surface_20_lbfgs: Surface, lbfgs20, None;
    surface_2_lbfgs: Surface, lbfgs2, None;
    surface_psf: Surface, psf, None;
    surface_start: Surface, start, None;
    surface_final: Surface, last, None;
    surface_ring: Surface, ring, None;
    seabed_20_lbfgs: Seabed, lbfgs20, None;
    seabed_2_lbfgs: Seabed, lbfgs2, None;
    seabed_psf: Seabed, psf, None;
    seabed_start: Seabed, start, None;
    seabed_final: Seabed, last, None;
    seabed_ring: Seabed, ring, None;
    top_20_lbfgs: Top, lbfgs20, None;
    top_psf: Top, psf, None;
    top_start: Top, start, None;
    edges_psf: Edges, psf, None;
    vsp_psf: Vsp, psf, None;
    crosswell_psf: Crosswell, psf, None;
    // With noise: L-BFGS on noisy data, and the posterior at its model with the actual error
    // against the error bars.
    edges_20_lbfgs_n3: Edges, lbfgs20, Some(0.03);
    edges_20_lbfgs_n10: Edges, lbfgs20, Some(0.1);
    edges_20_lbfgs_n30: Edges, lbfgs20, Some(0.3);
    edges_final_n10: Edges, last, Some(0.1);
    top_20_lbfgs_n3: Top, lbfgs20, Some(0.03);
    top_20_lbfgs_n10: Top, lbfgs20, Some(0.1);
    top_20_lbfgs_n30: Top, lbfgs20, Some(0.3);
    top_final_n10: Top, last, Some(0.1);
    surface_20_lbfgs_n10: Surface, lbfgs20, Some(0.1);
    surface_final_n10: Surface, last, Some(0.1);
    seabed_20_lbfgs_n10: Seabed, lbfgs20, Some(0.1);
    seabed_final_n10: Seabed, last, Some(0.1);
    // L-BFGS with the impedances or the Lamé parameters as unknowns, against the same
    // surveys' runs in vp, vs and ρ (`edges_20_lbfgs` is the disk study's).
    edges_20_lbfgs_impedances: Edges, impedances, None;
    edges_20_lbfgs_lame: Edges, lame, None;
    top_20_lbfgs_impedances: Top, impedances, None;
    top_20_lbfgs_lame: Top, lame, None;
    surface_20_lbfgs_impedances: Surface, impedances, None;
    surface_20_lbfgs_lame: Surface, lame, None;
    seabed_20_lbfgs_impedances: Seabed, impedances, None;
    seabed_20_lbfgs_lame: Seabed, lame, None;
}

/// The configurations of the surveys transmission's has are its own, to the character, so
/// that their runs are its runs bit for bit.
#[test]
#[ignore]
fn configurations() {
    for survey in [
        Survey::Edges,
        Survey::Top,
        Survey::Vsp,
        Survey::Crosswell,
        Survey::Surface,
        Survey::Seabed,
    ] {
        for contrast in [None, Some(CONTRAST)] {
            let text = config(survey, contrast);
            let cfg = Config::from_toml(&text).unwrap();
            println!(
                "{survey:?} {contrast:?}: {} sources, {} receivers, grid {:?}",
                cfg.sources.len(),
                survey.receiver_count(),
                cfg.grid.points
            );
            let path = out_dir("configurations").join(format!(
                "{survey:?}-{}.toml",
                contrast.map_or("start", |_| "truth")
            ));
            fs::write(path, text).unwrap();
        }
    }
}
