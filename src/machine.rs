//! What this machine is, for a run server to tell its clients (`GET /api/info`, `vibe-rations
//! remote … info`): its CPU as the system names it, its cores and threads, its memory and the
//! update loops a run steps with, the GPUs its drivers offer, and how fast the runs it
//! finished went ([`Speeds`]). Nothing in it names the machine or anyone on it: no host name,
//! user name or path, since a client may show it, and this repository's own records of
//! machines are public.

use std::fs;
use std::io::Write;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

#[cfg(unix)]
use crate::cuda::{cuda_gpus, opencl_gpus};
use crate::simd::{Kernels, Subnormals};
use crate::speed::Speed;

/// This machine's CPU and memory.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Machine {
    /// The CPU's model as the system names it: Linux's `/proc/cpuinfo` (`model name`, or on
    /// ARM the board's `Model` or `Hardware`, else the implementer's and part's numbers),
    /// macOS's `machdep.cpu.brand_string`.
    pub cpu: Option<String>,
    /// Physical cores, where the system says.
    pub cores: Option<usize>,
    /// Logical threads: the CPUs the system counts, each core's threads (hyper-threads) apart.
    pub threads: Option<usize>,
    /// Its memory in all, in bytes: Linux's `MemTotal`, macOS's `hw.memsize`; a container's
    /// limit may allow less (`available`, beside it in the server's answer, counts it).
    pub memory: Option<u64>,
    /// The update loops a run steps with unless told otherwise (crate::simd): `avx2`, `plain`
    /// or `fma`, as `run.json`'s `kernels` names them.
    pub kernels: String,
    /// The operating system and the CPU's architecture, as Rust names them (`linux`,
    /// `macos`; `x86_64`, `aarch64`).
    pub os: String,
    pub arch: String,
}

impl Machine {
    /// This machine, as far as the system says; what it doesn't is left out. Reads a few
    /// small files (Linux) or asks `sysctl` (macOS): milliseconds, and nothing that can fail.
    pub fn here() -> Machine {
        let mut m = Machine {
            kernels: Kernels::chosen().name().into(),
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            ..Machine::default()
        };
        #[cfg(target_os = "macos")]
        {
            let ask = |name: &str| {
                let out = std::process::Command::new("/usr/sbin/sysctl")
                    .args(["-n", name])
                    .output()
                    .ok()?;
                out.status
                    .success()
                    .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
            };
            m.cpu = ask("machdep.cpu.brand_string").filter(|s| !s.is_empty());
            m.cores = ask("hw.physicalcpu").and_then(|s| s.parse().ok());
            m.threads = ask("hw.logicalcpu").and_then(|s| s.parse().ok());
            m.memory = ask("hw.memsize").and_then(|s| s.parse().ok());
        }
        #[cfg(not(target_os = "macos"))]
        {
            let read = |path: &str| std::fs::read_to_string(path).ok();
            if let Some(text) = read("/proc/cpuinfo") {
                let cpu = Cpuinfo::parse(&text);
                m.cpu = cpu.model;
                m.cores = cpu.cores.or_else(sibling_cores);
                m.threads = (cpu.processors > 0).then_some(cpu.processors);
            }
            m.memory = read("/proc/meminfo").and_then(|t| mem_total(&t));
        }
        if m.threads.is_none() {
            m.threads = std::thread::available_parallelism().ok().map(Into::into);
        }
        m
    }
}

/// What `/proc/cpuinfo` says of the CPU.
#[derive(Debug, Default, PartialEq)]
#[cfg_attr(target_os = "macos", allow(dead_code))]
struct Cpuinfo {
    model: Option<String>,
    /// Physical cores: distinct (`physical id`, `core id`) pairs, where every processor has
    /// both (x86).
    cores: Option<usize>,
    /// Logical processors.
    processors: usize,
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
impl Cpuinfo {
    /// Reads `/proc/cpuinfo`'s text: a block of `key : value` lines per logical processor,
    /// and on ARM some lines about the board after them.
    fn parse(text: &str) -> Cpuinfo {
        let fields = || {
            text.lines().filter_map(|l| {
                let (key, value) = l.split_once(':')?;
                Some((key.trim(), value.trim()))
            })
        };
        let first = |key: &str| {
            fields()
                .find(|&(k, v)| k == key && !v.is_empty())
                .map(|(_, v)| v.to_string())
        };
        let processors = fields().filter(|&(k, _)| k == "processor").count();
        // x86 names its model; ARM's kernel doesn't, and says what it can instead: a board's
        // model (a Raspberry Pi's), the SoC (`Hardware`), or the numbers of the CPU's
        // implementer and part, which `lscpu` names from a table of its own.
        let model = first("model name")
            .or_else(|| first("Model"))
            .or_else(|| first("Hardware"))
            .or_else(|| {
                let implementer = first("CPU implementer")?;
                let part = first("CPU part")?;
                Some(format!("CPU implementer {implementer}, part {part}"))
            });
        // Each processor's (socket, core): hyper-threads of one core share them. One without
        // both leaves the count unknown rather than short.
        let mut each: Vec<(Option<&str>, Option<&str>)> = Vec::new();
        for (k, v) in fields() {
            match (k, each.last_mut()) {
                ("processor", _) => each.push((None, None)),
                ("physical id", Some(p)) => p.0 = Some(v),
                ("core id", Some(p)) => p.1 = Some(v),
                _ => {}
            }
        }
        let pairs: Option<Vec<(&str, &str)>> = each.iter().map(|&(s, c)| Some((s?, c?))).collect();
        let cores = pairs.filter(|p| !p.is_empty()).map(|mut p| {
            p.sort_unstable();
            p.dedup();
            p.len()
        });
        Cpuinfo {
            model,
            cores,
            processors,
        }
    }
}

/// Physical cores from the kernel's topology, where `/proc/cpuinfo` doesn't give them (ARM):
/// one for each distinct set of threads sharing a core.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn sibling_cores() -> Option<usize> {
    let lists = std::fs::read_dir("/sys/devices/system/cpu")
        .ok()?
        .filter_map(|e| {
            let e = e.ok()?;
            let name = e.file_name().to_string_lossy().into_owned();
            let number = name.strip_prefix("cpu")?;
            if number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            std::fs::read_to_string(e.path().join("topology/thread_siblings_list")).ok()
        });
    distinct(lists)
}

/// How many distinct lists there are, if any.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn distinct(lists: impl Iterator<Item = String>) -> Option<usize> {
    let mut all: Vec<String> = lists.map(|l| l.trim().to_string()).collect();
    all.sort_unstable();
    all.dedup();
    (!all.is_empty()).then_some(all.len())
}

/// `MemTotal` in `/proc/meminfo`'s text, in bytes (it counts kB of 1024 bytes).
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn mem_total(text: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.starts_with("MemTotal:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

/// A GPU a run could step on, as its driver describes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gpu {
    /// The driver it is reached through, as `--gpu=` names it: `cuda` or `opencl`. A card
    /// both offer is listed under each.
    pub kind: String,
    /// Its name as the driver gives it.
    pub name: String,
    /// Its memory, in bytes.
    pub memory: u64,
    /// Its memory free when last asked, in bytes, where the driver tells it: CUDA's does,
    /// inside a context of its own; OpenCL has no way to ask.
    pub free: Option<u64>,
    /// When `free` was asked, in seconds since 1970.
    pub checked: Option<u64>,
    /// Whether it computes in double precision, in which a gradient's correlations are
    /// summed: one without steps forward runs only.
    pub doubles: bool,
}

/// A GPU as a driver lists it (`crate::cuda`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    pub name: String,
    /// Its memory, in bytes.
    pub memory: u64,
    /// Its memory free, in bytes, where the driver tells it and was asked.
    pub free: Option<u64>,
    /// Whether it computes in double precision (`crate::cuda::Device::doubles`).
    pub doubles: bool,
}

/// What a driver said when asked for its GPUs.
#[derive(Debug)]
pub enum Listing {
    /// Its library isn't here, or (OpenCL's) has no driver registered with it.
    NoDriver,
    /// Its library is, and failed as it was asked: why, in the driver's words, which can
    /// name a library's path.
    Failed(anyhow::Error),
    /// The GPUs it offers, maybe none.
    Gpus(Vec<Listed>),
}

/// What a driver said when asked for its GPUs, in a few fixed words (never its own, which can
/// name a library's path).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Found {
    /// It listed one or more.
    Gpus,
    /// Its library isn't here, or (OpenCL's) has no driver registered with it.
    NoDriver,
    /// It answered, with no GPU.
    NoGpu,
    /// It failed as it was asked (the server's log says why).
    Failed,
}

/// How long CUDA's figure for a GPU's free memory is kept before a request for it starts
/// asking again. Asking takes a context on each card (a fraction of a second, and some of its
/// memory meanwhile), too much for each request, which polling clients make every few
/// seconds; holding one context for the server's life would keep that memory from runs and,
/// on a card in exclusive-process mode, keep every other program off it. A minute old is
/// recent enough for deciding whether a run fits, which leaves room besides.
pub const FRESH: u64 = 60;

/// A GPU driver, as `--gpu=` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Driver {
    Cuda,
    Opencl,
}

impl Driver {
    pub const ALL: [Driver; 2] = [Driver::Cuda, Driver::Opencl];

    /// As `--gpu=` and the answer's fields name it.
    pub fn kind(self) -> &'static str {
        match self {
            Driver::Cuda => "cuda",
            Driver::Opencl => "opencl",
        }
    }

    /// As people name it.
    fn words(self) -> &'static str {
        match self {
            Driver::Cuda => "CUDA",
            Driver::Opencl => "OpenCL",
        }
    }
}

/// How a search asks a driver for its GPUs, with CUDA's free memory if `free`.
pub type Asker = dyn Fn(Driver, bool) -> Listing + Send + Sync;

/// Asks `driver` for its GPUs in this process, with CUDA's free memory if `free`: what
/// `vibe-rations gpus` does for a server ([`in_processes`]). A panic in the driver's code is
/// a failure; a fault or an abort there ends the process.
pub fn list_gpus(driver: Driver, free: bool) -> Listing {
    ask(driver.words(), || match driver {
        Driver::Cuda => cuda_gpus(free),
        Driver::Opencl => opencl_gpus(),
    })
}

/// What a driver said, as a line of text for the process that asked ([`in_processes`]).
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Said {
    NoDriver,
    Failed(String),
    Gpus(Vec<Listed>),
}

/// `listing` as `vibe-rations gpus` prints it: a line of JSON.
pub fn listing_line(listing: Listing) -> String {
    let said = match listing {
        Listing::NoDriver => Said::NoDriver,
        Listing::Failed(e) => Said::Failed(format!("{e:#}")),
        Listing::Gpus(gpus) => Said::Gpus(gpus),
    };
    serde_json::to_string(&said).expect("a listing serialises")
}

/// The listing `vibe-rations gpus` printed: its last line, since a driver's own words may
/// come before it.
fn listing_of(output: &str) -> Option<Listing> {
    let line = output.lines().rev().find(|l| !l.trim().is_empty())?;
    Some(match serde_json::from_str(line).ok()? {
        Said::NoDriver => Listing::NoDriver,
        Said::Failed(why) => Listing::Failed(anyhow::anyhow!(why)),
        Said::Gpus(gpus) => Listing::Gpus(gpus),
    })
}

/// Asks each driver in a process of its own, this program's `gpus` (`exe`, else this
/// program): a driver whose code faults or aborts as it is asked ends that process, not the
/// one that asked, which a panic caught can't promise; and one that hangs as it is loaded
/// holds the dynamic loader's lock there, which, in a server, kept its threads from
/// starting and so its requests from being answered. Its words of a failure go to the
/// asker's log, as its standard error does.
pub fn in_processes(exe: Option<PathBuf>) -> Arc<Asker> {
    Arc::new(move |driver, free| {
        let words = driver.words();
        let exe = match exe.clone().map_or_else(std::env::current_exe, Ok) {
            Ok(exe) => exe,
            Err(e) => {
                return Listing::Failed(
                    anyhow::Error::new(e).context("finding this program to ask a driver with"),
                );
            }
        };
        let mut command = Command::new(exe);
        command.args(["gpus", driver.kind()]);
        if free {
            command.arg("--free");
        }
        let output = command
            .stdin(Stdio::null())
            .stderr(Stdio::inherit())
            .output();
        match output {
            Err(e) => Listing::Failed(
                anyhow::Error::new(e).context(format!("starting a process to ask {words}")),
            ),
            Ok(o) if !o.status.success() => Listing::Failed(anyhow::anyhow!(
                "the process asking {words} ended with {}",
                o.status
            )),
            Ok(o) => listing_of(&String::from_utf8_lossy(&o.stdout)).unwrap_or_else(|| {
                Listing::Failed(anyhow::anyhow!(
                    "the process asking {words} said nothing that reads as its GPUs"
                ))
            }),
        }
    })
}

/// The GPUs, as the drivers offer them: each asked once, in a thread of its own started as
/// the server starts, so that one slow to answer or hung keeps no other from being asked,
/// since loading a GPU's driver can take seconds and fail in ways of its own; requests read
/// what has been found so far without waiting. CUDA's free memory is asked again in the
/// background when it is older than [`FRESH`] and wanted.
pub struct GpuSearch {
    found: Mutex<Searched>,
    ask: Arc<Asker>,
}

/// What the search has found so far.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Searched {
    /// Every driver has answered.
    pub finished: bool,
    /// What each driver answered, once it has.
    pub cuda: Option<Found>,
    pub opencl: Option<Found>,
    #[serde(skip)]
    pub gpus: Vec<Gpu>,
    /// When CUDA's GPUs' free memory was last asked for, in seconds since 1970.
    #[serde(skip)]
    asked: Option<u64>,
    /// It is being asked for again.
    #[serde(skip)]
    refreshing: bool,
}

impl GpuSearch {
    /// Starts asking each driver for its GPUs through `ask` ([`in_processes`] for a server),
    /// in a thread of its own.
    pub fn start(ask: Arc<Asker>) -> Arc<GpuSearch> {
        let search = Arc::new(GpuSearch {
            found: Mutex::new(Searched::default()),
            ask,
        });
        for driver in Driver::ALL {
            let s = search.clone();
            let spawned = std::thread::Builder::new()
                .name(format!("gpus {}", driver.kind()))
                .spawn(move || s.answered(driver, (s.ask)(driver, driver == Driver::Cuda)));
            if let Err(e) = spawned {
                // No thread, no search: say so rather than "not finished" for ever.
                let why = anyhow::Error::new(e).context("no thread to ask it in");
                search.answered(driver, Listing::Failed(why));
            }
        }
        search
    }

    /// Takes what `driver` answered: CUDA's GPUs first in the list, as `--gpu` takes them,
    /// whichever answered first.
    fn answered(&self, driver: Driver, listing: Listing) {
        let (found, gpus) = answer(driver.kind(), listing);
        let mut s = lock(&self.found);
        match driver {
            Driver::Cuda => {
                s.cuda = Some(found);
                s.asked = Some(now());
                s.gpus.splice(0..0, gpus);
            }
            Driver::Opencl => {
                s.opencl = Some(found);
                s.gpus.extend(gpus);
            }
        }
        s.finished = s.cuda.is_some() && s.opencl.is_some();
    }

    /// What has been found so far. Starts asking CUDA's GPUs for their free memory again, in
    /// the background, if the figure is older than [`FRESH`]: this answer has the old figure,
    /// with when it was asked (`checked`), and a later one the new.
    pub fn found(self: &Arc<Self>) -> Searched {
        let mut s = lock(&self.found);
        if s.refresh_due(now()) {
            s.refreshing = true;
            let search = self.clone();
            let spawned = std::thread::Builder::new()
                .name("gpu memory".into())
                .spawn(move || {
                    let listing = (search.ask)(Driver::Cuda, true);
                    let mut s = lock(&search.found);
                    s.refreshed(listing, now());
                });
            s.refreshing = spawned.is_ok();
        }
        s.clone()
    }
}

impl Searched {
    /// Whether CUDA's GPUs' free memory should be asked for again at `now`: once CUDA has
    /// answered, whether or not OpenCL has.
    fn refresh_due(&self, now: u64) -> bool {
        self.cuda.is_some()
            && !self.refreshing
            && self.gpus.iter().any(|g| g.kind == "cuda")
            && self.asked.is_none_or(|t| now.saturating_sub(t) >= FRESH)
    }

    /// Takes the free memory CUDA's `listing` gives, asked at `now`, for the GPUs listed
    /// before; a card that gave none this time keeps its last figure, and when it was asked.
    fn refreshed(&mut self, listing: Listing, now: u64) {
        self.refreshing = false;
        self.asked = Some(now);
        let Listing::Gpus(fresh) = listing else {
            return;
        };
        let cuda = self.gpus.iter_mut().filter(|g| g.kind == "cuda");
        for (gpu, fresh) in cuda.zip(fresh) {
            if let (true, Some(free)) = (gpu.name == fresh.name, fresh.free) {
                gpu.free = Some(free);
                gpu.checked = Some(now);
            }
        }
    }
}

/// A driver's answer, kept from panicking the search: the driver's code runs inside it.
fn ask(driver: &str, list: impl FnOnce() -> Listing) -> Listing {
    panic::catch_unwind(AssertUnwindSafe(list)).unwrap_or_else(|_| {
        Listing::Failed(anyhow::anyhow!(
            "{driver}'s driver panicked as it was asked"
        ))
    })
}

/// A driver's `listing` in the answer's terms: what it found, and its GPUs as `kind`. A
/// failure's own words go to the server's log, not the answer: they can name a path.
fn answer(kind: &str, listing: Listing) -> (Found, Vec<Gpu>) {
    match listing {
        Listing::NoDriver => (Found::NoDriver, Vec::new()),
        Listing::Failed(e) => {
            // Not `eprintln!`, which panics where the log can't be written (its reader gone)
            // and would lose the answer with the thread.
            let _ = writeln!(
                std::io::stderr(),
                "asking the {kind} driver for its GPUs: {e:#}"
            );
            (Found::Failed, Vec::new())
        }
        Listing::Gpus(gpus) if gpus.is_empty() => (Found::NoGpu, gpus_of(kind, gpus)),
        Listing::Gpus(gpus) => (Found::Gpus, gpus_of(kind, gpus)),
    }
}

fn gpus_of(kind: &str, listed: Vec<Listed>) -> Vec<Gpu> {
    let checked = now();
    listed
        .into_iter()
        .map(|l| Gpu {
            kind: kind.into(),
            checked: l.free.map(|_| checked),
            name: l.name,
            memory: l.memory,
            free: l.free,
            doubles: l.doubles,
        })
        .collect()
}

/// Asks no driver where there is no system loader to find one with (`crate::cuda`).
#[cfg(not(unix))]
fn cuda_gpus(_free: bool) -> Listing {
    Listing::NoDriver
}

#[cfg(not(unix))]
fn opencl_gpus() -> Listing {
    Listing::NoDriver
}

/// How many speeds a server keeps of each kind of work on each device, of 2D runs and of 3D
/// ones: enough to see what the machine does and whether that holds, few enough to read at
/// a glance. 2D runs are kept apart: their rows too short to keep threads busy, they step
/// five to six times slower a cell (the research log, "A 2D run's speed as a machine's"),
/// and a planner times runs by 3D runs' alone, which the page's 2D examples, run first,
/// would otherwise push out.
pub const KEPT: usize = 5;

/// The file in a server's data directory that keeps them.
pub const SPEEDS: &str = "speeds.json";

/// A finished run's speed, as a run server lists it (`GET /api/info`'s `speeds`): what its
/// `run.json`, `gradient.json` or `inversion.json` recorded (crate::speed::Speed), with what
/// to read it by.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Ran {
    /// `run`, `gradient` or `inversion`: the file it was read from.
    pub kind: String,
    /// `cpu`, or the GPU it ran on as its driver's kind and its name (`cuda: NVIDIA …`).
    pub device: String,
    /// Forward runs' Mcell/s: what a machine profile's speed is ([`Speed`]).
    pub mcells_per_second: f64,
    /// The seconds it stepped, the work done in them in forward runs, and one forward run's
    /// cell updates, of which the speed is made.
    pub wall_seconds: f64,
    pub forward_runs: f64,
    pub cell_updates: u64,
    /// The stencil's order and the grid's nodes as configured, which a profile's speed
    /// depends on.
    pub order: usize,
    pub points: [usize; 3],
    /// The CPU's threads it ran with, and its update loops.
    pub threads: usize,
    pub kernels: String,
    /// When it finished, in seconds since 1970.
    pub finished: u64,
    /// Whether its CPU flushed subnormal numbers (`--flush-subnormals`), which takes up to a
    /// third less time on an Intel CPU: listed only where it did, as its file says it.
    #[serde(default, skip_serializing_if = "Subnormals::kept")]
    pub subnormals: Subnormals,
}

impl Ran {
    /// The speed the outputs in `out` record, if they record one: outputs from before speeds
    /// were recorded don't. An inversion's directory may hold a run's too, so its own comes
    /// first.
    pub fn read(out: &Path) -> Option<Ran> {
        ["inversion", "gradient", "run"]
            .into_iter()
            .find_map(|kind| {
                let text = fs::read_to_string(out.join(format!("{kind}.json"))).ok()?;
                Ran::parse(kind, &text)
            })
    }

    /// The speed `text`, the file a run of `kind` wrote, records, if it records one of the
    /// machine's: not one timed while other work shared its CPU ([`Speed::shared`]). The page
    /// reads a file it is given with this too (the web crate's `settings::imported_speed`),
    /// so that it takes from it what a server would.
    pub fn parse(kind: &str, text: &str) -> Option<Ran> {
        #[derive(Deserialize)]
        struct Recorded {
            points: [usize; 3],
            order: usize,
            kernels: String,
            #[serde(default)]
            device: Option<String>,
            #[serde(default)]
            subnormals: Subnormals,
            #[serde(flatten)]
            speed: Speed,
        }
        let r: Recorded = serde_json::from_str(text).ok()?;
        if r.speed.shared {
            return None;
        }
        Some(Ran {
            kind: kind.into(),
            device: device_of(r.device.as_deref()),
            mcells_per_second: r.speed.mcells_per_second,
            wall_seconds: r.speed.wall_seconds,
            forward_runs: r.speed.forward_runs,
            cell_updates: r.speed.cell_updates,
            order: r.order,
            points: r.points,
            threads: r.speed.threads,
            kernels: r.kernels,
            finished: r.speed.finished,
            subnormals: r.subnormals,
        })
    }
}

/// The device a run's file names, as a speed is listed by: `cpu` for none, else the GPU's
/// name with its driver's kind, out of the device's description (`NAME (CUDA, compute
/// capability …)`, `NAME (OpenCL 3.0 …, platform; …)`).
fn device_of(recorded: Option<&str>) -> String {
    let Some(d) = recorded else {
        return "cpu".into();
    };
    for (marker, kind) in [(" (CUDA", "cuda"), (" (OpenCL", "opencl")] {
        if let Some(at) = d.rfind(marker) {
            return format!("{kind}: {}", &d[..at]);
        }
    }
    d.into()
}

/// The speeds of the runs a server finished, newest first, at most [`KEPT`] of each kind on
/// each device in 2D and in 3D, kept in its data directory ([`SPEEDS`]) so that they outlast the runs, which
/// get deleted.
pub struct Speeds {
    file: PathBuf,
    list: Mutex<Vec<Ran>>,
}

impl Speeds {
    /// Those a server kept in `data`, with those of finished runs' outputs (`outs`) it
    /// hadn't: a server from before speeds were kept, or one whose file was lost.
    pub fn load(data: &Path, outs: impl IntoIterator<Item = PathBuf>) -> Speeds {
        let file = data.join(SPEEDS);
        let saved: Vec<Ran> = fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let mut all = saved.clone();
        all.extend(outs.into_iter().filter_map(|out| Ran::read(&out)));
        let speeds = Speeds {
            file,
            list: Mutex::new(kept(all)),
        };
        let list = lock(&speeds.list).clone();
        if list != saved {
            speeds.save(&list);
        }
        speeds
    }

    /// Adds the speed the outputs just written in `out` record.
    pub fn add(&self, out: &Path) {
        let Some(ran) = Ran::read(out) else {
            return;
        };
        let mut list = lock(&self.list);
        let mut all = list.clone();
        all.push(ran);
        *list = kept(all);
        self.save(&list);
    }

    pub fn list(&self) -> Vec<Ran> {
        lock(&self.list).clone()
    }

    /// Writes them where the next server finds them: whole, through a file renamed into
    /// place, so that one stopped as it writes leaves the last list.
    fn save(&self, list: &[Ran]) {
        let part = self.file.with_extension("json.part");
        let written = serde_json::to_string_pretty(list)
            .map_err(io_error)
            .and_then(|text| fs::write(&part, text + "\n"))
            .and_then(|()| fs::rename(&part, &self.file));
        if let Err(e) = written {
            eprintln!("keeping the runs' speeds: {e}");
        }
    }
}

fn io_error(e: serde_json::Error) -> std::io::Error {
    std::io::Error::other(e)
}

/// `all`, newest first, each once, at most [`KEPT`] of each kind on each device in 2D and in
/// 3D, flushed or not: a server started with `--flush-subnormals` for a while would otherwise
/// push out every speed of the runs a planner times, which keep them.
fn kept(mut all: Vec<Ran>) -> Vec<Ran> {
    // Runs finished in the same second go fastest first, so that the list comes out the same
    // whatever order it was put together in (by a server as runs finish, or at its start).
    all.sort_by(|a, b| {
        (b.finished.cmp(&a.finished)).then(b.mcells_per_second.total_cmp(&a.mcells_per_second))
    });
    let mut kept: Vec<Ran> = Vec::new();
    for ran in all {
        let alike = |r: &&Ran| {
            r.kind == ran.kind
                && r.device == ran.device
                && (r.points[1] == 1) == (ran.points[1] == 1)
                && r.subnormals == ran.subnormals
        };
        if !kept.contains(&ran) && kept.iter().filter(alike).count() < KEPT {
            kept.push(ran);
        }
    }
    kept
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Seconds since 1970 now.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two sockets of two cores with two threads each, as x86's kernel writes them.
    const XEON: &str = "\
processor\t: 0
vendor_id\t: GenuineIntel
model name\t: Intel(R) Xeon(R) CPU E5-2620 v3 @ 2.40GHz
physical id\t: 0
core id\t\t: 0
cpu cores\t: 2

processor\t: 1
model name\t: Intel(R) Xeon(R) CPU E5-2620 v3 @ 2.40GHz
physical id\t: 0
core id\t\t: 1

processor\t: 2
model name\t: Intel(R) Xeon(R) CPU E5-2620 v3 @ 2.40GHz
physical id\t: 0
core id\t\t: 0

processor\t: 3
model name\t: Intel(R) Xeon(R) CPU E5-2620 v3 @ 2.40GHz
physical id\t: 0
core id\t\t: 1

processor\t: 4
model name\t: Intel(R) Xeon(R) CPU E5-2620 v3 @ 2.40GHz
physical id\t: 1
core id\t\t: 0

processor\t: 5
model name\t: Intel(R) Xeon(R) CPU E5-2620 v3 @ 2.40GHz
physical id\t: 1
core id\t\t: 1

processor\t: 6
model name\t: Intel(R) Xeon(R) CPU E5-2620 v3 @ 2.40GHz
physical id\t: 1
core id\t\t: 0

processor\t: 7
model name\t: Intel(R) Xeon(R) CPU E5-2620 v3 @ 2.40GHz
physical id\t: 1
core id\t\t: 1
";

    /// A 64-bit ARM server's: no model name, and no cores.
    const NEOVERSE: &str = "\
processor\t: 0
BogoMIPS\t: 50.00
Features\t: fp asimd evtstrm aes pmull sha1 sha2 crc32 atomics
CPU implementer\t: 0x41
CPU architecture: 8
CPU variant\t: 0x3
CPU part\t: 0xd0c
CPU revision\t: 1

processor\t: 1
BogoMIPS\t: 50.00
CPU implementer\t: 0x41
CPU part\t: 0xd0c
";

    /// A Raspberry Pi's: the board's model after the processors.
    const PI: &str = "\
processor\t: 0
CPU implementer\t: 0x41
CPU part\t: 0xd08

processor\t: 1
CPU implementer\t: 0x41
CPU part\t: 0xd08

Hardware\t: BCM2835
Revision\t: c03114
Model\t\t: Raspberry Pi 4 Model B Rev 1.4
";

    #[test]
    fn reads_the_cpu_from_cpuinfo() {
        assert_eq!(
            Cpuinfo::parse(XEON),
            Cpuinfo {
                model: Some("Intel(R) Xeon(R) CPU E5-2620 v3 @ 2.40GHz".into()),
                cores: Some(4),
                processors: 8,
            }
        );
        assert_eq!(
            Cpuinfo::parse(NEOVERSE),
            Cpuinfo {
                model: Some("CPU implementer 0x41, part 0xd0c".into()),
                cores: None,
                processors: 2,
            }
        );
        let pi = Cpuinfo::parse(PI);
        assert_eq!(pi.model.as_deref(), Some("Raspberry Pi 4 Model B Rev 1.4"));
        assert_eq!((pi.cores, pi.processors), (None, 2));
        // A processor without its core's ids leaves the cores unknown, not miscounted.
        let partial = XEON.replacen("core id\t\t: 1\n", "", 1);
        assert_eq!(Cpuinfo::parse(&partial).cores, None);
        assert_eq!(Cpuinfo::parse(""), Cpuinfo::default());
    }

    #[test]
    fn counts_cores_by_their_threads() {
        let lists = ["0,4\n", "1,5\n", "2-3\n", "0,4\n", "1,5\n", "2-3\n"];
        assert_eq!(distinct(lists.iter().map(|s| s.to_string())), Some(3));
        assert_eq!(distinct(std::iter::empty()), None);
    }

    #[test]
    fn reads_the_memory_from_meminfo() {
        let text = "MemTotal:       16473360 kB\nMemFree:         1000 kB\n";
        assert_eq!(mem_total(text), Some(16473360 * 1024));
        assert_eq!(mem_total("MemFree: 1 kB\n"), None);
    }

    fn gpu(kind: &str, name: &str, free: Option<u64>) -> Gpu {
        Gpu {
            kind: kind.into(),
            name: name.into(),
            memory: 8 << 30,
            free,
            checked: free.map(|_| 1000),
            doubles: true,
        }
    }

    fn listed(name: &str, free: Option<u64>) -> Listed {
        Listed {
            name: name.into(),
            memory: 8 << 30,
            free,
            doubles: true,
        }
    }

    #[test]
    fn asks_cuda_for_free_memory_again_when_it_is_old() {
        let mut s = Searched {
            finished: true,
            cuda: Some(Found::Gpus),
            gpus: vec![
                gpu("cuda", "A", Some(1)),
                gpu("opencl", "A", None),
                gpu("cuda", "B", None),
            ],
            asked: Some(1000),
            ..Searched::default()
        };
        assert!(!s.refresh_due(1000 + FRESH - 1));
        assert!(s.refresh_due(1000 + FRESH));
        // Once at a time, and not before CUDA has answered; OpenCL needn't have.
        assert!(
            !Searched {
                refreshing: true,
                ..s.clone()
            }
            .refresh_due(5000)
        );
        assert!(
            !Searched {
                cuda: None,
                ..s.clone()
            }
            .refresh_due(5000)
        );
        assert!(
            Searched {
                finished: false,
                ..s.clone()
            }
            .refresh_due(5000)
        );
        // B answers this time and A doesn't: A keeps its figure and when it was asked.
        s.refreshing = true;
        s.refreshed(
            Listing::Gpus(vec![listed("A", None), listed("B", Some(5))]),
            2000,
        );
        assert!(!s.refreshing);
        assert_eq!(s.asked, Some(2000));
        assert_eq!((s.gpus[0].free, s.gpus[0].checked), (Some(1), Some(1000)));
        assert_eq!((s.gpus[1].free, s.gpus[1].checked), (None, None));
        assert_eq!((s.gpus[2].free, s.gpus[2].checked), (Some(5), Some(2000)));
        // A refresh that fails keeps every figure, and waits as long to try again.
        let before = s.gpus.clone();
        s.refreshed(Listing::Failed(anyhow::anyhow!("busy")), 3000);
        assert_eq!(s.gpus, before);
        assert!(!s.refresh_due(3000 + FRESH - 1));
        // Nothing to ask without a CUDA GPU.
        let opencl = Searched {
            finished: true,
            gpus: vec![gpu("opencl", "A", None)],
            ..Searched::default()
        };
        assert!(!opencl.refresh_due(u64::MAX));
    }

    #[test]
    fn says_what_each_driver_found_in_words_of_its_own() {
        assert_eq!(answer("cuda", Listing::NoDriver), (Found::NoDriver, vec![]));
        assert_eq!(
            answer("cuda", Listing::Gpus(vec![])),
            (Found::NoGpu, vec![])
        );
        // A driver's words can name a path: the log has them, the answer doesn't.
        let failed = Listing::Failed(anyhow::anyhow!("/home/someone/lib/libOpenCL.so: bad"));
        assert_eq!(answer("opencl", failed), (Found::Failed, vec![]));
        let (found, gpus) = answer("cuda", Listing::Gpus(vec![listed("A", Some(5))]));
        assert_eq!(found, Found::Gpus);
        assert_eq!((gpus[0].kind.as_str(), gpus[0].free), ("cuda", Some(5)));
        assert!(gpus[0].checked.is_some_and(|t| t + 60 > now()));
        let (_, gpus) = answer("opencl", Listing::Gpus(vec![listed("A", None)]));
        assert_eq!((gpus[0].free, gpus[0].checked), (None, None));
        let panicked = ask("CUDA", || panic!("in the driver"));
        assert!(matches!(panicked, Listing::Failed(_)));
    }

    /// Each driver is asked apart, so one that never answers keeps none other from being
    /// asked: OpenCL's GPU is listed while CUDA is still asked, and CUDA's come first once it
    /// answers. Asked one after the other, a hung CUDA kept OpenCL unasked for good.
    #[test]
    fn a_driver_slow_to_answer_keeps_no_other_waiting() {
        let (answer, wait) = std::sync::mpsc::channel::<()>();
        let wait = Mutex::new(wait);
        let search = GpuSearch::start(Arc::new(move |driver, _| match driver {
            Driver::Cuda => {
                let _ = lock(&wait).recv();
                Listing::Gpus(vec![listed("C", Some(1))])
            }
            Driver::Opencl => Listing::Gpus(vec![listed("O", None)]),
        }));
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut found = search.found();
        while found.opencl.is_none() && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(5));
            found = search.found();
        }
        assert_eq!(
            (found.finished, found.cuda, found.opencl),
            (false, None, Some(Found::Gpus))
        );
        assert_eq!(found.gpus, [gpu("opencl", "O", None)]);
        answer.send(()).unwrap();
        while !found.finished && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(5));
            found = search.found();
        }
        let names: Vec<(&str, &str)> = found
            .gpus
            .iter()
            .map(|g| (g.kind.as_str(), g.name.as_str()))
            .collect();
        assert_eq!(names, [("cuda", "C"), ("opencl", "O")]);
    }

    /// What `vibe-rations gpus` prints reads back as the listing it was, after anything a
    /// driver printed before it.
    #[test]
    fn a_listing_goes_through_a_line_of_text() {
        let line = listing_line(Listing::Gpus(vec![listed("A", Some(5))]));
        let back = listing_of(&format!("a driver's words\n{line}\n"));
        assert!(matches!(back, Some(Listing::Gpus(g)) if g == [listed("A", Some(5))]));
        assert!(matches!(
            listing_of(&listing_line(Listing::NoDriver)),
            Some(Listing::NoDriver)
        ));
        let failed = listing_of(&listing_line(Listing::Failed(anyhow::anyhow!("no card"))));
        assert!(matches!(failed, Some(Listing::Failed(e)) if e.to_string() == "no card"));
        assert!(listing_of("").is_none() && listing_of("Segmentation fault").is_none());
    }

    /// The search here, where there is no GPU: it ends, and says each driver found none.
    #[test]
    fn searches_for_gpus_in_the_background() {
        let search = GpuSearch::start(Arc::new(list_gpus));
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let found = loop {
            let found = search.found();
            if found.finished || std::time::Instant::now() > until {
                break found;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert!(found.finished, "{found:?}");
        let (cuda, opencl) = (found.cuda.unwrap(), found.opencl.unwrap());
        assert_eq!(
            found.gpus.is_empty(),
            cuda != Found::Gpus && opencl != Found::Gpus,
            "{found:?}"
        );
        // The answer gives what each driver found, the list beside it.
        let text = serde_json::to_value(&found).unwrap();
        let keys: Vec<&String> = text.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["cuda", "finished", "opencl"]);
    }

    /// What a run's file records, as `run.json` has it on the CPU.
    const RUN_JSON: &str = r#"{
        "points": [24, 24, 20], "order": 8, "kernels": "avx2", "steps": 100,
        "setup_seconds": 0.1, "wall_seconds": 2.0, "cell_updates": 1152000,
        "forward_runs": 1.0, "mcells_per_second": 0.576, "threads": 4,
        "finished": 1800000000
    }"#;

    fn ran(kind: &str, device: &str, finished: u64) -> Ran {
        Ran {
            kind: kind.into(),
            device: device.into(),
            finished,
            ..Ran::parse("run", RUN_JSON).unwrap()
        }
    }

    #[test]
    fn reads_a_speed_from_what_a_run_recorded() {
        let r = Ran::parse("run", RUN_JSON).unwrap();
        assert_eq!(
            r,
            Ran {
                kind: "run".into(),
                device: "cpu".into(),
                mcells_per_second: 0.576,
                wall_seconds: 2.0,
                forward_runs: 1.0,
                cell_updates: 1152000,
                order: 8,
                points: [24, 24, 20],
                threads: 4,
                kernels: "avx2".into(),
                finished: 1800000000,
                subnormals: Subnormals::Kept,
            }
        );
        // A run that flushed says so, and so does its listing; one that kept them doesn't.
        let flushed = RUN_JSON.replace("\"threads\"", "\"subnormals\": \"flushed\", \"threads\"");
        let f = Ran::parse("run", &flushed).unwrap();
        assert_eq!(f.subnormals, Subnormals::Flushed);
        assert_eq!(serde_json::to_value(&f).unwrap()["subnormals"], "flushed");
        assert!(
            serde_json::to_value(&r)
                .unwrap()
                .get("subnormals")
                .is_none()
        );
        // A file from before speeds were recorded has none.
        assert_eq!(
            Ran::parse("run", r#"{"points": [1, 1, 1], "order": 8}"#),
            None
        );
        // The device by its driver's kind and its name.
        assert_eq!(device_of(None), "cpu");
        assert_eq!(
            device_of(Some(
                "NVIDIA GeForce GTX 1080 (CUDA, compute capability 6.1, kernels compiled by \
                 NVRTC 12.4; the CPU's arithmetic)"
            )),
            "cuda: NVIDIA GeForce GTX 1080"
        );
        assert_eq!(
            device_of(Some(
                "NVIDIA GeForce GTX 1080 (OpenCL 3.0 CUDA, NVIDIA CUDA; the CPU's arithmetic)"
            )),
            "opencl: NVIDIA GeForce GTX 1080"
        );
    }

    #[test]
    fn keeps_a_few_of_each_kind_on_each_device_newest_first() {
        let mut all: Vec<Ran> = (0..8).map(|i| ran("run", "cpu", 100 + i)).collect();
        all.push(ran("run", "cuda: A", 50));
        all.push(ran("inversion", "cpu", 10));
        all.push(ran("run", "cpu", 107));
        let kept = kept(all);
        let order: Vec<(&str, &str, u64)> = kept
            .iter()
            .map(|r| (r.kind.as_str(), r.device.as_str(), r.finished))
            .collect();
        assert_eq!(
            order,
            [
                ("run", "cpu", 107),
                ("run", "cpu", 106),
                ("run", "cpu", 105),
                ("run", "cpu", 104),
                ("run", "cpu", 103),
                ("run", "cuda: A", 50),
                ("inversion", "cpu", 10),
            ]
        );
    }

    /// A 2D run's speed is kept apart from 3D runs', which a planner times runs by: the
    /// page's examples start with 2D ones, and five of them pushed every 3D run's out.
    #[test]
    fn keeps_2d_runs_apart_from_3d_runs() {
        let flat = |finished: u64| Ran {
            points: [101, 1, 67],
            ..ran("run", "cpu", finished)
        };
        let mut all: Vec<Ran> = (0..3).map(|i| ran("run", "cpu", 100 + i)).collect();
        all.extend((0..7).map(|i| flat(200 + i)));
        let kept = kept(all);
        let of = |two_d: bool| {
            kept.iter()
                .filter(|r| (r.points[1] == 1) == two_d)
                .map(|r| r.finished)
                .collect::<Vec<u64>>()
        };
        assert_eq!(of(false), [102, 101, 100]);
        assert_eq!(of(true), [206, 205, 204, 203, 202]);
    }

    /// So are the speeds of runs that flushed subnormal numbers, faster on an Intel CPU than
    /// the runs a planner times: a server started with `--flush-subnormals` for a while
    /// pushed out every speed of those.
    #[test]
    fn keeps_flushed_runs_apart() {
        let flushed = |finished: u64| Ran {
            subnormals: Subnormals::Flushed,
            ..ran("run", "cpu", finished)
        };
        let mut all: Vec<Ran> = (0..2).map(|i| ran("run", "cpu", 100 + i)).collect();
        all.extend((0..7).map(|i| flushed(200 + i)));
        let kept = kept(all);
        let of = |s: Subnormals| {
            kept.iter()
                .filter(|r| r.subnormals == s)
                .map(|r| r.finished)
                .collect::<Vec<u64>>()
        };
        assert_eq!(of(Subnormals::Kept), [101, 100]);
        assert_eq!(of(Subnormals::Flushed), [206, 205, 204, 203, 202]);
    }

    /// The speeds outlast the runs and the server: kept in the data directory, and found
    /// again in finished runs' outputs where that was lost.
    #[test]
    fn keeps_the_speeds_in_the_data_directory() {
        let data = std::env::temp_dir().join(format!("vibe-rations-speeds-{}", std::process::id()));
        let _ = fs::remove_dir_all(&data);
        let (a, b) = (data.join("a/out"), data.join("b/out"));
        for (out, finished) in [(&a, 1800000000), (&b, 1800000100)] {
            fs::create_dir_all(out).unwrap();
            let text = RUN_JSON.replace("1800000000", &finished.to_string());
            fs::write(out.join("run.json"), text).unwrap();
        }
        // Nothing yet, and nothing written for it.
        let speeds = Speeds::load(&data, []);
        assert!(speeds.list().is_empty() && !data.join(SPEEDS).exists());
        speeds.add(&a);
        speeds.add(&data.join("none"));
        assert_eq!(speeds.list().len(), 1);
        // A later server finds it, and b's from its outputs, each once.
        let again = Speeds::load(&data, [a.clone(), b.clone()]);
        let finished: Vec<u64> = again.list().iter().map(|r| r.finished).collect();
        assert_eq!(finished, [1800000100, 1800000000]);
        let saved: Vec<Ran> =
            serde_json::from_str(&fs::read_to_string(data.join(SPEEDS)).unwrap()).unwrap();
        assert_eq!(saved, again.list());
        fs::remove_dir_all(&data).unwrap();
    }

    /// This machine, as far as it says: here a Linux container says it all.
    #[test]
    fn describes_this_machine() {
        let m = Machine::here();
        assert!(m.threads.is_some_and(|t| t >= 1), "{m:?}");
        assert!(
            ["avx2", "plain", "fma"].contains(&m.kernels.as_str()),
            "{m:?}"
        );
        assert_eq!(m.os, std::env::consts::OS);
        if cfg!(target_os = "linux") {
            assert!(m.memory.is_some_and(|b| b > 1 << 20), "{m:?}");
            assert!(m.cpu.as_ref().is_some_and(|c| !c.is_empty()), "{m:?}");
        }
    }
}
