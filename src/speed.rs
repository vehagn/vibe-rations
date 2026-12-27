//! How fast a run went, as `run.json` records it, in the terms of the planner's machine
//! profiles (`Profile` in the web crate's settings): a forward run's Mcell/s at a stencil
//! order, the cells being the grid's nodes as configured (`points`, the absorbing layers
//! among them, not the halo around them), each step updating each once, as the progress line
//! counts them. A run server lists the speeds of the runs it finished (`GET /api/info`'s
//! `speeds`, crate::machine::Speeds), so that a client can plan for its machine.

use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::gradient::Strategy;

/// The clock, where there is one: none in WebAssembly in a browser, where std's `Instant`
/// panics. What is timed by it is recorded only where it is.
pub fn clock() -> Option<Instant> {
    if cfg!(target_arch = "wasm32") {
        None
    } else {
        Some(Instant::now())
    }
}

/// Seconds since `start`, taken from [`clock`].
pub fn since(start: Option<Instant>) -> Option<f64> {
    start.map(|t| t.elapsed().as_secs_f64())
}

// What a gradient run's time is in forward runs', as the planner times runs by them
// (`estimate_time` in the web crate's settings).

/// A gradient run's time in forward runs, Marmousi2's central part at order 8: 4.5–4.6 on the
/// dev container (README, "Marmousi2", the `just marmousi2-bench` table), 4.8 on the
/// workstation CPU (README, "Speed": 102 s, against its forward run at 114 Mcell/s, 21 s) and
/// 5.0 on the Apple-silicon laptop (62 s against 198 Mcell/s, 12 s).
pub const GRADIENT_RUNS: [f64; 2] = [4.5, 5.0];
/// A gradient run's time on a GPU in its forward runs', Marmousi2's central part on a GTX 1080
/// (order 8): 5.0 in the research log's "Shots spread over workers and machines" (run a, its
/// gradients about 26 s against forward runs of 5.2–5.4 s), 6.0 in "Inversions on a GPU" (31.3
/// s against 5.2 s), and 6.1 on Gullfaks's larger grid there (77 s against 12.6 s). More than a
/// CPU's: the checkpoints go down to the host and back, and the correlations are summed in
/// double precision, which the card does at a 32nd of its single-precision rate.
pub const GPU_GRADIENT_RUNS: [f64; 2] = [5.0, 6.1];
/// The forward wavefield rebuilt from the band instead of replayed: about 16% slower
/// (`docs/notes/gradients.md`, "Rebuilding the forward wavefield backwards": five inversion
/// iterations on Marmousi2's central part, rebuilt against checkpointed).
pub const REBUILT: f64 = 1.16;
/// Rebuilt inside a surface: 24–28% slower than checkpoints (`docs/notes/gradients.md`,
/// "Rebuilding inside a surface", layered.toml's gradient).
pub const INSIDE_A_SURFACE: f64 = 1.25;

/// What a gradient run counts as in forward runs when it records its speed: the middle of
/// the planner's range for where it ran, [`GPU_GRADIENT_RUNS`] on a GPU (measured replaying
/// checkpoints; a gradient a card rebuilds from the band, `gradient --gpu --reconstruct`, is
/// not timed yet and counts the same), [`GRADIENT_RUNS`] on a CPU times what rebuilding the
/// forward wavefield costs. A profile at the speed so recorded puts the planner's range for
/// the same run evenly around the time it took.
pub fn gradient_runs(on_gpu: bool, strategy: &Strategy) -> f64 {
    let middle = |[low, high]: [f64; 2]| (low + high) / 2.0;
    if on_gpu {
        return middle(GPU_GRADIENT_RUNS);
    }
    middle(GRADIENT_RUNS)
        * match strategy {
            Strategy::Checkpoints { .. } => 1.0,
            Strategy::Reconstruct { .. } => REBUILT,
            Strategy::Surface { .. } => INSIDE_A_SURFACE,
        }
}

/// How fast a run went: the time it stepped and the work done in it, in forward runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Speed {
    /// Seconds of stepping: from the first step to the last, snapshots written meanwhile
    /// included, as the progress line times it; not setting the run up (`setup_seconds`
    /// beside it) nor writing its outputs. An inversion's are its runs', each one's set-up
    /// with its stepping (crate::inversion), which a planner then adds no more of.
    pub wall_seconds: f64,
    /// One forward run's work: its interior nodes × its steps.
    pub cell_updates: u64,
    /// The work done, in forward runs: 1 for a run.
    pub forward_runs: f64,
    /// `forward_runs × cell_updates / wall_seconds`, in millions a second: what a machine
    /// profile's speed is, at the run's stencil order (`order` beside it).
    pub mcells_per_second: f64,
    /// The CPU's threads the run had (rayon's), whether or not it stepped on them.
    pub threads: usize,
    /// When it was recorded, in seconds since 1970.
    pub finished: u64,
    /// Whether other work stepped on the machine's CPU while it was timed (a run server's run
    /// beside an inversion, or two inversions): its speed is then not the machine's, and a
    /// server keeps it out of the speeds it lists (crate::machine::Ran::parse), as the page's
    /// import refuses it. Written only when so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shared: bool,
}

impl Speed {
    /// The speed of `forward_runs` runs' work of `cell_updates` each, done in `wall_seconds`,
    /// recorded now.
    pub fn new(wall_seconds: f64, cell_updates: u64, forward_runs: f64) -> Speed {
        let work = forward_runs * cell_updates as f64;
        Speed {
            wall_seconds,
            cell_updates,
            forward_runs,
            mcells_per_second: if wall_seconds > 0.0 {
                work / wall_seconds / 1e6
            } else {
                0.0
            },
            threads: rayon::current_num_threads(),
            finished: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            shared: false,
        }
    }
}

/// Adds `speed`'s fields to `summary`, a JSON object (gradient.json's, inversion.json's), as
/// run.json has them beside its own.
pub fn merge(summary: &mut serde_json::Value, speed: &Speed) {
    if let (Some(fields), Ok(serde_json::Value::Object(more))) =
        (summary.as_object_mut(), serde_json::to_value(speed))
    {
        fields.extend(more);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_the_work_in_forward_runs_over_the_time() {
        let s = Speed::new(2.0, 3_000_000, 1.0);
        assert_eq!(s.mcells_per_second, 1.5);
        assert!(s.threads >= 1 && s.finished > 1_700_000_000, "{s:?}");
        assert_eq!(Speed::new(2.0, 3_000_000, 4.0).mcells_per_second, 6.0);
        assert_eq!(Speed::new(0.0, 3_000_000, 1.0).mcells_per_second, 0.0);
    }

    /// A gradient counts as the middle of the planner's forward runs for where it ran.
    #[test]
    fn counts_a_gradient_as_the_planners_middle() {
        let checkpoints = Strategy::default();
        assert_eq!(gradient_runs(false, &checkpoints), 4.75);
        assert_eq!(gradient_runs(true, &checkpoints), 5.55);
        let rebuilt = Strategy::Reconstruct { segment: None };
        assert_eq!(gradient_runs(false, &rebuilt), 4.75 * REBUILT);
        // A GPU replays checkpoints whatever it is asked.
        assert_eq!(gradient_runs(true, &rebuilt), 5.55);
        let surface = Strategy::Surface {
            segment: None,
            inset: None,
        };
        assert_eq!(gradient_runs(false, &surface), 4.75 * INSIDE_A_SURFACE);
    }
}
