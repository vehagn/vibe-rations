//! The machines a run is planned for ([`profiles`]): the built-in profiles, a run server's
//! own from what it says of itself ([`server_profiles`]), and a run's speed imported from its
//! file ([`imported_speed`]).

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use vibe_rations::machine::Ran;
use vibe_rations::memory::counted;
use vibe_rations::simd::Subnormals;

use super::GIB;
use super::estimate::order_speed;

/// A kind of machine to plan a run for: how fast it steps, as measured, and what it holds.
/// [`profiles`] lists the measured ones; the page may pass its own, such as the speed it
/// measured in this browser.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    /// For programs: `browser-1`, `browser`, `devcontainer`, `apple-laptop`, `workstation`,
    /// `gpu`, `apple-gpu`, or the page's own.
    pub id: String,
    /// For people: the kind of machine, never a host's name.
    pub name: String,
    /// `browser`, `cpu` or `gpu`.
    pub kind: String,
    /// The slowest and fastest forward-run speeds measured, in Mcell/s (grid nodes × steps a
    /// second, as the progress line counts them), at stencil order `order`, on 3D grids.
    pub speed: [f64; 2],
    /// The stencil order `speed` was measured at.
    pub order: usize,
    #[serde(default)]
    pub cores: Option<usize>,
    /// The memory a run may take, in bytes.
    #[serde(default)]
    pub ram: Option<u64>,
    /// A GPU's memory, in bytes.
    #[serde(default)]
    pub gpu_memory: Option<u64>,
    /// For a GPU: the speeds of the CPU beside it, at `order`, which steps what the GPU
    /// doesn't: a gradient that rebuilds the forward wavefield, an inversion's receivers' runs,
    /// and every gradient where the GPU has no double precision.
    #[serde(default)]
    pub host_speed: Option<[f64; 2]>,
    /// For a GPU: whether it computes in double precision, in which a gradient's correlations
    /// are summed; one without (Apple's) steps forward runs only. True unless said.
    #[serde(default = "yes")]
    pub doubles: bool,
    /// Where the figures come from.
    #[serde(default)]
    pub source: String,
    /// Whether `speed` was measured over inversions' runs whole, each one's set-up with its
    /// stepping, as an inversion times its runs (vibe_rations::speed): an inversion timed by
    /// it is then set up in its speed, not again besides ([`estimate_time`]). Left out of
    /// what the page is sent where false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub set_up_in_speed: bool,
}

fn yes() -> bool {
    true
}

/// The machines runs have been timed on, by kind (decision D8: generic names). Speeds are each
/// run's own Mcell/s, from its last progress line.
pub fn profiles() -> Vec<Profile> {
    let profile =
        |id: &str, name: &str, kind: &str, speed, order, cores, ram, source: &str| Profile {
            id: id.into(),
            name: name.into(),
            kind: kind.into(),
            speed,
            order,
            cores,
            ram,
            gpu_memory: None,
            host_speed: None,
            doubles: true,
            source: source.into(),
            set_up_in_speed: false,
        };
    let gpu = Profile {
        gpu_memory: Some(8 * GIB),
        // The workstation's CPU, beside the card.
        host_speed: Some([106.0, 117.0]),
        ..profile(
            "gpu",
            "Consumer GPU (GTX 1080, 8 GiB)",
            "gpu",
            [446.0, 664.0],
            8,
            None,
            Some(62 * GIB),
            "README, \"On an NVIDIA GPU\": a GeForce GTX 1080 at 446 (layered.toml), 504 \
             (Marmousi2's central part) and 664 Mcell/s (the whole section's grid) through \
             CUDA, 475, 497 and 651 through OpenCL; its gradients take 5.0–6.1 of its forward \
             runs' time (the research log's \"Inversions on a GPU\" and \"Shots spread over \
             workers and machines\"); the workstation CPU beside it",
        )
    };
    // Its memory is the laptop's, shared with the CPU.
    let apple_gpu = Profile {
        gpu_memory: Some(32 * GIB),
        host_speed: Some([198.0, 318.0]),
        doubles: false,
        ..profile(
            "apple-gpu",
            "Apple-silicon laptop's GPU (OpenCL)",
            "gpu",
            [682.0, 700.0],
            8,
            Some(10),
            // Not measured: the size such laptops commonly have.
            Some(32 * GIB),
            "the research log's \"The GPU's kernels through OpenCL\": an M1 Max's GPU at 682 \
             and 700 Mcell/s (layered.toml), within 2 × 10⁻⁵ of the CPU's results; it has no \
             double precision, so gradients and inversions step on the CPU beside it (README, \
             \"Speed\": 198–318 Mcell/s)",
        )
    };
    vec![
        profile(
            "browser-1",
            "Browser, one thread",
            "browser",
            [51.0, 51.0],
            4,
            Some(1),
            Some(crate::LIMIT),
            "README, \"Web app\", and docs/notes/page.md, \"Browser speeds (order 4)\": the \
             explosion example on one thread with SIMD128, 51 Mcell/s",
        ),
        profile(
            "browser",
            "Browser, ten threads (Apple-silicon laptop)",
            "browser",
            [234.0, 234.0],
            4,
            Some(10),
            Some(crate::LIMIT),
            "README, \"Web app\", and docs/notes/page.md, \"Browser speeds (order 4)\": the \
             explosion example on ten threads, 234 Mcell/s",
        ),
        profile(
            "devcontainer",
            "Dev container (Apple silicon, 8 cores)",
            "cpu",
            [156.0, 181.0],
            8,
            Some(8),
            Some(24 * GIB),
            "README, \"Marmousi2\" (`just marmousi2-bench`): the whole section at 178–181 \
             Mcell/s; the research log's Marmousi2 entry: its central part at 160–165; \
             docs/notes/numerics.md, \"Performance\": layered.toml at 156 on 4 cores, 176 \
             on 8 (memory bandwidth limits it); 8 CPUs and 24 GiB since 2026-11-23 \
             (docs/notes/project.md, \"Run natively on the host\")",
        ),
        profile(
            "apple-laptop",
            "Apple-silicon laptop (10 cores, native)",
            "cpu",
            [198.0, 318.0],
            8,
            Some(10),
            // Not measured: the size such laptops commonly have.
            Some(32 * GIB),
            "README, \"Speed\", the M1 Max natively: 198 (Marmousi2's central part), 229 \
             (layered.toml) and 318 Mcell/s (the whole section's grid)",
        ),
        profile(
            "workstation",
            "Workstation CPU (AVX2, 6 cores)",
            "cpu",
            [106.0, 117.0],
            8,
            Some(6),
            Some(62 * GIB),
            "README, \"Speed\", a 6-core Xeon with AVX2: 106 (layered.toml on 6 threads), 111 \
             (on 12), 114 (the whole section's grid) and 117 Mcell/s (Marmousi2's central \
             part)",
        ),
        gpu,
        apple_gpu,
    ]
}

/// The profile called `id` in [`profiles`].
pub fn profile(id: &str) -> Result<Profile> {
    profiles()
        .into_iter()
        .find(|p| p.id == id)
        .with_context(|| format!("there is no machine profile called {id:?}"))
}

// Machines measured by the runs they finished: a run server's own, from what it says of itself
// (`GET /api/info`), and the one a run's file imported on the page stands for.

/// The speeds, in Mcell/s, a measured run can be believed to have reached: a slow phone's one
/// thread to a large GPU, with room both ways. The page keeps the speeds it measures and is
/// given to the same (plan.js's `SPEED_RANGE`).
pub const SPEED_RANGE: [f64; 2] = [0.1, 1e5];

/// A finished run's speed, as a run server lists it (`GET /api/info`'s `speeds`:
/// vibe_rations::machine::Ran) or as the page reads it from a run's file it is given: its
/// forward runs' Mcell/s at its stencil order, on a device (vibe_rations::speed's terms).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Timed {
    /// The work it was: `run`, `gradient` or `inversion`.
    pub kind: String,
    /// `cpu`, or a GPU as its driver's kind and its name: `cuda: NAME`, `opencl: NAME`.
    pub device: String,
    pub mcells_per_second: f64,
    pub order: usize,
    /// The grid's nodes as configured: one across y is a 2D run's ([`Timed::is_3d`]).
    #[serde(default)]
    pub points: Option<[usize; 3]>,
    /// When it finished, in seconds since 1970.
    #[serde(default)]
    pub finished: Option<u64>,
}

impl Timed {
    /// Whether it could be a run's speed: within [`SPEED_RANGE`], at a stencil's order (2 to
    /// 16, even).
    pub fn believable(&self) -> bool {
        (SPEED_RANGE[0]..=SPEED_RANGE[1]).contains(&self.mcells_per_second)
            && (2..=16).contains(&self.order)
            && self.order.is_multiple_of(2)
    }

    /// Whether it is a 3D run's, as a profile's speed is ([`Profile::speed`]); not a 2D
    /// run's, nor one whose grid isn't known. 2D grids run slower, their rows too short to
    /// keep threads busy, so a 2D run's speed would time 3D runs several times too long: 13.2
    /// Mcell/s from explosion-2d.toml timed explosion.toml at 28 s on a run server where it
    /// stepped in 5.2 s, at 70.7. A 2D plan is timed by 3D speeds as [`estimate_time`] caps
    /// them, as this browser's own is (app.js keeps 3D runs' speeds only).
    pub fn is_3d(&self) -> bool {
        self.points.is_some_and(|p| p[1] > 1)
    }
}

/// A profile made from what was measured on a machine, with what the page says of it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Measured {
    #[serde(flatten)]
    pub profile: Profile,
    /// The machine in a few words, which its name holds and the page may cut short to fit: a
    /// CPU's or GPU's model, short (`Xeon E5-2620 v4`, `GTX 1080`), or the file imported;
    /// none where its server didn't say.
    pub machine: Option<String>,
    /// How many finished runs its speed rests on: none for a guess.
    pub runs: usize,
    /// For a guess, the built-in profile whose speed it takes (its name).
    pub guess: Option<String>,
    /// For a run server's GPU, the drivers that list it, as `--gpu=` names them: `cuda`,
    /// `opencl`.
    pub drivers: Vec<String>,
    /// For a speed imported from a run's file, what was taken from what, in words: "35.5
    /// Mcell/s at order 8, 4 threads, AVX2 loops; from run.json".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taken: Option<String>,
}

/// The slowest and fastest of the newest 3D runs' speeds `timed` ([`Timed::is_3d`]) on a
/// device that `on` takes, at the newest one's order: of the work `work` where any finished,
/// else of any work, since each counts its work in forward runs (a gradient's speed is that
/// of a forward run of its time). With how many there are, and whether they are of `work`.
fn measured_speed(
    timed: &[Timed],
    on: impl Fn(&str) -> bool,
    work: &str,
) -> Option<([f64; 2], usize, usize, bool)> {
    let on: Vec<&Timed> = timed
        .iter()
        .filter(|t| t.believable() && t.is_3d() && on(&t.device))
        .collect();
    let of_work: Vec<&Timed> = on.iter().copied().filter(|t| t.kind == work).collect();
    let is_work = !of_work.is_empty();
    let pool = if is_work { of_work } else { on };
    // Newest first, as a server lists them; of two in the same second, the first listed.
    let newest = pool
        .iter()
        .enumerate()
        .max_by_key(|(i, t)| (t.finished.unwrap_or(0), std::cmp::Reverse(*i)))?
        .1;
    let speeds: Vec<f64> = pool
        .iter()
        .filter(|t| t.order == newest.order)
        .map(|t| t.mcells_per_second)
        .collect();
    let slowest = speeds.iter().copied().fold(f64::INFINITY, f64::min);
    let fastest = speeds.iter().copied().fold(0.0, f64::max);
    Some(([slowest, fastest], newest.order, speeds.len(), is_work))
}

/// Speeds measured at stencil order `from` as they would be at `to` ([`order_speed`]).
fn at_order(speed: [f64; 2], from: usize, to: usize) -> [f64; 2] {
    speed.map(|s| s * order_speed(to) / order_speed(from))
}

/// A speed for people: three figures, whole above 100 Mcell/s.
fn mcells(s: f64) -> String {
    if s >= 100.0 {
        format!("{s:.0}")
    } else if s >= 10.0 {
        format!("{s:.1}")
    } else {
        format!("{s:.2}")
    }
}

/// A range of speeds for people: "62.7–80.5", or one figure for one speed.
fn speeds(s: [f64; 2]) -> String {
    let (a, b) = (mcells(s[0]), mcells(s[1]));
    if a == b { a } else { format!("{a}–{b}") }
}

/// `count` runs of the work `kind` in words: "3 forward runs", "a gradient".
fn works(kind: &str, count: usize) -> String {
    let (one, many) = match kind {
        "gradient" => ("gradient", "gradients"),
        "inversion" => ("inversion", "inversions"),
        _ => ("forward run", "forward runs"),
    };
    counted(count, one, many)
}

/// A CPU's model as the system names it, short: without the marks, the vendor, the
/// generation, the core count and the clock (`Intel(R) Xeon(R) CPU E5-2620 v4 @ 2.10GHz` is
/// `Xeon E5-2620 v4`, `AMD Ryzen 9 5950X 16-Core Processor` is `Ryzen 9 5950X`); Apple's
/// keeps its maker, without which `M1 Max` says little.
pub fn short_cpu(name: &str) -> String {
    // ARM's numbers, where the kernel names no model (vibe_rations::machine), say nothing
    // shorter.
    if name.starts_with("CPU implementer") {
        return name.to_string();
    }
    // "13th", as in "13th Gen".
    let ordinal = |w: &str| {
        let digits = w.trim_end_matches(|c: char| c.is_ascii_alphabetic());
        !digits.is_empty()
            && digits.chars().all(|c| c.is_ascii_digit())
            && ["st", "nd", "rd", "th"].contains(&&w[digits.len()..])
    };
    let name = name.split(" @ ").next().unwrap_or(name);
    let words: Vec<&str> = name
        .split_whitespace()
        .map(|w| {
            w.trim_end_matches("(R)")
                .trim_end_matches("(TM)")
                .trim_end_matches("(tm)")
        })
        .take_while(|w| !w.eq_ignore_ascii_case("with") && *w != "w/")
        .filter(|w| {
            !matches!(*w, "" | "Intel" | "AMD" | "CPU" | "Processor" | "Gen")
                && !w.to_ascii_lowercase().ends_with("-core")
                && !w.to_ascii_lowercase().ends_with("-cores")
                && !ordinal(w)
        })
        .collect();
    if words.is_empty() {
        name.trim().to_string()
    } else {
        words.join(" ")
    }
}

/// A GPU's name as its driver gives it, short: without the marks and the maker's brands
/// (`NVIDIA GeForce RTX 4090` is `RTX 4090`).
pub fn short_gpu(name: &str) -> String {
    let words: Vec<&str> = name
        .split_whitespace()
        .map(|w| w.trim_end_matches("(R)").trim_end_matches("(TM)"))
        .filter(|w| !matches!(*w, "" | "NVIDIA" | "GeForce" | "AMD"))
        .collect();
    if words.is_empty() {
        name.trim().to_string()
    } else {
        words.join(" ")
    }
}

/// `p` timed by the speeds `timed` on a device that `on` takes ([`measured_speed`]), or, where
/// none finished there, at `nearest`'s speeds, said to be a guess, and why where runs that
/// flushed subnormal numbers (`flushed`) did; named for people after the run server and
/// `machine` (a CPU's or GPU's model, short), or `part` ("CPU", "GPU") where it said none.
#[allow(clippy::too_many_arguments)]
fn on_server(
    mut p: Profile,
    nearest: &Profile,
    timed: &[Timed],
    flushed: &[Timed],
    on: impl Fn(&str) -> bool,
    work: &str,
    machine: Option<String>,
    part: &str,
    drivers: Vec<String>,
) -> Measured {
    let named = machine
        .as_deref()
        .map_or(format!("Run server's {part}"), |m| {
            format!("Run server, {m}")
        });
    let only_flushed = measured_speed(flushed, &on, work).is_some();
    let (runs, guess) = match measured_speed(timed, &on, work) {
        Some((speed, order, n, is_work)) => {
            p.speed = speed;
            p.order = order;
            // An inversion's speed has its runs' set-up in it.
            p.set_up_in_speed = is_work && work == "inversion";
            let what = if is_work {
                format!("{} at order {order}", works(work, n))
            } else {
                let one = works(work, 1).replacen("1 ", "", 1);
                let a = if one.starts_with(['a', 'e', 'i', 'o', 'u']) {
                    "an"
                } else {
                    "a"
                };
                format!(
                    "{} at order {order} (none {a} {one} yet)",
                    counted(n, "finished run", "finished runs"),
                )
            };
            p.name = named;
            p.source = format!(
                "measured on the run server: {what}, {} Mcell/s",
                speeds(speed)
            );
            (n, None)
        }
        None => {
            p.speed = nearest.speed;
            p.order = nearest.order;
            p.name = format!("{named} (not timed)");
            let why = if only_flushed {
                format!(
                    "the 3D runs finished on the run server's {part} flushed subnormal \
                     numbers (it was started with --flush-subnormals), which takes up to a \
                     third less time on an Intel CPU than the runs these steps make"
                )
            } else {
                format!("no 3D run has finished on the run server's {part} yet")
            };
            p.source = format!(
                "a guess: {why}, so it is timed as the {} is ({} Mcell/s at order {})",
                nearest.name,
                speeds(nearest.speed),
                nearest.order
            );
            (0, Some(nearest.name.clone()))
        }
    };
    Measured {
        profile: p,
        machine,
        runs,
        guess,
        drivers,
        taken: None,
    }
}

/// The machine a run server describes (`info`: what `GET /api/info` answers) as profiles to
/// plan for: its CPU (`this-server`), then its GPUs (`this-server-gpu-N`; a card that CUDA and
/// OpenCL both list, once), with its cores (unknown where it says none, not its threads),
/// the memory a run may have now (`available`, else all of it), each GPU's memory and
/// precision, and the speeds of the runs
/// it finished on that device ([`measured_speed`], of the work `work`: `run`, `gradient` or
/// `inversion`; 3D runs' only). Where none finished there, the speed is the nearest
/// built-in profile's,
/// said to be a guess: an Apple-silicon laptop's on a Mac with one, the dev container's on
/// other ARM, the workstation's on x86; a consumer GPU's, or Apple's for one without double
/// precision. A GPU's CPU beside it is the server's. None for a server that says nothing of
/// its machine.
pub fn server_profiles(info: &Json, work: &str) -> Vec<Measured> {
    let m = &info["machine"];
    if !m.is_object() {
        return Vec::new();
    }
    // The runs these steps make keep subnormal numbers, and so did every run the built-in
    // profiles were read off: a run that flushed them is timed apart.
    #[derive(Deserialize)]
    struct Listed {
        #[serde(flatten)]
        timed: Timed,
        #[serde(default)]
        subnormals: Subnormals,
    }
    let (timed, flushed): (Vec<Listed>, Vec<Listed>) = info["speeds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| Listed::deserialize(t).ok())
        .partition(|l| l.subnormals.kept());
    let timed: Vec<Timed> = timed.into_iter().map(|l| l.timed).collect();
    let flushed: Vec<Timed> = flushed.into_iter().map(|l| l.timed).collect();
    let builtin = |id: &str| profile(id).expect("a built-in profile");
    let count = |v: &Json| v.as_u64().filter(|&n| n > 0).map(|n| n as usize);
    // Its cores where it knows them: its threads are not (twice as many with SMT), and taken
    // for them they let the steps run twice as many threads as cores without a word.
    let cores = count(&m["cores"]);
    let ram = info["available"].as_u64().or_else(|| m["memory"].as_u64());
    let nearest = builtin(match (m["os"].as_str(), m["arch"].as_str()) {
        (Some("macos"), Some("aarch64")) => "apple-laptop",
        (_, Some("aarch64")) => "devcontainer",
        _ => "workstation",
    });
    let cpu = on_server(
        Profile {
            id: "this-server".into(),
            kind: "cpu".into(),
            cores,
            ram,
            gpu_memory: None,
            host_speed: None,
            doubles: true,
            ..nearest.clone()
        },
        &nearest,
        &timed,
        &flushed,
        |d| d == "cpu",
        work,
        m["cpu"].as_str().map(short_cpu),
        "CPU",
        Vec::new(),
    );
    // Each card once, under every driver that lists it.
    let mut cards: Vec<(String, Vec<String>, u64, bool)> = Vec::new();
    for g in info["gpus"].as_array().into_iter().flatten() {
        let (Some(driver), Some(name)) = (g["kind"].as_str(), g["name"].as_str()) else {
            continue;
        };
        let memory = g["memory"].as_u64().unwrap_or(0);
        let doubles = g["doubles"].as_bool().unwrap_or(true);
        match cards.iter_mut().find(|c| c.0 == name) {
            Some(card) => {
                if !card.1.iter().any(|d| d == driver) {
                    card.1.push(driver.into());
                }
                card.2 = card.2.max(memory);
                card.3 |= doubles;
            }
            None => cards.push((name.into(), vec![driver.into()], memory, doubles)),
        }
    }
    let mut all = vec![cpu];
    for (i, (name, drivers, memory, doubles)) in cards.into_iter().enumerate() {
        let nearest = builtin(if doubles { "gpu" } else { "apple-gpu" });
        let devices: Vec<String> = drivers.iter().map(|d| format!("{d}: {name}")).collect();
        let mut gpu = on_server(
            Profile {
                id: format!("this-server-gpu-{i}"),
                kind: "gpu".into(),
                cores,
                ram,
                gpu_memory: (memory > 0).then_some(memory),
                doubles,
                ..nearest.clone()
            },
            &nearest,
            &timed,
            &flushed,
            |d| devices.iter().any(|x| x == d),
            work,
            Some(short_gpu(&name)),
            "GPU",
            drivers,
        );
        // The CPU beside it is the server's, as measured or guessed, at the card's order.
        let host = &all[0].profile;
        gpu.profile.host_speed = Some(at_order(host.speed, host.order, gpu.profile.order));
        all.push(gpu);
    }
    all
}

/// A run's speed as the page imports it from the file the run wrote, and keeps it: what a run
/// server lists of its runs ([`Timed`]), with the CPU's threads and loops and the file's name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Imported {
    #[serde(flatten)]
    pub timed: Timed,
    pub threads: usize,
    /// The CPU's update loops: `plain`, `avx2` or `fma` (vibe_rations::simd::Kernels).
    pub kernels: String,
    /// The file's name, as the visitor's computer gave it.
    pub from: String,
}

/// What a run's file (`text`, named `name`) records of the run's speed, for the page to time
/// runs by: `run.json`, `gradient.json` or `inversion.json`, told apart by their fields, not
/// their names (a download may be renamed), and read as a run server reads its own runs'
/// (vibe_rations::machine::Ran::parse), so the page takes from it what a server would.
/// Refused, saying why in words, where it isn't such a file, records no speed (written by a
/// version from before runs recorded theirs, or by an inversion stopped before it timed
/// anything), records one timed while other work shared the CPU (a run server's run beside
/// an inversion), records one no run could reach (0 or less, or out of [`SPEED_RANGE`], or at
/// an order no stencil has), or is a 2D run's, which would time 3D runs several times too
/// long ([`Timed::is_3d`]).
pub fn imported_speed(name: &str, text: &str) -> Result<Imported> {
    const FILES: &str = "a run's run.json, gradient.json or inversion.json";
    let json: Json =
        serde_json::from_str(text).with_context(|| format!("{name} isn't JSON, as {FILES} is"))?;
    let fields = json
        .as_object()
        .filter(|f| !f.is_empty())
        .with_context(|| format!("{name} holds no fields: it isn't {FILES}"))?;
    let has = |key: &str| fields.contains_key(key);
    // Each file's own fields: an inversion's stages, a gradient's checkpoints, a run's steps.
    let kind = if has("stages") && has("unknowns") {
        "inversion"
    } else if has("checkpoint_every") && has("strategy") {
        "gradient"
    } else if has("steps") && has("dt") {
        "run"
    } else {
        bail!("{name} isn't {FILES}: it has none of their fields");
    };
    let Some(speed) = fields.get("mcells_per_second") else {
        bail!(
            "{name} records no speed: a version of vibe-rations from before runs recorded \
             theirs wrote it, or its run stopped before any of it was timed; run it again with \
             this version"
        );
    };
    let speed = speed
        .as_f64()
        .with_context(|| format!("{name} records a speed of {speed}, which isn't a number"))?;
    ensure!(
        speed != 0.0,
        "{name} records 0 Mcell/s: its run was over too soon to be timed; import a longer one's"
    );
    ensure!(
        speed > 0.0,
        "{name} records {speed} Mcell/s, and a speed is more than 0"
    );
    ensure!(
        fields.get("subnormals").and_then(Json::as_str) != Some("flushed"),
        "{name}'s run flushed subnormal numbers (--flush-subnormals), which takes up to a third \
         less time on an Intel CPU than the runs the page times: import the file of a run that \
         kept them"
    );
    ensure!(
        fields.get("shared") != Some(&Json::Bool(true)),
        "{name}'s run shared its machine's CPU with other work (an inversion beside it on a \
         run server), so its {speed} Mcell/s is not the machine's: import the file of a run \
         that had it to itself"
    );
    let ran = Ran::parse(kind, text).with_context(|| {
        format!(
            "{name} records a speed without all it is of (the work, order, threads and loops): \
             an older version of vibe-rations wrote it; run it again with this one"
        )
    })?;
    let imported = Imported {
        timed: Timed {
            kind: ran.kind,
            device: ran.device,
            mcells_per_second: ran.mcells_per_second,
            order: ran.order,
            points: Some(ran.points),
            finished: Some(ran.finished),
        },
        threads: ran.threads,
        kernels: ran.kernels,
        from: name.to_string(),
    };
    ensure!(
        imported.timed.believable(),
        "{name} records {speed} Mcell/s at order {}, which no run reaches",
        imported.timed.order
    );
    ensure!(imported.threads > 0, "{name} records a run on no threads");
    let [nx, ny, nz] = ran.points;
    ensure!(
        imported.timed.is_3d(),
        "{name} is a 2D run's ({nx} × {ny} × {nz} nodes), and 2D grids run slower than 3D \
         ones, their rows too short to keep threads busy: its speed would time 3D runs \
         several times too long. Import a 3D run's file"
    );
    Ok(imported)
}

/// The machine a run's imported speed (`record`: an [`Imported`], as the page keeps it) stands
/// for, as a profile of its own, `measured`: a CPU on its threads, or a GPU with the nearest
/// built-in GPU's CPU beside it (Apple's for one of Apple's, else the consumer GPU's), at the
/// one speed measured, at its order; its memory unknown. Not the chosen machine's speed
/// changed: a built-in profile's name and source cite the runs its figures came from, and a
/// file names no machine, so the page can't tell which profile it was. Refuses what
/// [`imported_speed`] would not have taken (a key edited by hand, another version's, a 2D
/// run's or one whose grid it doesn't say).
pub fn imported_profile(record: &Json) -> Result<Measured> {
    let r = Imported::deserialize(record)
        .context("an imported speed is {kind, device, mcells_per_second, order, threads, …}")?;
    let t = &r.timed;
    ensure!(
        t.believable() && r.threads > 0,
        "{} Mcell/s at order {} on {} threads is no run's speed",
        t.mcells_per_second,
        t.order,
        r.threads
    );
    ensure!(
        ["run", "gradient", "inversion"].contains(&t.kind.as_str()),
        "{:?} is no work a run's file records",
        t.kind
    );
    ensure!(
        t.is_3d(),
        "an imported speed is a 3D run's, with its grid's points"
    );
    let at = format!(
        "{} Mcell/s at order {}",
        mcells(t.mcells_per_second),
        t.order
    );
    // A file renamed says what it was.
    let what = match t.kind.as_str() {
        "gradient" => "a gradient's",
        "inversion" => "an inversion's",
        _ => "a run's",
    };
    let from = if r.from.starts_with(&t.kind) {
        r.from.clone()
    } else {
        format!("{} ({what})", r.from)
    };
    let speed = [t.mcells_per_second; 2];
    let gpu = t.device.split_once(": ");
    let (profile, taken) = match gpu {
        None => {
            let loops = match r.kernels.as_str() {
                "plain" => "plain loops",
                "avx2" => "AVX2 loops",
                "fma" => "fused loops (FMA)",
                other => other,
            };
            let taken = format!("{at}, {}, {loops}", counted(r.threads, "thread", "threads"));
            let profile = Profile {
                id: "measured".into(),
                name: format!(
                    "Measured ({}, {})",
                    r.from,
                    counted(r.threads, "thread", "threads")
                ),
                kind: "cpu".into(),
                speed,
                order: t.order,
                // The threads the run took, not the cores its machine has, which the file
                // doesn't say: unknown, as no warning about threads past them is sound.
                cores: None,
                ram: None,
                gpu_memory: None,
                host_speed: None,
                doubles: true,
                source: format!("measured where {from} was written: {taken}"),
                set_up_in_speed: t.kind == "inversion",
            };
            (profile, taken)
        }
        Some((driver, card)) => {
            let nearest = self::profile(if card.contains("Apple") {
                "apple-gpu"
            } else {
                "gpu"
            })?;
            let host = nearest.host_speed.unwrap_or(nearest.speed);
            let through = if driver == "cuda" { "CUDA" } else { "OpenCL" };
            let taken = format!("{at} on {} through {through}", short_gpu(card));
            let profile = Profile {
                id: "measured".into(),
                name: format!("Measured ({}, a GPU)", r.from),
                kind: "gpu".into(),
                speed,
                order: t.order,
                cores: None,
                ram: None,
                gpu_memory: None,
                host_speed: Some(at_order(host, nearest.order, t.order)),
                doubles: nearest.doubles,
                source: format!(
                    "measured where {from} was written: {taken}; the CPU beside it timed as the \
                     {}'s",
                    nearest.name
                ),
                set_up_in_speed: t.kind == "inversion",
            };
            (profile, taken)
        }
    };
    Ok(Measured {
        profile,
        machine: Some(r.from.clone()),
        runs: 1,
        guess: None,
        drivers: gpu
            .map(|(driver, _)| vec![driver.to_string()])
            .unwrap_or_default(),
        taken: Some(format!("{taken}; from {from}")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::testing::*;
    use crate::settings::{Mode, Rebuild, estimate_time};
    use serde_json::json;
    use std::path::Path;

    /// Profiles name kinds of machine, never a host (D8), and read back as the page sends
    /// them, its own included.
    #[test]
    fn profiles_name_kinds_of_machine() {
        let all = profiles();
        let ids: Vec<&str> = all.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "browser-1",
                "browser",
                "devcontainer",
                "apple-laptop",
                "workstation",
                "gpu",
                "apple-gpu"
            ]
        );
        for p in &all {
            for host in ["gauss", "M1 Max", "Xeon", "MacBook", "vehagn"] {
                assert!(!p.name.contains(host), "{}", p.name);
            }
            assert!(p.speed[0] > 0.0 && p.speed[0] <= p.speed[1] && !p.source.is_empty());
            let back: Profile = serde_json::from_value(serde_json::to_value(p).unwrap()).unwrap();
            assert_eq!(&back, p);
        }
        let measured: Profile = serde_json::from_value(json!({
            "id": "this-browser", "name": "This browser", "kind": "browser",
            "speed": [40.0, 45.0], "order": 8
        }))
        .unwrap();
        assert_eq!((measured.ram, measured.cores), (None, None));
        assert!(measured.doubles);
        assert!(profile("nowhere").is_err());
        assert_eq!(Mode::from_json(&json!("shots")).unwrap(), Mode::Shots);
        assert_eq!(
            Mode::from_json(&json!({ "kind": "gradient", "strategy": "surface" })).unwrap(),
            Mode::Gradient(Rebuild::Surface)
        );
        assert_eq!(
            Mode::from_json(&json!({ "kind": "invert", "reconstruct": false })).unwrap(),
            Mode::Invert {
                reconstruct: Some(false),
                cpu: false
            }
        );
        assert_eq!(
            Mode::from_json(&json!({ "kind": "invert", "cpu": true })).unwrap(),
            Mode::Invert {
                reconstruct: None,
                cpu: true
            }
        );
        assert_eq!(Mode::from_json(&Json::Null).unwrap(), Mode::Run);
        assert!(Mode::from_json(&json!("fly")).is_err());
        assert!(Mode::from_json(&json!({ "kind": "gradient", "strategy": "guess" })).is_err());
    }

    /// A speed as a run server lists it (machine::Ran's fields), `finished` seconds after a
    /// start.
    fn ran(kind: &str, device: &str, mcells: f64, order: usize, finished: u64) -> Json {
        json!({
            "kind": kind, "device": device, "mcells_per_second": mcells, "order": order,
            "wall_seconds": 4.8, "forward_runs": 1.0, "cell_updates": 364971378,
            "points": [101, 101, 67], "threads": 12, "kernels": "avx2",
            "finished": 1_796_000_000 + finished
        })
    }

    /// What a run server with a Xeon, a GTX 1080 that CUDA and OpenCL both list, and a
    /// card without double precision says of itself, with `speeds`.
    fn server_info(speeds: Json) -> Json {
        json!({
            "version": "0.1.0", "threads": 12, "available": 60 * GIB,
            "machine": {
                "cpu": "Intel(R) Xeon(R) CPU E5-2620 v4 @ 2.10GHz", "cores": 6, "threads": 12,
                "memory": 64 * GIB, "kernels": "avx2", "os": "linux", "arch": "x86_64"
            },
            "gpus": [
                { "kind": "cuda", "name": "NVIDIA GeForce GTX 1080", "memory": 8 * GIB,
                  "free": 7 * GIB, "checked": 1_796_000_000, "doubles": true },
                { "kind": "opencl", "name": "NVIDIA GeForce GTX 1080", "memory": 8 * GIB,
                  "free": null, "checked": null, "doubles": true },
                { "kind": "opencl", "name": "Single Card", "memory": 4 * GIB,
                  "free": null, "checked": null, "doubles": false }
            ],
            "gpu_search": { "finished": true, "cuda": "gpus", "opencl": "gpus" },
            "speeds": speeds
        })
    }

    /// The run server's machine is planned for as it is: its cores, the memory a run may have
    /// now, each card once with its memory, and the speeds of its newest runs of the work
    /// planned, at the newest one's order, on that device; a card nothing finished on is
    /// timed as the nearest built-in profile is, said to be a guess.
    #[test]
    fn a_run_servers_profiles_are_its_machine_timed_by_its_runs() {
        let gtx = "cuda: NVIDIA GeForce GTX 1080";
        let info = server_info(json!([
            ran("run", "cpu", 80.0, 8, 50),
            ran("gradient", "cpu", 70.0, 8, 40),
            ran("run", "cpu", 60.0, 8, 30),
            // Older, at another order: not with the newest's.
            ran("run", "cpu", 200.0, 4, 20),
            ran("run", "opencl: NVIDIA GeForce GTX 1080", 480.0, 8, 10),
            ran("run", gtx, 500.0, 8, 5),
            // No run's: left out.
            ran("run", "cpu", 0.0, 8, 60),
            ran("run", "cpu", 1e9, 8, 61),
            ran("run", "cpu", 90.0, 3, 62),
            json!({ "kind": "run", "device": "cpu" }),
        ]));
        let all = server_profiles(&info, "run");
        let ids: Vec<&str> = all.iter().map(|m| m.profile.id.as_str()).collect();
        assert_eq!(
            ids,
            ["this-server", "this-server-gpu-0", "this-server-gpu-1"]
        );
        let [cpu, gtx1080, single] = &all[..] else {
            unreachable!()
        };
        assert_eq!(cpu.profile.name, "Run server, Xeon E5-2620 v4");
        assert_eq!(cpu.machine.as_deref(), Some("Xeon E5-2620 v4"));
        assert_eq!(
            (cpu.profile.speed, cpu.profile.order, cpu.runs),
            ([60.0, 80.0], 8, 2)
        );
        assert_eq!(cpu.profile.kind, "cpu");
        assert_eq!(
            (cpu.profile.cores, cpu.profile.ram),
            (Some(6), Some(60 * GIB))
        );
        assert_eq!(cpu.guess, None);
        assert_eq!(
            cpu.profile.source,
            "measured on the run server: 2 forward runs at order 8, 60.0–80.0 Mcell/s"
        );
        // One card, under both drivers, timed by its runs through either.
        assert_eq!(gtx1080.profile.name, "Run server, GTX 1080");
        assert_eq!(gtx1080.drivers, ["cuda", "opencl"]);
        assert_eq!(gtx1080.profile.kind, "gpu");
        assert_eq!(gtx1080.profile.gpu_memory, Some(8 * GIB));
        assert_eq!((gtx1080.profile.speed, gtx1080.runs), ([480.0, 500.0], 2));
        // The CPU beside it is the server's.
        assert_eq!(gtx1080.profile.host_speed, Some([60.0, 80.0]));
        assert!(gtx1080.profile.doubles);
        // Nothing finished on this one: a guess, from Apple's GPU, which has no doubles either.
        let apple = profile("apple-gpu").unwrap();
        assert_eq!(single.profile.name, "Run server, Single Card (not timed)");
        assert_eq!(
            (single.runs, single.guess.as_deref()),
            (0, Some(apple.name.as_str()))
        );
        assert_eq!(
            (single.profile.speed, single.profile.order),
            (apple.speed, 8)
        );
        assert!(!single.profile.doubles);
        assert_eq!(single.drivers, ["opencl"]);
        assert_eq!(
            single.profile.source,
            "a guess: no 3D run has finished on the run server's GPU yet, so it is timed as \
             the Apple-silicon laptop's GPU (OpenCL) is (682–700 Mcell/s at order 8)"
        );

        // A gradient is timed by the gradients that finished there, else by its other runs.
        let gradient = server_profiles(&info, "gradient");
        assert_eq!(
            (gradient[0].profile.speed, gradient[0].runs),
            ([70.0, 70.0], 1)
        );
        assert_eq!(
            gradient[0].profile.source,
            "measured on the run server: 1 gradient at order 8, 70.0 Mcell/s"
        );
        assert_eq!(gradient[1].profile.speed, [480.0, 500.0]);
        assert_eq!(
            gradient[1].profile.source,
            "measured on the run server: 2 finished runs at order 8 (none a gradient yet), \
             480–500 Mcell/s"
        );
        // And an inversion, said as one says it.
        assert_eq!(
            server_profiles(&info, "inversion")[1].profile.source,
            "measured on the run server: 2 finished runs at order 8 (none an inversion yet), \
             480–500 Mcell/s"
        );

        // Each reads back as a profile, its own time estimated on it.
        let p = planned(CONFIG);
        for m in &all {
            let back: Profile = serde_json::from_value(serde_json::to_value(m).unwrap()).unwrap();
            assert_eq!(&back, &m.profile);
            let t = estimate_time(&p, Mode::Run, &back, false).unwrap();
            assert!(t.low > 0.0 && t.low <= t.high, "{t:?}");
        }
    }

    /// The newest run's order is the one planned at, and a run server that finished nothing
    /// is timed as the nearest built-in profile is: a guess, said so in its name and source.
    #[test]
    fn a_run_server_that_finished_nothing_is_timed_as_the_nearest_profile() {
        let newest_at_4 = server_info(json!([
            ran("run", "cpu", 200.0, 4, 90),
            ran("run", "cpu", 80.0, 8, 50),
        ]));
        let cpu = &server_profiles(&newest_at_4, "run")[0];
        assert_eq!((cpu.profile.speed, cpu.profile.order), ([200.0, 200.0], 4));

        for (os, arch, nearest) in [
            ("linux", "x86_64", "workstation"),
            ("macos", "aarch64", "apple-laptop"),
            ("linux", "aarch64", "devcontainer"),
        ] {
            let mut info = server_info(json!([]));
            info["machine"]["os"] = json!(os);
            info["machine"]["arch"] = json!(arch);
            info["machine"]["cpu"] = Json::Null;
            info["machine"]["cores"] = Json::Null;
            info["available"] = Json::Null;
            let nearest = profile(nearest).unwrap();
            let cpu = &server_profiles(&info, "inversion")[0];
            assert_eq!(cpu.profile.name, "Run server's CPU (not timed)");
            assert_eq!(
                (cpu.profile.speed, cpu.profile.order),
                (nearest.speed, nearest.order)
            );
            assert_eq!(cpu.guess.as_deref(), Some(nearest.name.as_str()));
            assert!(
                cpu.profile.source.starts_with(
                    "a guess: no 3D run has finished on the run server's CPU yet, so it is \
                     timed as the "
                ),
                "{}",
                cpu.profile.source
            );
            // No cores where it doesn't know them (its 12 threads are not cores), and all its
            // memory where what a run may have isn't.
            assert_eq!((cpu.profile.cores, cpu.profile.ram), (None, Some(64 * GIB)));
            // A card's CPU beside it is guessed too, at the card's order.
            let gtx = &server_profiles(&info, "run")[1];
            assert_eq!(gtx.profile.host_speed, Some(nearest.speed));
        }
        // Runs that flushed subnormal numbers time nothing, the runs planned keeping them,
        // and a server with no others is a guess that says why.
        let flushed = |mcells: f64, finished: u64| {
            let mut r = ran("run", "cpu", mcells, 8, finished);
            r["subnormals"] = json!("flushed");
            r
        };
        let both = server_info(json!([flushed(150.0, 90), ran("run", "cpu", 110.0, 8, 50)]));
        assert_eq!(
            server_profiles(&both, "run")[0].profile.speed,
            [110.0, 110.0]
        );
        let only = server_info(json!([flushed(150.0, 90)]));
        let cpu = &server_profiles(&only, "run")[0];
        assert_eq!(
            cpu.guess.as_deref(),
            Some("Workstation CPU (AVX2, 6 cores)")
        );
        assert!(
            cpu.profile.source.starts_with(
                "a guess: the 3D runs finished on the run server's CPU flushed subnormal \
                 numbers (it was started with --flush-subnormals), which takes up to a third \
                 less time on an Intel CPU than the runs these steps make, so it is timed as \
                 the Workstation CPU (AVX2, 6 cores) is"
            ),
            "{}",
            cpu.profile.source
        );
        // A server from before it said what it runs on: nothing to plan for.
        assert!(server_profiles(&json!({ "version": "0.1.0", "threads": 4 }), "run").is_empty());
        assert!(server_profiles(&Json::Null, "run").is_empty());
    }

    /// A 2D run's speed times no run, as this browser's own doesn't (app.js keeps 3D runs'
    /// only): 2D grids run slower, their rows too short to keep threads busy, and a 2D speed
    /// taken for a 3D run's timed explosion.toml at 28 s on a run server where it stepped in
    /// 5.2 s. A server with 2D runs only is a guess, saying so; its 3D runs time it, whatever
    /// 2D runs finished after them; a 2D plan is timed by them as estimate_time caps it.
    #[test]
    fn a_2d_runs_speed_times_no_run() {
        let flat = |kind: &str, mcells: f64, finished: u64| {
            let mut r = ran(kind, "cpu", mcells, 8, finished);
            r["points"] = json!([101, 1, 67]);
            r
        };
        let only_2d = server_info(json!([flat("run", 13.2, 50)]));
        let cpu = &server_profiles(&only_2d, "run")[0];
        let workstation = profile("workstation").unwrap();
        assert_eq!((cpu.runs, cpu.profile.speed), (0, workstation.speed));
        assert_eq!(cpu.profile.name, "Run server, Xeon E5-2620 v4 (not timed)");
        assert!(
            cpu.profile.source.starts_with(
                "a guess: no 3D run has finished on the run server's CPU yet, so it is timed \
                 as the Workstation CPU"
            ),
            "{}",
            cpu.profile.source
        );
        // Nor does a 2D gradient's stand in for a run's.
        let cpu = &server_profiles(&server_info(json!([flat("gradient", 9.0, 50)])), "run")[0];
        assert_eq!(cpu.runs, 0);
        let both = server_info(json!([
            flat("run", 13.2, 50),
            ran("run", "cpu", 70.7, 8, 40)
        ]));
        let cpu = &server_profiles(&both, "run")[0];
        assert_eq!((cpu.runs, cpu.profile.speed), (1, [70.7, 70.7]));
        let example = |name: &str| {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples");
            planned(&std::fs::read_to_string(dir.join(name)).unwrap())
        };
        let t = estimate_time(&example("explosion.toml"), Mode::Run, &cpu.profile, false).unwrap();
        assert!((5.0..6.5).contains(&t.low), "{t:?}");
        let t = estimate_time(
            &example("explosion-2d.toml"),
            Mode::Run,
            &cpu.profile,
            false,
        )
        .unwrap();
        assert_eq!(t.speed, [30.0, 70.0]);

        // Nor is a 2D run's file imported: the page would time 3D runs by it.
        let mut run: Json =
            serde_json::from_str(include_str!("../../e2e/fixtures/speeds/run.json")).unwrap();
        run["points"] = json!([101, 1, 67]);
        let said = format!(
            "{:#}",
            imported_speed("run.json", &run.to_string()).expect_err("a 2D run's")
        );
        assert_eq!(
            said,
            "run.json is a 2D run's (101 × 1 × 67 nodes), and 2D grids run slower than 3D \
             ones, their rows too short to keep threads busy: its speed would time 3D runs \
             several times too long. Import a 3D run's file"
        );
        // Kept from before, or edited by hand: nothing.
        let record = imported_speed(
            "run.json",
            include_str!("../../e2e/fixtures/speeds/run.json"),
        )
        .unwrap();
        let mut record = serde_json::to_value(&record).unwrap();
        assert_eq!(record["points"], json!([41, 41, 31]));
        record["points"] = json!([101, 1, 67]);
        assert!(imported_profile(&record).is_err());
        record.as_object_mut().unwrap().remove("points");
        assert!(imported_profile(&record).is_err());
    }

    /// An inversion times its runs whole, each one's set-up with its stepping (crate::speed),
    /// so a profile at an inversion's speed times an inversion without adding set-up again:
    /// it centres `estimate_time`'s range on the time the inversion took, as a run's speed
    /// does a run's. Adding it timed the sphere inversion, which took 15.1 s at 37.7 Mcell/s
    /// over 76.12 forward runs (the middle of the planner's 72.64–79.6), at 18.9–20.3 s.
    #[test]
    fn an_inversions_speed_times_an_inversion_without_its_set_up_again() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/sphere-inversion.toml");
        let p = planned(&std::fs::read_to_string(path).unwrap());
        let invert = Mode::Invert {
            reconstruct: None,
            cpu: false,
        };
        let mut timed = ran("inversion", "cpu", 37.7, 8, 50);
        timed["points"] = json!(p.points);
        let cpu = server_profiles(&server_info(json!([timed])), "inversion").remove(0);
        let t = estimate_time(&p, invert, &cpu.profile, false).unwrap();
        let middle = |[a, b]: [f64; 2]| (a + b) / 2.0;
        let took = middle(t.equivalents) * p.cell_updates as f64 / 37.7e6;
        assert!(
            (middle([t.low, t.high]) - took).abs() < 1e-9 * took,
            "{t:?}, against {took} s"
        );
        // Imported from its inversion.json, the same.
        let record = json!({
            "kind": "inversion", "device": "cpu", "mcells_per_second": 37.7, "order": 8,
            "points": p.points, "threads": 4, "kernels": "avx2", "from": "inversion.json"
        });
        let imported = imported_profile(&record).unwrap();
        let t = estimate_time(&p, invert, &imported.profile, false).unwrap();
        assert!(
            (middle([t.low, t.high]) - took).abs() < 1e-9 * took,
            "{t:?}"
        );
        // A forward run's speed leaves its set-up out, which the planner adds, as it does for
        // an inversion timed by forward runs.
        let mut timed = ran("run", "cpu", 37.7, 8, 50);
        timed["points"] = json!(p.points);
        let runs = server_profiles(&server_info(json!([timed])), "inversion").remove(0);
        let t = estimate_time(&p, invert, &runs.profile, false).unwrap();
        assert!(middle([t.low, t.high]) > took + 1.0, "{t:?}");
        let t = estimate_time(&p, Mode::Run, &cpu.profile, false).unwrap();
        assert!(t.low > p.cell_updates as f64 / 37.7e6 + 0.2, "{t:?}");
    }

    /// The files `run`, `gradient` and `invert` wrote, imported: their speed, work, device,
    /// threads and loops, the run's and the gradient's as the solver wrote them for
    /// `web/e2e/fixtures/tiny.toml` (`web/e2e/fixtures/speeds`).
    #[test]
    fn imports_the_speed_a_runs_file_records() {
        let run = imported_speed(
            "run.json",
            include_str!("../../e2e/fixtures/speeds/run.json"),
        )
        .unwrap();
        assert_eq!(run.timed.kind, "run");
        assert_eq!(run.timed.device, "cpu");
        assert_eq!(run.timed.order, 8);
        assert_eq!(run.threads, 4);
        assert_eq!(run.kernels, "avx2");
        assert_eq!(run.from, "run.json");
        assert!((run.timed.mcells_per_second - 35.451279).abs() < 1e-6);
        assert_eq!(run.timed.finished, Some(1796917462));
        let gradient = imported_speed(
            "gradient.json",
            include_str!("../../e2e/fixtures/speeds/gradient.json"),
        )
        .unwrap();
        assert_eq!(gradient.timed.kind, "gradient");
        assert_eq!(gradient.timed.device, "cpu");
        // As a run server lists its runs: the same fields, the same values.
        let server = Ran::parse(
            "gradient",
            include_str!("../../e2e/fixtures/speeds/gradient.json"),
        )
        .unwrap();
        assert_eq!(gradient.timed.mcells_per_second, server.mcells_per_second);
        // An inversion on a GPU, told by its fields whatever the file is called.
        let inversion = json!({
            "settings": {}, "unknowns": 3000, "starting_misfit": 1.0, "stages": [],
            "iterations": [], "memory_bytes": 1, "stopped": null, "points": [41, 41, 31],
            "order": 4, "kernels": "avx2", "setup_seconds": 0.1,
            "device": "NVIDIA GeForce GTX 1080 (CUDA, compute capability 6.1, 8.0 GiB)",
            "wall_seconds": 10.0, "cell_updates": 1000000, "forward_runs": 3000.0,
            "mcells_per_second": 300.0, "threads": 12, "finished": 1796000000u64,
        });
        let gpu = imported_speed("downloaded.json", &inversion.to_string()).unwrap();
        assert_eq!(gpu.timed.kind, "inversion");
        assert_eq!(gpu.timed.device, "cuda: NVIDIA GeForce GTX 1080");
        assert_eq!(gpu.timed.order, 4);
    }

    /// What isn't a run's file with a speed is refused, saying why in words.
    #[test]
    fn refuses_a_file_without_a_speed_in_words() {
        let run: Json =
            serde_json::from_str(include_str!("../../e2e/fixtures/speeds/run.json")).unwrap();
        let with = |key: &str, value: Json| {
            let mut r = run.clone();
            r[key] = value;
            r.to_string()
        };
        let refused =
            |name: &str, text: &str| format!("{:#}", imported_speed(name, text).expect_err(text));
        let cases = [
            (
                include_str!("../../e2e/fixtures/speeds/broken/run.json").to_string(),
                "run.json isn't JSON, as a run's run.json, gradient.json or inversion.json is: \
                 EOF while parsing",
            ),
            (
                "{}".into(),
                "run.json holds no fields: it isn't a run's run.json, gradient.json or \
                 inversion.json",
            ),
            ("[1, 2]".into(), "run.json holds no fields"),
            (
                r#"{"mcells_per_second": 50, "order": 8}"#.into(),
                "run.json isn't a run's run.json, gradient.json or inversion.json: it has none \
                 of their fields",
            ),
            (
                include_str!("../../e2e/fixtures/speeds/old/run.json").to_string(),
                "run.json records no speed: a version of vibe-rations from before runs recorded \
                 theirs wrote it",
            ),
            (
                with("mcells_per_second", json!(0.0)),
                "run.json records 0 Mcell/s: its run was over too soon to be timed",
            ),
            (
                with("mcells_per_second", json!(-12.5)),
                "run.json records -12.5 Mcell/s, and a speed is more than 0",
            ),
            (
                with("mcells_per_second", json!("fast")),
                "run.json records a speed of \"fast\", which isn't a number",
            ),
            (
                with("mcells_per_second", json!(1e9)),
                "run.json records 1000000000 Mcell/s at order 8, which no run reaches",
            ),
            (
                with("order", json!(7)),
                "run.json records 35.45127909449362 Mcell/s at order 7, which no run reaches",
            ),
            (
                with("threads", json!(0)),
                "run.json records a run on no threads",
            ),
            (
                with("shared", json!(true)),
                "run.json's run shared its machine's CPU with other work (an inversion beside \
                 it on a run server), so its 35.45127909449362 Mcell/s is not the machine's",
            ),
            (
                with("subnormals", json!("flushed")),
                "run.json's run flushed subnormal numbers (--flush-subnormals), which takes up \
                 to a third less time on an Intel CPU than the runs the page times",
            ),
            (
                {
                    let mut r = run.clone();
                    r.as_object_mut().unwrap().remove("threads");
                    r.to_string()
                },
                "run.json records a speed without all it is of (the work, order, threads and \
                 loops): an older version of vibe-rations wrote it",
            ),
        ];
        for (text, words) in cases {
            let said = refused("run.json", &text);
            assert!(said.starts_with(words), "{said}\nnot: {words}");
        }
    }

    /// An imported speed is a profile of its own, `measured`, which says what it took from
    /// what; one kept that is no run's is refused, as the page's stored speeds are.
    #[test]
    fn an_imported_speed_stands_for_its_machine() {
        let run = imported_speed(
            "run.json",
            include_str!("../../e2e/fixtures/speeds/run.json"),
        )
        .unwrap();
        let record = serde_json::to_value(&run).unwrap();
        let m = imported_profile(&record).unwrap();
        assert_eq!(m.profile.id, "measured");
        assert_eq!(m.profile.name, "Measured (run.json, 4 threads)");
        assert_eq!(m.profile.kind, "cpu");
        assert_eq!(m.profile.speed, [run.timed.mcells_per_second; 2]);
        assert_eq!(m.profile.order, 8);
        // Its run's 4 threads say nothing of its machine's cores.
        assert_eq!(m.profile.cores, None);
        assert_eq!(m.profile.ram, None);
        assert_eq!(m.machine.as_deref(), Some("run.json"));
        assert_eq!(
            m.taken.as_deref(),
            Some("35.5 Mcell/s at order 8, 4 threads, AVX2 loops; from run.json")
        );
        assert_eq!(
            m.profile.source,
            "measured where run.json was written: 35.5 Mcell/s at order 8, 4 threads, AVX2 loops"
        );
        // It times a run as a profile at that speed does.
        let p = planned(include_str!("../../e2e/fixtures/tiny.toml"));
        let t = estimate_time(&p, Mode::Run, &m.profile, false).unwrap();
        assert_eq!(t.speed, [run.timed.mcells_per_second; 2]);
        // A GPU's, renamed: the card through its driver, the CPU beside it the consumer GPU's.
        let mut gpu = run.clone();
        gpu.timed.device = "opencl: NVIDIA GeForce GTX 1080".into();
        gpu.timed.kind = "gradient".into();
        gpu.timed.mcells_per_second = 512.0;
        gpu.from = "noether.json".into();
        let g = imported_profile(&serde_json::to_value(&gpu).unwrap()).unwrap();
        assert_eq!(g.profile.name, "Measured (noether.json, a GPU)");
        assert_eq!(g.profile.kind, "gpu");
        assert_eq!(g.drivers, ["opencl"]);
        let consumer = profile("gpu").unwrap();
        assert_eq!(g.profile.host_speed, consumer.host_speed);
        assert_eq!(
            g.taken.as_deref(),
            Some(
                "512 Mcell/s at order 8 on GTX 1080 through OpenCL; from noether.json (a \
                 gradient's)"
            )
        );
        // Kept, then edited by hand or by another version: nothing.
        for (key, value) in [
            ("mcells_per_second", json!(0.01)),
            ("mcells_per_second", json!(-3)),
            ("order", json!(5)),
            ("threads", json!(0)),
            ("kind", json!("shots")),
        ] {
            let mut r = record.clone();
            r[key] = value;
            assert!(imported_profile(&r).is_err(), "{key}");
        }
        let mut r = record.clone();
        r.as_object_mut().unwrap().remove("order");
        assert!(imported_profile(&r).is_err());
        assert!(imported_profile(&json!("run.json")).is_err());
    }

    /// Machines named short: no marks, vendors, generations, core counts or clocks.
    #[test]
    fn names_cpus_and_gpus_short() {
        for (long, short) in [
            (
                "Intel(R) Xeon(R) CPU E5-2620 v4 @ 2.10GHz",
                "Xeon E5-2620 v4",
            ),
            ("Intel(R) Core(TM) i7-8700K CPU @ 3.70GHz", "Core i7-8700K"),
            ("13th Gen Intel(R) Core(TM) i7-13700K", "Core i7-13700K"),
            ("AMD Ryzen 9 5950X 16-Core Processor", "Ryzen 9 5950X"),
            ("AMD EPYC 7763 64-Core Processor", "EPYC 7763"),
            (
                "AMD Ryzen Threadripper PRO 7995WX 96-Cores",
                "Ryzen Threadripper PRO 7995WX",
            ),
            (
                "AMD Ryzen 7 PRO 4750U with Radeon Graphics",
                "Ryzen 7 PRO 4750U",
            ),
            ("Apple M1 Max", "Apple M1 Max"),
            (
                "Raspberry Pi 4 Model B Rev 1.4",
                "Raspberry Pi 4 Model B Rev 1.4",
            ),
            (
                "CPU implementer 0x41, part 0xd0c",
                "CPU implementer 0x41, part 0xd0c",
            ),
        ] {
            assert_eq!(short_cpu(long), short, "{long}");
        }
        for (long, short) in [
            ("NVIDIA GeForce GTX 1080", "GTX 1080"),
            ("NVIDIA GeForce RTX 4090", "RTX 4090"),
            ("NVIDIA A100-SXM4-80GB", "A100-SXM4-80GB"),
            ("Tesla V100-PCIE-32GB", "Tesla V100-PCIE-32GB"),
            ("AMD Radeon RX 6800", "Radeon RX 6800"),
            ("Apple M1 Max", "Apple M1 Max"),
        ] {
            assert_eq!(short_gpu(long), short, "{long}");
        }
    }
}
