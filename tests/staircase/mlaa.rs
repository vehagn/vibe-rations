//! Morphological anti-aliasing (MLAA) of a model sampled at the nodes, after Reshetov (2009)
//! and the maintainer's 2018 proof of concept (<https://github.com/vehagn/mlaa>).
//!
//! A sloping interface sampled at the nodes is a staircase. MLAA finds each run of cells
//! along which two neighbouring rows (or columns) differ, looks at how the run ends (a riser
//! on one side, the other, or neither), and guesses the true edge as straight lines from the
//! middle of each end's riser to the middle of the run. Each cell the guessed edge cuts then
//! takes the far side's material by the area cut from it. A Z shape (risers on opposite
//! sides) gets one straight line, a U shape (the same side) a vee, an L shape (one riser) a
//! line from that end to the middle and flat beyond. Edges along the grid are left as they
//! are: MLAA cannot know where between two nodes such an edge lay.
//!
//! The 2018 code blended Z shapes alone (its U blend was commented out, its L shapes left to
//! do) and skipped runs longer than five cells, so slopes flatter than about 1 in 5 stayed
//! stairs. [`Options::V2018`] keeps those limits, [`Options::FULL`] lifts them.
//!
//! Cells are mixed as the solver's averages are: density arithmetically, the P and S moduli
//! harmonically (as compliances), a node fluid if most of it is (as `section::extrude` does).

/// Which runs are blended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// U and L shapes too, not Z shapes alone.
    pub all_shapes: bool,
    /// Runs longer than this many cells are left alone.
    pub max_len: Option<usize>,
}

impl Options {
    /// The 2018 code's limits: Z shapes alone, runs of at most five cells.
    pub const V2018: Options = Options {
        all_shapes: false,
        max_len: Some(5),
    };
    /// Every shape, every length.
    pub const FULL: Options = Options {
        all_shapes: true,
        max_len: None,
    };
}

/// What each cell of an `nx` × `nz` image (x fastest) takes from others: (the other cell,
/// the fraction of its own area). `differ(a, b)` says whether cells a and b hold different
/// materials. The horizontal and the vertical pass are worked out apart, and each cell keeps
/// the pass that changes it more, as the 2018 code did.
pub fn blends(
    nx: usize,
    nz: usize,
    differ: impl Fn(usize, usize) -> bool,
    options: Options,
) -> Vec<Vec<(usize, f64)>> {
    let mut by_rows = vec![Vec::new(); nx * nz];
    let mut by_columns = vec![Vec::new(); nx * nz];
    // Separations between rows k and k + 1, running along x.
    for k in 0..nz.saturating_sub(1) {
        pass(
            nx,
            |i| i + nx * k,
            |i| i + nx * (k + 1),
            &differ,
            options,
            &mut by_rows,
        );
    }
    // Separations between columns i and i + 1, running along z.
    for i in 0..nx.saturating_sub(1) {
        pass(
            nz,
            |k| i + nx * k,
            |k| i + 1 + nx * k,
            &differ,
            options,
            &mut by_columns,
        );
    }
    let total = |b: &Vec<(usize, f64)>| b.iter().map(|(_, a)| a).sum::<f64>();
    by_rows
        .into_iter()
        .zip(by_columns)
        .map(|(r, c)| if total(&c) > total(&r) { c } else { r })
        .collect()
}

/// One line of separations: positions 0..len, cell `a(i)` on one side and `b(i)` on the
/// other. Offsets of the guessed edge are in cells, positive towards b.
fn pass(
    len: usize,
    a: impl Fn(usize) -> usize,
    b: impl Fn(usize) -> usize,
    differ: &impl Fn(usize, usize) -> bool,
    options: Options,
    out: &mut [Vec<(usize, f64)>],
) {
    let edge = |i: usize| differ(a(i), b(i));
    // Where the guessed edge meets the end of a run: the middle of a riser on a's side or
    // b's, or the separation itself if there is no riser, or one on both sides.
    let end = |inner: usize, outer: Option<usize>| match outer {
        None => 0.0,
        Some(o) => match (differ(a(o), a(inner)), differ(b(o), b(inner))) {
            (true, false) => -0.5,
            (false, true) => 0.5,
            _ => 0.0,
        },
    };
    let mut i = 0;
    while i < len {
        if !edge(i) {
            i += 1;
            continue;
        }
        let first = i;
        while i < len && edge(i) {
            i += 1;
        }
        let last = i - 1;
        let run = last - first + 1;
        let left = end(first, first.checked_sub(1));
        let right = end(last, (last + 1 < len).then_some(last + 1));
        let z_shape = left != 0.0 && right == -left;
        if (left == 0.0 && right == 0.0)
            || (!options.all_shapes && !z_shape)
            || options.max_len.is_some_and(|m| run > m)
        {
            continue;
        }
        let (xl, xr) = (first as f64 - 0.5, last as f64 + 0.5);
        let xc = 0.5 * (xl + xr);
        let offset = |x: f64| {
            if x <= xc {
                left * (xc - x) / (xc - xl)
            } else {
                right * (x - xc) / (xr - xc)
            }
        };
        for j in first..=last {
            let (lo, hi) = (j as f64 - 0.5, j as f64 + 0.5);
            // The offset is linear, and of one sign, on each side of the middle.
            for (from, to) in [(lo.max(xl), hi.min(xc)), (lo.max(xc), hi.min(xr))] {
                if to <= from {
                    continue;
                }
                let area = 0.5 * (offset(from) + offset(to)) * (to - from);
                if area < 0.0 {
                    out[a(j)].push((b(j), -area));
                } else if area > 0.0 {
                    out[b(j)].push((a(j), area));
                }
            }
        }
    }
}

/// A mixture of media [vp, vs, ρ] by area: density arithmetically, the moduli harmonically,
/// fluid if fluids take more than half the area; a solid's S modulus from the solids alone.
pub fn mix(parts: &[(f64, [f64; 3])]) -> [f64; 3] {
    let total: f64 = parts.iter().map(|(w, _)| w).sum();
    let rho: f64 = parts.iter().map(|(w, m)| w * m[2]).sum::<f64>() / total;
    let p_compliance: f64 = parts
        .iter()
        .map(|(w, m)| w / (m[2] * m[0] * m[0]))
        .sum::<f64>()
        / total;
    let fluid: f64 = parts
        .iter()
        .filter(|(_, m)| m[1] == 0.0)
        .map(|(w, _)| w)
        .sum();
    let vp = (1.0 / (p_compliance * rho)).sqrt();
    if fluid > 0.5 * total {
        return [vp, 0.0, rho];
    }
    let solid = total - fluid;
    let s_compliance: f64 = parts
        .iter()
        .filter(|(_, m)| m[1] > 0.0)
        .map(|(w, m)| w / (m[2] * m[1] * m[1]))
        .sum::<f64>()
        / solid;
    [vp, (1.0 / (s_compliance * rho)).sqrt(), rho]
}

/// MLAA applied to media [vp, vs, ρ] on an `nx` × `nz` image, cells differing where any of
/// the three does by more than `tolerance`, relatively.
pub fn smooth(
    media: &[[f64; 3]],
    nx: usize,
    nz: usize,
    tolerance: f64,
    options: Options,
) -> Vec<[f64; 3]> {
    let differ = |a: usize, b: usize| {
        (0..3).any(|q| {
            let (x, y) = (media[a][q], media[b][q]);
            (x - y).abs() > tolerance * x.abs().max(y.abs())
        })
    };
    blends(nx, nz, differ, options)
        .into_iter()
        .enumerate()
        .map(|(c, takes)| {
            if takes.is_empty() {
                return media[c];
            }
            let taken: f64 = takes.iter().map(|(_, a)| a).sum::<f64>().min(1.0);
            let scale = if taken > 0.0 {
                taken / takes.iter().map(|(_, a)| a).sum::<f64>()
            } else {
                0.0
            };
            let mut parts = vec![(1.0 - taken, media[c])];
            parts.extend(takes.iter().map(|&(o, a)| (a * scale, media[o])));
            mix(&parts)
        })
        .collect()
}
