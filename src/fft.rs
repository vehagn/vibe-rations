//! A radix-2 fast Fourier transform, and what the misfits build on it: the Hilbert transform
//! and linear correlations and convolutions of real traces.
//!
//! Small and plain rather than fast: the misfits that use it transform each trace a few times
//! per evaluation, which costs little next to the runs that made the traces. Its twiddle
//! factors come from [`crate::maths`], so a trace transforms to the same bits on every
//! machine, as the rest of a misfit does.

use crate::maths;

/// The transform of one length, a power of two, with its twiddle factors.
#[derive(Clone, Debug)]
pub struct Fft {
    n: usize,
    /// e^(-2πik/n) for k < n/2, as (re, im).
    twiddles: Vec<(f64, f64)>,
}

impl Fft {
    /// A transform of `n` points, `n` a power of two of at least 2.
    pub fn new(n: usize) -> Self {
        assert!(
            n >= 2 && n.is_power_of_two(),
            "{n} points: a power of two of at least 2"
        );
        let twiddles = (0..n / 2)
            .map(|k| {
                let (sin, cos) = maths::sin_cos(-2.0 * std::f64::consts::PI * k as f64 / n as f64);
                (cos, sin)
            })
            .collect();
        Self { n, twiddles }
    }

    /// A transform at least `n` points long.
    pub fn at_least(n: usize) -> Self {
        Self::new(n.max(2).next_power_of_two())
    }

    pub fn len(&self) -> usize {
        self.n
    }

    pub fn is_empty(&self) -> bool {
        false
    }

    /// X[k] = Σ x[j] e^(-2πijk/n), in place.
    pub fn forward(&self, x: &mut [(f64, f64)]) {
        self.transform(x, false);
    }

    /// x[j] = (1/n) Σ X[k] e^(2πijk/n), in place: the forward transform undone.
    pub fn inverse(&self, x: &mut [(f64, f64)]) {
        self.transform(x, true);
        let s = 1.0 / self.n as f64;
        x.iter_mut().for_each(|v| {
            v.0 *= s;
            v.1 *= s;
        });
    }

    fn transform(&self, x: &mut [(f64, f64)], inverse: bool) {
        let n = self.n;
        assert_eq!(x.len(), n, "{} values for a {n}-point transform", x.len());
        // Bit-reversed order, then butterflies of doubling span.
        let bits = n.trailing_zeros();
        for i in 0..n {
            let j = i.reverse_bits() >> (usize::BITS - bits);
            if j > i {
                x.swap(i, j);
            }
        }
        let mut span = 1;
        while span < n {
            let stride = n / (2 * span);
            for start in (0..n).step_by(2 * span) {
                for k in 0..span {
                    let (wr, wi) = self.twiddles[k * stride];
                    let wi = if inverse { -wi } else { wi };
                    let (ar, ai) = x[start + k];
                    let (br, bi) = x[start + k + span];
                    let (tr, ti) = (br * wr - bi * wi, br * wi + bi * wr);
                    x[start + k] = (ar + tr, ai + ti);
                    x[start + k + span] = (ar - tr, ai - ti);
                }
            }
            span *= 2;
        }
    }

    /// The transform of a real signal, zero-padded to the transform's length.
    pub fn of_real(&self, x: &[f64]) -> Vec<(f64, f64)> {
        assert!(
            x.len() <= self.n,
            "{} values for {} points",
            x.len(),
            self.n
        );
        let mut z = vec![(0.0, 0.0); self.n];
        z.iter_mut().zip(x).for_each(|(z, &v)| z.0 = v);
        self.forward(&mut z);
        z
    }

    /// The Hilbert transform of `x`, zero-padded to the transform's length (which must be at
    /// least `x.len()`, and twice it to keep the wrap-around small): every positive frequency
    /// turned by -90°, every negative one by +90°, and the zero and Nyquist frequencies
    /// removed. It is a real antisymmetric operator, Hᵀ = -H, so the derivative of anything
    /// through it is the same transform negated.
    pub fn hilbert(&self, x: &[f64]) -> Vec<f64> {
        let n = self.n;
        let mut z = self.of_real(x);
        z[0] = (0.0, 0.0);
        z[n / 2] = (0.0, 0.0);
        for (k, v) in z.iter_mut().enumerate().skip(1) {
            // -i for positive frequencies, +i for negative ones.
            *v = if k < n / 2 { (v.1, -v.0) } else { (-v.1, v.0) };
        }
        self.inverse(&mut z);
        z.iter().take(x.len()).map(|v| v.0).collect()
    }

    /// The linear correlation c[k] = Σ_j a[j + k] b[j] for lags k from `-before` to `after`,
    /// a and b zero outside their samples. The transform must be long enough that nothing
    /// wraps round: at least `a.len() + before` and `b.len() + after` points.
    pub fn correlate(&self, a: &[f64], b: &[f64], before: usize, after: usize) -> Vec<f64> {
        let n = self.n;
        assert!(
            a.len() + before <= n && b.len() + after <= n,
            "a {n}-point transform is too short for these correlations"
        );
        let fa = self.of_real(a);
        let fb = self.of_real(b);
        let mut z: Vec<(f64, f64)> = fa
            .iter()
            .zip(&fb)
            .map(|(&(ar, ai), &(br, bi))| (ar * br + ai * bi, ai * br - ar * bi))
            .collect();
        self.inverse(&mut z);
        (0..before + after + 1)
            .map(|i| {
                let k = i as isize - before as isize;
                z[k.rem_euclid(n as isize) as usize].0
            })
            .collect()
    }

    /// The full linear convolution of a and b, `a.len() + b.len() - 1` values, which must not
    /// pass the transform's length.
    pub fn convolve(&self, a: &[f64], b: &[f64]) -> Vec<f64> {
        let len = a.len() + b.len() - 1;
        assert!(
            len <= self.n,
            "a {}-point transform is too short for a convolution of {len}",
            self.n
        );
        let fa = self.of_real(a);
        let fb = self.of_real(b);
        let mut z: Vec<(f64, f64)> = fa
            .iter()
            .zip(&fb)
            .map(|(&(ar, ai), &(br, bi))| (ar * br - ai * bi, ar * bi + ai * br))
            .collect();
        self.inverse(&mut z);
        z.iter().take(len).map(|v| v.0).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn signal(n: usize, seed: usize) -> Vec<f64> {
        (0..n)
            .map(|i| ((i * 7919 + seed * 104729) % 113) as f64 / 56.0 - 1.0)
            .collect()
    }

    #[test]
    fn matches_the_sum_it_stands_for() {
        let n = 64;
        let fft = Fft::new(n);
        let x: Vec<(f64, f64)> = signal(n, 1).into_iter().zip(signal(n, 2)).collect();
        let mut z = x.clone();
        fft.forward(&mut z);
        for (k, &(zr, zi)) in z.iter().enumerate() {
            let (mut re, mut im) = (0.0, 0.0);
            for (j, &(xr, xi)) in x.iter().enumerate() {
                let a = -2.0 * PI * (j * k) as f64 / n as f64;
                re += xr * a.cos() - xi * a.sin();
                im += xr * a.sin() + xi * a.cos();
            }
            assert!((re - zr).abs() < 1e-11 && (im - zi).abs() < 1e-11, "{k}");
        }
        fft.inverse(&mut z);
        for (a, b) in z.iter().zip(&x) {
            assert!((a.0 - b.0).abs() < 1e-13 && (a.1 - b.1).abs() < 1e-13);
        }
    }

    #[test]
    fn turns_a_cosine_into_a_sine() {
        // A cosine with a whole number of periods in the padded length.
        let n = 256;
        let fft = Fft::new(n);
        let x: Vec<f64> = (0..n)
            .map(|i| (2.0 * PI * 5.0 * i as f64 / n as f64).cos())
            .collect();
        let h = fft.hilbert(&x);
        for (i, v) in h.iter().enumerate() {
            let expect = (2.0 * PI * 5.0 * i as f64 / n as f64).sin();
            assert!((v - expect).abs() < 1e-12, "{i}: {v} vs {expect}");
        }
    }

    #[test]
    fn the_hilbert_transform_is_antisymmetric() {
        let fft = Fft::new(512);
        let (x, y) = (signal(200, 3), signal(200, 4));
        let hx = fft.hilbert(&x);
        let hy = fft.hilbert(&y);
        let a: f64 = hx.iter().zip(&y).map(|(a, b)| a * b).sum();
        let b: f64 = x.iter().zip(&hy).map(|(a, b)| a * b).sum();
        assert!((a + b).abs() < 1e-12 * a.abs().max(1.0), "{a} {b}");
    }

    #[test]
    fn correlates_and_convolves_as_the_sums() {
        let fft = Fft::new(256);
        let (a, b) = (signal(90, 5), signal(70, 6));
        let c = fft.correlate(&a, &b, 30, 40);
        for (i, &v) in c.iter().enumerate() {
            let k = i as isize - 30;
            let sum: f64 = (0..b.len() as isize)
                .filter(|j| (0..a.len() as isize).contains(&(j + k)))
                .map(|j| a[(j + k) as usize] * b[j as usize])
                .sum();
            assert!((v - sum).abs() < 1e-12, "lag {k}: {v} vs {sum}");
        }
        let v = fft.convolve(&a, &b);
        assert_eq!(v.len(), 159);
        for (n, &got) in v.iter().enumerate() {
            let sum: f64 = (0..a.len())
                .filter(|&i| n >= i && n - i < b.len())
                .map(|i| a[i] * b[n - i])
                .sum();
            assert!((got - sum).abs() < 1e-12, "{n}: {got} vs {sum}");
        }
    }
}
