//! What the report's "Numerical method" section quotes about the scheme itself, taken from
//! the solver's own code so that the report follows it: the stencils' coefficients, their
//! stability limits and phase errors, the dispersion curves with and without leapfrog's time
//! error, and the defaults a run takes (`report/experiments/numerics/stencils.toml`).
//!
//! Nothing here runs a simulation: the curves are the scheme's von Neumann analysis, made
//! with `Stencil::response`, which is what the update kernels apply. Ignored:
//! `report/report.py run numerics/stencils` runs it and records the commit it ran at.

use std::f64::consts::PI;
use std::fs;
use std::path::{Path, PathBuf};

use vibe_rations::config::{BoundaryConfig, Coefficients, SchemeConfig, default_courant};
use vibe_rations::cpml::default_reflection;
use vibe_rations::fd::{MAX_ORDER, Stencil};
use vibe_rations::grid::Grid;
use vibe_rations::simulation::{PHASE_TOLERANCE, min_points_per_wavelength, stable_dt};
use vibe_rations::source::Wavelet;

/// Where an experiment's reduced results go: where `report/report.py run` says, and
/// otherwise under `out/report/`, so that a run by hand never touches the committed data.
fn data_dir(experiment: &str) -> PathBuf {
    let dir = std::env::var_os("VIBE_RATIONS_REPORT_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("out/report/data")
                .join(experiment)
        });
    fs::create_dir_all(&dir).expect("a data directory");
    dir
}

fn write_csv(path: &Path, header: &[&str], rows: &[Vec<String>]) {
    let mut text = header.join(",") + "\n";
    for row in rows {
        assert_eq!(row.len(), header.len(), "{}", path.display());
        text += &(row.join(",") + "\n");
    }
    fs::write(path, text).expect("a writable data directory");
}

/// A number for a table: `digits` significant digits, never in exponent form.
fn fixed(x: f64, digits: usize) -> String {
    if x == 0.0 {
        return "0".into();
    }
    let exponent = x.abs().log10().floor() as i32;
    let decimals = (digits as i32 - 1 - exponent).max(0) as usize;
    format!("{x:.decimals$}")
}

/// A number for a curve.
fn sci(x: f64) -> String {
    format!("{x:.5e}")
}

/// Unit vectors from the axis to the diagonal, (1, i/m, j/m) normalised for 0 ≤ j ≤ i ≤ m:
/// every direction up to permutations and signs, which leave the error unchanged.
fn directions(m: usize) -> Vec<[f64; 3]> {
    let mut out = Vec::new();
    for i in 0..=m {
        for j in 0..=i {
            let v = [1.0, i as f64 / m as f64, j as f64 / m as f64];
            let norm = v.iter().map(|x| x * x).sum::<f64>().sqrt();
            out.push(v.map(|x| x / norm));
        }
    }
    out
}

/// The largest relative error of the phase speed over the directions, for waves of
/// |k|·h = `xi` on a cubic grid with the time error removed: | |K| / (|k| h) - 1 |.
fn speed_error(stencil: &Stencil, xi: f64, directions: &[[f64; 3]]) -> f64 {
    directions
        .iter()
        .map(|d| {
            let k = d
                .iter()
                .map(|&di| stencil.response(xi * di).powi(2))
                .sum::<f64>()
                .sqrt();
            (k / xi - 1.0).abs()
        })
        .fold(0.0, f64::max)
}

/// The fewest grid points per wavelength at which the phase speed is within `tolerance`
/// in every direction, for every longer wave too.
fn points_needed(stencil: &Stencil, tolerance: f64, directions: &[[f64; 3]]) -> f64 {
    let worst_from = |ppw: f64| {
        (0..400)
            .map(|s| 2.0 * PI / (ppw * (1.0 + s as f64 * 0.01)))
            .map(|xi| speed_error(stencil, xi, directions))
            .fold(0.0, f64::max)
    };
    let (mut lo, mut hi) = (2.0, 400.0);
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if worst_from(mid) <= tolerance {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

/// The phase speed's relative error along an axis of a cubic grid for a wave of speed `v`
/// (in units of the fastest P speed) and k·h = `xi`, stepped at the fraction `courant` of the
/// stability limit: the leapfrog's dispersion relation,
/// sin(ω dt/2) = (v dt / 2h) K(kh), against ω = v k.
fn stepped_speed_error(stencil: &Stencil, v: f64, xi: f64, courant: f64) -> f64 {
    let dt = courant / (stencil.sum_abs() * 3f64.sqrt());
    let omega = 2.0 / dt * (0.5 * v * dt * stencil.response(xi)).asin();
    omega / (v * xi) - 1.0
}

/// The stencils' tables and curves and the scheme's defaults.
#[test]
#[ignore = "writes the report's data: report/report.py run numerics/stencils"]
fn stencils() {
    let dir = data_dir("numerics/stencils");
    let directions = directions(12);
    let orders: Vec<usize> = (2..=MAX_ORDER).step_by(2).collect();
    let taylor = |order: usize| Stencil::taylor(order).expect("an order on offer");
    let optimised = |order: usize, ppw: f64| {
        Stencil::optimised(order, 2.0 * PI / ppw, PHASE_TOLERANCE).expect("an order on offer")
    };
    let cube = Grid::new([8, 8, 8], [1.0; 3]);
    let square = Grid::new([8, 1, 8], [1.0; 3]);

    // The coefficients, a row per n: Taylor's at four orders, and order 8 optimised for its
    // recommended sampling.
    let shown = [4, 8, 12, 16];
    let design_ppw = min_points_per_wavelength(8, Coefficients::Optimised);
    let optimised8 = optimised(8, design_ppw);
    let mut rows = Vec::new();
    for n in 0..MAX_ORDER / 2 {
        let mut row = vec![(n + 1).to_string()];
        for order in shown {
            let s = taylor(order);
            row.push(
                s.coefficients()
                    .get(n)
                    .map_or(String::new(), |&c| fixed(c, 6)),
            );
        }
        row.push(
            optimised8
                .coefficients()
                .get(n)
                .map_or(String::new(), |&c| fixed(c, 6)),
        );
        rows.push(row);
    }
    write_csv(
        &dir.join("coefficients.csv"),
        &["n", "t4", "t8", "t12", "t16", "o8"],
        &rows,
    );

    // Each order at a glance: reach, Σ|cₙ|, the largest stable vp·dt/h in 3D and 2D, the
    // sampling a phase speed within 0.1% takes, and the sampling the solver asks for.
    let rows: Vec<Vec<String>> = orders
        .iter()
        .map(|&order| {
            let s = taylor(order);
            vec![
                order.to_string(),
                s.half_length().to_string(),
                fixed(s.sum_abs(), 5),
                fixed(stable_dt(&cube, 1.0, &s), 3),
                fixed(stable_dt(&square, 1.0, &s), 3),
                fixed(points_needed(&s, 1e-3, &directions), 3),
                fixed(min_points_per_wavelength(order, Coefficients::Taylor), 2),
                fixed(min_points_per_wavelength(order, Coefficients::Optimised), 2),
            ]
        })
        .collect();
    write_csv(
        &dir.join("orders.csv"),
        &[
            "order",
            "reach",
            "sum",
            "courant3d",
            "courant2d",
            "ppw_tenth_percent",
            "ppw_taylor",
            "ppw_optimised",
        ],
        &rows,
    );

    // Optimised against Taylor at the sampling the solver recommends for each order: the
    // largest phase error per node over every direction up to that sampling's wavenumber.
    let mut rows = Vec::new();
    for &order in &orders[1..] {
        let ppw = min_points_per_wavelength(order, Coefficients::Optimised);
        let band = 2.0 * PI / ppw;
        let (t, o) = (taylor(order), optimised(order, ppw));
        let kept = o.band().expect("an optimised stencil has a band");
        rows.push(vec![
            order.to_string(),
            fixed(ppw, 2),
            fixed(2.0 * PI / kept, 3),
            format!("{:.1e}", t.phase_error(band)),
            format!("{:.1e}", o.phase_error(band)),
            fixed(t.phase_error(band) / o.phase_error(band), 2),
            fixed(o.sum_abs() / t.sum_abs(), 4),
        ]);
    }
    write_csv(
        &dir.join("optimised.csv"),
        &[
            "order",
            "ppw",
            "ppw_kept",
            "taylor",
            "optimised",
            "gain",
            "sum_ratio",
        ],
        &rows,
    );

    // The phase speed's error against the sampling, time error removed: Taylor at five
    // orders, and optimised ones designed for the sampling the solver recommends.
    let curves: Vec<(String, Stencil)> = [2, 4, 8, 12, 16]
        .into_iter()
        .map(|order| (format!("t{order}"), taylor(order)))
        .chain([8, 12, 16].into_iter().map(|order| {
            let ppw = min_points_per_wavelength(order, Coefficients::Optimised);
            (format!("o{order}"), optimised(order, ppw))
        }))
        .collect();
    let samples = 160;
    let rows: Vec<Vec<String>> = (0..=samples)
        .map(|s| {
            // From 2.2 to 20 points per wavelength, evenly in the logarithm.
            let ppw = 2.2 * (20.0f64 / 2.2).powf(s as f64 / samples as f64);
            let xi = 2.0 * PI / ppw;
            let mut row = vec![sci(ppw)];
            row.extend(
                curves
                    .iter()
                    .map(|(_, stencil)| sci(speed_error(stencil, xi, &directions).max(1e-12))),
            );
            row
        })
        .collect();
    let mut header = vec!["ppw"];
    header.extend(curves.iter().map(|(name, _)| name.as_str()));
    write_csv(&dir.join("dispersion.csv"), &header, &rows);

    // Leapfrog's time error beside the spatial one, along an axis of a cubic grid in a
    // Poisson solid (vp = √3 vs) at 0.85 of the stability limit: an S wave by its sampling,
    // and the P wave of the same frequency, which has √3 times as many points.
    let courant = default_courant(SchemeConfig::default().order, true);
    let vs = 1.0 / 3f64.sqrt();
    let rows: Vec<Vec<String>> = (0..=samples)
        .map(|s| {
            let ppw = 3.0 * (20.0f64 / 3.0).powf(s as f64 / samples as f64);
            let xi = 2.0 * PI / ppw;
            let mut row = vec![sci(ppw)];
            for order in [4, 8] {
                let st = taylor(order);
                row.push(sci(st.response(xi) / xi - 1.0));
                row.push(sci(stepped_speed_error(&st, vs, xi, courant)));
                row.push(sci(st.response(xi * vs) / (xi * vs) - 1.0));
                row.push(sci(stepped_speed_error(&st, 1.0, xi * vs, courant)));
            }
            row
        })
        .collect();
    write_csv(
        &dir.join("leapfrog.csv"),
        &[
            "ppw",
            "s4_space",
            "s4_stepped",
            "p4_space",
            "p4_stepped",
            "s8_space",
            "s8_stepped",
            "p8_space",
            "p8_stepped",
        ],
        &rows,
    );

    // The defaults and the few numbers the text quotes.
    let scheme = SchemeConfig::default();
    let boundary = BoundaryConfig::default();
    let default = taylor(scheme.order);
    let ricker = Wavelet::Ricker { f0: 1.0, t0: 0.0 };
    let o8 = &optimised8;
    let o8_band = 2.0 * PI / design_ppw;
    // The sampling at which every longer wave's phase speed is within 0.1%.
    let tenth = |order: usize| points_needed(&taylor(order), 1e-3, &directions);
    let values = serde_json::json!({
        "order": scheme.order,
        "max_order": MAX_ORDER,
        "coefficients": match scheme.coefficients {
            Coefficients::Optimised => "optimised",
            Coefficients::Taylor => "taylor",
        },
        "remove_time_dispersion": scheme.remove_time_dispersion,
        "courant": courant,
        "courant_kept_order_4": default_courant(4, false),
        "courant_kept_order_8": default_courant(8, false),
        "phase_tolerance": PHASE_TOLERANCE,
        "max_frequency_factor": ricker.max_frequency() / ricker.dominant_frequency(),
        "sum_abs": fixed(default.sum_abs(), 5),
        "courant3d": fixed(stable_dt(&cube, 1.0, &default), 3),
        "courant3d_used": fixed(courant * stable_dt(&cube, 1.0, &default), 3),
        "dt_2d_over_3d": fixed(stable_dt(&square, 1.0, &default) / stable_dt(&cube, 1.0, &default), 4),
        "ppw_tenth_2": fixed(tenth(2), 2),
        "ppw_tenth_4": fixed(tenth(4), 2),
        "ppw_tenth_8": fixed(tenth(8), 2),
        "nodes_4_over_8": fixed((tenth(4) / tenth(8)).powi(3), 2),
        "steps_kept_over_removed": fixed(courant / default_courant(8, false), 2),
        "ppw_taylor": min_points_per_wavelength(scheme.order, Coefficients::Taylor),
        "ppw_optimised": min_points_per_wavelength(scheme.order, Coefficients::Optimised),
        "o8_design_ppw": design_ppw,
        "o8_kept_ppw": fixed(2.0 * PI / o8.band().expect("a band"), 3),
        "o8_taylor_error": format!("{:.1e}", default.phase_error(o8_band)),
        "o8_optimised_error": format!("{:.1e}", o8.phase_error(o8_band)),
        "o8_gain": fixed(default.phase_error(o8_band) / o8.phase_error(o8_band), 2),
        "o8_sum_ratio_percent": fixed(100.0 * (o8.sum_abs() / default.sum_abs() - 1.0), 2),
        "pml_width": boundary.pml_width,
        "pml_power": boundary.pml_power,
        "pml_kappa_max": boundary.pml_kappa_max,
        "pml_sponge": boundary.pml_sponge,
        "pml_reflection_5": format!("{:.0e}", default_reflection(5)),
        "pml_reflection_10": format!("{:.0e}", default_reflection(10)),
        "pml_reflection_20": format!("{:.0e}", default_reflection(20)),
        "free_surface": boundary.free_surface,
    });
    let text = serde_json::to_string_pretty(&values).expect("values that serialise") + "\n";
    fs::write(dir.join("values.json"), text).expect("a writable data directory");

    // What the report's text takes for granted about these numbers.
    assert_eq!(taylor(4).coefficients(), [9.0 / 8.0, -1.0 / 24.0]);
    assert!(o8.phase_error(o8_band) < default.phase_error(o8_band));
    assert!(o8.sum_abs() > default.sum_abs());
    println!("wrote {}", dir.display());
}
