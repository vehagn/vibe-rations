//! The inversion's tests.

use super::precondition::{smooth_within, splitmix64};
use super::search::norm;
use super::*;
use crate::gradient::Strategy;
use crate::grid::Grid;
use crate::maths;
use crate::shots::Worker;
use anyhow::bail;
use std::sync::atomic::Ordering;

/// Truncated conjugate gradients: on a positive definite matrix, preconditioned or not,
/// they solve H d = -g in at most n products, with the quadratic model's change ½gᵀd; with
/// unknowns pinned they solve on the others and leave those at zero; on an indefinite
/// matrix whose first direction has negative curvature they return -Pg, flagged.
#[test]
fn truncated_conjugate_gradients_solve_newtons_equations() {
    let h = [
        [4.0, 1.0, 0.5, 0.0],
        [1.0, 3.0, 0.2, 0.1],
        [0.5, 0.2, 2.0, 0.3],
        [0.0, 0.1, 0.3, 1.0],
    ];
    let apply = |h: [[f64; 4]; 4], v: &[f64]| -> Result<Vec<f64>> {
        Ok(h.iter().map(|row| dot(row, v)).collect())
    };
    let g = [1.0, -2.0, 0.5, 3.0];
    for p in [None, Some([0.25, 0.5, 1.0, 2.0])] {
        let inner = truncated_cg(
            &g,
            &[false; 4],
            p.as_ref().map(|p| &p[..]),
            10,
            1e-12,
            |v| apply(h, v),
        )
        .unwrap();
        let hd = apply(h, &inner.direction).unwrap();
        let r: f64 = hd.iter().zip(&g).map(|(a, b)| (a + b).abs()).sum();
        assert!(r < 1e-10, "{r}");
        assert!(inner.products <= 4 && !inner.negative_curvature);
        assert!((inner.predicted - 0.5 * dot(&g, &inner.direction)).abs() < 1e-12);
    }
    let pinned = [false, true, false, false];
    let inner = truncated_cg(&g, &pinned, None, 10, 1e-12, |v| apply(h, v)).unwrap();
    assert_eq!(inner.direction[1], 0.0);
    let hd = apply(h, &inner.direction).unwrap();
    for i in [0, 2, 3] {
        assert!((hd[i] + g[i]).abs() < 1e-10, "{i}: {}", hd[i] + g[i]);
    }
    let mut indefinite = h;
    indefinite[0][0] = -40.0;
    let p = [0.5, 0.5, 0.5, 0.5];
    let inner = truncated_cg(
        &[1.0, 0.0, 0.0, 0.0],
        &[false; 4],
        Some(&p),
        10,
        1e-12,
        |v| apply(indefinite, v),
    )
    .unwrap();
    assert!(inner.negative_curvature && inner.products == 1);
    assert_eq!(inner.direction, vec![-0.5, 0.0, 0.0, 0.0]);
}

/// Minimises with L-BFGS and the line search as Inversion does, from `x`, returning the
/// end point and the iterations it took.
fn minimise(
    mut x: Vec<f64>,
    f: impl Fn(&[f64]) -> (f64, Vec<f64>),
    project: impl Fn(&mut [f64]),
    limits: StepLimits,
    tolerance: f64,
) -> (Vec<f64>, usize) {
    let mut lbfgs = Lbfgs::new(5);
    let (mut value, mut g) = f(&x);
    for it in 0..500 {
        if norm(&g) < tolerance {
            return (x, it);
        }
        let Some(step) = line_search(&mut lbfgs, &x, value, &g, None, limits, &project, |t| {
            Ok(f(t).0)
        })
        .unwrap() else {
            return (x, it);
        };
        let (v, g_new) = f(&step.x);
        assert_eq!(v, step.value);
        let s = step.x.iter().zip(&x).map(|(a, b)| a - b).collect();
        let y = g_new.iter().zip(&g).map(|(a, b)| a - b).collect();
        lbfgs.update(s, y);
        (x, value, g) = (step.x, v, g_new);
    }
    (x, 500)
}

const FREE: StepLimits = StepLimits {
    initial: 0.5,
    max: 10.0,
};

/// On a quadratic, L-BFGS with enough memory finds the minimum in few iterations.
#[test]
fn minimises_a_quadratic() {
    // f = ½ xᵀ A x - bᵀ x with A = diag(1..5) plus a coupling, minimum A⁻¹ b.
    let a = |x: &[f64]| -> Vec<f64> {
        (0..5)
            .map(|i| {
                (i + 1) as f64 * x[i]
                    + 0.3 * if i > 0 { x[i - 1] } else { 0.0 }
                    + 0.3 * if i < 4 { x[i + 1] } else { 0.0 }
            })
            .collect()
    };
    let b = [1.0, -2.0, 0.5, 3.0, 1.0];
    let f = |x: &[f64]| {
        let ax = a(x);
        (
            0.5 * dot(x, &ax) - dot(&b, x),
            ax.iter().zip(&b).map(|(p, q)| p - q).collect(),
        )
    };
    let (x, its) = minimise(vec![0.0; 5], f, |_| {}, FREE, 1e-10);
    let residual: Vec<f64> = a(&x).iter().zip(&b).map(|(p, q)| p - q).collect();
    assert!(norm(&residual) < 1e-10, "{residual:?}");
    assert!(its < 20, "{its} iterations");
}

/// The Rosenbrock valley defeats steepest descent; L-BFGS gets to (1, 1).
#[test]
fn minimises_rosenbrock() {
    let f = |x: &[f64]| {
        let (a, b) = (x[0], x[1]);
        (
            (1.0 - a).powi(2) + 100.0 * (b - a * a).powi(2),
            vec![
                -2.0 * (1.0 - a) - 400.0 * a * (b - a * a),
                200.0 * (b - a * a),
            ],
        )
    };
    let (x, its) = minimise(vec![-1.2, 1.0], f, |_| {}, FREE, 1e-8);
    assert!(
        (x[0] - 1.0).abs() < 1e-6 && (x[1] - 1.0).abs() < 1e-6,
        "{x:?} after {its}"
    );
    assert!(its < 100, "{its} iterations");
}

/// With the minimum outside a box, the projected iterations end on the box's face.
#[test]
fn stays_within_bounds() {
    let f = |x: &[f64]| {
        let target = [2.0, -3.0];
        (
            (x[0] - target[0]).powi(2) + (x[1] - target[1]).powi(2),
            vec![2.0 * (x[0] - target[0]), 2.0 * (x[1] - target[1])],
        )
    };
    let project = |x: &mut [f64]| x.iter_mut().for_each(|v| *v = v.clamp(-1.0, 1.0));
    let (x, _) = minimise(vec![0.0, 0.0], f, project, FREE, 1e-12);
    assert!(
        (x[0] - 1.0).abs() < 1e-9 && (x[1] + 1.0).abs() < 1e-9,
        "{x:?}"
    );
}

/// The first step, with nothing to scale it by, changes no unknown by more than the
/// initial limit; later ones by no more than the maximum.
#[test]
fn steps_within_their_limits() {
    let mut lbfgs = Lbfgs::new(3);
    let x = [0.0, 0.0];
    let g = [4.0, -1.0];
    let limits = StepLimits {
        initial: 0.02,
        max: 0.1,
    };
    let step = line_search(
        &mut lbfgs,
        &x,
        1.0,
        &g,
        None,
        limits,
        |_| {},
        |t| Ok(1.0 + dot(&g, t)),
    )
    .unwrap()
    .unwrap();
    assert!((step.x[0] + 0.02).abs() < 1e-15 && (step.x[1] - 0.005).abs() < 1e-15);
    // A pair that says the curvature is tiny asks for a huge step: capped at max.
    assert!(lbfgs.update(vec![1.0, 0.0], vec![1e-6, 0.0]));
    let step = line_search(
        &mut lbfgs,
        &x,
        1.0,
        &g,
        None,
        limits,
        |_| {},
        |t| Ok(1.0 + dot(&g, t)),
    )
    .unwrap()
    .unwrap();
    let largest = step.x.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    assert!((largest - 0.1).abs() < 1e-12, "{:?}", step.x);
}

#[test]
fn keeps_only_pairs_with_positive_curvature() {
    let mut lbfgs = Lbfgs::new(2);
    assert!(!lbfgs.update(vec![1.0, 0.0], vec![-1.0, 0.0]));
    assert!(!lbfgs.update(vec![1.0, 0.0], vec![0.0, 1.0]));
    for i in 0..3 {
        assert!(lbfgs.update(vec![1.0, i as f64], vec![2.0, i as f64]));
    }
    assert_eq!(lbfgs.len(), 2);
    // Without pairs the direction is steepest descent.
    assert_eq!(Lbfgs::new(2).direction(&[1.0, -2.0], None), vec![-1.0, 2.0]);
    // And with a preconditioner, the preconditioned steepest descent.
    assert_eq!(
        Lbfgs::new(2).direction(&[1.0, -2.0], Some(&[0.5, 2.0])),
        vec![-0.5, 4.0]
    );
}

/// The oldest pair goes first; NaN or non-positive curvature, or no memory, keeps none;
/// with one pair and a preconditioner the direction is the two-loop recursion by hand.
#[test]
fn remembers_the_newest_pairs_and_scales_by_the_preconditioner() {
    let pairs = [
        (vec![1.0, 0.0], vec![2.0, 0.5]),
        (vec![0.0, 1.0], vec![0.3, 3.0]),
        (vec![1.0, 1.0], vec![1.5, 1.0]),
    ];
    let mut three = Lbfgs::new(2);
    for (s, y) in pairs.clone() {
        assert!(three.update(s, y));
    }
    let mut last_two = Lbfgs::new(2);
    for (s, y) in pairs[1..].iter().cloned() {
        last_two.update(s, y);
    }
    let g = [0.7, -1.1];
    assert_eq!(three.direction(&g, None), last_two.direction(&g, None));
    assert!(!three.update(vec![f64::NAN, 1.0], vec![1.0, 1.0]));
    assert!(!Lbfgs::new(0).update(vec![1.0], vec![1.0]));

    let (s, y) = (vec![1.0, 2.0], vec![3.0, 1.0]);
    let p = [0.5, 4.0];
    let mut one = Lbfgs::new(3);
    one.update(s.clone(), y.clone());
    let rho = 1.0 / dot(&y, &s);
    let a = rho * dot(&s, &g);
    let q: Vec<f64> = g.iter().zip(&y).map(|(g, y)| g - a * y).collect();
    let py: Vec<f64> = y.iter().zip(&p).map(|(y, p)| y * p).collect();
    let gamma = dot(&s, &y) / dot(&y, &py);
    let r: Vec<f64> = q.iter().zip(&p).map(|(q, p)| gamma * p * q).collect();
    let b = rho * dot(&y, &r);
    let want: Vec<f64> = r.iter().zip(&s).map(|(r, s)| -(r + s * (a - b))).collect();
    let got = one.direction(&g, Some(&p));
    assert!(
        got.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-12),
        "{got:?}"
    );
}

/// A factor w on the preconditioner is a change of variables x = D z, D = diag(√w): the
/// direction with γ D² P and pairs (s, y) is D times the direction for z, with pairs
/// (D⁻¹ s, D y), gradient D g and γ P.
#[test]
fn preconditioner_factors_change_variables() {
    let pairs = [
        (vec![0.3, -0.2, 0.5], vec![1.1, -0.4, 0.9]),
        (vec![-0.1, 0.4, 0.2], vec![0.2, 1.3, 0.1]),
    ];
    let g = [0.7, -1.1, 0.4];
    let p = [0.5, 4.0, 1.5];
    let w = [1.0, 0.09, 2.5];
    let d: Vec<f64> = w.iter().map(|w: &f64| w.sqrt()).collect();
    let (mut x, mut z) = (Lbfgs::new(5), Lbfgs::new(5));
    for (s, y) in &pairs {
        x.update(s.clone(), y.clone());
        z.update(
            s.iter().zip(&d).map(|(s, d)| s / d).collect(),
            y.iter().zip(&d).map(|(y, d)| y * d).collect(),
        );
    }
    let wp: Vec<f64> = w.iter().zip(&p).map(|(w, p)| w * p).collect();
    let dg: Vec<f64> = g.iter().zip(&d).map(|(g, d)| g * d).collect();
    let direct = x.direction(&g, Some(&wp));
    let changed = z.direction(&dg, Some(&p));
    for ((a, b), d) in direct.iter().zip(&changed).zip(&d) {
        assert!((a - b * d).abs() < 1e-14, "{direct:?} {changed:?}");
    }
}

/// Trials that can't be computed count as too long; only if every one fails is that an
/// error.
#[test]
fn shortens_steps_it_cannot_compute() {
    let mut lbfgs = Lbfgs::new(2);
    let g = [1.0];
    let step = line_search(
        &mut lbfgs,
        &[0.0],
        1.0,
        &g,
        None,
        FREE,
        |_| {},
        |t| {
            if t[0] < -0.2 {
                bail!("unphysical")
            } else {
                Ok(1.0 + t[0])
            }
        },
    )
    .unwrap()
    .unwrap();
    assert!(
        step.x[0] >= -0.2 && step.x[0] < 0.0 && step.trials > 1,
        "{step:?}"
    );
    let e = line_search(
        &mut lbfgs,
        &[0.0],
        1.0,
        &g,
        None,
        FREE,
        |_| {},
        |_| bail!("no disk"),
    );
    assert!(e.is_err());
    let nan = line_search(
        &mut lbfgs,
        &[0.0],
        1.0,
        &g,
        None,
        FREE,
        |_| {},
        |_| Ok(f64::NAN),
    );
    assert!(nan.unwrap().is_none());
}

/// With the minimum on a face of the box, the search slides along the face to it rather
/// than stopping where the gradient first points out of the box.
#[test]
fn slides_along_a_bound() {
    let f = |x: &[f64]| {
        let target = [2.0, 0.3];
        (
            (x[0] - target[0]).powi(2) + 4.0 * (x[1] - target[1]).powi(2),
            vec![2.0 * (x[0] - target[0]), 8.0 * (x[1] - target[1])],
        )
    };
    let project = |x: &mut [f64]| x.iter_mut().for_each(|v| *v = v.clamp(-1.0, 1.0));
    let (x, _) = minimise(vec![0.9, -0.8], f, project, FREE, 1e-12);
    assert!(
        (x[0] - 1.0).abs() < 1e-12 && (x[1] - 0.3).abs() < 1e-6,
        "{x:?}"
    );
}

/// A direction from a memory that misleads: the search drops it and goes downhill.
#[test]
fn falls_back_to_steepest_descent() {
    // The value rises steeply as soon as x₀ moves, which the gradient (0 along x₀) can't
    // tell; the remembered pair mixes x₀ into the direction, so only steepest descent,
    // along x₁ alone, finds a lower value.
    let value = |t: &[f64]| 1.0 + 1e3 * t[0].abs() + t[1];
    let mut lbfgs = Lbfgs::new(2);
    assert!(lbfgs.update(vec![1.0, 1.0], vec![1.0, 2.0]));
    let d = lbfgs.direction(&[0.0, 1.0], None);
    assert!(d[0] != 0.0 && d[1] < 0.0, "{d:?}");
    let step = line_search(
        &mut lbfgs,
        &[0.0, 0.0],
        1.0,
        &[0.0, 1.0],
        None,
        FREE,
        |_| {},
        |t| Ok(value(t)),
    )
    .unwrap()
    .unwrap();
    assert!(step.value < 1.0 && step.x[0] == 0.0, "{step:?}");
    assert!(step.restarted && lbfgs.is_empty() && step.trials > 8);
}

/// A direction that doesn't go downhill and a value that never falls: no step.
#[test]
fn gives_up_when_nothing_lowers_the_value() {
    let mut lbfgs = Lbfgs::new(2);
    let step = line_search(
        &mut lbfgs,
        &[0.0],
        1.0,
        &[1.0],
        None,
        FREE,
        |_| {},
        |_| Ok(2.0),
    );
    assert!(step.unwrap().is_none());
    assert!(
        line_search(
            &mut lbfgs,
            &[0.0],
            1.0,
            &[0.0],
            None,
            FREE,
            |_| {},
            |_| Ok(0.0)
        )
        .unwrap()
        .is_none()
    );
}

use crate::config::{Config, MisfitKind};
use crate::model::Model;

/// A small survey: one explosion, two receivers on the free surface.
fn survey(layers: &str, extra: &str) -> Config {
    Config::from_toml(&format!(
        r#"
        [grid]
        points = [16, 16, 14]
        spacing = 10.0
        [time]
        duration = 0.03
        dt = 1e-3
        [boundary]
        pml_width = 4
        {layers}
        [[source]]
        position = [80.0, 80.0, 60.0]
        explosion = 1e12
        wavelet = {{ kind = "ricker", frequency = 25.0 }}
        [receivers]
        components = ["vx", "vz"]
        [[receivers.point]]
        position = [60.0, 80.0, 0.0]
        [[receivers.point]]
        position = [100.0, 80.0, 0.0]
        [inversion]
        observed = "observed"
        {extra}
        "#
    ))
    .unwrap()
}

const SOLID: &str = "[[model.layer]]\ntop = 0.0\nvp = 2000.0\nvs = 1300.0\nrho = 2000.0";

fn start(cfg: &Config) -> Model {
    Model::from_config(Simulation::grid(cfg).unwrap(), &cfg.model, Path::new(".")).unwrap()
}

/// The traces the configuration's own model records, shaped and timed as run writes them.
fn recorded(cfg: &Config) -> Observed {
    let mut sim = Simulation::new(cfg, Path::new(".")).unwrap();
    sim.run(None, false).unwrap();
    let r = &sim.receivers;
    Observed {
        shapes: Some(vec![vec![r.points.len(), r.samples]; r.components.len()]),
        times: Some(sim.sample_times().iter().map(|&t| t as f32).collect()),
        traces: sim.receivers.traces,
        onsets: None,
    }
}

fn setup(cfg: &Config) -> Result<Inversion> {
    let settings = cfg.inversion.clone().unwrap();
    Inversion::new(
        cfg,
        start(cfg),
        vec![recorded(cfg)],
        &settings,
        Compute::Cpu,
    )
}

/// An inversion counts its runs in forward runs as the planner does, a gradient as
/// `speed::gradient_runs`: the preconditioner's runs at the start (the receivers' forward
/// runs, or a gradient run per probe and shot), the start's gradient per shot, and each
/// forward run of the line search.
#[test]
fn counts_its_runs_in_forward_runs() {
    let cfg = survey(SOLID, "receiver_runs = 3\nparameters = [\"vs\"]");
    let inv = setup(&cfg).unwrap();
    let gradient = speed::gradient_runs(false, &inv.strategy());
    assert_eq!(inv.strategy(), Strategy::Reconstruct { segment: None });
    let s = inv.speed().unwrap();
    assert_eq!(s.forward_runs, 3.0 + gradient);
    assert_eq!(s.cell_updates, 16 * 16 * 14 * 30);
    assert!(s.wall_seconds > 0.0 && inv.runner.setup_seconds.unwrap() > 0.0);
    inv.misfit_of(&inv.model.clone()).unwrap();
    let more = inv.speed().unwrap();
    assert_eq!(more.forward_runs, 4.0 + gradient);
    assert!(more.wall_seconds > s.wall_seconds);
    let probed = setup(&survey(SOLID, "hessian_probes = 2\nreconstruct = false")).unwrap();
    let gradient = speed::gradient_runs(false, &Strategy::default());
    assert_eq!(probed.speed().unwrap().forward_runs, 3.0 * gradient);
}

/// A search's first trial made as a gradient run changes the runs and nothing else. An
/// inversion whose searches all start with a forward run, one that follows the rule, and
/// one that makes the first trial a gradient run wherever L-BFGS has pairs, have the same
/// misfits, steps, gradients and models, bit for bit. A first trial taken saves the
/// trial's forward run; one shortened costs a gradient run more, and the rule's next
/// search then starts with a forward run. A stage's first search, a guess's, starts with
/// a forward run whatever.
#[test]
fn a_first_trial_as_the_gradient_run_changes_the_runs_and_nothing_else() {
    let truth = survey(&SOLID.replace("1300.0", "1350.0"), "");
    // A first step too long for the misfit to fall, so that the first search shortens it.
    let cfg = survey(SOLID, "initial_step = 0.2\nmax_step = 0.2");
    let settings = cfg.inversion.clone().unwrap();
    let make = || {
        let observed = vec![recorded(&truth)];
        Inversion::new(&cfg, start(&cfg), observed, &settings, Compute::Cpu).unwrap()
    };
    let runs = |inv: &Inversion| {
        let work = inv.runner.work.lock().unwrap();
        (work.forward, work.gradients)
    };
    let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
    let state = |inv: &Inversion| {
        let m = &inv.model;
        let model: Vec<u32> = [&m.vp, &m.vs, &m.rho]
            .into_iter()
            .flatten()
            .map(|v| v.to_bits())
            .collect();
        let pairs: Vec<_> = inv
            .lbfgs
            .pairs
            .iter()
            .map(|(s, y)| (bits(s), bits(y)))
            .collect();
        let preconditioner = inv.preconditioner.values.as_deref().map(bits);
        let history = format!("{:?}", inv.history);
        (
            (bits(&inv.x), bits(&inv.g), inv.misfit.to_bits()),
            (model, pairs, preconditioner, history),
        )
    };
    // Whether the next search's first trial is a gradient run.
    let eager = |inv: &Inversion| inv.full_steps && !inv.lbfgs.is_empty();
    let (mut plain, mut ruled, mut always) = (make(), make(), make());
    assert!(ruled.full_steps && !eager(&ruled));
    let (mut saved, mut spent, mut held_back) = (0, 0, 0);
    for _ in 0..7 {
        plain.full_steps = false;
        always.full_steps = true;
        let (scaled, was, held) = (!ruled.lbfgs.is_empty(), eager(&ruled), ruled.full_steps);
        assert_eq!(eager(&always), scaled);
        let before = [runs(&plain), runs(&ruled), runs(&always)];
        let it = plain.iterate().unwrap().expect("a step");
        ruled.iterate().unwrap().expect("a step");
        always.iterate().unwrap().expect("a step");
        assert!(state(&plain) == state(&ruled), "iteration {}", it.iteration);
        assert!(
            state(&plain) == state(&always),
            "iteration {}",
            it.iteration
        );
        let since = |inv: &Inversion, before: (usize, usize)| {
            let now = runs(inv);
            (now.0 - before.0, now.1 - before.1)
        };
        // A forward run a trial and the gradient where the search ends; with the first
        // trial a gradient run, its forward run saved, or a gradient run more.
        let took = |eager: bool| match (eager, it.trials) {
            (false, trials) => (trials, 1),
            (true, 1) => (0, 1),
            (true, trials) => (trials - 1, 2),
        };
        assert_eq!(since(&plain, before[0]), took(false));
        assert_eq!(since(&always, before[2]), took(scaled));
        assert_eq!(since(&ruled, before[1]), took(was));
        // The rule learns from the steps the pairs scaled alone.
        let learnt = if scaled && !it.restarted {
            it.trials == 1
        } else {
            held
        };
        assert_eq!(ruled.full_steps, learnt, "iteration {}", it.iteration);
        saved += usize::from(was && it.trials == 1);
        spent += usize::from(was && it.trials > 1);
        held_back += usize::from(scaled && !was);
    }
    assert!(
        saved > 0 && spent > 0 && held_back > 0,
        "{saved} saved, {spent} spent, {held_back} held back: {:?}",
        plain.history
    );
    // A new stage starts from a guess, with none of its steps shortened.
    assert!(!ruled.lbfgs.is_empty());
    ruled.full_steps = false;
    ruled.begin_stage(0).unwrap();
    assert!(ruled.full_steps && !eager(&ruled));
}

/// vs stays zero in a water layer; the time step and the layers are fixed at the start's;
/// the illumination preconditions every unknown.
#[test]
fn keeps_fluids_fluid_and_the_time_step_and_layers_fixed() {
    let water = "[[model.layer]]\ntop = 0.0\nvp = 1500.0\nvs = 0.0\nrho = 1000.0\n\
                 [[model.layer]]\ntop = 30.0\nvp = 2000.0\nvs = 1300.0\nrho = 2000.0";
    let cfg = survey(water, r#"parameters = ["vs", "vp"]"#);
    let inv = setup(&cfg).unwrap();
    let interior = 8 * 8 * 10; // 16 - 2·4 by 16 - 2·4 by 14 - 4 nodes
    let fluid = 8 * 8 * 3; // z = 0, 10, 20 m
    assert_eq!(inv.unknowns(), (interior - fluid) + interior);
    let shot = &inv.shots[0].config;
    assert_eq!(shot.time.dt, Some(1e-3));
    // The start's fastest node: band-limited layers overshoot past the rock's 2000 m/s
    // beside the water.
    let fastest = start(&cfg).vp_range()[1];
    assert!(fastest > 2000.0, "{fastest}");
    assert_eq!(shot.boundary.pml_vp_max, Some(fastest));
    let p = inv.preconditioner.values.as_ref().unwrap();
    assert_eq!(p.len(), inv.unknowns());
    assert!(p.iter().all(|&v| v.is_finite() && v > 0.0));
    // Pushed hard, vs in the fluid stays 0 and the model stays valid.
    let mut x = vec![0.5; inv.unknowns()];
    inv.unknowns.project(&inv.model, &mut x);
    let m = inv.unknowns.model_at(&inv.model, &x);
    assert!(m.vs[..16 * 16 * 3].iter().all(|&v| v == 0.0));
    m.validate().unwrap();
}

/// With `fixed_fluids` nothing changes in the water, however deep, and the rock's
/// unknowns are those it had.
#[test]
fn fixed_fluids_hold_the_water() {
    let water = "[[model.layer]]\ntop = 0.0\nvp = 1500.0\nvs = 0.0\nrho = 1000.0\n\
                 [[model.layer]]\ntop = 30.0\nvp = 2000.0\nvs = 1300.0\nrho = 2000.0";
    let parameters = r#"parameters = ["vs", "vp", "rho"]"#;
    let free = setup(&survey(water, parameters)).unwrap();
    let cfg = survey(water, &format!("{parameters}\nfixed_fluids = true"));
    let inv = setup(&cfg).unwrap();
    let interior = 8 * 8 * 10;
    let fluid = 8 * 8 * 3; // z = 0, 10, 20 m
    assert_eq!(free.unknowns(), (interior - fluid) + 2 * interior);
    assert_eq!(inv.unknowns(), 3 * (interior - fluid));
    let mut x = vec![0.5; inv.unknowns()];
    inv.unknowns.project(&inv.model, &mut x);
    let m = inv.unknowns.model_at(&inv.model, &x);
    let water = 16 * 16 * 3;
    let s = start(&cfg);
    assert_eq!(m.vp[..water], s.vp[..water]);
    assert_eq!(m.rho[..water], s.rho[..water]);
    assert!(m.vs[..water].iter().all(|&v| v == 0.0));
    assert!(
        m.vp[water..]
            .iter()
            .zip(&s.vp[water..])
            .any(|(a, b)| a != b)
    );
    m.validate().unwrap();
}

/// `source_taper` multiplies each unknown's preconditioner by sin²(π d / 2r) within r of
/// the source, d the node's distance from it: nothing at the source's own node, the
/// preconditioner as it was from r out. Without other factors the preconditioner is the
/// taper alone.
#[test]
fn the_source_taper_tapers_the_preconditioner() {
    let r = 30.0;
    let taper = |n: usize| {
        let [i, j, k] = [n % 16, (n / 16) % 16, n / (16 * 16)];
        let d = ((i as f64 * 10.0 - 80.0).powi(2)
            + (j as f64 * 10.0 - 80.0).powi(2)
            + (k as f64 * 10.0 - 60.0).powi(2))
        .sqrt();
        if d < r {
            maths::sin(std::f64::consts::FRAC_PI_2 * d / r).powi(2)
        } else {
            1.0
        }
    };
    let parameters = r#"parameters = ["vs", "rho"]"#;
    let lit = setup(&survey(SOLID, parameters)).unwrap();
    let tapered = format!("{parameters}\nsource_taper = {r}");
    let inv = setup(&survey(SOLID, &tapered)).unwrap();
    let bare = setup(&survey(SOLID, &format!("{tapered}\nprecondition = false"))).unwrap();
    assert!(
        setup(&survey(
            SOLID,
            &format!("{parameters}\nprecondition = false")
        ))
        .unwrap()
        .preconditioner
        .values
        .is_none()
    );
    let (p, q, t) = (
        lit.preconditioner.values.as_ref().unwrap(),
        inv.preconditioner.values.as_ref().unwrap(),
        bare.preconditioner.values.as_ref().unwrap(),
    );
    let (mut at_source, mut inside, mut outside) = (0, 0, 0);
    for (_, nodes, range) in inv.unknowns.parts() {
        for (&n, u) in nodes.iter().zip(range) {
            let w = taper(n);
            assert!((t[u] - w).abs() <= 1e-15, "{n}: {} {w}", t[u]);
            assert!(
                (q[u] - p[u] * w).abs() <= 1e-12 * p[u],
                "{n}: {} {}",
                q[u],
                p[u]
            );
            if w == 0.0 {
                at_source += 1;
            } else if w == 1.0 {
                outside += 1;
            } else {
                inside += 1;
            }
        }
    }
    // Two parameters, each at the source's node and at the 92 nodes less than three
    // spacings from it: 6 at one, 12 at √2, 8 at √3, 6 at 2, 24 at √5, 24 at √6 and 12 at
    // √8 spacings, all of them free.
    assert_eq!(
        (at_source, inside),
        (2, 2 * (6 + 12 + 8 + 6 + 24 + 24 + 12))
    );
    assert!(outside > inside);
    let refused = setup(&survey(SOLID, "source_taper = 0.0")).err().unwrap();
    assert!(refused.to_string().contains("source_taper"), "{refused}");
}

/// Only the depths from `fixed_above` down to `fixed_below` are free, `fixed_below`'s own
/// excluded; a `fixed_below` that leaves nothing free is refused.
#[test]
fn frees_only_the_depths_between_the_fixed_ones() {
    let cfg = survey(
        SOLID,
        "parameters = [\"vs\"]\nfixed_above = 20.0\nfixed_below = 50.0",
    );
    let inv = setup(&cfg).unwrap();
    assert_eq!(inv.unknowns(), 8 * 8 * 3); // z = 20, 30 and 40 m
    let (_, nodes) = &inv.unknowns.free[0];
    assert!(nodes.iter().all(|&n| (2..5).contains(&(n / (16 * 16)))));
    let none = survey(SOLID, "fixed_above = 50.0\nfixed_below = 50.0");
    let msg = format!("{:#}", setup(&none).err().unwrap());
    assert!(msg.contains("nothing is free"), "{msg}");
}

/// The gradient on the grid: the unknowns' gradient at the free nodes, zero elsewhere, and
/// nothing for a parameter that isn't inverted.
#[test]
fn puts_the_gradient_on_the_grid() {
    let cfg = survey(SOLID, r#"parameters = ["vs"]"#);
    let truth = survey(&SOLID.replace("1300.0", "1350.0"), "");
    let settings = cfg.inversion.clone().unwrap();
    let inv = Inversion::new(
        &cfg,
        start(&cfg),
        vec![recorded(&truth)],
        &settings,
        Compute::Cpu,
    )
    .unwrap();
    let g = inv.gradient_of(Parameter::Vs).unwrap();
    assert_eq!(g.len(), inv.model.grid.interior_len());
    let (_, nodes) = &inv.unknowns.free[0];
    let free: f64 = nodes.iter().map(|&n| (g[n] as f64).abs()).sum();
    assert!(free > 0.0);
    let outside: f32 = (0..g.len())
        .filter(|n| nodes.binary_search(n).is_err())
        .map(|n| g[n].abs())
        .sum();
    assert_eq!(outside, 0.0);
    for (i, &n) in nodes.iter().enumerate() {
        assert_eq!(g[n], inv.g[i] as f32);
    }
    assert!(inv.gradient_of(Parameter::Vp).is_none());
}

/// The Hessian's products, Gauss–Newton's and the full one's at a residual, and the
/// Gauss–Newton diagonal's probes on a device are the CPU's bit for bit, with checkpoints
/// replayed on both, in a model that attenuates too; and so are the probes with the
/// forward wavefield rebuilt on both, where `reconstruct = true` is written: they are
/// gradient runs as the shots' are. (Until 2026-12-22 a device's probes replayed whatever
/// it said, so its preconditioner then wasn't the CPU's.)
#[cfg(unix)]
#[test]
fn the_hessians_products_and_probes_on_the_kernels_are_the_cpus_bit_for_bit() {
    for quality in ["", "\nqp = 50.0\nqs = 30.0"] {
        let cfg = survey(
            &format!("{SOLID}{quality}\n[scheme]\norder = 4"),
            "parameters = [\"vp\", \"vs\", \"rho\"]\nfixed_above = 20.0\nreconstruct = false",
        );
        let mut model = start(&cfg);
        model.vs.iter_mut().for_each(|v| *v *= 0.95);
        model.rho.iter_mut().for_each(|v| *v *= 0.97);
        fn host() -> Result<Box<dyn crate::cuda::Device>> {
            Ok(Box::new(crate::cuda::Host::build()?))
        }
        let settings = cfg.inversion.clone().unwrap();
        let on = |compute, settings: &InversionConfig| {
            Inversion::new(&cfg, model.clone(), vec![recorded(&cfg)], settings, compute).unwrap()
        };
        let (cpu, device) = (
            on(Compute::Cpu, &settings),
            on(Compute::Device(host), &settings),
        );
        let mut rng = 5u64;
        let u: Vec<f64> = (0..cpu.unknowns())
            .map(|_| (splitmix64(&mut rng) >> 11) as f64 / (1u64 << 53) as f64)
            .collect();
        let bits = |v: Vec<f64>| v.into_iter().map(f64::to_bits).collect::<Vec<_>>();
        let gauss_newton =
            |inv: &Inversion| bits(inv.gauss_newton_product(&inv.model, &u).unwrap());
        let full = |inv: &Inversion| bits(inv.hessian_product(&inv.model, &u).unwrap());
        let diagonal =
            |inv: &Inversion| bits(inv.gauss_newton_diagonal(&inv.model, 2, 3).unwrap().0);
        assert!(
            gauss_newton(&cpu) == gauss_newton(&device),
            "Gauss–Newton's products{quality}"
        );
        let product = full(&cpu);
        assert!(product != gauss_newton(&cpu), "no residual to compare with");
        assert!(product == full(&device), "the full products{quality}");
        let replayed = diagonal(&cpu);
        assert!(
            replayed == diagonal(&device),
            "the probes' diagonal{quality}"
        );
        // A step back has no mechanisms' memory to undo, so only without attenuation.
        if quality.is_empty() {
            let rebuilding = InversionConfig {
                reconstruct: Some(true),
                ..settings.clone()
            };
            let (cpu, device) = (
                on(Compute::Cpu, &rebuilding),
                on(Compute::Device(host), &rebuilding),
            );
            assert_eq!(device.strategy(), Strategy::Reconstruct { segment: None });
            let rebuilt = diagonal(&cpu);
            assert!(rebuilt != replayed, "no drift to tell the two ways apart");
            assert!(
                rebuilt == diagonal(&device),
                "the probes' diagonal, rebuilt"
            );
        }
    }
}

/// On a device the inversion takes the CPU's steps bit for bit: the misfits, the
/// gradients and the models, here on the GPU's kernels run by this CPU and, where there
/// is one, by an OpenCL driver, with water so the free surface, the fluid and the sponge
/// all act. On a device the gradient runs replay checkpoints unless `reconstruct = true`
/// is written, and then they rebuild from the band as the CPU's do by default, bit for
/// bit.
#[cfg(unix)]
#[test]
fn an_inversion_on_the_kernels_is_the_cpus_bit_for_bit() {
    let water = |vs: &str| {
        format!(
            "[[model.layer]]\ntop = 0.0\nvp = 1500.0\nvs = 0.0\nrho = 1000.0\n\
             [[model.layer]]\ntop = 30.0\nvp = 2000.0\nvs = {vs}\nrho = 2000.0"
        )
    };
    let truth = survey(&water("1350.0"), "");
    let run = |compute: Compute, extra: &str| {
        let cfg = survey(
            &water("1300.0"),
            &format!("parameters = [\"vp\", \"vs\"]\n{extra}"),
        );
        let settings = cfg.inversion.clone().unwrap();
        let mut inv = Inversion::new(
            &cfg,
            start(&cfg),
            vec![recorded(&truth)],
            &settings,
            compute,
        )
        .unwrap();
        let mut misfits = vec![inv.misfit()];
        for _ in 0..2 {
            misfits.push(inv.iterate().unwrap().expect("a step").misfit);
        }
        let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        let g: Vec<u64> = inv.g.iter().map(|x| x.to_bits()).collect();
        (
            inv.strategy(),
            misfits,
            g,
            bits(&inv.model.vp),
            bits(&inv.model.vs),
        )
    };
    fn host() -> Result<Box<dyn crate::cuda::Device>> {
        Ok(Box::new(crate::cuda::Host::build()?))
    }
    let (on_cpu, misfits, g, vp, vs) = run(Compute::Cpu, "reconstruct = false");
    let (on_device, misfits_d, g_d, vp_d, vs_d) = run(Compute::Device(host), "");
    assert_eq!(on_cpu, Strategy::Checkpoints { every: None });
    assert_eq!(on_device, on_cpu);
    assert!(misfits[2] < misfits[0], "{misfits:?}");
    assert_eq!(misfits, misfits_d);
    assert!(g == g_d && vp == vp_d && vs == vs_d);
    let (rebuilt, misfits_r, g_r, vp_r, vs_r) = run(Compute::Cpu, "");
    let (rebuilt_d, misfits_rd, g_rd, vp_rd, vs_rd) =
        run(Compute::Device(host), "reconstruct = true");
    assert_eq!(rebuilt, Strategy::Reconstruct { segment: None });
    assert_eq!(rebuilt_d, rebuilt);
    assert_eq!(misfits_r, misfits_rd);
    assert!(g_r == g_rd && vp_r == vp_rd && vs_r == vs_rd);
    // And through an OpenCL driver, where one computes in double precision.
    fn opencl() -> Result<Box<dyn crate::cuda::Device>> {
        Ok(Box::new(crate::cuda::OpenCl::open_any()?))
    }
    let required = std::env::var_os(crate::cuda::REQUIRE_OPENCL).is_some();
    match crate::cuda::OpenCl::open_any() {
        Ok(device) if crate::cuda::Device::doubles(&device) && device.exact() => {
            eprintln!("and on {}", crate::cuda::Device::name(&device));
            drop(device);
            let (_, misfits_o, g_o, vp_o, vs_o) = run(Compute::Device(opencl), "");
            assert_eq!(misfits, misfits_o);
            assert!(g == g_o && vp == vp_o && vs == vs_o);
        }
        Ok(device) => eprintln!(
            "{} can't make the CPU's bits, skipped",
            crate::cuda::Device::name(&device)
        ),
        Err(e) if required => panic!("no OpenCL: {e:#}"),
        Err(e) => eprintln!("no OpenCL device to test on, skipped: {e:#}"),
    }
}

/// On a device an inversion holds at most one shot's gradient at a time, as its memory
/// plan says ([`crate::memory::Inversions::gpu_device`]): each run, a gradient or a
/// line-search trial, opens the device afresh and lets it go when done. Counted here on
/// the GPU's kernels run by this CPU, less the operators' weights and readings the plan
/// leaves out ([`crate::cuda::unplanned_gradient_bytes`]).
#[cfg(unix)]
#[test]
fn an_inversion_holds_a_shots_gradient_at_a_time_on_the_device() {
    use std::sync::Mutex;
    use std::sync::atomic::AtomicUsize;
    static RUNS: Mutex<Vec<Arc<AtomicUsize>>> = Mutex::new(Vec::new());
    fn counted() -> Result<Box<dyn crate::cuda::Device>> {
        let bytes = Arc::new(AtomicUsize::new(0));
        RUNS.lock().unwrap().push(bytes.clone());
        let device = crate::cuda::Host::build()?;
        Ok(Box::new(crate::cuda::Counting {
            device,
            bytes,
            capacity: None,
        }))
    }
    // Without attenuation and with it, where the adjoint run keeps its relaxed strain
    // on the device besides.
    for (qp, qs) in [("", ""), ("qp = 300.0\n", "qp = 50.0\nqs = 35.0\n")] {
        let layers = |vs: &str| {
            format!(
                "[[model.layer]]\ntop = 0.0\nvp = 1500.0\nvs = 0.0\nrho = 1000.0\n{qp}\
                 [[model.layer]]\ntop = 30.0\nvp = 2000.0\nvs = {vs}\nrho = 2000.0\n{qs}\
                 [[source]]\nposition = [60.0, 70.0, 60.0]\nexplosion = 1e12\n\
                 wavelet = {{ kind = \"ricker\", frequency = 25.0 }}"
            )
        };
        RUNS.lock().unwrap().clear();
        let truth = survey(&layers("1350.0"), "");
        let observed = (0..2).map(|s| recorded(&truth.shot(s).unwrap())).collect();
        let cfg = survey(&layers("1300.0"), "parameters = [\"vp\", \"vs\"]");
        let settings = cfg.inversion.clone().unwrap();
        let compute = Compute::Device(counted);
        let mut inv = Inversion::new(&cfg, start(&cfg), observed, &settings, compute).unwrap();
        inv.iterate().unwrap().expect("a step");
        let planned = crate::memory::preview(&cfg, crate::model::Files::Dir(Path::new(".")))
            .unwrap()
            .memory
            .invert
            .unwrap()
            .gpu_device;
        let unplanned: Vec<_> = inv
            .shots
            .iter()
            .map(|shot| {
                let sim = Simulation::with_model(&shot.config, inv.model.clone()).unwrap();
                crate::cuda::unplanned_gradient_bytes(&sim)
            })
            .collect();
        assert_eq!(unplanned[0], unplanned[1], "the shots' operators differ");
        let (weights, readings) = unplanned[0];
        let runs: Vec<usize> = RUNS
            .lock()
            .unwrap()
            .iter()
            .map(|b| b.load(Ordering::Relaxed))
            .collect();
        // The device opened to name it, the start's two gradients, a trial and two more.
        assert!(runs.len() >= 6, "{runs:?}");
        let most = runs.iter().max().unwrap();
        let receivers = crate::memory::GPU_RECEIVER_BUFFER as usize;
        assert_eq!(
            most - weights - readings + receivers,
            planned as usize,
            "{qs:?}"
        );
    }
}

/// Shots spread over workers give the inversion on one bit for bit, whichever worker
/// takes which shot: here the CPU, the GPU's kernels run by this CPU, and a worker
/// answering through pipes as `vibe-rations worker` does. A worker's failed job leaves it
/// ready for the next.
#[cfg(unix)]
#[test]
fn shots_spread_over_workers_invert_as_on_one_bit_for_bit() {
    use crate::shots::{Remote, serve};
    let layers = |vs: &str| {
        format!(
            "[[model.layer]]\ntop = 0.0\nvp = 1500.0\nvs = 0.0\nrho = 1000.0\n\
             [[model.layer]]\ntop = 30.0\nvp = 2000.0\nvs = {vs}\nrho = 2000.0\n\
             [[source]]\nposition = [60.0, 70.0, 60.0]\nexplosion = 1e12\n\
             wavelet = {{ kind = \"ricker\", frequency = 25.0 }}\n\
             [[source]]\nposition = [100.0, 90.0, 70.0]\nexplosion = 1e12\n\
             wavelet = {{ kind = \"ricker\", frequency = 25.0 }}"
        )
    };
    let truth = survey(&layers("1350.0"), "");
    let observed = || (0..3).map(|s| recorded(&truth.shot(s).unwrap())).collect();
    fn host() -> Result<Box<dyn crate::cuda::Device>> {
        Ok(Box::new(crate::cuda::Host::build()?))
    }
    let piped = || {
        let (from_worker, to_inversion) = std::io::pipe().unwrap();
        let (from_inversion, to_worker) = std::io::pipe().unwrap();
        std::thread::spawn(move || {
            serve(from_inversion, to_inversion, Compute::Cpu, "a thread").unwrap()
        });
        let remote = Remote::over("a thread", Box::new(from_worker), Box::new(to_worker));
        remote.unwrap()
    };
    let run = |compute: Compute, others: Vec<Worker>, extra: &str| {
        let cfg = survey(
            &layers("1300.0"),
            &format!("parameters = [\"vp\", \"vs\"]\n{extra}"),
        );
        let settings = cfg.inversion.clone().unwrap();
        let mut inv = Inversion::new(
            &cfg,
            start(&cfg),
            observed(),
            &settings,
            Placement { compute, others },
        )
        .unwrap();
        let mut misfits = vec![inv.misfit()];
        for _ in 0..2 {
            misfits.push(inv.iterate().unwrap().expect("a step").misfit);
        }
        let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        let g: Vec<u64> = inv.g.iter().map(|x| x.to_bits()).collect();
        let strategy = inv.strategy();
        (
            strategy,
            misfits,
            g,
            bits(&inv.model.vp),
            bits(&inv.model.vs),
        )
    };
    let alone = run(Compute::Cpu, Vec::new(), "reconstruct = false");
    assert!(alone.1[2] < alone.1[0], "{:?}", alone.1);
    let device = Worker::Here(Compute::Device(host));
    let spread = run(
        Compute::Cpu,
        vec![device, Worker::Process(Box::new(piped()))],
        "",
    );
    assert_eq!(spread, alone);
    let cpu = Worker::Here(Compute::Cpu);
    let spread = run(
        Compute::Device(host),
        vec![Worker::Process(Box::new(piped())), cpu],
        "",
    );
    assert_eq!(spread, alone);

    // A job that fails, here for a grid that isn't the model's, is reported, and the
    // worker takes the next.
    let worker = Worker::Process(Box::new(piped()));
    let shot = truth.shot(1).unwrap();
    let model = start(&shot);
    let mut wrong = shot.clone();
    wrong.grid.points[0] += 1;
    let e = worker.forward(&wrong, &model, 7).unwrap_err();
    assert!(format!("{e:#}").contains("grid"), "{e:#}");
    let traces = worker.forward(&shot, &model, 7).unwrap();
    let here = Worker::Here(Compute::Cpu)
        .forward(&shot, &model, 0)
        .unwrap();
    assert_eq!(traces, here);
}

/// A model that attenuates is inverted with Qp and Qs held: its gradient runs replay
/// checkpoints whatever else runs beside them (a step there can't be taken back, so
/// `reconstruct = true` is refused in words), the misfit falls, and spread over the CPU
/// and a worker answering through pipes, which is sent what the model loses with its
/// speeds, it is the inversion on one bit for bit; and so it is on the GPU's kernels,
/// run here by this CPU, alone or beside the CPU.
#[cfg(unix)]
#[test]
fn a_model_that_attenuates_is_inverted_replayed_and_over_workers_bit_for_bit() {
    use crate::shots::{Remote, serve};
    let layers = |vs: &str| {
        format!(
            "[[model.layer]]\ntop = 0.0\nvp = 1500.0\nvs = 0.0\nrho = 1000.0\nqp = 300.0\n\
             [[model.layer]]\ntop = 30.0\nvp = 2000.0\nvs = {vs}\nrho = 2000.0\n\
             qp = 50.0\nqs = 35.0\n\
             [[source]]\nposition = [60.0, 70.0, 60.0]\nexplosion = 1e12\n\
             wavelet = {{ kind = \"ricker\", frequency = 25.0 }}\n\
             [[source]]\nposition = [100.0, 90.0, 70.0]\nexplosion = 1e12\n\
             wavelet = {{ kind = \"ricker\", frequency = 18.0 }}"
        )
    };
    let truth = survey(&layers("1350.0"), "");
    let observed = || (0..3).map(|s| recorded(&truth.shot(s).unwrap())).collect();
    let piped = || {
        let (from_worker, to_inversion) = std::io::pipe().unwrap();
        let (from_inversion, to_worker) = std::io::pipe().unwrap();
        std::thread::spawn(move || {
            serve(from_inversion, to_inversion, Compute::Cpu, "a thread").unwrap()
        });
        let remote = Remote::over("a thread", Box::new(from_worker), Box::new(to_worker));
        remote.unwrap()
    };
    let set_up = |compute: Compute, others: Vec<Worker>, extra: &str| {
        let cfg = survey(
            &layers("1300.0"),
            &format!("parameters = [\"vp\", \"vs\"]\n{extra}"),
        );
        let settings = cfg.inversion.clone().unwrap();
        Inversion::new(
            &cfg,
            start(&cfg),
            observed(),
            &settings,
            Placement { compute, others },
        )
    };
    let run = |compute: Compute, others: Vec<Worker>| {
        let mut inv = set_up(compute, others, "").unwrap();
        assert_eq!(inv.strategy(), Strategy::Checkpoints { every: None });
        // Every shot steps the survey's medium, whatever its own wavelet.
        let (band, reference) = inv.shots[0].config.attenuation_band().unwrap();
        assert!(band[1] > 60.0 && reference == 25.0, "{band:?}, {reference}");
        for shot in &inv.shots {
            assert_eq!(shot.config.attenuation_band().unwrap(), (band, reference));
        }
        assert!(inv.model.loss.is_some());
        let mut misfits = vec![inv.misfit()];
        for _ in 0..2 {
            misfits.push(inv.iterate().unwrap().expect("a step").misfit);
        }
        // What the model loses is held, not inverted.
        assert_eq!(inv.model.loss, inv.unknowns.start.loss);
        let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        let g: Vec<u64> = inv.g.iter().map(|x| x.to_bits()).collect();
        (misfits, g, bits(&inv.model.vp), bits(&inv.model.vs))
    };
    let alone = run(Compute::Cpu, Vec::new());
    assert!(
        alone.0[2] < alone.0[1] && alone.0[1] < alone.0[0],
        "{:?}",
        alone.0
    );
    let cpu = || Worker::Here(Compute::Cpu);
    let spread = run(
        Compute::Cpu,
        vec![Worker::Process(Box::new(piped())), cpu()],
    );
    assert_eq!(spread, alone);
    fn host() -> Result<Box<dyn crate::cuda::Device>> {
        Ok(Box::new(crate::cuda::Host::build()?))
    }
    assert_eq!(run(Compute::Device(host), Vec::new()), alone);
    assert_eq!(run(Compute::Device(host), vec![cpu()]), alone);

    let refused = |inversion: Result<Inversion>| format!("{:#}", inversion.err().unwrap());
    for compute in [Compute::Cpu, Compute::Device(host)] {
        let rebuilt = refused(set_up(compute, Vec::new(), "reconstruct = true"));
        assert!(rebuilt.contains("can't be taken back"), "{rebuilt}");
        assert!(rebuilt.contains("reconstruct = true"), "{rebuilt}");
    }
}

/// The quality factors as unknowns beside the speeds, in a model whose solid starts with
/// other Qp and Qs than the data's: the misfit falls, what the model loses moves, and
/// the inversion is the same bit for bit alone on the CPU, spread over the CPU and a
/// worker answering through pipes (which sends the gradient for 1/Qp and 1/Qs back with
/// the rest), and on the GPU's kernels, run here by this CPU.
#[cfg(unix)]
#[test]
fn the_quality_factors_are_inverted_over_workers_and_on_the_kernels_bit_for_bit() {
    use crate::shots::{Remote, serve};
    let layers = |vs: &str, qp: &str, qs: &str| {
        format!(
            "[[model.layer]]\ntop = 0.0\nvp = 1500.0\nvs = 0.0\nrho = 1000.0\nqp = 300.0\n\
             [[model.layer]]\ntop = 30.0\nvp = 2000.0\nvs = {vs}\nrho = 2000.0\n\
             qp = {qp}\nqs = {qs}\n\
             [[source]]\nposition = [60.0, 70.0, 60.0]\nexplosion = 1e12\n\
             wavelet = {{ kind = \"ricker\", frequency = 25.0 }}\n\
             [[source]]\nposition = [100.0, 90.0, 70.0]\nexplosion = 1e12\n\
             wavelet = {{ kind = \"ricker\", frequency = 18.0 }}"
        )
    };
    let truth = survey(&layers("1350.0", "30.0", "20.0"), "");
    let observed = || (0..3).map(|s| recorded(&truth.shot(s).unwrap())).collect();
    let piped = || {
        let (from_worker, to_inversion) = std::io::pipe().unwrap();
        let (from_inversion, to_worker) = std::io::pipe().unwrap();
        std::thread::spawn(move || {
            serve(from_inversion, to_inversion, Compute::Cpu, "a thread").unwrap()
        });
        let remote = Remote::over("a thread", Box::new(from_worker), Box::new(to_worker));
        remote.unwrap()
    };
    let run = |compute: Compute, others: Vec<Worker>| {
        let cfg = survey(
            &layers("1300.0", "50.0", "35.0"),
            "parameters = [\"vp\", \"vs\", \"qp\", \"qs\"]",
        );
        let settings = cfg.inversion.clone().unwrap();
        let mut inv = Inversion::new(
            &cfg,
            start(&cfg),
            observed(),
            &settings,
            Placement { compute, others },
        )
        .unwrap();
        assert_eq!(inv.strategy(), Strategy::Checkpoints { every: None });
        // Qs has no unknown in the water, Qp has one at every free node.
        let nodes = |p: Parameter| {
            inv.unknowns
                .free
                .iter()
                .find(|(q, _)| *q == p)
                .unwrap()
                .1
                .len()
        };
        assert!(nodes(Parameter::Qs) < nodes(Parameter::Qp));
        assert_eq!(nodes(Parameter::Qs), nodes(Parameter::Vs));
        let mut misfits = vec![inv.misfit()];
        for _ in 0..2 {
            misfits.push(inv.iterate().unwrap().expect("a step").misfit);
        }
        let (now, before) = (
            inv.model.loss.clone().unwrap(),
            inv.unknowns.start.loss.clone().unwrap(),
        );
        assert!(now.p != before.p && now.s != before.s);
        inv.model.validate().unwrap();
        let bits = |v: &[f32]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        let g: Vec<u64> = inv.g.iter().map(|x| x.to_bits()).collect();
        (
            misfits,
            g,
            [&inv.model.vp, &inv.model.vs, &now.p, &now.s].map(|v| bits(v)),
        )
    };
    let alone = run(Compute::Cpu, Vec::new());
    assert!(
        alone.0[2] < alone.0[1] && alone.0[1] < alone.0[0],
        "{:?}",
        alone.0
    );
    let cpu = || Worker::Here(Compute::Cpu);
    let spread = run(
        Compute::Cpu,
        vec![Worker::Process(Box::new(piped())), cpu()],
    );
    assert_eq!(spread, alone);
    fn host() -> Result<Box<dyn crate::cuda::Device>> {
        Ok(Box::new(crate::cuda::Host::build()?))
    }
    assert_eq!(run(Compute::Device(host), Vec::new()), alone);
    assert_eq!(run(Compute::Device(host), vec![cpu()]), alone);
}

/// What a quality factor as an unknown needs is asked for in words before any wave is
/// computed: a model that attenuates, a range of Q from 5 up with the start inside it,
/// a range where the start loses nothing; and the Hessian's products and probes, made
/// for vp, vs and ρ, refuse it.
#[test]
fn refuses_what_the_quality_factors_cannot_have() {
    let lossy = format!("{SOLID}\nqp = 60.0\nqs = 40.0");
    let e =
        |layers: &str, extra: &str| format!("{:#}", setup(&survey(layers, extra)).err().unwrap());
    let msg = e(SOLID, r#"parameters = ["vs", "qs"]"#);
    assert!(msg.contains("doesn't attenuate"), "{msg}");
    let msg = e(&lossy, "parameters = [\"qp\"]\nqp_range = [3.0, 100.0]");
    assert!(msg.contains("5 or more"), "{msg}");
    let msg = e(&lossy, "parameters = [\"qp\"]\nqp_range = [80.0, inf]");
    assert!(msg.contains("outside [80, inf]"), "{msg}");
    let msg = e(&lossy, "parameters = [\"qs\"]\nqs_range = [50.0, 20.0]");
    assert!(msg.contains("smallest quality factor"), "{msg}");
    let msg = e(
        &format!("{SOLID}\nqp = 60.0"),
        "parameters = [\"qp\", \"qs\"]",
    );
    assert!(msg.contains("loses nothing through qs"), "{msg}");
    // Given a range, shear may come to lose where it lost nothing.
    let inv = setup(&survey(
        &format!("{SOLID}\nqp = 60.0"),
        "parameters = [\"qs\"]\nqs_range = [20.0, inf]",
    ))
    .unwrap();
    assert_eq!(inv.unknowns.bounds, vec![[0.0, 0.05]]);
}

/// The impedances or the Lamé parameters as unknowns, with ρ or without it: the model
/// they describe is their family's ([`Family::velocities`]), the start's bit for bit at
/// zero; the gradient is the derivative of the misfit; the Gauss–Newton product is the
/// velocities' through the change of variables, Rᵀ H R with R its relative Jacobian at
/// each node; and the full product is the gradient's derivative, which needs the change
/// of variables' own curvature. The start differs from the model that recorded the data,
/// so the residual and the gradient aren't zero.
///
/// Measured (2026-12-22): the gradient within 7.6e-7 (Ip, Is, ρ), 4.9e-6 (λ, μ, ρ) and
/// 7.4e-6 (Ip, Is) of extrapolated differences at h = 1e-2; the Gauss–Newton product the
/// velocities' through R to 2e-16, the Born runs' sources being the same numbers; the
/// full product the gradient's extrapolated differences to 4.1e-6, 8.5e-6 and 6.9e-6, and
/// without the change of variables' curvature 2.9e-2 (Ip, Is, ρ).
#[test]
fn inverts_the_impedances_and_the_lame_parameters() {
    let layers = format!("{SOLID}\n[scheme]\norder = 4");
    let settings = |parameters: &str| {
        format!("parameters = {parameters}\nfixed_above = 20.0\nreconstruct = false")
    };
    let cfg = survey(&layers, &settings(r#"["vp", "vs", "rho"]"#));
    let mut model = start(&cfg);
    model.vp.iter_mut().for_each(|v| *v *= 0.98);
    model.vs.iter_mut().for_each(|v| *v *= 0.95);
    model.rho.iter_mut().for_each(|v| *v *= 0.97);
    let observed = recorded(&cfg);
    let new = |cfg: &Config| {
        let settings = cfg.inversion.clone().unwrap();
        Inversion::new(
            cfg,
            model.clone(),
            vec![observed.clone()],
            &settings,
            Compute::Cpu,
        )
        .unwrap()
    };
    let speeds = new(&cfg);
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let apart = |a: &[f64], b: &[f64]| {
        let d: Vec<f64> = a.iter().zip(b).map(|(a, b)| a - b).collect();
        (dot(&d, &d) / dot(b, b)).sqrt()
    };
    for parameters in [
        r#"["ip", "is", "rho"]"#,
        r#"["lambda", "mu", "rho"]"#,
        r#"["ip", "is"]"#,
    ] {
        let inv = new(&survey(&layers, &settings(parameters)));
        let family = inv.unknowns.family;
        assert_ne!(family, Family::Velocities);
        let n = inv.unknowns();
        assert_eq!(n % speeds.unknowns.free[0].1.len(), 0);
        // Zero is the start, and elsewhere the model is the family's.
        let at_zero = inv.unknowns.model_at(&inv.model, &vec![0.0; n]);
        assert_eq!(
            (&at_zero.vp, &at_zero.vs, &at_zero.rho),
            (&model.vp, &model.vs, &model.rho)
        );
        let x: Vec<f64> = (0..n).map(|i| 0.01 * ((i % 7) as f64 - 3.0)).collect();
        let moved = inv.unknowns.model_at(&inv.model, &x);
        for (node, at) in inv.unknowns.speeds_at() {
            let (q0, y) = inv.unknowns.family_at(node, at, &x);
            let v = family.velocities([0, 1, 2].map(|k| q0[k] * (1.0 + y[k])));
            assert_eq!(
                moved.medium(node),
                v.map(|v| v as f32 as f64),
                "{parameters}"
            );
        }

        // The gradient, down itself, against extrapolated differences of the misfit.
        let g = inv.evaluate(&model).unwrap().gradient;
        let largest = g.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        let u: Vec<f64> = g.iter().map(|v| -v / largest).collect();
        let along = |h: f64| {
            let x: Vec<f64> = u.iter().map(|u| h * u).collect();
            inv.unknowns.model_at(&inv.model, &x)
        };
        let misfit = |h: f64| inv.misfit_of(&along(h)).unwrap();
        let h = 1e-2;
        let [coarse, fine] = [h, h / 2.0].map(|h| (misfit(h) - misfit(-h)) / (2.0 * h));
        let predicted = dot(&g, &u);
        let gradient_error = ((4.0 * fine - coarse) / 3.0 - predicted).abs() / predicted.abs();

        // The Gauss–Newton product, through the change of variables, R v at each node.
        let three = parameters.contains("rho");
        let gauss_newton_error = if three {
            let mut w = vec![0.0; speeds.unknowns()];
            for (node, at) in inv.unknowns.speeds_at() {
                let r = family.relative_jacobian(model.medium(node), model.medium(node));
                let (_, v) = inv.unknowns.family_at(node, at, &u);
                let (_, into) = speeds
                    .unknowns
                    .speeds_at()
                    .find(|(n, _)| *n == node)
                    .unwrap();
                for (i, row) in r.iter().enumerate() {
                    w[into[i].unwrap()] = dot(row, &v);
                }
            }
            let hw = speeds.gauss_newton_product(&model, &w).unwrap();
            let mut through = vec![0.0; n];
            for (node, at) in inv.unknowns.speeds_at() {
                let r = family.relative_jacobian(model.medium(node), model.medium(node));
                let (_, from) = speeds
                    .unknowns
                    .speeds_at()
                    .find(|(n, _)| *n == node)
                    .unwrap();
                let hw = from.map(|a| hw[a.unwrap()]);
                for (k, a) in at.iter().enumerate() {
                    if let Some(a) = a {
                        through[*a] = (0..3).map(|i| r[i][k] * hw[i]).sum();
                    }
                }
            }
            apart(&inv.gauss_newton_product(&model, &u).unwrap(), &through)
        } else {
            0.0
        };

        // The full product against the gradient's extrapolated differences.
        let gradient_at = |h: f64| inv.evaluate(&along(h)).unwrap().gradient;
        let difference = |h: f64| -> Vec<f64> {
            let (plus, minus) = (gradient_at(h), gradient_at(-h));
            plus.iter()
                .zip(&minus)
                .map(|(p, m)| (p - m) / (2.0 * h))
                .collect()
        };
        let (coarse, fine) = (difference(h), difference(h / 2.0));
        let extrapolated: Vec<f64> = fine
            .iter()
            .zip(&coarse)
            .map(|(f, c)| (4.0 * f - c) / 3.0)
            .collect();
        let product_error = apart(&inv.hessian_product(&model, &u).unwrap(), &extrapolated);
        println!(
            "{parameters}: gradient {gradient_error:.1e}, Gauss–Newton through R \
             {gauss_newton_error:.1e}, full product {product_error:.1e}"
        );
        assert!(gradient_error < 3e-5, "{parameters}: {gradient_error}");
        assert!(
            gauss_newton_error < 1e-6,
            "{parameters}: {gauss_newton_error}"
        );
        assert!(product_error < 1e-4, "{parameters}: {product_error}");
    }
}

/// The bounds stay in vp, vs and ρ where the unknowns are another family's: a step past
/// vp's bound puts vp on it, with vs at or below vp/√2, and the unknowns of every other
/// node stay as they were, bit for bit. And the settings refuse what isn't one family's.
#[test]
fn bounds_the_impedances_and_lame_parameters_in_vp_vs_and_rho() {
    for parameters in [r#"["ip", "is", "rho"]"#, r#"["lambda", "mu"]"#] {
        let cfg = survey(
            SOLID,
            &format!("parameters = {parameters}\nvp_range = [1500.0, 2200.0]"),
        );
        let inv = setup(&cfg).unwrap();
        let n = inv.unknowns();
        let mut x: Vec<f64> = (0..n).map(|i| 1e-3 * ((i % 5) as f64 - 2.0)).collect();
        let (node, at) = inv.unknowns.speeds_at().nth(3).unwrap();
        x[at[0].unwrap()] = 2.0;
        let before = x.clone();
        inv.unknowns.project(&inv.model, &mut x);
        let model = inv.unknowns.model_at(&inv.model, &x);
        let [vp, vs, _] = model.medium(node);
        assert!((vp - 2200.0).abs() < 1e-3, "{parameters}: {vp}");
        assert!(vs <= vp / 2f64.sqrt() * (1.0 + 1e-6), "{parameters}: {vs}");
        for (other, at) in inv.unknowns.speeds_at() {
            if other != node {
                for a in at.into_iter().flatten() {
                    assert_eq!(x[a].to_bits(), before[a].to_bits(), "{parameters}");
                }
            }
        }
    }
    let e = |parameters: &str| {
        let cfg = survey(SOLID, &format!("parameters = {parameters}"));
        format!("{:#}", setup(&cfg).err().unwrap())
    };
    let msg = e(r#"["vp", "is", "rho"]"#);
    assert!(msg.contains("mixes parametrisations"), "{msg}");
    let msg = e(r#"["ip", "rho"]"#);
    assert!(msg.contains("ip and is are inverted together"), "{msg}");
    let msg = e(r#"["lambda", "mu", "qs"]"#);
    assert!(msg.contains("beside vp, vs and rho only"), "{msg}");
}

/// With `reconstruct` (the default) the gradient runs rebuild each forward wavefield
/// backwards instead of replaying it from checkpoints (`reconstruct = false`): the misfit is the same bit for bit (the forward runs are), and the
/// gradient and the step it leads to are the replay's up to single-precision round-off
/// (here 2.6 × 10⁻⁶ of the gradient's norm, 5.5 × 10⁻⁶ of the misfit after the step, and
/// at most 9.4 × 10⁻⁸ of a value of vs).
#[test]
fn rebuilding_the_wavefield_inverts_alike() {
    let truth = survey(&SOLID.replace("1300.0", "1350.0"), "");
    let run = |extra: &str| {
        let cfg = survey(SOLID, extra);
        let settings = cfg.inversion.clone().unwrap();
        let mut inv = Inversion::new(
            &cfg,
            start(&cfg),
            vec![recorded(&truth)],
            &settings,
            Compute::Cpu,
        )
        .unwrap();
        let (misfit, g) = (inv.misfit(), inv.g.clone());
        let it = inv.iterate().unwrap().expect("a step");
        (inv.strategy(), misfit, g, it.misfit, inv.model.vs.clone())
    };
    let (replayed, misfit, g, stepped, vs) = run("reconstruct = false");
    let (rebuilt, misfit_r, g_r, stepped_r, vs_r) = run("");
    assert_eq!(replayed, Strategy::Checkpoints { every: None });
    assert_eq!(rebuilt, Strategy::Reconstruct { segment: None });
    assert_eq!(misfit, misfit_r);
    let norm = |v: &mut dyn Iterator<Item = f64>| v.map(|x| x * x).sum::<f64>().sqrt();
    let off = norm(&mut g.iter().zip(&g_r).map(|(a, b)| a - b)) / norm(&mut g.iter().copied());
    assert!(off > 0.0 && off < 1e-5, "the gradients differ by {off:e}");
    assert!(
        ((stepped_r - stepped) / stepped).abs() < 2e-5,
        "{stepped} against {stepped_r}"
    );
    let largest = vs
        .iter()
        .zip(&vs_r)
        .map(|(a, b)| ((a - b) / a).abs())
        .fold(0.0f32, f32::max);
    assert!(largest < 1e-5, "vs differs by up to {largest:e}");
}

/// A start and a true model share the operator the faster and the slower of them need,
/// unless the start pins it.
#[test]
fn shares_an_operator_between_two_models() {
    let unpinned = |layers: &str| {
        let mut c = survey(layers, "");
        c.time.dt = None;
        c
    };
    let slow = unpinned(SOLID);
    let fast = unpinned(&SOLID.replace("vp = 2000.0", "vp = 2600.0"));
    let soft = unpinned(&SOLID.replace("vs = 1300.0", "vs = 900.0"));
    let base = Path::new(".");
    let own = |c: &Config| {
        let sim = Simulation::new(c, base).unwrap();
        (sim.solver.dt(), sim.info.points_per_wavelength)
    };
    // The faster model sets the time step and the layers, the softer one the band.
    let op = shared_operator(&slow, &fast, base).unwrap();
    assert_eq!(op.pml_vp_max, 2600.0);
    let mut pinned = fast.clone();
    pinned.scheme.optimised_for = op.optimised_for;
    assert!((op.dt - Simulation::new(&pinned, base).unwrap().solver.dt()).abs() < 1e-15);
    assert!(op.dt < own(&slow).0);
    let op = shared_operator(&slow, &soft, base).unwrap();
    assert_eq!(op.optimised_for, Some(own(&soft).1.max(2.0 / 0.9)));
    assert_eq!(op.pml_vp_max, 2000.0);
    // What the start pins stays.
    let mut fixed = slow.clone();
    fixed.time.dt = Some(5e-4);
    fixed.boundary.pml_vp_max = Some(3000.0);
    fixed.scheme.coefficients = Coefficients::Taylor;
    let op = shared_operator(&fixed, &fast, base).unwrap();
    assert_eq!(
        op,
        Operator {
            dt: 5e-4,
            pml_vp_max: 3000.0,
            optimised_for: None
        }
    );
    let mut other = fast.clone();
    other.grid.points = [16, 16, 16];
    assert!(shared_operator(&slow, &other, base).is_err());
}

/// Stages run in turn: each measures the misfit its own way, on its own filtered traces,
/// and starts L-BFGS afresh; iterations say which stage they belong to.
#[test]
fn stages_change_the_misfit_and_restart_lbfgs() {
    let truth = survey(
        "[[model.layer]]\ntop = 0.0\nvp = 2200.0\nvs = 1400.0\nrho = 2000.0",
        "",
    );
    let cfg = survey(
        SOLID,
        "parameters = [\"vs\"]\n\
         [[inversion.stage]]\nmax_frequency = 30.0\niterations = 1\nmisfit = \"traveltime\"\n\
         [[inversion.stage]]\niterations = 1",
    );
    let settings = cfg.inversion.clone().unwrap();
    let mut inv = Inversion::new(
        &cfg,
        start(&cfg),
        vec![recorded(&truth)],
        &settings,
        Compute::Cpu,
    )
    .unwrap();
    assert_eq!(inv.stages().len(), 2);
    assert_eq!(inv.stages()[1].misfit, Some(MisfitKind::L2));
    // The first stage measures time shifts of filtered traces.
    let shot = &inv.shots[0];
    let traveltime = Misfit::new(
        Measure::of(&inv.stages()[0], &settings, inv.source_frequency),
        &shot.observed,
        &shot.components,
        shot.samples,
        shot.interval,
        &[],
    )
    .unwrap();
    let mut sim = Simulation::with_model(&shot.config, inv.model.clone()).unwrap();
    sim.run(None, false).unwrap();
    assert_eq!(
        inv.misfit(),
        traveltime.value(&sim.receivers.traces).unwrap()
    );
    let it = inv.iterate().unwrap().expect("a step");
    assert_eq!(it.stage, 0);
    let n = inv.unknowns();
    assert!(inv.lbfgs.update(vec![1.0; n], vec![1.0; n]));

    inv.begin_stage(1).unwrap();
    assert_eq!((inv.stage(), inv.lbfgs.len()), (1, 0));
    let l2 = Misfit::new(
        Measure::l2(true),
        &inv.shots[0].observed,
        &inv.shots[0].components,
        inv.shots[0].samples,
        inv.shots[0].interval,
        &[],
    )
    .unwrap();
    assert_eq!(inv.misfit_of(&inv.model).unwrap(), inv.misfit());
    let mut sim = Simulation::with_model(&inv.shots[0].config, inv.model.clone()).unwrap();
    sim.run(None, false).unwrap();
    assert_eq!(inv.misfit(), l2.value(&sim.receivers.traces).unwrap());
    assert_eq!(inv.stage_misfits.len(), 2);
    let it = inv.iterate().unwrap().expect("a step");
    assert_eq!(it.stage, 1);
    assert!(inv.begin_stage(2).is_err());

    // Iterations go with the stages when there are any.
    let both = survey(SOLID, "iterations = 3\n[[inversion.stage]]\niterations = 1");
    assert!(setup(&both).is_err());
    // A corner above the traces' Nyquist frequency is refused before anything runs.
    let high = survey(
        SOLID,
        "[[inversion.stage]]\niterations = 1\n[[inversion.stage]]\nmax_frequency = 900.0\niterations = 1",
    );
    let e = setup(&high).err().expect("refused").to_string();
    assert!(e.contains("Nyquist"), "{e}");
}

/// `[inversion.scale]` multiplies each parameter's part of the preconditioner, and alone
/// makes one; with every factor 1 nothing changes.
#[test]
fn scale_multiplies_each_parameters_preconditioner() {
    let plain = setup(&survey(SOLID, r#"parameters = ["vs", "rho"]"#)).unwrap();
    let scaled = setup(&survey(
        SOLID,
        "parameters = [\"vs\", \"rho\"]\n[inversion.scale]\nrho = 0.25\nvp = 7.0",
    ))
    .unwrap();
    let (p, q) = (
        plain.preconditioner.values.as_ref().unwrap(),
        scaled.preconditioner.values.as_ref().unwrap(),
    );
    let half = plain.unknowns() / 2;
    assert_eq!(p[..half], q[..half]);
    assert!(
        p[half..]
            .iter()
            .zip(&q[half..])
            .all(|(a, b)| *b == 0.25 * a)
    );
    let alone = setup(&survey(
        SOLID,
        "parameters = [\"vs\", \"rho\"]\nprecondition = false\n[inversion.scale]\nrho = 0.25",
    ))
    .unwrap();
    let r = alone.preconditioner.values.as_ref().unwrap();
    assert!(r[..half].iter().all(|&v| v == 1.0) && r[half..].iter().all(|&v| v == 0.25));
    let none = setup(&survey(SOLID, "precondition = false")).unwrap();
    assert!(none.preconditioner.values.is_none());
    // Factors must be positive where they act; elsewhere they are ignored.
    for bad in ["0.0", "-0.5", "nan"] {
        let cfg = survey(
            SOLID,
            &format!("parameters = [\"vs\"]\n[inversion.scale]\nvs = {bad}"),
        );
        assert!(setup(&cfg).is_err(), "{bad}");
    }
    let cfg = survey(SOLID, "parameters = [\"vs\"]\n[inversion.scale]\nvp = -1.0");
    assert!(setup(&cfg).is_ok());
}

/// Probes that each send one sample alone sum to the Gauss–Newton diagonal exactly; the
/// Gauss–Newton product with a unit vector, from a Born and a gradient run, is that
/// diagonal's column; and at zero residual it is the Hessian's, which central differences
/// of the gradient give (extrapolated in the step): the relative unknowns' scaling, the
/// parameters' order and the sum over the shots included. Measured, with the forward
/// wavefield replayed: the diagonal entries agree to 10⁻⁸ of the largest; against the
/// differences, the entries to 1.4·10⁻⁵–1.7·10⁻⁴ and the columns between the source and
/// the receivers to 1.5·10⁻⁵–5.5·10⁻⁴ (ρ's).
#[test]
fn unit_probes_and_born_runs_give_the_hessian() {
    let cfg = survey(
        &format!("{SOLID}\n[scheme]\norder = 4"),
        "parameters = [\"vp\", \"vs\", \"rho\"]\nfixed_above = 20.0\nreconstruct = false",
    );
    let inv = setup(&cfg).unwrap();
    let samples: usize = inv.shots[0].observed.iter().map(Vec::len).sum();
    let mut count = 0;
    let mut probe = 0;
    let mut draw = || {
        let one = count == probe * samples + probe;
        count += 1;
        if count % samples == 0 {
            probe += 1;
        }
        if one { 1.0 } else { 0.0 }
    };
    let (diagonal, _) = inv
        .gauss_newton_diagonal_with(&inv.model, samples, &mut draw)
        .unwrap();
    let largest = diagonal.iter().fold(0.0f64, |m, &d| m.max(d)) * samples as f64;
    let g = inv.model.grid;
    let [nx, ny, _] = g.n;
    let gradient_at = |h: f64, i: usize| {
        let mut x = inv.x.clone();
        x[i] += h;
        inv.evaluate(&inv.unknowns.model_at(&inv.model, &x))
            .unwrap()
            .gradient
    };
    // A node between the source and the receivers, and one off to the side.
    for node in [[7, 8, 4], [10, 6, 3]] {
        let n = node[0] + nx * (node[1] + ny * node[2]);
        for (p, nodes, range) in inv.unknowns.parts() {
            let i = range.start + nodes.binary_search(&n).unwrap();
            let exact = diagonal[i] * samples as f64;
            let mut unit = vec![0.0; inv.unknowns()];
            unit[i] = 1.0;
            let column = inv.gauss_newton_product(&inv.model, &unit).unwrap();
            // Both exact, to single precision's round-off relative to the largest value.
            let born = (column[i] - exact).abs() / largest;
            assert!(
                born < 1e-6,
                "{p:?} at {node:?}: {} against {exact}",
                column[i]
            );
            // Differences resolve entries down to about 10⁻⁴ of the largest: the second node's
            // ρ, 10⁻⁶ of it, is 5·10⁻³ off at order 4.
            if exact < 1e-4 * largest {
                continue;
            }
            let difference = |h: f64| -> Vec<f64> {
                let (a, b) = (gradient_at(h, i), gradient_at(-h, i));
                a.iter().zip(&b).map(|(a, b)| (a - b) / (2.0 * h)).collect()
            };
            // Smaller steps sit on single precision's round-off.
            let h = 2e-2;
            let (coarse, fine) = (difference(h), difference(h / 2.0));
            let extrapolated: Vec<f64> = coarse
                .iter()
                .zip(&fine)
                .map(|(c, f)| (4.0 * f - c) / 3.0)
                .collect();
            let error = (extrapolated[i] - exact).abs() / exact;
            assert!(
                error < 1e-3,
                "{p:?} at {node:?}: {exact} against {} ({error})",
                extrapolated[i]
            );
            // The whole column, relative to its size, where it is large: off to the side the
            // differences of the small entries sit on round-off (vp's column there 3.5·10⁻³).
            if node != [7, 8, 4] {
                continue;
            }
            let size = column.iter().map(|v| v * v).sum::<f64>().sqrt();
            let off = column
                .iter()
                .zip(&extrapolated)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f64>()
                .sqrt()
                / size;
            assert!(off < 1e-3, "{p:?} at {node:?}: column off by {off}");
        }
    }
}

/// The Gauss–Newton products are symmetric, u·Hv = v·Hu for random positive u and v, and
/// positive, with a mute and a filter in the misfit, when the gradient replays the forward
/// wavefield exactly. At order 4, so that no receiver reads into the layers, where the
/// adjoint is only nearly the transpose. Measured 1.5·10⁻⁶ (the bound's scale). Rebuilt
/// backwards instead, the forward field's drift near the source (3–9·10⁻⁶ of the largest
/// gradient at a node here) put u·Hv 1.4·10⁻⁵ off ⟨Ju, WJv⟩, and 2.3·10⁻³ with the time
/// error kept (C = 0.3, three times the steps), so the products replay checkpoints even
/// where the inversion rebuilds: the same bit for bit with `reconstruct = true`.
#[test]
fn gauss_newton_products_are_symmetric() {
    let cfg = survey(
        &format!("{SOLID}\n[scheme]\norder = 4"),
        "parameters = [\"vs\", \"rho\"]\nfixed_above = 20.0\nreconstruct = false\n\
         [[inversion.stage]]\nmax_frequency = 40.0\niterations = 1\n\
         [[inversion.mute]]\nkeep = \"before\"\nvelocity = 1000.0\ndelay = 0.01\ntaper = 0.005",
    );
    let inv = setup(&cfg).unwrap();
    let sim = Simulation::with_model(&inv.shots[0].config, inv.model.clone()).unwrap();
    assert_eq!(sim.receivers_next_to_layers(), 0);
    let mut rng = 7u64;
    let mut random = |n: usize| -> Vec<f64> {
        (0..n)
            .map(|_| (splitmix64(&mut rng) >> 11) as f64 / (1u64 << 53) as f64)
            .collect()
    };
    let (u, v) = (random(inv.unknowns()), random(inv.unknowns()));
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let (hu, hv) = (
        inv.gauss_newton_product(&inv.model, &u).unwrap(),
        inv.gauss_newton_product(&inv.model, &v).unwrap(),
    );
    let (a, b) = (dot(&u, &hv), dot(&v, &hu));
    // Positive semidefinite, vᵀHv = ‖√W J v‖² ≥ 0, so |uᵀHv| ≤ √(uᵀHu vᵀHv), the scale of
    // the difference.
    let (uu, vv) = (dot(&u, &hu), dot(&v, &hv));
    assert!(uu > 0.0 && vv > 0.0);
    let asymmetry = (a - b).abs() / (uu * vv).sqrt();
    assert!(asymmetry < 1e-6, "{a} against {b}: {asymmetry}");
    let mut settings = cfg.inversion.clone().unwrap();
    settings.reconstruct = Some(true);
    let rebuilding = Inversion::new(
        &cfg,
        start(&cfg),
        vec![recorded(&cfg)],
        &settings,
        Compute::Cpu,
    )
    .unwrap();
    assert_eq!(
        rebuilding.strategy(),
        Strategy::Reconstruct { segment: None }
    );
    assert_eq!(rebuilding.gauss_newton_product(&inv.model, &u).unwrap(), hu);
}

/// The full Hessian's products: at zero residual the Gauss–Newton products, to round-off
/// (the second-order terms vanish with the adjoint wavefield); with a residual, from a
/// start 5% slower in vs and 3% lighter than the data's model, symmetric, and apart from
/// the Gauss–Newton products. Measured: the same bit for bit at zero residual; with the
/// residual, u·Hv and v·Hu agree to 1.3·10⁻⁸, and Hu is 1.9·10⁻² from the Gauss–Newton
/// product.
#[test]
fn full_hessian_products_are_symmetric_and_gauss_newton_at_zero_residual() {
    let cfg = survey(
        &format!("{SOLID}\n[scheme]\norder = 4"),
        "parameters = [\"vp\", \"vs\", \"rho\"]\nfixed_above = 20.0\nreconstruct = false",
    );
    let inv = setup(&cfg).unwrap();
    let mut rng = 11u64;
    let mut random = |n: usize| -> Vec<f64> {
        (0..n)
            .map(|_| (splitmix64(&mut rng) >> 11) as f64 / (1u64 << 53) as f64)
            .collect()
    };
    let (u, v) = (random(inv.unknowns()), random(inv.unknowns()));
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let norm = |a: &[f64]| dot(a, a).sqrt();
    let apart = |a: &[f64], b: &[f64]| {
        let d: Vec<f64> = a.iter().zip(b).map(|(a, b)| a - b).collect();
        norm(&d) / norm(b)
    };
    let full = inv.hessian_product(&inv.model, &u).unwrap();
    let gauss_newton = inv.gauss_newton_product(&inv.model, &u).unwrap();
    let at_zero = apart(&full, &gauss_newton);
    println!("zero residual: full against Gauss–Newton {at_zero:.1e}");
    assert!(at_zero < 1e-12, "{at_zero}");

    let mut model = start(&cfg);
    model.vs.iter_mut().for_each(|v| *v *= 0.95);
    model.rho.iter_mut().for_each(|v| *v *= 0.97);
    let settings = cfg.inversion.clone().unwrap();
    let inv = Inversion::new(&cfg, model, vec![recorded(&cfg)], &settings, Compute::Cpu).unwrap();
    let (hu, hv) = (
        inv.hessian_product(&inv.model, &u).unwrap(),
        inv.hessian_product(&inv.model, &v).unwrap(),
    );
    let (a, b) = (dot(&u, &hv), dot(&v, &hu));
    let (uu, vv) = (dot(&u, &hu), dot(&v, &hv));
    let asymmetry = (a - b).abs() / (uu.abs() * vv.abs()).sqrt();
    let gauss_newton = inv.gauss_newton_product(&inv.model, &u).unwrap();
    let second_order = apart(&hu, &gauss_newton);
    println!(
        "with a residual: u·Hv {a:.6e}, v·Hu {b:.6e}, asymmetry {asymmetry:.1e}; \
         full against Gauss–Newton {second_order:.1e}"
    );
    assert!(asymmetry < 1e-6, "{a} against {b}: {asymmetry}");
    assert!(second_order > 1e-3, "{second_order}");
}

/// [`full_hessian_products_are_symmetric_and_gauss_newton_at_zero_residual`] in a model
/// that attenuates, Qp and Qs differing between two layers, held and then unknowns beside
/// vs and ρ: both products take it, each shot's runs keeping what their relaxations make
/// of the strains. At
/// zero residual the full product is the Gauss–Newton one, to round-off; with a
/// residual it is symmetric and apart from it. Measured: the same bit for bit at zero
/// residual, where the Gauss–Newton products' u·Hv and v·Hu agree to 1.2·10⁻⁷; with the
/// residual, to 1.8·10⁻⁷, Hu 7.7·10⁻² from the Gauss–Newton product. The symmetry is
/// what tells the terms of 1/Q's change apart: without its share in what the changed
/// adjoint run keeps, or without the second derivatives of the unrelaxed bulk modulus
/// and its 1/Q in the chain rule, either alone, 5.5·10⁻⁵. With 1/Qp and 1/Qs unknowns
/// as well: 1.3·10⁻⁷ at zero residual; 4.2·10⁻⁷ with the residual, Hu 0.10 from the
/// Gauss–Newton product.
#[test]
fn hessian_products_are_symmetric_in_a_model_that_attenuates() {
    let layers = "[[model.layer]]\ntop = 0.0\nvp = 2000.0\nvs = 1300.0\nrho = 2000.0\n\
                  qp = 50.0\nqs = 35.0\n\
                  [[model.layer]]\ntop = 70.0\nvp = 2300.0\nvs = 1400.0\nrho = 2100.0\n\
                  qp = 90.0\nqs = 60.0";
    for parameters in [r#"["vp", "vs", "rho"]"#, r#"["vs", "rho", "qp", "qs"]"#] {
        products_are_symmetric_in(layers, parameters);
    }
}

fn products_are_symmetric_in(layers: &str, parameters: &str) {
    let cfg = survey(
        &format!("{layers}\n[scheme]\norder = 4"),
        &format!("parameters = {parameters}\nfixed_above = 20.0"),
    );
    let inv = setup(&cfg).unwrap();
    assert!(inv.model.loss.is_some());
    let mut rng = 13u64;
    let mut random = |n: usize| -> Vec<f64> {
        (0..n)
            .map(|_| (splitmix64(&mut rng) >> 11) as f64 / (1u64 << 53) as f64)
            .collect()
    };
    let (u, v) = (random(inv.unknowns()), random(inv.unknowns()));
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let norm = |a: &[f64]| dot(a, a).sqrt();
    let apart = |a: &[f64], b: &[f64]| {
        let d: Vec<f64> = a.iter().zip(b).map(|(a, b)| a - b).collect();
        norm(&d) / norm(b)
    };
    let full = inv.hessian_product(&inv.model, &u).unwrap();
    let gauss_newton = inv.gauss_newton_product(&inv.model, &u).unwrap();
    let at_zero = apart(&full, &gauss_newton);
    let other = inv.gauss_newton_product(&inv.model, &v).unwrap();
    let (a, b) = (dot(&u, &other), dot(&v, &gauss_newton));
    let scale = (dot(&u, &gauss_newton) * dot(&v, &other)).sqrt();
    println!(
        "with Q, {parameters}, zero residual: full against Gauss–Newton {at_zero:.1e}; \
         Gauss–Newton's asymmetry {:.1e}",
        (a - b).abs() / scale
    );
    assert!(at_zero < 1e-12, "{at_zero}");
    assert!((a - b).abs() / scale < 1e-6, "{a} against {b}");

    let mut model = start(&cfg);
    model.vs.iter_mut().for_each(|v| *v *= 0.95);
    model.rho.iter_mut().for_each(|v| *v *= 0.97);
    let settings = cfg.inversion.clone().unwrap();
    let inv = Inversion::new(&cfg, model, vec![recorded(&cfg)], &settings, Compute::Cpu).unwrap();
    let (hu, hv) = (
        inv.hessian_product(&inv.model, &u).unwrap(),
        inv.hessian_product(&inv.model, &v).unwrap(),
    );
    let (a, b) = (dot(&u, &hv), dot(&v, &hu));
    let (uu, vv) = (dot(&u, &hu), dot(&v, &hv));
    let asymmetry = (a - b).abs() / (uu.abs() * vv.abs()).sqrt();
    let gauss_newton = inv.gauss_newton_product(&inv.model, &u).unwrap();
    let second_order = apart(&hu, &gauss_newton);
    println!(
        "with Q, {parameters}, and a residual: u·Hv {a:.6e}, v·Hu {b:.6e}, asymmetry \
         {asymmetry:.1e}; full against Gauss–Newton {second_order:.1e}"
    );
    assert!(asymmetry < 1e-6, "{a} against {b}: {asymmetry}");
    assert!(second_order > 1e-3, "{second_order}");
}

/// With the quality factors among the unknowns the Gauss–Newton diagonal's probes and a
/// truncated Newton step take them as they take the speeds. Unit probes give the
/// diagonal of 1/Qp and 1/Qs that the products give, to round-off, as
/// [`unit_probes_and_born_runs_give_the_hessian`] has it for the speeds; and from a start
/// that loses less in shear than the data's model, a step on either curvature lowers the
/// misfit. Measured: the diagonals 2.2·10⁻⁸ apart, relative to each parameter's
/// largest; four products each, the misfit to 7.6% of the start's by Gauss–Newton's
/// step and to 7.7% by the full Hessian's.
#[test]
fn probes_and_newton_steps_take_the_quality_factors() {
    let layers = |qs: [f64; 2]| {
        format!(
            "[[model.layer]]\ntop = 0.0\nvp = 2000.0\nvs = 1300.0\nrho = 2000.0\n\
             qp = 50.0\nqs = {}\n\
             [[model.layer]]\ntop = 70.0\nvp = 2300.0\nvs = 1400.0\nrho = 2100.0\n\
             qp = 90.0\nqs = {}\n[scheme]\norder = 4",
            qs[0], qs[1]
        )
    };
    let cfg = survey(
        &layers([35.0, 60.0]),
        "parameters = [\"vs\", \"qp\", \"qs\"]\nfixed_above = 20.0",
    );
    let inv = setup(&cfg).unwrap();
    let samples: usize = inv.shots[0].observed.iter().map(Vec::len).sum();
    let mut count = 0;
    let mut probe = 0;
    let mut draw = || {
        let one = count == probe * samples + probe;
        count += 1;
        if count % samples == 0 {
            probe += 1;
        }
        if one { 1.0 } else { 0.0 }
    };
    let (diagonal, _) = inv
        .gauss_newton_diagonal_with(&inv.model, samples, &mut draw)
        .unwrap();
    let g = inv.model.grid;
    let [nx, ny, _] = g.n;
    let mut worst = 0.0f64;
    for (p, nodes, range) in inv.unknowns.parts() {
        let largest = diagonal[range.clone()]
            .iter()
            .fold(0.0f64, |m, &d| m.max(d));
        for node in [[7, 8, 4], [10, 6, 3]] {
            let n = node[0] + nx * (node[1] + ny * node[2]);
            let i = range.start + nodes.binary_search(&n).unwrap();
            let mut unit = vec![0.0; inv.unknowns()];
            unit[i] = 1.0;
            let column = inv.gauss_newton_product(&inv.model, &unit).unwrap();
            let apart =
                (column[i] - diagonal[i] * samples as f64).abs() / (largest * samples as f64);
            assert!(apart < 1e-6, "{p:?} at {node:?}: {apart}");
            worst = worst.max(apart);
        }
    }
    println!("with Q, unit probes against the products' diagonal: {worst:.1e}");

    let truth = survey(&layers([35.0, 60.0]), "");
    let cfg = survey(
        &layers([50.0, 80.0]),
        "parameters = [\"qs\"]\nfixed_above = 20.0",
    );
    let settings = cfg.inversion.clone().unwrap();
    for curvature in [Curvature::GaussNewton, Curvature::Full] {
        let mut inv = Inversion::new(
            &cfg,
            start(&cfg),
            vec![recorded(&truth)],
            &settings,
            Compute::Cpu,
        )
        .unwrap();
        let before = inv.misfit();
        let (it, inner) = inv.newton_iterate(curvature, 4, 1e-2).unwrap();
        let it = it.expect("a step");
        println!(
            "with Q, a {curvature:?} step for 1/Qs: misfit {before:.4e} to {:.4e} after {} \
             products",
            it.misfit, inner.products
        );
        assert!(it.misfit < before, "{curvature:?}");
    }
}

/// The estimate divides each parameter by its own diagonal, so their preconditioners
/// differ (the illumination's are the same); the same seed gives the same, and the
/// receivers' side, which the diagonal holds, can't be asked for as well.
#[test]
fn the_hessians_diagonal_preconditions_each_parameter() {
    let extra = "parameters = [\"vs\", \"rho\"]\nhessian_probes = 2\nhessian_smoothing = 15.0";
    let a = setup(&survey(SOLID, extra)).unwrap();
    let b = setup(&survey(SOLID, extra)).unwrap();
    let (p, q) = (
        a.preconditioner.values.as_ref().unwrap(),
        b.preconditioner.values.as_ref().unwrap(),
    );
    assert_eq!(p, q);
    assert!(p.iter().all(|&v| v.is_finite() && v > 0.0));
    let half = a.unknowns() / 2;
    assert_ne!(p[..half], p[half..]);
    let illumination = setup(&survey(SOLID, "parameters = [\"vs\", \"rho\"]")).unwrap();
    let r = illumination.preconditioner.values.as_ref().unwrap();
    assert_eq!(r[..half], r[half..]);
    let both = survey(SOLID, "hessian_probes = 2\nreceiver_runs = 2");
    assert!(setup(&both).is_err());
    let bad = survey(SOLID, "hessian_probes = 2\nhessian_smoothing = -1.0");
    assert!(setup(&bad).is_err());
}

/// Smoothing within a region keeps a constant constant up to the region's edges, and
/// spreads a spike as the Gaussian does, by each axis's spacing.
#[test]
fn smooths_within_a_region() {
    let g = Grid::new([12, 10, 20], [10.0, 10.0, 5.0]);
    let index = |[i, j, k]: [usize; 3]| i + 12 * (j + 10 * k);
    // Every node at depth index 2 and below.
    let nodes: Vec<usize> = (index([0, 0, 2])..g.interior_len()).collect();
    let mut constant = vec![3.0; nodes.len()];
    smooth_within(&g, &nodes, &mut constant, 12.0);
    assert!(constant.iter().all(|v| (v - 3.0).abs() < 1e-12));
    let mut spike = vec![0.0; nodes.len()];
    let centre = index([6, 5, 9]) - nodes[0];
    spike[centre] = 1.0;
    smooth_within(&g, &nodes, &mut spike, 10.0);
    // One node along x is σ away, and so are two along z (5 m apart); the kernels there
    // lie wholly inside the region, so the indicator's smoothing is the same.
    let ratio = |at: [usize; 3]| spike[index(at) - nodes[0]] / spike[centre];
    let expect = (-0.5f64).exp();
    assert!(
        (ratio([7, 5, 9]) - expect).abs() < 1e-12,
        "{}",
        ratio([7, 5, 9])
    );
    assert!(
        (ratio([6, 5, 11]) - expect).abs() < 1e-12,
        "{}",
        ratio([6, 5, 11])
    );
    assert!(spike.iter().all(|v| v.is_finite() && *v >= 0.0));
}

/// The steps' smoothing (`update_smoothing`), G a Gaussian of σ/√2: symmetric on each
/// parameter's free nodes, in 3D and on a 2D grid (one node across y), with the parameters
/// kept apart, and G P G positive semi-definite for a positive diagonal P; a constant away
/// from the grid's edges stays as it was; and G G spreads a spike as a Gaussian of σ.
#[test]
fn the_steps_smoothing_is_symmetric_and_positive() {
    for (n, h) in [
        ([7, 5, 6], [10.0, 20.0, 10.0]),
        ([9, 1, 7], [10.0, 1.0, 10.0]),
    ] {
        let g = Grid::new(n, h);
        let len = g.interior_len();
        // vs everywhere but a gap of nodes; ρ below the top two layers of nodes.
        let parts = vec![
            (0..len).filter(|i| i % 5 != 2).collect::<Vec<_>>(),
            (2 * n[0] * n[1]..len).collect(),
        ];
        let m = parts[0].len() + parts[1].len();
        let smoothing = Smoothing::new(&g, parts.clone(), 25.0);
        assert_eq!(smoothing.memory_bytes(), std::mem::size_of::<usize>() * m);
        let columns: Vec<Vec<f64>> = (0..m)
            .map(|j| {
                let mut e = vec![0.0; m];
                e[j] = 1.0;
                smoothing.apply(&mut e);
                e
            })
            .collect();
        let first = parts[0].len();
        for (j, column) in columns.iter().enumerate() {
            for (i, &entry) in column.iter().enumerate() {
                assert!((entry - columns[i][j]).abs() < 1e-15, "{n:?}: ({i}, {j})");
                if (i < first) != (j < first) {
                    assert_eq!(entry, 0.0, "{n:?}: the parameters mix");
                }
            }
        }
        let mut rng = 7;
        let mut draw = || (splitmix64(&mut rng) >> 11) as f64 / (1u64 << 53) as f64;
        let p: Vec<f64> = (0..m).map(|_| 0.1 + draw()).collect();
        let lbfgs = Lbfgs::new(1).smoothing(smoothing.clone());
        for _ in 0..20 {
            let x: Vec<f64> = (0..m).map(|_| draw() - 0.5).collect();
            // -direction = G P G x without pairs.
            let y = lbfgs.direction(&x, Some(&p));
            assert!(-dot(&x, &y) >= 0.0, "{n:?}: xᵀGPGx = {}", -dot(&x, &y));
        }
    }
    // A constant far from the edges, and a spike, on a grid all of whose nodes are free.
    let g = Grid::new([41, 1, 41], [10.0, 1.0, 10.0]);
    let all: Vec<usize> = (0..g.interior_len()).collect();
    let smoothing = Smoothing::new(&g, vec![all], 20.0);
    let mut constant = vec![2.0; g.interior_len()];
    smoothing.apply(&mut constant);
    assert!((constant[20 + 41 * 20] - 2.0).abs() < 1e-12);
    let mut spike = vec![0.0; g.interior_len()];
    spike[20 + 41 * 20] = 1.0;
    smoothing.apply(&mut spike);
    smoothing.apply(&mut spike);
    // Two nodes along x are σ away: two truncated Gaussians of σ/√2 make one of σ to a few
    // parts in a thousand.
    let ratio = spike[22 + 41 * 20] / spike[20 + 41 * 20];
    assert!((ratio - (-0.5f64).exp()).abs() < 5e-3, "{ratio}");
}

/// With a smoothing G and no pairs, the direction is -G P G g; with pairs, a descent
/// direction still; without a smoothing, nothing of the two-loop recursion changes.
#[test]
fn the_direction_takes_the_smoothing() {
    let g = Grid::new([6, 1, 5], [10.0, 1.0, 10.0]);
    let len = g.interior_len();
    let smoothing = Smoothing::new(&g, vec![(0..len).collect()], 15.0);
    let gradient: Vec<f64> = (0..len).map(|i| ((i * 7) % 11) as f64 - 5.0).collect();
    let p: Vec<f64> = (0..len).map(|i| 0.5 + (i % 3) as f64).collect();
    let mut want = gradient.clone();
    smoothing.apply(&mut want);
    want.iter_mut().zip(&p).for_each(|(w, p)| *w *= p);
    smoothing.apply(&mut want);
    want.iter_mut().for_each(|w| *w = -*w);
    let lbfgs = Lbfgs::new(3).smoothing(smoothing.clone());
    assert_eq!(lbfgs.direction(&gradient, Some(&p)), want);
    let mut plain = gradient.clone();
    smoothing.apply(&mut plain);
    smoothing.apply(&mut plain);
    plain.iter_mut().for_each(|v| *v = -*v);
    assert_eq!(lbfgs.direction(&gradient, None), plain);
    // The pairs' curvature is that of the smoothed initial matrix: the direction is a
    // descent direction still.
    let mut paired = lbfgs.clone();
    let s: Vec<f64> = gradient.iter().map(|g| -0.01 * g).collect();
    let y: Vec<f64> = s.iter().zip(&p).map(|(s, p)| 3.0 * s / p).collect();
    assert!(paired.update(s, y));
    assert!(dot(&gradient, &paired.direction(&gradient, Some(&p))) < 0.0);
    paired.clear();
    assert_eq!(paired.direction(&gradient, Some(&p)), want);
}

/// An inversion with its steps smoothed takes them, its plan counting what the smoothing
/// holds; a width that isn't positive is refused.
#[test]
fn an_inversion_smooths_its_steps() {
    let truth = survey(&SOLID.replace("1300.0", "1350.0"), "");
    let make = |extra: &str| {
        let cfg = survey(SOLID, &format!("parameters = [\"vs\"]\n{extra}"));
        let settings = cfg.inversion.clone().unwrap();
        Inversion::new(
            &cfg,
            start(&cfg),
            vec![recorded(&truth)],
            &settings,
            Compute::Cpu,
        )
        .unwrap()
    };
    let (mut a, mut b) = (make("update_smoothing = 20.0"), make(""));
    assert_eq!(
        a.memory_held(),
        b.memory_held() + std::mem::size_of::<usize>() * b.unknowns()
    );
    for _ in 0..2 {
        let (sa, sb) = (
            a.iterate().unwrap().expect("a step"),
            b.iterate().unwrap().expect("a step"),
        );
        assert!(sa.misfit < a.stage_misfits[0] && sb.misfit < b.stage_misfits[0]);
    }
    assert_ne!(a.model.vs, b.model.vs);
    // Smoothed, the change from the start varies less from one free node to the next.
    let (_, nodes, _) = a.unknowns.parts().next().unwrap();
    let free: std::collections::HashSet<usize> = nodes.iter().copied().collect();
    let n = a.model.grid.n;
    let from = start(&survey(SOLID, ""));
    let roughness = |m: &Model| {
        let d = |i: usize| f64::from(m.vs[i] - from.vs[i]);
        let mut steps = 0.0;
        for &i in nodes {
            for stride in [1, n[0], n[0] * n[1]] {
                if free.contains(&(i + stride)) {
                    steps += (d(i + stride) - d(i)).abs();
                }
            }
        }
        steps / nodes.iter().map(|&i| d(i).abs()).sum::<f64>()
    };
    let (ra, rb) = (roughness(&a.model), roughness(&b.model));
    assert!(ra < 0.5 * rb, "{ra} {rb}");
    for bad in ["0.0", "-5.0", "nan"] {
        let cfg = survey(SOLID, &format!("update_smoothing = {bad}"));
        assert!(setup(&cfg).is_err(), "{bad}");
    }
}

/// Sending from every receiver component at once with the signs of a Hadamard matrix's
/// rows, as many runs as components, gives on average exactly the energy of each
/// component sent alone, summed: the cross terms cancel. Random signs only cancel them on
/// average; the inversion then divides by both sides of the illumination.
#[test]
fn the_receivers_side_adds_each_receivers_energy() {
    let cfg = survey(SOLID, "receiver_runs = 3\nparameters = [\"vs\"]");
    let inv = setup(&cfg).unwrap();
    // Two receivers, vx and vz: four sources in all, (receiver, component) → 2r + c.
    let hadamard = [
        [1.0, 1.0, 1.0, 1.0],
        [1.0, -1.0, 1.0, -1.0],
        [1.0, 1.0, -1.0, -1.0],
        [1.0, -1.0, -1.0, 1.0],
    ];
    let (coded, _) = inv
        .receiver_energy(&inv.model, 4, &mut |k, r, c| hadamard[k][2 * r + c])
        .unwrap();
    let (alone, _) = inv
        .receiver_energy(&inv.model, 4, &mut |k, r, c| {
            if 2 * r + c == k { 1.0 } else { 0.0 }
        })
        .unwrap();
    let max = alone.iter().fold(0.0f64, |m, &v| m.max(v));
    assert!(max > 0.0);
    // Four single runs averaged: a quarter of the sum.
    let worst = coded
        .iter()
        .zip(&alone)
        .fold(0.0f64, |m, (a, b)| m.max((a - 4.0 * b).abs()));
    assert!(worst < 1e-5 * 4.0 * max, "{worst} of {}", 4.0 * max);
    // The inversion's own estimate multiplies the source side.
    let plain = setup(&survey(SOLID, "parameters = [\"vs\"]")).unwrap();
    let (p, q) = (
        plain.preconditioner.values.as_ref().unwrap(),
        inv.preconditioner.values.as_ref().unwrap(),
    );
    assert!(inv.preconditioner.receiver_side.is_some() && p != q);
    assert!(q.iter().all(|&v| v.is_finite() && v > 0.0));
}

/// λ ≥ 0 survives projection in every case: vp inverted alone (vp held above √2 vs), and
/// vs listed before vp (vs capped at the projected vp).
#[test]
fn projection_keeps_lambda_non_negative() {
    let inv = setup(&survey(SOLID, r#"parameters = ["vp"]"#)).unwrap();
    let mut x = vec![-0.4; inv.unknowns()];
    inv.unknowns.project(&inv.model, &mut x);
    let m = inv.unknowns.model_at(&inv.model, &x);
    m.validate().unwrap();
    let n = inv.unknowns.free[0].1[0];
    assert!(
        (m.vp[n] as f64 - 2f64.sqrt() * 1300.0).abs() < 1e-2,
        "{}",
        m.vp[n]
    );

    let inv = setup(&survey(
        SOLID,
        "parameters = [\"vs\", \"vp\"]\nvp_range = [1500.0, 2100.0]",
    ))
    .unwrap();
    let half = inv.unknowns() / 2;
    let mut x: Vec<f64> = (0..inv.unknowns())
        .map(|i| if i < half { 0.3 } else { 0.15 })
        .collect();
    inv.unknowns.project(&inv.model, &mut x);
    let m = inv.unknowns.model_at(&inv.model, &x);
    for &n in &inv.unknowns.free[0].1 {
        assert!(m.vp[n] <= 2100.0 + 1e-3);
        assert!(2.0 * (m.vs[n] as f64).powi(2) <= (m.vp[n] as f64).powi(2) * (1.0 + 1e-6));
    }
}

/// The quality factors' unknowns are changes of 1/Q itself, projected into their ranges
/// and onto a bulk modulus that loses nothing or more, vp²/Qp ≥ 4/3 vs²/Qs: with both
/// free 1/Qp rises to it, and where its range ends 1/Qs falls for the rest; with one
/// free that one moves; and the speeds are taken as projected, so a faster vs raises
/// 1/Qp with it.
#[test]
fn projection_keeps_the_bulk_modulus_from_gaining() {
    let lossy = format!("{SOLID}\nqp = 60.0\nqs = 40.0");
    let share = 4.0 / 3.0 * (1300.0f64 / 2000.0).powi(2);
    let (p0, s0) = (1.0 / 60.0f32 as f64, 1.0 / 40.0f32 as f64);
    let close = |a: f64, b: f64| (a - b).abs() < 1e-7;
    let ranges = "qp_range = [20.0, inf]\nqs_range = [10.0, inf]";
    let inv = setup(&survey(
        &lossy,
        &format!("parameters = [\"qp\", \"qs\"]\n{ranges}"),
    ))
    .unwrap();
    assert_eq!(inv.unknowns.bounds, vec![[0.0, 0.05], [0.0, 0.1]]);
    let n = inv.unknowns() / 2;
    let mut x = vec![0.0; 2 * n];
    // P waves asked to lose less than their shear part; more than the range has; shear
    // asked to lose more than its range has, and more than P waves can follow; and less
    // than nothing.
    (x[0], x[1], x[n + 2], x[n + 3]) = (-0.01, 1.0, 0.5, -1.0);
    inv.unknowns.project(&inv.model, &mut x);
    assert!(close(x[0] + p0, share * s0), "{}", x[0] + p0);
    assert!(close(x[1] + p0, 0.05), "{}", x[1] + p0);
    assert!(close(x[2] + p0, 0.05), "{}", x[2] + p0);
    assert!(close(x[n + 2] + s0, 0.05 / share), "{}", x[n + 2] + s0);
    assert!(close(x[n + 3] + s0, 0.0), "{}", x[n + 3] + s0);
    assert!(x[3] == 0.0 && x[n] == 0.0 && x[n + 1] == 0.0 && x[4..n].iter().all(|&v| v == 0.0));
    let m = inv.unknowns.model_at(&inv.model, &x);
    m.validate().unwrap();
    let loss = m.loss.as_ref().unwrap();
    for &node in &inv.unknowns.free[0].1 {
        let (p, s) = (loss.p[node] as f64, loss.s[node] as f64);
        assert!(p >= share * s * (1.0 - 1e-6), "{p} {s}");
    }
    // Projecting again changes nothing: a bound holds what it held.
    let again = {
        let mut again = x.clone();
        inv.unknowns.project(&inv.model, &mut again);
        again
    };
    assert_eq!(again, x);

    // Qs alone: it gives way. Qp alone: it rises.
    let inv = setup(&survey(&lossy, &format!("parameters = [\"qs\"]\n{ranges}"))).unwrap();
    let mut x = vec![0.0; inv.unknowns()];
    x[2] = 0.5;
    inv.unknowns.project(&inv.model, &mut x);
    assert!(close(x[2] + s0, p0 / share), "{}", x[2] + s0);
    let inv = setup(&survey(&lossy, &format!("parameters = [\"qp\"]\n{ranges}"))).unwrap();
    let mut x = vec![0.0; inv.unknowns()];
    x[0] = -0.01;
    inv.unknowns.project(&inv.model, &mut x);
    assert!(close(x[0] + p0, share * s0), "{}", x[0] + p0);

    // A faster vs takes more of P waves' loss through shear.
    let lossy = format!("{SOLID}\nqp = 70.0\nqs = 40.0");
    let inv = setup(&survey(
        &lossy,
        &format!("parameters = [\"qp\", \"vs\"]\n{ranges}"),
    ))
    .unwrap();
    let n = inv.unknowns() / 2;
    let mut x = vec![0.0; 2 * n];
    x[n] = 0.05;
    inv.unknowns.project(&inv.model, &mut x);
    let faster = 4.0 / 3.0 * (1.05 * 1300.0f64 / 2000.0).powi(2);
    let p0 = 1.0 / 70.0f32 as f64;
    assert!(
        faster * s0 > p0 && close(x[0] + p0, faster * s0),
        "{}",
        x[0] + p0
    );
    assert!(x[1] == 0.0 && close(x[n], 0.05));
}

/// By default vs may fall to half the smallest non-zero vs, not to 0.
#[test]
fn vs_stays_above_half_its_smallest() {
    let inv = setup(&survey(SOLID, r#"parameters = ["vs"]"#)).unwrap();
    let mut x = vec![-0.9; inv.unknowns()];
    inv.unknowns.project(&inv.model, &mut x);
    let m = inv.unknowns.model_at(&inv.model, &x);
    let n = inv.unknowns.free[0].1[0];
    assert!((m.vs[n] - 650.0).abs() < 1e-3, "{}", m.vs[n]);
}

/// Ranges the time step can't run, empty ranges and a start outside them are refused
/// before any wave is computed.
#[test]
fn refuses_impossible_bounds() {
    let e = |extra: &str| format!("{:#}", setup(&survey(SOLID, extra)).err().unwrap());
    let msg = e("vp_range = [6000.0, 9000.0]");
    assert!(msg.contains("time step allows"), "{msg}");
    let msg = e("vs_range = [1000.0, 900.0]");
    assert!(msg.contains("empty"), "{msg}");
    let msg = e("rho_range = [2500.0, 3000.0]\nparameters = [\"rho\"]");
    assert!(msg.contains("outside"), "{msg}");
    let lambda = "[[model.layer]]\ntop = 0.0\nvp = 2000.0\nvs = 1500.0\nrho = 2000.0";
    let msg = format!("{:#}", setup(&survey(lambda, "")).err().unwrap());
    assert!(msg.contains("λ < 0"), "{msg}");
}

/// Observed traces must have the receivers' shape and sampling; a one-source survey reads
/// shot-000/ if run --shots wrote it, the directory itself if not.
#[test]
fn reads_and_checks_the_observed_traces() {
    let cfg = survey(SOLID, "iterations = 1");
    let good = recorded(&cfg);
    let settings = cfg.inversion.clone().unwrap();
    let try_with = |o: Observed| {
        Inversion::new(&cfg, start(&cfg), vec![o], &settings, Compute::Cpu)
            .err()
            .map(|e| format!("{e:#}"))
    };
    assert_eq!(try_with(good.clone()), None);
    let samples = good.traces[0].len() / 2;
    let transposed = Observed {
        shapes: Some(vec![vec![samples, 2]; 2]),
        ..good.clone()
    };
    assert!(try_with(transposed).unwrap().contains("shape"));
    let shifted = Observed {
        times: good
            .times
            .as_ref()
            .map(|t| t.iter().map(|&t| 1.5 * t).collect()),
        ..good.clone()
    };
    assert!(
        try_with(shifted)
            .unwrap()
            .contains("sampled at other times")
    );
    let short = Observed::from(vec![good.traces[0][1..].to_vec(), good.traces[1].clone()]);
    assert!(try_with(short).unwrap().contains("[time] dt"));

    // Laid out as files.
    let dir = std::env::temp_dir().join(format!("vibe-rations-observed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let write = |into: &Path| {
        std::fs::create_dir_all(into).unwrap();
        for (c, t) in cfg.receivers.components.iter().zip(&good.traces) {
            npy::write(&into.join(format!("{}.npy", c.name())), &[2, samples], t).unwrap();
        }
        let times = good.times.clone().unwrap();
        npy::write(&into.join("time.npy"), &[times.len()], &times).unwrap();
    };
    let toml_dir = |cfg: &Config| {
        let mut c = cfg.clone();
        c.inversion.as_mut().unwrap().observed = dir.join("observed");
        c
    };
    write(&dir.join("observed"));
    Inversion::from_config(&toml_dir(&cfg), &dir, Compute::Cpu).unwrap();
    std::fs::remove_dir_all(dir.join("observed")).unwrap();
    write(&dir.join("observed").join(shot_dir(0)));
    Inversion::from_config(&toml_dir(&cfg), &dir, Compute::Cpu).unwrap();

    // A mute that begins at the onsets needs onset.npy, one onset a receiver; the shot then
    // holds them. Without such a mute they are read and dropped.
    let damped = survey(
        SOLID,
        "iterations = 1\n[[inversion.mute]]\nkeep = \"before\"\nonsets = true\n\
         taper = 0.005\nshape = \"exponential\"",
    );
    let shot = dir.join("observed").join(shot_dir(0));
    let refused = |cfg: &Config| {
        format!(
            "{:#}",
            Inversion::from_config(&toml_dir(cfg), &dir, Compute::Cpu)
                .err()
                .expect("refused")
        )
    };
    assert!(refused(&damped).contains("onset.npy"));
    npy::write(&shot.join("onset.npy"), &[3], &[0.01f32, 0.02, 0.03]).unwrap();
    assert!(refused(&damped).contains("3 onsets for 2 receivers"));
    npy::write(&shot.join("onset.npy"), &[2], &[0.01f32, 0.02]).unwrap();
    let observed = Observed::load(&damped, &shot).unwrap();
    assert_eq!(observed.onsets.as_deref(), Some(&[0.01f32, 0.02][..]));
    let held = Inversion::from_config(&toml_dir(&damped), &dir, Compute::Cpu).unwrap();
    let plain = Inversion::from_config(&toml_dir(&cfg), &dir, Compute::Cpu).unwrap();
    assert!(plain.shots[0].onsets.is_none());
    assert_eq!(
        held.shots[0].onsets.as_deref().map(Vec::as_slice),
        Some(&[0.01f32, 0.02][..])
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A mute that begins at each trace's onset damps as one along a line does where the onsets
/// lie on that line (to the onsets' single precision), and differs from it where they don't;
/// the inversion counts the onsets it holds, 4 bytes a receiver, and steps.
#[test]
fn an_inversion_damps_from_each_traces_onset() {
    let truth = survey(&SOLID.replace("1300.0", "1350.0"), "");
    let mute = |line: &str| {
        format!(
            "parameters = [\"vs\"]\n[[inversion.mute]]\nkeep = \"before\"\n{line}\n\
             delay = 0.01\ntaper = 0.005\nshape = \"exponential\""
        )
    };
    let make = |extra: &str, onsets: Option<Vec<f32>>| {
        let cfg = survey(SOLID, extra);
        let settings = cfg.inversion.clone().unwrap();
        let observed = Observed {
            onsets,
            ..recorded(&truth)
        };
        Inversion::new(&cfg, start(&cfg), vec![observed], &settings, Compute::Cpu).unwrap()
    };
    // Both receivers are 20 m from the source along x: the line at 4000 m/s passes 5 ms later.
    let sloped = make(&mute("velocity = 4000.0"), None);
    let mut onset = make(&mute("onsets = true"), Some(vec![0.005, 0.005]));
    let late = make(&mute("onsets = true"), Some(vec![0.005, 0.012]));
    let unmuted = make("parameters = [\"vs\"]", None);
    let (a, b) = (sloped.stage_misfits[0], onset.stage_misfits[0]);
    assert!((a - b).abs() <= 1e-6 * a, "{a} against {b}");
    assert!((late.stage_misfits[0] - b).abs() > 1e-3 * b);
    assert!((unmuted.stage_misfits[0] - b).abs() > 1e-3 * b);
    assert_eq!(onset.memory_held(), sloped.memory_held() + 4 * 2);
    let step = onset.iterate().unwrap().expect("a step");
    assert!(step.misfit < onset.stage_misfits[0]);
}
