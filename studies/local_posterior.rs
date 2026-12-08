//! Local error bars on LOH.1's section (`studies/loh1_posterior.rs`): what a posterior over a
//! window and a halo around it says about the window, against the whole section's
//! (`just local-posterior <case>`; the research log's "Error bars and cross-talk from the
//! Hessian").
//!
//! On Marmousi2 or Gullfaks the whole section's posterior would take thousands of products,
//! so only a local one is affordable: the same prior and data, but only the nodes within a
//! window and a halo around it free, the rest held at the true model. That is the posterior
//! of the window given the rest, too narrow where the rest trades off with it; the halo lets
//! the nearest of it vary too. Here the window is 500 m square, in the middle of LOH.1's
//! section at 500, 1500 and 2500 m depth (`local_<depth>`), each with halos of 0, 500 and
//! 1000 m, and the report's experiment compares its error bars with the whole section's
//! (`hessian/posterior-loh1`'s profiles) depth by depth.
//!
//! What it writes, under `out/local-posterior/<depth>-<halo>/` (or `$VIBE_RATIONS_REPORT_RAW`):
//! `nystrom.jsonl` as the disk's, `profile-<η%>.csv` (by depth within the window, the
//! posterior's standard deviation over the prior's averaged across it, and the same-node
//! correlations), and `posterior.json`.
//!
//! Its survey, model and prior are `studies/loh1_posterior.rs`'s, copied so that either can
//! change without making the other's report data stale. `LOH1_QUICK=1` and
//! `POSTERIOR_DEVICE` work as there.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rayon::prelude::*;
use serde_json::json;
use vibe_rations::config::Config;
use vibe_rations::inversion::{Compute, Inversion, Observed};
use vibe_rations::model::Model;
use vibe_rations::simulation::Simulation;

mod posterior;
use posterior::*;

const H: f64 = 50.0;
const LAYERS: usize = 20;
/// The section inside the layers: 8 km across, 3 km down from the free surface.
const ACROSS: usize = 161;
const DOWN: usize = 61;
const LAYER: [f64; 3] = [4000.0, 2000.0, 2600.0];
const HALF_SPACE: [f64; 3] = [6000.0, 3464.0, 2700.0];
const INTERFACE: f64 = 1000.0;
const F0: f64 = 3.0;
const DURATION: f64 = 4.0;
/// The data's band, to 2.5 f₀.
const BAND: f64 = 2.5 * F0;
const SHOTS: usize = 16;
const SHOT_SPACING: f64 = 500.0;
const RECEIVER_SPACING: f64 = 100.0;
const SMOOTHING: f64 = 300.0;
const PRIOR_STD: f64 = 0.1;
const NOISE: [f64; 5] = [0.01, 0.03, 0.1, 0.3, 1.0];
const STOP_NOISE: f64 = 0.03;

fn quick() -> bool {
    std::env::var("LOH1_QUICK").is_ok_and(|v| v == "1")
}

/// The most products the approximation may take: `POSTERIOR_RANK` if set.
fn max_rank() -> usize {
    std::env::var("POSTERIOR_RANK")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(if quick() { 2 * BLOCK } else { 384 })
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

fn config() -> String {
    let (nx, nz) = (ACROSS + 2 * LAYERS, DOWN + LAYERS);
    let [vp0, vs0, rho0] = LAYER;
    let [vp1, vs1, rho1] = HALF_SPACE;
    let mut s = format!(
        r#"
        [grid]
        points = [{nx}, 1, {nz}]
        spacing = {H}
        [time]
        duration = {DURATION}
        [boundary]
        pml_width = {LAYERS}
        pml_sponge = 0.0
        [[model.layer]]
        top = 0.0
        vp = {vp0}
        vs = {vs0}
        rho = {rho0}
        [[model.layer]]
        top = {INTERFACE}
        vp = {vp1}
        vs = {vs1}
        rho = {rho1}
        "#
    );
    for x in shot_xs() {
        s += &format!(
            "[[source]]\nposition = [{x}, 0.0, 0.0]\nforce = [0.0, 0.0, 1e9]\n\
             wavelet = {{ kind = \"ricker\", frequency = {F0} }}\n"
        );
    }
    let xs = shot_xs();
    let (from, to) = (xs[0], xs[xs.len() - 1]);
    s += &format!(
        "[receivers]\ncomponents = [\"vx\", \"vz\"]\n[[receivers.line]]\n\
         from = [{from}, 0.0, 0.0]\nto = [{to}, 0.0, 0.0]\ncount = {}\n",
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

/// Whether interior node `n` is inside the absorbing layers.
fn inside(model: &Model, n: usize) -> bool {
    let (x, z) = position(model, n);
    let lo = LAYERS as f64 * H;
    (lo - 1e-6..=lo + (ACROSS - 1) as f64 * H + 1e-6).contains(&x)
        && z <= (DOWN - 1) as f64 * H + 1e-6
}

/// The inversion at the true model, its observed traces its own.
fn setup(keep: impl Fn(&Model, usize) -> bool) -> (Inversion, Model) {
    let base = Path::new(".");
    let cfg = Config::from_toml(&config()).unwrap();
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
    inversion.hold(|n| keep(&m, n)).unwrap();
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
fn data_weight(eta: f64) -> f64 {
    receivers() as f64 * 2.0 * BAND * DURATION / (eta * eta)
}

fn out_dir(case: &str) -> PathBuf {
    let base = std::env::var_os("VIBE_RATIONS_REPORT_RAW")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("out/local-posterior"));
    let dir = base.join(case);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn percent(eta: f64) -> String {
    format!("{}", (eta * 100.0).round())
}

/// The window's half-width (m), and the halos tried around it.
const HALF: f64 = 250.0;
const HALOS: [f64; 3] = [0.0, 500.0, 1000.0];

/// Whether interior node `n` lies within `reach` of the window at `depth` in the middle,
/// inside the layers.
fn near(model: &Model, n: usize, depth: f64, reach: f64) -> bool {
    let (x, z) = position(model, n);
    inside(model, n) && (x - middle()).abs() <= reach + 1e-6 && (z - depth).abs() <= reach + 1e-6
}

fn local(depth: f64) {
    let halos: &[f64] = if quick() { &HALOS[..1] } else { &HALOS };
    for &halo in halos {
        let case = format!("{depth}-{halo}");
        let dir = out_dir(&case);
        let clock = Instant::now();
        let (inversion, model) = setup(|m, n| near(m, n, depth, HALF + halo));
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
        let stop = sigma * sigma * data_weight(STOP_NOISE);
        let seed = 0x5eed_0200 + (depth / 100.0) as u64 + (halo / 10.0) as u64 * 1000;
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
            max_rank().min(3 * nn),
            &dir.join("nystrom.jsonl"),
        );
        let w: Vec<Vec<f64>> = low.vectors.par_iter().map(|u| prior.apply(u)).collect();
        // Free node i's row, if it lies in the window.
        let rows: Vec<Option<usize>> = nodes
            .iter()
            .map(|&m| {
                let (x, z) = position(&model, m);
                ((x - middle()).abs() <= HALF + 1e-6 && (z - depth).abs() <= HALF + 1e-6)
                    .then(|| (z / H).round() as usize)
            })
            .collect();
        let window_rows: Vec<usize> = {
            let mut r: Vec<usize> = rows.iter().flatten().copied().collect();
            r.sort();
            r.dedup();
            r
        };
        let mut levels = serde_json::Map::new();
        for eta in NOISE {
            let sc = sigma * sigma * data_weight(eta);
            let d: Vec<f64> = low.values.iter().map(|m| sc * m / (1.0 + sc * m)).collect();
            let variance: Vec<f64> = (0..3 * nn)
                .into_par_iter()
                .map(|j| {
                    let reduction: f64 = d.iter().zip(&w).map(|(d, w)| d * w[j] * w[j]).sum();
                    (prior.variance[j % nn] - reduction).max(0.0)
                })
                .collect();
            let ratio = |j: usize| (variance[j] / prior.variance[j % nn]).sqrt();
            let corr = |p: usize, q: usize, i: usize| {
                let (jp, jq) = (p * nn + i, q * nn + i);
                let cov = -d
                    .iter()
                    .zip(&w)
                    .map(|(d, w)| d * w[jp] * w[jq])
                    .sum::<f64>();
                cov / (variance[jp] * variance[jq]).sqrt().max(f64::MIN_POSITIVE)
            };
            let tag = percent(eta);
            let mut profile = File::create(dir.join(format!("profile-{tag}.csv"))).unwrap();
            writeln!(
                profile,
                "depth,std_vp,std_vs,std_rho,corr_vp_vs,corr_vp_rho,corr_vs_rho"
            )
            .unwrap();
            for &row in &window_rows {
                let picked: Vec<usize> = (0..nn).filter(|&i| rows[i] == Some(row)).collect();
                let mean = |f: &dyn Fn(usize) -> f64| {
                    picked.iter().map(|&i| f(i)).sum::<f64>() / picked.len() as f64
                };
                writeln!(
                    profile,
                    "{},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6}",
                    row as f64 * H,
                    mean(&|i| ratio(i)),
                    mean(&|i| ratio(nn + i)),
                    mean(&|i| ratio(2 * nn + i)),
                    mean(&|i| corr(0, 1, i)),
                    mean(&|i| corr(0, 2, i)),
                    mean(&|i| corr(1, 2, i))
                )
                .unwrap();
            }
            let in_window: Vec<usize> = (0..nn).filter(|&i| rows[i].is_some()).collect();
            let mean = |f: &dyn Fn(usize) -> f64| {
                in_window.iter().map(|&i| f(i)).sum::<f64>() / in_window.len() as f64
            };
            let level = json!({
                "weight": sc,
                "dof": d.iter().sum::<f64>(),
                "left_out_dof": left_out.map(|t| t * sc),
                "std_vp": mean(&|i| ratio(i)),
                "std_vs": mean(&|i| ratio(nn + i)),
                "std_rho": mean(&|i| ratio(2 * nn + i)),
                "corr_vp_vs": mean(&|i| corr(0, 1, i)),
                "corr_vp_rho": mean(&|i| corr(0, 2, i)),
                "corr_vs_rho": mean(&|i| corr(1, 2, i)),
            });
            println!("{case} η {tag}%: {level}");
            levels.insert(tag, level);
        }
        let out = json!({
            "depth": depth,
            "halo": halo,
            "half": HALF,
            "free_nodes": nn,
            "unknowns": inversion.unknowns(),
            "rank": rank,
            "kept": kept,
            "shift": low.shift,
            "products_seconds": products_seconds,
            "seconds": clock.elapsed().as_secs_f64(),
            "shots": inversion.shots().len(),
            "receivers": receivers(),
            "threads": rayon::current_num_threads(),
            "device": match compute() {
                Compute::Cpu => "CPU".to_string(),
                #[cfg(unix)]
                Compute::Device(open) => open().unwrap().name(),
            },
            "levels": levels,
        });
        fs::write(
            dir.join("posterior.json"),
            serde_json::to_string_pretty(&out).unwrap(),
        )
        .unwrap();
    }
}

#[test]
#[ignore]
fn local_500() {
    local(500.0);
}

#[test]
#[ignore]
fn local_1500() {
    local(1500.0);
}

#[test]
#[ignore]
fn local_2500() {
    local(2500.0);
}
