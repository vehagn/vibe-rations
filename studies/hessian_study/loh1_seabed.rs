//! LOH.1 under water: `loh1_posterior`'s error bars and cross-talk from the Hessian, with the
//! same layer over a half-space under a layer of water, an ocean-bottom survey: `just
//! loh1-seabed <case>` (the research log's "The disk under a free surface and under water").
//!
//! The section of `studies/loh1_posterior.rs` (Day et al. 2001's LOH.1 in 2D: a 1 km layer of
//! vp 4000, vs 2000 m/s, ρ 2600 kg/m³ over a half-space of 6000, 3464, 2700) put under water
//! (vp 1500 m/s, ρ 1000 kg/m³) with a free sea surface. The seabed lies midway between two
//! nodes, so the water's last nodes and the rock's first are each wholly one or the other (the
//! interface is cell-averaged, as water on rock is), and the layer's base 1 km below it. 16
//! explosions 500 m apart, 50 m below the sea surface, and receivers of vx and vz every 100 m
//! between the outermost on the seabed's first solid nodes, 25 m into the rock: an
//! ocean-bottom survey, which the land survey of `loh1_posterior` (vertical forces and
//! receivers on the free surface of the rock) is set beside. The section is 8 km across and
//! 3 km of rock deep inside the absorbing layers, at 50 m; the water's P waves are sampled by
//! 4 nodes a wavelength at 2.5 f₀, the layer's S waves by 5.3.
//!
//! Linearised at the true model, as `loh1_posterior`, with its prior (σ = 0.1, smoothed by
//! 300 m) over the rock's nodes alone: the water is held, as its properties are known. The
//! record is 4 s and as much more as the water's two-way time rounds up to in half seconds, so
//! the converted S waves reach the far receivers: the data's weight is c = N/η² with
//! N = 2 · 7.5 Hz · T per receiver for that T.
//!
//! The cases: `deep`, 1025 m of water, and `shallow`, 225 m; `<case>_ring`, a run of 20 s
//! from one shot, to see the side layers drain without their plain damping
//! (`pml_sponge = 0`, as `loh1_posterior`).
//!
//! What it writes, under `out/loh1-seabed/<case>/` (or `$VIBE_RATIONS_REPORT_RAW`): as
//! `loh1_posterior`, with depths in the profiles and blobs both as z from the sea surface
//! (`depth`) and below the seabed (`below_seabed`), and the rock's rows alone. The blobs' maps
//! are those 525, 1525 and 2525 m below the seabed, the nodes nearest `loh1_posterior`'s 500,
//! 1500 and 2500 m below the rock's top.
//!
//! `LOH1_QUICK=1` shrinks it to four shots and two blocks, to try it. `POSTERIOR_DEVICE` and
//! `POSTERIOR_STREAMS` put the runs on a GPU, as for the disk.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rayon::prelude::*;
use serde_json::json;
use vibe_rations::config::{Config, Parameter};
use vibe_rations::inversion::{Compute, Inversion, Observed};
use vibe_rations::model::Model;
use vibe_rations::npy;
use vibe_rations::simulation::Simulation;

// transmission.rs and surveys.rs load the same file, privately.
#[allow(clippy::duplicate_mod)]
#[path = "../posterior/mod.rs"]
mod posterior;
use posterior::*;

const H: f64 = 50.0;
const LAYERS: usize = 20;
/// The section inside the layers: 8 km across, and 3 km of rock down from the seabed.
const ACROSS: usize = 161;
const ROCK: usize = 61;
const WATER: [f64; 3] = [1500.0, 0.0, 1000.0];
const LAYER: [f64; 3] = [4000.0, 2000.0, 2600.0];
const HALF_SPACE: [f64; 3] = [6000.0, 3464.0, 2700.0];
/// The layer's thickness, its base below the seabed.
const THICKNESS: f64 = 1000.0;
const F0: f64 = 3.0;
/// `loh1_posterior`'s record, to which the water's two-way time is added.
const RECORD: f64 = 4.0;
/// The shots' depth below the sea surface: a node.
const SOURCE_DEPTH: f64 = 50.0;
/// The data's band, to 2.5 f₀.
const BAND: f64 = 2.5 * F0;
const SHOTS: usize = 16;
const SHOT_SPACING: f64 = 500.0;
const RECEIVER_SPACING: f64 = 100.0;
const SMOOTHING: f64 = 300.0;
const PRIOR_STD: f64 = 0.1;
const NOISE: [f64; 5] = [0.01, 0.03, 0.1, 0.3, 1.0];
const STOP_NOISE: f64 = 0.03;
/// Where profiles average: within this of the section's middle.
const MIDDLE: f64 = 2000.0;
/// The depths below the seabed whose recovered blobs are written as maps.
const BLOB_MAPS: [f64; 3] = [525.0, 1525.0, 2525.0];
const PARAMETERS: [Parameter; 3] = [Parameter::Vp, Parameter::Vs, Parameter::Rho];

/// The water: its nodes, the seabed midway between the last of them and the rock's first.
#[derive(Clone, Copy)]
struct Water {
    nodes: usize,
}

impl Water {
    fn seabed(self) -> f64 {
        (self.nodes as f64 - 0.5) * H
    }

    /// The rock's first row of nodes, where the receivers are.
    fn first_row(self) -> usize {
        self.nodes
    }

    fn down(self) -> usize {
        self.nodes + ROCK
    }

    /// The record: `RECORD` and the water's two-way time, rounded up to half seconds.
    fn duration(self) -> f64 {
        RECORD + (4.0 * self.seabed() / WATER[0]).ceil() / 2.0
    }
}

fn quick() -> bool {
    std::env::var("LOH1_QUICK").is_ok_and(|v| v == "1")
}

/// The most products the approximation may take: `POSTERIOR_RANK` if set.
fn max_rank() -> usize {
    std::env::var("POSTERIOR_RANK")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(if quick() { 2 * BLOCK } else { 768 })
}

fn shots() -> usize {
    if quick() { 4 } else { SHOTS }
}

/// The section's middle, x (m) on the grid.
fn middle() -> f64 {
    (LAYERS + ACROSS / 2) as f64 * H
}

/// The shots' x: `shots()` of them `SHOT_SPACING` apart (or spread as far, fewer), centred.
fn shot_xs() -> Vec<f64> {
    let n = shots();
    let spacing = SHOT_SPACING * (SHOTS - 1) as f64 / (n - 1) as f64;
    (0..n)
        .map(|i| middle() + spacing * (i as f64 - (n - 1) as f64 / 2.0))
        .collect()
}

fn receivers() -> usize {
    (SHOT_SPACING * (SHOTS - 1) as f64 / RECEIVER_SPACING).round() as usize + 1
}

fn config(water: Water) -> String {
    let (nx, nz) = (ACROSS + 2 * LAYERS, water.down() + LAYERS);
    let [vpw, vsw, rhow] = WATER;
    let [vp0, vs0, rho0] = LAYER;
    let [vp1, vs1, rho1] = HALF_SPACE;
    let (seabed, base) = (water.seabed(), water.seabed() + THICKNESS);
    let duration = water.duration();
    let mut s = format!(
        r#"
        [grid]
        points = [{nx}, 1, {nz}]
        spacing = {H}
        [time]
        duration = {duration}
        [boundary]
        pml_width = {LAYERS}
        pml_sponge = 0.0
        [[model.layer]]
        top = 0.0
        vp = {vpw}
        vs = {vsw}
        rho = {rhow}
        [[model.layer]]
        top = {seabed}
        vp = {vp0}
        vs = {vs0}
        rho = {rho0}
        [[model.layer]]
        top = {base}
        vp = {vp1}
        vs = {vs1}
        rho = {rho1}
        "#
    );
    for x in shot_xs() {
        s += &format!(
            "[[source]]\nposition = [{x}, 0.0, {SOURCE_DEPTH}]\nexplosion = 1e9\n\
             wavelet = {{ kind = \"ricker\", frequency = {F0} }}\n"
        );
    }
    let xs = shot_xs();
    let (from, to) = (xs[0], xs[xs.len() - 1]);
    let z = water.first_row() as f64 * H;
    s += &format!(
        "[receivers]\ncomponents = [\"vx\", \"vz\"]\n[[receivers.line]]\n\
         from = [{from}, 0.0, {z}]\nto = [{to}, 0.0, {z}]\ncount = {}\n",
        receivers()
    );
    s += r#"
        [inversion]
        observed = "unused"
        parameters = ["vp", "vs", "rho"]
        iterations = 1
        reconstruct = false
        "#;
    s
}

/// Interior node `n`'s position (x, z).
fn position(model: &Model, n: usize) -> (f64, f64) {
    let g = model.grid;
    let nx = g.n[0];
    let p = g.position([n % nx, 0, n / nx]);
    (p[0], p[2])
}

/// Whether interior node `n` is in the rock inside the absorbing layers.
fn inside(water: Water, model: &Model, n: usize) -> bool {
    let (x, z) = position(model, n);
    let lo = LAYERS as f64 * H;
    (lo - 1e-6..=lo + (ACROSS - 1) as f64 * H + 1e-6).contains(&x)
        && z > water.seabed()
        && z <= (water.down() - 1) as f64 * H + 1e-6
}

/// The inversion at the true model, its observed traces its own.
fn setup(water: Water) -> (Inversion, Model) {
    let base = Path::new(".");
    let cfg = Config::from_toml(&config(water)).unwrap();
    let grid = Simulation::grid(&cfg).unwrap();
    let model = Model::from_config(grid, &cfg.model, base).unwrap();
    let observed: Vec<Observed> = (0..cfg.sources.len())
        .into_par_iter()
        .map(|s| {
            let mut sim = Simulation::with_model(&cfg.shot(s).unwrap(), model.clone()).unwrap();
            sim.run(None, false).unwrap();
            sim.finish();
            sim.receivers.traces.into()
        })
        .collect();
    let settings = cfg.inversion.clone().unwrap();
    let mut inversion =
        Inversion::new(&cfg, model.clone(), observed, &settings, compute()).unwrap();
    let m = model.clone();
    inversion.hold(|n| inside(water, &m, n)).unwrap();
    println!(
        "{} shots, {} receivers, Δt {:.4e} s, {} unknowns, misfit {:.3e}",
        inversion.shots().len(),
        receivers(),
        inversion.shots()[0].config.time.dt.unwrap_or(f64::NAN),
        inversion.unknowns(),
        inversion.misfit()
    );
    (inversion, model)
}

/// The data's weight c = N/η² for noise level `eta`.
fn data_weight(water: Water, eta: f64) -> f64 {
    receivers() as f64 * 2.0 * BAND * water.duration() / (eta * eta)
}

fn out_dir(case: &str) -> PathBuf {
    let base = std::env::var_os("VIBE_RATIONS_REPORT_RAW")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("out/loh1-seabed"));
    let dir = base.join(case);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// One parameter's part of `v` as a map on the interior grid, NaN off the free nodes.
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

fn true_model(case: &str, water: Water, seed: u64) {
    let dir = out_dir(case);
    let clock = Instant::now();
    let (inversion, model) = setup(water);
    let free = inversion.free();
    assert!(free.iter().all(|(_, n)| *n == free[0].1));
    let nodes = free[0].1.clone();
    let grid = model.grid;
    let (nx, nz) = (grid.n[0], grid.n[2]);
    let prior = Prior::new(nx, nz, nodes.clone(), H, SMOOTHING);
    let (n, nn) = (prior.len(), nodes.len());
    let product = |v: &[f64]| -> Vec<f64> {
        let g = inversion
            .gauss_newton_product(&model, &prior.apply(v))
            .unwrap();
        prior.transpose(&g)
    };
    let sigma = PRIOR_STD;
    let stop = sigma * sigma * data_weight(water, STOP_NOISE);
    let Approximation {
        low,
        rank,
        kept,
        left_out,
        seconds: products_seconds,
    } = approximate(
        &product,
        n,
        seed,
        stop,
        max_rank(),
        &dir.join("nystrom.jsonl"),
    );
    let mut out = serde_json::Map::new();
    out.insert("rank".into(), json!(rank));
    out.insert("kept".into(), json!(kept));
    out.insert("products_seconds".into(), json!(products_seconds));
    out.insert("shift".into(), json!(low.shift));
    out.insert("unknowns".into(), json!(inversion.unknowns()));
    out.insert("whitened".into(), json!(n));
    out.insert("prior_std".into(), json!(sigma));
    out.insert("smoothing".into(), json!(SMOOTHING));
    out.insert("receivers".into(), json!(receivers()));
    out.insert("seabed".into(), json!(water.seabed()));
    out.insert("duration".into(), json!(water.duration()));
    out.insert("shots".into(), json!(inversion.shots().len()));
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
    let shares: Vec<[f64; 3]> = w
        .iter()
        .map(|w| {
            let parts = [0, 1, 2].map(|p| norm(&w[p * nn..(p + 1) * nn]).powi(2));
            let total: f64 = parts.iter().sum();
            parts.map(|x| x / total)
        })
        .collect();
    let mut spectrum = File::create(dir.join("spectrum.csv")).unwrap();
    writeln!(spectrum, "rank,mu,vp,vs,rho").unwrap();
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

    // Free node i's depth row, and whether it is in the middle.
    let rows: Vec<(usize, bool)> = nodes
        .iter()
        .map(|&m| {
            let (x, z) = position(&model, m);
            (
                (z / H).round() as usize,
                (x - middle()).abs() <= MIDDLE + 1e-6,
            )
        })
        .collect();
    // The blobs' centres: the middle column, a node every 100 m down. Whitened index of
    // parameter p at grid node m is p · nx nz + m.
    let column = (middle() / H).round() as usize;
    let depths: Vec<usize> = (water.first_row()..water.down()).step_by(2).collect();

    let mut levels = serde_json::Map::new();
    for eta in NOISE {
        let sc = sigma * sigma * data_weight(water, eta);
        let d: Vec<f64> = low.values.iter().map(|m| sc * m / (1.0 + sc * m)).collect();
        let reduction: Vec<f64> = (0..3 * nn)
            .into_par_iter()
            .map(|j| d.iter().zip(&w).map(|(d, w)| d * w[j] * w[j]).sum())
            .collect();
        let variance: Vec<f64> = (0..3 * nn)
            .map(|j| (prior.variance[j % nn] - reduction[j]).max(0.0))
            .collect();
        let ratio: Vec<f64> = (0..3 * nn)
            .map(|j| (variance[j] / prior.variance[j % nn]).sqrt())
            .collect();
        let pairs = [(0, 1), (0, 2), (1, 2)];
        let corr: Vec<Vec<f64>> = pairs
            .iter()
            .map(|&(p, q)| {
                (0..nn)
                    .map(|i| {
                        let (jp, jq) = (p * nn + i, q * nn + i);
                        let cov = -d
                            .iter()
                            .zip(&w)
                            .map(|(d, w)| d * w[jp] * w[jq])
                            .sum::<f64>();
                        cov / (variance[jp] * variance[jq]).sqrt().max(f64::MIN_POSITIVE)
                    })
                    .collect()
            })
            .collect();
        let tag = percent(eta);

        // Profiles by depth over the middle.
        let mut profile = File::create(dir.join(format!("profile-{tag}.csv"))).unwrap();
        writeln!(
            profile,
            "depth,below_seabed,std_vp,std_vs,std_rho,corr_vp_vs,corr_vp_rho,corr_vs_rho"
        )
        .unwrap();
        let mean_in_row = |v: &[f64], row: usize| {
            let picked: Vec<f64> = (0..nn)
                .filter(|&i| rows[i] == (row, true))
                .map(|i| v[i])
                .collect();
            picked.iter().sum::<f64>() / picked.len() as f64
        };
        for row in water.first_row()..water.down() {
            let stds = [0, 1, 2].map(|p| mean_in_row(&ratio[p * nn..(p + 1) * nn], row));
            let corrs = [0, 1, 2].map(|k| mean_in_row(&corr[k], row));
            writeln!(
                profile,
                "{},{},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6}",
                row as f64 * H,
                row as f64 * H - water.seabed(),
                stds[0],
                stds[1],
                stds[2],
                corrs[0],
                corrs[1],
                corrs[2]
            )
            .unwrap();
        }

        // Blobs: R L e = L U D Uᵀ e, for e at each depth of the middle column, each parameter.
        let blobs: Vec<(usize, usize, Vec<f64>, Vec<f64>)> = depths
            .par_iter()
            .flat_map(|&row| {
                [0, 1, 2].map(|p| {
                    let index = p * nx * nz + row * nx + column;
                    let mut e = vec![0.0; n];
                    e[index] = 1.0;
                    let mut v = vec![0.0; n];
                    for (d, u) in d.iter().zip(&low.vectors) {
                        axpy(d * u[index], u, &mut v);
                    }
                    (row, p, prior.apply(&e), prior.apply(&v))
                })
            })
            .collect();
        let mut table = File::create(dir.join(format!("blobs-{tag}.csv"))).unwrap();
        writeln!(
            table,
            "depth,below_seabed,parameter,recovered,into_vp,into_vs,into_rho,norm_vp,norm_vs,norm_rho"
        )
        .unwrap();
        for (row, p, a, r) in &blobs {
            let ap = &a[p * nn..(p + 1) * nn];
            let aa = dot(ap, ap);
            let into = [0, 1, 2].map(|q| dot(&r[q * nn..(q + 1) * nn], ap) / aa);
            let norms = [0, 1, 2].map(|q| norm(&r[q * nn..(q + 1) * nn]) / aa.sqrt());
            writeln!(
                table,
                "{},{},{},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6}",
                *row as f64 * H,
                *row as f64 * H - water.seabed(),
                PARAMETERS[*p].name(),
                into[*p],
                into[0],
                into[1],
                into[2],
                norms[0],
                norms[1],
                norms[2]
            )
            .unwrap();
            let below = *row as f64 * H - water.seabed();
            if eta == 0.3 && BLOB_MAPS.contains(&below) {
                let peak = ap.iter().fold(0.0f64, |m, v| m.max(v.abs()));
                for (q, image) in PARAMETERS.iter().enumerate() {
                    let scaled: Vec<f64> =
                        r[q * nn..(q + 1) * nn].iter().map(|v| v / peak).collect();
                    let name = format!(
                        "blob-{below}-{}-{}.npy",
                        PARAMETERS[*p].name(),
                        image.name()
                    );
                    write_map(&dir, &name, &prior, &scaled);
                }
            }
        }

        let mut level = serde_json::Map::new();
        level.insert("weight".into(), json!(sc));
        level.insert("dof".into(), json!(d.iter().sum::<f64>()));
        level.insert("left_out_dof".into(), json!(left_out.map(|t| t * sc)));
        for (p, q) in PARAMETERS.iter().enumerate() {
            let dof: f64 = d.iter().zip(&shares).map(|(d, f)| d * f[p]).sum();
            level.insert(format!("dof_{}", q.name()), json!(dof));
        }
        if eta == 0.3 {
            for (p, q) in PARAMETERS.iter().enumerate() {
                write_map(
                    &dir,
                    &format!("std-{tag}-{}.npy", q.name()),
                    &prior,
                    &ratio[p * nn..(p + 1) * nn],
                );
            }
            for (k, &(p, q)) in pairs.iter().enumerate() {
                let name = format!(
                    "corr-{tag}-{}-{}.npy",
                    PARAMETERS[p].name(),
                    PARAMETERS[q].name()
                );
                write_map(&dir, &name, &prior, &corr[k]);
            }
        }
        println!("η {tag}%: {}", serde_json::Value::Object(level.clone()));
        levels.insert(tag, serde_json::Value::Object(level));
    }
    out.insert("levels".into(), serde_json::Value::Object(levels));
    out.insert("seconds".into(), json!(clock.elapsed().as_secs_f64()));
    fs::write(
        dir.join("posterior.json"),
        serde_json::to_string_pretty(&serde_json::Value::Object(out)).unwrap(),
    )
    .unwrap();
}

/// A run of `seconds` from the middle shot, its largest velocity anywhere in each tenth of a
/// second.
fn ring(case: &str, water: Water, seconds: f64) {
    let dir = out_dir(case);
    let mut cfg = Config::from_toml(&config(water)).unwrap();
    cfg.time.duration = seconds;
    let middle = cfg.sources.len() / 2;
    cfg.sources = vec![cfg.sources[middle].clone()];
    let mut sim = Simulation::new(&cfg, Path::new(".")).unwrap();
    let every = (0.1 / sim.solver.dt()).round() as usize;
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
        "largest {largest:e} m/s, the last tenth {:e} of it",
        peaks.last().unwrap() / largest
    );
}

const DEEP: Water = Water { nodes: 21 };
const SHALLOW: Water = Water { nodes: 5 };

#[test]
#[ignore]
fn deep() {
    true_model("deep", DEEP, 0x5eed_0102);
}

#[test]
#[ignore]
fn shallow() {
    true_model("shallow", SHALLOW, 0x5eed_0103);
}

/// The ring's length: `RING_SECONDS`, or 20 s.
fn ring_seconds() -> f64 {
    std::env::var("RING_SECONDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(20.0)
}

#[test]
#[ignore]
fn deep_ring() {
    ring("deep_ring", DEEP, ring_seconds());
}

#[test]
#[ignore]
fn shallow_ring() {
    ring("shallow_ring", SHALLOW, ring_seconds());
}
