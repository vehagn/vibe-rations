//! Misfits between synthetic and observed traces, each with its derivative with respect to
//! every synthetic sample: the adjoint source [`crate::gradient::gradient`] takes.
//!
//! Every misfit here is a function of the sampled traces with its exact derivative, so the
//! gradient stays that of the discrete run and finite differences check it. The traces can be
//! muted, both synthetic and observed: weighted by time and offset with weights fixed by the
//! survey (`[[inversion.mute]]`), a diagonal M; and then low-pass filtered, for frequency
//! continuation (Bunks et al. 1995; Fichtner et al. 2013). The misfit is then
//! χ(F M s, F M d) and its derivative Mᵀ Fᵀ ∂χ = M F ∂χ.
//!
//! Besides L2, the misfits measure what cycle skipping leaves alone: time shifts by
//! cross-correlation, phases in time and frequency, envelopes, optimal transport along time,
//! and the spread of a matching filter (adaptive waveform inversion).

use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use rayon::prelude::*;

use crate::config::{
    Config, InversionConfig, MisfitKind, MuteConfig, MuteShape, MuteSide, StageConfig,
};
use crate::fft::Fft;
use crate::gradient::{balancing_weights, l2_misfit};
use crate::maths;
use crate::receiver::Component;
use crate::simulation::Simulation;

/// How a stage measures the misfit.
#[derive(Clone, Debug, PartialEq)]
pub struct Measure {
    pub kind: MisfitKind,
    /// The low-pass filter's corner, Hz, if the traces are filtered.
    pub max_frequency: Option<f64>,
    pub filter_order: usize,
    /// The largest time shift the `traveltime` misfit looks for, s; any by default.
    pub max_shift: Option<f64>,
    /// For `l2`: weigh each component by 1/(its observed energy, after muting and filtering).
    pub balance: bool,
    /// For `phase`: the data's dominant frequency, Hz, which sets the time–frequency cells.
    pub dominant_frequency: Option<f64>,
    /// Mutes, applied before the filter: the inversion's and the stage's.
    pub mutes: Vec<MuteConfig>,
    /// The power of (|offset| / 1 km) each trace is multiplied by with the mutes, if any
    /// (`[[inversion.stage]] offset_gain`).
    pub offset_gain: Option<f64>,
}

impl Measure {
    /// What `stage` of an inversion with `settings` measures, of data from sources of
    /// dominant frequency `source_frequency`: the stage's corner frequency, if it filters, is
    /// then the data's dominant frequency.
    pub fn of(stage: &StageConfig, settings: &InversionConfig, source_frequency: f64) -> Self {
        Self {
            kind: stage.misfit.unwrap_or(settings.misfit),
            max_frequency: stage.max_frequency,
            filter_order: settings.filter_order,
            max_shift: settings.max_shift,
            balance: settings.balance,
            dominant_frequency: Some(stage.max_frequency.unwrap_or(source_frequency)),
            mutes: settings.mutes.iter().chain(&stage.mutes).cloned().collect(),
            offset_gain: stage.offset_gain,
        }
    }

    /// Whether it weighs traces by their offsets, with mutes or a gain: then each shot's
    /// misfit needs the receivers' offsets from its source ([`offsets`]).
    pub fn weighs_offsets(&self) -> bool {
        !self.mutes.is_empty() || self.offset_gain.is_some()
    }

    /// The highest dominant frequency of `cfg`'s sources' wavelets: the phase misfit's scale
    /// on traces as recorded.
    pub fn source_frequency(cfg: &Config) -> Result<f64> {
        Ok(cfg
            .sources
            .iter()
            .map(|s| Ok(s.wavelet.wavelet()?.dominant_frequency()))
            .collect::<Result<Vec<f64>>>()?
            .into_iter()
            .fold(0.0, f64::max))
    }

    /// The plain L2 misfit of the traces as recorded, with or without balancing.
    pub fn l2(balance: bool) -> Self {
        Self {
            kind: MisfitKind::L2,
            max_frequency: None,
            filter_order: 4,
            max_shift: None,
            balance,
            dominant_frequency: None,
            mutes: Vec::new(),
            offset_gain: None,
        }
    }
}

/// The gain (|offset| / 1 km)^`power` of a trace `offset` metres from its source.
pub fn offset_gain(power: f64, offset: f64) -> f64 {
    maths::powf(offset.abs() / 1000.0, power)
}

/// The weight `mute` gives a sample at `t` seconds of a trace `offset` metres from its
/// source (signed, negative towards −x, as [`offsets`] gives them): 1 on the side it keeps,
/// its `weight` on the other, a half cosine between them over its `taper` (or an exponential
/// of that time constant), beginning at the line t = |offset| / velocity + delay. Within the
/// offsets it spares it is 1; beyond them it comes in over `spare_taper` metres, as
/// 1 - s (1 - w), s rising from 0 to 1 with a half cosine. It doesn't look at `shot`:
/// [`for_shot`] does. A mute that begins at the onsets takes [`mute_weight_from`].
pub fn mute_weight(mute: &MuteConfig, t: f64, offset: f64) -> f64 {
    mute_weight_from(mute, t, offset, None)
}

/// [`mute_weight`] for a trace whose onset, if `onset` gives it, is that many seconds from the
/// run's start: a mute that begins at the onsets (`onsets`) draws its line there, plus its
/// `delay`, instead of at |offset| / velocity + delay.
pub fn mute_weight_from(mute: &MuteConfig, t: f64, offset: f64, onset: Option<f64>) -> f64 {
    let strength = match mute.spare {
        None => 1.0,
        Some([from, to]) => {
            let past = (from - offset).max(offset - to);
            if past <= 0.0 {
                return 1.0;
            } else if past >= mute.spare_taper {
                1.0
            } else {
                0.5 * (1.0 - maths::cos(std::f64::consts::PI * past / mute.spare_taper))
            }
        }
    };
    let line = match onset {
        Some(onset) if mute.onsets => onset + mute.delay,
        _ => mute.velocity.map_or(0.0, |v| offset.abs() / v) + mute.delay,
    };
    // How far past the line towards the muted side.
    let past = match mute.keep {
        MuteSide::Before => t - line,
        MuteSide::After => line - t,
    };
    let kept = if past <= 0.0 {
        1.0
    } else {
        match mute.shape {
            MuteShape::Exponential => maths::exp(-past / mute.taper),
            MuteShape::Cosine if past >= mute.taper => 0.0,
            MuteShape::Cosine => 0.5 * (1.0 + maths::cos(std::f64::consts::PI * past / mute.taper)),
        }
    };
    let w = mute.weight + (1.0 - mute.weight) * kept;
    if strength < 1.0 {
        1.0 - strength * (1.0 - w)
    } else {
        w
    }
}

/// `mutes` as shot `shot` applies them: a mute meant for another shot weighs 1 everywhere
/// (its `weight` set to 1), rather than dropped, so that every shot's misfit holds what the
/// memory plan counts for a muted one.
pub fn for_shot(mutes: &[MuteConfig], shot: usize) -> Vec<MuteConfig> {
    mutes
        .iter()
        .map(|m| MuteConfig {
            weight: if m.shot.is_none_or(|s| s == shot) {
                m.weight
            } else {
                1.0
            },
            ..m.clone()
        })
        .collect()
}

/// Each receiver's horizontal distance from `cfg`'s source, both where a run puts them
/// (exactly, between nodes too): the offsets the mutes go by. Horizontal, not slant: slow waves along the
/// seafloor travel at the same offset whatever the source's depth. Signed by the side of the
/// source the receiver lies on along x (negative towards −x), for the offsets a mute spares;
/// its line goes by the distance alone. One source only (a shot).
pub fn offsets(cfg: &Config) -> Result<Vec<f64>> {
    ensure!(
        cfg.sources.len() == 1,
        "mutes go by one source's offsets, and this run has {} sources",
        cfg.sources.len()
    );
    let grid = Simulation::grid(cfg)?;
    let at = |p: [f64; 3]| -> Result<[f64; 2]> {
        let c = grid
            .coordinates(p)
            .with_context(|| format!("{p:?} is off the grid"))?;
        Ok([c[0] * grid.h[0], c[1] * grid.h[1]])
    };
    let source = at(cfg.sources[0].position)?;
    cfg.receivers
        .positions()?
        .into_iter()
        .map(|p| {
            let r = at(p)?;
            let (dx, dy) = (r[0] - source[0], r[1] - source[1]);
            Ok(maths::hypot(dx, dy).copysign(dx))
        })
        .collect()
}

/// A digital Butterworth low-pass (Butterworth 1930) applied forwards, then backwards, with
/// zero initial conditions: zero phase, and the magnitude response squared, so the corner
/// frequency is where the amplitude halves and the roll-off is twice the order's.
///
/// Each pass is a causal recursive filter started at rest, which on N samples is the lower
/// triangular Toeplitz matrix H of its impulse response. Reversing time turns H into
/// R H R = Hᵀ, so the forward–backward filter F = R H R H = Hᵀ H is symmetric: it is its own
/// transpose, and the adjoint source of χ(F s, F d) is F applied to ∂χ/∂(F s).
///
/// The forward pass rings on after the last sample, so each trace is extended with zeros for
/// as long as that ringing lasts, filtered, and cut back: Pᵀ F P, still symmetric, and exact
/// for a trace at rest by its end. Without the zeros the last ~3/f_c of every trace came out
/// distorted. A trace at rest at its start needs no zeros there: the forward pass runs first.
/// Steady-state initial conditions or mirrored padding, as some libraries use, would make the
/// filter unsymmetric.
#[derive(Clone, Debug)]
pub struct Lowpass {
    /// Second-order sections (b0, b1, b2, a1, a2), with a first-order one as (b0, b1, 0, a1, 0)
    /// for odd orders.
    sections: Vec<[f64; 5]>,
    /// Zeros appended to each trace before filtering.
    pad: usize,
}

impl Lowpass {
    /// A Butterworth low-pass of `order` with its corner (each pass's -3 dB point) at `corner`
    /// Hz, for samples `interval` seconds apart: the analog prototype's poles, prewarped and
    /// mapped by the bilinear transform.
    pub fn butterworth(corner: f64, interval: f64, order: usize) -> Result<Self> {
        ensure!(interval > 0.0, "the sample interval must be positive");
        ensure!(
            (1..=16).contains(&order),
            "the filter order must be 1 to 16"
        );
        let nyquist = 0.5 / interval;
        // Near the Nyquist frequency the filter barely filters, and its poles approach the
        // unit circle, so their ringing (and the zeros below) would grow without bound.
        ensure!(
            corner > 0.0 && corner <= 0.8 * nyquist,
            "the corner frequency {corner} Hz must lie between 0 and 0.8 of the traces' \
             Nyquist frequency, {nyquist} Hz"
        );
        let k = maths::tan(std::f64::consts::PI * corner * interval);
        let mut sections = Vec::with_capacity(order.div_ceil(2));
        for i in 0..order / 2 {
            // s² + 2ζ s + 1 for each pair of conjugate poles, ζ = sin(π(2i + 1)/(2n)).
            let a =
                2.0 * maths::sin(std::f64::consts::PI * (2 * i + 1) as f64 / (2 * order) as f64);
            let norm = 1.0 / (1.0 + a * k + k * k);
            let b0 = k * k * norm;
            sections.push([
                b0,
                2.0 * b0,
                b0,
                2.0 * (k * k - 1.0) * norm,
                (1.0 - a * k + k * k) * norm,
            ]);
        }
        if order % 2 == 1 {
            let norm = 1.0 / (1.0 + k);
            sections.push([k * norm, k * norm, 0.0, (k - 1.0) * norm, 0.0]);
        }
        // The impulse response decays as rⁿ, r the largest pole radius of the digital filter
        // (z² + a1 z + a2 = 0 for a section, z = -a1 for the first-order one): append zeros
        // until rⁿ is below 10⁻⁶, with a margin of 10%. Far below the Nyquist frequency that is
        // the analog prototype's exp(-2π f_c sin(π/2n) t); near it, the bilinear transform's
        // warping slows the decay.
        let radius = sections
            .iter()
            .map(|&[_, _, b2, a1, a2]| {
                if b2 == 0.0 && a2 == 0.0 {
                    a1.abs()
                } else if a1 * a1 < 4.0 * a2 {
                    a2.sqrt()
                } else {
                    let root = (a1 * a1 - 4.0 * a2).sqrt();
                    (0.5 * (-a1 + root)).abs().max((0.5 * (-a1 - root)).abs())
                }
            })
            .fold(0.0f64, f64::max);
        let pad = (1.1 * maths::ln(1e6f64) / -maths::ln(radius)).ceil() as usize;
        Ok(Self { sections, pad })
    }

    /// Filters `x` in place, forwards then backwards, as if zeros followed it.
    pub fn apply(&self, x: &mut [f64]) {
        let mut y = Vec::with_capacity(x.len() + self.pad);
        y.extend_from_slice(x);
        y.resize(x.len() + self.pad, 0.0);
        self.causal(&mut y);
        y.reverse();
        self.causal(&mut y);
        y.reverse();
        x.copy_from_slice(&y[..x.len()]);
    }

    /// One causal pass from rest, section by section (transposed direct form II).
    fn causal(&self, x: &mut [f64]) {
        for &[b0, b1, b2, a1, a2] in &self.sections {
            let (mut z1, mut z2) = (0.0, 0.0);
            for v in x.iter_mut() {
                let input = *v;
                let out = b0 * input + z1;
                z1 = b1 * input - a1 * out + z2;
                z2 = b2 * input - a2 * out;
                *v = out;
            }
        }
    }
}

/// What a [`Measure`] does to every trace before it is compared, F M: its mutes and its gain
/// with offset, then its low-pass filter.
#[derive(Clone, Debug)]
struct Transform {
    filter: Option<Lowpass>,
    mutes: Vec<MuteConfig>,
    /// The power of the gain with offset, if any.
    gain: Option<f64>,
    /// With mutes or a gain, each receiver's offset from the source.
    offsets: Vec<f64>,
    /// Where a mute begins at the onsets, each receiver's (s), shared with the shot that
    /// holds them.
    onsets: Option<Arc<Vec<f32>>>,
    /// Samples per trace, and the seconds between them.
    samples: usize,
    interval: f64,
}

impl Transform {
    /// `measure`'s filter, mutes and gain for traces of `samples` samples `interval` seconds
    /// apart at `receivers` receivers, `offsets` metres from the source (only mutes and the
    /// gain need them), with their `onsets` (only a mute that begins at them needs them).
    fn new(
        measure: &Measure,
        receivers: usize,
        samples: usize,
        interval: f64,
        offsets: &[f64],
        onsets: Option<&Arc<Vec<f32>>>,
    ) -> Result<Self> {
        let filter = measure
            .max_frequency
            .map(|f| Lowpass::butterworth(f, interval, measure.filter_order))
            .transpose()?;
        if let Some(p) = measure.offset_gain {
            ensure!(
                p.is_finite() && p > 0.0,
                "a stage's offset_gain must be positive, not {p}"
            );
        }
        let offsets = if !measure.weighs_offsets() {
            Vec::new()
        } else {
            measure.mutes.iter().try_for_each(check_mute)?;
            ensure!(
                offsets.len() == receivers,
                "{} offsets for {receivers} receivers",
                offsets.len()
            );
            offsets.to_vec()
        };
        let onsets = if measure.mutes.iter().any(|m| m.onsets) {
            let onsets = onsets.context(
                "a mute begins at the traces' onsets, but the observed traces bring none \
                 (onset.npy)",
            )?;
            ensure!(
                onsets.len() == receivers,
                "{} onsets for {receivers} receivers",
                onsets.len()
            );
            ensure!(
                onsets.iter().all(|t| t.is_finite()),
                "every trace's onset must be finite"
            );
            Some(Arc::clone(onsets))
        } else {
            None
        };
        Ok(Self {
            filter,
            mutes: measure.mutes.clone(),
            gain: measure.offset_gain,
            offsets,
            onsets,
            samples,
            interval,
        })
    }

    /// Whether it changes a trace at all.
    fn changes(&self) -> bool {
        self.filter.is_some() || !self.mutes.is_empty() || self.gain.is_some()
    }

    /// Each sample's weight on the trace of `receiver`, if there are mutes or a gain: the
    /// product of every mute's, times the gain.
    fn mute(&self, receiver: usize) -> Option<Vec<f64>> {
        if self.mutes.is_empty() && self.gain.is_none() {
            return None;
        }
        let x = self.offsets[receiver];
        let onset = self.onsets.as_ref().map(|o| o[receiver] as f64);
        let gain = self.gain.map_or(1.0, |p| offset_gain(p, x));
        Some(
            (0..self.samples)
                .map(|m| {
                    let t = m as f64 * self.interval;
                    let muted: f64 = self
                        .mutes
                        .iter()
                        .map(|mute| mute_weight_from(mute, t, x, onset))
                        .product();
                    muted * gain
                })
                .collect(),
        )
    }

    /// The transform of `receiver`'s traces, its mute weights worked out once for all that
    /// is done to a trace.
    fn of(&self, receiver: usize) -> TraceTransform<'_> {
        TraceTransform {
            mute: self.mute(receiver),
            filter: self.filter.as_ref(),
        }
    }
}

/// What a run refuses of a mute.
fn check_mute(m: &MuteConfig) -> Result<()> {
    ensure!(
        m.velocity.is_none_or(|v| v.is_finite() && v > 0.0),
        "a mute's velocity must be positive"
    );
    ensure!(
        m.taper.is_finite() && m.taper > 0.0,
        "a mute's taper must be positive"
    );
    ensure!(m.delay.is_finite(), "a mute's delay must be finite");
    ensure!(
        (0.0..=1.0).contains(&m.weight),
        "a mute's weight must lie between 0 and 1"
    );
    ensure!(
        m.spare
            .is_none_or(|[a, b]| a.is_finite() && b.is_finite() && a <= b),
        "a mute's spared offsets must be finite, the smaller first"
    );
    ensure!(
        m.spare_taper.is_finite() && m.spare_taper >= 0.0,
        "a mute's spare_taper must not be negative"
    );
    ensure!(
        !(m.onsets && m.velocity.is_some()),
        "a mute that begins at the onsets takes no velocity"
    );
    Ok(())
}

/// A [`Transform`] for one receiver's traces.
struct TraceTransform<'a> {
    /// Each sample's mute weight, if there are mutes.
    mute: Option<Vec<f64>>,
    filter: Option<&'a Lowpass>,
}

impl TraceTransform<'_> {
    /// F M applied to a trace: muted, then filtered. Muting first keeps what it removes out
    /// of what is compared: filtering first would smear a muted arrival across the line (by
    /// about a period of the corner, both ways, the filter having zero phase), where the mute
    /// can no longer reach it, and would lengthen a kept arrival into the taper, which then
    /// clips it.
    fn apply(&self, trace: &mut [f64]) {
        if let Some(w) = &self.mute {
            trace.iter_mut().zip(w).for_each(|(v, w)| *v *= w);
        }
        if let Some(f) = self.filter {
            f.apply(trace);
        }
    }

    /// (F M)ᵀ = M F applied to a derivative with respect to the transformed trace, F being
    /// symmetric and M diagonal.
    fn apply_transpose(&self, trace: &mut [f64]) {
        if let Some(f) = self.filter {
            f.apply(trace);
        }
        if let Some(w) = &self.mute {
            trace.iter_mut().zip(w).for_each(|(v, w)| *v *= w);
        }
    }

    /// The samples of a trace of `samples` that the mutes keep any of: all of them without
    /// mutes, none if they keep nothing. The transport misfit compares only these, so that a
    /// window's muted part adds no mass.
    fn support(&self, samples: usize) -> std::ops::Range<usize> {
        match &self.mute {
            None => 0..samples,
            Some(w) => match w.iter().position(|&w| w > 0.0) {
                None => 0..0,
                Some(first) => first..w.iter().rposition(|&w| w > 0.0).unwrap() + 1,
            },
        }
    }
}

/// What a kind of misfit keeps to measure a trace with.
#[derive(Clone, Debug)]
enum Method {
    L2,
    /// The largest lag sought, in samples.
    Traveltime {
        max_lag: usize,
    },
    /// The time–frequency cells.
    Phase(Gabor),
    Envelope,
    Wasserstein,
    /// The matching filters' longest lag, in samples.
    Awi {
        max_lag: usize,
    },
}

impl Method {
    /// What `measure`'s kind keeps for traces of `samples` samples `interval` seconds apart.
    fn new(measure: &Measure, samples: usize, interval: f64) -> Result<Self> {
        if let Some(shift) = measure.max_shift {
            ensure!(shift > 0.0, "max_shift must be positive");
        }
        // `max_shift` in samples, if it is given: a lag a trace of two samples or more has.
        let asked = || {
            measure
                .max_shift
                .map(|shift| ((shift / interval).round() as usize).clamp(1, samples - 1))
        };
        Ok(match measure.kind {
            MisfitKind::L2 => Self::L2,
            MisfitKind::Traveltime => {
                ensure!(
                    samples >= 3,
                    "the traveltime misfit needs at least three samples per trace"
                );
                Self::Traveltime {
                    max_lag: asked().unwrap_or(samples - 1),
                }
            }
            MisfitKind::Phase => Self::Phase(Gabor::for_measure(measure, interval)?),
            MisfitKind::Envelope => Self::Envelope,
            MisfitKind::Wasserstein => Self::Wasserstein,
            MisfitKind::Awi => {
                ensure!(
                    samples >= 2,
                    "the awi misfit needs at least two samples per trace"
                );
                Self::Awi {
                    max_lag: asked().unwrap_or((samples / 4).max(1)),
                }
            }
        })
    }

    /// Bytes it holds: the phase misfit's kernels.
    fn memory_bytes(&self) -> usize {
        match self {
            Self::Phase(gabor) => gabor.memory_bytes(),
            _ => 0,
        }
    }
}

/// A trace's misfit from the synthetic trace as it is compared, the observed one and the
/// trace's transform: the misfit, its derivative with respect to the compared trace if asked
/// for, and for `phase` the sum of its squared cell weights (1 for the others).
type TraceMeasure<'a> = dyn Fn(&[f64], &[f32], &TraceTransform) -> (f64, Vec<f64>, f64) + Sync + 'a;

/// One shot's misfit as a [`Measure`] takes it: the observed traces, muted and filtered if it
/// mutes or filters, and the weights it gives them. Traces are laid out as [`crate::receiver::Receivers::traces`]
/// keeps them: one array per component, receiver-major, `samples` per trace.
#[derive(Clone, Debug)]
pub struct Misfit {
    measure: Measure,
    transform: Transform,
    /// The observed traces, muted and filtered if the measure mutes or filters; shared with the
    /// caller if it does neither.
    observed: Arc<Vec<Vec<f32>>>,
    /// `l2`: each component's weight. Otherwise each trace's (component-major), 0 for one
    /// too quiet to measure; for `envelope` its component's weight where it isn't.
    weights: Vec<f64>,
    method: Method,
}

/// Velocity traces quieter than this fraction of the loudest velocity trace's energy (and
/// pressure traces than the loudest pressure trace's) aren't measured by the trace-by-trace
/// misfits: a shift or a phase of noise would only mislead.
const QUIET: f64 = 1e-4;

impl Misfit {
    /// Prepares `measure` of synthetic traces against `observed` ones, sampled every
    /// `interval` seconds from the run's start, `samples` per trace, of `components`, at
    /// receivers `offsets` metres from the source ([`offsets`]; only mutes need them).
    pub fn new(
        measure: Measure,
        observed: &Arc<Vec<Vec<f32>>>,
        components: &[Component],
        samples: usize,
        interval: f64,
        offsets: &[f64],
    ) -> Result<Self> {
        Self::with_onsets(
            measure, observed, components, samples, interval, offsets, None,
        )
    }

    /// [`Misfit::new`] with each receiver's `onset` (s from the run's start), which a mute
    /// that begins at the onsets needs and shares rather than copies.
    pub fn with_onsets(
        measure: Measure,
        observed: &Arc<Vec<Vec<f32>>>,
        components: &[Component],
        samples: usize,
        interval: f64,
        offsets: &[f64],
        onsets: Option<&Arc<Vec<f32>>>,
    ) -> Result<Self> {
        ensure!(
            observed.len() == components.len(),
            "{} observed components for {} recorded",
            observed.len(),
            components.len()
        );
        ensure!(samples > 0, "the traces have no samples");
        for (c, o) in components.iter().zip(observed.iter()) {
            ensure!(
                o.len().is_multiple_of(samples),
                "{} holds {} values, not a whole number of {samples}-sample traces",
                c.name(),
                o.len()
            );
        }
        let receivers = observed.first().map_or(0, |o| o.len() / samples);
        let transform = Transform::new(&measure, receivers, samples, interval, offsets, onsets)?;
        let method = Method::new(&measure, samples, interval)?;
        // The observed traces as the synthetic ones will be compared: muted, then filtered.
        let observed = if transform.changes() {
            Arc::new(
                observed
                    .iter()
                    .map(|o| {
                        let mut out: Vec<f32> = Vec::with_capacity(o.len());
                        for (r, trace) in o.chunks(samples).enumerate() {
                            let mut t: Vec<f64> = trace.iter().map(|&v| v as f64).collect();
                            transform.of(r).apply(&mut t);
                            out.extend(t.into_iter().map(|v| v as f32));
                        }
                        out
                    })
                    .collect(),
            )
        } else {
            Arc::clone(observed)
        };
        let weights = weights(&measure, &observed, components, samples);
        Ok(Self {
            measure,
            transform,
            observed,
            weights,
            method,
        })
    }

    pub fn measure(&self) -> &Measure {
        &self.measure
    }

    /// The misfit of `synthetic` traces.
    pub fn value(&self, synthetic: &[Vec<f32>]) -> Result<f64> {
        Ok(self.compute(synthetic, false)?.0)
    }

    /// The misfit of `synthetic` traces and its derivative with respect to every sample: the
    /// adjoint source.
    pub fn evaluate(&self, synthetic: &[Vec<f32>]) -> Result<(f64, Vec<Vec<f32>>)> {
        self.compute(synthetic, true)
    }

    /// How strongly the misfit weighs each trace (per component, per receiver) in the
    /// Gauss–Newton Hessian: the square of its adjoint source's size per unit change of the
    /// trace. The L2 misfit's is its weight, times the trace's mean squared mute weight if it
    /// mutes (0 for a trace muted entirely, which adds nothing to the gradient; a mute that
    /// varies in time has no one number, and this one is right at both ends); the envelope
    /// misfit's likewise, its derivative being about as large as L2's. The time
    /// shifts and phases are judged on the muted traces already. The time shift's derivative is about the
    /// observed slope over its energy, ∂T/∂s ≈ ḋ/Σḋ², so its weight is 1/Σḋ², and the
    /// transport and matching-filter misfits, which measure time too, are taken alike; the phase
    /// misfit compares unit phasors, about ‖δs‖²/E per trace (E the observed energy), divided
    /// by the component's number of measured traces as its normalisation does. Quiet traces,
    /// which the trace-by-trace misfits leave out, weigh 0. Built from the observed traces only.
    pub fn receiver_weights(&self) -> Vec<Vec<f64>> {
        let n = self.transform.samples;
        // Each receiver's mean squared mute weight, for L2.
        let kept: Vec<f64> = (0..self.transform.offsets.len())
            .map(|r| {
                self.transform
                    .mute(r)
                    .map_or(1.0, |m| m.iter().map(|w| w * w).sum::<f64>() / n as f64)
            })
            .collect();
        let mut first = 0;
        self.observed
            .iter()
            .enumerate()
            .map(|(c, o)| {
                let traces = o.len() / n;
                let active = match self.measure.kind {
                    MisfitKind::L2 => 1,
                    _ => self.weights[first..first + traces]
                        .iter()
                        .filter(|&&w| w > 0.0)
                        .count()
                        .max(1),
                };
                let w: Vec<f64> = o
                    .chunks(n)
                    .enumerate()
                    .map(|(r, d)| match self.measure.kind {
                        MisfitKind::L2 => self.weights[c] * kept.get(r).copied().unwrap_or(1.0),
                        MisfitKind::Envelope => {
                            self.weights[first + r] * kept.get(r).copied().unwrap_or(1.0)
                        }
                        kind => {
                            let w = self.weights[first + r];
                            let energy: f64 = if kind != MisfitKind::Phase {
                                d.windows(3)
                                    .map(|x| (0.5 * (x[2] as f64 - x[0] as f64)).powi(2))
                                    .sum()
                            } else {
                                d.iter().map(|&x| (x as f64).powi(2)).sum::<f64>() * active as f64
                            };
                            if w > 0.0 && energy > 0.0 {
                                w / energy
                            } else {
                                0.0
                            }
                        }
                    })
                    .collect();
                if self.measure.kind != MisfitKind::L2 {
                    first += traces;
                }
                w
            })
            .collect()
    }

    /// A random adjoint source z for every sample, of the traces as recorded, whose
    /// covariance is the misfit's Gauss–Newton weight on them: with `draw` giving independent
    /// values of mean 0 and variance 1 (signs), the gradient run it drives returns Jᵀz, and
    /// E[(Jᵀz)²] is the diagonal of the Gauss–Newton Hessian JᵀWJ, for one gradient run per
    /// probe (Bekas, Kokiopoulou & Saad 2007's estimator of a diagonal).
    ///
    /// For L2 it is exact: z = (FM)ᵀ √w ξ, so E[zzᵀ] = (FM)ᵀ w (FM), the misfit's Hessian with
    /// respect to the samples, filter, mutes and weights included. The trace-by-trace misfits'
    /// Hessians have rank one (the time shift) or a few per trace, along the observed waveform;
    /// for them z is a trace's weight from [`Misfit::receiver_weights`] on noise in the band the
    /// misfit sees, which keeps their scale and band but not their shape. Draws go component by
    /// component, receiver by receiver, sample by sample, so a seed gives the same probe.
    pub fn probe(&self, draw: &mut dyn FnMut() -> f64) -> Vec<Vec<f32>> {
        let n = self.transform.samples;
        let weights = match self.measure.kind {
            MisfitKind::L2 => self
                .observed
                .iter()
                .zip(&self.weights)
                .map(|(o, &w)| vec![w; o.len() / n])
                .collect(),
            _ => self.receiver_weights(),
        };
        weights
            .iter()
            .map(|w| {
                let mut out = Vec::with_capacity(w.len() * n);
                for (r, &w) in w.iter().enumerate() {
                    let root = w.max(0.0).sqrt();
                    let mut z: Vec<f64> = (0..n).map(|_| root * draw()).collect();
                    self.transform.of(r).apply_transpose(&mut z);
                    out.extend(z.into_iter().map(|v| v as f32));
                }
                out
            })
            .collect()
    }

    /// The misfit's Hessian in the samples applied to a change of the synthetic traces
    /// (`change`, in their layout): the adjoint source whose gradient run, after a Born run
    /// that gave `change` = J δm, is the Gauss–Newton Hessian's product JᵀWJ δm. For L2 it is
    /// (FM)ᵀ w (FM) δd, exact; the trace-by-trace misfits' Hessians depend on the synthetic
    /// traces and aren't offered.
    pub fn gauss_newton_source(&self, change: &[Vec<f32>]) -> Result<Vec<Vec<f32>>> {
        ensure!(
            self.measure.kind == MisfitKind::L2,
            "the Gauss–Newton products are only for the L2 misfit"
        );
        ensure!(
            change.len() == self.observed.len(),
            "{} changed components for {} observed",
            change.len(),
            self.observed.len()
        );
        let n = self.transform.samples;
        Ok(change
            .iter()
            .zip(&self.weights)
            .map(|(c, &w)| {
                let mut out = Vec::with_capacity(c.len());
                for (r, trace) in c.chunks(n).enumerate() {
                    let transform = self.transform.of(r);
                    let mut z: Vec<f64> = trace.iter().map(|&v| v as f64).collect();
                    transform.apply(&mut z);
                    z.iter_mut().for_each(|v| *v *= w);
                    transform.apply_transpose(&mut z);
                    out.extend(z.into_iter().map(|v| v as f32));
                }
                out
            })
            .collect())
    }

    /// Bytes it holds besides the observed traces and onsets it shares with the caller: its
    /// muted and filtered copy of the traces if it mutes or filters, the weights, the
    /// receivers' offsets if it mutes, and the phase misfit's kernels.
    pub fn memory_bytes(&self) -> usize {
        let transformed = if self.transform.changes() {
            4 * self.observed.iter().map(Vec::len).sum::<usize>()
        } else {
            0
        };
        transformed
            + 8 * (self.weights.len() + self.transform.offsets.len())
            + self.method.memory_bytes()
    }

    /// [`Misfit::memory_bytes`] of a misfit `measure` would set up for one shot of
    /// `receivers` receivers recording `components` components, `samples` samples per trace
    /// `interval` seconds apart, worked out beforehand.
    pub fn held_bytes(
        measure: &Measure,
        receivers: usize,
        components: usize,
        samples: usize,
        interval: f64,
    ) -> Result<usize> {
        let traces = receivers * components;
        let muted = measure.weighs_offsets();
        let filtered = if measure.max_frequency.is_some() || muted {
            4 * traces * samples + if muted { 8 * receivers } else { 0 }
        } else {
            0
        };
        let weights = 8 * match measure.kind {
            MisfitKind::L2 => components,
            _ => traces,
        };
        let kernels = match measure.kind {
            MisfitKind::Phase => Gabor::for_measure(measure, interval)?.memory_bytes(),
            _ => 0,
        };
        Ok(filtered + weights + kernels)
    }

    fn compute(&self, synthetic: &[Vec<f32>], derivative: bool) -> Result<(f64, Vec<Vec<f32>>)> {
        ensure!(
            synthetic.len() == self.observed.len(),
            "{} synthetic components for {} observed",
            synthetic.len(),
            self.observed.len()
        );
        for (s, o) in synthetic.iter().zip(self.observed.iter()) {
            ensure!(
                s.len() == o.len(),
                "{} synthetic samples for {} observed",
                s.len(),
                o.len()
            );
        }
        if matches!(self.method, Method::L2) && !self.transform.changes() {
            return l2_misfit(synthetic, &self.observed, &self.weights);
        }
        let n = self.transform.samples;
        let measured = self.trace_measure(derivative);
        let mut total = 0.0f64;
        let mut residuals = Vec::with_capacity(synthetic.len());
        let mut first_trace = 0;
        for (c, (s, o)) in synthetic.iter().zip(self.observed.iter()).enumerate() {
            let traces = s.len() / n;
            // Each trace's misfit and derivative, and for `phase` the sum of its squared cell
            // weights, by which the component's misfit is then divided.
            let per_trace: Vec<(f64, Vec<f64>, f64)> = s
                .par_chunks(n)
                .zip(o.par_chunks(n))
                .enumerate()
                .map(|(r, (s, o))| {
                    let w = match self.method {
                        Method::L2 => self.weights[c],
                        _ => self.weights[first_trace + r],
                    };
                    if w == 0.0 {
                        return (0.0, vec![0.0; if derivative { n } else { 0 }], 0.0);
                    }
                    let transform = self.transform.of(r);
                    let mut s: Vec<f64> = s.iter().map(|&v| v as f64).collect();
                    transform.apply(&mut s);
                    let (m, mut g, cells) = measured(&s, o, &transform);
                    if derivative {
                        g.iter_mut().for_each(|v| *v *= w);
                        transform.apply_transpose(&mut g);
                    }
                    (w * m, g, w * cells)
                })
                .collect();
            first_trace += traces;
            let scale = if matches!(self.method, Method::Phase(_)) {
                let cells: f64 = per_trace.iter().map(|t| t.2).sum();
                if cells > 0.0 { 1.0 / cells } else { 0.0 }
            } else {
                1.0
            };
            total += scale * per_trace.iter().map(|t| t.0).sum::<f64>();
            residuals.push(if derivative {
                per_trace
                    .into_iter()
                    .flat_map(|t| t.1)
                    .map(|v| (scale * v) as f32)
                    .collect()
            } else {
                Vec::new()
            });
        }
        ensure!(total.is_finite(), "the misfit isn't finite");
        Ok((total, residuals))
    }

    /// What an evaluation measures each trace with, set up once for all of them.
    fn trace_measure(&self, derivative: bool) -> Box<TraceMeasure<'_>> {
        fn alone((m, g): (f64, Vec<f64>)) -> (f64, Vec<f64>, f64) {
            (m, g, 1.0)
        }
        let (n, interval) = (self.transform.samples, self.transform.interval);
        match &self.method {
            Method::L2 => Box::new(move |s, o, _| alone(l2_trace(s, o, derivative))),
            Method::Traveltime { max_lag } => Box::new(move |s, o, _| {
                alone(traveltime_trace(s, o, *max_lag, interval, derivative))
            }),
            Method::Phase(gabor) => Box::new(move |s, o, _| phase_trace(s, o, gabor, derivative)),
            Method::Envelope => {
                // Long enough that a trace's Hilbert transform wraps round little.
                let fft = Fft::at_least(2 * n);
                Box::new(move |s, o, _| alone(envelope_trace(s, o, &fft, derivative)))
            }
            Method::Wasserstein => Box::new(move |s, o, transform| {
                alone(wasserstein_trace(
                    s,
                    o,
                    transform.support(n),
                    interval,
                    derivative,
                ))
            }),
            Method::Awi { max_lag } => {
                // Long enough that a filter's correlations don't wrap round at all.
                let fft = Fft::at_least(n + 4 * max_lag + 1);
                Box::new(move |s, o, _| {
                    alone(awi_trace(s, o, *max_lag, interval, &fft, derivative))
                })
            }
        }
    }
}

/// The weights `measure` gives the observed traces as they are compared: for `l2` each
/// component's, otherwise each trace's (component-major).
fn weights(
    measure: &Measure,
    observed: &[Vec<f32>],
    components: &[Component],
    samples: usize,
) -> Vec<f64> {
    match measure.kind {
        MisfitKind::L2 if measure.balance => balancing_weights(observed, components),
        MisfitKind::L2 => vec![1.0; observed.len()],
        MisfitKind::Envelope => {
            // As L2 weighs the components, each trace by its component's weight.
            let by_component = if measure.balance {
                balancing_weights(observed, components)
            } else {
                vec![1.0; observed.len()]
            };
            let measured = trace_weights(observed, components, samples);
            let mut w = Vec::with_capacity(measured.len());
            for (o, c) in observed.iter().zip(by_component) {
                let first = w.len();
                w.extend(
                    measured[first..first + o.len() / samples]
                        .iter()
                        .map(|m| m * c),
                );
            }
            w
        }
        MisfitKind::Traveltime | MisfitKind::Phase | MisfitKind::Wasserstein | MisfitKind::Awi => {
            trace_weights(observed, components, samples)
        }
    }
}

/// Each trace's weight in the trace-by-trace misfits, component-major: 1, or 0 for a trace
/// quieter than [`QUIET`] times the loudest of its kind (velocity or pressure).
fn trace_weights(observed: &[Vec<f32>], components: &[Component], samples: usize) -> Vec<f64> {
    let energy: Vec<Vec<f64>> = observed
        .iter()
        .map(|o| {
            o.chunks(samples)
                .map(|t| t.iter().map(|&v| (v as f64).powi(2)).sum())
                .collect()
        })
        .collect();
    let pressure = |c: &Component| matches!(c, Component::P);
    let loudest = |p: bool| {
        components
            .iter()
            .zip(&energy)
            .filter(|(c, _)| pressure(c) == p)
            .flat_map(|(_, e)| e)
            .fold(0.0f64, |m, &e| m.max(e))
    };
    let [velocity, pressure_max] = [loudest(false), loudest(true)];
    components
        .iter()
        .zip(&energy)
        .flat_map(|(c, e)| {
            let floor = QUIET * if pressure(c) { pressure_max } else { velocity };
            e.iter()
                .map(move |&e| if e > 0.0 && e >= floor { 1.0 } else { 0.0 })
        })
        .collect()
}

/// ½ Σ (s - d)² over a (filtered) trace, and its derivative s - d.
fn l2_trace(s: &[f64], d: &[f32], derivative: bool) -> (f64, Vec<f64>) {
    let r: Vec<f64> = s.iter().zip(d).map(|(&a, &b)| a - b as f64).collect();
    let m = 0.5 * r.iter().map(|x| x * x).sum::<f64>();
    (m, if derivative { r } else { Vec::new() })
}

/// The cross-correlation time shift T between a synthetic trace s and an observed one d, and
/// ½ T² with its derivative with respect to s (Luo & Schuster 1991, whose Δτ is -T).
///
/// C(k) = Σₙ s[n + k] d[n] peaks at the lag k* (|k*| ≤ `max_lag`) that best moves d onto s, so
/// T > 0 when the synthetic arrives late. A parabola through C(k* - 1), C(k*) and C(k* + 1)
/// refines it: T = (k* + δ) Δt, δ = (a - c) / (2(a - 2b + c)) with (a, b, c) those three
/// values, so |δ| ≤ ½ wherever k* is inside the lags sought. T is continuous where k* jumps
/// (both parabolas then give the same half-sample shift), and differentiable between:
/// ∂C(j)/∂s[m] = d[m - j], and by the quotient rule ∂δ/∂a = (c - b)/D², ∂δ/∂b = (a - c)/D²,
/// ∂δ/∂c = (b - a)/D², D = a - 2b + c. The exact derivative is built from the observed trace
/// (its slope at the shift found); the familiar adjoint source made of the synthetic's own
/// slope (Tromp et al. 2005) is its limit when d is a shifted copy of s.
///
/// At the largest lag sought δ is held within ±½ (with no derivative while held), so T
/// saturates at ±(`max_lag` + ½) Δt instead of extrapolating. A synthetic that correlates
/// nowhere positively with d (a silent one, say) gets that saturated shift too, so a model
/// can't lower the misfit by silencing a trace.
pub fn traveltime_trace(
    s: &[f64],
    d: &[f32],
    max_lag: usize,
    interval: f64,
    derivative: bool,
) -> (f64, Vec<f64>) {
    let n = s.len();
    let max_lag = max_lag.clamp(1, n.saturating_sub(1).max(1)) as isize;
    let c = |k: isize| -> f64 {
        let (from, to) = (0.max(-k), (n as isize).min(n as isize - k));
        (from..to)
            .map(|i| s[(i + k) as usize] * d[i as usize] as f64)
            .sum()
    };
    let mut best = (0, f64::NEG_INFINITY);
    for k in -max_lag..=max_lag {
        let v = c(k);
        if v > best.1 {
            best = (k, v);
        }
    }
    let held = |t: f64| {
        (
            0.5 * t * t,
            if derivative { vec![0.0; n] } else { Vec::new() },
        )
    };
    let (k, b) = best;
    if b <= 0.0 {
        return held((max_lag as f64 + 0.5) * interval);
    }
    let (a, cc) = (c(k - 1), c(k + 1));
    let den = a - 2.0 * b + cc;
    let raw = if den < 0.0 {
        (a - cc) / (2.0 * den)
    } else {
        f64::NAN
    };
    // Only at the largest lags can the parabola open upwards or its top lie beyond ±½.
    if raw.is_nan() || raw.abs() > 0.5 {
        let delta = if k > 0 { 0.5 } else { -0.5 };
        return held((k as f64 + delta) * interval);
    }
    let t = (k as f64 + raw) * interval;
    let m = 0.5 * t * t;
    if !derivative {
        return (m, Vec::new());
    }
    let mut g = vec![0.0; n];
    let d2 = den * den;
    // ∂(½T²)/∂s = T Δt ∂δ/∂s, each lag's share through ∂C(j)/∂s[i] = d[i - j].
    for (j, dd) in [
        (k - 1, (cc - b) / d2),
        (k, (a - cc) / d2),
        (k + 1, (b - a) / d2),
    ] {
        let f = t * interval * dd;
        for (i, gi) in g.iter_mut().enumerate() {
            let src = i as isize - j;
            if (0..n as isize).contains(&src) {
                *gi += f * d[src as usize] as f64;
            }
        }
    }
    (m, g)
}

/// The phase misfit's regularisation: z is compared as z/√(|z|² + ε²), ε this fraction of the
/// observed trace's largest |z|.
const PHASE_EPSILON: f64 = 0.05;
/// Cells where the observed trace's |z| is below this fraction of its largest carry no weight.
const PHASE_CUT: f64 = 0.05;

/// The cells of a time–frequency representation that the phase misfit compares: a Gabor
/// transform (Fichtner et al. 2008) with Gaussian windows of width σ = 1/f₀, of unit norm,
/// every σ/2 and truncated at ±3σ, at frequencies every 1/(4πσ) Hz from the first above zero
/// to 1.2 times the top of the band, f_hi (below the Nyquist frequency, whose cells are real).
/// Each frequency's weight tapers off below f₀/4 and above f_hi.
#[derive(Clone, Debug)]
struct Gabor {
    /// Samples between window centres, and each window's half-width in samples.
    spacing: usize,
    half: usize,
    /// For each frequency, its taper and its kernel (Δ/√2π) g(mΔ) e^(-iωmΔ),
    /// m = -half..=half, as (re, im).
    frequencies: Vec<(f64, Vec<(f64, f64)>)>,
}

impl Gabor {
    /// The cells the phase misfit compares for `measure`, of traces sampled every `interval`
    /// seconds: from its dominant frequency to its filter's corner, or to the top of a Ricker
    /// wavelet's band, 2.5 f₀, without one.
    fn for_measure(measure: &Measure, interval: f64) -> Result<Self> {
        let f0 = measure
            .dominant_frequency
            .context("the phase misfit needs the data's dominant frequency")?;
        let f_hi = measure.max_frequency.unwrap_or(2.5 * f0);
        Self::new(f0, f_hi, interval)
    }

    fn new(f0: f64, f_hi: f64, interval: f64) -> Result<Self> {
        use std::f64::consts::PI;
        ensure!(
            f0 > 0.0 && f_hi > 0.0,
            "the phase misfit needs positive frequencies"
        );
        let sigma = 1.0 / f0;
        let spacing = ((0.5 * sigma / interval).round() as usize).max(1);
        let half = (3.0 * sigma / interval).ceil() as usize;
        let df = 1.0 / (4.0 * PI * sigma);
        let nyquist = 0.5 / interval;
        let norm = interval / (2.0 * PI).sqrt() * maths::powf(PI * sigma * sigma, -0.25);
        let mut frequencies = Vec::new();
        for j in 1.. {
            let f = j as f64 * df;
            if f > 1.2 * f_hi || f >= nyquist * (1.0 - 1e-9) {
                break;
            }
            let low = 1.0 - maths::exp(-(4.0 * f / f0).powi(2));
            let high = if f <= f_hi {
                1.0
            } else {
                maths::exp(-10.0 * (f / f_hi - 1.0))
            };
            let w = 2.0 * PI * f;
            let kernel = (0..=2 * half)
                .map(|i| {
                    let t = (i as f64 - half as f64) * interval;
                    let g = norm * maths::exp(-0.5 * (t / sigma).powi(2));
                    let (sin, cos) = maths::sin_cos(w * t);
                    (g * cos, -g * sin)
                })
                .collect();
            frequencies.push((low * high, kernel));
        }
        ensure!(
            !frequencies.is_empty(),
            "the phase misfit's band holds no frequency below the traces' Nyquist frequency"
        );
        Ok(Self {
            spacing,
            half,
            frequencies,
        })
    }

    /// Bytes its kernels hold.
    fn memory_bytes(&self) -> usize {
        self.frequencies.iter().map(|(_, k)| 16 * k.len()).sum()
    }

    /// For each window centre of a trace of `n` samples, the samples it reaches, and the
    /// kernel index of the first.
    fn windows(&self, n: usize) -> impl Iterator<Item = (std::ops::Range<usize>, usize)> + '_ {
        (0..n).step_by(self.spacing).map(move |c| {
            let from = c.saturating_sub(self.half);
            let to = (c + self.half + 1).min(n);
            (from..to, from + self.half - c)
        })
    }

    /// z for every cell, window by window, frequency by frequency.
    fn transform(&self, x: &[f64]) -> Vec<(f64, f64)> {
        let mut z = Vec::with_capacity(x.len().div_ceil(self.spacing) * self.frequencies.len());
        for (range, first) in self.windows(x.len()) {
            for (_, kernel) in &self.frequencies {
                let (mut re, mut im) = (0.0, 0.0);
                for (&v, &(kr, ki)) in x[range.clone()].iter().zip(&kernel[first..]) {
                    re += v * kr;
                    im += v * ki;
                }
                z.push((re, im));
            }
        }
        z
    }

    /// out[n] += Re Σ a G over every cell: the transform's transpose applied to the complex
    /// coefficients a, one per cell.
    fn add_transpose(&self, a: &[(f64, f64)], out: &mut [f64]) {
        let mut cells = a.iter();
        for (range, first) in self.windows(out.len()) {
            for (_, kernel) in &self.frequencies {
                let &(ar, ai) = cells.next().expect("a coefficient for every cell");
                if ar == 0.0 && ai == 0.0 {
                    continue;
                }
                for (o, &(kr, ki)) in out[range.clone()].iter_mut().zip(&kernel[first..]) {
                    *o += ar * kr - ai * ki;
                }
            }
        }
    }
}

/// The time–frequency phase misfit of a synthetic trace s against an observed one d, before
/// its component's normalisation: ½ Σ W² |u - u₀|² over the cells, its derivative, and Σ W².
///
/// u = z/√(|z|² + ε²) is the synthetic's Gabor coefficient z brought to unit length where it
/// is large, and u₀ likewise the observed one's. Where both are, |u - u₀|² = 2 - 2 cos Δφ ≈
/// Δφ², Fichtner et al.'s (2008) phase difference squared; ε keeps the misfit and its
/// derivative bounded where the synthetic lacks an arrival the observed trace has (|z| → 0),
/// and there is no branch cut at Δφ = ±π. W = taper(f) |z₀|/max|z₀| where that ratio is at
/// least [`PHASE_CUT`], else 0: built from the observed trace alone, so the misfit is one
/// smooth function of s. With q = |z|² + ε² and e = u - u₀, dχ = Re(A dz) with
/// A = W² q^(-½) (ē - Re(ē z) z̄/q), and dz = Σ G ds.
fn phase_trace(s: &[f64], d: &[f32], gabor: &Gabor, derivative: bool) -> (f64, Vec<f64>, f64) {
    let d: Vec<f64> = d.iter().map(|&v| v as f64).collect();
    let z0 = gabor.transform(&d);
    let largest = z0
        .iter()
        .map(|&(r, i)| maths::hypot(r, i))
        .fold(0.0f64, f64::max);
    let mut g = if derivative {
        vec![0.0; s.len()]
    } else {
        Vec::new()
    };
    if largest == 0.0 {
        return (0.0, g, 0.0);
    }
    let z = gabor.transform(s);
    let eps2 = (PHASE_EPSILON * largest).powi(2);
    let per_window = gabor.frequencies.len();
    let mut misfit = 0.0;
    let mut weights = 0.0;
    let mut a = Vec::with_capacity(if derivative { z.len() } else { 0 });
    for (i, (&(zr, zi), &(or, oi))) in z.iter().zip(&z0).enumerate() {
        let r = maths::hypot(or, oi) / largest;
        let w2 = if r >= PHASE_CUT {
            (gabor.frequencies[i % per_window].0 * r).powi(2)
        } else {
            0.0
        };
        if w2 == 0.0 {
            if derivative {
                a.push((0.0, 0.0));
            }
            continue;
        }
        weights += w2;
        let q = zr * zr + zi * zi + eps2;
        let q0 = or * or + oi * oi + eps2;
        let (er, ei) = (
            zr / q.sqrt() - or / q0.sqrt(),
            zi / q.sqrt() - oi / q0.sqrt(),
        );
        misfit += 0.5 * w2 * (er * er + ei * ei);
        if derivative {
            // ē = er - i ei and z̄ = zr - i zi; Re(ē z) = er zr + ei zi.
            let p = (er * zr + ei * zi) / q;
            let f = w2 / q.sqrt();
            a.push((f * (er - p * zr), f * (p * zi - ei)));
        }
    }
    if derivative {
        gabor.add_transpose(&a, &mut g);
    }
    (misfit, g, weights)
}

/// The envelope misfit's regularisation: an envelope is √(x² + (Hx)² + ε²), ε this fraction
/// of the observed trace's largest envelope, so that its derivative x/E stays bounded where
/// a trace is silent.
const ENVELOPE_EPSILON: f64 = 1e-3;

/// The envelope misfit of a synthetic trace s against an observed one d: ½ Σ (E - E₀)², E
/// the synthetic's envelope √(s² + (Hs)² + ε²) and E₀ the observed one's, H the Hilbert
/// transform (Bozdağ et al. 2011; Wu et al. 2014). An envelope keeps a trace's arrivals and
/// their energy but not their phase, so a synthetic a cycle off is still near. With
/// r = E - E₀, ∂χ/∂s = r s/E + Hᵀ(r Hs/E) = r s/E - H(r Hs/E), H being antisymmetric.
fn envelope_trace(s: &[f64], d: &[f32], fft: &Fft, derivative: bool) -> (f64, Vec<f64>) {
    let d: Vec<f64> = d.iter().map(|&v| v as f64).collect();
    let hd = fft.hilbert(&d);
    let largest = d
        .iter()
        .zip(&hd)
        .map(|(a, b)| a * a + b * b)
        .fold(0.0f64, f64::max)
        .sqrt();
    if largest == 0.0 {
        return (
            0.0,
            if derivative {
                vec![0.0; s.len()]
            } else {
                Vec::new()
            },
        );
    }
    let eps2 = (ENVELOPE_EPSILON * largest).powi(2);
    let hs = fft.hilbert(s);
    let mut misfit = 0.0;
    let (mut along, mut across) = if derivative {
        (vec![0.0; s.len()], vec![0.0; s.len()])
    } else {
        (Vec::new(), Vec::new())
    };
    for i in 0..s.len() {
        let e = (s[i] * s[i] + hs[i] * hs[i] + eps2).sqrt();
        let r = e - (d[i] * d[i] + hd[i] * hd[i] + eps2).sqrt();
        misfit += 0.5 * r * r;
        if derivative {
            along[i] = r * s[i] / e;
            across[i] = r * hs[i] / e;
        }
    }
    if !derivative {
        return (misfit, Vec::new());
    }
    let h = fft.hilbert(&across);
    (misfit, along.iter().zip(&h).map(|(a, b)| a - b).collect())
}

/// The transport misfit's smoothing: a trace's positive part is taken as σ softplus(x/σ) and
/// its negative part as σ softplus(-x/σ), σ this fraction of the observed trace's largest
/// |d|: smooth where x crosses zero, and with a small background (σ ln 2 a sample) where the
/// trace is quiet.
const WASSERSTEIN_SMOOTHING: f64 = 2e-3;
/// And at least this many σ a sample, so that no sample's mass vanishes to round-off.
const WASSERSTEIN_FLOOR: f64 = 1e-6;

/// ln(1 + eˣ) without overflow.
fn softplus(x: f64) -> f64 {
    if x > 0.0 {
        x + maths::ln_1p(maths::exp(-x))
    } else {
        maths::ln_1p(maths::exp(x))
    }
}

/// 1/(1 + e⁻ˣ), softplus's derivative, without overflow.
fn sigmoid(x: f64) -> f64 {
    if x >= 0.0 {
        1.0 / (1.0 + maths::exp(-x))
    } else {
        let e = maths::exp(x);
        e / (1.0 + e)
    }
}

/// The transport misfit of a synthetic trace s against an observed one d over the samples
/// `range` (those a window keeps): ½ Δ² [W₂²(s⁺, d⁺) + W₂²(s⁻, d⁻)], each part made positive
/// as [`WASSERSTEIN_SMOOTHING`] says and scaled to unit mass (Engquist & Froese 2014, who
/// split a signal so). In one dimension W₂ is a distance between quantile functions: a copy
/// of d delayed by τ is W₂² = τ² away, however many periods that is, which is why optimal
/// transport doesn't skip cycles. A part's mass only sets its own scale, so the misfit
/// measures where energy arrives, not how much.
fn wasserstein_trace(
    s: &[f64],
    d: &[f32],
    range: std::ops::Range<usize>,
    interval: f64,
    derivative: bool,
) -> (f64, Vec<f64>) {
    let mut g = if derivative {
        vec![0.0; s.len()]
    } else {
        Vec::new()
    };
    let largest = d[range.clone()]
        .iter()
        .fold(0.0f64, |m, &v| m.max((v as f64).abs()));
    if largest == 0.0 {
        return (0.0, g);
    }
    let sigma = WASSERSTEIN_SMOOTHING * largest;
    let scale = 0.5 * interval * interval;
    let mut misfit = 0.0;
    for sign in [1.0, -1.0] {
        let mass = |x: f64| sigma * (softplus(sign * x / sigma) + WASSERSTEIN_FLOOR);
        let f: Vec<f64> = s[range.clone()].iter().map(|&x| mass(x)).collect();
        let h: Vec<f64> = d[range.clone()].iter().map(|&x| mass(x as f64)).collect();
        let (w, df) = transport(&f, &h, derivative);
        misfit += scale * w;
        if derivative {
            for (k, df) in range.clone().zip(df) {
                g[k] += scale * df * sign * sigmoid(sign * s[k] / sigma);
            }
        }
    }
    (misfit, g)
}

/// W₂² between two positive densities f and h on the same samples, each taken as constant
/// over its sample's unit cell and scaled to unit mass, in samples squared; and its derivative
/// with respect to f as given (unscaled).
///
/// In one dimension the optimal plan is monotone, so W₂² = ∫₀¹ (Q_f(y) - Q_h(y))² dy, Q the
/// quantile functions: piecewise linear here, between the knots of the cumulative masses F
/// and G, so the integral is exact between the knots of both. Raising f̂ⱼ (the scaled mass)
/// moves every later knot of F up, so ∂W/∂f̂ⱼ = -Σ_{k>j} A_k - B_j, with A_k = ∫ 2D dv and
/// B_k = ∫ 2D v dv over cell k, v ∈ [0, 1] across it and D = Q_f - Q_h: the Kantorovich
/// potential, sample by sample. The scaling to unit mass then projects it,
/// ∂W/∂fⱼ = (∂W/∂f̂ⱼ - Σ f̂ₙ ∂W/∂f̂ₙ)/Σf.
fn transport(f: &[f64], h: &[f64], derivative: bool) -> (f64, Vec<f64>) {
    let len = f.len();
    let cumulative = |x: &[f64]| {
        let total: f64 = x.iter().sum();
        let mut c = Vec::with_capacity(x.len() + 1);
        let mut sum = 0.0;
        c.push(0.0);
        for v in x {
            sum += v / total;
            c.push(sum);
        }
        c[x.len()] = 1.0;
        (c, total)
    };
    let ((cf, total), (ch, _)) = (cumulative(f), cumulative(h));
    let (mut a, mut b) = if derivative {
        (vec![0.0; len], vec![0.0; len])
    } else {
        (Vec::new(), Vec::new())
    };
    // Where y lies across a cell of width `width` starting at `from`, within it.
    let across = |y: f64, from: f64, width: f64| {
        if width > 0.0 {
            ((y - from) / width).clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    let mut w = 0.0;
    let (mut k, mut m, mut lo) = (0, 0, 0.0f64);
    while k < len && m < len {
        let hi = cf[k + 1].min(ch[m + 1]);
        if hi > lo {
            let (wf, wh) = (cf[k + 1] - cf[k], ch[m + 1] - ch[m]);
            let (fa, fb) = (across(lo, cf[k], wf), across(hi, cf[k], wf));
            let (ha, hb) = (across(lo, ch[m], wh), across(hi, ch[m], wh));
            let below = (k as f64 + fa) - (m as f64 + ha);
            let above = (k as f64 + fb) - (m as f64 + hb);
            w += (hi - lo) * (below * below + below * above + above * above) / 3.0;
            if derivative {
                let dv = fb - fa;
                a[k] += dv * (below + above);
                b[k] += dv / 3.0 * (2.0 * below * fa + below * fb + above * fa + 2.0 * above * fb);
            }
        }
        lo = lo.max(hi);
        if cf[k + 1] <= lo {
            k += 1;
        }
        if ch[m + 1] <= lo {
            m += 1;
        }
    }
    if !derivative {
        return (w, Vec::new());
    }
    // ∂W/∂f̂ⱼ, the later cells' A summed from the end.
    let mut later = 0.0;
    let mut scaled = vec![0.0; len];
    for j in (0..len).rev() {
        scaled[j] = -later - b[j];
        later += a[j];
    }
    let mean: f64 = scaled.iter().zip(f).map(|(g, &v)| g * v / total).sum();
    (w, scaled.iter().map(|g| (g - mean) / total).collect())
}

/// AWI's white noise: the matching filter's normal equations have this fraction of the
/// synthetic trace's energy added to their diagonal, which keeps them positive definite and
/// the misfit independent of the synthetic's amplitude.
const AWI_WHITE_NOISE: f64 = 1e-3;

/// The adaptive waveform inversion misfit of a synthetic trace s against an observed one d
/// (Warner & Guasch 2016): the Wiener filter w, of lags from -L to L (`max_lag`), that best
/// turns s into d, w = (PᵀP + εI)⁻¹ Pᵀd with P the full convolution by s and ε
/// [`AWI_WHITE_NOISE`] Σs², and then f = ½ Σ τ² w_τ² / Σ w_τ², τ the lag in seconds. A
/// filter that matches is a spike at zero lag; a synthetic a cycle off needs one at that
/// cycle's lag, so f grows as the lag squared, with no local minimum a cycle away.
///
/// PᵀP is the Toeplitz matrix of s's autocorrelation, solved by Levinson's recursion. With
/// A = PᵀP + εI, ∂f/∂w = g = (τ²w - 2fw)/Σw² and λ = A⁻¹g, the derivative is
/// ∂f/∂s_m = Σ_τ λ_τ (d - Pw)_{m+τ} - Σ_τ w_τ (Pλ)_{m+τ} - 2(ε/Σs²)(λ·w) s_m, d zero outside
/// the trace. A silent synthetic gets the largest misfit, ½(LΔ)², so that silencing a trace
/// can't lower it.
fn awi_trace(
    s: &[f64],
    d: &[f32],
    max_lag: usize,
    interval: f64,
    fft: &Fft,
    derivative: bool,
) -> (f64, Vec<f64>) {
    let n = s.len();
    let lags = max_lag;
    let size = 2 * lags + 1;
    let d: Vec<f64> = d.iter().map(|&v| v as f64).collect();
    let held = || {
        let t = lags as f64 * interval;
        (
            0.5 * t * t,
            if derivative { vec![0.0; n] } else { Vec::new() },
        )
    };
    let mut column = fft.correlate(s, s, 0, 2 * lags);
    if column[0] <= 0.0 {
        return held();
    }
    column[0] *= 1.0 + AWI_WHITE_NOISE;
    let filter = toeplitz_solve(&column, &fft.correlate(&d, s, lags, lags));
    let tau = |i: usize| (i as f64 - lags as f64) * interval;
    let energy: f64 = filter.iter().map(|v| v * v).sum();
    if energy == 0.0 {
        return held();
    }
    let spread: f64 = filter
        .iter()
        .enumerate()
        .map(|(i, v)| tau(i).powi(2) * v * v)
        .sum();
    let f = 0.5 * spread / energy;
    if !derivative {
        return (f, Vec::new());
    }
    let g: Vec<f64> = (0..size)
        .map(|i| (tau(i).powi(2) - 2.0 * f) * filter[i] / energy)
        .collect();
    let lambda = toeplitz_solve(&column, &g);
    let pw = fft.convolve(s, &filter);
    let pl = fft.convolve(s, &lambda);
    // d - Pw over the full convolution's samples, -L to n - 1 + L.
    let e: Vec<f64> = (0..n + 2 * lags)
        .map(|q| {
            let observed = if q >= lags && q - lags < n {
                d[q - lags]
            } else {
                0.0
            };
            observed - pw[q]
        })
        .collect();
    let first = fft.correlate(&e, &lambda, 0, n - 1);
    let second = fft.correlate(&pl, &filter, 0, n - 1);
    let lw: f64 = lambda.iter().zip(&filter).map(|(a, b)| a * b).sum();
    let g = (0..n)
        .map(|m| first[m] - second[m] - 2.0 * AWI_WHITE_NOISE * lw * s[m])
        .collect();
    (f, g)
}

/// Solves T x = y for a symmetric positive definite Toeplitz matrix T given by its first
/// column, by Levinson's recursion (Golub & Van Loan 2013, Algorithm 4.7.2), in O(n²).
fn toeplitz_solve(column: &[f64], y: &[f64]) -> Vec<f64> {
    let n = y.len();
    assert_eq!(
        column.len(),
        n,
        "a column of {} for {n} unknowns",
        column.len()
    );
    let t0 = column[0];
    let r: Vec<f64> = column[1..].iter().map(|v| v / t0).collect();
    let b: Vec<f64> = y.iter().map(|v| v / t0).collect();
    let mut x = vec![0.0; n];
    x[0] = b[0];
    if n == 1 {
        return x;
    }
    // Durbin's solution of T z = -r, grown alongside.
    let mut z = vec![0.0; n];
    z[0] = -r[0];
    let (mut beta, mut alpha) = (1.0, -r[0]);
    let mut next = vec![0.0; n];
    for k in 1..n {
        beta *= 1.0 - alpha * alpha;
        let dot: f64 = (0..k).map(|i| r[i] * x[k - 1 - i]).sum();
        let mu = (b[k] - dot) / beta;
        for i in 0..k {
            next[i] = x[i] + mu * z[k - 1 - i];
        }
        x[..k].copy_from_slice(&next[..k]);
        x[k] = mu;
        if k < n - 1 {
            let dot: f64 = (0..k).map(|i| r[i] * z[k - 1 - i]).sum();
            alpha = (-r[k] - dot) / beta;
            for i in 0..k {
                next[i] = z[i] + alpha * z[k - 1 - i];
            }
            z[..k].copy_from_slice(&next[..k]);
            z[k] = alpha;
        }
    }
    x
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    const ALL_KINDS: [MisfitKind; 6] = [
        MisfitKind::L2,
        MisfitKind::Traveltime,
        MisfitKind::Phase,
        MisfitKind::Envelope,
        MisfitKind::Wasserstein,
        MisfitKind::Awi,
    ];

    /// The amplitude the forward–backward filter passes at `f` Hz, measured on a long sine.
    fn gain(filter: &Lowpass, f: f64, interval: f64) -> f64 {
        let n = 20_000;
        let mut x: Vec<f64> = (0..n)
            .map(|i| (2.0 * PI * f * i as f64 * interval).sin())
            .collect();
        filter.apply(&mut x);
        // Projected on the sine and cosine away from both ends, where the filter has settled,
        // over a whole number of periods.
        let w = 2.0 * PI * f * interval;
        let period = 1.0 / (f * interval);
        let len = ((n / 2) as f64 / period).floor() * period;
        let (a, b) = (n / 4..n / 4 + len as usize).fold((0.0, 0.0), |(s, c), i| {
            (
                s + x[i] * (w * i as f64).sin(),
                c + x[i] * (w * i as f64).cos(),
            )
        });
        2.0 * (a * a + b * b).sqrt() / len
    }

    /// Each pass has the bilinear-transformed Butterworth response,
    /// |H|² = 1 / (1 + (tan(πfΔ) / tan(πf_cΔ))²ⁿ), and the two passes square it: half the
    /// amplitude at the corner.
    #[test]
    fn has_the_butterworth_response_squared() {
        let interval = 1e-3;
        let corner = 20.0;
        for order in [1, 2, 3, 4, 6] {
            let f = Lowpass::butterworth(corner, interval, order).unwrap();
            let tan = |hz: f64| (PI * hz * interval).tan();
            for hz in [2.0, 10.0, 20.0, 30.0, 80.0] {
                let expect = 1.0 / (1.0 + (tan(hz) / tan(corner)).powi(2 * order as i32));
                let got = gain(&f, hz, interval);
                assert!(
                    (got - expect).abs() < 1e-3 * expect.max(1e-3),
                    "order {order}, {hz} Hz: {got} vs {expect}"
                );
            }
        }
    }

    #[test]
    fn keeps_a_low_frequency_pulse_in_place() {
        // Zero phase: a symmetric pulse well inside the band keeps its peak where it was.
        let interval = 1e-3;
        let f = Lowpass::butterworth(40.0, interval, 4).unwrap();
        let mut x: Vec<f64> = (0..1000)
            .map(|i| {
                let t = i as f64 * interval - 0.5;
                let a = (PI * 5.0 * t).powi(2);
                (1.0 - 2.0 * a) * (-a).exp()
            })
            .collect();
        let before = x.clone();
        f.apply(&mut x);
        let peak = |v: &[f64]| (0..v.len()).max_by(|&a, &b| v[a].total_cmp(&v[b])).unwrap();
        assert_eq!(peak(&x), peak(&before));
        let err = x
            .iter()
            .zip(&before)
            .fold(0.0f64, |m, (a, b)| m.max((a - b).abs()));
        assert!(err < 1e-3, "{err}");
    }

    #[test]
    fn is_its_own_transpose() {
        // ⟨F x, y⟩ = ⟨x, F y⟩ for any x, y: the forward–backward filter is symmetric.
        let n = 700;
        let x: Vec<f64> = (0..n).map(|i| ((i * 7919) % 101) as f64 - 50.0).collect();
        let y: Vec<f64> = (0..n).map(|i| ((i * 104729) % 97) as f64 - 48.0).collect();
        for (corner, order) in [(5.0, 4), (60.0, 3), (1.0, 8)] {
            let f = Lowpass::butterworth(corner, 2e-3, order).unwrap();
            let (mut fx, mut fy) = (x.clone(), y.clone());
            f.apply(&mut fx);
            f.apply(&mut fy);
            let a: f64 = fx.iter().zip(&y).map(|(a, b)| a * b).sum();
            let b: f64 = x.iter().zip(&fy).map(|(a, b)| a * b).sum();
            assert!((a - b).abs() <= 1e-12 * a.abs().max(b.abs()), "{a} {b}");
        }
    }

    fn ricker(f0: f64, t0: f64, interval: f64, n: usize) -> Vec<f64> {
        (0..n)
            .map(|i| {
                let a = (PI * f0 * (i as f64 * interval - t0)).powi(2);
                (1.0 - 2.0 * a) * (-a).exp()
            })
            .collect()
    }

    fn to_f32(x: &[f64]) -> Vec<f32> {
        x.iter().map(|&v| v as f32).collect()
    }

    #[test]
    fn measures_a_known_shift() {
        let dt = 1e-3;
        let d = to_f32(&ricker(15.0, 0.2, dt, 500));
        // The synthetic arrives 3.4 samples late; the parabola finds it to a few hundredths.
        let s = ricker(15.0, 0.2 + 3.4 * dt, dt, 500);
        let (m, _) = traveltime_trace(&s, &d, 50, dt, false);
        let t = (2.0 * m).sqrt();
        assert!((t / dt - 3.4).abs() < 0.03, "{}", t / dt);
        let (_, g) = traveltime_trace(&s, &d, 50, dt, true);
        // s(t + ε) ≈ s + εṡ arrives earlier, which lowers T and the misfit: g · ṡ < 0.
        let sdot: f64 = (1..499).map(|i| g[i] * (s[i + 1] - s[i - 1])).sum();
        assert!(sdot < 0.0, "{sdot}");
        // Early by 7.8 samples.
        let s = ricker(15.0, 0.2 - 7.8 * dt, dt, 500);
        let (m, _) = traveltime_trace(&s, &d, 50, dt, false);
        assert!(
            ((2.0 * m).sqrt() / dt - 7.8).abs() < 0.1,
            "{}",
            (2.0 * m).sqrt() / dt
        );
        // A silent synthetic gets the largest shift, with no derivative.
        let (m, g) = traveltime_trace(&vec![0.0; 500], &d, 50, dt, true);
        assert!(((2.0 * m).sqrt() / dt - 50.5).abs() < 1e-9, "{m}");
        assert!(g.iter().all(|&v| v == 0.0));
    }

    /// Beyond the largest lag sought, T saturates at it plus half a sample, continuously.
    #[test]
    fn the_time_shift_saturates_at_the_largest_lag() {
        let dt = 1e-3;
        let d = to_f32(&ricker(10.0, 0.3, dt, 600));
        let shift = |x: f64| {
            let s = ricker(10.0, 0.3 + x * dt, dt, 600);
            (2.0 * traveltime_trace(&s, &d, 8, dt, false).0).sqrt() / dt
        };
        let mut last = 0.0;
        for i in 0..=60 {
            let x = 6.0 + 0.1 * i as f64;
            let t = shift(x);
            assert!(t <= 8.5 + 1e-9 && t >= last - 1e-9, "{x}: {t} after {last}");
            last = t;
        }
        assert!((last - 8.5).abs() < 1e-9, "{last}");
    }

    /// Central differences in f64 along a few directions, between the lag jumps.
    #[test]
    fn the_traveltime_derivative_matches_finite_differences() {
        let dt = 2e-3;
        let n = 300;
        let d = to_f32(&ricker(10.0, 0.25, dt, n));
        let s: Vec<f64> = ricker(10.0, 0.25 + 5.3 * dt, dt, n)
            .iter()
            .zip(ricker(25.0, 0.4, dt, n))
            .map(|(a, b)| a + 0.2 * b)
            .collect();
        let (_, g) = traveltime_trace(&s, &d, 40, dt, true);
        for dir in 0..4 {
            let u: Vec<f64> = (0..n)
                .map(|i| ((i * (dir + 3) * 7919) % 113) as f64 / 56.0 - 1.0)
                .collect();
            let at = |h: f64| {
                let x: Vec<f64> = s.iter().zip(&u).map(|(a, b)| a + h * b).collect();
                traveltime_trace(&x, &d, 40, dt, false).0
            };
            let h = 1e-6;
            let fd = (at(h) - at(-h)) / (2.0 * h);
            let an: f64 = g.iter().zip(&u).map(|(a, b)| a * b).sum();
            assert!(
                (fd - an).abs() <= 1e-6 * an.abs().max(1e-12),
                "{dir}: {fd} vs {an}"
            );
        }
    }

    /// A window: the mutes keeping what comes after one line and before another, the second
    /// down-weighting rather than removing.
    fn window() -> Vec<MuteConfig> {
        vec![
            MuteConfig {
                keep: MuteSide::After,
                velocity: Some(2000.0),
                delay: 0.12,
                taper: 0.04,
                weight: 0.0,
                shape: MuteShape::Cosine,
                shot: None,
                spare: None,
                spare_taper: 0.0,
                onsets: false,
            },
            MuteConfig {
                keep: MuteSide::Before,
                velocity: Some(1000.0),
                delay: 0.25,
                taper: 0.05,
                weight: 0.1,
                shape: MuteShape::Exponential,
                shot: None,
                spare: None,
                spare_taper: 0.0,
                onsets: false,
            },
        ]
    }

    /// Through a [`Misfit`]: the filter, the mutes, the weights and the f32 traces, for every
    /// kind, with and without filtering and a window.
    #[test]
    fn misfits_differentiate_their_traces() {
        let dt = 2e-3;
        let n = 250;
        let components = [Component::Vx, Component::P];
        let trace = |f0: f64, t0: f64, a: f64| {
            ricker(f0, t0, dt, n)
                .iter()
                .map(|v| a * v)
                .collect::<Vec<_>>()
        };
        // Two receivers per component; pressure a million times velocity.
        let obs = Arc::new(vec![
            to_f32(&[trace(12.0, 0.2, 1e-3), trace(12.0, 0.26, 8e-4)].concat()),
            to_f32(&[trace(12.0, 0.21, 1e3), trace(12.0, 0.27, 9e2)].concat()),
        ]);
        let syn: Vec<Vec<f32>> = vec![
            to_f32(&[trace(11.0, 0.205, 1.1e-3), trace(12.5, 0.252, 7e-4)].concat()),
            to_f32(&[trace(12.0, 0.214, 1.2e3), trace(11.5, 0.266, 9.5e2)].concat()),
        ];
        for (kind, max_frequency, mutes) in ALL_KINDS
            .into_iter()
            .flat_map(|k| [None, Some(15.0)].map(|f| (k, f)))
            .flat_map(|(k, f)| [Vec::new(), window()].map(|m| (k, f, m)))
        {
            {
                let windowed = !mutes.is_empty();
                let measure = Measure {
                    kind,
                    max_frequency,
                    filter_order: 4,
                    max_shift: Some(0.03),
                    balance: true,
                    dominant_frequency: Some(max_frequency.unwrap_or(12.0)),
                    mutes,
                    offset_gain: None,
                };
                let m = Misfit::new(measure.clone(), &obs, &components, n, dt, &[100.0, 200.0])
                    .unwrap();
                let (value, g) = m.evaluate(&syn).unwrap();
                assert_eq!(value, m.value(&syn).unwrap());
                // Down the gradient, scaled per component to its traces' size.
                let u: Vec<Vec<f32>> = g
                    .iter()
                    .zip(&syn)
                    .map(|(g, s)| {
                        let gmax = g.iter().fold(0f32, |a, v| a.max(v.abs()));
                        let smax = s.iter().fold(0f32, |a, v| a.max(v.abs()));
                        g.iter()
                            .map(|v| -v / gmax.max(f32::MIN_POSITIVE) * smax)
                            .collect()
                    })
                    .collect();
                let predicted: f64 = g
                    .iter()
                    .zip(&u)
                    .flat_map(|(g, u)| g.iter().zip(u).map(|(a, b)| *a as f64 * *b as f64))
                    .sum();
                let at = |h: f32| {
                    let x: Vec<Vec<f32>> = syn
                        .iter()
                        .zip(&u)
                        .map(|(s, u)| s.iter().zip(u).map(|(a, b)| a + h * b).collect())
                        .collect();
                    m.value(&x).unwrap()
                };
                // The transport misfit bends sharply within σ of a zero crossing (2e-3 of a
                // trace's peak), which a step of 1e-3 of it straddles, and the matching
                // filters' misfit, a ratio of the solutions of normal equations, curves more
                // than the rest; f64 checks both closer, trace by trace.
                let h = if matches!(kind, MisfitKind::Wasserstein | MisfitKind::Awi) {
                    1e-4
                } else {
                    1e-3
                };
                let fd = (at(h) - at(-h)) / (2.0 * h as f64);
                assert!(
                    (fd - predicted).abs() < 2e-3 * predicted.abs(),
                    "{kind:?}, {max_frequency:?}, windowed {windowed}: {fd} vs {predicted}"
                );
            }
        }
    }

    /// ⟨G x, a⟩ = ⟨x, Gᵀ a⟩ (real parts), and the misfit and its derivative in f64.
    #[test]
    fn the_phase_misfit_differentiates_its_cells() {
        let dt = 1e-3;
        let n = 400;
        let gabor = Gabor::new(12.0, 30.0, dt).unwrap();
        let x: Vec<f64> = ricker(12.0, 0.15, dt, n)
            .iter()
            .zip(ricker(20.0, 0.25, dt, n))
            .map(|(a, b)| a - 0.5 * b)
            .collect();
        let z = gabor.transform(&x);
        let a: Vec<(f64, f64)> = (0..z.len())
            .map(|i| ((i % 7) as f64 - 3.0, (i % 5) as f64 - 2.0))
            .collect();
        let mut back = vec![0.0; n];
        gabor.add_transpose(&a, &mut back);
        let lhs: f64 = z.iter().zip(&a).map(|(z, a)| z.0 * a.0 - z.1 * a.1).sum();
        let rhs: f64 = x.iter().zip(&back).map(|(x, b)| x * b).sum();
        assert!((lhs - rhs).abs() < 1e-12 * lhs.abs(), "{lhs} {rhs}");

        // Identical traces have no misfit, and amplitude hardly matters: ε only weighs in
        // where |z| is near the cut.
        let d = to_f32(&x);
        let same: Vec<f64> = d.iter().map(|&v| v as f64).collect();
        assert_eq!(phase_trace(&same, &d, &gabor, false).0, 0.0);
        let louder: Vec<f64> = same.iter().map(|v| 3.0 * v).collect();
        let (m, _, w) = phase_trace(&louder, &d, &gabor, false);
        // Measured: 1.1e-4, against 0.29 for the shifted synthetic below.
        assert!(m / w < 3e-4, "{}", m / w);

        // A shifted synthetic, with an arrival the observed trace lacks.
        let s: Vec<f64> = ricker(12.0, 0.158, dt, n)
            .iter()
            .zip(ricker(20.0, 0.262, dt, n))
            .zip(ricker(15.0, 0.33, dt, n))
            .map(|((a, b), c)| a - 0.45 * b + 0.3 * c)
            .collect();
        let (m, g, w) = phase_trace(&s, &d, &gabor, true);
        assert!(m / w > 0.1, "{}", m / w);
        for dir in 0..3 {
            let u: Vec<f64> = (0..n)
                .map(|i| ((i * (dir + 2) * 7919) % 89) as f64 / 44.0 - 1.0)
                .collect();
            let at = |h: f64| {
                let y: Vec<f64> = s.iter().zip(&u).map(|(a, b)| a + h * b).collect();
                phase_trace(&y, &d, &gabor, false).0
            };
            let h = 1e-5;
            let fd = (at(h) - at(-h)) / (2.0 * h);
            let an: f64 = g.iter().zip(&u).map(|(a, b)| a * b).sum();
            assert!((fd - an).abs() < 1e-6 * an.abs(), "{dir}: {fd} vs {an}");
        }
    }

    #[test]
    fn without_a_filter_l2_is_the_plain_misfit() {
        let obs = Arc::new(vec![vec![1.0f32, 2.0, 0.5, 0.0]]);
        let syn = vec![vec![0.5f32, 2.5, 0.0, 1.0]];
        let m = Misfit::new(Measure::l2(true), &obs, &[Component::Vz], 2, 1e-3, &[]).unwrap();
        let weights = balancing_weights(&obs, &[Component::Vz]);
        assert_eq!(
            m.evaluate(&syn).unwrap(),
            l2_misfit(&syn, &obs, &weights).unwrap()
        );
        // It shares the observed traces, holding only its weight.
        assert_eq!(m.memory_bytes(), 8);
    }

    #[test]
    fn quiet_traces_are_left_out() {
        use Component::{P, Vx, Vy};
        let w = trace_weights(
            &[
                vec![1.0, 0.0, 1e-3, 0.0],
                vec![1e-3, 0.0, 0.0, 0.0],
                vec![1e-3, 0.0, 0.0, 0.0],
            ],
            &[Vx, Vy, P],
            2,
        );
        // vy's trace is quiet next to vx's loudest; pressure is measured against pressure.
        assert_eq!(w, vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    }

    /// The numbers in the research log's entry on these misfits: the parabola's bias, how far
    /// Tromp et al.'s (2005) adjoint source is from the exact one, the filter's symmetry and
    /// the phase misfit's cells. `cargo test --release --lib misfit_study -- --ignored
    /// --nocapture`.
    #[test]
    #[ignore]
    fn misfit_study() {
        // Parabola bias: true fractional shifts over a sample, at P samples per peak period.
        for p in [5.0, 10.0, 20.0, 50.0] {
            let f0 = 10.0;
            let dt = 1.0 / (p * f0);
            let n = (1.0 / dt) as usize;
            let d = to_f32(&ricker(f0, 0.5, dt, n));
            let mut worst = 0.0f64;
            for i in 0..=40 {
                let x = 3.0 + i as f64 / 40.0 - 0.5;
                let s = ricker(f0, 0.5 + x * dt, dt, n);
                let t = (2.0 * traveltime_trace(&s, &d, 20, dt, false).0).sqrt() / dt;
                worst = worst.max((t - x).abs());
            }
            eprintln!(
                "bias P={p}: {worst:.2e} samples, {:.2e} of a period",
                worst / p
            );
        }
        // Exact derivative against Tromp et al.'s ṡ / ∫ s s̈ (in samples, central differences).
        let dt = 1e-3;
        let n = 600;
        for (label, s, d) in [
            (
                "shifted copy, 3 samples",
                ricker(12.0, 0.303, dt, n),
                ricker(12.0, 0.3, dt, n),
            ),
            (
                "shifted copy, 3.3 samples",
                ricker(12.0, 0.3033, dt, n),
                ricker(12.0, 0.3, dt, n),
            ),
            (
                "different shapes",
                ricker(12.0, 0.303, dt, n)
                    .iter()
                    .zip(ricker(20.0, 0.33, dt, n))
                    .map(|(a, b)| a + 0.3 * b)
                    .collect(),
                ricker(13.0, 0.3, dt, n),
            ),
        ] {
            let d = to_f32(&d);
            let (m, g) = traveltime_trace(&s, &d, 40, dt, true);
            let t = (2.0 * m).sqrt();
            let sdot: Vec<f64> = (0..n)
                .map(|i| {
                    if i == 0 || i == n - 1 {
                        0.0
                    } else {
                        (s[i + 1] - s[i - 1]) / (2.0 * dt)
                    }
                })
                .collect();
            let sdd: f64 = (1..n - 1)
                .map(|i| s[i] * (s[i + 1] - 2.0 * s[i] + s[i - 1]) / (dt * dt))
                .sum::<f64>()
                * dt;
            let ttl: Vec<f64> = sdot.iter().map(|v| t * v / sdd * dt).collect();
            let dot: f64 = g.iter().zip(&ttl).map(|(a, b)| a * b).sum();
            let na = g.iter().map(|v| v * v).sum::<f64>().sqrt();
            let nb = ttl.iter().map(|v| v * v).sum::<f64>().sqrt();
            let diff = g
                .iter()
                .zip(&ttl)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f64>()
                .sqrt();
            eprintln!(
                "{label}: T = {:.3} samples; Tromp vs exact: cosine {:.4}, relative difference {:.2e}",
                t / dt,
                dot / (na * nb),
                diff / na
            );
        }
        // The filter's symmetry, as measured.
        let x: Vec<f64> = (0..700).map(|i| ((i * 7919) % 101) as f64 - 50.0).collect();
        let y: Vec<f64> = (0..700)
            .map(|i| ((i * 104729) % 97) as f64 - 48.0)
            .collect();
        let f = Lowpass::butterworth(5.0, 2e-3, 4).unwrap();
        let (mut fx, mut fy) = (x.clone(), y.clone());
        f.apply(&mut fx);
        f.apply(&mut fy);
        let a: f64 = fx.iter().zip(&y).map(|(a, b)| a * b).sum();
        let b: f64 = x.iter().zip(&fy).map(|(a, b)| a * b).sum();
        eprintln!("filter symmetry: {:.1e}", (a - b).abs() / a.abs());
        // The record's end: a 12 Hz pulse ending 0.15 s (0.5/f_c) and 1 s (3/f_c) before it,
        // filtered at 3 Hz, against the same pulse in a record ten times as long; without the
        // zeros (the passes alone) and with them.
        let f = Lowpass::butterworth(3.0, 1e-3, 4).unwrap();
        for (label, len) in [("0.5/fc", 600), ("3/fc", 1450)] {
            let short = ricker(12.0, 0.4, 1e-3, len);
            let mut long = short.clone();
            long.resize(10 * len, 0.0);
            f.apply(&mut long);
            let peak = long.iter().fold(0.0f64, |m, v| m.max(v.abs()));
            let mut bare = short.clone();
            f.causal(&mut bare);
            bare.reverse();
            f.causal(&mut bare);
            bare.reverse();
            let mut padded = short.clone();
            f.apply(&mut padded);
            let err = |x: &[f64]| {
                x.iter()
                    .zip(&long)
                    .fold(0.0f64, |m, (a, b)| m.max((a - b).abs()))
                    / peak
            };
            eprintln!(
                "end of record, pulse ending {label} before it: {:.1e} without zeros, {:.1e} with {}",
                err(&bare),
                err(&padded),
                f.pad
            );
        }
        // Phase: cells and the transpose.
        let gabor = Gabor::new(12.0, 30.0, 1e-3).unwrap();
        eprintln!(
            "phase cells: spacing {} samples, half-width {}, {} frequencies",
            gabor.spacing,
            gabor.half,
            gabor.frequencies.len()
        );
    }

    /// The signed time shift between `s` and `d`, sampled `dt` apart, as the time-shift misfit
    /// measures it: |T| from the misfit, ½T², and its sign from the derivative's slope along
    /// ṡ, which is -T (moving the synthetic earlier lowers a positive T).
    fn signed_shift(s: &[f64], d: &[f64], dt: f64, max_lag: usize) -> f64 {
        let (m, g) = traveltime_trace(s, &to_f32(d), max_lag, dt, true);
        let along: f64 = (1..s.len() - 1)
            .map(|i| g[i] * (s[i + 1] - s[i - 1]) / (2.0 * dt))
            .sum();
        (2.0 * m).sqrt() * if along < 0.0 { 1.0 } else { -1.0 }
    }

    /// A 1.2 Hz Ricker at 3 s, the synthetic 0.1 s late, and behind it a ten times stronger
    /// arrival at 5.5 s, the synthetic's 0.3 s early, 10 s at 10 ms: (synthetic, observed).
    fn kept_and_strong_late(dt: f64) -> (Vec<f64>, Vec<f64>) {
        let n = (10.0 / dt) as usize;
        let add = |a: Vec<f64>, b: Vec<f64>| a.iter().zip(&b).map(|(x, y)| x + 10.0 * y).collect();
        (
            add(ricker(1.2, 3.1, dt, n), ricker(1.2, 5.2, dt, n)),
            add(ricker(1.2, 3.0, dt, n), ricker(1.2, 5.5, dt, n)),
        )
    }

    /// Mute the trace at `dt`, then filter it (the misfit's order), or the other way round.
    fn mute_and_filter(
        x: &[f64],
        mute: &MuteConfig,
        f: &Lowpass,
        dt: f64,
        mute_first: bool,
    ) -> Vec<f64> {
        let mut y = x.to_vec();
        let muted = |y: &mut Vec<f64>| {
            for (i, v) in y.iter_mut().enumerate() {
                *v *= mute_weight(mute, i as f64 * dt, 0.0);
            }
        };
        if mute_first {
            muted(&mut y);
            f.apply(&mut y);
        } else {
            f.apply(&mut y);
            muted(&mut y);
        }
        y
    }

    /// Muting before the filter keeps a strong arrival behind the line out of the time shift
    /// of the one before it; filtering first smears it back across the line.
    #[test]
    fn the_mute_comes_before_the_filter() {
        let dt = 0.01;
        let (s, d) = kept_and_strong_late(dt);
        let mute = MuteConfig {
            keep: MuteSide::Before,
            velocity: None,
            delay: 4.0,
            taper: 0.4,
            weight: 0.0,
            shape: MuteShape::Cosine,
            shot: None,
            spare: None,
            spare_taper: 0.0,
            onsets: false,
        };
        let f = Lowpass::butterworth(0.6, dt, 4).unwrap();
        let shift = |first| {
            signed_shift(
                &mute_and_filter(&s, &mute, &f, dt, first),
                &mute_and_filter(&d, &mute, &f, dt, first),
                dt,
                60,
            )
        };
        let (right, wrong) = (shift(true), shift(false));
        assert!((right - 0.1).abs() < 0.01, "{right}");
        assert!((wrong - 0.1).abs() > 0.05, "{wrong}");
    }

    /// The mutes' numbers in the research log: the two orders, the taper's length and the
    /// floor, each on the time shift of a 1.2 Hz Ricker. `cargo test --release --lib
    /// mute_study -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn mute_study() {
        let dt = 0.01;
        let t0 = 1.0 / 1.2;
        let flat = |delay: f64, taper: f64, weight: f64| MuteConfig {
            keep: MuteSide::Before,
            velocity: None,
            delay,
            taper,
            weight,
            shape: MuteShape::Cosine,
            shot: None,
            spare: None,
            spare_taper: 0.0,
            onsets: false,
        };
        // The order, with a strong arrival behind the line, and a kept arrival's distortion.
        let (s, d) = kept_and_strong_late(dt);
        let f = Lowpass::butterworth(0.6, dt, 4).unwrap();
        for taper in [0.5 * t0, t0] {
            let mute = flat(4.0, taper, 0.0);
            for first in [true, false] {
                let t = signed_shift(
                    &mute_and_filter(&s, &mute, &f, dt, first),
                    &mute_and_filter(&d, &mute, &f, dt, first),
                    dt,
                    60,
                );
                eprintln!(
                    "order: {} first, taper {:.2} s: shift {t:+.3} s (true +0.100)",
                    if first { "mute" } else { "filter" },
                    taper
                );
            }
        }
        // The taper: an arrival centred on the line (keeping what comes before it), as
        // recorded and with the filter after the mute.
        let n = (10.0 / dt) as usize;
        let (s, d) = (ricker(1.2, 4.1, dt, n), ricker(1.2, 4.0, dt, n));
        for periods in [0.01, 0.25, 0.5, 1.0, 2.0] {
            let mute = flat(4.0, periods * t0, 0.0);
            let as_recorded = |x: &[f64]| -> Vec<f64> {
                x.iter()
                    .enumerate()
                    .map(|(i, v)| v * mute_weight(&mute, i as f64 * dt, 0.0))
                    .collect()
            };
            let raw = signed_shift(&as_recorded(&s), &as_recorded(&d), dt, 60);
            let filtered = signed_shift(
                &mute_and_filter(&s, &mute, &f, dt, true),
                &mute_and_filter(&d, &mute, &f, dt, true),
                dt,
                60,
            );
            eprintln!(
                "taper {periods} periods: shift {raw:+.3} s as recorded, {filtered:+.3} s filtered at 0.6 Hz (true +0.100)"
            );
        }
        // The floor: a ten times stronger arrival behind the line, the same in both traces.
        let (s, d) = (
            ricker(1.2, 3.1, dt, n)
                .iter()
                .zip(ricker(1.2, 5.5, dt, n))
                .map(|(a, b)| a + 10.0 * b)
                .collect::<Vec<_>>(),
            ricker(1.2, 3.0, dt, n)
                .iter()
                .zip(ricker(1.2, 5.5, dt, n))
                .map(|(a, b)| a + 10.0 * b)
                .collect::<Vec<_>>(),
        );
        for weight in [0.0, 0.01, 0.03, 0.1, 0.3] {
            let mute = flat(4.0, t0, weight);
            let muted = |x: &[f64]| -> Vec<f64> {
                x.iter()
                    .enumerate()
                    .map(|(i, v)| v * mute_weight(&mute, i as f64 * dt, 0.0))
                    .collect()
            };
            let t = signed_shift(&muted(&s), &muted(&d), dt, 60);
            eprintln!("floor {weight}: shift {t:+.3} s (true +0.100)");
        }
    }

    /// A trace at rest by its end comes out as if the record were longer, and one cut short
    /// by the record's end is still filtered symmetrically.
    #[test]
    fn filters_up_to_the_last_sample() {
        let dt = 1e-3;
        let f = Lowpass::butterworth(3.0, dt, 4).unwrap();
        // The pulse ends 0.15 s before the record does, half a period of the corner.
        let short = ricker(12.0, 0.4, dt, 600);
        let mut long = short.clone();
        long.resize(6000, 0.0);
        let mut a = short.clone();
        f.apply(&mut a);
        f.apply(&mut long);
        let peak = long.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        let err = a
            .iter()
            .zip(&long)
            .fold(0.0f64, |m, (a, b)| m.max((a - b).abs()));
        assert!(err < 1e-6 * peak, "{err} of {peak}");
        // Symmetric still.
        let x: Vec<f64> = (0..300).map(|i| ((i * 7919) % 101) as f64 - 50.0).collect();
        let y: Vec<f64> = (0..300)
            .map(|i| ((i * 104729) % 97) as f64 - 48.0)
            .collect();
        let (mut fx, mut fy) = (x.clone(), y.clone());
        f.apply(&mut fx);
        f.apply(&mut fy);
        let l: f64 = fx.iter().zip(&y).map(|(a, b)| a * b).sum();
        let r: f64 = x.iter().zip(&fy).map(|(a, b)| a * b).sum();
        assert!((l - r).abs() <= 1e-12 * l.abs().max(r.abs()), "{l} {r}");
    }

    /// Near the Nyquist frequency the bilinear transform slows the poles' decay; the zeros
    /// follow the digital poles, so the end of the record is still exact there.
    #[test]
    fn pads_enough_near_the_nyquist_frequency() {
        let dt = 1e-3;
        for (corner, order) in [(380.0, 4), (300.0, 8), (5.0, 3)] {
            let f = Lowpass::butterworth(corner, dt, order).unwrap();
            let short: Vec<f64> = ricker(0.6 * corner, 0.3, dt, 400);
            let mut long = short.clone();
            long.resize(40 * short.len(), 0.0);
            let mut a = short.clone();
            f.apply(&mut a);
            f.apply(&mut long);
            let peak = long.iter().fold(0.0f64, |m, v| m.max(v.abs()));
            let err = a
                .iter()
                .zip(&long)
                .fold(0.0f64, |m, (a, b)| m.max((a - b).abs()));
            assert!(err < 1e-6 * peak, "{corner} Hz: {err} of {peak}");
        }
    }

    /// The receivers' side weighs traces as the misfits' adjoint sources do: L2 by its
    /// weights, the time shifts and phases by each trace's observed slope or energy, so a
    /// pressure trace (a million times a velocity trace) weighs about 10⁻¹² of it, and a quiet
    /// trace nothing.
    #[test]
    fn receiver_weights_follow_the_adjoint_sources() {
        let dt = 2e-3;
        let n = 250;
        let trace = |a: f64| {
            ricker(12.0, 0.2, dt, n)
                .iter()
                .map(|v| a * v)
                .collect::<Vec<_>>()
        };
        let obs = Arc::new(vec![
            to_f32(&[trace(1e-3), trace(1e-9)].concat()),
            to_f32(&[trace(1e3), trace(2e3)].concat()),
        ]);
        let components = [Component::Vx, Component::P];
        for kind in [MisfitKind::L2, MisfitKind::Traveltime, MisfitKind::Phase] {
            let measure = Measure {
                kind,
                max_frequency: None,
                filter_order: 4,
                max_shift: None,
                balance: true,
                dominant_frequency: Some(12.0),
                mutes: Vec::new(),
                offset_gain: None,
            };
            let w = Misfit::new(measure, &obs, &components, n, dt, &[])
                .unwrap()
                .receiver_weights();
            match kind {
                MisfitKind::L2 => {
                    assert_eq!(w[0], vec![w[0][0]; 2]);
                    assert_eq!(w[1], vec![w[1][0]; 2]);
                }
                _ => {
                    // The quiet vx trace weighs nothing; twice the pressure, a quarter.
                    assert_eq!(w[0][1], 0.0);
                    assert!((w[1][1] / w[1][0] - 0.25).abs() < 1e-6, "{kind:?} {w:?}");
                }
            }
            let ratio = w[1][0] / w[0][0];
            assert!(ratio > 1e-13 && ratio < 1e-11, "{kind:?}: {ratio}");
        }
    }

    /// With mutes, an L2 trace weighs its mean squared mute weight on the receivers' side: a
    /// trace muted entirely, whose adjoint source is 0, weighs nothing.
    #[test]
    fn receiver_weights_follow_the_mutes() {
        let dt = 2e-3;
        let n = 150;
        let obs = Arc::new(vec![to_f32(
            &[ricker(12.0, 0.1, dt, n), ricker(12.0, 0.1, dt, n)].concat(),
        )]);
        // Keeps what comes after t = x / 1000: all of the trace at 0 m, none at 400 m.
        let measure = Measure {
            mutes: vec![MuteConfig {
                keep: MuteSide::After,
                velocity: Some(1000.0),
                delay: 0.0,
                taper: 0.05,
                weight: 0.0,
                shape: MuteShape::Cosine,
                shot: None,
                spare: None,
                spare_taper: 0.0,
                onsets: false,
            }],
            ..Measure::l2(true)
        };
        let m = Misfit::new(measure, &obs, &[Component::Vz], n, dt, &[0.0, 400.0]).unwrap();
        let w = m.receiver_weights();
        assert!(w[0][0] > 0.0 && w[0][1] == 0.0, "{w:?}");
        let (_, g) = m.evaluate(&[vec![0.5f32; 2 * n]]).unwrap();
        assert!(g[0][n..].iter().all(|&v| v == 0.0));
    }

    /// For L2 a probe's covariance is the misfit's Hessian in the samples, (FM)ᵀ W (FM), mutes,
    /// filter and balancing weights included: summed over the unit draws, Σₖ (zₖ·u)(zₖ·y)
    /// matches u·H y, H y the change of the adjoint source when the synthetic changes by y
    /// (exact for L2, which is quadratic); and so does `gauss_newton_source(y)`.
    #[test]
    fn a_probes_covariance_is_the_l2_hessian() {
        let dt = 2e-3;
        let n = 80;
        let obs = Arc::new(vec![
            to_f32(&[ricker(12.0, 0.08, dt, n), ricker(12.0, 0.1, dt, n)].concat()),
            to_f32(
                &[ricker(12.0, 0.08, dt, n), ricker(12.0, 0.12, dt, n)]
                    .concat()
                    .iter()
                    .map(|v| 1e6 * v)
                    .collect::<Vec<_>>(),
            ),
        ]);
        let measure = Measure {
            max_frequency: Some(30.0),
            mutes: vec![MuteConfig {
                keep: MuteSide::After,
                velocity: Some(2000.0),
                delay: 0.0,
                taper: 0.03,
                weight: 0.0,
                shape: MuteShape::Cosine,
                shot: None,
                spare: None,
                spare_taper: 0.0,
                onsets: false,
            }],
            ..Measure::l2(true)
        };
        let components = [Component::Vz, Component::P];
        let m = Misfit::new(measure, &obs, &components, n, dt, &[0.0, 150.0]).unwrap();
        // Smooth changes of the synthetic, one per component, of the data's own size.
        let change = |a: f64, b: f64| -> Vec<Vec<f32>> {
            obs.iter()
                .map(|o| {
                    let peak = o.iter().fold(0.0f32, |p, v| p.max(v.abs())) as f64;
                    (0..o.len())
                        .map(|i| (peak * 0.3 * (a * i as f64).sin() * (b * i as f64).cos()) as f32)
                        .collect()
                })
                .collect()
        };
        let (y, u) = (change(0.11, 0.023), change(0.07, 0.031));
        let at = |d: &[Vec<f32>]| m.evaluate(d).unwrap().1;
        let shifted: Vec<Vec<f32>> = obs
            .iter()
            .zip(&y)
            .map(|(o, y)| o.iter().zip(y).map(|(a, b)| a + b).collect())
            .collect();
        let (g1, g0) = (at(&shifted), at(&obs));
        let dot = |a: &[Vec<f32>], b: &[Vec<f32>]| -> f64 {
            a.iter()
                .flatten()
                .zip(b.iter().flatten())
                .map(|(&a, &b)| a as f64 * b as f64)
                .sum()
        };
        let hy: Vec<Vec<f32>> = g1
            .iter()
            .zip(&g0)
            .map(|(a, b)| a.iter().zip(b).map(|(a, b)| a - b).collect())
            .collect();
        let expect = dot(&u, &hy);
        let total = 2 * 2 * n;
        let mut sum = 0.0;
        for k in 0..total {
            let mut i = 0;
            let z = m.probe(&mut || {
                i += 1;
                if i - 1 == k { 1.0 } else { 0.0 }
            });
            sum += dot(&z, &u) * dot(&z, &y);
        }
        assert!(expect.abs() > 0.0);
        assert!(
            ((sum - expect) / expect).abs() < 1e-5,
            "{sum} against {expect}"
        );
        // And the Gauss–Newton source is H y itself.
        let source = dot(&u, &m.gauss_newton_source(&y).unwrap());
        assert!(
            ((source - expect) / expect).abs() < 1e-5,
            "{source} against {expect}"
        );
    }

    /// One-sample traces are fine for every misfit but the time shifts, which say so.
    #[test]
    fn short_traces_are_refused_only_where_they_must_be() {
        let obs = Arc::new(vec![vec![1.0f32, 2.0]]);
        for kind in [MisfitKind::L2, MisfitKind::Traveltime] {
            let measure = Measure {
                kind,
                max_frequency: None,
                filter_order: 4,
                max_shift: Some(0.01),
                balance: true,
                dominant_frequency: Some(10.0),
                mutes: Vec::new(),
                offset_gain: None,
            };
            let m = Misfit::new(measure, &obs, &[Component::Vz], 1, 1e-3, &[]);
            assert_eq!(m.is_ok(), kind == MisfitKind::L2, "{kind:?}");
        }
    }

    /// One on the side kept, the weight on the other, a half cosine between, from the line.
    #[test]
    fn mutes_weigh_by_time_and_offset() {
        let before = MuteConfig {
            keep: MuteSide::Before,
            velocity: Some(500.0),
            delay: 0.1,
            taper: 0.2,
            weight: 0.0,
            shape: MuteShape::Cosine,
            shot: None,
            spare: None,
            spare_taper: 0.0,
            onsets: false,
        };
        // At 1000 m the line is at 2.1 s.
        assert_eq!(mute_weight(&before, 2.0, 1000.0), 1.0);
        assert_eq!(mute_weight(&before, 2.1, 1000.0), 1.0);
        assert!((mute_weight(&before, 2.2, 1000.0) - 0.5).abs() < 1e-12);
        assert_eq!(mute_weight(&before, 2.3, 1000.0), 0.0);
        assert_eq!(mute_weight(&before, 5.0, 1000.0), 0.0);
        // Nearer, the line comes earlier.
        assert_eq!(mute_weight(&before, 2.0, 500.0), 0.0);
        let after = MuteConfig {
            keep: MuteSide::After,
            weight: 0.25,
            velocity: None,
            ..before.clone()
        };
        // Flat at 0.1 s; what comes before is down-weighted to a quarter.
        assert_eq!(mute_weight(&after, 0.1, 3000.0), 1.0);
        assert!((mute_weight(&after, 0.0, 3000.0) - 0.625).abs() < 1e-12);
        assert_eq!(mute_weight(&after, -0.2, 0.0), 0.25);
        // Exponential: a time constant past the line, e⁻¹ of the way from the floor up to 1
        // is left; it never quite reaches the floor.
        let damped = MuteConfig {
            shape: MuteShape::Exponential,
            weight: 0.1,
            ..before.clone()
        };
        let e = (-1.0f64).exp();
        assert!((mute_weight(&damped, 2.3, 1000.0) - (0.1 + 0.9 * e)).abs() < 1e-12);
        assert!(mute_weight(&damped, 9.0, 1000.0) > 0.1);
        // Continuous across the taper's ends, monotone between.
        let mut last = 1.0;
        for i in 0..=400 {
            let w = mute_weight(&before, 2.0 + 0.001 * i as f64, 1000.0);
            assert!(w <= last && last - w < 0.01, "{w} after {last}");
            last = w;
        }
    }

    /// A mute spares the offsets it is told to, comes in beyond them over its offset taper,
    /// goes by the distance alone for its line, and acts on its own shot only.
    #[test]
    fn mutes_spare_offsets_and_shots() {
        let all = MuteConfig {
            keep: MuteSide::Before,
            velocity: Some(500.0),
            delay: 0.1,
            taper: 0.2,
            weight: 0.1,
            shape: MuteShape::Cosine,
            shot: None,
            spare: None,
            spare_taper: 0.0,
            onsets: false,
        };
        let spared = MuteConfig {
            spare: Some([-300.0, 500.0]),
            spare_taper: 200.0,
            ..all.clone()
        };
        for t in [0.0, 0.5, 1.0, 1.3, 2.0, 5.0] {
            // The line goes by distance: the same either side.
            assert_eq!(mute_weight(&all, t, -800.0), mute_weight(&all, t, 800.0));
            // Within the spared offsets, nothing; past the taper, the whole mute.
            for x in [-300.0, 0.0, 400.0, 500.0] {
                assert_eq!(mute_weight(&spared, t, x), 1.0, "{t} {x}");
            }
            for x in [-500.0, -900.0, 700.0, 2000.0] {
                assert_eq!(
                    mute_weight(&spared, t, x),
                    mute_weight(&all, t, x),
                    "{t} {x}"
                );
            }
            // Half way through the taper, half the mute.
            let w = mute_weight(&all, t, 600.0);
            let half = mute_weight(&spared, t, 600.0);
            assert!(
                (half - (1.0 - 0.5 * (1.0 - w))).abs() < 1e-12,
                "{t}: {half} {w}"
            );
        }
        // Continuous and monotone along offset at a time the mute removes.
        let mut last = 1.0;
        for i in 0..=300 {
            let w = mute_weight(&spared, 4.0, 500.0 + i as f64);
            assert!(w <= last && last - w < 0.02, "{w} after {last}");
            last = w;
        }
        assert_eq!(last, 0.1);
        // A mute for shot 1 weighs 1 on shot 0's traces, and is itself on shot 1's.
        let one = MuteConfig {
            shot: Some(1),
            ..spared.clone()
        };
        let mutes = [all.clone(), one.clone()];
        let zero = for_shot(&mutes, 0);
        assert_eq!(zero[0], all);
        assert!((0..50).all(|i| mute_weight(&zero[1], 0.1 * i as f64, 900.0) == 1.0));
        assert_eq!(for_shot(&mutes, 1), mutes);
    }

    /// The offsets a mute spares and its offset taper keep F M and M F transposed: the
    /// weights stay fixed by time and receiver.
    #[test]
    fn spared_offsets_keep_the_transpose() {
        let dt = 2e-3;
        let n = 300;
        let offsets = [-700.0, -320.0, 100.0, 520.0, 650.0];
        let obs = Arc::new(vec![vec![0.0f32; offsets.len() * n]]);
        let mutes = window()
            .into_iter()
            .map(|m| MuteConfig {
                spare: Some([-400.0, 500.0]),
                spare_taper: 100.0,
                velocity: m.velocity.map(|v| 3.0 * v),
                ..m
            })
            .collect();
        let measure = Measure {
            max_frequency: Some(15.0),
            mutes,
            ..Measure::l2(false)
        };
        let m = Misfit::new(measure, &obs, &[Component::Vz], n, dt, &offsets).unwrap();
        let x: Vec<f64> = (0..n).map(|i| ((i * 7919) % 101) as f64 - 50.0).collect();
        let y: Vec<f64> = (0..n).map(|i| ((i * 104729) % 97) as f64 - 48.0).collect();
        for receiver in 0..offsets.len() {
            let (mut mx, mut my) = (x.clone(), y.clone());
            let transform = m.transform.of(receiver);
            transform.apply(&mut mx);
            transform.apply_transpose(&mut my);
            let a: f64 = mx.iter().zip(&y).map(|(a, b)| a * b).sum();
            let b: f64 = x.iter().zip(&my).map(|(a, b)| a * b).sum();
            assert!((a - b).abs() <= 1e-12 * a.abs().max(b.abs()), "{a} {b}");
        }
        // The spared receiver's weights are all 1, the one past the taper's are not.
        assert!(m.transform.mute(2).unwrap().iter().all(|&w| w == 1.0));
        assert!(m.transform.mute(0).unwrap().iter().any(|&w| w < 0.5));
        // Spared offsets the wrong way round, or a negative taper, are refused.
        for bad in [
            MuteConfig {
                spare: Some([500.0, -400.0]),
                ..window()[0].clone()
            },
            MuteConfig {
                spare: Some([-400.0, 500.0]),
                spare_taper: -1.0,
                ..window()[0].clone()
            },
        ] {
            let measure = Measure {
                mutes: vec![bad],
                ..Measure::l2(false)
            };
            assert!(Misfit::new(measure, &obs, &[Component::Vz], n, dt, &offsets).is_err());
        }
    }

    /// A gain with offset multiplies each trace by (|x| / 1 km)^p, observed and synthetic
    /// alike, so that the L2 misfit (without balancing) is each trace's own times the gain
    /// squared, its adjoint source the same, with a filter too, which the gain, constant along
    /// a trace, commutes with. Such a stage needs the offsets, and a positive power.
    #[test]
    fn a_gain_with_offset_weighs_each_trace_by_its_square() {
        let dt = 2e-3;
        let n = 300;
        let offsets = [-500.0, 2000.0, 8000.0];
        let obs: Vec<f64> = [0.2, 0.25, 0.3]
            .iter()
            .flat_map(|&t| ricker(12.0, t, dt, n))
            .collect();
        let syn: Vec<f64> = [0.21, 0.24, 0.32]
            .iter()
            .flat_map(|&t| ricker(11.0, t, dt, n))
            .collect();
        let obs = Arc::new(vec![to_f32(&obs)]);
        let syn = vec![to_f32(&syn)];
        for max_frequency in [None, Some(15.0)] {
            let plain = Measure {
                max_frequency,
                ..Measure::l2(false)
            };
            let gained = |p: f64| Measure {
                offset_gain: Some(p),
                ..plain.clone()
            };
            let one = |r: usize| -> Vec<Vec<f32>> {
                syn.iter()
                    .map(|c| {
                        let mut c = c.clone();
                        for (i, v) in c.iter_mut().enumerate() {
                            if i / n != r {
                                // The other traces as observed: no misfit there.
                                *v = obs[0][i];
                            }
                        }
                        c
                    })
                    .collect()
            };
            for p in [1.0, 2.0] {
                let m = Misfit::new(gained(p), &obs, &[Component::Vz], n, dt, &offsets).unwrap();
                let base =
                    Misfit::new(plain.clone(), &obs, &[Component::Vz], n, dt, &offsets).unwrap();
                let (value, g) = m.evaluate(&syn).unwrap();
                let mut sum = 0.0;
                for (r, &x) in offsets.iter().enumerate() {
                    let w = (x.abs() / 1000.0).powf(p).powi(2);
                    let (v, d) = base.evaluate(&one(r)).unwrap();
                    sum += w * v;
                    let peak = d[0][r * n..(r + 1) * n]
                        .iter()
                        .fold(0.0f32, |a, v| a.max(v.abs()));
                    for i in r * n..(r + 1) * n {
                        let expected = w as f32 * d[0][i];
                        assert!(
                            (g[0][i] - expected).abs() <= 1e-5 * w as f32 * peak,
                            "p {p}, trace {r}, sample {i}: {} against {expected}",
                            g[0][i]
                        );
                    }
                }
                assert!((value - sum).abs() <= 1e-6 * sum, "{value} against {sum}");
            }
            // The gain needs the offsets, and a positive, finite power.
            assert!(Misfit::new(gained(2.0), &obs, &[Component::Vz], n, dt, &[]).is_err());
            for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
                assert!(
                    Misfit::new(gained(bad), &obs, &[Component::Vz], n, dt, &offsets).is_err(),
                    "{bad}"
                );
            }
        }
    }

    /// A mute that begins at the onsets draws each trace's line at that trace's onset plus its
    /// delay: its weights are, bit for bit, those of a flat mute with the line there, whatever
    /// the offset; the gain and `spare` still see the offset. It needs an onset for every
    /// receiver, each finite, and takes no velocity; a misfit with no such mute holds none.
    #[test]
    fn a_mute_from_the_onsets_draws_each_traces_line_there() {
        let dt = 2e-3;
        let n = 400;
        let offsets = [-500.0, 2000.0, 8000.0];
        let onsets = Arc::new(vec![0.15f32, 0.35, 0.5]);
        let obs: Vec<f64> = [0.2, 0.4, 0.55]
            .iter()
            .flat_map(|&t| ricker(12.0, t, dt, n))
            .collect();
        let obs = Arc::new(vec![to_f32(&obs)]);
        let damping = MuteConfig {
            keep: MuteSide::Before,
            velocity: None,
            delay: 0.05,
            taper: 0.1,
            weight: 0.0,
            shape: MuteShape::Exponential,
            shot: None,
            spare: None,
            spare_taper: 0.0,
            onsets: true,
        };
        let spared = MuteConfig {
            spare: Some([-1000.0, 1000.0]),
            ..damping.clone()
        };
        for (mute, gain) in [(&damping, None), (&spared, Some(1.0))] {
            let measure = Measure {
                mutes: vec![mute.clone()],
                offset_gain: gain,
                ..Measure::l2(false)
            };
            let m = Misfit::with_onsets(
                measure,
                &obs,
                &[Component::Vz],
                n,
                dt,
                &offsets,
                Some(&onsets),
            )
            .unwrap();
            for (r, &x) in offsets.iter().enumerate() {
                let flat = MuteConfig {
                    delay: onsets[r] as f64 + mute.delay,
                    onsets: false,
                    ..mute.clone()
                };
                let g = gain.map_or(1.0, |p| offset_gain(p, x));
                let weights = m.transform.mute(r).unwrap();
                for (i, &w) in weights.iter().enumerate() {
                    let t = i as f64 * dt;
                    assert_eq!(w, mute_weight(&flat, t, x) * g, "trace {r}, sample {i}");
                }
                // Within the spared offsets nothing is muted; beyond them the line is the
                // trace's own.
                let spared_here = mute.spare.is_some() && x.abs() <= 1000.0;
                assert_eq!(weights.iter().all(|&w| w == g), spared_here, "trace {r}");
            }
        }
        let with = |mute: MuteConfig, onsets: Option<&Arc<Vec<f32>>>| {
            let measure = Measure {
                mutes: vec![mute],
                ..Measure::l2(false)
            };
            Misfit::with_onsets(measure, &obs, &[Component::Vz], n, dt, &offsets, onsets)
        };
        let error = |r: Result<Misfit>| match r {
            Ok(_) => panic!("accepted"),
            Err(e) => format!("{e:#}"),
        };
        assert!(error(with(damping.clone(), None)).contains("onset.npy"));
        let short = Arc::new(vec![0.1f32, 0.2]);
        assert!(error(with(damping.clone(), Some(&short))).contains("2 onsets for 3 receivers"));
        let nan = Arc::new(vec![0.1f32, f32::NAN, 0.3]);
        assert!(error(with(damping.clone(), Some(&nan))).contains("finite"));
        let sloped = MuteConfig {
            velocity: Some(2000.0),
            ..damping.clone()
        };
        assert!(error(with(sloped, Some(&onsets))).contains("no velocity"));
        // Without such a mute the onsets are neither needed nor held.
        let plain = MuteConfig {
            onsets: false,
            velocity: Some(2000.0),
            ..damping.clone()
        };
        assert!(with(plain.clone(), None).is_ok());
        assert!(
            with(plain, Some(&onsets))
                .unwrap()
                .transform
                .onsets
                .is_none()
        );
    }

    /// What a mute removes no longer counts: changing a synthetic only where it is muted
    /// changes neither the misfit nor its adjoint source; where it is down-weighted, a misfit
    /// there counts by the weight squared.
    #[test]
    fn muted_samples_do_not_count() {
        let dt = 2e-3;
        let n = 300;
        let obs = Arc::new(vec![to_f32(&ricker(12.0, 0.2, dt, n))]);
        let syn = vec![to_f32(&ricker(12.0, 0.21, dt, n))];
        let mute = |weight: f64| MuteConfig {
            keep: MuteSide::Before,
            velocity: None,
            delay: 0.35,
            taper: 0.05,
            weight,
            shape: MuteShape::Cosine,
            shot: None,
            spare: None,
            spare_taper: 0.0,
            onsets: false,
        };
        let measure = |weight| Measure {
            mutes: vec![mute(weight)],
            ..Measure::l2(false)
        };
        let m = Misfit::new(measure(0.0), &obs, &[Component::Vz], n, dt, &[0.0]).unwrap();
        let (value, g) = m.evaluate(&syn).unwrap();
        let mut late = syn.clone();
        late[0][250] += 1.0; // 0.5 s, past the taper
        let (late_value, late_g) = m.evaluate(&late).unwrap();
        assert_eq!((value, &g), (late_value, &late_g));
        assert!(g[0][200..].iter().all(|&v| v == 0.0));
        // With a filter too, muting first: the filter can't smear the muted part back.
        let filtered = Measure {
            max_frequency: Some(15.0),
            ..measure(0.0)
        };
        let f = Misfit::new(filtered, &obs, &[Component::Vz], n, dt, &[0.0]).unwrap();
        assert_eq!(f.evaluate(&syn).unwrap(), f.evaluate(&late).unwrap());
        // Down-weighted to a half: a late difference counts a quarter.
        let half = Misfit::new(measure(0.5), &obs, &[Component::Vz], n, dt, &[0.0]).unwrap();
        let added = half.value(&late).unwrap() - half.value(&syn).unwrap();
        assert!((added - 0.25 * 0.5).abs() < 1e-6, "{added}");
        // Mutes need the offsets, and sensible settings.
        assert!(Misfit::new(measure(0.0), &obs, &[Component::Vz], n, dt, &[]).is_err());
        for bad in [
            MuteConfig {
                taper: 0.0,
                ..mute(0.0)
            },
            MuteConfig {
                weight: 1.5,
                ..mute(0.0)
            },
            MuteConfig {
                velocity: Some(-1.0),
                ..mute(0.0)
            },
        ] {
            let measure = Measure {
                mutes: vec![bad],
                ..Measure::l2(false)
            };
            assert!(Misfit::new(measure, &obs, &[Component::Vz], n, dt, &[0.0]).is_err());
        }
    }

    /// The mutes and the filter together are transposed exactly: ⟨F M x, y⟩ = ⟨x, M F y⟩.
    #[test]
    fn muting_then_filtering_is_transposed_exactly() {
        let dt = 2e-3;
        let n = 300;
        let obs = Arc::new(vec![vec![0.0f32; 2 * n]]);
        let measure = Measure {
            max_frequency: Some(15.0),
            mutes: window(),
            ..Measure::l2(false)
        };
        let m = Misfit::new(measure, &obs, &[Component::Vz], n, dt, &[100.0, 200.0]).unwrap();
        let x: Vec<f64> = (0..n).map(|i| ((i * 7919) % 101) as f64 - 50.0).collect();
        let y: Vec<f64> = (0..n).map(|i| ((i * 104729) % 97) as f64 - 48.0).collect();
        for receiver in 0..2 {
            let (mut mx, mut my) = (x.clone(), y.clone());
            let transform = m.transform.of(receiver);
            transform.apply(&mut mx);
            transform.apply_transpose(&mut my);
            let a: f64 = mx.iter().zip(&y).map(|(a, b)| a * b).sum();
            let b: f64 = x.iter().zip(&my).map(|(a, b)| a * b).sum();
            assert!((a - b).abs() <= 1e-12 * a.abs().max(b.abs()), "{a} {b}");
        }
    }

    /// A stage's mutes add to the inversion's.
    #[test]
    fn stage_mutes_add_to_the_inversions() {
        let settings: InversionConfig = toml::from_str(
            r#"
            observed = "observed"
            [[mute]]
            keep = "before"
            velocity = 400.0
            taper = 0.5
            [[stage]]
            iterations = 2
            [[stage]]
            iterations = 2
            [[stage.mute]]
            keep = "after"
            delay = 0.3
            taper = 0.2
            weight = 0.5
            "#,
        )
        .unwrap();
        let stages = settings.stages().unwrap();
        let first = Measure::of(&stages[0], &settings, 10.0);
        let second = Measure::of(&stages[1], &settings, 10.0);
        assert_eq!(first.mutes, settings.mutes);
        assert_eq!(second.mutes.len(), 2);
        assert_eq!(second.mutes[1].keep, MuteSide::After);
        assert!(
            toml::from_str::<InversionConfig>("observed = \"o\"\n[[mute]]\nkeep = \"before\"")
                .is_err()
        );
        // One shot's mute, sparing a range of offsets.
        let one: InversionConfig = toml::from_str(
            "observed = \"o\"\n[[stage]]\niterations = 1\n[[stage.mute]]\nkeep = \"before\"\n\
             taper = 0.5\nshot = 2\nspare = [-300.0, 500.0]\nspare_taper = 250.0",
        )
        .unwrap();
        let mute = &one.stages[0].mutes[0];
        assert_eq!(
            (mute.shot, mute.spare, mute.spare_taper),
            (Some(2), Some([-300.0, 500.0]), 250.0)
        );
    }

    /// Offsets are horizontal, between where a run puts the source and receivers.
    #[test]
    fn offsets_are_horizontal_between_where_a_run_puts_them() {
        let cfg = Config::from_toml(
            r#"
            [grid]
            points = [30, 20, 20]
            spacing = 10.0
            [time]
            duration = 0.01
            [[model.layer]]
            top = 0.0
            vp = 2000.0
            vs = 1000.0
            rho = 2000.0
            [[source]]
            position = [52.0, 100.0, 30.0]
            explosion = 1e9
            wavelet = { kind = "ricker", frequency = 10.0 }
            [receivers]
            components = ["vz"]
            [[receivers.point]]
            position = [50.0, 100.0, 0.0]
            [[receivers.point]]
            position = [131.0, 100.0, 140.0]
            [[receivers.point]]
            position = [80.0, 140.0, 0.0]
            "#,
        )
        .unwrap();
        // Where a run puts them, between nodes too: the source at x = 52 m, not 50.
        let x = offsets(&cfg).unwrap();
        assert_eq!(x.len(), 3);
        assert!((x[0] + 2.0).abs() < 1e-12, "{}", x[0]);
        assert!((x[1] - 79.0).abs() < 1e-12, "{}", x[1]);
        assert!((x[2] - 2384f64.sqrt()).abs() < 1e-12, "{}", x[2]);
    }

    /// What a misfit holds is what [`Misfit::held_bytes`] works out beforehand.
    #[test]
    fn counts_what_it_holds() {
        let samples = 300;
        let obs = Arc::new(vec![vec![0.5f32; 4 * samples], vec![1.0f32; 4 * samples]]);
        let components = [Component::Vx, Component::P];
        for kind in ALL_KINDS {
            for (max_frequency, mutes, offset_gain) in [
                (None, Vec::new(), None),
                (Some(20.0), Vec::new(), None),
                (None, window(), None),
                (Some(20.0), window(), None),
                (None, Vec::new(), Some(2.0)),
                (Some(20.0), window(), Some(1.0)),
            ] {
                let measure = Measure {
                    kind,
                    max_frequency,
                    filter_order: 4,
                    max_shift: None,
                    balance: true,
                    dominant_frequency: Some(12.0),
                    mutes,
                    offset_gain,
                };
                let offsets = [10.0, 20.0, 30.0, 40.0];
                let m = Misfit::new(measure.clone(), &obs, &components, samples, 1e-3, &offsets)
                    .unwrap();
                let planned = Misfit::held_bytes(&measure, 4, 2, samples, 1e-3).unwrap();
                assert_eq!(m.memory_bytes(), planned, "{kind:?} {measure:?}");
            }
        }
    }

    #[test]
    fn refuses_corners_outside_the_band() {
        assert!(Lowpass::butterworth(0.0, 1e-3, 4).is_err());
        assert!(Lowpass::butterworth(500.0, 1e-3, 4).is_err());
        assert!(Lowpass::butterworth(420.0, 1e-3, 4).is_err());
        assert!(Lowpass::butterworth(10.0, 1e-3, 0).is_err());
    }

    /// Central differences of a trace misfit in f64 along a few directions, against its
    /// derivative.
    fn check_derivative(
        name: &str,
        s: &[f64],
        h: f64,
        tolerance: f64,
        misfit: impl Fn(&[f64], bool) -> (f64, Vec<f64>),
    ) {
        let (_, g) = misfit(s, true);
        for dir in 0..4 {
            let u: Vec<f64> = (0..s.len())
                .map(|i| ((i * (dir + 3) * 7919) % 113) as f64 / 56.0 - 1.0)
                .collect();
            let at = |h: f64| {
                let x: Vec<f64> = s.iter().zip(&u).map(|(a, b)| a + h * b).collect();
                misfit(&x, false).0
            };
            let fd = (at(h) - at(-h)) / (2.0 * h);
            let an: f64 = g.iter().zip(&u).map(|(a, b)| a * b).sum();
            assert!(
                (fd - an).abs() <= tolerance * an.abs().max(1e-300),
                "{name}, direction {dir}: {fd} vs {an}"
            );
        }
    }

    /// A synthetic trace a little late and of another frequency, with an arrival the observed
    /// one lacks.
    fn shifted_with_extra(dt: f64, n: usize) -> Vec<f64> {
        ricker(10.0, 0.25 + 5.3 * dt, dt, n)
            .iter()
            .zip(ricker(25.0, 0.4, dt, n))
            .map(|(a, b)| 1.2 * a + 0.2 * b)
            .collect()
    }

    #[test]
    fn the_envelope_misfit_differentiates_its_trace() {
        let (dt, n) = (2e-3, 300);
        let d = to_f32(&ricker(10.0, 0.25, dt, n));
        let fft = Fft::at_least(2 * n);
        let s = shifted_with_extra(dt, n);
        check_derivative("envelope", &s, 1e-6, 1e-6, |x, g| {
            envelope_trace(x, &d, &fft, g)
        });
        // Identical traces have none; a phase rotation hardly changes an envelope.
        let same: Vec<f64> = d.iter().map(|&v| v as f64).collect();
        assert_eq!(envelope_trace(&same, &d, &fft, false).0, 0.0);
        let rotated = fft.hilbert(&same);
        let (m, _) = envelope_trace(&rotated, &d, &fft, false);
        let (shifted, _) = envelope_trace(&s, &d, &fft, false);
        assert!(m < 1e-3 * shifted, "{m} against {shifted}");
    }

    #[test]
    fn transport_is_exact_for_whole_sample_shifts() {
        let h: Vec<f64> = (0..60)
            .map(|i| {
                if (20..30).contains(&i) {
                    1.0 + (i % 3) as f64
                } else {
                    1e-9
                }
            })
            .collect();
        for shift in [1usize, 4, 9] {
            let mut f = vec![1e-9; 60];
            f[shift..].copy_from_slice(&h[..60 - shift]);
            let (w, _) = transport(&f, &h, false);
            // The background moves too, by less: within its share of the mass.
            let want = (shift * shift) as f64;
            assert!((w - want).abs() < 1e-6 * want, "{shift}: {w}");
        }
    }

    #[test]
    fn transport_differentiates_its_masses() {
        let h: Vec<f64> = (0..80).map(|i| 0.1 + ((i * 37) % 11) as f64).collect();
        let f: Vec<f64> = (0..80).map(|i| 0.2 + ((i * 53) % 13) as f64).collect();
        check_derivative("transport", &f, 1e-6, 1e-6, |x, g| transport(x, &h, g));
    }

    #[test]
    fn the_wasserstein_misfit_differentiates_its_trace() {
        let (dt, n) = (2e-3, 300);
        let d = to_f32(&ricker(10.0, 0.25, dt, n));
        let s = shifted_with_extra(dt, n);
        // σ is 2e-3 of the trace's peak: steps well under it.
        check_derivative("wasserstein", &s, 1e-7, 1e-5, |x, g| {
            wasserstein_trace(x, &d, 0..n, dt, g)
        });
        check_derivative("wasserstein, a window", &s, 1e-7, 1e-5, |x, g| {
            wasserstein_trace(x, &d, 40..260, dt, g)
        });
    }

    #[test]
    fn toeplitz_solves_as_elimination() {
        let n: usize = 7;
        let column: Vec<f64> = (0..n).map(|k| 4.0 * 0.6f64.powi(k as i32)).collect();
        let y: Vec<f64> = (0..n).map(|i| (i as f64 - 2.5).sin()).collect();
        let x = toeplitz_solve(&column, &y);
        for i in 0..n {
            let tx: f64 = (0..n).map(|j| column[i.abs_diff(j)] * x[j]).sum();
            assert!((tx - y[i]).abs() < 1e-13, "{i}: {tx} vs {}", y[i]);
        }
    }

    #[test]
    fn the_awi_misfit_differentiates_its_trace() {
        let (dt, n, lags) = (2e-3, 300, 40);
        let d = to_f32(&ricker(10.0, 0.25, dt, n));
        let fft = Fft::at_least(n + 2 * lags + 1);
        let s = shifted_with_extra(dt, n);
        check_derivative("awi", &s, 1e-6, 1e-6, |x, g| {
            awi_trace(x, &d, lags, dt, &fft, g)
        });
        // Amplitude doesn't matter.
        let louder: Vec<f64> = s.iter().map(|v| 3.0 * v).collect();
        let (a, _) = awi_trace(&s, &d, lags, dt, &fft, false);
        let (b, _) = awi_trace(&louder, &d, lags, dt, &fft, false);
        assert!((a - b).abs() < 1e-12 * a, "{a} {b}");
    }

    /// The point of the transport and matching-filter misfits: delayed by up to two periods,
    /// a synthetic is further away the more it is delayed, where L2 has a minimum a period
    /// off.
    #[test]
    fn the_transport_and_matching_filters_skip_no_cycle() {
        let (dt, n, f0) = (2e-3, 1000, 5.0);
        let d = to_f32(&ricker(f0, 0.8, dt, n));
        let fft = Fft::at_least(n + 2 * 250 + 1);
        let delays: Vec<f64> = (0..=40).map(|i| i as f64 * 0.01).collect();
        let curve = |misfit: &dyn Fn(&[f64]) -> f64| -> Vec<f64> {
            delays
                .iter()
                .map(|&t| misfit(&ricker(f0, 0.8 + t, dt, n)))
                .collect()
        };
        let rising = |v: &[f64]| v.windows(2).all(|w| w[1] > w[0]);
        let l2 = curve(&|s| l2_trace(s, &d, false).0);
        assert!(!rising(&l2), "L2 has a minimum a period off");
        let w2 = curve(&|s| wasserstein_trace(s, &d, 0..n, dt, false).0);
        assert!(rising(&w2), "{w2:?}");
        let awi = curve(&|s| awi_trace(s, &d, 250, dt, &fft, false).0);
        assert!(rising(&awi), "{awi:?}");
    }
}
