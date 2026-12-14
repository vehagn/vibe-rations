//! A gradient run on a device: [`crate::gradient::gradient`]'s checkpointed replay, with
//! every step, strain rate, correlation and sum on the device, in the CPU's order and
//! arithmetic, so the gradient, the illumination and the traces are the CPU's bit for bit.
//!
//! What crosses: the checkpoints, down on the way forward and up again for each segment's
//! replay (the host keeps them, since the device has less memory); the traces once, for the
//! misfit; the residuals once, as the adjoint's sources; and the sums at the end. A segment's
//! velocities, both runs and the sums stay on the device.
//!
//! Or [`crate::gradient::gradient_with`]'s rebuild from the band ([`rebuild`]): the forward
//! run taken back a step at a time from the band's records, which cross a record a step,
//! down when saved and up when taken back, and stay on the host with the checkpoints. The
//! device then holds one copy of the velocities where a replay holds a segment's.

use anyhow::{Result, bail, ensure};

use super::{Args, Device, GpuSolver, Kernel, LINE, Shared, bytes, bytes_mut};
use crate::adjoint::Adjoint;
use crate::gradient::{
    PressureResiduals, Run, Strategy, Sums, checkpoint_interval, reconstruction_segment,
    residuals_of, to_nodes,
};
use crate::receiver::Receivers;
use crate::replay::{self, Correlate};
use crate::simulation::Simulation;
use crate::solver::{PointOp, State};

/// [`crate::gradient::gradient`] on `device`: runs `sim` (fresh, at step 0) forward with a
/// checkpoint every `checkpoint_every` steps (by default [`checkpoint_interval`]'s), hands the
/// receivers to `adjoint_source`, then runs the adjoint back, replaying the forward run a
/// segment at a time, and correlates the two. The same results bit for bit, whatever either
/// interval, unless the device fuses products into sums ([`Device::name`] says).
///
/// Afterwards `sim` holds the recorded traces and the forward run's last state.
pub fn gradient<D: Device>(
    sim: &mut Simulation,
    adjoint_source: impl FnOnce(&Receivers) -> Result<(f64, Vec<Vec<f32>>)>,
    checkpoint_every: Option<usize>,
    device: D,
) -> Result<Run> {
    let replayed = replay(sim, adjoint_source, checkpoint_every, device, &[])?;
    Ok(replayed.run)
}

/// [`crate::gradient::gradient_with`] on `device`: the forward wavefield replayed from
/// checkpoints ([`gradient`]) or rebuilt backwards from the band ([`Strategy::Reconstruct`]),
/// the CPU's results bit for bit either way. Rebuilding inside a surface is the CPU's alone.
pub fn gradient_with<D: Device>(
    sim: &mut Simulation,
    adjoint_source: impl FnOnce(&Receivers) -> Result<(f64, Vec<Vec<f32>>)>,
    strategy: Strategy,
    device: D,
) -> Result<Run> {
    match strategy {
        Strategy::Checkpoints { every } => gradient(sim, adjoint_source, every, device),
        Strategy::Reconstruct { segment } => rebuild(sim, adjoint_source, segment, device),
        Strategy::Surface { .. } => {
            bail!("a GPU doesn't rebuild the wavefield inside a surface; the CPU does")
        }
    }
}

/// What a replayed gradient's refusal suggests instead.
const REBUILD_NEEDS_LESS: &str = "; rebuilding the forward wavefield from the band needs less \
     (`gradient --reconstruct`, `[inversion] reconstruct = true`)";

/// The bytes [`Correlations`] puts on the device: the strains and `slots` copies of the
/// forward velocities, the sums and the illumination.
fn correlations_bytes(slots: usize, len: usize, interior: usize) -> usize {
    4 * (12 + 3 * slots) * len + 64 * len + 8 * interior
}

/// Refuses a gradient whose adjoint run and correlations can't fit beside the forward run
/// before that run steps, not after it: on whole Marmousi2 a replay that couldn't fit ran its
/// forward pass for a minute first. The adjoint's fields alone are counted, a bound below its
/// need, so this never refuses what would fit; [`Correlations::new`] checks the rest.
fn room_after_forward<D: Device>(
    device: &Shared<D>,
    slots: usize,
    len: usize,
    interior: usize,
    instead: &str,
) -> Result<()> {
    let need = 4 * 17 * len + correlations_bytes(slots, len, interior);
    if let Some(free) = device.clone().free_bytes()? {
        ensure!(
            need <= free,
            "the gradient needs at least {:.2} GiB more on the GPU beside the forward run, which \
             leaves {:.2} GiB free{instead}",
            need as f64 / (1u64 << 30) as f64,
            free as f64 / (1u64 << 30) as f64
        );
    }
    Ok(())
}

/// The rebuild from the band on `device`, in the CPU's segments and order
/// ([`crate::gradient::gradient_with`] with [`Strategy::Reconstruct`]), so with its bits:
/// forward with a checkpoint at the start of every segment but the last, whose band is saved
/// on the way; then back a segment at a time, each but the last replayed from its checkpoint
/// to save its band, its steps taken back from the band's records
/// ([`GpuSolver::step_back`]) as the adjoint run steps back beside them.
fn rebuild<D: Device>(
    sim: &mut Simulation,
    adjoint_source: impl FnOnce(&Receivers) -> Result<(f64, Vec<Vec<f32>>)>,
    segment: Option<usize>,
    device: D,
) -> Result<Run> {
    ensure!(sim.solver.step == 0, "the forward run must start at rest");
    // A step in a medium that attenuates isn't taken back, on the CPU either.
    if sim.solver.relaxation().is_some() {
        return Err(crate::attenuation::not_rebuilt());
    }
    ensure!(
        device.doubles(),
        "{} has no double precision, in which a gradient's correlations are summed: it steps \
         forward runs only",
        device.name()
    );
    let steps = sim.steps;
    let band = sim.band();
    let blen = band.len();
    let every = reconstruction_segment(
        steps,
        sim.solver.state_bytes() as u64,
        4 * blen as u64,
        segment,
    );
    let segments = steps.div_ceil(every);
    // The last segment needs no checkpoint: its band is saved on the way forward.
    let last = segments.saturating_sub(1) * every;
    let device = Shared::new(device);
    let g = sim.solver.grid();
    let len = g.padded_len();

    let mut forward = GpuSolver::new(device.clone(), &sim.solver)?;
    forward.attach(&sim.sources, steps, &sim.receivers)?;
    let on_device = forward.band(&band)?;
    room_after_forward(&device, 1, len, g.interior_len(), "")?;
    let mut records = vec![0.0f32; every * blen];
    let mut checkpoints: Vec<State> = Vec::with_capacity(segments);
    for n in 0..steps {
        if n.is_multiple_of(every) && n < last {
            checkpoints.push(replay::Forward::checkpoint(&mut forward, sim)?);
        }
        if n >= last {
            let r = (n - last) * blen;
            forward.save_band(&on_device, &mut records[r..r + blen])?;
        }
        replay::Forward::advance(&mut forward, sim, n)?;
        if (n.is_multiple_of(100) || n + 1 == steps) && !forward.peak_velocity()?.is_finite() {
            bail!("the forward wavefield blew up by step {}", n + 1);
        }
    }
    forward.fetch(&mut sim.receivers)?;
    forward.download(&mut sim.solver)?;
    let (misfit, residuals) = residuals_of(sim, adjoint_source)?;
    let pressure = PressureResiduals::new(sim, &residuals);
    let back = adjoint_run(&device, &Adjoint::new(sim, residuals)?, steps)?;
    // One slot: the velocities after the step being taken back.
    let mut c = Correlations::new(device, back, pressure, steps, 1, len, g.interior_len())?;
    c.add_pressure(steps)?;
    let after = c.segment[0];
    for s in (0..segments).rev() {
        let start = s * every;
        let end = (start + every).min(steps);
        if start < last {
            // Replay the segment for its band; it ends where the next one started.
            forward.upload_state(&checkpoints[s])?;
            for n in start..end {
                let r = (n - start) * blen;
                forward.save_band(&on_device, &mut records[r..r + blen])?;
                forward.step()?;
            }
        }
        for n in (start..end).rev() {
            c.keep_slot(&forward, 0)?;
            let r = (n - start) * blen;
            forward.step_back(&on_device, &records[r..r + blen])?;
            replay::gradient_step(&mut c, &forward, n, forward.velocities(), after)?;
        }
        ensure!(
            c.back.peak_velocity()?.is_finite(),
            "the adjoint wavefield blew up"
        );
    }
    // As on the CPU, the solver holds the state rebuilt before the first step.
    forward.download(&mut sim.solver)?;
    let (sums, illumination) = c.finish()?;
    // On the host: the run, the checkpoints, the band's records and runs, and the sums.
    let held: usize = checkpoints.iter().map(State::memory_bytes).sum();
    let memory_bytes = sim.memory_bytes()
        + held
        + 4 * records.len()
        + band.memory_bytes()
        + 64 * len
        + 8 * illumination.len();
    Ok(Run {
        gradient: to_nodes(&sim.solver, &sums),
        misfit,
        checkpoint_every: every,
        memory_bytes,
        illumination,
        strategy: Strategy::Reconstruct {
            segment: Some(every),
        },
    })
}

/// What [`replay`] leaves besides the gradient run.
pub(super) struct Replayed<D: Device> {
    pub(super) run: Run,
    /// The correlations' sums the gradient came from.
    pub(super) sums: Sums,
    /// The forward run on the device, as the last replay left it.
    pub(super) forward: GpuSolver<Shared<D>>,
    /// Per step and position asked for, as `hessian_block` keeps them on the CPU: the
    /// forward velocities' change over the step and its strain rates, and the adjoint
    /// velocities and strain that the step's correlations read.
    pub(super) kept: [Vec<[f32; 9]>; 2],
    /// Where the device holds them, a row of nine values a position for each step: the
    /// adjoint run's as kept, the forward run's with the velocities after each step rather
    /// than their change.
    pub(super) kept_at: [u64; 2],
}

/// [`gradient`], keeping the values at the padded positions `points` for every step.
pub(super) fn replay<D: Device>(
    sim: &mut Simulation,
    adjoint_source: impl FnOnce(&Receivers) -> Result<(f64, Vec<Vec<f32>>)>,
    checkpoint_every: Option<usize>,
    device: D,
    points: &[usize],
) -> Result<Replayed<D>> {
    ensure!(sim.solver.step == 0, "the forward run must start at rest");
    // The CPU's replay takes it; the kernels' doesn't keep what the relaxations make of the
    // adjoint strain yet.
    sim.solver.refuse_attenuation("a gradient on a GPU")?;
    ensure!(
        device.doubles(),
        "{} has no double precision, in which a gradient's correlations are summed: it steps \
         forward runs only",
        device.name()
    );
    let steps = sim.steps;
    let every = checkpoint_interval(steps, checkpoint_every, sim.solver.mechanisms());
    let device = Shared::new(device);
    let g = sim.solver.grid();
    let len = g.padded_len();

    let mut forward = GpuSolver::new(device.clone(), &sim.solver)?;
    forward.attach(&sim.sources, steps, &sim.receivers)?;
    let slots = every + 1;
    room_after_forward(&device, slots, len, g.interior_len(), REBUILD_NEEDS_LESS)?;
    let checkpoints = replay::run_forward(sim, &mut forward, every)?;
    forward.fetch(&mut sim.receivers)?;
    forward.download(&mut sim.solver)?;
    // As on the CPU: the misfit of the traces as `run` writes them, its derivative taken back
    // to the samples the solver recorded.
    let (misfit, residuals) = residuals_of(sim, adjoint_source)?;
    let pressure = PressureResiduals::new(sim, &residuals);
    // The adjoint run, from the state Adjoint::new starts it in.
    let back = adjoint_run(&device, &Adjoint::new(sim, residuals)?, steps)?;
    let mut c = Correlations::new(device, back, pressure, steps, slots, len, g.interior_len())?;
    c.add_pressure(steps)?;
    c.keeper = Keeper::new(&mut c.device, points, steps)?;
    let mut segments = Segments { forward, c };
    replay::run_back(sim, &mut segments, &checkpoints, every)?;
    let Segments { forward, mut c } = segments;

    let kept_at = c.keeper.as_ref().map_or([0; 2], |k| k.rows);
    let kept = match c.keeper.take() {
        // The velocities' change from the velocities after each step, those before the
        // first from the run's start.
        Some(k) => {
            let start = checkpoints[0].fields().velocities();
            let initial: Vec<[f32; 3]> = points.iter().map(|&p| start.map(|v| v[p])).collect();
            let [mut forward, adjoint] = k.fetch(&mut c.device)?;
            let np = points.len();
            for n in (0..steps).rev() {
                for i in 0..np {
                    let previous = match n {
                        0 => initial[i],
                        _ => std::array::from_fn(|q| forward[(n - 1) * np + i][q]),
                    };
                    let value = &mut forward[n * np + i];
                    for q in 0..3 {
                        value[q] -= previous[q];
                    }
                }
            }
            [forward, adjoint]
        }
        None => [Vec::new(), Vec::new()],
    };
    let (sums, illumination) = c.finish()?;
    // On the host: the run, the checkpoints and the sums.
    let held: usize = checkpoints.iter().map(State::memory_bytes).sum();
    let memory_bytes = sim.memory_bytes() + held + 64 * len + 8 * illumination.len();
    let run = Run {
        gradient: to_nodes(&sim.solver, &sums),
        misfit,
        checkpoint_every: every,
        memory_bytes,
        illumination,
        strategy: Strategy::Checkpoints { every: Some(every) },
    };
    Ok(Replayed {
        run,
        sums,
        forward,
        kept,
        kept_at,
    })
}

/// What keeps the values at a few positions for every step on the device: each step's row
/// of nine values a position, read by the receivers' kernel from nine arrays at a time.
struct Keeper {
    args: Args,
    /// The forward run's rows and the adjoint run's.
    rows: [u64; 2],
    points: usize,
    steps: usize,
}

impl Keeper {
    /// For the padded positions `points` over `steps` steps; `None` for none.
    fn new<D: Device>(
        device: &mut Shared<D>,
        points: &[usize],
        steps: usize,
    ) -> Result<Option<Self>> {
        if points.is_empty() {
            return Ok(None);
        }
        let width = 9 * points.len();
        ensure!(
            steps * width < i32::MAX as usize,
            "too many positions to keep for {steps} steps"
        );
        let bytes_needed = 2 * 4 * steps * width;
        if let Some(free) = device.free_bytes()? {
            ensure!(
                bytes_needed <= free,
                "the positions' values need {:.2} GiB more on the GPU, which has {:.2} GiB free",
                bytes_needed as f64 / (1u64 << 30) as f64,
                free as f64 / (1u64 << 30) as f64
            );
        }
        let field: Vec<i32> = (0..points.len()).flat_map(|_| 0..9).collect();
        let index: Vec<i32> = points.iter().flat_map(|&p| [p as i32; 9]).collect();
        let mut put = |data: &[u8]| -> Result<u64> {
            let at = device.alloc(data.len())?;
            device.upload(at, data)?;
            Ok(at)
        };
        let args = Args {
            term_field: put(bytes(&field))?,
            term_index: put(bytes(&index))?,
            from: 0,
            to: width as i32,
            ..Args::default()
        };
        let rows = [
            device.alloc(4 * steps * width)?,
            device.alloc(4 * steps * width)?,
        ];
        Ok(Some(Self {
            args,
            rows,
            points: points.len(),
            steps,
        }))
    }

    /// Copies what `arrays` hold at the positions into row `n` of run `which`'s rows.
    fn keep<D: Device>(
        &mut self,
        device: &mut Shared<D>,
        n: usize,
        which: usize,
        arrays: [u64; 9],
    ) -> Result<()> {
        let args = Args {
            f: arrays,
            gathered: self.rows[which],
            row: n as i32,
            ..self.args
        };
        let grid = [(9 * self.points as u32).div_ceil(LINE), 1, 1];
        device.launch(Kernel::Gather, grid, [LINE, 1, 1], &args)
    }

    /// Both runs' rows.
    fn fetch<D: Device>(&self, device: &mut Shared<D>) -> Result<[Vec<[f32; 9]>; 2]> {
        let mut out = [(); 2].map(|_| vec![[0.0f32; 9]; self.steps * self.points]);
        for (rows, at) in out.iter_mut().zip(self.rows) {
            device.download(at, bytes_mut(rows))?;
        }
        Ok(out)
    }
}

/// A GPU's run as a replay's forward run.
impl<D: Device> replay::Forward for GpuSolver<Shared<D>> {
    type Checkpoint = State;
    const WAVEFIELDS: &'static str = "forward";

    fn checkpoint(&mut self, sim: &Simulation) -> Result<State> {
        let mut state = sim.solver.blank_state();
        self.download_state(&mut state)?;
        Ok(state)
    }

    fn advance(&mut self, sim: &mut Simulation, n: usize) -> Result<()> {
        self.step()?;
        if n.is_multiple_of(sim.record_every) {
            self.record(&mut sim.receivers)?;
        }
        Ok(())
    }

    fn finite(&mut self, _: &Simulation) -> Result<bool> {
        Ok(self.peak_velocity()?.is_finite())
    }
}

/// A gradient's way back on a device: the forward run, replayed into the segment's slots,
/// and what correlates it.
struct Segments<D: Device> {
    forward: GpuSolver<Shared<D>>,
    c: Correlations<D>,
}

impl<D: Device> replay::Back for Segments<D> {
    type Checkpoint = State;
    const WAVEFIELDS: &'static str = "the adjoint wavefield";

    fn restore(&mut self, _: &mut Simulation, checkpoint: &State) -> Result<()> {
        self.forward.upload_state(checkpoint)?;
        self.c.keep_slot(&self.forward, 0)
    }

    fn replay(&mut self, _: &mut Simulation, slot: usize) -> Result<()> {
        self.forward.step()?;
        self.c.keep_slot(&self.forward, slot)
    }

    fn step_back(&mut self, _: &Simulation, n: usize, before: usize) -> Result<()> {
        let (before, after) = (self.c.segment[before], self.c.segment[before + 1]);
        replay::gradient_step(&mut self.c, &self.forward, n, before, after)
    }

    fn finite(&mut self) -> Result<bool> {
        Ok(self.c.back.peak_velocity()?.is_finite())
    }
}

/// An adjoint run on the device, from the state `adjoint` starts in, its residuals attached:
/// the velocity residuals' operators, then the pressure residuals', a column each, as
/// [`Adjoint::injections`] lists them, zeros skipped.
pub(super) fn adjoint_run<D: Device>(
    device: &Shared<D>,
    adjoint: &Adjoint,
    steps: usize,
) -> Result<GpuSolver<Shared<D>>> {
    let mut back = GpuSolver::new(device.clone(), &adjoint.solver)?;
    let ([velocity, stress], values) = adjoint.injections();
    let columns = velocity.len() + stress.len();
    let velocity: Vec<(&PointOp, usize)> = velocity.into_iter().zip(0..).collect();
    let stress: Vec<(&PointOp, usize)> = stress.into_iter().zip(velocity.len()..).collect();
    back.attach_ops([&velocity, &stress], columns, &values, steps, &[], 0)?;
    back.args.skip = 1;
    Ok(back)
}

/// The adjoint run on the device and what it is correlated into, with a segment's forward
/// velocities.
struct Correlations<D: Device> {
    device: Shared<D>,
    /// The adjoint run.
    back: GpuSolver<Shared<D>>,
    /// What the kernels read: the adjoint run's arguments with these arrays.
    args: Args,
    /// Slots for the forward velocities: a replayed segment's before its first step and
    /// after each of its steps, or a rebuilt step's after it.
    segment: Vec<[u64; 3]>,
    /// The forward strain rate and the adjoint strain.
    strain: [u64; 6],
    adjoint_strain: [u64; 6],
    /// The pressure residuals, and their terms and values (by sample) on the device, if
    /// pressure was recorded.
    pressure: PressureResiduals,
    pressure_args: Option<Args>,
    /// What keeps the values at a few positions, if any are asked for.
    keeper: Option<Keeper>,
    steps: usize,
    len: usize,
    interior: usize,
}

impl<D: Device> Correlations<D> {
    fn new(
        mut device: Shared<D>,
        back: GpuSolver<Shared<D>>,
        pressure: PressureResiduals,
        steps: usize,
        slots: usize,
        len: usize,
        interior: usize,
    ) -> Result<Self> {
        let need = correlations_bytes(slots, len, interior);
        if let Some(free) = device.free_bytes()? {
            ensure!(
                need <= free,
                "the gradient's correlations need {:.2} GiB more on the GPU, which has {:.2} \
                 GiB free",
                need as f64 / (1u64 << 30) as f64,
                free as f64 / (1u64 << 30) as f64
            );
        }
        let zeros = |device: &mut Shared<D>, bytes: usize| -> Result<u64> {
            let at = device.alloc(bytes)?;
            device.upload(at, &vec![0u8; bytes])?;
            Ok(at)
        };
        let mut args = back.args;
        let strain = std::array::from_fn(|_| 0);
        let mut c = Self {
            args,
            back,
            segment: Vec::with_capacity(slots),
            strain,
            adjoint_strain: strain,
            pressure,
            pressure_args: None,
            keeper: None,
            steps,
            len,
            interior,
            device,
        };
        for a in &mut c.strain {
            *a = c.device.alloc(4 * len)?;
        }
        for a in &mut c.adjoint_strain {
            *a = zeros(&mut c.device, 4 * len)?;
        }
        for _ in 0..slots {
            let slot = [(); 3].map(|_| c.device.alloc(4 * len));
            let [x, y, z] = slot;
            c.segment.push([x?, y?, z?]);
        }
        args.sums = zeros(&mut c.device, 64 * len)?;
        args.lit = zeros(&mut c.device, 8 * interior)?;
        args.volume = c.back.grid.cell_volume();
        args.ea = c.adjoint_strain;
        c.args = args;

        let base = Args {
            e: c.adjoint_strain,
            ..c.args
        };
        c.pressure_args = pressure_terms(&mut c.device, &c.pressure, base)?;
        Ok(c)
    }

    /// Copies the forward run's velocities into the segment's slot `i`.
    fn keep_slot(&mut self, forward: &GpuSolver<Shared<D>>, i: usize) -> Result<()> {
        let args = Args {
            v: self.segment[i],
            ..forward.args
        };
        let grid = [(self.len as u32).div_ceil(LINE), 1, 1];
        self.device.launch(Kernel::Copy, grid, [LINE, 1, 1], &args)
    }

    /// The sums and the illumination.
    fn finish(mut self) -> Result<(Sums, Vec<f64>)> {
        let mut sums: Sums = vec![[0.0; 8]; self.len];
        self.device.download(self.args.sums, bytes_mut(&mut sums))?;
        let mut illumination = vec![0.0f64; self.interior];
        self.device
            .download(self.args.lit, bytes_mut(&mut illumination))?;
        Ok((sums, illumination))
    }
}

impl<D: Device> Correlate for Correlations<D> {
    type Forward = GpuSolver<Shared<D>>;
    type Velocities<'a> = [u64; 3];

    fn strain_rate(&mut self, forward: &GpuSolver<Shared<D>>, after: [u64; 3]) -> Result<()> {
        let args = Args {
            v: after,
            e: self.strain,
            which: 0,
            ..self.args
        };
        sweep(&mut self.device, forward, Kernel::Strain, &args)
    }

    fn adjoint_step(&mut self) -> Result<Option<usize>> {
        self.back.step()?;
        Ok(self.steps.checked_sub(self.back.step))
    }

    fn correlate(
        &mut self,
        _: &GpuSolver<Shared<D>>,
        before: [u64; 3],
        after: [u64; 3],
    ) -> Result<()> {
        let args = Args {
            f: self.back.args.f,
            e: self.strain,
            before,
            after,
            ..self.args
        };
        sweep(&mut self.device, &self.back, Kernel::Correlate, &args)
    }

    fn keep(&mut self, n: usize, _: [u64; 3], after: [u64; 3]) -> Result<()> {
        let Some(k) = &mut self.keeper else {
            return Ok(());
        };
        let ([vx, vy, vz], [a, b, d, e, f, h]) = (after, self.strain);
        k.keep(&mut self.device, n, 0, [vx, vy, vz, a, b, d, e, f, h])?;
        let ([vx, vy, vz, ..], [a, b, d, e, f, h]) = (self.back.args.f, self.adjoint_strain);
        k.keep(&mut self.device, n, 1, [vx, vy, vz, a, b, d, e, f, h])
    }

    fn add_adjoint_strain_rate(&mut self) -> Result<()> {
        let [vx, vy, vz, ..] = self.back.args.f;
        let args = Args {
            v: [vx, vy, vz],
            e: self.adjoint_strain,
            which: 1,
            ..self.args
        };
        sweep(&mut self.device, &self.back, Kernel::Strain, &args)
    }

    fn add_pressure(&mut self, n: usize) -> Result<()> {
        add_pressure(
            &mut self.device,
            &self.pressure_args,
            &self.pressure,
            n,
            None,
        )
    }
}

/// Launches `kernel` with `args` over `on`'s grid, a thread a node.
fn sweep<D: Device>(
    device: &mut Shared<D>,
    on: &GpuSolver<Shared<D>>,
    kernel: Kernel,
    args: &Args,
) -> Result<()> {
    let grid = std::array::from_fn(|a| (on.grid.n[a] as u32).div_ceil(on.block[a]));
    device.launch(kernel, grid, on.block, args)
}

/// `pressure`'s terms and values on `device` (by sample, a row of the receivers' values
/// each), with what [`add_pressure`] launches to add them to `base`'s strain `e`; `None`
/// if pressure wasn't recorded.
pub(super) fn pressure_terms<D: Device>(
    device: &mut Shared<D>,
    pressure: &PressureResiduals,
    base: Args,
) -> Result<Option<Args>> {
    let (terms, values, samples) = pressure.parts();
    let Some(values) = values else {
        return Ok(None);
    };
    let receivers = terms.len();
    let (mut field, mut index, mut weight, mut source) = (vec![], vec![], vec![], vec![]);
    for (r, terms) in terms.iter().enumerate() {
        for &(component, p, w) in terms {
            field.push(component as i32);
            index.push(p as i32);
            weight.push(w);
            source.push(r as i32);
        }
    }
    let mut by_sample = vec![0.0f32; values.len()];
    for r in 0..receivers {
        for s in 0..samples {
            by_sample[s * receivers + r] = values[r * samples + s];
        }
    }
    ensure!(
        field.len() < i32::MAX as usize && by_sample.len() < i32::MAX as usize,
        "too many pressure terms"
    );
    let mut put = |data: &[u8]| -> Result<u64> {
        let at = device.alloc(data.len())?;
        device.upload(at, data)?;
        Ok(at)
    };
    Ok(Some(Args {
        term_field: put(bytes(&field))?,
        term_index: put(bytes(&index))?,
        term_weight: put(bytes(&weight))?,
        term_source: put(bytes(&source))?,
        values: put(bytes(&by_sample))?,
        sources: receivers as i32,
        from: 0,
        to: field.len() as i32,
        which: 1,
        skip: 0,
        ..base
    }))
}

/// [`PressureResiduals::add`] for `n` on `device`, through `terms` from [`pressure_terms`],
/// into the strain `into` or else the one they were made with.
pub(super) fn add_pressure<D: Device>(
    device: &mut Shared<D>,
    terms: &Option<Args>,
    pressure: &PressureResiduals,
    n: usize,
    into: Option<[u64; 6]>,
) -> Result<()> {
    let (Some(args), Some(sample)) = (terms, pressure.sample_for(n)) else {
        return Ok(());
    };
    let args = Args {
        row: sample as i32,
        e: into.unwrap_or(args.e),
        ..*args
    };
    device.launch(Kernel::Inject, [1; 3], [1; 3], &args)
}
