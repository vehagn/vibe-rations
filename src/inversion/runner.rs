//! Where the shots' runs step and what they cost: the CPU, a device or workers beside it,
//! the misfit and gradient summed over the shots, the Hessian's products, and the work
//! timed for the inversion's speed.

use std::sync::PoisonError;
use std::sync::atomic::Ordering;
use std::time::Instant;

use anyhow::Result;

use crate::born::{Change, born};
use crate::gradient::Strategy;
use crate::hessian::hessian_product;
use crate::model::Model;
use crate::parametrisation::Family;
use crate::shots::{ShotGradient, Worker, gradient_here, spread};
use crate::simulation::Simulation;
use crate::speed::{self, Speed};

use super::*;

/// Where an inversion's forward and gradient runs step.
#[derive(Clone, Copy, Debug, Default)]
pub enum Compute {
    /// This machine's CPU.
    #[default]
    Cpu,
    /// A device that each run opens afresh (crate::cuda), such as a GPU: its gradient runs,
    /// the Hessian's probes among them, replay checkpoints unless `reconstruct = true` is
    /// written, and every run is the CPU's bit for bit unless the device fuses products into
    /// sums. That includes the Hessian's products, Gauss–Newton's and the full one's, which
    /// replay checkpoints whatever `reconstruct` says; the receivers' runs still step on the
    /// CPU.
    #[cfg(unix)]
    Device(fn() -> Result<Box<dyn crate::cuda::Device>>),
}

/// An inversion's runs so far, and the seconds they took, each run's set-up included (none
/// without a clock, WebAssembly): its own runs', not the time between them, which a run
/// server's inversion may spend paused.
#[derive(Default)]
pub(super) struct Work {
    pub(super) forward: usize,
    pub(super) gradients: usize,
    pub(super) seconds: Option<f64>,
    /// Other work stepped on the CPU meanwhile ([`Inversion::shared_cpu`]).
    pub(super) shared: bool,
}

/// Where an inversion's forward and gradient runs step: on `compute`, with `others` taking
/// shots beside it, each the next shot whenever it is free ([`crate::shots`]). Every gradient
/// run then replays checkpoints, and the results are those on `compute` alone, bit for bit,
/// as far as the workers set runs up alike. The Hessian's products and probes and the
/// receivers' runs stay on `compute`. The default is this machine's CPU alone.
#[derive(Default)]
pub struct Placement {
    pub compute: Compute,
    pub others: Vec<Worker>,
}

impl From<Compute> for Placement {
    /// On `compute` alone.
    fn from(compute: Compute) -> Self {
        Self {
            compute,
            others: Vec::new(),
        }
    }
}

/// Where an inversion's runs step, and what they have cost.
pub(super) struct Runner {
    /// Where the runs step, and the device's name if not on the CPU.
    pub(super) compute: Compute,
    pub(super) device: Option<String>,
    /// Workers that take shots of the forward and gradient runs alongside `compute`
    /// ([`crate::shots`]), and a count that names each model they are sent.
    pub(super) others: Vec<Worker>,
    pub(super) generation: AtomicU64,
    /// How long each worker took over its last shot, to share the next ones by.
    pub(super) pace: Pace,
    /// How a gradient run gets each shot's forward wavefield back ([`Runner::strategy`]).
    pub(super) strategy: Strategy,
    /// Its runs so far and the time they took, for its speed (`inversion.json`).
    pub(super) work: Mutex<Work>,
    /// What its speed is read with: the seconds it took to set up before its first runs, a
    /// forward run's cell updates, and its runs' stencil order, grid and update loops.
    pub(super) setup_seconds: Option<f64>,
    pub(super) cell_updates: u64,
    pub(super) order: usize,
    pub(super) points: [usize; 3],
    pub(super) kernels: Kernels,
    pub(super) subnormals: Subnormals,
}

impl Runner {
    /// How a gradient run gets each shot's forward wavefield back (`[inversion] reconstruct`:
    /// left out, rebuilt from the band alone on the CPU and replayed from checkpoints on a
    /// device or spread over workers; always replayed in a model that attenuates, `start`
    /// the model the inversion starts from). Every worker takes the same, so their
    /// gradients are alike bit for bit.
    pub(super) fn strategy(
        settings: &InversionConfig,
        start: &Model,
        device: Option<&str>,
        others: &[Worker],
    ) -> Strategy {
        let alone = device.is_none() && others.is_empty();
        if start.loss.is_none() && settings.reconstructs(alone) {
            Strategy::Reconstruct { segment: None }
        } else {
            Strategy::default()
        }
    }

    /// Counts `forward` forward runs and `gradients` gradient runs done since `clock`.
    pub(super) fn worked(&self, clock: Option<Instant>, forward: usize, gradients: usize) {
        let mut work = self.work.lock().unwrap_or_else(PoisonError::into_inner);
        work.forward += forward;
        work.gradients += gradients;
        if let Some(seconds) = speed::since(clock) {
            *work.seconds.get_or_insert(0.0) += seconds;
        }
    }

    /// How fast its runs went so far ([`Inversion::speed`]).
    pub(super) fn speed(&self) -> Option<Speed> {
        let work = self.work.lock().unwrap_or_else(PoisonError::into_inner);
        let gradient = speed::gradient_runs(self.device.is_some(), &self.strategy);
        let runs = work.forward as f64 + work.gradients as f64 * gradient;
        Some(Speed {
            shared: work.shared,
            ..Speed::new(work.seconds?, self.cell_updates, runs)
        })
    }

    /// The workers the shots spread over: `here`, the inversion's own, first.
    pub(super) fn workers<'a>(&'a self, here: &'a Worker) -> Vec<&'a Worker> {
        std::iter::once(here).chain(&self.others).collect()
    }
}

impl Inversion {
    /// The misfit of `model`, summed over the shots: a forward run each.
    pub fn misfit_of(&self, model: &Model) -> Result<f64> {
        let clock = speed::clock();
        let here = Worker::Here(self.runner.compute);
        let generation = self.runner.generation.fetch_add(1, Ordering::Relaxed);
        let mut total = 0.0;
        spread(
            &self.runner.workers(&here),
            self.shots.len(),
            "forward",
            &self.runner.pace,
            |worker, _, s| {
                let shot = &self.shots[s];
                let traces = worker.forward(&shot.config, model, generation)?;
                shot.misfit.value(&traces)
            },
            |_, _, misfit| {
                total += misfit;
                Ok(())
            },
        )?;
        self.runner.worked(clock, self.shots.len(), 0);
        Ok(total)
    }

    /// How fast its runs went so far, once there is a clock to say: their time and their
    /// work in forward runs, a gradient counted as [`speed::gradient_runs`] says for where
    /// the inversion's own runs step. Spread over workers, it is all of theirs together.
    pub fn speed(&self) -> Option<Speed> {
        self.runner.speed()
    }

    /// Says that other work stepped on the machine's CPU while its runs were timed (a run
    /// server's other runs), so that its speed says so ([`Speed::shared`]).
    pub fn shared_cpu(&self) {
        self.runner
            .work
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .shared = true;
    }

    /// The shots spread over workers since this was last asked: which took which, and how
    /// long it took (none on a single worker).
    pub fn shots_taken(&self) -> Vec<crate::shots::Taken> {
        self.runner.pace.drain()
    }

    /// The misfit of `model`, its gradient with respect to the unknowns and the forward
    /// wavefields' energy at every node, summed over the shots.
    pub fn evaluate(&self, model: &Model) -> Result<Evaluation> {
        self.evaluate_holding(model, 0)
    }

    /// [`Inversion::evaluate`], while the caller holds `extra` bytes besides the inversion.
    pub(super) fn evaluate_holding(&self, model: &Model, extra: usize) -> Result<Evaluation> {
        let clock = speed::clock();
        let n = model.grid.interior_len();
        let mut total = 0.0;
        let mut sums = self.unknowns.zeros(n);
        let mut illumination = vec![0.0; n];
        let held = self.memory_held() + extra + 8 * (self.unknowns.summed() + 1) * n;
        let here = Worker::Here(self.runner.compute);
        let workers = self.runner.workers(&here);
        // The most each worker here held in a run; they may all hold it at once.
        let mut largest = vec![0; workers.len()];
        let strategy = self.runner.strategy;
        let generation = self.runner.generation.fetch_add(1, Ordering::Relaxed);
        spread(
            &workers,
            self.shots.len(),
            "gradient",
            &self.runner.pace,
            |worker, _, s| {
                let shot = &self.shots[s];
                let adjoint_source = |traces: &[Vec<f32>]| shot.misfit.evaluate(traces);
                worker.gradient(&shot.config, model, generation, adjoint_source, strategy)
            },
            |_, w, run: ShotGradient| {
                total += run.misfit;
                largest[w] = largest[w].max(run.memory_bytes);
                illumination
                    .iter_mut()
                    .zip(&run.illumination)
                    .for_each(|(a, b)| *a += b);
                sums.add(&run.velocities, run.loss.as_ref())
            },
        )?;
        self.runner.worked(clock, 0, self.shots.len());
        Ok(Evaluation {
            misfit: total,
            gradient: self.unknowns.unknowns_of(model, &sums),
            illumination,
            memory_bytes: held + largest.iter().sum::<usize>(),
        })
    }

    /// How a gradient run gets each shot's forward wavefield back (`[inversion] reconstruct`:
    /// left out, rebuilt from the band alone on the CPU and replayed from checkpoints on a
    /// device or spread over workers; always replayed in a model that attenuates). Every
    /// worker takes the same, so their gradients are alike bit for bit.
    pub fn strategy(&self) -> Strategy {
        self.runner.strategy
    }

    /// The Gauss–Newton Hessian of the misfit with respect to the unknowns at `model`, applied
    /// to `v`: JᵀWJ v summed over the shots, exact for the L2 misfit, to round-off. Per shot a
    /// Born run of the model change `v` describes ([`crate::born`]) and a gradient run driven
    /// by its traces weighed by the misfit's Hessian ([`Misfit::gauss_newton_source`]). Where
    /// the residuals vanish, it is the Hessian itself. The gradient run replays the forward
    /// wavefield from checkpoints whatever `reconstruct` says, as [`Inversion::hessian_product`]
    /// does: rebuilt backwards, its drift made the products 1.4·10⁻⁵ asymmetric, against
    /// 1.5·10⁻⁶ replayed.
    pub fn gauss_newton_product(&self, model: &Model, v: &[f64]) -> Result<Vec<f64>> {
        let AtNodes { speeds, losses } = self.unknowns.change_of(model, v)?;
        let mut change = Change::from_velocities(model, speeds.each_ref().map(Vec::as_slice));
        change.loss = losses;
        let mut sums = self.unknowns.zeros(model.grid.interior_len());
        for shot in &self.shots {
            let mut sim = Simulation::with_model(&shot.config, model.clone())?;
            let scattered = match self.runner.compute {
                Compute::Cpu => born(&mut sim, &change)?,
                #[cfg(unix)]
                Compute::Device(open) => crate::cuda::born(&mut sim, &change, open()?)?,
            };
            let source = shot.misfit.gauss_newton_source(&scattered.traces)?;
            let adjoint_source = |_: &[Vec<f32>]| Ok((0.0, source));
            let replayed = Strategy::default();
            let run = gradient_here(
                self.runner.compute,
                &shot.config,
                model,
                adjoint_source,
                replayed,
            )?;
            sums.add(&run.velocities, run.loss.as_ref())?;
        }
        Ok(self.unknowns.unknowns_of(model, &sums))
    }

    /// The Hessian of the misfit with respect to the unknowns at `model`, applied to `v`, the
    /// second-order terms included ([`crate::hessian`]): exact for the L2 misfit, to
    /// round-off, at any residual. Per shot a forward, a Born and two adjoint runs, the
    /// forward wavefields replayed from checkpoints whatever `reconstruct` says. At zero
    /// residual it is [`Inversion::gauss_newton_product`].
    pub fn hessian_product(&self, model: &Model, v: &[f64]) -> Result<Vec<f64>> {
        let AtNodes { speeds, losses } = self.unknowns.change_of(model, v)?;
        let speeds = speeds.each_ref().map(Vec::as_slice);
        let mut change = Change::from_velocities(model, speeds);
        change.loss = losses;
        let mut sums = self.unknowns.zeros(model.grid.interior_len());
        // Where the unknowns aren't vp and vs, the gradient in vp, vs and ρ too, for the
        // change of variables' own curvature.
        let mut gradient = (self.unknowns.family != Family::Velocities)
            .then(|| AtNodes::zeros(model.grid.interior_len(), false));
        for shot in &self.shots {
            let mut sim = Simulation::with_model(&shot.config, model.clone())?;
            let adjoint_source = |r: &crate::receiver::Receivers| shot.misfit.evaluate(&r.traces);
            let curvature = |d: &[Vec<f32>]| shot.misfit.gauss_newton_source(d);
            let product = match self.runner.compute {
                Compute::Cpu => {
                    hessian_product(&mut sim, &change, adjoint_source, curvature, None)?
                }
                #[cfg(unix)]
                Compute::Device(open) => crate::cuda::hessian_product(
                    &mut sim,
                    &change,
                    adjoint_source,
                    curvature,
                    None,
                    open()?,
                )?,
            };
            sums.add(&product.velocities(model, speeds), product.losses())?;
            if let Some(g) = &mut gradient {
                g.add(&product.gradient.velocities(model), None)?;
            }
        }
        let mut out = self.unknowns.unknowns_of(model, &sums);
        if let Some(g) = gradient {
            self.unknowns.add_curvature(model, &g, v, &mut out);
        }
        Ok(out)
    }
}
