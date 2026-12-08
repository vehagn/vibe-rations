//! Interfaces that dip: what the staircase a grid makes of them costs, and what each way of
//! putting them onto the nodes gives back, MLAA among them (`just staircase`; the research
//! log's "Dipping interfaces and MLAA").
//!
//! A planar interface between two solids dips θ, in 2D. A line force along its normal, 500 m
//! above it, sends P and S waves onto it, and two lines of receivers parallel to it, 300 m
//! above and below, record what it reflects and transmits. The survey turns with the
//! interface, so every dip is the same problem and only the grid's direction changes.
//!
//! The ways of sampling the interface ([`Sampling`]): at the nodes (stairs); MLAA of those
//! stairs, as the 2018 code did it and with its limits lifted (`staircase/mlaa.rs`); each
//! cell's exact share of each medium, which is what MLAA guesses at; and the band-limited step
//! the solver gives flat layers, turned along the normal or taken down each column.
//!
//! Each is compared with the band-limited step down each column on a grid 8 times finer than
//! 10 m (1.25 m). Its own error shows in the same at 2.5 m and in the cells' exact shares at
//! 1.25 m. The band-limited step is the reference because flat layers showed it independent
//! of where an interface falls between nodes, where cell averages are not (`just
//! interfaces`), so it converges more evenly. Every run of a case steps at the fine grid's
//! time step with the time error kept, so the time error is common to all and the
//! differences are the grid's in space; the layers' damping and each grid's optimised
//! coefficients are pinned too. What is compared is the scattered field: each run less a run
//! of the upper medium alone on the same grid, which leaves the reflected and transmitted
//! waves and takes the direct wave's own error out.
//!
//! Runs are kept in `out/staircase/runs/` and reused: `STAIRCASE_CONTRAST` (mild, strong) and
//! `STAIRCASE_DIPS` (e.g. `0,30`, any dips, for either contrast) choose cases, so a long study
//! can go a case at a time.

// The closed forms and helpers the physics tests share, kept beside them.
#[path = "../tests/common/mod.rs"]
mod common;
#[path = "staircase/mlaa.rs"]
mod mlaa;

use std::path::{Path, PathBuf};

use common::plane::{LOWER, UPPER};
use common::report::Report;
use mlaa::Options;
use vibe_rations::config::Config;
use vibe_rations::grid::Grid;
use vibe_rations::model::{Model, band_limited_step};
use vibe_rations::receiver::Component;
use vibe_rations::simulation::Simulation;

/// The square inside the layers, m.
const INTERIOR: f64 = 2000.0;
/// The absorbing layers' width, m, the same on every grid.
const LAYERS: f64 = 200.0;
const F0: f64 = 10.0;
/// The wavelet's delay: 1.6/f₀ starts it at 5e-10 of its peak, where the default 1.2/f₀
/// starts it at 2e-5, a step that floors any convergence study.
const DELAY: f64 = 0.16;
const DURATION: f64 = 1.4;
const FORCE: f64 = 1e9;
/// Distances from the interface along its normal (negative above), m.
const SOURCE: f64 = -500.0;
const ABOVE: f64 = -300.0;
const BELOW: f64 = 300.0;
/// Receivers on each line, from -SPAN to SPAN along it.
const SPAN: f64 = 700.0;
const COUNT: usize = 41;
/// The finest grid, and the one that checks it.
const REFERENCE: f64 = 1.25;
const CHECK: f64 = 2.5;
const SPACINGS: [f64; 2] = [10.0, 5.0];
/// 5°: steps 11 cells long, which only MLAA without the 2018 code's limit blends.
const DIPS: [f64; 6] = [0.0, 5.0, 10.0, 20.0, 30.0, 45.0];
/// The strong contrast at four dips: its reference steps a fifth shorter at a dip, where
/// the band-limited step's overshoot stiffens it.
const STRONG_DIPS: [f64; 4] = [0.0, 5.0, 10.0, 30.0];
const RECORD_EVERY: usize = 4;
/// Rock under the strong contrast: compliances 6.6 times the upper medium's, past
/// `MAX_STIFFENING`'s 3.7, where the solver's layers are cell-averaged rather than band-limited.
const ROCK: [f64; 3] = [4500.0, 2600.0, 2600.0];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Sampling {
    /// Each node takes the medium it lies in.
    Node,
    /// MLAA of the node-sampled model, as the 2018 code did it.
    Mlaa2018,
    /// MLAA of the node-sampled model, every shape and length.
    Mlaa,
    /// Each node takes its cell's exact share of each medium.
    Cell,
    /// The solver's band-limited step, of the distance along the normal in node spacings.
    BandNormal,
    /// The band-limited step down each column: of the distance in units of h max(|nx|, |nz|),
    /// the step band-limited to the grid's square passband rather than to a circle.
    Band,
}

const SAMPLINGS: [Sampling; 6] = [
    Sampling::Node,
    Sampling::Mlaa2018,
    Sampling::Mlaa,
    Sampling::Cell,
    Sampling::BandNormal,
    Sampling::Band,
];

impl Sampling {
    fn name(self) -> &'static str {
        match self {
            Sampling::Node => "node",
            Sampling::Mlaa2018 => "mlaa-2018",
            Sampling::Mlaa => "mlaa",
            Sampling::Cell => "cell",
            Sampling::BandNormal => "band-normal",
            Sampling::Band => "band",
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Case {
    contrast: &'static str,
    upper: [f64; 3],
    lower: [f64; 3],
    dip: f64,
}

impl Case {
    fn normal(&self) -> [f64; 2] {
        let t = self.dip.to_radians();
        [-t.sin(), t.cos()]
    }

    fn tangent(&self) -> [f64; 2] {
        let t = self.dip.to_radians();
        [t.cos(), t.sin()]
    }

    /// A point on the interface: the square's centre, 3 m lower, so that it lies between the
    /// nodes of every grid when flat (0.3, 0.6, 0.2 and 0.4 of 10, 5, 2.5 and 1.25 m).
    fn centre(&self) -> [f64; 2] {
        let c = LAYERS + 0.5 * INTERIOR;
        [c, c + 3.0]
    }

    /// The point `along` the interface and `across` it (positive below).
    fn at(&self, along: f64, across: f64) -> [f64; 2] {
        let ([cx, cz], [tx, tz], [nx, nz]) = (self.centre(), self.tangent(), self.normal());
        [cx + along * tx + across * nx, cz + along * tz + across * nz]
    }

    /// Signed distance below the interface, m.
    fn below(&self, x: f64, z: f64) -> f64 {
        let ([cx, cz], [nx, nz]) = (self.centre(), self.normal());
        (x - cx) * nx + (z - cz) * nz
    }

    fn dir(&self) -> PathBuf {
        PathBuf::from("out/staircase/runs")
            .join(self.contrast)
            .join(format!("{}", self.dip))
    }
}

fn cases() -> Vec<Case> {
    let contrasts = [("mild", UPPER, LOWER), ("strong", UPPER, ROCK)];
    let chosen = std::env::var("STAIRCASE_CONTRAST").ok();
    let dips: Option<Vec<f64>> = std::env::var("STAIRCASE_DIPS").ok().map(|s| {
        s.split(',')
            .map(|d| d.trim().parse().expect("a dip"))
            .collect()
    });
    let mut out = Vec::new();
    for (contrast, upper, lower) in contrasts {
        if chosen.as_deref().is_some_and(|c| c != contrast) {
            continue;
        }
        let all: &[f64] = match (&dips, contrast) {
            (Some(d), _) => d,
            (None, "strong") => &STRONG_DIPS,
            (None, _) => &DIPS,
        };
        for &dip in all {
            out.push(Case {
                contrast,
                upper,
                lower,
                dip,
            });
        }
    }
    out
}

/// What pins a case's runs to one another: the time step, and the layers' speed.
#[derive(Clone, Copy, Debug)]
struct Pins {
    dt: f64,
    vp_max: f64,
}

/// The configuration of a case's run on a grid of spacing `h`; `optimised_for` pins the
/// coefficients' band, which otherwise follows each model's slowest wave.
fn config(case: &Case, h: f64, pins: Option<Pins>, optimised_for: Option<f64>) -> Config {
    let nodes = (INTERIOR / h).round() as usize + 1;
    let layers = (LAYERS / h).round() as usize;
    let points = nodes + 2 * layers;
    let [sx, sz] = case.at(0.0, SOURCE);
    let [fx, fz] = case.normal().map(|n| n * FORCE);
    let line = |across: f64| {
        let ([x0, z0], [x1, z1]) = (case.at(-SPAN, across), case.at(SPAN, across));
        format!(
            "[[receivers.line]]\nfrom = [{x0}, 0.0, {z0}]\nto = [{x1}, 0.0, {z1}]\n\
             count = {COUNT}\n"
        )
    };
    let time = match pins {
        Some(p) => format!("dt = {:e}", p.dt),
        None => "courant = 0.8".into(),
    };
    let vp_max = match pins {
        Some(p) => format!("pml_vp_max = {}", p.vp_max),
        None => String::new(),
    };
    let band = match optimised_for {
        Some(p) => format!("optimised_for = {p:e}"),
        None => String::new(),
    };
    let [vp, vs, rho] = case.upper;
    let toml = format!(
        r#"
        [grid]
        points = [{points}, 1, {points}]
        spacing = {h}
        [time]
        duration = {DURATION}
        {time}
        [scheme]
        remove_time_dispersion = false
        {band}
        [boundary]
        pml_width = {layers}
        free_surface = false
        {vp_max}
        [output]
        record_every = {RECORD_EVERY}
        [[model.layer]]
        top = 0.0
        vp = {vp}
        vs = {vs}
        rho = {rho}
        [[source]]
        position = [{sx}, 0.0, {sz}]
        force = [{fx:e}, 0.0, {fz:e}]
        wavelet = {{ kind = "ricker", frequency = {F0}, delay = {DELAY} }}
        [receivers]
        components = ["vx", "vz"]
        {above}{below}"#,
        above = line(ABOVE),
        below = line(BELOW),
    );
    Config::from_toml(&toml).expect("a valid configuration")
}

/// The share of the cell of side h around (x, z) that lies below the interface: the square
/// clipped by the half-plane, by the shoelace formula.
fn cell_share(case: &Case, x: f64, z: f64, h: f64) -> f64 {
    let d = 0.5 * h;
    let square = [
        [x - d, z - d],
        [x + d, z - d],
        [x + d, z + d],
        [x - d, z + d],
    ];
    let side = |p: [f64; 2]| case.below(p[0], p[1]);
    let mut clipped: Vec<[f64; 2]> = Vec::new();
    for i in 0..4 {
        let (p, q) = (square[i], square[(i + 1) % 4]);
        let (sp, sq) = (side(p), side(q));
        if sp >= 0.0 {
            clipped.push(p);
        }
        if (sp >= 0.0) != (sq >= 0.0) {
            let t = sp / (sp - sq);
            clipped.push([p[0] + t * (q[0] - p[0]), p[1] + t * (q[1] - p[1])]);
        }
    }
    let n = clipped.len();
    let twice: f64 = (0..n)
        .map(|i| {
            let (p, q) = (clipped[i], clipped[(i + 1) % n]);
            p[0] * q[1] - q[0] * p[1]
        })
        .sum();
    (0.5 * twice.abs() / (h * h)).clamp(0.0, 1.0)
}

/// The case's model on `grid`, sampled as `sampling` says.
fn model(case: &Case, grid: Grid, sampling: Sampling) -> Model {
    let (nx, nz, h) = (grid.n[0], grid.n[2], grid.h[0]);
    let medium = |f: f64| mlaa::mix(&[(1.0 - f, case.upper), (f, case.lower)]);
    let [mx, mz] = case.normal().map(f64::abs);
    let media: Vec<[f64; 3]> = (0..nx * nz)
        .map(|c| {
            let (x, z) = ((c % nx) as f64 * h, (c / nx) as f64 * h);
            let u = case.below(x, z) / h;
            match sampling {
                Sampling::Node | Sampling::Mlaa2018 | Sampling::Mlaa => {
                    if u >= 0.0 {
                        case.lower
                    } else {
                        case.upper
                    }
                }
                Sampling::Cell => medium(cell_share(case, x, z, h)),
                Sampling::BandNormal => medium(band_limited_step(u)),
                Sampling::Band => medium(band_limited_step(u / mx.max(mz))),
            }
        })
        .collect();
    let media = match sampling {
        Sampling::Mlaa2018 => mlaa::smooth(&media, nx, nz, 1e-3, Options::V2018),
        Sampling::Mlaa => mlaa::smooth(&media, nx, nz, 1e-3, Options::FULL),
        _ => media,
    };
    let mut m = Model::homogeneous(grid, 0.0, 0.0, 0.0);
    for (c, [vp, vs, rho]) in media.into_iter().enumerate() {
        m.vp[c] = vp as f32;
        m.vs[c] = vs as f32;
        m.rho[c] = rho as f32;
    }
    m
}

/// Recorded traces: [component (vx, vz)][receiver][sample], the line above first.
type Traces = Vec<Vec<Vec<f64>>>;

fn run(cfg: &Config, model: Model) -> (Traces, f64) {
    let mut sim = Simulation::with_model(cfg, model).expect("a valid setup");
    sim.run(None, false).expect("a stable run");
    let receivers = sim.receivers.points.len();
    let traces = [Component::Vx, Component::Vz]
        .iter()
        .map(|&c| (0..receivers).map(|r| common::trace(&sim, c, r)).collect())
        .collect();
    (traces, sim.info.points_per_wavelength)
}

/// A run kept in `dir` as `name`, made by `make` if it isn't there yet.
fn kept(dir: &Path, name: &str, make: impl FnOnce() -> Traces) -> Traces {
    let path = dir.join(format!("{name}.npy"));
    if let Ok((shape, data)) = vibe_rations::npy::read(&path) {
        let (receivers, samples) = (shape[1], shape[2]);
        return (0..2)
            .map(|c| {
                (0..receivers)
                    .map(|r| {
                        let at = (c * receivers + r) * samples;
                        data[at..at + samples].iter().map(|&v| v as f64).collect()
                    })
                    .collect()
            })
            .collect();
    }
    let t0 = std::time::Instant::now();
    let traces = make();
    std::fs::create_dir_all(dir).expect("a directory for the runs");
    let (receivers, samples) = (traces[0].len(), traces[0][0].len());
    let flat: Vec<f32> = traces
        .iter()
        .flatten()
        .flatten()
        .map(|&v| v as f32)
        .collect();
    vibe_rations::npy::write(&path, &[2, receivers, samples], &flat).expect("a run kept");
    eprintln!(
        "  {} {name}: {:.0} s",
        dir.display(),
        t0.elapsed().as_secs_f64()
    );
    traces
}

/// a less b, trace by trace.
fn minus(a: &Traces, b: &Traces) -> Traces {
    a.iter()
        .zip(b)
        .map(|(ac, bc)| {
            ac.iter()
                .zip(bc)
                .map(|(x, y)| x.iter().zip(y).map(|(p, q)| p - q).collect())
                .collect()
        })
        .collect()
}

/// The time step every run of a case takes: 0.8 of the finest grid's stability limit with
/// the lower medium everywhere, unless the band-limited step's overshoot makes the reference
/// faster than that allows (the strong contrast at a dip, where every offset between the
/// nodes occurs), and then 0.8 of the reference's own limit. Coarser grids have room to spare.
fn pins(case: &Case) -> Pins {
    let cfg = config(case, REFERENCE, None, None);
    let grid = Simulation::grid(&cfg).expect("a grid");
    let [vp, vs, rho] = case.lower;
    let dt = Simulation::with_model(&cfg, Model::homogeneous(grid, vp, vs, rho))
        .expect("a setup")
        .solver
        .dt();
    let pins = Pins {
        dt,
        vp_max: case.lower[0],
    };
    let reference = model(case, grid, Sampling::Band);
    if Simulation::with_model(
        &config(case, REFERENCE, Some(pins), None),
        reference.clone(),
    )
    .is_ok()
    {
        return pins;
    }
    Pins {
        dt: Simulation::with_model(&cfg, reference)
            .expect("a setup")
            .solver
            .dt(),
        ..pins
    }
}

/// The scattered field of `sampling` on a grid of spacing h: the run less the upper medium's
/// alone. Returns it with the points per wavelength the grid's coefficients were made for.
fn scattered(case: &Case, pins: Pins, h: f64, sampling: Sampling) -> (Traces, f64) {
    let grid = Simulation::grid(&config(case, h, Some(pins), None)).expect("a grid");
    // The upper medium's run has the model's slowest wave, so its band is every run's here.
    let probe = config(case, h, Some(pins), None);
    let [vp, vs, rho] = case.upper;
    let mut ppw = None;
    let direct = kept(&case.dir(), &format!("upper-{h}"), || {
        let (t, p) = run(&probe, Model::homogeneous(grid, vp, vs, rho));
        ppw = Some(p);
        t
    });
    let ppw = ppw.unwrap_or_else(|| {
        Simulation::with_model(&probe, Model::homogeneous(grid, vp, vs, rho))
            .expect("a setup")
            .info
            .points_per_wavelength
    });
    let cfg = config(case, h, Some(pins), Some(ppw));
    let total = kept(&case.dir(), &format!("{}-{h}", sampling.name()), || {
        run(&cfg, model(case, grid, sampling)).0
    });
    (minus(&total, &direct), ppw)
}

/// ‖a - b‖/‖b‖ over the receivers `rs`, both components.
fn misfit(a: &Traces, b: &Traces, rs: std::ops::Range<usize>) -> f64 {
    let (mut num, mut den) = (0.0, 0.0);
    for c in 0..2 {
        for r in rs.clone() {
            for (x, y) in a[c][r].iter().zip(&b[c][r]) {
                num += (x - y) * (x - y);
                den += y * y;
            }
        }
    }
    (num / den).sqrt()
}

/// How much later `a` arrives than `b`, s, from the peak of their correlation (a parabola
/// through its three highest samples), on the normal component at receiver `r`.
fn delay(case: &Case, a: &Traces, b: &Traces, r: usize, dt: f64) -> f64 {
    let [nx, nz] = case.normal();
    let normal = |t: &Traces| -> Vec<f64> {
        t[0][r]
            .iter()
            .zip(&t[1][r])
            .map(|(x, z)| x * nx + z * nz)
            .collect()
    };
    let (a, b) = (normal(a), normal(b));
    let n = a.len() as i64;
    let corr = |lag: i64| -> f64 {
        (0..n)
            .filter(|&i| (0..n).contains(&(i - lag)))
            .map(|i| a[i as usize] * b[(i - lag) as usize])
            .sum()
    };
    let lags = -40..=40;
    let best = lags
        .clone()
        .max_by(|&p, &q| corr(p).total_cmp(&corr(q)))
        .unwrap();
    let (l, c, r) = (corr(best - 1), corr(best), corr(best + 1));
    let shift = 0.5 * (l - r) / (l - 2.0 * c + r);
    (best as f64 + shift) * dt * RECORD_EVERY as f64
}

#[test]
#[ignore = "a study: `just staircase`"]
fn staircase_by_dip_and_sampling() {
    let report = Report::new("staircase");
    println!(
        "{:>7} {:>4} {:>12} {:>5} {:>5} {:>10} {:>10} {:>9}",
        "case", "dip", "sampling", "h", "ppw", "above %", "below %", "delay ms"
    );
    for case in cases() {
        let pins = pins(&case);
        let (reference, _) = scattered(&case, pins, REFERENCE, Sampling::Band);
        // The reference's own error: the same at twice the spacing, and the cells' exact
        // shares on the same grid.
        let mut rows = vec![
            (REFERENCE, Sampling::Cell),
            (CHECK, Sampling::Band),
            (CHECK, Sampling::Cell),
        ];
        for h in SPACINGS {
            rows.extend(SAMPLINGS.iter().map(|&s| (h, s)));
        }
        for (h, sampling) in rows {
            let (s, ppw) = scattered(&case, pins, h, sampling);
            let above = misfit(&s, &reference, 0..COUNT);
            let below = misfit(&s, &reference, COUNT..2 * COUNT);
            let late = delay(&case, &s, &reference, COUNT / 2, pins.dt);
            println!(
                "{:>7} {:>4} {:>12} {:>5} {:>5.2} {:>10.3} {:>10.3} {:>9.4}",
                case.contrast,
                case.dip,
                sampling.name(),
                h,
                ppw,
                100.0 * above,
                100.0 * below,
                1e3 * late
            );
            report.row(
                "dips",
                &[
                    ("contrast", case.contrast.into()),
                    ("dip", case.dip.into()),
                    ("sampling", sampling.name().into()),
                    ("spacing", h.into()),
                    ("ppw", ppw.into()),
                    ("above", above.into()),
                    ("below", below.into()),
                    ("delay", late.into()),
                ],
            );
        }
    }
}

/// A two-material image, 1 below the line z = z0 + slope·x (cell centres at whole numbers).
fn staircase(nx: usize, nz: usize, z0: f64, slope: f64) -> Vec<bool> {
    (0..nx * nz)
        .map(|c| ((c / nx) as f64) >= z0 + slope * (c % nx) as f64)
        .collect()
}

/// Each cell's share of the material below the line, after MLAA.
fn shares(image: &[bool], nx: usize, nz: usize, options: Options) -> Vec<f64> {
    mlaa::blends(nx, nz, |a, b| image[a] != image[b], options)
        .into_iter()
        .enumerate()
        .map(|(c, takes)| {
            let taken: f64 = takes.iter().map(|(_, a)| a).sum();
            if image[c] { 1.0 - taken } else { taken }
        })
        .collect()
}

#[test]
fn mlaa_keeps_edges_along_the_grid() {
    let image = staircase(12, 8, 3.5, 0.0);
    let f = shares(&image, 12, 8, Options::FULL);
    for (c, &v) in f.iter().enumerate() {
        assert_eq!(v, if image[c] { 1.0 } else { 0.0 });
    }
}

#[test]
fn mlaa_moves_no_cell_by_more_than_half_and_keeps_the_area() {
    // A slope of 1 in 4: Z shapes four cells long.
    let (nx, nz) = (40, 20);
    let image = staircase(nx, nz, 5.3, 0.25);
    let f = shares(&image, nx, nz, Options::FULL);
    let before: f64 = image.iter().map(|&b| if b { 1.0 } else { 0.0 }).sum();
    let after: f64 = f.iter().sum();
    assert!((before - after).abs() < 1.0, "{before} against {after}");
    let moved = |c: usize| (f[c] - if image[c] { 1.0 } else { 0.0 }).abs();
    assert!((0..nx * nz).any(|c| moved(c) > 0.0));
    assert!((0..nx * nz).all(|c| moved(c) <= 0.5 + 1e-12));
}

#[test]
fn mlaa_2018_leaves_long_runs_as_stairs() {
    let (nx, nz) = (60, 20);
    let image = staircase(nx, nz, 5.3, 0.1);
    let changed = |g: &[f64]| {
        g.iter()
            .zip(&image)
            .filter(|(v, b)| **v != if **b { 1.0 } else { 0.0 })
            .count()
    };
    let full = changed(&shares(&image, nx, nz, Options::FULL));
    let old = changed(&shares(&image, nx, nz, Options::V2018));
    assert!(full > old, "{full} against {old}");
}

#[test]
fn mlaa_mixes_density_arithmetically_and_moduli_harmonically() {
    let a = [2000.0, 1000.0, 2000.0];
    let b = [3000.0, 1500.0, 2500.0];
    let m = mlaa::mix(&[(0.5, a), (0.5, b)]);
    assert!((m[2] - 2250.0).abs() < 1e-9);
    let p = 1.0 / (0.5 / (a[2] * a[0] * a[0]) + 0.5 / (b[2] * b[0] * b[0]));
    assert!((m[2] * m[0] * m[0] - p).abs() < 1e-6 * p);
    let water = [1500.0, 0.0, 1000.0];
    assert_eq!(mlaa::mix(&[(0.6, water), (0.4, b)])[1], 0.0);
    assert!(mlaa::mix(&[(0.4, water), (0.6, b)])[1] > 0.0);
}

#[test]
fn cell_shares_are_exact_for_a_plane() {
    let case = Case {
        contrast: "mild",
        upper: UPPER,
        lower: LOWER,
        dip: 45.0,
    };
    let [cx, cz] = case.centre();
    // A cell centred on the plane: half of it below, whatever the dip.
    assert!((cell_share(&case, cx, cz, 10.0) - 0.5).abs() < 1e-12);
    // A cell whose nearest corner touches the plane lies wholly below it.
    let corner = case.at(0.0, 5.0 * 2f64.sqrt());
    assert!((cell_share(&case, corner[0], corner[1], 10.0) - 1.0).abs() < 1e-12);
    let flat = Case { dip: 0.0, ..case };
    assert!((cell_share(&flat, cx, cz + 2.5, 10.0) - 0.75).abs() < 1e-12);
}

/// How close each sampling's share of the lower medium comes to the cells' exact shares, by
/// dip, on the 10 m grid: a check on MLAA's geometry alone, no waves.
#[test]
#[ignore = "a study: `just staircase`"]
fn staircase_shares_by_dip() {
    let report = Report::new("staircase");
    println!(
        "{:>4} {:>10} {:>8} {:>8} {:>8}",
        "dip", "sampling", "rms", "max", "area"
    );
    for dip in [0.0, 5.0, 10.0, 15.0, 20.0, 30.0, 45.0] {
        let case = Case {
            contrast: "mild",
            upper: UPPER,
            lower: LOWER,
            dip,
        };
        let h = 10.0;
        let grid = Simulation::grid(&config(&case, h, None, None)).expect("a grid");
        let (nx, nz) = (grid.n[0], grid.n[2]);
        // Away from the layers, where the interface leaves the image.
        let inside = |c: usize| {
            let (i, k) = (c % nx, c / nx);
            let m = (LAYERS / h) as usize;
            i >= m && i < nx - m && k >= m && k < nz - m
        };
        let exact: Vec<f64> = (0..nx * nz)
            .map(|c| cell_share(&case, (c % nx) as f64 * h, (c / nx) as f64 * h, h))
            .collect();
        let image: Vec<bool> = exact
            .iter()
            .enumerate()
            .map(|(c, _)| case.below((c % nx) as f64 * h, (c / nx) as f64 * h) >= 0.0)
            .collect();
        let node: Vec<f64> = image.iter().map(|&b| if b { 1.0 } else { 0.0 }).collect();
        for (name, f) in [
            ("node", node),
            ("mlaa-2018", shares(&image, nx, nz, Options::V2018)),
            ("mlaa", shares(&image, nx, nz, Options::FULL)),
        ] {
            let errors: Vec<f64> = (0..nx * nz)
                .filter(|&c| inside(c) && (exact[c] > 0.0 && exact[c] < 1.0 || f[c] != exact[c]))
                .map(|c| f[c] - exact[c])
                .collect();
            let rms = (errors.iter().map(|e| e * e).sum::<f64>() / errors.len() as f64).sqrt();
            let max = errors.iter().fold(0.0f64, |m, e| m.max(e.abs()));
            let area: f64 = errors.iter().sum::<f64>() / errors.len() as f64;
            println!("{dip:>4} {name:>10} {rms:>8.4} {max:>8.4} {area:>8.4}");
            report.row(
                "shares",
                &[
                    ("dip", dip.into()),
                    ("sampling", name.into()),
                    ("rms", rms.into()),
                    ("max", max.into()),
                    ("mean", area.into()),
                ],
            );
        }
    }
}

/// The disk of the Hessian study (`studies/hessian_disk.rs`): a Poisson solid with a disk 100 m
/// in radius where vp is higher and vs lower by `contrast`, in a square 1.2 km across inside
/// its layers. Here one shot, a vertical force at the top line's middle, recorded by the four
/// lines 50 m inside the layers.
mod disk {
    pub const BACKGROUND: [f64; 3] = [3000.0, 1732.0, 2500.0];
    pub const INTERIOR: f64 = 1200.0;
    pub const CENTRE: f64 = super::LAYERS + 0.5 * INTERIOR;
    pub const RADIUS: f64 = 100.0;
    pub const CLEAR: f64 = 50.0;
    pub const DURATION: f64 = 1.1;
    pub const CONTRASTS: [f64; 2] = [0.02, 0.2];
}

fn disk_medium(contrast: f64) -> [f64; 3] {
    let [vp, vs, rho] = disk::BACKGROUND;
    [vp * (1.0 + contrast), vs * (1.0 - contrast), rho]
}

fn disk_config(h: f64, pins: Option<Pins>, optimised_for: Option<f64>) -> Config {
    let nodes = (disk::INTERIOR / h).round() as usize + 1;
    let layers = (LAYERS / h).round() as usize;
    let points = nodes + 2 * layers;
    let (near, far) = (LAYERS + disk::CLEAR, LAYERS + disk::INTERIOR - disk::CLEAR);
    let time = match pins {
        Some(p) => format!("dt = {:e}", p.dt),
        None => "courant = 0.8".into(),
    };
    let vp_max = pins.map_or(String::new(), |p| format!("pml_vp_max = {}", p.vp_max));
    let band = optimised_for.map_or(String::new(), |p| format!("optimised_for = {p:e}"));
    let [vp, vs, rho] = disk::BACKGROUND;
    let c = disk::CENTRE;
    let toml = format!(
        r#"
        [grid]
        points = [{points}, 1, {points}]
        spacing = {h}
        [time]
        duration = {duration}
        {time}
        [scheme]
        remove_time_dispersion = false
        {band}
        [boundary]
        pml_width = {layers}
        free_surface = false
        {vp_max}
        [output]
        record_every = {RECORD_EVERY}
        [[model.layer]]
        top = 0.0
        vp = {vp}
        vs = {vs}
        rho = {rho}
        [[source]]
        position = [{c}, 0.0, {near}]
        force = [0.0, 0.0, {FORCE:e}]
        wavelet = {{ kind = "ricker", frequency = {F0}, delay = {DELAY} }}
        [receivers]
        components = ["vx", "vz"]
        [[receivers.line]]
        from = [{near}, 0.0, {near}]
        to = [{far}, 0.0, {near}]
        count = 56
        [[receivers.line]]
        from = [{near}, 0.0, {far}]
        to = [{far}, 0.0, {far}]
        count = 56
        [[receivers.line]]
        from = [{near}, 0.0, {s0}]
        to = [{near}, 0.0, {s1}]
        count = 54
        [[receivers.line]]
        from = [{far}, 0.0, {s0}]
        to = [{far}, 0.0, {s1}]
        count = 54
        "#,
        duration = disk::DURATION,
        s0 = near + 20.0,
        s1 = far - 20.0,
    );
    Config::from_toml(&toml).expect("a valid configuration")
}

/// The disk on `grid`, sampled as `sampling` says; the band-limited steps take the distance
/// from the circle, along the radius or (`Band`) in units of h max(|nx|, |nz|).
fn disk_model(grid: Grid, contrast: f64, sampling: Sampling) -> Model {
    let (nx, nz, h) = (grid.n[0], grid.n[2], grid.h[0]);
    let inner = disk_medium(contrast);
    let medium = |f: f64| mlaa::mix(&[(1.0 - f, disk::BACKGROUND), (f, inner)]);
    let inside = |x: f64, z: f64| (x - disk::CENTRE).hypot(z - disk::CENTRE) <= disk::RADIUS;
    let media: Vec<[f64; 3]> = (0..nx * nz)
        .map(|c| {
            let (x, z) = ((c % nx) as f64 * h, (c / nx) as f64 * h);
            let (dx, dz) = (x - disk::CENTRE, z - disk::CENTRE);
            let r = dx.hypot(dz);
            // Distance inside the circle, in node spacings.
            let u = (disk::RADIUS - r) / h;
            match sampling {
                Sampling::Node | Sampling::Mlaa2018 | Sampling::Mlaa => {
                    if inside(x, z) {
                        inner
                    } else {
                        disk::BACKGROUND
                    }
                }
                Sampling::Cell => {
                    if u.abs() > 0.75 {
                        return if u > 0.0 { inner } else { disk::BACKGROUND };
                    }
                    let n = 32;
                    let hits = (0..n * n)
                        .filter(|m| {
                            let sx = x + ((m % n) as f64 + 0.5) / n as f64 * h - 0.5 * h;
                            let sz = z + ((m / n) as f64 + 0.5) / n as f64 * h - 0.5 * h;
                            inside(sx, sz)
                        })
                        .count();
                    medium(hits as f64 / (n * n) as f64)
                }
                Sampling::BandNormal => medium(band_limited_step(u)),
                Sampling::Band => {
                    let scale = if r > 0.0 {
                        (dx.abs().max(dz.abs())) / r
                    } else {
                        1.0
                    };
                    medium(band_limited_step(u / scale))
                }
            }
        })
        .collect();
    let media = match sampling {
        Sampling::Mlaa2018 => mlaa::smooth(&media, nx, nz, 1e-3, Options::V2018),
        Sampling::Mlaa => mlaa::smooth(&media, nx, nz, 1e-3, Options::FULL),
        _ => media,
    };
    let mut m = Model::homogeneous(grid, 0.0, 0.0, 0.0);
    for (c, [vp, vs, rho]) in media.into_iter().enumerate() {
        m.vp[c] = vp as f32;
        m.vs[c] = vs as f32;
        m.rho[c] = rho as f32;
    }
    m
}

/// The disk's scattered field: the run less the background's alone on the same grid.
fn disk_scattered(contrast: f64, pins: Pins, h: f64, sampling: Sampling) -> (Traces, f64) {
    let dir = PathBuf::from("out/staircase/runs/disk").join(format!("{contrast}"));
    let probe = disk_config(h, Some(pins), None);
    let grid = Simulation::grid(&probe).expect("a grid");
    let [vp, vs, rho] = disk::BACKGROUND;
    let background = kept(&dir, &format!("background-{h}"), || {
        run(&probe, Model::homogeneous(grid, vp, vs, rho)).0
    });
    // The disk's slower S sets the coefficients' band: the node-sampled disk's, for every
    // sampling.
    let disk_ppw = Simulation::with_model(&probe, disk_model(grid, contrast, Sampling::Node))
        .expect("a setup")
        .info
        .points_per_wavelength;
    let cfg = disk_config(h, Some(pins), Some(disk_ppw));
    let total = kept(&dir, &format!("{}-{h}", sampling.name()), || {
        run(&cfg, disk_model(grid, contrast, sampling)).0
    });
    (minus(&total, &background), disk_ppw)
}

#[test]
#[ignore = "a study: `just staircase`"]
fn staircase_disk_by_sampling() {
    let report = Report::new("staircase");
    println!(
        "{:>8} {:>12} {:>5} {:>5} {:>8} {:>8}",
        "contrast", "sampling", "h", "ppw", "top %", "rest %"
    );
    let top = 0..56;
    let rest = 56..220;
    for contrast in disk::CONTRASTS {
        let cfg = disk_config(REFERENCE, None, None);
        let grid = Simulation::grid(&cfg).expect("a grid");
        let [vp, vs, rho] = disk_medium(contrast);
        let pins = Pins {
            dt: Simulation::with_model(&cfg, Model::homogeneous(grid, vp, vs, rho))
                .expect("a setup")
                .solver
                .dt(),
            vp_max: vp,
        };
        let (reference, _) = disk_scattered(contrast, pins, REFERENCE, Sampling::BandNormal);
        let mut rows = vec![
            (REFERENCE, Sampling::Cell),
            (CHECK, Sampling::BandNormal),
            (CHECK, Sampling::Cell),
        ];
        for h in SPACINGS {
            rows.extend(SAMPLINGS.iter().map(|&s| (h, s)));
        }
        for (h, sampling) in rows {
            let (s, ppw) = disk_scattered(contrast, pins, h, sampling);
            let near = misfit(&s, &reference, top.clone());
            let far = misfit(&s, &reference, rest.clone());
            println!(
                "{:>8} {:>12} {:>5} {:>5.2} {:>8.3} {:>8.3}",
                contrast,
                sampling.name(),
                h,
                ppw,
                100.0 * near,
                100.0 * far
            );
            report.row(
                "disk",
                &[
                    ("contrast", contrast.into()),
                    ("sampling", sampling.name().into()),
                    ("spacing", h.into()),
                    ("ppw", ppw.into()),
                    ("top", near.into()),
                    ("rest", far.into()),
                ],
            );
        }
    }
}

/// The central 6 km of Marmousi2 (`examples/marmousi2-2d.toml`'s survey), from its 1.25 m
/// sections: a model given finer than the grid, where cell averages (`section::extrude`) are
/// what the repository does, against a pixel model, the 1.25 m samples taken at the nodes as
/// a model at the grid's own resolution would hold them, and MLAA of that. The reference is
/// the cell averages at 2.5 m, checked by the same at 5 m. The sections are the 1.25 m
/// SEG-Y files cut to traces 4800–9600 (x from 6 to 12 km), in `MARMOUSI2_CENTRAL`
/// (`data/marmousi2-central` by default) as `{vp,vs,density}_central.segy`.
mod marmousi {
    pub const INPUT: f64 = 1.25;
    pub const WIDTH: f64 = 6000.0;
    pub const LAYERS: f64 = 400.0;
    pub const F0: f64 = 1.2;
    pub const DELAY: f64 = 1.6 / F0;
    pub const DURATION: f64 = 4.5;
    pub const REFERENCE: f64 = 2.5;
    pub const CHECK: f64 = 5.0;
    pub const SPACINGS: [f64; 2] = [25.0, 12.5];
    /// Cells differ for MLAA where vp, vs or ρ does by more than this, relatively: the 2018
    /// code's 16 grey levels of 255 were about 6%.
    pub const TOLERANCE: f64 = 0.02;
}

struct Sections {
    vp: vibe_rations::section::Section,
    vs: vibe_rations::section::Section,
    rho: vibe_rations::section::Section,
}

fn marmousi_sections() -> Option<Sections> {
    let dir = std::env::var_os("MARMOUSI2_CENTRAL")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("data/marmousi2-central"));
    let read = |name: &str| {
        vibe_rations::section::read_segy(&dir.join(format!("{name}_central.segy"))).ok()
    };
    Some(Sections {
        vp: read("vp")?,
        vs: read("vs")?,
        rho: read("density")?,
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pixel {
    /// The cells' averages, as `vibe-rations extrude` makes them.
    Cell,
    /// The section's sample at each node.
    Node,
    Mlaa2018,
    Mlaa,
}

impl Pixel {
    fn name(self) -> &'static str {
        match self {
            Pixel::Cell => "cell",
            Pixel::Node => "node",
            Pixel::Mlaa2018 => "mlaa-2018",
            Pixel::Mlaa => "mlaa",
        }
    }
}

fn marmousi_model(s: &Sections, grid: Grid, pixel: Pixel) -> Model {
    let (nx, nz, h) = (grid.n[0], grid.n[2], grid.h[0]);
    let media: Vec<[f64; 3]> = match pixel {
        Pixel::Cell => {
            let e = vibe_rations::section::extrude(
                &s.vp,
                &s.vs,
                &s.rho,
                &vibe_rations::section::Extrusion {
                    input_spacing: marmousi::INPUT,
                    spacing: h,
                    ny: None,
                    x: Some([0.0, marmousi::WIDTH]),
                    z: None,
                    speed_scale: 1000.0,
                    rho_scale: 1000.0,
                    smooth: None,
                    slowness: false,
                    max_poisson: None,
                },
            )
            .expect("cell averages");
            assert_eq!((e.n[0], e.n[2]), (nx, nz), "the extrusion's grid");
            (0..nx * nz)
                .map(|c| [e.vp[c] as f64, e.vs[c] as f64, e.rho[c] as f64])
                .collect()
        }
        _ => {
            let step = (h / marmousi::INPUT).round() as usize;
            let at = |q: &vibe_rations::section::Section, c: usize| {
                let (i, k) = (c % nx, c / nx);
                1000.0 * q.values[i * step * q.samples + k * step] as f64
            };
            (0..nx * nz)
                .map(|c| [at(&s.vp, c), at(&s.vs, c), at(&s.rho, c)])
                .collect()
        }
    };
    let media = match pixel {
        Pixel::Mlaa2018 => mlaa::smooth(&media, nx, nz, marmousi::TOLERANCE, Options::V2018),
        Pixel::Mlaa => mlaa::smooth(&media, nx, nz, marmousi::TOLERANCE, Options::FULL),
        _ => media,
    };
    let mut m = Model::homogeneous(grid, 0.0, 0.0, 0.0);
    for (c, [vp, vs, rho]) in media.into_iter().enumerate() {
        m.vp[c] = vp as f32;
        m.vs[c] = vs as f32;
        m.rho[c] = rho as f32;
    }
    m
}

fn marmousi_config(s: &Sections, h: f64, pins: Option<Pins>, optimised_for: Option<f64>) -> Config {
    let nx = (marmousi::WIDTH / h).round() as usize + 1;
    let nz = ((s.vp.samples - 1) as f64 * marmousi::INPUT / h).floor() as usize + 1;
    let layers = (marmousi::LAYERS / h).round() as usize;
    let time = match pins {
        Some(p) => format!("dt = {:e}", p.dt),
        None => "courant = 0.8".into(),
    };
    let vp_max = pins.map_or(String::new(), |p| format!("pml_vp_max = {}", p.vp_max));
    let band = optimised_for.map_or(String::new(), |p| format!("optimised_for = {p:e}"));
    let toml = format!(
        r#"
        [grid]
        points = [{nx}, 1, {nz}]
        spacing = {h}
        [time]
        duration = {duration}
        {time}
        [scheme]
        remove_time_dispersion = false
        {band}
        [boundary]
        pml_width = {layers}
        pml_alpha_frequency = 5.0
        {vp_max}
        [output]
        record_every = {RECORD_EVERY}
        [[model.layer]]
        top = 0.0
        vp = 1500.0
        vs = 0.0
        rho = 1000.0
        [[source]]
        position = [3000.0, 0.0, 50.0]
        explosion = 1e9
        wavelet = {{ kind = "ricker", frequency = {f0}, delay = {delay} }}
        [receivers]
        components = ["vx", "vz"]
        [[receivers.line]]
        from = [500.0, 0.0, 475.0]
        to = [5500.0, 0.0, 475.0]
        count = 201
        "#,
        duration = marmousi::DURATION,
        f0 = marmousi::F0,
        delay = marmousi::DELAY,
    );
    Config::from_toml(&toml).expect("a valid configuration")
}

#[test]
#[ignore = "a study: `just staircase`; needs the 1.25 m sections (MARMOUSI2_CENTRAL)"]
fn staircase_marmousi2_by_sampling() {
    let Some(s) = marmousi_sections() else {
        eprintln!("no Marmousi2 sections; see the `marmousi` module's comment");
        return;
    };
    let dir = PathBuf::from("out/staircase/runs/marmousi2");
    let report = Report::new("staircase");
    // One time step for every run: 0.8 of the reference grid's limit; the layers' speed the
    // model's fastest.
    let cfg = marmousi_config(&s, marmousi::REFERENCE, None, None);
    let grid = Simulation::grid(&cfg).expect("a grid");
    let fastest = s.vp.values.iter().fold(0.0f32, |m, &v| m.max(v)) as f64 * 1000.0;
    let reference_model = marmousi_model(&s, grid, Pixel::Cell);
    let pins = Pins {
        dt: Simulation::with_model(&cfg, reference_model.clone())
            .expect("a setup")
            .solver
            .dt(),
        vp_max: fastest,
    };
    let traces = |h: f64, pixel: Pixel| -> (Traces, f64) {
        let probe = marmousi_config(&s, h, Some(pins), None);
        let grid = Simulation::grid(&probe).expect("a grid");
        // Every sampling at a spacing takes the cell averages' band.
        let ppw = Simulation::with_model(&probe, marmousi_model(&s, grid, Pixel::Cell))
            .expect("a setup")
            .info
            .points_per_wavelength;
        let cfg = marmousi_config(&s, h, Some(pins), Some(ppw));
        let t = kept(&dir, &format!("{}-{h}", pixel.name()), || {
            run(&cfg, marmousi_model(&s, grid, pixel)).0
        });
        (t, ppw)
    };
    let (reference, _) = traces(marmousi::REFERENCE, Pixel::Cell);
    println!(
        "{:>10} {:>6} {:>6} {:>8}",
        "sampling", "h", "ppw", "misfit %"
    );
    let mut rows = vec![(marmousi::CHECK, Pixel::Cell)];
    for h in marmousi::SPACINGS {
        for pixel in [Pixel::Node, Pixel::Mlaa2018, Pixel::Mlaa, Pixel::Cell] {
            rows.push((h, pixel));
        }
    }
    for (h, pixel) in rows {
        let (t, ppw) = traces(h, pixel);
        let all = misfit(&t, &reference, 0..201);
        println!(
            "{:>10} {:>6} {:>6.2} {:>8.3}",
            pixel.name(),
            h,
            ppw,
            100.0 * all
        );
        report.row(
            "marmousi2",
            &[
                ("sampling", pixel.name().into()),
                ("spacing", h.into()),
                ("ppw", ppw.into()),
                ("misfit", all.into()),
            ],
        );
    }
}
