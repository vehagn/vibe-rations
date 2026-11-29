//! Every configuration in `examples/` and `examples/marmousi2/` parses and sets up, without
//! warnings. Marmousi2's model files are made by `just marmousi2`, not kept in the repository:
//! until they are, the configurations that need them are only parsed.

use std::fs;
use std::path::Path;

use vibe_rations::config::Config;
use vibe_rations::simulation::Simulation;

/// Checks every configuration in `dir`; returns how many there were and how many set up.
fn check(dir: &Path) -> (usize, usize) {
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
                "{}: no model files; `just marmousi2` makes them",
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
        set_up += 1;
    }
    (seen, set_up)
}

#[test]
fn every_example_sets_up_cleanly() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let (seen, set_up) = check(&dir);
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
        let updates = sim.solver.grid.interior_len() * sim.steps;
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
    assert_eq!(check(&dir).0, 5);
}
