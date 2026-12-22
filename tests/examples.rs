//! Every configuration in `examples/`, `examples/marmousi2/` and `examples/go_3d_obs/` parses
//! and sets up, without warnings, as its plan (`memory::preview`) says. Marmousi2's model files
//! are made by `just marmousi2` and GO_3D_OBS's by `just go-3d-obs`, not kept in the
//! repository: until they are, the configurations that need them are only parsed.

use std::fs;
use std::path::Path;

use vibe_rations::config::Config;
use vibe_rations::gradient::Strategy;
use vibe_rations::memory;
use vibe_rations::model::Files;
use vibe_rations::simulation::Simulation;

/// Checks every configuration in `dir`, whose model files the recipe `just` names makes;
/// returns how many there were and how many set up.
fn check(dir: &Path, just: &str) -> (usize, usize) {
    let (mut seen, mut set_up) = (0, 0);
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "toml") {
            continue;
        }
        let cfg = Config::load(&path).unwrap_or_else(|e| panic!("{}: {e:#}", path.display()));
        seen += 1;
        if let Some(files) = &cfg.model.files
            && [&files.vp, &files.vs, &files.rho]
                .iter()
                .any(|f| !dir.join(f).exists())
        {
            eprintln!(
                "{}: no model files; `just {just}` makes them",
                path.display()
            );
            continue;
        }
        let sim =
            Simulation::new(&cfg, dir).unwrap_or_else(|e| panic!("{}: {e:#}", path.display()));
        assert!(
            sim.info.warnings.is_empty(),
            "{}: {:?}",
            path.display(),
            sim.info.warnings
        );
        plans_as_it_sets_up(&path, &cfg, &sim, dir);
        set_up += 1;
    }
    (seen, set_up)
}

/// The plan of `cfg` (from `path`, its files in `dir`) says what setting it up gave `sim`,
/// and its memory for each way of running it is what the estimates give.
fn plans_as_it_sets_up(path: &Path, cfg: &Config, sim: &Simulation, dir: &Path) {
    let name = path.display();
    let p = memory::preview(cfg, Files::Dir(dir)).unwrap_or_else(|e| panic!("{name}: {e:#}"));
    let i = &sim.info;
    assert_eq!((p.dt, p.steps), (i.dt, i.steps), "{name}");
    assert_eq!(p.points_per_wavelength, i.points_per_wavelength, "{name}");
    assert_eq!(p.warnings, i.warnings, "{name}");
    assert_eq!(p.memory.run, memory::estimate(cfg, dir).unwrap(), "{name}");
    assert_eq!(p.memory.run, i.memory, "{name}");
    let g = &p.memory.gradient;
    for (m, strategy) in [
        (Some(&g.checkpoints), Strategy::Checkpoints { every: None }),
        (
            g.reconstruct.as_ref(),
            Strategy::Reconstruct { segment: None },
        ),
        (
            g.surface.as_ref(),
            Strategy::Surface {
                segment: None,
                inset: None,
            },
        ),
    ] {
        // A surface the run would refuse has no figure, and says why in the run's words.
        let estimated = memory::estimate_gradient_with(cfg, dir, strategy);
        if let Err(e) = &estimated {
            assert_eq!(g.surface_refused, Some(format!("{e:#}")), "{name}");
        }
        assert_eq!(m, estimated.ok().as_ref(), "{name}: {strategy:?}");
    }
    assert_eq!(g.surface.is_none(), g.surface_refused.is_some(), "{name}");
    // Every 2D grid has no room for one, nor Marmousi2's thin sections.
    if p.is_2d {
        assert!(g.surface.is_none(), "{name}");
    }
    assert_eq!(p.memory.invert.is_some(), cfg.inversion.is_some(), "{name}");
    if let Some(inv) = &p.memory.invert {
        // Rebuilt, where the model is rebuilt at all (not one that attenuates), and replayed.
        let ways = [
            (inv.reconstruct.as_ref(), true),
            (Some(&inv.checkpoints), false),
        ];
        for (m, reconstruct) in ways {
            let Some(m) = m else { continue };
            let mut cfg = cfg.clone();
            cfg.inversion.as_mut().unwrap().reconstruct = Some(reconstruct);
            assert_eq!(*m, memory::estimate_inversion(&cfg, dir).unwrap(), "{name}");
        }
    }
}

#[test]
fn every_example_sets_up_cleanly() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let (seen, set_up) = check(&dir, "marmousi2");
    // The explosions, the layered ones and the sphere inversion need no files, the three
    // Marmousi2 ones do.
    assert!(seen >= 8 && set_up >= 5, "{seen} examples, {set_up} set up");
}

/// The page's first runs: 2D, and small enough to play through in a browser in seconds
/// (under 5·10⁸ cell updates; about 50 M a second on one thread).
#[test]
fn the_2d_examples_are_2d_and_small() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    for name in ["explosion-2d.toml", "layered-2d.toml", "marmousi2-2d.toml"] {
        let cfg = Config::load(&dir.join(name)).unwrap();
        assert_eq!(cfg.grid.points[1], 1, "{name} is 2D");
        assert!(
            !cfg.scheme.remove_time_dispersion,
            "{name}: a 2D trace's tail never ends, so the transform needs a longer record"
        );
        if cfg.model.file_paths().any(|f| !dir.join(f).exists()) {
            eprintln!("{name}: no model files; `just marmousi2` makes them");
            continue;
        }
        let sim = Simulation::new(&cfg, &dir).unwrap();
        let updates = sim.solver.grid().interior_len() * sim.steps;
        assert!(updates < 500_000_000, "{name}: {updates} cell updates");
    }
}

/// Every example says what to watch for: a `# Look for:` paragraph in its first comment
/// block, which the page shows.
#[test]
fn every_example_says_what_to_look_for() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut paths: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    paths.push(root.join("marmousi2/marmousi2.toml"));
    for path in paths {
        let text = fs::read_to_string(&path).unwrap();
        let header: Vec<&str> = text.lines().take_while(|l| l.starts_with('#')).collect();
        assert!(
            header.iter().any(|l| l.starts_with("# Look for: ")),
            "{} has no `# Look for:` line in its first comment block",
            path.display()
        );
    }
}

#[test]
fn the_marmousi2_examples_parse_and_set_up_once_made() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/marmousi2");
    assert_eq!(check(&dir, "marmousi2").0, 27);
}

#[test]
fn the_go_3d_obs_examples_parse_and_set_up_once_made() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/go_3d_obs");
    assert_eq!(check(&dir, "go-3d-obs").0, 4);
}

/// Marmousi2's 2D section run on well past its 4 s drains and stays drained (ignored: about
/// 40 s; needs `just marmousi2`). With the bottom layer's α at the source's 1.2 Hz, the
/// field fell to 2e-6 m/s by 20 s and then grew, doubling every 11 s, inside the bottom
/// layer where the model varies along it (3.8e-5 by 60 s); α at 5 Hz drains it to 6e-9.
#[test]
#[ignore]
fn marmousi2_in_2d_drains_long_after_its_run() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut cfg = Config::load(&dir.join("marmousi2-2d.toml")).unwrap();
    if cfg.model.file_paths().any(|f| !dir.join(f).exists()) {
        eprintln!("no model files; `just marmousi2` makes them");
        return;
    }
    cfg.time.duration = 60.0;
    cfg.snapshots.clear();
    let mut sim = Simulation::new(&cfg, &dir).unwrap();
    let mut peak = 0.0f32;
    let mut at_20 = 0.0f32;
    for n in 0..sim.steps {
        sim.step();
        if n % 100 == 0 {
            let now = sim.solver.peak_velocity();
            peak = peak.max(now);
            if (n as f64 * sim.solver.dt()) < 20.0 {
                at_20 = now;
            }
        }
    }
    let end = sim.solver.peak_velocity();
    println!("Marmousi2 in 2D: peak {peak:.3e}, at 20 s {at_20:.3e}, at 60 s {end:.3e}");
    assert!(
        end < at_20 && end < 1e-4 * peak,
        "it grew back: {end:.3e} at 60 s, {at_20:.3e} at 20 s, peak {peak:.3e}"
    );
}
