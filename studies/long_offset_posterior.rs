//! What long offsets add to the Hessian: the long-offset Marmousi2 survey cut to 2D, at the
//! true model, its offsets kept within 4.5 km (`near`, the 6 km parts' spread) or all of them,
//! to 16 km (`all`): the Gauss–Newton blocks between the parameters at nine points, and the
//! linearised posterior over the whole section, with its error bars and same-node
//! correlations (`just long-offset-posterior <case>`; the research log's "What long offsets
//! add to the Hessian").
//!
//! L-BFGS from the 1 km start was led astray by the far offsets (the log's 2026-12-11 and
//! 2026-12-13 entries): their first arrivals lie more than half a period off, which no
//! curvature at the start can mend. At the true model nothing is a cycle off, so what the
//! Hessian says there is what the data hold. On the disk the survey set the coupling of vs and
//! ρ (0.84 from the top, 0.09 crosswell): do waves that run sideways through the section
//! loosen it here, and where do they narrow the error bars?
//!
//! The survey is `examples/marmousi2/long-offset-true.toml` cut to 2D as
//! `studies/marmousi2_study.rs` cuts it (one node across y, sources and receivers on y = 0):
//! nine explosions 2 km apart in the water, 641 receivers on the seafloor's first solid
//! nodes, 1.2 Hz, recorded for `LOP_DURATION` s (14 by default: a diving S wave needs about
//! 12 s to cross 16 km, the log's "How long the long-offset record is"; 7 is the 3D
//! survey's). Its model files come from `just marmousi2`; `LOP_CONFIG` names another
//! configuration of the same kind, to try the code on. The unknowns are vp, vs and ρ, relative,
//! at every node below 500 m outside the absorbing layers, as the long-offset inversions free
//! them. The `near` survey mutes whole traces beyond 4.5 km, tapered over 350 m of offset, as
//! `long-offset-near.toml` does over its 7 s.
//!
//! The misfit is the plain L2 one (`balance = false`), so that the noise is one level for both
//! surveys and adding the far traces only adds data: noise of rms η times the clean traces'
//! rms over the whole survey (all offsets, components, shots and samples), white below the
//! band's top, 2.5 times the sources' peak frequency, c = 2BT/(S s²) as
//! `studies/posterior_calibration.rs` has it. The far traces are weak, so at a level set by
//! the near ones they hold less than their count says. The prior is `studies/section_posterior.rs`'s:
//! σ = 0.1, smoothed over 250 m.
//!
//! The work is products of the prior-whitened Gauss–Newton Hessian, hundreds a survey and
//! minutes each on a GTX 1080, so it is cut into units that any number of processes, on any
//! machines, take one at a time and write to disk (`products`), and that a last step reads
//! (`assemble`):
//!
//! - `point-<k>`: the Gauss–Newton Hessian between the three parameters' bumps at point k
//!   (`POINTS`), each bump the prior's own shape at that node, Lσ e: three products. Its 3 × 3
//!   block, normalised, is the coupling the disk's studies quote.
//! - `block-<b>-<c>`: the c-th eight products of the b-th block of 32 directions of the
//!   randomised Nyström approximation (`studies/posterior`), drawn from one seed for both
//!   surveys, so their approximations share every direction. Eight, so that a unit takes
//!   minutes on a card and a lane that must give way to another job waits little.
//!
//! A unit is claimed before it is computed: by `LOP_CLAIM`, a shell command run with `{dir}`
//! (the survey's directory's name) and `{unit}` replaced that succeeds only for the first to
//! run it (`mkdir` on one machine, through `ssh` from the others), else by making
//! `claims/<unit>` in the survey's directory; a claim names `LOP_LANE`. A unit claimed and
//! never finished (a process killed) keeps its claim: remove it to have it taken again.
//! `LOP_DONE`, if set, runs after each unit with `{dir}`, `{unit}` and `{path}` (the file
//! written), to copy it where the assembly reads.
//!
//! Environment: `LOP_SURVEYS` (`all,near` by default: units alternate between them, points
//! first), `LOP_KINDS` (`points,blocks` by default), `LOP_RANK` (directions, 768 by default),
//! `LOP_DIR` (the outputs' parent, `out/long-offset-posterior`), `LOP_UNITS` (the most units
//! this process takes), `LOP_GATE` (a shell command run before each unit: the process stops
//! when it fails, so a lane can give way to another job between units), `POSTERIOR_DEVICE` as
//! for the disk, and `LOP_STREAMS` (products at once on a device, a list taken in turn unit by
//! unit to time them; `POSTERIOR_STREAMS` otherwise). The surveys' directories are
//! `<survey>-<duration>s`. The first process to set up records the true traces and writes
//! their rms with the free nodes to `setup.json`; later ones read it and record nothing, as
//! the products need no observed traces.
//!
//! `assemble` reads the longest run of blocks from the first, and every point, of each survey
//! named, and writes beside them: `posterior.json` (dof, the trace the last block found left
//! out, error bars over the prior's and same-node correlations by depth band and region,
//! what the posterior's mean recovers of a bump at each point and its cross-talk, at every
//! noise level, and the points' blocks), `profile-<η%>.csv` by depth for the west, centre and
//! east, `eigenvalues.csv`, and maps at 10, 30 and 100% (`std-<η%>-<p>.npy`,
//! `corr-<η%>-<p>-<q>.npy`, NaN off the free nodes).
//!
//! The Nyström approximation never exceeds the Hessian, so its error bars are upper bounds,
//! and where the data hold more directions than it has (the pilot's 176 of them held every one
//! at every noise level) they are its rank's, not the data's. `cg` finds the posterior at the
//! points exactly: conjugate gradients on (I + σ²c A) x = Lᵀe, preconditioned by the
//! approximation's inverse (`lowrank` writes it once for them), whose own coefficients bound
//! the variance from below (Gauss) and above (Gauss–Radau) at every step, with no more
//! products. Its units, `cg-<η%>-<k>` in `cg-<duration>s`, go on from their last step when a
//! process stops (see `cg`).

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use rayon::prelude::*;
use serde_json::json;
use vibe_rations::config::{Config, WaveletConfig};
use vibe_rations::grid::Grid;
use vibe_rations::inversion::{Compute, Inversion, Observed};
use vibe_rations::model::Model;
use vibe_rations::npy;
use vibe_rations::simulation::Simulation;

mod posterior;
use posterior::*;

const SMOOTHING: f64 = 250.0;
const PRIOR_STD: f64 = 0.1;
const NOISE: [f64; 5] = [0.01, 0.03, 0.1, 0.3, 1.0];
/// The noise level whose degrees of freedom the trace left out is quoted against first.
const STOP_NOISE: f64 = 0.03;
/// The Nyström directions' seed, the same for both surveys.
const SEED: u64 = 0x5eed_1600;
/// The near survey's longest offset (m), and how far beyond it its mute takes to cut whole
/// traces.
const NEAR: f64 = 4500.0;
const NEAR_TAPER: f64 = 350.0;
/// The unknowns' top: the water and the receivers' row stay as they are.
const FIXED_ABOVE: f64 = 500.0;
/// Where the blocks are taken and the bumps' recovery judged: the middles of the west, the
/// centre and the east, at three depths.
const POINTS: [(f64, f64); 9] = [
    (4500.0, 750.0),
    (4500.0, 1500.0),
    (4500.0, 2500.0),
    (8500.0, 750.0),
    (8500.0, 1500.0),
    (8500.0, 2500.0),
    (12500.0, 750.0),
    (12500.0, 1500.0),
    (12500.0, 2500.0),
];
/// The regions profiles are averaged over (x, m), as the long-offset tables split the section.
const REGIONS: [(&str, f64, f64); 4] = [
    ("west", 0.0, 6000.0),
    ("centre", 6000.0, 12000.0),
    ("east", 12000.0, 17000.0),
    ("whole", 0.0, 17000.0),
];
/// Depth bands (m), as the long-offset tables have them.
const BANDS: [(f64, f64); 5] = [
    (500.0, 750.0),
    (750.0, 1000.0),
    (1000.0, 1500.0),
    (1500.0, 2500.0),
    (2500.0, 3125.0),
];
const PARAMETERS: [&str; 3] = ["vp", "vs", "rho"];
const PAIRS: [(usize, usize); 3] = [(0, 1), (0, 2), (1, 2)];
/// Products a unit of a block.
const CHUNK: usize = 8;

fn duration() -> f64 {
    std::env::var("LOP_DURATION")
        .ok()
        .map(|d| d.parse().expect("LOP_DURATION: seconds"))
        .unwrap_or(14.0)
}

fn rank() -> usize {
    std::env::var("LOP_RANK")
        .ok()
        .map(|r| r.parse().expect("LOP_RANK: a number of directions"))
        .unwrap_or(768)
}

fn surveys() -> Vec<String> {
    std::env::var("LOP_SURVEYS")
        .unwrap_or("all,near".into())
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .inspect(|s| assert!(s == "all" || s == "near", "LOP_SURVEYS: all, near"))
        .collect()
}

fn survey_dir(survey: &str) -> PathBuf {
    let base = std::env::var_os("LOP_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("out/long-offset-posterior"));
    let dir = base.join(format!("{survey}-{}s", duration()));
    fs::create_dir_all(dir.join("claims")).unwrap();
    dir
}

/// The survey's configuration, cut to 2D and given an `[inversion]` with the plain L2 misfit,
/// the near survey's mute too.
fn configuration(survey: &str) -> (Config, PathBuf) {
    let path = std::env::var_os("LOP_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("examples/marmousi2/long-offset-true.toml"));
    let mut text = fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e} (see the module's doc)", path.display()));
    assert!(
        !text.contains("[inversion]"),
        "a configuration of the truth"
    );
    let t = duration();
    text += &format!(
        "\n[inversion]\nobserved = \"unused\"\nparameters = [\"vp\", \"vs\", \"rho\"]\n\
         iterations = 1\nreconstruct = false\nbalance = false\nfixed_above = {FIXED_ABOVE}\n"
    );
    if survey == "near" {
        // t = |x|/v + delay: 0 at NEAR, the record's end NEAR_TAPER further.
        let v = NEAR_TAPER / t;
        text += &format!(
            "[[inversion.mute]]\nkeep = \"after\"\nvelocity = {v}\ndelay = {}\ntaper = 0.42\n",
            -NEAR / v
        );
    }
    let mut cfg = Config::from_toml(&text).unwrap();
    cfg.grid.points[1] = 1;
    cfg.time.duration = t;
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
    (cfg, path.parent().unwrap().to_path_buf())
}

/// The data's band: 2.5 times the first source's peak frequency.
fn band(cfg: &Config) -> f64 {
    match cfg.sources[0].wavelet {
        WaveletConfig::Ricker { frequency, .. } | WaveletConfig::Gaussian { frequency, .. } => {
            2.5 * frequency
        }
    }
}

/// A survey set up at the true model: its inversion, the model, the prior over its free
/// nodes, and the clean traces' rms over the whole survey (all offsets).
struct Survey {
    name: String,
    inversion: Inversion,
    model: Model,
    prior: Prior,
    nodes: Vec<usize>,
    rms: f64,
    samples: usize,
    band: f64,
    receivers: usize,
}

impl Survey {
    fn new(name: &str, observed: Option<(Vec<Observed>, f64)>) -> Survey {
        let (cfg, base) = configuration(name);
        let grid = Simulation::grid(&cfg).unwrap();
        let model = Model::from_config(grid, &cfg.model, &base).unwrap();
        let (observed, rms) = observed.unwrap_or_else(|| record(&cfg, &model));
        let samples = observed[0].traces[0].len() / cfg.receivers.positions().unwrap().len();
        let settings = cfg.inversion.clone().unwrap();
        let inversion =
            Inversion::new(&cfg, model.clone(), observed, &settings, compute()).unwrap();
        let free = inversion.free();
        assert!(free.iter().all(|(_, n)| *n == free[0].1));
        let nodes = free[0].1.clone();
        let h = model.grid.h[0];
        assert_eq!(h, model.grid.h[2], "square cells");
        let prior = Prior::new(
            model.grid.n[0],
            model.grid.n[2],
            nodes.clone(),
            h,
            SMOOTHING,
        );
        println!(
            "{name}: {} shots, {} receivers, {} samples, Δt {:.4e} s, {} unknowns, rms {rms:.4e}",
            inversion.shots().len(),
            cfg.receivers.positions().unwrap().len(),
            samples,
            inversion.shots()[0].config.time.dt.unwrap_or(f64::NAN),
            inversion.unknowns(),
        );
        Survey {
            name: name.into(),
            band: band(&cfg),
            receivers: cfg.receivers.positions().unwrap().len(),
            inversion,
            model,
            prior,
            nodes,
            rms,
            samples,
        }
    }

    /// The whitened Gauss–Newton Hessian's product, Lᵀ G L v.
    fn product(&self, v: &[f64]) -> Vec<f64> {
        let g = self
            .inversion
            .gauss_newton_product(&self.model, &self.prior.apply(v))
            .unwrap();
        self.prior.transpose(&g)
    }

    /// Interior node `n`'s position (x, z).
    fn position(&self, n: usize) -> (f64, f64) {
        let g = self.model.grid;
        let p = g.position([n % g.n[0], 0, n / g.n[0]]);
        (p[0], p[2])
    }

    /// The free node nearest (x, z), as an index into `nodes`.
    fn nearest(&self, x: f64, z: f64) -> usize {
        (0..self.nodes.len())
            .min_by(|&a, &b| {
                let d = |i: usize| {
                    let (px, pz) = self.position(self.nodes[i]);
                    (px - x).hypot(pz - z)
                };
                d(a).total_cmp(&d(b))
            })
            .unwrap()
    }

    /// The whitened space's unit vector at free node `i` in parameter `p`.
    fn unit(&self, p: usize, i: usize) -> Vec<f64> {
        let mut e = vec![0.0; self.prior.len()];
        e[p * self.prior.nx * self.prior.nz + self.nodes[i]] = 1.0;
        e
    }
}

/// The true model's traces, shot by shot, and their rms over the whole survey.
fn record(cfg: &Config, model: &Model) -> (Vec<Observed>, f64) {
    let traces: Vec<Vec<Vec<f32>>> = (0..cfg.sources.len())
        .into_par_iter()
        .map(|i| {
            let mut sim = Simulation::with_model(&cfg.shot(i).unwrap(), model.clone()).unwrap();
            sim.run(None, false).unwrap();
            sim.finish();
            sim.receivers.traces
        })
        .collect();
    let (sum, count) = traces
        .iter()
        .flatten()
        .flatten()
        .fold((0.0, 0usize), |(s, c), &v| (s + (v as f64).powi(2), c + 1));
    let rms = (sum / count as f64).sqrt();
    (traces.into_iter().map(Observed::from).collect(), rms)
}

/// The Nyström directions up to block `b` (inclusive), drawn and orthonormalised as
/// `approximate` draws them: the same on every machine.
struct Directions {
    normal: Normal,
    omega: Vec<Vec<f64>>,
    n: usize,
}

impl Directions {
    fn new(n: usize) -> Directions {
        Directions {
            normal: Normal(SEED),
            omega: Vec::new(),
            n,
        }
    }

    fn block(&mut self, b: usize) -> &[Vec<f64>] {
        while self.omega.len() < (b + 1) * BLOCK {
            let mut block: Vec<Vec<f64>> = (0..BLOCK)
                .map(|_| (0..self.n).map(|_| self.normal.sample()).collect())
                .collect();
            orthonormalize(&self.omega, &mut block);
            self.omega.extend(block);
        }
        &self.omega[b * BLOCK..(b + 1) * BLOCK]
    }
}

/// Little-endian f64 vectors of one length, one after another.
fn write_vectors(path: &Path, vectors: &[Vec<f64>]) {
    let part = path.with_extension("part");
    let mut bytes = Vec::with_capacity(vectors.iter().map(|v| 8 * v.len()).sum());
    for v in vectors {
        for x in v {
            bytes.extend(x.to_le_bytes());
        }
    }
    fs::write(&part, bytes).unwrap();
    fs::rename(&part, path).unwrap();
}

fn read_vectors(path: &Path, n: usize) -> Vec<Vec<f64>> {
    let mut bytes = Vec::new();
    File::open(path).unwrap().read_to_end(&mut bytes).unwrap();
    assert_eq!(
        bytes.len() % (8 * n),
        0,
        "{}: not vectors of {n}",
        path.display()
    );
    bytes
        .chunks(8 * n)
        .map(|c| {
            c.chunks(8)
                .map(|b| f64::from_le_bytes(b.try_into().unwrap()))
                .collect()
        })
        .collect()
}

/// Claims `unit` of `survey`: by `LOP_CLAIM` if set, a shell command with `{dir}` (the
/// survey's directory's name) and `{unit}` replaced, else by making `claims/<unit>` in the
/// survey's directory. Either way the claim holds a file `lane` naming `LOP_LANE`, so that a
/// lane can take back the claims of units its killed process left unfinished.
fn claim(dir: &Path, unit: &str) -> bool {
    let lane = std::env::var("LOP_LANE").unwrap_or("?".into());
    match std::env::var("LOP_CLAIM") {
        Ok(template) => Command::new("sh")
            .arg("-c")
            .arg(fill(&template, dir, unit, None))
            .env("LOP_LANE", &lane)
            .status()
            .is_ok_and(|s| s.success()),
        Err(_) => {
            let at = dir.join("claims").join(unit);
            fs::create_dir(&at).is_ok() && fs::write(at.join("lane"), lane).is_ok()
        }
    }
}

/// `template` with `{dir}`, `{unit}`, `{path}` and `{file}` (the path's file name) replaced.
fn fill(template: &str, dir: &Path, unit: &str, path: Option<&Path>) -> String {
    let name = dir.file_name().unwrap().to_string_lossy();
    let mut out = template.replace("{dir}", &name).replace("{unit}", unit);
    if let Some(p) = path {
        out = out
            .replace("{path}", &p.display().to_string())
            .replace("{file}", &p.file_name().unwrap().to_string_lossy());
    }
    out
}

fn done(dir: &Path, unit: &str, path: &Path) {
    if let Ok(template) = std::env::var("LOP_DONE") {
        let status = Command::new("sh")
            .arg("-c")
            .arg(fill(&template, dir, unit, Some(path)))
            .status()
            .unwrap();
        assert!(status.success(), "LOP_DONE failed for {}", path.display());
    }
}

fn log(dir: &Path, line: serde_json::Value) {
    println!("{line}");
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("units.jsonl"))
        .unwrap();
    writeln!(f, "{line}").unwrap();
}

/// Takes units of every survey named until none is left or `LOP_UNITS` are done: the points
/// first, then the blocks, alternating between the surveys.
#[test]
#[ignore = "a study: `just long-offset-posterior products` (hours a survey; see the module's doc)"]
fn products() {
    let names = surveys();
    let most: usize = std::env::var("LOP_UNITS")
        .ok()
        .map(|u| u.parse().expect("LOP_UNITS: a number"))
        .unwrap_or(usize::MAX);
    let clock = Instant::now();
    let set = set_up(&names, clock);
    let n = set[0].prior.len();
    let mut directions = Directions::new(n);
    let blocks = rank() / BLOCK;
    let kinds = std::env::var("LOP_KINDS").unwrap_or("points,blocks".into());
    let mut units: Vec<(usize, String)> = Vec::new();
    for k in 0..POINTS.len() {
        for s in 0..set.len() {
            if kinds.contains("points") {
                units.push((s, format!("point-{k}")));
            }
        }
    }
    for b in (0..blocks).filter(|_| kinds.contains("blocks")) {
        for c in 0..BLOCK / CHUNK {
            for s in 0..set.len() {
                units.push((s, format!("block-{b:03}-{c}")));
            }
        }
    }
    let mut taken = 0;
    for (s, unit) in units {
        if taken >= most {
            break;
        }
        let survey = &set[s];
        let dir = survey_dir(&survey.name);
        let path = dir.join(format!("{unit}.bin"));
        if path.exists() {
            continue;
        }
        if !gate() {
            println!("the gate is shut: stopping");
            break;
        }
        if !claim(&dir, &unit) {
            continue;
        }
        let streams = streams(taken);
        taken += 1;
        let unit_clock = Instant::now();
        let vectors: Vec<Vec<f64>> = if let Some(k) = unit.strip_prefix("point-") {
            let (x, z) = POINTS[k.parse::<usize>().unwrap()];
            let i = survey.nearest(x, z);
            let bumps: Vec<Vec<f64>> = (0..3).map(|p| survey.unit(p, i)).collect();
            in_streams(streams, || {
                bumps.par_iter().map(|e| survey.product(e)).collect()
            })
        } else {
            let (b, c) = unit
                .strip_prefix("block-")
                .unwrap()
                .split_once('-')
                .unwrap();
            let (b, c): (usize, usize) = (b.parse().unwrap(), c.parse().unwrap());
            let omega = directions.block(b)[c * CHUNK..(c + 1) * CHUNK].to_vec();
            in_streams(streams, || {
                omega.par_iter().map(|w| survey.product(w)).collect()
            })
        };
        write_vectors(&path, &vectors);
        log(
            &dir,
            json!({
                "unit": unit,
                "products": vectors.len(),
                "seconds": unit_clock.elapsed().as_secs_f64(),
                "since_start": clock.elapsed().as_secs_f64(),
                "device": device_name(),
                "streams": streams,
                "threads": rayon::current_num_threads(),
            }),
        );
        done(&dir, &unit, &path);
    }
}

/// Each survey named, set up at the true model: the first process records the true traces and
/// writes `setup.json`; later ones read it and record nothing, as the products need no
/// observed traces.
fn set_up(names: &[String], clock: Instant) -> Vec<Survey> {
    // The traces' rms is the survey's whatever the mute, so one set-up's serves both. Once it
    // is known, the Gauss–Newton products need no observed traces (the plain L2 misfit's
    // weights and mutes don't depend on them), and a process records nothing.
    let known = names
        .iter()
        .find_map(|name| fs::read_to_string(survey_dir(name).join("setup.json")).ok())
        .map(|text| {
            let setup: serde_json::Value = serde_json::from_str(&text).unwrap();
            (
                setup["rms"].as_f64().unwrap(),
                setup["samples"].as_u64().unwrap() as usize,
            )
        });
    let mut set: Vec<Survey> = Vec::new();
    for name in names {
        let observed = match (&known, set.first()) {
            (Some((rms, samples)), _) => {
                let (cfg, _) = configuration(name);
                let traces = cfg.receivers.positions().unwrap().len() * samples;
                let zeros = vec![vec![0.0f32; traces]; cfg.receivers.components.len()];
                Some((
                    (0..cfg.sources.len())
                        .map(|_| Observed::from(zeros.clone()))
                        .collect(),
                    *rms,
                ))
            }
            (None, Some(first)) => Some((
                first
                    .inversion
                    .shots()
                    .iter()
                    .map(|s| Observed::from(s.observed.as_ref().clone()))
                    .collect(),
                first.rms,
            )),
            (None, None) => None,
        };
        set.push(Survey::new(name, observed));
        println!("set up in {:.0} s", clock.elapsed().as_secs_f64());
    }
    if known.is_none() {
        for survey in &set {
            write_setup(survey);
        }
    }
    set
}

/// Whether `LOP_GATE`, a shell command run before each unit, lets another start: yes if
/// there is none.
fn gate() -> bool {
    std::env::var("LOP_GATE").map_or(true, |command| {
        Command::new("sh")
            .arg("-c")
            .arg(command)
            .status()
            .is_ok_and(|s| s.success())
    })
}

/// How many products the `taken`-th unit runs at once on a device: `LOP_STREAMS` (a list, its
/// entries taken in turn, to time them against each other), else `POSTERIOR_STREAMS`, else
/// one. On the CPU every product of a unit runs at once on the whole pool.
fn streams(taken: usize) -> usize {
    let list = std::env::var("LOP_STREAMS")
        .or_else(|_| std::env::var("POSTERIOR_STREAMS"))
        .unwrap_or("1".into());
    let list: Vec<usize> = list
        .split(',')
        .map(|k| k.trim().parse().expect("LOP_STREAMS: numbers"))
        .collect();
    list[taken % list.len()]
}

/// Runs `f`, whose parallel loop takes the products, on a pool of `streams` threads on a
/// device (each product opening its own context), or on the whole pool on the CPU.
fn in_streams<T: Send>(streams: usize, f: impl FnOnce() -> T + Send) -> T {
    match compute() {
        Compute::Cpu => f(),
        #[cfg(unix)]
        Compute::Device(_) => rayon::ThreadPoolBuilder::new()
            .num_threads(streams)
            .build()
            .unwrap()
            .install(f),
    }
}

/// What the assembly needs of a survey's set-up without running anything: the free nodes,
/// the clean rms, the samples a trace.
fn write_setup(survey: &Survey) {
    let path = survey_dir(&survey.name).join("setup.json");
    let setup = json!({
        "nodes": survey.nodes,
        "rms": survey.rms,
        "samples": survey.samples,
        "receivers": survey.receivers,
        "band": survey.band,
        "dt": survey.inversion.shots()[0].config.time.dt,
        "unknowns": survey.inversion.unknowns(),
    });
    if let Ok(old) = fs::read_to_string(&path) {
        let old: serde_json::Value = serde_json::from_str(&old).unwrap();
        assert_eq!(
            old["nodes"],
            setup["nodes"],
            "{}: another set-up",
            path.display()
        );
        return;
    }
    fs::write(&path, setup.to_string()).unwrap();
}

fn device_name() -> String {
    match compute() {
        Compute::Cpu => "CPU".to_string(),
        #[cfg(unix)]
        Compute::Device(open) => open().unwrap().name(),
    }
}

fn percent(eta: f64) -> String {
    format!("{}", (eta * 100.0).round())
}

/// One parameter's part of `v` (on the free nodes) as a map on the grid, NaN elsewhere.
fn write_map(dir: &Path, name: &str, prior: &Prior, v: &[f64]) {
    let mut field = vec![f32::NAN; prior.nx * prior.nz];
    for (&n, &v) in prior.nodes.iter().zip(v) {
        field[n] = v as f32;
    }
    npy::write(&dir.join(name), &[prior.nz, prior.nx], &field).unwrap();
}

/// The Gauss–Newton blocks at the points whose units are made (the module's doc), each with
/// its coupling, its asymmetry and its share of the prior at 10% noise; `weight` gives c at a
/// noise level.
fn point_blocks(
    dir: &Path,
    grid: Grid,
    survey_nodes: &[usize],
    weight: impl Fn(f64) -> f64,
) -> Vec<serde_json::Value> {
    let (nx, nz) = (grid.n[0], grid.n[2]);
    let n = 3 * nx * nz;
    let position = |i: usize| {
        let node = survey_nodes[i];
        let p = grid.position([node % nx, 0, node / nx]);
        (p[0], p[2])
    };
    let nearest = |x: f64, z: f64| {
        (0..survey_nodes.len())
            .min_by(|&a, &b| {
                let d = |i: usize| {
                    let (px, pz) = position(i);
                    (px - x).hypot(pz - z)
                };
                d(a).total_cmp(&d(b))
            })
            .unwrap()
    };
    let mut points = Vec::new();
    for (k, &(x, z)) in POINTS.iter().enumerate() {
        let path = dir.join(format!("point-{k}.bin"));
        if !path.exists() {
            continue;
        }
        let columns = read_vectors(&path, n);
        let i = nearest(x, z);
        let index = |p: usize| p * nx * nz + survey_nodes[i];
        let block: Vec<Vec<f64>> = (0..3)
            .map(|a| (0..3).map(|b| columns[a][index(b)]).collect())
            .collect();
        let coupling: Vec<Vec<f64>> = (0..3)
            .map(|a| {
                (0..3)
                    .map(|b| 0.5 * (block[a][b] + block[b][a]) / (block[a][a] * block[b][b]).sqrt())
                    .collect()
            })
            .collect();
        let (px, pz) = position(i);
        points.push(json!({
            "point": k, "at": [px, pz], "block": block, "coupling": coupling,
            "asymmetry": PAIRS.iter().map(|&(a, b)| (block[a][b] - block[b][a]).abs()
                / (block[a][a] * block[b][b]).sqrt()).fold(0.0f64, f64::max),
            "resolved_at_10": (0..3).map(|a| PRIOR_STD * PRIOR_STD * weight(0.1) * block[a][a])
                .collect::<Vec<_>>(),
        }));
    }
    points
}

/// The blocks at the points alone, from the point units made so far, before any block of
/// directions is: `points.json` in each survey's directory, and a table of the couplings and
/// of what every offset adds to the near ones' curvature (seconds, no runs).
#[test]
#[ignore = "a study: `just long-offset-posterior points`, after the point units of `products`"]
fn points() {
    // Each survey's blocks' diagonals by point.
    type Diagonals = Vec<(usize, [f64; 3])>;
    let mut diagonals: Vec<(String, Diagonals)> = Vec::new();
    for name in surveys() {
        let dir = survey_dir(&name);
        let (cfg, _) = configuration(&name);
        let grid = Simulation::grid(&cfg).unwrap();
        let setup: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.join("setup.json")).unwrap()).unwrap();
        let survey_nodes: Vec<usize> = setup["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap() as usize)
            .collect();
        let (rms, samples) = (
            setup["rms"].as_f64().unwrap(),
            setup["samples"].as_u64().unwrap() as usize,
        );
        let band = band(&cfg);
        let weight = |eta: f64| {
            let s = eta * rms;
            2.0 * band * duration() / (samples as f64 * s * s)
        };
        let points = point_blocks(&dir, grid, &survey_nodes, weight);
        fs::write(
            dir.join("points.json"),
            serde_json::to_string_pretty(&json!({ "points": points })).unwrap(),
        )
        .unwrap();
        println!(
            "{name}: point, at (m), coupling vp-vs vp-rho vs-rho, at 10% noise data/prior vp vs rho, asymmetry"
        );
        let mut diagonal = Vec::new();
        for p in &points {
            let c = &p["coupling"];
            let r = &p["resolved_at_10"];
            let at = &p["at"];
            println!(
                "  {} ({:.0}, {:.0})  {:+.3} {:+.3} {:+.3}  {:.3e} {:.3e} {:.3e}  {:.1e}",
                p["point"],
                at[0].as_f64().unwrap(),
                at[1].as_f64().unwrap(),
                c[0][1].as_f64().unwrap(),
                c[0][2].as_f64().unwrap(),
                c[1][2].as_f64().unwrap(),
                r[0].as_f64().unwrap(),
                r[1].as_f64().unwrap(),
                r[2].as_f64().unwrap(),
                p["asymmetry"].as_f64().unwrap()
            );
            let b = &p["block"];
            diagonal.push((
                p["point"].as_u64().unwrap() as usize,
                std::array::from_fn(|a| b[a][a].as_f64().unwrap()),
            ));
        }
        diagonals.push((name, diagonal));
    }
    if let [(a, of_a), (b, of_b)] = &diagonals[..] {
        println!("{a} over {b}, the blocks' diagonals (the same noise level): point vp vs rho");
        for (k, x) in of_a {
            if let Some((_, y)) = of_b.iter().find(|(j, _)| j == k) {
                println!(
                    "  {k}  {:.3} {:.3} {:.3}",
                    x[0] / y[0],
                    x[1] / y[1],
                    x[2] / y[2]
                );
            }
        }
    }
}

/// The Nyström approximation from the longest run of whole blocks in `dir` from the first, in
/// a whitened space of `n`: its eigenpairs less the last half-block's, the products read, the
/// eigenpairs kept, and the trace the last block finds left out of the others' approximation.
fn approximation(dir: &Path, n: usize) -> (LowRank, usize, usize, f64) {
    let chunk = |b: usize, c: usize| dir.join(format!("block-{b:03}-{c}.bin"));
    let blocks = (0..)
        .take_while(|&b| (0..BLOCK / CHUNK).all(|c| chunk(b, c).exists()))
        .count();
    assert!(
        blocks >= 2,
        "{}: {blocks} blocks, two at least",
        dir.display()
    );
    let mut directions = Directions::new(n);
    directions.block(blocks - 1);
    let omega = directions.omega;
    let mut y: Vec<Vec<f64>> = Vec::with_capacity(blocks * BLOCK);
    for b in 0..blocks {
        for c in 0..BLOCK / CHUNK {
            y.extend(read_vectors(&chunk(b, c), n));
        }
    }
    let k = blocks * BLOCK;
    // What the last block finds left out of the approximation from the others.
    let before = nystrom(&omega[..k - BLOCK], &y[..k - BLOCK]);
    let each = before.left_out(&omega[k - BLOCK..], &y[k - BLOCK..]);
    let left_out = (n - (k - BLOCK)) as f64 * each.iter().sum::<f64>() / each.len() as f64;
    drop(before);
    let mut low = nystrom(&omega, &y);
    drop(y);
    let kept = low.values.len().min(k - BLOCK / 2);
    low.values.truncate(kept);
    low.vectors.truncate(kept);
    (low, k, kept, left_out)
}

/// Reads what the units of each survey named left, and writes its posterior (the module's
/// doc).
#[test]
#[ignore = "a study: `just long-offset-posterior assemble`, after `products`"]
fn assemble() {
    for name in surveys() {
        assemble_one(&name);
    }
}

fn assemble_one(name: &str) {
    let clock = Instant::now();
    let dir = survey_dir(name);
    // The prior and the geometry need no runs: the model and the free nodes as an inversion
    // would take them.
    let (cfg, base) = configuration(name);
    let grid = Simulation::grid(&cfg).unwrap();
    let model = Model::from_config(grid, &cfg.model, &base).unwrap();
    let units: Vec<serde_json::Value> = fs::read_to_string(dir.join("units.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let setup: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.join("setup.json")).unwrap()).unwrap();
    let survey_nodes: Vec<usize> = setup["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap() as usize)
        .collect();
    let (rms, samples) = (
        setup["rms"].as_f64().unwrap(),
        setup["samples"].as_u64().unwrap() as usize,
    );
    let n = 3 * model.grid.n[0] * model.grid.n[2];
    let (low, k, kept, left_out) = approximation(&dir, n);
    println!(
        "{name}: {k} products, {kept} kept, left out {left_out:.4e}, {:.0} s",
        clock.elapsed().as_secs_f64()
    );

    let prior = Prior::new(
        model.grid.n[0],
        model.grid.n[2],
        survey_nodes.clone(),
        model.grid.h[0],
        SMOOTHING,
    );
    assert_eq!(prior.len(), n, "{name}: the products' size and the prior's");
    let nn = survey_nodes.len();
    let position = |i: usize| {
        let g = model.grid;
        let node = survey_nodes[i];
        let p = g.position([node % g.n[0], 0, node / g.n[0]]);
        (p[0], p[2])
    };
    let nearest = |x: f64, z: f64| {
        (0..nn)
            .min_by(|&a, &b| {
                let d = |i: usize| {
                    let (px, pz) = position(i);
                    (px - x).hypot(pz - z)
                };
                d(a).total_cmp(&d(b))
            })
            .unwrap()
    };
    let w: Vec<Vec<f64>> = low.vectors.par_iter().map(|u| prior.apply(u)).collect();

    let band = band(&cfg);
    let weight = |eta: f64| {
        let s = eta * rms;
        2.0 * band * duration() / (samples as f64 * s * s)
    };

    let points = point_blocks(&dir, model.grid, &survey_nodes, weight);

    let mut eigen = File::create(dir.join("eigenvalues.csv")).unwrap();
    writeln!(eigen, "rank,value").unwrap();
    for (i, m) in low.values.iter().enumerate() {
        writeln!(eigen, "{},{m:.6e}", i + 1).unwrap();
    }

    let row = |i: usize| (position(i).1 / model.grid.h[2]).round() as usize;
    let mut rows: Vec<usize> = (0..nn).map(row).collect();
    rows.sort();
    rows.dedup();
    let mean_over = |v: &[f64], picked: &[usize]| {
        picked.iter().map(|&i| v[i]).sum::<f64>() / picked.len().max(1) as f64
    };
    let in_region = |i: usize, r: usize| {
        let x = position(i).0;
        x >= REGIONS[r].1 && x < REGIONS[r].2
    };
    let mut levels = serde_json::Map::new();
    for eta in NOISE {
        let sc = PRIOR_STD * PRIOR_STD * weight(eta);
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
        let corr: Vec<Vec<f64>> = PAIRS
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

        // By depth, region by region.
        let mut profile = File::create(dir.join(format!("profile-{tag}.csv"))).unwrap();
        let mut header = vec!["depth".to_string()];
        for (region, _, _) in REGIONS {
            for p in PARAMETERS {
                header.push(format!("{region}_std_{p}"));
            }
            for (p, q) in PAIRS {
                header.push(format!("{region}_corr_{}_{}", PARAMETERS[p], PARAMETERS[q]));
            }
        }
        writeln!(profile, "{}", header.join(",")).unwrap();
        for &r in &rows {
            let mut line = vec![format!("{}", r as f64 * model.grid.h[2])];
            for reg in 0..REGIONS.len() {
                let picked: Vec<usize> = (0..nn)
                    .filter(|&i| row(i) == r && in_region(i, reg))
                    .collect();
                for p in 0..3 {
                    line.push(format!(
                        "{:.6}",
                        mean_over(&ratio[p * nn..(p + 1) * nn], &picked)
                    ));
                }
                for c in &corr {
                    line.push(format!("{:.6}", mean_over(c, &picked)));
                }
            }
            writeln!(profile, "{}", line.join(",")).unwrap();
        }

        // By depth band and region.
        let mut table = serde_json::Map::new();
        for (reg, (region, _, _)) in REGIONS.iter().enumerate() {
            let mut bands = Vec::new();
            for (top, bottom) in BANDS {
                let picked: Vec<usize> = (0..nn)
                    .filter(|&i| {
                        let z = position(i).1;
                        z >= top && z < bottom && in_region(i, reg)
                    })
                    .collect();
                let mut entry = serde_json::Map::new();
                entry.insert("band".into(), json!([top, bottom]));
                entry.insert("nodes".into(), json!(picked.len()));
                for (p, name) in PARAMETERS.iter().enumerate() {
                    entry.insert(
                        format!("std_{name}"),
                        json!(mean_over(&ratio[p * nn..(p + 1) * nn], &picked)),
                    );
                }
                for (c, (p, q)) in PAIRS.iter().enumerate() {
                    entry.insert(
                        format!("corr_{}_{}", PARAMETERS[*p], PARAMETERS[*q]),
                        json!(mean_over(&corr[c], &picked)),
                    );
                }
                bands.push(serde_json::Value::Object(entry));
            }
            table.insert(region.to_string(), json!(bands));
        }

        // What the posterior's mean recovers of a bump at each point: R L e = L U D Uᵀ e.
        let mut recovered = Vec::new();
        for &(x, z) in &POINTS {
            let i = nearest(x, z);
            let mut entry = serde_json::Map::new();
            for (p, pname) in PARAMETERS.iter().enumerate() {
                let index = p * prior.nx * prior.nz + survey_nodes[i];
                let mut v = vec![0.0; n];
                for (d, u) in d.iter().zip(&low.vectors) {
                    axpy(d * u[index], u, &mut v);
                }
                let mut e = vec![0.0; n];
                e[index] = 1.0;
                let (a, r) = (prior.apply(&e), prior.apply(&v));
                let ap = &a[p * nn..(p + 1) * nn];
                let aa = dot(ap, ap);
                for (q, image) in PARAMETERS.iter().enumerate() {
                    let into = dot(&r[q * nn..(q + 1) * nn], ap) / aa;
                    entry.insert(format!("{pname}_into_{image}"), json!(into));
                }
            }
            entry.insert("at".into(), json!(position(i)));
            recovered.push(serde_json::Value::Object(entry));
        }

        let mut level = serde_json::Map::new();
        level.insert("weight".into(), json!(sc));
        level.insert("dof".into(), json!(d.iter().sum::<f64>()));
        level.insert("left_out_dof".into(), json!(left_out * sc));
        level.insert("bands".into(), serde_json::Value::Object(table));
        level.insert("recovered".into(), json!(recovered));
        if [0.1, 0.3, 1.0].contains(&eta) {
            for (p, pname) in PARAMETERS.iter().enumerate() {
                write_map(
                    &dir,
                    &format!("std-{tag}-{pname}.npy"),
                    &prior,
                    &ratio[p * nn..(p + 1) * nn],
                );
            }
            for (c, (p, q)) in PAIRS.iter().enumerate() {
                let file = format!("corr-{tag}-{}-{}.npy", PARAMETERS[*p], PARAMETERS[*q]);
                write_map(&dir, &file, &prior, &corr[c]);
            }
        }
        println!(
            "{name} η {tag}%: dof {:.1}, left out {:.1}",
            d.iter().sum::<f64>(),
            left_out * sc
        );
        levels.insert(tag, serde_json::Value::Object(level));
    }

    let seconds: f64 = units.iter().filter_map(|u| u["seconds"].as_f64()).sum();
    let out = json!({
        "survey": name,
        "duration": duration(),
        "near": NEAR,
        "smoothing": SMOOTHING,
        "prior_std": PRIOR_STD,
        "free_nodes": nn,
        "whitened": n,
        "products": k,
        "kept": kept,
        "left_out_trace": left_out,
        "stop_noise": STOP_NOISE,
        "left_out_dof_at_stop": left_out * PRIOR_STD * PRIOR_STD * weight(STOP_NOISE),
        "shift": low.shift,
        "largest": low.values.first(),
        "smallest": low.values.last(),
        "rms": rms,
        "samples": samples,
        "band": band,
        "receivers": cfg.receivers.positions().unwrap().len(),
        "shots": cfg.sources.len(),
        "spacing": model.grid.h[0],
        "points": [cfg.grid.points[0], cfg.grid.points[2]],
        "unit_seconds": seconds,
        "units": units,
        "assemble_seconds": clock.elapsed().as_secs_f64(),
        "blocks_at_points": points,
        "levels": levels,
    });
    fs::write(
        dir.join("posterior.json"),
        serde_json::to_string_pretty(&out).unwrap(),
    )
    .unwrap();
}

/// Each survey's Nyström approximation as `assemble` makes it, written once beside its blocks
/// for `cg`: `lowrank.bin` (the eigenvectors, as the units' vectors are) and `lowrank.json`
/// (the eigenvalues, the shift, the products, the trace left out). Minutes and about 10 GiB
/// a survey, no runs.
#[test]
#[ignore = "a study: `just long-offset-posterior lowrank`, after `products`"]
fn lowrank() {
    for name in surveys() {
        let clock = Instant::now();
        let dir = survey_dir(&name);
        let (cfg, _) = configuration(&name);
        let grid = Simulation::grid(&cfg).unwrap();
        let n = 3 * grid.n[0] * grid.n[2];
        let (low, k, kept, left_out) = approximation(&dir, n);
        write_vectors(&dir.join("lowrank.bin"), &low.vectors);
        let part = dir.join("lowrank.json.part");
        fs::write(
            &part,
            json!({
                "values": low.values, "shift": low.shift, "products": k, "kept": kept,
                "left_out_trace": left_out, "whitened": n,
            })
            .to_string(),
        )
        .unwrap();
        fs::rename(&part, dir.join("lowrank.json")).unwrap();
        println!(
            "{name}: {k} products, {kept} kept, shift {:.4e}, smallest {:.4e}, {:.0} s",
            low.shift,
            low.values.last().unwrap(),
            clock.elapsed().as_secs_f64()
        );
    }
}

/// What `lowrank` wrote for a survey.
fn read_low_rank(dir: &Path, n: usize) -> LowRank {
    let meta: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.join("lowrank.json")).unwrap()).unwrap();
    assert_eq!(
        meta["whitened"].as_u64(),
        Some(n as u64),
        "{}",
        dir.display()
    );
    let values: Vec<f64> = meta["values"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect();
    let vectors = read_vectors(&dir.join("lowrank.bin"), n);
    assert_eq!(values.len(), vectors.len(), "{}", dir.display());
    LowRank {
        values,
        vectors,
        shift: meta["shift"].as_f64().unwrap(),
    }
}

/// The noise levels `cg` solves at, as fractions: `LOP_CG_NOISE`, 100% then 30% by default.
fn cg_noise() -> Vec<f64> {
    std::env::var("LOP_CG_NOISE")
        .unwrap_or("1.0,0.3".into())
        .split(',')
        .map(|e| e.trim().parse().expect("LOP_CG_NOISE: fractions"))
        .collect()
}

/// The points `cg` solves at, indices into `POINTS`: `LOP_CG_POINTS`, all by default.
fn cg_points() -> Vec<usize> {
    std::env::var("LOP_CG_POINTS")
        .map(|list| {
            list.split(',')
                .map(|k| k.trim().parse().expect("LOP_CG_POINTS: indices"))
                .inspect(|&k: &usize| assert!(k < POINTS.len(), "LOP_CG_POINTS: 0 to 8"))
                .collect()
        })
        .unwrap_or_else(|_| (0..POINTS.len()).collect())
}

fn env_or<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name)
        .ok()
        .map(|v| v.parse().unwrap_or_else(|_| panic!("{name}: {v}")))
        .unwrap_or(default)
}

/// Values a piece of a vector, for the deflation's sums: each piece's sums are the same
/// whatever thread takes it.
const PIECE: usize = 4096;

/// The conjugate gradients' preconditioner: the Nyström approximation's inverse,
/// (I + sc Â)⁻¹ = I − U D Uᵀ with D = sc λ / (1 + sc λ).
struct Deflation<'a> {
    d: Vec<f64>,
    vectors: &'a [Vec<f64>],
}

impl<'a> Deflation<'a> {
    fn new(low: &'a LowRank, sc: f64) -> Deflation<'a> {
        Deflation {
            d: low.values.iter().map(|m| sc * m / (1.0 + sc * m)).collect(),
            vectors: &low.vectors,
        }
    }

    /// (I − U D Uᵀ) r, the same bits on any number of threads.
    fn apply(&self, r: &[f64]) -> Vec<f64> {
        let c: Vec<f64> = self
            .vectors
            .par_iter()
            .zip(&self.d)
            .map(|(u, d)| d * dot(u, r))
            .collect();
        let mut z = r.to_vec();
        z.par_chunks_mut(PIECE).enumerate().for_each(|(piece, z)| {
            let from = piece * PIECE;
            let to = from + z.len();
            for (u, c) in self.vectors.iter().zip(&c) {
                for (z, u) in z.iter_mut().zip(&u[from..to]) {
                    *z -= c * u;
                }
            }
        });
        z
    }
}

/// One conjugate-gradient solve of M x = b, M = I + sc A, preconditioned by a `Deflation` and
/// started from x = 0, a product at a time. Its steps' own coefficients bound bᵀM⁻¹b, the
/// posterior's variance over σ², from both sides with no more products: Gauss's quadrature from
/// below (the sum of α rᵀz: Hestenes and Stiefel 1952's identity; Strakoš and Tichý 2002, and
/// 2005 with a preconditioner) and Gauss–Radau's from above, given μ ≤ the preconditioned
/// operator's smallest eigenvalue (Meurant and Tichý 2013's recurrence for γ^(μ), as their 2019
/// paper restates it). The Nyström approximation never exceeds A but by its shift ν off its
/// range, so μ = 1 − 2 sc ν.
#[derive(Clone)]
struct Solve {
    b: Vec<f64>,
    x: Vec<f64>,
    r: Vec<f64>,
    p: Vec<f64>,
    /// rᵀz, z the preconditioned residual.
    rz: f64,
    /// Radau's γ^(μ): ‖x − x_k‖²_M ≤ γ^(μ) rᵀz.
    radau: f64,
    lower: f64,
    upper: f64,
    iterations: usize,
    /// Why the solve stopped, once it has.
    done: Option<String>,
    /// (iteration, lower, upper, ‖r‖/‖b‖) after each step.
    history: Vec<[f64; 4]>,
}

impl Solve {
    fn new(b: Vec<f64>, deflation: &Deflation, mu: f64) -> Solve {
        let z = deflation.apply(&b);
        let rz = dot(&b, &z);
        let radau = if mu > 0.0 { 1.0 / mu } else { f64::NAN };
        Solve {
            x: vec![0.0; b.len()],
            r: b.clone(),
            p: z,
            rz,
            radau,
            lower: 0.0,
            upper: radau * rz,
            iterations: 0,
            done: None,
            history: Vec::new(),
            b,
        }
    }

    /// A step, given q = M p, and whether the solve is done: the bounds within `tolerance` of
    /// each other (or, without μ, the residual), the residual nothing, or `most` steps taken.
    fn step(&mut self, q: &[f64], deflation: &Deflation, mu: f64, tolerance: f64, most: usize) {
        let alpha = self.rz / dot(&self.p, q);
        axpy(alpha, &self.p, &mut self.x);
        axpy(-alpha, q, &mut self.r);
        self.lower += alpha * self.rz;
        let z = deflation.apply(&self.r);
        let next = dot(&self.r, &z);
        let beta = next / self.rz;
        if mu > 0.0 {
            let g = self.radau - alpha;
            self.radau = g / (mu * g + beta);
            self.upper = self.lower + self.radau * next;
        }
        self.rz = next;
        self.p = z.iter().zip(&self.p).map(|(z, p)| z + beta * p).collect();
        self.iterations += 1;
        let residual = norm(&self.r) / norm(&self.b);
        self.history
            .push([self.iterations as f64, self.lower, self.upper, residual]);
        let gap = (self.upper - self.lower) / self.lower;
        self.done = if mu > 0.0 && gap <= tolerance {
            Some("bounds".into())
        } else if mu <= 0.0 && residual <= RESOLVE_TOLERANCE {
            Some("residual".into())
        } else if residual <= 1e-12 {
            Some("exact".into())
        } else if self.iterations >= most {
            Some("capped".into())
        } else {
            None
        };
    }

    /// bᵀx + xᵀr: Gauss's bound again, from the iterate (2bᵀx − xᵀMx).
    fn quadratic(&self) -> f64 {
        dot(&self.b, &self.x) + dot(&self.x, &self.r)
    }

    /// The solves' bilinear estimate of b_aᵀM⁻¹b_b, ½(b_aᵀx_b + x_aᵀr_b + b_bᵀx_a + x_bᵀr_a),
    /// off by (M⁻¹b_a − x_a)ᵀM(M⁻¹b_b − x_b), within √(gap_a gap_b).
    fn between(a: &Solve, b: &Solve) -> f64 {
        0.5 * (dot(&a.b, &b.x) + dot(&a.x, &b.r) + dot(&b.b, &a.x) + dot(&b.x, &a.r))
    }
}

/// Where a unit's solves stand: their vectors in `<unit>.state-<step>.bin` (x, r and p of each
/// solve in turn), the rest in `<unit>.state.json`, which names the file.
fn save_state(dir: &Path, unit: &str, solves: &[Solve], meta: serde_json::Value) {
    let step = meta["step"].as_u64().unwrap();
    let vectors: Vec<Vec<f64>> = solves
        .iter()
        .flat_map(|s| [s.x.clone(), s.r.clone(), s.p.clone()])
        .collect();
    let file = format!("{unit}.state-{step}.bin");
    write_vectors(&dir.join(&file), &vectors);
    let solves: Vec<serde_json::Value> = solves
        .iter()
        .map(|s| {
            json!({
                "rz": s.rz, "radau": s.radau, "lower": s.lower, "upper": s.upper,
                "iterations": s.iterations, "done": s.done, "history": s.history,
            })
        })
        .collect();
    let mut meta = meta;
    meta["file"] = json!(file);
    meta["solves"] = json!(solves);
    let path = dir.join(format!("{unit}.state.json"));
    let previous = fs::read_to_string(&path).ok();
    let part = path.with_extension("json.part");
    fs::write(&part, meta.to_string()).unwrap();
    fs::rename(&part, &path).unwrap();
    if let Some(old) = previous {
        let old: serde_json::Value = serde_json::from_str(&old).unwrap();
        if old["file"].as_str() != Some(&file) {
            let _ = fs::remove_file(dir.join(old["file"].as_str().unwrap()));
        }
    }
}

/// A unit's solves as `save_state` left them, given their right-hand sides, and its other
/// values, if there is a state.
fn load_state(dir: &Path, unit: &str, b: &[Vec<f64>]) -> Option<(Vec<Solve>, serde_json::Value)> {
    let meta: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.join(format!("{unit}.state.json"))).ok()?)
            .unwrap();
    let n = b[0].len();
    let vectors = read_vectors(&dir.join(meta["file"].as_str().unwrap()), n);
    assert_eq!(vectors.len(), 3 * b.len(), "{unit}: another state");
    let number = |v: &serde_json::Value| v.as_f64().unwrap_or(f64::NAN);
    let mut vectors = vectors.into_iter();
    let solves = meta["solves"]
        .as_array()
        .unwrap()
        .iter()
        .zip(b)
        .map(|(s, b)| Solve {
            b: b.clone(),
            x: vectors.next().unwrap(),
            r: vectors.next().unwrap(),
            p: vectors.next().unwrap(),
            rz: number(&s["rz"]),
            radau: number(&s["radau"]),
            lower: number(&s["lower"]),
            upper: number(&s["upper"]),
            iterations: s["iterations"].as_u64().unwrap() as usize,
            done: s["done"].as_str().map(String::from),
            history: s["history"]
                .as_array()
                .unwrap()
                .iter()
                .map(|h| std::array::from_fn(|i| number(&h[i])))
                .collect(),
        })
        .collect();
    Some((solves, meta))
}

/// The posterior at the points exactly, by conjugate gradients deflated with each survey's
/// Nyström approximation (`lowrank`): a unit `cg-<η%>-<k>` solves (I + σ²c A) x = Lᵀe for the
/// three parameters at point k in every survey named, six solves stepped together so that a
/// card runs six products at once, and writes `cg-<η%>-<k>.json` (each survey's 3 × 3
/// posterior block over σ², its bounds, the Nyström's block, the couplings, how the bounds
/// closed) and `cg-<η%>-<k>.x.bin` (the solutions: σ² L x is the posterior covariance's
/// column) in `cg-<duration>s`. Units are claimed as `products`' are, the gate asked before
/// every step and the solves saved after it (`<unit>.state.json`), so a process stopped
/// between steps loses nothing and the next to take the unit on this machine goes on from
/// there, a unit with a state here first. `LOP_CG_NOISE` (fractions, `1.0,0.3`),
/// `LOP_CG_POINTS` (all), `LOP_CG_TOL` (the bounds' gap over the lower one, 0.01) and
/// `LOP_CG_MOST` (steps a solve, 300).
#[test]
#[ignore = "a study: `just long-offset-posterior cg`, after `lowrank` (hours a unit)"]
fn cg() {
    let names = surveys();
    let clock = Instant::now();
    let dir = survey_dir("cg");
    let mut units: Vec<(f64, usize, String)> = Vec::new();
    for eta in cg_noise() {
        for k in cg_points() {
            units.push((eta, k, format!("cg-{}-{k}", percent(eta))));
        }
    }
    let made = |unit: &str| dir.join(format!("{unit}.json")).exists();
    units.retain(|(_, _, unit)| !made(unit));
    if units.is_empty() {
        println!("every unit is made");
        return;
    }
    let set = set_up(&names, clock);
    let n = set[0].prior.len();
    let lows: Vec<LowRank> = names
        .iter()
        .map(|name| read_low_rank(&survey_dir(name), n))
        .collect();
    println!(
        "read the approximations, {:.0} s",
        clock.elapsed().as_secs_f64()
    );
    let tolerance = env_or("LOP_CG_TOL", 0.01);
    let most = env_or("LOP_CG_MOST", 300);
    // After each unit the units are looked at again, so that one another process has given up
    // meanwhile is taken, and one this machine has begun goes first: it goes on rather than
    // starting again.
    let mut taken = 0;
    'scan: loop {
        let mut order: Vec<&(f64, usize, String)> =
            units.iter().filter(|(_, _, unit)| !made(unit)).collect();
        order.sort_by_key(|(_, _, unit)| !dir.join(format!("{unit}.state.json")).exists());
        for &(eta, k, ref unit) in order {
            if !gate() {
                println!("the gate is shut: stopping");
                break 'scan;
            }
            if !claim(&dir, unit) {
                continue;
            }
            let streams = streams(taken);
            taken += 1;
            let job = CgUnit {
                set: &set,
                lows: &lows,
                dir: &dir,
                unit,
                eta,
                point: k,
                tolerance,
                most,
                streams,
            };
            if !job.run() {
                println!("the gate is shut: stopping {unit} between steps");
                break 'scan;
            }
            continue 'scan;
        }
        break;
    }
}

/// A unit of `cg`.
struct CgUnit<'a> {
    set: &'a [Survey],
    lows: &'a [LowRank],
    dir: &'a Path,
    unit: &'a str,
    eta: f64,
    point: usize,
    tolerance: f64,
    most: usize,
    streams: usize,
}

impl CgUnit<'_> {
    /// Steps the unit's solves until each is done, and writes what they found: true, or false
    /// if the gate shut between steps.
    fn run(&self) -> bool {
        let clock = Instant::now();
        let (x, z) = POINTS[self.point];
        let sc: Vec<f64> = self
            .set
            .iter()
            .map(|s| {
                let noise = self.eta * s.rms;
                PRIOR_STD * PRIOR_STD * 2.0 * s.band * duration()
                    / (s.samples as f64 * noise * noise)
            })
            .collect();
        let mu: Vec<f64> = sc
            .iter()
            .zip(self.lows)
            .map(|(sc, low)| 1.0 - 2.0 * sc * low.shift)
            .collect();
        let deflations: Vec<Deflation> = self
            .lows
            .iter()
            .zip(&sc)
            .map(|(low, &sc)| Deflation::new(low, sc))
            .collect();
        // Lᵀe for each parameter at the point's node, survey by survey.
        let at: Vec<usize> = self.set.iter().map(|s| s.nearest(x, z)).collect();
        let owner: Vec<usize> = (0..self.set.len()).flat_map(|s| [s; 3]).collect();
        let b: Vec<Vec<f64>> = owner
            .iter()
            .enumerate()
            .map(|(j, &s)| {
                let nn = self.set[s].nodes.len();
                let mut e = vec![0.0; 3 * nn];
                e[(j % 3) * nn + at[s]] = 1.0;
                self.set[s].prior.transpose(&e)
            })
            .collect();
        let kept: Vec<usize> = self.lows.iter().map(|l| l.values.len()).collect();
        let fresh = || -> Vec<Solve> {
            b.iter()
                .zip(&owner)
                .map(|(b, &s)| Solve::new(b.clone(), &deflations[s], mu[s]))
                .collect()
        };
        let (mut solves, mut step, mut products, before) = match load_state(self.dir, self.unit, &b)
        {
            Some((solves, meta)) if meta["weights"] == json!(sc) && meta["kept"] == json!(kept) => {
                println!("{}: going on from step {}", self.unit, meta["step"]);
                (
                    solves,
                    meta["step"].as_u64().unwrap(),
                    meta["products"].as_u64().unwrap() as usize,
                    meta["seconds"].as_f64().unwrap(),
                )
            }
            _ => (fresh(), 0, 0, 0.0),
        };
        loop {
            let active: Vec<usize> = (0..solves.len())
                .filter(|&j| solves[j].done.is_none())
                .collect();
            if active.is_empty() {
                break;
            }
            if !gate() {
                return false;
            }
            let step_clock = Instant::now();
            let qs: Vec<Vec<f64>> = in_streams(self.streams, || {
                active
                    .par_iter()
                    .map(|&j| {
                        let s = owner[j];
                        let p = &solves[j].p;
                        let mut q = self.set[s].product(p);
                        q.iter_mut().zip(p).for_each(|(q, p)| *q = sc[s] * *q + p);
                        q
                    })
                    .collect()
            });
            for (&j, q) in active.iter().zip(&qs) {
                let s = owner[j];
                solves[j].step(q, &deflations[s], mu[s], self.tolerance, self.most);
            }
            step += 1;
            products += active.len();
            let gaps: Vec<String> = solves
                .iter()
                .map(|s| format!("{:.2e}", (s.upper - s.lower) / s.lower))
                .collect();
            println!(
                "{} step {step}: {} products, {:.0} s, gaps {}",
                self.unit,
                active.len(),
                step_clock.elapsed().as_secs_f64(),
                gaps.join(" ")
            );
            save_state(
                self.dir,
                self.unit,
                &solves,
                json!({
                    "unit": self.unit, "step": step, "products": products, "weights": sc,
                    "kept": kept, "seconds": before + clock.elapsed().as_secs_f64(),
                }),
            );
        }
        self.write(
            &solves,
            &owner,
            &deflations,
            &sc,
            &mu,
            &at,
            products,
            before + clock.elapsed().as_secs_f64(),
        );
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn write(
        &self,
        solves: &[Solve],
        owner: &[usize],
        deflations: &[Deflation],
        sc: &[f64],
        mu: &[f64],
        at: &[usize],
        products: usize,
        seconds: f64,
    ) {
        let mut surveys = serde_json::Map::new();
        for (s, survey) in self.set.iter().enumerate() {
            let mine: Vec<&Solve> = solves
                .iter()
                .zip(owner)
                .filter(|(_, o)| **o == s)
                .map(|(solve, _)| solve)
                .collect();
            let prior: Vec<f64> = mine.iter().map(|m| dot(&m.b, &m.b)).collect();
            let pb: Vec<Vec<f64>> = mine.iter().map(|m| deflations[s].apply(&m.b)).collect();
            let square = |f: &dyn Fn(usize, usize) -> f64| -> Vec<Vec<f64>> {
                (0..3).map(|a| (0..3).map(|c| f(a, c)).collect()).collect()
            };
            let nystrom = square(&|a, c| 0.5 * (dot(&mine[a].b, &pb[c]) + dot(&mine[c].b, &pb[a])));
            let estimate = square(&|a, c| {
                if a == c {
                    mine[a].quadratic()
                } else {
                    Solve::between(mine[a], mine[c])
                }
            });
            let coupling = |m: &[Vec<f64>]| square(&|a, c| m[a][c] / (m[a][a] * m[c][c]).sqrt());
            let ratio = |v: &dyn Fn(usize) -> f64| -> Vec<f64> {
                (0..3).map(|a| (v(a) / prior[a]).sqrt()).collect()
            };
            let lower: Vec<f64> = mine.iter().map(|m| m.lower).collect();
            let upper: Vec<f64> = mine.iter().map(|m| m.upper).collect();
            let error = square(&|a, c| {
                ((upper[a] - lower[a]) * (upper[c] - lower[c])).sqrt()
                    / (lower[a] * lower[c]).sqrt()
            });
            surveys.insert(
                survey.name.clone(),
                json!({
                    "at": survey.position(survey.nodes[at[s]]),
                    "weight": sc[s], "mu": mu[s], "kept": self.lows[s].values.len(),
                    "shift": self.lows[s].shift,
                    "prior": prior, "lower": lower, "upper": upper,
                    "estimate": estimate, "nystrom": nystrom,
                    "std": {
                        "lower": ratio(&|a| lower[a]), "upper": ratio(&|a| upper[a]),
                        "nystrom": ratio(&|a| nystrom[a][a]),
                    },
                    "coupling": { "cg": coupling(&estimate), "nystrom": coupling(&nystrom),
                        "error_bound": error },
                    "iterations": mine.iter().map(|m| m.iterations).collect::<Vec<_>>(),
                    "done": mine.iter().map(|m| m.done.clone()).collect::<Vec<_>>(),
                    "residual": mine.iter().map(|m| m.history.last().map_or(1.0, |h| h[3])).collect::<Vec<_>>(),
                    "history": mine.iter().map(|m| m.history.clone()).collect::<Vec<_>>(),
                }),
            );
        }
        let out = json!({
            "unit": self.unit, "noise": self.eta, "point": self.point, "at": POINTS[self.point],
            "tolerance": self.tolerance, "most": self.most, "products": products,
            "seconds": seconds, "device": device_name(), "streams": self.streams,
            "threads": rayon::current_num_threads(), "surveys": surveys,
        });
        let solutions = self.dir.join(format!("{}.x.bin", self.unit));
        write_vectors(
            &solutions,
            &solves.iter().map(|s| s.x.clone()).collect::<Vec<_>>(),
        );
        done(self.dir, self.unit, &solutions);
        let path = self.dir.join(format!("{}.json", self.unit));
        let part = path.with_extension("json.part");
        fs::write(&part, serde_json::to_string_pretty(&out).unwrap()).unwrap();
        fs::rename(&part, &path).unwrap();
        log(
            self.dir,
            json!({"unit": self.unit, "products": products, "seconds": seconds,
            "device": out["device"], "streams": self.streams}),
        );
        done(self.dir, self.unit, &path);
        // The state is spent.
        if let Ok(text) = fs::read_to_string(self.dir.join(format!("{}.state.json", self.unit))) {
            let meta: serde_json::Value = serde_json::from_str(&text).unwrap();
            let _ = fs::remove_file(self.dir.join(meta["file"].as_str().unwrap()));
            let _ = fs::remove_file(self.dir.join(format!("{}.state.json", self.unit)));
        }
    }
}

/// The conjugate gradients' bounds on a matrix whose inverse is known: Gauss's from below and
/// Gauss–Radau's from above at every step, the bilinear estimate within its bound, and a solve
/// saved and read back mid-way going on bit for bit.
#[test]
fn conjugate_gradients_bound_the_posterior_from_both_sides() {
    let n = 300;
    let mut normal = Normal(7);
    let mut q: Vec<Vec<f64>> = (0..n)
        .map(|_| (0..n).map(|_| normal.sample()).collect())
        .collect();
    orthonormalize(&[], &mut q);
    let values: Vec<f64> = (0..n).map(|i| 1e4 * ((i + 1) as f64).powf(-2.3)).collect();
    let product = |v: &[f64]| -> Vec<f64> {
        let mut out = vec![0.0; n];
        for (l, q) in values.iter().zip(&q) {
            axpy(l * dot(q, v), q, &mut out);
        }
        out
    };
    let mut omega: Vec<Vec<f64>> = (0..40)
        .map(|_| (0..n).map(|_| normal.sample()).collect())
        .collect();
    orthonormalize(&[], &mut omega);
    let y: Vec<Vec<f64>> = omega.iter().map(|w| product(w)).collect();
    let low = nystrom(&omega, &y);
    let sc = 3.0;
    let mu = 1.0 - 2.0 * sc * low.shift;
    let deflation = Deflation::new(&low, sc);
    let operator = |v: &[f64]| -> Vec<f64> {
        let mut out = product(v);
        out.iter_mut().zip(v).for_each(|(o, v)| *o = sc * *o + v);
        out
    };
    let exact = |a: &[f64], b: &[f64]| -> f64 {
        values
            .iter()
            .zip(&q)
            .map(|(l, q)| dot(q, a) * dot(q, b) / (1.0 + sc * l))
            .sum()
    };
    let b: Vec<Vec<f64>> = (0..3)
        .map(|_| (0..n).map(|_| normal.sample()).collect())
        .collect();
    let mut solves: Vec<Solve> = b
        .iter()
        .map(|b| Solve::new(b.clone(), &deflation, mu))
        .collect();
    for s in &solves {
        let truth = exact(&s.b, &s.b);
        assert!(s.upper >= truth, "{} < {truth} at the start", s.upper);
    }
    let mut steps = 0;
    while solves.iter().any(|s| s.done.is_none()) {
        for s in solves.iter_mut().filter(|s| s.done.is_none()) {
            let q = operator(&s.p);
            s.step(&q, &deflation, mu, 1e-9, 200);
            let truth = exact(&s.b, &s.b);
            let slack = 1e-10 * truth;
            assert!(s.lower <= truth + slack, "lower {} > {truth}", s.lower);
            assert!(s.upper >= truth - slack, "upper {} < {truth}", s.upper);
            assert!((s.quadratic() - s.lower).abs() <= 1e-8 * truth);
        }
        steps += 1;
        for i in 0..3 {
            for j in 0..i {
                let (a, c) = (&solves[i], &solves[j]);
                let truth = exact(&a.b, &c.b);
                let bound = ((a.upper - a.lower) * (c.upper - c.lower)).sqrt();
                let error = (Solve::between(a, c) - truth).abs();
                assert!(
                    error <= bound + 1e-9 * truth.abs().max(1.0),
                    "{error} > {bound}"
                );
            }
        }
    }
    for s in &solves {
        assert_eq!(s.done.as_deref(), Some("bounds"));
        let truth = exact(&s.b, &s.b);
        assert!((s.lower - truth).abs() <= 1e-8 * truth);
    }
    println!("{steps} steps, {} kept", low.values.len());

    // Saved after three steps and read back, a solve goes on to the same bits.
    let dir = std::env::temp_dir().join(format!("lop-cg-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mut first: Vec<Solve> = b
        .iter()
        .map(|b| Solve::new(b.clone(), &deflation, mu))
        .collect();
    let mut second = first.clone();
    for _ in 0..3 {
        for s in &mut first {
            let q = operator(&s.p);
            s.step(&q, &deflation, mu, 1e-9, 200);
        }
    }
    save_state(&dir, "u", &first, json!({"step": 3}));
    let (mut read, meta) = load_state(&dir, "u", &b).unwrap();
    assert_eq!(meta["step"], 3);
    for _ in 0..6 {
        for s in read.iter_mut().chain(&mut first) {
            let q = operator(&s.p);
            s.step(&q, &deflation, mu, 1e-9, 200);
        }
    }
    for _ in 0..9 {
        for s in &mut second {
            let q = operator(&s.p);
            s.step(&q, &deflation, mu, 1e-9, 200);
        }
    }
    for ((r, f), s) in read.iter().zip(&first).zip(&second) {
        assert_eq!(r.x, f.x);
        assert_eq!(r.x, s.x);
        assert_eq!(r.lower.to_bits(), s.lower.to_bits());
        assert_eq!(r.upper.to_bits(), s.upper.to_bits());
        assert_eq!(r.history.len(), 9);
    }
    // A second save replaces the first's vectors.
    save_state(&dir, "u", &read, json!({"step": 9}));
    assert!(!dir.join("u.state-3.bin").exists());
    assert!(dir.join("u.state-9.bin").exists());
    fs::remove_dir_all(&dir).unwrap();
}
