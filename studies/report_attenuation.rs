//! The report's studies of a medium that attenuates (`report/sections/attenuation.tex`):
//! whole simulations against the closed forms of `common::attenuating`, as `physics.rs`
//! tests them, with the traces, tables and curves written as data files for the report's
//! figures (`common::report`).
//!
//! Not part of the regular suite: each is an experiment of the report, listed in
//! `report/experiments/attenuation/` and run by `report/report.py`. The checks that gate
//! every commit are in `physics.rs`.

// The closed forms and helpers the physics tests share, kept beside them.
#[path = "../tests/common/mod.rs"]
mod common;

use common::plane::{PlaneWave, UPPER, Wave};
use common::report::Report;
use common::*;
use vibe_rations::attenuation::{Mechanisms, stepped_frequency};
use vibe_rations::receiver::Component;
use vibe_rations::simulation::Simulation;
use vibe_rations::source::Wavelet;

/// The quality factors of the full space, as `physics.rs` has them: in its solid Qp may be
/// at most 0.75 (vp/vs)² Qs = 56, where the bulk modulus loses nothing.
const QP: f64 = 50.0;
const QS: f64 = 25.0;
/// The band Q is held over, Hz.
const BAND: [f64; 2] = [0.5, 50.0];

/// `common::homogeneous`'s full space with those quality factors and the speeds those at
/// `reference` Hz.
fn attenuating_space(duration: f64, reference: f64, rest: &str) -> String {
    let rest = format!(
        "qp = {QP}\nqs = {QS}\n{rest}\n[attenuation]\nband = {BAND:?}\n\
         reference_frequency = {reference}"
    );
    homogeneous([81, 81, 81], 12, false, duration, &rest)
}

/// The largest absolute value.
fn peak(v: &[f64]) -> f64 {
    v.iter().fold(0.0f64, |m, x| m.max(x.abs()))
}

/// A trace with its two closed forms as curves for a figure: all over the peak of the
/// closed form without attenuation, and the trace less the form with it.
fn trace_curves(
    data: Report,
    name: &str,
    times: &[f64],
    got: &[f64],
    exact: &[f64],
    elastic: &[f64],
) {
    let scale = peak(elastic);
    let over = |v: &[f64]| v.iter().map(|x| x / scale).collect::<Vec<f64>>();
    let difference: Vec<f64> = got
        .iter()
        .zip(exact)
        .map(|(a, b)| (a - b) / scale)
        .collect();
    data.thin_curves(
        name,
        &[
            ("t", times),
            ("solver", &over(got)),
            ("exact", &over(exact)),
            ("elastic", &over(elastic)),
            ("difference", &difference),
        ],
        400,
    );
}

/// What a run says of its medium, for the prose.
fn medium_values(data: Report, sim: &Simulation, prefix: &str) {
    let summary = sim
        .info
        .attenuation
        .as_ref()
        .expect("a model that attenuates");
    data.value("qp", QP);
    data.value("qs", QS);
    data.value("mechanisms", summary.mechanisms);
    data.value("band_low", summary.band[0]);
    data.value("band_high", summary.band[1]);
    data.value("q_error_percent", 100.0 * summary.q_error);
    data.value(
        &format!("{prefix}_reference_frequency"),
        summary.reference_frequency,
    );
}

/// An explosion and a point force in a full space that attenuates against their closed
/// forms, at the default scheme and on the survey of the experiment `verification/full-space`:
/// the misfit at every receiver with the moduli the scheme steps with, with the moduli at
/// each trace frequency itself, and to the solution without attenuation, and traces to draw.
#[test]
#[ignore = "an experiment of the report: `report/report.py run attenuation/full-space`"]
fn full_space() {
    let data = Report::new("attenuation-full-space");
    let source = [400.0, 400.0, 400.0];
    // The explosion: radial velocity at four receivers, 100 to 250 m away.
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
    medium_values(data, &sim, "explosion");
    let dt = sim.solver.dt();
    data.value("courant", dt / sim.info.dt_stable);
    // How far the frequency the moduli are met at lies above a trace's own, at the highest
    // frequency the wavelet is taken to hold.
    let highest = sim.info.max_frequency;
    data.value("highest_frequency", highest);
    data.value(
        "stepped_shift_percent",
        100.0 * (stepped_frequency(highest, dt, true) / highest - 1.0),
    );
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
        let exact = sum(&medium);
        let elastic: Vec<f64> = times
            .iter()
            .map(|&t| explosion_velocity(&w, 1e13, dist, t))
            .collect();
        let e = misfit(&radial, &exact);
        let u = misfit(&radial, &sum(&unstepped));
        let lost = misfit(&radial, &elastic);
        println!(
            "explosion with Q, r = {dist:.1} m: misfit {:.4}% (moduli not stepped {:.4}%, \
             from the elastic solution {:.2}%)",
            100.0 * e,
            100.0 * u,
            100.0 * lost
        );
        data.range("explosion_percent", 100.0 * e);
        data.range("explosion_unstepped_percent", 100.0 * u);
        data.range("explosion_elastic_percent", 100.0 * lost);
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
                ("unstepped", u.into()),
                ("elastic", lost.into()),
            ],
        );
        if r == 1 {
            data.value("explosion_distance", dist);
            trace_curves(data, "explosion", &times, &radial, &exact, &elastic);
        }
    }

    // The point force along x: both horizontal components along it, across it and between.
    let offsets = [[200.0, 0.0, 0.0], [0.0, 200.0, 0.0], [140.0, 140.0, 0.0]];
    let points: String = offsets
        .iter()
        .map(|d| {
            let p: [f64; 3] = std::array::from_fn(|a| source[a] + d[a]);
            format!("[[receivers.point]]\nposition = {p:?}\n")
        })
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
    medium_values(data, &sim, "force");
    let medium = attenuating::Medium::of(&sim, [VP, VS, RHO], [QP, QS]);
    let unstepped = medium.exactly_stepped();
    let times = sim.sample_times();
    for (r, &d) in offsets.iter().enumerate() {
        for (i, c) in [Component::Vx, Component::Vy].into_iter().enumerate() {
            let elastic: Vec<f64> = times
                .iter()
                .map(|&t| force_velocity(&w, 1e9, d, t)[i])
                .collect();
            if elastic.iter().all(|v| v.abs() < 1e-12) {
                continue;
            }
            let sum = |m: &attenuating::Medium| {
                attenuating::synthesise(&w, &times, 70.0, |f| m.force(d, f)[i].scale(1e9))
            };
            let exact = sum(&medium);
            let recorded = trace(&sim, c, r);
            let e = misfit(&recorded, &exact);
            let u = misfit(&recorded, &sum(&unstepped));
            let lost = misfit(&recorded, &elastic);
            println!(
                "force with Q, {} at offset {d:?}: misfit {:.4}% (moduli not stepped {:.4}%, \
                 from the elastic solution {:.2}%)",
                c.name(),
                100.0 * e,
                100.0 * u,
                100.0 * lost
            );
            data.range("force_percent", 100.0 * e);
            data.range("force_unstepped_percent", 100.0 * u);
            data.range("force_elastic_percent", 100.0 * lost);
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
                    ("unstepped", u.into()),
                    ("elastic", lost.into()),
                ],
            );
            // Across the force: the S wave alone in the far field, which loses most.
            if r == 1 && i == 0 {
                data.value("force_distance", norm(d));
                trace_curves(data, "force", &times, &recorded, &exact, &elastic);
            }
        }
    }
}

/// The quality factors the plane waves' medium is asked for.
const PLANE_QUALITY: [f64; 2] = [60.0, 30.0];
/// The frequencies (Hz) the quality factor and the phase speed are measured at: from where a
/// record, 0.7 to 0.8 s long, holds two cycles, to where a 10 Hz Ricker wavelet's spectrum
/// has fallen to a fiftieth of its peak. Outside them the spectral ratio is the window's
/// and round-off's: at 1 Hz it gave Q of 72 and 26 for 62 and 30, at 30 Hz 59.6 for 58.0.
const MEASURED: std::ops::RangeInclusive<usize> = 3..=26;

/// Plane P and S waves crossing 400 m of a medium that attenuates, as `physics.rs` runs
/// them: from the two records' spectra the quality factor and the phase speed by frequency,
/// beside the mechanisms' own as the scheme steps them, and those over the whole band as
/// curves, the speeds as their change from the model's in per cent.
#[test]
#[ignore = "an experiment of the report: `report/report.py run attenuation/plane-waves`"]
fn plane_waves() {
    let data = Report::new("attenuation-plane-waves");
    let reference = 10.0;
    data.value("qp", PLANE_QUALITY[0]);
    data.value("qs", PLANE_QUALITY[1]);
    data.value("band_low", BAND[0]);
    data.value("band_high", BAND[1]);
    data.value("reference_frequency", reference);
    data.value("measured_low", *MEASURED.start());
    data.value("measured_high", *MEASURED.end());
    let mechanisms = Mechanisms::new(3, BAND, reference).unwrap();
    data.value("mechanisms", mechanisms.count());
    let mut media = Vec::new();
    for (i, wave) in [Wave::P, Wave::S].into_iter().enumerate() {
        let name = ["p", "s"][i];
        let mut plane = PlaneWave::new(wave, 10.0, 10.0, UPPER, UPPER, [10, 20, 20], 0.0);
        plane.quality = Some(PLANE_QUALITY);
        plane.attenuation = format!("band = {BAND:?}\nreference_frequency = {reference}");
        plane.extra = 0.15;
        plane.margin = 20;
        let traces = plane.run(None);
        let medium = attenuating::Medium::new(mechanisms.clone(), traces.dt, UPPER, PLANE_QUALITY);
        let w = plane.wavelet();
        let (near, far) = (plane.above - plane.source, plane.below - plane.source);
        data.value("distance", far - near);
        for (what, recorded, z) in [("near", &traces.above, near), ("far", &traces.below, far)] {
            let exact = attenuating::synthesise(&w, &traces.times, 70.0, |f| {
                medium.plane(i == 1, z, f).scale(plane.strength())
            });
            let e = misfit(recorded, &exact);
            println!(
                "plane {wave:?} wave with Q, {what} ({z} m): misfit {:.3}%",
                100.0 * e
            );
            data.range(&format!("{name}_record_percent"), 100.0 * e);
        }
        for f in MEASURED {
            let f = f as f64;
            let s = attenuating::slowness(
                &traces.above,
                &traces.below,
                &traces.times,
                far - near,
                f,
                UPPER[i],
            );
            let [q, speed] = attenuating::quality_and_speed(s);
            let [q_stepped, speed_stepped] =
                attenuating::quality_and_speed(medium.speeds(f)[i].recip());
            println!(
                "plane {wave:?} wave at {f} Hz: Q {q:.2} (the mechanisms' {q_stepped:.2}), \
                 phase speed {speed:.2} m/s (the mechanisms' {speed_stepped:.2})"
            );
            data.worst(
                &format!("{name}_q_percent"),
                100.0 * (q / q_stepped - 1.0).abs(),
            );
            data.worst(
                &format!("{name}_speed_percent"),
                100.0 * (speed / speed_stepped - 1.0).abs(),
            );
            // Speeds as their change from the model's, which is the speed at the reference
            // frequency, in per cent.
            let change = |c: f64| 100.0 * (c / UPPER[i] - 1.0);
            data.row(
                &format!("measured-{name}"),
                &[
                    ("f", f.into()),
                    ("q", q.into()),
                    ("q_mechanisms", q_stepped.into()),
                    ("speed", change(speed).into()),
                    ("speed_mechanisms", change(speed_stepped).into()),
                ],
            );
        }
        data.value(&format!("v{name}"), UPPER[i]);
        media.push(medium);
    }
    // The medium over the whole band Q is held in, a decade either side of 5 Hz: what the
    // three mechanisms make of a constant Q, and the dispersion that goes with it.
    let medium = &media[0];
    let frequencies: Vec<f64> = (0..=160)
        .map(|n| BAND[0] * (BAND[1] / BAND[0]).powf(n as f64 / 160.0))
        .collect();
    let curve = |i: usize, which: usize| -> Vec<f64> {
        frequencies
            .iter()
            .map(|&f| attenuating::quality_and_speed(medium.speeds(f)[i].recip())[which])
            .collect()
    };
    // The speeds as the measured ones are written: their change from the model's.
    let change = |i: usize| -> Vec<f64> {
        curve(i, 1)
            .iter()
            .map(|c| 100.0 * (c / UPPER[i] - 1.0))
            .collect()
    };
    let (qp, qs, vp, vs) = (curve(0, 0), curve(1, 0), change(0), change(1));
    for (name, q, asked) in [("p", &qp, PLANE_QUALITY[0]), ("s", &qs, PLANE_QUALITY[1])] {
        let worst = q.iter().fold(0.0f64, |m, q| m.max((q / asked - 1.0).abs()));
        data.value(&format!("{name}_fit_percent"), 100.0 * worst);
    }
    data.curves(
        "medium",
        &[
            ("f", &frequencies),
            ("qp", &qp),
            ("qs", &qs),
            ("vp", &vp),
            ("vs", &vs),
        ],
    );
}
