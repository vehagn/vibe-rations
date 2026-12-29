//! Inverting Marmousi2's elastic data (`examples/marmousi2/central.toml` from its start
//! smoothed over 250 m, against `central-true.toml`'s five shots): where the misfit lies, and
//! how the misfits, stages and preconditioners on main fare. `just marmousi2-study <name>`,
//! after `just marmousi2`. The research log records the results.
//!
//! Not part of the regular suite, except `the_split_adds_up`, which checks the splitting on a
//! small survey.
//!
//! - `misfit_by_arrival`: the start's balanced L2 misfit split by arrival time (before and
//!   after lines t = |Δx|/v + t₀), by component and by offset, and its gradient split at one
//!   of the lines: each part's norm and its cosine with the true update by depth band.
//! - `misfit_by_mute`: what the mutes of the muted and down-weighted variants keep of that
//!   misfit and of its gradient, by component, by depth band.
//! - `l2_checkpointed`: `l2` with the forward wavefields replayed from checkpoints instead
//!   of rebuilt backwards (the default since 2026-11-24; before, this was `l2_rebuilt`, the
//!   other way round), and how far its model lies from `l2`'s.
//! - `mute_lines`, `west_l2`, `west_muted_l2`, `west_stages_muted_after_the_first`,
//!   `west_misfit_by_mute`: the western 6 km (`Case::part`), held out from the choices made
//!   on the central part, with the slow waves' mute worked out from its own start
//!   (`slow_waves_mute`).
//! - `phase_check`: whether the start predicts the slow waves within half a cycle, from the
//!   data: the phase of the observed traces against the start's after the slow waves' line,
//!   unwrapped along offset shot by shot and side by side, at the stages' frequencies, next
//!   to what the truth predicts. `central_phase_checked_l2`, `west_phase_checked_l2`,
//!   `central_phase_checked_stages`, `west_phase_checked_stages`: inversions muting the slow
//!   waves only beyond the offsets it passes (`phase_mutes`).
//! - The 2026-11-26 plan: `seafloor_speeds_by_start` and `slowness_phase_check` (Gate A: the
//!   start smoothed through its slownesses, `Case::part_from(part, "slowness", …)`, under the
//!   seafloor and against the data); `slowness_l2`, `slowness_phase_checked_l2`,
//!   `slowness_muted_l2` and the west's `west_slowness_l2`, `west_slowness_phase_checked_l2`
//!   (inversions from it); `central_split_by_check` (what the check's mutes keep of the
//!   gradient, split by side, offset and line); `hard_l2`, `west_hard_l2`, `hard_muted_l2`
//!   (the hard-seabed control: Poisson's ratio capped at 0.25, the parts `central-hard` and
//!   `west-hard`); `shallow_first_l2`, `west_shallow_first_l2`, `slowness_shallow_first_l2`
//!   (layer stripping: the 250 m under the seafloor first, then everything).
//! - `true_top_l2`, `west_true_top_l2`, `thin_true_top_l2`, `west_thin_true_top_l2`,
//!   `true_top_phase_check`: the true-seabed-top control (after Aaker et al. 2020): L2 from
//!   the smooth start with the truth put back under the seafloor (`with_true_top`), which
//!   says how much of the centre's wrong-way vs update comes from the start's error there;
//!   `fixed_true_top_l2`, `west_fixed_true_top_l2`: the same with the true top held fixed.
//! - `whole_by_region`: the whole-section inversion's result (`examples/marmousi2/whole.toml`)
//!   in 1 km windows along x, next to how far its start's seafloor vs is from the truth's.
//! - `long_offset_by_region`: the long-offset survey's inversions
//!   (`examples/marmousi2/long-offset*.toml`, run by `invert`: every offset to 16 km, the first
//!   4.5 km, beyond 4.5 km, from a 7 s record, and the remedies for cycle skipping from both
//!   starts) by depth band in the section's three parts.
//! - `long_offset_2d`: the same inversions cut to 2D (`LONG_OFFSET_2D` names them), on the
//!   CPU in this process or on a card (`LONG_OFFSET_2D_DEVICE=cuda`, for this and the two
//!   below), about a seventieth of the cost: to screen remedies before running them in 3D,
//!   once 2D ranks the ones already run as 3D did.
//! - `long_offset_2d_ladder`: Petrov & Newman's (2017) recipe for long offsets in 2D: an
//!   offset ladder with time damping from the first breaks, on their vs-floored model and on
//!   ours, and their failure (every offset at once) as a control.
//! - `long_offset_2d_curvature`: what the Hessian says of each offset group's data at a
//!   start, in 2D: the full and Gauss–Newton curvature down the gradient and towards the
//!   truth, whether it flags the groups a cycle off.
//! - `long_offset_2d_admitted`: offset continuation driven by the data, in 2D: each L2 stage
//!   keeps the traces whose first arrival lies within a quarter period.
//! - `tomography_start`: a start for the long-offset survey from first-arrival traveltime
//!   tomography on the 1 km start (`marmousi2_study/tomography.rs`), for
//!   `long-offset-1km-tomo.toml`.
//! - `l2`, `frequency_stages`, `time_shifts_then_l2`, `phase_then_l2`,
//!   `stages_with_receivers_side`, and `muted_l2`, `muted_stages`, `down_weighted_l2` and
//!   `down_weighted_stages` with the seafloor's slow waves muted or down-weighted: inversions
//!   from the same start, reporting after each stage the balanced L2 misfit of all the data (one scale
//!   for every variant, relative to the start's), and by depth band the error ratio
//!   ‖m - m_true‖ / ‖m₀ - m_true‖ and the cosine of the update m - m₀ with the true one.

use std::path::{Path, PathBuf};
use std::time::Instant;

use vibe_rations::config::{Config, MuteConfig, StageConfig, WaveletConfig};
use vibe_rations::gradient::{Strategy, balancing_weights, gradient_with, l2_misfit};
use vibe_rations::inversion::{Compute, Inversion, Observed};
use vibe_rations::misfit::{mute_weight, offsets};
use vibe_rations::model::Model;
use vibe_rations::receiver::Receivers;
use vibe_rations::simulation::Simulation;

#[path = "marmousi2_study/tomography.rs"]
mod tomography;

/// A survey to study: the start (with `[inversion]`) and the truth, their files under `base`.
struct Case {
    start: Config,
    truth: Config,
    base: PathBuf,
    /// Depth bands (m) to report by, below the fixed part.
    bands: Vec<[f64; 2]>,
}

impl Case {
    /// `examples/marmousi2/central.toml` and `central-true.toml`, the start's `[inversion]`
    /// as `variant` makes it (`central_text`).
    fn central(variant: Variant) -> Case {
        Case::part("central", variant)
    }

    /// [`Case::central`] on another 6 km of the section, whose model files `convert.sh` makes
    /// as `25m-<part>` and `25m-<part>-smooth`: the same survey, start and numerics, another
    /// model below the same seafloor (`west`, x = 0–6 km, is held out from the choices made
    /// on the central part).
    fn part(part: &str, variant: Variant) -> Case {
        Case::part_from(part, "smooth", variant)
    }

    /// [`Case::part`] from another start, `25m-<part>-<start>` (`smooth`: the speeds smoothed
    /// over 250 m; `slowness`: the slownesses). The hard-seabed parts, Poisson's ratio capped
    /// at 0.25, are the parts `central-hard` and `west-hard`.
    fn part_from(part: &str, start: &str, variant: Variant) -> Case {
        Case::part_with(part, &format!("25m-{part}-{start}"), variant)
    }

    /// [`Case::part`] with the start's vp and vs read from `dir`, relative to
    /// `examples/marmousi2`: a start's directory, or another inversion's result
    /// (`../../out/marmousi2/study/<name>/stage-<s>`).
    fn part_with(part: &str, dir: &str, variant: Variant) -> Case {
        let base = PathBuf::from("examples/marmousi2");
        let on_part = |text: String| text.replace("25m-central", &format!("25m-{part}"));
        let start_text = on_part(central_text(variant))
            .replace(&format!("25m-{part}-smooth/"), &format!("{dir}/"));
        let truth = on_part(std::fs::read_to_string(base.join("central-true.toml")).unwrap());
        for dir in [format!("25m-{part}"), dir.to_string()] {
            let missing = base.join(dir).join("vp.npy");
            assert!(
                missing.is_file(),
                "{} is missing: run `just marmousi2` first",
                missing.display()
            );
        }
        let start = start_text;
        Case {
            start: Config::from_toml(&start).unwrap(),
            truth: Config::from_toml(&truth).unwrap(),
            base,
            bands: vec![
                [500.0, 750.0],
                [750.0, 1000.0],
                [1000.0, 1500.0],
                [1500.0, 2500.0],
                [2500.0, 3125.0],
            ],
        }
    }

    fn model(&self, cfg: &Config) -> Model {
        Model::from_config(Simulation::grid(cfg).unwrap(), &cfg.model, &self.base).unwrap()
    }

    /// The nodes an inversion of the start may change: outside the absorbing layers and not
    /// above `fixed_above` (the same for vp and vs where the start is solid, as here), within
    /// `ACROSS` nodes of the receivers' plane.
    fn free(&self, start: &Model) -> Vec<usize> {
        let g = start.grid;
        let [nx, ny, nz] = g.n;
        let w = self.start.boundary.pml_width;
        let top = if self.start.boundary.free_surface {
            0
        } else {
            w
        };
        let fixed = self
            .start
            .inversion
            .as_ref()
            .and_then(|i| i.fixed_above)
            .unwrap_or(f64::NEG_INFINITY);
        let line = g
            .nearest_node(self.start.receivers.positions().unwrap()[0])
            .unwrap()[1];
        // A 2D grid has no layers across y: its one plane is the receivers'.
        let across = if g.is_2d() { 0..1 } else { w..ny - w };
        let mut nodes = Vec::new();
        for k in top..nz - w {
            if (k as f64) * g.h[2] < fixed {
                continue;
            }
            for j in across.clone().filter(|j| j.abs_diff(line) <= ACROSS) {
                for i in w..nx - w {
                    let n = g.interior_idx(i, j, k);
                    if start.vs[n] > 0.0 {
                        nodes.push(n);
                    }
                }
            }
        }
        nodes
    }

    /// The free nodes in each depth band.
    fn banded(&self, start: &Model) -> Vec<Vec<usize>> {
        let g = start.grid;
        let free = self.free(start);
        self.bands
            .iter()
            .map(|&[top, bottom]| {
                free.iter()
                    .copied()
                    .filter(|&n| {
                        let z = (n / (g.n[0] * g.n[1])) as f64 * g.h[2];
                        z >= top && z < bottom
                    })
                    .collect()
            })
            .collect()
    }

    /// The truth's traces of every shot, as observed data.
    fn record(&self) -> Vec<Observed> {
        (0..self.truth.sources.len())
            .map(|s| {
                let mut sim = Simulation::new(&self.truth.shot(s).unwrap(), &self.base).unwrap();
                sim.run(None, false).unwrap();
                sim.receivers.traces.into()
            })
            .collect()
    }
}

/// How far from the receivers' plane, in nodes, the error ratios and cosines are measured.
/// The parts are 41 nodes across with 16 in each side layer, which leaves these 9 nodes; the
/// whole section (`whole_by_region`) is 201 across, and over all of it the 4 km away from the
/// line, which the survey barely sees, would dilute every number.
const ACROSS: usize = 4;

/// A variant of the start's `[inversion]`: keys in place of its `iterations = 5`, and
/// `[[inversion.stage]]` tables after the section, which ends the file.
type Variant = (&'static str, &'static str);

/// `examples/marmousi2/central.toml`'s text with `variant`'s inversion.
fn central_text((keys, tables): Variant) -> String {
    let text = std::fs::read_to_string("examples/marmousi2/central.toml").unwrap();
    assert!(text.contains("\niterations = 5\n"), "central.toml changed");
    let inversion = text
        .rfind("\n[inversion]\n")
        .expect("an [inversion] section");
    assert!(
        !text[inversion + 1..].contains("\n["),
        "[inversion] no longer ends central.toml"
    );
    let text = text.replace("\niterations = 5\n", &format!("\n{keys}\n"));
    format!("{}\n{tables}\n", text.trim_end())
}

const L2: Variant = ("iterations = 5", "");
const FREQUENCY_STAGES: Variant = (
    "",
    "[[inversion.stage]]\nmax_frequency = 0.6\niterations = 2\n\
     [[inversion.stage]]\nmax_frequency = 1.0\niterations = 2\n\
     [[inversion.stage]]\niterations = 1",
);
/// What `misfit_by_arrival` found the slow seafloor waves arrive after: a line at 600 m/s from
/// 0.87 s (`central_lines`' t₀), over half a period (0.42 s) of taper, so that the weight is down
/// by the time the start's 400 m/s waves arrive (at 0.5 km offset just then, at 1 km 0.4 s
/// before). The inversion's mutes are the same in every stage.
const SLOW_WAVES_MUTED: &str = "[[inversion.mute]]\nkeep = \"before\"\nvelocity = 600.0\n\
                                delay = 0.87\ntaper = 0.42";
/// The same line, down-weighting to 0.1 (1% in the L2 misfit) instead of removing.
const SLOW_WAVES_DOWN_WEIGHTED: &str = "[[inversion.mute]]\nkeep = \"before\"\n\
                                        velocity = 600.0\ndelay = 0.87\ntaper = 0.42\n\
                                        weight = 0.1";
/// L2 with the slow waves muted, and with them down-weighted; the same with the stages.
fn muted(stages: bool, mute: &'static str) -> Variant {
    muted_with(if stages { "" } else { "iterations = 5" }, stages, mute)
}

/// [`muted`] with other keys in `[inversion]`.
fn muted_with(keys: &'static str, stages: bool, mute: &str) -> Variant {
    let tables = if stages {
        format!("{mute}\n{}", FREQUENCY_STAGES.1)
    } else {
        mute.to_string()
    };
    (keys, leak(tables))
}

/// `Variant` holds `&'static str`s; the tables put together at a test's start live on.
fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// Muted L2 with the receivers' side of the illumination from eight runs: set aside on the
/// stages (`stages_with_receivers_side`) because it moved the deep model further the wrong
/// way, which the mute stopped.
fn muted_l2_with_receivers_side_variant() -> Variant {
    muted_with("iterations = 5\nreceiver_runs = 8", false, SLOW_WAVES_MUTED)
}

/// Muted L2 for twenty iterations, the model reported every five: does it keep approaching
/// the truth, or stall?
fn muted_l2_longer_variant() -> Variant {
    muted_with("iterations = 20", false, SLOW_WAVES_MUTED)
}

/// The stages with the slow waves muted from the second stage on (`[[inversion.stage.mute]]`):
/// at 0.6 Hz, unmuted, they turned vs towards the truth down to 1 km (`frequency_stages`), and
/// muted they didn't (`muted_stages`).
fn stages_muted_after_the_first_variant() -> Variant {
    stages_muted_after_the_first_with(SLOW_WAVES_MUTED)
}

/// [`stages_muted_after_the_first_variant`] with another mute.
fn stages_muted_after_the_first_with(mute: &str) -> Variant {
    let mute = mute.replacen("[[inversion.mute]]", "[[inversion.stage.mute]]", 1);
    (
        "",
        leak(format!(
            "[[inversion.stage]]\nmax_frequency = 0.6\niterations = 2\n\
             [[inversion.stage]]\nmax_frequency = 1.0\niterations = 2\n{mute}\n\
             [[inversion.stage]]\niterations = 1\n{mute}"
        )),
    )
}

/// The leading edge of a window around the early arrivals: kept after a line ahead of the
/// first arrival, faster than any wave in these models (4.7 km/s) from the Ricker's onset (0.2
/// s). On these noise-free traces it removes nothing; with the slow waves' mute it makes the
/// window the time shifts measure in.
const BEFORE_THE_FIRST_ARRIVALS: &str = "[[inversion.mute]]\nkeep = \"after\"\n\
                                         velocity = 4700.0\ndelay = 0.2\ntaper = 0.42";

/// Time shifts in that window for three iterations, then L2 in it for two.
fn windowed_time_shifts_then_l2_variant() -> Variant {
    (
        "max_shift = 0.8",
        leak(format!(
            "{SLOW_WAVES_MUTED}\n{BEFORE_THE_FIRST_ARRIVALS}\n{}",
            TIME_SHIFTS_THEN_L2.1
        )),
    )
}

/// The stages, the best of the first four variants for vs, with the receivers' side of the
/// illumination estimated from eight runs at each stage's start.
const STAGES_WITH_RECEIVERS_SIDE: Variant = ("receiver_runs = 8", FREQUENCY_STAGES.1);
const TIME_SHIFTS_THEN_L2: Variant = (
    "max_shift = 0.8",
    "[[inversion.stage]]\nmisfit = \"traveltime\"\niterations = 3\n\
     [[inversion.stage]]\niterations = 2",
);
const PHASE_THEN_L2: Variant = (
    "",
    "[[inversion.stage]]\nmisfit = \"phase\"\niterations = 3\n\
     [[inversion.stage]]\niterations = 2",
);

/// L2 with each shot's forward wavefield rebuilt backwards from the band around the layers
/// instead of replayed from checkpoints.
const L2_CHECKPOINTED: Variant = ("iterations = 5\nreconstruct = false", "");

/// Every variant's configuration parses and has the stages, mutes (the inversion's and each
/// stage's) and iterations it means.
#[test]
fn the_variants_parse() {
    for (variant, stages, mutes, stage_mutes, iterations) in [
        (L2, 1, 0, 0, 5),
        (L2_CHECKPOINTED, 1, 0, 0, 5),
        (FREQUENCY_STAGES, 3, 0, 0, 5),
        (STAGES_WITH_RECEIVERS_SIDE, 3, 0, 0, 5),
        (muted(false, SLOW_WAVES_MUTED), 1, 1, 0, 5),
        (muted(true, SLOW_WAVES_MUTED), 3, 1, 0, 5),
        (muted(false, SLOW_WAVES_DOWN_WEIGHTED), 1, 1, 0, 5),
        (muted(true, SLOW_WAVES_DOWN_WEIGHTED), 3, 1, 0, 5),
        (muted_l2_with_receivers_side_variant(), 1, 1, 0, 5),
        (muted_l2_longer_variant(), 1, 1, 0, 20),
        (stages_muted_after_the_first_variant(), 3, 0, 2, 5),
        (windowed_time_shifts_then_l2_variant(), 2, 2, 0, 5),
        (TIME_SHIFTS_THEN_L2, 2, 0, 0, 5),
        (PHASE_THEN_L2, 2, 0, 0, 5),
        (("iterations = 0", ""), 1, 0, 0, 0),
    ] {
        let cfg = Config::from_toml(&central_text(variant)).unwrap();
        let inversion = cfg.inversion.unwrap();
        assert_eq!(inversion.fixed_above, Some(500.0));
        let s = inversion.stages().unwrap();
        assert_eq!(s.len(), stages, "{variant:?}");
        assert_eq!(inversion.mutes.len(), mutes, "{variant:?}");
        let muted_stages = s.iter().filter(|s| !s.mutes.is_empty()).count();
        assert_eq!(muted_stages, stage_mutes, "{variant:?}");
        let total: usize = s.iter().map(|s| s.iterations).sum();
        assert_eq!(total, iterations, "{variant:?}");
    }
}

/// The error ratio ‖m - m_true‖ / ‖m₀ - m_true‖ and the cosine of m - m₀ with m_true - m₀
/// over `nodes`.
fn compare(m: &[f32], m0: &[f32], truth: &[f32], nodes: &[usize]) -> (f64, f64) {
    let (mut e, mut e0, mut dot, mut du, mut dt) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for &n in nodes {
        let (m, m0, t) = (m[n] as f64, m0[n] as f64, truth[n] as f64);
        e += (m - t).powi(2);
        e0 += (m0 - t).powi(2);
        dot += (m - m0) * (t - m0);
        du += (m - m0).powi(2);
        dt += (t - m0).powi(2);
    }
    (
        (e / e0).sqrt(),
        dot / (du * dt).sqrt().max(f64::MIN_POSITIVE),
    )
}

/// A table of `compare` for vp and vs by depth band.
fn print_bands(label: &str, case: &Case, m: &Model, m0: &Model, truth: &Model) {
    println!("{label}: by depth, error ratio and cosine with the true update");
    println!(
        "  {:>14}  {:>8} {:>7}  {:>8} {:>7}",
        "depth (m)", "vp", "cos", "vs", "cos"
    );
    let bands = case.banded(m0);
    let mut all = Vec::new();
    for (band, nodes) in case.bands.iter().zip(&bands) {
        all.extend_from_slice(nodes);
        let (ep, cp) = compare(&m.vp, &m0.vp, &truth.vp, nodes);
        let (es, cs) = compare(&m.vs, &m0.vs, &truth.vs, nodes);
        println!(
            "  {:>14}  {ep:8.3} {cp:+7.2}  {es:8.3} {cs:+7.2}",
            format!("{:.0}–{:.0}", band[0], band[1])
        );
    }
    let (ep, cp) = compare(&m.vp, &m0.vp, &truth.vp, &all);
    let (es, cs) = compare(&m.vs, &m0.vs, &truth.vs, &all);
    println!("  {:>14}  {ep:8.3} {cp:+7.2}  {es:8.3} {cs:+7.2}", "all");
}

/// Where a shot's balanced L2 misfit ½ Σ_c w_c Σ (d - d_obs)² lies, sample by sample.
#[derive(Clone, Debug, Default)]
struct Split {
    total: f64,
    /// Before each line, in the order the lines were given (the rest is after it).
    before: Vec<f64>,
    by_component: Vec<f64>,
    /// By offset bin: [edges[i], edges[i + 1]), the last open.
    by_offset: Vec<f64>,
}

impl Split {
    fn add(&mut self, other: &Split) {
        let sum = |a: &mut Vec<f64>, b: &[f64]| {
            a.resize(b.len().max(a.len()), 0.0);
            a.iter_mut().zip(b).for_each(|(a, b)| *a += b);
        };
        self.total += other.total;
        sum(&mut self.before, &other.before);
        sum(&mut self.by_component, &other.by_component);
        sum(&mut self.by_offset, &other.by_offset);
    }
}

/// Splits the balanced L2 misfit of `synthetic` against `observed` (one shot, its source at
/// `x_source`; receivers at `x`, samples at `times`) by the lines t = |Δx|/v + t₀ in `lines`,
/// by component and by the offset bins starting at `edges`.
fn split(
    synthetic: &Receivers,
    observed: &[Vec<f32>],
    x: &[f64],
    x_source: f64,
    times: &[f64],
    lines: &[(f64, f64)],
    edges: &[f64],
) -> Split {
    let weights = balancing_weights(observed, &synthetic.components);
    let samples = synthetic.samples;
    let mut s = Split {
        before: vec![0.0; lines.len()],
        by_component: vec![0.0; synthetic.components.len()],
        by_offset: vec![0.0; edges.len()],
        ..Split::default()
    };
    for (c, (syn, obs)) in synthetic.traces.iter().zip(observed).enumerate() {
        for (r, &xr) in x.iter().enumerate() {
            let offset = (xr - x_source).abs();
            let bin = edges.iter().rposition(|&e| offset >= e).unwrap_or(0);
            for (m, &t) in times.iter().enumerate() {
                let i = r * samples + m;
                let e = 0.5 * weights[c] * (syn[i] as f64 - obs[i] as f64).powi(2);
                s.total += e;
                s.by_component[c] += e;
                s.by_offset[bin] += e;
                for (b, &(v, t0)) in s.before.iter_mut().zip(lines) {
                    if t < offset / v + t0 {
                        *b += e;
                    }
                }
            }
        }
    }
    s
}

/// The receivers' x in metres.
fn receiver_x(sim: &Simulation) -> Vec<f64> {
    let h = sim.solver.grid().h[0];
    sim.receivers.points.iter().map(|p| p[0] * h).collect()
}

/// The start's misfit split as `split` does, summed over the shots, then its gradient split
/// at `line` (residuals before it, and the rest): each part's relative gradient (m₀ ∂χ/∂m at
/// the free nodes) by depth band, its norm and the cosine of its descent direction with the
/// true update. Returns the split, to check it.
fn split_by_arrival(
    case: &Case,
    lines: &[(f64, f64)],
    edges: &[f64],
    line: Option<(f64, f64)>,
) -> Split {
    let t = Instant::now();
    let observed = case.record();
    let start = case.model(&case.start);
    let truth = case.model(&case.truth);
    println!(
        "observed {} shot(s) in {:.0} s",
        observed.len(),
        t.elapsed().as_secs_f64()
    );
    let mut sum = Split::default();
    for (s, obs) in observed.iter().enumerate() {
        let shot = case.start.shot(s).unwrap();
        let mut sim = Simulation::with_model(&shot, start.clone()).unwrap();
        sim.run(None, false).unwrap();
        let x_source = shot.sources[0].position[0];
        let one = split(
            &sim.receivers,
            &obs.traces,
            &receiver_x(&sim),
            x_source,
            &sim.sample_times(),
            lines,
            edges,
        );
        let (l2, _) = l2_misfit(
            &sim.receivers.traces,
            &obs.traces,
            &balancing_weights(&obs.traces, &sim.receivers.components),
        )
        .unwrap();
        assert!(
            (one.total - l2).abs() <= 1e-9 * l2.max(1e-300),
            "{} against {l2}",
            one.total
        );
        println!("shot {s} at x = {x_source} m: misfit {:.4e}", one.total);
        sum.add(&one);
    }
    let pc = |v: f64| 100.0 * v / sum.total;
    println!("misfit {:.4e}, all shots", sum.total);
    for (&(v, t0), b) in lines.iter().zip(&sum.before) {
        println!(
            "  before t = |Δx|/{v} + {t0:.2}: {:5.1}%, after: {:5.1}%",
            pc(*b),
            pc(sum.total - b)
        );
    }
    for (c, e) in case
        .start
        .receivers
        .components
        .iter()
        .zip(&sum.by_component)
    {
        println!("  {}: {:5.1}%", c.name(), pc(*e));
    }
    for (i, e) in sum.by_offset.iter().enumerate() {
        let to = edges
            .get(i + 1)
            .map_or("∞".to_string(), |e| format!("{e:.0}"));
        println!("  offset {:.0}–{to} m: {:5.1}%", edges[i], pc(*e));
    }

    let Some((v, t0)) = line else {
        return sum;
    };
    // The gradient is linear in the residuals: the part before the line from residuals masked
    // to it, the part after as the rest.
    let t = Instant::now();
    let n = start.grid.interior_len();
    let mut parts = [
        [vec![0.0f64; n], vec![0.0; n]],
        [vec![0.0; n], vec![0.0; n]],
    ];
    for (s, obs) in observed.iter().enumerate() {
        let shot = case.start.shot(s).unwrap();
        let x_source = shot.sources[0].position[0];
        for (p, before_only) in [(0, true), (1, false)] {
            let mut sim = Simulation::with_model(&shot, start.clone()).unwrap();
            let x = receiver_x(&sim);
            let times = sim.sample_times();
            let samples = sim.receivers.samples;
            let run = gradient_with(
                &mut sim,
                |r| {
                    let w = balancing_weights(&obs.traces, &r.components);
                    let (misfit, mut residuals) = l2_misfit(&r.traces, &obs.traces, &w)?;
                    if before_only {
                        for res in &mut residuals {
                            for (rcv, &xr) in x.iter().enumerate() {
                                let offset = (xr - x_source).abs();
                                for (m, &t) in times.iter().enumerate() {
                                    if t >= offset / v + t0 {
                                        res[rcv * samples + m] = 0.0;
                                    }
                                }
                            }
                        }
                    }
                    Ok((misfit, residuals))
                },
                Strategy::default(),
            )
            .unwrap();
            let [gvp, gvs, _] = run.gradient.velocities(&start);
            for (sum, g) in parts[p].iter_mut().zip([gvp, gvs]) {
                sum.iter_mut().zip(g).for_each(|(a, b)| *a += b);
            }
        }
        println!(
            "gradients of shot {s} done, {:.0} s",
            t.elapsed().as_secs_f64()
        );
    }
    // After the line: all of it less the part before.
    let [before, total] = parts;
    let after: Vec<Vec<f64>> = total
        .iter()
        .zip(&before)
        .map(|(t, b)| t.iter().zip(b).map(|(t, b)| t - b).collect())
        .collect();
    let bands = case.banded(&start);
    println!(
        "gradient split at t = |Δx|/{v} + {t0:.2}: relative (m₀ ∂χ/∂m), its norm by depth band \
         and the cosine of -∇ with the true update"
    );
    for (name, values) in [
        ("before", &before[..]),
        ("after", &after[..]),
        ("all", &total[..]),
    ] {
        for (p, (g, m0, mt)) in [
            (&values[0], &start.vp, &truth.vp),
            (&values[1], &start.vs, &truth.vs),
        ]
        .into_iter()
        .enumerate()
        {
            let cells: Vec<String> = bands
                .iter()
                .map(|nodes| {
                    let (mut norm, mut dot, mut du) = (0.0, 0.0, 0.0);
                    for &n in nodes {
                        let rel = g[n] * m0[n] as f64;
                        let true_rel = mt[n] as f64 / m0[n] as f64 - 1.0;
                        norm += rel * rel;
                        dot += -rel * true_rel;
                        du += true_rel * true_rel;
                    }
                    format!(
                        "{:9.2e} {:+5.2}",
                        norm.sqrt(),
                        dot / (norm * du).sqrt().max(f64::MIN_POSITIVE)
                    )
                })
                .collect();
            println!("  {name:>6} {}: {}", ["vp", "vs"][p], cells.join("  "));
        }
    }
    println!(
        "  depth bands: {:?} m; {:.0} s",
        case.bands,
        t.elapsed().as_secs_f64()
    );
    sum
}

/// The slow waves' mute for `case`, worked out from its start and source alone, not from the
/// true model: a line through t₀, the earliest a wave can leave the seafloor below the
/// source (the Ricker's peak 1.2/f₀ less half a period, plus the `water` metres between the
/// sources and the receivers at 1500 m/s), as fast as needs be for a taper of half a period
/// (0.5/f₀) to end, from 500 m offset on, before waves at the start's slowest S speed at the
/// receivers v_s: 1/v_line = 1/v_s - (0.5/f₀)/500 m. The observed slow waves must come
/// later too, which the true models here satisfy (345 m/s at the seafloor) but which these
/// runs didn't check from the data: stacks along lines and f-k spectra of the gathers within
/// 1 km didn't find them under the direct wave's energy. Returns the line's speed and the
/// mute.
fn slow_waves_mute(case: &Case, water: f64) -> (f64, String) {
    let start = case.model(&case.start);
    let grid = Simulation::grid(&case.start).unwrap();
    let slowest = case
        .start
        .receivers
        .positions()
        .unwrap()
        .into_iter()
        .map(|p| {
            let [i, j, k] = grid.nearest_node(p).unwrap();
            start.vs[grid.interior_idx(i, j, k)] as f64
        })
        .fold(f64::INFINITY, f64::min);
    let f0 = 1.2;
    let taper = 0.5 / f0;
    let velocity = 1.0 / (1.0 / slowest - taper / 500.0);
    let delay = 1.2 / f0 - taper + water / 1500.0;
    (
        velocity,
        format!(
            "[[inversion.mute]]\nkeep = \"before\"\nvelocity = {velocity:.1}\n\
             delay = {delay:.2}\ntaper = {taper:.2}"
        ),
    )
}

/// The product of `mutes`' weights on one shot's traces at `offsets`, receiver-major like the
/// traces, at t = m Δ from the run's start, as the inversion's misfits apply them.
fn mute_weights(mutes: &[MuteConfig], offsets: &[f64], samples: usize, interval: f64) -> Vec<f64> {
    let mut weights = Vec::with_capacity(offsets.len() * samples);
    for &x in offsets {
        for m in 0..samples {
            let t = m as f64 * interval;
            weights.push(mutes.iter().map(|mute| mute_weight(mute, t, x)).product());
        }
    }
    weights
}

/// For each depth band (`bands`, free nodes), the norm of the relative gradient m₀ ∂χ/∂m and
/// the cosines of its descent direction with the true update m_true / m₀ - 1, as it is and
/// multiplied by the preconditioner `p` (one value per interior node).
fn gradient_cells(g: &[f64], m0: &[f32], truth: &[f32], p: &[f64], bands: &[Vec<usize>]) -> String {
    let cos = |dot: f64, a: f64, b: f64| dot / (a * b).sqrt().max(f64::MIN_POSITIVE);
    bands
        .iter()
        .map(|nodes| {
            let (mut norm, mut dot, mut norm_p, mut dot_p, mut du) = (0.0, 0.0, 0.0, 0.0, 0.0);
            for &n in nodes {
                let rel = g[n] * m0[n] as f64;
                let true_rel = truth[n] as f64 / m0[n] as f64 - 1.0;
                norm += rel * rel;
                dot -= rel * true_rel;
                norm_p += (p[n] * rel).powi(2);
                dot_p -= p[n] * rel * true_rel;
                du += true_rel * true_rel;
            }
            format!(
                "{:9.2e} {:+5.2} {:+5.2}",
                norm.sqrt(),
                cos(dot, norm, du),
                cos(dot_p, norm_p, du)
            )
        })
        .collect::<Vec<_>>()
        .join("  ")
}

/// What each set of mutes in `sets` (named; a set's weights M multiply) keeps of the start's
/// balanced L2 misfit and of its gradient. The misfit kept is ½ Σ_c w_c Σ (M r)², r = d -
/// d_obs, with the balance w_c of the traces as recorded, so that the shares compare with
/// `misfit_by_arrival`'s; the inversion weighs by w'_c from the muted observed traces instead,
/// and that measure is printed too. Its gradient (residuals w_c M² r) for each component
/// alone, both together, both with the inversion's balance, and the part the mutes remove
/// (the whole less the part kept): by depth band, the norm of m₀ ∂χ/∂m and the cosines of its
/// descent direction with the true update, raw and divided by the source-side illumination
/// with the inversion's water level, as its preconditioner divides. A set without mutes gives
/// the whole misfit and gradient, by component; it must come first.
fn split_by_mute(case: &Case, sets: &[(&str, Vec<MuteConfig>)]) {
    split_by_mutes(case, sets, &[]);
}

/// [`split_by_mute`], printing besides the gradient of what set `a` keeps less what set `b`
/// keeps, both components together, for each pair `(a, b)` of `differences`: the part of the
/// data one keeps and the other doesn't.
fn split_by_mutes(case: &Case, sets: &[(&str, Vec<MuteConfig>)], differences: &[(usize, usize)]) {
    assert!(sets[0].1.is_empty(), "the first set keeps everything");
    let t = Instant::now();
    let observed = case.record();
    let start = case.model(&case.start);
    let truth = case.model(&case.truth);
    println!(
        "observed {} shot(s) in {:.0} s",
        observed.len(),
        t.elapsed().as_secs_f64()
    );
    let n = start.grid.interior_len();
    let names: Vec<&str> = case
        .start
        .receivers
        .components
        .iter()
        .map(|c| c.name())
        .collect();
    let zero = || [vec![0.0f64; n], vec![0.0; n]];
    // Each set's kept gradient (vp, vs) by component and with the inversion's balance, and
    // its kept misfit by component and as the inversion measures it.
    let mut kept: Vec<Vec<[Vec<f64>; 2]>> = sets
        .iter()
        .map(|_| names.iter().map(|_| zero()).collect())
        .collect();
    let mut own: Vec<[Vec<f64>; 2]> = sets.iter().map(|_| zero()).collect();
    let mut kept_misfit = vec![vec![0.0f64; names.len()]; sets.len()];
    let mut own_misfit = vec![0.0f64; sets.len()];
    let mut illumination = vec![0.0f64; n];
    let add = |sum: &mut [Vec<f64>; 2], g: &[Vec<f64>], factor: f64| {
        for (s, g) in sum.iter_mut().zip(g) {
            s.iter_mut().zip(g).for_each(|(a, b)| *a += factor * b);
        }
    };
    for (s, obs) in observed.iter().enumerate() {
        let shot = case.start.shot(s).unwrap();
        let x = offsets(&shot).unwrap();
        let components = &shot.receivers.components;
        let w = balancing_weights(&obs.traces, components);
        for (k, (_, mutes)) in sets.iter().enumerate() {
            for c in 0..names.len() {
                let mut sim = Simulation::with_model(&shot, start.clone()).unwrap();
                let m = mute_weights(mutes, &x, sim.receivers.samples, sim.info.sample_interval);
                let muted: Vec<Vec<f32>> = obs
                    .traces
                    .iter()
                    .map(|o| {
                        o.iter()
                            .zip(&m)
                            .map(|(&v, &m)| (v as f64 * m) as f32)
                            .collect()
                    })
                    .collect();
                let own_w = balancing_weights(&muted, components);
                let mut energy = 0.0;
                let run = gradient_with(
                    &mut sim,
                    |r| {
                        // Component c's kept part alone.
                        let residuals = r
                            .traces
                            .iter()
                            .enumerate()
                            .map(|(d, syn)| {
                                if d != c {
                                    return vec![0.0; syn.len()];
                                }
                                syn.iter()
                                    .zip(&obs.traces[c])
                                    .zip(&m)
                                    .map(|((&a, &b), &m)| {
                                        let r = m * (a as f64 - b as f64);
                                        energy += r * r;
                                        (w[c] * m * r) as f32
                                    })
                                    .collect()
                            })
                            .collect();
                        Ok((0.5 * w[c] * energy, residuals))
                    },
                    Strategy::default(),
                )
                .unwrap();
                kept_misfit[k][c] += run.misfit;
                own_misfit[k] += 0.5 * own_w[c] * energy;
                let g = run.gradient.velocities(&start);
                add(&mut kept[k][c], &g, 1.0);
                if w[c] > 0.0 {
                    add(&mut own[k], &g, own_w[c] / w[c]);
                }
                if k == 0 && c == 0 {
                    illumination
                        .iter_mut()
                        .zip(&run.illumination)
                        .for_each(|(a, b)| *a += b);
                }
            }
        }
        println!(
            "shot {s} at x = {} m done, {:.0} s",
            shot.sources[0].position[0],
            t.elapsed().as_secs_f64()
        );
    }

    // The inversion's preconditioner: 1 / (I / I_max + water level), I_max over the free nodes.
    let bands = case.banded(&start);
    let free = case.free(&start);
    let peak = free.iter().map(|&n| illumination[n]).fold(0.0, f64::max);
    let level = case.start.inversion.as_ref().unwrap().water_level;
    let p: Vec<f64> = illumination
        .iter()
        .map(|&i| 1.0 / (i / peak + level))
        .collect();
    let sum = |parts: &[[Vec<f64>; 2]]| -> [Vec<f64>; 2] {
        let mut total = zero();
        for part in parts {
            add(&mut total, part, 1.0);
        }
        total
    };
    let whole = sum(&kept[0]);
    let all: f64 = kept_misfit[0].iter().sum();
    println!(
        "misfit {all:.4e} in all; by depth band {:?} m, the norm of m₀ ∂χ/∂m, the cosine of -∇ \
         with the true update, and the same divided by the illumination",
        case.bands
    );
    let row = |label: &str, g: &[Vec<f64>; 2]| {
        for (p_name, (g, m0, mt)) in [
            ("vp", (&g[0], &start.vp, &truth.vp)),
            ("vs", (&g[1], &start.vs, &truth.vs)),
        ] {
            println!(
                "  {label:>22} {p_name}: {}",
                gradient_cells(g, m0, mt, &p, &bands)
            );
        }
    };
    for (k, (name, _)) in sets.iter().enumerate() {
        let kept_all: f64 = kept_misfit[k].iter().sum();
        let by_component: Vec<String> = names
            .iter()
            .zip(&kept_misfit[k])
            .map(|(c, e)| format!("{c} {:.1}%", 100.0 * e / all))
            .collect();
        println!(
            "{name}: keeps {:.1}% of the misfit ({}); as the inversion measures it, {:.4e}",
            100.0 * kept_all / all,
            by_component.join(", "),
            own_misfit[k]
        );
        let together = sum(&kept[k]);
        row(&format!("{name}, kept"), &together);
        for (c, g) in names.iter().zip(&kept[k]) {
            row(&format!("{name}, kept {c}"), g);
        }
        if k > 0 {
            row(&format!("{name}, inversion's balance"), &own[k]);
            let removed = [0, 1].map(|i| {
                whole[i]
                    .iter()
                    .zip(&together[i])
                    .map(|(a, b)| a - b)
                    .collect::<Vec<f64>>()
            });
            row(&format!("{name}, removed"), &removed);
        }
    }
    for &(a, b) in differences {
        let (ka, kb) = (sum(&kept[a]), sum(&kept[b]));
        let difference = [0, 1].map(|i| {
            ka[i]
                .iter()
                .zip(&kb[i])
                .map(|(x, y)| x - y)
                .collect::<Vec<f64>>()
        });
        let misfit = |k: usize| kept_misfit[k].iter().sum::<f64>();
        println!(
            "{} less {}: {:.1}% of the misfit",
            sets[a].0,
            sets[b].0,
            100.0 * (misfit(a) - misfit(b)) / all
        );
        row(&format!("{} less {}", sets[a].0, sets[b].0), &difference);
    }
    println!("{:.0} s in all", t.elapsed().as_secs_f64());
}

/// Inverts `case` from its start, printing after each stage the balanced L2 misfit of all
/// the data relative to the start's and the model's error and cosine by depth band, and
/// writing the model after each stage to `out/marmousi2/study/<name>`.
fn invert(name: &str, case: &Case) {
    let t = Instant::now();
    let observed = case.record();
    let start = case.model(&case.start);
    let truth = case.model(&case.truth);
    let settings = case.start.inversion.clone().unwrap();
    let mut inv = Inversion::new(
        &case.start,
        start.clone(),
        observed.clone(),
        &settings,
        Compute::Cpu,
    )
    .unwrap();
    // The balanced L2 misfit of a model over every shot: one scale for every variant. The
    // shots as the inversion runs them (its time step, layers and operator).
    let shots: Vec<Config> = inv.shots().iter().map(|s| s.config.clone()).collect();
    let l2 = |m: &Model| -> f64 {
        observed
            .iter()
            .enumerate()
            .map(|(s, obs)| {
                let mut sim = Simulation::with_model(&shots[s], m.clone()).unwrap();
                sim.run(None, false).unwrap();
                let w = balancing_weights(&obs.traces, &sim.receivers.components);
                l2_misfit(&sim.receivers.traces, &obs.traces, &w).unwrap().0
            })
            .sum()
    };
    let first = l2(&start);
    println!(
        "{name}: {} unknowns; L2 {first:.4e}; set up in {:.0} s",
        inv.unknowns(),
        t.elapsed().as_secs_f64()
    );
    let out = PathBuf::from("out/marmousi2/study").join(name);
    let stages = inv.stages().to_vec();
    let mut iterations = 0;
    for (s, stage) in stages.iter().enumerate() {
        if s > 0 {
            inv.begin_stage(s).unwrap();
        }
        for i in 1..=stage.iterations {
            match inv.iterate().unwrap() {
                Some(it) => {
                    iterations += 1;
                    println!(
                        "{name}, stage {s}, iteration {}: misfit {:.4e} as the stage measures \
                         it, step {:.2} after {} trial(s), largest change {:.1}%, {:.0} s",
                        it.iteration,
                        it.misfit,
                        it.step,
                        it.trials,
                        100.0 * it.largest_change,
                        t.elapsed().as_secs_f64()
                    );
                    // In a long stage, how it goes every five iterations.
                    if i % 5 == 0 && i < stage.iterations {
                        println!(
                            "{name}: after iteration {iterations}: L2 {:.1}% of the start's",
                            100.0 * l2(inv.model()) / first
                        );
                        print_bands(name, case, inv.model(), &start, &truth);
                    }
                }
                None => {
                    println!("{name}: no step lowers stage {s}'s misfit");
                    break;
                }
            }
        }
        println!(
            "{name}: after stage {s} ({}{}{}; {iterations} iterations in all): L2 {:.1}% of \
             the start's",
            stage.misfit.unwrap_or_default().name(),
            stage
                .max_frequency
                .map_or(String::new(), |f| format!(" below {f} Hz")),
            if settings.receiver_runs > 0 {
                format!(", receivers' side from {} runs", settings.receiver_runs)
            } else {
                String::new()
            },
            100.0 * l2(inv.model()) / first
        );
        print_bands(name, case, inv.model(), &start, &truth);
        write_model(&out.join(format!("stage-{s}")), inv.model());
    }
    println!("{name}: {:.0} s in all", t.elapsed().as_secs_f64());
}

/// How far variant `b`'s model after `stage` lies from variant `a`'s, both as `invert` wrote
/// them: by depth band, ‖m_b - m_a‖ / ‖m_a - m₀‖ (against a's update) and the largest
/// |m_b - m_a| / m_a, for vp and vs.
fn compare_variants(case: &Case, a: &str, b: &str, stage: usize) {
    let path = |name: &str, p: &str| {
        PathBuf::from("out/marmousi2/study")
            .join(name)
            .join(format!("stage-{stage}/{p}.npy"))
    };
    if !path(a, "vp").is_file() {
        println!(
            "no {} to compare with: run `{a}` first",
            path(a, "vp").display()
        );
        return;
    }
    let start = case.model(&case.start);
    let bands = case.banded(&start);
    println!(
        "{b} against {a} after stage {stage}: by depth band {:?} m, ‖m_b - m_a‖ / ‖m_a - m₀‖ and \
         the largest |m_b - m_a| / m_a",
        case.bands
    );
    for (p, m0) in [("vp", &start.vp), ("vs", &start.vs)] {
        let read = |name: &str| vibe_rations::npy::read(&path(name, p)).unwrap().1;
        let (ma, mb) = (read(a), read(b));
        let cells: Vec<String> = bands
            .iter()
            .map(|nodes| {
                let (mut diff, mut update, mut largest) = (0.0f64, 0.0f64, 0.0f64);
                for &n in nodes {
                    let (a, b, m0) = (ma[n] as f64, mb[n] as f64, m0[n] as f64);
                    diff += (b - a).powi(2);
                    update += (a - m0).powi(2);
                    largest = largest.max(((b - a) / a).abs());
                }
                format!("{:9.2e} {largest:9.2e}", (diff / update).sqrt())
            })
            .collect();
        println!("  {p}: {}", cells.join("  "));
    }
}

fn write_model(dir: &Path, m: &Model) {
    std::fs::create_dir_all(dir).unwrap();
    let shape = [m.grid.n[2], m.grid.n[1], m.grid.n[0]];
    for (name, values) in [("vp", &m.vp), ("vs", &m.vs), ("rho", &m.rho)] {
        vibe_rations::npy::write(&dir.join(format!("{name}.npy")), &shape, values).unwrap();
    }
}

/// The lines the misfit is split at: S speeds of the seafloor's sediments, from about 300
/// m/s in the true model to 400 in the smoothed one, and one a little faster; t₀ is when a
/// slow wave can first leave the seafloor below the source: the Ricker's peak (1.2/f₀), less
/// half a period, plus the water's 425 m at 1500 m/s.
fn central_lines() -> Vec<(f64, f64)> {
    let f0 = 1.2;
    let t0 = 1.2 / f0 - 0.5 / f0 + 425.0 / 1500.0;
    [300.0, 400.0, 500.0].map(|v| (v, t0)).to_vec()
}

const CENTRAL_OFFSETS: [f64; 4] = [0.0, 1000.0, 2000.0, 3000.0];

#[test]
#[ignore = "a study: `just marmousi2-study misfit_by_arrival` (about 20 minutes)"]
fn misfit_by_arrival() {
    let case = Case::central(("iterations = 0", ""));
    let lines = central_lines();
    split_by_arrival(&case, &lines, &CENTRAL_OFFSETS, Some(lines[1]));
}

/// The mutes of a variant's `[inversion]`.
fn mutes_of(variant: Variant) -> Vec<MuteConfig> {
    Config::from_toml(&central_text(variant))
        .unwrap()
        .inversion
        .unwrap()
        .mutes
}

#[test]
#[ignore = "a study: `just marmousi2-study misfit_by_mute` (about 35 minutes)"]
fn misfit_by_mute() {
    split_by_mute(
        &Case::central(("iterations = 0", "")),
        &[
            ("all", Vec::new()),
            ("muted", mutes_of(muted(false, SLOW_WAVES_MUTED))),
            (
                "down-weighted",
                mutes_of(muted(false, SLOW_WAVES_DOWN_WEIGHTED)),
            ),
        ],
    );
}

#[test]
#[ignore = "a study: `just marmousi2-study west_stages_muted_after_the_first` (about an hour)"]
fn west_stages_muted_after_the_first() {
    let (velocity, mute) = slow_waves_mute(&Case::part("west", L2), 425.0);
    println!("the mute line: {velocity:.0} m/s");
    invert(
        "west-stages-muted-after-the-first",
        &Case::part("west", stages_muted_after_the_first_with(&mute)),
    );
}

/// `misfit_by_mute` on the western part, with the mute `slow_waves_mute` works out for it:
/// on the central part the gradient's removed part pointed away from the truth below 750 m,
/// and there the mute helped; here L2 unmuted moved vs towards the truth.
#[test]
#[ignore = "a study: `just marmousi2-study west_misfit_by_mute` (about 20 minutes)"]
fn west_misfit_by_mute() {
    let (velocity, mute) = slow_waves_mute(&Case::part("west", L2), 425.0);
    println!("the mute line: {velocity:.0} m/s");
    split_by_mute(
        &Case::part("west", ("iterations = 0", "")),
        &[
            ("all", Vec::new()),
            (
                "muted",
                mutes_of(muted_with("iterations = 0", false, &mute)),
            ),
        ],
    );
}

/// The start's S speeds under the seafloor against the truth's, for each part: what decides
/// whether the start predicts the slow waves within half a cycle. Over the columns inside the
/// side layers, on the receivers' plane: vs on the seafloor's first solid node (the
/// receivers'), the harmonic mean of vs over the 250 m below it (ten nodes), and the delay a
/// wave at the truth's speeds gathers over 1 km behind one at the start's, 1 km times the
/// difference of those mean slownesses, averaged over the columns and at its largest. Uses
/// the truth: a diagnosis, not a rule an inversion could follow.
#[test]
#[ignore = "a study: `just marmousi2-study seafloor_speeds` (seconds)"]
fn seafloor_speeds() {
    for part in ["central", "west"] {
        print_seafloor_speeds(part, &Case::part(part, L2));
    }
}

/// [`seafloor_speeds`] for both starts of each part: the speeds smoothed over 250 m, and the
/// slownesses (Gate A of the 2026-11-26 plan: is the slowness start's shallow vs within about
/// 10% of the truth's in the centre, where the other start's is 18% fast?).
#[test]
#[ignore = "a study: `just marmousi2-study seafloor_speeds_by_start` (seconds)"]
fn seafloor_speeds_by_start() {
    for part in ["central", "west"] {
        for start in ["smooth", "slowness"] {
            print_seafloor_speeds(
                &format!("{part}, {start}"),
                &Case::part_from(part, start, L2),
            );
        }
    }
}

fn print_seafloor_speeds(part: &str, case: &Case) {
    let (start, truth) = (case.model(&case.start), case.model(&case.truth));
    let g = start.grid;
    let receiver = case.start.receivers.positions().unwrap()[0];
    let [_, j, top] = g.nearest_node(receiver).unwrap();
    let w = case.start.boundary.pml_width;
    let columns: Vec<usize> = (w..g.n[0] - w).collect();
    let vs = |m: &Model, i: usize, k: usize| m.vs[g.interior_idx(i, j, k)] as f64;
    let slowness =
        |m: &Model, i: usize| (top..top + 10).map(|k| 1.0 / vs(m, i, k)).sum::<f64>() / 10.0;
    let range = |m: &Model| {
        columns
            .iter()
            .map(|&i| vs(m, i, top))
            .fold((f64::INFINITY, 0.0f64), |(lo, hi), v| {
                (lo.min(v), hi.max(v))
            })
    };
    let mean = |f: &dyn Fn(usize) -> f64| {
        columns.iter().map(|&i| f(i)).sum::<f64>() / columns.len() as f64
    };
    let delay = |i: usize| 1000.0 * (slowness(&truth, i) - slowness(&start, i));
    let largest = columns.iter().map(|&i| delay(i)).fold(0.0f64, f64::max);
    let ((tl, th), (sl, sh)) = (range(&truth), range(&start));
    let (true_mean, start_mean) = (
        1.0 / mean(&|i| slowness(&truth, i)),
        1.0 / mean(&|i| slowness(&start, i)),
    );
    println!(
        "{part}: vs at {:.0} m, true {tl:.0}–{th:.0} m/s, start {sl:.0}–{sh:.0}; over the \
         250 m below, harmonic means true {true_mean:.0}, start {start_mean:.0} m/s \
         ({:+.1}%); delay over 1 km {:.2} s on average, {largest:.2} s at most",
        top as f64 * g.h[2],
        100.0 * (start_mean / true_mean - 1.0),
        mean(&delay),
    );
}

/// The whole-section inversion (`examples/marmousi2/whole.toml`, run with `invert`, its
/// model in `out/marmousi2/whole`) region by region: whether its start predicts the slow
/// waves within half a cycle varies along the section, as between the central and western
/// parts (`seafloor_speeds`). In 1 km windows along x, on the receivers' plane: the
/// seafloor's first solid node, vs there (truth and start), the harmonic means of vs over the
/// 250 m below it and the delay over 1 km, as `seafloor_speeds` works them out; then, over
/// every free node of the window (all y), the result's error ratio and cosine with the true
/// update by depth band, and the window's share of the band's added squared error
/// Σ (m - m_true)² - (m₀ - m_true)² (negative where the window gains). First the whole
/// section by depth band, for each iteration kept in `out/marmousi2/whole-it<n>`. Uses the
/// truth: a diagnosis, not a rule an inversion could follow.
#[test]
#[ignore = "a study: `just marmousi2-study whole_by_region` (a minute, after the whole inversion)"]
fn whole_by_region() {
    let base = PathBuf::from("examples/marmousi2");
    let config = |name: &str| Config::from_toml(&std::fs::read_to_string(base.join(name)).unwrap());
    let case = Case {
        start: config("whole.toml").unwrap(),
        truth: config("whole-true.toml").unwrap(),
        base,
        bands: vec![
            [500.0, 750.0],
            [750.0, 1000.0],
            [1000.0, 1500.0],
            [1500.0, 2500.0],
            [2500.0, 3125.0],
        ],
    };
    let (start, truth) = (case.model(&case.start), case.model(&case.truth));
    let result = |dir: &str| -> Option<Model> {
        let path = |p: &str| {
            PathBuf::from("out/marmousi2")
                .join(dir)
                .join(format!("{p}.npy"))
        };
        if !path("vp").is_file() {
            return None;
        }
        let mut m = start.clone();
        m.vp = vibe_rations::npy::read(&path("vp")).unwrap().1;
        m.vs = vibe_rations::npy::read(&path("vs")).unwrap().1;
        assert_eq!(m.vp.len(), start.vp.len(), "{dir} isn't whole.toml's grid");
        Some(m)
    };
    let mut last = None;
    for dir in ["whole-it2", "whole-it3", "whole-it4", "whole-it5", "whole"] {
        if let Some(m) = result(dir) {
            print_bands(dir, &case, &m, &start, &truth);
            last = Some(m);
        }
    }
    let Some(m) = last else {
        println!("no out/marmousi2/whole: run `invert examples/marmousi2/whole.toml` first");
        return;
    };

    let g = start.grid;
    let receiver = case.start.receivers.positions().unwrap()[0];
    let [_, j, _] = g.nearest_node(receiver).unwrap();
    let w = case.start.boundary.pml_width;
    let vs = |m: &Model, i: usize, k: usize| m.vs[g.interior_idx(i, j, k)] as f64;
    let seafloor = |i: usize| {
        (0..g.n[2])
            .find(|&k| truth.vs[g.interior_idx(i, j, k)] > 0.0)
            .unwrap()
    };
    let slowness = |m: &Model, i: usize| {
        let top = seafloor(i);
        (top..top + 10).map(|k| 1.0 / vs(m, i, k)).sum::<f64>() / 10.0
    };
    let x = |i: usize| i as f64 * g.h[0];
    let windows: Vec<[f64; 2]> = (0..16)
        .map(|k| [500.0 + 1000.0 * k as f64, 1500.0 + 1000.0 * k as f64])
        .collect();
    let free = case.banded(&start);
    let excess = |p: &[f32], p0: &[f32], t: &[f32], n: usize| {
        let (m, m0, t) = (p[n] as f64, p0[n] as f64, t[n] as f64);
        (m - t).powi(2) - (m0 - t).powi(2)
    };
    let band_excess: Vec<[f64; 2]> = free
        .iter()
        .map(|nodes| {
            let sum = |p: &[f32], p0: &[f32], t: &[f32]| {
                nodes.iter().map(|&n| excess(p, p0, t, n)).sum::<f64>()
            };
            [
                sum(&m.vp, &start.vp, &truth.vp),
                sum(&m.vs, &start.vs, &truth.vs),
            ]
        })
        .collect();
    println!(
        "by 1 km window along x: seafloor; vs on it, true / start; harmonic means over the 250 m \
         below, true / start; delay over 1 km, mean (largest); then by depth band (m) vp and vs: \
         error ratio, cosine, share of the band's added squared error"
    );
    for [lo, hi] in windows {
        let columns: Vec<usize> = (w..g.n[0] - w)
            .filter(|&i| x(i) >= lo && x(i) < hi)
            .collect();
        let mean = |f: &dyn Fn(usize) -> f64| {
            columns.iter().map(|&i| f(i)).sum::<f64>() / columns.len() as f64
        };
        let delay = |i: usize| 1000.0 * (slowness(&truth, i) - slowness(&start, i));
        let largest = columns
            .iter()
            .map(|&i| delay(i))
            .fold(f64::NEG_INFINITY, f64::max);
        let depth = mean(&|i| seafloor(i) as f64 * g.h[2]);
        println!(
            "{:5.1}–{:4.1} km: seafloor {depth:4.0} m; vs {:3.0} / {:3.0} m/s; 250 m {:3.0} / {:3.0} m/s; \
             delay {:.2} s ({largest:.2})",
            lo / 1000.0,
            hi / 1000.0,
            mean(&|i| vs(&truth, i, seafloor(i))),
            mean(&|i| vs(&start, i, seafloor(i))),
            1.0 / mean(&|i| slowness(&truth, i)),
            1.0 / mean(&|i| slowness(&start, i)),
            mean(&delay),
        );
        for ((band, nodes), [ep_total, es_total]) in
            case.bands.iter().zip(&free).zip(&band_excess).take(3)
        {
            let inside: Vec<usize> = nodes
                .iter()
                .copied()
                .filter(|&n| {
                    let xi = x(n % g.n[0]);
                    xi >= lo && xi < hi
                })
                .collect();
            let (ep, cp) = compare(&m.vp, &start.vp, &truth.vp, &inside);
            let (es, cs) = compare(&m.vs, &start.vs, &truth.vs, &inside);
            let share = |p: &[f32], p0: &[f32], t: &[f32], total: f64| {
                100.0 * inside.iter().map(|&n| excess(p, p0, t, n)).sum::<f64>() / total.abs()
            };
            println!(
                "    {:>9}  vp {ep:6.3} {cp:+6.2} {:+7.1}%   vs {es:6.3} {cs:+6.2} {:+7.1}%",
                format!("{:.0}–{:.0}", band[0], band[1]),
                share(&m.vp, &start.vp, &truth.vp, *ep_total),
                share(&m.vs, &start.vs, &truth.vs, *es_total),
            );
        }
    }
}

/// The long-offset survey: its start smoothed over 250 m and its truth, with the depth bands
/// it is scored by.
fn long_offset_case(base: &Path) -> Case {
    let config =
        |name: &str| Config::from_toml(&std::fs::read_to_string(base.join(name)).unwrap()).unwrap();
    Case {
        start: config("long-offset.toml"),
        truth: config("long-offset-true.toml"),
        base: base.to_path_buf(),
        bands: vec![
            [500.0, 750.0],
            [750.0, 1000.0],
            [1000.0, 1500.0],
            [1500.0, 2500.0],
            [2500.0, 3125.0],
        ],
    }
}

/// By depth band, the error ratio of `m` against `reference` and the cosine of `m -
/// reference` with the true update, over the whole section and over its western (0–6 km),
/// central (6–12 km) and eastern (12–17 km) parts, within `ACROSS` nodes of the receivers'
/// plane.
fn region_table(case: &Case, label: &str, m: &Model, reference: &Model, truth: &Model) {
    let g = reference.grid;
    let bands = case.banded(reference);
    let regions = [
        ("whole", 0.0, 17000.0),
        ("west", 0.0, 6000.0),
        ("central", 6000.0, 12000.0),
        ("east", 12000.0, 17000.0),
    ];
    println!("{label}: by depth (m), vp and vs: error ratio, cosine with the true update");
    for (region, lo, hi) in regions {
        let within = |n: &usize| {
            let x = (n % g.n[0]) as f64 * g.h[0];
            x >= lo && x < hi
        };
        let cells: Vec<String> = case
            .bands
            .iter()
            .zip(&bands)
            .map(|(band, nodes)| {
                let inside: Vec<usize> = nodes.iter().copied().filter(within).collect();
                let (ep, cp) = compare(&m.vp, &reference.vp, &truth.vp, &inside);
                let (es, cs) = compare(&m.vs, &reference.vs, &truth.vs, &inside);
                format!(
                    "{:.0}–{:.0}: vp {ep:.3} {cp:+.2}, vs {es:.3} {cs:+.2}",
                    band[0], band[1]
                )
            })
            .collect();
        println!("  {region:>8}  {}", cells.join(" | "));
    }
}

/// The long-offset survey's inversions, all on the same traces, grid and 7 s record:
/// `examples/marmousi2/long-offset.toml`, every offset to 16 km; `long-offset-near.toml`, the
/// first 4.5 km; `long-offset-far.toml`, beyond 4.5 km; and from a start smoothed over 1 km,
/// `long-offset-1km.toml` (every offset), `long-offset-1km-near.toml` and
/// `long-offset-1km-far-first.toml` (the far offsets alone and then all). Then the remedies
/// for cycle skipping, from both starts, 20 iterations each: `-grow` (offsets grown from
/// 4.5 to 9 km to all), `-early` (the early arrivals first), `-shift` (traveltimes first),
/// `-low` (a 0.6 Hz low-pass first), `-envelope`, `-wasserstein`, `-awi` (each misfit for
/// 10 iterations, then L2), and `long-offset-1km-tomo.toml`, L2 from the 1 km start with
/// first-arrival traveltime tomography (`tomography_start`).
///
/// Each is read from `out/marmousi2/<config's name>` and any `it<n>/` copies of the model
/// kept inside it (the inversion overwrites its model after every iteration): the misfit left
/// after each iteration (each stage's own misfit, relative to the first's at the start), then
/// `region_table` against the variant's own start, except the tomography's, which is scored
/// against the 1 km start it came from (its start is scored too), so that it compares with
/// the other 1 km variants. Do the long offsets move the model below 1.5 km, where nothing
/// moved from a 4.5 km spread and a 3.5 s record, and which remedy lets them?
#[test]
#[ignore = "a study: `just marmousi2-study long_offset_by_region` (seconds, after the long-offset inversions)"]
fn long_offset_by_region() {
    let base = PathBuf::from("examples/marmousi2");
    let config =
        |name: &str| Config::from_toml(&std::fs::read_to_string(base.join(name)).unwrap()).unwrap();
    let case = long_offset_case(&base);
    let truth = case.model(&case.truth);
    let mut variants: Vec<String> = [
        "long-offset-near",
        "long-offset",
        "long-offset-far",
        "long-offset-1km-near",
        "long-offset-1km-far-first",
        "long-offset-1km",
    ]
    .map(String::from)
    .to_vec();
    for start in ["long-offset-1km", "long-offset"] {
        for remedy in [
            "grow",
            "early",
            "shift",
            "low",
            "envelope",
            "wasserstein",
            "awi",
        ] {
            variants.push(format!("{start}-{remedy}"));
        }
    }
    variants.push("long-offset-1km-tomo".into());
    let one_km = case.model(&config("long-offset-1km.toml"));
    for variant in variants {
        let dir = PathBuf::from("out/marmousi2").join(&variant);
        let Ok(text) = std::fs::read_to_string(dir.join("inversion.json")) else {
            println!(
                "no {}: run `invert examples/marmousi2/{variant}.toml --out {}` first",
                dir.display(),
                dir.display()
            );
            continue;
        };
        let summary: serde_json::Value = serde_json::from_str(&text).unwrap();
        let first = summary["starting_misfit"].as_f64().unwrap();
        let misfits: Vec<String> = summary["iterations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|it| format!("{:.1}%", 100.0 * it["misfit"].as_f64().unwrap() / first))
            .collect();
        println!(
            "{variant}: misfit {first:.4e} at the start, then after each iteration {}",
            misfits.join(" ")
        );
        let own = case.model(&config(&format!("{variant}.toml")));
        let (reference, against) = if variant == "long-offset-1km-tomo" {
            region_table(
                &case,
                &format!("{variant}, its start"),
                &own,
                &one_km,
                &truth,
            );
            (&one_km, ", against the 1 km start")
        } else {
            (&own, "")
        };
        let read = |d: &Path| -> Option<Model> {
            if !d.join("vp.npy").is_file() {
                return None;
            }
            let mut m = own.clone();
            m.vp = vibe_rations::npy::read(&d.join("vp.npy")).unwrap().1;
            m.vs = vibe_rations::npy::read(&d.join("vs.npy")).unwrap().1;
            assert_eq!(
                m.vp.len(),
                own.vp.len(),
                "{} isn't the survey's grid",
                d.display()
            );
            Some(m)
        };
        let mut kept: Vec<usize> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| {
                let name = e.unwrap().file_name().into_string().ok()?;
                name.strip_prefix("it")?.parse().ok()
            })
            .collect();
        kept.sort();
        for i in kept {
            if let Some(m) = read(&dir.join(format!("it{i}"))) {
                let label = format!("{variant}, iteration {i}{against}");
                region_table(&case, &label, &m, reference, &truth);
            }
        }
        if let Some(m) = read(&dir) {
            let label = format!(
                "{variant}, as it ends ({} iterations){against}",
                misfits.len()
            );
            region_table(&case, &label, &m, reference, &truth);
        }
    }
}

/// `cfg`, a configuration of the long-offset survey, cut to 2D: one node across y, and every
/// source and receiver moved onto the plane y = 0. A 2D grid reads the section's files as
/// they are, so its model is the section under the 3D survey's line, and every arrival takes
/// the time it takes there; amplitudes and waveforms differ (a line source spreads as
/// 1/√r and its pulse has a tail), and so does the time-dispersion transform's error at
/// the record's end (README, "2D runs"), the same in the observed and modelled traces. With `frequency`, every source's Ricker peaks there
/// instead; with `duration` (s), the record is that long.
fn long_offset_in_2d(mut cfg: Config, frequency: Option<f64>, duration: Option<f64>) -> Config {
    cfg.grid.points[1] = 1;
    if let Some(d) = duration {
        cfg.time.duration = d;
    }
    for s in &mut cfg.sources {
        s.position[1] = 0.0;
        if let Some(f) = frequency {
            s.wavelet = WaveletConfig::Ricker {
                frequency: f,
                delay: None,
            };
        }
    }
    for line in &mut cfg.receivers.lines {
        line.from[1] = 0.0;
        line.to[1] = 0.0;
    }
    for point in &mut cfg.receivers.points {
        point.position[1] = 0.0;
    }
    cfg
}

/// Where the 2D studies' inversions run: `LONG_OFFSET_2D_DEVICE=cuda` (or `opencl`, or
/// `host`, the kernels on this CPU) steps every gradient, line-search trial and Hessian
/// product on that device, the CPU's bits; left out, this machine's CPU. The observed traces
/// are recorded on the CPU either way. The dev container sees no card, so run the study's
/// binary on the host of a machine that has one.
fn compute_2d() -> Compute {
    #[cfg(unix)]
    {
        use vibe_rations::cuda::{Cuda, Device, Host, OpenCl};
        fn cuda() -> anyhow::Result<Box<dyn Device>> {
            Ok(Box::new(Cuda::open()?))
        }
        fn opencl() -> anyhow::Result<Box<dyn Device>> {
            Ok(Box::new(OpenCl::open()?))
        }
        fn host() -> anyhow::Result<Box<dyn Device>> {
            Ok(Box::new(Host::build()?))
        }
        match std::env::var("LONG_OFFSET_2D_DEVICE").as_deref() {
            Ok("cuda") => return Compute::Device(cuda),
            Ok("opencl") => return Compute::Device(opencl),
            Ok("host") => return Compute::Device(host),
            Ok(other) => panic!("LONG_OFFSET_2D_DEVICE={other}: cuda, opencl or host"),
            Err(_) => {}
        }
    }
    Compute::Cpu
}

/// The long-offset survey's inversions in 2D (`long_offset_in_2d`), in this process on the
/// CPU or a card (`compute_2d`): each variant named in `LONG_OFFSET_2D` (comma-separated
/// configuration names under `examples/marmousi2`, e.g.
/// `long-offset-1km,long-offset-1km-shift`), against
/// observed traces of the 2D truth recorded first, with the stages, misfits and mutes its
/// file gives. A 2D run costs about a seventieth of the 3D survey's, so remedies can be
/// screened here and only the promising ones run in 3D; that needs 2D to rank the variants
/// already run in 3D as 3D did, which running those first checks.
///
/// Prints the CLI's lines for every iteration and `region_table` every five, against the
/// variant's start (the tomography's against the 1 km start), and writes each variant's
/// outputs to `out/marmousi2/2d/<name>` as `invert` does, with `it<n>/` copies every five
/// iterations. `LONG_OFFSET_2D_FREQUENCY` (Hz) gives every source, the truth's included, a
/// Ricker of that peak frequency, and the outputs a `-<f>hz` suffix: what L2 does with
/// observed data that hold lower frequencies, rather than a filter of the 1.2 Hz traces.
/// `LONG_OFFSET_2D_DURATION` (s) records the truth and runs every variant that long, and
/// adds a `-<d>s` suffix: the survey's 7 s hold the diving P wave at every offset but a
/// diving S wave only within 2–4 km, which needs about 12 s to cross 16 km (14 s with the
/// 1.2 Hz Ricker's 1 s delay and its tail; the log's "How long the long-offset record is").
#[test]
#[ignore = "a study: `LONG_OFFSET_2D=<names> just marmousi2-study long_offset_2d` (about an hour a variant on six cores; `LONG_OFFSET_2D_DEVICE=cuda` for a card)"]
fn long_offset_2d() {
    let base = PathBuf::from("examples/marmousi2");
    let frequency: Option<f64> = std::env::var("LONG_OFFSET_2D_FREQUENCY").ok().map(|f| {
        f.parse()
            .expect("LONG_OFFSET_2D_FREQUENCY: a frequency in Hz")
    });
    let duration: Option<f64> = std::env::var("LONG_OFFSET_2D_DURATION").ok().map(|d| {
        d.parse()
            .expect("LONG_OFFSET_2D_DURATION: a record length in seconds")
    });
    let variants: Vec<String> = std::env::var("LONG_OFFSET_2D")
        .expect("LONG_OFFSET_2D: the configurations to invert, e.g. long-offset-1km")
        .split(',')
        .map(|v| v.trim().trim_end_matches(".toml").to_string())
        .filter(|v| !v.is_empty())
        .collect();
    let read = |name: &str| {
        let text = std::fs::read_to_string(base.join(format!("{name}.toml")))
            .unwrap_or_else(|e| panic!("examples/marmousi2/{name}.toml: {e}"));
        long_offset_in_2d(Config::from_toml(&text).unwrap(), frequency, duration)
    };
    let suffix = frequency.map_or(String::new(), |f| format!("-{f}hz"))
        + &duration.map_or(String::new(), |d| format!("-{d}s"));
    let one_km_cfg = read("long-offset-1km");
    let mut case = Case {
        start: one_km_cfg.clone(),
        truth: read("long-offset-true"),
        bands: long_offset_case(&base).bands,
        base: base.clone(),
    };
    let t = Instant::now();
    let observed = case.record();
    println!(
        "the 2D truth's {} shots{}, {} s long, recorded in {:.0} s",
        observed.len(),
        frequency.map_or(String::new(), |f| format!(" at {f} Hz")),
        case.truth.time.duration,
        t.elapsed().as_secs_f64()
    );
    let truth = case.model(&case.truth);
    let one_km = case.model(&one_km_cfg);
    for variant in variants {
        let t = Instant::now();
        let cfg = read(&variant);
        case.start = cfg.clone();
        let start = case.model(&cfg);
        let (reference, against) = if variant.ends_with("-tomo") {
            region_table(
                &case,
                &format!("{variant}, its start"),
                &start,
                &one_km,
                &truth,
            );
            (&one_km, ", against the 1 km start")
        } else {
            (&start, "")
        };
        let settings = cfg.inversion.clone().expect("an [inversion] section");
        let mut inv = Inversion::new(
            &cfg,
            start.clone(),
            observed.clone(),
            &settings,
            compute_2d(),
        )
        .unwrap();
        let name = format!("{variant}{suffix}");
        let out = PathBuf::from("out/marmousi2/2d").join(&name);
        println!(
            "{name} in 2D: {} unknowns; misfit {:.6e}",
            inv.unknowns(),
            inv.misfit()
        );
        inv.write_outputs(&out, None).unwrap();
        let stages = inv.stages().to_vec();
        let mut iterations = 0;
        for (s, stage) in stages.iter().enumerate() {
            if s > 0 {
                inv.begin_stage(s).unwrap();
                inv.write_outputs(&out, None).unwrap();
            }
            let first = inv.misfit();
            println!(
                "stage {}: {} misfit{}, {} iteration(s); misfit {first:.6e}",
                s + 1,
                stage.misfit.unwrap_or_default().name(),
                stage
                    .max_frequency
                    .map_or(String::new(), |f| format!(" below {f} Hz")),
                stage.iterations
            );
            for _ in 0..stage.iterations {
                let Some(it) = inv.iterate().unwrap() else {
                    println!("no step lowers the misfit further; ending the stage");
                    break;
                };
                iterations += 1;
                println!(
                    "iteration {:>3}: misfit {:.6e} ({:.1}% of the stage's start), step {:.2} \
                     after {} trial(s), largest change {:.1}%, {:.0} s",
                    it.iteration,
                    it.misfit,
                    100.0 * it.misfit / first,
                    it.step,
                    it.trials,
                    100.0 * it.largest_change,
                    t.elapsed().as_secs_f64()
                );
                inv.write_outputs(&out, None).unwrap();
                if iterations % 5 == 0 {
                    write_model(&out.join(format!("it{iterations}")), inv.model());
                    let label = format!("{name} in 2D, iteration {iterations}{against}");
                    region_table(&case, &label, inv.model(), reference, &truth);
                }
            }
        }
        if iterations % 5 != 0 {
            let label = format!("{name} in 2D, as it ends ({iterations} iterations){against}");
            region_table(&case, &label, inv.model(), reference, &truth);
        }
        println!("{name} in 2D: {:.0} s", t.elapsed().as_secs_f64());
    }
}

/// The record of `long_offset_2d_ladder`, s: the diving S wave crosses 9 km within it (the
/// log's "How long the record is").
const LADDER_DURATION: f64 = 14.0;
/// Petrov & Newman's (2017) offset ladder on elastic Marmousi-2: each rung's largest offset
/// (m) and the rate (per second) at which its time damping decays from the first breaks.
const LADDER: [(f64, f64); 4] = [(5000.0, 3.0), (6200.0, 2.0), (7500.0, 1.0), (9000.0, 0.5)];
/// Iterations in each of the ladder's stages.
const LADDER_ITERATIONS: usize = 3;
/// Petrov & Newman's floor on Marmousi-2's vs, m/s.
const VS_FLOOR: f64 = 1000.0;
/// Where the floor raises vs, vp is raised to at least this times the floor, so that λ stays
/// positive with room (Marmousi2 has solid nodes slower than √2 × 1000 m/s).
const VP_OVER_FLOOR: f64 = 1.5;

/// One of `long_offset_2d_ladder`'s inversions.
struct Ladder {
    name: &'static str,
    /// Petrov & Newman's model and start: vs floored at `VS_FLOOR`, a 3 Hz Ricker, a start
    /// growing linearly with depth; else the survey's truth, its 1.2 Hz Ricker and the 1 km
    /// start.
    floored: bool,
    /// Up the ladder and back; else every offset to the ladder's last at once, undamped, as
    /// many iterations in all.
    ladder: bool,
    /// Each rung's traces damped in time from the first breaks.
    damped: bool,
    /// The low-pass corners each rung goes through, low to high (None: as recorded).
    bands: &'static [Option<f64>],
}

const LADDERS: [Ladder; 4] = [
    Ladder {
        name: "floored",
        floored: true,
        ladder: true,
        damped: true,
        bands: &[Some(1.5), Some(3.0), Some(6.0)],
    },
    Ladder {
        name: "floored-ladder",
        floored: true,
        ladder: true,
        damped: false,
        bands: &[Some(1.5), Some(3.0), Some(6.0)],
    },
    Ladder {
        name: "floored-all",
        floored: true,
        ladder: false,
        damped: false,
        bands: &[Some(1.5), Some(3.0), Some(6.0)],
    },
    Ladder {
        name: "1km",
        floored: false,
        ladder: true,
        damped: true,
        bands: &[Some(1.5), None],
    },
];

/// Petrov & Newman's (2017) recipe for long offsets, on the long-offset survey cut to 2D
/// (`long_offset_in_2d`) with a 14 s record: an offset ladder of 5, 6.2, 7.5 and 9 km, each
/// rung's traces damped in time from their first breaks at 3, 2, 1 and 0.5 per second and
/// gone through from low frequencies to high, then once more at 9 km and 0.5 per second (their
/// "reverse loop"). With every offset to 9 km at once they stalled at 40% of the misfit; with
/// the ladder they reached under 4%. Each variant named in `LADDER` (comma-separated, from
/// `floored`, `floored-ladder`, `floored-all`, `1km`; all four by default):
///
/// - `floored`: their model and start, as far as they say: Marmousi2's vs raised to 1000 m/s
///   (vp to 1.5 times that where it was slower), a 3 Hz Ricker for their 1.5–6 Hz, a start
///   growing linearly with depth below the seabed (vp 1500 to 2500 m/s and vs 1000 to
///   1600 m/s over the model's 3.5 km; the water and density the 1 km start's), bands to 1.5,
///   3 and 6 Hz in each rung.
/// - `floored-ladder`: the same ladder undamped, as our ladder without damping was
///   (`long-offset-1km-grow`), to tell the ladder's share from the damping's.
/// - `floored-all`: their failure, the same with every offset to 9 km at once and undamped.
/// - `1km`: the ladder and damping alone on our problem: the survey's truth, its 1.2 Hz
///   Ricker, the 1 km start, bands to 1.5 Hz and as recorded.
///
/// The damping is an exponential mute after a straight line, one per rung, fitted to the
/// observed traces' first breaks within the rung's offsets (`ladder_line`); the rung's offset is a
/// mute sparing it (`offset_cut`). Prints the lines, each iteration, `region_table` against
/// the variant's own start every five iterations and at the end, and the relative RMS error
/// against the truth by depth band (`relative_rms`), so that variants from different starts
/// compare; outputs in `out/marmousi2/2d/ladder-<variant>`.
#[test]
#[ignore = "a study: `LADDER=<variants> just marmousi2-study long_offset_2d_ladder` (hours a variant; `LONG_OFFSET_2D_DEVICE=cuda` for a card)"]
fn long_offset_2d_ladder() {
    let base = PathBuf::from("examples/marmousi2");
    let wanted: Vec<String> = std::env::var("LADDER")
        .unwrap_or_else(|_| "floored,floored-ladder,floored-all,1km".into())
        .split(',')
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .collect();
    for name in &wanted {
        let variant = LADDERS
            .iter()
            .find(|l| l.name == name)
            .unwrap_or_else(|| panic!("LADDER: {name} is none of {:?}", LADDERS.map(|l| l.name)));
        let t = Instant::now();
        let frequency = variant.floored.then_some(3.0);
        let read = |name: &str| {
            let text = std::fs::read_to_string(base.join(format!("{name}.toml"))).unwrap();
            long_offset_in_2d(
                Config::from_toml(&text).unwrap(),
                frequency,
                Some(LADDER_DURATION),
            )
        };
        let mut cfg = read("long-offset-1km");
        let truth_cfg = read("long-offset-true");
        let case = Case {
            start: cfg.clone(),
            truth: truth_cfg.clone(),
            bands: long_offset_case(&base).bands,
            base: base.clone(),
        };
        let one_km = case.model(&cfg);
        let mut truth = case.model(&truth_cfg);
        let start = if variant.floored {
            let (raised, vp_raised) = floor_vs(&mut truth);
            println!(
                "ladder-{name}: vs raised to {VS_FLOOR} m/s at {raised} nodes, vp with it at \
                 {vp_raised}"
            );
            linear_start(&truth, &one_km)
        } else {
            one_km.clone()
        };
        let observed: Vec<Observed> = (0..truth_cfg.sources.len())
            .map(|s| {
                let mut sim =
                    Simulation::with_model(&truth_cfg.shot(s).unwrap(), truth.clone()).unwrap();
                sim.run(None, false).unwrap();
                sim.receivers.traces.into()
            })
            .collect();
        println!(
            "ladder-{name}: the truth's {} shots recorded in {:.0} s",
            observed.len(),
            t.elapsed().as_secs_f64()
        );
        let period = 1.0 / frequency.unwrap_or(1.2);
        let picks = onsets(&cfg, &observed);
        let lines: Vec<(f64, f64)> = LADDER
            .iter()
            .map(|&(offset, rate)| {
                let (v, d, lead) = ladder_line(&picks, offset, period);
                let against = if lead <= 0.0 {
                    format!("every first break at least {:.3} s before it", -lead)
                } else {
                    format!(
                        "a first break {lead:.3} s after it, {:.0}% of that onset kept",
                        100.0 * (-lead * rate).exp()
                    )
                };
                println!(
                    "ladder-{name}: to {:.1} km, damped from t = |x| / {v:.0} m/s + {d:.3} s, \
                     {against}",
                    offset / 1000.0
                );
                (v, d)
            })
            .collect();
        let stages = ladder_stages(variant, &lines);
        let mut settings = cfg.inversion.clone().expect("an [inversion] section");
        settings.iterations = None;
        settings.stages = stages;
        cfg.inversion = Some(settings.clone());
        let case = Case {
            start: cfg.clone(),
            ..case
        };
        let mut inv =
            Inversion::new(&cfg, start.clone(), observed, &settings, compute_2d()).unwrap();
        let label = format!("ladder-{name}");
        let out = PathBuf::from("out/marmousi2/2d").join(&label);
        println!(
            "{label} in 2D: {} unknowns; misfit {:.6e}",
            inv.unknowns(),
            inv.misfit()
        );
        relative_rms(&case, &format!("{label}, its start"), &start, &truth);
        inv.write_outputs(&out, None).unwrap();
        let stages = inv.stages().to_vec();
        let mut iterations = 0;
        for (s, stage) in stages.iter().enumerate() {
            if s > 0 {
                inv.begin_stage(s).unwrap();
                inv.write_outputs(&out, None).unwrap();
            }
            let first = inv.misfit();
            println!(
                "stage {}: misfit{}, {} iteration(s); misfit {first:.6e}",
                s + 1,
                stage
                    .max_frequency
                    .map_or(String::new(), |f| format!(" below {f} Hz")),
                stage.iterations
            );
            for _ in 0..stage.iterations {
                let Some(it) = inv.iterate().unwrap() else {
                    println!("no step lowers the misfit further; ending the stage");
                    break;
                };
                iterations += 1;
                println!(
                    "iteration {:>3}: misfit {:.6e} ({:.1}% of the stage's start), step {:.2} \
                     after {} trial(s), largest change {:.1}%, {:.0} s",
                    it.iteration,
                    it.misfit,
                    100.0 * it.misfit / first,
                    it.step,
                    it.trials,
                    100.0 * it.largest_change,
                    t.elapsed().as_secs_f64()
                );
                inv.write_outputs(&out, None).unwrap();
                if iterations % 5 == 0 {
                    write_model(&out.join(format!("it{iterations}")), inv.model());
                    let at = format!("{label} in 2D, iteration {iterations}");
                    region_table(&case, &at, inv.model(), &start, &truth);
                }
            }
        }
        let at = format!("{label} in 2D, as it ends ({iterations} iterations)");
        region_table(&case, &at, inv.model(), &start, &truth);
        relative_rms(&case, &at, inv.model(), &truth);
        println!("{label} in 2D: {:.0} s", t.elapsed().as_secs_f64());
    }
}

/// `variant`'s stages, given each rung's damping line (`ladder_line`): up the ladder and
/// once more at its last rung, each rung through `variant.bands`, damped if `variant` is; or,
/// off the ladder, each band with every offset to the last rung's at once, undamped, for as
/// many iterations.
fn ladder_stages(variant: &Ladder, lines: &[(f64, f64)]) -> Vec<StageConfig> {
    let last = LADDER.len() - 1;
    if !variant.ladder {
        return variant
            .bands
            .iter()
            .map(|&band| StageConfig {
                max_frequency: band,
                iterations: (LADDER.len() + 1) * LADDER_ITERATIONS,
                misfit: None,
                mutes: vec![offset_cut(LADDER[last].0)],
                offset_gain: None,
            })
            .collect();
    }
    (0..LADDER.len())
        .chain([last])
        .flat_map(|r| {
            let (offset, rate) = LADDER[r];
            variant.bands.iter().map(move |&band| StageConfig {
                max_frequency: band,
                iterations: LADDER_ITERATIONS,
                misfit: None,
                mutes: if variant.damped {
                    vec![offset_cut(offset), damping(lines[r], 1.0 / rate)]
                } else {
                    vec![offset_cut(offset)]
                },
                offset_gain: None,
            })
        })
        .collect()
}

/// The ladder's stages are what Petrov & Newman's recipe and its control mean, with as many
/// iterations in all, their mutes keep what they should, and a rung's line runs behind the
/// first breaks it is fitted to.
#[test]
fn the_ladders_stages_mutes_and_lines() {
    let lines = [(3000.0, 0.4); LADDER.len()];
    for (name, stages, iterations) in [
        ("floored", 15, 45),
        ("floored-ladder", 15, 45),
        ("floored-all", 3, 45),
        ("1km", 10, 30),
    ] {
        let variant = LADDERS.iter().find(|l| l.name == name).unwrap();
        let s = ladder_stages(variant, &lines);
        assert_eq!(s.len(), stages, "{name}");
        assert_eq!(
            s.iter().map(|s| s.iterations).sum::<usize>(),
            iterations,
            "{name}"
        );
        let mutes = if variant.damped { 2 } else { 1 };
        assert!(s.iter().all(|s| s.mutes.len() == mutes), "{name}");
    }
    let cut = offset_cut(5000.0);
    for (offset, weight) in [
        (0.0, 1.0),
        (-4999.0, 1.0),
        (5000.0, 1.0),
        (5250.0, 0.0),
        (-6000.0, 0.0),
    ] {
        for t in [0.0, 3.0, 13.0] {
            assert_eq!(mute_weight(&cut, t, offset), weight, "{offset} m at {t} s");
        }
    }
    assert!((mute_weight(&cut, 3.0, 5125.0) - 0.5).abs() < 1e-12);
    let damped = damping((3000.0, 0.4), 0.5);
    assert_eq!(mute_weight(&damped, 1.4, 3000.0), 1.0);
    assert!((mute_weight(&damped, 1.9, -3000.0) - (-1.0f64).exp()).abs() < 1e-12);
    // First breaks of a 2.5 km/s refraction from 0.3 s, picked half a sample off here and there.
    let picks: Vec<(f64, f64)> = (1..=40)
        .map(|r| {
            let x = 250.0 * r as f64;
            (x, x / 2500.0 + 0.3 + if r % 3 == 0 { 0.001 } else { 0.0 })
        })
        .collect();
    let (v, d, lead) = ladder_line(&picks, 6000.0, 0.25);
    assert!((v - 2500.0).abs() <= 10.0, "{v}");
    assert!(lead < -0.24, "{lead}");
    for &(x, t) in picks.iter().filter(|p| p.0 <= 6000.0) {
        let line = x / v + d;
        assert!(
            line >= t && line <= t + 0.25 + 1e-12,
            "{x} m: {t} s against {line} s"
        );
    }
}

/// Raises `m`'s solid vs to `VS_FLOOR`, and vp to `VP_OVER_FLOOR` times it where that was
/// slower: how many nodes' vs, and how many of those nodes' vp.
fn floor_vs(m: &mut Model) -> (usize, usize) {
    let (mut raised, mut vp_raised) = (0, 0);
    let least_vp = (VP_OVER_FLOOR * VS_FLOOR) as f32;
    for n in 0..m.vs.len() {
        if m.vs[n] > 0.0 && m.vs[n] < VS_FLOOR as f32 {
            m.vs[n] = VS_FLOOR as f32;
            raised += 1;
            if m.vp[n] < least_vp {
                m.vp[n] = least_vp;
                vp_raised += 1;
            }
        }
    }
    (raised, vp_raised)
}

/// Petrov & Newman's start on `truth`'s grid: in the solid (where the truth's vs is above 0),
/// vp and vs growing linearly with depth from 1500 and 1000 m/s at the surface to 2500 and
/// 1600 m/s at the grid's bottom; elsewhere, and density everywhere, `water`'s values.
fn linear_start(truth: &Model, water: &Model) -> Model {
    let g = truth.grid;
    let depth = (g.n[2] - 1) as f64 * g.h[2];
    let mut m = water.clone();
    for k in 0..g.n[2] {
        let s = k as f64 * g.h[2] / depth;
        for j in 0..g.n[1] {
            for i in 0..g.n[0] {
                let n = g.interior_idx(i, j, k);
                if truth.vs[n] > 0.0 {
                    m.vp[n] = (1500.0 + 1000.0 * s) as f32;
                    m.vs[n] = (1000.0 + 600.0 * s) as f32;
                }
            }
        }
    }
    m
}

/// Every shot's first breaks in `observed` (the onsets the tomography's first version
/// picked, `TOMOGRAPHIES[0]`), as (offset, time) pairs, the offsets unsigned.
fn onsets(cfg: &Config, observed: &[Observed]) -> Vec<(f64, f64)> {
    use tomography::first_arrival;
    use vibe_rations::fft::Fft;
    let receivers = cfg.receivers.positions().unwrap().len();
    let interval = cfg.time.dt.unwrap();
    let quiet = (QUIET_SECONDS / interval) as usize;
    let width = (PEAK_WIDTH / interval).round() as usize;
    let picks = TOMOGRAPHIES[0].picks;
    let mut pairs = Vec::new();
    for (s, o) in observed.iter().enumerate() {
        let x = offsets(&cfg.shot(s).unwrap()).unwrap();
        let samples = o.traces[0].len() / receivers;
        let fft = Fft::at_least(2 * samples);
        for (r, &x) in x.iter().enumerate() {
            let c = |k: usize| &o.traces[k][r * samples..(r + 1) * samples];
            let arrival = first_arrival(
                &[c(0), c(1)],
                interval,
                picks.fraction,
                quiet,
                picks.margin,
                width,
                &fft,
            );
            if let Some(a) = arrival {
                pairs.push((x.abs(), a.onset));
            }
        }
    }
    pairs
}

/// The line t = x / v + d where a rung's damping begins: among the lines no more than `late`
/// (the wavelet's period: its main lobe, from onset past peak) after any first break within
/// `offset`, the one whose largest lead on a first break is least, since a line before a first
/// break damps that arrival itself. (v, d, that lead).
fn ladder_line(picks: &[(f64, f64)], offset: f64, late: f64) -> (f64, f64, f64) {
    let within: Vec<(f64, f64)> = picks.iter().copied().filter(|p| p.0 <= offset).collect();
    assert!(!within.is_empty(), "no first breaks within {offset} m");
    let mut best = (0.0, 0.0, f64::INFINITY);
    for v in (140..=800).map(|v| v as f64 * 10.0) {
        let d = within
            .iter()
            .map(|&(x, t)| t + late - x / v)
            .fold(f64::INFINITY, f64::min);
        let worst = within
            .iter()
            .map(|&(x, t)| t - x / v - d)
            .fold(f64::NEG_INFINITY, f64::max);
        if worst < best.2 {
            best = (v, d, worst);
        }
    }
    best
}

/// A mute keeping every trace within `offset` of its shot, gone over 250 m beyond.
fn offset_cut(offset: f64) -> MuteConfig {
    toml::from_str(&format!(
        "keep = \"before\"\ndelay = -1.0\ntaper = 0.01\nspare = [{}, {offset}]\nspare_taper = 250.0",
        -offset
    ))
    .unwrap()
}

/// Time damping exp(-(t - t₀) / `tau`) after the line t₀ = x / v + d.
fn damping((v, d): (f64, f64), tau: f64) -> MuteConfig {
    toml::from_str(&format!(
        "keep = \"before\"\nvelocity = {v}\ndelay = {d}\ntaper = {tau}\nshape = \"exponential\""
    ))
    .unwrap()
}

/// By depth band, `m`'s RMS relative error against `truth` in vp and vs over the free nodes,
/// which compares variants from different starts.
fn relative_rms(case: &Case, label: &str, m: &Model, truth: &Model) {
    let bands = case.banded(m);
    let rms = |a: &[f32], t: &[f32], nodes: &[usize]| {
        let sum: f64 = nodes
            .iter()
            .map(|&n| ((a[n] - t[n]) as f64 / t[n] as f64).powi(2))
            .sum();
        (sum / nodes.len().max(1) as f64).sqrt()
    };
    let cells: Vec<String> = case
        .bands
        .iter()
        .zip(&bands)
        .map(|(band, nodes)| {
            format!(
                "{:.0}–{:.0}: vp {:.3}, vs {:.3}",
                band[0],
                band[1],
                rms(&m.vp, &truth.vp, nodes),
                rms(&m.vs, &truth.vs, nodes)
            )
        })
        .collect();
    println!(
        "{label}: RMS relative error by depth (m): {}",
        cells.join(" | ")
    );
}

/// The long-offset survey's offsets in three groups, as mutes: within 4.5 km (as
/// `long-offset-near.toml`), 4.5–9 km, and beyond 9 km.
fn offset_groups() -> Vec<(&'static str, Vec<MuteConfig>)> {
    let mute = |keep: &str, delay: f64| -> MuteConfig {
        toml::from_str(&format!(
            "keep = \"{keep}\"\nvelocity = 50.0\ndelay = {delay}\ntaper = 0.42"
        ))
        .unwrap()
    };
    vec![
        ("within 4.5 km", vec![mute("after", -90.0)]),
        (
            "4.5-9 km",
            vec![mute("before", -90.0), mute("after", -180.0)],
        ),
        ("beyond 9 km", vec![mute("before", -180.0)]),
    ]
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// What the Hessian says of each offset group's data at a start, in 2D: is the L2 misfit of
/// those traces curved upwards along the way down its gradient and along the way to the
/// truth? Where the data are a cycle off, the second-order part of the Hessian, which
/// correlates the residuals, can outweigh the Gauss–Newton part, and the full curvature turns
/// negative along the true update (the SEG 2018 poster's survey, the research log of
/// 2026-11-27): one product along the gradient, which needs no truth, might then tell which
/// data to leave out until the model has come closer. Each start named in
/// `LONG_OFFSET_2D_STARTS` (default `long-offset-1km,long-offset-1km-tomo,long-offset`),
/// with its own `[inversion]` (L2, its stages dropped) and each group's mutes
/// (`offset_groups`): the misfit, the slope g·d and, for d down the gradient and d towards
/// the truth (m_true/m₀ - 1 on the free nodes), dᵀGd, dᵀHd and their ratio, each per |d|².
/// A Gauss–Newton and a full product per direction: about 15 gradients a group.
#[test]
#[ignore = "a study: `just marmousi2-study long_offset_2d_curvature` (hours on six cores)"]
fn long_offset_2d_curvature() {
    let base = PathBuf::from("examples/marmousi2");
    let starts: Vec<String> = std::env::var("LONG_OFFSET_2D_STARTS")
        .unwrap_or("long-offset-1km,long-offset-1km-tomo,long-offset".into())
        .split(',')
        .map(|v| v.trim().trim_end_matches(".toml").to_string())
        .filter(|v| !v.is_empty())
        .collect();
    let read = |name: &str| {
        let text = std::fs::read_to_string(base.join(format!("{name}.toml")))
            .unwrap_or_else(|e| panic!("examples/marmousi2/{name}.toml: {e}"));
        long_offset_in_2d(Config::from_toml(&text).unwrap(), None, None)
    };
    let mut case = Case {
        start: read("long-offset-1km"),
        truth: read("long-offset-true"),
        bands: long_offset_case(&base).bands,
        base: base.clone(),
    };
    let t = Instant::now();
    let observed = case.record();
    let truth = case.model(&case.truth);
    println!(
        "the 2D truth's {} shots recorded in {:.0} s",
        observed.len(),
        t.elapsed().as_secs_f64()
    );
    for name in starts {
        let cfg = read(&name);
        case.start = cfg.clone();
        let start = case.model(&cfg);
        for (group, mutes) in offset_groups() {
            let mut settings = cfg.inversion.clone().expect("an [inversion] section");
            settings.stages.clear();
            settings.misfit = Default::default();
            settings.iterations = Some(1);
            settings.mutes = mutes;
            let inv = Inversion::new(
                &cfg,
                start.clone(),
                observed.clone(),
                &settings,
                compute_2d(),
            )
            .unwrap();
            let g = inv.gradient().to_vec();
            let mut towards = Vec::with_capacity(g.len());
            for (p, nodes) in inv.free() {
                let (m0, m) = (start.values(*p), truth.values(*p));
                towards.extend(nodes.iter().map(|&n| m[n] as f64 / m0[n] as f64 - 1.0));
            }
            let down: Vec<f64> = g.iter().map(|x| -x).collect();
            println!(
                "{name} in 2D, offsets {group}: misfit {:.6e}, {:.0} s",
                inv.misfit(),
                t.elapsed().as_secs_f64()
            );
            for (way, d) in [("down the gradient", down), ("towards the truth", towards)] {
                let dd = dot(&d, &d);
                let slope = dot(&g, &d);
                let gn = dot(&d, &inv.gauss_newton_product(inv.model(), &d).unwrap()) / dd;
                let full = dot(&d, &inv.hessian_product(inv.model(), &d).unwrap()) / dd;
                println!(
                    "  {way:>18}: slope g·d/|d| {:+.4e}, dᵀGd/|d|² {gn:.4e}, dᵀHd/|d|² \
                     {full:+.4e}, H/G {:+.3}, {:.0} s",
                    slope / dd.sqrt(),
                    full / gn,
                    t.elapsed().as_secs_f64()
                );
            }
        }
    }
}

/// A trace whose first arrival is further off than this joins `long_offset_2d_admitted`'s L2
/// stages only once a later round finds it closer: a quarter of the 1.2 Hz Ricker's period,
/// half the lag at which L2 fits it a cycle off.
const ADMIT_LAG: f64 = HALF_PERIOD / 2.0;
/// How many receivers either side the admitted offsets' running median of |Δt| takes.
const ADMIT_SPREAD: usize = 5;

/// For each shot, the offsets either side of its source out to which the first arrivals lie
/// within `ADMIT_LAG` of the observed ones: walking out from the source, up to the first
/// receiver where the median of |Δt| over `ADMIT_SPREAD` receivers either side reaches it (a
/// failed pick counting as too far), as [left, right] in metres, both positive.
fn admitted_offsets(cfg: &Config, shifts: &[Vec<Option<f64>>]) -> Vec<[f64; 2]> {
    let receivers = cfg.receivers.positions().unwrap();
    cfg.sources
        .iter()
        .zip(shifts)
        .map(|(source, shifts)| {
            let x0 = source.position[0];
            let far = |r: usize| -> bool {
                let lo = r.saturating_sub(ADMIT_SPREAD);
                let hi = (r + ADMIT_SPREAD + 1).min(shifts.len());
                let mut around: Vec<f64> = shifts[lo..hi]
                    .iter()
                    .map(|d| d.map_or(f64::INFINITY, f64::abs))
                    .collect();
                around.sort_by(f64::total_cmp);
                around[around.len() / 2] >= ADMIT_LAG
            };
            let side = |order: &mut dyn Iterator<Item = usize>| -> f64 {
                let mut reach = 0.0;
                for r in order {
                    if far(r) {
                        break;
                    }
                    reach = (receivers[r][0] - x0).abs();
                }
                reach
            };
            let left = side(&mut (0..receivers.len()).rev().filter(|&r| receivers[r][0] < x0));
            let right = side(&mut (0..receivers.len()).filter(|&r| receivers[r][0] >= x0));
            [left, right]
        })
        .collect()
}

/// Mutes that keep only each shot's admitted offsets (`admitted_offsets`): per shot, a mute
/// of the whole record sparing [-left, right], coming in over 250 m beyond them.
fn admission_mutes(admitted: &[[f64; 2]]) -> Vec<MuteConfig> {
    admitted
        .iter()
        .enumerate()
        .map(|(s, [left, right])| {
            toml::from_str(&format!(
                "keep = \"before\"\ndelay = -1.0\ntaper = 0.42\nshot = {s}\n\
                 spare = [{}, {right}]\nspare_taper = 250.0",
                -left
            ))
            .unwrap()
        })
        .collect()
}

/// `admitted_offsets` walks out from each source to where the lags grow past a quarter
/// period, over a lone wild pick and a failed one, and stops at a grid's end.
#[test]
fn admission_stops_where_the_lags_grow() {
    let text = std::fs::read_to_string("examples/marmousi2/long-offset-1km.toml").unwrap();
    let cfg = long_offset_in_2d(Config::from_toml(&text).unwrap(), None, None);
    let receivers = cfg.receivers.positions().unwrap();
    let shifts: Vec<Vec<Option<f64>>> = cfg
        .sources
        .iter()
        .map(|source| {
            receivers
                .iter()
                .enumerate()
                .map(|(r, x)| {
                    let offset = (x[0] - source.position[0]).abs();
                    match r {
                        100 => Some(0.6),
                        200 => None,
                        _ if offset < 3000.0 => Some(0.05),
                        _ => Some(0.3),
                    }
                })
                .collect()
        })
        .collect();
    let admitted = admitted_offsets(&cfg, &shifts);
    // The first shot sits over the first receiver, the fifth in the middle.
    assert_eq!(admitted[0], [0.0, 2975.0]);
    assert_eq!(admitted[4], [2975.0, 2975.0]);
    let mutes = admission_mutes(&admitted);
    assert_eq!(mutes[4].shot, Some(4));
    assert_eq!(mutes[4].spare, Some([-2975.0, 2975.0]));
}

/// Offset continuation driven by the data, in 2D: rounds of stages from the 1 km start
/// (`long-offset-1km-shift.toml`, cut to 2D), each L2 stage keeping only the traces whose
/// first arrival the model at its start puts within a quarter period of the observed one
/// (`admitted_offsets`, by the tomography's peak picks, `CHECK_PICKS`), so that the offsets
/// grow as the model comes closer rather than at offsets fixed beforehand (`-grow`). The
/// rounds are `LONG_OFFSET_2D_ROUNDS`, e.g. `tt:5,l2:5,tt:5,l2:5` (the default): `tt` the
/// time shifts of the first arrivals on every trace, as `-shift`'s first stage, and `l2` an
/// admitted L2 stage, each for that many iterations, L-BFGS afresh in each, as stages are.
/// Prints, before each L2 stage, the admitted offsets and how the lags stand, and after
/// each stage the region table against the 1 km start; writes the models to
/// `out/marmousi2/2d/admitted-<rounds>/stage-<n>`.
#[test]
#[ignore = "a study: `just marmousi2-study long_offset_2d_admitted` (about an hour on six cores)"]
fn long_offset_2d_admitted() {
    use vibe_rations::config::MisfitKind;
    let base = PathBuf::from("examples/marmousi2");
    let rounds_text =
        std::env::var("LONG_OFFSET_2D_ROUNDS").unwrap_or("tt:5,l2:5,tt:5,l2:5".into());
    let rounds: Vec<(MisfitKind, usize)> = rounds_text
        .split(',')
        .map(|r| {
            let (kind, n) = r.trim().split_once(':').expect("rounds like tt:5,l2:5");
            let kind = match kind {
                "tt" => MisfitKind::Traveltime,
                "l2" => MisfitKind::L2,
                other => panic!("{other}: a round is tt or l2"),
            };
            (kind, n.parse().expect("a round's iterations"))
        })
        .collect();
    let read = |name: &str| {
        let text = std::fs::read_to_string(base.join(format!("{name}.toml"))).unwrap();
        long_offset_in_2d(Config::from_toml(&text).unwrap(), None, None)
    };
    let cfg = read("long-offset-1km-shift");
    let case = Case {
        start: cfg.clone(),
        truth: read("long-offset-true"),
        bands: long_offset_case(&base).bands,
        base: base.clone(),
    };
    let t = Instant::now();
    let observed = case.record();
    let truth = case.model(&case.truth);
    let start = case.model(&cfg);
    let settings = cfg.inversion.clone().expect("an [inversion] section");
    let first_arrivals = settings.stages[0].clone();
    assert_eq!(first_arrivals.misfit, Some(MisfitKind::Traveltime));
    let name = format!("admitted-{}", rounds_text.replace([':', ','], "-"));
    let out = PathBuf::from("out/marmousi2/2d").join(&name);
    println!(
        "{name} in 2D: the truth's {} shots recorded in {:.0} s",
        observed.len(),
        t.elapsed().as_secs_f64()
    );
    let mut model = start.clone();
    let mut iterations = 0;
    for (n, &(kind, count)) in rounds.iter().enumerate() {
        let stage = if kind == MisfitKind::Traveltime {
            StageConfig {
                iterations: count,
                ..first_arrivals.clone()
            }
        } else {
            let shots: Vec<Observed> = (0..cfg.sources.len())
                .map(|s| {
                    let mut sim =
                        Simulation::with_model(&cfg.shot(s).unwrap(), model.clone()).unwrap();
                    sim.run(None, false).unwrap();
                    sim.receivers.traces.into()
                })
                .collect();
            let shifts: Vec<Vec<Option<f64>>> = observed
                .iter()
                .zip(&shots)
                .map(|(o, y)| shot_shifts(&cfg, o, y, CHECK_PICKS))
                .collect();
            let all: Vec<Option<f64>> = shifts.iter().flatten().copied().collect();
            let picked: Vec<f64> = all.iter().flatten().copied().collect();
            let rms = (picked.iter().map(|d| d * d).sum::<f64>() / picked.len() as f64).sqrt();
            let admitted = admitted_offsets(&cfg, &shifts);
            println!(
                "stage {}: {} of {} traces picked, rms Δt {rms:.3} s, {} at a quarter period \
                 or more, {} at half or more; admitted offsets (km, left/right) by shot: {}",
                n + 1,
                picked.len(),
                all.len(),
                picked.iter().filter(|d| d.abs() >= ADMIT_LAG).count(),
                picked.iter().filter(|d| d.abs() >= HALF_PERIOD).count(),
                admitted
                    .iter()
                    .map(|[l, r]| format!("{:.1}/{:.1}", l / 1000.0, r / 1000.0))
                    .collect::<Vec<_>>()
                    .join(" ")
            );
            StageConfig {
                max_frequency: None,
                iterations: count,
                misfit: Some(MisfitKind::L2),
                mutes: admission_mutes(&admitted),
                offset_gain: None,
            }
        };
        let mut stage_settings = settings.clone();
        stage_settings.stages = vec![stage];
        let mut inv = Inversion::new(
            &cfg,
            model.clone(),
            observed.clone(),
            &stage_settings,
            compute_2d(),
        )
        .unwrap();
        let first = inv.misfit();
        println!(
            "stage {}: {} misfit, {count} iteration(s); misfit {first:.6e}",
            n + 1,
            inv.stages()[0].misfit.unwrap_or_default().name()
        );
        for _ in 0..count {
            let Some(it) = inv.iterate().unwrap() else {
                println!("no step lowers the misfit further; ending the stage");
                break;
            };
            iterations += 1;
            println!(
                "iteration {iterations:>3}: misfit {:.6e} ({:.1}% of the stage's start), step \
                 {:.2} after {} trial(s), largest change {:.1}%, {:.0} s",
                it.misfit,
                100.0 * it.misfit / first,
                it.step,
                it.trials,
                100.0 * it.largest_change,
                t.elapsed().as_secs_f64()
            );
        }
        model = inv.model().clone();
        write_model(&out.join(format!("stage-{}", n + 1)), &model);
        let label = format!(
            "{name} in 2D, after stage {} ({iterations} iterations)",
            n + 1
        );
        region_table(&case, &label, &model, &start, &truth);
    }
    println!("{name} in 2D: {:.0} s", t.elapsed().as_secs_f64());
}

/// Where `tomography_start` reads the 1 km start's own traces: `vibe-rations run --shots
/// --out out/marmousi2/long-offset-1km-shots examples/marmousi2/long-offset-1km.toml`.
const START_SHOTS: &str = "out/marmousi2/long-offset-1km-shots";
/// How a receiver's first arrival is picked, in the observed traces and a start's alike:
/// where the envelope of vx and vz together first reaches `fraction` of its largest, or
/// `margin` times the numerical noise of its first `QUIET_SECONDS`, whichever is higher; and
/// whether the times compared are those onsets or the envelope's first peak after each (the
/// largest within `PEAK_WIDTH` either side).
#[derive(Clone, Copy, Debug)]
struct Picks {
    fraction: f64,
    margin: f64,
    peaks: bool,
}

/// The picks `tomography_check` compares every start by, the third version's: low, so that
/// the pick stays on the first arrival where later ones (the seafloor's slow waves) are a
/// thousand times louder (the data are free of noise), and peaks, since an onset moves with
/// the arrival's amplitude (a weaker first arrival in the observed traces crosses the level
/// later in its rise), which biased the second version's Δt by +0.06 to +0.29 s against the
/// 250 m start's eikonal times.
const CHECK_PICKS: Picks = Picks {
    fraction: 1e-3,
    margin: 30.0,
    peaks: true,
};
/// A peak is the envelope's largest within this either side, s (a quarter of the wavelet's
/// period: a ripple on the rise is no peak).
const PEAK_WIDTH: f64 = 0.2;

/// One version of the tomography: its picks, and at most `steps` Gauss–Newton steps, none
/// changing a node's slowness by more than `largest_step`, each tried at that and at up to
/// `halvings` halvings of it.
#[derive(Clone, Copy, Debug)]
struct Tomography {
    picks: Picks,
    steps: usize,
    largest_step: f64,
    halvings: i32,
}

/// The versions tried on 2026-12-13, in order (`TOMOGRAPHY_VERSION=1`, `2` or `3`): onsets at
/// 1e-2 of the envelope's largest in six steps of at most 10%; onsets at 1e-3 or above the
/// noise in twenty of at most 25%; the same picks' peaks likewise. `tomography_check` chose the
/// first (`CHOSEN`), from the data alone, before any inversion ran from it.
const TOMOGRAPHIES: [Tomography; 3] = [
    Tomography {
        picks: Picks {
            fraction: 1e-2,
            margin: 0.0,
            peaks: false,
        },
        steps: 6,
        largest_step: 0.1,
        halvings: 2,
    },
    Tomography {
        picks: Picks {
            fraction: 1e-3,
            margin: 30.0,
            peaks: false,
        },
        steps: 20,
        largest_step: 0.25,
        halvings: 3,
    },
    Tomography {
        picks: CHECK_PICKS,
        steps: 20,
        largest_step: 0.25,
        halvings: 3,
    },
];
/// The version `long-offset-1km-tomo.toml` starts from (1 to 3).
const CHOSEN: usize = 1;
/// No wave reaches a receiver this early: the water's direct wave takes 0.28 s to the
/// nearest, and the wavelet, delayed 1 s, is at 1e-3 of its peak 0.86 s before it.
const QUIET_SECONDS: f64 = 0.1;
/// Picks kept: |Δt| under this, s (beyond it, the first breaks are not of the same arrival).
const LARGEST_SHIFT: f64 = 0.8;
/// Picks kept: within this of the median of the 15 receivers around (an outlier's own), s.
const FROM_THE_MEDIAN: f64 = 0.1;
/// The eikonal's grid: the model's, refined this many times.
const REFINE: usize = 2;
/// The slowness update's Gaussian smoothing, standard deviations along x and z (m).
const TOMOGRAPHY_SMOOTHING: [f64; 2] = [500.0, 250.0];
/// CGLS iterations in each Gauss–Newton step.
const CG_ITERATIONS: usize = 20;
/// Half the 1.2 Hz Ricker's dominant period: a first arrival further off than this is fitted
/// a cycle off by L2.
const HALF_PERIOD: f64 = 0.42;

/// For every shot and receiver of `cfg`, the first arrival's time in the observed traces less
/// that in `synthetic`'s (`run --shots` of a start), as `picks` picks them: None where either
/// pick fails, where |Δt| is `LARGEST_SHIFT` or more, or where it is `FROM_THE_MEDIAN` or more
/// from its neighbours'.
fn first_break_shifts(
    cfg: &Config,
    observed: &Path,
    synthetic: &Path,
    picks: Picks,
) -> Vec<Vec<Option<f64>>> {
    use vibe_rations::config::shot_dir;
    (0..cfg.sources.len())
        .map(|s| {
            let load = |dir: &Path| Observed::load(cfg, &dir.join(shot_dir(s))).unwrap();
            shot_shifts(cfg, &load(observed), &load(synthetic), picks)
        })
        .collect()
}

/// [`first_break_shifts`] for one shot's observed traces `o` and synthetic ones `y`, read
/// from files or held in memory.
fn shot_shifts(cfg: &Config, o: &Observed, y: &Observed, picks: Picks) -> Vec<Option<f64>> {
    use rayon::prelude::*;
    use tomography::first_arrival;
    use vibe_rations::fft::Fft;
    let receivers = cfg.receivers.positions().unwrap().len();
    let samples = o.traces[0].len() / receivers;
    let interval = match &o.times {
        Some(t) => (t[1] - t[0]) as f64,
        None => cfg.time.dt.unwrap(),
    };
    let quiet = (QUIET_SECONDS / interval) as usize;
    let width = (PEAK_WIDTH / interval).round() as usize;
    let fft = Fft::at_least(2 * samples);
    let pick = |d: &Observed, r: usize| {
        let c = |k: usize| &d.traces[k][r * samples..(r + 1) * samples];
        let arrival = first_arrival(
            &[c(0), c(1)],
            interval,
            picks.fraction,
            quiet,
            picks.margin,
            width,
            &fft,
        )?;
        if picks.peaks {
            arrival.peak
        } else {
            Some(arrival.onset)
        }
    };
    let raw: Vec<Option<f64>> = (0..receivers)
        .into_par_iter()
        .map(|r| Some(pick(o, r)? - pick(y, r)?))
        .map(|d| d.filter(|d| d.abs() < LARGEST_SHIFT))
        .collect();
    (0..raw.len())
        .map(|r| {
            let d = raw[r]?;
            let mut around: Vec<f64> = raw[r.saturating_sub(7)..(r + 8).min(raw.len())]
                .iter()
                .flatten()
                .copied()
                .collect();
            around.sort_by(f64::total_cmp);
            let median = around[around.len() / 2];
            ((d - median).abs() < FROM_THE_MEDIAN).then_some(d)
        })
        .collect()
}

/// The long-offset survey's shots and receivers as (x, z) in a section, in metres.
fn section_survey(cfg: &Config) -> (Vec<[f64; 2]>, Vec<[f64; 2]>) {
    let sources = cfg
        .sources
        .iter()
        .map(|s| [s.position[0], s.position[2]])
        .collect();
    let receivers = cfg
        .receivers
        .positions()
        .unwrap()
        .iter()
        .map(|p| [p[0], p[2]])
        .collect();
    (sources, receivers)
}

/// Prints, by offset (bins of 2 km, the last 12–16 km), the mean and rms of `value` and how
/// many it has of all, and how many are `HALF_PERIOD` or more.
fn by_offset(
    label: &str,
    sources: &[[f64; 2]],
    receivers: &[[f64; 2]],
    value: &dyn Fn(usize, usize) -> Option<f64>,
) {
    let bins = [
        0.0, 2000.0, 4000.0, 6000.0, 8000.0, 10000.0, 12000.0, 16001.0,
    ];
    let mut cells = Vec::new();
    for w in bins.windows(2).chain([[0.0, 16001.0].as_slice()]) {
        let (mut sum, mut squares, mut count, mut all, mut skipped) = (0.0, 0.0, 0, 0, 0);
        for (s, source) in sources.iter().enumerate() {
            for (r, receiver) in receivers.iter().enumerate() {
                let offset = (receiver[0] - source[0]).abs();
                if offset >= w[0] && offset < w[1] {
                    all += 1;
                    if let Some(v) = value(s, r) {
                        sum += v;
                        squares += v * v;
                        count += 1;
                        if v.abs() >= HALF_PERIOD {
                            skipped += 1;
                        }
                    }
                }
            }
        }
        let n = count.max(1) as f64;
        cells.push(format!(
            "{:.0}–{:.0} km {:+.3} {:.3} ({count}/{all}, {skipped} ≥ T/2)",
            w[0] / 1000.0,
            w[1].min(16000.0) / 1000.0,
            sum / n,
            (squares / n).sqrt()
        ));
        if w[0] == 0.0 && w[1] == 16001.0 {
            let last = cells.pop().unwrap();
            cells.push(format!("all: {}", &last[last.find(" km ").unwrap() + 4..]));
        }
    }
    println!(
        "{label}, by offset: mean, rms (s; kept/all): {}",
        cells.join(" | ")
    );
}

/// A start for the long-offset survey from first-arrival traveltime tomography
/// (`tomography.rs`), from the start smoothed over 1 km, written to
/// `examples/marmousi2/25m-tomo1000/` as sections for `long-offset-1km-tomo.toml`.
///
/// The data are each trace's first-arrival peak in the observed traces less the same pick in
/// the start's own (`START_SHOTS`), Δt, so that the wavelet's delay cancels; their targets are
/// the start's times along its rays plus Δt. Only vp is inverted, below `fixed_above` and
/// outside the absorbing layers; vs follows at the start's vp/vs, and ρ stays the truth's, as
/// in the inversions. Two models the inversion never sees say how good the picks are: the
/// truth, whose 25 m layers give the eikonal first arrivals along thin fast layers that a
/// 1.2 Hz wave barely carries, and the truth smoothed over 250 m (the other start), nearer
/// what the data see. The error tables say how far the start moved, as
/// `long_offset_by_region` scores the inversions. `tomography_check` then says, from the
/// data alone, how far the new start's first arrivals are from the observed.
///
/// `TOMOGRAPHY_VERSION` picks one of `TOMOGRAPHIES` (`CHOSEN` by default); each writes the same
/// directory. On gauss (2026-12-13), against the 1 km start, by depth under the seafloor's
/// 500–750, 750–1000, 1000–1500 and 1500–2500 m, vp's error ratio over the whole section:
/// the first (the rms Δt from 0.336 to 0.155 s in six steps) 0.37, 0.39, 0.92, 1.05; the
/// second (0.413 to 0.206 s in ten) 0.53, 0.77, 1.02, 1.30; the third (0.261 to 0.129 s in
/// eleven) 0.69, 0.59, 0.65, 1.10. `tomography_check`, by the third's picks, found the
/// first arrivals of 794 traces of 5,769 half a period or more off from the 1 km start, 181
/// from the first version, 868 from the second and 435 from the third (rms 0.261, 0.182,
/// 0.268 and 0.218 s), and 53 from the 250 m start: so the first starts the inversion. The
/// third fits its own picks best and the data's waveforms worse: its rays' times moved by
/// +0.38 s at 6–8 km offset, its traces' first peaks by about 0.6 s.
#[test]
#[ignore = "a study: `just marmousi2-study tomography_start` (minutes, after `run --shots` of the 1 km start)"]
fn tomography_start() {
    use rayon::prelude::*;
    use tomography::{Plane, Rays, Shot, Smoothing, shoot, step};
    use vibe_rations::config::shot_dir;

    let base = PathBuf::from("examples/marmousi2");
    let cfg =
        Config::from_toml(&std::fs::read_to_string(base.join("long-offset-1km.toml")).unwrap())
            .unwrap();
    let shots = PathBuf::from(START_SHOTS);
    if !shots.join(shot_dir(0)).is_dir() {
        println!(
            "no {}: run `vibe-rations run --shots --out {START_SHOTS} \
             examples/marmousi2/long-offset-1km.toml` first",
            shots.display()
        );
        return;
    }
    let case = long_offset_case(&base);
    let start = case.model(&cfg);
    let (smooth, truth) = (case.model(&case.start), case.model(&case.truth));
    let g = start.grid;
    let [nx, ny, nz] = g.n;
    let plane = Plane { nx, nz, h: g.h[0] };
    let iy = ny / 2;
    let section = |v: &[f32]| -> Vec<f64> {
        let mut out = Vec::with_capacity(nx * nz);
        for iz in 0..nz {
            for ix in 0..nx {
                out.push(v[(iz * ny + iy) * nx + ix] as f64);
            }
        }
        out
    };
    let (vp0, vs0) = (section(&start.vp), section(&start.vs));
    let (sources, receivers) = section_survey(&cfg);
    let inversion = cfg.inversion.as_ref().unwrap();
    let version: usize = std::env::var("TOMOGRAPHY_VERSION")
        .map(|v| v.parse().unwrap())
        .unwrap_or(CHOSEN);
    let settings = TOMOGRAPHIES[version - 1];
    println!("version {version}: {settings:?}");
    let shifts = first_break_shifts(
        &cfg,
        &base.join(&inversion.observed),
        &shots,
        settings.picks,
    );

    let slowness = |v: &[f64]| v.iter().map(|v| 1.0 / v).collect::<Vec<_>>();
    let shoot_all = |s: &[f64]| -> Vec<Shot> {
        sources
            .par_iter()
            .map(|&src| shoot(plane, s, REFINE, src, &receivers))
            .collect()
    };
    let s0 = slowness(&vp0);
    let at_start = shoot_all(&s0);
    let at_truth = shoot_all(&slowness(&section(&truth.vp)));
    let at_smooth = shoot_all(&slowness(&section(&smooth.vp)));
    let show = |label: &str, value: &dyn Fn(usize, usize) -> Option<f64>| {
        by_offset(label, &sources, &receivers, value)
    };
    show("t_true - t_start", &|s, r| {
        Some(at_truth[s].0[r] - at_start[s].0[r])
    });
    show("t_250m - t_start", &|s, r| {
        Some(at_smooth[s].0[r] - at_start[s].0[r])
    });
    show("Δt, the picks", &|s, r| shifts[s][r]);
    show("Δt - (t_true - t_start)", &|s, r| {
        Some(shifts[s][r]? - (at_truth[s].0[r] - at_start[s].0[r]))
    });
    show("Δt - (t_250m - t_start)", &|s, r| {
        Some(shifts[s][r]? - (at_smooth[s].0[r] - at_start[s].0[r]))
    });

    let targets: Vec<Vec<Option<f64>>> = (0..sources.len())
        .map(|s| {
            (0..receivers.len())
                .map(|r| Some(at_start[s].0[r] + shifts[s][r]?))
                .collect()
        })
        .collect();
    let residuals = |shot: &[Shot]| {
        let mut rows = Vec::new();
        let mut r = Vec::new();
        for (s, (times, rays)) in shot.iter().enumerate() {
            for (k, (t, row)) in times.iter().zip(rays).enumerate() {
                if let Some(target) = targets[s][k] {
                    r.push(target - t);
                    rows.push(row.clone());
                }
            }
        }
        let rms = (r.iter().map(|r| r * r).sum::<f64>() / r.len() as f64).sqrt();
        (rms, Rays(rows), r)
    };

    let pml = cfg.boundary.pml_width;
    let top = inversion.fixed_above.unwrap_or(0.0);
    let free: Vec<bool> = (0..plane.len())
        .map(|n| {
            let (ix, iz) = (n % nx, n / nx);
            iz as f64 * plane.h >= top && iz + pml < nz && ix >= pml && ix + pml < nx
        })
        .collect();
    let smoothing = Smoothing::new(plane, free.clone(), TOMOGRAPHY_SMOOTHING);
    let (fastest, slowest) = (cfg.boundary.pml_vp_max.unwrap(), 1500.0);
    let clip = |s: &mut [f64]| {
        for (s, &f) in s.iter_mut().zip(&free) {
            if f {
                *s = s.clamp(1.0 / fastest, 1.0 / slowest);
            }
        }
    };
    let mut s = s0.clone();
    let (mut rms, mut rays, mut r) = residuals(&at_start);
    println!("the start: rms {rms:.4} s over {} picks", r.len());
    for k in 0..settings.steps {
        let ds = step(&rays, &smoothing, &r, 0.0, CG_ITERATIONS);
        let largest = ds
            .iter()
            .zip(&s)
            .map(|(d, s)| (d / s).abs())
            .fold(0.0, f64::max);
        let cap = (settings.largest_step / largest).min(1.0);
        let mut accepted = false;
        for scale in (0..=settings.halvings).map(|h| 0.5f64.powi(h)) {
            let mut trial: Vec<f64> = s
                .iter()
                .zip(&ds)
                .map(|(s, d)| s + cap * scale * d)
                .collect();
            clip(&mut trial);
            let (trial_rms, trial_rays, trial_r) = residuals(&shoot_all(&trial));
            println!("step {k}, scale {:.3}: rms {trial_rms:.4} s", cap * scale);
            if trial_rms < rms {
                (s, rms, rays, r) = (trial, trial_rms, trial_rays, trial_r);
                accepted = true;
                break;
            }
        }
        if !accepted {
            println!("step {k} found no decrease: stopping");
            break;
        }
    }
    let tomo = shoot_all(&s);
    show("t_tomography - t_start", &|sh, rc| {
        Some(tomo[sh].0[rc] - at_start[sh].0[rc])
    });
    show("t_true - t_tomography", &|sh, rc| {
        Some(at_truth[sh].0[rc] - tomo[sh].0[rc])
    });
    show("t_250m - t_tomography", &|sh, rc| {
        Some(at_smooth[sh].0[rc] - tomo[sh].0[rc])
    });

    let vp: Vec<f64> = s.iter().map(|s| 1.0 / s).collect();
    let vs: Vec<f64> = vs0
        .iter()
        .zip(vp.iter().zip(&vp0))
        .map(|(vs, (vp, vp0))| vs * vp / vp0)
        .collect();
    let dir = base.join("25m-tomo1000");
    std::fs::create_dir_all(&dir).unwrap();
    for (name, v) in [("vp", &vp), ("vs", &vs)] {
        let v: Vec<f32> = v.iter().map(|&v| v as f32).collect();
        vibe_rations::npy::write(&dir.join(format!("{name}.npy")), &[nz, nx], &v).unwrap();
    }
    println!("wrote {}", dir.display());
    let extruded = |section: &[f64]| -> Vec<f32> {
        let mut out = vec![0.0f32; nx * ny * nz];
        for iz in 0..nz {
            for iy in 0..ny {
                for ix in 0..nx {
                    out[(iz * ny + iy) * nx + ix] = section[iz * nx + ix] as f32;
                }
            }
        }
        out
    };
    let mut m = start.clone();
    m.vp = extruded(&vp);
    m.vs = extruded(&vs);
    region_table(
        &case,
        "the tomography's start, against the 1 km start",
        &m,
        &start,
        &truth,
    );
}

/// How far each start's first arrivals are from the observed, from the data alone: the shifts
/// `tomography_start` fits, by offset, with how many reach half the wavelet's period (fitted a
/// cycle off by L2), for every start whose own traces are in `out/marmousi2/*-shots` (`run
/// --shots --out out/marmousi2/<name>-shots` of a configuration; `START_SHOTS` is the 1 km
/// start's, `long-offset-1km-tomo-shots` the tomography's). This is how a tomography's start is chosen
/// among versions, before any inversion from it: fewest traces half a period off or more, then
/// the lowest rms.
#[test]
#[ignore = "a study: `just marmousi2-study tomography_check` (a minute a start, after `run --shots` of them)"]
fn tomography_check() {
    let base = PathBuf::from("examples/marmousi2");
    let cfg =
        Config::from_toml(&std::fs::read_to_string(base.join("long-offset-1km.toml")).unwrap())
            .unwrap();
    let observed = base.join(&cfg.inversion.as_ref().unwrap().observed);
    let (sources, receivers) = section_survey(&cfg);
    let mut dirs: Vec<PathBuf> = std::fs::read_dir("out/marmousi2")
        .map(|d| d.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    dirs.retain(|d| {
        d.file_name()
            .is_some_and(|n| n.to_string_lossy().ends_with("-shots"))
            && d.join(vibe_rations::config::shot_dir(0)).is_dir()
    });
    dirs.sort();
    if dirs.is_empty() {
        println!("no out/marmousi2/*-shots: nothing checked");
    }
    for dir in dirs {
        let shifts = first_break_shifts(&cfg, &observed, &dir, CHECK_PICKS);
        by_offset(
            &format!("Δt against {}", dir.display()),
            &sources,
            &receivers,
            &|s, r| shifts[s][r],
        );
    }
}

/// The slow waves' mute lines `slow_waves_mute` works out for each part, at once.
#[test]
#[ignore = "a study: `just marmousi2-study mute_lines` (seconds)"]
fn mute_lines() {
    for part in ["central", "west"] {
        let (velocity, mute) = slow_waves_mute(&Case::part(part, L2), 425.0);
        println!("{part}: {velocity:.0} m/s\n{mute}");
    }
}

/// Which side of its shot a receiver lies on: towards smaller x, or larger (the shot's own
/// column counts on both).
const SIDES: [&str; 2] = ["left", "right"];

/// How far along one side of a shot the slow-wave phase check lets the slow waves be kept.
#[derive(Clone, Copy, Debug)]
struct Limit {
    /// The offset (m) out to which the phase difference grows continuously from the shot and
    /// stays within ±π (interpolated to where it reaches π).
    offset: f64,
    /// The furthest offset on that side whose window holds anything.
    furthest: f64,
    /// Why it ends: `π` (reached), `jump` (more than π/2 between neighbours 25 m apart, which a
    /// phase drifting with offset never does), `start` (beyond π/2 at the shot already) or
    /// `end` (every offset whose window holds anything).
    why: &'static str,
}

impl std::fmt::Display for Limit {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        if self.why == "end" {
            write!(f, "{:>5.0} all ", self.offset)
        } else {
            write!(f, "{:>5.0} {:<4}", self.offset, self.why)
        }
    }
}

/// `phase` wrapped into (-π, π].
fn wrap(phase: f64) -> f64 {
    let p = (phase + std::f64::consts::PI).rem_euclid(2.0 * std::f64::consts::PI)
        - std::f64::consts::PI;
    if p <= -std::f64::consts::PI {
        p + 2.0 * std::f64::consts::PI
    } else {
        p
    }
}

/// Unwraps `phases` (wrapped, one per receiver, nearest the shot first, at `offsets`) along
/// offset and finds where the unwrapped phase stops being continuous or reaches ±π: the check's
/// limit for one side of a shot, and the unwrapped phases up to it.
fn continuous_limit(offsets: &[f64], phases: &[f64]) -> (Limit, Vec<f64>) {
    let pi = std::f64::consts::PI;
    let furthest = *offsets.last().unwrap();
    let mut unwrapped = vec![phases[0]];
    if phases[0].abs() > 0.5 * pi {
        let limit = Limit {
            offset: offsets[0],
            furthest,
            why: "start",
        };
        return (limit, unwrapped);
    }
    for k in 1..offsets.len() {
        let step = wrap(phases[k] - phases[k - 1]);
        let last = unwrapped[k - 1];
        if step.abs() > 0.5 * pi {
            let limit = Limit {
                offset: offsets[k - 1],
                furthest,
                why: "jump",
            };
            return (limit, unwrapped);
        }
        let next = last + step;
        if next.abs() >= pi {
            let between = (pi - last.abs()) / (next.abs() - last.abs());
            let limit = Limit {
                offset: offsets[k - 1] + between * (offsets[k] - offsets[k - 1]),
                furthest,
                why: "π",
            };
            return (limit, unwrapped);
        }
        unwrapped.push(next);
    }
    let limit = Limit {
        offset: furthest,
        furthest,
        why: "end",
    };
    (limit, unwrapped)
}

/// One trace's spectrum at `f` Hz under the window `window` (one weight per sample):
/// Σ_m w_m d_m e^{-iω t_m}, t_m = m Δ.
fn spectrum(trace: &[f32], window: &[f64], f: f64, interval: f64) -> [f64; 2] {
    let omega = 2.0 * std::f64::consts::PI * f;
    let mut z = [0.0, 0.0];
    for (m, (&d, &w)) in trace.iter().zip(window).enumerate() {
        let (s, c) = (omega * m as f64 * interval).sin_cos();
        let v = w * d as f64;
        z[0] += v * c;
        z[1] -= v * s;
    }
    z
}

/// The slow-wave phase check of one part, from the observed traces and the start's
/// synthetics alone (no truth): in the window after the slow waves' line (the complement of
/// `mute`, the very samples the mute would remove), tapered by half a period of the source's
/// peak frequency before the record's end, each trace's spectrum at each of `frequencies`, and
/// the phase difference Δφ = arg(Σ_c w_c Z_syn,c Z̄_obs,c), w_c the components' balancing
/// weights from the observed traces: the cross-spectrum the balanced L2 misfit's alignment
/// term sums at that frequency, positive where the observed arrivals lag the synthetic ones.
/// Unwrapped along offset from the shot outwards on each side (`continuous_limit`), for both
/// components together and each alone. Returns the limits of both together, by frequency,
/// shot and side, and prints them with each component's and the phase profile every 250 m.
fn phase_limits(
    case: &Case,
    mute: &MuteConfig,
    frequencies: &[f64],
    observed: &[Observed],
) -> Vec<Vec<[Limit; 2]>> {
    let t = Instant::now();
    let f0 = 1.2;
    let mut limits = vec![Vec::new(); frequencies.len()];
    for (s, obs) in observed.iter().enumerate() {
        let shot = case.start.shot(s).unwrap();
        let mut sim = Simulation::new(&shot, &case.base).unwrap();
        sim.run(None, false).unwrap();
        let x = receiver_x(&sim);
        let x_source = shot.sources[0].position[0];
        let samples = sim.receivers.samples;
        let interval = sim.info.sample_interval;
        let duration = samples as f64 * interval;
        let end_taper = 0.5 / f0;
        let components = sim.receivers.components.clone();
        let balance = balancing_weights(&obs.traces, &components);
        let windows: Vec<Vec<f64>> = x
            .iter()
            .map(|&xr| {
                (0..samples)
                    .map(|m| {
                        let t = m as f64 * interval;
                        let end = ((duration - t) / end_taper).min(1.0);
                        let end = 0.5 * (1.0 - (std::f64::consts::PI * end).cos());
                        (1.0 - mute_weight(mute, t, xr - x_source)) * end
                    })
                    .collect()
            })
            .collect();
        // Past the offset where the line meets the record's end the window is empty: there
        // is nothing to judge, and nothing for the mute to remove.
        let filled: Vec<bool> = windows.iter().map(|w| w.iter().any(|&v| v > 0.0)).collect();
        for (fi, &f) in frequencies.iter().enumerate() {
            // Each receiver's cross-spectrum, both components together and each alone.
            let cross: Vec<Vec<[f64; 2]>> = windows
                .iter()
                .enumerate()
                .map(|(r, window)| {
                    let mut sum = [0.0, 0.0];
                    let mut each = Vec::new();
                    let range = r * samples..(r + 1) * samples;
                    let traces = sim.receivers.traces.iter().zip(&obs.traces);
                    for ((syn, obs), w) in traces.zip(&balance) {
                        let zs = spectrum(&syn[range.clone()], window, f, interval);
                        let zo = spectrum(&obs[range.clone()], window, f, interval);
                        let z = [zs[0] * zo[0] + zs[1] * zo[1], zs[1] * zo[0] - zs[0] * zo[1]];
                        sum[0] += w * z[0];
                        sum[1] += w * z[1];
                        each.push(z);
                    }
                    let mut all = vec![sum];
                    all.extend(each);
                    all
                })
                .collect();
            let mut shot_limits = [None, None];
            let mut lines = Vec::new();
            for (side, name) in SIDES.iter().enumerate() {
                // The side's receivers with something in their window, nearest the shot first;
                // not the shot's own, where vx vanishes.
                let mut on_side: Vec<usize> = (0..x.len())
                    .filter(|&r| {
                        filled[r]
                            && if side == 0 {
                                x[r] < x_source
                            } else {
                                x[r] > x_source
                            }
                    })
                    .collect();
                on_side
                    .sort_by(|&a, &b| (x[a] - x_source).abs().total_cmp(&(x[b] - x_source).abs()));
                let offsets: Vec<f64> = on_side.iter().map(|&r| (x[r] - x_source).abs()).collect();
                let mut cells = Vec::new();
                for (k, label) in ["both", "vx", "vz"].iter().enumerate() {
                    let phases: Vec<f64> = on_side
                        .iter()
                        .map(|&r| cross[r][k][1].atan2(cross[r][k][0]))
                        .collect();
                    let (limit, unwrapped) = continuous_limit(&offsets, &phases);
                    cells.push(format!("{label} {limit}"));
                    if k == 0 {
                        shot_limits[side] = Some(limit);
                        let profile: Vec<String> = offsets
                            .iter()
                            .zip(&unwrapped)
                            .filter(|(o, _)| (*o / 250.0 - (*o / 250.0).round()).abs() < 1e-6)
                            .map(|(o, p)| format!("{:.0}:{p:+.2}", o))
                            .collect();
                        lines.push(format!(
                            "    {name:>5} Δφ (rad) by offset (m): {}",
                            profile.join(" ")
                        ));
                    }
                }
                println!(
                    "  {f:.1} Hz, shot {s} at {x_source:.0} m, {name:>5} (window to {:.0} m): {}",
                    offsets.last().unwrap(),
                    cells.join(", ")
                );
            }
            for line in lines {
                println!("{line}");
            }
            limits[fi].push(shot_limits.map(Option::unwrap));
        }
    }
    println!("  the check: {:.0} s", t.elapsed().as_secs_f64());
    limits
}

/// What the truth says the check should find (a check of the check, never part of the rule):
/// the phase 2πf τ a wave along the seafloor gathers between a shot and each receiver, τ the
/// sum over the columns between of the difference of the harmonic mean slownesses over the
/// 250 m below the seafloor, true less the start's (as `seafloor_speeds` works them out), and
/// the offset on each side where it reaches π. By frequency, shot and side.
fn predicted_limits(case: &Case, frequencies: &[f64]) -> Vec<Vec<[f64; 2]>> {
    let (start, truth) = (case.model(&case.start), case.model(&case.truth));
    let g = start.grid;
    let receivers = case.start.receivers.positions().unwrap();
    let [_, j, top] = g.nearest_node(receivers[0]).unwrap();
    let slowness = |m: &Model, i: usize| {
        (top..top + 10)
            .map(|k| 1.0 / m.vs[g.interior_idx(i, j, k)] as f64)
            .sum::<f64>()
            / 10.0
    };
    let excess: Vec<f64> = (0..g.n[0])
        .map(|i| g.h[0] * (slowness(&truth, i) - slowness(&start, i)))
        .collect();
    let furthest = |x_source: f64, side: usize| {
        receivers
            .iter()
            .map(|p| p[0] - x_source)
            .filter(|d| if side == 0 { *d <= 0.0 } else { *d >= 0.0 })
            .fold(0.0f64, |m, d| m.max(d.abs()))
    };
    frequencies
        .iter()
        .map(|&f| {
            case.start
                .sources
                .iter()
                .map(|source| {
                    let i0 = (source.position[0] / g.h[0]).round() as usize;
                    [0, 1].map(|side| {
                        let reach = furthest(source.position[0], side);
                        let mut delay = 0.0;
                        let mut i = i0;
                        loop {
                            let offset = (i as f64 - i0 as f64).abs() * g.h[0];
                            if offset >= reach {
                                return reach;
                            }
                            i = if side == 0 { i - 1 } else { i + 1 };
                            let next = delay + excess[i];
                            if (2.0 * std::f64::consts::PI * f * next).abs() >= std::f64::consts::PI
                            {
                                let crossing = (0.5 / f - delay.abs()) / (next.abs() - delay.abs());
                                return offset + crossing * g.h[0];
                            }
                            delay = next;
                        }
                    })
                })
                .collect()
        })
        .collect()
}

/// The frequencies the check measures at: the stages' corners (`FREQUENCY_STAGES`), the
/// source's peak frequency, which stands for the unfiltered traces, and twice that, where the
/// Ricker's amplitude is a fifth of its peak's (reported, not used).
const CHECK_FREQUENCIES: [f64; 4] = [0.6, 1.0, 1.2, 2.4];

/// The slow waves' mutes one frequency's `limits` (by shot and side) call for, `mute` the
/// line, as `[[table]]`s: for each shot with a side cut short, a mute for that shot alone,
/// sparing the offsets out to each side's limit less `spare_taper`, so that what it keeps
/// whole lies within ±π. The offset taper is the distance the line moves over its time taper,
/// velocity × taper (259 m on the central part): as gradual along offset as in time. A side
/// the check passes to its window's end is spared entirely.
fn phase_mutes(table: &str, mute: &MuteConfig, limits: &[[Limit; 2]]) -> String {
    let spare_taper = mute.velocity.unwrap() * mute.taper;
    let end = |l: &Limit| {
        if l.why == "end" {
            1e6
        } else {
            (l.offset - spare_taper).max(0.0)
        }
    };
    limits
        .iter()
        .enumerate()
        .filter(|(_, l)| l.iter().any(|l| l.why != "end"))
        .map(|(s, [left, right])| {
            format!(
                "[[{table}]]\nkeep = \"before\"\nvelocity = {:.1}\ndelay = {:.2}\ntaper = {:.2}\n\
                 shot = {s}\nspare = [{:.1}, {:.1}]\nspare_taper = {spare_taper:.1}",
                mute.velocity.unwrap(),
                mute.delay,
                mute.taper,
                -end(left),
                end(right),
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The check on `case` with its own mute line (`slow_waves_mute`): the line's mute, and the
/// limits by frequency (`CHECK_FREQUENCIES`), shot and side. Forward runs of the truth (the
/// observed traces) and of the start only.
fn checked(case: &Case) -> (MuteConfig, Vec<Vec<[Limit; 2]>>) {
    let (velocity, mute) = slow_waves_mute(case, 425.0);
    let mute = mutes_of(muted_with("iterations = 0", false, &mute))[0].clone();
    println!("the window after the line at {velocity:.0} m/s");
    let limits = phase_limits(case, &mute, &CHECK_FREQUENCIES, &case.record());
    (mute, limits)
}

/// L2 for five iterations with the slow waves muted only where the check finds them beyond
/// half a cycle at `CHECK_FREQUENCIES[f]`, shot by shot and side by side: the source's peak
/// frequency (2), or twice that (3), nearer the top of the band the unfiltered misfit fits.
fn phase_checked_l2(part: &str, f: usize) -> Case {
    phase_checked_l2_from(part, "smooth", f)
}

/// [`phase_checked_l2`] from another start (`Case::part_from`).
fn phase_checked_l2_from(part: &str, start: &str, f: usize) -> Case {
    let (mute, limits) = checked(&Case::part_from(part, start, L2));
    let mutes = phase_mutes("inversion.mute", &mute, &limits[f]);
    println!("the mutes:\n{mutes}");
    Case::part_from(part, start, ("iterations = 5", leak(mutes)))
}

/// The frequency stages (0.6 Hz, 1.0 Hz, all) with each stage's mutes from the check at its
/// own frequency.
fn phase_checked_stages(part: &str) -> Case {
    let (mute, limits) = checked(&Case::part(part, L2));
    let stage = |f: usize| phase_mutes("inversion.stage.mute", &mute, &limits[f]);
    let tables = format!(
        "[[inversion.stage]]\nmax_frequency = 0.6\niterations = 2\n{}\n\
         [[inversion.stage]]\nmax_frequency = 1.0\niterations = 2\n{}\n\
         [[inversion.stage]]\niterations = 1\n{}",
        stage(0),
        stage(1),
        stage(2)
    );
    println!("the stages:\n{tables}");
    Case::part(part, ("", leak(tables)))
}

/// `phase_mutes` writes mutes that parse, one per shot cut short, for that shot alone and
/// sparing what the check passed.
#[test]
fn phase_mutes_parse() {
    let mute = mutes_of(muted(false, SLOW_WAVES_MUTED))[0].clone();
    let limit = |offset: f64, why: &'static str| Limit {
        offset,
        furthest: 1500.0,
        why,
    };
    let limits = [
        [limit(1500.0, "end"), limit(1500.0, "end")],
        [limit(800.0, "π"), limit(1500.0, "end")],
        [limit(25.0, "start"), limit(300.0, "jump")],
    ];
    let mutes = phase_mutes("inversion.mute", &mute, &limits);
    let cfg = Config::from_toml(&central_text(("iterations = 5", leak(mutes)))).unwrap();
    let mutes = cfg.inversion.unwrap().mutes;
    assert_eq!(mutes.len(), 2);
    assert_eq!((mutes[0].shot, mutes[1].shot), (Some(1), Some(2)));
    assert_eq!(mutes[0].spare, Some([-548.0, 1e6]));
    assert_eq!(mutes[1].spare, Some([0.0, 48.0]));
    assert_eq!(mutes[0].spare_taper, 252.0);
}

/// The slow-wave phase check on both parts, at 0.6, 1.0 and 1.2 Hz, with the mute line
/// `slow_waves_mute` works out from each part's start, next to what the truth predicts.
#[test]
#[ignore = "a study: `just marmousi2-study phase_check` (about 3 minutes)"]
fn phase_check() {
    for part in ["central", "west"] {
        phase_check_on(part, &Case::part(part, L2));
    }
}

/// The phase check of the slow waves from the start smoothed through its slownesses (Gate A of
/// the 2026-11-26 plan).
#[test]
#[ignore = "a study: `just marmousi2-study slowness_phase_check` (about 10 minutes)"]
fn slowness_phase_check() {
    for part in ["central", "west"] {
        phase_check_on(
            &format!("{part}, slowness start"),
            &Case::part_from(part, "slowness", L2),
        );
    }
}

/// [`phase_check`] on one case, labelled `part`.
fn phase_check_on(part: &str, case: &Case) {
    println!("{part}:");
    let (mute, limits) = checked(case);
    let predicted = predicted_limits(case, &CHECK_FREQUENCIES);
    println!(
        "{part}: the limits (m) by shot, left / right, from the data; then from the truth's \
         delays"
    );
    for (fi, f) in CHECK_FREQUENCIES.iter().enumerate() {
        for (s, (l, p)) in limits[fi].iter().zip(&predicted[fi]).enumerate() {
            println!(
                "  {f:.1} Hz, shot {s}: {} / {} (windows to {:.0} / {:.0}); truth {:.0} / \
                 {:.0}",
                l[0],
                l[1],
                l[0].furthest,
                l[1].furthest,
                p[0].min(l[0].furthest),
                p[1].min(l[1].furthest)
            );
        }
        println!("{}", phase_mutes(&format!("{f} Hz"), &mute, &limits[fi]));
    }
}

#[test]
#[ignore = "a study: `just marmousi2-study central_phase_checked_l2` (about 45 minutes)"]
fn central_phase_checked_l2() {
    invert("phase-checked-l2", &phase_checked_l2("central", 2));
}

#[test]
#[ignore = "a study: `just marmousi2-study west_phase_checked_l2` (about 40 minutes)"]
fn west_phase_checked_l2() {
    invert("west-phase-checked-l2", &phase_checked_l2("west", 2));
}

#[test]
#[ignore = "a study: `just marmousi2-study central_phase_checked_l2_at_2f0` (about 90 minutes)"]
fn central_phase_checked_l2_at_2f0() {
    invert("phase-checked-l2-at-2f0", &phase_checked_l2("central", 3));
}

#[test]
#[ignore = "a study: `just marmousi2-study west_phase_checked_l2_at_2f0` (about 90 minutes)"]
fn west_phase_checked_l2_at_2f0() {
    invert("west-phase-checked-l2-at-2f0", &phase_checked_l2("west", 3));
}

#[test]
#[ignore = "a study: `just marmousi2-study central_phase_checked_stages` (about an hour)"]
fn central_phase_checked_stages() {
    invert("phase-checked-stages", &phase_checked_stages("central"));
}

#[test]
#[ignore = "a study: `just marmousi2-study west_phase_checked_stages` (about an hour)"]
fn west_phase_checked_stages() {
    invert("west-phase-checked-stages", &phase_checked_stages("west"));
}

#[test]
#[ignore = "a study: `just marmousi2-study west_l2` (about 45 minutes)"]
fn west_l2() {
    invert("west-l2", &Case::part("west", L2));
}

#[test]
#[ignore = "a study: `just marmousi2-study west_muted_l2` (about 45 minutes)"]
fn west_muted_l2() {
    let (velocity, mute) = slow_waves_mute(&Case::part("west", L2), 425.0);
    println!("the mute line: {velocity:.0} m/s");
    invert(
        "west-muted-l2",
        &Case::part("west", muted_with("iterations = 5", false, &mute)),
    );
}

/// What the check's mutes (at the source's peak, 1.2 Hz) keep of the central start's misfit
/// and gradient, split further, to find which kept arrivals turn vs away below 750 m (the
/// research log's 2026-11-25 entry): the slow waves on the sides the check passes whole (the
/// check less the same with those sides muted), those it keeps beyond 300 m (the check less
/// the same with every side cut at 300 m), those within 300 m (that less the line alone), and
/// what arrives before the line (the line's own kept part).
#[test]
#[ignore = "a study: `just marmousi2-study central_split_by_check` (about 90 minutes)"]
fn central_split_by_check() {
    let (mute, limits) = checked(&Case::part("central", L2));
    let at_peak = &limits[2];
    let whole_sides_muted: Vec<[Limit; 2]> = at_peak
        .iter()
        .map(|sides| {
            sides.map(|l| match l.why {
                "end" => Limit {
                    offset: 0.0,
                    why: "muted",
                    ..l
                },
                _ => l,
            })
        })
        .collect();
    let within_300: Vec<[Limit; 2]> = at_peak
        .iter()
        .map(|sides| {
            sides.map(|l| {
                if l.why == "end" || l.offset > 300.0 {
                    Limit {
                        offset: 300.0,
                        why: "300 m",
                        ..l
                    }
                } else {
                    l
                }
            })
        })
        .collect();
    let mutes = |limits: &[[Limit; 2]]| {
        let tables = phase_mutes("inversion.mute", &mute, limits);
        println!("{tables}");
        mutes_of(("iterations = 0", leak(tables)))
    };
    split_by_mutes(
        &Case::part("central", ("iterations = 0", "")),
        &[
            ("all", Vec::new()),
            ("check", mutes(at_peak)),
            ("check, whole sides muted", mutes(&whole_sides_muted)),
            ("check within 300 m", mutes(&within_300)),
            ("line", vec![mute.clone()]),
        ],
        &[(1, 2), (1, 3), (3, 4)],
    );
}

/// Layer stripping (the 2026-11-26 plan's next step): three L2 iterations with only the 250 m
/// under the seafloor free (`fixed_below = 750`), where the slow waves are most sensitive, so
/// that what they say about the start's too fast sediments can't be put deeper; then five with
/// everything below 500 m free, from that result. Reported after each part, and at the end
/// against the original start, beside `l2`'s five iterations.
fn shallow_first(name: &str, part: &str, start: &str) {
    let shallow = format!("{name}-shallow");
    invert(
        &shallow,
        &Case::part_from(part, start, ("iterations = 3\nfixed_below = 750.0", "")),
    );
    let result = |name: &str| format!("../../out/marmousi2/study/{name}/stage-0");
    invert(name, &Case::part_with(part, &result(&shallow), L2));
    let original = Case::part_from(part, start, L2);
    let end = Case::part_with(part, &result(name), L2);
    println!("{name}: both parts, against the original start");
    print_bands(
        name,
        &original,
        &end.model(&end.start),
        &original.model(&original.start),
        &original.model(&original.truth),
    );
}

#[test]
#[ignore = "a study: `just marmousi2-study shallow_first_l2` (about 2 hours)"]
fn shallow_first_l2() {
    shallow_first("shallow-first-l2", "central", "smooth");
}

#[test]
#[ignore = "a study: `just marmousi2-study west_shallow_first_l2` (about 2 hours)"]
fn west_shallow_first_l2() {
    shallow_first("west-shallow-first-l2", "west", "smooth");
}

#[test]
#[ignore = "a study: `just marmousi2-study slowness_shallow_first_l2` (about 2 hours)"]
fn slowness_shallow_first_l2() {
    shallow_first("slowness-shallow-first-l2", "central", "slowness");
}

/// `start` with the truth's vp and vs put back under the seafloor: in each column the truth
/// from its first solid node down `thickness` m, over the next `taper` m a raised cosine
/// from the truth to the start, so that no step is left where they meet, and the start
/// below. The water, and the density, stay the start's.
fn with_true_top(start: &Model, truth: &Model, thickness: f64, taper: f64) -> Model {
    let g = start.grid;
    let [nx, ny, nz] = g.n;
    let mut m = start.clone();
    for j in 0..ny {
        for i in 0..nx {
            let Some(top) = (0..nz).find(|&k| truth.vs[g.interior_idx(i, j, k)] > 0.0) else {
                continue;
            };
            for k in top..nz {
                let below = (k - top) as f64 * g.h[2] - thickness;
                if below >= taper {
                    break;
                }
                let w = if below <= 0.0 {
                    1.0
                } else {
                    0.5 * (1.0 + (std::f64::consts::PI * below / taper).cos())
                };
                let n = g.interior_idx(i, j, k);
                let blend = |t: f32, s: f32| (w * t as f64 + (1.0 - w) * s as f64) as f32;
                m.vp[n] = blend(truth.vp[n], start.vp[n]);
                m.vs[n] = blend(truth.vs[n], start.vs[n]);
            }
        }
    }
    m
}

/// The true top of [`true_top`]'s main runs, thickness and taper (m): the truth at the ten
/// depths from the seafloor's first solid node, 475–700 m, which are the ten
/// `seafloor_speeds` averages over and all but the last of those `shallow_first` frees
/// first; halfway at 725 m; the smooth start from 750 m, where the second depth band begins,
/// so that every band below the first starts exactly as `l2`'s does.
const TRUE_TOP: [f64; 2] = [225.0, 50.0];

/// A thinner one: the truth at 475–575 m, halfway at 600 m, the smooth start from 625 m. How
/// much of the top has to be right?
const THIN_TRUE_TOP: [f64; 2] = [100.0, 50.0];

/// `part`'s smooth start with the truth under the seafloor (`with_true_top`), written to
/// `out/marmousi2/study/starts/<name>`, as a case with `l2`'s inversion.
fn true_top_case(name: &str, part: &str, [thickness, taper]: [f64; 2]) -> Case {
    let smooth = Case::part(part, L2);
    let start = with_true_top(
        &smooth.model(&smooth.start),
        &smooth.model(&smooth.truth),
        thickness,
        taper,
    );
    write_model(&Path::new("out/marmousi2/study/starts").join(name), &start);
    Case::part_with(
        part,
        &format!("../../out/marmousi2/study/starts/{name}"),
        L2,
    )
}

/// The true-seabed-top control: `l2` from the smooth start with the truth put back under the
/// seafloor, as Aaker et al. (2020) start their Overthrust inversion from a smoothed truth
/// whose uppermost part below the seabed is the truth itself, to keep the surface waves'
/// complications out. It uses the truth, so it is no recipe: it is the
/// start's side of the hard-seabed control (`hard_l2`, which changes the truth instead), and
/// says how much of the centre's wrong-way vs update below 750 m comes from the start's
/// error under the seafloor. Reported as `invert` does, against its own start (the same as
/// the smooth one below the top), and at the end against the smooth start, beside `l2`.
fn true_top(name: &str, part: &str, top: [f64; 2]) {
    true_top_held(name, part, top, None);
}

/// [`true_top`], the model held fixed above `fixed` (m) if given, beside the water.
fn true_top_held(name: &str, part: &str, top: [f64; 2], fixed: Option<f64>) {
    let smooth = Case::part(part, L2);
    let mut case = true_top_case(name, part, top);
    if let Some(depth) = fixed {
        case.start.inversion.as_mut().unwrap().fixed_above = Some(depth);
        case.bands.retain(|b| b[0] >= depth);
    }
    let (original, truth) = (smooth.model(&smooth.start), smooth.model(&smooth.truth));
    print_seafloor_speeds(name, &case);
    println!("{name}: the start, against the smooth start");
    print_bands(name, &smooth, &case.model(&case.start), &original, &truth);
    invert(name, &case);
    let end = Case::part_with(
        part,
        &format!("../../out/marmousi2/study/{name}/stage-0"),
        L2,
    );
    println!("{name}: against the smooth start");
    print_bands(name, &smooth, &end.model(&end.start), &original, &truth);
}

/// Where [`TRUE_TOP`]'s blend ends and the smooth start begins (m): `fixed_true_top_l2` holds
/// everything above it, the true top and its taper, as the water is held.
const TRUE_TOP_HELD: f64 = 750.0;

/// The true top held fixed (`fixed_above` at [`TRUE_TOP_HELD`]): left free, the true top was
/// spoilt (its error 0.165 of the smooth start's at 500-750 m in the centre became 0.235) and
/// the update below 750 m still added error. Held, the data can only explain themselves
/// below it: does vs below 750 m then move towards the truth?
#[test]
#[ignore = "a study: `just marmousi2-study fixed_true_top_l2` (about 45 minutes)"]
fn fixed_true_top_l2() {
    true_top_held(
        "fixed-true-top-l2",
        "central",
        TRUE_TOP,
        Some(TRUE_TOP_HELD),
    );
}

#[test]
#[ignore = "a study: `just marmousi2-study west_fixed_true_top_l2` (about 45 minutes)"]
fn west_fixed_true_top_l2() {
    true_top_held(
        "west-fixed-true-top-l2",
        "west",
        TRUE_TOP,
        Some(TRUE_TOP_HELD),
    );
}

#[test]
#[ignore = "a study: `just marmousi2-study true_top_l2` (about 45 minutes)"]
fn true_top_l2() {
    true_top("true-top-l2", "central", TRUE_TOP);
}

#[test]
#[ignore = "a study: `just marmousi2-study west_true_top_l2` (about 45 minutes)"]
fn west_true_top_l2() {
    true_top("west-true-top-l2", "west", TRUE_TOP);
}

#[test]
#[ignore = "a study: `just marmousi2-study thin_true_top_l2` (about 45 minutes)"]
fn thin_true_top_l2() {
    true_top("thin-true-top-l2", "central", THIN_TRUE_TOP);
}

#[test]
#[ignore = "a study: `just marmousi2-study west_thin_true_top_l2` (about 45 minutes)"]
fn west_thin_true_top_l2() {
    true_top("west-thin-true-top-l2", "west", THIN_TRUE_TOP);
}

/// The phase check of the slow waves from the starts with the true top: does the truth under
/// the seafloor bring them within half a cycle of the data at every offset?
#[test]
#[ignore = "a study: `just marmousi2-study true_top_phase_check` (about 15 minutes)"]
fn true_top_phase_check() {
    for part in ["central", "west"] {
        for (label, top) in [("true top", TRUE_TOP), ("thin true top", THIN_TRUE_TOP)] {
            let name = format!("{part}-{}-check", label.replace(' ', "-"));
            phase_check_on(
                &format!("{part}, {label}"),
                &true_top_case(&name, part, top),
            );
        }
    }
}

/// `with_true_top` on a small model with water above an uneven seafloor: the truth from each
/// column's first solid node down the thickness, halfway in the middle of the taper, the
/// start from its end; the water and the density untouched.
#[test]
fn the_true_top_blends_into_the_start() {
    let cfg = Config::from_toml(
        "[grid]\npoints = [8, 8, 12]\nspacing = 25.0\n[time]\nduration = 0.1\n\
         [[model.layer]]\ntop = 0.0\nvp = 2000.0\nvs = 1000.0\nrho = 2000.0",
    )
    .unwrap();
    let g = Simulation::grid(&cfg).unwrap();
    let mut start = Model::homogeneous(g, 2000.0, 1000.0, 2000.0);
    let mut truth = Model::homogeneous(g, 1800.0, 400.0, 1900.0);
    // Water two nodes deep, three in the first column.
    let seafloor = |i: usize| if i == 0 { 3 } else { 2 };
    for k in 0..g.n[2] {
        for j in 0..g.n[1] {
            for i in 0..g.n[0] {
                let n = g.interior_idx(i, j, k);
                if k < seafloor(i) {
                    (start.vp[n], start.vs[n]) = (1500.0, 0.0);
                    (truth.vp[n], truth.vs[n]) = (1500.0, 0.0);
                }
            }
        }
    }
    let m = with_true_top(&start, &truth, 50.0, 50.0);
    assert_eq!(m.rho, start.rho);
    for k in 0..g.n[2] {
        for j in 0..g.n[1] {
            for i in 0..g.n[0] {
                let n = g.interior_idx(i, j, k);
                let (vp, vs) = match k as isize - seafloor(i) as isize {
                    ..0 => (1500.0, 0.0),
                    0..=2 => (1800.0, 400.0),
                    3 => (1900.0, 700.0),
                    _ => (2000.0, 1000.0),
                };
                assert_eq!((m.vp[n], m.vs[n]), (vp, vs), "node {i}, {j}, {k}");
            }
        }
    }
}

/// L2 from the start smoothed through its slownesses, on the central part.
#[test]
#[ignore = "a study: `just marmousi2-study slowness_l2` (about 45 minutes)"]
fn slowness_l2() {
    invert("slowness-l2", &Case::part_from("central", "slowness", L2));
}

#[test]
#[ignore = "a study: `just marmousi2-study west_slowness_l2` (about 45 minutes)"]
fn west_slowness_l2() {
    invert("west-slowness-l2", &Case::part_from("west", "slowness", L2));
}

/// The check's L2 (`central_phase_checked_l2`) from the slowness start, with the check made
/// against that start's synthetics.
#[test]
#[ignore = "a study: `just marmousi2-study slowness_phase_checked_l2` (about 45 minutes)"]
fn slowness_phase_checked_l2() {
    invert(
        "slowness-phase-checked-l2",
        &phase_checked_l2_from("central", "slowness", 2),
    );
}

#[test]
#[ignore = "a study: `just marmousi2-study west_slowness_phase_checked_l2` (about 45 minutes)"]
fn west_slowness_phase_checked_l2() {
    invert(
        "west-slowness-phase-checked-l2",
        &phase_checked_l2_from("west", "slowness", 2),
    );
}

/// The slow waves muted from the line `slow_waves_mute` works out from the slowness start.
#[test]
#[ignore = "a study: `just marmousi2-study slowness_muted_l2` (about 45 minutes)"]
fn slowness_muted_l2() {
    let (velocity, mute) = slow_waves_mute(&Case::part_from("central", "slowness", L2), 425.0);
    println!("the mute line: {velocity:.0} m/s");
    invert(
        "slowness-muted-l2",
        &Case::part_from(
            "central",
            "slowness",
            muted_with("iterations = 5", false, &mute),
        ),
    );
}

/// The hard-seabed control (the literature note's first comparison): truth and start with
/// Poisson's ratio capped at 0.25 (the start capped, then smoothed), everything else as
/// `l2`. With no slow seafloor waves, does L2 move vs towards the truth below 750 m?
#[test]
#[ignore = "a study: `just marmousi2-study hard_l2` (about 45 minutes)"]
fn hard_l2() {
    invert("hard-l2", &Case::part("central-hard", L2));
}

#[test]
#[ignore = "a study: `just marmousi2-study west_hard_l2` (about 45 minutes)"]
fn west_hard_l2() {
    invert("west-hard-l2", &Case::part("west-hard", L2));
}

/// `muted_l2`'s line (600 m/s) on the hard-seabed control: what the mute costs where there
/// are no slow waves to remove.
#[test]
#[ignore = "a study: `just marmousi2-study hard_muted_l2` (about 45 minutes)"]
fn hard_muted_l2() {
    invert(
        "hard-muted-l2",
        &Case::part("central-hard", muted(false, SLOW_WAVES_MUTED)),
    );
}

#[test]
#[ignore = "a study: `just marmousi2-study l2` (about 40 minutes)"]
fn l2() {
    invert("l2", &Case::central(L2));
}

#[test]
#[ignore = "a study: `just marmousi2-study l2_checkpointed` (about 35 minutes, after `l2`)"]
fn l2_checkpointed() {
    let case = Case::central(L2_CHECKPOINTED);
    invert("l2-checkpointed", &case);
    compare_variants(&case, "l2", "l2-checkpointed", 0);
}

#[test]
#[ignore = "a study: `just marmousi2-study frequency_stages` (about 50 minutes)"]
fn frequency_stages() {
    invert("frequency-stages", &Case::central(FREQUENCY_STAGES));
}

#[test]
#[ignore = "a study: `just marmousi2-study stages_with_receivers_side` (about an hour)"]
fn stages_with_receivers_side() {
    invert(
        "stages-with-receivers-side",
        &Case::central(STAGES_WITH_RECEIVERS_SIDE),
    );
}

#[test]
#[ignore = "a study: `just marmousi2-study muted_l2` (about 45 minutes)"]
fn muted_l2() {
    invert("muted-l2", &Case::central(muted(false, SLOW_WAVES_MUTED)));
}

#[test]
#[ignore = "a study: `just marmousi2-study muted_stages` (about an hour)"]
fn muted_stages() {
    invert(
        "muted-stages",
        &Case::central(muted(true, SLOW_WAVES_MUTED)),
    );
}

#[test]
#[ignore = "a study: `just marmousi2-study down_weighted_l2` (about 45 minutes)"]
fn down_weighted_l2() {
    invert(
        "down-weighted-l2",
        &Case::central(muted(false, SLOW_WAVES_DOWN_WEIGHTED)),
    );
}

#[test]
#[ignore = "a study: `just marmousi2-study down_weighted_stages` (about an hour)"]
fn down_weighted_stages() {
    invert(
        "down-weighted-stages",
        &Case::central(muted(true, SLOW_WAVES_DOWN_WEIGHTED)),
    );
}

#[test]
#[ignore = "a study: `just marmousi2-study muted_l2_with_receivers_side` (about 50 minutes)"]
fn muted_l2_with_receivers_side() {
    invert(
        "muted-l2-with-receivers-side",
        &Case::central(muted_l2_with_receivers_side_variant()),
    );
}

#[test]
#[ignore = "a study: `just marmousi2-study muted_l2_longer` (about 2.5 hours)"]
fn muted_l2_longer() {
    invert("muted-l2-longer", &Case::central(muted_l2_longer_variant()));
}

#[test]
#[ignore = "a study: `just marmousi2-study stages_muted_after_the_first` (about an hour)"]
fn stages_muted_after_the_first() {
    invert(
        "stages-muted-after-the-first",
        &Case::central(stages_muted_after_the_first_variant()),
    );
}

#[test]
#[ignore = "a study: `just marmousi2-study windowed_time_shifts_then_l2` (about 55 minutes)"]
fn windowed_time_shifts_then_l2() {
    invert(
        "windowed-time-shifts-then-l2",
        &Case::central(windowed_time_shifts_then_l2_variant()),
    );
}

#[test]
#[ignore = "a study: `just marmousi2-study time_shifts_then_l2` (about 45 minutes)"]
fn time_shifts_then_l2() {
    invert("time-shifts-then-l2", &Case::central(TIME_SHIFTS_THEN_L2));
}

#[test]
#[ignore = "a study: `just marmousi2-study phase_then_l2` (about 45 minutes)"]
fn phase_then_l2() {
    invert("phase-then-l2", &Case::central(PHASE_THEN_L2));
}

/// The split on a small two-layer survey adds up: its parts make the misfit `l2_misfit`
/// gives, the gradient's parts the whole (the study prints them), and the cosines are
/// finite.
#[test]
fn the_split_adds_up() {
    let dir = std::env::temp_dir().join(format!("marmousi2-study-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let survey = |vs_top: f64, inversion: &str| {
        format!(
            r#"
            [grid]
            points = [40, 24, 26]
            spacing = 10.0
            [time]
            duration = 0.25
            dt = 5e-4
            [boundary]
            pml_width = 6
            pml_vp_max = 2600.0
            [scheme]
            coefficients = "taylor"
            [[model.layer]]
            top = 0.0
            vp = 2000.0
            vs = {vs_top}
            rho = 2000.0
            [[model.layer]]
            top = 100.0
            vp = 2600.0
            vs = 1400.0
            rho = 2200.0
            [[source]]
            position = [120.0, 120.0, 20.0]
            explosion = 1e12
            wavelet = {{ kind = "ricker", frequency = 20.0 }}
            [[source]]
            position = [270.0, 120.0, 20.0]
            explosion = 1e12
            wavelet = {{ kind = "ricker", frequency = 20.0 }}
            [receivers]
            components = ["vx", "vz"]
            [[receivers.line]]
            from = [100.0, 120.0, 40.0]
            to = [290.0, 120.0, 40.0]
            count = 20
            {inversion}
            "#
        )
    };
    let case = Case {
        start: Config::from_toml(&survey(
            900.0,
            "[inversion]\nobserved = \"unused\"\nfixed_above = 40.0",
        ))
        .unwrap(),
        truth: Config::from_toml(&survey(1000.0, "")).unwrap(),
        base: dir.clone(),
        bands: vec![[40.0, 100.0], [100.0, 200.0]],
    };
    let lines = [(800.0, 0.05), (1500.0, 0.05)];
    let edges = [0.0, 50.0, 100.0];
    let s = split_by_arrival(&case, &lines, &edges, Some(lines[0]));
    let close = |a: f64| (a - s.total).abs() <= 1e-9 * s.total;
    assert!(s.total > 0.0);
    assert!(close(s.by_component.iter().sum()));
    assert!(close(s.by_offset.iter().sum()));
    // A faster line comes earlier: less before it.
    assert!(s.before[1] <= s.before[0] && s.before[0] <= s.total);
    std::fs::remove_dir_all(dir).unwrap();
}
