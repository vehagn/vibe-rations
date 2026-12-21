//! The quality factors against Born's solution: `cargo test --release --test
//! analytic_inversion attenuating::quality:: -- --ignored --nocapture --test-threads 1`, which
//! is the report's experiment `attenuation/born-quality`.
//!
//! The survey, the medium and the sums over frequency are `super`'s: a full space with Qp =
//! 40 and Qs = 25. Here the speeds are held and the unknowns are the changes of 1/Qp and of
//! 1/Qs on the coarse lattice. A node's 1/Q changes the complex moduli λ(ω) and μ(ω) there,
//! and the scatterer's moment follows from them as it does for a speed's change. What a unit
//! of 1/Qp or of 1/Qs does to the moduli is taken by central differences of the medium's own
//! complex moduli (`common::attenuating::Medium`, in double precision), with none of the
//! chain rule the solver's gradient goes through (`Mechanisms::loss_sensitivity`: the
//! unrelaxed moduli stiffen with the loss, since the model's speeds are those at the
//! reference frequency, and the bulk modulus's own 1/Q takes both), which a check sets them
//! against.
//!
//! The truth raises 1/Qp by 0.008 and 1/Qs by 0.012 at the peak of the elastic study's
//! Gaussian (Qp from 40 to 30, Qs from 25 to 19), which keeps the bulk modulus's own 1/Q
//! above zero at the truth and at its mirror image, where a second run splits what is
//! linear in the change from what isn't.
//!
//! - `sensitivity_and_one_step`: how large Born's data for 1/Qp and 1/Qs are beside those
//!   for vs, and how alike; Born's data for the truth against the solver's; the solver's
//!   gradient for 1/Qp and 1/Qs against Jᵀδd; the Gauss–Newton solutions for both at once,
//!   by damping.
//! - `iterations_against_one_step`: the inversion for Qp and Qs as it runs (every node
//!   free, preconditioned), each iteration against the truth and the Gauss–Newton solution.
//! - `products_against_born`: the solver's Gauss–Newton products with the quality factors
//!   the unknowns against JᵀJ.
//!
//! This file lies outside `studies/analytic_inversion/`, so that a change to it leaves the
//! experiments which depend on that directory current.

use std::time::Instant;

use rayon::prelude::*;

use super::super::common::*;
use super::super::{
    DAMPING, ITERATIONS, Jacobian, K, PML, Record, Survey, apply, box_nodes, cosine, dot, flatten,
    hats, nodal, norm2, pc, relative, score, transpose_apply, truth_coefficients,
};
use super::{BAND, Complex, F0, Mechanisms, QP, QS, Space, Twin, closed, jacobian, twin};
use vibe_rations::config::Parameter;
use vibe_rations::inversion::{Compute, Inversion};
use vibe_rations::model::Model;

/// The truth's change of 1/Qp and of 1/Qs at the Gaussian's peak.
const PEAK: [f64; 2] = [0.008, 0.012];
const NAMES: [&str; 2] = ["qp", "qs"];

/// The start's medium as runs with the time step `dt` step it, and what a node's 1/Qp
/// (`which` 0) or 1/Qs (1) does to its moduli with the speeds and the other held: central
/// differences of the medium's own complex moduli, ρα² − 2ρβ² and ρβ², over a change of 1e-6
/// either way.
fn losing(
    mechanisms: &Mechanisms,
    dt: f64,
    which: usize,
) -> impl Fn(f64) -> ([Complex; 2], [Complex; 2]) {
    const STEP: f64 = 1e-6;
    let at = |change: f64| {
        let mut loss = [1.0 / QP, 1.0 / QS];
        loss[which] += change;
        closed::Medium::new(mechanisms.clone(), dt, [VP, VS, RHO], loss.map(|s| 1.0 / s))
    };
    let (start, up, down) = (at(0.0), at(STEP), at(-STEP));
    move |f| {
        let moduli = |m: &closed::Medium| m.speeds(f).map(|c| (c * c).scale(RHO));
        let (above, below) = (moduli(&up), moduli(&down));
        let [dm, dmu] = [0, 1].map(|i| (above[i] - below[i]).scale(0.5 / STEP));
        (start.speeds(f), [dm - dmu.scale(2.0), dmu])
    }
}

/// The survey's medium with a node's change that of 1/Qp (`which` 0) or 1/Qs (1).
fn space_of(twin: &Twin, which: usize) -> Space {
    let end = *twin.lossy.times.last().unwrap();
    Space::new(end, losing(&twin.mechanisms, twin.dt, which))
}

/// The truth's coefficients on the hats: the changes of 1/Qp and of 1/Qs.
fn truth() -> [Vec<f64>; 2] {
    PEAK.map(truth_coefficients)
}

/// The start with 1/Qp and 1/Qs changed by `sign` times the hats' coefficients `c`.
fn model_of(s: &Survey, c: [&[f64]; 2], sign: f64) -> Model {
    let mut m = s.start.clone();
    let loss = m.loss.as_mut().expect("a model that attenuates");
    let [of_p, of_s] = c.map(nodal);
    for (q, b) in box_nodes().into_iter().enumerate() {
        let n = s.node(b);
        loss.p[n] = (loss.p[n] as f64 + sign * of_p[q]) as f32;
        loss.s[n] = (loss.s[n] as f64 + sign * of_s[q]) as f32;
    }
    m
}

/// Whether `m` lies within what an inversion from the start would allow by default: each
/// 1/Q between nothing and twice the start's, and the bulk modulus's own at or above zero.
/// Beyond that a solution isn't a medium the survey's time step is sure to hold.
fn within_bounds(m: &Model) -> bool {
    let loss = m.loss.as_ref().expect("a model that attenuates");
    (0..loss.p.len()).all(|n| {
        let (p, s) = (loss.p[n] as f64, loss.s[n] as f64);
        let share = 4.0 / 3.0 * (m.vs[n] as f64 / m.vp[n] as f64).powi(2);
        (0.0..=2.0 / QP).contains(&p) && (0.0..=2.0 / QS).contains(&s) && p >= share * s
    })
}

/// The Jacobians for the hats' changes of 1/Qp and of 1/Qs, with Jᵀ`data` at the box's nodes
/// where given.
fn jacobians(twin: &Twin, data: Option<&[f64]>) -> [Jacobian; 2] {
    [0, 1].map(|which| jacobian(&twin.lossy, &space_of(twin, which), data))
}

/// A hat's column of a Jacobian.
fn column(j: &Jacobian, k: usize) -> &[f64] {
    &j.grid[k * j.rows..(k + 1) * j.rows]
}

/// JᵀJ for the 2K unknowns, 1/Qp's hats and then 1/Qs's: its eigenvalues, largest first, and
/// eigenvectors, by cyclic Jacobi rotations in f64, as `super::super::normal_eigen` takes
/// one parameter's.
struct Normal {
    values: Vec<f64>,
    vectors: Vec<Vec<f64>>,
}

impl Normal {
    fn of(j: &[Jacobian; 2]) -> Self {
        let n = 2 * K;
        let of = |c: usize| column(&j[c / K], c % K);
        let mut a: Vec<f64> = (0..n * n)
            .into_par_iter()
            .map(|e| dot(of(e / n), of(e % n)))
            .collect();
        let original = a.clone();
        let mut v = vec![0.0; n * n];
        (0..n).for_each(|i| v[i * n + i] = 1.0);
        let scale: f64 = a.iter().map(|x| x * x).sum::<f64>();
        for _ in 0..100 {
            let off: f64 = (0..n)
                .flat_map(|p| (0..n).filter(move |&q| q != p).map(move |q| (p, q)))
                .map(|(p, q)| a[p * n + q].powi(2))
                .sum();
            if off < 1e-30 * scale {
                break;
            }
            for p in 0..n {
                for q in p + 1..n {
                    let apq = a[p * n + q];
                    if apq == 0.0 {
                        continue;
                    }
                    let theta = (a[q * n + q] - a[p * n + p]) / (2.0 * apq);
                    let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
                    let c = 1.0 / (t * t + 1.0).sqrt();
                    let s = t * c;
                    for k in 0..n {
                        let (kp, kq) = (a[k * n + p], a[k * n + q]);
                        a[k * n + p] = c * kp - s * kq;
                        a[k * n + q] = s * kp + c * kq;
                    }
                    for k in 0..n {
                        let (pk, qk) = (a[p * n + k], a[q * n + k]);
                        a[p * n + k] = c * pk - s * qk;
                        a[q * n + k] = s * pk + c * qk;
                    }
                    for k in 0..n {
                        let (kp, kq) = (v[k * n + p], v[k * n + q]);
                        v[k * n + p] = c * kp - s * kq;
                        v[k * n + q] = s * kp + c * kq;
                    }
                }
            }
        }
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&x, &y| a[y * n + y].total_cmp(&a[x * n + x]));
        let values: Vec<f64> = order.iter().map(|&i| a[i * n + i]).collect();
        let vectors: Vec<Vec<f64>> = order
            .iter()
            .map(|&i| (0..n).map(|k| v[k * n + i]).collect())
            .collect();
        // A v = λ v, to the rotations' round-off.
        let worst = values
            .iter()
            .zip(&vectors)
            .map(|(&l, x)| {
                (0..n)
                    .map(|p| (dot(&original[p * n..(p + 1) * n], x) - l * x[p]).abs())
                    .fold(0.0, f64::max)
            })
            .fold(0.0, f64::max);
        assert!(worst < 1e-10 * values[0], "eigenvectors off by {worst:e}");
        Self { values, vectors }
    }

    /// The damped least-squares solution (JᵀJ + μ λ_max I)⁻¹ Jᵀd for `data`: 1/Qp's
    /// coefficients, then 1/Qs's.
    fn solve(&self, j: &[Jacobian; 2], data: &[f64], mu: f64) -> [Vec<f64>; 2] {
        let b: Vec<f64> = (0..2 * K)
            .into_par_iter()
            .map(|c| dot(column(&j[c / K], c % K), data))
            .collect();
        let alpha = mu * self.values[0];
        let mut c = vec![0.0; 2 * K];
        for (&l, v) in self.values.iter().zip(&self.vectors) {
            let w = dot(v, &b) / (l + alpha);
            if w.is_finite() {
                c.iter_mut().zip(v).for_each(|(c, v)| *c += w * v);
            }
        }
        let of_s = c.split_off(K);
        [c, of_s]
    }
}

/// Born's data for the hats' coefficients `c` of 1/Qp and 1/Qs.
fn born(j: &[Jacobian; 2], c: [&[f64]; 2]) -> Vec<f64> {
    let (of_p, of_s) = (
        apply(&j[0].grid, j[0].rows, c[0]),
        apply(&j[1].grid, j[1].rows, c[1]),
    );
    of_p.iter().zip(&of_s).map(|(a, b)| a + b).collect()
}

/// The smallest, the middle and the largest of `values`.
fn spread(mut values: Vec<f64>) -> [f64; 3] {
    values.sort_by(f64::total_cmp);
    [
        values[0],
        values[values.len() / 2],
        values[values.len() - 1],
    ]
}

/// A node's 1/Qp and 1/Qs move the complex moduli as the solver's chain rule has it
/// (`Mechanisms::loss_sensitivity`: the unrelaxed moduli and the bulk modulus's 1/Q), which
/// the differences here don't use; 1/Qp leaves the shear modulus alone.
#[test]
fn a_nodes_loss_moves_the_moduli_as_the_chain_rule_has_it() {
    let mechanisms = Mechanisms::new(3, BAND, F0).unwrap();
    let dt = 1.8e-3;
    let (lp, ls) = (1.0 / QP, 1.0 / QS);
    let u = mechanisms.unrelaxed(VP, VS, lp, ls);
    let chain = mechanisms.loss_sensitivity(VP, VS, lp, ls);
    assert!(u.bulk > 0.0, "the bulk modulus is held lossless");
    let kappa = u.vp * u.vp - 4.0 / 3.0 * u.vs * u.vs;
    let mut worst = [0.0f64; 2];
    let mut size = [0.0f64; 2];
    for which in [0, 1] {
        let medium = losing(&mechanisms, dt, which);
        for f in [0.5, 2.0, 10.0, 30.0, 60.0] {
            let met = vibe_rations::attenuation::stepped_frequency(f, dt, true);
            let ([_, beta], [dl, dmu]) = medium(f);
            // μ(ω) = ρ μ_U m(s, ω) with s = 1/Qs, and κ(ω) = ρ κ_U m(s_κ, ω): each unrelaxed
            // modulus moves, and so does the loss its relaxing part is taken at.
            let shear = if which == 1 {
                mechanisms.modulus(u.shear, met).scale(chain.shear)
                    + mechanisms.modulus_slope(u.shear, met).scale(u.vs * u.vs)
            } else {
                Complex::new(0.0, 0.0)
            };
            let bulk = mechanisms.modulus(u.bulk, met).scale(chain.bulk[which])
                + mechanisms
                    .modulus_slope(u.bulk, met)
                    .scale(kappa * chain.bulk_loss[which]);
            let expected = [bulk - shear.scale(2.0 / 3.0), shear].map(|m| m.scale(RHO));
            let mu = (beta * beta).scale(RHO).abs();
            let off = (dl - expected[0]).abs().max((dmu - expected[1]).abs());
            worst[which] = worst[which].max(off / expected[0].abs());
            size[which] = size[which].max(expected[0].abs() / mu);
            if which == 0 {
                assert!(
                    dmu.abs() < 1e-6 * mu,
                    "1/Qp moved the shear modulus by {dmu:?}"
                );
            }
        }
    }
    println!(
        "a node's 1/Qp and 1/Qs: δλ and δμ against the chain rule's {:.1e} and {:.1e}; δλ \
         up to {:.2} and {:.2} of μ a unit",
        worst[0], worst[1], size[0], size[1]
    );
    assert!(worst[0] < 1e-7 && worst[1] < 1e-7, "{worst:?}");
    assert!(size[0] > 0.1 && size[1] > 0.1, "nothing moves: {size:?}");
}

/// What the data make of the quality factors, from theory and from the solver: the sizes
/// and likeness of Born's data for 1/Qp, 1/Qs and vs, Born's data for the truth against the
/// solver's, the solver's gradient against Jᵀδd, and the Gauss–Newton solutions by damping.
#[test]
#[ignore = "a study, not a check: run with `cargo test --release --test analytic_inversion -- --ignored`"]
fn sensitivity_and_one_step() {
    let twin = twin(0);
    let s = &twin.lossy;
    let rec = Record::new("");
    let truth = truth();
    let both = [&truth[0][..], &truth[1][..]];
    let truth_nodal = both.map(nodal);
    rec.value("qp", QP);
    rec.value("qs", QS);
    for which in [0, 1] {
        let start = [1.0 / QP, 1.0 / QS][which];
        rec.value(&format!("{}_change", NAMES[which]), PEAK[which]);
        rec.value(
            &format!("{}_at_peak", NAMES[which]),
            1.0 / (start + PEAK[which]),
        );
    }

    let t = Instant::now();
    let base = flatten(&s.record(&s.start));
    let observed = s.record(&model_of(s, both, 1.0));
    let apart =
        |traces: &[f64]| -> Vec<f64> { traces.iter().zip(&base).map(|(a, b)| a - b).collect() };
    let plus = apart(&flatten(&observed));
    let minus = apart(&flatten(&s.record(&model_of(s, both, -1.0))));
    println!(
        "the start, the truth and its mirror image recorded in {:.0} s",
        t.elapsed().as_secs_f64()
    );
    let t = Instant::now();
    let j = jacobians(&twin, Some(&plus));
    let of_vs = jacobian(s, &twin.lossy_space(), None);
    println!(
        "J for 1/Qp, 1/Qs and vs in {:.0} s",
        t.elapsed().as_secs_f64()
    );

    // How strongly the data feel each unknown, and how alike their answers are, hat by hat.
    let sizes = |a: &Jacobian, b: &Jacobian| {
        spread(
            (0..K)
                .map(|k| norm2(column(a, k)) / norm2(column(b, k)))
                .collect(),
        )
    };
    let alike = |a: &Jacobian, b: &Jacobian| {
        spread((0..K).map(|k| cosine(column(a, k), column(b, k))).collect())
    };
    println!(
        "Born's data a hat, smallest, middle and largest of the {K}:\n  \
         a unit of 1/Qs over a unit relative change of vs: {:.3?}\n  \
         a unit of 1/Qp over the same: {:.3?}\n  \
         cosines: 1/Qs with vs {:+.3?}, 1/Qp with vs {:+.3?}, 1/Qp with 1/Qs {:+.3?}",
        sizes(&j[1], &of_vs),
        sizes(&j[0], &of_vs),
        alike(&j[1], &of_vs),
        alike(&j[0], &of_vs),
        alike(&j[0], &j[1]),
    );
    for (name, a, b) in [
        ("qs_over_vs", &j[1], &of_vs),
        ("qp_over_vs", &j[0], &of_vs),
        ("qp_over_qs", &j[0], &j[1]),
    ] {
        let ([low, middle, high], [least, between, most]) = (sizes(a, b), alike(a, b));
        rec.value(&format!("{name}_size_smallest"), low);
        rec.value(&format!("{name}_size"), middle);
        rec.value(&format!("{name}_size_largest"), high);
        rec.value(&format!("{name}_cosine_smallest"), least);
        rec.value(&format!("{name}_cosine"), between);
        rec.value(&format!("{name}_cosine_largest"), most);
    }
    // The same for the truth's shape: a Gaussian of each unknown.
    let shape = truth_coefficients(1.0);
    let of_shape = [&j[0], &j[1], &of_vs].map(|j| apply(&j.grid, j.rows, &shape));
    println!(
        "  for the truth's Gaussian: 1/Qs over vs {:.3}, 1/Qp over vs {:.3}; cosines 1/Qs \
         with vs {:+.3}, 1/Qp with vs {:+.3}, 1/Qp with 1/Qs {:+.3}",
        norm2(&of_shape[1]) / norm2(&of_shape[2]),
        norm2(&of_shape[0]) / norm2(&of_shape[2]),
        cosine(&of_shape[1], &of_shape[2]),
        cosine(&of_shape[0], &of_shape[2]),
        cosine(&of_shape[0], &of_shape[1]),
    );
    rec.value(
        "shape_qs_over_vs_size",
        norm2(&of_shape[1]) / norm2(&of_shape[2]),
    );
    rec.value(
        "shape_qp_over_vs_size",
        norm2(&of_shape[0]) / norm2(&of_shape[2]),
    );
    rec.value(
        "shape_qs_with_vs_cosine",
        cosine(&of_shape[1], &of_shape[2]),
    );
    rec.value(
        "shape_qp_with_vs_cosine",
        cosine(&of_shape[0], &of_shape[2]),
    );
    rec.value(
        "shape_qp_with_qs_cosine",
        cosine(&of_shape[0], &of_shape[1]),
    );

    // Born's data for the truth against the solver's difference.
    let predicted = born(&j, both);
    let parts = [0, 1].map(|which| apply(&j[which].grid, j[which].rows, both[which]));
    let linear: Vec<f64> = plus
        .iter()
        .zip(&minus)
        .map(|(a, b)| 0.5 * (a - b))
        .collect();
    let even: Vec<f64> = plus
        .iter()
        .zip(&minus)
        .map(|(a, b)| 0.5 * (a + b))
        .collect();
    println!(
        "\n1/Qp +{} and 1/Qs +{} at the peak: the solver's data difference has norm {} of \
         the traces'",
        PEAK[0],
        PEAK[1],
        pc(norm2(&plus) / norm2(&base))
    );
    println!(
        "  Born against the solver's difference: {}, cosine {:.5}; 1/Qp's part of Born's \
         data {} of their norm, 1/Qs's {}",
        pc(relative(&predicted, &plus)),
        cosine(&predicted, &plus),
        pc(norm2(&parts[0]) / norm2(&predicted)),
        pc(norm2(&parts[1]) / norm2(&predicted)),
    );
    println!(
        "  the solver's part odd in the change against Born: {}; even: {} of the difference",
        pc(relative(&linear, &predicted)),
        pc(norm2(&even) / norm2(&plus))
    );
    rec.percent("difference", norm2(&plus) / norm2(&base));
    rec.percent("born", relative(&predicted, &plus));
    rec.value("born_cosine", cosine(&predicted, &plus));
    rec.percent("linear", relative(&linear, &predicted));
    rec.percent("even", norm2(&even) / norm2(&plus));
    rec.percent("qp_part", norm2(&parts[0]) / norm2(&predicted));
    rec.percent("qs_part", norm2(&parts[1]) / norm2(&predicted));

    // The solver's gradient for 1/Qp and 1/Qs against Jᵀδd at the box's nodes.
    let mut settings = s.cfg.inversion.clone().unwrap();
    settings.parameters = vec![Parameter::Qp, Parameter::Qs];
    let t = Instant::now();
    let inv = Inversion::new(
        &s.cfg,
        s.start.clone(),
        observed.into_iter().map(Into::into).collect(),
        &settings,
        Compute::Cpu,
    )
    .unwrap();
    let chi0 = 0.5 * norm2(&plus).powi(2);
    println!(
        "\nThe inversion set up in {:.0} s; its misfit {:.6e}, ½‖δd‖² {chi0:.6e}",
        t.elapsed().as_secs_f64(),
        inv.misfit()
    );
    let boxed: Vec<usize> = box_nodes().into_iter().map(|b| s.node(b)).collect();
    for (which, p) in [Parameter::Qp, Parameter::Qs].into_iter().enumerate() {
        let g = inv.gradient_of(p).unwrap();
        let g_box: Vec<f64> = boxed.iter().map(|&n| -g[n] as f64).collect();
        println!(
            "The solver's gradient for 1/{} against Jᵀδd at the box's nodes: {}, cosine {:+.5}",
            p.name().replace('q', "Q"),
            pc(relative(&g_box, &j[which].nodal)),
            cosine(&g_box, &j[which].nodal)
        );
        rec.percent(
            &format!("{}_gradient", NAMES[which]),
            relative(&g_box, &j[which].nodal),
        );
        rec.value(
            &format!("{}_gradient_cosine", NAMES[which]),
            cosine(&g_box, &j[which].nodal),
        );
    }

    // What the data determine: Gauss–Newton for both at once, by damping.
    let t = Instant::now();
    let normal = Normal::of(&j);
    let l = &normal.values;
    println!(
        "\nJᵀJ for the {} unknowns: eigenvalues {:.3e} to {:.3e}, condition {:.2e} ({:.0} s)",
        2 * K,
        l[0],
        l[2 * K - 1],
        l[0] / l[2 * K - 1],
        t.elapsed().as_secs_f64()
    );
    rec.value("unknowns", 2 * K);
    rec.value("condition", l[0] / l[2 * K - 1]);
    println!(
        "  {:<18} {:>8} | {:>8} {:>8} | {:>8} {:>8} | {:>9}",
        "data", "damping", "1/Qp err", "cosine", "1/Qs err", "cosine", "χ/χ₀"
    );
    for (name, short, data) in [
        ("Born", "born", &predicted),
        ("solver", "solver", &plus),
        ("solver, odd", "odd", &linear),
    ] {
        // The damping that suits 1/Qp best on these data, and how far it then is.
        let mut best = (f64::INFINITY, 0.0);
        for mu in DAMPING {
            let c = normal.solve(&j, data, mu);
            let found = [&c[0][..], &c[1][..]];
            let scores = [0, 1].map(|which| score(&nodal(found[which]), &truth_nodal[which]));
            // What the report's words quote of the table: the undamped step on the
            // solver's data and on their odd part, and 1/Qp's best on the solver's.
            let step = match short {
                "solver" => Some("step"),
                "odd" => Some("odd_step"),
                _ => None,
            };
            if let Some(step) = step.filter(|_| mu == 0.0) {
                for which in [0, 1] {
                    rec.percent(&format!("{}_{step}", NAMES[which]), scores[which].0);
                }
            }
            if scores[0].0 < best.0 {
                best = (scores[0].0, mu);
            }
            // The solver's misfit of the solution against the solver's data, where the
            // solution is a model an inversion could reach.
            let model = model_of(s, found, 1.0);
            let left = (short == "solver" && within_bounds(&model)).then(|| {
                let d = flatten(&s.record(&model));
                let r: Vec<f64> = d
                    .iter()
                    .zip(&base)
                    .zip(&plus)
                    .map(|((d, b), p)| d - b - p)
                    .collect();
                0.5 * norm2(&r).powi(2) / chi0
            });
            println!(
                "  {:<18} {:>8.0e} | {:>8} {:>+8.5} | {:>8} {:>+8.5} | {:>9}",
                name,
                mu,
                pc(scores[0].0),
                scores[0].1,
                pc(scores[1].0),
                scores[1].1,
                left.map_or(String::from("-"), pc)
            );
            rec.row(
                "gauss_newton",
                &[
                    ("data", short.into()),
                    ("damping", mu.into()),
                    ("qp_error", scores[0].0.into()),
                    ("qp_cosine", scores[0].1.into()),
                    ("qs_error", scores[1].0.into()),
                    ("qs_cosine", scores[1].1.into()),
                    ("misfit", left.unwrap_or(f64::NAN).into()),
                ],
            );
        }
        if short == "solver" {
            rec.percent("qp_step_best", best.0);
            rec.value("qp_step_best_damping", best.1);
        }
    }
}

/// The solver's Gauss–Newton products for 1/Qp and 1/Qs against JᵀJ from theory, as the
/// elastic study's `gauss_newton_products_against_born` sets them for a speed: the
/// inversion's `gauss_newton_product` of the hats' nodal values with the quality factors the
/// unknowns, taken back to the hats (Pᵀ H P c), against JᵀJ c with J as the grid samples the
/// model. Cases: the truth's change of both, a hat at the centre in 1/Qp alone and in 1/Qs
/// alone, and random coefficients for both. The rows for 1/Qp are compared apart, since the
/// data owe them so little that 1/Qs's rows would hide them. About 9 minutes.
///
/// Measured: 2.0e-5, 5.8e-4, 3.9e-5 and 2.2e-5, as the speeds' products are with Q held
/// (1.9e-5 to 3.9e-5), but for the hat of 1/Qp alone, whose product the data barely feel
/// (its quadratic form 3.6e-5 of the hat of 1/Qs's). 1/Qp's rows alone 4.6e-4, 7.8e-5,
/// 7.1e-4 and 2.1e-4, about as close as the gradient for 1/Qp is to Jᵀδd (3.1e-4): the run's
/// error against theory, which rows so weak magnify, since the products are exact for the
/// run.
#[test]
#[ignore = "a study, not a check: run with `cargo test --release --test analytic_inversion -- --ignored`"]
fn products_against_born() {
    let twin = twin(0);
    let s = &twin.lossy;
    let rec = Record::new("");
    let t = Instant::now();
    let j = jacobians(&twin, None);
    println!("J for 1/Qp and 1/Qs in {:.0} s", t.elapsed().as_secs_f64());
    let mut settings = s.cfg.inversion.clone().unwrap();
    settings.parameters = vec![Parameter::Qp, Parameter::Qs];
    settings.reconstruct = Some(false);
    let observed = s.record(&s.start);
    let inv = Inversion::new(
        &s.cfg,
        s.start.clone(),
        observed.into_iter().map(Into::into).collect(),
        &settings,
        Compute::Cpu,
    )
    .unwrap();
    // Free nodes: every node outside the layers, z slowest, as `Inversion::new` lists them,
    // 1/Qp's unknowns and then 1/Qs's, each the change of 1/Q itself.
    let ni = s.start.grid.n[0] - 2 * PML;
    let free_nodes = ni * ni * ni;
    assert_eq!(inv.unknowns(), 2 * free_nodes);
    let free = |n: usize| {
        let g = s.start.grid;
        let (i, j, k) = (n % g.n[0], (n / g.n[0]) % g.n[1], n / (g.n[0] * g.n[1]));
        ((k - PML) * ni + (j - PML)) * ni + (i - PML)
    };
    let boxed: Vec<usize> = box_nodes().into_iter().map(|b| s.node(b)).collect();
    let mut seed = 0x5EED_u64;
    let mut random = || -> Vec<f64> {
        (0..K)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (seed >> 11) as f64 / (1u64 << 53) as f64 - 0.5
            })
            .collect()
    };
    let mut centre = vec![0.0; K];
    centre[K / 2] = 1.0;
    let none = vec![0.0; K];
    let truth = truth();
    let cases = [
        ("the truth's change", [truth[0].clone(), truth[1].clone()]),
        ("the centre's hat in 1/Qp", [centre.clone(), none.clone()]),
        ("the centre's hat in 1/Qs", [none, centre]),
        ("random", [random(), random()]),
    ];
    for (name, c) in cases {
        let t = Instant::now();
        let mut v = vec![0.0; inv.unknowns()];
        for which in [0, 1] {
            for (&n, d) in boxed.iter().zip(nodal(&c[which])) {
                v[which * free_nodes + free(n)] = d;
            }
        }
        let hv = inv.gauss_newton_product(&s.start, &v).unwrap();
        let solver = [0, 1].map(|which| {
            let mut back = vec![0.0; K];
            for (b, &n) in box_nodes().into_iter().zip(&boxed) {
                for (k, w) in hats(b) {
                    back[k] += w * hv[which * free_nodes + free(n)];
                }
            }
            back
        });
        let jc = born(&j, [&c[0][..], &c[1][..]]);
        let theory = [0, 1].map(|which| transpose_apply(&j[which].grid, j[which].rows, &jc));
        let whole = |of: &[Vec<f64>; 2]| [of[0].clone(), of[1].clone()].concat();
        let (all, apart) = (
            relative(&whole(&solver), &whole(&theory)),
            [0, 1].map(|which| relative(&solver[which], &theory[which])),
        );
        let form = |of: &[Vec<f64>; 2]| dot(&c[0], &of[0]) + dot(&c[1], &of[1]);
        println!(
            "{name}: PᵀHPc against JᵀJc {:.1e}, 1/Qp's rows {:.1e}, 1/Qs's {:.1e} (cᵀPᵀHPc \
             {:.7e} against {:.7e}; {:.0} s)",
            all,
            apart[0],
            apart[1],
            form(&solver),
            form(&theory),
            t.elapsed().as_secs_f64()
        );
        rec.row(
            "products",
            &[
                ("case", name.into()),
                ("all", all.into()),
                ("qp_rows", apart[0].into()),
                ("qs_rows", apart[1].into()),
            ],
        );
        rec.range("products", all);
        rec.range("products_qp_rows", apart[0]);
    }
}

/// The inversion for Qp and Qs as it runs, every node free and preconditioned, against the
/// truth and against what Gauss–Newton with Born's J makes of the same data.
#[test]
#[ignore = "a study, not a check: run with `cargo test --release --test analytic_inversion -- --ignored`"]
fn iterations_against_one_step() {
    let twin = twin(0);
    let s = &twin.lossy;
    let rec = Record::new("");
    let truth = truth();
    let both = [&truth[0][..], &truth[1][..]];
    let truth_nodal = both.map(nodal);
    let base = flatten(&s.record(&s.start));
    let observed = s.record(&model_of(s, both, 1.0));
    let delta: Vec<f64> = flatten(&observed)
        .iter()
        .zip(&base)
        .map(|(a, b)| a - b)
        .collect();
    let chi0 = 0.5 * norm2(&delta).powi(2);
    let j = jacobians(&twin, None);
    let normal = Normal::of(&j);
    println!("Gauss–Newton on the solver's data, by damping:");
    let mut references = Vec::new();
    for mu in DAMPING {
        let c = normal.solve(&j, &delta, mu);
        let scores = [0, 1].map(|which| score(&nodal(&c[which]), &truth_nodal[which]));
        println!(
            "  {mu:>6.0e}: 1/Qp error {}, cosine {:+.5}; 1/Qs error {}, cosine {:+.5}",
            pc(scores[0].0),
            scores[0].1,
            pc(scores[1].0),
            scores[1].1
        );
        references.push(c);
    }
    // The damping the elastic study sets its iterations against.
    let reference = references[3].each_ref().map(|c| nodal(c));

    let mut settings = s.cfg.inversion.clone().unwrap();
    settings.parameters = vec![Parameter::Qp, Parameter::Qs];
    let t = Instant::now();
    let mut inv = Inversion::new(
        &s.cfg,
        s.start.clone(),
        observed.into_iter().map(Into::into).collect(),
        &settings,
        Compute::Cpu,
    )
    .unwrap();
    println!(
        "\nThe inversion set up in {:.0} s; its misfit {:.6e}, ½‖δd‖² {chi0:.6e}",
        t.elapsed().as_secs_f64(),
        inv.misfit()
    );
    let boxed: Vec<usize> = box_nodes().into_iter().map(|b| s.node(b)).collect();
    let first = s.start.loss.clone().expect("a model that attenuates");
    let change = |m: &Model| -> [Vec<f64>; 2] {
        let loss = m.loss.as_ref().expect("a model that attenuates");
        [(&loss.p, &first.p), (&loss.s, &first.s)]
            .map(|(now, first)| boxed.iter().map(|&n| (now[n] - first[n]) as f64).collect())
    };
    println!(
        "The inversion (every node free, preconditioned): iteration, misfit left, then for \
         1/Qp and for 1/Qs the error and cosine in the box and the error against \
         Gauss–Newton ({:.0e})",
        DAMPING[3]
    );
    // The start, for the report's curves: the whole misfit, the whole truth to find.
    rec.row(
        "iterations",
        &[
            ("iteration", 0_usize.into()),
            ("misfit", 1.0_f64.into()),
            ("qp_error", 1.0_f64.into()),
            ("qp_cosine", 0.0_f64.into()),
            ("qs_error", 1.0_f64.into()),
            ("qs_cosine", 0.0_f64.into()),
        ],
    );
    let t = Instant::now();
    for it in 1..=ITERATIONS {
        let Some(step) = inv.iterate().unwrap() else {
            println!("  no step lowers the misfit");
            break;
        };
        let now = change(inv.model());
        let scores = [0, 1].map(|which| score(&now[which], &truth_nodal[which]));
        let against = [0, 1].map(|which| relative(&now[which], &reference[which]));
        let left = inv.misfit() / chi0;
        println!(
            "  {it}: {} | {} {:+.5} {} | {} {:+.5} {} (step {:.3}, {} trials)",
            pc(left),
            pc(scores[0].0),
            scores[0].1,
            pc(against[0]),
            pc(scores[1].0),
            scores[1].1,
            pc(against[1]),
            step.step,
            step.trials
        );
        rec.row(
            "iterations",
            &[
                ("iteration", it.into()),
                ("misfit", left.into()),
                ("qp_error", scores[0].0.into()),
                ("qp_cosine", scores[0].1.into()),
                ("qs_error", scores[1].0.into()),
                ("qs_cosine", scores[1].1.into()),
            ],
        );
        rec.percent("free_misfit", left);
        for which in [0, 1] {
            rec.percent(&format!("{}_free_error", NAMES[which]), scores[which].0);
            rec.value(&format!("{}_free_cosine", NAMES[which]), scores[which].1);
            rec.percent(&format!("{}_free_against", NAMES[which]), against[which]);
            // How large the change is beside the truth's: an error near the whole of the
            // truth doesn't say whether the unknown has moved.
            rec.percent(
                &format!("{}_free_size", NAMES[which]),
                norm2(&now[which]) / norm2(&truth_nodal[which]),
            );
        }
    }
    println!("  {:.0} s", t.elapsed().as_secs_f64());
    rec.value("iterations", ITERATIONS);
}
