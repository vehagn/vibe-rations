//! What the gradient and the Hessian's two parts contribute, for the report's theory section
//! (`report/experiments/theory/contributions.toml`): the survey of `report_wavefields.rs`
//! with eight shots along its line instead of one, the gradient at the homogeneous start, the
//! Gauss–Newton and second-order parts of the Hessian's product with a small change of $v_s$
//! at two places, and one model update each from the gradient alone, from truncated
//! Gauss–Newton and from truncated full Newton.
//!
//! The two places mirror each other across the model's vertical centre line, about which the
//! shots and receivers are symmetric: one inside the slower disc of the true model, one where
//! the start is right. So their Gauss–Newton parts are mirror images, and what differs
//! between them is the second-order part, which correlates the residual.
//!
//! Nothing here depends on the clock or the machine. Ignored: `report/report.py run
//! theory/contributions` runs it and records the commit it ran at.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::json;
use vibe_rations::config::{Config, Parameter};
use vibe_rations::inversion::{Compute, Curvature, Inversion, Observed, shared_operator};
use vibe_rations::maths;
use vibe_rations::model::Model;
use vibe_rations::npy;
use vibe_rations::simulation::Simulation;

const NX: usize = 201;
const NZ: usize = 131;
const H: f64 = 10.0;
const PML: usize = 20;
const DURATION: f64 = 1.6;
const F0: f64 = 10.0;
const DELAY: f64 = 0.16;
const LINE_Z: f64 = 250.0;
const LINE_FROM: f64 = 250.0;
const LINE_TO: f64 = 1750.0;
const RECEIVERS: usize = 151;
/// Eight shots along the line, symmetric about its centre.
const SHOTS: [f64; 8] = [300.0, 500.0, 700.0, 900.0, 1100.0, 1300.0, 1500.0, 1700.0];
const DISC_X: f64 = 1200.0;
const DISC_Z: f64 = 800.0;
const DISC_RADIUS: f64 = 80.0;
/// The vertical line the survey is symmetric about.
const MIRROR_X: f64 = 1000.0;
/// The changes of v_s: Gaussian, this wide, this large relative to the start.
const CHANGE_WIDTH: f64 = 20.0;
const CHANGE: f64 = 0.01;
/// The model is held above this depth, where the sources and receivers make the gradient
/// largest and least reliable.
const FIXED_ABOVE: f64 = 350.0;
/// The inner conjugate gradients' budget and tolerance for each Newton step.
const PRODUCTS: usize = 5;
const TOLERANCE: f64 = 0.1;

/// The survey, with the disc of the true model when `disc` is set.
fn survey(disc: bool) -> String {
    let mut s = format!(
        r#"
        [grid]
        points = [{NX}, 1, {NZ}]
        spacing = {H}
        [time]
        duration = {DURATION}
        [boundary]
        pml_width = {PML}
        free_surface = false
        [[model.layer]]
        top = 0.0
        vp = 3000.0
        vs = 1732.0
        rho = 2500.0
        "#
    );
    if disc {
        s += &format!(
            "[[model.sphere]]\ncenter = [{DISC_X}, 0.0, {DISC_Z}]\nradius = {DISC_RADIUS}\n\
             vp = 3150.0\nvs = 1559.0\nrho = 2500.0\n"
        );
    }
    for x in SHOTS {
        s += &format!(
            "[[source]]\nposition = [{x}, 0.0, {LINE_Z}]\nforce = [0.0, 0.0, 1e9]\n\
             wavelet = {{ kind = \"ricker\", frequency = {F0}, delay = {DELAY} }}\n"
        );
    }
    s += &format!(
        "[receivers]\ncomponents = [\"vx\", \"vz\"]\n[[receivers.line]]\n\
         from = [{LINE_FROM}, 0.0, {LINE_Z}]\nto = [{LINE_TO}, 0.0, {LINE_Z}]\n\
         count = {RECEIVERS}\n"
    );
    s += &format!(
        "[inversion]\nobserved = \"unused\"\nparameters = [\"vp\", \"vs\"]\niterations = 1\n\
         max_step = 0.25\nreconstruct = false\nfixed_above = {FIXED_ABOVE}\n"
    );
    s
}

/// Where the files go: where `report/report.py run` says, and otherwise under `out/report/`.
fn raw_dir() -> PathBuf {
    let dir = std::env::var_os("VIBE_RATIONS_REPORT_RAW")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("out/report/raw/theory/contributions")
        });
    fs::create_dir_all(&dir).expect("a writable directory");
    dir
}

struct Setup {
    config: Config,
    start: Model,
    truth: Model,
    observed: Vec<Observed>,
}

/// The start and the truth on one operator (Δt, the layers' damping and the coefficients'
/// band shared), and each shot's observed traces from the truth.
fn setup() -> Setup {
    let base = Path::new(".");
    let mut start_cfg = Config::from_toml(&survey(false)).unwrap();
    let mut truth_cfg = Config::from_toml(&survey(true)).unwrap();
    let op = shared_operator(&start_cfg, &truth_cfg, base).unwrap();
    for c in [&mut start_cfg, &mut truth_cfg] {
        c.time.dt = Some(op.dt);
        c.time.courant = None;
        c.boundary.pml_vp_max = Some(op.pml_vp_max);
        c.scheme.optimised_for = op.optimised_for;
    }
    let grid = Simulation::grid(&start_cfg).unwrap();
    let start = Model::from_config(grid, &start_cfg.model, base).unwrap();
    let truth = Model::from_config(grid, &truth_cfg.model, base).unwrap();
    let observed = (0..start_cfg.sources.len())
        .map(|s| {
            let mut sim =
                Simulation::with_model(&start_cfg.shot(s).unwrap(), truth.clone()).unwrap();
            sim.run(None, false).unwrap();
            sim.finish();
            sim.receivers.traces.into()
        })
        .collect();
    Setup {
        config: start_cfg,
        start,
        truth,
        observed,
    }
}

fn inversion(s: &Setup) -> Inversion {
    let settings = s.config.inversion.clone().unwrap();
    Inversion::new(
        &s.config,
        s.start.clone(),
        s.observed.clone(),
        &settings,
        Compute::Cpu,
    )
    .unwrap()
}

/// A Gaussian change of v_s at (x, z), as relative unknowns.
fn change(inversion: &Inversion, model: &Model, x: f64, z: f64) -> Vec<f64> {
    let mut v = vec![0.0; inversion.unknowns()];
    let g = model.grid;
    let mut offset = 0;
    for (p, nodes) in inversion.free() {
        if *p == Parameter::Vs {
            for (i, &n) in nodes.iter().enumerate() {
                let pos = g.position([n % g.n[0], 0, n / g.n[0]]);
                let r2 = (pos[0] - x).powi(2) + (pos[2] - z).powi(2);
                v[offset + i] = CHANGE * maths::exp(-r2 / (2.0 * CHANGE_WIDTH * CHANGE_WIDTH));
            }
        }
        offset += nodes.len();
    }
    v
}

/// The v_s part of a vector of unknowns on the plane inside the layers, (z, x), z down, and
/// zero where the model is held.
fn vs_plane(inversion: &Inversion, model: &Model, values: &[f64]) -> Vec<f32> {
    let g = model.grid;
    let mut full = vec![0.0f32; g.interior_len()];
    let mut offset = 0;
    for (p, nodes) in inversion.free() {
        if *p == Parameter::Vs {
            for (i, &n) in nodes.iter().enumerate() {
                full[n] = values[offset + i] as f32;
            }
        }
        offset += nodes.len();
    }
    let mut out = Vec::with_capacity((NX - 2 * PML) * (NZ - 2 * PML));
    for k in PML..NZ - PML {
        for i in PML..NX - PML {
            out.push(full[i + g.n[0] * k]);
        }
    }
    out
}

/// A model's relative change of v_s from the start's, on the plane inside the layers.
fn vs_change(start: &Model, model: &Model) -> Vec<f32> {
    let g = model.grid;
    let (v, v0) = (model.values(Parameter::Vs), start.values(Parameter::Vs));
    let mut out = Vec::with_capacity((NX - 2 * PML) * (NZ - 2 * PML));
    for k in PML..NZ - PML {
        for i in PML..NX - PML {
            let n = g.interior_idx(i, 0, k);
            out.push((v[n] as f64 / v0[n] as f64 - 1.0) as f32);
        }
    }
    out
}

fn norm(a: &[f64]) -> f64 {
    a.iter().map(|x| x * x).sum::<f64>().sqrt()
}

#[test]
#[ignore]
fn contributions() {
    let raw = raw_dir();
    let shape = [NZ - 2 * PML, NX - 2 * PML];
    let s = setup();
    let write = |name: &str, values: &[f32]| {
        npy::write(&raw.join(format!("{name}.npy")), &shape, values).unwrap();
    };
    write("true_vs", &vs_change(&s.start, &s.truth));

    // The gradient and the products, at the start.
    let first = inversion(&s);
    let misfit = first.misfit();
    write("gradient", &vs_plane(&first, &s.start, first.gradient()));
    let places = [
        ("inside", DISC_X, DISC_Z),
        ("mirror", 2.0 * MIRROR_X - DISC_X, DISC_Z),
    ];
    let mut parts = serde_json::Map::new();
    for (name, x, z) in places {
        let v = change(&first, &s.start, x, z);
        let gn = first.gauss_newton_product(&s.start, &v).unwrap();
        let whole = first.hessian_product(&s.start, &v).unwrap();
        let second: Vec<f64> = whole.iter().zip(&gn).map(|(h, g)| h - g).collect();
        write(
            &format!("gauss_newton_{name}"),
            &vs_plane(&first, &s.start, &gn),
        );
        write(
            &format!("second_order_{name}"),
            &vs_plane(&first, &s.start, &second),
        );
        let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        println!(
            "{name}: |S| / |G| = {:.3}, v'Gv = {:.3e}, v'Sv = {:.3e}",
            norm(&second) / norm(&gn),
            dot(&v, &gn),
            dot(&v, &second)
        );
        parts.insert(
            name.into(),
            json!({
                "at": [x, z],
                "second_over_gauss_newton": norm(&second) / norm(&gn),
                "gauss_newton_curvature": dot(&v, &gn),
                "second_order_curvature": dot(&v, &second),
            }),
        );
    }

    // One update each: L-BFGS's first step (the preconditioned gradient, scaled by the line
    // search), and a truncated Newton step on each kind of Hessian.
    let mut steps = serde_json::Map::new();
    let mut lbfgs = first;
    let it = lbfgs.iterate().unwrap().expect("a step down the gradient");
    write("step_gradient", &vs_change(&s.start, lbfgs.model()));
    steps.insert(
        "gradient".into(),
        json!({"misfit": it.misfit / misfit, "trials": it.trials, "products": 0}),
    );
    drop(lbfgs);
    for (name, curvature) in [
        ("gauss_newton", Curvature::GaussNewton),
        ("full", Curvature::Full),
    ] {
        let mut newton = inversion(&s);
        let (it, inner) = newton
            .newton_iterate(curvature, PRODUCTS, TOLERANCE)
            .unwrap();
        let it = it.expect("a Newton step that lowers the misfit");
        write(
            &format!("step_{name}"),
            &vs_change(&s.start, newton.model()),
        );
        println!(
            "{name}: misfit {:.4} of the start's, {} products, residual {:.3}, negative \
             curvature {}",
            it.misfit / misfit,
            inner.products,
            inner.residual,
            inner.negative_curvature
        );
        steps.insert(
            name.into(),
            json!({
                "misfit": it.misfit / misfit,
                "trials": it.trials,
                "products": inner.products,
                "residual": inner.residual,
                "negative_curvature": inner.negative_curvature,
            }),
        );
    }

    let measured = json!({
        "misfit": misfit,
        "parts": parts,
        "steps": steps,
        "facts": {
            "extent": [
                PML as f64 * H - H / 2.0,
                (NX - PML - 1) as f64 * H + H / 2.0,
                PML as f64 * H - H / 2.0,
                (NZ - PML - 1) as f64 * H + H / 2.0,
            ],
            "shots": SHOTS,
            "line": [LINE_FROM, LINE_TO, LINE_Z, RECEIVERS as f64],
            "disc": [DISC_X, DISC_Z, DISC_RADIUS],
            "mirror_x": MIRROR_X,
            "change": [CHANGE_WIDTH, CHANGE],
            "fixed_above": FIXED_ABOVE,
            "products": PRODUCTS,
            "tolerance": TOLERANCE,
            "frequency": F0,
            "spacing": H,
        },
    });
    fs::write(
        raw.join("measured.json"),
        serde_json::to_string_pretty(&measured).unwrap(),
    )
    .unwrap();
}
