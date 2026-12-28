//! The command lines that run a configuration without the page ([`commands`]): here, on a
//! Mac, in the dev container, on a run server or over SSH, on the CPU or a GPU, checked
//! against the command line's own parser.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::path::Path;
use vibe_rations::memory::Preview;

use super::GIB;
use super::bundle::inside;
use super::estimate::{Mode, Rebuild};

/// Where a configuration's commands run: this machine, an Apple-silicon Mac natively (the
/// binary `just mac` builds), the repository's dev container, a machine running the run
/// server (`vibe-rations serve`), or a machine reached over SSH that runs the command line
/// itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    #[default]
    Here,
    Mac,
    Devcontainer,
    Server,
    Ssh,
}

/// How a target's runs reach its GPU (`--gpu`, as `run`, `gradient` and `invert` take it),
/// or none. Read from `"auto"`, `"cuda"`, `"opencl"` or `"none"`, or `true` (`auto`) and
/// `false`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Gpu {
    /// No GPU: the CPU steps it.
    #[default]
    None,
    /// `--gpu`: CUDA where it is, else OpenCL.
    Auto,
    /// `--gpu=cuda`: an NVIDIA GPU, its driver and CUDA's run-time compiler.
    Cuda,
    /// `--gpu=opencl`: any GPU whose driver brings OpenCL.
    Opencl,
}

impl<'de> Deserialize<'de> for Gpu {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Given {
            Yes(bool),
            Name(String),
        }
        Ok(match Option::<Given>::deserialize(d)? {
            None | Some(Given::Yes(false)) => Gpu::None,
            Some(Given::Yes(true)) => Gpu::Auto,
            Some(Given::Name(n)) => match n.as_str() {
                "none" => Gpu::None,
                "auto" => Gpu::Auto,
                "cuda" => Gpu::Cuda,
                "opencl" => Gpu::Opencl,
                _ => {
                    return Err(serde::de::Error::custom(format!(
                        "a GPU is auto, cuda, opencl or none, not {n:?}"
                    )));
                }
            },
        })
    }
}

impl Gpu {
    /// The flag that asks for it, none for the CPU.
    pub fn flag(self) -> Option<&'static str> {
        match self {
            Gpu::None => None,
            Gpu::Auto => Some("--gpu"),
            Gpu::Cuda => Some("--gpu=cuda"),
            Gpu::Opencl => Some("--gpu=opencl"),
        }
    }
}

/// The machine a configuration's commands are for ([`commands`]' `target`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Target {
    #[serde(default)]
    pub kind: Place,
    /// For `server`: an SSH destination (`user@host`, or a Host from ~/.ssh/config) or the
    /// server's URL; for `ssh`, an SSH destination.
    #[serde(default)]
    pub host: Option<String>,
    /// For `server` over SSH: the port `vibe-rations serve` listens on there (8088).
    #[serde(default)]
    pub port: Option<u16>,
    /// Step its runs on its GPU, as `--gpu` reaches it: forward runs, gradients replaying
    /// checkpoints, and inversions.
    #[serde(default)]
    pub gpu: Gpu,
    /// Its GPU's memory, in bytes (8 GiB when not given).
    #[serde(default)]
    pub gpu_memory: Option<u64>,
    /// The memory a run may take there, in bytes: more is warned of.
    #[serde(default)]
    pub ram: Option<u64>,
    #[serde(default)]
    pub cores: Option<usize>,
    /// For `ssh`: the directory there the run goes in, relative to the home directory
    /// (`vibe-rations/<name>` by default).
    #[serde(default)]
    pub dir: Option<String>,
}

impl Target {
    /// Reads `"here"` (any kind's name) or `{kind, host, port, gpu, gpu_memory, ram, cores,
    /// dir}`; none is here.
    pub fn from_json(v: &Json) -> Result<Self> {
        Ok(match v {
            Json::Null => Target::default(),
            Json::String(_) => Target {
                kind: serde_json::from_value(v.clone()).with_context(|| {
                    format!("a target is here, mac, devcontainer, server or ssh, not {v}")
                })?,
                ..Target::default()
            },
            _ => serde_json::from_value(v.clone()).context("a target is {kind, host, …}")?,
        })
    }
}

/// One step of running a configuration without the page ([`commands`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// `prepare`, `plan`, `run`, `follow` or `fetch`, in that order.
    pub group: String,
    /// What it does, for people.
    pub what: String,
    /// A command line for a POSIX shell (bash, zsh).
    pub command: String,
    /// What may go wrong: more memory than the machine has, a flag it can't take.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// Whether it belongs in a script of the steps (run.sh): not the ones to watch a run by
    /// hand, or that block until Ctrl-C.
    pub script: bool,
}

/// The run server's image, as `just remote-up` starts it.
const IMAGE: &str = "ghcr.io/vehagn/vibe-rations:main";
/// A run's id on the run server, as the run step keeps it in the shell: one copied into
/// another shell, where `id` isn't set, says so rather than sending an empty id.
const ID: &str = "\"${id:?the id of the run, as remote list shows it}\"";

/// The command lines that run a configuration saved as `file` without the page, in groups:
/// `prepare` (build, start a server, copy files), `plan` (allocating nothing), `run`,
/// `follow` and `fetch`, each with what it does, whether it belongs in a script, and a
/// warning where there is one. `input` is JSON:
///
/// - `file`: the configuration, as the commands name it (`run.toml` by default);
/// - `example`: whether it is one of the repository's examples, as the checkout has it: on a
///   Mac or in the dev container, which run from the checkout's root, it is `examples/<file>`
///   there. Without it, their plan step says where the configuration and its model files go;
/// - `mode`: what to run ([`Mode::from_json`]), with for a gradient `observed` (its traces'
///   directory as the commands name it, `observed` by default) and `balance`, and for an
///   inversion `observed` as its `[inversion]` names it, to copy over SSH;
/// - `target`: where ([`Target::from_json`]);
/// - `threads`, `out` (where results go here), `quiet`, `keep_awake` (`caffeinate -i`, on by
///   default on a Mac), `flush_subnormals` (`--flush-subnormals` where the run steps on the
///   CPU, [`flushing`]);
/// - `run`: the id of a run already on the target's server (the page's), to follow and fetch
///   instead of starting one;
/// - `files`: the model files the configuration names (`modelFiles`), to copy;
/// - `truth`: for a synthetic inversion, the true model's configuration, whose traces are the
///   observed ones ([`synthetic`]);
/// - `plan`: its plan (`plan`'s JSON), to warn of more memory than the target has.
///
/// A target with a GPU steps every run there that can ([`on_the_gpu`]): forward runs, gradients
/// that replay checkpoints, and inversions, with `--cpu` for the CPU taking shots too where the
/// mode asks. `--gpu`, `--shots`, gradients and inversions can't go through the run server
/// (`run --remote` takes forward runs of every source at once), so for a server they go over
/// SSH, in tmux. For the server `--threads` goes on the line that starts it, where the work is
/// done.
pub fn commands(input: &Json) -> Result<Json> {
    let file = input["file"]
        .as_str()
        .filter(|f| !f.is_empty())
        .unwrap_or("run.toml");
    let mode = Mode::from_json(&input["mode"])?;
    let target = Target::from_json(&input["target"])?;
    let from_checkout = matches!(target.kind, Place::Mac | Place::Devcontainer);
    let example = input["example"].as_bool().unwrap_or(false);
    let in_examples = format!("examples/{file}");
    let file = if from_checkout && example {
        in_examples.as_str()
    } else {
        file
    };
    let plan: Option<Preview> = match &input["plan"] {
        Json::Null => None,
        p => Some(serde_json::from_value(p.clone()).context("the plan must be plan's JSON")?),
    };
    let threads = match &input["threads"] {
        Json::Null => None,
        t => Some(
            t.as_u64()
                .filter(|&n| n > 0)
                .with_context(|| format!("threads is a whole number above 0, not {t}"))?,
        ),
    };
    let text = |key: &str| input[key].as_str().filter(|s| !s.is_empty());
    let files: Vec<&str> = input["files"]
        .as_array()
        .map(|a| a.iter().filter_map(Json::as_str).collect())
        .unwrap_or_default();
    let (gpu, gpu_note) = on_the_gpu(mode, &target);
    let (flush, flush_note) = flushing(
        input["flush_subnormals"].as_bool().unwrap_or(false),
        gpu,
        &target,
    );
    let options = Options {
        file,
        example,
        name: run_name(file),
        mode,
        gpu,
        gpu_note,
        observed: input["mode"]["observed"].as_str().unwrap_or("observed"),
        observed_given: input["mode"]["observed"].is_string(),
        balance: input["mode"]["balance"].as_bool().unwrap_or(false),
        threads,
        flush,
        flush_note,
        out: text("out"),
        quiet: input["quiet"].as_bool().unwrap_or(false),
        keep_awake: input["keep_awake"]
            .as_bool()
            .unwrap_or(target.kind == Place::Mac),
        run: text("run"),
        truth: text("truth"),
        files,
    };
    let mut steps = match target.kind {
        Place::Here | Place::Mac | Place::Devcontainer => local(&options, &target),
        Place::Server => server(&options, &target),
        Place::Ssh => over_ssh(&options, &target, None),
    };
    warn(&mut steps, &options, &target, plan.as_ref());
    Ok(serde_json::to_value(steps)?)
}

/// What [`commands`] read, for each place.
#[derive(Clone)]
struct Options<'a> {
    file: &'a str,
    /// One of the repository's examples, as the checkout has it.
    example: bool,
    /// The run's name: its tmux session and results' directory.
    name: String,
    mode: Mode,
    /// The GPU the run steps on, and why not the one the target has, where it doesn't.
    gpu: Gpu,
    gpu_note: Option<String>,
    /// A gradient's traces as the commands name them, or an inversion's as `[inversion]`
    /// names them (relative to the configuration), and whether they were given.
    observed: &'a str,
    observed_given: bool,
    balance: bool,
    threads: Option<u64>,
    /// `--flush-subnormals` on the lines that step on the CPU, and why it was asked for and
    /// left out, or where it may be refused.
    flush: bool,
    flush_note: Option<String>,
    out: Option<&'a str>,
    quiet: bool,
    keep_awake: bool,
    run: Option<&'a str>,
    truth: Option<&'a str>,
    files: Vec<&'a str>,
}

/// Whether the commands flush subnormal numbers, when `asked`, and what the run step says of
/// it. Only a CPU stepping in the process that was given the option flushes (the program's
/// `flushing_fits`): a GPU keeps them at no cost, so a run on one, and an inversion's shots
/// beside one, leave it out, as a Mac does, whose CPU hasn't the flags. A run server takes it
/// on the line that starts it ([`server`]). Elsewhere the steps can't know the CPU, which the
/// program refuses in words where it isn't an x86-64 one under Linux; the dev container on an
/// Apple-silicon Mac is such a place.
fn flushing(asked: bool, gpu: Gpu, target: &Target) -> (bool, Option<String>) {
    if !asked {
        return (false, None);
    }
    if gpu != Gpu::None {
        return (
            false,
            Some(
                "--flush-subnormals is left out: a GPU keeps subnormal numbers, and loses no \
                 time by them."
                    .into(),
            ),
        );
    }
    match target.kind {
        Place::Mac => (
            false,
            Some(
                "--flush-subnormals is left out: it sets flags of an x86-64 CPU under Linux, \
                 which a Mac hasn't."
                    .into(),
            ),
        ),
        Place::Devcontainer => (
            true,
            Some(
                "--flush-subnormals needs an x86-64 CPU under Linux: in the dev container on an \
                 Apple-silicon Mac it is refused."
                    .into(),
            ),
        ),
        _ => (true, None),
    }
}

/// A name for a run of `file`: its stem in letters, digits, `-` and `_` (tmux takes no dots).
pub(super) fn run_name(file: &str) -> String {
    let stem = Path::new(file)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if name.trim_matches('-').is_empty() {
        "run".into()
    } else {
        name
    }
}

fn step(group: &str, what: impl Into<String>, command: String, script: bool) -> Step {
    Step {
        group: group.into(),
        what: what.into(),
        command,
        warning: None,
        script,
    }
}

/// Words for a POSIX shell, each quoted where it must be; [`ID`] as it is.
fn shell(words: &[String]) -> String {
    words
        .iter()
        .map(|w| if w == ID { w.clone() } else { quote(w) })
        .collect::<Vec<_>>()
        .join(" ")
}

fn words(w: &[&str]) -> Vec<String> {
    w.iter().map(|s| s.to_string()).collect()
}

impl Options<'_> {
    /// The command line's arguments for the run itself, after the program's name: `run`
    /// (with `--shots`), `gradient` or `invert`, the flags (`--gpu` as [`Options::gpu`]
    /// says, with an inversion's `--cpu`), the file last.
    fn arguments(&self, threads: Option<u64>, out: Option<&str>) -> Vec<String> {
        let mut a: Vec<String> = Vec::new();
        let gpu = self.gpu.flag().map(String::from);
        match self.mode {
            Mode::Run | Mode::Shots => {
                a.push("run".into());
                if self.mode == Mode::Shots {
                    a.push("--shots".into());
                }
                a.extend(gpu);
            }
            Mode::Gradient(r) => {
                a.push("gradient".into());
                match r {
                    Rebuild::Checkpoints => {}
                    Rebuild::Reconstruct => a.push("--reconstruct".into()),
                    Rebuild::Surface => a.push("--surface".into()),
                }
                a.extend(["--observed".into(), self.observed.into()]);
                if self.balance {
                    a.push("--balance".into());
                }
                a.extend(gpu);
            }
            Mode::Invert { cpu, .. } => {
                a.push("invert".into());
                let beside = gpu.is_some() && cpu;
                a.extend(gpu);
                if beside {
                    a.push("--cpu".into());
                }
            }
        }
        if let Some(n) = threads {
            a.extend(["--threads".into(), n.to_string()]);
        }
        if self.flush {
            a.push("--flush-subnormals".into());
        }
        if let Some(o) = out {
            a.extend(["--out".into(), o.into()]);
        }
        // Only `run` reports progress it can be told to keep quiet.
        if self.quiet && matches!(self.mode, Mode::Run | Mode::Shots) {
            a.push("--quiet".into());
        }
        a.push(self.file.into());
        a
    }

    /// What the run step does, for people.
    fn doing(&self) -> String {
        match self.mode {
            Mode::Run => "Run it".into(),
            Mode::Shots => "Run each source as a shot of its own, in shot-NNN directories".into(),
            Mode::Gradient(_) => format!(
                "The misfit's gradient against the observed traces in {}",
                self.observed
            ),
            Mode::Invert { .. } => "Invert the observed traces, as [inversion] says".into(),
        }
    }

    /// What the run step says of the observed traces a gradient or an inversion reads, which
    /// no step makes but from a true model, and whether it belongs in a script: not a
    /// gradient's whose traces weren't named.
    fn observed_note(&self) -> Option<(String, bool)> {
        if self.truth.is_some() {
            return None;
        }
        Some(match self.mode {
            Mode::Gradient(_) if !self.observed_given => (
                format!(
                    "Name the observed traces' directory (File and flags, Observed traces), a \
                     .npy per component recorded as `run` writes them, in place of {}: until \
                     then this is left out of a script.",
                    self.observed
                ),
                false,
            ),
            Mode::Gradient(_) => (
                format!(
                    "It reads the observed traces in {}, a .npy per component recorded as `run` \
                     writes them, which these steps don't make: put them there first.",
                    self.observed
                ),
                true,
            ),
            Mode::Invert { .. } => (
                format!(
                    "It reads the observed traces its [inversion] names{}, \
                     shot-NNN/<component>.npy as `run --shots` writes them, which these steps \
                     don't make: put them there first, or make them from a true model (the FWI \
                     tab's two files).",
                    if self.observed_given {
                        format!(" ({})", self.observed)
                    } else {
                        String::new()
                    }
                ),
                true,
            ),
            _ => return None,
        })
    }

    /// The true model's traces, which a synthetic inversion's observed ones are: the
    /// arguments, after the program's name, and what it does.
    fn observed_from_truth(&self) -> Option<(Vec<String>, &'static str)> {
        let truth = self.truth?;
        Some(match self.mode {
            Mode::Invert { .. } => (
                words(&["run", "--shots", truth]),
                "The observed traces, a shot per source, from the true model",
            ),
            Mode::Gradient(_) => (
                words(&["run", truth]),
                "The observed traces, every source at once, from the true model",
            ),
            _ => return None,
        })
    }
}

/// Here, on a Mac natively, or in the dev container: plan, then run.
fn local(o: &Options, target: &Target) -> Vec<Step> {
    let place = target.kind;
    // The program, or the dev container's recipe, with the words it takes.
    let program = |args: Vec<String>| -> Vec<String> {
        match place {
            Place::Devcontainer => {
                let mut w = words(&["just", "in"]);
                // The recipes: run, plan and invert take the file first, gradient the
                // observed traces' directory after it.
                let (sub, rest) = args.split_first().expect("a subcommand");
                let mut rest = rest.to_vec();
                let file = rest.pop().expect("a file");
                w.push(sub.clone());
                w.push(file);
                if sub == "gradient" {
                    let at = rest
                        .iter()
                        .position(|a| a == "--observed")
                        .expect("observed");
                    rest.remove(at);
                    w.push(rest.remove(at));
                }
                w.extend(rest);
                w
            }
            Place::Mac => [vec!["out/mac/vibe-rations".to_string()], args].concat(),
            _ => [vec!["vibe-rations".to_string()], args].concat(),
        }
    };
    let awake = |w: Vec<String>| -> Vec<String> {
        if o.keep_awake {
            [words(&["caffeinate", "-i"]), w].concat()
        } else {
            w
        }
    };
    let mut steps = Vec::new();
    if place == Place::Mac {
        steps.push(step(
            "prepare",
            "Build the command line for macOS into out/mac/vibe-rations, in the dev container \
             (from the repository's checkout on the Mac, where what follows runs too)",
            "just in mac".into(),
            true,
        ));
    }
    if let Some((args, what)) = o.observed_from_truth() {
        steps.push(step("prepare", what, shell(&awake(program(args))), true));
    }
    let mut what = "Plan it, allocating nothing: time step, accuracy, memory and disk".to_string();
    if matches!(place, Place::Mac | Place::Devcontainer) && !o.example {
        what += &format!(
            ", from the checkout's root: put {} there, and the model files it names where it \
             names them from its directory",
            o.file
        );
    }
    steps.push(step(
        "plan",
        what,
        shell(&program(words(&["plan", o.file]))),
        true,
    ));
    let mut what = o.doing();
    match place {
        Place::Mac => what += ", natively on the Mac",
        Place::Devcontainer => {
            what += ", in the dev container, from the repository's checkout on the host (inside \
                     the container, leave out `in`)"
        }
        _ => {}
    }
    if o.keep_awake {
        what += "; caffeinate keeps the Mac awake until it finishes";
    }
    let mut run = step(
        "run",
        what,
        shell(&awake(program(o.arguments(o.threads, o.out)))),
        true,
    );
    let mut warnings = Vec::new();
    // Every word it hands `just in`: the file, where results go, the traces.
    let odd: Vec<&str> = [
        Some(o.file),
        o.out,
        matches!(o.mode, Mode::Gradient(_)).then_some(o.observed),
        o.truth,
    ]
    .into_iter()
    .flatten()
    .filter(|w| *w != quote(w))
    .collect();
    if place == Place::Devcontainer && !odd.is_empty() {
        warnings.push(format!(
            "`just in` passes words on unquoted: rename {} without spaces or quotes.",
            odd.join(", ")
        ));
    }
    warnings.extend(o.gpu_note.clone());
    if let Some((note, script)) = o.observed_note() {
        warnings.push(note);
        run.script = script;
    }
    if !warnings.is_empty() {
        run.warning = Some(warnings.join(" "));
    }
    steps.push(run);
    steps
}

/// The GPU `mode` steps on at `target`, and why not the one the target has, where it doesn't:
/// the dev container sees none; a Mac's (Apple's) is reached through OpenCL only, and has no
/// double precision, in which a gradient's correlations are summed, so it takes forward runs
/// only, and not bit for bit; a gradient rebuilding the forward wavefield (`--reconstruct`,
/// `--surface`) takes the CPU, since a GPU replays checkpoints. Everything else steps there:
/// forward runs, gradients with checkpoints and inversions (whatever `reconstruct` says).
fn on_the_gpu(mode: Mode, target: &Target) -> (Gpu, Option<String>) {
    let wanted = target.gpu;
    if wanted == Gpu::None {
        return (Gpu::None, None);
    }
    let cpu = |why: &str| (Gpu::None, Some(why.to_string()));
    match (target.kind, mode) {
        (Place::Devcontainer, _) => cpu("The dev container sees no GPU: this runs on its CPU."),
        (Place::Mac, _) if wanted == Gpu::Cuda => cpu(
            "A Mac has no NVIDIA GPU for CUDA: this runs on its CPU (its own GPU takes forward \
             runs through OpenCL).",
        ),
        (Place::Mac, Mode::Gradient(_) | Mode::Invert { .. }) => cpu(
            "A Mac's GPU has no double precision, in which a gradient's correlations are \
             summed, so it takes forward runs only: this runs on its CPU.",
        ),
        (Place::Mac, _) => (
            wanted,
            Some(
                "Through Apple's OpenCL the results are within about 2 × 10⁻⁵ of their peak of \
                 the CPU's, not the same bit for bit."
                    .into(),
            ),
        ),
        (_, mode) if !mode.on_gpu() => cpu(
            "On a GPU a gradient replays checkpoints (gradient --gpu takes neither \
             --reconstruct nor --surface): this rebuilds on the CPU. Choose checkpoints to \
             step it on the GPU.",
        ),
        _ => (wanted, None),
    }
}

/// Through the run server: started there, then the run sent to it, followed and fetched.
/// What it can't take goes over SSH instead.
fn server(o: &Options, target: &Target) -> Vec<Step> {
    let host = target.host.as_deref().filter(|h| !h.is_empty());
    let url = host.filter(|h| h.starts_with("http://") || h.starts_with("https://"));
    let why = match o.mode {
        Mode::Shots => Some("--shots"),
        Mode::Gradient(_) => Some("a gradient"),
        Mode::Invert { .. } => Some("an inversion"),
        Mode::Run if o.gpu != Gpu::None => Some("--gpu"),
        Mode::Run => None,
    };
    if let Some(why) = why {
        let reason = format!(
            "The run server takes forward runs of every source at once (`run --remote`), not \
             {why}: this goes over SSH and runs the command line there, in tmux"
        );
        let ssh = Target {
            kind: Place::Ssh,
            host: if url.is_some() {
                None
            } else {
                host.map(String::from)
            },
            ..target.clone()
        };
        return over_ssh(o, &ssh, Some(reason));
    }
    let t = url.or(host).unwrap_or("user@host").to_string();
    let ssh_host = if url.is_some() { None } else { Some(t.clone()) };
    // The server's port there, for a tunnel this opens.
    let port: Vec<String> = match (ssh_host.is_some(), target.port) {
        (true, Some(p)) if p != 8088 => words(&["--port", &p.to_string()]),
        _ => Vec::new(),
    };
    let id = o.run.map_or(ID.to_string(), String::from);
    let remote = |action: &[&str]| -> Vec<String> {
        let mut w = words(&["vibe-rations", "remote", &t]);
        w.extend(port.iter().cloned());
        w.extend(words(action));
        w
    };
    let mut steps = Vec::new();
    // The port the server listens on there, which its container publishes.
    let there = target.port.unwrap_or(8088);
    if let Some(h) = &ssh_host {
        // As `just remote-up` starts it, written out: the steps run without the checkout.
        let config = "data=vibe-rations; [ -r /etc/vibe-rations.conf ] && . \
                      /etc/vibe-rations.conf;";
        let container = format!(
            "docker run -d --name vibe-rations --restart unless-stopped -p \
             127.0.0.1:{there}:8088 -v \"$data\":/data {IMAGE}"
        );
        let mut start = match (o.threads, o.flush) {
            (None, false) => {
                let mut s = step(
                    "prepare",
                    "Start the run server there if it isn't running, as `just remote-up` does \
                     (Docker there)",
                    shell(&words(&[
                        "ssh",
                        h,
                        &format!("{config} docker start vibe-rations 2>/dev/null || {container}"),
                    ])),
                    true,
                );
                if there != 8088 {
                    s.warning = Some(format!(
                        "A vibe-rations container there already keeps the port it was started \
                         with: remove it (docker rm -f vibe-rations) to serve on {there}."
                    ));
                }
                s
            }
            (threads, flush) => {
                let mut options = String::new();
                let mut with = Vec::new();
                if let Some(n) = threads {
                    options += &format!(" --threads {n}");
                    with.push(format!("{n} threads"));
                }
                if flush {
                    options += " --flush-subnormals";
                    with.push("subnormal numbers flushed".into());
                }
                let serve = format!(
                    "{config} docker rm -f vibe-rations; {container}{options} serve \
                     --listen 0.0.0.0:8088 --data /data --page /srv/page"
                );
                let mut s = step(
                    "prepare",
                    format!(
                        "Start the run server there with {} (as `just remote-up` does)",
                        with.join(" and ")
                    ),
                    shell(&words(&["ssh", h, &serve])),
                    true,
                );
                s.warning = Some(
                    "This replaces the server running there: runs in progress on it stop.".into(),
                );
                s
            }
        };
        if url.is_none() && host.is_none() {
            start.warning = Some("Put the machine's SSH name in place of user@host.".into());
        }
        steps.push(start);
    }
    steps.push(step(
        "plan",
        "Plan it here, allocating nothing: time step, accuracy, memory (against this machine's; \
         the server sets it up against its own) and disk",
        shell(&words(&["vibe-rations", "plan", o.file])),
        true,
    ));
    let mut started_with = Vec::new();
    if let Some(u) = url {
        if o.threads.is_some() {
            started_with.push(format!(
                "The server at {u} steps with the threads it was started with (`vibe-rations \
                 --threads N serve` there)."
            ));
        }
        if o.flush {
            started_with.push(format!(
                "The server at {u} flushes subnormal numbers only if it was started with \
                 `vibe-rations --flush-subnormals serve`."
            ));
        }
    }
    let threads = (!started_with.is_empty()).then(|| started_with.join(" "));
    // A run already there is followed and fetched; else one is started.
    if o.run.is_none() {
        let mut send = words(&["vibe-rations", "run", "--remote", &t]);
        send.extend(port.iter().cloned());
        send.extend(words(&["--detach", o.file]));
        steps.push(step(
            "run",
            "Start it on the server, headless: it prints the run's id, kept here as $id, and \
             carries on there if this machine sleeps or goes offline",
            format!("id=$({})", shell(&send)),
            true,
        ));
        steps.last_mut().expect("the run").warning = threads;
    }
    let (this, its) = if o.run.is_some() {
        ("this run", "this run's")
    } else {
        ("it", "its")
    };
    steps.push(step(
        "follow",
        "Every run on the server, with its progress",
        shell(&remote(&["list"])),
        false,
    ));
    // Into out/NAME, as over SSH, not out/<the run's id>.
    let out = o.out.map_or(format!("out/{}", o.name), String::from);
    let mut attach = remote(&["attach", &id, "--out", &out]);
    if o.quiet {
        attach.push("--quiet".into());
    }
    steps.push(step(
        "follow",
        format!("Follow {this} until it finishes, then fetch {its} results into {out}"),
        shell(&attach),
        true,
    ));
    if let Some(h) = &ssh_host {
        let forward = format!("8089:127.0.0.1:{there}");
        steps.push(step(
            "follow",
            "Watch it in the web page: open http://localhost:8089 while this runs (Ctrl-C \
             closes it; `just tunnel` does the same)",
            shell(&words(&[
                "ssh",
                "-N",
                "-o",
                "ExitOnForwardFailure=yes",
                "-L",
                &forward,
                h,
            ])),
            false,
        ));
    }
    steps.push(step(
        "fetch",
        format!("Fetch {its} results into {out} once it has finished, without following it"),
        shell(&remote(&["fetch", &id, "--out", &out])),
        false,
    ));
    steps.push(step(
        "fetch",
        format!("Stop {this} and delete it with its files"),
        shell(&remote(&["cancel", &id])),
        false,
    ));
    steps
}

/// Over SSH: the files copied there, planned there, the run started in tmux, waited for, and
/// its results copied back. `reason`: why a server's run goes this way.
///
/// The configuration and its model files are copied relative to its own directory, so it is
/// at the top of the run's directory there whatever it is called here (`rsync -R` starts each
/// path at its `/./`). In tmux the run's output goes to `out/NAME/output.log` and its exit
/// status to `out/NAME/exit-status`, so that the wait fails with them, and the steps run
/// again start no second run while one has started there.
fn over_ssh(o: &Options, target: &Target, reason: Option<String>) -> Vec<Step> {
    let host = target
        .host
        .as_deref()
        .filter(|h| !h.is_empty())
        .unwrap_or("user@host");
    let dir = target
        .dir
        .clone()
        .filter(|d| !d.is_empty())
        .unwrap_or(format!("vibe-rations/{}", o.name));
    let name = &o.name;
    let remote_out = format!("out/{name}");
    let local_out = o.out.map_or(remote_out.clone(), String::from);
    let (log, status) = (
        format!("{remote_out}/output.log"),
        format!("{remote_out}/exit-status"),
    );

    // The configuration there, at the top of the run's directory.
    let file = Path::new(o.file);
    let base = normal(file.parent().unwrap_or(Path::new("")));
    let there = file
        .file_name()
        .map_or(o.file.to_string(), |f| f.to_string_lossy().into_owned());
    let from_base = |rel: &Path| -> String {
        let rel = normal(rel).to_string_lossy().into_owned();
        if base.as_os_str().is_empty() {
            rel
        } else {
            format!("{}/./{rel}", base.display())
        }
    };
    // What the run reads: the model files (and an inversion's observed traces) relative to the
    // configuration; the true model's configuration and a gradient's traces as the commands
    // name them, relative to where they run, which is where they run there too.
    let mut copy = vec![from_base(Path::new(&there))];
    let mut outside = Vec::new();
    let mut take = |path: &str, relative_to_it: bool| {
        if inside(path) {
            copy.push(if relative_to_it {
                from_base(Path::new(path))
            } else {
                normal(Path::new(path)).to_string_lossy().into_owned()
            });
        } else {
            outside.push(path.to_string());
        }
    };
    for f in &o.files {
        take(f, true);
    }
    let mut warnings = Vec::new();
    match (o.truth, o.mode) {
        (Some(t), _) => take(t, false),
        (None, Mode::Gradient(_)) if o.observed_given => take(o.observed, false),
        (None, Mode::Invert { .. }) if o.observed_given => take(o.observed, true),
        (None, Mode::Invert { .. }) => warnings.push(
            "Copy the observed traces its [inversion] names there too, at the same path \
             relative to it."
                .to_string(),
        ),
        _ => {}
    }
    let mut steps = Vec::new();
    let mut mkdir = step(
        "prepare",
        format!("A directory for it on {host}"),
        shell(&words(&[
            "ssh",
            host,
            &shell(&words(&["mkdir", "-p", &dir])),
        ])),
        true,
    );
    let mut first = Vec::new();
    if let Some(r) = reason {
        first.push(format!("{r}."));
    }
    if host == "user@host" {
        first.push("Put the machine's SSH name in place of user@host.".into());
    }
    if !first.is_empty() {
        mkdir.warning = Some(first.join(" "));
    }
    steps.push(mkdir);
    let mut rsync = words(&["rsync", "-aR"]);
    rsync.extend(copy);
    rsync.push(format!("{host}:{dir}/"));
    let mut sync = step(
        "prepare",
        "Copy the configuration there, with its model files at their paths relative to it",
        shell(&rsync),
        true,
    );
    if !outside.is_empty() {
        warnings.push(format!(
            "{} {} outside this directory: copy {} there by hand, where the run looks for {}.",
            outside.join(", "),
            if outside.len() == 1 { "lies" } else { "lie" },
            if outside.len() == 1 { "it" } else { "them" },
            if outside.len() == 1 { "it" } else { "them" },
        ));
    }
    if !warnings.is_empty() {
        sync.warning = Some(warnings.join(" "));
    }
    steps.push(sync);
    let program = |args: Vec<String>| shell(&[vec!["vibe-rations".to_string()], args].concat());
    steps.push(step(
        "plan",
        "Plan it there, allocating nothing: time step, accuracy, memory (against that \
         machine's) and disk; a vibe-rations missing from that machine's PATH shows here",
        shell(&words(&[
            "ssh",
            host,
            &format!(
                "cd {} && {}",
                quote(&dir),
                program(words(&["plan", &there]))
            ),
        ])),
        true,
    ));
    let mut job = Vec::new();
    if let Some((args, _)) = o.observed_from_truth() {
        job.push(program(args));
    }
    let run_there = Options {
        file: &there,
        ..o.clone()
    };
    job.push(program(run_there.arguments(o.threads, Some(&remote_out))));
    // Its output and exit status kept, for the wait and for anyone who looks there later.
    let job = format!(
        "{{ {}; echo $? > {}; }} 2>&1 | tee {}",
        job.join(" && "),
        quote(&status),
        quote(&log)
    );
    // tmux takes a session's name as the start of another's unless it begins with `=`.
    let session = format!("={name}");
    let tmux = format!(
        "cd {dir} && mkdir -p {out} && if [ -e {status} ] || tmux has-session -t {session} \
         2>/dev/null; then echo {started}; else tmux new -d -s {name} {job}; fi",
        dir = quote(&dir),
        out = quote(&remote_out),
        status = quote(&status),
        session = quote(&session),
        name = quote(name),
        started = quote(&format!(
            "{name} has started there already: waiting for it (to run it again, delete {status} \
             there first)"
        )),
        job = quote(&job),
    );
    let mut what = format!(
        "{} there, in tmux, which keeps it going when you disconnect, its output in {log}",
        o.doing()
    );
    if o.truth.is_some() {
        what += ", after the observed traces from the true model";
    }
    let mut run = step("run", what, shell(&words(&["ssh", host, &tmux])), true);
    let mut warnings: Vec<String> = o.gpu_note.iter().cloned().collect();
    // Nothing waited for or fetched, in a script, of a run left out of it.
    let mut scripted = true;
    if let Some((note, script)) = o.observed_note() {
        warnings.push(note);
        scripted = script;
    }
    run.script = scripted;
    if !warnings.is_empty() {
        run.warning = Some(warnings.join(" "));
    }
    steps.push(run);
    steps.push(step(
        "follow",
        "Watch it (Ctrl-b d leaves it running)",
        shell(&words(&[
            "ssh", "-t", host, "tmux", "attach", "-t", &session,
        ])),
        false,
    ));
    let wait = format!(
        "cd {dir} && while tmux has-session -t {session} 2>/dev/null; do sleep 10; done; s=$(cat \
         {status} 2>/dev/null || echo 1); [ \"$s\" = 0 ] || {{ tail -n 20 {log}; echo \"{name} \
         failed there (exit $s): its output is in {dir}/{log}\" >&2; exit 1; }}",
        dir = quote(&dir),
        session = quote(&session),
        name = quote(name),
        status = quote(&status),
        log = quote(&log),
    );
    steps.push(step(
        "follow",
        "Wait until it finishes, and fail with the end of its output if it failed (run again, \
         this and what follows pick it up where they left off)",
        shell(&words(&["ssh", host, &wait])),
        scripted,
    ));
    steps.push(step(
        "fetch",
        format!("Copy its results back into {local_out}, with its output"),
        format!(
            "{} && {}",
            shell(&words(&["mkdir", "-p", &local_out])),
            shell(&words(&[
                "rsync",
                "-a",
                &format!("{host}:{dir}/{remote_out}/"),
                &format!("{local_out}/"),
            ]))
        ),
        scripted,
    ));
    steps
}

/// `path` without its `.` components: `./m/vp.npy` is `m/vp.npy`, as the run reads it.
pub(super) fn normal(path: &Path) -> std::path::PathBuf {
    path.components()
        .filter(|c| *c != std::path::Component::CurDir)
        .collect()
}

/// Warnings on the run step: more memory than the target has, on its CPU (with `--cpu` the
/// CPU's gradients beside the inversion's, as `invert` checks) or its GPU (the plan's for the
/// mode), more threads than cores, an inversion without `[inversion]` or rebuilding otherwise
/// than it says, or on a GPU, which replays checkpoints whatever it says.
fn warn(steps: &mut [Step], o: &Options, target: &Target, plan: Option<&Preview>) {
    let mut found = Vec::new();
    if o.file.starts_with('~') {
        found.push(format!(
            "Name {} relative to where these run, or in full: a quoted ~ isn't expanded.",
            o.file
        ));
    }
    if let (Mode::Gradient(Rebuild::Surface), Some(why)) = (
        o.mode,
        plan.and_then(|p| p.memory.gradient.surface_refused.as_ref()),
    ) {
        found.push(format!(
            "--surface is refused on this grid ({why}): leave it out, or take --reconstruct."
        ));
    }
    if let (Some(n), Some(cores)) = (o.threads, target.cores)
        && n > cores as u64
    {
        found.push(format!(
            "{n} threads on {cores} cores: more than one a core gains nothing."
        ));
    }
    found.extend(o.flush_note.clone());
    let on_gpu = o.gpu != Gpu::None;
    if let Some(p) = plan {
        match (o.mode, &p.memory.invert) {
            (Mode::Invert { .. }, None) => found.push(match &p.memory.invert_refused {
                Some(why) => format!("invert refuses its [inversion]: {why}."),
                None => "The configuration has no [inversion] section to invert by.".into(),
            }),
            (Mode::Invert { reconstruct, .. }, Some(i))
                if on_gpu && reconstruct.unwrap_or(i.reconstructs) =>
            {
                found.push(
                    "On the GPU the gradients replay checkpoints, whatever reconstruct says."
                        .into(),
                )
            }
            (
                Mode::Invert {
                    reconstruct: Some(r),
                    ..
                },
                Some(i),
            ) if r != i.reconstructs => found.push(format!(
                "The configuration says reconstruct = {}: set [inversion] reconstruct = {r} \
                     in it for this.",
                i.reconstructs
            )),
            _ => {}
        }
        // With the CPU beside the GPU its gradient runs are held beside the inversion's.
        let beside = match o.mode {
            Mode::Invert { cpu: true, .. } if on_gpu => p.memory.gradient.checkpoints.peak,
            _ => 0,
        };
        if let (Some(need), Some(ram)) = (o.mode.peak(p), target.ram)
            && need + beside > ram
        {
            let [need, ram] = vibe_rations::memory::human_pair(need + beside, ram);
            let with = if beside > 0 {
                ", with the CPU's gradients beside the GPU's"
            } else {
                ""
            };
            found.push(format!(
                "It needs {need} of memory{with}, more than the {ram} there."
            ));
        }
        let gpu_memory = target.gpu_memory.unwrap_or(8 * GIB);
        let on_card = match o.mode {
            Mode::Run | Mode::Shots => Some(p.memory.gpu_device),
            Mode::Gradient(_) => Some(p.memory.gradient.gpu_device),
            Mode::Invert { .. } => p.memory.invert.as_ref().map(|i| i.gpu_device),
        };
        if let Some(need) = on_card.filter(|&n| on_gpu && n > gpu_memory) {
            let [need, has] = vibe_rations::memory::human_pair(need, gpu_memory);
            found.push(format!("It needs {need} on the GPU, more than its {has}."));
        }
    }
    if found.is_empty() {
        return;
    }
    if let Some(run) = steps.iter_mut().find(|s| s.group == "run") {
        let mut all: Vec<String> = run.warning.take().into_iter().collect();
        all.extend(found);
        run.warning = Some(all.join(" "));
    }
}

/// A word for a POSIX shell: as it is if it is safe, else in single quotes.
fn quote(word: &str) -> String {
    let safe = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-/@:+=,%".contains(c));
    if safe {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::testing::*;
    use crate::settings::{bundle, estimate_time, profile};
    use serde_json::json;

    fn lines(steps: &[Step]) -> Vec<&str> {
        steps.iter().map(|s| s.command.as_str()).collect()
    }

    /// Whether a quoted word is a command line given to another (ssh's remote command,
    /// tmux's), rather than a name with a space in it.
    fn nested(word: &str, quoted: bool) -> bool {
        quoted
            && ["cd ", "mkdir ", "while ", "data=", "vibe-rations ", "{ "]
                .iter()
                .any(|start| word.starts_with(start))
    }

    /// A command line's words as a POSIX shell splits them, its operators (`&&`, `;`, `|`)
    /// words of their own, and whether each was quoted.
    fn shell_words(line: &str) -> Vec<(String, bool)> {
        let mut out = Vec::new();
        let (mut word, mut quoted, mut started) = (String::new(), false, false);
        let mut chars = line.chars().peekable();
        let end = |word: &mut String, quoted: &mut bool, started: &mut bool, out: &mut Vec<_>| {
            if *started {
                out.push((std::mem::take(word), *quoted));
            }
            (*quoted, *started) = (false, false);
        };
        while let Some(c) = chars.next() {
            match c {
                ' ' => end(&mut word, &mut quoted, &mut started, &mut out),
                ';' | '|' => {
                    end(&mut word, &mut quoted, &mut started, &mut out);
                    out.push((c.to_string(), false));
                }
                '&' if chars.peek() == Some(&'&') => {
                    chars.next();
                    end(&mut word, &mut quoted, &mut started, &mut out);
                    out.push(("&&".into(), false));
                }
                '\'' => {
                    (quoted, started) = (true, true);
                    for c in chars.by_ref() {
                        if c == '\'' {
                            break;
                        }
                        word.push(c);
                    }
                }
                '"' => {
                    (quoted, started) = (true, true);
                    while let Some(c) = chars.next() {
                        match c {
                            '"' => break,
                            '\\' => word.push(chars.next().unwrap()),
                            c => word.push(c),
                        }
                    }
                }
                '\\' => {
                    started = true;
                    word.push(chars.next().unwrap());
                }
                c => {
                    started = true;
                    word.push(c);
                }
            }
        }
        end(&mut word, &mut quoted, &mut started, &mut out);
        out
    }

    /// The command line's own words for every vibe-rations it runs in `line`, however nested
    /// (ssh's remote command, tmux's, `id=$(…)`): `just in` recipes as the commands they run,
    /// and the run server's image as the program, its arguments after it.
    fn invocations(line: &str) -> Vec<Vec<String>> {
        let line = line
            .strip_prefix("id=$(")
            .and_then(|l| l.strip_suffix(')'))
            .unwrap_or(line);
        let words = shell_words(line);
        let mut found = Vec::new();
        for (w, quoted) in &words {
            if nested(w, *quoted) {
                found.extend(invocations(w));
            }
        }
        for segment in words.split(|(w, q)| !q && ["&&", ";", "|"].contains(&w.as_str())) {
            let mut w: Vec<String> = segment.iter().map(|(w, _)| w.clone()).collect();
            if w.first().is_some_and(|w| w == "caffeinate") {
                w.drain(..2);
            }
            // A group's first command, the redirections after it left out.
            if w.first().is_some_and(|w| w == "{") {
                w.remove(0);
            }
            let Some(first) = w.first() else { continue };
            if first == "vibe-rations" || first.ends_with("/vibe-rations") {
                found.push(w);
            } else if w.len() > 2 && w[0] == "just" && w[1] == "in" && w[2] != "mac" {
                // run, plan and invert take the file and pass the rest on; gradient takes
                // the observed traces second.
                let mut argv = words_of(&["vibe-rations", &w[2], &w[3]]);
                let mut rest = &w[4..];
                if w[2] == "gradient" {
                    argv.extend(words_of(&["--observed", &w[4]]));
                    rest = &w[5..];
                }
                argv.extend(rest.iter().cloned());
                found.push(argv);
            } else if let Some(at) = w.iter().position(|w| w == IMAGE) {
                // With no arguments, the image runs its own: `serve`, as `just remote-up`.
                if at + 1 < w.len() {
                    found.push([vec!["vibe-rations".to_string()], w[at + 1..].to_vec()].concat());
                }
            }
        }
        found
    }

    fn words_of(w: &[&str]) -> Vec<String> {
        w.iter().map(|s| s.to_string()).collect()
    }

    /// Bash reads every step, and the commands nested in it.
    fn bash_reads(line: &str) {
        let status = std::process::Command::new("bash")
            .args(["-n", "-c", line])
            .status()
            .expect("bash runs");
        assert!(status.success(), "bash can't read {line}");
        for (w, quoted) in shell_words(line) {
            if nested(&w, quoted) {
                bash_reads(&w);
            }
        }
    }

    #[test]
    fn writes_the_commands_for_each_place() {
        use clap::Parser;
        use vibe_rations::cli::Cli;
        let modes = [
            json!("run"),
            json!("shots"),
            json!({ "kind": "gradient", "observed": "obs", "balance": true }),
            json!({ "kind": "gradient", "strategy": "reconstruct" }),
            json!({ "kind": "gradient", "strategy": "surface" }),
            json!({ "kind": "invert" }),
            json!({ "kind": "invert", "reconstruct": false, "observed": "../o" }),
            json!({ "kind": "invert", "cpu": true }),
        ];
        let targets = [
            json!("here"),
            json!({ "kind": "mac" }),
            json!("devcontainer"),
            json!({ "kind": "server", "host": "me@box", "port": 8090 }),
            json!({ "kind": "server", "host": "http://localhost:8089" }),
            json!({ "kind": "server" }),
            json!({ "kind": "ssh", "host": "me@box", "dir": "runs/x" }),
        ];
        for target in &targets {
            for mode in &modes {
                for gpu in [None, Some("auto"), Some("cuda"), Some("opencl")] {
                    for threads in [Json::Null, json!(3)] {
                        let mut target = target.clone();
                        if let Some(gpu) = gpu {
                            if target.is_string() {
                                target = json!({ "kind": target });
                            }
                            target["gpu"] = json!(gpu);
                        }
                        let input = json!({
                            "file": "my run.toml", "mode": mode, "target": target,
                            "threads": threads, "out": "out/mine", "quiet": true,
                            "files": ["m/vp.npy", "m/vs.npy", "m/rho.npy"],
                        });
                        let all = steps(input.clone());
                        let kind = &target.get("kind").unwrap_or(&target);
                        let remote = *kind == "server" || *kind == "ssh";
                        let groups = ["prepare", "plan", "run", "follow", "fetch"];
                        let order: Vec<usize> = all
                            .iter()
                            .map(|s| groups.iter().position(|g| *g == s.group).unwrap())
                            .collect();
                        assert!(order.is_sorted(), "{input}: {order:?}");
                        assert!(all.iter().any(|s| s.group == "plan"), "{input}");
                        let run = all.iter().find(|s| s.group == "run").unwrap();
                        // A GPU takes every run it can: forward runs, gradients replaying
                        // checkpoints and inversions, with the CPU beside it where asked;
                        // not in the dev container, nor a Mac's but for forward runs.
                        let flag = gpu.map(|g| match g {
                            "auto" => "--gpu".to_string(),
                            g => format!("--gpu={g}"),
                        });
                        let rebuilds = mode["strategy"].is_string();
                        let gradient = mode["kind"] == "gradient" || mode["kind"] == "invert";
                        let takes = flag.is_some()
                            && !rebuilds
                            && *kind != "devcontainer"
                            && !(*kind == "mac" && (gpu == Some("cuda") || gradient));
                        let argv = invocations(&run.command).pop().unwrap();
                        assert_eq!(
                            argv.iter().any(|w| w.starts_with("--gpu")),
                            takes,
                            "{input}: {}",
                            run.command
                        );
                        if takes {
                            assert!(argv.contains(flag.as_ref().unwrap()), "{input}");
                        }
                        assert_eq!(
                            argv.iter().any(|w| w == "--cpu"),
                            takes && mode["cpu"] == true,
                            "{input}: {}",
                            run.command
                        );
                        // Only `run` keeps quiet (`remote attach` for the server's).
                        let has = |w: &str| argv.iter().any(|a| a == w);
                        assert_eq!(has("--quiet"), has("run") && !has("--remote"), "{input}");
                        // Why a GPU the target has doesn't take it, where it doesn't.
                        let warning = run.warning.clone().unwrap_or_default();
                        if flag.is_some() && !takes {
                            assert!(warning.contains("CPU"), "{input}: {warning}");
                        }
                        assert!(!warning.contains("--gpu takes forward runs"), "{warning}");
                        // The file, quoted, however deep in the line (ssh's, tmux's).
                        assert!(
                            invocations(&run.command)
                                .iter()
                                .any(|a| a.iter().any(|w| w == "my run.toml")),
                            "{input}: {}",
                            run.command
                        );
                        for s in &all {
                            let c = &s.command;
                            bash_reads(c);
                            // --gpu and --shots can't go through the run server.
                            assert!(!(c.contains("--remote") && c.contains("--gpu")), "{c}");
                            assert!(!(c.contains("--remote") && c.contains("--shots")), "{c}");
                            for argv in invocations(c) {
                                if let Err(e) = Cli::try_parse_from(&argv) {
                                    panic!("{input}: {c}: {argv:?}: {e}");
                                }
                                if *kind == "mac" {
                                    assert_eq!(argv[0], "out/mac/vibe-rations", "{c}");
                                }
                                if argv.iter().any(|a| a == "--threads") {
                                    if *kind == "server" && c.contains("--remote") {
                                        panic!("{input}: --threads with --remote: {c}");
                                    }
                                    // Only where the work is done: the run, or the server.
                                    let serve = argv.iter().any(|a| a == "serve");
                                    assert!(serve || s.group == "run", "{input}: {c}");
                                    if remote {
                                        assert!(serve || c.starts_with("ssh "), "{input}: {c}");
                                    }
                                }
                            }
                        }
                        // Every step's program is checked, not none: the plan and the run at
                        // least, and the server's own line where it gets the threads.
                        let argvs: Vec<Vec<String>> =
                            all.iter().flat_map(|s| invocations(&s.command)).collect();
                        assert!(argvs.len() >= 2, "{input}: {argvs:?}");
                        let serves = argvs.iter().any(|a| a.contains(&"serve".to_string()));
                        let on_server = *kind == "server" && mode == "run" && gpu.is_none();
                        let at_url = target["host"]
                            .as_str()
                            .is_some_and(|h| h.starts_with("http"));
                        let by_ssh = !at_url;
                        assert_eq!(serves, on_server && by_ssh && !threads.is_null(), "{input}");
                        if threads.is_null() {
                            assert!(!all.iter().any(|s| s.command.contains("--threads")));
                        } else {
                            assert!(
                                all.iter().any(|s| s.command.contains("--threads 3")
                                    || s.warning.as_ref().is_some_and(|w| w.contains("threads"))),
                                "{input}"
                            );
                        }
                        let script: Vec<&Step> = all.iter().filter(|s| s.script).collect();
                        assert!(!script.iter().any(|s| s.command.contains("tmux attach")
                            || s.command.contains("just tunnel")));
                    }
                }
            }
        }
    }

    /// `--flush-subnormals` goes where the CPU steps in the process given it: the run, the
    /// true model's traces, the run server's start; never beside a GPU, on a Mac, with
    /// `--remote` or `remote`, nor on a plan, which steps nothing. Where it is asked for and
    /// left out, or may be refused, the run step says why.
    #[test]
    fn flushes_subnormal_numbers_where_the_cpu_steps() {
        use clap::Parser;
        use vibe_rations::cli::Cli;
        let modes = [
            json!("run"),
            json!({ "kind": "gradient", "observed": "obs" }),
            json!({ "kind": "invert", "cpu": true }),
        ];
        let targets = [
            json!({ "kind": "here" }),
            json!({ "kind": "mac" }),
            json!({ "kind": "devcontainer" }),
            json!({ "kind": "server", "host": "me@box" }),
            json!({ "kind": "server", "host": "http://localhost:8089" }),
            json!({ "kind": "ssh", "host": "me@box" }),
        ];
        for target in &targets {
            for mode in &modes {
                for gpu in ["none", "auto"] {
                    let mut target = target.clone();
                    target["gpu"] = json!(gpu);
                    let kind = target["kind"].as_str().unwrap();
                    let input = json!({
                        "file": "a.toml", "mode": mode, "target": target,
                        "flush_subnormals": true, "truth": "truth.toml",
                    });
                    let all = steps(input.clone());
                    // A GPU's runs are those it takes: not the dev container's.
                    let on_gpu = gpu != "none" && kind != "devcontainer";
                    let through_server = kind == "server" && mode == "run" && !on_gpu;
                    let flushes = !on_gpu && kind != "mac";
                    let mut flushed = false;
                    for s in &all {
                        for argv in invocations(&s.command) {
                            let cli = Cli::try_parse_from(&argv)
                                .unwrap_or_else(|e| panic!("{input}: {argv:?}: {e}"));
                            if !cli.flush_subnormals {
                                continue;
                            }
                            flushed = true;
                            let has = |w: &str| argv.iter().any(|a| a == w);
                            assert!(!argv.iter().any(|a| a.starts_with("--gpu")), "{input}");
                            assert!(!has("--remote") && !has("remote") && !has("plan"));
                            assert!(has("serve") || s.group != "plan", "{input}");
                        }
                    }
                    // Through a server at a URL nothing here starts it, so nothing flushes.
                    let at_url = target["host"]
                        .as_str()
                        .is_some_and(|h| h.starts_with("http"));
                    assert_eq!(flushed, flushes && !(through_server && at_url), "{input}");
                    let run = all.iter().find(|s| s.group == "run").unwrap();
                    let warning = run.warning.clone().unwrap_or_default();
                    let said = warning.contains("--flush-subnormals");
                    let expected = on_gpu
                        || kind == "mac"
                        || kind == "devcontainer"
                        || (through_server && at_url);
                    assert_eq!(said, expected, "{input}: {warning}");
                }
            }
        }
        // Not asked for, nothing says it.
        let all = steps(json!({ "file": "a.toml", "target": { "kind": "mac" } }));
        assert!(!all.iter().any(|s| {
            s.command.contains("--flush-subnormals")
                || s.warning
                    .as_ref()
                    .is_some_and(|w| w.contains("--flush-subnormals"))
        }));
    }

    #[test]
    fn writes_the_commands() {
        // Here: plan, then run, the file last.
        let all = steps(json!({ "file": "explosion.toml" }));
        assert_eq!(
            lines(&all),
            [
                "vibe-rations plan explosion.toml",
                "vibe-rations run explosion.toml"
            ]
        );
        // `check` sets the run up, allocating it; `plan` doesn't.
        assert!(!lines(&all).iter().any(|c| c.contains(" check ")));
        let gpu = steps(
            json!({ "file": "a.toml", "target": { "kind": "here", "gpu": true },
                                "threads": 4, "out": "out/a", "quiet": true }),
        );
        assert_eq!(
            gpu.last().unwrap().command,
            "vibe-rations run --gpu --threads 4 --out out/a --quiet a.toml"
        );
        // On a Mac: its binary, built in the dev container, kept awake.
        let mac = steps(json!({ "file": "a.toml", "target": "mac", "mode": "shots" }));
        assert_eq!(
            lines(&mac),
            [
                "just in mac",
                "out/mac/vibe-rations plan a.toml",
                "caffeinate -i out/mac/vibe-rations run --shots a.toml"
            ]
        );
        // Its GPU takes forward runs through OpenCL, not CUDA, and no gradients.
        let on_mac = |gpu: &str, mode: Json| {
            let all = steps(
                json!({ "file": "a.toml", "target": { "kind": "mac", "gpu": gpu },
                                    "keep_awake": false, "mode": mode }),
            );
            let run = all.last().unwrap().clone();
            (run.command, run.warning.unwrap_or_default())
        };
        for gpu in ["auto", "opencl"] {
            let flag = if gpu == "auto" {
                "--gpu"
            } else {
                "--gpu=opencl"
            };
            let (line, warning) = on_mac(gpu, json!("run"));
            assert_eq!(line, format!("out/mac/vibe-rations run {flag} a.toml"));
            assert!(warning.contains("not the same bit for bit"), "{warning}");
        }
        let (line, warning) = on_mac("cuda", json!("run"));
        assert_eq!(line, "out/mac/vibe-rations run a.toml");
        assert!(warning.contains("no NVIDIA GPU"), "{warning}");
        let (line, warning) = on_mac("auto", json!({ "kind": "invert" }));
        assert_eq!(line, "out/mac/vibe-rations invert a.toml");
        assert!(warning.contains("no double precision"), "{warning}");
        // The dev container's recipes.
        let dev = steps(json!({ "file": "a.toml", "target": "devcontainer", "mode":
                                { "kind": "gradient", "observed": "obs", "balance": true,
                                  "strategy": "reconstruct" } }));
        assert_eq!(
            lines(&dev),
            [
                "just in plan a.toml",
                "just in gradient a.toml obs --reconstruct --balance"
            ]
        );
        // The run server, reached over SSH: started there, sent the run, followed, fetched
        // into out/NAME, as over SSH.
        let server = steps(json!({ "file": "a.toml", "out": "out/a",
                                   "target": { "kind": "server", "host": "me@box" } }));
        let id = "\"${id:?the id of the run, as remote list shows it}\"";
        assert_eq!(
            lines(&server)[1..],
            [
                "vibe-rations plan a.toml".to_string(),
                "id=$(vibe-rations run --remote me@box --detach a.toml)".into(),
                "vibe-rations remote me@box list".into(),
                format!("vibe-rations remote me@box attach {id} --out out/a"),
                "ssh -N -o ExitOnForwardFailure=yes -L 8089:127.0.0.1:8088 me@box".into(),
                format!("vibe-rations remote me@box fetch {id} --out out/a"),
                format!("vibe-rations remote me@box cancel {id}"),
            ]
        );
        let script: Vec<&str> = server
            .iter()
            .filter(|s| s.script)
            .map(|s| s.command.as_str())
            .collect();
        assert_eq!(script.len(), 4, "{script:?}");
        let unnamed = steps(json!({ "file": "b c.toml",
                                    "target": { "kind": "server", "host": "me@box" } }));
        assert!(
            unnamed[4].command.ends_with(" --out out/b-c") && unnamed[4].what.contains("out/b-c"),
            "{:?}",
            unnamed[4]
        );
        // The server started as `just remote-up` starts it, written out, since the steps run
        // without the checkout (run.sh wherever it is unzipped); its tunnel as `just tunnel`.
        let justfile =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../Justfile"))
                .unwrap();
        let recipe = |name: &str| -> String {
            let at = justfile.find(&format!("\n{name} host ")).unwrap();
            let body = justfile[at..]
                .lines()
                .map(str::trim)
                .find(|l| l.starts_with("ssh "))
                .unwrap();
            body.replace("{{ engine }}", "docker")
                .replace("{{ image }}", IMAGE)
                .replace("{{ port }}", "8089")
                .replace("{{ host }}", "me@box")
        };
        assert!(justfile.contains(&format!("remote-up host image=\"{IMAGE}\":")));
        assert_eq!(
            shell_words(&server[0].command),
            shell_words(&recipe("remote-up"))
        );
        assert_eq!(server[5].command, recipe("tunnel"));
        assert!(!server.iter().any(|s| s.command.starts_with("just ")));
        // Its threads on the line that starts it.
        let threaded = steps(json!({ "target": { "kind": "server", "host": "me@box" },
                                     "threads": 6 }));
        let serve = &threaded[0].command;
        assert!(
            serve.starts_with("ssh me@box '") && serve.contains(" --threads 6 serve "),
            "{serve}"
        );
        assert!(
            threaded[0]
                .warning
                .as_ref()
                .unwrap()
                .contains("runs in progress")
        );
        assert!(serve.contains(
            "run -d --name vibe-rations --restart unless-stopped -p 127.0.0.1:8088:8088 -v \
             \"$data\":/data"
        ));
        // The page's own server, and a run already on it.
        let page = steps(json!({ "file": "my run.toml", "run": "explosion-1-ab",
                                 "target": { "kind": "server", "host": "http://localhost:8089" } }));
        assert_eq!(
            lines(&page),
            [
                "vibe-rations plan 'my run.toml'",
                "vibe-rations remote http://localhost:8089 list",
                "vibe-rations remote http://localhost:8089 attach explosion-1-ab --out out/my-run",
                "vibe-rations remote http://localhost:8089 fetch explosion-1-ab --out out/my-run",
                "vibe-rations remote http://localhost:8089 cancel explosion-1-ab",
            ]
        );
        // --gpu goes over SSH, in tmux, planned there.
        let ssh = steps(
            json!({ "file": "a.toml", "target": { "kind": "server", "host": "me@box",
                                "gpu": true }, "files": ["m/vp.npy"] }),
        );
        let l = lines(&ssh);
        assert_eq!(
            [l[0], l[1], l[2], l[4], l[6]],
            [
                "ssh me@box 'mkdir -p vibe-rations/a'",
                "rsync -aR a.toml m/vp.npy me@box:vibe-rations/a/",
                "ssh me@box 'cd vibe-rations/a && vibe-rations plan a.toml'",
                "ssh -t me@box tmux attach -t =a",
                "mkdir -p out/a && rsync -a me@box:vibe-rations/a/out/a/ out/a/",
            ]
        );
        assert_eq!(
            invocations(l[3]),
            [words_of(&[
                "vibe-rations",
                "run",
                "--gpu",
                "--out",
                "out/a",
                "a.toml"
            ])]
        );
        assert!(ssh[0].warning.as_ref().unwrap().contains("not --gpu"));
        // Gradients and inversions step on the GPU too, the CPU taking shots beside it where
        // asked; a gradient that rebuilds the forward wavefield stays on the CPU, and says so.
        let on_card = |mode: Json| {
            let all = steps(json!({ "file": "a.toml", "mode": mode,
                                    "target": { "kind": "ssh", "host": "me@box", "gpu": "cuda" } }));
            let run = all.iter().find(|s| s.group == "run").unwrap().clone();
            (invocations(&run.command), run.warning.unwrap_or_default())
        };
        let (argv, warning) = on_card(json!({ "kind": "invert", "cpu": true }));
        assert_eq!(
            argv,
            [words_of(&[
                "vibe-rations",
                "invert",
                "--gpu=cuda",
                "--cpu",
                "--out",
                "out/a",
                "a.toml"
            ])]
        );
        assert!(!warning.contains("forward runs"), "{warning}");
        let (argv, _) = on_card(json!({ "kind": "gradient", "observed": "obs" }));
        assert_eq!(
            argv,
            [words_of(&[
                "vibe-rations",
                "gradient",
                "--observed",
                "obs",
                "--gpu=cuda",
                "--out",
                "out/a",
                "a.toml"
            ])]
        );
        let (argv, warning) =
            on_card(json!({ "kind": "gradient", "observed": "obs", "strategy": "surface" }));
        assert!(!argv[0].iter().any(|w| w.starts_with("--gpu")), "{argv:?}");
        assert!(warning.contains("rebuilds on the CPU"), "{warning}");
        // `true`, as the page kept it, is `--gpu` alone.
        let auto = steps(json!({ "file": "a.toml", "mode": "invert",
                                 "target": { "kind": "here", "gpu": true } }));
        assert_eq!(
            auto.last().unwrap().command,
            "vibe-rations invert --gpu a.toml"
        );
        let wrong = json!({ "target": { "kind": "here", "gpu": "metal" } });
        let e = commands(&wrong).unwrap_err();
        assert!(
            format!("{e:#}").contains("auto, cuda, opencl or none"),
            "{e:#}"
        );
        // Model files beside the configuration, copied relative to it so that it is at the
        // top of the run's directory there; a synthetic inversion's observed traces made
        // there first.
        let fwi = steps(
            json!({ "file": "runs/start.toml", "truth": "runs/truth.toml",
                                "mode": "invert", "files": ["../m/vp.npy", "./m/vs.npy"],
                                "target": { "kind": "ssh", "host": "me@box" } }),
        );
        assert_eq!(
            fwi[1].command,
            "rsync -aR runs/./start.toml runs/./m/vs.npy runs/truth.toml me@box:vibe-rations/start/"
        );
        assert!(
            fwi[1]
                .warning
                .as_ref()
                .unwrap()
                .contains("../m/vp.npy lies outside this directory: copy it there by hand")
        );
        let two = steps(
            json!({ "file": "a.toml", "files": ["../vp.npy", "../vs.npy"],
                                "target": { "kind": "ssh" } }),
        );
        assert!(
            two[1]
                .warning
                .as_ref()
                .unwrap()
                .contains("../vp.npy, ../vs.npy lie outside this directory: copy them there"),
            "{:?}",
            two[1].warning
        );
        assert_eq!(
            invocations(&fwi[3].command),
            [
                words_of(&["vibe-rations", "run", "--shots", "runs/truth.toml"]),
                words_of(&["vibe-rations", "invert", "--out", "out/start", "start.toml"])
            ],
            "{}",
            fwi[3].command
        );
        let here = steps(json!({ "file": "start.toml", "truth": "truth.toml",
                                 "mode": { "kind": "invert" } }));
        assert_eq!(
            lines(&here),
            [
                "vibe-rations run --shots truth.toml",
                "vibe-rations plan start.toml",
                "vibe-rations invert start.toml"
            ]
        );
        // Odd names quoted, at every level.
        let odd =
            steps(json!({ "file": "it's.toml", "target": { "kind": "ssh", "host": "me@box" } }));
        assert!(odd[3].command.contains(r#"'\''"#), "{}", odd[3].command);
        bash_reads(&odd[3].command);
        assert_eq!(quote("it's"), r"'it'\''s'");
        assert!(server.iter().all(|s| !s.what.contains("it's")));
        assert!(commands(&json!({ "mode": "fly" })).is_err());
        assert!(commands(&json!({ "target": "moon" })).is_err());
        assert!(commands(&json!({ "threads": 0 })).is_err());
    }

    /// A directory standing in for another machine, its `bin` first on the PATH with the
    /// programs given (name, sh script), and a way to run there what an `ssh HOST COMMAND`
    /// step runs: its status and what it printed.
    struct Machine {
        home: std::path::PathBuf,
    }

    impl Machine {
        fn new(name: &str, programs: &[(&str, &str)]) -> Self {
            use std::os::unix::fs::PermissionsExt;
            let home =
                std::env::temp_dir().join(format!("vibe-rations-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&home);
            std::fs::create_dir_all(home.join("bin")).unwrap();
            for (program, text) in programs {
                let path = home.join("bin").join(program);
                std::fs::write(&path, format!("#!/bin/sh\n{text}\n")).unwrap();
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            Machine { home }
        }

        /// Runs `line` with bash there, as a shell here would (`ssh` steps: what they run
        /// there).
        fn bash(&self, line: &str, env: &[(&str, &str)]) -> (bool, String) {
            let out = std::process::Command::new("bash")
                .args(["-c", line])
                .current_dir(&self.home)
                .env_clear()
                .env("HOME", &self.home)
                .env(
                    "PATH",
                    format!("{}:/usr/bin:/bin", self.home.join("bin").display()),
                )
                .envs(env.iter().copied())
                .output()
                .expect("bash runs");
            let said = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
            (out.status.success(), said.into_owned())
        }

        /// What an `ssh HOST COMMAND` step runs there, run there.
        fn ssh(&self, step: &Step, env: &[(&str, &str)]) -> (bool, String) {
            let w = shell_words(&step.command);
            assert!(w.len() == 3 && w[0].0 == "ssh", "{}", step.command);
            self.bash(&w[2].0, env)
        }

        fn read(&self, path: &str) -> String {
            std::fs::read_to_string(self.home.join(path)).unwrap_or_default()
        }
    }

    impl Drop for Machine {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.home);
        }
    }

    /// Over SSH, a run that fails in tmux (here as one without NVIDIA's driver does) fails the
    /// wait with its output, which stays there; the steps run again wait for the run already
    /// started rather than start a second; and a run that succeeds is waited for. The
    /// configuration, named from elsewhere here, is planned and run at the top of the run's
    /// directory there. The machine's tmux runs its job at once, as tmux does in the
    /// background; its vibe-rations says where it was run and with what.
    #[test]
    fn over_ssh_a_failed_run_fails_the_wait_with_its_output_and_starts_once() {
        let there = Machine::new(
            "ssh",
            &[
                (
                    "tmux",
                    "[ \"$1\" = new ] || exit 1  # no session outlives its job here\n\
                     echo \"$*\" >> \"$HOME/tmux.log\"\nshift 4\nsh -c \"$1\" || true",
                ),
                (
                    "vibe-rations",
                    "echo \"$(pwd): $*\" >> \"$HOME/vibe-rations.log\"\n\
                     [ \"$1\" = plan ] || [ -z \"$FAIL\" ] || \
                     { echo 'error: no NVIDIA driver here' >&2; exit 1; }",
                ),
            ],
        );
        let all = steps(json!({ "file": "cfg/a.toml", "files": ["./m/vp.npy"],
                                "target": { "kind": "ssh", "host": "me@box", "gpu": true } }));
        let groups: Vec<&str> = all.iter().map(|s| s.group.as_str()).collect();
        assert_eq!(
            groups,
            [
                "prepare", "prepare", "plan", "run", "follow", "follow", "fetch"
            ]
        );
        let (mkdir, copy, plan, run, wait) = (&all[0], &all[1], &all[2], &all[3], &all[5]);
        assert!(there.ssh(mkdir, &[]).0);
        let fail = [("FAIL", "1")];
        let (ok, said) = there.ssh(run, &fail);
        assert!(ok, "{said}");
        let (ok, said) = there.ssh(wait, &fail);
        assert!(!ok, "the wait passed a failed run");
        assert!(
            said.contains("error: no NVIDIA driver here")
                && said.contains("a failed there (exit 1)")
                && said.contains("vibe-rations/a/out/a/output.log"),
            "{said}"
        );
        assert!(
            there
                .read("vibe-rations/a/out/a/output.log")
                .contains("no NVIDIA driver")
        );
        // Run again, as run.sh would be after a broken wait: no second run, the same answer.
        let (ok, said) = there.ssh(run, &fail);
        assert!(ok && said.contains("has started there already"), "{said}");
        assert_eq!(there.read("tmux.log").lines().count(), 1);
        assert!(!there.ssh(wait, &fail).0);
        // Started afresh once its exit status is gone, and it succeeds.
        std::fs::remove_file(there.home.join("vibe-rations/a/out/a/exit-status")).unwrap();
        assert!(there.ssh(run, &[]).0);
        let (ok, said) = there.ssh(wait, &[]);
        assert!(ok, "{said}");
        assert_eq!(there.read("tmux.log").lines().count(), 2);
        // Copied and planned at the top of the run's directory there.
        assert_eq!(
            copy.command,
            "rsync -aR cfg/./a.toml cfg/./m/vp.npy me@box:vibe-rations/a/"
        );
        assert!(there.ssh(plan, &[]).0);
        let dir = there.home.join("vibe-rations/a");
        let ran = there.read("vibe-rations.log");
        assert_eq!(
            ran.lines().collect::<Vec<_>>(),
            [
                format!("{}: run --gpu --out out/a a.toml", dir.display()),
                format!("{}: run --gpu --out out/a a.toml", dir.display()),
                format!("{}: plan a.toml", dir.display()),
            ]
        );
        // tmux's sessions by their whole names, not the start of another's.
        for step in [run, wait, &all[4]] {
            let w = shell_words(&step.command);
            let nested = shell_words(&w.last().unwrap().0);
            assert!(
                w.iter().chain(&nested).any(|(w, _)| w == "=a"),
                "{}",
                step.command
            );
        }
    }

    /// The configuration copied there, wherever it is named from here: under `./`, in full,
    /// or from above; a `~` the shell won't expand is warned of. Model files named `./m/…`
    /// go where the run reads them, and a bundle takes them.
    #[test]
    fn over_ssh_the_configuration_goes_to_the_top_of_the_runs_directory() {
        for (file, copied) in [
            ("./a.toml", "a.toml"),
            ("/home/me/runs/a.toml", "/home/me/runs/./a.toml"),
            ("../a.toml", ".././a.toml"),
        ] {
            let all = steps(json!({ "file": file, "files": ["./m/vp.npy"],
                                    "target": { "kind": "ssh", "host": "me@box" } }));
            let m = if copied == "a.toml" {
                "m/vp.npy".to_string()
            } else {
                copied.replace("a.toml", "m/vp.npy")
            };
            assert_eq!(
                all[1].command,
                format!("rsync -aR {copied} {m} me@box:vibe-rations/a/"),
                "{file}"
            );
            assert_eq!(all[1].warning, None, "{file}");
            let runs: Vec<Vec<String>> = all.iter().flat_map(|s| invocations(&s.command)).collect();
            assert!(
                runs.iter().all(|a| a.last().unwrap() == "a.toml"),
                "{runs:?}"
            );
        }
        let home = steps(json!({ "file": "~/a.toml", "target": { "kind": "ssh" } }));
        let run = home.iter().find(|s| s.group == "run").unwrap();
        assert!(
            run.warning
                .as_ref()
                .unwrap()
                .contains("a quoted ~ isn't expanded"),
            "{run:?}"
        );
        let (text, files) = with_model_files();
        let dotted = text.replace("\"m/", "\"./m/");
        let named: Vec<(String, Vec<u8>)> = files
            .iter()
            .map(|(n, b)| (format!("./{n}"), b.clone()))
            .collect();
        let zip = bundle("./a.toml", &dotted, &named, &Json::Null).unwrap();
        let names: Vec<String> = unzip(&zip).into_iter().map(|e| e.0).collect();
        assert_eq!(
            names,
            [
                "a/a.toml",
                "a/m/vp.npy",
                "a/m/vs.npy",
                "a/m/rho.npy",
                "a/run.sh",
                "a/README.md"
            ]
        );
    }

    /// The run server's steps run without the checkout (run.sh wherever it is unzipped): the
    /// server started as `just remote-up` starts it, its container publishing the port the
    /// run and the tunnel use. Copied into a shell where `id` isn't set, a line that names the
    /// run says so and runs nothing.
    #[test]
    fn the_run_servers_steps_need_no_checkout_and_name_their_run() {
        let there = Machine::new(
            "server",
            &[
                (
                    "docker",
                    "echo \"docker $*\" >> \"$HOME/docker.log\"\n[ \"$1\" = run ]",
                ),
                (
                    "vibe-rations",
                    "echo \"vibe-rations $*\" >> \"$HOME/vibe-rations.log\"",
                ),
            ],
        );
        for threads in [Json::Null, json!(6)] {
            let all = steps(json!({ "target": { "kind": "server", "host": "me@box",
                                                "port": 9000 }, "threads": threads }));
            assert!(
                !all.iter().any(|s| s.command.starts_with("just ")),
                "{all:?}"
            );
            let (ok, said) = there.ssh(&all[0], &[]);
            assert!(ok, "{said}");
            let docker = there.read("docker.log");
            let run = docker.lines().last().unwrap();
            assert!(
                run.starts_with(
                    "docker run -d --name vibe-rations --restart unless-stopped -p \
                                 127.0.0.1:9000:8088 -v vibe-rations:/data "
                ),
                "{run}"
            );
            for s in &all[2..] {
                if s.command.contains("vibe-rations ") {
                    assert!(s.command.contains(" --port 9000 "), "{}", s.command);
                }
            }
            let tunnel = all
                .iter()
                .find(|s| s.command.starts_with("ssh -N"))
                .unwrap();
            assert!(
                tunnel.command.contains(" -L 8089:127.0.0.1:9000 "),
                "{tunnel:?}"
            );
        }
        assert!(
            there
                .read("docker.log")
                .contains("docker start vibe-rations")
        );
        let all = steps(json!({ "target": { "kind": "server", "host": "me@box" } }));
        for s in all.iter().filter(|s| {
            s.command.contains("attach")
                || s.command.contains("fetch")
                || s.command.contains("cancel")
        }) {
            let (ok, said) = there.bash(&s.command, &[]);
            assert!(
                !ok && said.contains("id: the id of the run"),
                "{}: {said}",
                s.command
            );
            let (ok, _) = there.bash(&s.command, &[("id", "run-1-ab")]);
            assert!(ok, "{}", s.command);
        }
        let ran = there.read("vibe-rations.log");
        assert_eq!(ran.lines().count(), 3, "{ran}");
        assert!(ran.lines().all(|l| l.contains(" run-1-ab")), "{ran}");
    }

    /// A gradient's or an inversion's run reads observed traces these steps don't make: said
    /// on every target, and a gradient whose traces weren't named is left out of a script
    /// (over SSH with its wait and fetch), as nothing would be there to read. A synthetic
    /// inversion makes them first.
    #[test]
    fn the_observed_traces_no_step_makes_are_said_and_a_gradient_without_them_left_out() {
        let targets = [
            json!("here"),
            json!("mac"),
            json!("devcontainer"),
            json!({ "kind": "server", "host": "me@box" }),
            json!({ "kind": "ssh", "host": "me@box" }),
        ];
        for target in &targets {
            let run_of = |mode: Json, truth: Option<&str>| -> (Vec<Step>, Step) {
                let all = steps(json!({ "file": "a.toml", "mode": mode, "target": target,
                                        "truth": truth }));
                let run = all.iter().find(|s| s.group == "run").unwrap().clone();
                (all, run)
            };
            let (all, run) = run_of(json!({ "kind": "gradient" }), None);
            let w = run.warning.clone().unwrap_or_default();
            assert!(
                w.contains("Name the observed traces' directory"),
                "{target}: {w}"
            );
            assert!(!run.script, "{target}");
            // Nothing after it in a script either.
            let at = all.iter().position(|s| s.group == "run").unwrap();
            assert!(all[at..].iter().all(|s| !s.script), "{target}: {all:?}");
            let (_, run) = run_of(json!({ "kind": "gradient", "observed": "obs" }), None);
            assert!(run.script, "{target}");
            assert!(
                run.warning
                    .unwrap_or_default()
                    .contains("observed traces in obs"),
                "{target}"
            );
            let (_, run) = run_of(json!({ "kind": "invert" }), None);
            let w = run.warning.unwrap_or_default();
            assert!(
                w.contains("shot-NNN/<component>.npy") && run.script,
                "{target}: {w}"
            );
            let (_, run) = run_of(json!({ "kind": "invert" }), Some("truth.toml"));
            assert!(
                !run.warning.unwrap_or_default().contains("observed traces"),
                "{target}"
            );
            let (_, run) = run_of(json!("run"), None);
            assert!(
                !run.warning.unwrap_or_default().contains("observed"),
                "{target}"
            );
        }
    }

    /// `just in` hands the dev container every word unquoted: any with a space or a quote is
    /// warned of, the file's, the results' and the traces' alike.
    #[test]
    fn the_dev_containers_odd_words_are_warned_of() {
        let warning = |input: Json| -> Option<String> {
            steps(input)
                .into_iter()
                .find(|s| s.group == "run")
                .unwrap()
                .warning
        };
        let input = json!({ "file": "a.toml", "target": "devcontainer", "out": "res dir",
                            "mode": { "kind": "gradient", "observed": "obs all" } });
        let w = warning(input.clone()).unwrap();
        assert!(
            w.contains("`just in` passes words on unquoted: rename res dir, obs all"),
            "{w}"
        );
        let mut here = input.clone();
        here["target"] = json!("here");
        assert!(!warning(here).unwrap_or_default().contains("just in"));
        let plain = json!({ "file": "a.toml", "target": "devcontainer", "out": "res" });
        assert_eq!(warning(plain), None);
    }

    /// A Mac and the dev container run from the checkout's root, where an example is
    /// examples/<file>: named so there, as the checkout has it. The visitor's own file is said
    /// where to go; anywhere else the file is as given.
    #[test]
    fn an_example_is_named_from_the_checkout_on_a_mac_and_in_the_dev_container() {
        let plan_and_run = |input: Json| -> (Step, Step) {
            let all = steps(input);
            let find = |g: &str| all.iter().find(|s| s.group == g).unwrap().clone();
            (find("plan"), find("run"))
        };
        for (target, program) in [("mac", "out/mac/vibe-rations"), ("devcontainer", "just in")] {
            let (plan, run) =
                plan_and_run(json!({ "file": "m.toml", "example": true, "target": target }));
            assert_eq!(plan.command, format!("{program} plan examples/m.toml"));
            assert!(run.command.ends_with(" examples/m.toml"), "{}", run.command);
            assert!(!plan.what.contains("checkout's root"), "{}", plan.what);
            let (plan, run) = plan_and_run(json!({ "file": "m.toml", "target": target }));
            assert_eq!(plan.command, format!("{program} plan m.toml"));
            assert!(run.command.ends_with(" m.toml"), "{}", run.command);
            assert!(
                plan.what.contains(
                    "from the checkout's root: put m.toml there, and the model \
                                    files it names"
                ),
                "{}",
                plan.what
            );
        }
        for target in [
            json!("here"),
            json!({ "kind": "ssh", "host": "me@box" }),
            json!({ "kind": "server", "host": "me@box" }),
        ] {
            let all = steps(json!({ "file": "m.toml", "example": true, "target": target }));
            assert!(
                all.iter().all(|s| !s.command.contains("examples/")),
                "{all:?}"
            );
            assert!(
                all.iter().all(|s| !s.what.contains("checkout's root")),
                "{all:?}"
            );
        }
    }

    /// More memory than the machine has, on its CPU or its GPU, is warned of on the run step.
    #[test]
    fn warns_of_what_the_machine_lacks() {
        let text = format!("{CONFIG}\n[inversion]\nobserved = \"o\"\niterations = 2\n");
        let plan = serde_json::to_value(planned(&text)).unwrap();
        let p: Preview = serde_json::from_value(plan.clone()).unwrap();
        let warning = |mode: Json, target: Json| -> Option<String> {
            steps(json!({ "mode": mode, "target": target, "plan": plan, "threads": 8 }))
                .into_iter()
                .find(|s| s.group == "run")
                .unwrap()
                .warning
        };
        let roomy = json!({ "kind": "here", "ram": 64 * GIB });
        assert_eq!(warning(json!("run"), roomy.clone()), None);
        let small = json!({ "kind": "here", "ram": p.memory.run.peak - 1 });
        assert!(
            warning(json!("run"), small)
                .unwrap()
                .contains("more than the")
        );
        // The gradient's memory, not the run's.
        let between = json!({ "kind": "here", "ram": p.memory.run.peak + 1 });
        assert_eq!(warning(json!("run"), between.clone()), None);
        let w = warning(json!({ "kind": "gradient" }), between).unwrap();
        assert!(w.contains("more than the"), "{w}");
        // The GPU's own memory, as the way chosen takes it there: a gradient holds two
        // solvers' and the strains it correlates, an inversion a shot's gradient at a time.
        let card = |need: u64| json!({ "kind": "ssh", "gpu": "cuda", "gpu_memory": need - 1 });
        let on_card = |mode: Json, need: u64| {
            let short = warning(mode.clone(), card(need)).unwrap_or_default();
            let enough = warning(mode, card(need + 1)).unwrap_or_default();
            (short.contains("on the GPU"), enough.contains("on the GPU"))
        };
        let invert = p.memory.invert.as_ref().unwrap();
        let gradient = json!({ "kind": "gradient" });
        assert!(p.memory.gradient.gpu_device > p.memory.gpu_device);
        assert_eq!(on_card(json!("run"), p.memory.gpu_device), (true, false));
        assert_eq!(
            on_card(gradient.clone(), p.memory.gradient.gpu_device),
            (true, false)
        );
        assert_eq!(
            on_card(json!({ "kind": "invert" }), invert.gpu_device),
            (true, false)
        );
        // Not where the GPU doesn't take it: a Mac's, for a gradient.
        let mac = json!({ "kind": "mac", "gpu": "opencl", "gpu_memory": 1 });
        assert!(!warning(gradient, mac).unwrap().contains("on the GPU"));
        // With the CPU beside the GPU, its gradients are held beside the inversion's, as
        // `invert --cpu` checks.
        let both = invert.reconstruct.as_ref().unwrap().peak + p.memory.gradient.checkpoints.peak;
        let ram = json!({ "kind": "ssh", "gpu": "auto", "ram": both - 1 });
        let beside = json!({ "kind": "invert", "cpu": true });
        let w = warning(beside.clone(), ram.clone()).unwrap();
        assert!(w.contains("with the CPU's gradients beside"), "{w}");
        let roomier = json!({ "kind": "ssh", "gpu": "auto", "ram": both });
        assert!(
            !warning(beside, roomier)
                .unwrap_or_default()
                .contains("more than the")
        );
        // Without --cpu it needs the inversion's own.
        let alone = warning(json!({ "kind": "invert" }), ram).unwrap_or_default();
        assert!(!alone.contains("more than the"), "{alone}");
        let cores = json!({ "kind": "here", "cores": 4 });
        assert!(
            warning(json!("run"), cores)
                .unwrap()
                .contains("8 threads on 4 cores")
        );
        // An inversion's way of rebuilding is its configuration's; a GPU replays checkpoints
        // whatever it says.
        let w = warning(json!({ "kind": "invert", "reconstruct": false }), roomy).unwrap();
        assert!(w.contains("reconstruct = true"), "{w}");
        assert!(invert.reconstructs);
        let w = warning(
            json!({ "kind": "invert" }),
            json!({ "kind": "ssh", "gpu": true }),
        );
        assert!(
            w.unwrap()
                .contains("replay checkpoints, whatever reconstruct says")
        );
        let none = serde_json::to_value(planned(CONFIG)).unwrap();
        let w = steps(json!({ "mode": "invert", "plan": none }))
            .into_iter()
            .find(|s| s.group == "run")
            .unwrap()
            .warning
            .unwrap();
        assert!(w.contains("no [inversion]"), "{w}");
        // One it would refuse says why, and has no time.
        let text = format!("{CONFIG}\n[inversion]\nobserved = \"o\"\nparameters = []\n");
        let refused = planned(&text);
        let invert = Mode::Invert {
            reconstruct: None,
            cpu: false,
        };
        let e = estimate_time(&refused, invert, &profile("workstation").unwrap(), false);
        assert!(e.unwrap_err().to_string().contains("nothing to invert for"));
        let w = steps(json!({ "mode": "invert", "plan": refused }))
            .into_iter()
            .find(|s| s.group == "run")
            .unwrap()
            .warning
            .unwrap();
        assert!(
            w.contains("invert refuses its [inversion]: nothing to invert for"),
            "{w}"
        );
    }
}
