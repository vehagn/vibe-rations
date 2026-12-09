//! Snapshots: wavefield sections or volumes written during a run.

use std::path::Path;

use anyhow::Result;

use crate::config::{Parameter, PlaneKind};
use crate::image::{Section, write_section};
use crate::npy;
use crate::receiver::Component;
use crate::solver::Solver;
use rayon::prelude::*;

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub component: Component,
    pub plane: PlaneKind,
    /// Node index along the plane's normal (unused for a volume).
    pub index: usize,
    /// Steps between snapshots.
    pub every: usize,
    pub png: bool,
    pub npy: bool,
    pub clip: Option<f32>,
}

impl Snapshot {
    /// Whether to take one after `step` steps.
    pub fn due(&self, step: usize) -> bool {
        step.is_multiple_of(self.every)
    }

    /// A base name such as `vz_xz60` (the section through y node 60) or `p_volume`.
    pub fn name(&self) -> String {
        match self.plane {
            PlaneKind::Volume => format!("{}_volume", self.component.name()),
            plane => format!("{}_{}{}", self.component.name(), plane.name(), self.index),
        }
    }

    /// The shape [`Snapshot::capture`] gives: (rows, columns) for a section, (nz, ny, nx) for
    /// a volume.
    pub fn shape(&self, solver: &Solver) -> Vec<usize> {
        let [nx, ny, nz] = solver.grid().n;
        match self.plane {
            PlaneKind::Xy => vec![ny, nx],
            PlaneKind::Xz => vec![nz, nx],
            PlaneKind::Yz => vec![nz, ny],
            PlaneKind::Volume => vec![nz, ny, nx],
        }
    }

    /// The nodes of the section, row by row from the top, as (width, height) and a function
    /// from (column, row) to node; for a volume, the whole grid with x fastest.
    pub(crate) fn nodes(&self, solver: &Solver) -> (Vec<usize>, Vec<[usize; 3]>) {
        let [nx, ny, nz] = solver.grid().n;
        let c = self.index;
        let (shape, nodes): (Vec<usize>, Vec<[usize; 3]>) = match self.plane {
            PlaneKind::Xy => (
                vec![ny, nx],
                grid2(nx, ny).map(|(i, j)| [i, j, c]).collect(),
            ),
            PlaneKind::Xz => (
                vec![nz, nx],
                grid2(nx, nz).map(|(i, k)| [i, c, k]).collect(),
            ),
            PlaneKind::Yz => (
                vec![nz, ny],
                grid2(ny, nz).map(|(j, k)| [c, j, k]).collect(),
            ),
            PlaneKind::Volume => (
                vec![nz, ny, nx],
                (0..nz)
                    .flat_map(|k| grid2(nx, ny).map(move |(i, j)| [i, j, k]))
                    .collect(),
            ),
        };
        (shape, nodes)
    }

    /// The snapshot of the wavefield now.
    pub fn capture(&self, solver: &Solver) -> Capture {
        let (shape, nodes) = self.nodes(solver);
        let (_, values) = node_values(solver, self.component, self.plane, self.index);
        Capture {
            shape,
            values,
            shade: shade(solver, &nodes, solver.model().vp_range()),
        }
    }

    /// The colour scale limit for a capture: the configured one, or a robust default.
    pub fn clip_for(&self, capture: &Capture) -> f32 {
        self.clip.unwrap_or_else(|| robust_clip(&capture.values))
    }

    /// Writes the snapshot of the wavefield now into `dir`.
    pub fn write(&self, dir: &Path, solver: &Solver) -> Result<()> {
        let c = self.capture(solver);
        let stem = format!("{}_{:06}", self.name(), solver.step);
        if self.npy {
            npy::write(&dir.join(format!("{stem}.npy")), &c.shape, &c.values)?;
        }
        if self.png && self.plane != PlaneKind::Volume {
            write_section(
                &dir.join(format!("{stem}.png")),
                &c.section(self.clip_for(&c)),
            )?;
        }
        Ok(())
    }
}

/// A snapshot's values, with the model's shading under them.
#[derive(Clone, Debug)]
pub struct Capture {
    /// (rows, columns) for a section, the top row first; (nz, ny, nx) for a volume.
    pub shape: Vec<usize>,
    pub values: Vec<f32>,
    /// Brightness of the model under each value: faster rock and the absorbing layers darker.
    pub shade: Vec<f32>,
}

impl Capture {
    /// The capture as a section to draw, for a plane (not a volume).
    pub fn section(&self, clip: f32) -> Section<'_> {
        Section {
            width: self.shape[1],
            height: self.shape[0],
            values: &self.values,
            clip,
            shade: &self.shade,
        }
    }
}

/// A colour scale limit that a few extreme values can't dominate (such as the static stress a
/// source with a non-zero final moment leaves at its node): the 99.5th percentile of the
/// magnitudes, but at least 1e-4 of the largest, for when the wavefield covers almost none of
/// the section yet.
pub fn robust_clip(values: &[f32]) -> f32 {
    if values.is_empty() {
        return 1.0;
    }
    let mut mags: Vec<f32> = values.iter().map(|v| v.abs()).collect();
    let max = mags.iter().fold(0.0f32, |m, &v| m.max(v));
    let k = ((mags.len() as f64 * 0.995) as usize).min(mags.len() - 1);
    let (_, q, _) = mags.select_nth_unstable_by(k, f32::total_cmp);
    q.max(1e-4 * max)
}

/// (column, row) pairs for a w × h section, row by row.
fn grid2(w: usize, h: usize) -> impl Iterator<Item = (usize, usize)> {
    (0..h).flat_map(move |r| (0..w).map(move |c| (c, r)))
}

/// How much darker the fastest rock is under a section than the slowest (shade 1).
pub const FASTER_DARKER: f64 = 0.3;
/// The absorbing layers' shade, times the rock's.
pub const LAYER_SHADE: f64 = 0.85;

/// The values of `component` on the nodes of `plane` through node `index` along its normal,
/// row by row from the top (smallest y or z) as [`Snapshot::capture`] shapes them, or on every
/// node for a volume: each value what [`Solver::sample`] reads at its node, bit for bit, but
/// from weights worked out once per row and column rather than an operator built per node
/// (27–29 ms for a section of 200 × 150 nodes that way; the weights depend on a node's place
/// along each axis alone).
pub fn node_values(
    solver: &Solver,
    component: Component,
    plane: PlaneKind,
    index: usize,
) -> (Vec<usize>, Vec<f32>) {
    let g = solver.grid();
    let [nx, ny, nz] = g.n;
    // The nodes along each axis: all of them, or the plane's one along its normal; and, for a
    // section, which axes run across it and down it.
    let along = |a: usize| -> Vec<usize> {
        if plane.normal() == Some(a) {
            vec![index]
        } else {
            (0..g.n[a]).collect()
        }
    };
    let coords: [Vec<usize>; 3] = std::array::from_fn(along);
    let (shape, across, down) = match plane {
        PlaneKind::Xy => (vec![ny, nx], 0, 1),
        PlaneKind::Xz => (vec![nz, nx], 0, 2),
        PlaneKind::Yz => (vec![nz, ny], 1, 2),
        PlaneKind::Volume => (vec![nz, ny, nx], 0, 1),
    };
    // Pressure is -(σxx + σyy + σzz)/3, as `Solver::receiver_op` reads it.
    let scale: f32 = if component == Component::P {
        -1.0 / 3.0
    } else {
        1.0
    };
    // Each field's weights at each node along each axis (`Solver::field_weights`' factors).
    type Weights = Vec<Vec<(usize, f32)>>;
    let fields: Vec<(&[f32], [Weights; 3])> = component
        .fields()
        .iter()
        .map(|&f| {
            let (shift, parity) = f.lattice();
            let weights = std::array::from_fn(|a| {
                coords[a]
                    .iter()
                    .map(|&m| {
                        let p = if a == 2 { parity } else { 1.0 };
                        solver.axis_weights(a, m as f64, shift[a], p)
                    })
                    .collect()
            });
            (solver.fields.get(f), weights)
        })
        .collect();
    // The value at the node whose place in `coords` is `at`: the terms in `PointOp`'s order
    // (field, then x, y and z) and summed as it sums them, so the value is the same to the bit.
    let sample = |at: [usize; 3]| -> f32 {
        fields
            .iter()
            .flat_map(|(field, w)| {
                let (ax, ay, az) = (&w[0][at[0]], &w[1][at[1]], &w[2][at[2]]);
                ax.iter().flat_map(move |&(i, wx)| {
                    ay.iter().flat_map(move |&(j, wy)| {
                        az.iter()
                            .map(move |&(k, wz)| wx * wy * wz * scale * field[g.idx(i, j, k)])
                    })
                })
            })
            .sum()
    };
    let width = coords[across].len();
    let rows = coords[down].len();
    let mut values = vec![0.0f32; shape.iter().product()];
    // A row at a time, each row along `across`; a volume's rows go down y within each plane of z.
    values
        .par_chunks_mut(width.max(1))
        .enumerate()
        .for_each(|(r, row)| {
            for (c, v) in row.iter_mut().enumerate() {
                let mut at = [0; 3];
                at[across] = c;
                if plane == PlaneKind::Volume {
                    at[1] = r % rows;
                    at[2] = r / rows;
                } else {
                    at[down] = r;
                }
                *v = sample(at);
            }
        });
    (shape, values)
}

/// The model's `parameter` (vp, vs or ρ) on the nodes of `plane` through node `index`, as
/// [`node_values`] lays them out: what a section's picture is drawn over.
pub fn node_parameter(
    solver: &Solver,
    plane: PlaneKind,
    index: usize,
    parameter: Parameter,
) -> Vec<f32> {
    let g = solver.grid();
    let values = solver.model().values(parameter);
    let (_, nodes) = Snapshot {
        component: Component::Vz,
        plane,
        index,
        every: 1,
        png: false,
        npy: false,
        clip: None,
    }
    .nodes(solver);
    nodes
        .iter()
        .map(|&[i, j, k]| values[g.interior_idx(i, j, k)])
        .collect()
}

/// The shades of grey under a section (as [`Capture::shade`]) on the nodes of `plane` through
/// node `index`, the model's vp spanning `range`.
pub fn node_shade(solver: &Solver, plane: PlaneKind, index: usize, range: [f64; 2]) -> Vec<f32> {
    let snapshot = Snapshot {
        component: Component::Vz,
        plane,
        index,
        every: 1,
        png: false,
        npy: false,
        clip: None,
    };
    shade(solver, &snapshot.nodes(solver).1, range)
}

/// Shades of grey for the model under a section: faster rock darker, absorbing layers darker
/// still, between the slowest and fastest vp, `range`.
fn shade(solver: &Solver, nodes: &[[usize; 3]], range: [f64; 2]) -> Vec<f32> {
    let g = solver.grid();
    let [lo, hi] = range;
    let span = (hi - lo).max(1e-9);
    nodes
        .iter()
        .map(|&[i, j, k]| {
            let vp = solver.model().vp[g.interior_idx(i, j, k)] as f64;
            let in_pml = [i, j, k]
                .iter()
                .zip(solver.cpml())
                .any(|(&n, c)| c.slab(n).is_some());
            let s = 1.0 - FASTER_DARKER * (vp - lo) / span;
            (if in_pml { LAYER_SHADE * s } else { s }) as f32
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clips_past_a_few_spikes() {
        let mut v: Vec<f32> = (0..1000).map(|i| (i % 10) as f32 * 0.1).collect();
        // Two spikes a thousand times the wave, as a static source stress leaves.
        v[3] = 900.0;
        v[7] = -900.0;
        assert!((robust_clip(&v) - 0.9).abs() < 1e-6);
        // Almost all zeros: the floor keeps the scale from collapsing to nothing.
        let mut w = vec![0.0f32; 1000];
        w[0] = 2.0;
        assert_eq!(robust_clip(&w), 2e-4);
    }

    use crate::grid::Grid;
    use crate::solver::testing;

    fn snapshot(plane: PlaneKind, index: usize) -> Snapshot {
        Snapshot {
            component: Component::P,
            plane,
            index,
            every: 3,
            png: false,
            npy: true,
            clip: None,
        }
    }

    /// A solver whose every array holds made-up values, different everywhere (halo included),
    /// so that a value read with any wrong weight or from any wrong place shows.
    fn scrambled(grid: Grid, free_surface: bool, slope: bool) -> Solver {
        let mut s = testing::solver(grid, 3, free_surface).with_surface_slope(slope);
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for array in s.fields.arrays_mut() {
            for v in array.iter_mut() {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                *v = (seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5;
            }
        }
        s
    }

    /// The values a node at a time, as a receiver reads each.
    fn sampled(solver: &Solver, component: Component, plane: PlaneKind, index: usize) -> Vec<f32> {
        let snap = Snapshot {
            component,
            ..snapshot(plane, index)
        };
        let (_, nodes) = snap.nodes(solver);
        nodes.iter().map(|&n| solver.sample(component, n)).collect()
    }

    /// Every component on every plane (and the volume) of 3D and 2D grids, with and without a
    /// free surface and its slope, is what a receiver at each node reads, bit for bit, and
    /// shaped as before.
    #[test]
    fn node_values_are_what_receivers_read() {
        for (n, free, slope) in [
            ([9, 8, 10], false, false),
            ([9, 8, 10], true, false),
            ([9, 8, 10], true, true),
            ([11, 1, 9], true, false),
            ([11, 1, 9], false, false),
        ] {
            let s = scrambled(Grid::new(n, [10.0; 3]), free, slope);
            for component in [Component::Vx, Component::Vy, Component::Vz, Component::P] {
                for (plane, index) in [
                    (PlaneKind::Xy, 0),
                    (PlaneKind::Xy, n[2] - 1),
                    (PlaneKind::Xz, n[1] / 2),
                    (PlaneKind::Yz, 0),
                    (PlaneKind::Yz, 4),
                    (PlaneKind::Volume, 0),
                ] {
                    let (shape, got) = node_values(&s, component, plane, index);
                    let want = sampled(&s, component, plane, index);
                    let (expected_shape, _) = snapshot(plane, index).nodes(&s);
                    assert_eq!(shape, expected_shape, "{n:?} {plane:?}");
                    assert_eq!(got.len(), want.len());
                    for (m, (a, b)) in got.iter().zip(&want).enumerate() {
                        assert_eq!(
                            a.to_bits(),
                            b.to_bits(),
                            "{component:?} on {plane:?} {index} of {n:?} (free surface {free}, slope {slope}) at {m}: {a} against {b}"
                        );
                    }
                }
            }
        }
    }

    /// The model under a section: each parameter at each node, and the shade a capture has.
    #[test]
    fn node_parameters_and_shade_follow_the_capture() {
        let g = Grid::new([9, 8, 10], [10.0; 3]);
        let mut s = testing::solver(g, 3, true);
        for (p, base) in Parameter::ALL.into_iter().zip([2000.0, 1000.0, 1500.0]) {
            for (m, v) in s.model_mut().values_mut(p).iter_mut().enumerate() {
                *v = base + m as f32;
            }
        }
        let snap = snapshot(PlaneKind::Xz, 3);
        let capture = snap.capture(&s);
        assert_eq!(
            node_shade(&s, PlaneKind::Xz, 3, s.model().vp_range()),
            capture.shade
        );
        for (p, base) in Parameter::ALL.into_iter().zip([2000.0, 1000.0, 1500.0]) {
            let values = node_parameter(&s, PlaneKind::Xz, 3, p);
            // Row 2 (z = 2), column 5 (x = 5) of the section through y = 3.
            assert_eq!(
                values[2 * 9 + 5],
                base + g.interior_idx(5, 3, 2) as f32,
                "{p:?}"
            );
        }
    }

    #[test]
    fn names_say_what_and_where() {
        assert_eq!(snapshot(PlaneKind::Xz, 60).name(), "p_xz60");
        assert_eq!(snapshot(PlaneKind::Xy, 0).name(), "p_xy0");
        assert_eq!(snapshot(PlaneKind::Volume, 0).name(), "p_volume");
        assert!(snapshot(PlaneKind::Yz, 1).due(6));
        assert!(!snapshot(PlaneKind::Yz, 1).due(7));
    }

    /// Sections are row-major with the first row at the top (smallest y or z), so depth runs
    /// down the rows of an xz section.
    #[test]
    fn sections_are_row_major_from_the_top() {
        let g = Grid::new([8, 7, 6], [10.0; 3]);
        let mut s = testing::solver(g, 0, false);
        // p = k at every node.
        for k in 0..6 {
            for j in 0..7 {
                for i in 0..8 {
                    s.fields.sxx[g.idx(i, j, k)] = -3.0 * k as f32;
                }
            }
        }
        let dir = std::env::temp_dir().join(format!("vibe-rations-snap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (plane, index, shape) in [
            (PlaneKind::Xy, 2, vec![7, 8]),
            (PlaneKind::Xz, 3, vec![6, 8]),
            (PlaneKind::Yz, 4, vec![6, 7]),
            (PlaneKind::Volume, 0, vec![6, 7, 8]),
        ] {
            let snap = snapshot(plane, index);
            snap.write(&dir, &s).unwrap();
            let (got, values) =
                npy::read(&dir.join(format!("{}_000000.npy", snap.name()))).unwrap();
            assert_eq!(got, shape, "{plane:?}");
            if plane == PlaneKind::Xz {
                assert!((values[8 * 5] - 5.0).abs() < 1e-5, "row 5 should be k = 5");
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
