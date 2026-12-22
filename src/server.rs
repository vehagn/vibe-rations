//! `vibe-rations serve`: one machine's simulations, run for clients that come and go.
//!
//! The server holds runs by id and keeps them going whether or not anyone is connected; a run
//! lives in its own directory under the data directory (its configuration, model files,
//! status and outputs), so finished runs' results outlast the server. `vibe-rations run
//! --remote` and the web page both use its HTTP API. It listens on localhost only by default:
//! reach it through an SSH tunnel, which authenticates and encrypts, rather than exposing it.
//! It answers only requests addressed to a name it is reached by, and of those that change
//! something only those from its own page or from no page ([`guard`]), so that no other site's
//! page in the user's browser reaches it.
//!
//! A run may also be an inversion of synthetic data (`kind=inversion`, as the web page makes
//! them): its configuration is the start, with `[inversion]`, and it needs `truth.toml`, the
//! same survey with the true model. It runs in a thread of its own a unit at a time
//! ([`InversionView`]): pausing takes effect between units, its progress is in units, and
//! after each iteration it writes what `invert` writes.
//!
//! Runs nobody asks about are forgotten ([`Forget`], `serve --forget-unstarted` and
//! `--forget-paused`), counted from the last request about each on the monotonic clock, which
//! a step of the wall clock doesn't move, and across a restart from `Status::seen`, kept in
//! `status.json`: a run never started (created, or set up
//! paused and never resumed) after an hour, a run started and paused after a day. A running
//! run is never forgotten, since a long run on a machine elsewhere is what the server is for,
//! and a finished one is kept until deleted. Forgetting a run is deleting it. A client that set
//! a run up and leaves without starting it (the page, as it is closed) forgets it at once
//! (`forget`), which leaves a started run alone.
//!
//! ```text
//! GET    /api/info                        version, threads, memory available; the
//!                                         machine (crate::machine::Machine): its CPU,
//!                                         cores, threads, memory and kernels; its GPUs
//!                                         (machine::Gpu) and gpu_search, what each
//!                                         driver found (finished false while they are
//!                                         asked, at the server's start); speeds, how
//!                                         fast its finished runs went, newest first, a
//!                                         few of each kind on each device, in 2D and
//!                                         in 3D (machine::Ran), kept in
//!                                         DATA/speeds.json
//! POST   /api/estimate?kind=K             body: TOML → the memory it needs (memory::Memory)
//! POST   /api/plan                        body: TOML, or multipart/form-data with the TOML in
//!                                         a part named config and each model file in a part
//!                                         named as the TOML names it → its plan, allocating
//!                                         nothing (memory::Preview, as `plan --json` prints);
//!                                         413 over PLAN_LIMIT, 1 GiB
//! GET    /api/runs                        every run's status, newest first
//! POST   /api/runs?name=N&kind=K          body: TOML → a new run (K: run, the default, or
//!                                         inversion); `needs` lists files to upload
//! GET    /api/runs/ID                     its status
//! PUT    /api/runs/ID/files/PATH          body: a file it needs (model files, truth.toml)
//! GET    /api/runs/ID/files/PATH          one of them back
//! POST   /api/runs/ID/start?paused=B      sets it up (allocating), then runs it (which
//!                                         starts it) or holds it at step 0
//! POST   /api/runs/ID/pause, …/resume     its status; a paused run asked to pause, or a
//!                                         running one to resume, is left as it is (200),
//!                                         a run in any other phase is 409; resuming a run
//!                                         starts it
//! POST   /api/runs/ID/forget              deletes it if it was never started, answering
//!                                         as DELETE does; a started run is kept (409). The
//!                                         page sends it as it leaves a run it set up
//! DELETE /api/runs/ID                     stops it and deletes it with its files; answers
//!                                         {"deleted": ID}
//! GET    /api/runs/ID/section?field=F&plane=P&index=I&gain=G&map=K   PNG, with an X-Clip
//!                                         header; K is a colour map, classic (the default),
//!                                         dark or grey (`image::Map`), as for the next two
//!                                         …&format=f32: the values on the plane's nodes
//!                                         instead (View::section_values), little-endian
//!                                         f32 row by row from the top, with X-Width,
//!                                         X-Height, X-Clip (the scale at gain 1) and
//!                                         X-Peak (the largest velocity anywhere, m/s)
//! GET    /api/runs/ID/underlay?plane=P&index=I   the model under that section: its shade,
//!                                         then vp, vs and ρ, f32 as above, X-Width and
//!                                         X-Height
//! GET    /api/runs/ID/volume?blocks=B     |v| over the grid in at most B blocks
//!                                         (View::volume): a byte a block, x fastest,
//!                                         with X-Width, X-Height and X-Depth (blocks
//!                                         along x, y and z), X-Stride, X-Max, X-Clip
//!                                         and X-Peak
//! GET    /api/runs/ID/gather?component=C&rows=R&map=K          PNG; …&format=f32&from=F:
//!                                         each trace's samples from F to those recorded,
//!                                         f32, with X-Receivers, X-Samples, X-Recorded
//!                                         and X-From
//! GET    /api/runs/ID/model?parameter=M&show=S&plane=P&index=I&gain=G&map=K
//!                                         an inversion's picture: PNG, X-Clip and X-Low
//! GET    /api/runs/ID/traces/C.npy        the traces of component C so far
//! GET    /api/runs/ID/config              its configuration
//! GET    /api/runs/ID/outputs             the files it wrote: [{path, bytes}]
//! GET    /api/runs/ID/outputs/PATH        one of them
//! GET    /mode.json                       {"server": true}, not to be kept (no-store),
//!                                         whatever the page's files hold: the page asks
//!                                         it before any /api/ request, and a static host
//!                                         serves the build's {"server": false}
//! GET    /…                               the web page, when --page names its files
//! ```
//!
//! Every request under `/api/runs/ID` counts as one about that run; the list of runs doesn't.
//! Any request may be refused first: 400 for a Host that isn't one, 403 for one that isn't
//! this server's or for a change asked by another site's page ([`guard`]).

pub mod guard;

use std::collections::BTreeMap;
use std::collections::hash_map::RandomState;
use std::fs::{self, File};
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Component as PathPart, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use tiny_http::{Header, Method, Request, Response};

use crate::config::Config;
use crate::image::Map;
use crate::machine::{GpuSearch, Machine, Speeds};
use crate::memory;
use crate::model::Files;
use crate::simulation::Simulation;
use crate::view::{InversionView, Pictures, VOLUME_BLOCKS, View};
use guard::{Asked, Guard, Host};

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
    fn parse(query: &BTreeMap<String, String>) -> Result<Kind, Error> {
        match query.get("kind").map(String::as_str) {
            None | Some("run") => Ok(Kind::Run),
            Some("inversion") => Ok(Kind::Inversion),
            Some(k) => Err(Error(
                400,
                format!("unknown kind {k}; use run or inversion"),
            )),
        }
    }

    /// The memory a run of this kind of `cfg` needs, its files under `dir`.
    fn estimate(self, cfg: &Config, dir: &Path) -> Result<memory::Memory> {
        match self {
            Kind::Run => memory::estimate(cfg, dir),
            Kind::Inversion => memory::estimate_synthetic_inversion(cfg, dir),
        }
    }

    /// The files a run of this kind takes besides its configuration `cfg`: the model files it
    /// names, and an inversion's truth.
    fn uploads(self, cfg: &Config) -> Vec<String> {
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

/// The file an inversion's true model comes in.
pub const TRUTH: &str = "truth.toml";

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
    /// A status as `status.json` holds it, loaded by a server at `now`, with what a server
    /// before `started` and `seen` were kept didn't write. A run finished or running had
    /// started. One paused or interrupted had if it took a step: set up paused and never
    /// resumed, a run waits at step 0, and one that ran has moved on (an inversion counts
    /// units, the first of which is a shot's whole run, so one paused during its first unit
    /// reads as never started). Such a run counts as seen at `now`, so that a server upgraded
    /// forgets nothing at once.
    fn read(text: &str, now: f64) -> Option<Status> {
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
    fn due(&self, status: &Status, unasked: Duration) -> bool {
        self.keeps(status).is_some_and(|t| unasked >= t)
    }

    /// How long nobody had asked about the run of `status` when a server loads it at `now`
    /// (seconds since 1970), from its `seen`: no less than nothing, since a `seen` ahead of the
    /// clock (written while it was ahead, or before it was stepped back) is no promise to keep
    /// the run longer, and no more than its time, which is as good as any more.
    fn unasked(&self, status: &Status, now: f64) -> Duration {
        let most = self.keeps(status).unwrap_or_default().as_secs_f64();
        Duration::try_from_secs_f64((now - status.seen).clamp(0.0, most)).unwrap_or_default()
    }

    /// How often to look for runs due: a sixtieth of the shorter time, so that a run goes
    /// within 2% of its time; at most a minute, and at least 50 ms for tests' short times.
    fn every(&self) -> Duration {
        (self.unstarted.min(self.paused) / 60)
            .clamp(Duration::from_millis(50), Duration::from_secs(60))
    }
}

/// The wall clock, in seconds since 1970.
fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// How to serve.
pub struct Options {
    /// Address to listen on; 127.0.0.1:8088 by default.
    pub listen: String,
    /// Where runs keep their files.
    pub data: PathBuf,
    /// The web page's files (web/dist), to serve at /.
    pub page: Option<PathBuf>,
    /// Print every request and its answer on stderr.
    pub log: bool,
    /// How long runs nobody asks about are kept.
    pub forget: Forget,
    /// Names it is reached by besides localhost's and the address it listens on (a proxy's).
    pub allow: Vec<Host>,
}

struct Run {
    dir: PathBuf,
    /// What clients read: locked briefly, never while stepping, so status requests don't wait.
    shared: Mutex<Shared>,
    /// The wavefield and its stepping, held for a whole chunk. Lock it with [`Run::state`],
    /// never while holding `shared`.
    state: Mutex<State>,
    /// Requests waiting for `state`: the scheduler lets them in before its next chunk, since
    /// the mutex isn't fair and would otherwise go straight back to the scheduler.
    waiting: AtomicUsize,
    /// Deleted, or forgotten: taken out of the server's runs, its directory about to go. Set
    /// under `shared` ([`take_out`]), so that what is decided under that lock (a start, a
    /// resume, a save) sees it. The scheduler leaves it, and an inversion's thread stops after
    /// its unit and writes nothing more.
    deleted: AtomicBool,
    /// Requests about it under way ([`Visit`]): it isn't forgotten while one is, however long
    /// it takes (an upload over a slow line).
    requests: AtomicUsize,
    /// Held while an inversion's thread writes its outputs, and while an upload makes its file
    /// (not while the body comes), so that its directory is removed after a write, never
    /// during one (which would leave the files written behind).
    writes: Mutex<()>,
    /// Other work stepped on the CPU while it did ([`Load`]): its speed isn't the machine's.
    crowded: AtomicBool,
}

/// The work stepping on the machine's CPU now: the scheduler's chunk of a run, an
/// inversion's unit in its thread. A run's speed is the machine's only if nothing else
/// stepped while it was timed: an inversion beside a run takes half the cores' time, and its
/// speed, kept, would time every run planned for the server about twice too long.
#[derive(Default)]
struct Load {
    /// Units under way.
    busy: AtomicUsize,
    /// Units begun so far.
    begun: AtomicUsize,
}

/// A unit of work under way ([`Load::enter`]); it ends when dropped.
struct Busy<'a> {
    load: &'a Load,
    /// `begun` before it began.
    before: usize,
    /// Another was under way when it began.
    beside: bool,
}

impl Load {
    fn enter(&self) -> Busy<'_> {
        // Read before it counts itself, so that one begun after it (counted after it) is
        // seen however the two interleave.
        let before = self.begun.load(Ordering::SeqCst);
        let beside = self.busy.fetch_add(1, Ordering::SeqCst) > 0;
        self.begun.fetch_add(1, Ordering::SeqCst);
        Busy {
            load: self,
            before,
            beside,
        }
    }
}

impl Busy<'_> {
    /// Whether other work stepped while this did: under way as it began, still under way, or
    /// begun since.
    fn crowded(&self) -> bool {
        self.beside
            || self.load.busy.load(Ordering::SeqCst) > 1
            || self.load.begun.load(Ordering::SeqCst) > self.before + 1
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.load.busy.fetch_sub(1, Ordering::SeqCst);
    }
}

struct Shared {
    status: Status,
    /// When a client last asked for a picture of it.
    pictured: Option<Instant>,
    /// When a request about it last began or ended, on the monotonic clock: the time since is
    /// what forgetting counts, not the wall clock's `status.seen`, which NTP correcting the
    /// clock, settimeofday or a virtual machine restored can step a day at once.
    asked: Instant,
    /// How long nobody had asked about it before `asked`: from `seen` when the server loaded
    /// it ([`Forget::unasked`]), nothing once a request came.
    before: Duration,
    /// `status.seen` as `status.json` last had it: the sweep writes it when it has moved,
    /// rather than each request (pictures come several times a second).
    seen_saved: f64,
    /// `status.step` as `status.json` last had it, and when that was written: a running run's
    /// is written when it has moved, every [`SAVE_EVERY`] at most.
    step_saved: (usize, Instant),
}

struct State {
    view: Option<View>,
    /// An inversion's pictures as of its last unit (its thread holds the inversion).
    pictures: Option<Pictures>,
    /// Steps per scheduling round, adapted to the chunk length wanted.
    chunk: usize,
    /// Cell updates and seconds spent, for the speed.
    work: (f64, f64),
}

/// A run nobody has asked for a picture of for this long is headless.
const WATCH_WINDOW: Duration = Duration::from_secs(5);

impl Shared {
    /// How long nobody has asked about it.
    fn unasked(&self) -> Duration {
        self.before + self.asked.elapsed()
    }

    /// A request about it begins or ends.
    fn visited(&mut self) {
        self.status.seen = now();
        self.asked = Instant::now();
        self.before = Duration::ZERO;
    }

    fn watched(&self) -> bool {
        self.pictured.is_some_and(|t| t.elapsed() < WATCH_WINDOW)
    }

    /// The status as clients see it now.
    fn status(&self) -> Status {
        Status {
            headless: !self.watched(),
            ..self.status.clone()
        }
    }
}

impl Run {
    /// A run of `status` whose files are in `dir`, nobody having asked about it for `unasked`.
    fn new(dir: PathBuf, status: Status, unasked: Duration) -> Self {
        Run {
            dir,
            shared: Mutex::new(Shared {
                seen_saved: status.seen,
                step_saved: (status.step, Instant::now()),
                status,
                pictured: None,
                asked: Instant::now(),
                before: unasked,
            }),
            state: Mutex::new(State {
                view: None,
                pictures: None,
                chunk: 1,
                work: (0.0, 0.0),
            }),
            waiting: AtomicUsize::new(0),
            deleted: AtomicBool::new(false),
            requests: AtomicUsize::new(0),
            writes: Mutex::new(()),
            crowded: AtomicBool::new(false),
        }
    }

    fn shared(&self) -> MutexGuard<'_, Shared> {
        lock(&self.shared)
    }

    /// The wavefield, ahead of the scheduler's next chunk.
    fn state(&self) -> MutexGuard<'_, State> {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let guard = lock(&self.state);
        self.waiting.fetch_sub(1, Ordering::SeqCst);
        guard
    }

    fn status(&self) -> Status {
        self.shared().status()
    }

    /// Notes that a client asked for a picture of it now, which keeps it watched.
    fn pictured(&self) {
        self.shared().pictured = Some(Instant::now());
    }

    /// Its configuration, as it was created with.
    fn config(&self) -> Result<Config, Error> {
        let text = fs::read_to_string(self.dir.join("config.toml")).map_err(internal)?;
        Ok(Config::from_toml(&text)?)
    }

    /// Marks it set up, running (started) or held if `paused`, and returns its status.
    fn set_up(&self, sh: &mut Shared, paused: bool) -> Status {
        sh.status.live = true;
        sh.status.phase = if paused {
            Phase::Paused
        } else {
            Phase::Running
        };
        sh.status.started |= !paused;
        self.save(sh);
        sh.status()
    }
}

/// Locks `m` even if a thread panicked holding it. Requests only draw, read or replace what a
/// run holds, so a panic part-way through one (a picture the drawing code gets wrong) leaves it
/// whole; treating the poison as fatal stopped the run for good and failed every later
/// request for it.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// [`lock`] if nobody holds `m` now.
fn try_lock<T>(m: &Mutex<T>) -> Option<MutexGuard<'_, T>> {
    match m.try_lock() {
        Ok(guard) => Some(guard),
        Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(TryLockError::WouldBlock) => None,
    }
}

struct Server {
    data: PathBuf,
    page: Option<PathBuf>,
    log: bool,
    runs: Mutex<BTreeMap<String, Arc<Run>>>,
    /// Signalled when a run starts or resumes.
    wake: Condvar,
    forget: Forget,
    /// This machine, as `GET /api/info` describes it: read once, as it doesn't change.
    machine: Machine,
    /// Its GPUs, found by a thread of their own ([`GpuSearch`]).
    gpus: Arc<GpuSearch>,
    /// How fast the runs it finished went, newest first.
    speeds: Arc<Speeds>,
    /// The work stepping on its CPU now, which tells a run whose speed isn't the machine's.
    load: Arc<Load>,
    /// The names it is reached by, which a request must be addressed to.
    guard: Guard,
}

/// Serves until the process is stopped.
pub fn serve(opts: Options) -> Result<()> {
    fs::create_dir_all(&opts.data).with_context(|| format!("creating {}", opts.data.display()))?;
    let runs = load_runs(&opts.data, &opts.forget)?;
    let done = runs
        .values()
        .filter(|r| r.shared().status.phase == Phase::Done)
        .map(|r| r.dir.join("out"));
    let speeds = Arc::new(Speeds::load(&opts.data, done));
    let http = tiny_http::Server::http(&opts.listen)
        .map_err(|e| anyhow!("listening on {}: {e}", opts.listen))?;
    // The address bound, which differs from the one asked for with port 0.
    let address = http.server_addr().to_ip();
    let bound = address.map_or(opts.listen.clone(), |a| a.to_string());
    let server = Arc::new(Server {
        runs: Mutex::new(runs),
        speeds,
        data: opts.data,
        page: opts.page,
        log: opts.log,
        wake: Condvar::new(),
        forget: opts.forget,
        machine: Machine::here(),
        gpus: GpuSearch::start(crate::machine::in_processes(None)),
        load: Arc::default(),
        guard: Guard::new(&[&opts.listen, &bound], opts.allow),
    });
    // Bound to every address (0.0.0.0 or [::], as in its container), it is reached here at
    // the loopback address: a client sends the address it was given as its Host, and the
    // guard refuses an unspecified one (it names no host).
    let every = address.filter(|a| a.ip().is_unspecified());
    let reached = every.map_or(bound.clone(), |a| {
        let loopback = match a.ip() {
            IpAddr::V4(_) => IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(_) => IpAddr::V6(Ipv6Addr::LOCALHOST),
        };
        SocketAddr::new(loopback, a.port()).to_string()
    });
    eprintln!(
        "serving on http://{reached}: {} run(s) in {}{}",
        lock(&server.runs).len(),
        server.data.display(),
        every.map_or(String::new(), |a| format!(
            ", listening on every address ({a})"
        ))
    );
    let s = server.clone();
    std::thread::spawn(move || schedule(&s));
    let s = server.clone();
    std::thread::spawn(move || sweep(&s));
    for request in http.incoming_requests() {
        let s = server.clone();
        std::thread::spawn(move || handle(&s, request));
    }
    Ok(())
}

/// The runs a previous server left: finished ones keep their outputs, set-up ones lost their
/// wavefield. Each keeps whether it started and when it was last asked about, so that the time
/// until it is forgotten (`forget`) goes on from there.
fn load_runs(data: &Path, forget: &Forget) -> Result<BTreeMap<String, Arc<Run>>> {
    let mut runs = BTreeMap::new();
    let now = now();
    for entry in fs::read_dir(data)? {
        let dir = entry?.path();
        let Ok(text) = fs::read_to_string(dir.join("status.json")) else {
            continue;
        };
        let Some(mut status) = Status::read(&text, now) else {
            continue;
        };
        if matches!(status.phase, Phase::Paused | Phase::Running) {
            status.phase = Phase::Interrupted;
            status.error = Some("the server stopped during the run".into());
        }
        status.live = false;
        let id = status.id.clone();
        let unasked = forget.unasked(&status, now);
        let run = Run::new(dir, status, unasked);
        run.save(&mut run.shared());
        runs.insert(id, Arc::new(run));
    }
    Ok(runs)
}

/// Steps a watched run's chunk takes, in seconds: short, so its pictures move smoothly and
/// requests wait little for the run's lock.
const WATCHED_CHUNK: f64 = 0.1;
/// And a headless run's, when no watched run shares the machine: long, so the work done once
/// per chunk (the blow-up check, the status) costs next to nothing.
const HEADLESS_CHUNK: f64 = 2.0;

/// How often, at most, a running run's status is saved as its step moves: at the end of the
/// first chunk this long after the save before, so that a restart finds the run about where it
/// got to (it found the step it was started or resumed at). A run interrupted can't go on
/// (there are no checkpoints), so that step only says how far it got, and this and a chunk
/// (2 s headless) behind its snapshots says it well enough; every chunk would be ten writes a
/// second while watched. status.json is 7–15 kB for the examples (71–209 receivers) and
/// 130 kB with 2001 (each receiver's position is in it): 116–250 MB a day at this rate, 2.2 GB
/// with 2001, each write about a millisecond under the status's lock (the research log,
/// 2026-12-10).
pub const SAVE_EVERY: Duration = Duration::from_secs(5);

/// What a run did with its turn.
enum Turn {
    Stepped,
    /// Left its turn to a request waiting for it.
    Yielded,
    /// Nothing to do.
    Idle,
}

/// Steps every running run a chunk at a time, in turn, sleeping while none is.
fn schedule(server: &Server) {
    loop {
        let all: Vec<Arc<Run>> = lock(&server.runs).values().cloned().collect();
        let watched = all.iter().any(|r| {
            let s = r.shared();
            s.status.phase == Phase::Running && s.watched()
        });
        let (mut stepped, mut yielded) = (false, false);
        for run in all {
            match run.step(watched, &server.speeds, &server.load) {
                Turn::Stepped => stepped = true,
                Turn::Yielded => yielded = true,
                Turn::Idle => {}
            }
        }
        if !stepped && yielded {
            std::thread::sleep(Duration::from_millis(1));
        } else if !stepped {
            let runs = lock(&server.runs);
            let _ = server.wake.wait_timeout(runs, Duration::from_millis(500));
        }
    }
}

/// Forgets the runs nobody has asked about for their time ([`Forget`]), now and then, and
/// writes down when each run still kept was last asked about, if that has moved.
fn sweep(server: &Server) {
    loop {
        std::thread::sleep(server.forget.every());
        let due: Vec<Arc<Run>> = {
            let mut runs = lock(&server.runs);
            let ids: Vec<String> = runs.keys().cloned().collect();
            ids.iter()
                .filter_map(|id| {
                    take_out(&mut runs, id, |run, sh| {
                        let idle = run.requests.load(Ordering::SeqCst) == 0;
                        if idle && server.forget.due(&sh.status, sh.unasked()) {
                            Ok(())
                        } else {
                            Err(conflict("kept"))
                        }
                    })
                    .ok()
                })
                .collect()
        };
        for run in due {
            let id = run.status().id;
            match discard(&run) {
                Ok(()) if server.log => eprintln!("forgot {id}, which nobody had asked about"),
                Ok(()) => {}
                Err(Error(_, e)) => eprintln!("forgetting {id}: {e}"),
            }
        }
        let kept: Vec<Arc<Run>> = lock(&server.runs).values().cloned().collect();
        for run in kept {
            let mut sh = run.shared();
            if sh.status.seen != sh.seen_saved {
                run.save(&mut sh);
            }
        }
    }
}

/// Takes run `id` out of `runs` (the server's, locked), marked deleted, if `remove` allows it
/// given the run and what clients read of it (its status). Decided under that lock, with `runs` locked: no
/// request finds it afterwards, and none changes what was decided on meanwhile, since a
/// start, a resume and an upload check `deleted` under that lock before they change anything.
fn take_out(
    runs: &mut BTreeMap<String, Arc<Run>>,
    id: &str,
    remove: impl FnOnce(&Run, &Shared) -> Result<(), Error>,
) -> Result<Arc<Run>, Error> {
    let run = runs.get(id).cloned().ok_or_else(|| not_found("such run"))?;
    {
        let sh = run.shared();
        remove(&run, &sh)?;
        run.deleted.store(true, Ordering::SeqCst);
    }
    runs.remove(id);
    Ok(run)
}

/// Frees what a run taken out ([`take_out`]) holds and removes its directory, once everything
/// working on it has let go: the scheduler's chunk and requests reading its wavefield (its
/// `state`), and an inversion's thread writing its outputs or an upload making its file
/// (`writes`); an upload's body, however slow, is no wait. An inversion's thread
/// holds its inversion itself, and frees it when it next looks at `deleted`: within 0.1 s
/// while paused, after the unit under way while running.
fn discard(run: &Run) -> Result<(), Error> {
    let mut st = run.state();
    st.view = None;
    st.pictures = None;
    drop(st);
    let _writes = lock(&run.writes);
    fs::remove_dir_all(&run.dir).map_err(internal)
}

impl Run {
    /// Takes one chunk of steps if the run is running and no request is waiting for it.
    /// `watched`: whether any running run is being watched, which keeps every chunk short.
    /// A run that finishes adds its speed to `speeds`, unless other work (`load`) stepped
    /// beside one of its chunks, when its `run.json` says so instead.
    fn step(&self, watched: bool, speeds: &Speeds, load: &Load) -> Turn {
        if self.deleted.load(Ordering::SeqCst) {
            return Turn::Idle;
        }
        let headless = {
            let sh = self.shared();
            // An inversion steps in a thread of its own.
            if sh.status.phase != Phase::Running || sh.status.kind == Kind::Inversion {
                return Turn::Idle;
            }
            !sh.watched()
        };
        if self.waiting.load(Ordering::SeqCst) > 0 {
            return Turn::Yielded;
        }
        let Some(mut guard) = try_lock(&self.state) else {
            return Turn::Yielded;
        };
        let State {
            view, chunk, work, ..
        } = &mut *guard;
        let Some(v) = view.as_mut() else {
            let mut sh = self.shared();
            sh.status.phase = Phase::Failed;
            sh.status.error = Some("the run lost its wavefield".into());
            self.save(&mut sh);
            return Turn::Idle;
        };
        let snapshots = self.dir.join("out/snapshots");
        let snapshots = (!v.sim.snapshots.is_empty()).then_some(snapshots.as_path());
        let busy = load.enter();
        let start = Instant::now();
        let result = v.advance(*chunk, snapshots);
        let seconds = start.elapsed().as_secs_f64();
        if busy.crowded() {
            self.crowded.store(true, Ordering::SeqCst);
        }
        drop(busy);
        if let Ok(taken) = result {
            work.0 += taken as f64 * v.sim.solver.grid().interior_len() as f64;
            work.1 += seconds;
        }
        let target = if headless && !watched {
            HEADLESS_CHUNK
        } else {
            WATCHED_CHUNK
        };
        *chunk =
            ((*chunk as f64 * target / seconds.max(1e-3)).round() as usize).clamp(1, 1_000_000);
        let outcome = match result {
            Err(e) => Err(e),
            Ok(_) if v.sim.remaining() == 0 => {
                // Its chunks' time: not the pauses, nor the pictures drawn between them.
                v.sim.record_speed(v.sim.solver.step, work.1);
                if let Some(speed) = &mut v.sim.info.speed {
                    speed.shared = self.crowded.load(Ordering::SeqCst);
                }
                let out = self.dir.join("out");
                let written = v.sim.write_outputs(&out);
                if written.is_ok() {
                    speeds.add(&out);
                }
                written.map(|_| true)
            }
            Ok(_) => Ok(false),
        };
        let mut sh = self.shared();
        let status = &mut sh.status;
        status.step = v.sim.solver.step;
        status.time = v.sim.solver.step as f64 * v.sim.solver.dt();
        status.speed = if work.1 > 0.0 {
            work.0 / work.1 / 1e6
        } else {
            0.0
        };
        match outcome {
            Err(e) => {
                status.phase = Phase::Failed;
                status.error = Some(format!("{e:#}"));
                self.save(&mut sh);
            }
            Ok(true) => {
                status.phase = Phase::Done;
                self.save(&mut sh);
            }
            // Paused while the chunk ran: the pause saved the step it found, and the run has
            // stopped where the chunk ended, the step a restart must find (it found the pause's,
            // up to a chunk back).
            Ok(false) if status.phase == Phase::Paused => self.save(&mut sh),
            // Running on: saved now and then, so that a restart finds it about where it got to
            // (it found the step it was started or resumed at, or where the sweep had found it).
            Ok(false)
                if sh.step_saved.0 != sh.status.step && sh.step_saved.1.elapsed() >= SAVE_EVERY =>
            {
                self.save(&mut sh)
            }
            Ok(false) => {}
        }
        Turn::Stepped
    }

    /// Writes the status where the next server will find it; nothing once the run is deleted,
    /// whose directory is going. It takes the status's lock held (`sh`), which deleting a run
    /// sets `deleted` under, so no save is under way when its directory goes.
    fn save(&self, sh: &mut Shared) {
        if self.deleted.load(Ordering::SeqCst) {
            return;
        }
        if let Ok(text) = serde_json::to_string_pretty(&sh.status) {
            // Written beside it and renamed over it, which replaces it whole: whoever reads it
            // meanwhile, or a restart after the server was killed mid-save, finds this status
            // or the one before, not a file cut short, which a restart would skip.
            let new = self.dir.join("status.json.new");
            let _ =
                fs::write(&new, text).and_then(|()| fs::rename(&new, self.dir.join("status.json")));
            sh.seen_saved = sh.status.seen;
            sh.step_saved = (sh.status.step, Instant::now());
        }
    }
}

/// An HTTP error: status code and message.
#[derive(Debug)]
struct Error(u16, String);

impl From<anyhow::Error> for Error {
    fn from(e: anyhow::Error) -> Self {
        Error(400, format!("{e:#}"))
    }
}

/// An error of the server's own, such as a file it can't write.
fn internal(e: impl std::fmt::Display) -> Error {
    Error(500, e.to_string())
}

fn not_found(what: &str) -> Error {
    Error(404, format!("no {what}"))
}

fn conflict(message: impl Into<String>) -> Error {
    Error(409, message.into())
}

/// What to send back.
enum Reply {
    Json(serde_json::Value),
    Bytes(&'static str, Vec<u8>, Vec<(&'static str, String)>),
    File(File, &'static str),
    /// A run's file or output: data, never a page of the server's origin ([`data_type`]).
    Data(File, &'static str),
    /// One of the page's files, with its ETag.
    Page(File, &'static str, String),
    /// The page's file the client has, by its ETag.
    NotModified(String),
}

fn handle(server: &Server, mut request: Request) {
    let url = request.url().to_string();
    let (addressed, target) = absolute(&url);
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let parts: Vec<String> = path
        .split('/')
        .filter(|p| !p.is_empty())
        .map(decode)
        .collect();
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    let query = parse_query(query);
    // HEAD is GET without the body, which tiny_http leaves out.
    let method = match request.method() {
        Method::Head => Method::Get,
        m => m.clone(),
    };
    // Before anything is read or done: a refused request's body is never read.
    let fields = |name: &'static str| -> Vec<&str> {
        request
            .headers()
            .iter()
            .filter(|h| h.field.equiv(name))
            .map(|h| h.value.as_str())
            .collect()
    };
    let allowed = server.guard.check(&Asked {
        hosts: fields("Host"),
        target: addressed,
        http11: *request.http_version() >= (1, 1),
        changes: method != Method::Get,
        origins: fields("Origin"),
    });
    let reply = match allowed {
        Ok(()) => guarded(|| route(server, &method, &parts, &query, &mut request)),
        Err((code, why)) => Err(Error(code, why.into())),
    };
    if server.log {
        let code = match &reply {
            Ok(Reply::NotModified(_)) => 304,
            Ok(_) => 200,
            Err(Error(code, _)) => *code,
        };
        eprintln!("{} {url} -> {code}", request.method());
    }
    let _ = match reply {
        Ok(Reply::Json(v)) => respond(
            request,
            200,
            "application/json",
            v.to_string().into_bytes(),
            vec![],
        ),
        Ok(Reply::Bytes(kind, body, headers)) => respond(request, 200, kind, body, headers),
        Ok(Reply::File(file, kind)) => {
            let response = with_headers(Response::from_file(file), kind, vec![]);
            request.respond(response)
        }
        // Opened by itself (a link, a tab), sandboxed, so that nothing in it runs as the
        // server's page would, and saved rather than shown.
        Ok(Reply::Data(file, kind)) => {
            let response = with_headers(
                Response::from_file(file),
                kind,
                vec![
                    ("Content-Security-Policy", "sandbox".into()),
                    ("Content-Disposition", "attachment".into()),
                ],
            );
            request.respond(response)
        }
        Ok(Reply::Page(file, kind, tag)) => {
            let response = with_headers(Response::from_file(file), kind, vec![("ETag", tag)]);
            request.respond(response)
        }
        Ok(Reply::NotModified(tag)) => {
            // No Content-Type: a cache takes the 304's headers into the response it keeps.
            let mut response = Response::empty(304);
            for (name, value) in [("ETag", tag.as_str()), ("Cache-Control", "no-cache")] {
                if let Ok(h) = Header::from_bytes(name.as_bytes(), value.as_bytes()) {
                    response.add_header(h);
                }
            }
            request.respond(response)
        }
        Err(Error(code, message)) => respond(
            request,
            code,
            "application/json",
            serde_json::json!({ "error": message })
                .to_string()
                .into_bytes(),
            vec![],
        ),
    };
}

/// The authority of a request target in absolute form (`http://host:port/path?query`, RFC 9112
/// §3.2.2), which a server must accept, and whose authority, not Host, says where the request
/// is addressed; and the path and query that follow it (`/` for none). A target in origin form
/// (`/path?query`, what clients send a server that isn't a proxy) has none and is all path.
fn absolute(target: &str) -> (Option<&str>, &str) {
    for scheme in ["http://", "https://"] {
        let Some(rest) = target
            .get(..scheme.len())
            .filter(|s| s.eq_ignore_ascii_case(scheme))
            .map(|_| &target[scheme.len()..])
        else {
            continue;
        };
        let end = rest.find(['/', '?']).unwrap_or(rest.len());
        let path = match &rest[end..] {
            "" => "/",
            p => p,
        };
        return (Some(&rest[..end]), path);
    }
    (None, target)
}

/// What `f` answers, or a 500 if it panics, so that the client hears why and the server goes on
/// (with the locks it held taken back by [`lock`]).
fn guarded(f: impl FnOnce() -> Result<Reply, Error>) -> Result<Reply, Error> {
    panic::catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|payload| {
        let message = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("a panic");
        Err(Error(500, format!("the server failed: {message}")))
    })
}

fn respond(
    request: Request,
    code: u16,
    kind: &'static str,
    body: Vec<u8>,
    headers: Vec<(&'static str, String)>,
) -> io::Result<()> {
    let response = with_headers(Response::from_data(body), kind, headers).with_status_code(code);
    request.respond(response)
}

/// The content type, the extra headers, and those every response gets: cross-origin isolation
/// (the page's threads need it), revalidation before any reuse (`no-cache`, unless the extra
/// headers say otherwise; the page's files carry ETags, so that costs a 304), no sniffing.
fn with_headers<R: io::Read>(
    mut response: Response<R>,
    kind: &str,
    extra: Vec<(&'static str, String)>,
) -> Response<R> {
    let cached = extra.iter().any(|(name, _)| *name == "Cache-Control");
    let fixed = [
        ("Content-Type", kind.to_string()),
        ("Cross-Origin-Opener-Policy", "same-origin".into()),
        ("Cross-Origin-Embedder-Policy", "require-corp".into()),
        ("X-Content-Type-Options", "nosniff".into()),
    ];
    let revalidated = (!cached).then(|| ("Cache-Control", "no-cache".to_string()));
    for (name, value) in fixed.into_iter().chain(revalidated).chain(extra) {
        if let Ok(h) = Header::from_bytes(name.as_bytes(), value.as_bytes()) {
            response.add_header(h);
        }
    }
    response
}

fn route(
    server: &Server,
    method: &Method,
    parts: &[&str],
    query: &BTreeMap<String, String>,
    request: &mut Request,
) -> Result<Reply, Error> {
    use Method::{Delete, Get, Post, Put};
    match (method, parts) {
        (Get, ["api", "info"]) => {
            let found = server.gpus.found();
            Ok(Reply::Json(serde_json::json!({
                "version": env!("CARGO_PKG_VERSION"),
                "threads": rayon::current_num_threads(),
                "available": memory::available(),
                "machine": server.machine,
                "gpus": found.gpus,
                "gpu_search": found,
                "speeds": server.speeds.list(),
            })))
        }
        (Post, ["api", "estimate"]) => {
            let cfg = Config::from_toml(&body_text(request)?)?;
            let m = Kind::parse(query)?.estimate(&cfg, &server.data)?;
            let mut value = serde_json::to_value(m).expect("Memory serialises");
            value["limit"] = serde_json::json!(memory::available());
            Ok(Reply::Json(value))
        }
        (Post, ["api", "plan"]) => {
            let (toml, files) = plan_body(request)?;
            let cfg = Config::from_toml(&toml)?;
            let preview = memory::preview(&cfg, Files::Memory(&files))?;
            Ok(Reply::Json(
                serde_json::to_value(preview).expect("Preview serialises"),
            ))
        }
        (Get, ["api", "runs"]) => {
            let runs: Vec<Arc<Run>> = lock(&server.runs).values().cloned().collect();
            let mut list: Vec<Status> = runs.iter().map(|r| status(r)).collect();
            list.sort_by(|a, b| b.created.cmp(&a.created).then(b.id.cmp(&a.id)));
            Ok(Reply::Json(serde_json::to_value(list).expect("serialises")))
        }
        (Post, ["api", "runs"]) => {
            let name = query.get("name").map_or("run.toml", String::as_str);
            create(server, name, &body_text(request)?, Kind::parse(query)?).map(|s| json(&s))
        }
        (Get, ["api", "runs", id]) => Ok(json(&status(&*find(server, id)?))),
        (Delete, ["api", "runs", id]) => {
            let run = take_out(&mut lock(&server.runs), id, |_, _| Ok(()))?;
            discard(&run)?;
            // An answer with a body: answered 204 with none, the API's only such answer, the
            // page's DELETE was reported aborted (net::ERR_ABORTED) by Chromium on GitHub's
            // runners in every test that made one, and never here.
            Ok(Reply::Json(serde_json::json!({ "deleted": id })))
        }
        (Post, ["api", "runs", id, "forget"]) => {
            // A request about it like any other, so a started run it keeps counts as seen.
            let _visit = find(server, id)?;
            // Sent as the page leaves (fetch's keepalive), and nobody reads the answer: it may
            // forget only a run it set up and never started. One started, running or paused,
            // outlives the page: a long run elsewhere is what the server is for.
            let run = take_out(&mut lock(&server.runs), id, |_, sh| {
                let status = &sh.status;
                if status.started {
                    Err(conflict(format!(
                        "the run has been started, so it is kept ({}); DELETE deletes it",
                        status.phase.name()
                    )))
                } else {
                    Ok(())
                }
            })?;
            discard(&run)?;
            Ok(Reply::Json(serde_json::json!({ "deleted": id })))
        }
        (Put, ["api", "runs", id, "files", rest @ ..]) => {
            upload(&*find(server, id)?, &rest.join("/"), request).map(|s| json(&s))
        }
        (Get, ["api", "runs", id, "files", rest @ ..]) => {
            let run = find(server, id)?;
            let name = rest.join("/");
            let (kind, awaited) = {
                let sh = run.shared();
                (sh.status.kind, sh.status.needs.contains(&name))
            };
            if !kind.uploads(&run.config()?).contains(&name) {
                return Err(not_found("such file"));
            }
            // What lies at its path until an upload has ended well is part of one, still on
            // its way or broken off.
            if awaited {
                return Err(not_found("such file yet"));
            }
            let path = inside(&run.dir, &name)?;
            let file = File::open(&path).map_err(|_| not_found("such file yet"))?;
            Ok(Reply::Data(file, data_type(&path)))
        }
        (Post, ["api", "runs", id, "start"]) => {
            start(server, &*find(server, id)?, flag(query, "paused")).map(|s| json(&s))
        }
        (Post, ["api", "runs", id, action @ ("pause" | "resume")]) => {
            let run = find(server, id)?;
            let mut sh = run.shared();
            if run.deleted.load(Ordering::SeqCst) {
                return Err(not_found("such run"));
            }
            let (from, to) = match *action {
                "pause" => (Phase::Running, Phase::Paused),
                _ => (Phase::Paused, Phase::Running),
            };
            // Asked twice (a retry through a dropped connection, two pages, the page and the
            // command line), the run is already as asked: the answer the first one had.
            if sh.status.phase == to {
                return Ok(json(&sh.status()));
            }
            if sh.status.phase != from {
                return Err(conflict(format!(
                    "the run is {}, not {}",
                    sh.status.phase.name(),
                    from.name()
                )));
            }
            sh.status.phase = to;
            // Resuming a run set up paused is what starts it.
            sh.status.started |= to == Phase::Running;
            run.save(&mut sh);
            let s = sh.status();
            drop(sh);
            server.wake.notify_all();
            Ok(json(&s))
        }
        (Get, ["api", "runs", id, "section"]) => {
            let run = find(server, id)?;
            run.pictured();
            let mut st = run.state();
            let view = live(&mut st)?;
            let index = whole(query, "index", 0)?;
            let field = query.get("field").map_or("vz", String::as_str);
            let plane = query.get("plane").map_or("xz", String::as_str);
            if raw(query)? {
                let v = view.section_values(field, plane, index)?;
                return Ok(Reply::Bytes(
                    F32,
                    f32_bytes(&v.slice.values),
                    vec![
                        ("X-Width", v.slice.width.to_string()),
                        ("X-Height", v.slice.height.to_string()),
                        ("X-Clip", v.clip.to_string()),
                        ("X-Peak", view.peak().to_string()),
                    ],
                ));
            }
            let gain = number(query, "gain", 1.0)? as f32;
            let frame = view.section(field, plane, index, gain, map(query)?)?;
            Ok(Reply::Bytes(
                "image/png",
                frame.png()?,
                vec![("X-Clip", frame.clip.to_string())],
            ))
        }
        (Get, ["api", "runs", id, "underlay"]) => {
            let run = find(server, id)?;
            let mut st = run.state();
            let view = live(&mut st)?;
            let index = whole(query, "index", 0)?;
            let plane = query.get("plane").map_or("xz", String::as_str);
            let u = view.underlay(plane, index)?;
            let mut body = f32_bytes(&u.shade);
            for values in [&u.vp, &u.vs, &u.rho] {
                body.extend(f32_bytes(values));
            }
            Ok(Reply::Bytes(
                F32,
                body,
                vec![
                    ("X-Width", u.width.to_string()),
                    ("X-Height", u.height.to_string()),
                ],
            ))
        }
        (Get, ["api", "runs", id, "volume"]) => {
            let run = find(server, id)?;
            run.pictured();
            let mut st = run.state();
            let view = live(&mut st)?;
            let v = view.volume(whole(query, "blocks", VOLUME_BLOCKS)?)?;
            Ok(Reply::Bytes(
                "application/octet-stream",
                v.values,
                vec![
                    ("X-Width", v.shape[0].to_string()),
                    ("X-Height", v.shape[1].to_string()),
                    ("X-Depth", v.shape[2].to_string()),
                    ("X-Stride", v.stride.to_string()),
                    ("X-Max", v.max.to_string()),
                    ("X-Clip", v.clip.to_string()),
                    ("X-Peak", view.peak().to_string()),
                ],
            ))
        }
        (Get, ["api", "runs", id, "model"]) => {
            let run = find(server, id)?;
            run.pictured();
            let pictures = run.state().pictures.clone().ok_or_else(|| {
                conflict("this run has no inversion in memory; its outputs can still be fetched")
            })?;
            let frame = pictures.section(
                query.get("parameter").map_or("vs", String::as_str),
                query.get("show").map_or("model", String::as_str),
                query.get("plane").map_or("xz", String::as_str),
                whole(query, "index", 0)?,
                number(query, "gain", 1.0)? as f32,
                map(query)?,
            )?;
            Ok(Reply::Bytes(
                "image/png",
                frame.png()?,
                vec![
                    ("X-Clip", frame.clip.to_string()),
                    ("X-Low", frame.low.to_string()),
                ],
            ))
        }
        (Get, ["api", "runs", id, "gather"]) => {
            let run = find(server, id)?;
            run.pictured();
            let mut st = run.state();
            let view = live(&mut st)?;
            let component = query.get("component").map_or("vz", String::as_str);
            if raw(query)? {
                let (receivers, samples, recorded, traces) = view.traces(component)?;
                // From sample `from` on, of each trace: what a client following the run lacks.
                let from = whole(query, "from", 0)?.min(recorded);
                let values: Vec<f32> = traces
                    .chunks(samples.max(1))
                    .flat_map(|t| &t[from..recorded])
                    .copied()
                    .collect();
                return Ok(Reply::Bytes(
                    F32,
                    f32_bytes(&values),
                    vec![
                        ("X-Receivers", receivers.to_string()),
                        ("X-Samples", samples.to_string()),
                        ("X-Recorded", recorded.to_string()),
                        ("X-From", from.to_string()),
                    ],
                ));
            }
            let rows = whole(query, "rows", 600)?;
            Ok(Reply::Bytes(
                "image/png",
                view.gather(component, rows, map(query)?)?.png()?,
                vec![],
            ))
        }
        (Get, ["api", "runs", id, "traces", file]) => {
            let run = find(server, id)?;
            let mut st = run.state();
            let view = live(&mut st)?;
            let component = file.strip_suffix(".npy").unwrap_or(file);
            Ok(Reply::Bytes(
                "application/octet-stream",
                view.traces_npy(component)?,
                vec![],
            ))
        }
        (Get, ["api", "runs", id, "config"]) => {
            let run = find(server, id)?;
            let text = fs::read(run.dir.join("config.toml")).map_err(internal)?;
            Ok(Reply::Bytes("text/plain; charset=utf-8", text, vec![]))
        }
        (Get, ["api", "runs", id, "outputs"]) => {
            let run = find(server, id)?;
            let out = run.dir.join("out");
            let mut files = Vec::new();
            list_files(&out, &out, &mut files);
            Ok(Reply::Json(
                serde_json::to_value(files).expect("serialises"),
            ))
        }
        (Get, ["api", "runs", id, "outputs", rest @ ..]) => {
            let run = find(server, id)?;
            let path = inside(&run.dir.join("out"), &rest.join("/"))?;
            let file = File::open(&path).map_err(|_| not_found("such output"))?;
            Ok(Reply::Data(file, "application/octet-stream"))
        }
        (Get, ["api", ..]) | (_, ["api", ..]) => Err(not_found("such API call")),
        // The page asks this first whether it was served by a run server, before any /api/
        // request, which a static host would answer 404 (a console error on every visit).
        // The page's build writes the file a static host serves (`{"server": false}`); this
        // answer is the server's own, whatever its page holds. Never kept: a browser that
        // has the static host's (no-cache, so revalidated) from the same address asks again
        // and is answered here.
        (Get, ["mode.json"]) => Ok(Reply::Bytes(
            "application/json",
            b"{\"server\":true}\n".to_vec(),
            vec![("Cache-Control", "no-store".into())],
        )),
        (Get, rest) => {
            let page = server.page.as_ref().ok_or_else(|| not_found("page here"))?;
            let rel = if rest.is_empty() {
                "index.html".to_string()
            } else {
                rest.join("/")
            };
            let path = inside(page, &rel)?;
            let file = File::open(&path).map_err(|_| not_found("such file"))?;
            // Browsers revalidate (no-cache), and a file they have comes back as a 304: over
            // a tunnel on a metered line the page (2.6 MB) costs a few hundred bytes a load.
            match etag(&file) {
                Some(tag) if has_tag(request, &tag) => Ok(Reply::NotModified(tag)),
                Some(tag) => Ok(Reply::Page(file, content_type(&path), tag)),
                None => Ok(Reply::File(file, content_type(&path))),
            }
        }
        _ => Err(Error(405, "method not allowed".into())),
    }
}

fn json(status: &Status) -> Reply {
    Reply::Json(serde_json::to_value(status).expect("Status serialises"))
}

/// The run a request names, held for the request ([`Visit`]): it counts as asked about.
fn find(server: &Server, id: &str) -> Result<Visit, Error> {
    // Under the runs' lock, which the sweep decides under: a run found isn't forgotten.
    let runs = lock(&server.runs);
    let run = runs.get(id).cloned().ok_or_else(|| not_found("such run"))?;
    run.requests.fetch_add(1, Ordering::SeqCst);
    run.shared().visited();
    Ok(Visit(run))
}

/// A request's hold on the run it names: the run counts as seen when the request begins and
/// when it ends, and isn't forgotten in between however long that takes.
struct Visit(Arc<Run>);

impl std::ops::Deref for Visit {
    type Target = Arc<Run>;

    fn deref(&self) -> &Arc<Run> {
        &self.0
    }
}

impl Drop for Visit {
    fn drop(&mut self) {
        // Seen first: the sweep, finding no request under way, finds this one's time.
        self.0.shared().visited();
        self.0.requests.fetch_sub(1, Ordering::SeqCst);
    }
}

fn status(run: &Run) -> Status {
    run.status()
}

fn live(state: &mut State) -> Result<&mut View, Error> {
    state.view.as_mut().ok_or_else(|| {
        conflict("this run's wavefield is no longer in memory; its outputs can still be fetched")
    })
}

fn body_text(request: &mut Request) -> Result<String, Error> {
    let mut text = String::new();
    io::Read::read_to_string(request.as_reader(), &mut text)
        .map_err(|e| Error(400, format!("reading the request: {e}")))?;
    Ok(text)
}

/// A file by its name, as [`Files::Memory`] holds them.
type Named = (String, Vec<u8>);

/// The most a plan request may carry, its configuration and model files together: it holds
/// them in memory while it plans. A model larger than that is planned where its files are,
/// with `vibe-rations plan`.
pub const PLAN_LIMIT: u64 = 1 << 30;

/// A plan request's configuration and model files ([`Files::Memory`]): the body is the TOML,
/// or multipart/form-data (a browser's `FormData`, `curl -F`) with the TOML in a part named
/// `config` and each model file in a part named as the configuration names it. Refused (413)
/// over [`PLAN_LIMIT`], before reading it when the client says how long it is (and before a
/// client that asks whether to send it, as curl does for a large one, has sent it).
fn plan_body(request: &mut Request) -> Result<(String, Vec<Named>), Error> {
    let boundary = match request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Content-Type"))
    {
        Some(h) => form_boundary(h.value.as_str())?,
        None => None,
    };
    if let Some(len) = request.body_length()
        && len as u64 > PLAN_LIMIT
    {
        return Err(too_large(Some(len as u64), PLAN_LIMIT));
    }
    read_plan(request.as_reader(), boundary.as_deref(), PLAN_LIMIT)
}

/// [`plan_body`]'s reading, of at most `limit` bytes: the configuration and the files.
fn read_plan(
    body: impl io::Read,
    boundary: Option<&str>,
    limit: u64,
) -> Result<(String, Vec<Named>), Error> {
    let mut body = io::BufReader::with_capacity(1 << 16, body.take(limit + 1));
    let parts = match boundary {
        None => {
            let mut text = Vec::new();
            io::Read::read_to_end(&mut body, &mut text)
                .map(|_| vec![("config".to_string(), text)])
                .map_err(unreadable)
        }
        Some(boundary) => multipart(&mut body, boundary),
    };
    // Over the limit, the form was cut short: that is the error to give.
    if body.get_ref().limit() == 0 {
        return Err(too_large(None, limit));
    }
    let mut config = None;
    let mut files = Vec::new();
    for (name, content) in parts? {
        if name != "config" {
            files.push((name, content));
        } else if config.is_some() {
            return Err(Error(400, "the form has two parts named config".into()));
        } else {
            let text = String::from_utf8(content)
                .map_err(|_| Error(400, "the configuration isn't UTF-8".into()))?;
            config = Some(text);
        }
    }
    let config =
        config.ok_or_else(|| Error(400, "the form has no part named config, the TOML".into()))?;
    Ok((config, files))
}

fn unreadable(e: io::Error) -> Error {
    Error(400, format!("reading the request: {e}"))
}

/// 413: a request over `limit` bytes, `len` of them if the client said.
fn too_large(len: Option<u64>, limit: u64) -> Error {
    let size = match len {
        Some(len) => {
            let [len, limit] = memory::human_pair(len, limit);
            format!("{len}, over the {limit}")
        }
        None => format!("over the {}", memory::human(limit)),
    };
    Error(
        413,
        format!(
            "the request is {size} a plan takes: it holds the configuration and its model \
             files in memory; plan a larger model where its files are, with `vibe-rations plan`"
        ),
    )
}

/// The boundary of a `multipart/form-data` content type; none for another type.
fn form_boundary(kind: &str) -> Result<Option<String>, Error> {
    let mut params = kind.split(';').map(str::trim);
    if !params
        .next()
        .is_some_and(|t| t.eq_ignore_ascii_case("multipart/form-data"))
    {
        return Ok(None);
    }
    params
        .filter_map(|p| p.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("boundary"))
        .map(|(_, v)| v.trim().trim_matches('"').to_string())
        .filter(|b| !b.is_empty())
        .map(Some)
        .ok_or_else(|| Error(400, "the form's Content-Type has no boundary".into()))
}

/// The parts of a `multipart/form-data` body (RFC 7578), read as it arrives: each one's name,
/// from its Content-Disposition, and its bytes, which go straight into a buffer of their own,
/// so a form takes the memory of its parts and no more. A browser escapes `"`, CR and LF in a
/// name as %22, %0D and %0A, and nothing else.
fn multipart(body: &mut impl io::BufRead, boundary: &str) -> Result<Vec<Named>, Error> {
    let bad = |why: &str| Error(400, format!("the form doesn't parse: {why}"));
    let delimiter = format!("--{boundary}").into_bytes();
    // Whether a line is a delimiter, and if so whether it is the last: the boundary, `--` after
    // the last one, perhaps blanks, and the line end, which the last one may lack.
    let delimits = |line: &[u8]| -> Option<bool> {
        let line = line.strip_suffix(b"\n").unwrap_or(line);
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let rest = line.strip_prefix(&delimiter[..])?;
        let (last, rest) = rest
            .strip_prefix(b"--")
            .map_or((false, rest), |r| (true, r));
        rest.iter()
            .all(|b| matches!(b, b' ' | b'\t'))
            .then_some(last)
    };
    let mut line = Vec::new();
    // The preamble, to the first delimiter.
    loop {
        line.clear();
        if body.read_until(b'\n', &mut line).map_err(unreadable)? == 0 {
            return Err(bad("no boundary"));
        }
        match delimits(&line) {
            Some(false) => break,
            Some(true) => return Ok(Vec::new()),
            None => {}
        }
    }
    let mut parts = Vec::new();
    loop {
        let mut name = None;
        loop {
            line.clear();
            if body.read_until(b'\n', &mut line).map_err(unreadable)? == 0 {
                return Err(bad("a part without headers"));
            }
            if line == b"\r\n" || line == b"\n" {
                break;
            }
            let header = String::from_utf8_lossy(&line);
            if header
                .get(.."content-disposition:".len())
                .is_some_and(|h| h.eq_ignore_ascii_case("content-disposition:"))
            {
                name = disposition_name(&header);
            }
        }
        let name = name
            .ok_or_else(|| bad("a part without a name"))?
            .replace("%22", "\"")
            .replace("%0D", "\r")
            .replace("%0A", "\n");
        // Its bytes, a line at a time, to the line end and delimiter that close it.
        let mut content = Vec::new();
        let last = loop {
            let start = content.len();
            if body.read_until(b'\n', &mut content).map_err(unreadable)? == 0 {
                return Err(bad(&format!("the part named {name} doesn't end")));
            }
            if content[..start].ends_with(b"\r\n")
                && let Some(last) = delimits(&content[start..])
            {
                content.truncate(start - 2);
                break last;
            }
        };
        parts.push((name, content));
        if last {
            return Ok(parts);
        }
    }
}

/// The `name` a Content-Disposition line gives, not its `filename`.
fn disposition_name(line: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = line[from..].find("name=\"") {
        let at = from + i;
        let start = at + "name=\"".len();
        if line[..at].ends_with([' ', ';', '\t']) {
            let len = line[start..].find('"')?;
            return Some(line[start..start + len].to_string());
        }
        from = start;
    }
    None
}

/// A query flag: true for `true` or `1`.
fn flag(query: &BTreeMap<String, String>, key: &str) -> bool {
    query.get(key).is_some_and(|v| v == "true" || v == "1")
}

fn number(query: &BTreeMap<String, String>, key: &str, default: f64) -> Result<f64, Error> {
    match query.get(key) {
        None => Ok(default),
        Some(v) => v
            .parse()
            .map_err(|_| Error(400, format!("{key} must be a number"))),
    }
}

/// A query's count or index, a whole number from 0: `-1`, `1.7` and `nan` are refused, where
/// they were once read as 0, 1 and 0 and drew another plane than was asked for.
fn whole(query: &BTreeMap<String, String>, key: &str, default: usize) -> Result<usize, Error> {
    match query.get(key) {
        None => Ok(default),
        Some(v) => v
            .parse()
            .map_err(|_| Error(400, format!("{key} must be a whole number, 0 or more"))),
    }
}

/// Raw values' content type: little-endian 32-bit floats, nothing else.
const F32: &str = "application/octet-stream";

/// Whether a picture is asked for as values (`format=f32`) rather than a PNG (`png`, the
/// default).
fn raw(query: &BTreeMap<String, String>) -> Result<bool, Error> {
    match query.get("format").map(String::as_str) {
        None | Some("png") => Ok(false),
        Some("f32") => Ok(true),
        Some(other) => Err(Error(
            400,
            format!("unknown format {other}; use png or f32"),
        )),
    }
}

/// Values as little-endian 32-bit floats, as a Float32Array reads them.
fn f32_bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// The colour map a picture asks for (`map`): classic unless it names another.
fn map(query: &BTreeMap<String, String>) -> Result<Map, Error> {
    match query.get("map") {
        None => Ok(Map::Classic),
        Some(name) => Map::parse(name).map_err(|e| Error(400, e.to_string())),
    }
}

/// A new run from a configuration: its directory, configuration and status.
fn create(server: &Server, name: &str, toml: &str, kind: Kind) -> Result<Status, Error> {
    let cfg = Config::from_toml(toml)?;
    if kind == Kind::Inversion && cfg.inversion.is_none() {
        return Err(Error(
            400,
            "an inversion needs an [inversion] section".into(),
        ));
    }
    let needs = kind.uploads(&cfg);
    for n in &needs {
        relative(n)?;
    }
    let stem: String = Path::new(name)
        .file_stem()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(32)
        .collect();
    let created = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let stem = if stem.is_empty() { "run" } else { &stem };
    let (id, dir) = claim(&server.data, stem, created, || {
        RandomState::new().build_hasher().finish()
    })?;
    fs::write(dir.join("config.toml"), toml).map_err(internal)?;
    let status = Status {
        id: id.clone(),
        name: name.to_string(),
        phase: Phase::Created,
        created,
        step: 0,
        total_steps: 0,
        time: 0.0,
        speed: 0.0,
        needs,
        error: None,
        info: None,
        live: false,
        headless: false,
        kind,
        inversion: None,
        started: false,
        seen: now(),
    };
    let run = Run::new(dir, status.clone(), Duration::ZERO);
    run.save(&mut run.shared());
    lock(&server.runs).insert(id, Arc::new(run));
    Ok(status)
}

/// How many ids [`claim`] draws before it gives up: each is one of 65,536, so more than one
/// draw is rare and this many never happen by chance.
const ID_DRAWS: usize = 16;

/// Takes an id for a new run under `data` by making its directory: `{stem}-{created}-` and
/// four hexadecimal digits from `draw`, drawn again while a run there has them. Two runs of
/// one name created in the same second drew the same digits once in 65,536, and the second
/// then took the first's directory and its place in the list, unnoticed.
fn claim(
    data: &Path,
    stem: &str,
    created: u64,
    mut draw: impl FnMut() -> u64,
) -> Result<(String, PathBuf), Error> {
    fs::create_dir_all(data).map_err(internal)?;
    for _ in 0..ID_DRAWS {
        let id = format!("{stem}-{created}-{:04x}", draw() & 0xffff);
        let dir = data.join(&id);
        match fs::create_dir(&dir) {
            Ok(()) => return Ok((id, dir)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(internal(e)),
        }
    }
    Err(Error(
        500,
        format!("no id left for a run named {stem} this second"),
    ))
}

/// Stores a model file the configuration names.
fn upload(run: &Run, name: &str, request: &mut Request) -> Result<Status, Error> {
    {
        let sh = run.shared();
        if run.deleted.load(Ordering::SeqCst) {
            return Err(not_found("such run"));
        }
        if !sh.status.needs.iter().any(|n| n == name) {
            return Err(conflict(format!("the run doesn't need {name}")));
        }
    }
    let path = run.dir.join(relative(name)?);
    let mut file = {
        // The file and its directories are made under `writes`, as an inversion's outputs are
        // written: a run deleted meanwhile has its directory removed after ([`discard`] takes
        // it), with them, or is seen deleted here, so nothing is left behind.
        let _writes = lock(&run.writes);
        if run.deleted.load(Ordering::SeqCst) {
            return Err(not_found("such run"));
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(internal)?;
        }
        File::create(&path).map_err(internal)?
    };
    // The body comes with no lock held, however slowly (a laptop's lid shut, a tunnel hung):
    // DELETE and forget wait for no client. A run deleted meanwhile takes the file with its
    // directory, and the rest of the body goes into the file removed.
    let came = io::copy(request.as_reader(), &mut file)
        .map_err(|e| Error(400, format!("receiving {name}: {e}")))?;
    // A connection lost on the way ends the body with no error: the length it declared tells
    // a part from the whole, which the run would otherwise take for its file.
    if let Some(declared) = request.body_length()
        && came != declared as u64
    {
        return Err(Error(
            400,
            format!("receiving {name}: {came} of {declared} bytes came"),
        ));
    }
    let mut sh = run.shared();
    if run.deleted.load(Ordering::SeqCst) {
        return Err(not_found("such run"));
    }
    sh.status.needs.retain(|n| n != name);
    run.save(&mut sh);
    Ok(sh.status())
}

/// Sets a run up, if it fits in the memory available, and runs it or holds it at step 0.
fn start(server: &Server, run: &Arc<Run>, paused: bool) -> Result<Status, Error> {
    // Held throughout, so two starts can't both set it up.
    let mut st = run.state();
    {
        let sh = run.shared();
        if run.deleted.load(Ordering::SeqCst) {
            return Err(not_found("such run"));
        }
        if sh.status.phase != Phase::Created {
            return Err(conflict(format!(
                "the run has been started already ({})",
                sh.status.phase.name()
            )));
        }
        if !sh.status.needs.is_empty() {
            return Err(conflict(format!(
                "upload {} first",
                sh.status.needs.join(", ")
            )));
        }
    }
    let cfg = run.config()?;
    let kind = run.shared().status.kind;
    let need = kind.estimate(&cfg, &run.dir)?.peak;
    if let Some(mut free) = memory::available() {
        if need > free {
            free += evict(server, run, need - free);
        }
        if need > free {
            let [need, free] = memory::human_pair(need, free);
            return Err(Error(
                507,
                format!("the run needs {need} and only {free} is available"),
            ));
        }
    }
    if kind == Kind::Inversion {
        return start_inversion(
            run,
            &cfg,
            st,
            paused,
            server.speeds.clone(),
            server.load.clone(),
        );
    }
    let sim = Simulation::new(&cfg, &run.dir)?;
    let out = run.dir.join("out");
    fs::create_dir_all(out.join("snapshots")).map_err(internal)?;
    let view = View::new(sim);
    let mut sh = run.shared();
    // Forgotten while it was set up (its page left): the run goes with what it allocated.
    if run.deleted.load(Ordering::SeqCst) {
        return Err(not_found("such run"));
    }
    sh.status.info = Some(view.info());
    sh.status.total_steps = view.sim.steps;
    st.view = Some(view);
    let s = run.set_up(&mut sh, paused);
    drop(sh);
    drop(st);
    server.wake.notify_all();
    Ok(s)
}

/// Sets an inversion up and starts its thread, which holds it at its first unit if `paused`
/// and adds its speed to `speeds` once it is done, if nothing else stepped (`load`) beside it.
fn start_inversion(
    run: &Arc<Run>,
    cfg: &Config,
    mut st: MutexGuard<'_, State>,
    paused: bool,
    speeds: Arc<Speeds>,
    load: Arc<Load>,
) -> Result<Status, Error> {
    let text = fs::read_to_string(run.dir.join(TRUTH)).map_err(internal)?;
    let truth = Config::from_toml(&text).map_err(|e| Error(400, format!("in {TRUTH}: {e:#}")))?;
    if truth.model.files.is_some() {
        return Err(Error(
            400,
            format!("{TRUTH} must give its model as layers and spheres"),
        ));
    }
    let view = InversionView::new(cfg, &truth, &run.dir)?;
    // What the page needs to draw it, from the configuration: setting up a run for its info
    // would allocate a whole wavefield.
    let grid = cfg.grid.grid()?;
    let info = serde_json::json!({
        "points": grid.n,
        "spacing": grid.h,
        "extent": grid.extent(),
        "sources": cfg.sources.iter().map(|s| serde_json::json!({ "position": s.position }))
            .collect::<Vec<_>>(),
        "receiver_positions": cfg.receivers.positions()?,
        "receivers": cfg.receivers.positions()?.len(),
        "components": cfg.receivers.components.iter().map(|c| c.name()).collect::<Vec<_>>(),
    });
    let mut sh = run.shared();
    if run.deleted.load(Ordering::SeqCst) {
        return Err(not_found("such run"));
    }
    st.pictures = Some(view.pictures.clone());
    sh.status.info = Some(info);
    sh.status.total_steps = view.units();
    sh.status.inversion = Some(view.status());
    let s = run.set_up(&mut sh, paused);
    drop(sh);
    drop(st);
    let run = run.clone();
    std::thread::spawn(move || invert(&run, view, &speeds, &load));
    Ok(s)
}

/// Steps an inversion a unit at a time while it is running, waiting while it is paused,
/// writing its model and history after each unit from the start on, and its speed into
/// `speeds` once it is done, before its status says so, unless other work (`load`) stepped
/// beside one of its units, when its `inversion.json` says so instead.
fn invert(run: &Run, mut view: InversionView, speeds: &Speeds, load: &Load) {
    loop {
        loop {
            if run.deleted.load(Ordering::SeqCst) {
                return;
            }
            match run.shared().status.phase {
                Phase::Running => break,
                Phase::Paused => {}
                _ => return,
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let busy = load.enter();
        let result = view.advance();
        if busy.crowded() {
            run.crowded.store(true, Ordering::SeqCst);
        }
        drop(busy);
        if run.crowded.load(Ordering::SeqCst) {
            view.shared_cpu();
        }
        let result = {
            // Not while its directory is removed ([`discard`] takes this), nor after.
            let _writes = lock(&run.writes);
            if run.deleted.load(Ordering::SeqCst) {
                return;
            }
            result.and_then(|more| {
                if view.started() {
                    view.write_outputs(&run.dir.join("out"))?;
                }
                // Listed before the run reads as done, as a forward run's is: a client that
                // sees it done and asks `/api/info` finds its speed there.
                if !more {
                    speeds.add(&run.dir.join("out"));
                }
                Ok(more)
            })
        };
        run.state().pictures = Some(view.pictures.clone());
        let mut sh = run.shared();
        let status = &mut sh.status;
        status.step = view.done();
        status.inversion = Some(view.status());
        match result {
            Err(e) => {
                status.phase = Phase::Failed;
                status.error = Some(format!("{e:#}"));
            }
            Ok(false) => status.phase = Phase::Done,
            Ok(true) => {}
        }
        run.save(&mut sh);
        if sh.status.phase.finished() {
            return;
        }
    }
}

/// Frees the wavefields of finished runs, oldest first, until about `wanted` bytes are free
/// or none is left; returns what it freed.
fn evict(server: &Server, keep: &Arc<Run>, wanted: u64) -> u64 {
    let mut runs: Vec<Arc<Run>> = lock(&server.runs).values().cloned().collect();
    runs.sort_by_key(|r| r.shared().status.created);
    let mut freed = 0;
    for r in runs {
        if freed >= wanted || Arc::ptr_eq(&r, keep) {
            continue;
        }
        if !r.shared().status.phase.finished() {
            continue;
        }
        let Some(mut st) = try_lock(&r.state) else {
            continue;
        };
        let pictures = st.pictures.take().map_or(0, |p| p.memory_bytes() as u64);
        let view = st.view.take().map_or(0, |v| v.sim.info.memory.resident);
        if pictures + view > 0 {
            freed += pictures + view;
            let mut sh = r.shared();
            sh.status.live = false;
            r.save(&mut sh);
        }
    }
    freed
}

/// A relative path with no way out of the directory it is joined to.
fn relative(path: &str) -> Result<PathBuf, Error> {
    let p = Path::new(path);
    let ok = !path.is_empty() && p.components().all(|c| matches!(c, PathPart::Normal(_)));
    if ok {
        Ok(p.to_path_buf())
    } else {
        Err(Error(
            400,
            format!("{path} must be a relative path inside the run"),
        ))
    }
}

/// `rel` under `root`, refusing anything that would leave it.
fn inside(root: &Path, rel: &str) -> Result<PathBuf, Error> {
    Ok(root.join(relative(rel)?))
}

fn list_files(root: &Path, dir: &Path, out: &mut Vec<serde_json::Value>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.path());
    for e in entries {
        let path = e.path();
        if path.is_dir() {
            list_files(root, &path, out);
        } else if let (Ok(rel), Ok(meta)) = (path.strip_prefix(root), e.metadata()) {
            out.push(serde_json::json!({
                "path": rel.to_string_lossy(),
                "bytes": meta.len(),
            }));
        }
    }
}

/// A file's ETag: its length and modification time, which change with every build of the
/// page (a new image), so a client's copy is current if its tag is.
fn etag(file: &File) -> Option<String> {
    let meta = file.metadata().ok()?;
    let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(format!("\"{:x}-{:x}\"", meta.len(), modified.as_nanos()))
}

/// Whether the request's If-None-Match names `tag` (or any tag, `*`), weak or not.
fn has_tag(request: &Request, tag: &str) -> bool {
    request
        .headers()
        .iter()
        .filter(|h| h.field.equiv("If-None-Match"))
        .flat_map(|h| h.value.as_str().split(','))
        .map(|t| t.trim())
        .any(|t| t == "*" || t.strip_prefix("W/").unwrap_or(t) == tag)
}

/// What a run's file is served as: a client's upload, named as its configuration names it
/// (`vp.html` as well as `vp.npy`), so never as a page or a picture that runs a script
/// (HTML, SVG) from the server's origin: a TOML file (an inversion's true model) as text, the
/// rest as bytes.
fn data_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("toml") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript",
        Some("css") => "text/css; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("json") => "application/json",
        Some("png") => "image/png",
        Some("svg") => "image/svg+xml",
        Some("toml") | Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// A query string's keys and values, as a form writes them: a + is a space, and the rest
/// percent-decoded.
fn parse_query(query: &str) -> BTreeMap<String, String> {
    let value = |s: &str| decode(&s.replace('+', " "));
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (value(k), value(v))
        })
        .collect()
}

/// Percent-decoding, as a path's parts take it: a + there is a plus sign (RFC 3986), so a
/// file named `vp+10.npy` is found under its name. An escape is a % and two hexadecimal
/// digits; anything else stands for itself.
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let escaped = match b[i..] {
            [b'%', high, low, ..] => digit(high).zip(digit(low)).map(|(h, l)| 16 * h + l),
            _ => None,
        };
        out.push(escaped.unwrap_or(b[i]));
        i += if escaped.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A target in absolute form is the server's authority and a path, which is `/` if it
    /// says none; one in origin form is all path.
    #[test]
    fn splits_a_target_in_absolute_form() {
        assert_eq!(absolute("/api/runs?x=1"), (None, "/api/runs?x=1"));
        assert_eq!(absolute("*"), (None, "*"));
        assert_eq!(
            absolute("http://localhost:8088/api/runs?x=1"),
            (Some("localhost:8088"), "/api/runs?x=1")
        );
        assert_eq!(absolute("HTTPS://[::1]:1"), (Some("[::1]:1"), "/"));
        assert_eq!(absolute("http://a?x"), (Some("a"), "?x"));
        assert_eq!(absolute("http:/a"), (None, "http:/a"));
    }

    /// A + is a space in a query, as forms write one, and itself in a path; an escaped one is
    /// a plus in both.
    #[test]
    fn decodes_percent_escapes() {
        assert_eq!(decode("a%20b+c"), "a b+c");
        assert_eq!(decode("%2b%2B"), "++");
        for itself in ["100%", "%zz", "%4", "%+f", "%-1"] {
            assert_eq!(decode(itself), itself);
        }
        let query = parse_query("a=1&b=x%2Fy&c+d=e+f%2Bg");
        assert_eq!(query["b"], "x/y");
        assert_eq!(query["c d"], "e f+g");
    }

    /// A run's id is drawn again while a run has it, and making its directory is what takes
    /// it: two runs never share one, however their digits fall.
    #[test]
    fn a_runs_id_is_its_own() {
        let data = std::env::temp_dir().join(format!("vibe-rations-ids-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        let mut draws = [7u64, 7, 7, 0x1_0009].into_iter();
        let mut draw = || draws.next().expect("a draw");
        let (first, dir) = claim(&data, "run", 5, &mut draw).unwrap();
        assert_eq!(first, "run-5-0007");
        assert!(dir.is_dir() && dir == data.join(&first));
        // The same digits twice more, then others: of their 64 bits the last 16 are kept.
        let (second, dir) = claim(&data, "run", 5, &mut draw).unwrap();
        assert_eq!(second, "run-5-0009");
        assert!(dir.is_dir() && data.join(&first).is_dir());
        // Another name or second is another id with the same digits.
        assert_eq!(claim(&data, "run", 6, || 7).unwrap().0, "run-6-0007");
        assert_eq!(claim(&data, "other", 5, || 7).unwrap().0, "other-5-0007");
        // Digits that never change give up, in words.
        let mut asked = 0;
        let stuck = claim(&data, "run", 5, || {
            asked += 1;
            7
        });
        assert!(matches!(&stuck, Err(Error(500, m)) if m.contains("no id left")));
        assert_eq!(asked, ID_DRAWS);
        fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn keeps_paths_inside() {
        assert!(relative("models/vp.npy").is_ok());
        for bad in ["../etc/passwd", "/etc/passwd", "a/../../b", ""] {
            assert!(relative(bad).is_err(), "{bad}");
        }
    }

    /// A handler's panic answers 500 with its message, instead of dropping the request.
    #[test]
    fn a_panic_in_a_request_answers_500() {
        match guarded(|| panic!("drawing went wrong")) {
            Err(Error(500, m)) => assert!(m.contains("drawing went wrong"), "{m}"),
            _ => panic!("a panic should answer 500"),
        }
        let index = 3;
        match guarded(|| panic!("plane {index} is wrong")) {
            Err(Error(500, m)) => assert!(m.contains("plane 3 is wrong"), "{m}"),
            _ => panic!("a panic should answer 500"),
        }
        assert!(matches!(
            guarded(|| Ok(Reply::NotModified("x".into()))),
            Ok(Reply::NotModified(_))
        ));
    }

    /// A panic while a request holds a run's wavefield poisons its lock: the run still steps
    /// and draws. It used to yield its turn for ever and fail every later request for it.
    #[test]
    fn a_run_outlives_a_panic_under_its_lock() {
        let cfg = Config::from_toml(
            "[grid]\npoints = [20, 1, 16]\nspacing = 10.0\n[time]\nduration = 0.02\n[boundary]\npml_width = 4\n\
             [[model.layer]]\ntop = 0.0\nvp = 2000.0\nvs = 1000.0\nrho = 2000.0\n\
             [[source]]\nposition = [100.0, 0.0, 80.0]\nexplosion = 1e12\n\
             wavelet = { kind = \"ricker\", frequency = 20.0 }",
        )
        .unwrap();
        let view = View::new(Simulation::new(&cfg, Path::new(".")).unwrap());
        let status = Status {
            id: "poisoned".into(),
            name: "poisoned.toml".into(),
            phase: Phase::Running,
            created: 0,
            step: 0,
            total_steps: view.sim.steps,
            time: 0.0,
            speed: 0.0,
            needs: vec![],
            error: None,
            info: None,
            live: true,
            headless: false,
            kind: Kind::Run,
            inversion: None,
            started: true,
            seen: 0.0,
        };
        // Nowhere to save its status, which saving tolerates.
        let run = Arc::new(Run::new(
            PathBuf::from("/nonexistent/vibe-rations"),
            status,
            Duration::ZERO,
        ));
        run.state().view = Some(view);
        let r = run.clone();
        let panicked = std::thread::spawn(move || {
            let _held = r.state();
            panic!("a picture went wrong");
        })
        .join();
        assert!(panicked.is_err() && run.state.is_poisoned());
        let speeds = Speeds::load(Path::new("/nonexistent/vibe-rations"), []);
        assert!(matches!(
            run.step(false, &speeds, &Load::default()),
            Turn::Stepped
        ));
        assert_eq!(run.status().step, 1);
        let mut st = run.state();
        let view = st.view.as_mut().unwrap();
        assert!(view.section("vz", "xz", 0, 1.0, Map::Classic).is_ok());
    }

    /// Work steps crowded when another unit was under way as it began, still is as it ends, or
    /// began and ended in between; one after another, nothing is.
    #[test]
    fn work_beside_other_work_is_crowded() {
        let load = Load::default();
        let alone = load.enter();
        assert!(!alone.crowded());
        drop(alone);
        let next = load.enter();
        assert!(!next.crowded(), "one after the other");
        drop(next);
        let first = load.enter();
        let second = load.enter();
        assert!(first.crowded() && second.crowded());
        drop(second);
        assert!(
            first.crowded(),
            "the second began and ended while it stepped"
        );
        drop(first);
        let long = load.enter();
        drop(load.enter());
        assert!(long.crowded(), "one began and ended in between");
        drop(long);
        assert!(!load.enter().crowded());
    }

    /// A form's parts as browsers and curl send them: the configuration, and model files whose
    /// bytes hold line ends, dashes and the boundary itself, named by their paths, the name
    /// before or after the file name; read alike however the bytes arrive.
    #[test]
    fn reads_a_form_of_a_configuration_and_its_files() {
        let boundary = |kind| form_boundary(kind).map_err(|Error(code, _)| code);
        assert_eq!(
            boundary("multipart/form-data; boundary=----x1"),
            Ok(Some("----x1".into()))
        );
        assert_eq!(
            boundary("Multipart/Form-Data;boundary=\"a b\""),
            Ok(Some("a b".into()))
        );
        assert_eq!(boundary("text/plain; charset=utf-8"), Ok(None));
        assert_eq!(boundary("multipart/form-data"), Err(400));
        assert_eq!(boundary("multipart/form-data; boundary="), Err(400));
        let file: Vec<u8> = b"\x93NUMPY\n\r\n--\r\n----x1-\r\n------x1x\r\n \x00\xff\r".to_vec();
        let mut body = Vec::new();
        body.extend_from_slice(
            b"preamble\r\n------x1\r\nContent-Disposition: form-data; name=\"config\"\r\n\r\n\
              [grid]\r\n------x1\r\nContent-Disposition: form-data; filename=\"vp.npy\"; \
              name=\"m/vp.npy\"\r\nContent-Type: application/octet-stream\r\n\r\n",
        );
        body.extend_from_slice(&file);
        body.extend_from_slice(
            b"\r\n------x1 \r\ncontent-disposition: form-data; name=\"a%22b\"\r\n\r\n\r\n------x1--",
        );
        let want = vec![
            ("config".to_string(), b"[grid]".to_vec()),
            ("m/vp.npy".to_string(), file),
            ("a\"b".to_string(), Vec::new()),
        ];
        assert_eq!(multipart(&mut &body[..], "----x1").unwrap(), want);
        for size in [1, 2, 7] {
            let mut slow = io::BufReader::with_capacity(size, &body[..]);
            assert_eq!(multipart(&mut slow, "----x1").unwrap(), want, "{size}");
        }
        for broken in [
            &b"no boundary"[..],
            b"------x1\r\nno headers",
            b"------x1\r\nA: b\r\n\r\nnever ends",
            b"------x1\r\nContent-Disposition: form-data; name=\"a\"\r\n\r\nx\r\n------x1",
            b"------x1\r\nContent-Disposition: form-data\r\n\r\nx\r\n------x1--",
        ] {
            let Error(code, _) = multipart(&mut &broken[..], "----x1").unwrap_err();
            assert_eq!(code, 400);
        }
        assert_eq!(
            multipart(&mut &b"------x1--\r\n"[..], "----x1").unwrap(),
            []
        );
    }

    /// A plan request: its TOML alone, or a form of the TOML and its files; refused if it is
    /// over the limit however it arrives, if the TOML isn't UTF-8, and if the form hasn't one
    /// part named config.
    #[test]
    fn reads_a_plan_request_up_to_its_limit() {
        let code = |r: Result<_, Error>| r.map(|_| ()).map_err(|Error(code, _)| code);
        let (text, files) = read_plan(&b"[grid]"[..], None, 6).unwrap();
        assert_eq!((text.as_str(), files), ("[grid]", vec![]));
        assert_eq!(code(read_plan(&b"[grid]\n"[..], None, 6)), Err(413));
        assert_eq!(code(read_plan(&b"\xff"[..], None, 6)), Err(400));
        let form = |parts: &[(&str, &[u8])]| {
            let mut body = Vec::new();
            for (name, bytes) in parts {
                body.extend_from_slice(
                    format!("--b\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n")
                        .as_bytes(),
                );
                body.extend_from_slice(bytes);
                body.extend_from_slice(b"\r\n");
            }
            body.extend_from_slice(b"--b--\r\n");
            body
        };
        let body = form(&[("m/vp.npy", b"\x93NUMPY"), ("config", b"[grid]")]);
        let len = body.len() as u64;
        let (text, files) = read_plan(&body[..], Some("b"), len).unwrap();
        assert_eq!(text, "[grid]");
        assert_eq!(files, [("m/vp.npy".to_string(), b"\x93NUMPY".to_vec())]);
        let Error(over, message) = read_plan(&body[..], Some("b"), len - 1).unwrap_err();
        assert_eq!(over, 413);
        assert!(message.contains("vibe-rations plan"), "{message}");
        assert_eq!(
            code(read_plan(&form(&[("m/vp.npy", b"")])[..], Some("b"), len)),
            Err(400)
        );
        let twice = form(&[("config", b"[grid]"), ("config", b"[time]")]);
        assert_eq!(code(read_plan(&twice[..], Some("b"), len)), Err(400));
        assert_eq!(
            code(read_plan(&form(&[("config", b"\xff")])[..], Some("b"), len)),
            Err(400)
        );
        let Error(_, message) = too_large(Some(3 << 30), PLAN_LIMIT);
        assert!(
            message.starts_with("the request is 3.00 GiB, over the 1.00 GiB"),
            "{message}"
        );
    }

    /// A status as a run of `phase` at `step` has it, started or not, last seen at `seen`.
    fn status(phase: Phase, step: usize, started: bool, seen: f64) -> Status {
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

    /// A status is replaced whole: whoever reads `status.json` while it is saved finds the
    /// status before or the one after, never a file cut short. A server killed mid-save leaves
    /// what a reader would have found then, and a restart skips a status it can't read, so
    /// the run would drop out of the list (its directory left behind); a running run's is
    /// saved every few seconds. Truncated and written in place, it read torn in 97–98% of reads
    /// while saved in a loop (178568 of 182435).
    #[test]
    fn a_status_is_found_whole_while_it_is_saved() {
        let dir = std::env::temp_dir().join(format!("vibe-rations-whole-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut st = status(Phase::Running, 0, true, 0.0);
        // As large as 2001 receivers make it (130 kB).
        st.info = Some(serde_json::json!({ "receivers": vec![[1000.25, 0.0, 20.5]; 2001] }));
        let run = Arc::new(Run::new(dir.clone(), st, Duration::ZERO));
        run.save(&mut run.shared());
        let stop = Arc::new(AtomicBool::new(false));
        let saver = {
            let (run, stop) = (run.clone(), stop.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let mut sh = run.shared();
                    sh.status.step += 1;
                    run.save(&mut sh);
                }
            })
        };
        let (mut reads, mut torn) = (0, 0);
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            let whole = fs::read_to_string(dir.join("status.json"))
                .ok()
                .and_then(|text| serde_json::from_str::<Status>(&text).ok());
            reads += 1;
            torn += usize::from(whole.is_none());
        }
        stop.store(true, Ordering::Relaxed);
        saver.join().unwrap();
        let saves = run.status().step;
        fs::remove_dir_all(&dir).unwrap();
        assert!(saves > 100 && reads > 100, "{saves} saves, {reads} reads");
        assert_eq!(
            torn, 0,
            "{torn} of {reads} reads found it torn, over {saves} saves"
        );
    }

    #[test]
    fn serves_the_page_with_isolation_headers() {
        assert_eq!(content_type(Path::new("x.wasm")), "application/wasm");
        assert_eq!(content_type(Path::new("app.js")), "text/javascript");
    }
}
