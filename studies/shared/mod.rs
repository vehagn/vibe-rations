//! Helpers the studies share: where a study writes, a noise level's name, a map of values on
//! a section's nodes.
//!
//! A new study takes them from here (`mod shared;` at its root, `crate::shared` from its
//! modules). Older studies keep copies of their own where the report's experiments depend on
//! their files by name, since a helper folded in from here would change the file and make the
//! experiment's data stale: fold a study's copies in the next time its experiment is rerun
//! anyway. `hessian_disk.rs`, `hessian_posterior.rs`, `loh1_posterior.rs`,
//! `local_posterior.rs`, `section_posterior.rs` and `hessian_study/transmission.rs` still
//! hold such copies, and `hessian_study/loh1_shots.rs` is `loh1_posterior.rs` with a denser
//! line of shots for the same reason.
//!
//! Not in `studies/posterior/`: every posterior experiment depends on that directory, so a
//! helper added there would make them all stale.

#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

use vibe_rations::npy;

/// `<default>/<case>`, or `<case>` under `$VIBE_RATIONS_REPORT_RAW` when the report's
/// generator runs the study; made if it isn't there.
pub fn out_dir(default: &str, case: &str) -> PathBuf {
    let base = std::env::var_os("VIBE_RATIONS_REPORT_RAW")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(default));
    let dir = base.join(case);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A noise level in whole per cent, as the studies name their files: "3" for 0.03.
pub fn percent(level: f64) -> String {
    format!("{}", (level * 100.0).round())
}

/// Writes `values`, one for each of `nodes`, as an (nz, nx) `.npy` map of a section of
/// `nx` × `nz` nodes, NaN at every other node: a parameter's part of a posterior's unknowns,
/// whose prior's free nodes are `nodes`.
pub fn write_map(
    dir: &Path,
    name: &str,
    (nx, nz): (usize, usize),
    nodes: &[usize],
    values: &[f64],
) {
    let mut field = vec![f32::NAN; nx * nz];
    for (&n, &v) in nodes.iter().zip(values) {
        field[n] = v as f32;
    }
    npy::write(&dir.join(name), &[nz, nx], &field).unwrap();
}
