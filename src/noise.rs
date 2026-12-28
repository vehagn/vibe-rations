//! Seeded noise for synthetic data: Gaussian, band-limited, at a level relative to the traces.
//!
//! An inversion of synthetic data recorded without noise fits the data to round-off, which
//! no field survey allows, and a posterior's error bars (`studies/hessian_posterior.rs`)
//! assume noise of a given level without ever drawing any. This module draws it, as those
//! error bars assume it: for each shot and component, Gaussian noise in the data's band whose
//! rms over the component's traces is `level` times the traces' own rms, the noise of each
//! trace independent of every other's. That is what the balanced L2 misfit weighs a component
//! by (its traces' squared norm), so a level means the same for velocities and pressure.
//!
//! Every sample is set by the seed, the shot, the component, the receiver and its place in
//! the trace alone: a trace's noise is drawn from a stream of its own (SplitMix64, Steele et
//! al. 2014), turned into normal deviates by Box and Muller's transform with
//! [`crate::maths`]'s logarithm and sine, and low-passed by a zero-phase Butterworth filter
//! ([`crate::misfit::Lowpass`]), so it is the same bits on every machine, in any order and on
//! any number of threads. The filter runs over a margin before and after the trace that is
//! then cut away, so the noise is as loud at a trace's ends as in its middle.

use anyhow::{Result, ensure};
use rayon::prelude::*;

use crate::maths;
use crate::misfit::Lowpass;

/// The Butterworth filter's order (each pass's; the zero-phase filter's magnitude falls as
/// the 32nd power of the frequency above the corner).
const ORDER: usize = 8;

/// Gaussian noise for synthetic traces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Noise {
    /// The noise's rms over a component's traces in a shot, as a fraction of theirs.
    pub level: f64,
    /// The band's top (Hz): the noise is white below it, low-passed at it. Without one it is
    /// white to the Nyquist frequency.
    pub band: Option<f64>,
    pub seed: u64,
}

impl Noise {
    /// The noise for shot `shot`'s traces: one array per component, receiver-major with
    /// `samples` per trace, as [`crate::receiver::Receivers`] records them, samples `interval`
    /// seconds apart. A component whose traces are all zero gets none.
    pub fn of(
        &self,
        shot: usize,
        traces: &[Vec<f32>],
        samples: usize,
        interval: f64,
    ) -> Result<Vec<Vec<f32>>> {
        ensure!(
            self.level.is_finite() && self.level >= 0.0,
            "the noise's level must be a fraction of the traces' rms, 0 or more, not {}",
            self.level
        );
        let filter = self
            .band
            .map(|band| Lowpass::butterworth(band, interval, ORDER))
            .transpose()?;
        // The filter's response lasts about 2/band: four times that either side.
        let margin = self
            .band
            .map_or(0, |band| (4.0 / (band * interval)).ceil() as usize);
        traces
            .iter()
            .enumerate()
            .map(|(c, component)| {
                ensure!(
                    samples > 0 && component.len() % samples == 0,
                    "{} values are not whole traces of {samples} samples",
                    component.len()
                );
                let signal = rms(component.iter().map(|&v| v as f64));
                if signal == 0.0 || self.level == 0.0 {
                    return Ok(vec![0.0; component.len()]);
                }
                let receivers = component.len() / samples;
                let raw: Vec<f64> = (0..receivers)
                    .into_par_iter()
                    .flat_map_iter(|r| {
                        let mut stream = Stream::new(self.seed, [shot, c, r]);
                        let mut trace: Vec<f64> =
                            (0..samples + 2 * margin).map(|_| stream.normal()).collect();
                        if let Some(filter) = &filter {
                            filter.apply(&mut trace);
                        }
                        trace.drain(..margin);
                        trace.truncate(samples);
                        trace
                    })
                    .collect();
                let scale = self.level * signal / rms(raw.iter().copied());
                Ok(raw.iter().map(|&v| (v * scale) as f32).collect())
            })
            .collect()
    }

    /// Adds [`Noise::of`] to the traces.
    pub fn add(
        &self,
        shot: usize,
        traces: &mut [Vec<f32>],
        samples: usize,
        interval: f64,
    ) -> Result<()> {
        let noise = self.of(shot, traces, samples, interval)?;
        for (t, n) in traces.iter_mut().zip(noise) {
            t.iter_mut().zip(n).for_each(|(t, n)| *t += n);
        }
        Ok(())
    }
}

/// The root of the mean square, 0 for no values.
fn rms(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, n) = values.fold((0.0, 0usize), |(s, n), v| (s + v * v, n + 1));
    if n == 0 { 0.0 } else { (sum / n as f64).sqrt() }
}

/// SplitMix64's step: the state advanced by the golden ratio's increment, and its output.
fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// One trace's stream of normal deviates.
struct Stream {
    state: u64,
    spare: Option<f64>,
}

impl Stream {
    /// The stream of the seed and a trace's indices, each mixed in in turn.
    fn new(seed: u64, indices: [usize; 3]) -> Self {
        let mut state = seed;
        for i in indices {
            state ^= splitmix(&mut (i as u64));
            state = splitmix(&mut state);
        }
        Self { state, spare: None }
    }

    /// Uniform on (0, 1], 53 bits.
    fn uniform(&mut self) -> f64 {
        ((splitmix(&mut self.state) >> 11) + 1) as f64 / (1u64 << 53) as f64
    }

    /// A standard normal deviate: Box and Muller's pair, the second kept for the next call.
    fn normal(&mut self) -> f64 {
        if let Some(z) = self.spare.take() {
            return z;
        }
        let r = (-2.0 * maths::ln(self.uniform())).sqrt();
        let (sin, cos) = maths::sin_cos(2.0 * std::f64::consts::PI * self.uniform());
        self.spare = Some(r * sin);
        r * cos
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fft::Fft;

    /// Two components of 30 receivers and 1000 samples 1 ms apart: a Ricker-like pulse
    /// scaled by component and receiver, and a component of zeros.
    fn traces() -> (Vec<Vec<f32>>, usize) {
        let samples = 1000;
        let pulse = |r: usize, s: usize| {
            let t = (s as f64 * 1e-3 - 0.1 - r as f64 * 0.01) * 30.0;
            ((1.0 - 2.0 * t * t) * (-t * t).exp()) as f32
        };
        let a: Vec<f32> = (0..30 * samples)
            .map(|i| pulse(i / samples, i % samples))
            .collect();
        let b: Vec<f32> = a.iter().map(|v| v * 1e6).collect();
        (vec![a, b, vec![0.0; 30 * samples]], samples)
    }

    fn noise(level: f64, band: Option<f64>, seed: u64) -> Noise {
        Noise { level, band, seed }
    }

    #[test]
    fn the_same_seed_draws_the_same_noise_and_another_seed_or_shot_other_noise() {
        let (t, samples) = traces();
        let n = noise(0.1, Some(25.0), 7);
        let a = n.of(0, &t, samples, 1e-3).unwrap();
        assert_eq!(a, n.of(0, &t, samples, 1e-3).unwrap());
        for other in [
            noise(0.1, Some(25.0), 8).of(0, &t, samples, 1e-3).unwrap(),
            n.of(1, &t, samples, 1e-3).unwrap(),
        ] {
            let close = a[0]
                .iter()
                .zip(&other[0])
                .filter(|(a, b)| (*a - *b).abs() < 1e-3 * a.abs().max(1e-12))
                .count();
            assert!(close < 50, "{close} of {} samples alike", a[0].len());
        }
    }

    #[test]
    fn each_component_has_the_level_of_its_own_rms_and_zeros_get_none() {
        let (t, samples) = traces();
        for band in [None, Some(25.0)] {
            let n = noise(0.03, band, 1).of(2, &t, samples, 1e-3).unwrap();
            for c in 0..2 {
                let signal = rms(t[c].iter().map(|&v| v as f64));
                let drawn = rms(n[c].iter().map(|&v| v as f64));
                assert!(
                    (drawn / signal / 0.03 - 1.0).abs() < 1e-6,
                    "{band:?} component {c}: {}",
                    drawn / signal
                );
            }
            assert!(n[2].iter().all(|&v| v == 0.0));
        }
        // The two components differ only by a factor, so their noise does too, but not in
        // its draws: each component has streams of its own.
        let n = noise(0.03, None, 1).of(0, &t, samples, 1e-3).unwrap();
        let correlation = n[0]
            .iter()
            .zip(&n[1])
            .map(|(&a, &b)| a as f64 * b as f64)
            .sum::<f64>()
            / (rms(n[0].iter().map(|&v| v as f64)) * rms(n[1].iter().map(|&v| v as f64)))
            / n[0].len() as f64;
        assert!(correlation.abs() < 0.03, "{correlation}");
    }

    #[test]
    fn white_noise_is_normal_and_independent_between_samples() {
        let (t, samples) = traces();
        let n = noise(1.0, None, 3).of(0, &t, samples, 1e-3).unwrap();
        let x: Vec<f64> = n[0].iter().map(|&v| v as f64).collect();
        let len = x.len() as f64;
        let mean = x.iter().sum::<f64>() / len;
        let var = x.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / len;
        let kurtosis = x.iter().map(|v| (v - mean).powi(4)).sum::<f64>() / len / (var * var);
        let lag1 = x.windows(2).map(|w| w[0] * w[1]).sum::<f64>() / (len - 1.0) / var;
        // 30,000 samples: a mean's standard error of 0.0058 σ, a kurtosis's 0.028, a lag's
        // correlation's 0.0058.
        assert!(mean.abs() < 0.025 * var.sqrt(), "mean {mean}");
        assert!((kurtosis - 3.0).abs() < 0.12, "kurtosis {kurtosis}");
        assert!(lag1.abs() < 0.025, "lag-1 correlation {lag1}");
    }

    #[test]
    fn band_limited_noise_keeps_to_its_band_and_its_level_along_the_trace() {
        let (t, samples) = traces();
        let band = 25.0;
        let n = noise(1.0, Some(band), 4).of(0, &t, samples, 1e-3).unwrap();
        let fft = Fft::new(1024);
        let df = 1.0 / (1024.0 * 1e-3);
        let (mut inside, mut above) = (0.0, 0.0);
        for trace in n[0].chunks(samples) {
            // A Hann window: cut square, a stationary trace would leak 3e-3 of its power above
            // twice the corner.
            let x: Vec<f64> = trace
                .iter()
                .enumerate()
                .map(|(i, &v)| {
                    let w = maths::sin(std::f64::consts::PI * i as f64 / (samples - 1) as f64);
                    v as f64 * w * w
                })
                .collect();
            for (k, (re, im)) in fft.of_real(&x).iter().take(512).enumerate() {
                let power = re * re + im * im;
                let f = k as f64 * df;
                if f <= band {
                    inside += power;
                } else if f >= 2.0 * band {
                    above += power;
                }
            }
        }
        // 2^-32 of the power at twice the corner, and the window's leakage.
        assert!(above < 1e-6 * inside, "{:e}", above / inside);
        // As loud in each tenth of the trace as in the rest: the margins keep the filter's
        // start and end off the trace.
        let whole = rms(n[0].iter().map(|&v| v as f64));
        for tenth in 0..10 {
            let part = n[0]
                .chunks(samples)
                .flat_map(|t| &t[tenth * samples / 10..(tenth + 1) * samples / 10])
                .map(|&v| v as f64);
            let ratio = rms(part) / whole;
            assert!((0.8..1.2).contains(&ratio), "tenth {tenth}: {ratio}");
        }
    }

    #[test]
    fn noise_is_added_and_a_level_of_zero_changes_nothing() {
        let (mut t, samples) = traces();
        let before = t.clone();
        noise(0.0, Some(25.0), 5)
            .add(0, &mut t, samples, 1e-3)
            .unwrap();
        assert_eq!(t, before);
        let n = noise(0.1, Some(25.0), 5);
        let drawn = n.of(0, &t, samples, 1e-3).unwrap();
        n.add(0, &mut t, samples, 1e-3).unwrap();
        for c in 0..3 {
            for ((a, b), d) in t[c].iter().zip(&before[c]).zip(&drawn[c]) {
                assert_eq!(*a, b + d);
            }
        }
        assert!(noise(-0.1, None, 5).of(0, &t, samples, 1e-3).is_err());
        assert!(noise(0.1, Some(450.0), 5).of(0, &t, samples, 1e-3).is_err());
        assert!(noise(0.1, None, 5).of(0, &t, 999, 1e-3).is_err());
    }
}
