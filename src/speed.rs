//! How fast a run went, as `run.json` records it, in the terms of the planner's machine
//! profiles (`Profile` in the web crate's settings): a forward run's Mcell/s at a stencil
//! order, the cells being the grid's nodes as configured (`points`, the absorbing layers
//! among them, not the halo around them), each step updating each once, as the progress line
//! counts them.

use std::time::{Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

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

/// How fast a run went: the time it stepped and the work done in it, in forward runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Speed {
    /// Seconds of stepping: from the first step to the last, snapshots written meanwhile
    /// included, as the progress line times it; not setting the run up (`setup_seconds`
    /// beside it) nor writing its outputs.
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
        }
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
}
