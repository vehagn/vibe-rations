//! A run as the server's clients see it: its [`Status`], what it computes ([`Kind`]) and
//! where it has got to ([`Phase`]); and when a run nobody asks about is forgotten
//! ([`Forget`]).

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::TRUTH;
use super::http::{Error, Query};
use crate::config::Config;
use crate::memory;

/// Where a run is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// Waiting for its model files, or to be started.
    Created,
    /// Set up, not stepping.
    Paused,
    Running,
    /// Finished; its outputs are written.
    Done,
    Failed,
    /// The server stopped while it was set up; its wavefield is gone.
    Interrupted,
}

impl Phase {
    /// Its name, as the API gives it.
    pub fn name(self) -> &'static str {
        match self {
            Phase::Created => "created",
            Phase::Paused => "paused",
            Phase::Running => "running",
            Phase::Done => "done",
            Phase::Failed => "failed",
            Phase::Interrupted => "interrupted",
        }
    }

    /// Whether the run will take no more steps.
    pub fn finished(self) -> bool {
        matches!(self, Phase::Done | Phase::Failed | Phase::Interrupted)
    }
}

/// What a run computes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A simulation.
    #[default]
    Run,
    /// An inversion of synthetic data: the configuration is the start, `truth.toml` the truth.
    Inversion,
}

impl Kind {
    pub(super) fn parse(query: &Query) -> Result<Kind, Error> {
        match query.get("kind") {
            None | Some("run") => Ok(Kind::Run),
            Some("inversion") => Ok(Kind::Inversion),
            Some(k) => Err(Error(
                400,
                format!("unknown kind {k}; use run or inversion"),
            )),
        }
    }

    /// The memory a run of this kind of `cfg` needs, its files under `dir`.
    pub(super) fn estimate(self, cfg: &Config, dir: &Path) -> Result<memory::Memory> {
        match self {
            Kind::Run => memory::estimate(cfg, dir),
            Kind::Inversion => memory::estimate_synthetic_inversion(cfg, dir),
        }
    }

    /// The files a run of this kind takes besides its configuration `cfg`: the model files it
    /// names, and an inversion's truth.
    pub(super) fn uploads(self, cfg: &Config) -> Vec<String> {
        let mut names: Vec<String> = cfg
            .model
            .file_paths()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        if self == Kind::Inversion {
            names.push(TRUTH.into());
        }
        names
    }
}

/// A run, as clients see it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Status {
    pub id: String,
    /// The configuration's file name.
    pub name: String,
    pub phase: Phase,
    /// When it was created, in seconds since 1970.
    pub created: u64,
    pub step: usize,
    pub total_steps: usize,
    /// Simulated time reached, in seconds.
    pub time: f64,
    /// Mcell updates per second so far.
    pub speed: f64,
    /// Model files the configuration names that are still to be uploaded.
    pub needs: Vec<String>,
    pub error: Option<String>,
    /// The run's settings once it is set up: `run.json`'s fields and the receivers' positions.
    pub info: Option<serde_json::Value>,
    /// Whether its wavefield is in memory, so that sections and gathers can be drawn.
    pub live: bool,
    /// Nobody has asked for a picture of it in the last few seconds, so it steps in longer
    /// chunks, which saves the per-chunk work (unless a watched run shares the machine).
    #[serde(default)]
    pub headless: bool,
    #[serde(default)]
    pub kind: Kind,
    /// An inversion's progress (`InversionView::status`): its stage, misfits and iterations.
    /// Its `step` and `total_steps` count units: shots, the start, iterations.
    #[serde(default)]
    pub inversion: Option<serde_json::Value>,
    /// Whether it has been set running: started without `paused`, or resumed. One that never
    /// was (created, or set up paused and never resumed) is forgotten sooner ([`Forget`]).
    /// One written before this was kept is read as `Status::read` says.
    #[serde(default)]
    pub started: bool,
    /// When a request about it (any under `/api/runs/ID`) last came or ended, in seconds since
    /// 1970 by the wall clock, so that the time until it is forgotten outlasts a restart. While
    /// a server runs, it counts that time on the monotonic clock ([`Shared::unasked`]), which a
    /// step of the wall clock doesn't move.
    #[serde(default)]
    pub seen: f64,
}

impl Status {
    /// The run failed, and why.
    pub(super) fn fail(&mut self, why: impl Into<String>) {
        self.phase = Phase::Failed;
        self.error = Some(why.into());
    }

    /// A status as `status.json` holds it, loaded by a server at `now`, with what a server
    /// before `started` and `seen` were kept didn't write. A run finished or running had
    /// started. One paused or interrupted had if it took a step: set up paused and never
    /// resumed, a run waits at step 0, and one that ran has moved on (an inversion counts
    /// units, the first of which is a shot's whole run, so one paused during its first unit
    /// reads as never started). Such a run counts as seen at `now`, so that a server upgraded
    /// forgets nothing at once.
    pub(super) fn read(text: &str, now: f64) -> Option<Status> {
        let value: serde_json::Value = serde_json::from_str(text).ok()?;
        let mut status: Status = serde_json::from_value(value.clone()).ok()?;
        if value.get("started").is_none() {
            status.started = match status.phase {
                Phase::Created => false,
                Phase::Running | Phase::Done | Phase::Failed => true,
                Phase::Paused | Phase::Interrupted => status.step > 0,
            };
        }
        if value.get("seen").is_none() {
            status.seen = now;
        }
        Some(status)
    }
}

/// How long the server keeps runs nobody asks about, counted from the last request about each
/// (its `seen`). A running run is never forgotten, and a finished one is kept until deleted:
/// done, failed, or interrupted (the server stopped) after it started, as a failed run is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Forget {
    /// A run never started: created, or set up paused and never resumed (or interrupted so).
    pub unstarted: Duration,
    /// A run started, then paused.
    pub paused: Duration,
}

impl Default for Forget {
    /// An hour and a day: a page left open on a run it set up asks about it while it is
    /// shown, and a run paused for the night is still there in the morning.
    fn default() -> Self {
        Forget {
            unstarted: Duration::from_secs(3600),
            paused: Duration::from_secs(86_400),
        }
    }
}

impl Forget {
    /// How long after the last request about it the run of `status` is kept; None: until it is
    /// deleted.
    pub fn keeps(&self, status: &Status) -> Option<Duration> {
        match (status.phase, status.started) {
            // A long run on a machine elsewhere is what the server is for.
            (Phase::Running, _) => None,
            // Its results, or why there are none.
            (Phase::Done | Phase::Failed, _) | (Phase::Interrupted, true) => None,
            (Phase::Paused, true) => Some(self.paused),
            (Phase::Created | Phase::Paused | Phase::Interrupted, _) => Some(self.unstarted),
        }
    }

    /// Whether the run of `status` is to be forgotten, nobody having asked about it for
    /// `unasked`.
    pub(super) fn due(&self, status: &Status, unasked: Duration) -> bool {
        self.keeps(status).is_some_and(|t| unasked >= t)
    }

    /// How long nobody had asked about the run of `status` when a server loads it at `now`
    /// (seconds since 1970), from its `seen`: no less than nothing, since a `seen` ahead of the
    /// clock (written while it was ahead, or before it was stepped back) is no promise to keep
    /// the run longer, and no more than its time, which is as good as any more.
    pub(super) fn unasked(&self, status: &Status, now: f64) -> Duration {
        let most = self.keeps(status).unwrap_or_default().as_secs_f64();
        Duration::try_from_secs_f64((now - status.seen).clamp(0.0, most)).unwrap_or_default()
    }

    /// How often to look for runs due: a sixtieth of the shorter time, so that a run goes
    /// within 2% of its time; at most a minute, and at least 50 ms for tests' short times.
    pub(super) fn every(&self) -> Duration {
        (self.unstarted.min(self.paused) / 60)
            .clamp(Duration::from_millis(50), Duration::from_secs(60))
    }
}

/// The wall clock, in seconds since 1970.
pub(super) fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A status as a run of `phase` at `step` has it, started or not, last seen at `seen`.
    pub(in crate::server) fn status(phase: Phase, step: usize, started: bool, seen: f64) -> Status {
        Status {
            id: "r".into(),
            name: "r.toml".into(),
            phase,
            created: 1000,
            step,
            total_steps: 10,
            time: 0.0,
            speed: 0.0,
            needs: vec![],
            error: None,
            info: None,
            live: false,
            headless: false,
            kind: Kind::Run,
            inversion: None,
            started,
            seen,
        }
    }

    /// A status.json a server wrote before `started` and `seen` were kept: a run that ran
    /// (finished, running, or paused or interrupted past step 0) started, one created or
    /// held at step 0 didn't, and each counts as seen when it is loaded. Written since, both
    /// are read as written.
    #[test]
    fn reads_statuses_from_before_runs_were_forgotten() {
        let old = |phase, step| {
            let mut value = serde_json::to_value(status(phase, step, false, 0.0)).unwrap();
            let map = value.as_object_mut().unwrap();
            map.remove("started");
            map.remove("seen");
            Status::read(&value.to_string(), 5000.5).unwrap()
        };
        for (phase, step, started) in [
            (Phase::Created, 0, false),
            (Phase::Paused, 0, false),
            (Phase::Paused, 3, true),
            (Phase::Running, 0, true),
            (Phase::Running, 3, true),
            (Phase::Done, 10, true),
            (Phase::Failed, 0, true),
            (Phase::Interrupted, 0, false),
            (Phase::Interrupted, 3, true),
        ] {
            let s = old(phase, step);
            assert_eq!(s.started, started, "{phase:?} at {step}");
            assert_eq!(s.seen, 5000.5, "{phase:?}");
        }
        for started in [false, true] {
            let text = serde_json::to_string(&status(Phase::Paused, 3, started, 1234.25)).unwrap();
            let s = Status::read(&text, 5000.5).unwrap();
            assert_eq!((s.started, s.seen), (started, 1234.25));
        }
        assert!(Status::read("{\"id\": 3}", 0.0).is_none());
    }

    /// Never started: an hour after the last request. Started and paused: a day. Running,
    /// done, failed, or interrupted after it started: never.
    #[test]
    fn forgets_runs_by_phase_and_whether_they_started() {
        let forget = Forget::default();
        let (hour, day) = (
            Some(Duration::from_secs(3600)),
            Some(Duration::from_secs(86_400)),
        );
        for (phase, started, keeps) in [
            (Phase::Created, false, hour),
            (Phase::Paused, false, hour),
            (Phase::Paused, true, day),
            (Phase::Running, true, None),
            (Phase::Done, true, None),
            (Phase::Done, false, None),
            (Phase::Failed, true, None),
            (Phase::Interrupted, false, hour),
            (Phase::Interrupted, true, None),
        ] {
            let s = status(phase, 0, started, 1000.0);
            assert_eq!(forget.keeps(&s), keeps, "{phase:?}, started {started}");
            if let Some(t) = keeps {
                let early = t - Duration::from_millis(500);
                assert!(!forget.due(&s, early), "{phase:?}");
                assert!(forget.due(&s, t), "{phase:?}");
            } else {
                assert!(!forget.due(&s, Duration::from_secs(1 << 40)), "{phase:?}");
            }
        }
        // Looked for every minute; every 50 ms at the least, for a test's short times.
        assert_eq!(forget.every(), Duration::from_secs(60));
        let short = Forget {
            unstarted: Duration::from_secs(6),
            paused: Duration::from_millis(1500),
        };
        assert_eq!(short.every(), Duration::from_millis(50));
        let long = Forget {
            unstarted: Duration::from_secs(600),
            paused: Duration::from_secs(1200),
        };
        assert_eq!(long.every(), Duration::from_secs(10));
    }

    /// Loaded, a run has gone unasked since its `seen`: never less than nothing (a `seen`
    /// ahead of the clock counts as just now, not as a promise to keep it longer) and never more
    /// than its time; nothing for a run kept until deleted.
    #[test]
    fn a_run_loaded_has_gone_unasked_since_its_seen() {
        let forget = Forget::default();
        let held = |seen| status(Phase::Paused, 0, false, seen);
        let now = 100_000.0;
        assert_eq!(
            forget.unasked(&held(now - 600.25), now),
            Duration::from_secs_f64(600.25)
        );
        assert_eq!(forget.unasked(&held(now + 864_000.0), now), Duration::ZERO);
        assert_eq!(
            forget.unasked(&held(now - 1e9), now),
            Duration::from_secs(3600)
        );
        let ran = status(Phase::Paused, 3, true, now - 7200.0);
        assert_eq!(forget.unasked(&ran, now), Duration::from_secs(7200));
        let done = status(Phase::Done, 10, true, now - 1e6);
        assert_eq!(forget.unasked(&done, now), Duration::ZERO);
    }
}
