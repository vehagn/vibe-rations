//! The report's verification studies (`report/sections/verification.tex`): whole simulations
//! against closed-form solutions, with the traces, tables and convergence rates written as
//! data files for the report's figures (`common::report`).
//!
//! Not part of the regular suite: each is an experiment of the report, listed in
//! `report/experiments/verification/` and run by `report/report.py`, or alone with
//! `just verification <name>`. The checks that gate every commit are in `physics.rs`, which
//! records its numbers for the report too.

// The closed forms and helpers the physics tests share, kept beside them.
#[path = "../tests/common/mod.rs"]
mod common;

use std::f64::consts::PI;

use common::report::{self, Report};
use common::*;
use vibe_rations::cpml::PmlSettings;
use vibe_rations::fd::Stencil;
use vibe_rations::grid::Grid;
use vibe_rations::model::Model;
use vibe_rations::receiver::Component;
use vibe_rations::simulation::{Simulation, stable_dt};
use vibe_rations::solver::{Field, Solver};
use vibe_rations::source::Wavelet;

/// The largest absolute value.
fn peak(v: &[f64]) -> f64 {
    v.iter().fold(0.0f64, |m, x| m.max(x.abs()))
}

/// `v` divided by `scale`.
fn scaled(v: &[f64], scale: f64) -> Vec<f64> {
    v.iter().map(|x| x / scale).collect()
}

/// a - b.
fn difference(a: &[f64], b: &[f64]) -> Vec<f64> {
    a.iter().zip(b).map(|(x, y)| x - y).collect()
}

/// A trace against its exact answer as curves for a figure: time, both divided by the exact
/// one's peak, and their difference on the same scale.
fn trace_curves(data: Report, name: &str, times: &[f64], got: &[f64], exact: &[f64]) {
    let scale = peak(exact);
    let (got, exact) = (scaled(got, scale), scaled(exact, scale));
    data.thin_curves(
        name,
        &[
            ("t", times),
            ("solver", &got),
            ("exact", &exact),
            ("difference", &difference(&got, &exact)),
        ],
        400,
    );
}

/// What the scheme of a run is called in the tables.
fn scheme_name(sim: &Simulation) -> String {
    format!(
        "order {}{}",
        sim.solver.stencil().order(),
        if sim.solver.stencil().band().is_some() {
            ", optimised"
        } else {
            ""
        }
    )
}

/// An explosion and a point force in a homogeneous full space against the closed forms of
/// Aki & Richards (2002, §4.2–4.3), as `physics.rs` tests them, at the default scheme: the
/// traces for the report's figure and the misfit at every receiver.
#[test]
#[ignore = "an experiment of the report: `just verification full_space`"]
fn full_space() {
    let data = Report::new("full-space");
    // The explosion: radial velocity at four receivers, 100 to 250 m away.
    let source = [400.0, 400.0, 400.0];
    let receivers = [
        [550.0, 400.0, 400.0],
        [400.0, 400.0, 650.0],
        [500.0, 500.0, 500.0],
        [400.0, 300.0, 400.0],
    ];
    let points: String = receivers
        .iter()
        .map(|p| format!("[[receivers.point]]\nposition = {p:?}\n"))
        .collect();
    let sim = simulate(&homogeneous(
        [81, 81, 81],
        12,
        false,
        0.3,
        &format!(
            r#"
            [[source]]
            position = {source:?}
            explosion = 1e13
            wavelet = {{ kind = "ricker", frequency = 15.0 }}
            [receivers]
            components = ["vx", "vy", "vz"]
            {points}
            "#
        ),
    ));
    let w = Wavelet::Ricker {
        f0: 15.0,
        t0: 1.2 / 15.0,
    };
    let times = sim.sample_times();
    data.value("scheme", scheme_name(&sim));
    data.value("courant", sim.solver.dt() / sim.info.dt_stable);
    // The medium of this file's homogeneous runs.
    data.value("vp", VP);
    data.value("vs", VS);
    data.value("rho", RHO);
    data.value(
        "explosion_points_per_wavelength",
        sim.info.points_per_wavelength * VP / VS,
    );
    for (r, &p) in receivers.iter().enumerate() {
        let d = sub(p, source);
        let dist = norm(d);
        let [vx, vy, vz] = [Component::Vx, Component::Vy, Component::Vz].map(|c| trace(&sim, c, r));
        let radial: Vec<f64> = (0..times.len())
            .map(|m| (vx[m] * d[0] + vy[m] * d[1] + vz[m] * d[2]) / dist)
            .collect();
        let exact: Vec<f64> = times
            .iter()
            .map(|&t| explosion_velocity(&w, 1e13, dist, t))
            .collect();
        let e = misfit(&radial, &exact);
        println!("explosion, r = {dist:.1} m: misfit {:.4}%", 100.0 * e);
        data.range("explosion_percent", 100.0 * e);
        data.row(
            "misfits",
            &[
                ("source", "explosion".into()),
                ("component", "radial".into()),
                ("dx", d[0].into()),
                ("dy", d[1].into()),
                ("dz", d[2].into()),
                ("distance", dist.into()),
                ("misfit", e.into()),
            ],
        );
        if r == 1 {
            trace_curves(data, "explosion", &times, &radial, &exact);
        }
    }

    // The point force along x: along it (P and near field), across it (S and near field) and
    // in between.
    let offsets = [[200.0, 0.0, 0.0], [0.0, 200.0, 0.0], [140.0, 140.0, 0.0]];
    let points: String = offsets
        .iter()
        .map(|d| {
            let p: [f64; 3] = std::array::from_fn(|a| source[a] + d[a]);
            format!("[[receivers.point]]\nposition = {p:?}\n")
        })
        .collect();
    let sim = simulate(&homogeneous(
        [81, 81, 81],
        12,
        false,
        0.4,
        &format!(
            r#"
            [[source]]
            position = {source:?}
            force = [1e9, 0.0, 0.0]
            wavelet = {{ kind = "ricker", frequency = 10.0 }}
            [receivers]
            components = ["vx", "vy", "vz"]
            {points}
            "#
        ),
    ));
    let w = Wavelet::Ricker { f0: 10.0, t0: 0.12 };
    let times = sim.sample_times();
    data.value(
        "force_points_per_wavelength",
        sim.info.points_per_wavelength,
    );
    for (r, &d) in offsets.iter().enumerate() {
        let exact: Vec<[f64; 3]> = times
            .iter()
            .map(|&t| force_velocity(&w, 1e9, d, t))
            .collect();
        for (i, c) in [Component::Vx, Component::Vy].into_iter().enumerate() {
            let want: Vec<f64> = exact.iter().map(|v| v[i]).collect();
            if want.iter().all(|v| v.abs() < 1e-12) {
                continue;
            }
            let got = trace(&sim, c, r);
            let e = misfit(&got, &want);
            println!(
                "force, {} at offset {d:?}: misfit {:.4}%",
                c.name(),
                100.0 * e
            );
            data.range("force_percent", 100.0 * e);
            data.row(
                "misfits",
                &[
                    ("source", "force".into()),
                    ("component", c.name().into()),
                    ("dx", d[0].into()),
                    ("dy", d[1].into()),
                    ("dz", d[2].into()),
                    ("distance", norm(d).into()),
                    ("misfit", e.into()),
                ],
            );
            if i == 0 && r < 2 {
                trace_curves(
                    data,
                    ["force-along", "force-across"][r],
                    &times,
                    &got,
                    &want,
                );
            }
        }
    }
}

/// The waves of the convergence studies.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Wave {
    /// An explosion's P wave, 15 Hz.
    P,
    /// The S wave of a point force seen broadside, 10 Hz.
    S,
}

impl Wave {
    fn name(self) -> &'static str {
        match self {
            Wave::P => "P",
            Wave::S => "S",
        }
    }

    fn speed(self) -> f64 {
        match self {
            Wave::P => VP,
            Wave::S => VS,
        }
    }

    fn f0(self) -> f64 {
        match self {
            Wave::P => 15.0,
            Wave::S => 10.0,
        }
    }

    /// The shortest wavelength the wavelet holds, at 2.5 f₀.
    fn shortest(self) -> f64 {
        self.speed() / (2.5 * self.f0())
    }

    fn wavelet(self) -> Wavelet {
        Wavelet::Ricker {
            f0: self.f0(),
            t0: START / self.f0(),
        }
    }
}

/// The survey's wavelet peaks this many periods of its peak frequency after the run starts.
/// At the default, 1.2, a Ricker wavelet starts at 1.9e-5 of its peak, a step the grid cannot
/// carry: it left 1.6e-5 to 1.7e-5 of misfit at either distance in 2D, whatever the order,
/// the spacing, the layers and the record's length. At 1.6 it starts at 5e-10 and the floor
/// is the layers' and single precision's, 2e-6 to 5e-6.
const START: f64 = 1.6;

/// The convergence studies' survey: a source and receivers `DISTANCES` from it along x, in a
/// domain of the same size whatever the spacing ([`Room`]). Every length is a multiple of the
/// spacings used, so the source and receivers sit on nodes.
const DISTANCES: [f64; 2] = [600.0, 1200.0];

/// The room around the survey's line (m): clear of the layers beyond its ends (`margin`) and
/// to each side (`half_width`), and the layers' thickness (twelve nodes if that is more).
///
/// The layers are thick because they set the floor: the waves graze the side layers. Order 16
/// on a 12 m grid in 3D, whose own error is far below, left at 600 and 1200 m (S, then P):
/// with layers 240 m thick 2.7e-5 and 1.1e-4, 9.0e-5 and 3.6e-4; with 360 m 8.0e-6 and 2.2e-5,
/// 1.3e-5 and 2.7e-6; with 480 m and 480 m to each side 3.5e-6 and 6.3e-6, 1.5e-6 and 1.2e-6,
/// at three times the first's cost. (With layers 120 m thick the S misfit at 1200 m stopped at
/// 6e-4.)
#[derive(Clone, Copy, Debug)]
struct Room {
    margin: f64,
    half_width: f64,
    layers: f64,
    /// The run's length in windows compared.
    record: f64,
    /// Misfits above this are taken to be the scheme's own: several times what the layers
    /// and single precision leave.
    floor: f64,
}

/// In 3D, what a study of many grids can afford.
const ROOM: Room = Room {
    margin: 120.0,
    half_width: 240.0,
    layers: 360.0,
    record: 1.0,
    floor: 1e-4,
};

/// In 2D room is cheap, and the run lasts twice the window compared: a 2D wave's tail never
/// ends, and the time-dispersion transform spreads a trace's cut end across it (the misfit at
/// 1200 m was 3e-4 to 4e-4 with the record cut at the window's end, and the same to three
/// digits for records of two to six windows).
const ROOM_2D: Room = Room {
    margin: 240.0,
    half_width: 480.0,
    layers: 480.0,
    record: 2.0,
    floor: 1e-5,
};

/// The spacings an observed order is fitted over: the finest ones whose misfit is above the
/// room's floor. The misfit of a wavelet falls as h^p only once every frequency it holds is
/// well sampled, and the coarsest grids here, at three to five points per shortest wavelength,
/// are not there yet: over all of them an order-8 scheme showed 7.0 to 7.2, over the finest
/// three 7.8.
const FIT_POINTS: usize = 3;

/// The order p of y ∝ xᵖ over the `points` smallest x whose y is above `floor`, and how many
/// that were; none with fewer than two.
fn observed_order(samples: &[(f64, f64)], floor: f64, points: usize) -> (f64, usize) {
    let mut above: Vec<(f64, f64)> = samples.iter().copied().filter(|s| s.1 > floor).collect();
    above.sort_by(|a, b| a.0.total_cmp(&b.0));
    above.truncate(points);
    if above.len() < 2 {
        return (f64::NAN, above.len());
    }
    let (x, y): (Vec<f64>, Vec<f64>) = above.iter().copied().unzip();
    (report::order_of(&x, &y), above.len())
}

/// The survey's configuration at spacing `h`, with `scheme` and `time` added to those
/// sections; in 2D if `two_d`, the sources then lines along y.
fn line(wave: Wave, h: f64, scheme: &str, time: &str, two_d: bool) -> String {
    line_in(
        if two_d { ROOM_2D } else { ROOM },
        wave,
        h,
        scheme,
        time,
        two_d,
    )
}

/// [`line`] with `room` around it.
fn line_in(room: Room, wave: Wave, h: f64, scheme: &str, time: &str, two_d: bool) -> String {
    let pml = ((room.layers / h).round() as usize).max(12);
    let edge = pml as f64 * h;
    let nodes = |metres: f64| (metres / h).round() as usize + 1 + 2 * pml;
    let x0 = edge + room.margin;
    let c = edge + room.half_width;
    let receivers: String = DISTANCES
        .iter()
        .map(|d| format!("[[receivers.point]]\nposition = [{}, {c}, {c}]\n", x0 + d))
        .collect();
    let (source, component) = match (wave, two_d) {
        (Wave::P, _) => ("explosion = 1e13", "vx"),
        // A force across the line of receivers: shear in the far field. Along y in 3D; in 2D
        // along z, since y is the line sources' own direction.
        (Wave::S, false) => ("force = [0.0, 1e9, 0.0]", "vy"),
        (Wave::S, true) => ("force = [0.0, 0.0, 1e9]", "vz"),
    };
    let window = line_window(wave);
    let duration = room.record * window;
    let config = format!(
        r#"
        [grid]
        points = [{}, {}, {}]
        spacing = {h}
        [time]
        duration = {duration}
        {time}
        [boundary]
        pml_width = {pml}
        free_surface = false
        [scheme]
        {scheme}
        [[model.layer]]
        top = 0.0
        vp = {VP}
        vs = {VS}
        rho = {RHO}
        [[source]]
        position = [{x0}, {c}, {c}]
        {source}
        wavelet = {{ kind = "ricker", frequency = {}, delay = {} }}
        [receivers]
        components = ["{component}"]
        {receivers}
        "#,
        nodes(DISTANCES[1] + 2.0 * room.margin),
        nodes(2.0 * room.half_width),
        nodes(2.0 * room.half_width),
        wave.f0(),
        START / wave.f0(),
    );
    if two_d { planar(&config) } else { config }
}

/// The time the survey's traces are compared over: until the wavelet has passed the far
/// receiver.
fn line_window(wave: Wave) -> f64 {
    DISTANCES[1] / wave.speed() + (START + 1.2) / wave.f0() + 0.02
}

/// The survey's traces and the closed forms at each of `DISTANCES`, over the window, with
/// their times.
fn line_traces(wave: Wave, sim: &Simulation, two_d: bool) -> Vec<(Vec<f64>, Vec<f64>, Vec<f64>)> {
    use common::line::{line_explosion, line_force_velocity};
    let window = line_window(wave);
    let times: Vec<f64> = sim
        .sample_times()
        .into_iter()
        .filter(|&t| t <= window)
        .collect();
    let w = wave.wavelet();
    DISTANCES
        .iter()
        .enumerate()
        .map(|(r, &d)| {
            let exact = |f: &dyn Fn(f64) -> f64| times.iter().map(|&t| f(t)).collect::<Vec<f64>>();
            let (exact, c) = match (wave, two_d) {
                (Wave::P, false) => (
                    exact(&|t| explosion_velocity(&w, 1e13, d, t)),
                    Component::Vx,
                ),
                (Wave::P, true) => (exact(&|t| line_explosion(&w, 1e13, d, t).1), Component::Vx),
                // A force along y seen along x is a force along x seen along y.
                (Wave::S, false) => (
                    exact(&|t| force_velocity(&w, 1e9, [0.0, d, 0.0], t)[0]),
                    Component::Vy,
                ),
                (Wave::S, true) => (
                    exact(&|t| line_force_velocity(&w, 1e9, 1, [d, 0.0], t)[1]),
                    Component::Vz,
                ),
            };
            let got = trace(sim, c, r)[..times.len()].to_vec();
            (times.clone(), got, exact)
        })
        .collect()
}

/// The misfit at each of `DISTANCES`.
fn line_misfits(wave: Wave, sim: &Simulation, two_d: bool) -> Vec<f64> {
    line_traces(wave, sim, two_d)
        .iter()
        .map(|(_, got, exact)| misfit(got, exact))
        .collect()
}

/// A scheme of the convergence studies: its name in the tables, its `[scheme]` lines, the
/// order its error should fall with (none for optimised coefficients, which trade the order
/// for a wider band), and the spacings it runs at.
struct Scheme {
    name: &'static str,
    lines: &'static str,
    order: Option<usize>,
    spacings: &'static [f64],
}

const fn taylor(
    name: &'static str,
    lines: &'static str,
    order: usize,
    h: &'static [f64],
) -> Scheme {
    Scheme {
        name,
        lines,
        order: Some(order),
        spacings: h,
    }
}

/// Runs the survey for every scheme and spacing, records the misfits in the table `name` and
/// the observed orders of the schemes that have one in `name`-orders: the least-squares slope
/// of ln misfit against ln h ([`observed_order`]).
fn convergence(data: Report, name: &str, cases: &[(Wave, &[Scheme])], two_d: bool) {
    for (wave, schemes) in cases {
        // Every scheme's misfit at the far receiver by spacing, for a table side by side.
        let mut far_by_spacing: Vec<(f64, Vec<Option<f64>>)> = Vec::new();
        for (index, scheme) in schemes.iter().enumerate() {
            let mut measured: Vec<(f64, Vec<f64>)> = Vec::new();
            for &h in scheme.spacings {
                let start = std::time::Instant::now();
                let sim = simulate(&line(*wave, h, scheme.lines, "", two_d));
                let m = line_misfits(*wave, &sim, two_d);
                println!(
                    "{} {}, h = {h} m ({:.1} points per shortest wavelength): misfit {:.3e} at \
                     {} m, {:.3e} at {} m ({:.0} s)",
                    wave.name(),
                    scheme.name,
                    wave.shortest() / h,
                    m[0],
                    DISTANCES[0],
                    m[1],
                    DISTANCES[1],
                    start.elapsed().as_secs_f64()
                );
                data.row(
                    name,
                    &[
                        ("wave", wave.name().into()),
                        ("scheme", scheme.name.into()),
                        ("h", h.into()),
                        ("ppw", (wave.shortest() / h).into()),
                        ("near", m[0].into()),
                        ("far", m[1].into()),
                    ],
                );
                measured.push((h, m));
            }
            // A file per curve, for the figure.
            let slug = scheme.name.replace([',', ' '], "-").replace("--", "-");
            let h: Vec<f64> = measured.iter().map(|m| m.0).collect();
            let ppw: Vec<f64> = h.iter().map(|h| wave.shortest() / h).collect();
            let near: Vec<f64> = measured.iter().map(|m| m.1[0]).collect();
            let far: Vec<f64> = measured.iter().map(|m| m.1[1]).collect();
            for (&h, &misfit) in h.iter().zip(&far) {
                let row = match far_by_spacing.iter().position(|(x, _)| *x == h) {
                    Some(row) => row,
                    None => {
                        far_by_spacing.push((h, vec![None; schemes.len()]));
                        far_by_spacing.len() - 1
                    }
                };
                far_by_spacing[row].1[index] = Some(misfit);
            }
            data.curves(
                &format!("{name}-{}-{slug}", wave.name()),
                &[("h", &h), ("ppw", &ppw), ("near", &near), ("far", &far)],
            );
            // For the prose: the default scheme and its Taylor counterpart where the default's
            // band ends, about 4.6 points per shortest S wavelength.
            let quoted = match (wave, scheme.name) {
                (Wave::S, "order 8 optimised") => Some("default"),
                (Wave::S, "order 8") => Some("taylor"),
                _ => None,
            };
            if let Some(key) = quoted {
                let at = (0..ppw.len())
                    .min_by(|&a, &b| (ppw[a] - 4.6).abs().total_cmp(&(ppw[b] - 4.6).abs()))
                    .expect("a spacing");
                data.value("default_spacing", h[at]);
                data.value("default_points_per_wavelength", ppw[at]);
                data.value(&format!("{key}_near_percent"), 100.0 * near[at]);
                data.value(&format!("{key}_far_percent"), 100.0 * far[at]);
            }
            // Optimised coefficients trade the order for a wider band: no order to observe.
            let Some(expected) = scheme.order else {
                continue;
            };
            let room = if two_d { ROOM_2D } else { ROOM };
            let orders = [0, 1].map(|r| {
                let samples: Vec<(f64, f64)> = measured.iter().map(|(h, m)| (*h, m[r])).collect();
                let (observed, points) = observed_order(&samples, room.floor, FIT_POINTS);
                println!(
                    "{} {} at {} m: order {observed:.2} over {points} spacings",
                    wave.name(),
                    scheme.name,
                    DISTANCES[r],
                );
                observed
            });
            data.row(
                &format!("{name}-orders"),
                &[
                    ("wave", wave.name().into()),
                    ("scheme", scheme.name.into()),
                    ("expected", expected.into()),
                    ("near", orders[0].into()),
                    ("far", orders[1].into()),
                ],
            );
            for (r, place) in ["near", "far"].into_iter().enumerate() {
                data.value(
                    &format!("{}_order_{expected}_{place}", wave.name()),
                    orders[r],
                );
            }
        }
        far_by_spacing.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (h, misfits) in &far_by_spacing {
            let mut cells: Vec<(String, report::Cell)> = vec![
                ("h".to_string(), (*h).into()),
                ("ppw".to_string(), (wave.shortest() / h).into()),
            ];
            for (scheme, misfit) in schemes.iter().zip(misfits) {
                let slug = scheme.name.replace(' ', "-");
                cells.push((slug, misfit.map_or("".into(), |m| m.into())));
            }
            let cells: Vec<(&str, report::Cell)> =
                cells.iter().map(|(c, v)| (c.as_str(), v.clone())).collect();
            data.row(&format!("{name}-{}-far", wave.name()), &cells);
        }
    }
    data.value("near", DISTANCES[0]);
    data.value("far", DISTANCES[1]);
    data.value("fit_points", FIT_POINTS);
    data.value("floor", if two_d { ROOM_2D } else { ROOM }.floor);
    // How far the S wave has come at each receiver, in its shortest wavelengths.
    data.value("wavelengths_near", DISTANCES[0] / Wave::S.shortest());
    data.value("wavelengths_far", DISTANCES[1] / Wave::S.shortest());
}

/// Convergence in space, 3D: the misfit against the closed forms after 600 and 1200 m (up to
/// 17 shortest S wavelengths) by grid spacing, with Taylor coefficients of orders 4 to 16 and
/// the time error removed, so that the spatial error is all there is; and with the default's
/// optimised coefficients. The error of an order-2M scheme should fall as h^2M.
#[test]
#[ignore = "an experiment of the report: `just verification convergence_in_space`"]
fn convergence_in_space() {
    let s = [
        taylor(
            "order 4",
            "coefficients = \"taylor\"\norder = 4",
            4,
            &[15.0, 12.0, 10.0, 7.5, 6.0, 5.0],
        ),
        taylor(
            "order 8",
            "coefficients = \"taylor\"\norder = 8",
            8,
            &[24.0, 20.0, 15.0, 12.0, 10.0, 7.5],
        ),
        taylor(
            "order 12",
            "coefficients = \"taylor\"\norder = 12",
            12,
            &[24.0, 20.0, 15.0, 12.0, 10.0],
        ),
        taylor(
            "order 16",
            "coefficients = \"taylor\"\norder = 16",
            16,
            &[24.0, 20.0, 15.0, 12.0],
        ),
        Scheme {
            name: "order 8 optimised",
            lines: "order = 8",
            order: None,
            spacings: &[24.0, 20.0, 15.0, 12.0, 10.0, 7.5],
        },
    ];
    let p = [
        taylor(
            "order 4",
            "coefficients = \"taylor\"\norder = 4",
            4,
            &[20.0, 15.0, 12.0, 10.0, 7.5, 6.0],
        ),
        taylor(
            "order 8",
            "coefficients = \"taylor\"\norder = 8",
            8,
            &[30.0, 24.0, 20.0, 15.0, 12.0, 10.0],
        ),
    ];
    convergence(
        Report::new("convergence-space"),
        "space",
        &[(Wave::S, &s), (Wave::P, &p)],
        false,
    );
}

/// Convergence in space, 2D: the same survey with line sources, where fine grids are cheap
/// enough for the second-order scheme too.
#[test]
#[ignore = "an experiment of the report: `just verification convergence_in_2d`"]
fn convergence_in_2d() {
    let s = [
        taylor(
            "order 2",
            "coefficients = \"taylor\"\norder = 2",
            2,
            &[3.75, 3.0, 2.5, 2.0, 1.5, 1.25],
        ),
        taylor(
            "order 4",
            "coefficients = \"taylor\"\norder = 4",
            4,
            &[15.0, 12.0, 10.0, 7.5, 6.0, 5.0, 3.75, 3.0],
        ),
        taylor(
            "order 8",
            "coefficients = \"taylor\"\norder = 8",
            8,
            &[24.0, 20.0, 15.0, 12.0, 10.0, 7.5, 6.0, 5.0],
        ),
        taylor(
            "order 12",
            "coefficients = \"taylor\"\norder = 12",
            12,
            &[24.0, 20.0, 15.0, 12.0, 10.0, 7.5],
        ),
        taylor(
            "order 16",
            "coefficients = \"taylor\"\norder = 16",
            16,
            &[24.0, 20.0, 15.0, 12.0, 10.0, 7.5],
        ),
        Scheme {
            name: "order 8 optimised",
            lines: "order = 8",
            order: None,
            spacings: &[24.0, 20.0, 15.0, 12.0, 10.0, 7.5, 6.0, 5.0],
        },
    ];
    convergence(
        Report::new("convergence-2d"),
        "plane",
        &[(Wave::S, &s)],
        true,
    );
}

/// Convergence in time: the S survey on a grid whose spatial error is negligible (order 12,
/// 6.9 points per shortest wavelength), by time step, with leapfrog's time error kept, which
/// should fall as Δt², and removed by the time-dispersion transform, which should leave none.
#[test]
#[ignore = "an experiment of the report: `just verification convergence_in_time`"]
fn convergence_in_time() {
    let data = Report::new("convergence-time");
    let wave = Wave::S;
    let mut kept: Vec<(f64, Vec<f64>)> = Vec::new();
    data.value("floor", ROOM.floor);
    for (transform, courants) in [
        (false, &[0.9, 0.6, 0.4, 0.25, 0.15, 0.1][..]),
        (true, &[0.9, 0.4, 0.15][..]),
    ] {
        // The steps a period of the highest frequency, and the misfit at each distance.
        let mut curve: [Vec<f64>; 3] = Default::default();
        for &courant in courants {
            let start = std::time::Instant::now();
            let sim = simulate(&line(
                wave,
                10.0,
                &format!(
                    "coefficients = \"taylor\"\norder = 12\nremove_time_dispersion = {transform}"
                ),
                &format!("courant = {courant}"),
                false,
            ));
            let m = line_misfits(wave, &sim, false);
            println!(
                "time error {}, courant {courant} (dt = {:.3e} s): misfit {:.3e}, {:.3e} ({:.0} s)",
                if transform { "removed" } else { "kept" },
                sim.solver.dt(),
                m[0],
                m[1],
                start.elapsed().as_secs_f64()
            );
            data.row(
                "time",
                &[
                    ("transform", transform.into()),
                    ("courant", courant.into()),
                    ("dt", sim.solver.dt().into()),
                    // Steps per period of the highest frequency, 2.5 f₀.
                    (
                        "per-period",
                        (1.0 / (2.5 * wave.f0() * sim.solver.dt())).into(),
                    ),
                    ("near", m[0].into()),
                    ("far", m[1].into()),
                ],
            );
            curve[0].push(1.0 / (2.5 * wave.f0() * sim.solver.dt()));
            curve[1].push(m[0]);
            curve[2].push(m[1]);
            if transform {
                data.range("removed_percent", 100.0 * m[0]);
                data.range("removed_percent", 100.0 * m[1]);
            } else {
                if kept.is_empty() {
                    data.value("kept_courant", courant);
                    data.value("kept_near_percent", 100.0 * m[0]);
                    data.value("kept_far_percent", 100.0 * m[1]);
                }
                kept.push((sim.solver.dt(), m));
            }
        }
        data.curves(
            if transform {
                "time-removed"
            } else {
                "time-kept"
            },
            &[
                ("per-period", &curve[0]),
                ("near", &curve[1]),
                ("far", &curve[2]),
            ],
        );
    }
    data.value("points_per_wavelength", wave.shortest() / 10.0);
    for (r, d) in DISTANCES.iter().enumerate() {
        // Every time step whose misfit is above the floor: the time error is in its
        // asymptotic range from the largest step down.
        let samples: Vec<(f64, f64)> = kept.iter().map(|(dt, m)| (*dt, m[r])).collect();
        let (observed, points) = observed_order(&samples, ROOM.floor, usize::MAX);
        println!("time error kept, at {d} m: order {observed:.2} over {points} steps");
        data.value(&format!("order_{}", ["near", "far"][r]), observed);
        data.row(
            "time-orders",
            &[
                ("distance", (*d).into()),
                ("expected", 2usize.into()),
                ("observed", observed.into()),
                ("points", points.into()),
            ],
        );
    }
}

/// Σ x(t) e^{-2πift} over a trace.
fn spectrum(times: &[f64], x: &[f64], f: f64) -> (f64, f64) {
    times.iter().zip(x).fold((0.0, 0.0), |(re, im), (&t, &v)| {
        let (s, c) = (2.0 * PI * f * t).sin_cos();
        (re + v * c, im - v * s)
    })
}

/// The k·h at which the operator's response K is `target`: the wavenumber the grid gives a
/// wave, by bisection (K rises from 0 up to π).
fn wavenumber(stencil: &Stencil, target: f64) -> Option<f64> {
    if target >= stencil.response(PI) {
        return None;
    }
    let (mut lo, mut hi) = (0.0, PI);
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        if stencil.response(mid) < target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some(0.5 * (lo + hi))
}

/// Numerical dispersion, measured and predicted: a plane S wave run 500 m along a grid axis
/// (`common::plane`, exactly 1D), its phase velocity at each frequency from the phase between
/// two receivers, against the von Neumann dispersion relation of the scheme,
/// sin(ωΔt/2) = (βΔt/2h) K(kh) with K(x) = 2 Σ cₙ sin((2n-1)x/2), or ωh/β = K(kh) once the
/// time-dispersion transform has taken the time error out of the traces.
#[test]
#[ignore = "an experiment of the report: `just verification dispersion`"]
fn dispersion() {
    let data = Report::new("dispersion");
    use common::plane::{PlaneWave, Wave as Plane};
    let (h, f0, nodes) = (10.0, 25.0, 50usize);
    let medium = [VP, VS, RHO];
    // (name, order, [scheme] and [time] lines, whether the time error is kept, the coarsest
    // sampling compared: the second-order scheme's waves under 3.6 points long are too slow
    // to arrive whole.)
    const KEPT: &str = "coefficients = \"taylor\"\nremove_time_dispersion = false";
    for (name, order, scheme, time, kept, coarsest) in [
        ("order 2", 2, KEPT, "courant = 0.85", true, 3.6),
        ("order 4", 4, KEPT, "courant = 0.85", true, 3.0),
        ("order 8", 8, KEPT, "courant = 0.85", true, 3.0),
        (
            "order 8 removed",
            8,
            "coefficients = \"taylor\"",
            "courant = 0.85",
            false,
            3.0,
        ),
        ("order 8 optimised removed", 8, "", "", false, 3.0),
    ] {
        let mut p = PlaneWave::new(Plane::S, h, f0, medium, medium, [10, 20, 30], 0.0);
        p.order = order;
        p.scheme = scheme.to_string();
        p.time = time.to_string();
        // The shortest waves of the coarsest scheme travel at under half the speed: a second
        // more for them, on a grid deep enough that what the bottom layer sends back stays
        // out of the record.
        p.extra = 1.0;
        p.margin = 110;
        let mut traces = p.run(None);
        let distance = p.below - p.above;
        assert_eq!(distance, nodes as f64 * h);
        let (dt, beta) = (traces.dt, VS);
        // Waves near two points per wavelength are still passing when the record ends; its
        // last quarter is tapered so that the cut doesn't leak into the other frequencies.
        let len = traces.times.len();
        let start = 3 * len / 4;
        for trace in [&mut traces.above, &mut traces.below] {
            for (m, v) in trace.iter_mut().enumerate().skip(start) {
                let x = (m - start) as f64 / (len - start) as f64;
                *v *= 0.5 * (1.0 + (PI * x).cos());
            }
        }
        // From 0.3 f₀ in steps fine enough to follow the phase as it winds.
        let frequencies: Vec<f64> = (0..)
            .map(|j| 0.3 * f0 + 0.125 * j as f64)
            .take_while(|&f| f <= 2.6 * f0)
            .collect();
        let spectra: Vec<[(f64, f64); 2]> = frequencies
            .iter()
            .map(|&f| [&traces.above, &traces.below].map(|x| spectrum(&traces.times, x, f)))
            .collect();
        let loudest = spectra
            .iter()
            .map(|s| s[0].0.hypot(s[0].1))
            .fold(0.0, f64::max);
        let (mut ppw, mut measured, mut predicted) = (vec![], vec![], vec![]);
        let (mut winding, mut last) = (0.0, 0.0);
        let mut worst = 0.0f64;
        for (&f, [a, b]) in frequencies.iter().zip(&spectra) {
            let omega = 2.0 * PI * f;
            // b/a = e^{-ikΔz}; against the exact medium's, e^{-iωΔz/β}: the phase left is
            // -(k - ω/β) Δz, unwound from the low frequencies up.
            let turn = omega * distance / beta;
            let (c, s) = (turn.cos(), turn.sin());
            let ratio = (b.0 * a.0 + b.1 * a.1, b.1 * a.0 - b.0 * a.1);
            let phase = (ratio.1 * c + ratio.0 * s).atan2(ratio.0 * c - ratio.1 * s);
            if phase - last > PI {
                winding -= 2.0 * PI;
            } else if phase - last < -PI {
                winding += 2.0 * PI;
            }
            last = phase;
            let k = omega / beta - (phase + winding) / distance;
            let target = if kept {
                2.0 * h / (beta * dt) * (0.5 * omega * dt).sin()
            } else {
                omega * h / beta
            };
            let Some(x) = wavenumber(&traces.stencil, target) else {
                continue;
            };
            // Too quiet a frequency, or a wave so short that it is still on its way, says nothing.
            if a.0.hypot(a.1) < 1e-2 * loudest || beta / f / h < coarsest {
                continue;
            }
            let (got, want) = (omega / k / beta - 1.0, omega * h / x / beta - 1.0);
            worst = worst.max((got - want).abs());
            ppw.push(beta / f / h);
            measured.push(got);
            predicted.push(want);
        }
        println!(
            "dispersion, {name}: {} frequencies, phase velocity error from {:+.2e} to {:+.2e}, \
             at most {worst:.1e} from the dispersion relation",
            ppw.len(),
            measured[0],
            measured[measured.len() - 1]
        );
        data.worst("agreement", worst);
        let slug = name.replace(' ', "-");
        data.thin_curves(
            &format!("dispersion-{slug}"),
            &[
                ("ppw", &ppw),
                ("measured", &measured),
                ("predicted", &predicted),
            ],
            120,
        );
        data.row(
            "dispersion",
            &[
                ("scheme", name.into()),
                (
                    "courant",
                    (dt * VP * traces.stencil.sum_abs() * 3f64.sqrt() / h).into(),
                ),
                ("coarsest", ppw[ppw.len() - 1].into()),
                ("error", measured[measured.len() - 1].into()),
                ("worst", worst.into()),
            ],
        );
    }
}

/// Uniform values in [-1, 1) from a fixed seed (xorshift64*).
fn noise(n: usize, seed: u64) -> Vec<f32> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..n)
        .map(|_| {
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            let u = (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64;
            (2.0 * u - 1.0) as f32
        })
        .collect()
}

/// Settings for layers that aren't there.
fn no_layers() -> PmlSettings {
    PmlSettings {
        power: 2.0,
        reflection: None,
        kappa_max: 1.0,
        alpha_max: PI * 10.0,
        vp_max: VP,
        sponge: 0.0,
    }
}

/// The stability limit: a box of rigid walls filled with noise, stepped at fractions of the
/// von Neumann limit Δt = 1 / (vp Σ|cₙ| √(Σ 1/h²)). Below and at the limit the field must stay
/// bounded; above it the shortest waves grow by (s + √(s² - 1))² a step, s the fraction, on
/// an unbounded grid.
#[test]
#[ignore = "an experiment of the report: `just verification stability`"]
fn stability() {
    let data = Report::new("stability");
    let h = 10.0;
    let cases: Vec<(bool, &str, Stencil)> = [false, true]
        .into_iter()
        .flat_map(|two_d| {
            let mut v: Vec<(bool, &str, Stencil)> = [
                ("order 2", 2),
                ("order 4", 4),
                ("order 8", 8),
                ("order 16", 16),
            ]
            .into_iter()
            .map(|(name, order)| (two_d, name, Stencil::taylor(order).unwrap()))
            .collect();
            v.push((
                two_d,
                "order 8 optimised",
                Stencil::optimised(8, 2.0 * PI / 3.5, 1e-4).unwrap(),
            ));
            v
        })
        .collect();
    for (two_d, name, stencil) in cases {
        let n = if two_d { [48, 1, 48] } else { [32, 32, 32] };
        let grid = Grid::new(n, [h; 3]).with_halo(stencil.half_length());
        let limit = stable_dt(&grid, VP, &stencil);
        // By fraction of the limit: the largest velocity over the run relative to the start,
        // and the growth a step with the growth predicted.
        let mut runs: Vec<[f64; 3]> = Vec::new();
        for fraction in [0.9, 1.0, 1.01, 1.05] {
            let model = Model::homogeneous(grid, VP, VS, RHO);
            let mut solver = Solver::new(model, fraction * limit, 0, false, &no_layers())
                .with_stencil(stencil.clone());
            for (seed, field) in [Field::Vx, Field::Vy, Field::Vz].into_iter().enumerate() {
                if two_d && field == Field::Vy {
                    continue;
                }
                let values = noise(grid.interior_len(), 7 + seed as u64);
                let f = solver.fields.get_mut(field);
                let mut m = 0;
                for k in 0..n[2] {
                    for j in 0..n[1] {
                        for i in 0..n[0] {
                            f[grid.idx(i, j, k)] = values[m];
                            m += 1;
                        }
                    }
                }
            }
            let start = solver.peak_velocity() as f64;
            let mut peaks = vec![start];
            let steps = 2000;
            while peaks.len() <= steps {
                solver.step();
                let p = solver.peak_velocity() as f64;
                peaks.push(p);
                if !p.is_finite() || p > 1e25 * start {
                    break;
                }
            }
            let taken = peaks.len() - 1;
            let end = peaks[taken];
            let grew = !end.is_finite() || end > 1e3 * start;
            // The growth a step over the last stretch, once the fastest mode has taken over.
            let rate = if grew {
                let (a, b) = (taken.saturating_sub(60).max(taken / 2), taken - 1);
                (peaks[b] / peaks[a]).powf(1.0 / (b - a) as f64)
            } else {
                1.0
            };
            let predicted = if fraction > 1.0 {
                (fraction + (fraction * fraction - 1.0).sqrt()).powi(2)
            } else {
                1.0
            };
            let largest = peaks.iter().fold(0.0f64, |m, p| m.max(*p)) / start;
            println!(
                "stability, {}, {name}: at {fraction} of the limit, {} after {taken} steps \
                 (largest {largest:.2e} of the start), growth a step {rate:.4} against {predicted:.4}",
                if two_d { "2D" } else { "3D" },
                if grew { "grew" } else { "bounded" },
            );
            assert_eq!(grew, fraction > 1.0, "{name} at {fraction} of the limit");
            runs.push([largest, rate, predicted]);
        }
        data.worst("bounded", runs[0][0].max(runs[1][0]));
        for (run, percent) in [(2, 1), (3, 5)] {
            data.range(&format!("growth_{percent}"), runs[run][1]);
            data.value(&format!("predicted_{percent}"), runs[run][2]);
        }
        data.row(
            "stability",
            &[
                ("dimensions", if two_d { 2usize } else { 3 }.into()),
                ("scheme", name.into()),
                // The Courant number vp Δt / h at the limit.
                ("number", (VP * limit / h).into()),
                ("below", runs[0][0].into()),
                ("at", runs[1][0].into()),
                ("growth-1", runs[2][1].into()),
                ("predicted-1", runs[2][2].into()),
                ("growth-5", runs[3][1].into()),
                ("predicted-5", runs[3][2].into()),
            ],
        );
    }
    data.value("steps", 2000usize);
}

/// The discrete energy the leapfrog scheme conserves, at whole step n:
/// ½ Σ ρ v⁽ⁿ⁺½⁾ v⁽ⁿ⁻½⁾ V + ½ Σ σ⁽ⁿ⁾ : C⁻¹ σ⁽ⁿ⁾ V, each value with the material where it
/// lives: (kinetic, strain). `before` holds v⁽ⁿ⁻½⁾ and σ⁽ⁿ⁾, the solver v⁽ⁿ⁺½⁾. Solids only.
fn energy(solver: &Solver, before: &vibe_rations::solver::Fields) -> (f64, f64) {
    let g = solver.grid();
    let m = &solver.material();
    let dt = solver.dt();
    let now = &solver.fields;
    let (mut kinetic, mut strain) = (0.0f64, 0.0f64);
    for k in 0..g.n[2] {
        for j in 0..g.n[1] {
            for i in 0..g.n[0] {
                let p = g.idx(i, j, k);
                for (b, v, w) in [
                    (&m.bx, &now.vx, &before.vx),
                    (&m.by, &now.vy, &before.vy),
                    (&m.bz, &now.vz, &before.vz),
                ] {
                    kinetic += 0.5 * dt / b[p] as f64 * v[p] as f64 * w[p] as f64;
                }
                let (lam, l2m) = (m.lam[p] as f64 / dt, m.l2m[p] as f64 / dt);
                let mu = 0.5 * (l2m - lam);
                let s = [
                    before.sxx[p] as f64,
                    before.syy[p] as f64,
                    before.szz[p] as f64,
                ];
                let trace: f64 = s.iter().sum();
                let squares: f64 = s.iter().map(|x| x * x).sum();
                strain += (squares - lam / (3.0 * lam + 2.0 * mu) * trace * trace) / (4.0 * mu);
                for (mu, s) in [
                    (&m.mxy, &before.sxy),
                    (&m.mxz, &before.sxz),
                    (&m.myz, &before.syz),
                ] {
                    if mu[p] > 0.0 {
                        strain += 0.5 * dt / mu[p] as f64 * (s[p] as f64).powi(2);
                    }
                }
            }
        }
    }
    let v = g.cell_volume();
    (kinetic * v, strain * v)
}

/// Energy in a closed box: two layers and a sphere between rigid walls, a moment-tensor
/// source, and the discrete energy [`energy`] followed for 3 s, some 25 crossings of the box,
/// once the source has stopped. The scheme conserves it exactly; single precision keeps it
/// to round-off.
#[test]
#[ignore = "an experiment of the report: `just verification energy_in_a_closed_box`"]
fn energy_in_a_closed_box() {
    let data = Report::new("energy");
    let mut columns: Vec<(String, Vec<f64>)> = Vec::new();
    for (name, scheme) in [
        ("order 4", "order = 4\ncoefficients = \"taylor\""),
        ("order 8", "order = 8\ncoefficients = \"taylor\""),
        ("order 8 optimised", "order = 8"),
    ] {
        let mut sim = setup(&format!(
            r#"
            [grid]
            points = [60, 50, 40]
            spacing = 10.0
            [time]
            duration = 3.0
            courant = 0.85
            [boundary]
            pml_width = 0
            free_surface = false
            [scheme]
            remove_time_dispersion = false
            {scheme}
            [[model.layer]]
            top = 0.0
            vp = 2200.0
            vs = 1100.0
            rho = 2000.0
            [[model.layer]]
            top = 105.0
            vp = 3500.0
            vs = 2000.0
            rho = 2400.0
            [[model.sphere]]
            center = [300.0, 250.0, 150.0]
            radius = 40.0
            vp = 1800.0
            vs = 900.0
            rho = 1900.0
            [[source]]
            position = [330.0, 240.0, 200.0]
            moment = {{ xx = 1e13, yy = -5e12, xy = 3e12, xz = 4e12 }}
            wavelet = {{ kind = "ricker", frequency = 12.0 }}
            "#
        ));
        // The wavelet is over by 0.3 s: (π f₀ (t - t₀))² is 57 there.
        let (dt, quiet) = (sim.solver.dt(), 0.3);
        let every = 5;
        let (mut times, mut energies) = (Vec::new(), Vec::new());
        let mut parts = (0.0, 0.0);
        while sim.solver.step < sim.steps {
            let n = sim.solver.step;
            if n.is_multiple_of(every) && n as f64 * dt >= quiet {
                let before = sim.solver.fields.clone();
                sim.step();
                let (kinetic, strain) = energy(&sim.solver, &before);
                times.push(n as f64 * dt);
                energies.push(kinetic + strain);
                parts = (kinetic, strain);
            } else {
                sim.step();
            }
        }
        let first = energies[0];
        let change: Vec<f64> = energies.iter().map(|e| e / first - 1.0).collect();
        let worst = peak(&change);
        let last = change[change.len() - 1];
        println!(
            "energy, {name}: {first:.6e} J at {quiet} s, kinetic {:.1}% at the end, largest \
             change {worst:.2e}, {last:+.2e} after {} steps",
            100.0 * parts.0 / (parts.0 + parts.1),
            sim.steps
        );
        data.worst("change", worst);
        data.row(
            "energy",
            &[
                ("scheme", name.into()),
                ("steps", sim.steps.into()),
                ("dt", dt.into()),
                ("joules", first.into()),
                ("worst", worst.into()),
                ("last", last.into()),
            ],
        );
        if columns.is_empty() {
            columns.push(("t".to_string(), times.clone()));
        }
        // Each scheme has its own time step: resampled onto the first one's times.
        let resampled: Vec<f64> = columns[0]
            .1
            .iter()
            .map(|&t| {
                let m = times.partition_point(|&x| x < t).min(times.len() - 1);
                change[m]
            })
            .collect();
        columns.push((name.replace(' ', "-"), resampled));
    }
    let borrowed: Vec<(&str, &[f64])> = columns
        .iter()
        .map(|(c, v)| (c.as_str(), v.as_slice()))
        .collect();
    data.thin_curves("energy-change", &borrowed, 300);
}

/// A long run with everything on, as `physics.rs`'s `a_long_run_stays_stable_and_drains`: a
/// free surface, water over soft sediments (vp/vs = 3.3) over rock, absorbing layers meeting
/// the surface at the corners. The largest particle velocity in the grid over 9.4 s, which
/// must fall and stay down.
#[test]
#[ignore = "an experiment of the report: `just verification a_long_run_drains`"]
fn a_long_run_drains() {
    let data = Report::new("drain");
    let mut columns: Vec<(String, Vec<f64>)> = Vec::new();
    for order in [4, 8] {
        let mut sim = setup(&format!(
            r#"
            [grid]
            points = [48, 48, 40]
            spacing = 10.0
            [time]
            duration = 9.4
            [boundary]
            pml_width = 10
            [scheme]
            order = {order}
            [[model.layer]]
            top = 0.0
            vp = 1500.0
            vs = 0.0
            rho = 1000.0
            [[model.layer]]
            top = 20.0
            vp = 2000.0
            vs = 600.0
            rho = 1900.0
            [[model.layer]]
            top = 100.0
            vp = 4000.0
            vs = 2300.0
            rho = 2600.0
            [[source]]
            position = [240.0, 240.0, 200.0]
            moment = {{ xx = 1e13, yy = -5e12, xy = 3e12, xz = 4e12 }}
            wavelet = {{ kind = "ricker", frequency = 6.0 }}
            "#
        ));
        // The largest velocity in each 0.05 s, sampled every fifth step.
        let dt = sim.solver.dt();
        let bins = (9.4f64 / 0.05).round() as usize;
        let mut loudest = vec![0.0f64; bins];
        while sim.solver.step < sim.steps {
            sim.step();
            if sim.solver.step.is_multiple_of(5) {
                let bin = ((sim.solver.step as f64 * dt / 0.05) as usize).min(bins - 1);
                loudest[bin] = loudest[bin].max(sim.solver.peak_velocity() as f64);
            }
        }
        let top = peak(&loudest);
        let end = loudest[bins - 1] / top;
        println!("long run, order {order}: {end:.2e} of the peak left after 9.4 s");
        data.value(&format!("left_order_{order}"), end);
        data.worst("left", end);
        data.value("steps", sim.steps);
        data.row(
            "drain",
            &[
                ("order", order.into()),
                ("steps", sim.steps.into()),
                ("left", end.into()),
            ],
        );
        if columns.is_empty() {
            let t: Vec<f64> = (0..bins).map(|b| (b as f64 + 0.5) * 0.05).collect();
            columns.push(("t".to_string(), t));
        }
        columns.push((format!("order-{order}"), scaled(&loudest, top)));
    }
    let borrowed: Vec<(&str, &[f64])> = columns
        .iter()
        .map(|(c, v)| (c.as_str(), v.as_slice()))
        .collect();
    data.curves("drain-peak", &borrowed);
}

/// What the absorbing layers send back, by their thickness: an explosion's traces in a small
/// domain, whose layers are 200 m from the source, against the same in a domain large enough
/// that nothing returns in time, as `physics.rs`'s `absorbing_layers_reflect_little`. The
/// largest difference relative to the largest trace's peak: without a free surface, with one,
/// and with one but without the plain damping the side layers then carry (`pml_sponge`), which
/// tells the damping's part from the surface's.
#[test]
#[ignore = "an experiment of the report: `just verification absorbing_layers`"]
fn absorbing_layers() {
    let data = Report::new("absorbing-layers");
    let h = 10.0;
    // `half` m of grid outside the layers each side of the source; with a free surface the
    // source 300 m deep and `half` + 300 m of grid below the surface.
    let run = |half: f64, pml: usize, free_surface: bool, damped: bool| {
        let edge = pml as f64 * h;
        let n = (2.0 * half / h).round() as usize + 1 + 2 * pml;
        let (nz, z) = if free_surface {
            (((half + 300.0) / h).round() as usize + 1 + pml, 300.0)
        } else {
            (n, edge + half)
        };
        let c = edge + half;
        let config = homogeneous(
            [n, n, nz],
            pml,
            free_surface,
            0.3,
            &format!(
                r#"
                [[source]]
                position = [{c}, {c}, {z}]
                explosion = 1e13
                wavelet = {{ kind = "ricker", frequency = 15.0 }}
                [receivers]
                components = ["vx", "vz"]
                [[receivers.point]]
                position = [{}, {c}, {z}]
                [[receivers.point]]
                position = [{}, {}, {}]
                "#,
                c + 120.0,
                c + 80.0,
                c + 80.0,
                z + 80.0,
            ),
        );
        simulate(&if damped {
            config
        } else {
            config.replace(
                "free_surface = true",
                "free_surface = true\npml_sponge = 0.0",
            )
        })
    };
    let widths = [5, 8, 10, 12, 16, 20, 24, 30];
    let cases = [
        (false, true, "no free surface"),
        (true, true, "a free surface"),
        (true, false, "a free surface, no plain damping"),
    ];
    let mut reflections = [Vec::new(), Vec::new(), Vec::new()];
    for (case, (free_surface, damped, label)) in cases.into_iter().enumerate() {
        let large = run(500.0, 10, free_surface, damped);
        for pml in widths {
            let small = run(200.0, pml, free_surface, damped);
            let mut worst = 0.0f64;
            for r in 0..2 {
                let components = [Component::Vx, Component::Vz];
                let strongest = components
                    .iter()
                    .map(|&c| peak(&trace(&large, c, r)))
                    .fold(0.0, f64::max);
                for c in components {
                    let d = difference(&trace(&small, c, r), &trace(&large, c, r));
                    worst = worst.max(peak(&d) / strongest);
                }
            }
            println!(
                "absorbing layers {pml} nodes thick ({label}): {worst:.2e} of the peak, {:.0} dB",
                20.0 * worst.log10()
            );
            reflections[case].push(worst);
        }
    }
    // For the prose: the default's width, and the ten nodes `physics.rs` tests.
    let default = vibe_rations::config::BoundaryConfig::default().pml_width;
    data.value("default_width", default);
    for (w, &width) in widths.iter().enumerate() {
        for (key, at) in [("default", default), ("thin", 10)] {
            if width == at {
                data.value(&format!("{key}_without"), reflections[0][w]);
                data.value(&format!("{key}_with"), reflections[1][w]);
                data.value(&format!("{key}_undamped"), reflections[2][w]);
            }
        }
        data.row(
            "layers",
            &[
                ("width", width.into()),
                ("without", reflections[0][w].into()),
                ("with", reflections[1][w].into()),
                ("undamped", reflections[2][w].into()),
            ],
        );
    }
}

/// Lamb's problem by grid spacing: a vertical force on the free surface of a Poisson solid,
/// vz on the surface against Pekeris's closed form (`common::lamb`), with the fields mirrored
/// above the surface (the default) and continued with their slope (`surface_slope`), from 10.6
/// to 42 points per Rayleigh wavelength at f₀. The traces at 330 m are kept for the figure.
#[test]
#[ignore = "an experiment of the report: `just verification lambs_problem`"]
fn lambs_problem() {
    let data = Report::new("lamb");
    use common::lamb::survey;
    // The Rayleigh wave's speed on a Poisson solid over the S wave's: √(2 - 2/√3).
    let rayleigh = (2.0 - 2.0 / 3f64.sqrt()).sqrt() * survey::vs() / survey::F0;
    let mut by_surface: [Vec<(f64, Vec<f64>)>; 2] = [vec![], vec![]];
    // At the farthest receiver along x: the misfit, how much too large the Rayleigh wave's
    // largest swing is and how early it comes as a fraction of the travel time, for each
    // treatment of the surface.
    let mut far: Vec<(f64, [[f64; 3]; 2])> = Vec::new();
    for h in [10.0, 7.5, 5.0, 3.75, 2.5] {
        for (s, surface) in ["mirror", "slope"].into_iter().enumerate() {
            let start = std::time::Instant::now();
            let config = survey::config(h, "", "").replace(
                "free_surface = true",
                &format!("free_surface = true\nsurface_slope = {}", s == 1),
            );
            let sim = simulate(&config);
            let rows = survey::compare(&sim);
            for [r, e, amplitude, shift, swing] in &rows {
                println!(
                    "lamb, h = {h} m, {surface}, vz at {r:.1} m: misfit {:.2}%, amplitude \
                     {amplitude:.4}, the largest swing {shift:+.2} samples late and {:+.2}% \
                     large ({:.0} s)",
                    100.0 * e,
                    100.0 * (swing - 1.0),
                    start.elapsed().as_secs_f64()
                );
                data.row(
                    "lamb",
                    &[
                        ("h", h.into()),
                        ("ppw", (rayleigh / h).into()),
                        ("surface", surface.into()),
                        ("distance", (*r).into()),
                        ("misfit", (*e).into()),
                        ("amplitude", (*amplitude).into()),
                        // How late the largest swing comes, as a fraction of the travel time.
                        ("late", (shift * sim.solver.dt() * survey::vs() / r).into()),
                        ("swing", (swing - 1.0).into()),
                    ],
                );
            }
            for (grid, spacing) in [("coarse", 10.0), ("fine", 2.5)] {
                if h == spacing {
                    for row in &rows {
                        data.range(&format!("{surface}_{grid}_percent"), 100.0 * row[1]);
                    }
                }
            }
            by_surface[s].push((h, rows.iter().map(|row| row[1]).collect()));
            if s == 0 {
                far.push((h, [[0.0; 3]; 2]));
            }
            let early = -rows[2][3] * sim.solver.dt() * survey::vs() / rows[2][0];
            far.last_mut().unwrap().1[s] = [rows[2][1], rows[2][4] - 1.0, early];
            if s == 0 && [10.0, 5.0, 2.5].contains(&h) {
                let lamb = survey::lamb();
                let times = sim.sample_times();
                let r = norm(sub(survey::RECEIVERS[2], survey::SOURCE));
                let exact: Vec<f64> = times.iter().map(|&t| lamb.velocity(r, t)).collect();
                trace_curves(
                    data,
                    &format!("lamb-{h}"),
                    &times,
                    &trace(&sim, Component::Vz, 2),
                    &exact,
                );
            }
        }
    }
    for (h, [mirror, slope]) in &far {
        data.row(
            "lamb-far",
            &[
                ("h", (*h).into()),
                ("ppw", (rayleigh / h).into()),
                ("mirror", mirror[0].into()),
                ("slope", slope[0].into()),
                ("mirror-swing", mirror[1].into()),
                ("slope-swing", slope[1].into()),
                ("mirror-early", mirror[2].into()),
                ("slope-early", slope[2].into()),
            ],
        );
    }
    data.value(
        "far_distance",
        norm(sub(survey::RECEIVERS[2], survey::SOURCE)),
    );
    // The order at which the early arrival shrinks there.
    let spacings: Vec<f64> = far.iter().map(|(h, _)| *h).collect();
    for (s, surface) in ["mirror", "slope"].into_iter().enumerate() {
        let early: Vec<f64> = far.iter().map(|(_, m)| m[s][2]).collect();
        data.value(
            &format!("{surface}_early_order"),
            report::order_of(&spacings, &early),
        );
    }
    // For the prose, the coarsest and the finest grid: points per Rayleigh wavelength at f₀,
    // and how much too large the far receiver's largest swing is and how early it comes.
    for (grid, (h, swings)) in [("coarse", far[0]), ("fine", far[far.len() - 1])] {
        data.value(&format!("{grid}_spacing"), h);
        data.value(&format!("{grid}_points_per_wavelength"), rayleigh / h);
        for (s, surface) in ["mirror", "slope"].into_iter().enumerate() {
            data.value(
                &format!("{surface}_{grid}_swing_percent"),
                100.0 * swings[s][1],
            );
            data.value(
                &format!("{surface}_{grid}_early_percent"),
                100.0 * swings[s][2],
            );
        }
    }
    for r in 0..survey::RECEIVERS.len() {
        let distance = norm(sub(survey::RECEIVERS[r], survey::SOURCE));
        let orders = [0, 1].map(|s| {
            let (x, y): (Vec<f64>, Vec<f64>) =
                by_surface[s].iter().map(|(h, m)| (*h, m[r])).unzip();
            report::order_of(&x, &y)
        });
        println!(
            "lamb, at {distance:.1} m: order {:.2} mirrored, {:.2} with the slope",
            orders[0], orders[1]
        );
        data.range("mirror_order", orders[0]);
        data.range("slope_order", orders[1]);
        data.row(
            "lamb-orders",
            &[
                ("distance", distance.into()),
                ("mirror", orders[0].into()),
                ("slope", orders[1].into()),
            ],
        );
    }
}

/// A line explosion and line forces in a full space, 2D, against their closed forms
/// (`common::line`), as `physics.rs` tests them: traces for the figure, misfits for the table.
/// The runs last twice the window compared (see [`line`]).
#[test]
#[ignore = "an experiment of the report: `just verification line_sources`"]
fn line_sources() {
    let data = Report::new("line-sources");
    use common::line::{line_explosion, line_force_velocity};
    let source = [800.0, 0.0, 800.0];
    let offsets = [[150.0, 0.0], [0.0, 250.0], [100.0, 100.0], [0.0, -100.0]];
    let points = |offsets: &[[f64; 2]]| -> String {
        offsets
            .iter()
            .map(|d| {
                let p = [source[0] + d[0], 0.0, source[2] + d[1]];
                format!("[[receivers.point]]\nposition = {p:?}\n")
            })
            .collect()
    };
    let sim = simulate(&homogeneous(
        [161, 1, 161],
        12,
        false,
        0.6,
        &format!(
            r#"
            [[source]]
            position = {source:?}
            explosion = 1e13
            wavelet = {{ kind = "ricker", frequency = 15.0, delay = 0.1 }}
            [receivers]
            components = ["vx", "vz", "p"]
            {}
            "#,
            points(&offsets)
        ),
    ));
    let w = Wavelet::Ricker { f0: 15.0, t0: 0.1 };
    let times: Vec<f64> = sim
        .sample_times()
        .into_iter()
        .filter(|&t| t <= 0.3)
        .collect();
    let dt = sim.solver.dt();
    for (r, d) in offsets.iter().enumerate() {
        let dist = d[0].hypot(d[1]);
        let [vx, vz, pressure] = [Component::Vx, Component::Vz, Component::P]
            .map(|c| trace(&sim, c, r)[..times.len()].to_vec());
        let radial: Vec<f64> = (0..times.len())
            .map(|m| (vx[m] * d[0] + vz[m] * d[1]) / dist)
            .collect();
        let exact_v: Vec<f64> = times
            .iter()
            .map(|&t| line_explosion(&w, 1e13, dist, t).1)
            .collect();
        // Stresses are recorded half a step after the velocities.
        let exact_p: Vec<f64> = times
            .iter()
            .map(|&t| line_explosion(&w, 1e13, dist, t + 0.5 * dt).0)
            .collect();
        for (component, got, exact) in [
            ("radial", &radial, &exact_v),
            ("pressure", &pressure, &exact_p),
        ] {
            let e = misfit(got, exact);
            println!(
                "line explosion, r = {dist:.1} m, {component}: misfit {:.4}%",
                100.0 * e
            );
            data.range("explosion_percent", 100.0 * e);
            data.row(
                "misfits",
                &[
                    ("source", "explosion".into()),
                    ("component", component.into()),
                    ("dx", d[0].into()),
                    ("dz", d[1].into()),
                    ("distance", dist.into()),
                    ("misfit", e.into()),
                ],
            );
        }
        if r == 1 {
            trace_curves(data, "explosion-radial", &times, &radial, &exact_v);
            trace_curves(data, "explosion-pressure", &times, &pressure, &exact_p);
        }
    }

    let offsets = [[200.0, 0.0], [0.0, 200.0], [140.0, 140.0], [-100.0, 170.0]];
    for (along, force) in [(0, "[1e9, 0.0, 0.0]"), (1, "[0.0, 0.0, 1e9]")] {
        let sim = simulate(&homogeneous(
            [161, 1, 161],
            12,
            false,
            0.8,
            &format!(
                r#"
                [[source]]
                position = {source:?}
                force = {force}
                wavelet = {{ kind = "ricker", frequency = 10.0, delay = 0.15 }}
                [receivers]
                components = ["vx", "vz"]
                {}
                "#,
                points(&offsets)
            ),
        ));
        let w = Wavelet::Ricker { f0: 10.0, t0: 0.15 };
        let times: Vec<f64> = sim
            .sample_times()
            .into_iter()
            .filter(|&t| t <= 0.4)
            .collect();
        for (r, &d) in offsets.iter().enumerate() {
            let exact: Vec<[f64; 2]> = times
                .iter()
                .map(|&t| line_force_velocity(&w, 1e9, along, d, t))
                .collect();
            for (i, c) in [Component::Vx, Component::Vz].into_iter().enumerate() {
                let want: Vec<f64> = exact.iter().map(|v| v[i]).collect();
                if want.iter().all(|v| v.abs() < 1e-12) {
                    continue;
                }
                let got = trace(&sim, c, r)[..times.len()].to_vec();
                let e = misfit(&got, &want);
                println!(
                    "line force along {}, {} at offset {d:?}: misfit {:.5}%",
                    ["x", "z"][along],
                    c.name(),
                    100.0 * e
                );
                data.range("force_percent", 100.0 * e);
                data.row(
                    "misfits",
                    &[
                        (
                            "source",
                            format!("force along {}", ["x", "z"][along]).into(),
                        ),
                        ("component", c.name().into()),
                        ("dx", d[0].into()),
                        ("dz", d[1].into()),
                        ("distance", d[0].hypot(d[1]).into()),
                        ("misfit", e.into()),
                    ],
                );
                if along == 0 && i == 0 && r < 2 {
                    trace_curves(
                        data,
                        ["force-along", "force-across"][r],
                        &times,
                        &got,
                        &want,
                    );
                }
            }
        }
    }
}

/// Plane P and S waves at normal incidence on a planar interface against the exact reflection
/// and transmission (`common::plane`), by grid spacing: the interface midway between two
/// planes of nodes, where sampling the layers at the nodes puts it exactly, and band-limited
/// (the default) on a node and a quarter of the way to the next. The traces at the coarsest
/// spacing are kept for the figure.
#[test]
#[ignore = "an experiment of the report: `just verification a_planar_interface`"]
fn a_planar_interface() {
    let data = Report::new("interface");
    use common::plane::{PlaneWave, Wave as Plane};
    use vibe_rations::config::Interfaces;
    for wave in [Plane::P, Plane::S] {
        let name = if wave == Plane::P { "P" } else { "S" };
        for (sampling, interfaces, delta, place) in [
            ("nodes", Interfaces::Nodes, 0.5, "midway"),
            ("nodes", Interfaces::Nodes, 0.0, "on_a_node"),
            ("band-limited", Interfaces::BandLimited, 0.0, "band_limited"),
            (
                "band-limited",
                Interfaces::BandLimited,
                0.25,
                "band_limited_off",
            ),
        ] {
            // The reflected and the transmitted wave's misfit on each grid.
            let mut by_grid: Vec<(f64, [f64; 2])> = Vec::new();
            for scale in [1, 2, 4] {
                let mut p = PlaneWave::interface(wave, scale, delta);
                p.interfaces = interfaces;
                let traces = p.run(None);
                let fits = p.fits(&traces);
                // Points per wavelength at f₀ in the upper medium.
                let ppw = (if wave == Plane::P {
                    p.upper[0]
                } else {
                    p.upper[1]
                }) / p.f0
                    / p.spacing;
                for (arrival, fit) in ["direct", "reflected", "transmitted"].iter().zip(fits) {
                    println!(
                        "interface, {name}, {sampling}, {delta} of a node below one, {ppw:.1} \
                         points per wavelength, {arrival}: misfit {:.4}%, amplitude {:.5}, \
                         shift {:+.4} h/v",
                        100.0 * fit.misfit,
                        fit.ratio,
                        fit.shift / p.node_time()
                    );
                    data.row(
                        "interface",
                        &[
                            ("wave", name.into()),
                            ("sampling", sampling.into()),
                            ("delta", delta.into()),
                            ("ppw", ppw.into()),
                            ("arrival", (*arrival).into()),
                            ("misfit", fit.misfit.into()),
                            ("amplitude", fit.ratio.into()),
                            ("shift", (fit.shift / p.node_time()).into()),
                        ],
                    );
                }
                by_grid.push((1.0 / scale as f64, [fits[1].misfit, fits[2].misfit]));
                if scale == 1 {
                    data.value(&format!("{name}_points_per_wavelength"), ppw);
                }
                if scale == 1 && sampling == "nodes" && delta == 0.5 {
                    let w = p.wavelet();
                    let (above, below) = p.exact();
                    let exact = |arrivals: &[(f64, f64)]| -> Vec<f64> {
                        traces
                            .times
                            .iter()
                            .map(|&t| arrivals.iter().map(|&(a, d)| a * w.value(t - d)).sum())
                            .collect()
                    };
                    trace_curves(
                        data,
                        &format!("interface-{name}-above"),
                        &traces.times,
                        &traces.above,
                        &exact(&above),
                    );
                    // On the scale of the incident wave, as the trace above.
                    let scale = peak(&exact(&above));
                    let (got, want) = (scaled(&traces.below, scale), scaled(&exact(&below), scale));
                    data.thin_curves(
                        &format!("interface-{name}-below"),
                        &[
                            ("t", &traces.times),
                            ("solver", &got),
                            ("exact", &want),
                            ("difference", &difference(&got, &want)),
                        ],
                        400,
                    );
                }
            }
            // A table per arrival, a row per case: the misfit on each grid and its order.
            let x: Vec<f64> = by_grid.iter().map(|g| g.0).collect();
            for (a, arrival) in ["reflected", "transmitted"].into_iter().enumerate() {
                let y: Vec<f64> = by_grid.iter().map(|g| g.1[a]).collect();
                let observed = report::order_of(&x, &y);
                println!("interface, {name}, {sampling}, {delta}, {arrival}: order {observed:.2}");
                // For the prose: the coarsest grid's misfit and the order, by where the
                // interface lies.
                data.value(&format!("{name}_{place}_{arrival}_percent"), 100.0 * y[0]);
                data.value(&format!("{name}_{place}_{arrival}_order"), observed);
                data.row(
                    arrival,
                    &[
                        ("wave", name.into()),
                        ("sampling", sampling.into()),
                        ("delta", delta.into()),
                        ("coarse", y[0].into()),
                        ("medium", y[1].into()),
                        ("fine", y[2].into()),
                        ("order", observed.into()),
                    ],
                );
            }
        }
    }
}
