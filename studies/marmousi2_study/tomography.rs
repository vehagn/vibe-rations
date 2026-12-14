//! First-arrival traveltime tomography on a 2D section, to give an inversion a start whose
//! first arrivals are within half a cycle at every offset (Sheng et al. 2006 start their
//! early-arrival waveform tomography from one; Virieux & Operto 2009 survey the practice).
//! First-order fast sweeping for the eikonal equation (Zhao 2005), rays traced back down
//! the traveltimes' gradient, and Gauss–Newton steps on the slowness, smoothed, solved by
//! CGLS. The data are differences of first breaks, the observed traces' against the start's
//! synthetic ones picked the same way, so the wavelet's onset and the eikonal solver's own
//! errors cancel to first order.

use rayon::prelude::*;
use vibe_rations::fft::Fft;

/// Nodes of a vertical section, x fastest: `nx` × `nz` at spacing `h`, x from 0 and z down
/// from 0, in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    pub nx: usize,
    pub nz: usize,
    pub h: f64,
}

impl Plane {
    pub fn len(&self) -> usize {
        self.nx * self.nz
    }

    fn at(&self, ix: usize, iz: usize) -> usize {
        iz * self.nx + ix
    }

    /// The same span with `r` times finer spacing.
    pub fn refined(&self, r: usize) -> Plane {
        Plane {
            nx: (self.nx - 1) * r + 1,
            nz: (self.nz - 1) * r + 1,
            h: self.h / r as f64,
        }
    }

    /// The four nodes around a point and their bilinear weights, the point clamped inside.
    fn weights(&self, x: f64, z: f64) -> [(usize, f64); 4] {
        let clamp = |v: f64, n: usize| (v / self.h).clamp(0.0, (n - 1) as f64 - 1e-9);
        let (u, v) = (clamp(x, self.nx), clamp(z, self.nz));
        let (ix, iz) = (u.floor() as usize, v.floor() as usize);
        let (fu, fv) = (u - ix as f64, v - iz as f64);
        [
            (self.at(ix, iz), (1.0 - fu) * (1.0 - fv)),
            (self.at(ix + 1, iz), fu * (1.0 - fv)),
            (self.at(ix, iz + 1), (1.0 - fu) * fv),
            (self.at(ix + 1, iz + 1), fu * fv),
        ]
    }

    fn sample(&self, values: &[f64], x: f64, z: f64) -> f64 {
        self.weights(x, z).iter().map(|&(n, w)| w * values[n]).sum()
    }

    /// `values` on this plane, interpolated onto `fine`, which spans the same.
    pub fn onto(&self, values: &[f64], fine: Plane) -> Vec<f64> {
        let mut out = Vec::with_capacity(fine.len());
        for iz in 0..fine.nz {
            for ix in 0..fine.nx {
                out.push(self.sample(values, ix as f64 * fine.h, iz as f64 * fine.h));
            }
        }
        out
    }
}

/// First-arrival traveltimes from a point source at `source` (x, z in metres) through
/// `slowness` on `plane`'s nodes: the eikonal equation by first-order Godunov upwinding and
/// fast sweeping (Zhao 2005), the nodes within three spacings of the source given their
/// straight-line time at the source's slowness.
pub fn traveltimes(plane: Plane, slowness: &[f64], source: [f64; 2]) -> Vec<f64> {
    let (nx, nz, h) = (plane.nx, plane.nz, plane.h);
    let mut t = vec![f64::INFINITY; plane.len()];
    let mut fixed = vec![false; plane.len()];
    let s0 = plane.sample(slowness, source[0], source[1]);
    for iz in 0..nz {
        for ix in 0..nx {
            let (dx, dz) = (ix as f64 * h - source[0], iz as f64 * h - source[1]);
            let r = (dx * dx + dz * dz).sqrt();
            if r <= 3.0 * h {
                t[plane.at(ix, iz)] = s0 * r;
                fixed[plane.at(ix, iz)] = true;
            }
        }
    }
    let orders: [(bool, bool); 4] = [(false, false), (true, false), (true, true), (false, true)];
    for _round in 0..200 {
        let mut changed = 0.0f64;
        for (back_x, back_z) in orders {
            for kz in 0..nz {
                let iz = if back_z { nz - 1 - kz } else { kz };
                for kx in 0..nx {
                    let ix = if back_x { nx - 1 - kx } else { kx };
                    let n = plane.at(ix, iz);
                    if fixed[n] {
                        continue;
                    }
                    let left = if ix > 0 { t[n - 1] } else { f64::INFINITY };
                    let right = if ix + 1 < nx { t[n + 1] } else { f64::INFINITY };
                    let up = if iz > 0 { t[n - nx] } else { f64::INFINITY };
                    let down = if iz + 1 < nz {
                        t[n + nx]
                    } else {
                        f64::INFINITY
                    };
                    let (a, b) = (left.min(right), up.min(down));
                    if a.is_infinite() && b.is_infinite() {
                        continue;
                    }
                    let f = slowness[n] * h;
                    let new = if (a - b).abs() >= f {
                        a.min(b) + f
                    } else {
                        0.5 * (a + b + (2.0 * f * f - (a - b) * (a - b)).sqrt())
                    };
                    if new < t[n] {
                        let old = t[n];
                        t[n] = new;
                        changed = changed.max(if old.is_finite() { old - new } else { 1.0 });
                    }
                }
            }
        }
        if changed < 1e-9 {
            break;
        }
    }
    t
}

/// The ray from `receiver` back to `source` down the gradient of the traveltimes `t` on
/// `fine`, as path lengths on `coarse`'s nodes (bilinear shares of each step), merged by
/// node. Steps are a quarter of `fine`'s spacing; within two of them of the source the
/// ray goes straight to it.
pub fn ray(
    fine: Plane,
    t: &[f64],
    coarse: Plane,
    receiver: [f64; 2],
    source: [f64; 2],
) -> Vec<(u32, f64)> {
    let ds = 0.25 * fine.h;
    let mut p = receiver;
    let mut lengths: Vec<(u32, f64)> = Vec::new();
    let add = |a: [f64; 2], b: [f64; 2], lengths: &mut Vec<(u32, f64)>| {
        let l = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        // Split a long segment so that its share follows the nodes it passes.
        let pieces = (l / ds).ceil().max(1.0) as usize;
        for k in 0..pieces {
            let f = (k as f64 + 0.5) / pieces as f64;
            let (x, z) = (a[0] + f * (b[0] - a[0]), a[1] + f * (b[1] - a[1]));
            for (n, w) in coarse.weights(x, z) {
                if w > 0.0 {
                    lengths.push((n as u32, w * l / pieces as f64));
                }
            }
        }
    };
    let limit = 8 * (fine.nx + fine.nz) * 4;
    for _ in 0..limit {
        let to_source = ((p[0] - source[0]).powi(2) + (p[1] - source[1]).powi(2)).sqrt();
        if to_source <= 2.0 * ds.max(fine.h) {
            break;
        }
        let g = gradient(fine, t, p);
        let norm = (g[0] * g[0] + g[1] * g[1]).sqrt();
        if norm == 0.0 || !norm.is_finite() {
            break;
        }
        let q = [p[0] - ds * g[0] / norm, p[1] - ds * g[1] / norm];
        add(p, q, &mut lengths);
        p = q;
    }
    add(p, source, &mut lengths);
    lengths.sort_unstable_by_key(|&(n, _)| n);
    let mut merged: Vec<(u32, f64)> = Vec::with_capacity(lengths.len() / 4);
    for (n, l) in lengths {
        match merged.last_mut() {
            Some(last) if last.0 == n => last.1 += l,
            _ => merged.push((n, l)),
        }
    }
    merged
}

/// The gradient of `t`'s bilinear interpolant in the cell holding `p`.
fn gradient(plane: Plane, t: &[f64], p: [f64; 2]) -> [f64; 2] {
    let clamp = |v: f64, n: usize| (v / plane.h).clamp(0.0, (n - 1) as f64 - 1e-9);
    let (u, v) = (clamp(p[0], plane.nx), clamp(p[1], plane.nz));
    let (ix, iz) = (u.floor() as usize, v.floor() as usize);
    let (fu, fv) = (u - ix as f64, v - iz as f64);
    let t00 = t[plane.at(ix, iz)];
    let t10 = t[plane.at(ix + 1, iz)];
    let t01 = t[plane.at(ix, iz + 1)];
    let t11 = t[plane.at(ix + 1, iz + 1)];
    [
        ((t10 - t00) * (1.0 - fv) + (t11 - t01) * fv) / plane.h,
        ((t01 - t00) * (1.0 - fu) + (t11 - t10) * fu) / plane.h,
    ]
}

/// A receiver's first arrival: where the envelope of its components together (each
/// component's analytic signal) first reaches the level, and its first peak after that (None
/// where the envelope never falls back), in seconds from the record's start.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arrival {
    pub onset: f64,
    pub peak: Option<f64>,
}

/// A receiver's first arrival, its level `fraction` of the envelope's largest, or `margin`
/// times the largest it reached in its first `quiet` samples (before any wave can arrive: the
/// numerical noise), whichever is higher. The peak is the first sample from the onset on that
/// is the envelope's largest within `width` samples either side (so a ripple on the rise isn't
/// one). The onset is interpolated linearly between samples, the peak by a parabola through
/// that sample and its neighbours. An onset shifts with the arrival's share of the trace's
/// largest (a weaker arrival crosses the level later in its rise), its peak doesn't. None for
/// a silent trace, or one that never reaches the level.
pub fn first_arrival(
    components: &[&[f32]],
    interval: f64,
    fraction: f64,
    quiet: usize,
    margin: f64,
    width: usize,
    fft: &Fft,
) -> Option<Arrival> {
    let n = components[0].len();
    let mut energy = vec![0.0; n];
    for c in components {
        let x: Vec<f64> = c.iter().map(|&v| v as f64).collect();
        let hx = fft.hilbert(&x);
        for i in 0..n {
            energy[i] += x[i] * x[i] + hx[i] * hx[i];
        }
    }
    let envelope: Vec<f64> = energy.iter().map(|e| e.sqrt()).collect();
    let largest = envelope.iter().cloned().fold(0.0, f64::max);
    if largest == 0.0 {
        return None;
    }
    let noise = envelope[..quiet.min(n)].iter().cloned().fold(0.0, f64::max);
    let level = (fraction * largest).max(margin * noise);
    if level >= largest {
        return None;
    }
    let i = envelope.iter().position(|&e| e >= level)?;
    let onset = if i == 0 {
        0.0
    } else {
        let (a, b) = (envelope[i - 1], envelope[i]);
        (i as f64 - 1.0 + (level - a) / (b - a)) * interval
    };
    let peak = (i.max(1)..n - 1)
        .find(|&k| {
            let window = &envelope[k.saturating_sub(width)..(k + width + 1).min(n)];
            envelope[k] > envelope[k + 1] && window.iter().all(|&e| e <= envelope[k])
        })
        .map(|top| {
            let (a, b, c) = (envelope[top - 1], envelope[top], envelope[top + 1]);
            (top as f64 + 0.5 * (a - c) / (a - 2.0 * b + c)) * interval
        });
    Some(Arrival { onset, peak })
}

/// A separable Gaussian smoothing of a plane's values, of standard deviations `sigma` (x, z)
/// in metres, cut at three of them, applied only among the `free` nodes (others read and
/// receive nothing): symmetric, so its own transpose.
pub struct Smoothing {
    plane: Plane,
    free: Vec<bool>,
    x: Vec<f64>,
    z: Vec<f64>,
}

impl Smoothing {
    pub fn new(plane: Plane, free: Vec<bool>, sigma: [f64; 2]) -> Self {
        let kernel = |s: f64| {
            let r = (3.0 * s / plane.h).ceil() as i64;
            let k: Vec<f64> = (-r..=r)
                .map(|i| (-0.5 * (i as f64 * plane.h / s).powi(2)).exp())
                .collect();
            let sum: f64 = k.iter().sum();
            k.into_iter().map(|v| v / sum).collect::<Vec<_>>()
        };
        Self {
            plane,
            free,
            x: kernel(sigma[0]),
            z: kernel(sigma[1]),
        }
    }

    pub fn apply(&self, v: &[f64]) -> Vec<f64> {
        let p = self.plane;
        let masked: Vec<f64> = v
            .iter()
            .zip(&self.free)
            .map(|(&v, &f)| if f { v } else { 0.0 })
            .collect();
        let rx = (self.x.len() / 2) as i64;
        let rz = (self.z.len() / 2) as i64;
        let mut along_x = vec![0.0; p.len()];
        for iz in 0..p.nz {
            for ix in 0..p.nx {
                let mut s = 0.0;
                for (k, w) in self.x.iter().enumerate() {
                    let j = ix as i64 + k as i64 - rx;
                    if j >= 0 && (j as usize) < p.nx {
                        s += w * masked[p.at(j as usize, iz)];
                    }
                }
                along_x[p.at(ix, iz)] = s;
            }
        }
        let mut out = vec![0.0; p.len()];
        for iz in 0..p.nz {
            for ix in 0..p.nx {
                let n = p.at(ix, iz);
                if !self.free[n] {
                    continue;
                }
                let mut s = 0.0;
                for (k, w) in self.z.iter().enumerate() {
                    let j = iz as i64 + k as i64 - rz;
                    if j >= 0 && (j as usize) < p.nz {
                        s += w * along_x[p.at(ix, j as usize)];
                    }
                }
                out[n] = s;
            }
        }
        out
    }
}

/// A shot's first-arrival times at its receivers and the rays to them, each a row of path
/// lengths by node.
pub type Shot = (Vec<f64>, Vec<Vec<(u32, f64)>>);

/// Rays' path lengths, one row per datum: J = ∂t/∂s.
pub struct Rays(pub Vec<Vec<(u32, f64)>>);

impl Rays {
    fn times(&self, s: &[f64]) -> Vec<f64> {
        self.0
            .par_iter()
            .map(|row| row.iter().map(|&(n, l)| l * s[n as usize]).sum())
            .collect()
    }

    fn transpose(&self, r: &[f64], len: usize) -> Vec<f64> {
        let mut out = vec![0.0; len];
        for (row, &r) in self.0.iter().zip(r) {
            for &(n, l) in row {
                out[n as usize] += l * r;
            }
        }
        out
    }
}

/// The smoothed slowness change δs = S z minimising ‖J S z - r‖² + μ²‖z‖², by `iterations`
/// of CGLS (conjugate gradients on the normal equations) from zero, whose early stop also
/// regularises.
pub fn step(rays: &Rays, smoothing: &Smoothing, r: &[f64], mu: f64, iterations: usize) -> Vec<f64> {
    let len = smoothing.plane.len();
    let a = |z: &[f64]| rays.times(&smoothing.apply(z));
    let at = |y: &[f64]| smoothing.apply(&rays.transpose(y, len));
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let mut z = vec![0.0; len];
    let mut res = r.to_vec();
    let mut s = at(&res);
    let mut p = s.clone();
    let mut gamma = dot(&s, &s);
    for _ in 0..iterations {
        if gamma == 0.0 {
            break;
        }
        let q = a(&p);
        let delta = dot(&q, &q) + mu * mu * dot(&p, &p);
        let alpha = gamma / delta;
        z.iter_mut().zip(&p).for_each(|(z, p)| *z += alpha * p);
        res.iter_mut().zip(&q).for_each(|(r, q)| *r -= alpha * q);
        s = at(&res);
        s.iter_mut().zip(&z).for_each(|(s, z)| *s -= mu * mu * z);
        let next = dot(&s, &s);
        let beta = next / gamma;
        p.iter_mut().zip(&s).for_each(|(p, s)| *p = s + beta * *p);
        gamma = next;
    }
    smoothing.apply(&z)
}

/// One shot's rays to its receivers through `slowness` on `coarse`, found on the eikonal's
/// times on `coarse` refined `refine` times, and the first-arrival times along them: J s,
/// so the times a step predicts are J's own. Along the rays the times are those of a
/// linear gradient's closed form to 0.15%, where the eikonal's are 0.4-1.9% late (first
/// order), since a ray a little off its true path is late only by the square of how far.
pub fn shoot(
    coarse: Plane,
    slowness: &[f64],
    refine: usize,
    source: [f64; 2],
    receivers: &[[f64; 2]],
) -> Shot {
    let fine = coarse.refined(refine);
    let s = coarse.onto(slowness, fine);
    let t = traveltimes(fine, &s, source);
    let rays: Vec<Vec<(u32, f64)>> = receivers
        .iter()
        .map(|&r| ray(fine, &t, coarse, r, source))
        .collect();
    let times = rays
        .iter()
        .map(|row| row.iter().map(|&(n, l)| l * slowness[n as usize]).sum())
        .collect();
    (times, rays)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// v = v0 + k z: the first arrival from a point at depth z0 travels on a circle's arc,
    /// in time (1/k) acosh(1 + k² r² / (2 v(z0) v(z))).
    fn gradient_time(v0: f64, k: f64, s: [f64; 2], p: [f64; 2]) -> f64 {
        let (va, vb) = (v0 + k * s[1], v0 + k * p[1]);
        let r2 = (p[0] - s[0]).powi(2) + (p[1] - s[1]).powi(2);
        (1.0 + k * k * r2 / (2.0 * va * vb)).acosh() / k
    }

    fn gradient_model(plane: Plane, v0: f64, k: f64) -> Vec<f64> {
        let mut s = vec![0.0; plane.len()];
        for iz in 0..plane.nz {
            for ix in 0..plane.nx {
                s[plane.at(ix, iz)] = 1.0 / (v0 + k * iz as f64 * plane.h);
            }
        }
        s
    }

    #[test]
    fn traveltimes_follow_a_linear_gradient() {
        let plane = Plane {
            nx: 241,
            nz: 81,
            h: 25.0,
        };
        let (v0, k) = (1500.0, 0.8);
        let s = gradient_model(plane, v0, k);
        let source = [500.0, 50.0];
        let mut worst = Vec::new();
        for refine in [1, 2, 4] {
            let fine = plane.refined(refine);
            let t = traveltimes(fine, &plane.onto(&s, fine), source);
            let mut errors: Vec<f64> = Vec::new();
            for x in [1000.0, 2500.0, 4000.0, 5500.0] {
                for z in [475.0, 1475.0] {
                    let want = gradient_time(v0, k, source, [x, z]);
                    errors.push((fine.sample(&t, x, z) - want) / want);
                }
            }
            assert!(errors.iter().all(|&e| e > 0.0), "{errors:?}");
            worst.push(errors.iter().cloned().fold(0.0, f64::max));
        }
        // First order, with the source's logarithm: 2.9%, 1.9%, 1.2% at the closest
        // receiver, 4-7 nodes away; 0.4-1.2%, 0.2-0.8% and 0.2-0.5% further out.
        assert!(worst[0] < 3e-2, "{worst:?}");
        assert!(
            worst[1] < 0.7 * worst[0] && worst[2] < 0.7 * worst[1],
            "{worst:?}"
        );
    }

    /// Times along the rays are what the tomography fits, and they are far closer than the
    /// eikonal's own (Fermat: a ray a little off its path is late by the square of how far
    /// off): within 0.15% of the closed form where the eikonal is 0.4-1.9% late.
    #[test]
    fn times_along_the_rays_follow_a_linear_gradient() {
        let plane = Plane {
            nx: 241,
            nz: 81,
            h: 25.0,
        };
        let (v0, k) = (1500.0, 0.8);
        let s = gradient_model(plane, v0, k);
        let source = [500.0, 50.0];
        let receivers: Vec<[f64; 2]> = [1000.0, 2500.0, 4000.0, 5500.0]
            .iter()
            .flat_map(|&x| [[x, 475.0], [x, 1475.0]])
            .collect();
        let (times, rays) = shoot(plane, &s, 2, source, &receivers);
        for ((t, row), p) in times.iter().zip(&rays).zip(&receivers) {
            let want = gradient_time(v0, k, source, *p);
            let summed: f64 = row.iter().map(|&(n, l)| l * s[n as usize]).sum();
            assert_eq!(summed, *t);
            assert!((t - want).abs() < 2e-3 * want, "{p:?}: {t} against {want}");
        }
    }

    /// In a homogeneous medium a ray is the straight line, 0.03% long (it wavers about it, the
    /// traveltimes' gradient being bilinear within each cell).
    #[test]
    fn a_ray_through_a_homogeneous_medium_is_straight() {
        let plane = Plane {
            nx: 241,
            nz: 81,
            h: 25.0,
        };
        let homogeneous = vec![1.0 / 2000.0; plane.len()];
        let (times, rays) = shoot(plane, &homogeneous, 2, [500.0, 50.0], &[[4500.0, 1475.0]]);
        let length: f64 = rays[0].iter().map(|&(_, l)| l).sum();
        let straight = (4000.0f64.powi(2) + 1425.0f64.powi(2)).sqrt();
        assert!(
            (length - straight).abs() < 5e-4 * straight,
            "{length} {straight}"
        );
        assert!(
            (times[0] - straight / 2000.0).abs() < 5e-4 * times[0],
            "{}",
            times[0]
        );
    }

    /// The smoothing is its own transpose, as CGLS needs.
    #[test]
    fn the_smoothing_is_symmetric() {
        let plane = Plane {
            nx: 40,
            nz: 20,
            h: 25.0,
        };
        let free: Vec<bool> = (0..plane.len())
            .map(|n| n / plane.nx >= 4 && n % plane.nx >= 3)
            .collect();
        let s = Smoothing::new(plane, free, [100.0, 50.0]);
        let a: Vec<f64> = (0..plane.len())
            .map(|i| ((i * 37) % 11) as f64 - 5.0)
            .collect();
        let b: Vec<f64> = (0..plane.len())
            .map(|i| ((i * 13) % 7) as f64 - 3.0)
            .collect();
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        let (left, right) = (dot(&s.apply(&a), &b), dot(&a, &s.apply(&b)));
        assert!(
            (left - right).abs() < 1e-12 * left.abs().max(1.0),
            "{left} {right}"
        );
    }

    /// Times through a slow anomaly, inverted from a gradient start, bring the anomaly back
    /// and the times to within a few milliseconds.
    #[test]
    fn tomography_recovers_a_smooth_anomaly() {
        let plane = Plane {
            nx: 161,
            nz: 61,
            h: 25.0,
        };
        let start = gradient_model(plane, 1500.0, 0.8);
        let mut truth = start.clone();
        for iz in 0..plane.nz {
            for ix in 0..plane.nx {
                let (x, z) = (ix as f64 * plane.h - 2000.0, iz as f64 * plane.h - 700.0);
                let bump = (-(x * x + z * z) / (2.0 * 300.0f64.powi(2))).exp();
                truth[plane.at(ix, iz)] /= 1.0 - 0.15 * bump;
            }
        }
        let sources: Vec<[f64; 2]> = (0..5).map(|i| [250.0 + 875.0 * i as f64, 50.0]).collect();
        let receivers: Vec<[f64; 2]> = (0..64).map(|i| [100.0 + 60.0 * i as f64, 25.0]).collect();
        let observed: Vec<Vec<f64>> = sources
            .iter()
            .map(|&s| shoot(plane, &truth, 2, s, &receivers).0)
            .collect();
        let free: Vec<bool> = (0..plane.len()).map(|n| n / plane.nx >= 4).collect();
        let smoothing = Smoothing::new(plane, free, [150.0, 100.0]);
        let mut s = start.clone();
        let misfit = |s: &[f64]| {
            let mut sum = 0.0;
            let mut rows = Vec::new();
            let mut residuals = Vec::new();
            for (src, obs) in sources.iter().zip(&observed) {
                let (t, r) = shoot(plane, s, 2, *src, &receivers);
                for ((t, o), row) in t.iter().zip(obs).zip(r) {
                    sum += (o - t).powi(2);
                    residuals.push(o - t);
                    rows.push(row);
                }
            }
            ((sum / residuals.len() as f64).sqrt(), Rays(rows), residuals)
        };
        let (first, _, _) = misfit(&s);
        for _ in 0..4 {
            let (_, rays, residuals) = misfit(&s);
            let ds = step(&rays, &smoothing, &residuals, 0.0, 20);
            s.iter_mut().zip(&ds).for_each(|(s, d)| *s += d);
        }
        let (last, _, _) = misfit(&s);
        let error = |s: &[f64]| {
            s.iter()
                .zip(&truth)
                .map(|(s, t)| (1.0 / s - 1.0 / t).powi(2))
                .sum::<f64>()
                .sqrt()
        };
        println!(
            "rms {first:.2e} s -> {last:.2e} s; vp error {:.1} -> {:.1}",
            error(&start),
            error(&s)
        );
        assert!(last < 0.2 * first, "{first} -> {last}");
        // 2.0e-2 s to 1.5e-3 s; vp's error to 0.67 of the start's (a bump half a kilometre
        // across, under five shots).
        assert!(error(&s) < 0.8 * error(&start));
    }

    #[test]
    fn a_first_arrival_is_where_the_envelope_rises_and_peaks() {
        let interval = 0.002;
        let fft = Fft::at_least(2 * 2000);
        let trace: Vec<f32> = (0..2000)
            .map(|i| {
                let t = i as f64 * interval - 1.5;
                let a = (std::f64::consts::PI * 5.0 * t).powi(2);
                ((1.0 - 2.0 * a) * (-a).exp()) as f32
            })
            .collect();
        let delayed: Vec<f32> = std::iter::repeat_n(0.0, 50)
            .chain(trace.iter().copied())
            .take(2000)
            .collect();
        let pick =
            |t: &[f32], fraction: f64| first_arrival(&[t], interval, fraction, 100, 30.0, 10, &fft);
        let a = pick(&trace, 1e-2).unwrap();
        let b = pick(&delayed, 1e-2).unwrap();
        assert!(a.onset > 1.2 && a.onset < 1.5, "{a:?}");
        assert!((b.onset - a.onset - 0.1).abs() < 1e-6, "{a:?} {b:?}");
        assert!(
            (b.peak.unwrap() - a.peak.unwrap() - 0.1).abs() < 1e-6,
            "{a:?} {b:?}"
        );
        // The envelope of a Ricker peaks at its centre.
        assert!((a.peak.unwrap() - 1.5).abs() < 2e-3, "{a:?}");
        // A weaker arrival before a louder one: its onset at a level of the louder's moves
        // with its share (63 ms from 1 to 0.2), its peak hardly (2.7 ms). Not at all were
        // it not for the louder's Hilbert transform, whose tail falls only as 1/t²: 0.8 s
        // after the weaker, the louder moved its peak 9 ms.
        let pair = |share: f32| -> Vec<f32> {
            let loud: Vec<f32> = std::iter::repeat_n(0.0, 600)
                .chain(trace.iter().copied())
                .take(2000)
                .collect();
            trace
                .iter()
                .zip(&loud)
                .map(|(t, l)| share * t + 50.0 * l)
                .collect()
        };
        let (weak, weaker) = (
            pick(&pair(1.0), 1e-3).unwrap(),
            pick(&pair(0.2), 1e-3).unwrap(),
        );
        assert!(weaker.onset > weak.onset + 0.02, "{weak:?} {weaker:?}");
        assert!(
            (weaker.peak.unwrap() - weak.peak.unwrap()).abs() < 4e-3,
            "{weak:?} {weaker:?}"
        );
        // Noise in the quiet start raises the level the pick is made at.
        let mut noisy = trace.clone();
        noisy[10] = 0.005;
        let c = pick(&noisy, 1e-2).unwrap();
        assert!(c.onset > a.onset + 0.02 && c.onset < 1.5, "{a:?} {c:?}");
        // An arrival still rising as the record ends has an onset and no peak.
        let rising: Vec<f32> = (0..2000)
            .map(|i| {
                let t = i as f64 * interval - 4.2;
                let a = (std::f64::consts::PI * 5.0 * t).powi(2);
                ((1.0 - 2.0 * a) * (-a).exp()) as f32
            })
            .collect();
        let d = pick(&rising, 1e-2).unwrap();
        assert!(d.onset > 3.5 && d.peak.is_none(), "{d:?}");
        // A level above the largest picks nothing.
        assert_eq!(
            first_arrival(&[&trace], interval, 1.5, 100, 0.0, 10, &fft),
            None
        );
    }
}
