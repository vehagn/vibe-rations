//! The wavefields of a Hessian product, for the report's pictures of them
//! (`report/experiments/theory/wavefields.toml`): one product in 2D, taken three ways, with the
//! vertical velocity of each of its wavefields kept at a few times, and the gradient and the
//! product's parts at the nodes.
//!
//! The survey: a homogeneous Poisson solid, a vertical force and a line of receivers 250 m
//! down, absorbing layers all round. The observed traces come from the same solid with a
//! slower disc in it; the product is taken at the homogeneous start, for a small change of
//! $v_s$ elsewhere, between the receivers and the disc. The three ways are the whole product
//! (the residuals and the Born traces both drive the adjoint run's change), the Gauss–Newton
//! product (no residuals, so no adjoint field: only the Born traces drive the change), and the
//! second-order part (the residuals but no Born traces: only the adjoint field scattered by
//! the change drives it). The first is the sum of the other two, which the test checks.
//!
//! Nothing here depends on the clock or the machine. Ignored: `report/report.py run
//! theory/wavefields` runs it and records the commit it ran at.

use std::fs;
use std::path::{Path, PathBuf};

use vibe_rations::born::Change;
use vibe_rations::config::Config;
use vibe_rations::gradient::{balancing_weights, l2_misfit};
use vibe_rations::hessian::{Product, Wavefield, hessian_product_watched};
use vibe_rations::inversion::shared_operator;
use vibe_rations::model::Model;
use vibe_rations::npy;
use vibe_rations::receiver::Receivers;
use vibe_rations::simulation::Simulation;
use vibe_rations::solver::Solver;

/// The misfit and its derivative in every sample, from the receivers.
type AdjointSource<'a> = &'a dyn Fn(&Receivers) -> anyhow::Result<(f64, Vec<Vec<f32>>)>;
/// The misfit's second derivative in the samples, applied to the Born traces.
type Curvature<'a> = &'a dyn Fn(&[Vec<f32>]) -> anyhow::Result<Vec<Vec<f32>>>;

/// The survey, with the disc of the true model when `disc` is set.
fn survey(disc: bool) -> String {
    let disc = if disc {
        format!(
            "[[model.sphere]]\ncenter = [{DISC_X}, 0.0, {DISC_Z}]\nradius = {DISC_RADIUS}\n\
             vp = 3150.0\nvs = 1559.0\nrho = 2500.0\n"
        )
    } else {
        String::new()
    };
    format!(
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
        {disc}
        [[source]]
        position = [{SOURCE_X}, 0.0, {LINE_Z}]
        force = [0.0, 0.0, 1e9]
        wavelet = {{ kind = "ricker", frequency = {F0}, delay = {DELAY} }}
        [receivers]
        components = ["vx", "vz"]
        [[receivers.line]]
        from = [{LINE_FROM}, 0.0, {LINE_Z}]
        to = [{LINE_TO}, 0.0, {LINE_Z}]
        count = {RECEIVERS}
        "#
    )
}

const NX: usize = 201;
const NZ: usize = 131;
const H: f64 = 10.0;
const PML: usize = 20;
const DURATION: f64 = 1.6;
const F0: f64 = 10.0;
const DELAY: f64 = 0.16;
const SOURCE_X: f64 = 500.0;
const LINE_Z: f64 = 250.0;
const LINE_FROM: f64 = 250.0;
const LINE_TO: f64 = 1750.0;
const RECEIVERS: usize = 151;
const DISC_X: f64 = 1200.0;
const DISC_Z: f64 = 800.0;
const DISC_RADIUS: f64 = 80.0;
/// Where the model changes, and how: a Gaussian bump of relative size `CHANGE` in v_s, of
/// standard deviation `CHANGE_WIDTH`.
const CHANGE_X: f64 = 1000.0;
const CHANGE_Z: f64 = 550.0;
const CHANGE_WIDTH: f64 = 20.0;
const CHANGE: f64 = 0.01;
/// The times of the pictures, in seconds.
const TIMES: [f64; 6] = [0.3, 0.45, 0.6, 0.75, 0.9, 1.05];
/// Which of them the report shows.
const SHOWN: [usize; 4] = [1, 2, 3, 4];

/// Where the files go: where `report/report.py run` says, and otherwise under `out/report/`.
fn dir(variable: &str, kind: &str) -> PathBuf {
    let dir = std::env::var_os(variable)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("out/report")
                .join(kind)
                .join("theory/wavefields")
        });
    fs::create_dir_all(&dir).expect("a writable directory");
    dir
}

/// The vertical velocity on the plane y = 0 inside the layers, (z, x), z down.
fn plane(s: &Solver) -> Vec<f32> {
    let g = s.grid();
    let vz = s.fields.velocities()[2];
    let mut out = Vec::with_capacity((NX - 2 * PML) * (NZ - 2 * PML));
    for k in PML..NZ - PML {
        for i in PML..NX - PML {
            out.push(vz[g.idx(i, 0, k)]);
        }
    }
    out
}

/// An interior-only array's plane inside the layers, as [`plane`] takes it.
fn inside(g: &vibe_rations::grid::Grid, values: &[f64]) -> Vec<f32> {
    let mut out = Vec::new();
    for k in PML..NZ - PML {
        for i in PML..NX - PML {
            out.push(values[g.interior_idx(i, 0, k)] as f32);
        }
    }
    out
}

#[test]
#[ignore]
fn wavefields() {
    let base = Path::new(".");
    let mut start = Config::from_toml(&survey(false)).unwrap();
    let mut truth = Config::from_toml(&survey(true)).unwrap();
    // One operator for both, so the residual is the disc's alone.
    let operator = shared_operator(&start, &truth, base).unwrap();
    for cfg in [&mut start, &mut truth] {
        cfg.time.dt = Some(operator.dt);
        cfg.time.courant = None;
        cfg.boundary.pml_vp_max = Some(operator.pml_vp_max);
        cfg.scheme.optimised_for = operator.optimised_for;
    }
    let mut observed = Simulation::new(&truth, base).unwrap();
    observed.run(None, false).unwrap();
    let true_vs = observed.solver.model().vs.clone();
    let observed = observed.receivers;
    let weights = balancing_weights(&observed.traces, &observed.components);
    let observed = observed.traces;

    let model = Model::from_config(Simulation::grid(&start).unwrap(), &start.model, base).unwrap();
    let g = model.grid;
    let mut dvs = vec![0.0f64; g.interior_len()];
    for k in 0..NZ {
        for i in 0..NX {
            let [x, _, z] = g.position([i, 0, k]);
            let r2 = (x - CHANGE_X).powi(2) + (z - CHANGE_Z).powi(2);
            dvs[g.interior_idx(i, 0, k)] = CHANGE
                * model.vs[g.interior_idx(i, 0, k)] as f64
                * (-r2 / (2.0 * CHANGE_WIDTH * CHANGE_WIDTH)).exp();
        }
    }
    let zero = vec![0.0f64; g.interior_len()];
    let speeds = [zero.as_slice(), dvs.as_slice(), zero.as_slice()];
    let change = Change::from_velocities(&model, speeds);

    let residuals = |r: &Receivers| l2_misfit(&r.traces, &observed, &weights);
    let silent = |r: &Receivers| Ok((0.0, r.traces.iter().map(|t| vec![0.0; t.len()]).collect()));
    // The L2 misfit's second derivative in the samples, w_c on component c.
    let curvature = |d: &[Vec<f32>]| -> anyhow::Result<Vec<Vec<f32>>> {
        Ok(d.iter()
            .zip(&weights)
            .map(|(d, &w)| d.iter().map(|&x| (w * x as f64) as f32).collect())
            .collect())
    };
    let flat = |d: &[Vec<f32>]| -> anyhow::Result<Vec<Vec<f32>>> {
        Ok(d.iter().map(|t| vec![0.0; t.len()]).collect())
    };

    let dt = Simulation::new(&start, base).unwrap().solver.dt();
    let steps: Vec<usize> = TIMES
        .iter()
        .map(|t| ((t / dt) - 0.5).round() as usize)
        .collect();
    let raw = dir("VIBE_RATIONS_REPORT_RAW", "raw");
    let shape = [NZ - 2 * PML, NX - 2 * PML];
    let product = |label: &str,
                   adjoint_source: AdjointSource,
                   curvature: Curvature,
                   keep: &[Wavefield]|
     -> Product {
        let mut sim = Simulation::new(&start, base).unwrap();
        hessian_product_watched(
            &mut sim,
            &change,
            adjoint_source,
            curvature,
            None,
            |w, n, s| {
                if let Some(t) = steps.iter().position(|&m| m == n)
                    && keep.contains(&w)
                {
                    let name = match w {
                        Wavefield::Forward => "forward",
                        Wavefield::Born => "born",
                        Wavefield::Adjoint => "adjoint",
                        Wavefield::ChangedAdjoint => label,
                    };
                    npy::write(&raw.join(format!("{name}_{t}.npy")), &shape, &plane(s)).unwrap();
                }
            },
        )
        .unwrap()
    };
    use Wavefield::*;
    let whole = product(
        "changed",
        &residuals,
        &curvature,
        &[Forward, Born, Adjoint, ChangedAdjoint],
    );
    let gauss_newton = product(
        "changed_gauss_newton",
        &silent,
        &curvature,
        &[ChangedAdjoint],
    );
    let second = product("changed_second_order", &residuals, &flat, &[ChangedAdjoint]);

    // The gradient and the product's parts in v_s, inside the layers.
    let in_vs = |p: &Product| p.velocities(&model, speeds)[1].clone();
    let gradient = whole.gradient.velocities(&model)[1].clone();
    let [h, gn, so] = [&whole, &gauss_newton, &second].map(in_vs);
    for (name, values) in [
        ("gradient", &gradient),
        ("product", &h),
        ("product_gauss_newton", &gn),
        ("product_second_order", &so),
        ("change", &dvs),
    ] {
        npy::write(
            &raw.join(format!("{name}.npy")),
            &shape,
            &inside(&g, values),
        )
        .unwrap();
    }
    let true_vs: Vec<f64> = true_vs.iter().map(|&v| v as f64).collect();
    npy::write(&raw.join("true_vs.npy"), &shape, &inside(&g, &true_vs)).unwrap();

    // The whole product is the sum of the other two, to single-precision round-off; and how
    // large each part is, outside the layers.
    let norm = |a: &[f64]| {
        inside(&g, a)
            .iter()
            .map(|&x| (x as f64).powi(2))
            .sum::<f64>()
            .sqrt()
    };
    let sum: Vec<f64> = gn.iter().zip(&so).map(|(a, b)| a + b).collect();
    let apart: Vec<f64> = h.iter().zip(&sum).map(|(a, b)| a - b).collect();
    let closure = norm(&apart) / norm(&h);
    let ratio = norm(&so) / norm(&gn);
    println!(
        "dt {dt:.6e} s, steps {steps:?}; |H - (G + S)| / |H| = {closure:.1e}; |S| / |G| = {ratio:.3}"
    );
    assert!(closure < 1e-4, "{closure}");
    let shown: Vec<usize> = SHOWN.to_vec();
    let measured = serde_json::json!({
        "dt": dt,
        "steps": steps.len(),
        "closure": closure,
        "second_order_over_gauss_newton": ratio,
        "misfit": whole.misfit,
        "facts": {
            "shown": shown,
            "times": steps.iter().map(|&n| (n as f64 + 0.5) * dt).collect::<Vec<_>>(),
            "extent": [
                PML as f64 * H - H / 2.0,
                (NX - PML - 1) as f64 * H + H / 2.0,
                PML as f64 * H - H / 2.0,
                (NZ - PML - 1) as f64 * H + H / 2.0,
            ],
            "source": [SOURCE_X, LINE_Z],
            "line": [LINE_FROM, LINE_TO, LINE_Z, RECEIVERS as f64],
            "disc": [DISC_X, DISC_Z, DISC_RADIUS],
            "change_at": [CHANGE_X, CHANGE_Z, CHANGE_WIDTH, CHANGE],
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
