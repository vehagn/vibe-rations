//! Other parameters of an isotropic elastic medium than vp, vs and ρ, and the change of
//! variables to them: impedances (Ip = ρ vp, Is = ρ vs, ρ) and the Lamé parameters
//! (λ = ρ (vp² - 2 vs²), μ = ρ vs², ρ).
//!
//! What a node's medium is doesn't depend on the parameters it is described by, but what a
//! change of one of them leaves alone does: ρ changed in (vp, vs, ρ) keeps the speeds, in
//! (Ip, Is, ρ) the impedances, in (λ, μ, ρ) the moduli. So a Hessian's coupling between ρ and
//! the rest, which is what decides whether data tell density apart, depends on the
//! parametrisation (Tarantola 1986; Operto et al. 2013), and so does what an inversion that
//! holds some of them fixed can reach. This module gives a family's values at a node, the
//! speeds they make, and the first and second derivatives of the speeds with respect to
//! them, so that blocks and gradients in (vp, vs, ρ) carry over node by node:
//!
//!   ∂χ/∂q_j = Σ_i ∂χ/∂v_i ∂v_i/∂q_j,
//!   ∂²χ/∂q_j∂q_k = Σ_il ∂v_i/∂q_j ∂²χ/∂v_i∂v_l ∂v_l/∂q_k + Σ_i ∂χ/∂v_i ∂²v_i/∂q_j∂q_k,
//!
//! the second term nothing for Gauss–Newton's Hessian, which has no residual in it.
//!
//! In a fluid vs, Is and μ are 0 and stay so: their derivatives there are taken as 0, as
//! nothing may change them.

/// Three parameters that describe an isotropic elastic medium, ρ the third in each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// vp, vs, ρ: what a model holds.
    Velocities,
    /// Ip = ρ vp, Is = ρ vs, ρ.
    Impedances,
    /// λ = ρ (vp² - 2 vs²), μ = ρ vs², ρ.
    Lame,
}

impl Family {
    pub const ALL: [Family; 3] = [Family::Velocities, Family::Impedances, Family::Lame];

    /// The family's name, as a file or a key says it.
    pub fn name(self) -> &'static str {
        match self {
            Family::Velocities => "velocities",
            Family::Impedances => "impedances",
            Family::Lame => "lame",
        }
    }

    /// The parameters' names, as the configuration's `parameters` and `Parameter` say them.
    pub fn parameters(self) -> [&'static str; 3] {
        match self {
            Family::Velocities => ["vp", "vs", "rho"],
            Family::Impedances => ["ip", "is", "rho"],
            Family::Lame => ["lambda", "mu", "rho"],
        }
    }

    /// The family's values for a node's vp, vs and ρ.
    pub fn of(self, [vp, vs, rho]: [f64; 3]) -> [f64; 3] {
        match self {
            Family::Velocities => [vp, vs, rho],
            Family::Impedances => [rho * vp, rho * vs, rho],
            Family::Lame => [rho * (vp * vp - 2.0 * vs * vs), rho * vs * vs, rho],
        }
    }

    /// The vp, vs and ρ the family's values `q` make.
    pub fn velocities(self, q: [f64; 3]) -> [f64; 3] {
        let [a, b, rho] = q;
        match self {
            Family::Velocities => q,
            Family::Impedances => [a / rho, b / rho, rho],
            Family::Lame => [((a + 2.0 * b) / rho).sqrt(), (b / rho).sqrt(), rho],
        }
    }

    /// ∂v_i/∂q_j at `q`, v = (vp, vs, ρ): row i, column j.
    pub fn jacobian(self, q: [f64; 3]) -> [[f64; 3]; 3] {
        let [vp, vs, rho] = self.velocities(q);
        // 1/vs where vs is 0 is taken as 0: vs can't change in a fluid.
        let shear = |x: f64| if vs > 0.0 { x } else { 0.0 };
        match self {
            Family::Velocities => [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            Family::Impedances => [
                [1.0 / rho, 0.0, -vp / rho],
                [0.0, 1.0 / rho, -vs / rho],
                [0.0, 0.0, 1.0],
            ],
            Family::Lame => [
                [1.0 / (2.0 * rho * vp), 1.0 / (rho * vp), -vp / (2.0 * rho)],
                [0.0, shear(1.0 / (2.0 * rho * vs)), -vs / (2.0 * rho)],
                [0.0, 0.0, 1.0],
            ],
        }
    }

    /// ∂²v_i/∂q_j∂q_k at `q`: [i][j][k], symmetric in j and k.
    pub fn curvature(self, q: [f64; 3]) -> [[[f64; 3]; 3]; 3] {
        let [vp, vs, rho] = self.velocities(q);
        let mut c = [[[0.0; 3]; 3]; 3];
        let mut set = |i: usize, j: usize, k: usize, v: f64| {
            c[i][j][k] = v;
            c[i][k][j] = v;
        };
        match self {
            Family::Velocities => {}
            Family::Impedances => {
                // vp = Ip/ρ, vs = Is/ρ.
                for (i, v) in [(0, vp), (1, vs)] {
                    set(i, i, 2, -1.0 / (rho * rho));
                    set(i, 2, 2, 2.0 * v / (rho * rho));
                }
            }
            Family::Lame => {
                // f = √(A/ρ): ∂²f/∂A² = -1/(4ρ²f³), ∂²f/∂A∂ρ = -1/(4ρ²f), ∂²f/∂ρ² = 3f/(4ρ²),
                // A = λ + 2μ for vp and μ for vs.
                let r2 = rho * rho;
                set(0, 0, 0, -1.0 / (4.0 * r2 * vp.powi(3)));
                set(0, 0, 1, -2.0 / (4.0 * r2 * vp.powi(3)));
                set(0, 1, 1, -4.0 / (4.0 * r2 * vp.powi(3)));
                set(0, 0, 2, -1.0 / (4.0 * r2 * vp));
                set(0, 1, 2, -2.0 / (4.0 * r2 * vp));
                set(0, 2, 2, 3.0 * vp / (4.0 * r2));
                if vs > 0.0 {
                    set(1, 1, 1, -1.0 / (4.0 * r2 * vs.powi(3)));
                    set(1, 1, 2, -1.0 / (4.0 * r2 * vs));
                }
                set(1, 2, 2, 3.0 * vs / (4.0 * r2));
            }
        }
        c
    }

    /// For relative unknowns, the inversion's: x_i = v_i/v_i⁰ - 1 and y_j = q_j/q_j⁰ - 1 from
    /// the values `start` (vp, vs, ρ) at the start, dx_i/dy_j where the medium is `now`.
    /// A row or column of a value that is 0 at the start (vs, Is or μ in a fluid) is 0.
    pub fn relative_jacobian(self, start: [f64; 3], now: [f64; 3]) -> [[f64; 3]; 3] {
        let q0 = self.of(start);
        let j = self.jacobian(self.of(now));
        let mut out = [[0.0; 3]; 3];
        for i in 0..3 {
            for k in 0..3 {
                if start[i] != 0.0 {
                    out[i][k] = q0[k] / start[i] * j[i][k];
                }
            }
        }
        out
    }

    /// For relative unknowns, as [`Family::relative_jacobian`], d²x_i/dy_j dy_k.
    pub fn relative_curvature(self, start: [f64; 3], now: [f64; 3]) -> [[[f64; 3]; 3]; 3] {
        let q0 = self.of(start);
        let c = self.curvature(self.of(now));
        let mut out = [[[0.0; 3]; 3]; 3];
        for i in 0..3 {
            if start[i] == 0.0 {
                continue;
            }
            for j in 0..3 {
                for k in 0..3 {
                    out[i][j][k] = q0[j] * q0[k] / start[i] * c[i][j][k];
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A rock, a soft sediment (vp/vs 4), and water.
    const MEDIA: [[f64; 3]; 3] = [
        [3000.0, 1732.0, 2500.0],
        [1800.0, 450.0, 1900.0],
        [1500.0, 0.0, 1000.0],
    ];

    #[test]
    fn a_family_gives_back_the_speeds_it_was_made_from() {
        for f in Family::ALL {
            for m in MEDIA {
                let v = f.velocities(f.of(m));
                for i in 0..3 {
                    assert!((v[i] - m[i]).abs() <= 1e-12 * m[i].max(1.0), "{f:?} {m:?}");
                }
            }
        }
        assert_eq!(Family::Impedances.of(MEDIA[0]), [7.5e6, 4.33e6, 2500.0]);
    }

    /// The derivatives against central differences of the speeds, the second ones of the
    /// first, at a relative step of 1e-5 (4th-order extrapolated, so round-off sets the
    /// tolerance).
    #[test]
    fn the_derivatives_match_differences() {
        let h = 1e-4;
        let difference = |g: &dyn Fn(f64) -> f64, x: f64| {
            let d = |s: f64| (g(x + s) - g(x - s)) / (2.0 * s);
            let (a, b) = (d(h * x), d(0.5 * h * x));
            (4.0 * b - a) / 3.0
        };
        for f in Family::ALL {
            for m in MEDIA {
                let q = f.of(m);
                let jac = f.jacobian(q);
                let curv = f.curvature(q);
                for k in 0..3 {
                    // vs, Is and μ are 0 in water and can't change.
                    if q[k] == 0.0 {
                        continue;
                    }
                    let along = |t: f64| {
                        let mut p = q;
                        p[k] = t;
                        p
                    };
                    for i in 0..3 {
                        if m[i] == 0.0 {
                            continue;
                        }
                        let first = difference(&|t| f.velocities(along(t))[i], q[k]);
                        let scale = jac[i]
                            .iter()
                            .zip(q)
                            .map(|(j, q)| (j * q).abs())
                            .sum::<f64>();
                        assert!(
                            (first - jac[i][k]).abs() * q[k] <= 1e-8 * scale,
                            "{f:?} {m:?} ∂v{i}/∂q{k}: {first} against {}",
                            jac[i][k]
                        );
                        for j in 0..3 {
                            if q[j] == 0.0 {
                                continue;
                            }
                            let second = difference(&|t| f.jacobian(along(t))[i][j], q[k]);
                            assert!(
                                (second - curv[i][j][k]).abs() * q[j] * q[k] <= 1e-7 * scale,
                                "{f:?} {m:?} ∂²v{i}/∂q{j}∂q{k}: {second} against {}",
                                curv[i][j][k]
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn relative_derivatives_are_the_inversions_change_of_variables() {
        // At the start, impedances move vp with Ip alone and with ρ against it; the Lamé
        // parameters move vp by a = λ/(2ρvp²) and b = μ/(ρvp²), and ρ by -(a + b) = -1/2.
        let rock = MEDIA[0];
        let [vp, vs, _] = rock;
        let (a, b) = (
            (vp * vp - 2.0 * vs * vs) / (2.0 * vp * vp),
            vs * vs / (vp * vp),
        );
        for (f, expected) in [
            (
                Family::Impedances,
                [[1.0, 0.0, -1.0], [0.0, 1.0, -1.0], [0.0, 0.0, 1.0]],
            ),
            (
                Family::Lame,
                [[a, b, -0.5], [0.0, 0.5, -0.5], [0.0, 0.0, 1.0]],
            ),
        ] {
            let j = f.relative_jacobian(rock, rock);
            for i in 0..3 {
                for k in 0..3 {
                    assert!(
                        (j[i][k] - expected[i][k]).abs() < 1e-12,
                        "{f:?} {i}{k}: {j:?}"
                    );
                }
            }
        }
        // In water vs's row and Is's column are 0.
        let water = MEDIA[2];
        let j = Family::Impedances.relative_jacobian(water, water);
        assert_eq!(j[1], [0.0; 3]);
        assert_eq!(j.map(|r| r[1]), [0.0; 3]);
        // And the second derivatives match differences of the first in the unknowns, away
        // from the start.
        let start = MEDIA[1];
        let now = [2000.0, 400.0, 2100.0];
        for f in Family::ALL {
            let c = f.relative_curvature(start, now);
            let q0 = f.of(start);
            let y = |m: [f64; 3]| {
                let q = f.of(m);
                [0, 1, 2].map(|k| q[k] / q0[k] - 1.0)
            };
            let y_now = y(now);
            let h = 1e-5;
            for k in 0..3 {
                let at = |s: f64| {
                    let mut yy = y_now;
                    yy[k] += s;
                    let q = [0, 1, 2].map(|j| q0[j] * (1.0 + yy[j]));
                    f.relative_jacobian(start, f.velocities(q))
                };
                let (plus, minus) = (at(h), at(-h));
                for i in 0..3 {
                    for j in 0..3 {
                        let d = (plus[i][j] - minus[i][j]) / (2.0 * h);
                        assert!(
                            (d - c[i][j][k]).abs() <= 1e-6 * (1.0 + c[i][j][k].abs()),
                            "{f:?} d²x{i}/dy{j}dy{k}: {d} against {}",
                            c[i][j][k]
                        );
                    }
                }
            }
        }
    }
}
