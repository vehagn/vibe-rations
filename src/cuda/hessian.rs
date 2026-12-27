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
//!
//! In a medium that attenuates (`crate::born`, `crate::hessian`) the forward run keeps what
//! its relaxations make of each step's strain rates, which the Born run scatters
//! ([`Kernel::ScatterRelaxed`]); each adjoint run keeps its own, the adjoint run a step's
//! alone, which its change scatters and whose sum over the steps the correlations read
//! ([`Kernel::Accumulate`]), and the change of 1/Q adds its share to what the changed run
//! keeps ([`Kernel::LossChange`]). Under a free surface each replayed step notes ∂z vz
//! there, the forward run's and the Born run's, beside the slot it fills.

use anyhow::{Result, ensure};

use super::replay::{Replayed, add_pressure, adjoint_run, pressure_terms, relaxing, replay};
use super::{Args, Device, GpuSolver, Kernel, LINE, Shared, bytes, bytes_mut, interleaved};
use crate::born::{Born, Change, MaterialChange, unwarped};
use crate::gradient::{Losses, PressureResiduals, Sums, checkpoint_interval};
use crate::hessian::{
    Adjoints, AtPositions, Block, BornAt, ElasticAdjoints, Kept, KeptLosses, LossyAdjoints,
    Product, block_column, positions_of,
};
use crate::medium::Medium;
use crate::receiver::Receivers;
use crate::replay::{self, Adjoint, ProductCorrelate, Term};
use crate::simulation::Simulation;
use crate::solver::State;

/// [`crate::born::born`] on `device`: the change of the traces of `sim` (fresh, at step 0)
/// for the model change `change`, to first order. `sim` ends as [`super::run`] leaves it,
/// its traces finished.
pub fn born<D: Device>(sim: &mut Simulation, change: &Change, device: D) -> Result<Born> {
    let device = Shared::new(device);
    let material = material_change(sim, change)?;
    let (mut runs, mut receivers) = Scattering::new(&device, sim, &material, false)?;
    drop(material);
    for n in 0..sim.steps {
        runs.step()?;
        runs.record(sim, &mut receivers, n)?;
    }
    runs.finish(sim, &mut receivers)?;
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
    // Whether the medium attenuates, and the nodes of its free surface's plane.
    let relaxing = relaxing(sim);
    let device = Shared::new(device);
    let material = material_change(sim, change)?;
    let (mut runs, mut born_receivers) = Scattering::new(&device, sim, &material, true)?;

    // Besides the four runs (the adjoint two, about the size of the forward one, come later):
    // the strains of the forward, Born and adjoint runs, the three sums and the
    // illumination; and for every slot of a segment, both runs' velocities. In a medium
    // that attenuates each adjoint run keeps its strain itself, as the forward run does
    // its step's, and there are the Born strain rates, the adjoint strain's sum over the
    // steps and the sums for 1/Q; and beside a slot, both runs' ∂z vz on a free surface.
    let (strains, sums, planes) = match relaxing {
        Some(surface) => (6 + 12, 64 + 40, 2 * surface),
        None => (24, 64, 0),
    };
    let fixed =
        2 * runs.forward.memory_bytes() + 4 * strains * len + 3 * sums * len + 8 * g.interior_len();
    let slot = 4 * (6 * len + planes);
    let mut every = checkpoint_interval(steps, checkpoint_every, sim.solver.mechanisms());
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
    // A plane of each run beside each slot but the first.
    let surface = relaxing.unwrap_or(0);
    let planes: Vec<[u64; 2]> = (0..if surface > 0 { every } else { 0 })
        .map(|_| Ok([keep.zeros(4 * surface)?, keep.zeros(4 * surface)?]))
        .collect::<Result<_>>()?;

    let mut recording = Recording {
        runs: &mut runs,
        receivers: &mut born_receivers,
    };
    let checkpoints = replay::run_forward(sim, &mut recording, every)?;
    runs.finish(sim, &mut born_receivers)?;
    let (misfit, residuals) = adjoint_source(&sim.receivers)?;
    let changes = curvature(&unwarped(sim, &born_receivers))?;
    let adjoints = Adjoints::new(sim, &material, misfit, residuals, changes)?;
    // On the host, while the adjoint runs are set up: the run, the change of its material,
    // both runs' checkpoints and the adjoint runs as they start, the solvers they are uploaded from among them, with a
    // copy of what one's relaxations keep, interleaved for the device.
    let held: usize = checkpoints.iter().flatten().map(State::memory_bytes).sum();
    let interleaving = match &adjoints.runs {
        Medium::Lossy(l) => l
            .adjoint
            .kept()
            .memory_bytes()
            .max(l.changed.kept().memory_bytes()),
        Medium::Elastic(_) => 0,
    };
    let setting_up = sim.memory_bytes()
        + material.memory_bytes()
        + held
        + adjoints.memory_bytes()
        + interleaving;
    let Adjoints {
        pressure,
        changed_pressure,
        runs: adjoint_runs,
    } = adjoints;
    drop(born_receivers);

    // The adjoint runs, from the states Adjoint::new and add_to_start start them in, and
    // the strains ε̃ᴺ and δε̃ᴺ; in a medium that attenuates each with what it keeps of its
    // relaxations from its start on, the adjoint run a step's alone from here.
    let (adjoint, changed) = match &adjoint_runs {
        Medium::Elastic(e) => (Medium::Elastic(&e.adjoint), Medium::Elastic(&e.changed)),
        Medium::Lossy(l) => (Medium::Lossy(&l.adjoint), Medium::Lossy(&l.changed)),
    };
    let mut back = adjoint_run(&device, adjoint, steps)?;
    let changed_back = adjoint_run(&device, changed, steps)?;
    let base = Args {
        volume: g.cell_volume(),
        ..back.args
    };
    let mut d = device.clone();
    let medium = match (adjoint_runs, runs.relaxed) {
        (
            Medium::Lossy(LossyAdjoints {
                adjoint,
                changed,
                relaxed: total,
            }),
            Some([_, moved]),
        ) => {
            drop((adjoint, changed));
            let stepped = back.keep_each_step()?;
            let total = keep.put(bytes(&interleaved(&total, len)?))?;
            let losses = [(); 3].map(|_| keep.zeros(40 * len));
            let [losses, born_losses, changed_losses] = losses;
            Medium::Lossy(Lossy {
                total,
                stepped,
                moved,
                losses: [losses?, born_losses?, changed_losses?],
            })
        }
        (Medium::Elastic(e), None) => {
            let ElasticAdjoints {
                adjoint,
                changed,
                adjoint_strain,
                changed_adjoint_strain,
            } = e;
            drop((adjoint, changed));
            // The pressure residuals are the adjoint runs' own to take in such a medium.
            let pressure_args = [
                pressure_terms(&mut d, &pressure, base)?,
                pressure_terms(&mut d, &changed_pressure, base)?,
            ];
            let mut put = |values: &[Vec<f32>; 6]| -> Result<[u64; 6]> {
                let mut at = [0; 6];
                for (a, v) in at.iter_mut().zip(values) {
                    *a = keep.put(bytes(v))?;
                }
                Ok(at)
            };
            let adjoint_strain = put(&adjoint_strain)?;
            let changed_adjoint_strain = put(&changed_adjoint_strain)?;
            Medium::Elastic(ElasticArrays {
                adjoint_step: keep.six()?,
                adjoint_strain,
                changed_adjoint_strain,
                pressure_args,
            })
        }
        _ => unreachable!("the Born run is in the adjoint runs' medium"),
    };
    let born_strain = keep.six()?;
    let sums = [(); 3].map(|_| keep.zeros(64 * len));
    let [sums, born_sums, changed_sums] = sums;
    let sums = [sums?, born_sums?, changed_sums?];
    let lit = keep.zeros(8 * g.interior_len())?;
    let c = ProductCorrelations {
        device: d,
        back,
        changed: changed_back,
        base,
        segment,
        planes,
        noted: [0; 2],
        medium,
        // The forward run's strain rate, and the adjoint velocities before the step under
        // way.
        strain: runs.strain,
        ahead: runs.before,
        change: runs.change,
        born_strain,
        pressure: [pressure, changed_pressure],
        sums,
        lit,
        steps,
    };
    let mut segments = ProductSegments { runs, c };
    replay::run_back(sim, &mut segments, &checkpoints, every)?;
    let ProductSegments { mut c, .. } = segments;

    let mut fetched: [Sums; 3] = std::array::from_fn(|_| vec![[0.0; 8]; len]);
    for (out, at) in fetched.iter_mut().zip(c.sums) {
        c.device.download(at, bytes_mut(out))?;
    }
    // The same three's sums for 1/Q, where the medium attenuates.
    let losses = match &c.medium {
        Medium::Lossy(lossy) => {
            let mut losses: [Losses; 3] = std::array::from_fn(|_| vec![[0.0; 5]; len]);
            for (out, at) in losses.iter_mut().zip(lossy.losses) {
                c.device.download(at, bytes_mut(out))?;
            }
            Medium::Lossy(losses)
        }
        Medium::Elastic(_) => Medium::Elastic(()),
    };
    // On the host at the end: the run, the change of its material, both runs' checkpoints,
    // the sums fetched and the product made of them; or more, as the adjoint runs were set up.
    let fetched_bytes = fetched
        .iter()
        .map(|s| std::mem::size_of_val(s.as_slice()))
        .sum::<usize>()
        + losses.as_ref().lossy().map_or(0, |l| {
            l.iter().map(|l| std::mem::size_of_val(l.as_slice())).sum()
        });
    let [a, b, c] = &fetched;
    let mut product = Product::new(
        &sim.solver,
        change,
        [a, b, c],
        losses.as_ref().map(|_| (), |l| l.each_ref()),
        misfit,
        0,
    );
    let at_the_end = sim.memory_bytes()
        + material.memory_bytes()
        + held
        + fetched_bytes
        + product.arrays_bytes();
    product.memory_bytes = setting_up.max(at_the_end);
    Ok(product)
}

/// A Hessian product's way back on a device: the forward and Born runs, replayed into the
/// segment's slots, and what correlates them.
struct ProductSegments<D: Device> {
    runs: Scattering<D>,
    c: ProductCorrelations<D>,
}

impl<D: Device> replay::Back for ProductSegments<D> {
    type Checkpoint = [State; 2];
    const WAVEFIELDS: &'static str = "an adjoint wavefield";

    fn restore(&mut self, _: &mut Simulation, [forward, born]: &[State; 2]) -> Result<()> {
        self.runs.forward.upload_state(forward)?;
        self.runs.born.upload_state(born)?;
        self.runs.keep(self.c.segment[0])
    }

    fn replay(&mut self, _: &mut Simulation, slot: usize) -> Result<()> {
        // In a medium that attenuates under a free surface each run's step notes ∂z vz
        // there, in its plane beside the slot: the same steps, bit for bit.
        let [forward, born] = self.c.planes.get(slot - 1).copied().unwrap_or([0; 2]);
        self.runs.forward.note(forward);
        self.runs.born.note(born);
        self.runs.step()?;
        self.runs.forward.note(0);
        self.runs.born.note(0);
        self.runs.keep(self.c.segment[slot])
    }

    fn step_back(&mut self, _: &Simulation, n: usize, before: usize) -> Result<()> {
        self.c.noted = self.c.planes.get(before).copied().unwrap_or([0; 2]);
        replay::product_step(&mut self.c, &(), n, before, before + 1)
    }

    fn finite(&mut self) -> Result<bool> {
        Ok(self.c.back.peak_velocity()?.is_finite() && self.c.changed.peak_velocity()?.is_finite())
    }
}

/// A Hessian product's adjoint runs on a device and what they are correlated into.
struct ProductCorrelations<D: Device> {
    device: Shared<D>,
    /// The adjoint run and its change.
    back: GpuSolver<Shared<D>>,
    changed: GpuSolver<Shared<D>>,
    /// The adjoint run's arguments, with the cell's volume.
    base: Args,
    /// Both forward runs' velocities before the segment's first step, then after each of
    /// its steps.
    segment: Vec<[[u64; 3]; 2]>,
    /// In a medium that attenuates under a free surface, ∂z vz on the surface as the step
    /// that filled each slot but the first fixed it, in the forward and in the Born run;
    /// and the two of the forward step being correlated (0 where there are none).
    planes: Vec<[u64; 2]>,
    noted: [u64; 2],
    /// What the medium has besides.
    medium: Medium<ElasticArrays, Lossy>,
    /// The forward and Born strain rates.
    strain: [u64; 6],
    born_strain: [u64; 6],
    /// The adjoint velocities before the step under way.
    ahead: [u64; 3],
    /// The material's change, in the material's order.
    change: [u64; 8],
    /// The pressure residuals and their change, which a medium that attenuates takes
    /// through the adjoint runs themselves.
    pressure: [PressureResiduals; 2],
    /// S(u, ũ), S(δu, ũ) and S(u, δũ), and the illumination, which a product doesn't use.
    sums: [u64; 3],
    lit: u64,
    steps: usize,
}

/// A Hessian product's arrays on a device in an elastic medium.
#[derive(Clone, Copy)]
struct ElasticArrays {
    /// ε̃⁽ⁿ⁾ - ε̃⁽ⁿ⁺¹⁾.
    adjoint_step: [u64; 6],
    /// ε̃ and δε̃.
    adjoint_strain: [u64; 6],
    changed_adjoint_strain: [u64; 6],
    /// The terms on the device of the pressure residuals and of their change.
    pressure_args: [Option<Args>; 2],
}

/// What only a medium that attenuates steps back in halves.
const IN_HALVES: &str = "only a medium that attenuates steps back in halves";
/// What only an elastic medium steps back whole.
const WHOLE: &str = "only an elastic medium steps back a whole step at a time";

/// A Hessian product's arrays on a device in a medium that attenuates, where each adjoint
/// run keeps what its relaxations make of its strain itself ([`GpuSolver::keep`]).
#[derive(Clone, Copy)]
struct Lossy {
    /// The adjoint run's over the steps it has taken, which the correlations read: the sum
    /// of what it keeps of each step alone, `stepped`, which its change scatters.
    total: u64,
    stepped: u64,
    /// The change of the moduli and of their 1/Q ([`MaterialChange::relaxed_arrays`]).
    moved: u64,
    /// The sums for 1/Q beside S(u, ũ), S(δu, ũ) and S(u, δũ).
    losses: [u64; 3],
}

impl<D: Device> ProductCorrelate for ProductCorrelations<D> {
    /// The slots hold all a step back needs of the forward runs.
    type Forward = ();
    type Velocities<'a> = usize;

    fn strain_rates(&mut self, _: &(), after: usize) -> Result<()> {
        let [after, born_after] = self.segment[after];
        let [noted, born_noted] = self.noted;
        self.back.strain_noted(after, self.strain, noted)?;
        self.back
            .strain_noted(born_after, self.born_strain, born_noted)
    }

    fn relaxes(&self) -> bool {
        self.medium.is_lossy()
    }

    fn adjoint_velocities(&mut self) -> Result<Option<usize>> {
        self.back.copy_velocities(self.ahead)?;
        let n = self.steps.checked_sub(self.back.step + 1);
        self.back.step_velocity_with(|_| Ok(()))?;
        Ok(n)
    }

    fn changed_velocities(&mut self) -> Result<()> {
        let (change, ahead) = (self.change, self.ahead);
        let v = self.back.velocities();
        self.changed
            .step_velocity_with(|c| c.scatter_velocity(change, ahead, v))
    }

    fn adjoint_stresses(&mut self) -> Result<()> {
        let Medium::Lossy(lossy) = self.medium else {
            unreachable!("{IN_HALVES}");
        };
        // The step's alone, for the changed run to scatter; then into the sum.
        self.back.step_stress_with(|_| Ok(()))?;
        self.back.accumulate(lossy.total, lossy.stepped)
    }

    fn changed_stresses(&mut self) -> Result<()> {
        let Medium::Lossy(Lossy { stepped, moved, .. }) = self.medium else {
            unreachable!("{IN_HALVES}");
        };
        let memory = self.back.args.psi_q;
        self.changed
            .step_stress_with(|c| c.scatter_relaxed(moved, stepped))?;
        self.changed.loss_change(moved, stepped, memory)
    }

    fn adjoint_step(&mut self) -> Result<Option<usize>> {
        self.back.copy_velocities(self.ahead)?;
        self.back.step()?;
        Ok(self.steps.checked_sub(self.back.step))
    }

    fn adjoint_step_strain(&mut self, _: &(), n: usize) -> Result<()> {
        let Medium::Elastic(e) = self.medium else {
            unreachable!("{WHOLE}");
        };
        let v = self.back.velocities();
        self.back.strain(v, e.adjoint_step, 0)?;
        let into = Some(e.adjoint_step);
        add_pressure(
            &mut self.device,
            &e.pressure_args[0],
            &self.pressure[0],
            n,
            into,
        )
    }

    fn changed_step(&mut self, _: &()) -> Result<()> {
        let Medium::Elastic(e) = self.medium else {
            unreachable!("{WHOLE}");
        };
        let (change, ahead, step) = (self.change, self.ahead, e.adjoint_step);
        let v = self.back.velocities();
        self.changed.step_with(
            |c| c.scatter_velocity(change, ahead, v),
            |c| c.scatter_stress(change, step),
        )
    }

    fn correlate(&mut self, _: &(), term: Term, before: usize, after: usize) -> Result<()> {
        let [sums, born_sums, changed_sums] = self.sums;
        let ([before, born_before], [after, born_after]) =
            (self.segment[before], self.segment[after]);
        let e = match self.medium {
            Medium::Elastic(e) => e,
            Medium::Lossy(lossy) => {
                // Against the adjoint run's sum over its steps, or what its change keeps itself.
                let [losses, born_losses, changed_losses] = lossy.losses;
                let (on, kept, e, before, after, sums, lost) = match term {
                    Term::Gradient => (
                        &self.back,
                        lossy.total,
                        self.strain,
                        before,
                        after,
                        sums,
                        losses,
                    ),
                    Term::Changed => (
                        &self.changed,
                        self.changed.args.kept,
                        self.strain,
                        before,
                        after,
                        changed_sums,
                        changed_losses,
                    ),
                    Term::Born => (
                        &self.back,
                        lossy.total,
                        self.born_strain,
                        born_before,
                        born_after,
                        born_sums,
                        born_losses,
                    ),
                };
                let args = Args {
                    f: on.args.f,
                    e,
                    kept,
                    before,
                    after,
                    sums,
                    lost,
                    lit: self.lit,
                    ..self.base
                };
                return self.back.sweep_with(Kernel::CorrelateRelaxed, &args);
            }
        };
        let (on, ea, e, before, after, sums) = match term {
            Term::Gradient => (
                &self.back,
                e.adjoint_strain,
                self.strain,
                before,
                after,
                sums,
            ),
            Term::Changed => (
                &self.changed,
                e.changed_adjoint_strain,
                self.strain,
                before,
                after,
                changed_sums,
            ),
            Term::Born => (
                &self.back,
                e.adjoint_strain,
                self.born_strain,
                born_before,
                born_after,
                born_sums,
            ),
        };
        let args = Args {
            f: on.args.f,
            e,
            ea,
            before,
            after,
            sums,
            lit: self.lit,
            ..self.base
        };
        self.back.sweep_with(Kernel::Correlate, &args)
    }

    fn add_adjoint_strain(&mut self, run: Adjoint, n: usize) -> Result<()> {
        let Medium::Elastic(arrays) = self.medium else {
            unreachable!("{WHOLE}");
        };
        let (v, e, r) = match run {
            Adjoint::Adjoint => (self.back.velocities(), arrays.adjoint_strain, 0),
            Adjoint::Changed => (self.changed.velocities(), arrays.changed_adjoint_strain, 1),
        };
        self.back.strain(v, e, 1)?;
        let (terms, residuals) = (&arrays.pressure_args[r], &self.pressure[r]);
        add_pressure(&mut self.device, terms, residuals, n, Some(e))
    }
}

/// [`crate::hessian::hessian_block`] on `device`: the same block bit for bit, unless the
/// device fuses products into sums ([`Device::name`] says). The gradient run replays
/// checkpoints as [`super::gradient`] does, keeping the values at the positions around the
/// nodes on the device; then the Born runs step there one after another, from rest, on the
/// forward run's arrays.
///
/// In a medium that attenuates the gradient run keeps there what the CPU's keeps
/// ([`crate::gradient::Lossy`]): what each forward step's relaxations made of its strain
/// rates, which a column's Born run scatters with the change of the moduli and of their 1/Q
/// ([`Kernel::ScatterRelaxedAt`]), and what the adjoint run's had made of its strain, which
/// the Born run is correlated with ([`Kernel::CorrelateRelaxedAt`]), under a free surface
/// with the ∂z vz its own steps note.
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
        medium,
    } = replay(sim, adjoint_source, checkpoint_every, device, &points)?;
    // The forward run's arrays take the Born runs, without its sources and keeping nothing
    // of what their relaxations make.
    (born.forces, born.moments) = (0..0, 0..0);
    born.args.keep = 0;
    let mut arrays = Arrays::new(born.device.clone(), len);
    let index: Vec<i32> = points.iter().map(|&p| p as i32).collect();
    // The forward run's rows as the Born runs take them: the velocities' change.
    arrays.device.upload(forward_at, bytes(&forward_kept))?;
    let held = 4 * 9 * (forward_kept.len() + adjoint_kept.len())
        + medium.as_ref().lossy().map_or(0, |l| {
            4 * 6 * (l.kept.kept[0].len() + l.kept.kept[1].len()) + 40 * l.kept.curved.len()
        });
    drop((forward_kept, adjoint_kept));
    let change_at = arrays.zeros(4 * 8 * np)?;
    let before = arrays.zeros(4 * 3 * np)?;
    let born_sums_at = arrays.zeros(64 * np)?;
    // In a medium that attenuates under a free surface a Born run notes ∂z vz there, as its
    // steps' condition and the scattering fix it, for its correlations.
    if medium.is_lossy() && sim.solver.free_surface() {
        let plane = arrays.zeros(4 * g.n[0] * g.n[1])?;
        born.note(plane);
    }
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
    // In a medium that attenuates the stresses' scattering and the correlations read the
    // material itself, the change with that of 1/Q (thirteen a position), both runs' rows
    // of six, and the sums for 1/Q (five a position).
    let relaxed = match &medium {
        Medium::Lossy(l) => Some(Args {
            m: born.args.m,
            moved: arrays.zeros(4 * 13 * np)?,
            stepped: l.rows[0],
            kept: l.rows[1],
            lost: arrays.zeros(40 * np)?,
            ..base
        }),
        Medium::Elastic(()) => None,
    };

    let forward = &sim.solver;
    let blank = forward.blank_state();
    let side = if medium.is_lossy() { 5 } else { 3 } * nodes.len();
    let kept = Kept {
        sums: &sums,
        medium: medium.as_ref().map(
            |_| (),
            |l| KeptLosses {
                losses: &l.losses,
                curved: &l.kept.curved,
            },
        ),
    };
    let mut columns = Vec::with_capacity(side);
    for column in 0..side {
        // The forward run's arrays step it (`born`).
        let born_run = |at: &AtPositions| -> Result<BornAt> {
            let AtPositions { material, loss, .. } = at;
            let d = &mut arrays.device;
            d.upload(change_at, bytes(&material.concat()))?;
            d.upload(before, &vec![0u8; 4 * 3 * np])?;
            d.upload(born_sums_at, &vec![0u8; 64 * np])?;
            if let Some(r) = &relaxed {
                let moved: Vec<f32> = (material.iter().zip(loss))
                    .flat_map(|(m, l)| m.iter().chain(l).copied())
                    .collect();
                d.upload(r.moved, bytes(&moved))?;
                d.upload(r.lost, &vec![0u8; 40 * np])?;
            }
            born.upload_state(&blank)?;
            let r = &sim.receivers;
            let mut receivers =
                Receivers::new(forward, r.points.clone(), r.components.clone(), r.samples);
            for n in 0..steps {
                match &relaxed {
                    Some(r) => {
                        born.step_velocity_with(|b| b.at_points(Kernel::ScatterAt, &base, n, 0))?;
                        born.step_stress_with(|b| b.at_points(Kernel::ScatterRelaxedAt, r, n, 0))?;
                    }
                    None => born.step_with(
                        |b| b.at_points(Kernel::ScatterAt, &base, n, 0),
                        |b| b.at_points(Kernel::ScatterAt, &base, n, 1),
                    )?,
                }
                if n.is_multiple_of(sim.record_every) {
                    born.record(&mut receivers)?;
                }
                match &relaxed {
                    Some(r) => born.at_points(Kernel::CorrelateRelaxedAt, r, n, 0)?,
                    None => born.at_points(Kernel::CorrelateAt, &base, n, 0)?,
                }
            }
            ensure!(
                born.peak_velocity()?.is_finite(),
                "a Born wavefield blew up"
            );
            born.fetch(&mut receivers)?;
            let mut sums = vec![[0.0f64; 8]; np];
            arrays.device.download(born_sums_at, bytes_mut(&mut sums))?;
            let mut losses = Vec::new();
            if let Some(r) = &relaxed {
                losses = vec![[0.0f64; 5]; np];
                arrays.device.download(r.lost, bytes_mut(&mut losses))?;
            }
            let traces = unwarped(sim, &receivers);
            let held = 4 * 2 * traces.iter().map(Vec::len).sum::<usize>()
                + std::mem::size_of_val(sums.as_slice())
                + std::mem::size_of_val(losses.as_slice());
            Ok(BornAt {
                sums,
                losses,
                traces,
                held,
            })
        };
        columns.push(block_column(
            forward, nodes, &points, &kept, column, born_run,
        )?);
    }

    let column = columns.iter().map(|c| c.held).max().unwrap_or(0);
    let gradient_bytes = run.gradient.memory_bytes();
    let (mut block, traces) = Block::assemble(nodes, run.gradient, run.misfit, columns, curvature)?;
    // On the host beside the run: the gradient, its sums and the values kept, a column under
    // way, and every column's traces, twice while they are assembled, and the matrices.
    let lost = medium.as_ref().lossy().map(|l| l.losses.as_slice());
    let sums = std::mem::size_of_val(sums.as_slice()) + lost.map_or(0, std::mem::size_of_val);
    let second = sim.memory_bytes()
        + gradient_bytes
        + sums
        + held
        + column
        + 2 * traces
        + 3 * 8 * side * side;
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

/// A forward run and its Born run on a device, stepped together (`born::Scattering`).
struct Scattering<D: Device> {
    forward: GpuSolver<Shared<D>>,
    born: GpuSolver<Shared<D>>,
    /// The material's change, in the material's order ([`MaterialChange::arrays`]).
    change: [u64; 8],
    /// The forward velocities before the step under way, and its strain rates after.
    before: [u64; 3],
    strain: [u64; 6],
    /// In a medium that attenuates, what the forward step's relaxations made of its strain
    /// rates alone, which the forward run keeps, and the change of the moduli and of their
    /// 1/Q ([`MaterialChange::relaxed_arrays`]): the Born run's stress sources are made of
    /// these, and of the change only the velocities' three arrays are apart.
    relaxed: Option<[u64; 2]>,
}

impl<D: Device> Scattering<D> {
    /// At rest beside `sim`, which must be too, the change of its material `material` on the
    /// device; with the Born run's receivers, which it records like `sim`'s. In a medium
    /// that attenuates the Born run reads no strain rates, and they have arrays only if
    /// `strains` asks for them, as a Hessian product does for its correlations.
    fn new(
        device: &Shared<D>,
        sim: &Simulation,
        material: &MaterialChange,
        strains: bool,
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
        let relaxed = match material.relaxed_arrays() {
            Some(moved) => Some([forward.keep_each_step()?, arrays.put(bytes(&moved))?]),
            None => None,
        };
        let mut change = [0; 8];
        let apart = if relaxed.is_some() { 3 } else { 8 };
        for (at, values) in change.iter_mut().zip(material.arrays()).take(apart) {
            *at = arrays.put(bytes(values))?;
        }
        // Zero, as the CPU's are, where the strain rates aren't written: the halo, which the
        // stresses' scattering reads.
        let before = arrays.three()?;
        let strain = match relaxed.is_none() || strains {
            true => arrays.six()?,
            false => [0; 6],
        };
        let runs = Self {
            forward,
            born,
            change,
            before,
            strain,
            relaxed,
        };
        Ok((runs, receivers))
    }

    /// Advances both runs a step (`Scattering::advance`), without recording.
    fn step(&mut self) -> Result<()> {
        let (change, before, strain) = (self.change, self.before, self.strain);
        self.forward.copy_velocities(before)?;
        self.forward.step()?;
        let after = self.forward.velocities();
        if let Some([stepped, moved]) = self.relaxed {
            return self.born.step_with(
                |b| b.scatter_velocity(change, before, after),
                |b| b.scatter_relaxed(moved, stepped),
            );
        }
        self.forward.strain(after, strain, 0)?;
        self.born.step_with(
            |b| b.scatter_velocity(change, before, after),
            |b| b.scatter_stress(change, strain),
        )
    }

    /// Records both runs' receivers if step `n` is one to record: `sim`'s and the Born run's
    /// `receivers`.
    fn record(&mut self, sim: &mut Simulation, receivers: &mut Receivers, n: usize) -> Result<()> {
        if n.is_multiple_of(sim.record_every) {
            self.forward.record(&mut sim.receivers)?;
            self.born.record(receivers)?;
        }
        Ok(())
    }

    /// Fetches both runs' traces once the runs are over, `sim`'s and the Born run's
    /// `receivers`, and the forward run's state into `sim`, which it finishes.
    fn finish(&mut self, sim: &mut Simulation, receivers: &mut Receivers) -> Result<()> {
        self.forward.fetch(&mut sim.receivers)?;
        self.born.fetch(receivers)?;
        self.forward.download(&mut sim.solver)?;
        sim.finish();
        Ok(())
    }

    /// Copies both runs' velocities into `slot`.
    fn keep(&mut self, [forward, born]: [[u64; 3]; 2]) -> Result<()> {
        self.forward.copy_velocities(forward)?;
        self.born.copy_velocities(born)
    }
}

/// A forward run and its Born run on a device on their way forward, the Born run recording
/// into `receivers`.
struct Recording<'a, D: Device> {
    runs: &'a mut Scattering<D>,
    receivers: &'a mut Receivers,
}

impl<D: Device> replay::Forward for Recording<'_, D> {
    type Checkpoint = [State; 2];
    const WAVEFIELDS: &'static str = "forward or Born";

    fn checkpoint(&mut self, sim: &Simulation) -> Result<[State; 2]> {
        let mut states = [sim.solver.blank_state(), sim.solver.blank_state()];
        self.runs.forward.download_state(&mut states[0])?;
        self.runs.born.download_state(&mut states[1])?;
        Ok(states)
    }

    fn advance(&mut self, sim: &mut Simulation, n: usize) -> Result<()> {
        self.runs.step()?;
        self.runs.record(sim, self.receivers, n)
    }

    fn finite(&mut self, _: &Simulation) -> Result<bool> {
        let runs = &mut self.runs;
        Ok(runs.forward.peak_velocity()?.is_finite() && runs.born.peak_velocity()?.is_finite())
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

    /// [`GpuSolver::strain`] writing, with ∂z vz on a free surface read from the plane
    /// `noted` where a step noted it (0 for nowhere), as the strain rates of a medium that
    /// attenuates are taken there.
    fn strain_noted(&mut self, v: [u64; 3], e: [u64; 6], noted: u64) -> Result<()> {
        let args = Args {
            v,
            e,
            which: 0,
            noted,
            note: (noted != 0) as i32,
            ..self.args
        };
        self.sweep_with(Kernel::Strain, &args)
    }

    /// In a medium that attenuates, adds to the stresses the change `moved` times what
    /// another run's relaxations made of its step's strain rates, `stepped`
    /// ([`MaterialChange::add_relaxed_stress`]); on a free surface what it keeps and notes
    /// gain the strain the surface takes up.
    fn scatter_relaxed(&mut self, moved: u64, stepped: u64) -> Result<()> {
        let args = Args {
            moved,
            stepped,
            ..self.args
        };
        self.sweep_with(Kernel::ScatterRelaxed, &args)
    }

    /// Adds to what it keeps of its relaxations the share the change of 1/Q in `moved` has
    /// in what another run's step kept, `stepped`, that run's mechanisms' memory being
    /// `memory` ([`MaterialChange::add_loss_change`]).
    fn loss_change(&mut self, moved: u64, stepped: u64, memory: [u64; 6]) -> Result<()> {
        let args = Args {
            moved,
            stepped,
            psi_q: memory,
            ..self.args
        };
        self.sweep_with(Kernel::LossChange, &args)
    }

    /// Adds what it kept of its last step alone, `stepped`, to `total`
    /// ([`crate::solver::Relaxed::add`]).
    fn accumulate(&mut self, total: u64, stepped: u64) -> Result<()> {
        let args = Args {
            kept: total,
            stepped,
            ..self.args
        };
        self.along(Kernel::Accumulate, &args)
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
