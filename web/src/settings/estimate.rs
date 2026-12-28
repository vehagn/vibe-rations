//! How long a run takes on a machine ([`estimate_time`]) and what it writes ([`written`]),
//! by the way it runs ([`Mode`]).

use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use vibe_rations::memory::{Preview, counted};
use vibe_rations::speed::{GPU_GRADIENT_RUNS, GRADIENT_RUNS, INSIDE_A_SURFACE, REBUILT};

use super::profiles::Profile;

/// How a gradient run gets the forward wavefield back (`gradient`'s flags).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rebuild {
    /// Replayed from checkpoints, the default.
    #[default]
    Checkpoints,
    /// `--reconstruct`.
    Reconstruct,
    /// `--surface`.
    Surface,
}

/// What a plan is for: a way of running the configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// `run`: one forward run, every source at once.
    Run,
    /// `run --shots`: a forward run per source.
    Shots,
    /// `gradient`.
    Gradient(Rebuild),
    /// `invert`; `reconstruct` as `[inversion] reconstruct` says when none; `cpu` for the
    /// CPU taking shots too beside the GPU (`--cpu`, with `--gpu` only).
    Invert {
        reconstruct: Option<bool>,
        cpu: bool,
    },
}

impl Mode {
    /// Reads `"run"`, or `{kind: "run" | "shots" | "gradient" | "invert", strategy:
    /// "checkpoints" | "reconstruct" | "surface", reconstruct: bool, cpu: bool}`; none is a
    /// run.
    pub fn from_json(v: &Json) -> Result<Self> {
        let kind = match v {
            Json::Null => "run",
            Json::String(k) => k.as_str(),
            Json::Object(o) => o.get("kind").and_then(Json::as_str).unwrap_or("run"),
            _ => bail!("a mode is a name or {{kind, …}}, not {v}"),
        };
        Ok(match kind {
            "run" => Mode::Run,
            "shots" => Mode::Shots,
            "gradient" => Mode::Gradient(match v["strategy"].as_str() {
                None | Some("checkpoints") => Rebuild::Checkpoints,
                Some("reconstruct") => Rebuild::Reconstruct,
                Some("surface") => Rebuild::Surface,
                Some(other) => bail!(
                    "a gradient's strategy is checkpoints, reconstruct or surface, not {other:?}"
                ),
            }),
            "invert" => Mode::Invert {
                reconstruct: v["reconstruct"].as_bool(),
                cpu: v["cpu"].as_bool().unwrap_or(false),
            },
            other => bail!("a mode is run, shots, gradient or invert, not {other:?}"),
        })
    }

    /// The memory it needs at most, from the plan; none for an inversion without
    /// `[inversion]`, or a gradient inside a surface that doesn't fit.
    pub fn peak(self, p: &Preview) -> Option<u64> {
        let m = &p.memory;
        Some(match self {
            Mode::Run => m.run.peak,
            Mode::Shots => m.shot.peak,
            Mode::Gradient(Rebuild::Checkpoints) => m.gradient.checkpoints.peak,
            Mode::Gradient(Rebuild::Reconstruct) => m.gradient.reconstruct.as_ref()?.peak,
            Mode::Gradient(Rebuild::Surface) => m.gradient.surface.as_ref()?.peak,
            Mode::Invert { reconstruct, .. } => {
                let i = m.invert.as_ref()?;
                if reconstruct.unwrap_or(i.reconstructs) {
                    i.reconstruct.as_ref()?.peak
                } else {
                    i.checkpoints.peak
                }
            }
        })
    }

    /// Whether a GPU takes it (`--gpu`): forward runs, gradients that replay checkpoints and
    /// inversions, whose gradients replay them whatever `reconstruct` says; not a gradient that
    /// rebuilds the forward wavefield (`--reconstruct`, `--surface`), which `gradient --gpu`
    /// refuses.
    pub fn on_gpu(self) -> bool {
        !matches!(
            self,
            Mode::Gradient(Rebuild::Reconstruct | Rebuild::Surface)
        )
    }
}

/// Trials of the line search per iteration: L-BFGS took the full step at the first try every
/// time on Marmousi2's central part (the research log's Marmousi2 entry, "Inversion"). A
/// search makes its first trial as its gradient run wherever L-BFGS scales the step by its
/// pairs (`Inversion::iterate`), so only each stage's first iteration has a trial's forward
/// runs besides its gradient's.
const TRIALS: f64 = 1.0;
/// A GPU run's start: the context 0.13 s, NVRTC 0.13 s and loading the compiled kernels 0.07
/// s (the research log's "The time step on a GPU").
const GPU_START: f64 = 0.33;
/// Outside the stepping a GPU run spends about 1 s on small grids and 4.5 s on the whole
/// Marmousi2 section's 19.3 M nodes, setting the model up and writing outputs (the research
/// log's "The time step on a GPU", the host's share): 1 s and 0.18 µs a node, with
/// [`GPU_START`].
const GPU_SET_UP: (f64, f64) = (1.0, 0.18e-6);
/// Outside the stepping a run on a CPU spends less, with nothing to copy to a card: 0.07–0.18 s
/// on 2D grids of 7–34 k nodes, 0.12–0.22 s on explosion.toml's 0.68 M, 0.25–0.47 s on
/// layered.toml's and Marmousi2's central part's 1.35–1.39 M and 2.7 s on the whole section's
/// 19.3 M, on a cloud container's 4 cores (the research log, "A run's set-up on a CPU"); 0.3–0.4
/// s on the central part's on the dev container (the research log's Marmousi2 entry, 15.1–15.5
/// s against 14.7–15.2 s of stepping): 0.2 s and the GPU's 0.18 µs a node. An inversion's runs
/// inside it, which read and write no files, are counted at this too: on a grid as small as
/// the sphere's, it stands for their stepping slower than larger grids do.
const SET_UP: (f64, f64) = (0.2, 0.18e-6);
/// 2D grids are small, and their rows too short to keep threads busy: 30–36 Mcell/s on 101 ×
/// 101 nodes (one thread and four) and 44–70 on 201 × 201 on a cloud container's 4 cores (the
/// research log, "Speed, and many products at once"; Marmousi2's 2D part ran at 40 there).
const SPEED_2D: [f64; 2] = [30.0, 70.0];
/// A run the page watches on the run server takes about 12% longer than one left headless
/// (`docs/notes/server.md`, "Remote runs": 18.7–19.6 s against 21.3–22.1 s watched).
const WATCHED: f64 = 1.0 / 0.88;

/// The speed at stencil order `order` relative to order 8's, from the README's "Speeds on 4
/// cores: order 4 about 220 Mcell/s, 8 about 160, 12 about 130, 16 about 105" (Accuracy):
/// the time per update is interpolated linearly between those orders, and extrapolated to
/// order 2 as from 4 to 8.
pub fn order_speed(order: usize) -> f64 {
    const MEASURED: [(f64, f64); 4] = [(4.0, 220.0), (8.0, 160.0), (12.0, 130.0), (16.0, 105.0)];
    let o = order as f64;
    let cost = |i: usize| 160.0 / MEASURED[i].1;
    let i = MEASURED[..3]
        .iter()
        .rposition(|&(at, _)| at <= o)
        .unwrap_or(0);
    let (a, b) = (MEASURED[i].0, MEASURED[i + 1].0);
    let c = cost(i) + (cost(i + 1) - cost(i)) * (o - a) / (b - a);
    1.0 / c
}

/// How long a run takes on a machine: a range, in seconds, and what it rests on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimeEstimate {
    /// At the profile's fastest speed, and at its slowest.
    pub low: f64,
    pub high: f64,
    /// For people: "20–25 min", "about 3 s", "50 min – 1 h 10 min" ([`format_range`]).
    pub text: String,
    /// The work, least and most: a forward run's cell updates times `equivalents`.
    pub cell_updates: [f64; 2],
    /// The work in forward runs, least and most: 1 for `run`, the shots for `run --shots`,
    /// 4.5–5 for a gradient, and for an inversion its gradients and line-search trials.
    pub equivalents: [f64; 2],
    /// The speeds used, in Mcell/s: the profile's at this order, on this grid.
    pub speed: [f64; 2],
    /// The machine it is for.
    pub profile: String,
    /// What else it assumes, for people.
    pub notes: Vec<String>,
}

/// What a way of running a planned run writes ([`written`]), in bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Written {
    /// All of it: what comes back from another machine.
    pub total: u64,
    /// The forward runs whose files it writes (the plan's `disk.total` each: traces, gathers,
    /// snapshots, run.json): one, one per source with `--shots`, none for `invert`.
    pub runs: usize,
    /// Whether it writes the model's three arrays besides (the plan's `disk.model`): a
    /// gradient's grad_vp, grad_vs and grad_rho, an inversion's vp, vs and rho (with
    /// inversion.json, its history: a few kB).
    pub model: bool,
}

/// What `mode` writes for the run `plan` describes: `run` the run's files, `run --shots`
/// those of a run per source, `gradient` the run's and the gradient's three arrays, and
/// `invert` the model it ends with (memory::Disk).
pub fn written(plan: &Preview, mode: Mode) -> Written {
    let (runs, model) = match mode {
        Mode::Run => (1, false),
        Mode::Shots => (plan.sources.max(1), false),
        Mode::Gradient(_) => (1, true),
        Mode::Invert { .. } => (0, true),
    };
    let d = &plan.disk;
    Written {
        total: d
            .total
            .saturating_mul(runs as u64)
            .saturating_add(if model { d.model } else { 0 }),
        runs,
        model,
    }
}

/// How long `mode` takes for the run `plan` describes on the machine `profile`: its work in
/// forward runs, at the profile's speeds measured at its order scaled to this run's order
/// ([`order_speed`]), capped at what 2D grids reach, plus setting each run up, and a GPU's
/// start; an inversion on a profile whose speed inversions were measured at is set up in
/// that speed ([`Profile::set_up_in_speed`]). `watched` for a run the page draws as it steps on the run server.
///
/// On a GPU profile a gradient takes [`GPU_GRADIENT_RUNS`] of the card's forward runs, and an
/// inversion's runs are set up as a CPU's are (they read and write no files; the card is
/// opened afresh for each, 0.2 s); the receivers' runs of its preconditioner step on the CPU
/// beside the card, at `host_speed`. A gradient rebuilding the forward wavefield, or any
/// gradient on a GPU without double precision (Apple's), steps on that CPU instead. With
/// `cpu` the CPU takes shots too ([`spread`]).
pub fn estimate_time(
    plan: &Preview,
    mode: Mode,
    profile: &Profile,
    watched: bool,
) -> Result<TimeEstimate> {
    estimate(plan, mode, profile, watched, true)
}

/// [`estimate_time`], with an inversion's searches as they run (`eager`: the first trial of
/// every iteration but a stage's first is its gradient run), or as they ran until 2026-12-22,
/// a forward run per shot for every iteration's trial: what the times measured before then
/// are of.
fn estimate(
    plan: &Preview,
    mode: Mode,
    profile: &Profile,
    watched: bool,
    eager: bool,
) -> Result<TimeEstimate> {
    ensure!(
        profile.speed[0] > 0.0 && profile.speed[1] >= profile.speed[0],
        "a profile's speeds are [slowest, fastest], above 0, not {:?}",
        profile.speed
    );
    if let (Mode::Gradient(Rebuild::Surface), Some(why)) =
        (mode, &plan.memory.gradient.surface_refused)
    {
        bail!("gradient --surface is refused here: {why}");
    }
    let mut notes = Vec::new();
    let gpu = profile.kind == "gpu";
    let gradients = matches!(mode, Mode::Gradient(_) | Mode::Invert { .. });
    // Whether the card steps it, and else, on a GPU profile, why the CPU beside it does.
    let on_card = gpu && mode.on_gpu() && (profile.doubles || !gradients);
    let host = profile.host_speed.unwrap_or(profile.speed);
    if gpu && !mode.on_gpu() {
        notes.push(
            "on the CPU beside the GPU: a GPU's gradient replays checkpoints, and this one \
             rebuilds the forward wavefield"
                .into(),
        );
    } else if gpu && !on_card {
        notes.push(
            "on the CPU beside the GPU: the GPU has no double precision, in which a gradient's \
             correlations are summed"
                .into(),
        );
    }
    let order = order_speed(plan.order) / order_speed(profile.order);
    let at = |s: [f64; 2]| -> [f64; 2] {
        let s = s.map(|s| s * order);
        if plan.is_2d {
            [s[0].min(SPEED_2D[0]), s[1].min(SPEED_2D[1])]
        } else {
            s
        }
    };
    let speed = at(if gpu && !on_card { host } else { profile.speed });
    let host = at(host);
    if plan.is_2d {
        notes.push(format!(
            "a 2D grid: rows too short to keep threads busy ({}–{} Mcell/s measured)",
            SPEED_2D[0], SPEED_2D[1]
        ));
    }

    let rebuilt = |r: Rebuild| match r {
        Rebuild::Checkpoints => 1.0,
        Rebuild::Reconstruct => REBUILT,
        Rebuild::Surface => INSIDE_A_SURFACE,
    };
    let invert = match (mode, &plan.memory.invert, &plan.memory.invert_refused) {
        (Mode::Invert { .. }, None, Some(why)) => bail!("invert refuses its [inversion]: {why}"),
        (Mode::Invert { .. }, None, None) => bail!("an inversion needs an [inversion] section"),
        (Mode::Invert { reconstruct, cpu }, Some(i), _) => Some((i, reconstruct, cpu)),
        _ => None,
    };
    // An inversion's shots take a round of `shots` shots' time, or less with the CPU beside
    // the card.
    let shots = invert.map_or(0, |(i, ..)| i.shots);
    let round = match invert {
        Some((_, _, true)) if on_card => {
            let (round, taken) = spread(shots);
            let slower = vibe_rations::shots::CPU_SLOWER;
            notes.push(if taken > 0 {
                format!(
                    "--cpu: the CPU takes {taken} of every {}, {slower} times slower than the \
                     GPU as measured, so a round of them takes {} on the GPU",
                    counted(shots, "shot", "shots"),
                    counted(round, "shot's time", "shots' time")
                )
            } else {
                format!(
                    "--cpu: the GPU takes all {}, since the CPU, {slower} times slower as \
                     measured, would end a round later",
                    counted(shots, "shot", "shots")
                )
            });
            round
        }
        _ => shots,
    };
    // The work in forward runs, with a gradient's fewest and most and an inversion's shots
    // `per_round` at a time: on the profile's machine, and on the CPU beside a GPU; and how
    // many runs are set up, one after another.
    let work = |g: f64, per_round: usize| -> (f64, f64, f64) {
        let Some((i, reconstruct, _)) = invert else {
            return match mode {
                Mode::Shots => (plan.sources as f64, 0.0, plan.sources as f64),
                Mode::Gradient(r) => (g * rebuilt(r), 0.0, 1.0),
                _ => (1.0, 0.0, 1.0),
            };
        };
        // A GPU's gradients replay checkpoints whatever `reconstruct` says.
        let g = g * if !on_card && reconstruct.unwrap_or(i.reconstructs) {
            REBUILT
        } else {
            1.0
        };
        let (shots, per_round) = (i.shots as f64, per_round as f64);
        let (probes, receivers) = (i.hessian_probes as f64, i.receiver_runs as f64);
        // Each stage starts with a gradient per shot, after its preconditioner's runs (the
        // probes' on the inversion's own worker); each iteration takes a gradient per shot,
        // and a trial's forward run per shot where the trial isn't that gradient run.
        let searched = if eager { i.guessed_steps } else { i.iterations };
        let (iterations, trials) = (i.iterations as f64, TRIALS * searched as f64);
        let stage = per_round * g + probes * shots * g;
        let set_ups = i.stages as f64 * (per_round + probes * shots + receivers)
            + (iterations + trials) * per_round;
        let all = i.stages as f64 * stage + (iterations * g + trials) * per_round;
        let receivers = i.stages as f64 * receivers;
        // On a card the receivers' runs stay on the CPU.
        if on_card {
            (all, receivers, set_ups)
        } else {
            (all + receivers, 0.0, set_ups)
        }
    };
    let runs = if on_card {
        GPU_GRADIENT_RUNS
    } else {
        GRADIENT_RUNS
    };
    let (fewest, fewest_beside, _) = work(runs[0], shots);
    let (most, most_beside, _) = work(runs[1], shots);
    let (quickest, quickest_beside, set_ups) = work(runs[0], round);
    let (slowest, slowest_beside, _) = work(runs[1], round);
    if on_card && gradients {
        notes.push(format!(
            "a gradient on the GPU takes {:.1}–{:.1} of its forward runs' time (a CPU's \
             {:.1}–{:.1})",
            runs[0], runs[1], GRADIENT_RUNS[0], GRADIENT_RUNS[1]
        ));
    }
    if let Some((i, reconstruct, _)) = invert {
        notes.push(format!(
            "{} starting with a gradient per shot, then {} of {}{}",
            counted(i.stages, "stage", "stages"),
            counted(i.iterations, "iteration", "iterations"),
            if eager {
                "a gradient per shot".to_string()
            } else {
                format!("{TRIALS} line-search trial and a gradient per shot")
            },
            match (reconstruct.unwrap_or(i.reconstructs), on_card) {
                (true, false) => ", the forward wavefield rebuilt",
                (true, true) => ", replaying checkpoints on the GPU whatever reconstruct says",
                _ => "",
            }
        ));
        if eager && i.iterations > 0 {
            notes.push(format!(
                "each line search taken to end at its first trial, which is the iteration's \
                 gradient run except where the step is a guess, tried with a forward run per \
                 shot before it: {} (a stage's first, and every one where no steps are \
                 remembered)",
                counted(i.guessed_steps, "iteration", "iterations")
            ));
        }
        if on_card && i.receiver_runs > 0 {
            notes.push(format!(
                "the receivers' {} a stage on the CPU beside the GPU",
                counted(i.receiver_runs, "run", "runs")
            ));
        }
    }
    let forward = plan.cell_updates as f64;
    // A run on its own reads and writes files, and on a GPU starts the card; an inversion's
    // runs inside it do neither.
    let (fixed, per_node) = if on_card && invert.is_none() {
        (GPU_SET_UP.0 + GPU_START, GPU_SET_UP.1)
    } else {
        SET_UP
    };
    // An inversion's speed measured has its runs' set-up in it: adding it again timed the
    // sphere inversion, which took 15.1 s, at 18.9–20.3 s.
    let extra = if invert.is_some() && profile.set_up_in_speed {
        notes.push("each run's set-up inside the speed, as in the inversions measured".into());
        0.0
    } else {
        set_ups * (fixed + per_node * plan.nodes.interior as f64)
    };
    let watched = if watched {
        notes.push("drawn as it steps: about 12% slower than headless".into());
        WATCHED
    } else {
        1.0
    };
    let time = |runs: f64, mcells: f64, beside: f64, host: f64| {
        (runs * forward / (mcells * 1e6) + beside * forward / (host * 1e6) + extra) * watched
    };
    let low = time(quickest, speed[1], quickest_beside, host[1]);
    let high = time(slowest, speed[0], slowest_beside, host[0]);
    let (fewest, most) = (fewest + fewest_beside, most + most_beside);
    Ok(TimeEstimate {
        low,
        high,
        text: format_range(low, high),
        cell_updates: [fewest * forward, most * forward],
        equivalents: [fewest, most],
        speed,
        profile: profile.id.clone(),
        notes,
    })
}

/// The time an inversion's `shots` take, in shots' time on the GPU, with the CPU beside it
/// taking shots too (`invert --gpu --cpu`), and how many the CPU takes: each shot goes to the
/// worker that would finish it first, as the shots are handed out (`shots.rs`), with the CPU
/// [`vibe_rations::shots::CPU_SLOWER`] times slower, as measured; a tie goes to the GPU.
fn spread(shots: usize) -> (usize, usize) {
    let slower = vibe_rations::shots::CPU_SLOWER;
    let (mut gpu, mut cpu, mut taken) = (0.0, 0.0, 0);
    for _ in 0..shots {
        if cpu + slower < gpu + 1.0 {
            cpu += slower;
            taken += 1;
        } else {
            gpu += 1.0;
        }
    }
    (f64::max(gpu, cpu).ceil() as usize, taken)
}

/// A duration for people, in s, min or h, never more than 59 of a unit before the next: "45
/// s", "12 min", "1 h 5 min", "14 h".
pub fn format_duration(seconds: f64) -> String {
    let s = seconds.max(0.0);
    if s < 0.5 {
        return "under 1 s".into();
    }
    if s < 89.5 {
        return format!("{} s", s.round());
    }
    let minutes = (s / 60.0).round() as u64;
    if minutes < 60 {
        return format!("{minutes} min");
    }
    let (h, m) = (minutes / 60, minutes % 60);
    if h >= 10 {
        return format!("{} h", (s / 3600.0).round());
    }
    if m == 0 {
        format!("{h} h")
    } else {
        format!("{h} h {m} min")
    }
}

/// A range of durations for people: "about 3 s", "20–25 min", "50 min – 1 h 10 min", "under
/// 1 s", "up to 2 s".
pub fn format_range(low: f64, high: f64) -> String {
    let (a, b) = (format_duration(low), format_duration(high));
    if a.starts_with("under ") {
        return if a == b { a } else { format!("up to {b}") };
    }
    if a == b {
        return format!("about {a}");
    }
    let unit = |t: &str| {
        let mut words = t.split(' ');
        match (words.next(), words.next(), words.next()) {
            (Some(n), Some(u), None) if n.parse::<u64>().is_ok() => Some(u.to_string()),
            _ => None,
        }
    };
    match (unit(&a), unit(&b)) {
        (Some(u), Some(v)) if u == v => format!("{}–{b}", a.trim_end_matches(&format!(" {u}"))),
        _ => format!("{a} – {b}"),
    }
}

// A bundle to take a run away: the configuration, its model files and how to run it.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::GIB;
    use crate::settings::testing::*;
    use crate::settings::{default_truth, profile, synthetic, to_2d};
    use serde_json::json;
    use std::path::Path;
    use toml_edit::DocumentMut;
    use vibe_rations::config::Config;

    /// An example from examples/, with its model files' place taken by `layers` (TOML).
    fn with_layers(example: &str, layers: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../examples")
            .join(example);
        let mut doc: DocumentMut = std::fs::read_to_string(path).unwrap().parse().unwrap();
        doc.remove("model");
        format!("{doc}\n{layers}")
    }

    /// The same example's plan from its own model files, where `just marmousi2` has made them.
    fn planned_from_its_files(example: &str) -> Option<Preview> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../examples")
            .join(example);
        let cfg = Config::load(&path).unwrap();
        let dir = path.parent().unwrap();
        if cfg.model.file_paths().any(|f| !dir.join(f).exists()) {
            eprintln!("{example}: no model files; `just marmousi2` makes them");
            return None;
        }
        Some(vibe_rations::memory::preview(&cfg, vibe_rations::model::Files::Dir(dir)).unwrap())
    }

    /// The five iterations of Marmousi2's central part took 40 minutes on the dev container,
    /// replaying checkpoints (the research log's Marmousi2 entry; README, "Marmousi2"), each
    /// with a forward run per shot for its search's trial, as inversions ran then: the
    /// estimate for that machine and way, counted so, contains it. As they run now, four of
    /// the five searches' trials are their gradient runs. The workstation CPU's estimate,
    /// rebuilding as the configuration now does, is within a factor of 2 of the 40 minutes.
    #[test]
    fn times_the_central_marmousi2_inversion_as_it_took() {
        // Its time step is pinned, so a stand-in model gives the same steps.
        let text = with_layers(
            "marmousi2/central.toml",
            "[[model.layer]]\ntop = 0.0\nvp = 1500.0\nvs = 0.0\nrho = 1000.0\n\
             [[model.layer]]\ntop = 450.0\nvp = 3000.0\nvs = 1500.0\nrho = 2200.0\n",
        );
        let p = planned(&text);
        assert_eq!((p.points, p.steps, p.sources), ([241, 41, 141], 1750, 5));
        if let Some(real) = planned_from_its_files("marmousi2/central.toml") {
            assert_eq!(real.cell_updates, p.cell_updates);
        }
        let minutes = 40.0 * 60.0;
        let checkpoints = Mode::Invert {
            reconstruct: Some(false),
            cpu: false,
        };
        let devcontainer = profile("devcontainer").unwrap();
        let t = estimate(&p, checkpoints, &devcontainer, false, false).unwrap();
        assert!(t.low <= minutes && minutes <= t.high, "{t:?}");
        // 5 gradients, then 5 iterations of a trial and 5 gradients.
        assert_eq!(
            t.equivalents,
            [5.0 * 4.5 + 5.0 * 5.0 * 5.5, 5.0 * 5.0 + 5.0 * 5.0 * 6.0]
        );
        // Now: 5 gradients, a trial of 5 forward runs, and 5 iterations of 5 gradients.
        let now = estimate_time(&p, checkpoints, &devcontainer, false).unwrap();
        assert_eq!(
            now.equivalents,
            [6.0 * 5.0 * 4.5 + 5.0, 6.0 * 5.0 * 5.0 + 5.0]
        );
        assert!(now.high < t.high && now.low > 0.8 * t.low, "{now:?} {t:?}");
        let rebuilt = Mode::Invert {
            reconstruct: None,
            cpu: false,
        };
        let t = estimate_time(&p, rebuilt, &profile("workstation").unwrap(), false).unwrap();
        assert!(t.low / 2.0 <= minutes && minutes <= 2.0 * t.high, "{t:?}");
        assert!(
            t.text.contains(" h") || t.text.contains("min"),
            "{}",
            t.text
        );
        assert!(
            t.notes.iter().any(|n| n.contains("rebuilt")),
            "{:?}",
            t.notes
        );
    }

    /// On a GTX 1080 Marmousi2's central part, 5 shots, took 1 h 33 min 51 s to invert over 30
    /// iterations (the research log's "Inversions on a GPU") and 10 min 22.8 s over 3, or 8 min
    /// 11.4 s with the CPU beside the card (`--cpu`; "Shots spread over workers and
    /// machines"); a gradient alone took 30.3–31.5 s there, and 103.5 s on the workstation CPU
    /// ("The GPU's kernels through OpenCL"). The GPU's estimates contain each, `--cpu` the
    /// quicker by the round it saves; the reconstruct the configuration asks for doesn't
    /// change them, since a card replays checkpoints. The inversions' times are of a forward
    /// run per shot for every iteration's trial, as inversions ran then, and are held against
    /// estimates counted so; as they run now, every iteration after the first has those
    /// forward runs less.
    #[test]
    fn times_the_central_marmousi2_inversion_on_a_gpu_as_it_took() {
        let central = |iterations: usize| {
            planned(
                &with_layers(
                    "marmousi2/central.toml",
                    "[[model.layer]]\ntop = 0.0\nvp = 1500.0\nvs = 0.0\nrho = 1000.0\n\
                     [[model.layer]]\ntop = 450.0\nvp = 3000.0\nvs = 1500.0\nrho = 2200.0\n",
                )
                .replace("iterations = 5", &format!("iterations = {iterations}")),
            )
        };
        let gpu = profile("gpu").unwrap();
        let contains = |t: &TimeEstimate, took: f64| {
            assert!(t.low <= took && took <= t.high, "{took} s: {t:?}");
        };
        let invert = |reconstruct, cpu| Mode::Invert { reconstruct, cpu };
        let thirty = central(30);
        assert_eq!(thirty.memory.invert.as_ref().unwrap().iterations, 30);
        // As they ran when timed, and as they run now.
        let then = |p: &Preview, mode| estimate(p, mode, &gpu, false, false).unwrap();
        let now = |p: &Preview, mode| estimate_time(p, mode, &gpu, false).unwrap();
        let t = then(&thirty, invert(Some(false), false));
        contains(&t, 5631.0);
        assert_eq!(t.speed, gpu.speed);
        let rebuilt = then(&thirty, invert(Some(true), false));
        assert_eq!((rebuilt.low, rebuilt.high), (t.low, t.high));
        assert!(
            rebuilt
                .notes
                .iter()
                .any(|n| n.contains("whatever reconstruct says"))
        );
        // 29 of the 30 searches' trials are their gradient runs now: 5 forward runs less each.
        let eager = now(&thirty, invert(Some(false), false));
        for (new, old) in eager.equivalents.iter().zip(t.equivalents) {
            assert!((old - new - 29.0 * 5.0).abs() < 1e-9, "{eager:?} {t:?}");
        }
        assert!(eager.high < t.high && eager.low > 0.8 * t.low, "{eager:?}");
        let three = central(3);
        let alone = then(&three, invert(None, false));
        contains(&alone, 622.8);
        let beside = then(&three, invert(None, true));
        contains(&beside, 491.4);
        // The CPU takes one shot in five, so a round takes four shots' time on the card: the
        // stepping 4/5 of the card's alone; the work the same.
        assert_eq!(beside.equivalents, alone.equivalents);
        assert!(beside.high < 0.81 * alone.high && beside.high > 0.79 * alone.high);
        let note = beside.notes.join("; ");
        assert!(note.contains("the CPU takes 1 of every 5 shots"), "{note}");
        assert!(note.contains("4 shots' time on the GPU"), "{note}");
        // Without a GPU, --cpu is nothing.
        let cpu = profile("workstation").unwrap();
        let on_cpu = |c| estimate_time(&three, invert(None, c), &cpu, false).unwrap();
        assert_eq!(on_cpu(true), on_cpu(false));
        // A gradient alone.
        let gradient = Mode::Gradient(Rebuild::Checkpoints);
        let t = estimate_time(&three, gradient, &gpu, false).unwrap();
        assert_eq!(t.equivalents, GPU_GRADIENT_RUNS);
        contains(&t, 30.3);
        contains(&t, 31.5);
        contains(
            &estimate_time(&three, gradient, &cpu, false).unwrap(),
            103.5,
        );
    }

    /// The whole Marmousi2 section's forward run took 68–69 s on the dev container (README,
    /// "Marmousi2"): its estimate there contains that.
    #[test]
    fn times_the_whole_marmousi2_section_as_it_ran() {
        // A stand-in with the model's fastest P and slowest S waves has its time step.
        let text = with_layers(
            "marmousi2/marmousi2.toml",
            "[[model.layer]]\ntop = 0.0\nvp = 4700.0\nvs = 303.15423583984375\nrho = 2000.0\n",
        );
        let p = planned(&text);
        assert_eq!((p.points, p.steps), ([681, 41, 141], 3034));
        if let Some(real) = planned_from_its_files("marmousi2/marmousi2.toml") {
            assert_eq!((real.cell_updates, real.dt), (p.cell_updates, p.dt));
        }
        let t = estimate_time(&p, Mode::Run, &profile("devcontainer").unwrap(), false).unwrap();
        for measured in [68.0, 69.0] {
            assert!(t.low <= measured && measured <= t.high, "{t:?}");
        }
        assert_eq!(t.equivalents, [1.0, 1.0]);
        assert_eq!(t.cell_updates, [p.cell_updates as f64; 2]);
        // Its gradient fits the dev container as it is now (24 GiB; 8 until 2026-11-23).
        let dev = profile("devcontainer").unwrap();
        let need = Mode::Gradient(Rebuild::Checkpoints).peak(&p).unwrap();
        assert!(need > 8 * GIB && need < dev.ram.unwrap(), "{need}");
        let run = steps(
            json!({ "target": { "kind": "devcontainer", "ram": dev.ram },
            "mode": { "kind": "gradient", "observed": "obs" }, "plan": p }),
        )
        .into_iter()
        .find(|s| s.group == "run")
        .unwrap();
        // Only that it reads observed traces these steps don't make.
        assert!(
            run.warning
                .as_ref()
                .is_some_and(|w| w.starts_with("It reads the observed traces in obs")
                    && !w.contains("memory")),
            "{:?}",
            run.warning
        );
    }

    /// The sphere inversion's synthetic pair, as the FWI tab makes it, took 0.39–0.46 s for the
    /// truth's two shots and 10.96–11.01 s to invert on a cloud container's 4 cores, whose 3D
    /// runs there reached 71–113 Mcell/s at order 8 (the research log, "A run's set-up on a
    /// CPU"). Timed on that machine, the estimates hold them: not a GPU host's second a run.
    #[test]
    fn times_the_sphere_inversion_as_it_took() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/sphere-inversion.toml");
        let text = std::fs::read_to_string(path).unwrap();
        let (start, truth) = synthetic(&text, &default_truth(&text).unwrap(), "observed").unwrap();
        let (p, t) = (planned(&start), planned(&truth));
        assert_eq!((p.nodes.interior, p.steps, p.sources), (29_952, 213, 2));
        let i = p.memory.invert.as_ref().unwrap();
        assert_eq!((i.shots, i.iterations, i.stages), (2, 5, 1));
        let cloud = Profile {
            id: "cloud".into(),
            name: "A cloud container's 4 cores".into(),
            kind: "cpu".into(),
            speed: [71.0, 113.0],
            order: 8,
            cores: Some(4),
            ram: None,
            gpu_memory: None,
            host_speed: None,
            doubles: true,
            source: String::new(),
            set_up_in_speed: false,
        };
        let invert = Mode::Invert {
            reconstruct: None,
            cpu: false,
        };
        // Timed with a forward run per shot for every iteration's trial, as inversions ran
        // then.
        let inverted = estimate(&p, invert, &cloud, false, false).unwrap();
        for took in [10.96, 11.01] {
            assert!(
                inverted.low <= took && took <= inverted.high,
                "{inverted:?}"
            );
        }
        // Counted for people: one stage, five iterations, each word as many as it counts.
        assert!(
            inverted.notes.contains(
                &"1 stage starting with a gradient per shot, then 5 iterations of 1 line-search \
                  trial and a gradient per shot, the forward wavefield rebuilt"
                    .to_string()
            ),
            "{:?}",
            inverted.notes
        );
        // As they run now: four of the five trials are their iterations' gradient runs, a
        // forward run per shot less each.
        let now = estimate_time(&p, invert, &cloud, false).unwrap();
        assert!(
            now.notes.contains(
                &"1 stage starting with a gradient per shot, then 5 iterations of a gradient \
                  per shot, the forward wavefield rebuilt"
                    .to_string()
            ),
            "{:?}",
            now.notes
        );
        assert!(
            now.notes.iter().any(|n| n.contains("its first trial")),
            "{:?}",
            now.notes
        );
        for (new, old) in now.equivalents.iter().zip(inverted.equivalents) {
            assert!((old - new - 4.0 * 2.0).abs() < 1e-9, "{now:?} {inverted:?}");
        }
        assert!(now.high < inverted.high && now.low < inverted.low);
        let once = start.replace("iterations = 5", "iterations = 1");
        let p1 = planned(&once);
        let note = |p: &Preview| {
            estimate_time(p, invert, &cloud, false)
                .unwrap()
                .notes
                .join("; ")
        };
        assert!(note(&p1).contains("then 1 iteration of"), "{}", note(&p1));
        // One iteration is a stage's first: its trial is a forward run per shot, as before.
        assert_eq!(
            estimate_time(&p1, invert, &cloud, false)
                .unwrap()
                .equivalents,
            estimate(&p1, invert, &cloud, false, false)
                .unwrap()
                .equivalents
        );
        // With no steps remembered every step is a guess, so every trial is a forward run per
        // shot still, and the note counts all five; with a stage of none before the five,
        // one is.
        let unremembered = start.replace("iterations = 5", "iterations = 5\nmemory = 0");
        let p0 = planned(&unremembered);
        assert_eq!(
            estimate_time(&p0, invert, &cloud, false)
                .unwrap()
                .equivalents,
            inverted.equivalents
        );
        assert!(
            note(&p0).contains("before it: 5 iterations"),
            "{}",
            note(&p0)
        );
        assert!(note(&p).contains("before it: 1 iteration "), "{}", note(&p));
        // Under a second, as they took.
        let shots = estimate_time(&t, Mode::Shots, &cloud, false).unwrap();
        assert!(shots.high < 1.0, "{shots:?}");
    }

    /// Each way of running it, each machine: more work takes longer, the slower machine
    /// longer, and the GPU steps forward runs only.
    #[test]
    fn estimates_each_way_of_running_it() {
        let text = format!(
            "{CONFIG}\n[[source]]\nposition = [200.0, 155.0, 30.0]\nexplosion = 1e9\nwavelet = {{ kind = \"ricker\", frequency = 12.0 }}\n[inversion]\nobserved = \"o\"\niterations = 3\n"
        );
        let p = planned(&text);
        let cpu = profile("workstation").unwrap();
        let time = |mode, profile: &Profile| estimate_time(&p, mode, profile, false).unwrap();
        let run = time(Mode::Run, &cpu);
        assert!(run.low > 0.0 && run.low < run.high);
        let shots = time(Mode::Shots, &cpu);
        assert_eq!(shots.equivalents, [2.0, 2.0]);
        assert!(shots.low > run.low);
        let gradients: Vec<f64> = [Rebuild::Checkpoints, Rebuild::Reconstruct, Rebuild::Surface]
            .map(|r| time(Mode::Gradient(r), &cpu).equivalents[0])
            .to_vec();
        assert_eq!(gradients, [4.5, 4.5 * 1.16, 4.5 * 1.25]);
        assert_eq!(
            time(Mode::Gradient(Rebuild::Checkpoints), &cpu).equivalents[1],
            5.0
        );
        let invert = time(
            Mode::Invert {
                reconstruct: None,
                cpu: false,
            },
            &cpu,
        );
        assert!(invert.low > 10.0 * run.low);
        // On the GPU, forward runs at its speed and with its start, and gradients replaying
        // checkpoints too; one rebuilding the forward wavefield on its CPU.
        let gpu = profile("gpu").unwrap();
        let on_gpu = time(Mode::Run, &gpu);
        assert_eq!(on_gpu.speed, gpu.speed);
        // This grid is small: setting it up and the GPU's start take longer than stepping.
        assert!(
            on_gpu.low > run.low && on_gpu.low > GPU_START + GPU_SET_UP.0,
            "{on_gpu:?}"
        );
        let gradient = time(Mode::Gradient(Rebuild::Checkpoints), &gpu);
        assert_eq!(gradient.speed, gpu.speed);
        assert_eq!(gradient.equivalents, GPU_GRADIENT_RUNS);
        assert!(
            gradient
                .notes
                .iter()
                .any(|n| n.contains("gradient on the GPU takes"))
        );
        let rebuilt = time(Mode::Gradient(Rebuild::Reconstruct), &gpu);
        assert_eq!(rebuilt.speed, gpu.host_speed.unwrap());
        assert_eq!(rebuilt.equivalents[0], 4.5 * 1.16);
        assert!(
            rebuilt
                .notes
                .iter()
                .any(|n| n.contains("rebuilds the forward wavefield"))
        );
        for (way, alone) in [(true, false), (false, true)] {
            let t = time(
                Mode::Invert {
                    reconstruct: Some(way),
                    cpu: alone,
                },
                &gpu,
            );
            assert_eq!(t.speed, gpu.speed);
            assert!(
                !t.notes.iter().any(|n| n.contains("takes forward runs")),
                "{:?}",
                t.notes
            );
        }
        // Apple's GPU has no double precision: forward runs there, gradients on its CPU.
        let apple = profile("apple-gpu").unwrap();
        assert!(!apple.doubles && gpu.doubles);
        assert_eq!(time(Mode::Run, &apple).speed, apple.speed);
        for mode in [
            Mode::Gradient(Rebuild::Checkpoints),
            Mode::Invert {
                reconstruct: None,
                cpu: true,
            },
        ] {
            let t = time(mode, &apple);
            assert_eq!(t.speed, apple.host_speed.unwrap());
            assert!(
                t.notes.iter().any(|n| n.contains("no double precision")),
                "{mode:?}"
            );
            assert!(!t.notes.iter().any(|n| n.contains("--cpu")), "{mode:?}");
        }
        // Watched on the server: slower.
        assert!(estimate_time(&p, Mode::Run, &cpu, true).unwrap().low > run.low);
        // Fourth order steps faster than eighth, sixteenth slower.
        let at = |order: usize| {
            let text = text.replace(
                "[boundary]",
                &format!("[scheme]\norder = {order}\n\n[boundary]"),
            );
            estimate_time(&planned(&text), Mode::Run, &cpu, false)
                .unwrap()
                .speed[0]
        };
        assert!(at(4) > at(8) && at(8) > at(16));
        assert_eq!(at(8), cpu.speed[0]);
        assert!((order_speed(4) - 220.0 / 160.0).abs() < 1e-12);
        assert!((order_speed(16) - 105.0 / 160.0).abs() < 1e-12);
        assert!(order_speed(2) > order_speed(4) && order_speed(10) < 1.0);
        // A 2D grid's short rows.
        let flat = planned(&to_2d(&text).unwrap());
        assert!(flat.is_2d);
        let t = estimate_time(&flat, Mode::Run, &profile("apple-laptop").unwrap(), false).unwrap();
        assert_eq!(t.speed, [30.0, 70.0]);
        // An inversion needs [inversion]; a profile's speeds must make sense.
        assert!(
            estimate_time(
                &planned(CONFIG),
                Mode::Invert {
                    reconstruct: None,
                    cpu: false
                },
                &cpu,
                false
            )
            .is_err()
        );
        let odd = Profile {
            speed: [0.0, 1.0],
            ..cpu.clone()
        };
        assert!(estimate_time(&p, Mode::Run, &odd, false).is_err());
    }

    /// Durations read in s, min and h, never 180 min or 90 s.
    #[test]
    fn formats_durations_in_hours_minutes_and_seconds() {
        assert_eq!(format_duration(0.2), "under 1 s");
        assert_eq!(format_duration(45.0), "45 s");
        assert_eq!(format_duration(89.0), "89 s");
        assert_eq!(format_duration(90.0), "2 min");
        assert_eq!(format_duration(12.0 * 60.0), "12 min");
        assert_eq!(format_duration(180.0 * 60.0), "3 h");
        assert_eq!(format_duration(3600.0 + 7.0 * 60.0), "1 h 7 min");
        assert_eq!(format_duration(3599.0), "1 h");
        assert_eq!(format_duration(25.0 * 3600.0 + 8.0 * 60.0), "25 h");
        let mut s = 0.3;
        while s < 1e6 {
            let t = format_duration(s);
            let words: Vec<&str> = t.split(' ').collect();
            for pair in words.windows(2) {
                if let Ok(n) = pair[0].parse::<f64>() {
                    match pair[1] {
                        "s" => assert!(n < 90.0, "{s} s: {t}"),
                        "min" => assert!(n < 60.0, "{s} s: {t}"),
                        "h" => {}
                        u => panic!("{s} s: {t}: unit {u}"),
                    }
                }
            }
            s *= 1.07;
        }
        assert_eq!(format_range(20.0 * 60.0, 25.0 * 60.0), "20–25 min");
        assert_eq!(format_range(3.2, 3.4), "about 3 s");
        assert_eq!(
            format_range(50.0 * 60.0, 70.0 * 60.0),
            "50 min – 1 h 10 min"
        );
        assert_eq!(format_range(3.0 * 3600.0, 4.0 * 3600.0), "3–4 h");
        // Not "about under 1 s", nor "under 1 s – 2 s".
        assert_eq!(format_range(0.2, 0.3), "under 1 s");
        assert_eq!(format_range(0.4, 1.8), "up to 2 s");
    }

    /// A 2D grid has no room for a surface inside its layers: `gradient --surface` there has
    /// no memory or time, and its step says the run refuses it.
    #[test]
    fn a_surface_the_run_refuses_is_neither_counted_nor_timed() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/explosion-2d.toml");
        let plan = planned(&std::fs::read_to_string(path).unwrap());
        let g = &plan.memory.gradient;
        assert_eq!(g.surface, None);
        let why = g.surface_refused.clone().unwrap();
        assert!(why.contains("leaves no room"), "{why}");
        let surface = Mode::Gradient(Rebuild::Surface);
        assert_eq!(surface.peak(&plan), None);
        let e = estimate_time(&plan, surface, &profile("workstation").unwrap(), false)
            .unwrap_err()
            .to_string();
        assert!(e.contains(&why), "{e}");
        let w = steps(json!({
            "mode": { "kind": "gradient", "strategy": "surface" },
            "plan": plan,
        }))
        .into_iter()
        .find(|s| s.group == "run")
        .unwrap()
        .warning
        .unwrap();
        assert!(
            w.contains("--surface is refused") && w.contains(&why),
            "{w}"
        );
        // The others are, and a 3D grid's surface too.
        assert!(Mode::Gradient(Rebuild::Reconstruct).peak(&plan).is_some());
        let roomy = planned(CONFIG).memory.gradient;
        assert!(roomy.surface.is_some() && roomy.surface_refused.is_none());
    }

    /// The disk a way of running writes: the run's files once, per shot, with the gradient's
    /// arrays, or the inversion's model alone.
    #[test]
    fn what_each_way_writes() {
        let plan = vibe_rations::memory::preview(
            &Config::from_toml(CONFIG).unwrap(),
            vibe_rations::model::Files::Memory(&[]),
        )
        .unwrap();
        let (run, model) = (plan.disk.total, plan.disk.model);
        assert!(run > 0 && model > 0);
        let w = |mode| written(&plan, mode);
        assert_eq!(
            w(Mode::Run),
            Written {
                total: run,
                runs: 1,
                model: false
            }
        );
        let shots = w(Mode::Shots);
        assert_eq!(
            (shots.total, shots.runs),
            (run * plan.sources as u64, plan.sources)
        );
        assert_eq!(w(Mode::Gradient(Rebuild::Reconstruct)).total, run + model);
        assert_eq!(
            w(Mode::Invert {
                reconstruct: None,
                cpu: false
            }),
            Written {
                total: model,
                runs: 0,
                model: true
            }
        );
    }
}
