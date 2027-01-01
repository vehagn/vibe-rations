//! Full waveform inversion: L-BFGS (Nocedal 1980; Liu & Nocedal 1989) on the gradients of
//! the `gradient` module, as Fichtner (2011, ch. 7) describes it for seismic models.
//!
//! The unknowns are relative changes, x = m/m₀ - 1 for each inverted parameter at each free
//! node, so that vp, vs and ρ share a scale; the gradient with respect to x is m₀ ∂χ/∂m. Free
//! nodes are those outside the absorbing layers, where the gradient is exact, below
//! `fixed_above` and above `fixed_below`; vs stays zero where it starts at zero, so fluids stay
//! fluid, and with `fixed_fluids` they stay as they start. `source_taper` tapers the update
//! to nothing at the sources.
//!
//! In a model that attenuates the quality factors can be unknowns too (`qp`, `qs`), as the
//! change of 1/Q itself, x = 1/Q - 1/Q₀: 1/Q is the imaginary part of a modulus over its real
//! part, a relative change already, and the data feel a change of it about as they feel a
//! relative change of a speed half as large, so it shares the others' scale as it is, where
//! a relative change of 1/Q would be some hundred times weaker than theirs. A node that
//! loses nothing at the start can so come to lose. The bulk modulus's own 1/Q stays at or
//! above zero, and vp below what the time step allows at the smallest Q the bounds admit.
//!
//! The time step, the layers' damping and the optimised coefficients' band are fixed at the
//! starting model's (`[time] dt`, `[boundary] pml_vp_max`, `[scheme] optimised_for`), so the
//! misfit is a smooth function of the model and the gradient is exactly its derivative. vp is
//! kept below what that time step allows with that operator.
//!
//! Each iteration: the L-BFGS direction (the two-loop recursion), scaled so that no value
//! changes by more than `initial_step` when there are no model and gradient changes to learn
//! the scale from, and by more than `max_step` ever; trial models projected onto the bounds;
//! Armijo backtracking with misfit-only forward runs, shortening the step by quadratic
//! interpolation; then the gradient at the accepted model, whose change is remembered if it
//! has positive curvature (sᵀy > 0). A step scaled by such changes is mostly taken whole, so
//! its first trial is a gradient run at once, which is the iteration's gradient if the step
//! is taken ([`Inversion::iterate`]).

use std::path::Path;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result, ensure};
use serde::Serialize;

use crate::config::{Coefficients, Config, InversionConfig, Parameter, StageConfig, shot_dir};
use crate::memory::extremes;
use crate::misfit::{Measure, Misfit};
use crate::model::{Files, Model};
use crate::npy;
use crate::parametrisation::Family;
use crate::shots::Pace;
use crate::simd::{Kernels, Subnormals};
use crate::simulation::{Simulation, stable_dt, timing};
use crate::speed::{self};

mod precondition;
mod runner;
mod search;
#[cfg(test)]
mod tests;
mod unknowns;

use precondition::Preconditioner;
pub use runner::{Compute, Placement};
use runner::{Runner, Work};
pub use search::{Curvature, Inner, Lbfgs, Smoothing, Step, StepLimits, line_search, truncated_cg};
use search::{Tries, armijo, dot, pinned_unknowns, search_bytes};
use unknowns::{AtNodes, Unknowns, bounds, free_nodes, loss_range, onto_the_edge};

/// What a synthetic inversion's two runs must share so that the observed traces (from the true
/// model) and the synthetic ones (from the models tried) are sampled alike and computed by the
/// same operator: the time step, the P speed that sets the layers' damping, and the band the
/// optimised coefficients are designed for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Operator {
    pub dt: f64,
    pub pml_vp_max: f64,
    /// None for Taylor coefficients.
    pub optimised_for: Option<f64>,
}

/// The operator for both `start` and `truth` (configurations on one grid that differ in their
/// models): what `start` pins, and otherwise the time step and layers the faster of the two
/// models needs and the band the slower one does. Worked out from the models' extremes,
/// without setting either run up; where a model attenuates its fastest wave is the one the
/// scheme steps, of infinite frequency, as a run of it takes its time step.
pub fn shared_operator(start: &Config, truth: &Config, base: &Path) -> Result<Operator> {
    let grid = Simulation::grid(start)?;
    ensure!(
        Simulation::grid(truth)? == grid,
        "the true model must be on the start's grid"
    );
    let files = || Files::Dir(base);
    let [vp_s, slow_s] = extremes(start, grid, files())?;
    let [vp_t, slow_t] = extremes(truth, grid, files()).context("in the true model")?;
    let (vp_max, slowest) = (vp_s.max(vp_t), slow_s.min(slow_t));
    let mut fixed = start.clone();
    if start.scheme.coefficients == Coefficients::Optimised && start.scheme.optimised_for.is_none()
    {
        // As Inversion::new pins it, with the band capped at 0.9π.
        let ppw = timing(start, &grid, vp_max, slowest)?.ppw;
        fixed.scheme.optimised_for = Some(ppw.max(2.0 / 0.9));
    }
    let t = timing(&fixed, &grid, vp_max, slowest)?;
    Ok(Operator {
        dt: t.dt,
        pml_vp_max: start.boundary.pml_vp_max.unwrap_or(vp_max),
        optimised_for: match fixed.scheme.coefficients {
            Coefficients::Optimised => fixed.scheme.optimised_for,
            Coefficients::Taylor => None,
        },
    })
}

/// One shot of the survey: its configuration (one source, the inversion's time step and
/// layers) and observed traces, with the misfit the current stage measures them by.
#[derive(Clone, Debug)]
pub struct Shot {
    /// Which of the configuration's sources this shot fires, counting from 0.
    pub index: usize,
    pub config: Config,
    pub observed: Arc<Vec<Vec<f32>>>,
    /// Each receiver's onset, where a mute of some stage begins at the onsets.
    onsets: Option<Arc<Vec<f32>>>,
    pub misfit: Misfit,
    /// The receivers' components, samples per trace and sample interval.
    components: Vec<crate::receiver::Component>,
    samples: usize,
    interval: f64,
}

impl Shot {
    /// This shot's misfit as `measure` takes it.
    fn measured(&self, measure: Measure) -> Result<Misfit> {
        shot_misfit(
            measure,
            self.index,
            &self.config,
            &self.observed,
            self.onsets.as_ref(),
            &self.components,
            self.samples,
            self.interval,
        )
    }
}

/// The misfit, its gradient with respect to the unknowns, and the forward wavefields' energy
/// at every interior node, all summed over the shots.
pub struct Evaluation {
    pub misfit: f64,
    pub gradient: Vec<f64>,
    pub illumination: Vec<f64>,
    /// The most memory held at once while it was computed: the inversion's own arrays, the
    /// sums over the shots and one shot's gradient run ([`crate::gradient::Run::memory_bytes`]).
    pub memory_bytes: usize,
}

/// What an iteration did.
#[derive(Clone, Debug, Serialize)]
pub struct Iteration {
    pub iteration: usize,
    /// The stage it belongs to, counted from 0.
    pub stage: usize,
    pub misfit: f64,
    /// The fraction of the scaled L-BFGS direction taken.
    pub step: f64,
    /// Points tried to find the step, each a run per shot.
    pub trials: usize,
    /// The largest relative change of any value (of a quality factor, the largest change of
    /// 1/Q itself).
    pub largest_change: f64,
    /// Pairs L-BFGS remembers after it.
    pub memory: usize,
    pub restarted: bool,
}

/// An inversion in progress.
pub struct Inversion {
    shots: Vec<Shot>,
    /// The model as it now stands.
    model: Model,
    /// The unknowns, their bounds and the model they are changes of.
    unknowns: Unknowns,
    limits: StepLimits,
    /// The stages, each with its misfit, and the one under way.
    stages: Vec<StageConfig>,
    stage: usize,
    /// The sources' dominant frequency, Hz: the phase misfit's scale on unfiltered traces.
    source_frequency: f64,
    /// The misfit at the start of each stage begun, as that stage measures it.
    stage_misfits: Vec<f64>,
    settings: InversionConfig,
    /// What its directions are multiplied by.
    preconditioner: Preconditioner,
    lbfgs: Lbfgs,
    /// Whether the last step L-BFGS scaled by its pairs was taken whole, at its first trial,
    /// as before any in a stage: the next such step's first trial is then a gradient run
    /// ([`Inversion::iterate`]).
    full_steps: bool,
    x: Vec<f64>,
    misfit: f64,
    g: Vec<f64>,
    /// Iterations done.
    iteration: usize,
    history: Vec<Iteration>,
    /// The most memory held at once so far, counted from the arrays
    /// ([`crate::memory::Plan::inversion_memory`] works it out beforehand).
    memory_bytes: usize,
    /// Where its runs step, and what they have cost.
    runner: Runner,
}

/// What [`Inversion::new`] refuses in an `[inversion]` section alone, for a configuration of
/// `sources` sources (each a shot), and its stages: shared with [`crate::memory::preview`], so
/// that a plan refuses an inversion where setting it up would.
pub(crate) fn check_settings(
    settings: &InversionConfig,
    sources: usize,
) -> Result<Vec<StageConfig>> {
    ensure!(!settings.parameters.is_empty(), "nothing to invert for");
    if let Some(bottom) = settings.fixed_below {
        let top = settings.fixed_above.unwrap_or(f64::NEG_INFINITY);
        ensure!(
            bottom > top,
            "fixed_below ({bottom} m) must lie below fixed_above ({top} m), or nothing is free"
        );
    }
    if let Some(r) = settings.source_taper {
        ensure!(
            r.is_finite() && r > 0.0,
            "source_taper must be a positive distance in metres, not {r}"
        );
    }
    for &p in &settings.parameters {
        let w = settings.scale.of(p);
        ensure!(
            w.is_finite() && w > 0.0,
            "[inversion.scale] {} must be positive, not {w}",
            p.name()
        );
    }
    for (i, p) in settings.parameters.iter().enumerate() {
        ensure!(
            !settings.parameters[..i].contains(p),
            "{} is listed twice",
            p.name()
        );
    }
    // One parametrisation at a time; other than vp and vs, both of its speeds and no
    // quality factor.
    let names = || {
        let names: Vec<&str> = settings.parameters.iter().map(|p| p.name()).collect();
        names.join(", ")
    };
    let mut families = settings.parameters.iter().filter_map(|p| p.family());
    if let Some(family) = families.next() {
        ensure!(
            families.all(|f| f == family),
            "[{}] mixes parametrisations: invert vp and vs, ip and is, or lambda and mu",
            names()
        );
        if family != Family::Velocities {
            let speeds = settings.parameters.iter().filter(|p| p.family().is_some());
            ensure!(
                speeds.count() == 2,
                "[{}]: {} and {} are inverted together, with rho or without it",
                names(),
                family.parameters()[0],
                family.parameters()[1]
            );
            ensure!(
                settings.parameters.iter().all(|p| p.loss().is_none()),
                "[{}]: the quality factors are inverted beside vp, vs and rho only",
                names()
            );
        }
    }
    ensure!(
        settings.initial_step > 0.0 && settings.max_step >= settings.initial_step,
        "the steps must be positive, with max_step at least initial_step"
    );
    let stages = settings.stages()?;
    for mute in settings
        .mutes
        .iter()
        .chain(stages.iter().flat_map(|s| &s.mutes))
    {
        ensure!(
            mute.shot.is_none_or(|s| s < sources),
            "a mute is for shot {}, and there are {sources} (counting from 0)",
            mute.shot.unwrap_or_default(),
        );
    }
    ensure!(
        settings.water_level > 0.0,
        "the water level must be positive"
    );
    ensure!(
        settings.hessian_probes == 0 || settings.receiver_runs == 0,
        "hessian_probes and receiver_runs exclude each other: the Gauss–Newton diagonal holds \
         the receivers' side already"
    );
    ensure!(
        settings.hessian_smoothing.is_finite() && settings.hessian_smoothing >= 0.0,
        "hessian_smoothing must be a width in metres, 0 or more"
    );
    ensure!(
        settings
            .update_smoothing
            .is_none_or(|s| s.is_finite() && s > 0.0),
        "update_smoothing must be a width in metres, more than 0"
    );
    Ok(stages)
}

impl Inversion {
    /// Sets up an inversion from a configuration with an `[inversion]` section, its own
    /// model to start from and the observed traces under `base`, as `invert` does, its runs
    /// stepping where `placement` says (a [`Compute`] alone, or a [`Placement`] with workers).
    pub fn from_config(cfg: &Config, base: &Path, placement: impl Into<Placement>) -> Result<Self> {
        let settings = cfg
            .inversion
            .clone()
            .context("the configuration has no [inversion] section")?;
        let model = Model::from_config(Simulation::grid(cfg)?, &cfg.model, base)?;
        let dir = base.join(&settings.observed);
        let observed = (0..cfg.sources.len())
            .map(|s| {
                // run --shots writes shot-NNN/ even for one source; a plain run doesn't.
                let shot = dir.join(shot_dir(s));
                let shot = if shot.is_dir() || cfg.sources.len() > 1 {
                    shot
                } else {
                    dir.clone()
                };
                Observed::load(cfg, &shot)
            })
            .collect::<Result<Vec<_>>>()?;
        Self::new(cfg, model, observed, &settings, placement)
    }

    /// Sets up an inversion of `start` against `observed` traces, one set per source of `cfg`
    /// (each source a shot), its runs stepping where `placement` says (a [`Compute`] alone,
    /// or a [`Placement`] with workers).
    pub fn new(
        cfg: &Config,
        start: Model,
        observed: Vec<Observed>,
        settings: &InversionConfig,
        placement: impl Into<Placement>,
    ) -> Result<Self> {
        let clock = speed::clock();
        let Placement { compute, others } = placement.into();
        // Open the device once first, so that a machine without one fails before the work.
        let device = match compute {
            Compute::Cpu => None,
            #[cfg(unix)]
            Compute::Device(open) => Some(open()?.name()),
        };
        ensure!(
            observed.len() == cfg.sources.len(),
            "{} sets of observed traces for {} sources",
            observed.len(),
            cfg.sources.len()
        );
        let stages = check_settings(settings, cfg.sources.len())?;
        // A model that attenuates: its gradients replay checkpoints, on the CPU and on a
        // device, as a step there can't be taken back.
        if start.loss.is_some() && settings.reconstruct == Some(true) {
            return Err(crate::attenuation::not_rebuilt());
        }
        let start = if let Some(q) = settings.parameters.iter().find(|p| p.loss().is_some()) {
            ensure!(
                start.loss.is_some(),
                "{} is to be inverted for, and the model doesn't attenuate: give it qp or qs \
                 to start from",
                q.name()
            );
            onto_the_edge(start)
        } else {
            start
        };

        let (fixed, first) = fixed_operator(cfg, &start)?;
        let dt = first.solver.dt();
        let source_frequency = Measure::source_frequency(cfg)?;
        let measure = Measure::of(&stages[0], settings, source_frequency);
        let shots = set_up_shots(&fixed, &start, observed, &measure, settings.uses_onsets())?;
        // Every stage's filter must suit the traces before the first one starts.
        for stage in &stages[1..] {
            shots[0].measured(Measure::of(stage, settings, source_frequency))?;
        }

        let free = free_nodes(settings, &start, &first.solver)?;

        // Bounds; vp also below what the time step allows with this operator (with a margin
        // for rounding). Where the model attenuates the scheme steps waves of infinite
        // frequency, a little faster than the model's vp, and the bound is as much lower: by
        // the most the model stiffens the scheme's medium, with the quality factors as they
        // are or, where they are unknowns, as small as their bounds admit.
        let mechanisms = first.solver.relaxation().map(|r| &r.mechanisms);
        let mut most_loss = [None; 2];
        for (p, _) in &free {
            if let Some(which) = p.loss() {
                most_loss[which] = Some(loss_range(settings, &start, *p)?[1]);
            }
        }
        let vp_limit = 0.999 * stable_dt(&start.grid, 1.0, first.solver.stencil())
            / dt
            / start.stiffening_up_to(mechanisms, most_loss);
        if most_loss.iter().any(Option::is_some) {
            let fastest = start.vp_range()[1];
            ensure!(
                fastest <= vp_limit * (1.0 + 2e-3),
                "with quality factors as small as their bounds admit, the time step allows vp \
                 up to {vp_limit:.0} m/s and the model has {fastest:.0}: raise the smallest Q \
                 of qp_range or qs_range, or lower the Courant number"
            );
        }
        let cell_updates = first.solver.grid().interior_len() as u64 * first.steps as u64;
        let (order, points, kernels) = (first.info.order, first.info.points, first.info.kernels);
        let subnormals = first.info.subnormals;
        // Its memory would only add to the first gradient run's.
        drop(first);
        let bounds = bounds(settings, &start, &free, vp_limit)?;

        let unknowns = Unknowns {
            start,
            family: settings
                .parameters
                .iter()
                .find_map(|p| p.family())
                .unwrap_or(Family::Velocities),
            free,
            bounds,
        };
        let n = unknowns.len();
        let strategy = Runner::strategy(settings, &unknowns.start, device.as_deref(), &others);
        let lbfgs = match settings.update_smoothing {
            None => Lbfgs::new(settings.memory),
            Some(sigma) => Lbfgs::new(settings.memory).smoothing(Smoothing::new(
                &unknowns.start.grid,
                unknowns
                    .parts()
                    .map(|(_, nodes, _)| nodes.to_vec())
                    .collect(),
                sigma,
            )),
        };
        let mut inversion = Self {
            shots,
            model: unknowns.start.clone(),
            unknowns,
            limits: StepLimits {
                initial: settings.initial_step,
                max: settings.max_step,
            },
            stages,
            stage: 0,
            source_frequency,
            stage_misfits: Vec::new(),
            settings: settings.clone(),
            preconditioner: Preconditioner::new(settings),
            lbfgs,
            full_steps: true,
            x: vec![0.0; n],
            misfit: 0.0,
            g: vec![0.0; n],
            iteration: 0,
            history: Vec::new(),
            memory_bytes: 0,
            runner: Runner {
                compute,
                device,
                others,
                generation: AtomicU64::new(0),
                pace: Pace::default(),
                strategy,
                work: Mutex::new(Work::default()),
                setup_seconds: None,
                cell_updates,
                order,
                points,
                kernels,
                subnormals,
            },
        };
        inversion.runner.setup_seconds = speed::since(clock);
        inversion.start_stage()?;
        Ok(inversion)
    }

    /// The shots, one per source.
    pub fn shots(&self) -> &[Shot] {
        &self.shots
    }

    /// The model as it now stands.
    pub fn model(&self) -> &Model {
        &self.model
    }

    /// The misfit at the start of each stage begun, as that stage measures it.
    pub fn stage_misfits(&self) -> &[f64] {
        &self.stage_misfits
    }

    /// Iterations done.
    pub fn iteration(&self) -> usize {
        self.iteration
    }

    /// Each iteration's record.
    pub fn history(&self) -> &[Iteration] {
        &self.history
    }

    /// The most memory held at once so far, counted from the arrays
    /// ([`crate::memory::Plan::inversion_memory`] works it out beforehand).
    pub fn memory_bytes(&self) -> usize {
        self.memory_bytes
    }

    /// The device the runs step on, if not the CPU: its name.
    pub fn device(&self) -> Option<&str> {
        self.runner.device.as_deref()
    }

    /// The stages, each with its misfit.
    pub fn stages(&self) -> &[StageConfig] {
        &self.stages
    }

    /// The stage under way, counted from 0.
    pub fn stage(&self) -> usize {
        self.stage
    }

    /// Starts stage `s` from the model as it stands: each shot's misfit as the stage measures
    /// it, and L-BFGS afresh, since the pairs it learnt describe another misfit.
    pub fn begin_stage(&mut self, s: usize) -> Result<()> {
        ensure!(
            s < self.stages.len(),
            "there is no stage {s}; the inversion has {}",
            self.stages.len()
        );
        let measure = Measure::of(&self.stages[s], &self.settings, self.source_frequency);
        for shot in &mut self.shots {
            shot.misfit = shot.measured(measure.clone())?;
        }
        self.stage = s;
        self.lbfgs.clear();
        self.start_stage()
    }

    /// The misfit, gradient and preconditioner the stage under way starts from, at the model
    /// as it stands.
    fn start_stage(&mut self) -> Result<()> {
        let s = self.stage;
        self.illuminate_from_receivers(s as u64)?;
        self.estimate_hessian_diagonal(s as u64)?;
        let e = self.evaluate(&self.model)?;
        self.memory_bytes = self.memory_bytes.max(e.memory_bytes);
        ensure!(
            e.misfit.is_finite(),
            "the misfit isn't finite at the start of stage {s}"
        );
        self.misfit = e.misfit;
        self.g = e.gradient;
        self.precondition(&e.illumination);
        self.stage_misfits.push(e.misfit);
        // None of this stage's steps has been shortened yet.
        self.full_steps = true;
        Ok(())
    }

    /// The misfit of the model as it now stands.
    pub fn misfit(&self) -> f64 {
        self.misfit
    }

    /// The gradient of the misfit with respect to `p`'s relative change, m₀ ∂χ/∂m, at every
    /// interior node (for a quality factor with respect to 1/Q itself): zero where `p` may
    /// not change, None if it isn't inverted.
    pub fn gradient_of(&self, p: Parameter) -> Option<Vec<f32>> {
        let (_, nodes, range) = self.unknowns.parts().find(|(q, ..)| *q == p)?;
        let mut g = vec![0.0; self.model.grid.interior_len()];
        for (&n, of) in nodes.iter().zip(&self.g[range]) {
            g[n] = *of as f32;
        }
        Some(g)
    }

    /// Unknowns: the inverted parameters at their free nodes.
    pub fn unknowns(&self) -> usize {
        self.x.len()
    }

    /// The inverted parameters and, for each, the nodes (interior indices) it may change at:
    /// the unknowns, in their order.
    pub fn free(&self) -> &[(Parameter, Vec<usize>)] {
        &self.unknowns.free
    }

    /// The model the unknowns `x` describe, within the bounds.
    pub fn model_at(&self, x: &[f64]) -> Model {
        self.unknowns.model_at(&self.model, x)
    }

    /// Bytes the inversion's own arrays hold: the observed traces and their onsets, the model
    /// as it stands and the start, the free nodes, the unknowns, their gradient, the
    /// preconditioner and L-BFGS's pairs.
    fn memory_held(&self) -> usize {
        let observed: usize = self
            .shots
            .iter()
            .flat_map(|s| {
                s.observed
                    .iter()
                    .map(Vec::len)
                    .chain(s.onsets.as_ref().map(|o| o.len()))
            })
            .sum();
        let misfits: usize = self.shots.iter().map(|s| s.misfit.memory_bytes()).sum();
        4 * observed
            + misfits
            + self.preconditioner.memory_bytes()
            + self.model.memory_bytes()
            + self.unknowns.memory_bytes()
            + 8 * (self.x.len() + self.g.len())
            + self.lbfgs.memory_bytes()
    }

    /// One iteration, or None if no step along the L-BFGS direction (or, after a restart,
    /// down the gradient) lowers the misfit.
    ///
    /// A trial of the search is a forward run per shot, and the gradient at the step taken a
    /// gradient run per shot, whose forward part is the trial's run again. A step L-BFGS
    /// scales by its pairs is mostly taken whole, so its first trial is a gradient run at
    /// once: taken, it is the iteration's gradient, and the trial's runs are saved, a forward
    /// run in the five or six a gradient run costs ([`speed::gradient_runs`]); shortened, the
    /// gradient run's way back was for nothing, so the searches after it start with a forward
    /// run again until such a step is taken whole. A stage's first step, the gradient scaled
    /// to `initial_step`, is a guess, tried with a forward run. The misfits, steps and models
    /// are the same bits either way, a gradient run's misfit being its forward run's.
    pub fn iterate(&mut self) -> Result<Option<Iteration>> {
        let mut lbfgs = std::mem::take(&mut self.lbfgs);
        // Whether L-BFGS scales this step by its pairs, and whether its first trial is then
        // a gradient run.
        let scaled = !lbfgs.is_empty();
        let eager = scaled && self.full_steps;
        // What an eager first trial holds besides the inversion, whose L-BFGS pairs are out
        // of it for the search; the trial's model and gradient while its step may be taken;
        // and the most memory that run held.
        let searching = lbfgs.memory_bytes() + search_bytes(self.x.len());
        let mut first: Option<(Model, Evaluation)> = None;
        let mut peak = 0;
        let mut tried = 0;
        let step = {
            let this = &*self;
            line_search(
                &mut lbfgs,
                &this.x,
                this.misfit,
                &this.g,
                this.preconditioner.values.as_deref(),
                this.limits,
                |t| this.unknowns.project(&this.model, t),
                |t| {
                    tried += 1;
                    // A trial that wasn't taken: nothing of it is held through another's run.
                    first = None;
                    let model = this.unknowns.model_at(&this.model, t);
                    if tried == 1 && eager {
                        let extra = searching + model.memory_bytes();
                        // A gradient run that fails is left to the forward run to speak
                        // for, as a search without it would have.
                        if let Ok(e) = this.evaluate_holding(&model, extra) {
                            let misfit = e.misfit;
                            peak = e.memory_bytes;
                            first = Some((model, e));
                            return Ok(misfit);
                        }
                    }
                    this.misfit_of(&model)
                },
            )
        };
        self.lbfgs = lbfgs;
        self.memory_bytes = self.memory_bytes.max(peak);
        let Some(step) = step? else {
            return Ok(None);
        };
        let (model, evaluation) = match first {
            // The step is the first trial, whose gradient is made.
            Some(taken) if step.trials == 1 => taken,
            _ => {
                let model = self.unknowns.model_at(&self.model, &step.x);
                // Besides the inversion: the step and the model it leads to.
                let extra = 8 * step.x.len() + model.memory_bytes();
                let evaluation = self.evaluate_holding(&model, extra)?;
                (model, evaluation)
            }
        };
        // A search that dropped the pairs took a guess's step, which says nothing of theirs.
        let whole = (scaled && !step.restarted).then_some(step.trials == 1);
        let it = self.take(step, model, evaluation, true)?;
        if let Some(whole) = whole {
            self.full_steps = whole;
        }
        Ok(Some(it))
    }

    /// Moves to `step`, `model` its model and `evaluation` its misfit and gradient there, and
    /// records the iteration. `remember`: whether L-BFGS learns from the change.
    fn take(
        &mut self,
        step: Step,
        model: Model,
        evaluation: Evaluation,
        remember: bool,
    ) -> Result<Iteration> {
        let Evaluation {
            misfit,
            gradient,
            illumination,
            memory_bytes,
        } = evaluation;
        self.memory_bytes = self.memory_bytes.max(memory_bytes);
        ensure!(
            misfit.is_finite(),
            "the misfit isn't finite after iteration {}",
            self.iteration + 1
        );
        let largest_change = self.unknowns.largest_change(&self.x, &step.x);
        if remember {
            let s: Vec<f64> = step.x.iter().zip(&self.x).map(|(a, b)| a - b).collect();
            let y: Vec<f64> = gradient.iter().zip(&self.g).map(|(a, b)| a - b).collect();
            self.lbfgs.update(s, y);
        }
        self.precondition(&illumination);
        self.x = step.x;
        self.g = gradient;
        self.misfit = misfit;
        self.model = model;
        self.iteration += 1;
        let it = Iteration {
            iteration: self.iteration,
            stage: self.stage,
            misfit,
            step: step.length,
            trials: step.trials,
            largest_change,
            memory: self.lbfgs.len(),
            restarted: step.restarted,
        };
        self.history.push(it.clone());
        Ok(it)
    }

    /// One truncated Newton iteration in place of L-BFGS's: the direction from
    /// [`truncated_cg`] on `curvature`'s Hessian products at the model as it stands (at most
    /// `max_products`, to a relative residual of `tolerance`), preconditioned as L-BFGS's,
    /// scaled so that no value changes by more than `max_step`; Armijo backtracking along it
    /// from the whole step; then the gradient at the accepted model. L-BFGS's memory is left
    /// alone. None if no step lowers the misfit, with the inner solve.
    pub fn newton_iterate(
        &mut self,
        curvature: Curvature,
        max_products: usize,
        tolerance: f64,
    ) -> Result<(Option<Iteration>, Inner)> {
        let project = |t: &mut [f64]| self.unknowns.project(&self.model, t);
        let Some(pinned) = pinned_unknowns(&self.x, &self.g, project) else {
            let inner = truncated_cg(&self.g, &[], None, 0, tolerance, |_| unreachable!())?;
            return Ok((None, inner));
        };
        let model = self.model.clone();
        let inner = truncated_cg(
            &self.g,
            &pinned,
            self.preconditioner.values.as_deref(),
            max_products,
            tolerance,
            |v| match curvature {
                Curvature::GaussNewton => self.gauss_newton_product(&model, v),
                Curvature::Full => self.hessian_product(&model, v),
            },
        )?;
        let mut d = inner.direction.clone();
        let largest = d.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        if largest == 0.0 || dot(&self.g, &d) >= 0.0 {
            return Ok((None, inner));
        }
        if largest > self.limits.max {
            let scale = self.limits.max / largest;
            d.iter_mut().for_each(|v| *v *= scale);
        }
        let mut tries = Tries::default();
        let found = {
            let this = &*self;
            armijo(
                &this.x,
                this.misfit,
                &this.g,
                &d,
                |t| this.unknowns.project(&this.model, t),
                |t| this.misfit_of(&this.unknowns.model_at(&this.model, t)),
                &mut tries,
            )
        };
        let Some((x, value, length)) = found else {
            return match tries.last_error {
                Some(e) if tries.errors == tries.trials => Err(e),
                _ => Ok((None, inner)),
            };
        };
        let model = self.unknowns.model_at(&self.model, &x);
        let extra = 8 * x.len() + model.memory_bytes();
        let evaluation = self.evaluate_holding(&model, extra)?;
        let step = Step {
            x,
            value,
            length,
            trials: tries.trials,
            restarted: false,
        };
        let it = self.take(step, model, evaluation, false)?;
        Ok((Some(it), inner))
    }

    /// Holds the model fixed at every node `keep` turns down, besides those `fixed_above` and
    /// `fixed_below` hold: for a study whose free region isn't a range of depths. Then the
    /// gradient and preconditioner afresh for the unknowns left (one gradient run per shot),
    /// and L-BFGS's memory dropped. The model must not have moved from the start.
    pub fn hold(&mut self, keep: impl Fn(usize) -> bool) -> Result<()> {
        ensure!(
            self.iteration == 0,
            "the free nodes change only before the first iteration"
        );
        let mut mask = Vec::with_capacity(self.x.len());
        for (_, nodes) in &mut self.unknowns.free {
            mask.extend(nodes.iter().map(|&n| keep(n)));
            nodes.retain(|&n| keep(n));
        }
        let mut kept = mask.iter();
        self.x.retain(|_| *kept.next().unwrap());
        if let Some(h) = &mut self.preconditioner.hessian_diagonal {
            let mut kept = mask.iter();
            h.retain(|_| *kept.next().unwrap());
        }
        self.lbfgs.clear();
        let e = self.evaluate(&self.model)?;
        self.memory_bytes = self.memory_bytes.max(e.memory_bytes);
        self.misfit = e.misfit;
        self.g = e.gradient;
        self.precondition(&e.illumination);
        Ok(())
    }

    /// The gradient with respect to the unknowns at the model as it stands.
    pub fn gradient(&self) -> &[f64] {
        &self.g
    }

    /// The diagonal preconditioner the directions are multiplied by, if any.
    pub fn preconditioner(&self) -> Option<&[f64]> {
        self.preconditioner.values.as_deref()
    }

    /// What `invert` writes after each iteration, into `out`: the model as it stands
    /// ([`Model::write`]) and `inversion.json`, with the settings, every stage begun and the
    /// misfit it started from, every iteration, the most memory held so far, why the
    /// inversion stopped early (`stopped`), if it did, and how fast its runs went so far
    /// ([`Inversion::speed`]).
    pub fn write_outputs(&self, out: &Path, stopped: Option<&str>) -> Result<()> {
        std::fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
        self.model.write(out)?;
        let stages: Vec<serde_json::Value> = self
            .stages
            .iter()
            .zip(&self.stage_misfits)
            .map(|(stage, misfit)| {
                serde_json::json!({
                    "max_frequency": stage.max_frequency,
                    "misfit": stage.misfit,
                    "iterations": stage.iterations,
                    "starting_misfit": misfit,
                })
            })
            .collect();
        let mut summary = serde_json::json!({
            "settings": self.settings,
            "unknowns": self.unknowns(),
            "starting_misfit": self.stage_misfits[0],
            "stages": stages,
            "iterations": self.history,
            "memory_bytes": self.memory_bytes,
            "device": self.runner.device,
            "stopped": stopped,
            "points": self.runner.points,
            "order": self.runner.order,
            "kernels": self.runner.kernels,
            "setup_seconds": self.runner.setup_seconds,
        });
        if !self.runner.subnormals.kept() {
            summary["subnormals"] = serde_json::json!(self.runner.subnormals);
        }
        if let Some(speed) = self.speed() {
            speed::merge(&mut summary, &speed);
        }
        std::fs::write(
            out.join("inversion.json"),
            serde_json::to_string_pretty(&summary)? + "\n",
        )?;
        Ok(())
    }
}

/// The run `cfg` describes with its operator, time step and layers held at the starting
/// model `start`'s, and that run set up on `start`.
fn fixed_operator(cfg: &Config, start: &Model) -> Result<(Config, Simulation)> {
    // Optimised coefficients follow the model's slowest wave unless pinned; pin them where
    // the start puts them (the band is capped at 0.9π, which 2/0.9 points per wavelength gives).
    let mut fixed = cfg.clone();
    if cfg.scheme.coefficients == Coefficients::Optimised && cfg.scheme.optimised_for.is_none() {
        let unpinned = Simulation::with_model(cfg, start.clone())?;
        fixed.scheme.optimised_for = Some(unpinned.info.points_per_wavelength.max(2.0 / 0.9));
    }
    // Where the model attenuates, the mechanisms too: left to each shot they would follow
    // its own wavelet, and with them what the model's speeds mean.
    if start.loss.is_some() {
        fixed.pin_attenuation()?;
    }
    let first = Simulation::with_model(&fixed, start.clone())?;
    let dt = first.solver.dt();
    fixed.time.dt = Some(dt);
    fixed.time.courant = None;
    // The fastest wave the scheme steps: the model's, or where it attenuates that of infinite
    // frequency, as a run of the start damps its layers.
    let mechanisms = first.solver.relaxation().map(|r| &r.mechanisms);
    fixed.boundary.pml_vp_max = Some(
        cfg.boundary
            .pml_vp_max
            .unwrap_or_else(|| start.fastest(mechanisms)),
    );
    Ok((fixed, first))
}

/// Each shot of the run `fixed` on the starting model `start`, against its `observed` traces
/// as `measure` measures the misfit, holding their onsets if a mute begins at them
/// (`onsets`).
fn set_up_shots(
    fixed: &Config,
    start: &Model,
    observed: Vec<Observed>,
    measure: &Measure,
    onsets: bool,
) -> Result<Vec<Shot>> {
    let mut shots = Vec::with_capacity(observed.len());
    for (s, observed) in observed.into_iter().enumerate() {
        let config = fixed.shot(s)?;
        let sim = Simulation::with_model(&config, start.clone())?;
        let r = &sim.receivers;
        observed.check(&sim).with_context(|| format!("shot {s}"))?;
        let held = if onsets {
            let held = observed.onsets.with_context(|| {
                format!(
                    "shot {s}: a mute begins at the traces' onsets, but the observed traces \
                     bring none (onset.npy)"
                )
            })?;
            Some(Arc::new(held))
        } else {
            None
        };
        let observed = Arc::new(observed.traces);
        let (components, samples) = (r.components.clone(), r.samples);
        let interval = sim.info.sample_interval;
        let misfit = shot_misfit(
            measure.clone(),
            s,
            &config,
            &observed,
            held.as_ref(),
            &components,
            samples,
            interval,
        )
        .with_context(|| format!("shot {s}"))?;
        shots.push(Shot {
            index: s,
            config,
            observed,
            onsets: held,
            misfit,
            components,
            samples,
            interval,
        });
    }
    Ok(shots)
}

/// The misfit `measure` sets up for shot `shot`, run as `config` says, with the receivers'
/// offsets from its source and the mutes as that shot applies them, if it mutes, and their
/// `onsets` if it holds them.
#[allow(clippy::too_many_arguments)]
fn shot_misfit(
    mut measure: Measure,
    shot: usize,
    config: &Config,
    observed: &Arc<Vec<Vec<f32>>>,
    onsets: Option<&Arc<Vec<f32>>>,
    components: &[crate::receiver::Component],
    samples: usize,
    interval: f64,
) -> Result<Misfit> {
    let offsets = if !measure.weighs_offsets() {
        Vec::new()
    } else {
        measure.mutes = crate::misfit::for_shot(&measure.mutes, shot);
        crate::misfit::offsets(config)?
    };
    Misfit::with_onsets(
        measure, observed, components, samples, interval, &offsets, onsets,
    )
}

/// One shot's observed traces, in the layout of [`crate::receiver::Receivers::traces`], with
/// what is known of how they were recorded.
#[derive(Clone, Debug, Default)]
pub struct Observed {
    pub traces: Vec<Vec<f32>>,
    /// Each component's array shape, (receivers, samples), if it came from a file.
    pub shapes: Option<Vec<Vec<usize>>>,
    /// The sample times, if known (`time.npy`).
    pub times: Option<Vec<f32>>,
    /// Each receiver's onset, s from the run's start, if picked (`onset.npy`): where a mute
    /// that begins at the onsets draws its line.
    pub onsets: Option<Vec<f32>>,
}

impl From<Vec<Vec<f32>>> for Observed {
    fn from(traces: Vec<Vec<f32>>) -> Self {
        Self {
            traces,
            ..Self::default()
        }
    }
}

impl Observed {
    /// The traces `run` wrote into `dir`: `<component>.npy` for every component the
    /// configuration records, and `time.npy` and `onset.npy` if they are there.
    pub fn load(cfg: &Config, dir: &Path) -> Result<Self> {
        let mut traces = Vec::new();
        let mut shapes = Vec::new();
        for c in &cfg.receivers.components {
            let path = dir.join(format!("{}.npy", c.name()));
            let (shape, data) =
                npy::read(&path).with_context(|| format!("reading {}", path.display()))?;
            traces.push(data);
            shapes.push(shape);
        }
        let time = dir.join("time.npy");
        let times = if time.is_file() {
            Some(npy::read(&time)?.1)
        } else {
            None
        };
        let onset = dir.join("onset.npy");
        let onsets = if onset.is_file() {
            let (shape, onsets) =
                npy::read(&onset).with_context(|| format!("reading {}", onset.display()))?;
            ensure!(
                shape.len() == 1,
                "{} has shape {shape:?}, not (receivers,)",
                onset.display()
            );
            Some(onsets)
        } else {
            None
        };
        Ok(Self {
            traces,
            shapes: Some(shapes),
            times,
            onsets,
        })
    }

    /// Fails unless these traces fit `sim`'s receivers: every component, each (receivers,
    /// samples), sampled at the same times.
    pub fn check(&self, sim: &Simulation) -> Result<()> {
        let r = &sim.receivers;
        let want = [r.points.len(), r.samples];
        let hint = "observed and synthetic traces must share their sampling: give both runs \
                    the same [time] dt and record_every";
        ensure!(
            self.traces.len() == r.components.len(),
            "{} observed components for the {} recorded",
            self.traces.len(),
            r.components.len()
        );
        for (c, t) in r.components.iter().zip(&self.traces) {
            ensure!(
                t.len() == want[0] * want[1],
                "{} holds {} values for {} receivers × {} samples; {hint}",
                c.name(),
                t.len(),
                want[0],
                want[1]
            );
        }
        if let Some(shapes) = &self.shapes {
            for (c, shape) in r.components.iter().zip(shapes) {
                ensure!(
                    shape[..] == want[..],
                    "{}.npy has shape {shape:?}, not (receivers, samples) = {want:?}",
                    c.name()
                );
            }
        }
        if let Some(times) = &self.times {
            let synthetic = sim.sample_times();
            let off = times.len() != synthetic.len()
                || times.iter().zip(&synthetic).any(|(&a, &b)| {
                    (a as f64 - b).abs() > 1e-6 * sim.info.duration.max(1.0) + 1e-5 * b.abs()
                });
            ensure!(
                !off,
                "the observed traces are sampled at other times; {hint}"
            );
        }
        if let Some(onsets) = &self.onsets {
            ensure!(
                onsets.len() == want[0],
                "onset.npy holds {} onsets for {} receivers",
                onsets.len(),
                want[0]
            );
        }
        Ok(())
    }
}
