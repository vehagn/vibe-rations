//! An inversion's shots spread over workers: this machine's CPU and GPU, each in a thread of
//! its own, and other machines through `vibe-rations worker` processes, usually started over
//! ssh. A worker takes the next shot whenever it is free, so each does as many as its speed
//! allows. A shot's result doesn't depend on which worker ran it (the CPU's and a GPU's
//! gradients are the same bit for bit), and the sums over the shots are taken in the shots'
//! order whatever order they finish in, so a spread inversion is the one on a single worker,
//! bit for bit. Across machines that holds only where they set runs up alike: the same
//! maths library for the stencil's design, the layers' damping and the wavelets.
//!
//! The misfit stays with the inversion: a worker in another process returns its forward run's
//! traces, is sent the residuals, and returns the gradient in vp, vs and ρ (and in 1/Qp and
//! 1/Qs where the model attenuates) with the illumination, in double precision as the sums
//! take them.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufReader, BufWriter, Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail, ensure};

use crate::config::Config;
use crate::gradient::{Strategy, gradient_with};
use crate::inversion::Compute;
use crate::model::{Loss, Model};
use crate::simulation::Simulation;

/// Where a share of an inversion's shots runs.
pub enum Worker {
    /// This machine, in a thread of its own: its CPU, or a device such as a GPU.
    Here(Compute),
    /// Another process, `vibe-rations worker`, through its standard input and output.
    Process(Box<Remote>),
}

/// What a shot's gradient run hands back to be summed.
pub struct ShotGradient {
    pub misfit: f64,
    /// The gradient with respect to vp, vs and ρ ([`crate::gradient::Gradient::velocities`]).
    pub velocities: [Vec<f64>; 3],
    /// Where the model attenuates, the gradient with respect to 1/Qp and 1/Qs
    /// ([`crate::gradient::Gradient::loss`]).
    pub loss: Option<[Vec<f64>; 2]>,
    /// The forward run's Σₙ |v|² at every interior node.
    pub illumination: Vec<f64>,
    /// The most memory the run held on this machine (none for another process).
    pub memory_bytes: usize,
}

/// An adjoint source made from a forward run's traces: the misfit and the residuals.
pub type Residuals = (f64, Vec<Vec<f32>>);

impl Worker {
    /// The traces of `config`'s run in `model`, finished as `run` finishes them. `generation`
    /// names the model: another process is sent it only when it changes.
    pub fn forward(
        &self,
        config: &Config,
        model: &Model,
        generation: u64,
    ) -> Result<Vec<Vec<f32>>> {
        match self {
            Worker::Here(compute) => forward_here(*compute, config, model),
            Worker::Process(remote) => remote.forward(config, model, generation),
        }
    }

    /// The gradient run of `config` in `model`, the adjoint source made from its traces by
    /// `adjoint_source`, getting the forward wavefield back as `strategy` says (replaying
    /// checkpoints or rebuilding from the band; a GPU and another process do either).
    pub fn gradient(
        &self,
        config: &Config,
        model: &Model,
        generation: u64,
        adjoint_source: impl FnOnce(&[Vec<f32>]) -> Result<Residuals>,
        strategy: Strategy,
    ) -> Result<ShotGradient> {
        match self {
            Worker::Here(compute) => {
                gradient_here(*compute, config, model, adjoint_source, strategy)
            }
            Worker::Process(remote) => {
                remote.gradient(config, model, generation, adjoint_source, strategy)
            }
        }
    }

    /// Whether the worker steps on a CPU, which is taken as slower than a device until timed.
    pub fn on_cpu(&self) -> bool {
        match self {
            Worker::Here(compute) => matches!(compute, Compute::Cpu),
            Worker::Process(remote) => remote.on_cpu,
        }
    }

    /// What the worker is, for the log.
    pub fn describe(&self) -> String {
        match self {
            Worker::Here(Compute::Cpu) => "this machine's CPU".into(),
            #[cfg(unix)]
            Worker::Here(Compute::Device(open)) => match open() {
                Ok(device) => device.name(),
                Err(e) => format!("a device that doesn't open: {e:#}"),
            },
            Worker::Process(remote) => format!("{} ({})", remote.command, remote.hello),
        }
    }
}

fn forward_here(compute: Compute, config: &Config, model: &Model) -> Result<Vec<Vec<f32>>> {
    let mut sim = Simulation::with_model(config, model.clone())?;
    match compute {
        Compute::Cpu => sim.run(None, false)?,
        #[cfg(unix)]
        Compute::Device(open) => crate::cuda::run(&mut sim, open()?, None, false)?,
    }
    Ok(std::mem::take(&mut sim.receivers.traces))
}

/// A shot's gradient run on this machine, on `compute`, its forward wavefield got back as
/// `strategy` says: an inversion's shots take it, and its Hessian's probes, which are
/// gradient runs driven by something other than a residual.
pub(crate) fn gradient_here(
    compute: Compute,
    config: &Config,
    model: &Model,
    adjoint_source: impl FnOnce(&[Vec<f32>]) -> Result<Residuals>,
    strategy: Strategy,
) -> Result<ShotGradient> {
    let mut sim = Simulation::with_model(config, model.clone())?;
    let adjoint_source = |r: &crate::receiver::Receivers| adjoint_source(&r.traces);
    let run = match compute {
        Compute::Cpu => gradient_with(&mut sim, adjoint_source, strategy)?,
        #[cfg(unix)]
        Compute::Device(open) => {
            crate::cuda::gradient_with(&mut sim, adjoint_source, strategy, open()?)?
        }
    };
    Ok(ShotGradient {
        misfit: run.misfit,
        velocities: run.gradient.velocities(model),
        loss: run.gradient.loss,
        illumination: run.illumination,
        memory_bytes: run.memory_bytes,
    })
}

/// How long each worker took over its last shot of each kind of job (seconds), by the
/// worker's place in the list, so that shots go where they finish soonest.
#[derive(Default)]
pub struct Pace {
    last: Mutex<HashMap<(&'static str, usize), f64>>,
    /// Every shot since [`Pace::drain`] was last asked.
    taken: Mutex<Vec<Taken>>,
}

/// A shot a worker ran.
#[derive(Clone, Debug)]
pub struct Taken {
    pub kind: &'static str,
    pub shot: usize,
    /// The worker's place in the list.
    pub worker: usize,
    pub seconds: f64,
}

/// Runs `job(worker, w, shot)` for every one of `shots` shots, `w` the worker's place in
/// `workers`, and hands the results to `fold` in the shots' order. One worker runs them in
/// turn on this thread, as a loop over the shots would. With more, each runs in a thread of
/// its own and takes the next shot when it is free, unless, from how long each took over its
/// last `kind` of job (`pace`), the shots left would all finish sooner without it: so a slow
/// CPU doesn't hold up the end by taking the last shot from a GPU four times faster. A CPU
/// among them steps on a pool of threads that leaves one for each device here. On a failure
/// no worker takes another shot, and the failure of the earliest shot that failed is
/// returned.
pub fn spread<T: Send>(
    workers: &[&Worker],
    shots: usize,
    kind: &'static str,
    pace: &Pace,
    job: impl Fn(&Worker, usize, usize) -> Result<T> + Sync,
    mut fold: impl FnMut(usize, usize, T) -> Result<()>,
) -> Result<()> {
    if let [worker] = workers {
        for s in 0..shots {
            fold(s, 0, job(worker, 0, s)?)?;
        }
        return Ok(());
    }
    let devices = workers
        .iter()
        .filter(|w| matches!(w, Worker::Here(c) if !matches!(c, Compute::Cpu)))
        .count();
    let pool = if devices > 0 {
        let threads = rayon::current_num_threads().saturating_sub(devices).max(1);
        Some(
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .context("a pool of threads for the CPU")?,
        )
    } else {
        None
    };
    let on_cpu: Vec<bool> = workers.iter().map(|w| w.on_cpu()).collect();
    let on_cpu = &on_cpu;
    let board = Mutex::new(Board {
        next: 0,
        shots,
        started: vec![None; workers.len()],
        failed: false,
    });
    let changed = Condvar::new();
    let (send, receive) = mpsc::channel();
    std::thread::scope(|scope| {
        for (w, &worker) in workers.iter().enumerate() {
            let (send, job, board, changed) = (send.clone(), &job, &board, &changed);
            let pool = pool
                .as_ref()
                .filter(|_| matches!(worker, Worker::Here(Compute::Cpu)));
            scope.spawn(move || {
                let next = || {
                    let b = board.lock().ok()?;
                    Board::take(b, changed, w, |v| pace.estimate(kind, v, on_cpu))
                };
                while let Some(s) = next() {
                    let began = Instant::now();
                    let result = match pool {
                        Some(pool) => pool.install(|| job(worker, w, s)),
                        None => job(worker, w, s),
                    };
                    if result.is_ok() {
                        pace.set(kind, s, w, began.elapsed().as_secs_f64());
                    }
                    if let Ok(mut b) = board.lock() {
                        b.started[w] = None;
                        b.failed |= result.is_err();
                    }
                    changed.notify_all();
                    if send.send((s, w, result)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(send);
        let mut finished = BTreeMap::new();
        let mut wanted = 0;
        let mut failure: Option<(usize, anyhow::Error)> = None;
        for (s, w, result) in receive {
            match result {
                Ok(t) => {
                    finished.insert(s, (w, t));
                }
                Err(e) => {
                    if failure.as_ref().is_none_or(|(f, _)| s < *f) {
                        failure = Some((s, e.context(format!("shot {s}"))));
                    }
                }
            }
            while failure.is_none()
                && let Some((w, t)) = finished.remove(&wanted)
            {
                if let Err(e) = fold(wanted, w, t) {
                    if let Ok(mut b) = board.lock() {
                        b.failed = true;
                    }
                    changed.notify_all();
                    failure = Some((wanted, e));
                }
                wanted += 1;
            }
        }
        match failure {
            Some((_, e)) => Err(e),
            None => {
                ensure!(wanted == shots, "only {wanted} of {shots} shots came back");
                Ok(())
            }
        }
    })
}

impl Pace {
    /// How long worker `w` takes over a shot of `kind`: its last one, or, before it has run
    /// one, its last of another kind scaled as a worker that has run both found them. In a
    /// trial, the CPU had a gradient's pace but no forward run's, took a forward shot from
    /// two GPUs as soon as the line search began (22 s against their 5 s), and held the
    /// iteration up by 6 s.
    fn of(&self, kind: &'static str, w: usize) -> Option<f64> {
        let last = self.last.lock().ok()?;
        if let Some(&t) = last.get(&(kind, w)) {
            return Some(t);
        }
        last.iter()
            .filter(|((k, v), _)| *v == w && *k != kind)
            .find_map(|(&(other, _), &t)| {
                last.iter()
                    .filter(|((k, _), _)| *k == other)
                    .find_map(|(&(_, u), &theirs)| Some(t * last.get(&(kind, u))? / theirs))
            })
    }
    /// How long worker `v` takes over a shot of `kind`, as [`Pace::of`] knows it, or else
    /// guessed: the fastest known pace of the kind, as a device's, for a device, and
    /// [`CPU_SLOWER`] times that for a CPU (`on_cpu` says which each worker is); with none
    /// known, 1 s and that for a CPU. In trials, a CPU beside two GPUs took a shot at the
    /// start and at the first forward runs, before either was timed, and held those rounds
    /// up to its 104 s against the GPUs' 26 s and its 22 s against their 5 s.
    fn estimate(&self, kind: &'static str, v: usize, on_cpu: &[bool]) -> Option<f64> {
        let known: Vec<Option<f64>> = (0..on_cpu.len()).map(|u| self.of(kind, u)).collect();
        if let Some(t) = known[v] {
            return Some(t);
        }
        let unit = known
            .iter()
            .zip(on_cpu)
            .filter_map(|(t, &cpu)| t.map(|t| if cpu { t / CPU_SLOWER } else { t }))
            .min_by(f64::total_cmp)
            .unwrap_or(1.0);
        Some(if on_cpu[v] { CPU_SLOWER * unit } else { unit })
    }

    fn set(&self, kind: &'static str, shot: usize, worker: usize, seconds: f64) {
        if let Ok(mut m) = self.last.lock() {
            m.insert((kind, worker), seconds);
        }
        if let Ok(mut t) = self.taken.lock() {
            t.push(Taken {
                kind,
                shot,
                worker,
                seconds,
            });
        }
    }

    /// The shots run since this was last asked, in the order they finished.
    pub fn drain(&self) -> Vec<Taken> {
        self.taken
            .lock()
            .map(|mut t| t.split_off(0))
            .unwrap_or_default()
    }
}

/// How many times longer a CPU is taken to be than a device over a shot, until it is timed:
/// gauss's six cores against its GTX 1080 took 4.0 times as long over Marmousi2's gradients
/// and forward runs. The Plan tab times `invert --gpu --cpu` by it too.
pub const CPU_SLOWER: f64 = 4.0;

/// Which shots the workers have taken, shared between their threads.
struct Board {
    /// The next shot to take, and the shots' count.
    next: usize,
    shots: usize,
    /// When each worker began the shot it is on, if it is on one.
    started: Vec<Option<Instant>>,
    failed: bool,
}

impl Board {
    /// The shot worker `w` takes next, waiting while the shots left would finish sooner
    /// without it, or none once there are none left (or one failed). `seconds` is how long
    /// each worker takes over a shot, if it is known.
    fn take(
        mut b: std::sync::MutexGuard<'_, Board>,
        changed: &Condvar,
        w: usize,
        seconds: impl Fn(usize) -> Option<f64>,
    ) -> Option<usize> {
        loop {
            if b.failed || b.next >= b.shots {
                return None;
            }
            if b.worth(w, &seconds) {
                let s = b.next;
                b.next += 1;
                b.started[w] = Some(Instant::now());
                return Some(s);
            }
            // Wake now and then too, in case a worker's pace has changed.
            b = changed.wait_timeout(b, Duration::from_secs(1)).ok()?.0;
        }
    }

    /// Whether worker `w`, free now, gets a shot when each of the shots left goes to the
    /// worker that would finish it first, as far as their paces are known; always while its
    /// own isn't.
    fn worth(&self, w: usize, seconds: &impl Fn(usize) -> Option<f64>) -> bool {
        if seconds(w).is_none() {
            return true;
        }
        // Each worker whose pace is known: when it is next free, from now, and its pace.
        let mut free: Vec<(usize, f64, f64)> = (0..self.started.len())
            .filter_map(|v| {
                let t = seconds(v)?;
                let busy = self.started[v].map_or(0.0, |began| t - began.elapsed().as_secs_f64());
                Some((v, busy.max(0.0), t))
            })
            .collect();
        for _ in self.next..self.shots {
            // The earliest finish, `w` first among equals.
            let (i, _) = free
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    (a.1 + a.2)
                        .total_cmp(&(b.1 + b.2))
                        .then((a.0 != w).cmp(&(b.0 != w)))
                })
                .expect("w is among them");
            if free[i].0 == w {
                return true;
            }
            free[i].1 += free[i].2;
        }
        false
    }
}
/// The messages, each a tag byte and its fields: numbers little-endian, arrays and text
/// after their lengths.
mod tag {
    /// Worker → inversion, once on starting: the protocol's version, whether it steps on a
    /// CPU, and what it runs on.
    pub const HELLO: u8 = b'H';
    /// Inversion → worker: the model (vp, vs, ρ on the interior nodes, then 1 and 1/Qp and
    /// 1/Qs where it attenuates, else 0).
    pub const MODEL: u8 = b'M';
    /// Inversion → worker: a forward run of the configuration that follows.
    pub const FORWARD: u8 = b'F';
    /// Inversion → worker: a gradient run of the configuration that follows, the forward
    /// wavefield got back as the two numbers after it say ([`super::put_strategy`]).
    pub const GRADIENT: u8 = b'G';
    /// Worker → inversion: a forward run's traces.
    pub const TRACES: u8 = b'T';
    /// Inversion → worker: the residuals of the traces just sent.
    pub const RESIDUALS: u8 = b'R';
    /// Inversion → worker: no residuals, since the misfit failed; the worker answers ERROR.
    pub const ABORT: u8 = b'A';
    /// Worker → inversion: the gradient in vp, vs and ρ, the illumination, and 1 with the
    /// gradient in 1/Qp and 1/Qs where the model attenuates, else 0.
    pub const DONE: u8 = b'D';
    /// Worker → inversion: what failed, after which it waits for the next job.
    pub const ERROR: u8 = b'E';
    /// Inversion → worker: stop.
    pub const QUIT: u8 = b'Q';
}

/// Changes with the messages, so that a worker built from other code refuses to start.
const PROTOCOL: u64 = 5;

/// Sends how a gradient run gets the forward wavefield back: 0 to replay checkpoints, 1 to
/// rebuild from the band, then the interval or segment asked for, 0 for the default.
fn put_strategy<R: Read, W: Write>(wire: &mut Wire<R, W>, strategy: Strategy) -> Result<()> {
    let (kind, steps) = match strategy {
        Strategy::Checkpoints { every } => (0, every),
        Strategy::Reconstruct { segment } => (1, segment),
        Strategy::Surface { .. } => bail!("a worker doesn't rebuild inside a surface"),
    };
    wire.put_u64(kind)?;
    wire.put_u64(steps.map_or(0, |n| n as u64))
}

/// Reads what [`put_strategy`] sent.
fn strategy<R: Read, W: Write>(wire: &mut Wire<R, W>) -> Result<Strategy> {
    let kind = wire.u64()?;
    let steps = match wire.u64()? {
        0 => None,
        n => Some(usize::try_from(n)?),
    };
    Ok(match kind {
        0 => Strategy::Checkpoints { every: steps },
        1 => Strategy::Reconstruct { segment: steps },
        k => bail!("{k} isn't a way to get a forward wavefield back"),
    })
}

struct Wire<R: Read, W: Write> {
    input: R,
    output: W,
}

impl<R: Read, W: Write> Wire<R, W> {
    fn tag(&mut self) -> Result<u8> {
        let mut b = [0u8];
        self.input.read_exact(&mut b)?;
        Ok(b[0])
    }
    fn u64(&mut self) -> Result<u64> {
        let mut b = [0u8; 8];
        self.input.read_exact(&mut b)?;
        Ok(u64::from_le_bytes(b))
    }
    fn bytes(&mut self) -> Result<Vec<u8>> {
        let n = self.u64()? as usize;
        let mut b = vec![0u8; n];
        self.input.read_exact(&mut b)?;
        Ok(b)
    }
    fn text(&mut self) -> Result<String> {
        Ok(String::from_utf8(self.bytes()?)?)
    }
    fn f32s(&mut self) -> Result<Vec<f32>> {
        let n = self.u64()? as usize;
        let mut b = vec![0u8; 4 * n];
        self.input.read_exact(&mut b)?;
        Ok(b.as_chunks::<4>()
            .0
            .iter()
            .map(|&c| f32::from_le_bytes(c))
            .collect())
    }
    fn f64s(&mut self) -> Result<Vec<f64>> {
        let n = self.u64()? as usize;
        let mut b = vec![0u8; 8 * n];
        self.input.read_exact(&mut b)?;
        Ok(b.as_chunks::<8>()
            .0
            .iter()
            .map(|&c| f64::from_le_bytes(c))
            .collect())
    }
    fn traces(&mut self) -> Result<Vec<Vec<f32>>> {
        (0..self.u64()?).map(|_| self.f32s()).collect()
    }

    fn put_tag(&mut self, t: u8) -> Result<()> {
        Ok(self.output.write_all(&[t])?)
    }
    fn put_u64(&mut self, v: u64) -> Result<()> {
        Ok(self.output.write_all(&v.to_le_bytes())?)
    }
    fn put_text(&mut self, s: &str) -> Result<()> {
        self.put_u64(s.len() as u64)?;
        Ok(self.output.write_all(s.as_bytes())?)
    }
    fn put_f32s(&mut self, v: &[f32]) -> Result<()> {
        self.put_u64(v.len() as u64)?;
        for x in v {
            self.output.write_all(&x.to_le_bytes())?;
        }
        Ok(())
    }
    fn put_f64s(&mut self, v: &[f64]) -> Result<()> {
        self.put_u64(v.len() as u64)?;
        for x in v {
            self.output.write_all(&x.to_le_bytes())?;
        }
        Ok(())
    }
    fn put_traces(&mut self, t: &[Vec<f32>]) -> Result<()> {
        self.put_u64(t.len() as u64)?;
        t.iter().try_for_each(|t| self.put_f32s(t))
    }
    fn flush(&mut self) -> Result<()> {
        Ok(self.output.flush()?)
    }

    /// Reads `expected`'s tag, or the error a worker sends instead when its job fails (the
    /// inner error, after which it is ready for the next job).
    fn expect(&mut self, expected: u8) -> Result<Result<()>> {
        match self.tag()? {
            t if t == expected => Ok(Ok(())),
            tag::ERROR => Ok(Err(anyhow!(self.text()?))),
            t => bail!(
                "the worker sent {:?} where {:?} was due",
                t as char,
                expected as char
            ),
        }
    }
}

/// A worker in another process: `vibe-rations worker` started by a shell command, such as
/// `ssh noether /srv/data/bin/vibe-rations worker --gpu`.
pub struct Remote {
    pub command: String,
    /// What the worker said it runs on.
    pub hello: String,
    /// Whether it steps on a CPU.
    pub on_cpu: bool,
    connection: Mutex<Connection>,
}

type Input = Box<dyn Read + Send>;
type Output = Box<dyn Write + Send>;

struct Connection {
    /// The process, if this started one.
    child: Option<Child>,
    wire: Wire<BufReader<Input>, BufWriter<Output>>,
    /// The model it holds, if any.
    generation: Option<u64>,
    /// Set when a message was cut off, after which nothing it sends can be trusted.
    broken: bool,
}

impl Remote {
    /// Starts `command` with `sh -c` and waits for its greeting.
    pub fn start(command: &str) -> Result<Self> {
        let mut child = Command::new("sh")
            .arg("-c")
            .arg(command)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .with_context(|| format!("starting {command}"))?;
        let (input, output) = (child.stdout.take().unwrap(), child.stdin.take().unwrap());
        let mut remote = Self::over(command, Box::new(input), Box::new(output))?;
        remote.connection.get_mut().unwrap().child = Some(child);
        Ok(remote)
    }

    /// A worker that answers on `input` what it is sent on `output`, named `name`.
    pub fn over(name: &str, input: Input, output: Output) -> Result<Self> {
        let command = name;
        let mut wire = Wire {
            input: BufReader::with_capacity(1 << 20, input),
            output: BufWriter::with_capacity(1 << 20, output),
        };
        let hello = (|| {
            wire.expect(tag::HELLO)??;
            let version = wire.u64()?;
            ensure!(
                version == PROTOCOL,
                "the worker speaks version {version} of the protocol, this inversion {PROTOCOL}: \
                 build both from the same code"
            );
            let on_cpu = wire.u64()? != 0;
            Ok((on_cpu, wire.text()?))
        })()
        .with_context(|| format!("no greeting from {command}"))?;
        let (on_cpu, hello) = hello;
        Ok(Self {
            command: command.to_string(),
            hello,
            on_cpu,
            connection: Mutex::new(Connection {
                child: None,
                wire,
                generation: None,
                broken: false,
            }),
        })
    }

    fn forward(&self, config: &Config, model: &Model, generation: u64) -> Result<Vec<Vec<f32>>> {
        self.talk(|c| {
            c.send_model(model, generation)?;
            c.wire.put_tag(tag::FORWARD)?;
            c.wire.put_text(&config.to_toml()?)?;
            c.wire.flush()?;
            if let Err(e) = c.wire.expect(tag::TRACES)? {
                return Ok(Err(e));
            }
            Ok(Ok(c.wire.traces()?))
        })
    }

    fn gradient(
        &self,
        config: &Config,
        model: &Model,
        generation: u64,
        adjoint_source: impl FnOnce(&[Vec<f32>]) -> Result<Residuals>,
        strategy: Strategy,
    ) -> Result<ShotGradient> {
        self.talk(|c| {
            c.send_model(model, generation)?;
            c.wire.put_tag(tag::GRADIENT)?;
            c.wire.put_text(&config.to_toml()?)?;
            put_strategy(&mut c.wire, strategy)?;
            c.wire.flush()?;
            if let Err(e) = c.wire.expect(tag::TRACES)? {
                return Ok(Err(e));
            }
            let traces = c.wire.traces()?;
            let misfit = match adjoint_source(&traces) {
                Ok((misfit, residuals)) => {
                    c.wire.put_tag(tag::RESIDUALS)?;
                    c.wire.put_traces(&residuals)?;
                    c.wire.flush()?;
                    misfit
                }
                Err(e) => {
                    c.wire.put_tag(tag::ABORT)?;
                    c.wire.flush()?;
                    // The worker answers with an error, which says nothing new.
                    let _ = c.wire.expect(tag::DONE)?;
                    return Ok(Err(e));
                }
            };
            if let Err(e) = c.wire.expect(tag::DONE)? {
                return Ok(Err(e));
            }
            let velocities = [c.wire.f64s()?, c.wire.f64s()?, c.wire.f64s()?];
            let illumination = c.wire.f64s()?;
            // Then, where the model attenuates, the gradient for 1/Qp and 1/Qs.
            let loss = match c.wire.u64()? {
                0 => None,
                1 => Some([c.wire.f64s()?, c.wire.f64s()?]),
                n => bail!("{n} where a gradient says whether it has the quality factors'"),
            };
            Ok(Ok(ShotGradient {
                misfit,
                velocities,
                loss,
                illumination,
                memory_bytes: 0,
            }))
        })
    }

    /// Runs one exchange, which returns a job's failure inside, after which the worker is
    /// ready for the next, and anything else (a pipe that closed, a message out of turn)
    /// outside, after which it is broken for good.
    fn talk<T>(&self, exchange: impl FnOnce(&mut Connection) -> Result<Result<T>>) -> Result<T> {
        let mut c = self
            .connection
            .lock()
            .map_err(|_| anyhow!("{}: a thread failed while talking to it", self.command))?;
        ensure!(
            !c.broken,
            "worker {} stopped answering earlier",
            self.command
        );
        let result = exchange(&mut c).unwrap_or_else(|e| {
            c.broken = true;
            Err(e)
        });
        result.with_context(|| format!("worker {}", self.command))
    }
}

impl Connection {
    fn send_model(&mut self, model: &Model, generation: u64) -> Result<()> {
        if self.generation == Some(generation) {
            return Ok(());
        }
        self.generation = None;
        self.wire.put_tag(tag::MODEL)?;
        self.wire.put_f32s(&model.vp)?;
        self.wire.put_f32s(&model.vs)?;
        self.wire.put_f32s(&model.rho)?;
        // Then what it loses, where it attenuates: 1/Qp and 1/Qs.
        match &model.loss {
            Some(loss) => {
                self.wire.put_u64(1)?;
                self.wire.put_f32s(&loss.p)?;
                self.wire.put_f32s(&loss.s)?;
            }
            None => self.wire.put_u64(0)?,
        }
        self.generation = Some(generation);
        Ok(())
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        if let Ok(c) = self.connection.get_mut() {
            if !c.broken {
                let _ = c.wire.put_tag(tag::QUIT).and_then(|()| c.wire.flush());
            }
            // Closing its input ends a worker that didn't read the last message.
            let Connection { child, wire, .. } = c;
            if let Some(child) = child {
                drop(std::mem::replace(
                    wire.output.get_mut(),
                    Box::new(std::io::sink()),
                ));
                let _ = child.wait();
            }
        }
    }
}

/// `vibe-rations worker`: answers an inversion's jobs on `input` and `output` (standard input
/// and output), running them where `compute` says, until told to stop or the input ends.
pub fn serve(input: impl Read, output: impl Write, compute: Compute, about: &str) -> Result<()> {
    let mut wire = Wire {
        input: BufReader::with_capacity(1 << 20, input),
        output: BufWriter::with_capacity(1 << 20, output),
    };
    wire.put_tag(tag::HELLO)?;
    wire.put_u64(PROTOCOL)?;
    wire.put_u64(matches!(compute, Compute::Cpu) as u64)?;
    wire.put_text(about)?;
    wire.flush()?;
    // The arrays last sent, and the model made of them when a job gave the grid.
    let mut arrays: Option<([Vec<f32>; 3], Option<Loss>)> = None;
    let mut model: Option<Model> = None;
    loop {
        let t = match wire.tag() {
            Ok(t) => t,
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::UnexpectedEof) =>
            {
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        match t {
            tag::QUIT => return Ok(()),
            tag::MODEL => {
                let speeds = [wire.f32s()?, wire.f32s()?, wire.f32s()?];
                let loss = match wire.u64()? {
                    0 => None,
                    1 => Some(Loss {
                        p: wire.f32s()?,
                        s: wire.f32s()?,
                    }),
                    n => bail!("{n} where a model says whether it attenuates"),
                };
                arrays = Some((speeds, loss));
            }
            tag::FORWARD | tag::GRADIENT => {
                let text = wire.text()?;
                let how = match t {
                    tag::GRADIENT => strategy(&mut wire)?,
                    _ => Strategy::default(),
                };
                let set_up = Config::from_toml(&text).and_then(|config| {
                    let grid = Simulation::grid(&config)?;
                    if let Some(([vp, ..], loss)) = &arrays {
                        let lost = loss.as_ref().map_or(vp.len(), |l| l.p.len().min(l.s.len()));
                        ensure!(
                            vp.len() == grid.interior_len() && lost == vp.len(),
                            "the model has {} nodes and the configuration's grid {}",
                            vp.len().min(lost),
                            grid.interior_len()
                        );
                    }
                    if let Some(([vp, vs, rho], loss)) = arrays.take() {
                        model = Some(Model {
                            grid,
                            vp,
                            vs,
                            rho,
                            loss,
                        });
                    }
                    let m = model.as_ref().context("no model was sent")?;
                    ensure!(
                        m.grid.n == grid.n,
                        "the model's grid isn't the configuration's"
                    );
                    Ok(config)
                });
                let (config, model) = match set_up.map(|c| (c, model.as_ref().unwrap())) {
                    Ok(set_up) => set_up,
                    Err(e) => {
                        send_error(&mut wire, &e)?;
                        continue;
                    }
                };
                if t == tag::FORWARD {
                    match forward_here(compute, &config, model) {
                        Ok(traces) => {
                            wire.put_tag(tag::TRACES)?;
                            wire.put_traces(&traces)?;
                            wire.flush()?;
                        }
                        Err(e) => send_error(&mut wire, &e)?,
                    }
                    continue;
                }
                // Whether the inversion's side failed, which ends the exchange.
                let mut cut = false;
                let adjoint_source = |traces: &[Vec<f32>]| -> Result<Residuals> {
                    wire.put_tag(tag::TRACES)?;
                    wire.put_traces(traces)?;
                    wire.flush()?;
                    match wire.tag()? {
                        tag::RESIDUALS => Ok((0.0, wire.traces()?)),
                        tag::ABORT => bail!("the inversion couldn't make the residuals"),
                        t => {
                            cut = true;
                            bail!("{:?} where residuals were due", t as char)
                        }
                    }
                };
                let run = gradient_here(compute, &config, model, adjoint_source, how);
                ensure!(!cut, "the inversion sent something out of turn");
                match run {
                    Ok(run) => {
                        wire.put_tag(tag::DONE)?;
                        run.velocities.iter().try_for_each(|v| wire.put_f64s(v))?;
                        wire.put_f64s(&run.illumination)?;
                        match &run.loss {
                            Some(loss) => {
                                wire.put_u64(1)?;
                                loss.iter().try_for_each(|v| wire.put_f64s(v))?;
                            }
                            None => wire.put_u64(0)?,
                        }
                        wire.flush()?;
                    }
                    Err(e) => send_error(&mut wire, &e)?,
                }
            }
            t => bail!("a message tagged {:?} isn't a job", t as char),
        }
    }
}

fn send_error<R: Read, W: Write>(wire: &mut Wire<R, W>, e: &anyhow::Error) -> Result<()> {
    wire.put_tag(tag::ERROR)?;
    wire.put_text(&format!("{e:#}"))?;
    wire.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A CPU four times slower than two GPUs takes none of five shots, since the GPUs finish
    /// them in 3 s, but the seventh, which it finishes as soon as they would; and a worker
    /// whose pace isn't known yet takes one.
    #[test]
    fn a_slow_worker_takes_a_shot_only_if_it_ends_no_later() {
        let paces = [Some(4.0), Some(1.0), Some(1.0)];
        let board = |shots| Board {
            next: 0,
            shots,
            started: vec![None; 3],
            failed: false,
        };
        let seconds = |v: usize| paces[v];
        assert!(!board(5).worth(0, &seconds));
        assert!(board(5).worth(1, &seconds) && board(5).worth(2, &seconds));
        assert!(!board(6).worth(0, &seconds));
        assert!(board(7).worth(0, &seconds));
        // Two shots left and both GPUs just begun on one: the CPU would end at 4 s, they at
        // 2 s; unless the CPU's pace isn't known.
        let mut b = board(2);
        b.started = vec![None, Some(Instant::now()), Some(Instant::now())];
        assert!(!b.worth(0, &seconds));
        assert!(b.worth(0, &|v: usize| (v > 0).then_some(1.0)));
    }

    /// A worker that has run one kind of job but not another is paced at the second as a
    /// worker that has run both found their ratio.
    #[test]
    fn a_pace_carries_over_between_kinds() {
        let pace = Pace::default();
        pace.set("gradient", 0, 1, 26.0);
        assert_eq!(pace.of("forward", 1), None);
        pace.set("forward", 0, 1, 5.2);
        pace.set("gradient", 1, 2, 104.0);
        assert_eq!(pace.of("gradient", 2), Some(104.0));
        assert_eq!(pace.of("forward", 2), Some(104.0 * 5.2 / 26.0));
        assert_eq!(pace.of("forward", 0), None);
        assert_eq!(pace.drain().len(), 3);
        assert!(pace.drain().is_empty());
    }

    /// Before any is timed, a CPU is paced at four times a device: beside one GPU it takes one
    /// of five shots (the GPU's fourth would end with it), beside two none; once a device is
    /// timed the CPU is four times that, and once it is timed itself, its own.
    #[test]
    fn a_cpu_is_taken_as_four_times_slower_until_timed() {
        let pace = Pace::default();
        let both = [true, false];
        assert_eq!(pace.estimate("gradient", 0, &both), Some(4.0));
        assert_eq!(pace.estimate("gradient", 1, &both), Some(1.0));
        let board = |workers| Board {
            next: 0,
            shots: 5,
            started: vec![None; workers],
            failed: false,
        };
        let one = |v| pace.estimate("gradient", v, &both);
        assert!(board(2).worth(0, &one));
        let three = [true, false, false];
        let two = |v| pace.estimate("gradient", v, &three);
        assert!(!board(3).worth(0, &two) && board(3).worth(1, &two));
        pace.set("gradient", 0, 1, 26.0);
        assert_eq!(pace.estimate("gradient", 0, &both), Some(104.0));
        pace.set("gradient", 1, 0, 100.0);
        assert_eq!(pace.estimate("gradient", 0, &both), Some(100.0));
        assert_eq!(pace.estimate("forward", 0, &both), Some(4.0));
    }
}
