//! The Born run and the Hessian's products on a device: [`crate::born::born`] and
//! [`crate::hessian::hessian_product`] with every step, scattering, strain rate and
//! correlation on the device, in the CPU's order and arithmetic, so the Born traces, the
//! product, its terms and the gradient are the CPU's bit for bit.
//!
//! What crosses is what crosses in a gradient run (`replay.rs`), twice: the checkpoints of
//! the forward and Born runs (the host keeps them), both runs' traces, the residuals and
//! their change, and the three sums at the end. Each replayed segment keeps both runs'
//! velocities on the device, so a product needs about twice a gradient's memory there, and
//! the checkpoint interval is shortened to fit the device unless it was given.

use anyhow::{Result, bail, ensure};

use super::replay::{Replayed, add_pressure, pressure_terms, replay};
use super::{Args, Device, GpuSolver, Kernel, LINE, Shared, bytes, bytes_mut};
use crate::born::{Born, Change, MaterialChange, unwarped};
use crate::gradient::{Sums, checkpoint_interval};
use crate::hessian::{Adjoints, Block, Column, Product, column_change, positions_of};
use crate::receiver::Receivers;
use crate::simulation::Simulation;
use crate::solver::{PointOp, State};

/// [`crate::born::born`] on `device`: the change of the traces of `sim` (fresh, at step 0)
/// for the model change `change`, to first order. `sim` ends as [`super::run`] leaves it,
/// its traces finished.
pub fn born<D: Device>(sim: &mut Simulation, change: &Change, device: D) -> Result<Born> {
    let device = Shared::new(device);
    let material = material_change(sim, change)?;
    let (mut runs, mut receivers) = Scattering::new(&device, sim, &material)?;
    drop(material);
    for n in 0..sim.steps {
        runs.advance()?;
        if n.is_multiple_of(sim.record_every) {
            runs.forward.record(&mut sim.receivers)?;
            runs.born.record(&mut receivers)?;
        }
    }
    runs.forward.fetch(&mut sim.receivers)?;
    runs.born.fetch(&mut receivers)?;
    runs.forward.download(&mut sim.solver)?;
    sim.finish();
    ensure!(
        runs.born.peak_velocity()?.is_finite(),
        "the Born wavefield blew up"
    );
    let traces = unwarped(sim, &receivers);
    // Besides the forward run's own, on the host: the Born traces.
    let memory_bytes = 4 * receivers.traces.iter().map(Vec::len).sum::<usize>();
    Ok(Born {
        traces,
        memory_bytes,
    })
}

/// [`crate::hessian::hessian_product`] on `device`: the same product, terms and gradient bit
/// for bit, whatever either checkpoint interval, unless the device fuses products into sums
/// ([`Device::name`] says). With `checkpoint_every` not given, the interval is the CPU's
/// default or, if that would not fit on the device, the longest that does.
///
/// Afterwards `sim` holds the recorded traces and the forward run's last state.
pub fn hessian_product<D: Device>(
    sim: &mut Simulation,
    change: &Change,
    adjoint_source: impl FnOnce(&Receivers) -> Result<(f64, Vec<Vec<f32>>)>,
    curvature: impl FnOnce(&[Vec<f32>]) -> Result<Vec<Vec<f32>>>,
    checkpoint_every: Option<usize>,
    device: D,
) -> Result<Product> {
    ensure!(
        device.doubles(),
        "{} has no double precision, in which a gradient's correlations are summed: it steps \
         forward runs only",
        device.name()
    );
    let steps = sim.steps;
    let g = sim.solver.grid();
    let len = g.padded_len();
    let device = Shared::new(device);
    let material = material_change(sim, change)?;
    let (mut runs, mut born_receivers) = Scattering::new(&device, sim, &material)?;

    // Besides the four runs (the adjoint two, about the size of the forward one, come later):
    // the strains of the forward, Born and adjoint runs, the three sums and the
    // illumination; and for every slot of a segment, both runs' velocities.
    let fixed =
        2 * runs.forward.memory_bytes() + 4 * 24 * len + 3 * 64 * len + 8 * g.interior_len();
    let slot = 4 * 6 * len;
    let mut every = checkpoint_interval(steps, checkpoint_every);
    if let Some(free) = device.clone().free_bytes()? {
        let room = free.saturating_sub(fixed) / slot;
        let fits = room.saturating_sub(1);
        ensure!(
            fits >= 1 && (checkpoint_every.is_none() || every <= fits),
            "a Hessian product needs {:.2} GiB more on the GPU, which has {:.2} GiB free{}",
            (fixed + (every + 1) * slot) as f64 / (1u64 << 30) as f64,
            free as f64 / (1u64 << 30) as f64,
            if fits >= 1 {
                format!("; {fits} steps between checkpoints would fit")
            } else {
                String::new()
            }
        );
        every = every.min(fits);
    }
    let mut keep = Arrays::new(device.clone(), len);
    let segment: Vec<[[u64; 3]; 2]> = (0..=every)
        .map(|_| Ok([keep.three()?, keep.three()?]))
        .collect::<Result<_>>()?;

    // Forward, keeping both runs' states at the start of every segment.
    let mut checkpoints: Vec<[State; 2]> = Vec::with_capacity(steps.div_ceil(every));
    for n in 0..steps {
        if n.is_multiple_of(every) {
            let mut states = [sim.solver.blank_state(), sim.solver.blank_state()];
            runs.forward.download_state(&mut states[0])?;
            runs.born.download_state(&mut states[1])?;
            checkpoints.push(states);
        }
        runs.advance()?;
        if n.is_multiple_of(sim.record_every) {
            runs.forward.record(&mut sim.receivers)?;
            runs.born.record(&mut born_receivers)?;
        }
        if (n.is_multiple_of(100) || n + 1 == steps)
            && !(runs.forward.peak_velocity()?.is_finite()
                && runs.born.peak_velocity()?.is_finite())
        {
            bail!("the forward or Born wavefield blew up by step {}", n + 1);
        }
    }
    runs.forward.fetch(&mut sim.receivers)?;
    runs.born.fetch(&mut born_receivers)?;
    runs.forward.download(&mut sim.solver)?;
    sim.finish();
    let (misfit, residuals) = adjoint_source(&sim.receivers)?;
    let changes = curvature(&unwarped(sim, &born_receivers))?;
    let Adjoints {
        pressure,
        changed_pressure,
        adjoint,
        changed,
        adjoint_strain,
        changed_adjoint_strain,
    } = Adjoints::new(sim, &material, misfit, residuals, changes)?;
    drop(born_receivers);

    // The adjoint runs, from the states Adjoint::new and add_to_start start them in, and
    // the strains ε̃ᴺ and δε̃ᴺ.
    let mut back = adjoint_run(&device, &adjoint, steps)?;
    let mut back_changed = adjoint_run(&device, &changed, steps)?;
    drop((adjoint, changed));
    let base = Args {
        volume: g.cell_volume(),
        ..back.args
    };
    let mut d = device.clone();
    let pressure_args = pressure_terms(&mut d, &pressure, base)?;
    let changed_pressure_args = pressure_terms(&mut d, &changed_pressure, base)?;
    let mut put = |values: &[Vec<f32>; 6]| -> Result<[u64; 6]> {
        let mut at = [0; 6];
        for (a, v) in at.iter_mut().zip(values) {
            *a = keep.put(bytes(v))?;
        }
        Ok(at)
    };
    let adjoint_strain = put(&adjoint_strain)?;
    let changed_adjoint_strain = put(&changed_adjoint_strain)?;
    let born_strain = keep.six()?;
    let adjoint_step = keep.six()?;
    let sums = [(); 3].map(|_| keep.zeros(64 * len));
    let [sums, born_sums, changed_sums] = sums;
    let (sums, born_sums, changed_sums) = (sums?, born_sums?, changed_sums?);
    let lit = keep.zeros(8 * g.interior_len())?;
    // The forward run's strain rate, and the adjoint velocities before the step under way.
    let (strain, ahead, dm) = (runs.strain, runs.before, runs.change);

    for (s, [forward_state, born_state]) in checkpoints.iter().enumerate().rev() {
        let start = s * every;
        let end = (start + every).min(steps);
        // Both runs' velocities before the segment's first step, then after each of its steps.
        runs.forward.upload_state(forward_state)?;
        runs.born.upload_state(born_state)?;
        runs.keep(segment[0])?;
        for i in 0..end - start {
            runs.advance()?;
            runs.keep(segment[i + 1])?;
        }
        for n in (start..end).rev() {
            let ([before, born_before], [after, born_after]) =
                (segment[n - start], segment[n - start + 1]);
            back.strain(after, strain, 0)?;
            back.strain(born_after, born_strain, 0)?;
            back.copy_velocities(ahead)?;
            back.step()?;
            ensure!(
                steps.checked_sub(back.step) == Some(n),
                "adjoint and forward out of step"
            );
            // e(ṽ⁽ⁿ⁺½⁾) - W⁻¹ r_σ⁽ⁿ⁾, what M multiplied in the step's stresses.
            let v = back.velocities();
            back.strain(v, adjoint_step, 0)?;
            add_pressure(&mut d, &pressure_args, &pressure, n, Some(adjoint_step))?;
            back_changed.step_with(
                |c| c.scatter_velocity(dm, ahead, v),
                |c| c.scatter_stress(dm, adjoint_step),
            )?;
            // S(u, ũ), S(u, δũ) and S(δu, ũ).
            let correlate = |on: &GpuSolver<Shared<D>>, ea, e, before, after, sums| Args {
                f: on.args.f,
                e,
                ea,
                before,
                after,
                sums,
                lit,
                ..base
            };
            let args = correlate(&back, adjoint_strain, strain, before, after, sums);
            back.sweep_with(Kernel::Correlate, &args)?;
            let args = correlate(
                &back_changed,
                changed_adjoint_strain,
                strain,
                before,
                after,
                changed_sums,
            );
            back.sweep_with(Kernel::Correlate, &args)?;
            let args = correlate(
                &back,
                adjoint_strain,
                born_strain,
                born_before,
                born_after,
                born_sums,
            );
            back.sweep_with(Kernel::Correlate, &args)?;
            // ε̃⁽ⁿ⁾ and δε̃⁽ⁿ⁾, as the gradient sums ε̃.
            back.strain(v, adjoint_strain, 1)?;
            add_pressure(&mut d, &pressure_args, &pressure, n, Some(adjoint_strain))?;
            let v = back_changed.velocities();
            back.strain(v, changed_adjoint_strain, 1)?;
            let into = Some(changed_adjoint_strain);
            add_pressure(&mut d, &changed_pressure_args, &changed_pressure, n, into)?;
        }
        ensure!(
            back.peak_velocity()?.is_finite() && back_changed.peak_velocity()?.is_finite(),
            "an adjoint wavefield blew up"
        );
    }

    let mut fetched: [Sums; 3] = std::array::from_fn(|_| vec![[0.0; 8]; len]);
    for (out, at) in fetched.iter_mut().zip([sums, born_sums, changed_sums]) {
        d.download(at, bytes_mut(out))?;
    }
    // On the host: the run, both runs' checkpoints, the adjoint strains it started from and
    // the sums.
    let held: usize = checkpoints.iter().flatten().map(State::memory_bytes).sum();
    let memory_bytes = sim.memory_bytes() + held + 4 * 12 * len + 3 * 64 * len;
    let [a, b, c] = &fetched;
    Ok(Product::new(
        &sim.solver,
        change,
        [a, b, c],
        misfit,
        memory_bytes,
    ))
}

/// [`crate::hessian::hessian_block`] on `device`: the same block bit for bit, unless the
/// device fuses products into sums ([`Device::name`] says). The gradient run replays
/// checkpoints as [`super::gradient`] does, keeping the values at the positions around the
/// nodes on the device; then the Born runs step there one after another, from rest, on the
/// forward run's arrays.
pub fn hessian_block<D: Device>(
    sim: &mut Simulation,
    nodes: &[usize],
    adjoint_source: impl FnOnce(&Receivers) -> Result<(f64, Vec<Vec<f32>>)>,
    curvature: impl Fn(&[Vec<f32>]) -> Result<Vec<Vec<f32>>>,
    checkpoint_every: Option<usize>,
    device: D,
) -> Result<Block> {
    let g = sim.solver.grid();
    let len = g.padded_len();
    let points = positions_of(&g, nodes)?;
    let np = points.len();
    let steps = sim.steps;
    let Replayed {
        run,
        sums,
        forward: mut born,
        kept: [forward_kept, adjoint_kept],
        kept_at: [forward_at, adjoint_at],
    } = replay(sim, adjoint_source, checkpoint_every, device, &points)?;
    // The forward run's arrays take the Born runs, without its sources.
    (born.forces, born.moments) = (0..0, 0..0);
    let mut arrays = Arrays::new(born.device.clone(), len);
    let index: Vec<i32> = points.iter().map(|&p| p as i32).collect();
    // The forward run's rows as the Born runs take them: the velocities' change.
    arrays.device.upload(forward_at, bytes(&forward_kept))?;
    let held = 4 * 9 * (forward_kept.len() + adjoint_kept.len());
    drop((forward_kept, adjoint_kept));
    let change_at = arrays.zeros(4 * 8 * np)?;
    let before = arrays.zeros(4 * 3 * np)?;
    let born_sums_at = arrays.zeros(64 * np)?;
    let base = Args {
        term_index: arrays.put(bytes(&index))?,
        values: forward_at,
        gathered: adjoint_at,
        m: [change_at, 0, 0, 0, 0, 0, 0, 0],
        before: [before, 0, 0],
        sums: born_sums_at,
        to: np as i32,
        volume: g.cell_volume(),
        ..born.args
    };

    let forward = &sim.solver;
    let blank = forward.blank_state();
    let side = 3 * nodes.len();
    let mut columns = Vec::with_capacity(side);
    for column in 0..side {
        let (scale, change) = column_change(forward, nodes, column);
        let Some(material) = MaterialChange::new(forward, &change).at(&points) else {
            bail!("a node's change moves the material beyond the positions kept");
        };
        let d = &mut arrays.device;
        d.upload(change_at, bytes(&material.concat()))?;
        d.upload(before, &vec![0u8; 4 * 3 * np])?;
        d.upload(born_sums_at, &vec![0u8; 64 * np])?;
        born.upload_state(&blank)?;
        let r = &sim.receivers;
        let mut receivers =
            Receivers::new(forward, r.points.clone(), r.components.clone(), r.samples);
        for n in 0..steps {
            born.step_with(
                |b| b.at_points(Kernel::ScatterAt, &base, n, 0),
                |b| b.at_points(Kernel::ScatterAt, &base, n, 1),
            )?;
            if n.is_multiple_of(sim.record_every) {
                born.record(&mut receivers)?;
            }
            born.at_points(Kernel::CorrelateAt, &base, n, 0)?;
        }
        ensure!(
            born.peak_velocity()?.is_finite(),
            "a Born wavefield blew up"
        );
        born.fetch(&mut receivers)?;
        let mut at_points = vec![[0.0f64; 8]; np];
        arrays
            .device
            .download(born_sums_at, bytes_mut(&mut at_points))?;
        let mut born_sums: Sums = vec![[0.0; 8]; len];
        for (&p, sum) in points.iter().zip(at_points) {
            born_sums[p] = sum;
        }
        let traces = unwarped(sim, &receivers);
        columns.push(Column::new(
            forward, nodes, &sums, &change, scale, &born_sums, traces,
        ));
    }

    let (mut block, traces) = Block::assemble(nodes, run.gradient, run.misfit, columns, curvature)?;
    // On the host besides the gradient run: the sums, the values kept, a column's sums and
    // every column's traces, twice while they are assembled, and the matrices.
    let second = sim.memory_bytes() + 2 * 64 * len + held + 2 * traces + 3 * 8 * side * side;
    block.memory_bytes = run.memory_bytes.max(second);
    Ok(block)
}

/// The change of `sim`'s material for `change`, checked against its grid.
fn material_change(sim: &Simulation, change: &Change) -> Result<MaterialChange> {
    ensure!(sim.solver.step == 0, "the forward run must start at rest");
    let n = sim.solver.grid().interior_len();
    ensure!(
        change.rho.len() == n && change.lambda.len() == n && change.mu.len() == n,
        "the change has {} values, the grid {n} nodes",
        change.rho.len()
    );
    Ok(MaterialChange::new(&sim.solver, change))
}

/// An adjoint run on the device, from the state `adjoint` starts in, its residuals attached
/// as replay.rs attaches them.
fn adjoint_run<D: Device>(
    device: &Shared<D>,
    adjoint: &crate::adjoint::Adjoint,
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

/// A forward run and its Born run on a device, stepped together (`born::Scattering`).
struct Scattering<D: Device> {
    forward: GpuSolver<Shared<D>>,
    born: GpuSolver<Shared<D>>,
    /// The material's change, in the material's order ([`MaterialChange::arrays`]).
    change: [u64; 8],
    /// The forward velocities before the step under way, and its strain rates after.
    before: [u64; 3],
    strain: [u64; 6],
}

impl<D: Device> Scattering<D> {
    /// At rest beside `sim`, which must be too, the change of its material `material` on the
    /// device; with the Born run's receivers, which it records like `sim`'s.
    fn new(
        device: &Shared<D>,
        sim: &Simulation,
        material: &MaterialChange,
    ) -> Result<(Self, Receivers)> {
        let mut forward = GpuSolver::new(device.clone(), &sim.solver)?;
        forward.attach(&sim.sources, sim.steps, &sim.receivers)?;
        let rest = sim.solver.at_rest();
        let r = &sim.receivers;
        let receivers = Receivers::new(&rest, r.points.clone(), r.components.clone(), r.samples);
        let mut born = GpuSolver::new(device.clone(), &rest)?;
        drop(rest);
        born.attach(&[], sim.steps, &receivers)?;
        let mut arrays = Arrays::new(device.clone(), sim.solver.grid().padded_len());
        let mut change = [0; 8];
        for (at, values) in change.iter_mut().zip(material.arrays()) {
            *at = arrays.put(bytes(values))?;
        }
        // Zero, as the CPU's are, where the strain rates aren't written: the halo, which the
        // stresses' scattering reads.
        let (before, strain) = (arrays.three()?, arrays.six()?);
        let runs = Self {
            forward,
            born,
            change,
            before,
            strain,
        };
        Ok((runs, receivers))
    }

    /// Advances both runs a step (`Scattering::advance`), without recording.
    fn advance(&mut self) -> Result<()> {
        let (change, before, strain) = (self.change, self.before, self.strain);
        self.forward.copy_velocities(before)?;
        self.forward.step()?;
        let after = self.forward.velocities();
        self.forward.strain(after, strain, 0)?;
        self.born.step_with(
            |b| b.scatter_velocity(change, before, after),
            |b| b.scatter_stress(change, strain),
        )
    }

    /// Copies both runs' velocities into `slot`.
    fn keep(&mut self, [forward, born]: [[u64; 3]; 2]) -> Result<()> {
        self.forward.copy_velocities(forward)?;
        self.born.copy_velocities(born)
    }
}

impl<D: Device> GpuSolver<D> {
    /// Launches `kernel` with `args`, `row` and `which`, a thread for each of the `to`
    /// positions `args` names.
    fn at_points(&mut self, kernel: Kernel, args: &Args, row: usize, which: i32) -> Result<()> {
        let args = Args {
            f: self.args.f,
            row: row as i32,
            which,
            ..*args
        };
        let grid = [(args.to as u32).div_ceil(LINE), 1, 1];
        self.device.launch(kernel, grid, [LINE, 1, 1], &args)
    }

    /// Copies its velocities into `to`.
    fn copy_velocities(&mut self, to: [u64; 3]) -> Result<()> {
        let args = Args { v: to, ..self.args };
        self.along(Kernel::Copy, &args)
    }

    /// The strain rates of the velocities `v` written into `e` (`which` 0,
    /// [`crate::solver::Solver::strain_rate`]) or added to it (1,
    /// [`crate::solver::Solver::add_strain_rate`]).
    fn strain(&mut self, v: [u64; 3], e: [u64; 6], which: i32) -> Result<()> {
        let args = Args {
            v,
            e,
            which,
            ..self.args
        };
        self.sweep_with(Kernel::Strain, &args)
    }

    /// Adds `change`, a material's change, times the change of another run's velocities
    /// over its step, `after - before`, to the velocities
    /// ([`MaterialChange::add_velocity`]).
    fn scatter_velocity(
        &mut self,
        change: [u64; 8],
        before: [u64; 3],
        after: [u64; 3],
    ) -> Result<()> {
        let args = Args {
            m: change,
            before,
            after,
            ..self.args
        };
        self.along(Kernel::ScatterVelocity, &args)
    }

    /// Adds `change` times the strain rates `e` to the stresses
    /// ([`MaterialChange::add_stress`]).
    fn scatter_stress(&mut self, change: [u64; 8], e: [u64; 6]) -> Result<()> {
        let args = Args {
            m: change,
            e,
            ..self.args
        };
        self.along(Kernel::ScatterStress, &args)
    }
}

/// Arrays of a padded grid's length allocated on a device.
struct Arrays<D: Device> {
    device: Shared<D>,
    len: usize,
}

impl<D: Device> Arrays<D> {
    fn new(device: Shared<D>, len: usize) -> Self {
        Self { device, len }
    }

    /// `bytes` zero bytes.
    fn zeros(&mut self, bytes: usize) -> Result<u64> {
        self.put(&vec![0u8; bytes])
    }

    /// An array holding `data`.
    fn put(&mut self, data: &[u8]) -> Result<u64> {
        let at = self.device.alloc(data.len())?;
        self.device.upload(at, data)?;
        Ok(at)
    }

    /// Three single-precision arrays of zeros.
    fn three(&mut self) -> Result<[u64; 3]> {
        let mut at = [0; 3];
        for a in &mut at {
            *a = self.zeros(4 * self.len)?;
        }
        Ok(at)
    }

    /// Six.
    fn six(&mut self) -> Result<[u64; 6]> {
        let ([a, b, c], [d, e, f]) = (self.three()?, self.three()?);
        Ok([a, b, c, d, e, f])
    }
}
