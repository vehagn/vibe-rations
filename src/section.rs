//! Model files from a 2D section (`vibe-rations extrude`). Published models such as Marmousi2
//! (Martin, Wiley & Marfurt 2006) come as SEG-Y files of vp, vs and ρ, a trace per x position
//! and a sample per depth, finely sampled. This averages them onto the grid's nodes and
//! repeats the section along y, for `[model.files]`: a 2.5D model, the same at every y,
//! through which the waves still spread in three dimensions.

use std::ops::Range;
use std::path::Path;

use crate::{maths, segy};
use anyhow::{Context, Result, ensure};

/// One property of a 2D section: `traces` columns of `samples` values each, a trace at a time.
#[derive(Debug, Clone)]
pub struct Section {
    pub traces: usize,
    pub samples: usize,
    pub values: Vec<f32>,
}

impl Section {
    fn at(&self, trace: usize, sample: usize) -> f32 {
        self.values[trace * self.samples + sample]
    }
}

/// Reads a SEG-Y file of a section: every trace as long as the binary header says, IBM or
/// IEEE floats (or integers), big- or little-endian (crate::segy); or, named `.su`, a Seismic
/// Unix file, as GO_3D_OBS's sections come. The trace headers are skipped: trace `t` is taken
/// to stand `t` sample spacings along.
pub fn read_segy(path: &Path) -> Result<Section> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    let su = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("su"));
    let file = match su {
        true => segy::parse_su(&bytes),
        false => segy::parse_fixed(&bytes),
    };
    section(file.with_context(|| format!("in {}", path.display()))?)
}

/// The traces of a SEG-Y file held in memory; see [`read_segy`].
pub fn parse_segy(bytes: &[u8]) -> Result<Section> {
    section(segy::parse_fixed(bytes)?)
}

fn section(file: segy::Segy) -> Result<Section> {
    let traces = file.traces.len();
    ensure!(traces > 0, "the file holds no traces");
    let samples = file.traces[0].samples.len();
    ensure!(
        file.traces.iter().all(|t| t.samples.len() == samples),
        "its traces aren't all {samples} samples long, as a section's are"
    );
    let values = file.traces.into_iter().flat_map(|t| t.samples).collect();
    Ok(Section {
        traces,
        samples,
        values,
    })
}

/// How a section becomes model files.
#[derive(Debug, Clone)]
pub struct Extrusion {
    /// The section's sample spacing in metres, along x and z alike.
    pub input_spacing: f64,
    /// The nodes' spacing in metres.
    pub spacing: f64,
    /// Nodes along y to repeat the section over; none to keep it a section, (nz, nx), which
    /// `[model.files]` repeats along y itself.
    pub ny: Option<usize>,
    /// The part of the section to keep along x, in metres from its first trace; all of it by
    /// default.
    pub x: Option<[f64; 2]>,
    /// The part to keep along z, in metres from its first sample, which becomes z = 0.
    pub z: Option<[f64; 2]>,
    /// Factors that bring the speeds to m/s and the densities to kg/m³, e.g. 1000 for km/s and
    /// g/cm³.
    pub speed_scale: f64,
    pub rho_scale: f64,
    /// Smooth the solid part afterwards with a Gaussian of this standard deviation, in metres:
    /// a starting model for an inversion.
    pub smooth: Option<f64>,
    /// Smooth the slownesses 1/vp and 1/vs instead of the speeds: weighted harmonic means,
    /// which keep the time a wave takes through the smoothed region. Averaging the speeds of a
    /// thin slow layer and the faster rock below makes the layer fast.
    pub slowness: bool,
    /// Raise vs wherever Poisson's ratio exceeds this, to vs = vp √((1 - 2ν) / (2 - 2ν)) (vp/√3
    /// at 0.25), sample by sample before the averaging; fluids stay fluid. Elastic inversions of
    /// Marmousi2 in the literature cap it at 0.25, which removes its slow seafloor waves.
    pub max_poisson: Option<f64>,
}

/// A model on the nodes, x fastest, then y, then z: as `[model.files]` reads it.
#[derive(Debug, Clone)]
pub struct Extruded {
    /// Nodes along x, y and z; along y, 1 for a section.
    pub n: [usize; 3],
    /// The arrays' shape: (nz, ny, nx), or (nz, nx) for a section.
    pub shape: Vec<usize>,
    pub vp: Vec<f32>,
    pub vs: Vec<f32>,
    pub rho: Vec<f32>,
    /// How many of the section's nodes (one y plane's) are fluid.
    pub fluid_nodes: usize,
    /// How many solid nodes took their solid samples' averages alone, as those with the fluid
    /// would have been unphysical ([`extrude`]).
    pub hard_seabed_nodes: usize,
    /// The quality factors, where sections of them were given ([`extrude_with_q`]): infinite
    /// where nothing is lost, and qs so in the fluid.
    pub qp: Option<Vec<f32>>,
    pub qs: Option<Vec<f32>>,
    /// How many nodes had 1/Qp raised to what their shear loses, so that their bulk modulus
    /// doesn't amplify.
    pub qp_raised: usize,
}

/// Averages the section's properties over each node's cell, a square `spacing` wide centred on
/// it (where the section has no sample in a cell, the nearest sample stands for it), and
/// repeats the result along y.
///
/// Density is the arithmetic mean, the P modulus ρvp² the harmonic mean: Backus's (1962)
/// long-wave averages for waves crossing fine layers, which is all a grid this coarse can tell
/// apart. A node is fluid if most of its samples are (vs = 0); otherwise its S modulus ρvs² is
/// the harmonic mean over the solid samples. Backus's average would make every node a fluid
/// sample reaches fluid, moving a seafloor down by up to half a node; by majority it stays
/// within half a node either way. Where a solid node's samples include fluid and those
/// averages would leave vp under √(4/3) vs (a negative λ: the fluid's compliance lowers the P
/// modulus, while the S modulus is the solid's alone), the node takes its solid samples'
/// averages instead (`hard_seabed_nodes`). A hard seabed does that: GO_3D_OBS's rock under
/// the water has vs/vp of 0.43, and a 50 m node holding a third of water came to vp 1581 m/s
/// and vs 1369. Marmousi2's soft seabed never does, so its files are as they were.
///
/// With `smooth`, each property is then smoothed over the solid nodes only (see
/// [`smooth_solid`]), so the fluid and the seafloor stay sharp, as an inversion that holds the
/// water fixed wants them; with `slowness`, vp and vs through their slownesses. A weighted
/// harmonic mean of values with vp > √(4/3) vs keeps it too, so either way the model stays
/// physical.
pub fn extrude(vp: &Section, vs: &Section, rho: &Section, e: &Extrusion) -> Result<Extruded> {
    extrude_with_q(vp, vs, rho, None, None, e)
}

/// [`extrude`] with the quality factors Qp and Qs too, where their sections are given.
///
/// A node's 1/Q is its samples' mean weighted by their compliance, 1/(ρvp²) for Qp and
/// 1/(ρvs²) over the solid samples for Qs: to first order in 1/Q, the loss of the harmonic
/// mean of the complex moduli M(1 + i/Q), as the averaging of the moduli takes them, and the
/// same rule as the solver's at a band-limited interface. Smoothing smooths 1/Q as the
/// other properties. Averages can leave a node's bulk modulus amplifying, 1/Qp under its
/// shear part 4/3 (vs/vp)² / Qs, which a model refuses; such a node's 1/Qp is raised to that
/// (`qp_raised`).
pub fn extrude_with_q(
    vp: &Section,
    vs: &Section,
    rho: &Section,
    qp: Option<&Section>,
    qs: Option<&Section>,
    e: &Extrusion,
) -> Result<Extruded> {
    for s in [Some(vs), Some(rho), qp, qs].into_iter().flatten() {
        ensure!(
            (s.traces, s.samples) == (vp.traces, vp.samples),
            "the sections differ in size: vp has {} traces of {} samples, another {} of {}",
            vp.traces,
            vp.samples,
            s.traces,
            s.samples
        );
    }
    ensure!(
        e.input_spacing > 0.0 && e.spacing > 0.0,
        "spacings must be positive"
    );
    ensure!(e.ny != Some(0), "the model needs at least one node along y");
    // vs / vp at the largest Poisson's ratio allowed.
    let min_ratio = match e.max_poisson {
        Some(nu) => {
            ensure!(
                (0.0..0.5).contains(&nu),
                "Poisson's ratio {nu} isn't between 0 and 0.5"
            );
            ((1.0 - 2.0 * nu) / (2.0 - 2.0 * nu)).sqrt()
        }
        None => 0.0,
    };
    let d = e.input_spacing;
    let axis = |range: Option<[f64; 2]>, len: usize, name: &str| -> Result<Vec<Range<usize>>> {
        let end = (len - 1) as f64 * d;
        let [from, to] = range.unwrap_or([0.0, end]);
        let slack = 1e-6 * d;
        ensure!(
            0.0 <= from + slack && from < to && to <= end + slack,
            "{name} from {from} to {to} m isn't inside the section, 0 to {end} m"
        );
        let n = ((to - from) / e.spacing + 1e-9).floor() as usize + 1;
        Ok((0..n)
            .map(|i| cell(from + i as f64 * e.spacing, e.spacing, d, len))
            .collect())
    };
    let xs = axis(e.x, vp.traces, "x")?;
    let zs = axis(e.z, vp.samples, "z")?;
    let (nx, nz) = (xs.len(), zs.len());
    let mut plane = [
        vec![0f32; nx * nz],
        vec![0f32; nx * nz],
        vec![0f32; nx * nz],
    ];
    // 1/Qp and 1/Qs on the nodes.
    let mut losses = [vec![0f32; nx * nz], vec![0f32; nx * nz]];
    // A sample's 1/Q, 0 where there is no section of it.
    let loss = |q: Option<&Section>, t: usize, s: usize, name: &str| -> Result<f64> {
        let Some(q) = q else { return Ok(0.0) };
        let q = q.at(t, s) as f64;
        ensure!(
            q > 0.0,
            "unphysical sample at trace {t}, sample {s}: {name} {q}"
        );
        Ok(1.0 / q)
    };
    let (mut fluid_nodes, mut hard_seabed_nodes) = (0, 0);
    for (k, zr) in zs.iter().enumerate() {
        for (i, xr) in xs.iter().enumerate() {
            let (mut n, mut fluid) = (0usize, 0usize);
            let (mut rho_sum, mut p_compliance, mut s_compliance) = (0.0f64, 0.0f64, 0.0f64);
            // The same over the solid samples alone.
            let (mut solid_rho, mut solid_p) = (0.0f64, 0.0f64);
            // The losses weighted by compliance: of P over all samples, over the solid ones
            // alone, and of S.
            let (mut p_loss, mut solid_p_loss, mut s_loss) = (0.0f64, 0.0f64, 0.0f64);
            for t in xr.clone() {
                for s in zr.clone() {
                    let r = rho.at(t, s) as f64 * e.rho_scale;
                    let p = vp.at(t, s) as f64 * e.speed_scale;
                    let mut sv = vs.at(t, s) as f64 * e.speed_scale;
                    ensure!(
                        r > 0.0 && p > 0.0 && sv >= 0.0,
                        "unphysical sample at trace {t}, sample {s}: vp {p}, vs {sv}, rho {r}"
                    );
                    if sv > 0.0 {
                        sv = sv.max(min_ratio * p);
                    }
                    let lp = loss(qp, t, s, "qp")?;
                    n += 1;
                    rho_sum += r;
                    p_compliance += 1.0 / (r * p * p);
                    p_loss += lp / (r * p * p);
                    if sv == 0.0 {
                        fluid += 1;
                    } else {
                        s_compliance += 1.0 / (r * sv * sv);
                        s_loss += loss(qs, t, s, "qs")? / (r * sv * sv);
                        solid_rho += r;
                        solid_p += 1.0 / (r * p * p);
                        solid_p_loss += lp / (r * p * p);
                    }
                }
            }
            let mut r = rho_sum / n as f64;
            let mut p = (n as f64 / p_compliance / r).sqrt();
            let mut lp = p_loss / p_compliance;
            let sv = if 2 * fluid > n {
                fluid_nodes += 1;
                0.0
            } else {
                let solid = (n - fluid) as f64;
                let sv = (solid / s_compliance / r).sqrt();
                if fluid > 0 && 3.0 * p * p <= 4.0 * sv * sv {
                    hard_seabed_nodes += 1;
                    r = solid_rho / solid;
                    p = (solid / solid_p / r).sqrt();
                    lp = solid_p_loss / solid_p;
                    (solid / s_compliance / r).sqrt()
                } else {
                    sv
                }
            };
            ensure!(
                3.0 * p * p > 4.0 * sv * sv,
                "the average at node ({i}, {k}) is unphysical: vp {p}, vs {sv}"
            );
            let at = k * nx + i;
            plane[0][at] = p as f32;
            plane[1][at] = sv as f32;
            plane[2][at] = r as f32;
            losses[0][at] = lp as f32;
            if sv > 0.0 {
                losses[1][at] = (s_loss / s_compliance) as f32;
            }
        }
    }
    ensure!(
        e.smooth.is_some() || !e.slowness,
        "smoothing slownesses needs a smoothing length"
    );
    if let Some(sigma) = e.smooth {
        ensure!(sigma > 0.0, "the smoothing length must be positive");
        let solid: Vec<bool> = plane[1].iter().map(|&v| v > 0.0).collect();
        // Speeds become slownesses and back on the solid nodes only: the fluid's vs is 0.
        let invert = |p: &mut [f32]| {
            for (v, &s) in p.iter_mut().zip(&solid) {
                if s {
                    *v = 1.0 / *v;
                }
            }
        };
        for (n, p) in plane.iter_mut().enumerate() {
            let slowness = e.slowness && n < 2;
            if slowness {
                invert(p);
            }
            smooth_solid(p, &solid, nx, sigma / e.spacing);
            if slowness {
                invert(p);
            }
        }
        for l in &mut losses {
            smooth_solid(l, &solid, nx, sigma / e.spacing);
        }
    }
    let mut qp_raised = 0;
    if qp.is_some() && qs.is_some() {
        for at in 0..nx * nz {
            let ratio = plane[1][at] as f64 / plane[0][at] as f64;
            let shear = 4.0 / 3.0 * ratio * ratio * losses[1][at] as f64;
            if (losses[0][at] as f64) < shear {
                losses[0][at] = shear as f32;
                qp_raised += 1;
            }
        }
    }
    let [vp_max, rho_max] = [&plane[0], &plane[2]].map(|v| v.iter().copied().fold(0.0, f32::max));
    ensure!(
        vp_max >= 100.0,
        "the fastest P speed is {vp_max} m/s: are the speeds in km/s? Scale them by 1000"
    );
    ensure!(
        rho_max >= 100.0,
        "the largest density is {rho_max} kg/m³: is it in g/cm³? Scale it by 1000"
    );
    // The same plane at every y.
    let ny = e.ny.unwrap_or(1);
    let repeat = |p: &[f32]| {
        let mut out = Vec::with_capacity(nx * ny * nz);
        for row in p.chunks_exact(nx) {
            for _ in 0..ny {
                out.extend_from_slice(row);
            }
        }
        out
    };
    let [vp_out, vs_out, rho_out] = [&plane[0], &plane[1], &plane[2]].map(|p| repeat(p));
    let quality = |l: &[f32]| repeat(&l.iter().map(|&l| 1.0 / l).collect::<Vec<_>>());
    Ok(Extruded {
        n: [nx, ny, nz],
        shape: match e.ny {
            Some(ny) => vec![nz, ny, nx],
            None => vec![nz, nx],
        },
        vp: vp_out,
        vs: vs_out,
        rho: rho_out,
        fluid_nodes,
        hard_seabed_nodes,
        qp: qp.map(|_| quality(&losses[0])),
        qs: qs.map(|_| quality(&losses[1])),
        qp_raised,
    })
}

/// Smooths the solid nodes of a plane (rows of `nx`, x fastest) with a Gaussian of standard
/// deviation `sigma` nodes, weighting solid nodes only (a normalised convolution): the fluid
/// nodes keep their values, and none of them leaks into the solid. A weighted mean of values
/// that each have vp² > 4/3 vs² has it too, so smoothing keeps the model physical.
pub fn smooth_solid(plane: &mut [f32], solid: &[bool], nx: usize, sigma: f64) {
    let nz = plane.len() / nx;
    let r = (3.0 * sigma).ceil() as usize;
    let w: Vec<f64> = (0..=r)
        .map(|d| maths::exp(-0.5 * (d as f64 / sigma).powi(2)))
        .collect();
    // One pass of the kernel along x (`step` 1) or z (`step` nx), truncated at the edges.
    let blur = |v: &[f64], along_x: bool| -> Vec<f64> {
        let (n, step) = if along_x { (nx, 1) } else { (nz, nx) };
        (0..v.len())
            .map(|at| {
                let c = if along_x { at % nx } else { at / nx };
                let base = at - c * step;
                (c.saturating_sub(r)..=(c + r).min(n - 1))
                    .map(|m| w[c.abs_diff(m)] * v[base + m * step])
                    .sum()
            })
            .collect()
    };
    let mask: Vec<f64> = solid.iter().map(|&s| if s { 1.0 } else { 0.0 }).collect();
    let masked: Vec<f64> = plane
        .iter()
        .zip(&mask)
        .map(|(&v, m)| v as f64 * m)
        .collect();
    let sum = blur(&blur(&masked, true), false);
    let weight = blur(&blur(&mask, true), false);
    for (at, v) in plane.iter_mut().enumerate() {
        if solid[at] {
            *v = (sum[at] / weight[at]) as f32;
        }
    }
}

/// The samples (spaced `d`, `len` of them) in the cell `[c - h/2, c + h/2)`, or the one nearest
/// `c` if there are none.
fn cell(c: f64, h: f64, d: f64, len: usize) -> Range<usize> {
    let index = |x: f64| ((x / d - 1e-9).ceil().max(0.0) as usize).min(len);
    let (lo, hi) = (index(c - h / 2.0), index(c + h / 2.0));
    if lo < hi {
        lo..hi
    } else {
        let s = ((c / d).round().max(0.0) as usize).min(len - 1);
        s..s + 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A SEG-Y file of `traces` (each a column of samples) in `format` 1 or 5.
    fn segy(traces: &[Vec<f32>], format: i16) -> Vec<u8> {
        let samples = traces[0].len();
        let mut b = vec![0u8; 3600];
        b[3220..3222].copy_from_slice(&(samples as i16).to_be_bytes());
        b[3224..3226].copy_from_slice(&format.to_be_bytes());
        for t in traces {
            b.extend_from_slice(&[0u8; 240]);
            for &v in t {
                let w = if format == 1 {
                    segy::tests::f32_to_ibm(v)
                } else {
                    v.to_bits()
                };
                b.extend_from_slice(&w.to_be_bytes());
            }
        }
        b
    }

    #[test]
    fn reads_ibm_and_ieee_sections_alike() {
        let traces: Vec<Vec<f32>> = (0..3)
            .map(|t| (0..5).map(|s| 1.0 + t as f32 + 0.25 * s as f32).collect())
            .collect();
        for format in [1, 5] {
            let s = parse_segy(&segy(&traces, format)).unwrap();
            assert_eq!((s.traces, s.samples), (3, 5));
            assert_eq!(s.at(2, 3), 3.75);
            assert_eq!(s.values, traces.concat());
        }
        let e = parse_segy(&segy(&traces, 4)).unwrap_err().to_string();
        assert!(e.contains("format 4"), "{e}");
        let mut cut = segy(&traces, 5);
        cut.pop();
        assert!(parse_segy(&cut).is_err());
    }

    fn uniform(traces: usize, samples: usize, f: impl Fn(usize, usize) -> f32) -> Section {
        Section {
            traces,
            samples,
            values: (0..traces)
                .flat_map(|t| (0..samples).map(move |s| (t, s)))
                .map(|(t, s)| f(t, s))
                .collect(),
        }
    }

    fn extrusion(spacing: f64, ny: Option<usize>) -> Extrusion {
        Extrusion {
            input_spacing: 1.0,
            spacing,
            ny,
            x: None,
            z: None,
            speed_scale: 1000.0,
            rho_scale: 1000.0,
            smooth: None,
            slowness: false,
            max_poisson: None,
        }
    }

    #[test]
    fn smooths_the_solid_without_touching_the_fluid() {
        // Two rows of water over a solid whose left half is slower than its right.
        let (nx, nz) = (20, 12);
        let solid: Vec<bool> = (0..nx * nz).map(|at| at / nx >= 2).collect();
        let original: Vec<f32> = (0..nx * nz)
            .map(|at| match (solid[at], at % nx < 10) {
                (false, _) => 1500.0,
                (true, true) => 2000.0,
                (true, false) => 3000.0,
            })
            .collect();
        let mut v = original.clone();
        smooth_solid(&mut v, &solid, nx, 2.0);
        for at in 0..nx * nz {
            let (i, k) = (at % nx, at / nx);
            if !solid[at] {
                assert_eq!(v[at], 1500.0);
            } else if !(3..17).contains(&i) {
                // Far from the step, right under the water too: unchanged, the water left out.
                assert!((v[at] - original[at]).abs() < 1e-3, "({i}, {k}): {}", v[at]);
            } else {
                assert!((2000.0..=3000.0).contains(&v[at]), "({i}, {k}): {}", v[at]);
            }
        }
        // Across the step the values climb steadily.
        let row: Vec<f32> = (0..nx).map(|i| v[6 * nx + i]).collect();
        assert!(row.windows(2).all(|p| p[1] > p[0] - 1e-3), "{row:?}");
        assert!(row[9] > 2100.0 && row[10] < 2900.0, "{row:?}");
    }

    #[test]
    fn averages_cells_and_repeats_them_along_y() {
        // 9 traces × 13 samples 1 m apart, water above z = 4.5 m, two solids below, in km/s
        // and g/cm³.
        let water = |s: usize| s <= 4;
        let vp = uniform(9, 13, |_, s| if water(s) { 1.5 } else { 2.0 });
        let vs = uniform(9, 13, |t, s| match (water(s), t < 4) {
            (true, _) => 0.0,
            (false, true) => 0.5,
            (false, false) => 1.0,
        });
        let rho = uniform(9, 13, |_, s| if water(s) { 1.0 } else { 2.0 });
        let m = extrude(&vp, &vs, &rho, &extrusion(4.0, Some(3))).unwrap();
        // Nodes at x = 0, 4, 8 and z = 0, 4, 8, 12.
        assert_eq!((m.n, m.shape.as_slice()), ([3, 3, 4], &[4, 3, 3][..]));
        assert_eq!(m.vp.len(), 36);
        let at = |v: &[f32], i: usize, j: usize, k: usize| v[(k * 3 + j) * 3 + i];
        for j in 0..3 {
            // z = 4: samples 2 to 5, three of them water: a fluid node, with the harmonic P
            // modulus and the mean density.
            assert_eq!(at(&m.vs, 1, j, 1), 0.0);
            let r = (3.0 * 1000.0 + 2000.0) / 4.0;
            let p = 4.0 / (3.0 / (1000.0 * 1500f64.powi(2)) + 1.0 / (2000.0 * 2000f64.powi(2)));
            assert!((at(&m.rho, 1, j, 1) as f64 - r).abs() < 1e-3);
            assert!((at(&m.vp, 1, j, 1) as f64 - (p / r).sqrt()).abs() < 1e-3);
            // z = 8, x = 4: traces 2 to 5, two at vs = 0.5 km/s and two at 1: the harmonic S
            // modulus (density is the same throughout).
            let s = (2.0 / (1.0 / 500f64.powi(2) + 1.0 / 1000f64.powi(2))).sqrt();
            assert!((at(&m.vs, 1, j, 2) as f64 - s).abs() < 1e-3);
            // The edge cell at x = 0 holds samples 0 and 1 only.
            assert_eq!(at(&m.vs, 0, j, 2), 500.0);
        }
        assert_eq!(m.fluid_nodes, 3 + 3);
    }

    /// A seabed node holding a third of water: under soft rock the averages stand; under hard
    /// rock they would give vp under √(4/3) vs, and the node takes the rock's alone.
    #[test]
    fn takes_the_rock_alone_where_a_hard_seabed_would_be_unphysical() {
        // 4 traces × 10 samples 1 m apart, water to z = 2; hard rock under traces 0 and 1,
        // soft under 2 and 3. Nodes 3 m apart: z = 3 holds samples 2 to 4, one of them water.
        let water = |s: usize| s <= 2;
        let hard = |t: usize| t < 2;
        let pick = |w: f32, h: f32, soft: f32| {
            move |t: usize, s: usize| match (water(s), hard(t)) {
                (true, _) => w,
                (false, true) => h,
                (false, false) => soft,
            }
        };
        let vp = uniform(4, 10, pick(1.5, 3.0, 2.0));
        let vs = uniform(4, 10, pick(0.0, 1.7, 0.5));
        let rho = uniform(4, 10, pick(1.0, 2.2, 2.0));
        let m = extrude(&vp, &vs, &rho, &extrusion(3.0, None)).unwrap();
        assert_eq!(m.shape, [4, 2]);
        let at = |v: &[f32], i: usize, k: usize| v[k * 2 + i] as f64;
        assert!((at(&m.vp, 0, 1) - 3000.0).abs() < 1e-3);
        assert!((at(&m.vs, 0, 1) - 1700.0).abs() < 1e-3);
        assert!((at(&m.rho, 0, 1) - 2200.0).abs() < 1e-3);
        let r = (1000.0 + 2.0 * 2000.0) / 3.0;
        let p = 3.0 / (1.0 / (1000.0 * 1500f64.powi(2)) + 2.0 / (2000.0 * 2000f64.powi(2)));
        assert!((at(&m.rho, 1, 1) - r).abs() < 1e-3);
        assert!((at(&m.vp, 1, 1) - (p / r).sqrt()).abs() < 1e-3);
        assert!((at(&m.vs, 1, 1) - 500.0 * (2000.0 / r).sqrt()).abs() < 1e-3);
        assert_eq!(m.hard_seabed_nodes, 1);
    }

    /// 1/Q is averaged with the compliance as weights; a fluid node's qs is infinite; and a
    /// node whose water dilutes its P loss below its shear part has 1/Qp raised to that.
    #[test]
    fn averages_the_quality_factors_by_compliance() {
        // 3 traces × 5 samples 1 m apart, nodes 2 m apart: x = 0, 2 and z = 0, 2, 4. Water
        // at z = 0 and at trace 1, sample 1; rock C below it, then A at sample 3 and B at 4.
        let rock = |t: usize, s: usize| match s {
            0 => 'w',
            1 if t == 1 => 'w',
            1 | 2 => 'c',
            3 => 'a',
            _ => 'b',
        };
        // vp, vs, rho, qp, qs of each.
        let of = |m: char| match m {
            'w' => [1.5, 0.0, 1.0, 10000.0, 10000.0],
            'c' => [2.0, 1.0, 2.0, 50.0, 20.0],
            'a' => [2.0, 1.0, 2.0, 50.0, 25.0],
            _ => [3.0, 1.5, 2.5, 200.0, 100.0],
        };
        let [vp, vs, rho, qp, qs] =
            [0, 1, 2, 3, 4].map(|n| uniform(3, 5, |t, s| of(rock(t, s))[n]));
        let m =
            extrude_with_q(&vp, &vs, &rho, Some(&qp), Some(&qs), &extrusion(2.0, None)).unwrap();
        let (mp, ms) = (m.qp.unwrap(), m.qs.unwrap());
        let at = |v: &[f32], i: usize, k: usize| v[k * 2 + i] as f64;
        // In the water.
        assert_eq!((at(&mp, 1, 0), at(&ms, 1, 0)), (10000.0, f64::INFINITY));
        // Half A, half B, by compliance.
        let [a, b] = ['a', 'b'].map(of);
        let weigh = |m: [f32; 5], v: f32| 1.0 / (m[2] as f64 * 1e3 * (v as f64 * 1e3).powi(2));
        let mean =
            |wa: f64, wb: f64, qa: f32, qb: f32| (wa / qa as f64 + wb / qb as f64) / (wa + wb);
        let (pa, pb) = (weigh(a, a[0]), weigh(b, b[0]));
        let (sa, sb) = (weigh(a, a[1]), weigh(b, b[1]));
        assert!((1.0 / at(&mp, 1, 2) - mean(pa, pb, a[3], b[3])).abs() < 1e-8);
        assert!((1.0 / at(&ms, 1, 2) - mean(sa, sb, a[4], b[4])).abs() < 1e-8);
        // One water sample in four: the P loss falls to 0.0092, under the shear part, 0.027.
        let ratio = at(&m.vs, 1, 1) / at(&m.vp, 1, 1);
        let shear = 4.0 / 3.0 * ratio * ratio / at(&ms, 1, 1);
        assert!((at(&ms, 1, 1) - 20.0).abs() < 1e-4);
        assert!((1.0 / at(&mp, 1, 1) / shear - 1.0).abs() < 1e-6);
        assert_eq!(m.qp_raised, 1);
        // Without the sections, nothing.
        let plain = extrude(&vp, &vs, &rho, &extrusion(2.0, None)).unwrap();
        assert_eq!((plain.qp, plain.qs, plain.vp), (None, None, m.vp));
    }

    #[test]
    fn caps_poissons_ratio_before_averaging() {
        // Water over a soft solid (vs 0.3 km/s, Poisson's ratio 0.49) left of a hard one (vs
        // 1.5), all at vp 2 km/s; cells of one sample.
        let water = |s: usize| s < 2;
        let vp = uniform(6, 6, |_, s| if water(s) { 1.5 } else { 2.0 });
        let vs = uniform(6, 6, |t, s| match (water(s), t < 3) {
            (true, _) => 0.0,
            (false, true) => 0.3,
            (false, false) => 1.5,
        });
        let rho = uniform(6, 6, |_, _| 2.0);
        let e = Extrusion {
            max_poisson: Some(0.25),
            ..extrusion(1.0, None)
        };
        let m = extrude(&vp, &vs, &rho, &e).unwrap();
        let plain = extrude(&vp, &vs, &rho, &extrusion(1.0, None)).unwrap();
        for k in 0..6 {
            for i in 0..6 {
                let at = k * 6 + i;
                let want = match (water(k), i < 3) {
                    (true, _) => 0.0,
                    (false, true) => 2000.0 / 3f32.sqrt(),
                    (false, false) => 1500.0,
                };
                assert!((m.vs[at] - want).abs() < 1e-2, "({i}, {k}): {}", m.vs[at]);
                assert_eq!((m.vp[at], m.rho[at]), (plain.vp[at], plain.rho[at]));
            }
        }
        let err = extrude(
            &vp,
            &vs,
            &rho,
            &Extrusion {
                max_poisson: Some(0.5),
                ..extrusion(1.0, None)
            },
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("Poisson"), "{err}");
    }

    #[test]
    fn smooths_slownesses_into_harmonic_means() {
        // Water over a slow layer (vs 0.4 km/s) over faster rock (vs 1.2), vp three times vs.
        let (traces, samples) = (16, 24);
        let layer = |s: usize| match s {
            0..4 => 0,
            4..8 => 1,
            _ => 2,
        };
        let vs = uniform(traces, samples, |_, s| [0.0, 0.4, 1.2][layer(s)]);
        let vp = uniform(traces, samples, |_, s| [1.5, 1.2, 3.6][layer(s)]);
        let rho = uniform(traces, samples, |_, _| 2.0);
        let smoothed = |slowness: bool| {
            let e = Extrusion {
                smooth: Some(3.0),
                slowness,
                ..extrusion(1.0, None)
            };
            extrude(&vp, &vs, &rho, &e).unwrap()
        };
        let (speeds, slownesses) = (smoothed(false), smoothed(true));
        // The same as smoothing 1/v by hand.
        let plain = extrude(&vp, &vs, &rho, &extrusion(1.0, None)).unwrap();
        let solid: Vec<bool> = plain.vs.iter().map(|&v| v > 0.0).collect();
        for (v, m) in [(&plain.vp, &slownesses.vp), (&plain.vs, &slownesses.vs)] {
            let mut s: Vec<f32> = v
                .iter()
                .zip(&solid)
                .map(|(&v, &solid)| if solid { 1.0 / v } else { v })
                .collect();
            smooth_solid(&mut s, &solid, traces, 3.0);
            for (at, (&s, &m)) in s.iter().zip(m.iter()).enumerate() {
                let want = if solid[at] { 1.0 / s } else { s };
                assert!((want - m).abs() < 1e-2 * want.max(1.0), "{at}: {want} {m}");
            }
        }
        for (at, &solid) in solid.iter().enumerate() {
            if !solid {
                // The water as it was.
                assert_eq!(slownesses.vs[at], 0.0);
                assert_eq!(slownesses.vp[at], 1500.0);
            } else {
                // Harmonic means never exceed arithmetic ones, and stay physical.
                assert!(slownesses.vs[at] <= speeds.vs[at] + 1e-3, "{at}");
                assert!(3.0 * slownesses.vp[at].powi(2) > 4.0 * slownesses.vs[at].powi(2));
            }
        }
        // In the slow layer, where averaging speeds pulls in the rock below, slownesses keep it
        // slower.
        let at = 5 * traces + traces / 2;
        assert!(
            slownesses.vs[at] < 0.95 * speeds.vs[at],
            "{} {}",
            slownesses.vs[at],
            speeds.vs[at]
        );
        assert_eq!(slownesses.rho, speeds.rho);
        let err = extrude(
            &vp,
            &vs,
            &rho,
            &Extrusion {
                slowness: true,
                ..extrusion(1.0, None)
            },
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("smoothing length"), "{err}");
    }

    #[test]
    fn crops_and_takes_the_nearest_sample_when_refining() {
        let vp = uniform(10, 10, |t, s| 2.0 + 0.1 * t as f32 + 0.01 * s as f32);
        let vs = uniform(10, 10, |_, _| 1.0);
        let rho = uniform(10, 10, |_, _| 2.0);
        let e = Extrusion {
            x: Some([2.0, 4.0]),
            z: Some([3.0, 4.0]),
            ..extrusion(0.5, None)
        };
        let m = extrude(&vp, &vs, &rho, &e).unwrap();
        // Without ny, a section: (nz, nx).
        assert_eq!((m.n, m.shape.as_slice()), ([5, 1, 3], &[3, 5][..]));
        // The node at x = 2.5 lies between samples and its cell [2.25, 2.75) holds none: the
        // nearest one, rounding up, stands for it.
        assert!((m.vp[1] - 2330.0).abs() < 1e-3, "{}", m.vp[1]);
        assert!((m.vp[5 + 4] - 2440.0).abs() < 1e-3, "{}", m.vp[9]);
    }

    #[test]
    fn refuses_what_it_cannot_make_sense_of() {
        let one = |v: f32| uniform(4, 4, move |_, _| v);
        let (vp, vs, rho) = (one(2.0), one(1.0), one(2.0));
        let err = |e: Extrusion| extrude(&vp, &vs, &rho, &e).unwrap_err().to_string();
        assert!(
            err(Extrusion {
                speed_scale: 1.0,
                ..extrusion(1.0, Some(1))
            })
            .contains("km/s")
        );
        assert!(
            err(Extrusion {
                rho_scale: 1.0,
                ..extrusion(1.0, Some(1))
            })
            .contains("g/cm³")
        );
        assert!(
            err(Extrusion {
                x: Some([1.0, 5.0]),
                ..extrusion(1.0, Some(1))
            })
            .contains("inside the section")
        );
        let short = uniform(4, 3, |_, _| 1.0);
        assert!(
            extrude(&vp, &short, &rho, &extrusion(1.0, Some(1)))
                .unwrap_err()
                .to_string()
                .contains("differ")
        );
        // vs too close to vp: no positive bulk modulus.
        let fast = one(1.9);
        assert!(
            extrude(&vp, &fast, &rho, &extrusion(1.0, Some(1)))
                .unwrap_err()
                .to_string()
                .contains("unphysical")
        );
    }
}
