//! Error bars and cross-talk from the Hessian on a 2D section of LOH.1 (Day et al. 2001; the
//! layer over a half-space of `examples/loh1.toml`): `just loh1-posterior <case>` (the
//! research log's "Error bars and cross-talk from the Hessian").
//!
//! The disk's posterior (`studies/hessian_posterior.rs`) on an earth-like survey: a free surface,
//! a 1 km layer (vp 4000, vs 2000 m/s, ρ 2600 kg/m³) over a half-space (6000, 3464, 2700), 16
//! vertical forces on the surface 500 m apart and receivers of vx and vz every 100 m between the
//! outermost, over 8 km of section and 3 km of depth inside the absorbing layers. Linearised at
//! the true model, so no inversion comes first: the residual is zero and the Hessian is
//! Gauss–Newton's exactly. The prior is the disk's, scaled to the wavelength: a stationary
//! Gaussian field of the relative unknowns, smoothed by σ_s = 300 m (the shortest S wavelength
//! in the layer at 2.5 f₀ is 267 m; the disk's 80 m against 69 m), σ = 0.1, on every node
//! inside the layers. The data's weight is the disk's, c = N/η² with N = 2 · 7.5 Hz · 4 s per
//! receiver.
//!
//! What it writes, under `out/loh1-posterior/<case>/` (or `$VIBE_RATIONS_REPORT_RAW`):
//! `nystrom.jsonl` and `spectrum.csv` as the disk's; `profile-<η%>.csv`, by depth, the
//! posterior's standard deviation over the prior's for vp, vs and ρ and their correlations at a
//! node, averaged over the middle 4 km; `blobs-<η%>.csv`, by depth, what the posterior's mean
//! recovers of a change shaped as the prior's correlation (a = L e, one parameter at the middle
//! of the section) and how much of it appears in the other two (cross-talk), read off the
//! approximation exactly, R a = L U D Uᵀ e; maps on the interior grid at 30% (`std-30-<p>`,
//! `corr-30-<p>-<q>`, the first `eigen-<i>-<p>`) and the recovered blobs at three depths
//! (`blob-<depth>-<p>-<q>`: a change in p, its image in q, over the change's peak).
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
/// Where profiles average: within this of the section's middle.
const MIDDLE: f64 = 2000.0;
/// The depths whose recovered blobs are written as maps.
const BLOB_MAPS: [f64; 3] = [500.0, 1500.0, 2500.0];
const PARAMETERS: [Parameter; 3] = [Parameter::Vp, Parameter::Vs, Parameter::Rho];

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
fn setup() -> (Inversion, Model) {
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
    inversion.hold(|n| inside(&m, n)).unwrap();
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
        .unwrap_or_else(|| PathBuf::from("out/loh1-posterior"));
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

fn true_model(case: &str) {
    let dir = out_dir(case);
    let clock = Instant::now();
    let (inversion, model) = setup();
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
    let Approximation {
        low,
        rank,
        kept,
        left_out,
        seconds: products_seconds,
    } = approximate(
        &product,
        n,
        0x5eed_0101,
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
    let depths: Vec<usize> = (0..DOWN).step_by(2).collect();

    let mut levels = serde_json::Map::new();
    for eta in NOISE {
        let sc = sigma * sigma * data_weight(eta);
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
            "depth,std_vp,std_vs,std_rho,corr_vp_vs,corr_vp_rho,corr_vs_rho"
        )
        .unwrap();
        let mean_in_row = |v: &[f64], row: usize| {
            let picked: Vec<f64> = (0..nn)
                .filter(|&i| rows[i] == (row, true))
                .map(|i| v[i])
                .collect();
            picked.iter().sum::<f64>() / picked.len() as f64
        };
        for row in 0..DOWN {
            let stds = [0, 1, 2].map(|p| mean_in_row(&ratio[p * nn..(p + 1) * nn], row));
            let corrs = [0, 1, 2].map(|k| mean_in_row(&corr[k], row));
            writeln!(
                profile,
                "{},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6}",
                row as f64 * H,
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
            "depth,parameter,recovered,into_vp,into_vs,into_rho,norm_vp,norm_vs,norm_rho"
        )
        .unwrap();
        for (row, p, a, r) in &blobs {
            let ap = &a[p * nn..(p + 1) * nn];
            let aa = dot(ap, ap);
            let into = [0, 1, 2].map(|q| dot(&r[q * nn..(q + 1) * nn], ap) / aa);
            let norms = [0, 1, 2].map(|q| norm(&r[q * nn..(q + 1) * nn]) / aa.sqrt());
            writeln!(
                table,
                "{},{},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6}",
                *row as f64 * H,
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
            if eta == 0.3 && BLOB_MAPS.contains(&(*row as f64 * H)) {
                let peak = ap.iter().fold(0.0f64, |m, v| m.max(v.abs()));
                for (q, image) in PARAMETERS.iter().enumerate() {
                    let scaled: Vec<f64> =
                        r[q * nn..(q + 1) * nn].iter().map(|v| v / peak).collect();
                    let name = format!(
                        "blob-{}-{}-{}.npy",
                        *row as f64 * H,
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

#[test]
#[ignore]
fn loh1_true() {
    true_model("true");
}
