//! What the Hessian posterior's tests share (`studies/hessian_posterior.rs` and the LOH.1
//! section's): a seeded normal draw, the smooth prior, the randomised Nyström approximation of
//! the prior-whitened Gauss–Newton Hessian, and the solves for the recovered model, with the
//! device the products run on. Kept out of `tests/common`, which the verification
//! experiments depend on whole.

#![allow(dead_code)]

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::time::Instant;

use rayon::prelude::*;
use serde_json::json;
use vibe_rations::inversion::Compute;
use vibe_rations::maths;

/// Blocks of products between the eigen-decompositions that judge whether to stop.
pub const EIGEN_EVERY: usize = 2;
/// Products a block: the approximation grows by a block at a time.
pub const BLOCK: usize = 32;
/// The shift's size against the largest product, for the Nyström approximation: above the
/// products' round-off (single-precision wavefields, asymmetric to about 10⁻⁶).
pub const SHIFT: f64 = 1e-6;
/// The resolution's solves' relative residual.
pub const RESOLVE_TOLERANCE: f64 = 1e-3;

/// Where the runs step: `POSTERIOR_DEVICE` = `cuda`, `opencl` or `host` (the GPU's kernels on
/// the CPU, to check the bits), else the CPU. Every device gives the CPU's bits.
pub fn compute() -> Compute {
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
        match std::env::var("POSTERIOR_DEVICE").as_deref() {
            Ok("cuda") => return Compute::Device(cuda),
            Ok("opencl") => return Compute::Device(opencl),
            Ok("host") => return Compute::Device(host),
            Ok(other) => panic!("POSTERIOR_DEVICE={other}: cuda, opencl or host"),
            Err(_) => {}
        }
    }
    Compute::Cpu
}

/// Runs `f`, whose parallel loops each take a product, on as many threads as products may
/// run at once: the whole pool on the CPU; on a device `POSTERIOR_STREAMS` (default 1), each
/// product opening its own context, since 32 at once would not fit on a card.
pub fn on_products<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    match compute() {
        Compute::Cpu => f(),
        #[cfg(unix)]
        Compute::Device(_) => {
            let streams = std::env::var("POSTERIOR_STREAMS")
                .ok()
                .and_then(|k| k.parse().ok())
                .unwrap_or(1);
            rayon::ThreadPoolBuilder::new()
                .num_threads(streams)
                .build()
                .unwrap()
                .install(f)
        }
    }
}

pub fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

pub fn norm(a: &[f64]) -> f64 {
    dot(a, a).sqrt()
}

pub fn axpy(alpha: f64, x: &[f64], y: &mut [f64]) {
    y.iter_mut().zip(x).for_each(|(y, x)| *y += alpha * x);
}

/// Standard normal numbers, the same on every machine: SplitMix64 and Box and Muller's
/// transform through `maths`.
pub struct Normal(pub u64);

impl Normal {
    pub fn uniform(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        ((z >> 11) as f64 + 0.5) / (1u64 << 53) as f64
    }

    pub fn sample(&mut self) -> f64 {
        let (u, v) = (self.uniform(), self.uniform());
        (-2.0 * maths::ln(u)).sqrt() * maths::cos(2.0 * std::f64::consts::PI * v)
    }
}

/// The prior's square root L = R S: a white field on the whole interior grid, each parameter
/// apart, smoothed by a Gaussian (separably, cut at 5σ, its squares summing to 1) and read at
/// the free nodes (R). So the prior is a stationary Gaussian field, its correlation
/// exp(−r²/4σ_s²), restricted to the free nodes, and diag(L Lᵀ), a node's variance over σ²,
/// is 1 wherever the grid's edges are 5σ_s away. Restricting the smoothing to the free nodes
/// instead, or cutting it at 3σ, left a floor of fine-scale directions in L ᵀG L (a cut's
/// side lobes) that no few hundred products could exhaust.
pub struct Prior {
    pub nx: usize,
    pub nz: usize,
    pub nodes: Vec<usize>,
    pub kernel: Vec<f64>,
    pub variance: Vec<f64>,
}

impl Prior {
    /// On an interior grid of nx × nz nodes, read at `nodes`.
    pub fn new(nx: usize, nz: usize, nodes: Vec<usize>, h: f64, smoothing: f64) -> Prior {
        let w = (5.0 * smoothing / h).round() as i64;
        let mut kernel: Vec<f64> = (-w..=w)
            .map(|d| maths::exp(-(d as f64 * h).powi(2) / (2.0 * smoothing * smoothing)))
            .collect();
        let scale = norm(&kernel);
        kernel.iter_mut().for_each(|k| *k /= scale);
        let mut prior = Prior {
            nx,
            nz,
            nodes,
            kernel,
            variance: Vec::new(),
        };
        let squares: Vec<f64> = prior.kernel.iter().map(|k| k * k).collect();
        let smoothed = prior.convolve(&vec![1.0; nx * nz], &squares);
        prior.variance = prior.nodes.iter().map(|&n| smoothed[n]).collect();
        prior
    }

    /// The whitened space's size: a value per interior node and parameter.
    pub fn len(&self) -> usize {
        3 * self.nx * self.nz
    }

    /// A field on the interior grid convolved with `kernel` along x and z, zero beyond it.
    pub fn convolve(&self, field: &[f64], kernel: &[f64]) -> Vec<f64> {
        let (nx, nz) = (self.nx, self.nz);
        let w = (kernel.len() / 2) as i64;
        // Along one axis: `count` values `step` apart from each line's start.
        let pass = |input: &[f64], step: usize, count: usize| -> Vec<f64> {
            let mut out = vec![0.0; nx * nz];
            for (node, out) in out.iter_mut().enumerate() {
                let at = (node / step) % count;
                let start = node - at * step;
                let mut sum = 0.0;
                for (i, k) in kernel.iter().enumerate() {
                    let j = at as i64 + i as i64 - w;
                    if (0..count as i64).contains(&j) {
                        sum += k * input[start + j as usize * step];
                    }
                }
                *out = sum;
            }
            out
        };
        pass(&pass(field, 1, nx), nx, nz)
    }

    /// L z: the unknowns for a white field z.
    pub fn apply(&self, z: &[f64]) -> Vec<f64> {
        let cells = self.nx * self.nz;
        assert_eq!(z.len(), 3 * cells);
        z.chunks(cells)
            .flat_map(|part| {
                let smooth = self.convolve(part, &self.kernel);
                self.nodes
                    .iter()
                    .map(move |&n| smooth[n])
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    /// Lᵀ x: the white field for unknowns x.
    pub fn transpose(&self, x: &[f64]) -> Vec<f64> {
        let (nn, cells) = (self.nodes.len(), self.nx * self.nz);
        assert_eq!(x.len(), 3 * nn);
        x.chunks(nn)
            .flat_map(|part| {
                let mut field = vec![0.0; cells];
                for (&n, &v) in self.nodes.iter().zip(part) {
                    field[n] = v;
                }
                self.convolve(&field, &self.kernel)
            })
            .collect()
    }
}

/// Orthonormalises `block` against `basis` (orthonormal) and itself: classical Gram–Schmidt
/// twice, each vector's coefficients summed in a fixed order.
pub fn orthonormalize(basis: &[Vec<f64>], block: &mut [Vec<f64>]) {
    for j in 0..block.len() {
        let (done, rest) = block.split_at_mut(j);
        let v = &mut rest[0];
        for _ in 0..2 {
            let others: Vec<&Vec<f64>> = basis.iter().chain(done.iter()).collect();
            let c: Vec<f64> = others.par_iter().map(|b| dot(b, v)).collect();
            for (b, c) in others.iter().zip(c) {
                axpy(-c, b, v);
            }
        }
        let n = norm(v);
        v.iter_mut().for_each(|x| *x /= n);
    }
}

/// The lower Cholesky factor of the symmetric k × k matrix `b` (row-major), if it is
/// positive definite.
pub fn cholesky(b: &[f64], k: usize) -> Option<Vec<f64>> {
    let mut l = vec![0.0f64; k * k];
    for j in 0..k {
        let d = b[j * k + j] - (0..j).map(|m| l[j * k + m].powi(2)).sum::<f64>();
        if d <= 0.0 || !d.is_finite() {
            return None;
        }
        let d = d.sqrt();
        l[j * k + j] = d;
        for i in j + 1..k {
            let s = b[i * k + j] - (0..j).map(|m| l[i * k + m] * l[j * k + m]).sum::<f64>();
            l[i * k + j] = s / d;
        }
    }
    Some(l)
}

/// The eigenvalues and eigenvectors (the columns of the row-major result) of the symmetric
/// k × k matrix `a`, by cyclic Jacobi rotations, largest first.
pub fn eigen(mut a: Vec<f64>, k: usize) -> (Vec<f64>, Vec<f64>) {
    let mut v = vec![0.0f64; k * k];
    for i in 0..k {
        v[i * k + i] = 1.0;
    }
    for _ in 0..60 {
        let diagonal: f64 = (0..k).map(|i| a[i * k + i].powi(2)).sum();
        let off: f64 = (0..k)
            .flat_map(|i| (0..k).filter(move |&j| j != i).map(move |j| (i, j)))
            .map(|(i, j)| a[i * k + j].powi(2))
            .sum();
        if off <= 1e-30 * diagonal {
            break;
        }
        for p in 0..k {
            for q in p + 1..k {
                let apq = a[p * k + q];
                if apq == 0.0 {
                    continue;
                }
                let theta = (a[q * k + q] - a[p * k + p]) / (2.0 * apq);
                let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for r in 0..k {
                    let (x, y) = (a[r * k + p], a[r * k + q]);
                    a[r * k + p] = c * x - s * y;
                    a[r * k + q] = s * x + c * y;
                }
                for r in 0..k {
                    let (x, y) = (a[p * k + r], a[q * k + r]);
                    a[p * k + r] = c * x - s * y;
                    a[q * k + r] = s * x + c * y;
                }
                for r in 0..k {
                    let (x, y) = (v[r * k + p], v[r * k + q]);
                    v[r * k + p] = c * x - s * y;
                    v[r * k + q] = s * x + c * y;
                }
            }
        }
    }
    let mut order: Vec<usize> = (0..k).collect();
    order.sort_by(|&i, &j| a[j * k + j].total_cmp(&a[i * k + i]));
    let values = order.iter().map(|&i| a[i * k + i]).collect();
    let mut vectors = vec![0.0; k * k];
    for (to, &from) in order.iter().enumerate() {
        for r in 0..k {
            vectors[r * k + to] = v[r * k + from];
        }
    }
    (values, vectors)
}

/// A symmetric positive semi-definite matrix's leading eigenpairs: A ≈ U diag(μ) Uᵀ.
pub struct LowRank {
    pub values: Vec<f64>,
    pub vectors: Vec<Vec<f64>>,
    pub shift: f64,
}

impl LowRank {
    /// ωᵀ(A − Â)ω for each held-out ω (orthonormal, with A ω = y).
    pub fn left_out(&self, omega: &[Vec<f64>], y: &[Vec<f64>]) -> Vec<f64> {
        omega
            .par_iter()
            .zip(y)
            .map(|(w, y)| {
                let caught: f64 = self
                    .values
                    .iter()
                    .zip(&self.vectors)
                    .map(|(m, u)| m * dot(u, w).powi(2))
                    .sum();
                dot(w, y) - caught
            })
            .collect()
    }
}

/// The Nyström approximation A ≈ Y (Ωᵀ Y)⁺ Yᵀ from A's products Y with the orthonormal Ω,
/// in Tropp et al.'s (2017, Algorithm 3) stable form: shifted by ν, factored, and the shift
/// taken off the eigenvalues.
pub fn nystrom(omega: &[Vec<f64>], y: &[Vec<f64>]) -> LowRank {
    let (k, n) = (omega.len(), omega[0].len());
    let largest = y.iter().map(|c| norm(c)).fold(0.0, f64::max);
    let mut shift = SHIFT * largest;
    loop {
        let yv: Vec<Vec<f64>> = y
            .par_iter()
            .zip(omega)
            .map(|(y, w)| y.iter().zip(w).map(|(y, w)| y + shift * w).collect())
            .collect();
        let rows: Vec<Vec<f64>> = (0..k)
            .into_par_iter()
            .map(|i| (0..k).map(|j| dot(&omega[i], &yv[j])).collect())
            .collect();
        let mut b = vec![0.0; k * k];
        for i in 0..k {
            for j in 0..k {
                b[i * k + j] = 0.5 * (rows[i][j] + rows[j][i]);
            }
        }
        let Some(l) = cholesky(&b, k) else {
            shift *= 10.0;
            continue;
        };
        // F = Y_ν L⁻ᵀ, a row at a time (L fᵀ = y), kept by columns.
        let f_rows: Vec<Vec<f64>> = (0..n)
            .into_par_iter()
            .map(|r| {
                let mut f = vec![0.0; k];
                for i in 0..k {
                    let s = yv[i][r] - (0..i).map(|m| l[i * k + m] * f[m]).sum::<f64>();
                    f[i] = s / l[i * k + i];
                }
                f
            })
            .collect();
        let f: Vec<Vec<f64>> = (0..k)
            .into_par_iter()
            .map(|i| f_rows.iter().map(|row| row[i]).collect())
            .collect();
        drop(f_rows);
        let gram: Vec<Vec<f64>> = (0..k)
            .into_par_iter()
            .map(|i| (0..k).map(|j| dot(&f[i], &f[j])).collect())
            .collect();
        let (squares, v) = eigen(gram.concat(), k);
        let kept: Vec<usize> = (0..k).filter(|&i| squares[i] > shift).collect();
        let vectors: Vec<Vec<f64>> = kept
            .par_iter()
            .map(|&i| {
                let mut u = vec![0.0; n];
                for (j, column) in f.iter().enumerate() {
                    axpy(v[j * k + i], column, &mut u);
                }
                let s = squares[i].sqrt();
                u.iter_mut().for_each(|x| *x /= s);
                u
            })
            .collect();
        return LowRank {
            values: kept.iter().map(|&i| squares[i] - shift).collect(),
            vectors,
            shift,
        };
    }
}

/// Solves (σ²c A + I) y = σ²c g, A's products from `product`, by conjugate gradients
/// preconditioned with the approximation's inverse, (σ²c Â + I)⁻¹ = I − U D Uᵀ, from its
/// solution: y, the products taken, and the relative residual reached.
pub fn resolve(
    product: &(dyn Fn(&[f64]) -> Vec<f64> + Sync),
    low: &LowRank,
    g: &[f64],
    sc: f64,
    most: usize,
) -> (Vec<f64>, usize, f64) {
    let d: Vec<f64> = low.values.iter().map(|m| sc * m / (1.0 + sc * m)).collect();
    let precondition = |r: &[f64]| -> Vec<f64> {
        let mut z = r.to_vec();
        for (d, u) in d.iter().zip(&low.vectors) {
            axpy(-d * dot(u, r), u, &mut z);
        }
        z
    };
    let operator = |v: &[f64]| -> Vec<f64> {
        let mut out = product(v);
        out.iter_mut().zip(v).for_each(|(o, v)| *o = sc * *o + v);
        out
    };
    let b: Vec<f64> = g.iter().map(|g| sc * g).collect();
    let scale = norm(&b);
    let mut y = precondition(&b);
    let mut r: Vec<f64> = b.iter().zip(operator(&y)).map(|(b, a)| b - a).collect();
    let mut z = precondition(&r);
    let mut p = z.clone();
    let mut rz = dot(&r, &z);
    let mut products = 1;
    while norm(&r) > RESOLVE_TOLERANCE * scale && products < most {
        let q = operator(&p);
        products += 1;
        let alpha = rz / dot(&p, &q);
        axpy(alpha, &p, &mut y);
        axpy(-alpha, &q, &mut r);
        z = precondition(&r);
        let next = dot(&r, &z);
        let beta = next / rz;
        rz = next;
        p = z.iter().zip(&p).map(|(z, p)| z + beta * p).collect();
    }
    let residual = norm(&r) / scale;
    (y, products, residual)
}

/// The approximation `approximate` reached: its eigenpairs less the last half-block's, the
/// products taken, and the trace the last held-out block found left out.
pub struct Approximation {
    pub low: LowRank,
    pub rank: usize,
    pub kept: usize,
    pub left_out: Option<f64>,
    pub seconds: f64,
}

/// The randomised Nyström approximation of the operator `product` on `n` unknowns, a block of
/// products at a time from a seeded draw, until what it leaves out, times `stop`, is under one
/// degree of freedom or another block would pass `cap`; each block's progress written to `log`.
pub fn approximate(
    product: &(dyn Fn(&[f64]) -> Vec<f64> + Sync),
    n: usize,
    seed: u64,
    stop: f64,
    cap: usize,
    log: &Path,
) -> Approximation {
    // The low-rank approximation, a block at a time.
    let products_clock = Instant::now();
    let mut normal = Normal(seed);
    let (mut omega, mut y): (Vec<Vec<f64>>, Vec<Vec<f64>>) = (Vec::new(), Vec::new());
    let mut low: Option<LowRank> = None;
    let mut last_left_out = None;
    let mut log = File::create(log).unwrap();
    while omega.len() < cap {
        let mut block: Vec<Vec<f64>> = (0..BLOCK)
            .map(|_| (0..n).map(|_| normal.sample()).collect())
            .collect();
        orthonormalize(&omega, &mut block);
        let products: Vec<Vec<f64>> =
            on_products(|| block.par_iter().map(|w| product(w)).collect());
        // Held out against the last approximation, which may lag a few blocks: the trace it
        // leaves out errs large.
        let left_out = low.as_ref().map(|l| {
            let each = l.left_out(&block, &products);
            (n - omega.len()) as f64 * each.iter().sum::<f64>() / each.len() as f64
        });
        last_left_out = left_out.or(last_left_out);
        omega.extend(block);
        y.extend(products);
        let done = left_out.is_some_and(|t| t * stop < 1.0) || omega.len() + BLOCK > cap;
        if done || (omega.len() / BLOCK).is_multiple_of(EIGEN_EVERY) {
            low = Some(nystrom(&omega, &y));
        }
        let l = low.as_ref();
        let line = json!({
            "rank": omega.len(),
            "seconds": products_clock.elapsed().as_secs_f64(),
            "left_out_trace": left_out,
            "left_out_dof": left_out.map(|t| t * stop),
            "approximation_rank": l.map(|l| l.values.len()),
            "largest": l.and_then(|l| l.values.first()),
            "smallest": l.and_then(|l| l.values.last()),
            "shift": l.map(|l| l.shift),
        });
        writeln!(log, "{line}").unwrap();
        println!("{line}");
        if done {
            break;
        }
    }
    let mut low = low.unwrap();
    let rank = omega.len();
    // A randomised approximation's last eigenpairs are its least accurate: half a block's go.
    let kept = low.values.len().min(rank - BLOCK / 2);
    low.values.truncate(kept);
    low.vectors.truncate(kept);
    Approximation {
        low,
        rank,
        kept,
        left_out: last_left_out,
        seconds: products_clock.elapsed().as_secs_f64(),
    }
}
