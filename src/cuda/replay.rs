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

use super::{Args, Device, GpuSolver, Kernel, LINE, Shared, Terms, bytes, bytes_mut};
use crate::adjoint::{Adjoint, Keeping};
use crate::gradient::{
    LOSSY, Losses, Lossy, PressureResiduals, Run, Strategy, Sums, checkpoint_interval,
    curved_loss_at, reconstruction_segment, residuals_of, sums_to_nodes, to_nodes, weight,
};
use crate::medium::Medium;
use crate::receiver::Receivers;
use crate::replay::{self, Correlate};
use crate::simulation::Simulation;
use crate::solver::{Field, PointOp, Relaxation, State, StrainOp};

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
/// forward velocities, the sums and the illumination. In a medium that attenuates
/// (`relaxing`, with the nodes of the free surface's plane, none without one) the adjoint
/// strain is the adjoint run's own to keep, and there are the sums for 1/Q and, beside each
/// slot but the first, ∂z vz on the surface as the step that filled it fixed it.
fn correlations_bytes(slots: usize, len: usize, interior: usize, relaxing: Option<usize>) -> usize {
    match relaxing {
        Some(surface) => {
            4 * (6 + 3 * slots) * len + (64 + 40) * len + 8 * interior + 4 * surface * (slots - 1)
        }
        None => 4 * (12 + 3 * slots) * len + 64 * len + 8 * interior,
    }
}

/// What [`correlations_bytes`] takes of `sim`'s medium: the nodes of its free surface's
/// plane if it attenuates.
pub(super) fn relaxing(sim: &Simulation) -> Option<usize> {
    let [nx, ny, _] = sim.solver.grid().n;
    let surface = if sim.solver.free_surface() {
        nx * ny
    } else {
        0
    };
    sim.solver.relaxation().map(|_| surface)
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
    relaxing: Option<usize>,
    instead: &str,
) -> Result<()> {
    let need = 4 * 17 * len + correlations_bytes(slots, len, interior, relaxing);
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
    room_after_forward(&device, 1, len, g.interior_len(), None, "")?;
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
    let back = adjoint_run(
        &device,
        Medium::Elastic(&Adjoint::new(sim, residuals)?),
        steps,
    )?;
    // One slot: the velocities after the step being taken back.
    let mut c = Correlations::new(device, back, pressure, steps, 1, None)?;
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
    let (sums, _, illumination) = c.finish()?;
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
    /// velocities and strain that the step's correlations read
    /// ([`crate::gradient::Replayed::kept`]).
    pub(super) kept: [Vec<[f32; 9]>; 2],
    /// Where the device holds them, a row of nine values a position for each step: the
    /// adjoint run's as kept, the forward run's with the velocities after each step rather
    /// than their change.
    pub(super) kept_at: [u64; 2],
    /// What a medium that attenuates has besides.
    pub(super) medium: Medium<(), LossyReplayed>,
}

/// What [`Replayed`] has besides in a medium that attenuates: the sums for 1/Q, what the
/// CPU keeps besides at the positions, and where the device holds its two runs' rows there,
/// six values a position for each step (nothing, and 0, where none were asked for).
pub(super) struct LossyReplayed {
    pub(super) losses: Losses,
    pub(super) kept: Lossy,
    pub(super) rows: [u64; 2],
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
    let relaxing = relaxing(sim);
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
    let instead = match relaxing {
        Some(_) => "",
        None => REBUILD_NEEDS_LESS,
    };
    room_after_forward(&device, slots, len, g.interior_len(), relaxing, instead)?;
    let checkpoints = replay::run_forward(sim, &mut forward, every)?;
    forward.fetch(&mut sim.receivers)?;
    forward.download(&mut sim.solver)?;
    // As on the CPU: the misfit of the traces as `run` writes them, its derivative taken back
    // to the samples the solver recorded.
    let (misfit, residuals) = residuals_of(sim, adjoint_source)?;
    let pressure = PressureResiduals::new(sim, &residuals);
    // The adjoint run, from the state Adjoint::new starts it in. In a medium that attenuates
    // it keeps what its relaxations make of its strain, the last pressure residuals' share
    // in it from the start, as on the CPU.
    let adjoint = Adjoint::in_medium(sim, residuals)?;
    let back = adjoint_run(&device, adjoint.as_ref(), steps)?;
    // On the host, while the adjoint run is set up: the run, the checkpoints, the pressure
    // residuals and the adjoint run as it starts, the solver it is uploaded from among them,
    // with a copy of what its relaxations keep, interleaved for the device.
    let held: usize = checkpoints.iter().map(State::memory_bytes).sum();
    let setting_up = sim.memory_bytes()
        + held
        + pressure.memory_bytes()
        + adjoint.run().memory_bytes()
        + adjoint
            .as_ref()
            .lossy()
            .map_or(0, |a| a.kept().memory_bytes());
    // Where values are kept at positions in a medium that attenuates: where each lies among
    // the interior nodes, as the mechanisms' memory is stored, and what the second
    // derivative of the adjoint strain's relaxations with respect to 1/Q is made of at the
    // run's start, the last pressure residuals' share (`Correlator::keep_at` on the CPU).
    let lossy_start = match &adjoint {
        Medium::Lossy(adjoint) if !points.is_empty() => {
            let (relaxation, relaxed) = (adjoint.relaxation(), adjoint.kept());
            let [hx, hy, hz] = g.halos();
            let [_, sy, sz] = g.strides();
            let at: Vec<usize> = points
                .iter()
                .map(|&p| g.interior_idx(p % sy - hx, (p % sz) / sy - hy, p / sz - hz))
                .collect();
            let curving: Vec<[f32; 6]> = points
                .iter()
                .zip(&at)
                .map(|(&p, &at)| {
                    LOSSY.map(|c| {
                        let strain = relaxed.strain[c][p];
                        curved_loss_at(&adjoint.solver, relaxation, c, p, at, strain)
                    })
                })
                .collect();
            Some((at, curving))
        }
        _ => None,
    };
    drop(adjoint);
    let mut c = Correlations::new(device, back, pressure, steps, slots, relaxing)?;
    c.add_pressure(steps)?;
    let memory = lossy_start
        .as_ref()
        .map(|(at, _)| (at.as_slice(), g.interior_len(), sim.solver.mechanisms()));
    c.keeper = Keeper::new(&mut c.device, points, steps, memory)?;
    if lossy_start.is_some() {
        // The forward steps replayed keep what their relaxations make, a step at a time: the
        // same steps, bit for bit.
        forward.keep_each_step()?;
    }
    let mut segments = Segments { forward, c };
    replay::run_back(sim, &mut segments, &checkpoints, every)?;
    let Segments { forward, mut c } = segments;

    let kept_at = c.keeper.as_ref().map_or([0; 2], |k| k.rows);
    let np = points.len();
    let (kept, lossy) = match c.keeper.take() {
        // The velocities' change from the velocities after each step, those before the
        // first from the run's start.
        Some(k) => {
            let start = checkpoints[0].fields().velocities();
            let initial: Vec<[f32; 3]> = points.iter().map(|&p| start.map(|v| v[p])).collect();
            let [mut forward, adjoint] = k.fetch(&mut c.device)?;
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
            let lossy = match (sim.solver.medium(), &k.lossy, lossy_start) {
                (Medium::Lossy(medium), Some(l), Some((_, curving))) => {
                    let rows = l.fetch(&mut c.device, steps * np)?;
                    let curved = curved(sim, medium.relaxation, points, &adjoint, &rows, curving);
                    let [forward_lost, adjoint_lost] = rows.losses;
                    let lossy = Lossy {
                        kept: [forward_lost, adjoint_lost],
                        curved,
                    };
                    Some((lossy, l.losses))
                }
                _ => None,
            };
            ([forward, adjoint], lossy)
        }
        None => ([Vec::new(), Vec::new()], None),
    };
    let (sums, losses, illumination) = c.finish()?;
    // On the host at the end: the run, the checkpoints and the sums; or more, as the adjoint
    // run was set up.
    let lost = losses.as_ref().lossy();
    let memory_bytes = setting_up.max(
        sim.memory_bytes()
            + held
            + std::mem::size_of_val(sums.as_slice())
            + lost.map_or(0, |l| std::mem::size_of_val(l.as_slice()))
            + std::mem::size_of_val(illumination.as_slice()),
    );
    let run = Run {
        gradient: sums_to_nodes(&sim.solver, &sums, losses.as_ref().map(|_| (), |l| l)),
        misfit,
        checkpoint_every: every,
        memory_bytes,
        illumination,
        strategy: Strategy::Checkpoints { every: Some(every) },
    };
    let medium = losses.map(
        |()| (),
        |losses| {
            let (kept, rows) = lossy.unwrap_or_default();
            LossyReplayed { losses, kept, rows }
        },
    );
    Ok(Replayed {
        run,
        sums,
        forward,
        kept,
        kept_at,
        medium,
    })
}

/// [`crate::gradient::Lossy::curved`] from the rows a device kept at the positions `points`
/// in a medium that attenuates, as the CPU sums it a step back after another
/// (`Correlator::keep` and `adjoint_stresses` in `gradient.rs`): per position, the forward
/// step's strain rates against the second derivative with respect to 1/Q of what the adjoint
/// run's relaxations had made of its strain, `curving` at the run's start, which then gains
/// each adjoint step's share: of what the kept strain gained by the step, with the
/// mechanisms' memory as the step left it. Both are what the rows of the step before hold,
/// since nothing touches them between a step's stresses and the next step's correlations.
fn curved(
    sim: &Simulation,
    relaxation: &Relaxation,
    points: &[usize],
    adjoint: &[[f32; 9]],
    rows: &LossyRows,
    mut curving: Vec<[f32; 6]>,
) -> Vec<[f64; 5]> {
    let solver = &sim.solver;
    // Each strain's modulus's 1/Q, in the order of LOSSY.
    let lost = [
        &relaxation.bulk,
        &relaxation.sxy,
        &relaxation.sxz,
        &relaxation.syz,
        &relaxation.shear,
        &relaxation.shear,
    ];
    let g = solver.grid();
    let (plane, hz) = (g.plane_len(), g.halos()[2]);
    let np = points.len();
    let mechanisms = rows.mechanisms;
    let mut curved = vec![[0.0f64; 5]; np];
    for n in (0..sim.steps).rev() {
        for (i, &p) in points.iter().enumerate() {
            let k = p / plane - hz;
            let strain = &rows.strains[n * np + i];
            let e = |c: usize| strain[c] as f64;
            let theta = e(0) + e(1) + e(2);
            curved[i][0] += -weight(solver, Field::Sxx, k) * curving[i][0] as f64 * theta;
            let shears = [Field::Sxy, Field::Sxz, Field::Syz];
            for (c, field) in shears.into_iter().enumerate() {
                curved[i][1 + c] += -weight(solver, field, k) * curving[i][1 + c] as f64 * e(3 + c);
            }
            let (xx, yy) = (curving[i][4] as f64, curving[i][5] as f64);
            curved[i][4] +=
                -weight(solver, Field::Sxx, k) * (xx * (e(0) - e(2)) + yy * (e(1) - e(2)));
        }
        if n == 0 {
            break;
        }
        for (i, &p) in points.iter().enumerate() {
            let (before, after) = (&adjoint[n * np + i], &adjoint[(n - 1) * np + i]);
            let memory = &rows.memories[((n - 1) * np + i) * 6 * mechanisms..][..6 * mechanisms];
            for (j, c) in LOSSY.into_iter().enumerate() {
                let step = after[3 + c] - before[3 + c];
                let memory = &memory[j * mechanisms..][..mechanisms];
                curving[i][j] +=
                    crate::born::curved_loss(&relaxation.stepping, memory, 1, 0, lost[j][p], step);
            }
        }
    }
    curved
}

/// What keeps the values at a few positions for every step on the device: each step's row
/// of nine values a position, read by the receivers' kernel from nine arrays at a time.
struct Keeper {
    args: Args,
    /// The forward run's rows and the adjoint run's.
    rows: [u64; 2],
    points: usize,
    steps: usize,
    /// In a medium that attenuates, what is kept besides.
    lossy: Option<LossyKeeper>,
}

/// What a [`Keeper`] keeps besides in a medium that attenuates, each through the same
/// kernel with terms of its own. A run keeps what its relaxations make twelve values a
/// padded node in one array ([`GpuSolver::keep`]), so a term reads value 12 p + c of it.
struct LossyKeeper {
    /// Reads, nine a position, a run's velocities and the strain its relaxations kept.
    relaxed: Args,
    /// Reads, six a position, that's derivative with respect to 1/Q, in the order of
    /// [`LOSSY`].
    loss: Args,
    /// Reads, six a position, the forward step's plain strain rates.
    strain: Args,
    /// Reads the mechanisms' memory of those six strains, a mechanism after another.
    memory: Args,
    /// The forward run's rows of six and the adjoint run's.
    losses: [u64; 2],
    /// The plain strain rates' rows, and the adjoint run's memory's.
    strains: u64,
    memories: u64,
    mechanisms: usize,
}

/// What a [`LossyKeeper`] kept, on the host.
struct LossyRows {
    losses: [Vec<[f32; 6]>; 2],
    strains: Vec<[f32; 6]>,
    /// Per step and position, the memory of the six strains, each a value a mechanism.
    memories: Vec<f32>,
    mechanisms: usize,
}

impl LossyKeeper {
    fn fetch<D: Device>(&self, device: &mut Shared<D>, rows: usize) -> Result<LossyRows> {
        let mut out = LossyRows {
            losses: [(); 2].map(|_| vec![[0.0f32; 6]; rows]),
            strains: vec![[0.0f32; 6]; rows],
            memories: vec![0.0f32; rows * 6 * self.mechanisms],
            mechanisms: self.mechanisms,
        };
        for (lost, at) in out.losses.iter_mut().zip(self.losses) {
            device.download(at, bytes_mut(lost))?;
        }
        device.download(self.strains, bytes_mut(&mut out.strains))?;
        device.download(self.memories, bytes_mut(&mut out.memories))?;
        Ok(out)
    }
}

impl Keeper {
    /// For the padded positions `points` over `steps` steps; `None` for none. In a medium
    /// that attenuates `memory` says where each position lies among the interior nodes, how
    /// many those are and the mechanisms.
    fn new<D: Device>(
        device: &mut Shared<D>,
        points: &[usize],
        steps: usize,
        memory: Option<(&[usize], usize, usize)>,
    ) -> Result<Option<Self>> {
        if points.is_empty() {
            return Ok(None);
        }
        let np = points.len();
        let width = 9 * np;
        // Besides the two runs' nine: six of each, the strain rates' six and the memory.
        let besides = memory.map_or(0, |(_, _, mechanisms)| (2 * 6 + 6 + 6 * mechanisms) * np);
        ensure!(
            steps * width.max(besides) < i32::MAX as usize,
            "too many positions to keep for {steps} steps"
        );
        let bytes_needed = 4 * steps * (2 * width + besides);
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
        // Terms that read value `index` of array `field`, one after another.
        let terms = |device: &mut Shared<D>, field: &[i32], index: &[i32]| -> Result<Args> {
            let mut put = |data: &[u8]| -> Result<u64> {
                let at = device.alloc(data.len())?;
                device.upload(at, data)?;
                Ok(at)
            };
            Ok(Args {
                term_field: put(bytes(field))?,
                term_index: put(bytes(index))?,
                from: 0,
                to: field.len() as i32,
                ..Args::default()
            })
        };
        let args = terms(device, &field, &index)?;
        let rows = [
            device.alloc(4 * steps * width)?,
            device.alloc(4 * steps * width)?,
        ];
        let lossy = match memory {
            Some((at, interior, mechanisms)) => {
                let last = points.iter().max().map_or(0, |&p| 12 * p + 11);
                ensure!(
                    last < i32::MAX as usize && mechanisms * interior < i32::MAX as usize,
                    "the grid is too large to keep values at positions on a GPU"
                );
                let each = |f: &dyn Fn(usize, usize) -> Vec<i32>| -> Vec<i32> {
                    let of_points = points.iter().enumerate();
                    of_points.flat_map(|(i, &p)| f(i, p)).collect()
                };
                // The velocities in three arrays, then the kept strain's six in the fourth.
                let relaxed = terms(
                    device,
                    &each(&|_, _| vec![0, 1, 2, 3, 3, 3, 3, 3, 3]),
                    &each(&|_, p| {
                        let strain = (0..6).map(|c| (12 * p + c) as i32);
                        [p as i32; 3].into_iter().chain(strain).collect()
                    }),
                )?;
                let loss = terms(
                    device,
                    &each(&|_, _| vec![0; 6]),
                    &each(&|_, p| LOSSY.map(|c| (12 * p + 6 + c) as i32).to_vec()),
                )?;
                let strain = terms(
                    device,
                    &each(&|_, _| (0..6).collect()),
                    &each(&|_, p| vec![p as i32; 6]),
                )?;
                // The six strains' memory in six arrays, a mechanism after another in each.
                let memory = terms(
                    device,
                    &each(&|_, _| {
                        let arrays = (0..6).flat_map(|array| (0..mechanisms).map(move |_| array));
                        arrays.collect()
                    }),
                    &each(&|i, _| {
                        let mechanism = |l: usize| (l * interior + at[i]) as i32;
                        (0..6)
                            .flat_map(|_| (0..mechanisms).map(mechanism))
                            .collect()
                    }),
                )?;
                Some(LossyKeeper {
                    relaxed,
                    loss,
                    strain,
                    memory,
                    losses: [
                        device.alloc(4 * steps * 6 * np)?,
                        device.alloc(4 * steps * 6 * np)?,
                    ],
                    strains: device.alloc(4 * steps * 6 * np)?,
                    memories: device.alloc(4 * steps * 6 * mechanisms * np)?,
                    mechanisms,
                })
            }
            None => None,
        };
        Ok(Some(Self {
            args,
            rows,
            points: np,
            steps,
            lossy,
        }))
    }

    /// Launches the receivers' kernel with `terms`, reading `arrays` into row `n` of `rows`.
    fn gather<D: Device>(
        device: &mut Shared<D>,
        terms: &Args,
        n: usize,
        arrays: [u64; 9],
        rows: u64,
    ) -> Result<()> {
        let args = Args {
            f: arrays,
            gathered: rows,
            row: n as i32,
            ..*terms
        };
        let grid = [(terms.to as u32).div_ceil(LINE), 1, 1];
        device.launch(Kernel::Gather, grid, [LINE, 1, 1], &args)
    }

    /// In a medium that attenuates, keeps what run `which` (the forward run 0, the adjoint
    /// run 1) holds at the positions for step `n`: its velocities `v`, and of what its
    /// relaxations kept in `kept` the strain's six and the loss's six.
    fn keep_relaxed<D: Device>(
        &mut self,
        device: &mut Shared<D>,
        n: usize,
        which: usize,
        v: [u64; 3],
        kept: u64,
    ) -> Result<()> {
        let l = self.lossy.as_ref().expect("a medium that attenuates");
        let [vx, vy, vz] = v;
        let arrays = [vx, vy, vz, kept, 0, 0, 0, 0, 0];
        Self::gather(device, &l.relaxed, n, arrays, self.rows[which])?;
        let arrays = [kept, 0, 0, 0, 0, 0, 0, 0, 0];
        Self::gather(device, &l.loss, n, arrays, l.losses[which])
    }

    /// And the forward step's plain strain rates `strain` with the adjoint run's memory
    /// `memory` of the six strains, as step `n`'s correlations found them.
    fn keep_curving<D: Device>(
        &mut self,
        device: &mut Shared<D>,
        n: usize,
        strain: [u64; 6],
        memory: [u64; 6],
    ) -> Result<()> {
        let l = self.lossy.as_ref().expect("a medium that attenuates");
        let [a, b, d, e, f, h] = strain;
        Self::gather(device, &l.strain, n, [a, b, d, e, f, h, 0, 0, 0], l.strains)?;
        let [bulk, xy, xz, yz, xx, yy] = LOSSY.map(|c| memory[c]);
        let arrays = [bulk, xy, xz, yz, xx, yy, 0, 0, 0];
        Self::gather(device, &l.memory, n, arrays, l.memories)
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
        // In a medium that attenuates under a free surface the step notes ∂z vz there, in the
        // plane beside the slot: the same step, bit for bit.
        self.forward
            .note(self.c.planes.get(slot - 1).copied().unwrap_or(0));
        let n = self.forward.step;
        self.forward.step()?;
        self.forward.note(0);
        // Where values are kept in a medium that attenuates: what the step's relaxations made
        // of its strain rates, which a Born run scatters at the positions, with the
        // velocities after it.
        if let Some(k) = self.c.keeper.as_mut().filter(|k| k.lossy.is_some()) {
            let ([vx, vy, vz, ..], kept) = (self.forward.args.f, self.forward.args.kept);
            k.keep_relaxed(&mut self.c.device, n, 0, [vx, vy, vz], kept)?;
        }
        self.c.keep_slot(&self.forward, slot)
    }

    fn step_back(&mut self, _: &Simulation, n: usize, before: usize) -> Result<()> {
        self.c.noted = self.c.planes.get(before).copied().unwrap_or(0);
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
    run: Medium<&Adjoint, &Keeping>,
    steps: usize,
) -> Result<GpuSolver<Shared<D>>> {
    let adjoint = match run {
        Medium::Elastic(adjoint) => adjoint,
        Medium::Lossy(keeping) => keeping,
    };
    let mut back = GpuSolver::new(device.clone(), &adjoint.solver)?;
    let ([velocity, stress], values) = adjoint.injections();
    let columns = velocity.len() + stress.len();
    let velocity: Vec<(&PointOp, usize)> = velocity.into_iter().zip(0..).collect();
    let stress: Vec<(&PointOp, usize)> = stress.into_iter().zip(velocity.len()..).collect();
    back.attach_ops([&velocity, &stress], columns, &values, steps, &[], 0)?;
    back.args.skip = 1;
    // In a medium that attenuates the pressure residuals enter as strains, each receiver's
    // with the value of its column, where the stress operator is then empty; and a run that
    // keeps what its relaxations make keeps it there from its start on.
    let strains: Vec<(&StrainOp, usize)> = adjoint.strains().iter().zip(velocity.len()..).collect();
    if !strains.is_empty() {
        back.attach_strains(&strains)?;
    }
    if let Medium::Lossy(run) = run {
        back.keep(run.kept())?;
    }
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
    /// The forward strain rate and the adjoint strain; the adjoint strain is nowhere in a
    /// medium that attenuates, where the adjoint run keeps it as its relaxations leave it
    /// ([`GpuSolver::keep`]).
    strain: [u64; 6],
    adjoint_strain: [u64; 6],
    /// Whether the medium attenuates.
    relaxing: bool,
    /// In a medium that attenuates under a free surface, ∂z vz on the surface as each
    /// replayed step fixed it: a plane beside each slot but the first. Else none.
    planes: Vec<u64>,
    /// The plane of the forward step being correlated, which the way back sets before each
    /// step; 0 for none.
    noted: u64,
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
    /// `back` the adjoint run; in a medium that attenuates (`relaxing`, with the nodes of
    /// the free surface's plane) one that keeps its relaxed strain.
    fn new(
        mut device: Shared<D>,
        back: GpuSolver<Shared<D>>,
        pressure: PressureResiduals,
        steps: usize,
        slots: usize,
        relaxing: Option<usize>,
    ) -> Result<Self> {
        let (len, interior) = (back.grid.padded_len(), back.grid.interior_len());
        let need = correlations_bytes(slots, len, interior, relaxing);
        if let Some(free) = device.free_bytes()? {
            ensure!(
                need <= free,
                "the gradient's correlations need {:.2} GiB more on the GPU, which has {:.2} \
                 GiB free",
                need as f64 / (1u64 << 30) as f64,
                free as f64 / (1u64 << 30) as f64
            );
        }
        ensure!(
            relaxing.is_some() == (back.args.keep != 0),
            "an adjoint run keeps its relaxed strain where the medium attenuates, and only there"
        );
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
            relaxing: relaxing.is_some(),
            planes: Vec::new(),
            noted: 0,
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
        if relaxing.is_none() {
            for a in &mut c.adjoint_strain {
                *a = zeros(&mut c.device, 4 * len)?;
            }
        }
        for _ in 0..slots {
            let slot = [(); 3].map(|_| c.device.alloc(4 * len));
            let [x, y, z] = slot;
            c.segment.push([x?, y?, z?]);
        }
        if let Some(surface) = relaxing.filter(|&surface| surface > 0) {
            for _ in 1..slots {
                c.planes.push(c.device.alloc(4 * surface)?);
            }
        }
        args.sums = zeros(&mut c.device, 64 * len)?;
        args.lit = zeros(&mut c.device, 8 * interior)?;
        if relaxing.is_some() {
            args.lost = zeros(&mut c.device, 40 * len)?;
        }
        args.volume = c.back.grid.cell_volume();
        args.ea = c.adjoint_strain;
        c.args = args;

        // In a medium that attenuates the pressure residuals are the adjoint run's own to
        // take, as strains ([`adjoint_run`]).
        if relaxing.is_none() {
            let base = Args {
                e: c.adjoint_strain,
                ..c.args
            };
            c.pressure_args = pressure_terms(&mut c.device, &c.pressure, base)?;
        }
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

    /// The sums, those for 1/Q in a medium that attenuates (else none), and the
    /// illumination.
    fn finish(mut self) -> Result<(Sums, Medium<(), Losses>, Vec<f64>)> {
        let mut sums: Sums = vec![[0.0; 8]; self.len];
        self.device.download(self.args.sums, bytes_mut(&mut sums))?;
        let losses = if self.relaxing {
            let mut losses: Losses = vec![[0.0; 5]; self.len];
            self.device
                .download(self.args.lost, bytes_mut(&mut losses))?;
            Medium::Lossy(losses)
        } else {
            Medium::Elastic(())
        };
        let mut illumination = vec![0.0f64; self.interior];
        self.device
            .download(self.args.lit, bytes_mut(&mut illumination))?;
        Ok((sums, losses, illumination))
    }
}

impl<D: Device> Correlate for Correlations<D> {
    type Forward = GpuSolver<Shared<D>>;
    type Velocities<'a> = [u64; 3];

    fn strain_rate(&mut self, forward: &GpuSolver<Shared<D>>, after: [u64; 3]) -> Result<()> {
        // ∂z vz on a free surface as the forward step fixed it through its memory, where
        // the medium attenuates.
        let args = Args {
            v: after,
            e: self.strain,
            which: 0,
            noted: self.noted,
            note: (self.noted != 0) as i32,
            ..self.args
        };
        sweep(&mut self.device, forward, Kernel::Strain, &args)
    }

    fn adjoint_step(&mut self) -> Result<Option<usize>> {
        self.back.step()?;
        Ok(self.steps.checked_sub(self.back.step))
    }

    fn relaxes(&self) -> bool {
        self.relaxing
    }

    fn adjoint_velocities(&mut self) -> Result<Option<usize>> {
        let n = self.steps.checked_sub(self.back.step + 1);
        self.back.step_velocity_with(|_| Ok(()))?;
        Ok(n)
    }

    fn adjoint_stresses(&mut self) -> Result<()> {
        self.back.step_stress_with(|_| Ok(()))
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
        // In a medium that attenuates, against what the adjoint run has kept.
        let kernel = match self.relaxing {
            true => Kernel::CorrelateRelaxed,
            false => Kernel::Correlate,
        };
        sweep(&mut self.device, &self.back, kernel, &args)
    }

    fn keep(&mut self, n: usize, _: [u64; 3], after: [u64; 3]) -> Result<()> {
        let Some(k) = &mut self.keeper else {
            return Ok(());
        };
        if k.lossy.is_some() {
            // In a medium that attenuates the forward step kept its own as it was replayed;
            // the adjoint run's are what its relaxations have kept.
            let ([vx, vy, vz, ..], kept) = (self.back.args.f, self.back.args.kept);
            k.keep_relaxed(&mut self.device, n, 1, [vx, vy, vz], kept)?;
            return k.keep_curving(&mut self.device, n, self.strain, self.back.args.psi_q);
        }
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
    let mut grouped = Terms::default();
    for (r, terms) in terms.iter().enumerate() {
        for &(component, p, w) in terms {
            grouped.push(component as i32, p as i32, w, r as i32);
        }
    }
    grouped.by_target(0..grouped.len());
    let Terms {
        field,
        index,
        weight,
        source,
    } = grouped;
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
    let grid = [((args.to - args.from) as u32).div_ceil(LINE), 1, 1];
    device.launch(Kernel::Inject, grid, [LINE, 1, 1], &args)
}
