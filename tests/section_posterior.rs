//! Local error bars and cross-talk on 2D sections of Marmousi2 and Gullfaks at the true model
//! (`just section-posterior <case>`; the research log's "Local error bars").
//!
//! LOH.1 (`tests/local_posterior.rs`) showed that a window's error bars need a halo of about
//! two of the prior's correlation lengths around it to match the whole section's. Here the
//! same local posterior runs where the whole one is out of reach: a 500 m window in the middle
//! of a section, at a few depths, with halos of 0, 1000 and 1500 m (the last to check the
//! rule), the rest of the section held at the truth. Fluid nodes are never free.
//!
//! A section is a 3D configuration of the repository cut to 2D: one node across y, sources and
//! receivers moved onto y = 0, everything else as written. Marmousi2's is
//! `examples/marmousi2/central-true.toml` (five shots into ocean-bottom nodes; its model files
//! come from `just marmousi2`); Gullfaks's is `$GULLFAKS_CONFIG` (by default
//! `out/gullfaks/gullfaks-true.toml`), whose model stays out of the repository.
//! `SECTION_CONFIG` replaces either, to try the code on another configuration. The prior is the
//! disk's, smoothed over `SMOOTHING` m: Marmousi2's starting models are smoothed over 250 m, so
//! the prior describes the scales the start lacks. The data's weight is the disk's, with the
//! band to 2.5 times the first source's peak frequency.
//!
//! What it writes, under `out/section-posterior/<section>-<depth>-<halo>/` (or
//! `$VIBE_RATIONS_REPORT_RAW`): `nystrom.jsonl` as the disk's; `profile-<η%>.csv` by depth
//! within the window; maps over the free nodes at 30% and 100% (`std-<η%>-<p>.npy`,
//! `corr-<η%>-<p>-<q>.npy`); and `posterior.json`: the window's mean standard deviation over the
//! prior's and same-node correlations, and what the posterior's mean recovers of a change
//! shaped as the prior's correlation at the window's centre, with its cross-talk, at every
//! noise level, with the section's grid, time step and band. `SECTION_QUICK=1` takes two
//! blocks and the window alone; `SECTION_HALOS` (metres, comma-separated) picks the halos;
//! with `POSTERIOR_RANK` set the directories end in `-r<cap>`. `POSTERIOR_DEVICE` works as for
//! the disk.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rayon::prelude::*;
use serde_json::json;
use vibe_rations::config::{Config, Spacing, WaveletConfig};
use vibe_rations::inversion::{Compute, Inversion, Observed};
use vibe_rations::model::Model;
use vibe_rations::npy;
use vibe_rations::simulation::Simulation;

mod posterior;
use posterior::*;

const SMOOTHING: f64 = 250.0;
const PRIOR_STD: f64 = 0.1;
const NOISE: [f64; 5] = [0.01, 0.03, 0.1, 0.3, 1.0];
const STOP_NOISE: f64 = 0.03;
/// The window's half-width (m), and the halos tried around it.
const HALF: f64 = 250.0;
const HALOS: [f64; 3] = [0.0, 1000.0, 1500.0];
const PARAMETERS: [&str; 3] = ["vp", "vs", "rho"];

fn quick() -> bool {
    std::env::var("SECTION_QUICK").is_ok_and(|v| v == "1")
}

/// The halos to run: `SECTION_HALOS` (metres, comma-separated) if set, else all of `HALOS`
/// (the window alone when quick).
fn halos() -> Vec<f64> {
    match std::env::var("SECTION_HALOS") {
        Ok(list) => list
            .split(',')
            .map(|h| {
                h.trim()
                    .parse()
                    .expect("SECTION_HALOS: metres, comma-separated")
            })
            .collect(),
        Err(_) if quick() => HALOS[..1].to_vec(),
        Err(_) => HALOS.to_vec(),
    }
}

/// The most products the approximation may take: `POSTERIOR_RANK` if set.
fn max_rank() -> usize {
    std::env::var("POSTERIOR_RANK")
        .ok()
        .and_then(|r| r.parse().ok())
        .unwrap_or(if quick() { 2 * BLOCK } else { 384 })
}

/// A section: its configuration cut to 2D, the directory its model files are relative to,
/// and the geometry the windows need.
struct Section {
    cfg: Config,
    base: PathBuf,
    h: f64,
    /// The interior's x range and deepest z (m), inside the absorbing layers.
    x: (f64, f64),
    z: (f64, f64),
    receivers: usize,
    band: f64,
}

impl Section {
    fn load(path: &Path) -> Section {
        let mut text = fs::read_to_string(path)
            .unwrap_or_else(|e| panic!("{}: {e} (see the module's doc)", path.display()));
        if !text.contains("[inversion]") {
            text += "\n[inversion]\nobserved = \"unused\"\nparameters = [\"vp\", \"vs\", \"rho\"]\n\
                     iterations = 1\nreconstruct = false\n";
        }
        let mut cfg = Config::from_toml(&text).unwrap();
        cfg.grid.points[1] = 1;
        for s in &mut cfg.sources {
            s.position[1] = 0.0;
        }
        for l in &mut cfg.receivers.lines {
            l.from[1] = 0.0;
            l.to[1] = 0.0;
        }
        for p in &mut cfg.receivers.points {
            p.position[1] = 0.0;
        }
        cfg.snapshots.clear();
        let h = match cfg.grid.spacing {
            Spacing::Uniform(h) => h,
            Spacing::PerAxis(a) => {
                assert_eq!(a[0], a[2], "a section needs square cells");
                a[0]
            }
        };
        let [nx, _, nz] = cfg.grid.points;
        let w = cfg.boundary.pml_width as f64 * h;
        let top = if cfg.boundary.free_surface { 0.0 } else { w };
        let f0 = match cfg.sources[0].wavelet {
            WaveletConfig::Ricker { frequency, .. } | WaveletConfig::Gaussian { frequency, .. } => {
                frequency
            }
        };
        let receivers = cfg.receivers.positions().unwrap().len();
        Section {
            base: path.parent().unwrap().to_path_buf(),
            x: (w, (nx - 1) as f64 * h - w),
            z: (top, (nz - 1) as f64 * h - w),
            receivers,
            band: 2.5 * f0,
            h,
            cfg,
        }
    }

    fn middle(&self) -> f64 {
        0.5 * (self.x.0 + self.x.1)
    }

    /// The data's weight c = N/η² for noise level `eta`.
    fn data_weight(&self, eta: f64) -> f64 {
        self.receivers as f64 * 2.0 * self.band * self.cfg.time.duration / (eta * eta)
    }
}

fn config_path(section: &str) -> PathBuf {
    if let Some(p) = std::env::var_os("SECTION_CONFIG") {
        return PathBuf::from(p);
    }
    match section {
        "marmousi2" => PathBuf::from("examples/marmousi2/central-true.toml"),
        "gullfaks" => std::env::var_os("GULLFAKS_CONFIG")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("out/gullfaks/gullfaks-true.toml")),
        other => panic!("no section {other}"),
    }
}

/// Interior node `n`'s position (x, z).
fn position(model: &Model, n: usize) -> (f64, f64) {
    let g = model.grid;
    let nx = g.n[0];
    let p = g.position([n % nx, 0, n / nx]);
    (p[0], p[2])
}

/// The inversion at the true model, its observed traces its own, free where `keep` says.
fn setup(s: &Section, keep: impl Fn(&Model, usize) -> bool) -> (Inversion, Model) {
    let cfg = &s.cfg;
    let grid = Simulation::grid(cfg).unwrap();
    let model = Model::from_config(grid, &cfg.model, &s.base).unwrap();
    let observed: Vec<Observed> = (0..cfg.sources.len())
        .into_par_iter()
        .map(|i| {
            let mut sim = Simulation::with_model(&cfg.shot(i).unwrap(), model.clone()).unwrap();
            sim.run(None, false).unwrap();
            sim.finish();
            sim.receivers.traces.into()
        })
        .collect();
    let settings = cfg.inversion.clone().unwrap();
    let mut inversion =
        Inversion::new_on(cfg, model.clone(), observed, &settings, compute()).unwrap();
    let m = model.clone();
    inversion.hold(|n| keep(&m, n)).unwrap();
    println!(
        "{} shots, {} receivers, Δt {:.4e} s, {} unknowns, misfit {:.3e}",
        inversion.shots.len(),
        s.receivers,
        inversion.shots[0].config.time.dt.unwrap_or(f64::NAN),
        inversion.unknowns(),
        inversion.misfit()
    );
    (inversion, model)
}

fn out_dir(case: &str) -> PathBuf {
    let base = std::env::var_os("VIBE_RATIONS_REPORT_RAW")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("out/section-posterior"));
    let dir = base.join(case);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn percent(eta: f64) -> String {
    format!("{}", (eta * 100.0).round())
}

/// One parameter's part of `v` as a map on the interior grid, NaN off the free nodes.
fn write_map(dir: &Path, name: &str, prior: &Prior, v: &[f64]) {
    let mut field = vec![f32::NAN; prior.nx * prior.nz];
    for (&n, &v) in prior.nodes.iter().zip(v) {
        field[n] = v as f32;
    }
    npy::write(&dir.join(name), &[prior.nz, prior.nx], &field).unwrap();
}

fn local(section: &str, depth: f64) {
    let s = Section::load(&config_path(section));
    let (x0, h) = (s.middle(), s.h);
    for halo in halos() {
        // A cap set by hand gets its own directory, beside the default's.
        let case = match std::env::var("POSTERIOR_RANK") {
            Ok(_) => format!("{section}-{depth}-{halo}-r{}", max_rank()),
            Err(_) => format!("{section}-{depth}-{halo}"),
        };
        let dir = out_dir(&case);
        let clock = Instant::now();
        let reach = HALF + halo;
        let near = |m: &Model, n: usize, reach: f64| {
            let (x, z) = position(m, n);
            (s.x.0 - 1e-6..=s.x.1 + 1e-6).contains(&x)
                && (s.z.0 - 1e-6..=s.z.1 + 1e-6).contains(&z)
                && (x - x0).abs() <= reach + 1e-6
                && (z - depth).abs() <= reach + 1e-6
        };
        let (inversion, model) = setup(&s, |m, n| near(m, n, reach) && m.vs[n] > 0.0);
        let free = inversion.free();
        assert!(free.iter().all(|(_, n)| *n == free[0].1));
        let nodes = free[0].1.clone();
        let grid = model.grid;
        let (nx, nz) = (grid.n[0], grid.n[2]);
        let prior = Prior::new(nx, nz, nodes.clone(), h, SMOOTHING);
        let (n, nn) = (prior.len(), nodes.len());
        let in_window: Vec<usize> = (0..nn).filter(|&i| near(&model, nodes[i], HALF)).collect();
        assert!(
            !in_window.is_empty(),
            "{case}: the window holds no solid node"
        );
        let product = |v: &[f64]| -> Vec<f64> {
            let g = inversion
                .gauss_newton_product(&model, &prior.apply(v))
                .unwrap();
            prior.transpose(&g)
        };
        let sigma = PRIOR_STD;
        let stop = sigma * sigma * s.data_weight(STOP_NOISE);
        let seed = 0x5eed_0300
            + (depth / 100.0) as u64
            + (halo / 10.0) as u64 * 1000
            + if section == "gullfaks" { 1 << 20 } else { 0 };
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
        // The window's rows, and the free node nearest its centre for the blobs.
        let row = |i: usize| (position(&model, nodes[i]).1 / h).round() as usize;
        let mut window_rows: Vec<usize> = in_window.iter().map(|&i| row(i)).collect();
        window_rows.sort();
        window_rows.dedup();
        let centre = *in_window
            .iter()
            .min_by(|&&a, &&b| {
                let d = |i: usize| {
                    let (x, z) = position(&model, nodes[i]);
                    (x - x0).hypot(z - depth)
                };
                d(a).total_cmp(&d(b))
            })
            .unwrap();
        let centre_node = nodes[centre];

        let mut levels = serde_json::Map::new();
        for eta in NOISE {
            let sc = sigma * sigma * s.data_weight(eta);
            let d: Vec<f64> = low.values.iter().map(|m| sc * m / (1.0 + sc * m)).collect();
            let variance: Vec<f64> = (0..3 * nn)
                .into_par_iter()
                .map(|j| {
                    let reduction: f64 = d.iter().zip(&w).map(|(d, w)| d * w[j] * w[j]).sum();
                    (prior.variance[j % nn] - reduction).max(0.0)
                })
                .collect();
            let ratio: Vec<f64> = (0..3 * nn)
                .map(|j| (variance[j] / prior.variance[j % nn]).sqrt())
                .collect();
            let pairs = [(0, 1), (0, 2), (1, 2)];
            let corr: Vec<Vec<f64>> = pairs
                .iter()
                .map(|&(p, q)| {
                    (0..nn)
                        .into_par_iter()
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

            let mut profile = File::create(dir.join(format!("profile-{tag}.csv"))).unwrap();
            writeln!(
                profile,
                "depth,std_vp,std_vs,std_rho,corr_vp_vs,corr_vp_rho,corr_vs_rho"
            )
            .unwrap();
            let mean_over = |v: &[f64], picked: &[usize]| {
                picked.iter().map(|&i| v[i]).sum::<f64>() / picked.len() as f64
            };
            for &r in &window_rows {
                let picked: Vec<usize> =
                    in_window.iter().copied().filter(|&i| row(i) == r).collect();
                let stds = [0, 1, 2].map(|p| mean_over(&ratio[p * nn..(p + 1) * nn], &picked));
                let corrs = [0, 1, 2].map(|k| mean_over(&corr[k], &picked));
                writeln!(
                    profile,
                    "{},{:.6},{:.6},{:.6},{:.6},{:.6},{:.6}",
                    r as f64 * h,
                    stds[0],
                    stds[1],
                    stds[2],
                    corrs[0],
                    corrs[1],
                    corrs[2]
                )
                .unwrap();
            }

            // The blobs at the window's centre: R L e = L U D Uᵀ e, e at the centre node in
            // parameter p (whitened index p · nx nz + node).
            let mut level = serde_json::Map::new();
            for (p, name) in PARAMETERS.iter().enumerate() {
                let index = p * nx * nz + centre_node;
                let mut e = vec![0.0; n];
                e[index] = 1.0;
                let mut v = vec![0.0; n];
                for (d, u) in d.iter().zip(&low.vectors) {
                    axpy(d * u[index], u, &mut v);
                }
                let (a, r) = (prior.apply(&e), prior.apply(&v));
                let ap = &a[p * nn..(p + 1) * nn];
                let aa = dot(ap, ap);
                for (q, image) in PARAMETERS.iter().enumerate() {
                    let into = dot(&r[q * nn..(q + 1) * nn], ap) / aa;
                    level.insert(format!("blob_{name}_{image}"), json!(into));
                }
            }
            level.insert("weight".into(), json!(sc));
            level.insert("dof".into(), json!(d.iter().sum::<f64>()));
            level.insert("left_out_dof".into(), json!(left_out.map(|t| t * sc)));
            for (p, name) in PARAMETERS.iter().enumerate() {
                level.insert(
                    format!("std_{name}"),
                    json!(mean_over(&ratio[p * nn..(p + 1) * nn], &in_window)),
                );
            }
            for (k, (p, q)) in pairs.iter().enumerate() {
                level.insert(
                    format!("corr_{}_{}", PARAMETERS[*p], PARAMETERS[*q]),
                    json!(mean_over(&corr[k], &in_window)),
                );
            }
            if eta == 0.3 || eta == 1.0 {
                for (p, name) in PARAMETERS.iter().enumerate() {
                    write_map(
                        &dir,
                        &format!("std-{tag}-{name}.npy"),
                        &prior,
                        &ratio[p * nn..(p + 1) * nn],
                    );
                }
                for (k, (p, q)) in pairs.iter().enumerate() {
                    let name = format!("corr-{tag}-{}-{}.npy", PARAMETERS[*p], PARAMETERS[*q]);
                    write_map(&dir, &name, &prior, &corr[k]);
                }
            }
            println!(
                "{case} η {tag}%: {}",
                serde_json::Value::Object(level.clone())
            );
            levels.insert(tag, serde_json::Value::Object(level));
        }
        let (cx, cz) = position(&model, centre_node);
        let out = json!({
            "section": section,
            "depth": depth,
            "halo": halo,
            "half": HALF,
            "middle": x0,
            "centre": [cx, cz],
            "smoothing": SMOOTHING,
            "prior_std": PRIOR_STD,
            "free_nodes": nn,
            "window_nodes": in_window.len(),
            "unknowns": inversion.unknowns(),
            "rank": rank,
            "kept": kept,
            "shift": low.shift,
            "products_seconds": products_seconds,
            "seconds": clock.elapsed().as_secs_f64(),
            "shots": inversion.shots.len(),
            "receivers": s.receivers,
            "spacing": h,
            "points": [s.cfg.grid.points[0], s.cfg.grid.points[2]],
            "dt": inversion.shots[0].config.time.dt,
            "duration": s.cfg.time.duration,
            "band": s.band,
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
fn marmousi2_750() {
    local("marmousi2", 750.0);
}

#[test]
#[ignore]
fn marmousi2_1500() {
    local("marmousi2", 1500.0);
}

#[test]
#[ignore]
fn marmousi2_2500() {
    local("marmousi2", 2500.0);
}

// Gullfaks's section is 2660 m deep inside the layers, so its deepest window sits at 2250 m.

#[test]
#[ignore]
fn gullfaks_750() {
    local("gullfaks", 750.0);
}

#[test]
#[ignore]
fn gullfaks_1500() {
    local("gullfaks", 1500.0);
}

#[test]
#[ignore]
fn gullfaks_2250() {
    local("gullfaks", 2250.0);
}
