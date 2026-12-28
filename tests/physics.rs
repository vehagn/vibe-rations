//! Whole simulations checked against closed-form solutions and against each other.
//!
//! The homogeneous full-space solutions are from Aki & Richards (2002), §4.2–4.3. Each test
//! keeps receivers clear of the absorbing layers and stops before their (small) reflections
//! could matter, unless reflections are what it measures.

mod common;

use common::report::Report;
use common::*;
use vibe_rations::gradient::Strategy;
use vibe_rations::receiver::Component;
use vibe_rations::source::Wavelet;

/// Where the numbers of the identities below go for the report, as tables beside what each
/// check prints (`report/experiments/verification/`): the report quotes what the tests that
/// gate every commit measured, not a copy of them.
fn record() -> Report {
    Report::new("identities")
}

fn dimensions(two_d: bool) -> i32 {
    if two_d { 2 } else { 3 }
}

/// How the top of the grid is treated, as a table's cell.
fn surface(free_surface: bool, slope: bool) -> &'static str {
    match (free_surface, slope) {
        (false, _) => "none",
        (true, false) => "mirror",
        (true, true) => "slope",
    }
}

/// A check's label as a table's cells: its dimensions, whether the forward wavefield was
/// rebuilt, and the rest without the commas a cell can't hold.
fn case(label: &str) -> (i32, bool, String) {
    let two_d = label.starts_with("2D, ") || label.ends_with(", 2D") || label.ends_with(" in 2D");
    let rest = label
        .trim_start_matches("2D, ")
        .trim_end_matches(", 2D")
        .trim_end_matches(" in 2D");
    let rebuilt = rest.starts_with("rebuilt, ");
    let rest = rest.trim_start_matches("rebuilt, ").replace(", ", "; ");
    (dimensions(two_d), rebuilt, rest)
}

/// At the default: 0.005–0.007%; with Taylor's coefficients 0.002–0.006%, as they are near
/// exact for waves this long (8 points per shortest P wavelength). Opting out of the
/// time-dispersion transform, at C = 0.3: 0.07–0.19%.
#[test]
fn an_explosion_matches_the_full_space_solution() {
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
        println!("explosion, r = {dist:.1} m: misfit {:.3}%", 100.0 * e);
        assert!(e < 2e-4, "misfit {e} at {p:?}");
    }
}

/// At the default, with leapfrog's time error removed and C = 0.85: 0.001–0.005%.
#[test]
fn a_point_force_matches_stokes_solution() {
    for (what, e) in point_force_misfits("") {
        assert!(e < 2e-4, "misfit {e} in {what}");
    }
}

/// With Taylor's coefficients instead of optimised ones: 0.001–0.008%.
#[test]
fn a_point_force_matches_stokes_solution_with_taylor_coefficients() {
    for (what, e) in point_force_misfits("[scheme]\ncoefficients = \"taylor\"") {
        assert!(e < 2e-4, "misfit {e} in {what}");
    }
}

/// Opting out of the time-dispersion transform (which then steps at C = 0.3): 0.03–0.09%. On
/// this grid (6.9 points per S wavelength) the time error dominates even at 0.3.
#[test]
fn a_point_force_matches_stokes_solution_without_the_transform() {
    for (what, e) in point_force_misfits("[scheme]\nremove_time_dispersion = false") {
        assert!(e < 2e-3, "misfit {e} in {what}");
    }
}

/// The same between nodes: the force at (40.37, 39.62, 40.89) nodes and the receivers the same
/// offsets from it, so that every source and receiver interpolates along all three axes, at
/// fractions of a node from 0.37 to 0.89. Measured: 0.001–0.005%, as on the nodes.
#[test]
fn a_point_force_between_nodes_matches_stokes_solution() {
    for (what, e) in point_force_misfits_at([403.7, 396.2, 408.9], "") {
        assert!(e < 2e-4, "misfit {e} in {what}");
    }
}

/// The misfits of a point force against Stokes' solution along, across and diagonal to it,
/// with `scheme` added to the configuration.
fn point_force_misfits(scheme: &str) -> Vec<(String, f64)> {
    point_force_misfits_at([400.0, 400.0, 400.0], scheme)
}

/// [`point_force_misfits`] with the force at `source`.
fn point_force_misfits_at(source: [f64; 3], scheme: &str) -> Vec<(String, f64)> {
    // Along the force (P and near field), across it (S and near field), and in between.
    let receivers = [[200.0, 0.0, 0.0], [0.0, 200.0, 0.0], [140.0, 140.0, 0.0]]
        .map(|d: [f64; 3]| std::array::from_fn::<f64, 3, _>(|a| source[a] + d[a]));
    let points: String = receivers
        .iter()
        .map(|p| format!("[[receivers.point]]\nposition = {p:?}\n"))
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
            {scheme}
            "#
        ),
    ));
    let w = Wavelet::Ricker { f0: 10.0, t0: 0.12 };
    // Forces enter with velocity, at whole steps; the velocity samples are half a step later.
    let times = sim.sample_times();
    let mut out = Vec::new();
    for (r, &p) in receivers.iter().enumerate() {
        let d = sub(p, source);
        let exact: Vec<[f64; 3]> = times
            .iter()
            .map(|&t| force_velocity(&w, 1e9, d, t))
            .collect();
        for (i, c) in [Component::Vx, Component::Vy].into_iter().enumerate() {
            let want: Vec<f64> = exact.iter().map(|v| v[i]).collect();
            if want.iter().all(|v| v.abs() < 1e-12) {
                continue;
            }
            let e = misfit(&trace(&sim, c, r), &want);
            let what = format!("{} at offset {d:?}", c.name());
            println!(
                "force{}, {what}: misfit {:.3}%",
                match scheme {
                    "" if source[0] != 400.0 => " between nodes",
                    "" => "",
                    s if s.contains("taylor") => ", Taylor's coefficients",
                    _ => ", without the transform",
                },
                100.0 * e
            );
            out.push((what, e));
        }
    }
    out
}

/// At the epicentre a P wave meets the free surface head-on, and the surface moves twice as
/// much as the same wave would in a full space.
///
/// The misfit is 2.52% at the default (2.53% with Taylor's coefficients, 2.40% opting out of the time-dispersion transform, at
/// C = 0.3, where the time error partly cancels the free surface's). Most of it is the
/// reference: doubling is exact only for a plane wave. On finer grids the misfit tends to
/// about 2.2% (`free_surface_on_finer_grids` in `just accuracy`), so the scheme's own share at
/// this spacing is about 0.36% (0.23% opting out).
#[test]
fn the_free_surface_doubles_a_vertically_incident_p_wave() {
    let depth = 300.0;
    let sim = simulate(&homogeneous(
        [81, 81, 61],
        12,
        true,
        0.3,
        &format!(
            r#"
            [[source]]
            position = [400.0, 400.0, {depth}]
            explosion = 1e13
            wavelet = {{ kind = "ricker", frequency = 15.0 }}
            [receivers]
            components = ["vz"]
            [[receivers.point]]
            position = [400.0, 400.0, 0.0]
            "#
        ),
    ));
    let w = Wavelet::Ricker {
        f0: 15.0,
        t0: 1.2 / 15.0,
    };
    let exact: Vec<f64> = sim
        .sample_times()
        .iter()
        // Up is -z.
        .map(|&t| -2.0 * explosion_velocity(&w, 1e13, depth, t))
        .collect();
    let e = misfit(&trace(&sim, Component::Vz, 0), &exact);
    println!("free surface: misfit {:.2}%", 100.0 * e);
    assert!(e < 0.026, "misfit {e}");
}

/// Pekeris's closed form for Lamb's problem (`common::lamb`) is what it should be: zero at
/// the P arrival, where the surface starts upward; continuous at the S arrival; Boussinesq's
/// static displacement, F(1 - ν)/(2πμr), after the Rayleigh wave; and its velocity
/// converged in the number of intervals.
#[test]
fn lambs_reference_is_consistent() {
    use common::lamb::{gamma, survey};
    let lamb = survey::lamb();
    let (r, vs) = (240.0, survey::vs());
    let at = |tau: f64| lamb.step(r, tau * r / vs);
    let w = lamb.static_displacement(r);
    let mu = survey::RHO * vs * vs;
    assert!((w / (0.75 * 1e9 / (2.0 * std::f64::consts::PI * mu * r)) - 1.0).abs() < 1e-12);
    assert!(
        at(1.0 / 3f64.sqrt() + 1e-12).abs() < 1e-5 * w,
        "{}",
        at(0.5774)
    );
    assert!(at(0.6) < 0.0, "the surface starts upward");
    assert!((at(1.0 - 1e-12) - at(1.0 + 1e-12)).abs() < 1e-6 * w);
    assert_eq!(at(gamma() + 1e-12), w);
    let times: Vec<f64> = (0..420).map(|k| k as f64 * 1e-3).collect();
    let [coarse, fine] = [2000, 4000].map(|n| {
        times
            .iter()
            .map(|&t| lamb.velocity_with(r, t, n))
            .collect::<Vec<_>>()
    });
    let peak = fine.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    let worst = coarse
        .iter()
        .zip(&fine)
        .fold(0.0f64, |m, (a, b)| m.max((a - b).abs()));
    println!(
        "lamb reference: 2000 against 4000 intervals, {:.1e} of the peak",
        worst / peak
    );
    assert!(worst < 1e-9 * peak, "{}", worst / peak);
}

/// Lamb's problem: a vertical force on the free surface of a Poisson solid, and the vertical
/// velocity on the surface against Pekeris's closed form (`common::lamb::survey`) at 150,
/// 240 and 330 m along x and 254.6 m along the diagonal. The Rayleigh wave dominates it: this
/// is the free surface's own accuracy, which the P-doubling test can't separate from its
/// reference.
///
/// Measured at the default, h = 10 m (10.6 points per Rayleigh wavelength at f0, 4.6 per
/// shortest S wavelength): 15.5%, 21.4%, 28.2% and 22.5%, growing with distance. The Rayleigh
/// wave runs about 1% fast (its peak 1.0 to 1.9 samples early), and its largest swing is 5%
/// too large. Order 16 gives the same, so the free surface, not the stencil, sets it; it falls
/// to 3.3–3.8% at 2.5 m (`lambs_problem_on_finer_grids` in `just accuracy`). The limits sit
/// just above the measurements, so a free surface that gets worse fails.
#[test]
fn a_force_on_the_free_surface_matches_lambs_problem() {
    use common::lamb::survey;
    let sim = simulate(&survey::config(10.0, "", ""));
    for ((r, e), limit) in survey::misfits(&sim)
        .into_iter()
        .zip([0.16, 0.22, 0.29, 0.23])
    {
        println!("lamb, vz at {r:.1} m: misfit {:.2}%", 100.0 * e);
        assert!(e < limit, "{r} m: {e}");
    }
}

/// With `[boundary] surface_slope`, sources and receivers near the free surface read the
/// evenly mirrored fields continued with their slope instead of across the mirror's kink
/// (`Solver::continue_with_slope`): sources stay the transpose of receivers, between nodes and
/// just below the surface too. Measured at order 8: reciprocity up to 1.1e-6 of the peak (7.3e-7
/// without: the slope's weights add single-precision round-off), the dot-product test 1.6e-8
/// on the nodes and 9.6e-8 between them.
#[test]
fn the_surface_slope_keeps_sources_the_transpose_of_receivers() {
    reciprocity(8, true);
    for shift in [[0.0; 3], [3.7, -2.4, 4.1]] {
        let e = dot_product(8, "rigid", true, "white", 1, shift, true);
        assert!(e < 1.5e-7, "shifted {shift:?}: {e}");
    }
}

/// Lamb's problem at 5 m with `[boundary] surface_slope`: the Rayleigh wave's largest swing,
/// 5.2–5.4% too large read across the mirror's kink, is within half a per cent, and the
/// misfits fall from 6.4, 7.8, 9.5 and (diagonal) 8.1% to 4.3, 6.2, 8.2 and 6.5%. What is
/// left is mostly the Rayleigh wave's speed, about 0.3% fast here (the research log's
/// 2026-11-23 entries).
#[test]
fn the_surface_slope_takes_the_kink_out_of_lambs_problem() {
    use common::lamb::survey;
    let sim = simulate(&survey::config(5.0, "", "").replace(
        "free_surface = true",
        "free_surface = true\nsurface_slope = true",
    ));
    for ([r, e, _, _, swing], limit) in survey::compare(&sim)
        .into_iter()
        .zip([0.044, 0.063, 0.084, 0.067])
    {
        println!(
            "lamb with the surface slope, h = 5 m, vz at {r:.1} m: misfit {:.2}%, largest swing {:+.2}%",
            100.0 * e,
            100.0 * (swing - 1.0)
        );
        assert!(e < limit, "{r} m: {e}");
        assert!((swing - 1.0).abs() < 0.005, "{r} m: swing {swing}");
    }
}

/// Plane P and S waves at normal incidence on a planar interface between two layers, against
/// the exact reflection and transmission (`common::plane`; R = -0.304 for P, -0.238 for S).
/// This checks the material averaging where a layer meets another: density at the
/// velocities, the moduli at the stresses, the shear modulus harmonically.
///
/// With the interface midway between two planes of nodes, where sampling the layers onto
/// the nodes is exact, at the default, at 20 (P) and 11.6 (S) points per wavelength at f0:
/// the direct waves 0.010% and 0.026%, reflections 0.72% and 7.5%, transmissions 0.078% and
/// 0.44%. These errors fall as h² and don't depend on the stencil's order (4 to 16): the
/// interface, not the stencil, sets them (`just interfaces`). With a layer's top on a plane
/// of nodes, which takes the layer below, the interface acts half a node higher: the
/// reflection comes h/vp early (35% and 57% misfit); the test pins that too, so a change to
/// how layers meet the nodes shows up here.
#[test]
fn a_planar_interface_reflects_and_transmits_plane_waves() {
    use common::plane::{PlaneWave, Wave};
    // (wave, direct, reflected, transmitted): misfits just above those measured.
    for (wave, limits) in [
        (Wave::P, [1.2e-4, 7.5e-3, 8.5e-4]),
        (Wave::S, [3e-4, 7.7e-2, 4.7e-3]),
    ] {
        let p = PlaneWave::interface(wave, 1, 0.5);
        let fits = p.fits(&p.run(None));
        for ((name, fit), limit) in ["direct", "reflected", "transmitted"]
            .iter()
            .zip(fits)
            .zip(limits)
        {
            println!(
                "interface, {wave:?} {name}: misfit {:.3}%, amplitude {:.4}, shift {:.3} h/v",
                100.0 * fit.misfit,
                fit.ratio,
                fit.shift / p.node_time()
            );
            assert!(fit.misfit < limit, "{wave:?} {name}: misfit {}", fit.misfit);
            assert!(
                fit.shift.abs() < 0.02 * p.node_time(),
                "{wave:?} {name}: {fit:?}"
            );
        }
        let p = PlaneWave::interface(wave, 1, 0.0);
        let [_, reflected, _] = p.fits(&p.run(None));
        let shift = reflected.shift / p.node_time();
        println!("interface on a node, {wave:?} reflected: shift {shift:.3} h/v");
        assert!((shift + 1.0).abs() < 0.02, "{wave:?}: shift {shift}");
    }
}

/// The same with `interfaces = "band-limited"`: the interface on a node and a quarter of the
/// way to the next act where they lie, with the same errors. Measured: P reflected 1.19% and
/// 1.17%, transmitted 0.125%; S 12.6% and 12.8%, 0.75%; shifts under 0.01 h/v. Node-sampled,
/// the same interfaces reflect 35% and 18% (P), 57% and 30% (S) off, h/v early and h/(2v)
/// late.
#[test]
fn band_limited_interfaces_act_where_they_lie() {
    use common::plane::{PlaneWave, Wave};
    use vibe_rations::config::Interfaces;
    for (wave, limits) in [
        (Wave::P, [1.2e-4, 1.25e-2, 1.35e-3]),
        (Wave::S, [3e-4, 0.13, 8e-3]),
    ] {
        for delta in [0.0, 0.25] {
            let mut p = PlaneWave::interface(wave, 1, delta);
            p.interfaces = Interfaces::BandLimited;
            let fits = p.fits(&p.run(None));
            for ((name, fit), limit) in ["direct", "reflected", "transmitted"]
                .iter()
                .zip(fits)
                .zip(limits)
            {
                println!(
                    "band-limited interface {delta} node below one, {wave:?} {name}: misfit \
                     {:.3}%, amplitude {:.4}, shift {:.3} h/v",
                    100.0 * fit.misfit,
                    fit.ratio,
                    fit.shift / p.node_time()
                );
                assert!(fit.misfit < limit, "{wave:?} {name}: misfit {}", fit.misfit);
                assert!(
                    fit.shift.abs() < 0.02 * p.node_time(),
                    "{wave:?} {name}: {fit:?}"
                );
            }
        }
    }
}

/// The same receivers, the same distance from the source, in a domain small enough that the
/// absorbing layers are close and in one large enough that they are out of reach. With a free
/// surface, the source stays at the same depth and only the sides and bottom move away.
fn layer_reflection(free_surface: bool) -> f64 {
    // The source and receivers sit 300 m deep with a free surface; without one, mid-domain.
    let run = |n: usize, nz: usize, centre: f64| {
        let c = centre;
        let z = if free_surface { 300.0 } else { c };
        simulate(&homogeneous(
            [n, n, nz],
            10,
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
        ))
    };
    let small = run(61, 61, 300.0);
    let large = run(121, if free_surface { 101 } else { 121 }, 600.0);
    let peak = |t: &[f64]| t.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    let mut worst_overall = 0.0f64;
    for r in 0..2 {
        let components = [Component::Vx, Component::Vz];
        // Measured against the strongest component: on the x axis vz is zero by symmetry.
        let strongest = components
            .iter()
            .map(|&c| peak(&trace(&large, c, r)))
            .fold(0.0, f64::max);
        for c in components {
            let (s, l) = (trace(&small, c, r), trace(&large, c, r));
            let worst = s
                .iter()
                .zip(&l)
                .fold(0.0f64, |m, (a, b)| m.max((a - b).abs()))
                / strongest;
            println!(
                "absorbing layers (free surface {free_surface}), receiver {r} {}: worst difference {:.4}% of peak",
                c.name(),
                100.0 * worst
            );
            worst_overall = worst_overall.max(worst);
        }
    }
    worst_overall
}

/// Measured: 1.7e-4 of the peak (about -75 dB) at the default, order 8 at C = 0.85 with the
/// time-dispersion transform; 3.9e-4 at order 8 and C = 0.3 without it, 1.5e-4 at order 4 and
/// C = 0.85 without it. Longer stencils reach further across the layers' inner edge.
#[test]
fn absorbing_layers_reflect_little() {
    let worst = layer_reflection(false);
    assert!(worst < 2e-4, "{worst}");
}

/// Along a free surface the side layers also damp plainly, to stay stable, which costs some
/// reflection. Measured: 1.9e-3 at the default; 2.1e-3 at order 8 and C = 0.3 without the
/// transform, 1.8e-3 at order 4.
#[test]
fn absorbing_layers_reflect_little_along_a_free_surface() {
    let worst = layer_reflection(true);
    assert!(worst < 2.2e-3, "{worst}");
}

/// Swapping a point force and a receiver gives the same trace, with the components swapped
/// too: G_ij(B, A) = G_ji(A, B). This holds for the discrete scheme only if the sources are
/// the transpose of the receivers and the free surface keeps the scheme self-adjoint, which
/// is what back-propagating residuals in FWI relies on. A layered model with a sphere in it
/// and a receiver on the free surface make it a hard case.
#[test]
fn swapping_source_and_receiver_gives_the_same_trace() {
    // Longer stencils reach further above the free surface; the mirroring must stay
    // self-adjoint for every order.
    for order in [4, 8] {
        reciprocity(order, false);
    }
}

fn reciprocity(order: usize, surface_slope: bool) {
    reciprocity_in(order, surface_slope, false);
}

/// [`reciprocity`], in 2D if `two_d` ([`planar`]): forces along x and z to vx and vz, and
/// along y to vy, which in 2D is SH alone.
fn reciprocity_in(order: usize, surface_slope: bool, two_d: bool) {
    let model = format!(
        r#"
        [grid]
        points = [60, 50, 40]
        spacing = 10.0
        [time]
        duration = 0.5
        [boundary]
        pml_width = 10
        surface_slope = {surface_slope}
        [scheme]
        order = {order}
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
    "#
    );
    let run = |at: [f64; 3], force: [f64; 3], to: [f64; 3]| {
        let config = format!(
            r#"{model}
            [[source]]
            position = {at:?}
            force = {force:?}
            wavelet = {{ kind = "ricker", frequency = 12.0 }}
            [receivers]
            components = ["vx", "vy", "vz"]
            [[receivers.point]]
            position = {to:?}
            "#
        );
        simulate(&if two_d { planar(&config) } else { config })
    };
    let unit =
        |axis: usize| std::array::from_fn::<f64, 3, _>(|i| if i == axis { 1e9 } else { 0.0 });
    let components = [Component::Vx, Component::Vy, Component::Vz];
    // For the report: the largest difference over every pair of this model.
    let (mut largest, mut pairs_run) = (0.0f64, 0usize);
    // On the nodes, A on the free surface; between nodes, A on the surface and then just
    // below it, between the surface and the first node, where both interpolate across the
    // mirror images.
    for (label, place, a, b) in [
        ("", "on nodes", [180.0, 220.0, 0.0], [420.0, 260.0, 230.0]),
        (
            ", between nodes",
            "between nodes",
            [183.7, 216.1, 0.0],
            [416.3, 263.8, 227.4],
        ),
        (
            ", between nodes, A below the surface",
            "between nodes below the surface",
            [176.2, 223.9, 4.1],
            [416.3, 263.8, 227.4],
        ),
    ] {
        let pairs: &[(usize, usize)] = if two_d {
            &[(2, 0), (0, 2), (2, 2), (1, 1)]
        } else {
            &[(2, 0), (0, 1), (2, 2)]
        };
        for &(i, j) in pairs {
            let ab = trace(&run(a, unit(i), b), components[j], 0);
            let ba = trace(&run(b, unit(j), a), components[i], 0);
            let peak = ab.iter().fold(0.0f64, |m, v| m.max(v.abs()));
            let worst = ab
                .iter()
                .zip(&ba)
                .fold(0.0f64, |m, (x, y)| m.max((x - y).abs()));
            let slope = if surface_slope { ", surface slope" } else { "" };
            let slope = if two_d {
                format!("{slope}, 2D")
            } else {
                slope.to_string()
            };
            println!(
                "reciprocity, order {order}{slope}{label}, force {} at A to {} at B: worst difference {:.2e} of peak",
                ["x", "y", "z"][i],
                components[j].name(),
                worst / peak
            );
            record().row(
                "reciprocity-pairs",
                &[
                    ("dimensions", dimensions(two_d).into()),
                    ("order", order.into()),
                    ("surface", surface(true, surface_slope).into()),
                    ("positions", place.into()),
                    ("force", ["x", "y", "z"][i].into()),
                    ("component", components[j].name().into()),
                    ("difference", (worst / peak).into()),
                ],
            );
            (largest, pairs_run) = (largest.max(worst / peak), pairs_run + 1);
            assert!(
                peak > 0.0 && worst < 1e-4 * peak,
                "{label} {i}->{j}: {worst} vs peak {peak}"
            );
        }
    }
    record().row(
        "reciprocity",
        &[
            ("dimensions", dimensions(two_d).into()),
            ("order", order.into()),
            ("surface", surface(true, surface_slope).into()),
            ("pairs", pairs_run.into()),
            ("difference", largest.into()),
        ],
    );
    record().worst("reciprocity", largest);
}

/// Receiver gathers become the reciprocal run's shots (`vibe_rations::gathers`). Five airgun
/// shots, each a run the field's way round, are recorded by an OBS 50 m above the seabed
/// and written as SEG-Y receiver gathers, a hydrophone's and a vertical geophone's, every
/// 2 ms, positions in centimetres along a line at an angle on the map. Read back, each gather
/// is one shot of the reciprocal run, sampled every 0.5 ms step, whose own run (an explosion
/// or a force down at the OBS, recording pressure at the airguns) gives the same traces, the
/// geophone's times −1/K at the airguns: to round-off and resampling, as each pair is the
/// other's transpose where the medium is the same over what each end spreads over (water
/// here, the OBS 50 m above the seabed).
///
/// Measured: the hydrophone's 1.6e-6 of the peak, the geophone's 2.8e-6. With a Hann window
/// in the resampling (until it was written) 3.4e-5 and 2.7e-5.
#[test]
fn receiver_gathers_become_the_reciprocal_runs_shots() {
    use vibe_rations::config::Config;
    use vibe_rations::gathers;
    use vibe_rations::segy::{self, Trace, TraceHeader};
    use vibe_rations::simulation::Simulation;

    let dir = std::env::temp_dir().join(format!("vibe-rations-gathers-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // The field's records run on a quarter of a second past the reciprocal run's, as a field's
    // do: equally long, the last 16 samples were read with the kernel cut short, 5% off. The
    // time-dispersion transform is off: in 2D its un-warp spreads a record's cut end over it,
    // and the two runs' ends differ (with it, 3e-4 to 5e-4 of the peak over the first 0.8 s,
    // 5–10% for the shot arriving at the end).
    let line = |duration: f64| {
        format!(
            r#"
        [grid]
        points = [201, 1, 81]
        spacing = 10.0
        [time]
        duration = {duration:?}
        dt = 0.0005
        [scheme]
        remove_time_dispersion = false
        [boundary]
        free_surface = true
        pml_width = 20
        [[model.layer]]
        top = 0.0
        vp = 1500.0
        vs = 0.0
        rho = 1030.0
        [[model.layer]]
        top = 300.0
        vp = 2500.0
        vs = 1200.0
        rho = 2100.0
    "#
        )
    };
    let base = line(1.0);
    std::fs::write(dir.join("line.toml"), &base).unwrap();
    let wavelet = r#"wavelet = { kind = "ricker", frequency = 10.0 }"#;
    let (guns, gun_depth, obs) = ([300.0, 600.0, 900.0, 1500.0, 1700.0], 10.0, [1200.0, 250.0]);
    // The line on the map: from (500 km, 4200 km) along (0.6, 0.8), in whole centimetres.
    let map = |s: f64| [500_000.0 + 0.6 * s, 4_200_000.0 + 0.8 * s];
    let cm = |v: f64| (v * 100.0).round() as i32;
    let (mut hydrophone, mut geophone) = (Vec::new(), Vec::new());
    for (g, &x) in guns.iter().enumerate() {
        let sim = simulate(&format!(
            r#"{}
            [output]
            record_every = 4
            [[source]]
            position = [{x:?}, 0.0, {gun_depth:?}]
            explosion = 1.0
            {wavelet}
            [receivers]
            components = ["vz", "p"]
            [[receivers.point]]
            position = [{:?}, 0.0, {:?}]
            "#,
            line(1.25),
            obs[0],
            obs[1]
        ));
        let [sx, sy] = map(x);
        let [rx, ry] = map(obs[0]);
        let header = TraceHeader {
            field_record: 1001 + g as i32,
            kind: 1,
            source_x: cm(sx),
            source_y: cm(sy),
            receiver_x: cm(rx),
            receiver_y: cm(ry),
            coordinate_scalar: -100,
            coordinate_units: 1,
            source_depth: cm(gun_depth),
            receiver_elevation: -cm(obs[1]),
            elevation_scalar: -100,
            ..Default::default()
        };
        let samples = |c| trace(&sim, c, 0).iter().map(|&v| v as f32).collect();
        hydrophone.push(Trace {
            header,
            samples: samples(Component::P),
        });
        geophone.push(Trace {
            header,
            samples: samples(Component::Vz),
        });
    }
    // Shuffled, as a gather needn't be in order along the line.
    hydrophone.swap(0, 3);
    geophone.swap(1, 4);
    segy::write(&dir.join("obs1_h.sgy"), 2000, &hydrophone).unwrap();
    segy::write(&dir.join("obs1_z.sgy"), 2000, &geophone).unwrap();
    // The run's pressure at sample m is of time (4m + 1)Δt, its vz of (4m + ½)Δt.
    let [a, b] = [map(0.0), map(2000.0)];
    let manifest = format!(
        r#"
        config = "line.toml"
        {wavelet}
        [line]
        from = {a:?}
        to = {b:?}
        [[gather]]
        file = "obs1_h.sgy"
        component = "p"
        name = "OBS1"
        shift = 0.0005
        [[gather]]
        file = "obs1_z.sgy"
        component = "vz"
        name = "OBS1"
        shift = 0.00025
        "#
    );
    std::fs::write(dir.join("gathers.toml"), &manifest).unwrap();
    let m = gathers::Manifest::load(&dir.join("gathers.toml")).unwrap();
    let survey = gathers::survey(&m, &dir).unwrap();
    let placed: Vec<[f64; 3]> = survey.shots.iter().map(|s| s.position).collect();
    for (p, &x) in placed.iter().zip(&guns) {
        assert!((p[0] - x).abs() < 1e-6 && p[2] == gun_depth, "{p:?}");
    }
    assert_eq!(
        survey.shots.iter().map(|s| s.key).collect::<Vec<_>>(),
        [1001, 1002, 1003, 1004, 1005]
    );
    for st in &survey.stations {
        assert!((st.position[0] - obs[0]).abs() < 1e-6 && st.position[2] == obs[1]);
        assert!(st.across.abs() < 1e-6);
    }
    // The survey's TOML reads back as the configuration it completes.
    let config = Config::from_toml(&format!("{base}\n{}", survey.toml)).unwrap();
    assert_eq!(config.sources.len(), 2);

    let k_gun = 1030.0 * 1500.0f64.powi(2);
    let mut worst = [0.0f64; 2];
    for (g, (worst, factor)) in worst.iter_mut().zip([1.0, -k_gun]).enumerate() {
        let shot = gathers::shot(&m, &dir, &survey, g).unwrap();
        assert!(shot.live.iter().all(|&l| l == 1.0) && shot.dead == 0);
        let mut sim = Simulation::new(&survey.config.shot(g).unwrap(), &dir).unwrap();
        sim.run(None, false).unwrap();
        let labels = sim.sample_times();
        assert_eq!(labels.len(), survey.times.len());
        assert!(
            labels
                .iter()
                .zip(&survey.times)
                .all(|(a, b)| (a - b).abs() < 1e-12)
        );
        let samples = survey.times.len();
        let peak = (0..guns.len())
            .flat_map(|r| trace(&sim, Component::P, r))
            .fold(0.0f64, |m, v| m.max(v.abs()));
        for r in 0..guns.len() {
            let synthetic = trace(&sim, Component::P, r);
            let observed = &shot.traces[r * samples..(r + 1) * samples];
            for (s, &o) in synthetic.iter().zip(observed) {
                *worst = worst.max((s - factor * o as f64).abs() / peak);
            }
        }
    }
    println!(
        "gathers by reciprocity: hydrophone {:.2e}, geophone {:.2e} of the peak",
        worst[0], worst[1]
    );
    assert!(worst[0] < 5e-6, "the hydrophone's gather: {:.2e}", worst[0]);
    assert!(worst[1] < 1e-5, "the geophone's gather: {:.2e}", worst[1]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A long run with a free surface, a water layer, soft sediments and the absorbing layers
/// meeting the surface at the corners: the energy must leave and stay gone.
///
/// Measured, what is left after 9.4 s relative to the peak, orders 4 / 8: 2.5e-6 / 9.6e-7 with
/// band-limited layers, 2.7e-6 / 1.1e-6 node-sampled (until 2026-11-22).
#[test]
fn a_long_run_stays_stable_and_drains() {
    for order in [4, 8] {
        long_run(order);
    }
}

/// The same where every layer attenuates, the soft sediments most (Qs 15): the mechanisms'
/// memory beside the layers', the sponge and the free surface's condition solved with it.
/// Measured, what is left after 9.4 s relative to the peak, order 8: 3.2e-7 (9.6e-7 without
/// attenuation).
#[test]
fn a_long_run_that_attenuates_stays_stable_and_drains() {
    long_run_in(
        8,
        [
            "qp = 500.0",
            "qp = 40.0\nqs = 15.0",
            "qp = 200.0\nqs = 100.0",
        ],
    );
}

fn long_run(order: usize) {
    long_run_in(order, [""; 3]);
}

/// The long run with `quality` added to its water, its sediments and its rock.
fn long_run_in(order: usize, [water, sediments, rock]: [&str; 3]) {
    let mut sim = setup(&format!(
        r#"
        [grid]
        points = [48, 48, 40]
        spacing = 10.0
        [time]
        duration = 0.4
        [boundary]
        pml_width = 10
        [scheme]
        order = {order}
        [[model.layer]]
        top = 0.0
        vp = 1500.0
        vs = 0.0
        rho = 1000.0
        {water}
        [[model.layer]]
        top = 20.0
        vp = 2000.0
        vs = 600.0
        rho = 1900.0
        {sediments}
        [[model.layer]]
        top = 100.0
        vp = 4000.0
        vs = 2300.0
        rho = 2600.0
        {rock}
        [[source]]
        position = [240.0, 240.0, 200.0]
        moment = {{ xx = 1e13, yy = -5e12, xy = 3e12, xz = 4e12 }}
        wavelet = {{ kind = "ricker", frequency = 6.0 }}
        "#
    ));
    let mut peak = 0.0f32;
    for _ in 0..sim.steps {
        sim.step();
        peak = peak.max(sim.solver.peak_velocity());
    }
    assert!(peak > 0.0 && peak.is_finite());
    // Nine seconds, whatever the time step.
    let steps = (9.0 / sim.solver.dt()) as usize;
    for n in 0..steps {
        sim.step();
        if n % 500 == 0 {
            let now = sim.solver.peak_velocity();
            assert!(
                now.is_finite() && now <= peak,
                "step {n}: {now} after a peak of {peak}"
            );
        }
    }
    let end = sim.solver.peak_velocity();
    println!(
        "long run, order {order}: peak {peak:.3e}, after {} s {end:.3e}",
        sim.solver.step as f64 * sim.solver.dt()
    );
    assert!(end < 1e-4 * peak, "{end} left of a peak of {peak}");
}

/// The adjoint run is the transpose of the forward run. For a force history w at A, recorded
/// as d = F w at receivers in every component, and residuals d̃ at those receivers,
/// ⟨F w, d̃⟩ = ⟨w, Fᵀ d̃⟩, where Fᵀ d̃ is the adjoint velocity read at A after each adjoint step.
/// The scheme is self-adjoint everywhere but in the absorbing layers, so this holds to
/// round-off for receivers outside them, whatever the waves do inside. "Outside" includes
/// their interpolation: at order 8 a velocity reads four staggered values either side, and a
/// receiver whose values reach into a layer (one 120 m from the side) gave 2.4e-7 here, and
/// 2e-7 to 1.2e-6 over other seeds; `dot_product` now refuses such receivers.
#[test]
fn the_adjoint_run_is_the_transpose_of_the_forward_run() {
    for order in [4, 8] {
        for (walls, free_surface, signal, every) in [
            ("rigid", true, "white", 1),
            ("cpml", true, "band-limited", 2),
            ("cpml", false, "white", 1),
        ] {
            let e = dot_product(order, walls, free_surface, signal, every, [0.0; 3], false);
            // Measured 2.3e-8 to 8.3e-8: single precision over about 1300 steps. Leaving the
            // adjoint's initial pressure state unmirrored gives 2.4e-7 to 2.8e-6.
            assert!(e < 1.5e-7, "order {order}, {walls}, {signal}: {e}");
        }
    }
}

/// The same in a medium that attenuates, each layer and the sphere with quality factors of
/// its own (Qs from 15 to 80, the bulk modulus's Q from 120 to 240): the adjoint of a step whose
/// moduli relax is that step again, on the residuals, its mechanisms' memory starting at rest
/// as the forward run's did. That needs the bulk and shear moduli to relax apart, so that a
/// relaxation commutes with its modulus, and a pressure residual to enter as a strain that
/// the relaxations take ([`vibe_rations::solver::Solver::adjoint_strain_op`]): as a stress
/// alone, an unrelaxed modulus's, these came out at 2.7e-4 to 3.0e-3. On the free surface
/// σzz stays zero through the mechanisms' memory in both runs, and the pair still transposes.
/// Measured 3.2e-9 to 7.7e-8, as without attenuation.
#[test]
fn the_adjoint_run_is_the_transpose_of_the_forward_run_in_a_medium_that_attenuates() {
    for order in [4, 8] {
        for (walls, free_surface, signal, every) in [
            ("rigid", false, "white", 1),
            ("rigid", true, "white", 1),
            ("cpml", true, "band-limited", 2),
            ("cpml", false, "white", 1),
        ] {
            let e = dot_product_of(
                order,
                walls,
                free_surface,
                signal,
                every,
                [0.0; 3],
                false,
                false,
                Some(LOSSY),
            );
            assert!(e < 1.5e-7, "order {order}, {walls}, {signal}: {e}");
        }
    }
    for (walls, signal, every) in [("rigid", "white", 1), ("cpml", "band-limited", 2)] {
        let shift = [3.7, -2.4, 4.1];
        let e = dot_product_of(
            8,
            walls,
            true,
            signal,
            every,
            shift,
            false,
            false,
            Some(LOSSY),
        );
        assert!(e < 1.5e-7, "between nodes, {walls}, {signal}: {e}");
    }
}

/// Qp and Qs of the upper layer, the lower layer and the sphere of [`dot_product_of`]'s
/// model where it attenuates: the bulk and the shear modulus lose differently everywhere.
const LOSSY: [[f64; 2]; 3] = [[60.0, 30.0], [120.0, 80.0], [40.0, 15.0]];

/// The same with the source and every receiver between nodes, the shallow ones 4.1 m below
/// the free surface, between it and the first node: the operators that interpolate along all
/// three axes and across the mirror images, pressure's included, are transposes too.
#[test]
fn the_adjoint_run_is_the_transpose_of_the_forward_run_between_nodes() {
    for (walls, signal, every) in [("rigid", "white", 1), ("cpml", "band-limited", 2)] {
        let e = dot_product(8, walls, true, signal, every, [3.7, -2.4, 4.1], false);
        assert!(e < 1.5e-7, "{walls}, {signal}: {e}");
    }
}

/// Uniform values in [0, 1) from a fixed seed (xorshift64*).
fn noise(n: usize, seed: u64) -> Vec<f64> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..n)
        .map(|_| {
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
        })
        .collect()
}

/// The nodes along y outside layers `pml` nodes thick: the only one across a 2D grid.
fn across(ny: usize, pml: usize) -> std::ops::Range<usize> {
    if ny == 1 { 0..1 } else { pml..ny - pml }
}

/// Zero-mean noise smoothed by a Ricker wavelet of `f0` Hz sampled every `dt`, scaled to a
/// peak of 1.
fn band_limited(n: usize, seed: u64, f0: f64, dt: f64) -> Vec<f64> {
    let w = Wavelet::Ricker { f0, t0: 0.0 };
    let half = (1.5 / f0 / dt).ceil() as isize;
    let kernel: Vec<f64> = (-half..=half).map(|k| w.value(k as f64 * dt)).collect();
    let x: Vec<f64> = noise(n, seed).iter().map(|v| 2.0 * v - 1.0).collect();
    let y: Vec<f64> = (0..n as isize)
        .map(|i| {
            (-half..=half)
                .filter(|k| (0..n as isize).contains(&(i - k)))
                .map(|k| x[(i - k) as usize] * kernel[(k + half) as usize])
                .sum()
        })
        .collect();
    let peak = y.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    y.iter().map(|v| v / peak).collect()
}

/// |⟨F w, d̃⟩ - ⟨w, Fᵀ d̃⟩| / ⟨F w, d̃⟩ in the reciprocity test's model, with every component
/// recorded at five receivers, one on the free surface and one just below it if there is one. The residuals are the
/// data times random positive weights, so that the terms of ⟨F w, d̃⟩ can't cancel.
/// `shift` (m) moves the source and the receivers off the nodes.
fn dot_product(
    order: usize,
    walls: &str,
    free_surface: bool,
    signal: &str,
    every: usize,
    shift: [f64; 3],
    surface_slope: bool,
) -> f64 {
    dot_product_in(
        order,
        walls,
        free_surface,
        signal,
        every,
        shift,
        surface_slope,
        false,
    )
}

/// [`dot_product`], in 2D if `two_d` ([`planar`]), the force then along y too, so that the SH
/// fields carry a share.
#[allow(clippy::too_many_arguments)]
fn dot_product_in(
    order: usize,
    walls: &str,
    free_surface: bool,
    signal: &str,
    every: usize,
    shift: [f64; 3],
    surface_slope: bool,
    two_d: bool,
) -> f64 {
    dot_product_of(
        order,
        walls,
        free_surface,
        signal,
        every,
        shift,
        surface_slope,
        two_d,
        None,
    )
}

/// [`dot_product_in`] in a medium that attenuates if `quality` gives Qp and Qs of the upper
/// layer, the lower layer and the sphere.
#[allow(clippy::too_many_arguments)]
fn dot_product_of(
    order: usize,
    walls: &str,
    free_surface: bool,
    signal: &str,
    every: usize,
    shift: [f64; 3],
    surface_slope: bool,
    two_d: bool,
    quality: Option<[[f64; 2]; 3]>,
) -> f64 {
    let q: [String; 3] = std::array::from_fn(|i| match quality {
        Some(q) => format!("qp = {:?}\nqs = {:?}", q[i][0], q[i][1]),
        None => String::new(),
    });
    let attenuation = match quality {
        Some(_) => "[attenuation]\nband = [0.5, 50.0]\nreference_frequency = 12.0",
        None => "",
    };
    let pml = if walls == "rigid" { 0 } else { 10 };
    // Without a free surface the top 100 m are an absorbing layer, and the shallow receivers
    // sit where their interpolation (four nodes up at order 8) stays out of it.
    let shallow = if free_surface { 0.0 } else { 130.0 };
    let receivers: String = [
        [180.0, 220.0, shallow],
        [420.0, 260.0, 230.0],
        [300.0, 150.0, shallow + 60.0],
        [250.0, 300.0, 140.0],
        // One node below the free surface, where the stresses' mirror images reach; 140 m
        // from the side, so that vy's interpolation (four nodes at order 8) stays out of the
        // layer.
        [400.0, 140.0, shallow + 10.0],
    ]
    .iter()
    .map(|p| {
        let p: [f64; 3] = std::array::from_fn(|a| p[a] + shift[a]);
        format!("[[receivers.point]]\nposition = {p:?}\n")
    })
    .collect();
    let source: [f64; 3] = std::array::from_fn(|a| [330.0, 240.0, 200.0][a] + shift[a]);
    let force = if two_d {
        [0.6, 0.5, 0.8]
    } else {
        [0.6, 0.0, 0.8]
    };
    let config = format!(
        r#"
        [grid]
        points = [60, 50, 40]
        spacing = 10.0
        [time]
        duration = 0.5
        [boundary]
        pml_width = {pml}
        free_surface = {free_surface}
        surface_slope = {surface_slope}
        [scheme]
        order = {order}
        [output]
        record_every = {every}
        [[model.layer]]
        top = 0.0
        vp = 2200.0
        vs = 1100.0
        rho = 2000.0
        {}
        [[model.layer]]
        top = 105.0
        vp = 3500.0
        vs = 2000.0
        rho = 2400.0
        {}
        [[model.sphere]]
        center = [300.0, 250.0, 150.0]
        radius = 40.0
        vp = 1800.0
        vs = 900.0
        rho = 1900.0
        {}
        [[source]]
        position = {source:?}
        force = {force:?}
        wavelet = {{ kind = "ricker", frequency = 12.0 }}
        [receivers]
        components = ["vx", "vy", "vz", "p"]
        {receivers}
        {attenuation}
        "#,
        q[0], q[1], q[2]
    );
    let mut sim = setup(&if two_d { planar(&config) } else { config });
    assert_eq!(sim.solver.relaxation().is_some(), quality.is_some());
    // A receiver reading damped values would make the test measure the layers instead.
    assert_eq!(
        sim.receivers_next_to_layers(),
        0,
        "receivers next to the layers"
    );
    let (steps, dt) = (sim.steps, sim.solver.dt());
    let w: Vec<f64> = match signal {
        "white" => noise(steps, 1).iter().map(|v| 2.0 * v - 1.0).collect(),
        _ => band_limited(steps, 1, 12.0, dt),
    };
    // Forward: the force history w through the source's operator, recorded as configured.
    let op = sim.sources[0].op.clone();
    for (n, &value) in w.iter().enumerate() {
        sim.solver
            .step_with(|f, _| op.inject(f, value as f32), |_, _| {});
        if n.is_multiple_of(every) {
            sim.receivers.record(&sim.solver);
        }
    }
    let len = sim.receivers.points.len() * sim.receivers.samples;
    let residuals: Vec<Vec<f64>> = sim
        .receivers
        .traces
        .iter()
        .zip(10..)
        .map(|(d, seed)| {
            let weights = match signal {
                "white" => noise(len, seed),
                _ => band_limited(len, seed, 12.0 / every as f64, dt * every as f64)
                    .iter()
                    .map(|v| 1.0 + 0.5 * v)
                    .collect(),
            };
            // Pressure is ~10⁶ times velocity: each component gets the same say.
            let norm: f64 = d.iter().map(|&x| (x as f64).powi(2)).sum();
            assert!(norm > 0.0, "every component sees the source");
            d.iter()
                .zip(weights)
                .map(|(&d, u)| d as f64 * u / norm)
                .collect()
        })
        .collect();
    let forward: f64 = sim
        .receivers
        .traces
        .iter()
        .zip(&residuals)
        .flat_map(|(d, r)| d.iter().zip(r).map(|(&a, &b)| a as f64 * b))
        .sum();
    // Adjoint: the residuals back from the receivers, read at A along the force.
    let node = sim.sources[0].point;
    let mut adjoint = vibe_rations::adjoint::Adjoint::new(
        &sim,
        residuals
            .iter()
            .map(|r| r.iter().map(|&x| x as f32).collect())
            .collect(),
    )
    .expect("residuals that fit");
    let mut back = vec![0.0f64; steps];
    adjoint
        .run(|n, s| {
            back[n] = 0.6 * s.sample(Component::Vx, node) as f64
                + 0.8 * s.sample(Component::Vz, node) as f64;
            if two_d {
                back[n] += force[1] * s.sample(Component::Vy, node) as f64;
            }
        })
        .expect("a stable adjoint run");
    let backward: f64 = w.iter().zip(&back).map(|(a, b)| a * b).sum();
    let e = (forward - backward).abs() / forward;
    let dims = if two_d { "2D, " } else { "" };
    let lossy = if quality.is_some() { "with Q, " } else { "" };
    println!(
        "dot product, {dims}{lossy}order {order}, {walls} walls, free surface {free_surface}, \
         {signal}, every {every}, shifted {shift:?}: ⟨Fw, d̃⟩ {forward:.6e}, \
         ⟨w, Fᵀd̃⟩ {backward:.6e}, difference {e:.1e}"
    );
    // The report's table is of the elastic runs; its section on attenuation quotes the
    // worst with Q.
    if quality.is_some() {
        record().worst("dot_product_with_q", e);
        return e;
    }
    record().row(
        "dot-product",
        &[
            ("dimensions", dimensions(two_d).into()),
            ("order", order.into()),
            ("walls", walls.into()),
            ("surface", surface(free_surface, surface_slope).into()),
            ("signal", signal.into()),
            ("every", every.into()),
            (
                "positions",
                if shift == [0.0; 3] {
                    "on nodes"
                } else {
                    "between nodes"
                }
                .into(),
            ),
            ("steps", steps.into()),
            ("difference", e.into()),
        ],
    );
    record().worst("dot_product", e);
    e
}

/// The gradient is that of the solver's forward run: perturbing vp, vs or ρ at every node
/// outside the absorbing layers by random amounts down the gradient changes the misfit as the
/// gradient says, to within the finite difference's own error, with the time step and the
/// layers' damping held at the model's. The model has a free surface, two band-limited layers
/// and a sphere; a force and an explosion; receivers on the surface and at depth recording
/// every component, every second step.
///
/// Measured, extrapolated (orders 4 / 8), at the defaults (optimised coefficients pinned,
/// C = 0.85, traces un-warped, band-limited layers): vp 8.5e-6 / 2.3e-6, vs 6.9e-5 / 7.4e-5,
/// ρ 2.5e-6 / 1.2e-5 (node-sampled layers: vp 1.0e-5 / 6.3e-6, vs 7.1e-5 / 7.2e-5, ρ 4.8e-6 /
/// 1.3e-6). The plain central differences are off by 1e-4 to 1.4e-1 at these steps, falling
/// 4× per halving: their own h² error. For vp the extrapolated error falls as h⁴ from 1e-4 at
/// h = 3.2e-2 to a floor of about 3e-6 from 8e-3 down. Until 2026-11-22 the check perturbed
/// random signs, and vp only below the fastest speed, which set dt and the layers: the whole
/// lower layer stayed fixed. Then (node-sampled): vp 2.8e-4 / 3.9e-6, vs 2.1e-5 / 1.0e-5,
/// ρ 4.4e-5 / 1.6e-5, order 4's vp near the limit because its change cancelled to 4.5e-5.
/// Held dt and layers but random signs left vp's change cancelling tenfold and the check on
/// round-off, 2.5e-5 to 5e-4 by step without a trend (it failed at 3.0e-4). Before the
/// receiver line moved in from 100 m (at order 8 the first receiver read into a layer), with
/// Taylor coefficients at C = 0.3: vp 1.7e-4 / 6.5e-5, vs 1.6e-6 / 5.8e-6, ρ 1.5e-5 / 1.2e-5.
#[test]
fn the_gradient_matches_finite_differences() {
    for order in [4, 8] {
        gradient_check(
            &format!("order {order}"),
            8,
            &|sphere| gradient_model(order, sphere),
            Strategy::default(),
        );
    }
}

/// The same between nodes: every source and receiver moved by (-3.7, -2.4, 4.1) m, so that the
/// surface line, which records pressure too, sits 4.1 m down, between the surface and the
/// first node. This covers what the gradient takes from residuals read between nodes,
/// pressure's included (`gradient::PressureResiduals`), which the dot-product test doesn't.
#[test]
fn the_gradient_matches_finite_differences_between_nodes() {
    gradient_check(
        "between nodes, order 8",
        8,
        &|sphere| shifted(&gradient_model(8, sphere), [-3.7, -2.4, 4.1]),
        Strategy::default(),
    );
}

/// `config` with every `position = [x, y, z]` moved by `shift` (m).
fn shifted(config: &str, shift: [f64; 3]) -> String {
    config
        .lines()
        .map(
            |line| match line.trim_start().strip_prefix("position = [") {
                Some(rest) => {
                    let indent = &line[..line.len() - line.trim_start().len()];
                    let p: Vec<f64> = rest
                        .trim_end_matches(']')
                        .split(',')
                        .map(|v| v.trim().parse().unwrap())
                        .collect();
                    let q: [f64; 3] = std::array::from_fn(|a| p[a] + shift[a]);
                    format!("{indent}position = {q:?}")
                }
                None => line.to_string(),
            },
        )
        .collect::<Vec<_>>()
        .join("\n")
}

/// The same where the first check doesn't reach: rigid walls, so every node is perturbed,
/// the last ones (whose missing neighbours the material averaging clamps) included; uneven
/// spacing; a water layer under the free surface, with fluid nodes on it and against the
/// solid; a double couple; and every third step recorded.
///
/// Measured, extrapolated, with Taylor coefficients at C = 0.85, band-limited layers, down the
/// gradient: vp 5.4e-6, vs 9.1e-6, ρ 5.1e-6. Along random signs, node-sampled, vp below the
/// fastest only (until 2026-11-22): vp 6.4e-5, vs 1.2e-5, ρ 1.6e-4 (at C = 0.3: vp 4.6e-5,
/// vs 8.9e-7, ρ 2.2e-4); ρ's plain differences were then 37% off at h = 1.6e-2, and with
/// optimised coefficients 61%, extrapolating to 6.0e-4, a finite-difference limit (perturbing
/// the water layer alone, ρ agreed to 2.7e-5). This check is about the geometry, and the first
/// one covers optimised coefficients.
#[test]
fn the_gradient_matches_finite_differences_with_walls_and_water() {
    gradient_check("walls and water", 0, &walls_and_water, Strategy::default());
}

/// The same in media that attenuate, the quality factors held while vp, vs and ρ are
/// perturbed: the first check's model with Qp and Qs of its own in each layer and the sphere
/// (the bulk and the shear modulus losing differently everywhere, and differently either
/// side of every interface), at orders 4 and 8, on and between nodes; and the walls and
/// water, the water losing a little and the rock under it a lot.
///
/// Measured, extrapolated: order 4 vp 6.6e-6, vs 6.9e-5, ρ 9.5e-6; order 8 vp 1.2e-6, vs
/// 4.3e-5, ρ 8.3e-6; between nodes vp 1.1e-6, vs 4.9e-5, ρ 6.3e-6; walls and water vp
/// 1.6e-5, vs 3.8e-6, ρ 7.1e-6: what the checks without Q give. Each part of the gradient
/// that a medium without Q hasn't got was left out once (2026-12-14), and the check failed
/// each time: without the bulk modulus's change of 1/Q with the speeds (Qp is held, so the
/// bulk modulus's own Q follows vp and vs) vp was 1.2e-2 off at order 4; without the shear
/// positions' (their 1/Q is a mean weighted by compliance) the first model still passed
/// and the walls and water's vs was 4.4e-4 off; with the moduli taken as the model's (no
/// stiffening to the unrelaxed ones, no change of 1/Q) vp was 1.4e-2 off; and with the
/// forward run's ∂z vz on the free surface taken from the strain rates, not from what the
/// stress update's constraint made of it, 9.9e-2.
///
/// The same runs check the gradient for the quality factors themselves, 1/Qp and 1/Qs
/// perturbed at every node with the speeds and the density held (`Gradient::loss`), by a
/// tenth where the others take 1.6%: the misfit owes a hundred times less to a relative
/// change of 1/Q than to one of a speed, and is nearly linear in it. Measured, extrapolated
/// (1/Qp, 1/Qs): order 4 7.5e-6, 7.2e-6; order 8 3.9e-5, 9.0e-6; between nodes 2.5e-5,
/// 7.0e-6; walls and water 3.7e-5, 1.1e-5. Its seven terms were each left out once
/// (2026-12-18), and the first model's check failed each time: without the unrelaxed shear
/// modulus's stiffening with 1/Qs at the nodes 1/Qs was 0.64 off, and 0.55 without it
/// between nodes; without the unrelaxed bulk modulus's change 1/Qp was 0.81 off; without
/// the bulk modulus's 1/Q 0.92; without the shear modulus's at the nodes 1/Qs was 0.72 off;
/// without the shear positions altogether 6.0e-2; and without their mean 1/Q moving as the
/// nodes' moduli stiffen, 3.1e-4. The parts are each as large as the whole: with the
/// speeds held at the reference frequency, more loss also means stiffer unrelaxed moduli,
/// and the two nearly cancel.
#[test]
fn the_gradient_matches_finite_differences_in_media_that_attenuate() {
    let band = "band = [0.5, 50.0]\nreference_frequency = 14.0";
    for order in [4, 8] {
        gradient_check(
            &format!("with Q, order {order}"),
            8,
            &|sphere| lossy(&gradient_model(order, sphere), &LOSSY, band),
            Strategy::default(),
        );
    }
    gradient_check(
        "with Q, between nodes, order 8",
        8,
        &|sphere| {
            let model = lossy(&gradient_model(8, sphere), &LOSSY, band);
            shifted(&model, [-3.7, -2.4, 4.1])
        },
        Strategy::default(),
    );
    let water = [[400.0, 0.0], [50.0, 20.0], [150.0, 90.0], [35.0, 15.0]];
    gradient_check(
        "with Q, walls and water",
        0,
        &|sphere| lossy(&walls_and_water(sphere), &water, "band = [0.4, 40.0]"),
        Strategy::default(),
    );
}

/// `config` with Qp and Qs (`quality`, in order) for each of its layers and spheres, Qs left
/// out where it is given as zero (a fluid), and `attenuation` as its `[attenuation]` table.
fn lossy(config: &str, quality: &[[f64; 2]], attenuation: &str) -> String {
    let mut of = quality.iter();
    let mut out = String::new();
    for line in config.lines() {
        out.push_str(line);
        out.push('\n');
        if line.trim_start().starts_with("rho = ") {
            let [qp, qs] = of
                .next()
                .expect("a pair of quality factors for each medium");
            out.push_str(&format!("qp = {qp:?}\n"));
            if *qs > 0.0 {
                out.push_str(&format!("qs = {qs:?}\n"));
            }
        }
    }
    assert!(of.next().is_none(), "more quality factors than media");
    out + "[attenuation]\n" + attenuation + "\n"
}

/// The same checks with the forward wavefield rebuilt backwards from the band around the
/// layers instead of replayed (`Strategy::Reconstruct`, default segments).
///
/// Measured, extrapolated (replayed in brackets): order 4 vp 8.6e-6 (8.5e-6), vs 6.9e-5
/// (6.9e-5), ρ 2.6e-6 (2.5e-6); order 8 vp 2.3e-6, vs 7.4e-5, ρ 1.2e-5 (all as replayed);
/// walls and water vp 5.4e-6, vs 9.1e-6, ρ 5.1e-6 (as replayed). The rebuilt gradient moves the
/// predicted change by 4e-7 at most, well inside what the finite differences resolve. Along
/// random signs, node-sampled (until 2026-11-22): order 4 vp 2.6e-4 (2.8e-4), vs 2.1e-5, ρ
/// 4.4e-5; order 8 vp 1.4e-6 (3.9e-6), vs 1.0e-5, ρ 1.6e-5; walls and water vp 6.3e-5
/// (6.4e-5), vs 1.2e-5, ρ 1.6e-4.
#[test]
fn the_gradient_matches_finite_differences_when_rebuilt() {
    let rebuilt = Strategy::Reconstruct { segment: None };
    for order in [4, 8] {
        gradient_check(
            &format!("rebuilt, order {order}"),
            8,
            &|sphere| gradient_model(order, sphere),
            rebuilt,
        );
    }
    gradient_check("rebuilt, walls and water", 0, &walls_and_water, rebuilt);
}

/// Rebuilt backwards from the band around the layers, the forward wavefield retraces the run
/// at every node outside them: at orders 4 and 8, along a free surface and with layers all
/// round, and with water under the surface and rigid walls (no layers, so the band is the
/// halo, always zero). The error is single-precision round-off, which accumulates as the
/// rebuilt field steps back.
///
/// Measured, largest over the run relative to each array's peak, with band-limited layers:
/// order 4, 253 steps, 8.0e-7 with a free surface and 9.0e-7 with layers all round; order 8,
/// 285 steps, 8.0e-7 and 1.0e-6; walls and water, 216 steps, 1.8e-6. Node-sampled (until
/// 2026-11-22): order 4, 251 steps, 7.5e-7 and 6.3e-7; order 8, 283 steps, 6.2e-7 and 1.2e-6;
/// walls and water, 213 steps, 9.6e-7. The water's overshoot beside the rock stiffens a few
/// nodes, and the drift grows with the loudest stretch of the field. The tolerance, 5e-6, was
/// four times the largest node-sampled value.
#[test]
fn the_rebuilt_wavefield_follows_the_run() {
    for order in [4, 8] {
        let model = gradient_model(order, [2300.0, 1150.0, 2050.0]);
        for (label, text) in [
            ("free surface", model.clone()),
            (
                "layers all round",
                model.replace("pml_width = 8", "pml_width = 8\nfree_surface = false"),
            ),
        ] {
            let drift = rebuild_drift(setup(&text), 10);
            let worst = drift.iter().fold(0.0f64, |m, &(_, e, _)| m.max(e));
            println!(
                "rebuilt wavefield, order {order}, {label}: {} steps, at most {worst:.1e}",
                setup(&text).steps
            );
            record_drift(3, &format!("order {order}; {label}"), &text, worst);
            assert!(worst < 5e-6, "order {order}, {label}: {worst}");
        }
    }
    let water = walls_and_water([2300.0, 1150.0, 2050.0]);
    let drift = rebuild_drift(setup(&water), 10);
    let worst = drift.iter().fold(0.0f64, |m, &(_, e, _)| m.max(e));
    println!(
        "rebuilt wavefield, walls and water: {} steps, at most {worst:.1e}",
        setup(&water).steps
    );
    record_drift(3, "walls and water", &water, worst);
    assert!(worst < 5e-6, "walls and water: {worst}");
}

/// A row of the report's table of the rebuilt wavefield's drift ([`record`]).
fn record_drift(dimensions: i32, case: &str, config: &str, drift: f64) {
    record().row(
        "rebuilt-wavefield",
        &[
            ("dimensions", dimensions.into()),
            ("case", case.into()),
            ("steps", setup(config).steps.into()),
            ("drift", drift.into()),
        ],
    );
    record().worst("rebuilt_wavefield", drift);
}

/// The gradient from the rebuilt wavefield against the one from the replay, at every node
/// outside the layers: the default segments and the whole run as one, on the models of the
/// finite-difference checks.
///
/// Measured, largest difference relative to each parameter's largest value (default segments,
/// then the whole run), with band-limited layers: order 4, 3.9e-7 (85 steps) and 5.0e-7 (253);
/// order 8, 3.6e-7 (57) and 5.4e-7 (285); walls and water, 3.3e-7 (31) and 6.2e-7 (216).
/// Node-sampled (until 2026-11-22): 2.9e-7 (84) and 5.3e-7 (251); 3.2e-7 (57) and 5.5e-7 (283);
/// 3.9e-7 (31) and 7.1e-7 (213). The tolerance is four times the largest.
#[test]
fn rebuilt_gradients_match_the_replay() {
    use vibe_rations::gradient::{gradient_with, l2_misfit};
    let order4 = |sphere| gradient_model(4, sphere);
    let order8 = |sphere| gradient_model(8, sphere);
    type Config<'a> = &'a dyn Fn([f64; 3]) -> String;
    let cases: [(&str, Config); 3] = [
        ("order 4", &order4),
        ("order 8", &order8),
        ("walls and water", &walls_and_water),
    ];
    for (label, config) in cases {
        let text = config([2050.0, 1000.0, 2000.0]);
        let observed = simulate(&config([1900.0, 950.0, 1950.0])).receivers.traces;
        let weights = vec![1.0; observed.len()];
        let run = |strategy| {
            let mut sim = setup(&text);
            let r = gradient_with(
                &mut sim,
                |r| l2_misfit(&r.traces, &observed, &weights),
                strategy,
            )
            .unwrap();
            (sim.solver.interior(), sim.solver.grid(), r)
        };
        let (interior, g, reference) = run(Strategy::default());
        let nodes: Vec<usize> = interior[2]
            .clone()
            .flat_map(|k| {
                let x = interior[0].clone();
                interior[1]
                    .clone()
                    .flat_map(move |j| x.clone().map(move |i| g.interior_idx(i, j, k)))
            })
            .collect();
        for segment in [None, Some(usize::MAX)] {
            let (_, _, r) = run(Strategy::Reconstruct { segment });
            let mut worst = 0.0f64;
            for (a, b) in [
                (&r.gradient.rho, &reference.gradient.rho),
                (&r.gradient.lambda, &reference.gradient.lambda),
                (&r.gradient.mu, &reference.gradient.mu),
            ] {
                let scale = nodes.iter().fold(0.0f64, |m, &n| m.max(b[n].abs()));
                assert!(scale > 0.0, "{label}: no gradient");
                let e = nodes
                    .iter()
                    .fold(0.0f64, |m, &n| m.max((a[n] - b[n]).abs() / scale));
                worst = worst.max(e);
            }
            println!(
                "rebuilt gradient, {label}, segments of {}: off by {worst:.1e}",
                r.checkpoint_every
            );
            record().row(
                "rebuilt-gradient",
                &[
                    ("case", label.into()),
                    ("segment", r.checkpoint_every.into()),
                    ("difference", worst.into()),
                ],
            );
            record().worst("rebuilt_gradient", worst);
            assert!(worst < 3e-6, "{label}, {segment:?}: {worst}");
        }
    }
}

/// Its sources and receivers sit on the nodes they snapped to before positions were exact.
fn walls_and_water(sphere: [f64; 3]) -> String {
    let [vp, vs, rho] = sphere;
    format!(
        r#"
        [grid]
        points = [34, 30, 26]
        spacing = [11.0, 12.0, 10.5]
        [time]
        duration = 0.3
        [boundary]
        pml_width = 0
        [scheme]
        coefficients = "taylor"
        [output]
        record_every = 3
        [[model.layer]]
        top = 0.0
        vp = 1500.0
        vs = 0.0
        rho = 1000.0
        [[model.layer]]
        top = 21.0
        vp = 2200.0
        vs = 1100.0
        rho = 2000.0
        [[model.layer]]
        top = 150.0
        vp = 3000.0
        vs = 1700.0
        rho = 2300.0
        [[model.sphere]]
        center = [180.0, 170.0, 100.0]
        radius = 30.0
        vp = {vp}
        vs = {vs}
        rho = {rho}
        [[source]]
        position = [121.0, 204.0, 157.5]
        double_couple = {{ strike = 30.0, dip = 60.0, rake = 90.0, m0 = 1e12 }}
        wavelet = {{ kind = "ricker", frequency = 10.0 }}
        [[source]]
        position = [253.0, 120.0, 84.0]
        force = [0.0, 5e8, 1e9]
        wavelet = {{ kind = "ricker", frequency = 10.0, delay = 0.15 }}
        [receivers]
        components = ["vx", "vy", "vz", "p"]
        # The nodes a line from 44 to 330 m snapped to before positions were exact.
        [[receivers.point]]
        position = [44.0, 180.0, 0.0]
        [[receivers.point]]
        position = [77.0, 180.0, 0.0]
        [[receivers.point]]
        position = [121.0, 180.0, 0.0]
        [[receivers.point]]
        position = [154.0, 180.0, 0.0]
        [[receivers.point]]
        position = [187.0, 180.0, 0.0]
        [[receivers.point]]
        position = [220.0, 180.0, 0.0]
        [[receivers.point]]
        position = [264.0, 180.0, 0.0]
        [[receivers.point]]
        position = [297.0, 180.0, 0.0]
        [[receivers.point]]
        position = [330.0, 180.0, 0.0]
        [[receivers.point]]
        position = [198.0, 96.0, 220.5]
        "#
    )
}

fn gradient_model(order: usize, sphere: [f64; 3]) -> String {
    let [vp, vs, rho] = sphere;
    format!(
        r#"
        [grid]
        points = [48, 40, 36]
        spacing = 10.0
        [time]
        duration = 0.35
        [boundary]
        pml_width = 8
        [scheme]
        order = {order}
        # Perturbed models must keep the operator: the band would follow their slowest wave.
        optimised_for = 4.0
        [output]
        record_every = 2
        [[model.layer]]
        top = 0.0
        vp = 2200.0
        vs = 1100.0
        rho = 2000.0
        [[model.layer]]
        top = 155.0
        vp = 3000.0
        vs = 1700.0
        rho = 2300.0
        [[model.sphere]]
        center = [240.0, 200.0, 120.0]
        radius = 35.0
        vp = {vp}
        vs = {vs}
        rho = {rho}
        [[source]]
        position = [150.0, 160.0, 60.0]
        force = [3e8, 0.0, 1e9]
        wavelet = {{ kind = "ricker", frequency = 14.0 }}
        [[source]]
        position = [330.0, 230.0, 210.0]
        explosion = 2e12
        wavelet = {{ kind = "ricker", frequency = 14.0, delay = 0.1 }}
        [receivers]
        components = ["vx", "vy", "vz", "p"]
        # From 120 m in: at order 8 a velocity's interpolation reaches four nodes, and a
        # receiver reading into a layer makes the gradient there approximate.
        # The nodes a line of 8 from 120 to 360 m snapped to before positions were exact.
        [[receivers.point]]
        position = [120.0, 200.0, 0.0]
        [[receivers.point]]
        position = [150.0, 200.0, 0.0]
        [[receivers.point]]
        position = [190.0, 200.0, 0.0]
        [[receivers.point]]
        position = [220.0, 200.0, 0.0]
        [[receivers.point]]
        position = [260.0, 200.0, 0.0]
        [[receivers.point]]
        position = [290.0, 200.0, 0.0]
        [[receivers.point]]
        position = [330.0, 200.0, 0.0]
        [[receivers.point]]
        position = [360.0, 200.0, 0.0]
        [[receivers.point]]
        position = [240.0, 120.0, 180.0]
        [[receivers.point]]
        position = [300.0, 280.0, 90.0]
        "#
    )
}

/// Checks the gradient of the balanced L2 misfit against finite differences for the model
/// `config` makes with a guessed sphere, against data from another sphere. Every node outside
/// layers `pml` nodes thick is perturbed.
fn gradient_check(
    label: &str,
    pml: usize,
    config: &dyn Fn([f64; 3]) -> String,
    strategy: vibe_rations::gradient::Strategy,
) {
    use vibe_rations::config::Config;
    use vibe_rations::gradient::{balancing_weights, gradient_with, l2_misfit};
    use vibe_rations::model::Model;
    use vibe_rations::simulation::Simulation;

    let base = std::path::Path::new(".");
    let mut cfg = Config::from_toml(&config([2050.0, 1000.0, 2000.0])).unwrap();
    let model = Model::from_config(Simulation::grid(&cfg).unwrap(), &cfg.model, base).unwrap();
    // The time step and the layers' damping held at the model's, as an inversion holds them:
    // with dt from a Courant fraction both follow the fastest node, which a perturbation may
    // move (band-limited layers put it on an overshoot beside a slightly slower layer).
    let dt = Simulation::with_model(&cfg, model.clone())
        .unwrap()
        .solver
        .dt();
    cfg.time.dt = Some(dt);
    cfg.time.courant = None;
    cfg.boundary.pml_vp_max.get_or_insert(model.vp_range()[1]);
    let mut truth = Config::from_toml(&config([1900.0, 950.0, 1950.0])).unwrap();
    (truth.time, truth.boundary) = (cfg.time.clone(), cfg.boundary.clone());
    let mut observed = Simulation::new(&truth, base).unwrap();
    observed.run(None, false).unwrap();
    let observed = observed.receivers;
    let weights = balancing_weights(&observed.traces, &observed.components);
    let observed = observed.traces;
    let misfit = |traces: &[Vec<f32>]| l2_misfit(traces, &observed, &weights);
    let misfit_of = |model: Model| {
        let mut sim = Simulation::with_model(&cfg, model).unwrap();
        sim.run(None, false).unwrap();
        misfit(&sim.receivers.traces).unwrap().0
    };

    let mut sim = Simulation::with_model(&cfg, model.clone()).unwrap();
    assert_eq!(
        sim.receivers_next_to_layers(),
        0,
        "receivers next to the layers"
    );
    assert_eq!(
        sim.solver.relaxation().is_some(),
        label.starts_with("with Q")
    );
    let run = gradient_with(&mut sim, |r| misfit(&r.traces), strategy).unwrap();
    let [g_vp, g_vs, g_rho] = run.gradient.velocities(&model);
    // In a medium that attenuates the run also gives the gradient for 1/Qp and 1/Qs, checked
    // as the others are, with a larger step: the misfit is nearly linear in them, and a
    // change of 1/Q moves it far less than the same relative change of a speed. A tenth keeps
    // every node's bulk modulus losing (the sphere's 1/Qp is 1.18 times its shear part).
    let for_q = run.gradient.loss.clone();
    assert_eq!(for_q.is_some(), label.starts_with("with Q"));
    let mut parameters = vec![
        ("vp", &g_vp, 3, 1.6e-2),
        ("vs", &g_vs, 4, 1.6e-2),
        ("rho", &g_rho, 5, 1.6e-2),
    ];
    if let Some([for_qp, for_qs]) = &for_q {
        parameters.extend([("1/Qp", for_qp, 6, 0.1), ("1/Qs", for_qs, 7, 0.1)]);
    }

    // Every node outside the layers, the fastest included: dt and the layers are held. Down
    // the gradient, by a random amount at each node: along random signs the predicted change
    // cancels (vp's tenfold here, once the fast layer is perturbed too) and the finite
    // differences' round-off, about 1e-7 of a unit of misfit, swamps it.
    let g = model.grid;
    let [nx, ny, nz] = g.n;
    let inside = |i: usize, j: usize, k: usize| {
        (pml..nx - pml).contains(&i) && across(ny, pml).contains(&j) && k < nz - pml
    };
    // For the report: each parameter's errors at h, at h/2 and extrapolated.
    let mut measured: Vec<[f64; 3]> = Vec::new();
    for (name, grad, seed, h) in parameters {
        let u: Vec<f64> = noise(g.interior_len(), seed)
            .iter()
            .zip(grad.iter())
            .map(|(v, d)| -v * d.signum())
            .collect();
        let values = |m: &Model| match name {
            "vp" => m.vp.clone(),
            "vs" => m.vs.clone(),
            "rho" => m.rho.clone(),
            "1/Qp" => m.loss.as_ref().unwrap().p.clone(),
            _ => m.loss.as_ref().unwrap().s.clone(),
        };
        let base_values = values(&model);
        let mut mask = vec![0.0f64; g.interior_len()];
        for k in 0..nz {
            for j in 0..ny {
                for i in 0..nx {
                    let n = g.interior_idx(i, j, k);
                    if inside(i, j, k) {
                        mask[n] = u[n];
                    }
                }
            }
        }
        // The change the gradient predicts for m → m (1 + h u), per unit h.
        let predicted: f64 = (0..mask.len())
            .map(|n| grad[n] * base_values[n] as f64 * mask[n])
            .sum();
        let perturbed = |h: f64| {
            let mut m = model.clone();
            let target = match name {
                "vp" => &mut m.vp,
                "vs" => &mut m.vs,
                "rho" => &mut m.rho,
                "1/Qp" => &mut m.loss.as_mut().unwrap().p,
                _ => &mut m.loss.as_mut().unwrap().s,
            };
            for (v, &w) in target.iter_mut().zip(&mask) {
                *v = (*v as f64 * (1.0 + h * w)) as f32;
            }
            m
        };
        // Central differences at h and h/2, then Richardson's extrapolation to cancel their
        // h² error: smaller steps drown in single-precision round-off first.
        let [coarse, fine] =
            [h, h / 2.0].map(|h| (misfit_of(perturbed(h)) - misfit_of(perturbed(-h))) / (2.0 * h));
        let extrapolated = (4.0 * fine - coarse) / 3.0;
        let e = |fd: f64| (fd - predicted).abs() / predicted.abs();
        println!(
            "gradient, {label}, {name}: predicted {predicted:.6e}; finite differences \
             off by {:.1e} (h {h:.1e}) and {:.1e} (h/2), extrapolated by {:.1e}",
            e(coarse),
            e(fine),
            e(extrapolated)
        );
        measured.push([e(coarse), e(fine), e(extrapolated)]);
        assert!(
            e(extrapolated) < 1.5e-4,
            "{name}, {label}: {}",
            e(extrapolated)
        );
    }
    // The report's table is of the elastic checks; its section on attenuation quotes the
    // worst with Q.
    if label.starts_with("with Q") {
        let worst = |of: &[[f64; 3]]| of.iter().fold(0.0f64, |m, e| m.max(e[2]));
        record().worst("gradient_with_q", worst(&measured[..3]));
        record().worst("gradient_for_q", worst(&measured[3..]));
        return;
    }
    let (dimensions, rebuilt, model) = case(label);
    let plain = measured.iter().fold(0.0f64, |m, e| m.max(e[1]));
    record().row(
        "gradient",
        &[
            ("dimensions", dimensions.into()),
            ("case", model.into()),
            (
                "wavefield",
                if rebuilt { "rebuilt" } else { "replayed" }.into(),
            ),
            ("vp", measured[0][2].into()),
            ("vs", measured[1][2].into()),
            ("rho", measured[2][2].into()),
            // The plain central differences at the smaller step, the worst parameter's.
            ("plain", plain.into()),
        ],
    );
    record().worst("gradient", measured.iter().fold(0.0f64, |m, e| m.max(e[2])));
}

/// The Born run is the forward run's derivative and the gradient its transpose: for a random
/// change of vp, of vs or of ρ at every node outside the layers, its traces match the traces'
/// central differences (extrapolated in the step, with Δt and the layers held), and
/// ⟨J δm, r⟩ = ⟨δm, Jᵀ r⟩ with r the Born traces themselves times random positive weights, so
/// that the terms can't cancel. In the gradient checks' models: a free surface, two
/// band-limited layers and a sphere, a force and an explosion, at orders 4 and 8; and rigid
/// walls, uneven spacing, water under the surface and a double couple.
///
/// Measured (vp, vs, ρ), against the extrapolated differences, the largest component's error
/// relative to its size: order 4 3.5e-5, 1.1e-5, 8.1e-5; order 8 4.3e-5, 1.1e-5, 8.6e-5; walls
/// and water 6.3e-5, 3.0e-5, 1.6e-4 (ρ's plain differences stall at about 1e-4: round-off).
/// The transposes: order 4 1.4e-8, 5.9e-9, 4.2e-9; order 8 1.9e-9, 5.1e-9, 2.3e-8; walls and
/// water 1.1e-7, 1.6e-7, 6.1e-8.
#[test]
fn the_born_run_is_the_derivative_and_the_gradient_its_transpose() {
    for order in [4, 8] {
        born_check(&format!("order {order}"), 8, &|sphere| {
            gradient_model(order, sphere)
        });
    }
    born_check("walls and water", 0, &walls_and_water);
}

/// The same in media that attenuate: the gradient checks' lossy models
/// ([`the_gradient_matches_finite_differences_in_media_that_attenuate`]), where a change of
/// the model changes the unrelaxed moduli and, with them, 1/Q of the bulk modulus and of the
/// shear modulus between nodes; and a change of 1/Qp or 1/Qs itself, the speeds held.
///
/// Measured as above (vp, vs, ρ): order 4 2.9e-5, 8.5e-6, 7.1e-5; order 8 3.2e-5, 8.7e-6,
/// 9.3e-5; walls and water 5.2e-5, 2.0e-5, 1.1e-4. The transposes: order 4 1.2e-8, 1.0e-8,
/// 6.0e-9; order 8 4.6e-9, 2.5e-9, 1.4e-8; walls and water 2.7e-8, 1.6e-8, 2.2e-8. For
/// (1/Qp, 1/Qs), the smaller of the central difference's error and the extrapolation's:
/// order 4 2.1e-4, 5.5e-5; order 8 2.2e-4, 5.2e-5; walls and water 2.4e-4, 2.4e-4. 1/Qp's
/// is round-off (5.7e-4, 6.5e-4 and 7.6e-4 extrapolated; doubled at h/2), and so is 1/Qs's
/// with water. The transposes 3.7e-8, 1.3e-9; 1.9e-8, 3.5e-8; 1.8e-8, 1.8e-7. Left out,
/// a node's own 1/Qs in the deviators' sources failed 1/Qs's check by 1.4, the shear
/// positions' change of 1/Q by 0.95, and the bulk modulus's 1/Q's change by 1.1 (1/Qp).
#[test]
fn the_born_run_is_the_derivative_and_the_gradient_its_transpose_in_media_that_attenuate() {
    let band = "band = [0.5, 50.0]\nreference_frequency = 14.0";
    for order in [4, 8] {
        born_check(&format!("with Q, order {order}"), 8, &|sphere| {
            lossy(&gradient_model(order, sphere), &LOSSY, band)
        });
    }
    let water = [[400.0, 0.0], [50.0, 20.0], [150.0, 90.0], [35.0, 15.0]];
    born_check("with Q, walls and water", 0, &|sphere| {
        lossy(&walls_and_water(sphere), &water, "band = [0.4, 40.0]")
    });
}

/// [`the_born_run_is_the_derivative_and_the_gradient_its_transpose`] in the model `config`
/// makes, every node outside layers `pml` nodes thick changed.
fn born_check(label: &str, pml: usize, config: &dyn Fn([f64; 3]) -> String) {
    use vibe_rations::born::{Change, born};
    use vibe_rations::config::Config;
    use vibe_rations::gradient::gradient_with;
    use vibe_rations::model::Model;
    use vibe_rations::simulation::Simulation;

    let base = std::path::Path::new(".");
    let mut cfg = Config::from_toml(&config([2050.0, 1000.0, 2000.0])).unwrap();
    let model = Model::from_config(Simulation::grid(&cfg).unwrap(), &cfg.model, base).unwrap();
    let dt = Simulation::with_model(&cfg, model.clone())
        .unwrap()
        .solver
        .dt();
    cfg.time.dt = Some(dt);
    cfg.time.courant = None;
    cfg.boundary.pml_vp_max.get_or_insert(model.vp_range()[1]);
    let traces = |m: Model| {
        let mut sim = Simulation::with_model(&cfg, m).unwrap();
        sim.run(None, false).unwrap();
        sim.receivers.traces
    };
    let g = model.grid;
    let [nx, ny, nz] = g.n;
    let mut mask = vec![0.0f64; g.interior_len()];
    for k in 0..nz - pml {
        for j in across(ny, pml) {
            for i in pml..nx - pml {
                mask[g.interior_idx(i, j, k)] = 1.0;
            }
        }
    }
    // For the report: each parameter's extrapolated error and its transpose's. In a medium
    // that attenuates the quality factors change too, 1/Qp and 1/Qs each by a share of
    // itself with the speeds held, and by a larger step: the traces are nearly linear in
    // them, and a tenth keeps every node's bulk modulus losing, as in the gradient's check.
    // Their traces change little, so round-off sets their check (below).
    let mut measured: Vec<[f64; 2]> = Vec::new();
    let with_q = label.starts_with("with Q");
    let mut parameters = vec![(0, 13, 1.6e-2), (1, 14, 1.6e-2), (2, 15, 1.6e-2)];
    if with_q {
        parameters.extend([(3, 16, 0.1), (4, 17, 0.1)]);
    }
    for (p, seed, h) in parameters {
        let name = ["vp", "vs", "rho", "1/Qp", "1/Qs"][p];
        let u: Vec<f64> = noise(g.interior_len(), seed)
            .iter()
            .zip(&mask)
            .map(|(v, m)| v * m)
            .collect();
        let values = |m: &Model| match p {
            0 => m.vp.clone(),
            1 => m.vs.clone(),
            2 => m.rho.clone(),
            3 => m.loss.as_ref().unwrap().p.clone(),
            _ => m.loss.as_ref().unwrap().s.clone(),
        };
        let start = values(&model);
        let of: Vec<f64> = u.iter().zip(&start).map(|(u, &m)| u * m as f64).collect();
        let nothing = || vec![0.0; u.len()];
        let mut speeds = [nothing(), nothing(), nothing()];
        let mut losses = [nothing(), nothing()];
        if p < 3 {
            speeds[p] = of;
        } else {
            losses[p - 3] = of;
        }
        let mut change = Change::from_velocities(&model, speeds.each_ref().map(Vec::as_slice));
        if p >= 3 {
            change = change.with_losses(losses);
        }
        let mut sim = Simulation::with_model(&cfg, model.clone()).unwrap();
        assert_eq!(sim.solver.relaxation().is_some(), with_q);
        let jv = born(&mut sim, &change).unwrap().traces;

        let perturbed = |h: f64| {
            let mut m = model.clone();
            let target = match p {
                0 => &mut m.vp,
                1 => &mut m.vs,
                2 => &mut m.rho,
                3 => &mut m.loss.as_mut().unwrap().p,
                _ => &mut m.loss.as_mut().unwrap().s,
            };
            for (v, &w) in target.iter_mut().zip(&u) {
                *v = (*v as f64 * (1.0 + h * w)) as f32;
            }
            m
        };
        let difference = |h: f64| -> Vec<Vec<f64>> {
            let (a, b) = (traces(perturbed(h)), traces(perturbed(-h)));
            a.iter()
                .zip(&b)
                .map(|(a, b)| {
                    a.iter()
                        .zip(b)
                        .map(|(a, b)| (*a as f64 - *b as f64) / (2.0 * h))
                        .collect()
                })
                .collect()
        };
        let (coarse, fine) = (difference(h), difference(h / 2.0));
        // Each component's error relative to its own size: pressure is 10⁶ times velocity.
        // A trace that stays zero (vy without SH sources in 2D) has no size to compare with.
        let error = |fd: &[Vec<f64>]| {
            fd.iter()
                .zip(&jv)
                .filter(|(_, jv)| jv.iter().any(|&v| v != 0.0))
                .map(|(fd, jv)| {
                    let diff: f64 = fd
                        .iter()
                        .zip(jv)
                        .map(|(a, &b)| (a - b as f64).powi(2))
                        .sum();
                    let size: f64 = jv.iter().map(|&b| (b as f64).powi(2)).sum();
                    (diff / size).sqrt()
                })
                .fold(0.0f64, f64::max)
        };
        let extrapolated: Vec<Vec<f64>> = coarse
            .iter()
            .zip(&fine)
            .map(|(c, f)| c.iter().zip(f).map(|(c, f)| (4.0 * f - c) / 3.0).collect())
            .collect();

        // r: the Born traces with random positive weights, each component scaled to unit size
        // (a trace that stays zero stays so).
        let weights = noise(jv.iter().map(Vec::len).sum(), seed + 100);
        let mut w = weights.iter();
        let r: Vec<Vec<f32>> = jv
            .iter()
            .map(|t| {
                let size: f64 = t.iter().map(|&v| (v as f64).powi(2)).sum();
                t.iter()
                    .zip(w.by_ref())
                    .map(|(&v, w)| {
                        if size > 0.0 {
                            (v as f64 * w / size) as f32
                        } else {
                            0.0
                        }
                    })
                    .collect()
            })
            .collect();
        let forward: f64 = jv
            .iter()
            .flatten()
            .zip(r.iter().flatten())
            .map(|(&a, &b)| a as f64 * b as f64)
            .sum();
        let mut sim = Simulation::with_model(&cfg, model.clone()).unwrap();
        let run = gradient_with(&mut sim, |_| Ok((0.0, r.clone())), Strategy::default()).unwrap();
        let backward = change.dot(&run.gradient);
        let transpose = (forward - backward).abs() / forward.abs();
        println!(
            "Born, {label}, {name}: against central differences {:.1e} (h {h:.1e}), {:.1e} \
             (h/2), extrapolated {:.1e}; ⟨Jδm, r⟩ {forward:.6e}, ⟨δm, Jᵀr⟩ {backward:.6e}, \
             difference {transpose:.1e}",
            error(&coarse),
            error(&fine),
            error(&extrapolated)
        );
        // For 1/Q the smaller of the central difference's error and the extrapolation's:
        // the traces owe little to it, so round-off, which doubles as h halves and which
        // the extrapolation triples, can outweigh the central difference's truncation.
        let exact = match p < 3 {
            true => error(&extrapolated),
            false => error(&extrapolated).min(error(&coarse)),
        };
        measured.push([exact, transpose]);
        assert!(exact < 5e-4, "{label}, {name}: {exact}");
        assert!(transpose < 1e-6, "{label}, {name}: {transpose}");
    }
    let transpose = measured.iter().fold(0.0f64, |m, e| m.max(e[1]));
    // The report's table is of the elastic checks; its section on attenuation quotes the
    // worst with Q.
    if with_q {
        let worst = |of: &[[f64; 2]], i: usize| of.iter().fold(0.0f64, |m, e| m.max(e[i]));
        record().worst("born_with_q", worst(&measured[..3], 0));
        record().worst("born_transpose_with_q", worst(&measured[..3], 1));
        record().worst("born_for_q", worst(&measured[3..], 0));
        record().worst("born_transpose_for_q", worst(&measured[3..], 1));
        return;
    }
    let (dimensions, _, model) = case(label);
    record().row(
        "born",
        &[
            ("dimensions", dimensions.into()),
            ("case", model.into()),
            ("vp", measured[0][0].into()),
            ("vs", measured[1][0].into()),
            ("rho", measured[2][0].into()),
            ("transpose", transpose.into()),
        ],
    );
    record().worst("born", measured.iter().fold(0.0f64, |m, e| m.max(e[0])));
    record().worst("born_transpose", transpose);
}

/// The Hessian's product is the gradient's derivative, second-order terms and all: for a
/// random change of vp, of vs or of ρ at every node outside the layers, at a model whose data
/// misfit the observed (the gradient checks' guessed sphere against another), H δm matches
/// the central differences of the balanced L2 misfit's gradient (in vp, vs and ρ, extrapolated
/// in the step, with Δt and the layers held), and differs from the Gauss–Newton product
/// JᵀWJ δm, which leaves out the terms through the adjoint wavefield.
///
/// Measured, for changes of (vp, vs, ρ), the largest of the three parameters' errors relative
/// to its size: order 8 1.6e-5, 3.6e-6, 1.8e-5, with the Gauss–Newton product 4.4e-2, 1.7e-2,
/// 1.5e-2 apart; walls and water 9.5e-6, 8.2e-6, 6.3e-5, and 1.6e-2, 2.5e-2, 2.5e-2 apart. So
/// the second-order terms are right to a few 10⁻³ of their size or better.
#[test]
fn the_hessian_product_is_the_gradients_derivative() {
    hessian_check("order 8", 8, &|sphere| gradient_model(8, sphere));
    hessian_check("walls and water", 0, &walls_and_water);
}

/// The same in media that attenuate
/// ([`the_born_run_is_the_derivative_and_the_gradient_its_transpose_in_media_that_attenuate`]'s
/// models): both adjoint runs keep what their relaxations make of their strains, and the
/// change of the model changes 1/Q of the bulk modulus and of the shear modulus between
/// nodes with the unrelaxed moduli, in the wavefields and in the chain rule to the nodes.
/// The products have rows for 1/Qp and 1/Qs, and the model changes in those too.
///
/// Measured as above: order 8 1.2e-5, 2.8e-6, 1.6e-5, with the Gauss–Newton product 3.1e-2,
/// 1.1e-2, 1.0e-2 apart; walls and water 7.5e-6, 3.8e-6, 3.1e-5, and 1.7e-2, 2.2e-2, 2.3e-2
/// apart. What each term is worth, left out (order 8, then walls and water): the share of
/// the change of 1/Q in what the changed adjoint run keeps, 1.5e-4, 4.5e-5, 1.6e-5 and
/// 9.6e-5, 1.0e-4, 3.1e-5; the second derivatives of the unrelaxed bulk modulus and its 1/Q
/// at the nodes, 1.4e-4, 4.5e-5, 1.6e-5 and 9.8e-5, 1.0e-4, 3.1e-5; the whole change of the
/// chain rule's factors, 1.4e-4, 4.2e-4, 2.4e-3; the strain a free surface takes up of the
/// changed run's sources, 2.5e-3 (vp). So the bound here is 8e-5, not the elastic check's
/// 5e-4, which would let the first two pass.
///
/// Where the quality factors take part, in their rows or in the change, the smaller of the
/// central difference's error and the extrapolation's, as in the Born run's check. The rows
/// for 1/Q, for vp, vs and ρ: order 8 1.3e-5, 3.1e-6, 1.6e-5; walls and water 1.8e-6,
/// 1.4e-5, 8.0e-5. For a change of (1/Qp, 1/Qs), the speeds' rows then the quality
/// factors': order 8 7.5e-5, 8.7e-5 and 1.5e-5, 1.6e-5; walls and water 4.1e-5, 4.3e-5 and
/// 2.5e-5, 9.0e-5, the Gauss–Newton product 9.6e-3 to 3.2e-2 apart. Round-off sets most of
/// these (1/Qp's double at h/2), so their bound is 2e-4. Left out one at a time, each term
/// for the quality factors failed it, by 9.4e-4 to 2.0e-2: F's second derivatives mixed in
/// the speeds and the losses 6.2e-3 and in the losses alone 2.0e-2, the bulk 1/Q's mixed
/// 3.7e-3, the stiffening's curve at a node 1.2e-3 and its slope in μ's row 1.5e-3; at the
/// shear positions the mean's own 1/Qs 1.1e-3, its weights' change with a corner's 1/Qs
/// 1.4e-3 and the stiffening's curve 9.4e-4; the deviators' share in what the changed
/// adjoint run keeps 1.5e-3.
#[test]
fn the_hessian_product_is_the_gradients_derivative_in_media_that_attenuate() {
    let band = "band = [0.5, 50.0]\nreference_frequency = 14.0";
    hessian_check("with Q, order 8", 8, &|sphere| {
        lossy(&gradient_model(8, sphere), &LOSSY, band)
    });
    let water = [[400.0, 0.0], [50.0, 20.0], [150.0, 90.0], [35.0, 15.0]];
    hessian_check("with Q, walls and water", 0, &|sphere| {
        lossy(&walls_and_water(sphere), &water, "band = [0.4, 40.0]")
    });
}

/// [`the_hessian_product_is_the_gradients_derivative`] in the model `config` makes, every node
/// outside layers `pml` nodes thick changed.
fn hessian_check(label: &str, pml: usize, config: &dyn Fn([f64; 3]) -> String) {
    use vibe_rations::born::Change;
    use vibe_rations::config::Config;
    use vibe_rations::gradient::{balancing_weights, gradient_with, l2_misfit};
    use vibe_rations::hessian::hessian_product;
    use vibe_rations::model::Model;
    use vibe_rations::simulation::Simulation;

    let base = std::path::Path::new(".");
    let mut cfg = Config::from_toml(&config([2050.0, 1000.0, 2000.0])).unwrap();
    let model = Model::from_config(Simulation::grid(&cfg).unwrap(), &cfg.model, base).unwrap();
    let dt = Simulation::with_model(&cfg, model.clone())
        .unwrap()
        .solver
        .dt();
    cfg.time.dt = Some(dt);
    cfg.time.courant = None;
    cfg.boundary.pml_vp_max.get_or_insert(model.vp_range()[1]);
    let mut truth = Config::from_toml(&config([1900.0, 950.0, 1950.0])).unwrap();
    (truth.time, truth.boundary) = (cfg.time.clone(), cfg.boundary.clone());
    let mut observed = Simulation::new(&truth, base).unwrap();
    observed.run(None, false).unwrap();
    let observed = observed.receivers;
    let weights = balancing_weights(&observed.traces, &observed.components);
    let observed = observed.traces;
    let misfit = |traces: &[Vec<f32>]| l2_misfit(traces, &observed, &weights);
    // The L2 misfit's second derivative in the samples: w_c on component c.
    let curvature = |d: &[Vec<f32>]| -> anyhow::Result<Vec<Vec<f32>>> {
        Ok(d.iter()
            .zip(&weights)
            .map(|(d, &w)| d.iter().map(|&x| (w * x as f64) as f32).collect())
            .collect())
    };
    // In vp, vs and ρ, and in a medium that attenuates in 1/Qp and 1/Qs after them.
    let gradient = |m: Model| -> Vec<Vec<f64>> {
        let mut sim = Simulation::with_model(&cfg, m.clone()).unwrap();
        let run = gradient_with(&mut sim, |r| misfit(&r.traces), Strategy::default()).unwrap();
        let for_q = run.gradient.loss.clone().into_iter().flatten();
        run.gradient
            .velocities(&m)
            .into_iter()
            .chain(for_q)
            .collect()
    };

    let relaxes = Simulation::with_model(&cfg, model.clone())
        .unwrap()
        .solver
        .relaxation()
        .is_some();
    assert_eq!(relaxes, label.starts_with("with Q"), "{label}");
    let g = model.grid;
    let [nx, ny, nz] = g.n;
    let mut mask = vec![0.0f64; g.interior_len()];
    for k in 0..nz - pml {
        for j in across(ny, pml) {
            for i in pml..nx - pml {
                mask[g.interior_idx(i, j, k)] = 1.0;
            }
        }
    }
    // For the report: each parameter's extrapolated error and Gauss–Newton's distance, in
    // the rows for the speeds and density and, with Q, in those for 1/Qp and 1/Qs. With Q
    // the quality factors change too, each by a share of itself as in the Born run's check.
    let mut measured: Vec<[f64; 4]> = Vec::new();
    let mut parameters = vec![(0, 23, 1.6e-2), (1, 24, 1.6e-2), (2, 25, 1.6e-2)];
    if relaxes {
        parameters.extend([(3, 26, 0.1), (4, 27, 0.1)]);
    }
    for (p, seed, h) in parameters {
        let name = ["vp", "vs", "rho", "1/Qp", "1/Qs"][p];
        let u: Vec<f64> = noise(g.interior_len(), seed)
            .iter()
            .zip(&mask)
            .map(|(v, m)| v * m)
            .collect();
        let values = |m: &Model| match p {
            0 => m.vp.clone(),
            1 => m.vs.clone(),
            2 => m.rho.clone(),
            3 => m.loss.as_ref().unwrap().p.clone(),
            _ => m.loss.as_ref().unwrap().s.clone(),
        };
        let start = values(&model);
        let of: Vec<f64> = u.iter().zip(&start).map(|(u, &m)| u * m as f64).collect();
        let nothing = || vec![0.0; u.len()];
        let mut speeds = [nothing(), nothing(), nothing()];
        let mut losses = [nothing(), nothing()];
        if p < 3 {
            speeds[p] = of;
        } else {
            losses[p - 3] = of;
        }
        let speeds = speeds.each_ref().map(Vec::as_slice);
        let mut change = Change::from_velocities(&model, speeds);
        if p >= 3 {
            change = change.with_losses(losses);
        }
        let rows = |product: vibe_rations::hessian::Product| -> Vec<Vec<f64>> {
            let for_q = product.losses().cloned().into_iter().flatten();
            let of_speeds = product.velocities(&model, speeds);
            of_speeds.into_iter().chain(for_q).collect()
        };
        let mut sim = Simulation::with_model(&cfg, model.clone()).unwrap();
        let product = rows(
            hessian_product(&mut sim, &change, |r| misfit(&r.traces), curvature, None).unwrap(),
        );
        assert_eq!(product.len(), if relaxes { 5 } else { 3 });
        // Without the residuals: the Gauss–Newton product.
        let mut sim = Simulation::with_model(&cfg, model.clone()).unwrap();
        let zeros = |r: &vibe_rations::receiver::Receivers| {
            Ok((0.0, r.traces.iter().map(|t| vec![0.0; t.len()]).collect()))
        };
        let gauss_newton =
            rows(hessian_product(&mut sim, &change, zeros, curvature, None).unwrap());

        let perturbed = |h: f64| {
            let mut m = model.clone();
            let target = match p {
                0 => &mut m.vp,
                1 => &mut m.vs,
                2 => &mut m.rho,
                3 => &mut m.loss.as_mut().unwrap().p,
                _ => &mut m.loss.as_mut().unwrap().s,
            };
            for (v, &w) in target.iter_mut().zip(&u) {
                *v = (*v as f64 * (1.0 + h * w)) as f32;
            }
            m
        };
        let difference = |h: f64| -> Vec<Vec<f64>> {
            let (a, b) = (gradient(perturbed(h)), gradient(perturbed(-h)));
            a.iter()
                .zip(&b)
                .map(|(a, b)| a.iter().zip(b).map(|(a, b)| (a - b) / (2.0 * h)).collect())
                .collect()
        };
        let (coarse, fine) = (difference(h), difference(h / 2.0));
        let extrapolated: Vec<Vec<f64>> = coarse
            .iter()
            .zip(&fine)
            .map(|(c, f)| c.iter().zip(f).map(|(c, f)| (4.0 * f - c) / 3.0).collect())
            .collect();
        // Each row's error relative to its own size, outside the layers: the largest of
        // the rows for vp, vs and ρ, then of those for 1/Qp and 1/Qs (zero without).
        let error = |a: &[Vec<f64>]| -> [f64; 2] {
            let rows: Vec<f64> = a
                .iter()
                .zip(&product)
                .map(|(a, b)| {
                    let diff: f64 = a
                        .iter()
                        .zip(b)
                        .zip(&mask)
                        .map(|((a, b), m)| m * (a - b).powi(2))
                        .sum();
                    let size: f64 = b.iter().zip(&mask).map(|(b, m)| m * b * b).sum();
                    (diff / size).sqrt()
                })
                .collect();
            let worst = |of: &[f64]| of.iter().copied().fold(0.0f64, f64::max);
            [worst(&rows[..3]), worst(&rows[3..])]
        };
        // The speeds' rows, and in brackets the quality factors'.
        let show = |[of_speeds, of_q]: [f64; 2]| match relaxes {
            true => format!("{of_speeds:.1e} ({of_q:.1e})"),
            false => format!("{of_speeds:.1e}"),
        };
        println!(
            "Hessian, {label}, {name}: against central differences of the gradient {} \
             (h {h:.1e}), {} (h/2), extrapolated {}; Gauss–Newton {} apart",
            show(error(&coarse)),
            show(error(&fine)),
            show(error(&extrapolated)),
            show(error(&gauss_newton))
        );
        // Where the quality factors take part, the smaller of the central difference's error
        // and the extrapolation's, as in the Born run's check.
        let (c, x) = (error(&coarse), error(&extrapolated));
        let exact = match p < 3 {
            true => [x[0], x[1].min(c[1])],
            false => [x[0].min(c[0]), x[1].min(c[1])],
        };
        let apart = error(&gauss_newton);
        measured.push([exact[0], apart[0], exact[1], apart[1]]);
        // With Q the terms that 1/Q's change adds to the speeds' rows are each about 1e-4
        // of the product; where the quality factors take part round-off nears 1e-4.
        let bound = if relaxes { 8e-5 } else { 5e-4 };
        let for_q = 2e-4;
        let first = if p < 3 { bound } else { for_q };
        assert!(exact[0] < first, "{label}, {name}: {}", exact[0]);
        assert!(exact[1] < for_q, "{label}, {name}, for Q: {}", exact[1]);
        if p < 3 {
            assert!(apart[0] > 5e-3, "{label}, {name}");
        }
    }
    // The report's table is of the elastic cases; its section on attenuation quotes the
    // worst with Q: of the speeds' and density's block, and of all that the quality factors
    // have a part in.
    if label.starts_with("with Q") {
        let worst = |of: &mut dyn Iterator<Item = f64>| of.fold(0.0f64, f64::max);
        record().worst(
            "hessian_with_q",
            worst(&mut measured[..3].iter().map(|e| e[0])),
        );
        let for_q = measured[..3].iter().map(|e| e[2]);
        let of_q = measured[3..].iter().flat_map(|e| [e[0], e[2]]);
        record().worst("hessian_for_q", worst(&mut for_q.chain(of_q)));
        return;
    }
    let (dimensions, _, model) = case(label);
    // How far the Gauss–Newton product is from the full one, the nearest parameter's.
    let gauss_newton = measured.iter().fold(f64::INFINITY, |m, e| m.min(e[1]));
    record().row(
        "hessian",
        &[
            ("dimensions", dimensions.into()),
            ("case", model.into()),
            ("vp", measured[0][0].into()),
            ("vs", measured[1][0].into()),
            ("rho", measured[2][0].into()),
            ("gauss-newton", gauss_newton.into()),
        ],
    );
    record().worst("hessian", measured.iter().fold(0.0f64, |m, e| m.max(e[0])));
}

/// The Hessian between a few nodes from one Born run per column
/// ([`vibe_rations::hessian::hessian_block`]) is the products' ([`hessian_check`]'s
/// surveys): each column of the block in vp, vs and ρ against H applied to a unit change of
/// that parameter at that node, read at the nodes, and its Born-against-adjoint term against
/// the product's. The nodes: neighbours along an axis and across a diagonal, which share
/// velocity and shear positions, and one apart; with the free surface, one on it, in the
/// water, and one on the seabed.
///
/// Measured, ‖block - products‖ / ‖products‖ over the matrix: order 8, the Hessian 6.8e-8
/// and the term 6.7e-8; walls and water 2.1e-7 and 3.1e-8; in 2D 1.2e-7 and 2.7e-8, and
/// 1.1e-7 and 1.7e-7 (5.7e-8 and 7.2e-8 before the set-up took its maths from `libm` and
/// moved its last bits). The block's own asymmetry 3.7e-9 and 2.0e-9 (1.5e-9 and 4.3e-9 in
/// 2D, the latter 6.8e-9 before `libm`), against the products' few 10⁻⁷: its second-order
/// part is B + Bᵀ by construction, and JᵀWJ inner products in double precision. Gauss–Newton
/// is 0.77 and 2.6 of the Hessian apart (0.64 and 0.15 in 2D), so the second-order part is
/// large here.
#[test]
fn the_hessian_between_nodes_is_the_products() {
    hessian_block_check(
        "order 8",
        &[[20, 18, 12], [21, 18, 12], [21, 19, 12], [30, 24, 20]],
        &|sphere| gradient_model(8, sphere),
    );
    hessian_block_check(
        "walls and water",
        &[[15, 14, 9], [15, 15, 10], [12, 16, 0], [20, 12, 2]],
        &walls_and_water,
    );
    hessian_block_check(
        "order 8 in 2D",
        &[[20, 0, 12], [21, 0, 12], [21, 0, 13], [30, 0, 20]],
        &|sphere| planar(&gradient_model(8, sphere)),
    );
    hessian_block_check(
        "walls and water in 2D",
        &[[15, 0, 9], [16, 0, 10], [12, 0, 0], [20, 0, 2]],
        &|sphere| planar(&walls_and_water(sphere)),
    );
}

/// The same in media that attenuate
/// ([`the_hessian_product_is_the_gradients_derivative_in_media_that_attenuate`]'s models
/// and the nodes above), with five parameters a node, 1/Qp and 1/Qs after the speeds and
/// density: a column's Born run scatters what the forward steps' relaxations made of their
/// strain rates, kept at the positions as the steps are replayed, and is correlated with
/// what the adjoint run's had made of its strain; and what the gradient's sums gain as 1/Q
/// of a modulus changes with the model comes from the sums for 1/Q and from the strain
/// rates summed against the relaxations' second derivative there, where a product's
/// changed adjoint run keeps it. A column of 1/Q changes the node's own 1/Q by itself, or
/// by 0.01 where the node loses nothing, the speeds held.
///
/// Measured as above over the speeds' 12 × 12 part: order 8, the Hessian 1.0e-7 and the
/// term 2.1e-8; walls and water 6.8e-8 and 4.4e-8, as without Q. Over the entries where
/// 1/Qp or 1/Qs takes part, each per unit relative change of the speeds and density and
/// per unit of 1/Q at its two ends (the inversion's unknowns): order 8 2.3e-7 and 2.1e-7,
/// walls and water 4.4e-7 and 2.8e-7. The block's own asymmetry 1.7e-9 and 1.9e-9;
/// Gauss–Newton is 0.77 and 2.4 of the speeds' part apart. Per unit of the Gauss–Newton
/// diagonal's root, as the library's test weighs them, walls and water's entries came out
/// 0.49 apart, every one of the largest at the node on the water's surface and its 1/Qp:
/// on the free surface a fluid node's plane-stress modulus is zero, so its 1/Qp changes
/// nothing, both sides' entries there are round-off, and the diagonal's tiny root made
/// them the largest of all.
/// What each new term is worth, left out, is measured where every node weighs alike, in
/// the library's `the_block_in_a_medium_that_attenuates_is_the_products`.
#[test]
fn the_hessian_between_nodes_is_the_products_in_media_that_attenuate() {
    let band = "band = [0.5, 50.0]\nreference_frequency = 14.0";
    hessian_block_check(
        "with Q, order 8",
        &[[20, 18, 12], [21, 18, 12], [21, 19, 12], [30, 24, 20]],
        &|sphere| lossy(&gradient_model(8, sphere), &LOSSY, band),
    );
    let water = [[400.0, 0.0], [50.0, 20.0], [150.0, 90.0], [35.0, 15.0]];
    hessian_block_check(
        "with Q, walls and water",
        &[[15, 14, 9], [15, 15, 10], [12, 16, 0], [20, 12, 2]],
        &|sphere| lossy(&walls_and_water(sphere), &water, "band = [0.4, 40.0]"),
    );
}

fn hessian_block_check(label: &str, at: &[[usize; 3]], config: &dyn Fn([f64; 3]) -> String) {
    use vibe_rations::born::Change;
    use vibe_rations::config::Config;
    use vibe_rations::gradient::{balancing_weights, l2_misfit};
    use vibe_rations::hessian::{hessian_block, hessian_product};
    use vibe_rations::model::Model;
    use vibe_rations::simulation::Simulation;

    let base = std::path::Path::new(".");
    let mut cfg = Config::from_toml(&config([2050.0, 1000.0, 2000.0])).unwrap();
    let model = Model::from_config(Simulation::grid(&cfg).unwrap(), &cfg.model, base).unwrap();
    let dt = Simulation::with_model(&cfg, model.clone())
        .unwrap()
        .solver
        .dt();
    cfg.time.dt = Some(dt);
    cfg.time.courant = None;
    cfg.boundary.pml_vp_max.get_or_insert(model.vp_range()[1]);
    let mut truth = Config::from_toml(&config([1900.0, 950.0, 1950.0])).unwrap();
    (truth.time, truth.boundary) = (cfg.time.clone(), cfg.boundary.clone());
    let mut observed = Simulation::new(&truth, base).unwrap();
    observed.run(None, false).unwrap();
    let observed = observed.receivers;
    let weights = balancing_weights(&observed.traces, &observed.components);
    let observed = observed.traces;
    let misfit = |traces: &[Vec<f32>]| l2_misfit(traces, &observed, &weights);
    let curvature = |d: &[Vec<f32>]| -> anyhow::Result<Vec<Vec<f32>>> {
        Ok(d.iter()
            .zip(&weights)
            .map(|(d, &w)| d.iter().map(|&x| (w * x as f64) as f32).collect())
            .collect())
    };

    let g = model.grid;
    let nodes: Vec<usize> = at
        .iter()
        .map(|&[i, j, k]| g.interior_idx(i, j, k))
        .collect();
    let n = nodes.len();
    let mut sim = Simulation::with_model(&cfg, model.clone()).unwrap();
    let lossy = label.starts_with("with Q");
    assert_eq!(sim.solver.relaxation().is_some(), lossy, "{label}");
    let block = hessian_block(&mut sim, &nodes, |r| misfit(&r.traces), curvature, None, 2).unwrap();
    // Where the model attenuates, five parameters a node: vp, vs, ρ, 1/Qp and 1/Qs.
    let side = block.side();
    assert_eq!(side, if lossy { 5 * n } else { 3 * n }, "{label}");
    let hessian = block.velocities(&model);
    let scattered = block.in_velocities(&model, &block.scattered);
    let norm = |m: &[f64]| m.iter().map(|x| x * x).sum::<f64>().sqrt();
    let asymmetry = norm(
        &(0..side * side)
            .map(|i| hessian[i] - hessian[(i % side) * side + i / side])
            .collect::<Vec<_>>(),
    ) / norm(&hessian);

    let (mut products, mut terms) = (vec![0.0; side * side], vec![0.0; side * side]);
    for column in 0..side {
        let (p, b) = (column / n, nodes[column % n]);
        let mut speeds = [(); 3].map(|_| vec![0.0; g.interior_len()]);
        let mut losses = [(); 2].map(|_| vec![0.0; g.interior_len()]);
        // A change the size of the parameter, or of vp where vs is zero, for a Born
        // wavefield of the forward one's size; the product is per unit of it. For 1/Q the
        // node's own, or a Q of 100's where it loses nothing.
        let scale = match p {
            0..3 => [
                model.vp[b],
                model.vs[b].max(model.vp[b] / 2.0),
                model.rho[b],
            ][p] as f64,
            _ => {
                let lost = model.loss.as_ref().expect("a model that attenuates");
                let own = [&lost.p, &lost.s][p - 3][b] as f64;
                if own > 0.0 { own } else { 0.01 }
            }
        };
        match p {
            0..3 => speeds[p][b] = scale,
            _ => losses[p - 3][b] = scale,
        }
        let by_ref = speeds.each_ref().map(Vec::as_slice);
        let mut change = Change::from_velocities(&model, by_ref);
        if lossy {
            change = change.with_losses(losses);
        }
        let mut sim = Simulation::with_model(&cfg, model.clone()).unwrap();
        let product =
            hessian_product(&mut sim, &change, |r| misfit(&r.traces), curvature, None).unwrap();
        // The conversion's own change is linear in the change of the model too; the rows for
        // 1/Q, the speeds held, take none.
        let whole = product.velocities(&model, by_ref);
        let term = product.terms[0].velocities(&model);
        let none = [Vec::new(), Vec::new()];
        let (whole_q, term_q) = (
            product.losses().unwrap_or(&none),
            product.terms[0].loss.as_ref().unwrap_or(&none),
        );
        for row in 0..side {
            let (q, a) = (row / n, nodes[row % n]);
            let (of_whole, of_term) = match q {
                0..3 => (whole[q][a], term[q][a]),
                _ => (whole_q[q - 3][a], term_q[q - 3][a]),
            };
            products[row * side + column] = of_whole / scale;
            terms[row * side + column] = of_term / scale;
        }
    }
    // The speeds' part, as it was measured before the quality factors were parameters.
    let speeds = 3 * n;
    let of_speeds = |m: &[f64]| -> Vec<f64> {
        (0..speeds * speeds)
            .map(|i| m[(i / speeds) * side + i % speeds])
            .collect()
    };
    let apart = |ours: &[f64], theirs: &[f64]| {
        let diff: Vec<f64> = ours.iter().zip(theirs).map(|(a, b)| a - b).collect();
        norm(&diff) / norm(theirs)
    };
    let (whole, term) = (
        apart(&of_speeds(&hessian), &of_speeds(&products)),
        apart(&of_speeds(&scattered), &of_speeds(&terms)),
    );
    let gauss_newton = block.in_velocities(&model, &block.gauss_newton);
    // Where 1/Qp or 1/Qs takes part, each entry per unit relative change of the speeds and
    // density at its ends and per unit of 1/Q, the inversion's own unknowns, which the data
    // feel about alike. (Per unit of the Gauss–Newton diagonal's root, as the library's
    // test takes them, a node on the surface of water would weigh most: the free surface
    // leaves its 1/Qp nothing to change but round-off.)
    let unit: Vec<f64> = (0..side)
        .map(|i| {
            let b = nodes[i % n];
            [model.vp[b], model.vs[b], model.rho[b], 1.0, 1.0][i / n] as f64
        })
        .collect();
    let of_losses = |m: &[f64]| -> Vec<f64> {
        (0..side * side)
            .map(|i| {
                let (a, b) = (i / side, i % side);
                match a < speeds && b < speeds {
                    true => 0.0,
                    false => m[i] * unit[a] * unit[b],
                }
            })
            .collect()
    };
    let (for_q, term_for_q) = match lossy {
        true => (
            apart(&of_losses(&hessian), &of_losses(&products)),
            apart(&of_losses(&scattered), &of_losses(&terms)),
        ),
        false => (0.0, 0.0),
    };
    println!(
        "Hessian between {n} nodes, {label}: the block and the products {whole:.1e} apart, \
         their Born-against-adjoint terms {term:.1e}; where 1/Q takes part {for_q:.1e} and \
         {term_for_q:.1e}; the block's asymmetry {asymmetry:.1e}; Gauss–Newton {:.1e} of the \
         Hessian apart",
        apart(&of_speeds(&gauss_newton), &of_speeds(&hessian))
    );
    // The report's table is of the elastic cases.
    if !label.starts_with("with Q") {
        let (dimensions, _, model) = case(label);
        record().row(
            "hessian-block",
            &[
                ("dimensions", dimensions.into()),
                ("case", model.into()),
                ("nodes", n.into()),
                ("products", whole.into()),
                ("term", term.into()),
                ("asymmetry", asymmetry.into()),
                ("gauss-newton", apart(&gauss_newton, &hessian).into()),
            ],
        );
        record().worst("hessian_block", whole.max(term));
    } else {
        record().worst("hessian_block_with_q", whole.max(term));
        record().worst("hessian_block_for_q", for_q.max(term_for_q));
    }
    assert!(whole < 2e-6, "{label}: {whole}");
    assert!(term < 2e-6, "{label}: {term}");
    assert!(for_q < 2e-6, "{label}: {for_q}");
    assert!(term_for_q < 2e-6, "{label}: {term_for_q}");
    assert!(asymmetry < 2e-6, "{label}: {asymmetry}");
    assert_eq!(block.jacobian.len(), side);
}

/// A small inversion: two shots of a vertical and a horizontal force, recorded on the free
/// surface, of a model with a faster sphere, inverted for vp and vs from a homogeneous start,
/// with the top 60 m (the sources and the receivers) held fixed and the gradient
/// preconditioned by the illumination. L-BFGS must lower the misfit and bring the sphere's vs
/// closer; vp, whose wavelength (200 m) is twice the sphere, the S-dominated data hardly see.
#[test]
fn an_inversion_finds_a_sphere() {
    use vibe_rations::config::Config;
    use vibe_rations::inversion::{Compute, Inversion, Observed};
    use vibe_rations::model::Model;
    use vibe_rations::simulation::Simulation;

    let model = |sphere: &str| {
        format!(
            r#"
            [grid]
            points = [36, 32, 26]
            spacing = 10.0
            [time]
            duration = 0.3
            dt = 4.5e-4
            [boundary]
            pml_width = 8
            pml_vp_max = 3000.0
            [[model.layer]]
            top = 0.0
            vp = 2400.0
            vs = 1300.0
            rho = 2100.0
            {sphere}
            [[source]]
            position = [110.0, 160.0, 30.0]
            force = [0.0, 0.0, 1e9]
            wavelet = {{ kind = "ricker", frequency = 12.0 }}
            [[source]]
            position = [240.0, 150.0, 30.0]
            force = [1e9, 0.0, 0.0]
            wavelet = {{ kind = "ricker", frequency = 12.0 }}
            [receivers]
            components = ["vx", "vy", "vz"]
            [[receivers.line]]
            from = [90.0, 120.0, 0.0]
            to = [260.0, 120.0, 0.0]
            count = 18
            [[receivers.line]]
            from = [90.0, 190.0, 0.0]
            to = [260.0, 190.0, 0.0]
            count = 18
            [[receivers.line]]
            from = [180.0, 90.0, 0.0]
            to = [180.0, 220.0, 0.0]
            count = 14
            [inversion]
            observed = "unused"
            iterations = 3
            fixed_above = 60.0
            "#
        )
    };
    let sphere = "[[model.sphere]]\ncenter = [175.0, 155.0, 115.0]\nradius = 40.0\n\
                  vp = 2700.0\nvs = 1500.0\nrho = 2100.0";
    let base = std::path::Path::new(".");
    let truth = Config::from_toml(&model(sphere)).unwrap();
    let observed: Vec<Observed> = (0..truth.sources.len())
        .map(|s| {
            let mut sim = Simulation::new(&truth.shot(s).unwrap(), base).unwrap();
            sim.run(None, false).unwrap();
            sim.receivers.traces.into()
        })
        .collect();
    let true_model =
        Model::from_config(Simulation::grid(&truth).unwrap(), &truth.model, base).unwrap();

    let cfg = Config::from_toml(&model("")).unwrap();
    let settings = cfg.inversion.clone().unwrap();
    let start = Model::from_config(Simulation::grid(&cfg).unwrap(), &cfg.model, base).unwrap();
    let mut inversion =
        Inversion::new(&cfg, start.clone(), observed, &settings, Compute::Cpu).unwrap();
    // The model error inside the sphere, relative to the anomaly.
    let inside: Vec<usize> = (0..true_model.vp.len())
        .filter(|&n| true_model.vp[n] != start.vp[n])
        .collect();
    let error = |m: &Model, values: fn(&Model) -> &Vec<f32>| {
        let num: f64 = inside
            .iter()
            .map(|&n| (values(m)[n] - values(&true_model)[n]).powi(2) as f64)
            .sum();
        let den: f64 = inside
            .iter()
            .map(|&n| (values(&start)[n] - values(&true_model)[n]).powi(2) as f64)
            .sum();
        (num / den).sqrt()
    };
    let first = inversion.misfit();
    println!(
        "inversion: {} unknowns, misfit {first:.4e}",
        inversion.unknowns()
    );
    for _ in 0..settings.iterations.unwrap() {
        let it = inversion
            .iterate()
            .unwrap()
            .expect("a step that lowers the misfit");
        println!(
            "inversion, iteration {}: misfit {:.1}% of the start, step {:.2}, {} trial(s), \
             largest change {:.1}%, sphere vp error {:.1}%, vs error {:.1}%",
            it.iteration,
            100.0 * it.misfit / first,
            it.step,
            it.trials,
            100.0 * it.largest_change,
            100.0 * error(inversion.model(), |m| &m.vp),
            100.0 * error(inversion.model(), |m| &m.vs),
        );
    }
    // Measured with the defaults: 17.9% of the misfit left, vs error 91.9%. Before the merge
    // (cubic receivers, Taylor coefficients, the time error kept): 17.9% and 91.8%
    // (5 iterations: 6.6%, 82.7%).
    let last = inversion.misfit() / first;
    let vs = error(inversion.model(), |m| &m.vs);
    assert!(last < 0.2 && vs < 0.93, "misfit {last}, vs error {vs}");
}

/// A small inversion for the quality factors: a sphere that loses more than the rock around
/// it and is otherwise the same, between three shots on one side (two forces and an
/// explosion) and receivers on the other and above, inverted for Qp and Qs from a start
/// without the sphere. The unknowns are the changes of 1/Qp and 1/Qs at the free nodes;
/// L-BFGS must lower the misfit and bring what the sphere loses closer, and it leaves the
/// speeds alone.
///
/// Measured (2026-12-18): after four iterations 14.8% of the misfit is left and the sphere's
/// 1/Qs is 77.4% from the truth (84.7, 77.8, 78.7% on the way), while its 1/Qp is where it
/// started (99.5%). P's loss is a fourteenth of this misfit (the trial below starts at
/// 6.5e-4 against 9.0e-3): the sphere is a third of a P wavelength across and half an S
/// wavelength, and S spends 1.8 times as long in it losing 1.9 times as much a cycle.
/// Without the explosion: 16.7% of the misfit, 79.7% and 100.2%.
#[test]
fn an_inversion_finds_what_a_sphere_loses() {
    let found = invert_a_sphere_of_its_own_q([30.0, 18.0]);
    let [qp, qs] = found.error;
    assert!(
        found.misfit < 0.2 && qs < 0.82 && qp < 1.02,
        "misfit {}, 1/Qp error {qp}, 1/Qs error {qs}",
        found.misfit
    );
}

/// The same survey with a sphere that loses more through P alone (Qp 30 in rock of 90, Qs
/// the rock's 70): is Qp found where nothing louder hides it, and what does it cost Qs?
///
/// Measured (2026-12-18): four iterations leave 17.0% of the misfit, the sphere's 1/Qp
/// 90.1% from the truth (94.0, 93.3, 92.9% on the way), and 1/Qs there changed by 0.060 of
/// what 1/Qp should have changed by (root mean squares): P's loss is seen, slowly, and
/// little of it is taken for S's.
#[test]
#[ignore = "a trial for the research log, 100 s: Qp alone"]
fn an_inversion_finds_a_sphere_that_loses_through_p_alone() {
    let found = invert_a_sphere_of_its_own_q([30.0, 70.0]);
    let [qp, _] = found.error;
    println!(
        "1/Qs in the sphere changed by {:.3} of 1/Qp's anomaly",
        found.leak
    );
    assert!(
        found.misfit < 0.25 && qp < 0.95 && found.leak < 0.2,
        "misfit {}, 1/Qp error {qp}, 1/Qs changed by {} of 1/Qp's anomaly",
        found.misfit,
        found.leak
    );
}

/// What four iterations for Qp and Qs made of a sphere of its own quality factors.
struct SphereOfItsOwnQ {
    /// The misfit left, as a share of the start's.
    misfit: f64,
    /// 1/Qp's and 1/Qs's distance from the truth over the sphere's nodes, as a share of the
    /// start's (root mean squares); for one the sphere doesn't change, of nothing.
    error: [f64; 2],
    /// 1/Qs's change over those nodes as a share of what 1/Qp's should be.
    leak: f64,
}

/// A sphere with the quality factors `sphere` (Qp, Qs) in rock of Qp 90 and Qs 70, the
/// speeds and density the rock's, inverted for Qp and Qs from the rock alone.
fn invert_a_sphere_of_its_own_q(sphere: [f64; 2]) -> SphereOfItsOwnQ {
    use vibe_rations::config::Config;
    use vibe_rations::inversion::{Compute, Inversion, Observed};
    use vibe_rations::model::Model;
    use vibe_rations::simulation::Simulation;

    let model = |sphere: &str| {
        format!(
            r#"
            [grid]
            points = [36, 32, 26]
            spacing = 10.0
            [time]
            duration = 0.3
            dt = 4.5e-4
            [boundary]
            pml_width = 8
            pml_vp_max = 3000.0
            [[model.layer]]
            top = 0.0
            vp = 2400.0
            vs = 1300.0
            rho = 2100.0
            qp = 90.0
            qs = 70.0
            {sphere}
            [[source]]
            position = [100.0, 150.0, 80.0]
            force = [0.0, 0.0, 1e9]
            wavelet = {{ kind = "ricker", frequency = 12.0 }}
            [[source]]
            position = [100.0, 160.0, 140.0]
            force = [1e9, 0.0, 0.0]
            wavelet = {{ kind = "ricker", frequency = 12.0 }}
            [[source]]
            position = [100.0, 155.0, 110.0]
            explosion = 2e12
            wavelet = {{ kind = "ricker", frequency = 12.0 }}
            [receivers]
            components = ["vx", "vy", "vz"]
            [[receivers.line]]
            from = [250.0, 155.0, 60.0]
            to = [250.0, 155.0, 160.0]
            count = 11
            [[receivers.line]]
            from = [250.0, 110.0, 110.0]
            to = [250.0, 200.0, 110.0]
            count = 10
            [[receivers.line]]
            from = [110.0, 155.0, 0.0]
            to = [250.0, 155.0, 0.0]
            count = 15
            [inversion]
            observed = "unused"
            parameters = ["qp", "qs"]
            iterations = 4
            qp_range = [10.0, inf]
            qs_range = [8.0, inf]
            "#
        )
    };
    let [qp, qs] = sphere;
    let sphere = format!(
        "[[model.sphere]]\ncenter = [175.0, 155.0, 110.0]\nradius = 40.0\n\
         vp = 2400.0\nvs = 1300.0\nrho = 2100.0\nqp = {qp:?}\nqs = {qs:?}"
    );
    let base = std::path::Path::new(".");
    let truth = Config::from_toml(&model(&sphere)).unwrap();
    let observed: Vec<Observed> = (0..truth.sources.len())
        .map(|s| {
            let mut sim = Simulation::new(&truth.shot(s).unwrap(), base).unwrap();
            sim.run(None, false).unwrap();
            sim.receivers.traces.into()
        })
        .collect();
    let true_model =
        Model::from_config(Simulation::grid(&truth).unwrap(), &truth.model, base).unwrap();

    let cfg = Config::from_toml(&model("")).unwrap();
    let settings = cfg.inversion.clone().unwrap();
    let start = Model::from_config(Simulation::grid(&cfg).unwrap(), &cfg.model, base).unwrap();
    let mut inversion =
        Inversion::new(&cfg, start.clone(), observed, &settings, Compute::Cpu).unwrap();
    let losses = |m: &Model| m.loss.clone().expect("a model that attenuates");
    let (lost, at_first) = (losses(&true_model), losses(&start));
    let inside: Vec<usize> = (0..lost.s.len())
        .filter(|&n| lost.s[n] != at_first.s[n] || lost.p[n] != at_first.p[n])
        .collect();
    assert!(inside.len() > 200, "{}", inside.len());
    // A root mean square over the sphere's nodes of the difference of two arrays.
    let apart = |a: &[f32], b: &[f32]| -> f64 {
        let sum: f64 = inside.iter().map(|&n| ((a[n] - b[n]) as f64).powi(2)).sum();
        (sum / inside.len() as f64).sqrt()
    };
    // The error of each 1/Q inside the sphere, relative to its anomaly.
    let error = |m: &Model| {
        let now = losses(m);
        [
            (&now.p, &lost.p, &at_first.p),
            (&now.s, &lost.s, &at_first.s),
        ]
        .map(|(now, lost, first)| apart(now, lost) / apart(first, lost).max(1e-30))
    };
    let first = inversion.misfit();
    println!(
        "inversion for Q: {} unknowns, misfit {first:.4e}",
        inversion.unknowns()
    );
    for _ in 0..settings.iterations.unwrap() {
        let it = inversion
            .iterate()
            .unwrap()
            .expect("a step that lowers the misfit");
        let [qp, qs] = error(inversion.model());
        println!(
            "inversion for Q, iteration {}: misfit {:.1}% of the start, step {:.2}, {} \
             trial(s), largest change of 1/Q {:.4}, sphere 1/Qp error {:.1}%, 1/Qs error {:.1}%",
            it.iteration,
            100.0 * it.misfit / first,
            it.step,
            it.trials,
            it.largest_change,
            100.0 * qp,
            100.0 * qs,
        );
    }
    let model = inversion.model();
    model.validate().unwrap();
    assert_eq!(
        (&model.vp, &model.vs, &model.rho),
        (&start.vp, &start.vs, &start.rho)
    );
    let now = losses(model);
    SphereOfItsOwnQ {
        misfit: inversion.misfit() / first,
        error: error(model),
        leak: apart(&now.s, &at_first.s) / apart(&lost.p, &at_first.p).max(1e-30),
    }
}

/// The inversion's gradient, with respect to its own unknowns (relative changes of vs, ρ and
/// vp, listed in that order, summed over two shots that record velocity and pressure), is the
/// derivative of its misfit, checked down the gradient by extrapolated central differences.
///
/// Measured with the defaults (optimised coefficients, time error removed, band-limited
/// layers): 4.9e-6 at h = 1e-2, between round-off in the single-precision traces at smaller
/// steps (5.7e-7 at 5e-3, 1.4e-5 at 2.5e-3, scattering rather than shrinking) and the
/// extrapolation's h⁴ error at larger ones (7.5e-5 at 2e-2). Node-sampled (until 2026-11-22):
/// 4.0e-6 at 1e-2; 1.4e-5 at 8e-3, 5.1e-5 at 4e-3, 2.7e-5 at 2e-3; 2.5e-5 at 1.6e-2. Before the merge with
/// stencil-long receiver interpolation (cubic receivers, Taylor coefficients, time error
/// kept): 1.1e-5 at 4e-3, with the surface line reaching x = 70 and 220 m; with eight-point
/// interpolation its end receivers read the side layers' damped values and the check gave
/// 3.1e-5, so the line now keeps clear of them. Along a random direction the predicted change
/// cancelled to 4e-4 of this one and round-off held the check at 1e-2.
#[test]
fn the_inversion_gradient_matches_finite_differences() {
    let e = inversion_gradient_check("inversion gradient", "", 1e-2);
    assert!(e < 3e-5, "{e}");
}

/// The same in a model that attenuates, Qp and Qs of their own in each layer and the sphere,
/// held while vs, ρ and vp change: the inversion's gradient is still the derivative of its
/// misfit, each shot stepping the same medium and replaying checkpoints.
///
/// Measured: 1.1e-5 at h = 1e-2 (8.5e-6 at 5e-3, 7.7e-5 at 2e-2, the extrapolation's h⁴
/// error as without Q).
#[test]
fn the_inversion_gradient_matches_finite_differences_in_a_medium_that_attenuates() {
    let quality = [[90.0, 45.0], [140.0, 70.0], [60.0, 30.0]];
    let e = inversion_gradient_check_with("inversion gradient with Q", "", 1e-2, false, &quality);
    assert!(e < 3e-5, "{e}");
}

/// The same with the quality factors as unknowns: the inversion's gradient with respect to
/// the change of 1/Qp and 1/Qs at every free node, alone and beside the relative changes of
/// vs, ρ and vp, is the derivative of its misfit. P and S waves lose about alike here, so
/// that a step keeps the bulk modulus's own 1/Q clear of zero, where the scheme holds it
/// (a kink no difference should straddle), and the steps are smaller than the speeds':
/// a change of 1/Q of 4e-3 is a quarter of the smallest the model has.
///
/// Measured (2026-12-18, extrapolated from h = 4e-3 and 2e-3): 3.0e-5 for the quality
/// factors alone (the plain differences 6.4e-5 and 3.8e-5 off) and 1.9e-5 beside the speeds
/// (4.2e-3 and 1.1e-3: the speeds' h²); recorded as `inversion_gradient_for_q`.
#[test]
fn the_inversion_gradient_matches_finite_differences_for_the_quality_factors() {
    let quality = [[40.0, 40.0], [60.0, 50.0], [30.0, 25.0]];
    for (label, parameters) in [
        ("inversion gradient for Q", r#"parameters = ["qp", "qs"]"#),
        (
            "inversion gradient for Q and the speeds",
            r#"parameters = ["vs", "qs", "rho", "qp", "vp"]"#,
        ),
    ] {
        let e = inversion_gradient_check_with(label, parameters, 4e-3, false, &quality);
        assert!(e < 1e-4, "{label}: {e}");
    }
}

/// The other misfits' gradients, through the same inversion and check: the L2 misfit of
/// low-pass filtered traces (a frequency-continuation stage), the cross-correlation time shifts
/// of filtered traces, and the time–frequency phase misfit.
///
/// Measured (extrapolated, at the step given), with band-limited layers: filtered L2 2.4e-6
/// (h = 1e-2; 1.9e-4 at 2e-2, 2.3e-5 at 5e-3, 6.2e-5 at 2.5e-3: h⁴ above, round-off below);
/// phase 6.3e-7 (h = 1e-2); time shifts 1.2e-4 (h = 1e-3). Node-sampled (until 2026-11-22):
/// 4.4e-7, 4.2e-6 and 1.3e-4. The time shifts are checked at a smaller step and against a looser bound: each
/// trace's shift is only piecewise smooth, its derivative jumping where the correlation's peak
/// moves to the next lag, and steps from 2e-3 up cross such jumps (8.5e-4 at 2e-3, 2.0e-3 at
/// 3e-3); below that the check sits on a floor of round-off in the shifts of single-precision
/// traces, 1.3e-4 to 2.2e-4 for h from 2.5e-4 to 1e-3 without a trend. A wrong derivative
/// would be off by tens of per cent. (Before the filter padded the traces' ends: filtered L2
/// 1.5e-5, filtered time shifts 7.5e-6 at 2e-3, by luck clear of the jumps.)
#[test]
fn the_misfits_gradients_match_finite_differences() {
    for (label, settings, h, tolerance) in [
        (
            "filtered l2",
            "[[inversion.stage]]\nmax_frequency = 10.0\niterations = 1",
            1e-2,
            3e-5,
        ),
        (
            "filtered traveltime",
            "misfit = \"traveltime\"\nmax_shift = 0.05\n\
             [[inversion.stage]]\nmax_frequency = 10.0\niterations = 1",
            1e-3,
            5e-4,
        ),
        ("phase", "misfit = \"phase\"", 1e-2, 3e-5),
    ] {
        let e = inversion_gradient_check(label, settings, h);
        assert!(e < tolerance, "{label}: {e}");
    }
}

/// The misfits meant to be robust against cycle skipping, through the same inversion and
/// check: envelopes, optimal transport along time, and the matching filters of adaptive
/// waveform inversion.
///
/// Measured (extrapolated, 2026-12-13), at steps h of 2e-2, 1e-2, 5e-3, 2.5e-3, 1e-3 and
/// 5e-4: the envelope 9.2e-5, 1.3e-5, 6.1e-6, 2.1e-5, 2.0e-4, 2.2e-4 (the extrapolation's h⁴
/// above 5e-3, round-off below, as for L2); the matching filters 2.0e-1, 3.3e-2, 2.0e-3,
/// 7.5e-5, 6.3e-7, 2.2e-4 (the extrapolation's error falling about as h⁴ down to 1e-3, so
/// the misfit curves far more than L2 does); optimal transport 6.3e-2, 3.8e-2, 8.7e-3, 1.3e-3, 1.5e-3,
/// 1.3e-4. Transport's masses are the traces made positive by a softplus over 2e-3 of the
/// largest observed sample, whose curvature is that small a change of a trace: steps that
/// move the traces by more stride over it. A smooth misfit still, and its derivative is
/// exact (the unit tests in `misfit.rs` check each trace's at h = 1e-4), but this check
/// can only tell a wrong sign or factor from round-off, so its tolerance is loose.
#[test]
fn the_cycle_skipping_misfits_gradients_match_finite_differences() {
    for (label, settings, h, tolerance) in [
        ("envelope", "misfit = \"envelope\"", 5e-3, 3e-5),
        ("wasserstein", "misfit = \"wasserstein\"", 5e-4, 1e-3),
        ("awi", "misfit = \"awi\"\nmax_shift = 0.05", 1e-3, 1e-4),
    ] {
        let e = inversion_gradient_check(label, settings, h);
        assert!(e < tolerance, "{label}: {e}");
    }
}

/// Mutes keep the gradient exact: they weigh observed and synthetic traces alike, before the
/// filter, so the adjoint source goes back through the filter and them in turn. L2 of
/// low-passed traces with the late arrivals down-weighted to a fifth, and the time shifts of
/// one window (which changes what they measure: the predicted change down the gradient is
/// -9.47e-5 against -1.41e-4 without it).
///
/// Measured (extrapolated), with band-limited layers: muted, filtered L2 1.9e-5 (h = 1e-2;
/// 1.3e-4 at 2e-2, 2.5e-5 at 5e-3, 5.3e-5 at 2.5e-3: the extrapolation's h⁴ error above,
/// round-off growing as 1/h below, about equal at 1e-2); windowed time shifts 9.1e-5
/// (h = 1e-3), the shifts' round-off floor. Node-sampled (until 2026-11-22): 8.7e-7, a lucky
/// cancellation within the same band, and 2.6e-5 (1.0e-5 at 2e-3, 1.4e-4 at 5e-4, 3.0e-5 to
/// 9.9e-5 without a window). With the mute after the filter, as first written, the L2 check gave
/// 1.5e-5 at h = 1e-2 and 2.2e-5 to 3.8e-5 at smaller steps; both orders transpose exactly
/// (a unit test), and why the order changed the check's noise was not traced.
#[test]
fn the_mutes_keep_the_gradient_exact() {
    for (label, settings, h, tolerance) in [
        (
            "filtered l2, late arrivals down-weighted",
            "[[inversion.stage]]\nmax_frequency = 10.0\niterations = 1\n\
             [[inversion.mute]]\nkeep = \"before\"\nvelocity = 1300.0\ndelay = 0.15\n\
             taper = 0.03\nweight = 0.2",
            1e-2,
            3e-5,
        ),
        (
            "windowed time shifts",
            "misfit = \"traveltime\"\nmax_shift = 0.05\n\
             [[inversion.mute]]\nkeep = \"after\"\nvelocity = 3000.0\ndelay = 0.06\ntaper = 0.02\n\
             [[inversion.mute]]\nkeep = \"before\"\nvelocity = 1500.0\ndelay = 0.12\ntaper = 0.02",
            1e-3,
            5e-4,
        ),
    ] {
        let e = inversion_gradient_check(label, settings, h);
        assert!(e < tolerance, "{label}: {e}");
    }
}

/// The relative error of the extrapolated central difference of the inversion's misfit down
/// its gradient, at steps `h` and `h`/2, with `settings` added to its [inversion] section.
fn inversion_gradient_check(label: &str, settings: &str, h: f64) -> f64 {
    inversion_gradient_check_in(label, settings, h, false)
}

/// [`inversion_gradient_check`], in 2D if `two_d` ([`planar`]).
fn inversion_gradient_check_in(label: &str, settings: &str, h: f64, two_d: bool) -> f64 {
    inversion_gradient_check_with(label, settings, h, two_d, &[])
}

/// [`inversion_gradient_check_in`] with Qp and Qs for each layer and the sphere, if
/// `quality` gives them ([`lossy`]).
fn inversion_gradient_check_with(
    label: &str,
    settings: &str,
    h: f64,
    two_d: bool,
    quality: &[[f64; 2]],
) -> f64 {
    let (inversion, start) = inversion_survey_with(settings, two_d, quality);
    assert_eq!(start.loss.is_some(), !quality.is_empty(), "{label}");
    let g = inversion.evaluate(&start).unwrap().gradient;
    // Down the gradient, scaled to a largest change of 1: the change it predicts can't cancel
    // between unknowns, as along a random direction, where single-precision round-off in the
    // misfit then swamps it; a gradient with wrong parts still disagrees with the finite
    // difference, which measures g_true · g, not |g|².
    let largest = g.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    let u: Vec<f64> = g.iter().map(|v| -v / largest).collect();
    let predicted: f64 = g.iter().zip(&u).map(|(g, u)| g * u).sum();
    let misfit = |h: f64| {
        let x: Vec<f64> = u.iter().map(|u| h * u).collect();
        inversion.misfit_of(&inversion.model_at(&x)).unwrap()
    };
    let [coarse, fine] = [h, h / 2.0].map(|h| (misfit(h) - misfit(-h)) / (2.0 * h));
    let extrapolated = (4.0 * fine - coarse) / 3.0;
    let e = |fd: f64| (fd - predicted).abs() / predicted.abs();
    println!(
        "{label}: predicted {predicted:.6e}; finite differences off by {:.1e} and {:.1e} \
         (h = {h:.0e}), extrapolated by {:.1e}",
        e(coarse),
        e(fine),
        e(extrapolated)
    );
    // The report's table is of the elastic checks; its section on attenuation quotes these:
    // with the quality factors held, and with them among the unknowns.
    if !quality.is_empty() {
        let key = if settings.contains("\"qs\"") {
            "inversion_gradient_for_q"
        } else {
            "inversion_gradient_with_q"
        };
        record().worst(key, e(extrapolated));
        return e(extrapolated);
    }
    record().row(
        "inversion-gradient",
        &[
            ("dimensions", dimensions(two_d).into()),
            ("case", case(label).2.into()),
            ("step", h.into()),
            ("predicted", predicted.into()),
            ("coarse", e(coarse).into()),
            ("fine", e(fine).into()),
            ("extrapolated", e(extrapolated).into()),
        ],
    );
    e(extrapolated)
}

/// The inversion of [`inversion_gradient_check`], with `settings` added to its `[inversion]`,
/// in 2D if `two_d` ([`planar`]), against data from a sphere slower in vs, and its start.
fn inversion_survey(
    settings: &str,
    two_d: bool,
) -> (
    vibe_rations::inversion::Inversion,
    vibe_rations::model::Model,
) {
    inversion_survey_with(settings, two_d, &[])
}

/// [`inversion_survey`] in a model that attenuates, if `quality` gives Qp and Qs for its two
/// layers and its sphere ([`lossy`]); the true model loses the same.
fn inversion_survey_with(
    settings: &str,
    two_d: bool,
    quality: &[[f64; 2]],
) -> (
    vibe_rations::inversion::Inversion,
    vibe_rations::model::Model,
) {
    use vibe_rations::config::Config;
    use vibe_rations::inversion::{Compute, Inversion, Observed};
    use vibe_rations::model::Model;
    use vibe_rations::simulation::Simulation;

    // vs, ρ and vp, unless the settings name their own.
    let parameters = if settings.contains("parameters") {
        ""
    } else {
        "parameters = [\"vs\", \"rho\", \"vp\"]"
    };
    let model = |sphere_vs: f64| {
        let text = format!(
            r#"
            [grid]
            points = [30, 28, 24]
            spacing = 10.0
            [time]
            duration = 0.25
            dt = 5e-4
            [boundary]
            pml_width = 6
            pml_vp_max = 3000.0
            [output]
            record_every = 2
            [[model.layer]]
            top = 0.0
            vp = 2200.0
            vs = 1200.0
            rho = 2000.0
            [[model.layer]]
            top = 120.0
            vp = 2600.0
            vs = 1450.0
            rho = 2200.0
            [[model.sphere]]
            center = [150.0, 140.0, 80.0]
            radius = 30.0
            vp = 2300.0
            vs = {sphere_vs}
            rho = 2050.0
            [[source]]
            position = [90.0, 140.0, 40.0]
            force = [0.0, 3e8, 1e9]
            wavelet = {{ kind = "ricker", frequency = 14.0 }}
            [[source]]
            position = [210.0, 120.0, 50.0]
            explosion = 1e12
            wavelet = {{ kind = "ricker", frequency = 14.0 }}
            [receivers]
            components = ["vx", "vz", "p"]
            # The nodes a line of 6 from 100 to 190 m snapped to before positions were
            # exact: exactly, one trace's time shift changes lag at the start (2026-11-22).
            [[receivers.point]]
            position = [100.0, 140.0, 0.0]
            [[receivers.point]]
            position = [120.0, 140.0, 0.0]
            [[receivers.point]]
            position = [140.0, 140.0, 0.0]
            [[receivers.point]]
            position = [150.0, 140.0, 0.0]
            [[receivers.point]]
            position = [170.0, 140.0, 0.0]
            [[receivers.point]]
            position = [190.0, 140.0, 0.0]
            [[receivers.point]]
            position = [150.0, 100.0, 120.0]
            [inversion]
            observed = "unused"
            {parameters}
            {settings}
            "#
        );
        let text = if two_d { planar(&text) } else { text };
        if quality.is_empty() {
            text
        } else {
            lossy(&text, quality, "")
        }
    };
    let base = std::path::Path::new(".");
    let truth = Config::from_toml(&model(1050.0)).unwrap();
    let observed: Vec<Observed> = (0..truth.sources.len())
        .map(|s| {
            let mut sim = Simulation::new(&truth.shot(s).unwrap(), base).unwrap();
            sim.run(None, false).unwrap();
            sim.receivers.traces.into()
        })
        .collect();
    let cfg = Config::from_toml(&model(1200.0)).unwrap();
    for s in 0..cfg.sources.len() {
        let shot = Simulation::new(&cfg.shot(s).unwrap(), base).unwrap();
        assert_eq!(shot.receivers_next_to_layers(), 0, "shot {s}");
    }
    let settings = cfg.inversion.clone().unwrap();
    let start = Model::from_config(Simulation::grid(&cfg).unwrap(), &cfg.model, base).unwrap();
    let inversion = Inversion::new(&cfg, start.clone(), observed, &settings, Compute::Cpu).unwrap();
    (inversion, start)
}

// 2D: a grid one node across y (plane strain). The solver computes there exactly what its 3D
// scheme computes for fields the same at every y (`solver::tests`, bit for bit), so these
// check what the 3D tests can't: the line sources' closed forms, and that the adjoint,
// gradient, Born run and Hessian, which share the 3D code, hold on a 2D grid.

/// The line sources' closed forms (`common::line`) against the point sources' (`common`)
/// summed along the line: two derivations that share only the medium. Measured, the largest
/// difference over a trace relative to its peak: the explosion's pressure 6e-15 (summed along
/// the line it is the same integral, so this checks the constants), its radial velocity 4e-9,
/// the line force's velocities 1–4e-8.
#[test]
fn the_line_sources_closed_forms_sum_the_point_sources() {
    use common::line::{along_line, line_explosion, line_force_velocity};
    use std::f64::consts::PI;

    let w = Wavelet::Ricker { f0: 10.0, t0: 0.15 };
    let k = RHO * (VP * VP - 4.0 / 3.0 * VS * VS);
    let worst = |a: &[f64], b: &[f64]| {
        let peak = b.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        let diff = a
            .iter()
            .zip(b)
            .fold(0.0f64, |m, (a, b)| m.max((a - b).abs()));
        diff / peak
    };
    let times: Vec<f64> = (0..16).map(|m| 0.05 + 0.02 * m as f64).collect();
    for r in [150.0, 300.0] {
        let (mut p2, mut v2, mut p3, mut v3) = (vec![], vec![], vec![], vec![]);
        for &t in &times {
            let (p, v) = line_explosion(&w, 1.0, r, t);
            p2.push(p);
            v2.push(v);
            // p = K m0 w'(t - R/α) / (4πρα⁴R) from a point explosion; its radial velocity
            // projected onto the plane.
            p3.push(along_line(VP, r, t, |y| {
                let d = r.hypot(y);
                k / (4.0 * PI * RHO * VP.powi(4) * d) * w.derivative(t - d / VP)
            }));
            v3.push(along_line(VP, r, t, |y| {
                let d = r.hypot(y);
                explosion_velocity(&w, 1.0, d, t) * r / d
            }));
        }
        let (ep, ev) = (worst(&p2, &p3), worst(&v2, &v3));
        println!("line explosion at {r} m: pressure {ep:.1e}, velocity {ev:.1e}");
        assert!(ep < 1e-5 && ev < 1e-5, "{ep} {ev}");
    }
    for d in [[200.0f64, 0.0], [0.0, 200.0], [140.0, -140.0]] {
        let r = d[0].hypot(d[1]);
        let (mut two, mut three) = (vec![[0.0; 2]; 0], vec![[0.0; 2]; 0]);
        for &t in &times {
            two.push(line_force_velocity(&w, 1.0, 0, d, t));
            let v =
                |c: usize| along_line(VP, r, t, |y| force_velocity(&w, 1.0, [d[0], y, d[1]], t)[c]);
            three.push([v(0), v(2)]);
        }
        for c in 0..2 {
            let a: Vec<f64> = two.iter().map(|v| v[c]).collect();
            let b: Vec<f64> = three.iter().map(|v| v[c]).collect();
            if b.iter().all(|v| v.abs() < 1e-30) {
                assert!(a.iter().all(|v| v.abs() < 1e-30));
                continue;
            }
            let e = worst(&a, &b);
            println!(
                "line force along x, offset {d:?}, v{}: {e:.1e}",
                ["x", "z"][c]
            );
            assert!(e < 1e-5, "{d:?} {c}: {e}");
        }
    }
}

/// A line explosion in a full space, 2D, against its closed form: pressure (read from the
/// stresses at whole steps) and the radial velocity. Sixteen points per shortest P wavelength
/// at 2.5 f₀ and 8 per S, as in the 3D explosion test. Measured: 0.003–0.006% for velocity,
/// 0.002–0.005% for pressure, from 100 to 250 m.
///
/// In 2D a wave's tail never ends, and the time-dispersion transform's un-warp spreads a
/// trace's cut-off end across the whole trace, so the run goes on twice as long as the
/// window compared (0.6 s, the first 0.3 s compared). Cut at 0.3 s the misfits were 0.004–0.014%
/// and 0.005–0.018%, growing with distance.
#[test]
fn a_line_explosion_matches_the_closed_form() {
    use common::line::line_explosion;

    let source = [800.0, 0.0, 800.0];
    let receivers = [
        [950.0, 0.0, 800.0],
        [800.0, 0.0, 1050.0],
        [900.0, 0.0, 900.0],
        [800.0, 0.0, 700.0],
    ];
    let points: String = receivers
        .iter()
        .map(|p| format!("[[receivers.point]]\nposition = {p:?}\n"))
        .collect();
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
            {points}
            "#
        ),
    ));
    let w = Wavelet::Ricker { f0: 15.0, t0: 0.1 };
    let times: Vec<f64> = sim
        .sample_times()
        .into_iter()
        .filter(|&t| t <= 0.3)
        .collect();
    let dt = sim.solver.dt();
    for (r, &p) in receivers.iter().enumerate() {
        let d = sub(p, source);
        let dist = norm(d);
        let [vx, vz, pressure] = [Component::Vx, Component::Vz, Component::P]
            .map(|c| trace(&sim, c, r)[..times.len()].to_vec());
        let radial: Vec<f64> = (0..times.len())
            .map(|m| (vx[m] * d[0] + vz[m] * d[2]) / dist)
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
        let (ev, ep) = (misfit(&radial, &exact_v), misfit(&pressure, &exact_p));
        println!(
            "line explosion, 2D, r = {dist:.1} m: velocity misfit {:.3}%, pressure {:.3}%",
            100.0 * ev,
            100.0 * ep
        );
        assert!(ev < 2e-4 && ep < 2e-4, "misfits {ev}, {ep} at {p:?}");
    }
}

/// Line forces along x and along z in a full space, 2D, against the closed form, along,
/// across and diagonal to the force, as the 3D point force test does. Measured: 0.0002–0.0005%.
///
/// As in [`a_line_explosion_matches_the_closed_form`], the run goes on twice as long as the
/// window compared (0.8 s, the first 0.4 s compared): with the record cut at 0.4 s the
/// misfits were 0.014–0.072% (0.023% at 200 m along the force, with the samples past 0.4 s
/// dropped; 0.037% with them), the same with Taylor's coefficients, and 0.045–0.124% at
/// C = 0.3 without the transform, whose own time error that is.
#[test]
fn a_line_force_matches_the_closed_form() {
    use common::line::line_force_velocity;

    let source = [800.0, 0.0, 800.0];
    let offsets = [[200.0, 0.0], [0.0, 200.0], [140.0, 140.0], [-100.0, 170.0]];
    let points: String = offsets
        .iter()
        .map(|d| {
            let p = [source[0] + d[0], 0.0, source[2] + d[1]];
            format!("[[receivers.point]]\nposition = {p:?}\n")
        })
        .collect();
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
                {points}
                "#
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
                let e = misfit(&trace(&sim, c, r)[..times.len()], &want);
                println!(
                    "line force along {}, 2D, {} at offset {d:?}: misfit {:.4}%",
                    ["x", "z"][along],
                    c.name(),
                    100.0 * e
                );
                assert!(e < 2e-4, "force along {along}, {} at {d:?}: {e}", c.name());
            }
        }
    }
}

/// [`swapping_source_and_receiver_gives_the_same_trace`] in 2D: forces along x and z to vx
/// and vz (P-SV), and along y to vy (SH). Measured: at most 4.5e-7 of the peak at order 4 and
/// 5.3e-7 at order 8, as in 3D.
#[test]
fn swapping_source_and_receiver_gives_the_same_trace_in_2d() {
    for order in [4, 8] {
        reciprocity_in(order, false, true);
    }
}

/// [`the_adjoint_run_is_the_transpose_of_the_forward_run`] in 2D, on and between nodes, the
/// force along y too, so that the SH fields carry a share. Measured: 5.3e-9 to 6.6e-8 on the
/// nodes, 8.1e-9 and 2.3e-8 between them.
#[test]
fn the_adjoint_run_is_the_transpose_of_the_forward_run_in_2d() {
    for order in [4, 8] {
        for (walls, free_surface, signal, every) in [
            ("rigid", true, "white", 1),
            ("cpml", true, "band-limited", 2),
            ("cpml", false, "white", 1),
        ] {
            let e = dot_product_in(
                order,
                walls,
                free_surface,
                signal,
                every,
                [0.0; 3],
                false,
                true,
            );
            assert!(e < 1.5e-7, "2D, order {order}, {walls}, {signal}: {e}");
        }
    }
    for (walls, signal, every) in [("rigid", "white", 1), ("cpml", "band-limited", 2)] {
        let e = dot_product_in(8, walls, true, signal, every, [3.7, 0.0, 4.1], false, true);
        assert!(e < 1.5e-7, "2D, between nodes, {walls}, {signal}: {e}");
    }
}

/// [`the_gradient_matches_finite_differences`] and its walls-and-water and rebuilt variants
/// in 2D: the same models cut along y = 0, so the sphere becomes a disc, the receiver line
/// and every source lie in the plane, and the walls-and-water force along y drives SH.
///
/// Measured, extrapolated, down the gradient: order 8 vp 1.8e-6, vs 3.5e-5, ρ 3.2e-7 (rebuilt
/// 1.8e-6, 3.5e-5, 3.0e-7); walls and water vp 4.5e-6, vs 1.1e-7, ρ 2.0e-6, which were
/// 2.8e-6, 2.4e-6, 5.8e-6 before the set-up took its maths from `libm` (`src/maths.rs`) and
/// moved its last bits.
#[test]
fn the_gradient_matches_finite_differences_in_2d() {
    gradient_check(
        "2D, order 8",
        8,
        &|sphere| planar(&gradient_model(8, sphere)),
        Strategy::default(),
    );
    gradient_check(
        "2D, walls and water",
        0,
        &|sphere| planar(&walls_and_water(sphere)),
        Strategy::default(),
    );
    gradient_check(
        "2D, rebuilt, order 8",
        8,
        &|sphere| planar(&gradient_model(8, sphere)),
        Strategy::Reconstruct { segment: None },
    );
}

/// [`the_rebuilt_wavefield_follows_the_run`] in 2D: the band around the layers has no part
/// across y. Measured: 1.0e-6 with a free surface and 3.8e-7 with layers all round (233
/// steps), 3.5e-7 for walls and water (183).
#[test]
fn the_rebuilt_wavefield_follows_the_run_in_2d() {
    let model = planar(&gradient_model(8, [2300.0, 1150.0, 2050.0]));
    for (label, text) in [
        ("free surface", model.clone()),
        (
            "layers all round",
            model.replace("pml_width = 8", "pml_width = 8\nfree_surface = false"),
        ),
        (
            "walls and water",
            planar(&walls_and_water([2300.0, 1150.0, 2050.0])),
        ),
    ] {
        let drift = rebuild_drift(setup(&text), 10);
        let worst = drift.iter().fold(0.0f64, |m, &(_, e, _)| m.max(e));
        println!(
            "rebuilt wavefield, 2D, {label}: {} steps, at most {worst:.1e}",
            setup(&text).steps
        );
        let name = if label == "walls and water" {
            label.to_string()
        } else {
            format!("order 8; {label}")
        };
        record_drift(2, &name, &text, worst);
        assert!(worst < 5e-6, "2D, {label}: {worst}");
    }
}

/// [`the_born_run_is_the_derivative_and_the_gradient_its_transpose`] in 2D. Measured (vp, vs,
/// ρ): order 8 2.9e-5, 7.9e-6, 6.1e-5, the transposes 2.1e-8, 4.6e-8, 2.2e-8; walls and water
/// 1.3e-5, 1.3e-5, 9.8e-5, and 2.4e-9, 1.9e-8, 1.7e-7. Those were 1.5e-5, 1.9e-5, 8.1e-5,
/// and 3.4e-8, 2.6e-8, 9.9e-8 before the set-up took its maths from `libm` (`src/maths.rs`)
/// and moved its last bits.
#[test]
fn the_born_run_is_the_derivative_and_the_gradient_its_transpose_in_2d() {
    born_check("2D, order 8", 8, &|sphere| {
        planar(&gradient_model(8, sphere))
    });
    born_check("2D, walls and water", 0, &|sphere| {
        planar(&walls_and_water(sphere))
    });
}

/// [`the_hessian_product_is_the_gradients_derivative`] in 2D. Measured (vp, vs, ρ): order 8
/// 1.8e-5, 3.4e-6, 1.6e-5, with the Gauss–Newton product 1.0e-1, 4.0e-2, 4.5e-2 apart; walls
/// and water 4.1e-6, 5.5e-6, 3.8e-5, and 2.1e-2, 3.4e-2, 4.6e-2 apart. Walls and water were
/// 3.3e-6, 4.6e-6, 3.5e-5 before the set-up took its maths from `libm` (`src/maths.rs`) and
/// moved its last bits.
#[test]
fn the_hessian_product_is_the_gradients_derivative_in_2d() {
    hessian_check("2D, order 8", 8, &|sphere| {
        planar(&gradient_model(8, sphere))
    });
    hessian_check("2D, walls and water", 0, &|sphere| {
        planar(&walls_and_water(sphere))
    });
}

/// [`the_inversion_gradient_matches_finite_differences`] in 2D: the inversion's own unknowns,
/// shots, balancing and preconditioning on a 2D grid, the sphere a disc. Measured: 1.7e-6.
#[test]
fn the_inversion_gradient_matches_finite_differences_in_2d() {
    let e = inversion_gradient_check_in("inversion gradient, 2D", "", 1e-2, true);
    assert!(e < 3e-5, "{e}");
}

/// The inversion's Hessian products in 2D, as the poster's study takes them, from the
/// inversion check's start, whose data misfit: the Gauss–Newton and the full products are
/// both symmetric, u·Hv = v·Hu for random positive u and v, and the full one differs from the
/// Gauss–Newton one by its second-order terms. Checkpoints replayed, so the products are exact.
/// Measured: asymmetry 6.1e-9 (Gauss–Newton) and 3.0e-8 (full), the two 1.2e-1 apart.
#[test]
fn the_inversions_hessian_products_are_symmetric_in_2d() {
    let (inversion, start) = inversion_survey("reconstruct = false", true);
    let n = inversion.unknowns();
    let (u, v) = (noise(n, 21), noise(n, 22));
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let norm = |a: &[f64]| dot(a, a).sqrt();
    let mut products = Vec::new();
    for (name, full) in [("Gauss–Newton", false), ("full", true)] {
        let product = |x: &[f64]| {
            if full {
                inversion.hessian_product(&start, x).unwrap()
            } else {
                inversion.gauss_newton_product(&start, x).unwrap()
            }
        };
        let (hu, hv) = (product(&u), product(&v));
        let (a, b) = (dot(&u, &hv), dot(&v, &hu));
        let asymmetry = (a - b).abs() / (dot(&u, &hu).abs() * dot(&v, &hv).abs()).sqrt();
        println!("{name} products, 2D: u·Hv {a:.6e}, v·Hu {b:.6e}, asymmetry {asymmetry:.1e}");
        record().row(
            "hessian-symmetry",
            &[
                ("product", if full { "full" } else { "Gauss-Newton" }.into()),
                ("asymmetry", asymmetry.into()),
            ],
        );
        assert!(asymmetry < 1e-5, "{name}: {asymmetry}");
        products.push(hu);
    }
    let d: Vec<f64> = products[0]
        .iter()
        .zip(&products[1])
        .map(|(a, b)| a - b)
        .collect();
    let apart = norm(&d) / norm(&products[1]);
    println!("full against Gauss–Newton, 2D: {apart:.1e}");
    record().value("hessian_full_against_gauss_newton", apart);
    assert!(apart > 1e-3, "{apart}");
}

/// Many Hessian products side by side, each on one thread, against one after another on every
/// thread, on the poster's 2D grid (101 × 101 nodes at 10 m, 1000 steps of 1 ms, layers all
/// round, an explosion recorded as pressure 130 m down, a disc 200 m across in the data) and
/// on one twice as fine: the same products bit for bit, and the time each way. A study
/// (ignored): `cargo test --release --test physics hessian_products_side_by_side_in_2d --
/// --ignored --nocapture`.
///
/// Measured on the cloud container's 4 cores: a forward run 0.34 s on one thread (30
/// Mcells/s) and 0.28 s on four (36); a product 4.4 s on one thread and 5.0 s on four, so eight
/// products took 8.7 s four at a time and 39.8 s one after another (4.6 times the throughput).
/// At 201 × 201 and 5 m: 44 and 70 Mcells/s, eight products in 26.5 s against 73.3 s (2.8).
#[test]
#[ignore]
fn hessian_products_side_by_side_in_2d() {
    use std::time::Instant;
    use vibe_rations::config::Config;
    use vibe_rations::inversion::{Compute, Inversion, Observed};
    use vibe_rations::model::Model;
    use vibe_rations::simulation::Simulation;

    let poster = |disc: f64, n: usize, h: f64| {
        let w = (n - 1) as f64 * h;
        format!(
            r#"
            [grid]
            points = [{n}, 1, {n}]
            spacing = {h}
            [time]
            duration = 1.0
            dt = 1e-3
            [boundary]
            pml_width = 10
            free_surface = false
            pml_vp_max = 1600.0
            [[model.layer]]
            top = 0.0
            vp = 1500.0
            vs = 1000.0
            rho = 1000.0
            [[model.sphere]]
            center = [{c}, 0.0, {c}]
            radius = 200.0
            vp = {vp}
            vs = {vs}
            rho = {rho}
            [[source]]
            position = [{c}, 0.0, 130.0]
            explosion = 1e6
            wavelet = {{ kind = "ricker", frequency = 10.0, delay = 0.15 }}
            [receivers]
            components = ["p"]
            [[receivers.line]]
            from = [150.0, 0.0, 130.0]
            to = [{to}, 0.0, 130.0]
            count = {count}
            [inversion]
            observed = "unused"
            parameters = ["vp", "vs", "rho"]
            reconstruct = false
            "#,
            c = w / 2.0,
            vp = 1500.0 + disc,
            vs = 1000.0 + disc,
            rho = 1000.0 + disc,
            to = w - 150.0,
            count = ((w - 300.0) / h).round() as usize + 1,
        )
    };
    let base = std::path::Path::new(".");
    let threads = rayon::current_num_threads();
    for (n, h) in [(101, 10.0), (201, 5.0)] {
        let cfg = Config::from_toml(&poster(0.0, n, h)).unwrap();
        for t in [1, threads] {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(t)
                .build()
                .unwrap();
            pool.install(|| {
                let mut sim = Simulation::new(&cfg, base).unwrap();
                let clock = Instant::now();
                sim.run(None, false).unwrap();
                let s = clock.elapsed().as_secs_f64();
                let cells = (n * n * sim.steps) as f64;
                println!(
                    "{n} × {n} at {h} m, {t} thread(s): {} steps in {s:.3} s, {:.1} Mcells/s",
                    sim.steps,
                    cells / s / 1e6
                );
            });
        }
        let truth = Config::from_toml(&poster(100.0, n, h)).unwrap();
        let observed: Vec<Observed> = vec![{
            let mut sim = Simulation::new(&truth, base).unwrap();
            sim.run(None, false).unwrap();
            sim.receivers.traces.into()
        }];
        let settings = cfg.inversion.clone().unwrap();
        let start = Model::from_config(Simulation::grid(&cfg).unwrap(), &cfg.model, base).unwrap();
        let inversion =
            Inversion::new(&cfg, start.clone(), observed, &settings, Compute::Cpu).unwrap();
        let m = inversion.unknowns();
        // A unit change at one node, as a Hessian's column takes.
        let column = |k: usize| -> Vec<f64> {
            let mut v = vec![0.0; m];
            v[(k * 7919) % m] = 1.0;
            v
        };
        let products = 2 * threads;
        let clock = Instant::now();
        let one_by_one: Vec<Vec<f64>> = (0..products)
            .map(|k| inversion.hessian_product(&start, &column(k)).unwrap())
            .collect();
        let one_by_one_s = clock.elapsed().as_secs_f64();
        let clock = Instant::now();
        let mut side_by_side: Vec<(usize, Vec<f64>)> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..threads)
                .map(|w| {
                    let (inversion, start, column) = (&inversion, &start, &column);
                    scope.spawn(move || {
                        let pool = rayon::ThreadPoolBuilder::new()
                            .num_threads(1)
                            .build()
                            .unwrap();
                        pool.install(|| {
                            (w..products)
                                .step_by(threads)
                                .map(|k| (k, inversion.hessian_product(start, &column(k)).unwrap()))
                                .collect::<Vec<_>>()
                        })
                    })
                })
                .collect();
            workers
                .into_iter()
                .flat_map(|w| w.join().unwrap())
                .collect()
        });
        let side_by_side_s = clock.elapsed().as_secs_f64();
        side_by_side.sort_by_key(|(k, _)| *k);
        let same = side_by_side
            .iter()
            .zip(&one_by_one)
            .all(|((_, a), b)| a == b);
        println!(
            "{n} × {n}: {products} Hessian products ({m} unknowns), one after another on \
             {threads} threads {one_by_one_s:.2} s, {threads} side by side on one thread each \
             {side_by_side_s:.2} s; the same bit for bit: {same}"
        );
        assert!(same);
    }
}

/// The quality factors of the tests in a full space that attenuates. In the tests' solid Qp
/// may be at most 0.75 (vp/vs)² Qs = 56, where the bulk modulus loses nothing.
const QP: f64 = 50.0;
const QS: f64 = 25.0;

/// [`homogeneous`]'s full space with those quality factors, Q fitted over 0.5–50 Hz and the
/// speeds those at `reference` Hz.
fn attenuating_space(duration: f64, reference: f64, rest: &str) -> String {
    let rest = format!(
        "qp = {QP}\nqs = {QS}\n{rest}\n[attenuation]\nband = [0.5, 50.0]\n\
         reference_frequency = {reference}"
    );
    homogeneous([81, 81, 81], 12, false, duration, &rest)
}

/// The sums over frequency that the tests below compare runs with (`common::attenuating`)
/// give the time-domain closed forms where nothing is lost: the explosion's radial velocity
/// and Stokes's solution for a point force, near field included. No simulation.
#[test]
fn the_sums_over_frequency_give_the_elastic_closed_forms() {
    use vibe_rations::attenuation::Mechanisms;
    let mechanisms = Mechanisms::new(3, [0.5, 50.0], 10.0).unwrap();
    let medium = attenuating::Medium::new(mechanisms, 1e-3, [VP, VS, RHO], [f64::INFINITY; 2]);
    // The wavelet starts late enough to start from nothing (5e-10 of its peak): the sums
    // take it from t = 0 on, as a run does, and the closed forms from for ever.
    let w = Wavelet::Ricker { f0: 10.0, t0: 0.16 };
    let times: Vec<f64> = (0..440).map(|n| (n as f64 + 0.5) * 1e-3).collect();
    let summed = attenuating::synthesise(&w, &times, 70.0, |f| medium.explosion(250.0, f));
    let exact: Vec<f64> = times
        .iter()
        .map(|&t| explosion_velocity(&w, 1.0, 250.0, t))
        .collect();
    let e = misfit(&summed, &exact);
    println!("sums over frequency, explosion: misfit {e:.2e}");
    assert!(e < 1e-8, "{e}");
    for d in [
        [200.0, 0.0, 0.0],
        [0.0, 200.0, 0.0],
        [140.0, 140.0, 0.0],
        [90.0, -120.0, 150.0],
    ] {
        for i in 0..3 {
            let exact: Vec<f64> = times
                .iter()
                .map(|&t| force_velocity(&w, 1.0, d, t)[i])
                .collect();
            if exact.iter().all(|v| v.abs() < 1e-22) {
                continue;
            }
            let summed = attenuating::synthesise(&w, &times, 70.0, |f| medium.force(d, f)[i]);
            let e = misfit(&summed, &exact);
            println!("sums over frequency, force, component {i} at {d:?}: misfit {e:.2e}");
            assert!(e < 1e-6, "{e} at {d:?}");
        }
    }
}

/// An explosion in a full space that attenuates (Qp 50, Qs 25, the speeds those at 15 Hz)
/// against the closed form with the moduli the scheme steps with (`common::attenuating`).
/// Measured: 0.004–0.007%, as without attenuation; the elastic solution is 4.8–10.3% off, and
/// the same medium with its moduli at each trace frequency itself, not the one the scheme
/// steps them at, 0.016–0.032%.
#[test]
fn an_explosion_in_a_space_that_attenuates_matches_its_closed_form() {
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
    let sim = simulate(&attenuating_space(
        0.3,
        15.0,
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
    let medium = attenuating::Medium::of(&sim, [VP, VS, RHO], [QP, QS]);
    let unstepped = medium.exactly_stepped();
    let times = sim.sample_times();
    for (r, &p) in receivers.iter().enumerate() {
        let d = sub(p, source);
        let dist = norm(d);
        let [vx, vy, vz] = [Component::Vx, Component::Vy, Component::Vz].map(|c| trace(&sim, c, r));
        let radial: Vec<f64> = (0..times.len())
            .map(|m| (vx[m] * d[0] + vy[m] * d[1] + vz[m] * d[2]) / dist)
            .collect();
        let sum = |m: &attenuating::Medium| {
            attenuating::synthesise(&w, &times, 100.0, |f| m.explosion(dist, f).scale(1e13))
        };
        let elastic: Vec<f64> = times
            .iter()
            .map(|&t| explosion_velocity(&w, 1e13, dist, t))
            .collect();
        let e = misfit(&radial, &sum(&medium));
        let lost = misfit(&radial, &elastic);
        println!(
            "explosion with Q, r = {dist:.1} m: misfit {:.3}% (from the elastic solution {:.1}%, \
             with the moduli not stepped {:.3}%)",
            100.0 * e,
            100.0 * lost,
            100.0 * misfit(&radial, &sum(&unstepped))
        );
        assert!(e < 2e-4, "misfit {e} at {p:?}");
        assert!(lost > 0.03, "{lost}: nothing attenuates at {p:?}");
    }
}

/// A point force in the same space (the speeds those at 10 Hz) against Stokes's solution
/// with complex speeds, near field included: along the force, across it and in between.
/// Measured: 0.002–0.008%; the elastic solution is 7.9–19.1% off.
#[test]
fn a_point_force_in_a_space_that_attenuates_matches_its_closed_form() {
    let source = [400.0, 400.0, 400.0];
    let receivers = [[200.0, 0.0, 0.0], [0.0, 200.0, 0.0], [140.0, 140.0, 0.0]]
        .map(|d: [f64; 3]| std::array::from_fn::<f64, 3, _>(|a| source[a] + d[a]));
    let points: String = receivers
        .iter()
        .map(|p| format!("[[receivers.point]]\nposition = {p:?}\n"))
        .collect();
    let sim = simulate(&attenuating_space(
        0.4,
        10.0,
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
    let medium = attenuating::Medium::of(&sim, [VP, VS, RHO], [QP, QS]);
    let times = sim.sample_times();
    for (r, &p) in receivers.iter().enumerate() {
        let d = sub(p, source);
        for (i, c) in [Component::Vx, Component::Vy].into_iter().enumerate() {
            let elastic: Vec<f64> = times
                .iter()
                .map(|&t| force_velocity(&w, 1e9, d, t)[i])
                .collect();
            if elastic.iter().all(|v| v.abs() < 1e-12) {
                continue;
            }
            let exact =
                attenuating::synthesise(&w, &times, 70.0, |f| medium.force(d, f)[i].scale(1e9));
            let recorded = trace(&sim, c, r);
            let e = misfit(&recorded, &exact);
            let lost = misfit(&recorded, &elastic);
            println!(
                "force with Q, {} at offset {d:?}: misfit {:.3}% (from the elastic solution \
                 {:.1}%)",
                c.name(),
                100.0 * e,
                100.0 * lost
            );
            assert!(e < 2e-4, "misfit {e} in {} at {d:?}", c.name());
            assert!(lost > 0.03, "{lost}: nothing attenuates");
        }
    }
}

/// Plane P and S waves crossing 400 m of a medium with Qp 60 and Qs 30, the speeds those at
/// 10 Hz (`common::plane`): each record against the closed form with the scheme's moduli,
/// and from the two records' spectra the quality factor and the phase speed by frequency,
/// against the mechanisms' own and against what the configuration asks for, a constant Q
/// that three mechanisms hold within 5% over two decades.
///
/// Measured: the records within 0.07–0.08% (P) and 0.02–0.03% (S), which is what the layer
/// above the plane of sources sends back, the same without attenuation (0.08–0.09% and
/// 0.02–0.04%); Q within 0.1% of the mechanisms' (P 57.9, 61.3 and 61.3 at 5, 10 and 20 Hz
/// where 60 is asked for, S 28.7, 30.6 and 30.7 for 30), and the phase speed within 4e-5 of
/// theirs (P 1992.1, 2000.0 and 2006.3 m/s, S 1145.8, 1155.0 and 1162.3 m/s).
#[test]
fn plane_waves_lose_and_disperse_as_their_quality_factors_say() {
    use common::plane::{PlaneWave, UPPER, Wave};
    use vibe_rations::attenuation::Mechanisms;
    let quality = [60.0, 30.0];
    for (i, wave) in [Wave::P, Wave::S].into_iter().enumerate() {
        let mut plane = PlaneWave::new(wave, 10.0, 10.0, UPPER, UPPER, [10, 20, 20], 0.0);
        plane.quality = Some(quality);
        plane.attenuation = "band = [0.5, 50.0]\nreference_frequency = 10.0".into();
        plane.extra = 0.15;
        plane.margin = 20;
        let traces = plane.run(None);
        let mechanisms = Mechanisms::new(3, [0.5, 50.0], 10.0).unwrap();
        let medium = attenuating::Medium::new(mechanisms, traces.dt, UPPER, quality);
        let w = plane.wavelet();
        let (near, far) = (plane.above - plane.source, plane.below - plane.source);
        for (what, recorded, z) in [("near", &traces.above, near), ("far", &traces.below, far)] {
            let exact = attenuating::synthesise(&w, &traces.times, 70.0, |f| {
                medium.plane(i == 1, z, f).scale(plane.strength())
            });
            let e = misfit(recorded, &exact);
            println!(
                "plane {wave:?} wave with Q, {what} ({z} m): misfit {:.3}%",
                100.0 * e
            );
            assert!(e < 1.5e-3, "{wave:?} {what}: {e}");
        }
        for f in [5.0, 10.0, 20.0] {
            let s = attenuating::slowness(
                &traces.above,
                &traces.below,
                &traces.times,
                far - near,
                f,
                UPPER[i],
            );
            let [q, speed] = attenuating::quality_and_speed(s);
            let stepped = medium.speeds(f)[i];
            let [q_stepped, speed_stepped] = attenuating::quality_and_speed(stepped.recip());
            println!(
                "plane {wave:?} wave at {f} Hz: Q {q:.2} (the mechanisms' {q_stepped:.2}, asked \
                 {}), phase speed {speed:.2} m/s (the mechanisms' {speed_stepped:.2})",
                quality[i]
            );
            assert!(
                (q / q_stepped - 1.0).abs() < 5e-3,
                "{wave:?} {f} Hz: Q {q} {q_stepped}"
            );
            assert!(
                (q / quality[i] - 1.0).abs() < 0.06,
                "{wave:?} {f} Hz: Q {q}"
            );
            assert!(
                (speed / speed_stepped - 1.0).abs() < 1.5e-4,
                "{wave:?} {f} Hz: {speed}"
            );
        }
        // At the reference frequency the phase speed is the model's; below it slower, above
        // it faster, as a medium that loses must be.
        let speed = |f: f64| attenuating::quality_and_speed(medium.speeds(f)[i].recip())[1];
        assert!((speed(10.0) / UPPER[i] - 1.0).abs() < 2e-4);
        assert!(speed(5.0) < speed(10.0) && speed(10.0) < speed(20.0));
    }
}
