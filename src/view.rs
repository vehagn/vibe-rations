//! Live pictures of a run, for the web app: a section of the wavefield and the gather so far,
//! as RGBA pixels (the browser draws them) or PNG (a server sends them). The browser's solver
//! and `vibe-rations serve` share it, so both draw the same pictures. An inversion on
//! synthetic data ([`InversionView`]) is stepped a unit of work at a time and pictured the same
//! way: the model, its update, the true update and the gradient.

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail, ensure};
use serde_json::json;

use crate::config::{Config, InversionConfig, Parameter, PlaneKind, StageConfig};
use crate::grid::Grid;
use crate::image::{self, Map};
use crate::inversion::{Compute, Inversion, Observed};
use crate::model::Model;
use crate::npy;
use crate::receiver::Component;
use crate::simulation::Simulation;
use crate::snapshot::{self, Snapshot};
use crate::solver::Fields;
use rayon::prelude::*;

/// Pixels to draw.
#[derive(Clone, Debug)]
pub struct Frame {
    pub width: usize,
    pub height: usize,
    /// RGBA, row by row from the top.
    pub rgba: Vec<u8>,
    /// The value drawn at full colour: the top of the colour scale.
    pub clip: f32,
    /// The bottom of the colour scale: -clip for signed pictures.
    pub low: f32,
}

impl Frame {
    /// The frame as a PNG file.
    pub fn png(&self) -> Result<Vec<u8>> {
        image::png_rgba(self.width, self.height, &self.rgba)
    }
}

/// Values on the nodes of a plane, row by row from the top: what a section shows before it is
/// coloured, for a page that colours it itself (a WebGL canvas, the gain and colour map its
/// own) and keeps it to replay.
#[derive(Clone, Debug, PartialEq)]
pub struct Slice {
    pub width: usize,
    pub height: usize,
    pub values: Vec<f32>,
}

/// A wavefield section's values and the value its colour scale reaches at gain 1: divided by a
/// gain, the clip [`View::section`] draws with.
#[derive(Clone, Debug, PartialEq)]
pub struct SectionValues {
    pub slice: Slice,
    pub clip: f32,
}

/// The model under a section, on the same nodes: the shade a picture is drawn over (faster
/// rock and the absorbing layers darker; `snapshot::Capture::shade`), and vp, vs and ρ
/// themselves, which a page draws as the model and outlines the interfaces of.
#[derive(Clone, Debug, PartialEq)]
pub struct Underlay {
    pub width: usize,
    pub height: usize,
    pub shade: Vec<f32>,
    pub vp: Vec<f32>,
    pub vs: Vec<f32>,
    pub rho: Vec<f32>,
}

/// The particle speed |v| over the whole grid in blocks of nodes, for a page that draws it as
/// a volume ([`View::volume`]): a strided, 8-bit volume, as a 3D texture takes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Volume {
    /// Blocks along x, y and z.
    pub shape: [usize; 3],
    /// The nodes a block spans along each axis, the same along all three; the last block
    /// along an axis may span fewer.
    pub stride: usize,
    /// Each block's largest |v|, as round(255 √(|v| / `max`)): x fastest, then y, then z.
    pub values: Vec<u8>,
    /// The largest |v| anywhere, m/s: 255.
    pub max: f32,
    /// The value its colour scale reaches at gain 1, as a section's `clip`.
    pub clip: f32,
}

/// A volume's blocks at most: 128³, 2 MiB as bytes. Making one holds 5 bytes a block at
/// once (the blocks' largest values, then the bytes), 10 MiB whatever the grid, inside the
/// room the browser's limit leaves for pictures.
pub const VOLUME_BLOCKS: usize = 1 << 21;

/// Nor more than this along any axis: the largest 3D texture every WebGL2 must take.
pub const VOLUME_SIDE: usize = 256;

/// A simulation and the views of it.
pub struct View {
    pub sim: Simulation,
    /// The largest colour scale each field has had this run.
    largest_clip: [f32; 4],
    /// And |v|'s in a volume.
    largest_volume_clip: f32,
    /// The largest particle velocity after the last chunk of steps.
    peak: f32,
    /// The model's vp range, and the underlays of the planes drawn lately: the model doesn't
    /// change during a run, and a section is drawn after every chunk.
    vp_range: [f64; 2],
    underlays: Vec<((PlaneKind, usize), Arc<Underlay>)>,
}

/// Underlays kept: the planes a visitor moves between.
const UNDERLAYS: usize = 4;

/// Sections are drawn at about this many pixels along their longer side.
const SECTION_PIXELS: usize = 600;

/// A colour scale never drops below this share of the largest one the field has had, so the
/// picture fades as the waves leave rather than blowing up what little is left. The colour
/// follows √(value/clip), which lifts weak values, so the share must be larger than it would
/// be on a linear scale: at 0.05 what `explosion-2d.toml`'s waves left behind, once they had
/// gone, drew as a wavefield of pastel blotches (its last picture at 0.8 s), and at 0.2 it
/// draws at half that colour, while waves leaving through the layers at 0.15 of the largest
/// scale still draw at nearly 90% (`the_first_run_ends_on_its_waves`).
const CLIP_MEMORY: f32 = 0.2;

/// Nor below this share of the field's largest value anywhere on the grid: a plane the wave
/// hasn't reached yet (the surface over a deep source) holds only the stencil's precursors
/// and round-off, tens of orders of magnitude down, which its own percentile would draw at
/// full colour. A 2D grid's plane is the whole grid, whose own floor
/// (`snapshot::robust_clip`) is already this.
const CLIP_OF_THE_GRID: f32 = 1e-4;

impl View {
    pub fn new(sim: Simulation) -> Self {
        let vp_range = sim.solver.model().vp_range();
        Self {
            sim,
            largest_clip: [0.0; 4],
            largest_volume_clip: 0.0,
            peak: 0.0,
            vp_range,
            underlays: Vec::new(),
        }
    }

    /// The largest particle velocity anywhere after the last chunk of steps ([`View::advance`]),
    /// in m/s: how the run's energy goes, which a blow-up shows in first.
    pub fn peak(&self) -> f32 {
        self.peak
    }

    /// The run's settings: `run.json`'s fields, plus the receivers' positions, how many
    /// nodes of absorbing layer each axis has at its start and end (`layers`, [lo, hi] for x,
    /// y and z: none at a free surface, nor across a 2D grid) and the time after which every
    /// source is quiet (`sources_until`, s; `Wavelet::quiet_after`), from when the waves can
    /// only spread and fade, which a page watching for a blow-up needs.
    pub fn info(&self) -> serde_json::Value {
        let mut info = serde_json::to_value(&self.sim.info).expect("RunInfo serialises");
        let g = self.sim.solver.grid();
        let receivers: Vec<[f64; 3]> = self
            .sim
            .receivers
            .points
            .iter()
            .map(|p| std::array::from_fn(|a| p[a] * g.h[a]))
            .collect();
        info["receiver_positions"] = serde_json::json!(receivers);
        let layers: Vec<[usize; 2]> = self.sim.solver.cpml().iter().map(|c| c.widths()).collect();
        info["layers"] = serde_json::json!(layers);
        let until = self
            .sim
            .sources
            .iter()
            .map(|s| s.wavelet.quiet_after())
            .fold(0.0, f64::max);
        info["sources_until"] = serde_json::json!(until);
        info
    }

    /// Takes up to `steps` steps, recording the receivers and, given a directory, writing the
    /// snapshots that fall due into it; returns how many it took. Fails if the wavefield has
    /// blown up. After the last step the traces are final (`Simulation::finish`).
    pub fn advance(&mut self, steps: usize, snapshots: Option<&Path>) -> Result<usize> {
        let n = steps.min(self.sim.remaining());
        for _ in 0..n {
            match snapshots {
                Some(dir) => self.sim.advance_writing(dir)?,
                None => self.sim.advance(),
            }
        }
        self.sim.finish();
        self.peak = self.sim.solver.peak_velocity();
        ensure!(
            self.peak.is_finite(),
            "the wavefield blew up by step {}; check the model, or lower dt or courant",
            self.sim.solver.step
        );
        Ok(n)
    }

    /// `field` (vx, vy, vz or p) on the nodes of `plane` (xy, xz or yz) through node `index`
    /// along its normal, as receivers there would read it.
    pub fn slice(&self, field: &str, plane: &str, index: usize) -> Result<Slice> {
        let (component, plane) = self.place(field, plane, index)?;
        Ok(self.cut(component, plane, index))
    }

    fn place(&self, field: &str, plane: &str, index: usize) -> Result<(Component, PlaneKind)> {
        let plane = PlaneKind::plane(plane)?;
        let n = self.sim.solver.grid().n[plane.normal().expect("a plane")];
        ensure!(index < n, "plane index {index} is off the grid (0..{n})");
        Ok((Component::from_name(field)?, plane))
    }

    fn cut(&self, component: Component, plane: PlaneKind, index: usize) -> Slice {
        let (shape, values) = snapshot::node_values(&self.sim.solver, component, plane, index);
        Slice {
            width: shape[1],
            height: shape[0],
            values,
        }
    }

    /// [`View::slice`] with the value its colour scale reaches at gain 1: the 99.5th
    /// percentile of the section's magnitudes, but no less than [`CLIP_MEMORY`] of the largest
    /// scale this field has had this run, nor [`CLIP_OF_THE_GRID`] of its largest value
    /// anywhere. Each call is remembered as a scale the field has had.
    pub fn section_values(
        &mut self,
        field: &str,
        plane: &str,
        index: usize,
    ) -> Result<SectionValues> {
        let (component, plane) = self.place(field, plane, index)?;
        let slice = self.cut(component, plane, index);
        let anywhere = CLIP_OF_THE_GRID * largest_anywhere(&self.sim.solver.fields, component);
        let largest = &mut self.largest_clip[component as usize];
        let clip = snapshot::robust_clip(&slice.values)
            .max(CLIP_MEMORY * *largest)
            .max(anywhere);
        *largest = largest.max(clip);
        Ok(SectionValues { slice, clip })
    }

    /// The particle speed |v| over the grid, layers included, in cubes of `stride` nodes along
    /// each axis, the fewest that make at most `blocks` of them (at most [`VOLUME_BLOCKS`]) and
    /// at most [`VOLUME_SIDE`] along an axis: each block's largest |v|, so a wave narrower
    /// than a block still shows, where a value a block would alias it. A node's |v| is from
    /// the three components at its own index, each half a node off it along its own axis:
    /// a picture needs no more. The colour scale at gain 1 is the 99.5th percentile of the
    /// blocks, but no less than [`CLIP_MEMORY`] of the largest the volume has had this run,
    /// nor [`CLIP_OF_THE_GRID`] of the largest |v|.
    pub fn volume(&mut self, blocks: usize) -> Result<Volume> {
        let g = self.sim.solver.grid();
        let (stride, shape) = volume_blocks(g.n, blocks);
        let [nx, ny, nz] = g.n;
        let f = &self.sim.solver.fields;
        // The largest |v|² in each block, a plane of blocks at a time.
        let plane = shape[0] * shape[1];
        let mut largest = vec![0.0f32; plane * shape[2]];
        largest
            .par_chunks_mut(plane)
            .enumerate()
            .for_each(|(bz, out)| {
                for k in bz * stride..((bz + 1) * stride).min(nz) {
                    for j in 0..ny {
                        let row = &mut out[(j / stride) * shape[0]..][..shape[0]];
                        let at = g.idx(0, j, k);
                        let (x, y, z) =
                            (&f.vx[at..at + nx], &f.vy[at..at + nx], &f.vz[at..at + nx]);
                        for i in 0..nx {
                            let speed = x[i] * x[i] + y[i] * y[i] + z[i] * z[i];
                            let b = &mut row[i / stride];
                            *b = b.max(speed);
                        }
                    }
                }
            });
        let max = largest.iter().fold(0.0f32, |m, &v| m.max(v)).sqrt();
        let values: Vec<u8> = if max > 0.0 {
            largest
                .par_iter()
                .map(|&v| (255.0 * (v.sqrt() / max).sqrt()).round() as u8)
                .collect()
        } else {
            vec![0; largest.len()]
        };
        drop(largest);
        // The 99.5th percentile, from the bytes' histogram.
        let mut histogram = [0usize; 256];
        for &v in &values {
            histogram[v as usize] += 1;
        }
        let rank = ((values.len() as f64 * 0.995) as usize).min(values.len() - 1);
        let mut seen = 0;
        let code = (0..256)
            .find(|&c| {
                seen += histogram[c];
                seen > rank
            })
            .unwrap_or(255);
        let percentile = max * (code as f32 / 255.0).powi(2);
        let clip = percentile
            .max(CLIP_MEMORY * self.largest_volume_clip)
            .max(CLIP_OF_THE_GRID * max);
        self.largest_volume_clip = self.largest_volume_clip.max(clip);
        Ok(Volume {
            shape,
            stride,
            values,
            max,
            clip,
        })
    }

    /// The model under `plane` (xy, xz or yz) through node `index`: its shade, vp, vs and ρ
    /// on the nodes, kept for the next picture of the same plane.
    pub fn underlay(&mut self, plane: &str, index: usize) -> Result<Arc<Underlay>> {
        let (_, plane) = self.place("vz", plane, index)?;
        if let Some((_, u)) = self
            .underlays
            .iter()
            .find(|(key, _)| *key == (plane, index))
        {
            return Ok(Arc::clone(u));
        }
        let solver = &self.sim.solver;
        let shape = Snapshot {
            component: Component::Vz,
            plane,
            index,
            every: 1,
            png: false,
            npy: false,
            clip: None,
        }
        .shape(solver);
        let underlay = Arc::new(Underlay {
            width: shape[1],
            height: shape[0],
            shade: snapshot::node_shade(solver, plane, index, self.vp_range),
            vp: snapshot::node_parameter(solver, plane, index, Parameter::Vp),
            vs: snapshot::node_parameter(solver, plane, index, Parameter::Vs),
            rho: snapshot::node_parameter(solver, plane, index, Parameter::Rho),
        });
        if self.underlays.len() == UNDERLAYS {
            self.underlays.remove(0);
        }
        self.underlays.push(((plane, index), Arc::clone(&underlay)));
        Ok(underlay)
    }

    /// `field` (vx, vy, vz or p) on `plane` (xy, xz or yz) through node `index` along its
    /// normal, scaled so `gain` 1 shows the 99.5th percentile at full colour, in `map`'s
    /// colours over the model ([`image::section_rgba_mapped`]).
    pub fn section(
        &mut self,
        field: &str,
        plane: &str,
        index: usize,
        gain: f32,
        map: Map,
    ) -> Result<Frame> {
        ensure!(gain > 0.0, "gain must be positive");
        let SectionValues { slice, clip } = self.section_values(field, plane, index)?;
        let underlay = self.underlay(plane, index)?;
        Ok(colour_section(&slice, &underlay.shade, clip / gain, map))
    }

    /// The gather of `name` so far, one column per receiver and `rows` rows of time, in
    /// `map`'s colours.
    pub fn gather(&self, name: &str, rows: usize, map: Map) -> Result<Frame> {
        let r = &self.sim.receivers;
        let c = self.recorded(name)?;
        let rows = rows.clamp(1, r.samples.max(1));
        Ok(Frame {
            width: r.points.len(),
            height: rows,
            rgba: image::gather_rgba_mapped(
                r.points.len(),
                r.samples,
                r.recorded(),
                &r.traces[c],
                rows,
                map,
            ),
            clip: 1.0,
            low: -1.0,
        })
    }

    /// The traces of `name` so far: (receivers, samples, recorded) and the values, each
    /// receiver's samples in turn, those not recorded yet zero. After the last step they are
    /// final: the time-dispersion transform has un-warped them all.
    pub fn traces(&self, name: &str) -> Result<(usize, usize, usize, &[f32])> {
        let r = &self.sim.receivers;
        let i = self.recorded(name)?;
        Ok((r.points.len(), r.samples, r.recorded(), &r.traces[i]))
    }

    /// The traces of `name` as an `.npy` file, (receivers, samples).
    pub fn traces_npy(&self, name: &str) -> Result<Vec<u8>> {
        let r = &self.sim.receivers;
        let i = self.recorded(name)?;
        npy::to_bytes(&[r.points.len(), r.samples], &r.traces[i])
    }

    /// Which of the receivers' trace arrays holds `name`.
    fn recorded(&self, name: &str) -> Result<usize> {
        let c = Component::from_name(name)?;
        self.sim
            .receivers
            .components
            .iter()
            .position(|&x| x == c)
            .with_context(|| format!("the receivers don't record {name}"))
    }
}

/// The stride of a volume of a grid of `n` nodes in at most `blocks` blocks (at most
/// [`VOLUME_BLOCKS`]) and [`VOLUME_SIDE`] along an axis, the smallest that makes so few, and
/// the blocks along each axis.
fn volume_blocks(n: [usize; 3], blocks: usize) -> (usize, [usize; 3]) {
    let blocks = blocks.clamp(1, VOLUME_BLOCKS);
    let count = |s: usize| n.map(|n| n.div_ceil(s));
    let fits = |s: usize| {
        let c = count(s);
        c.iter().all(|&n| n <= VOLUME_SIDE) && c.iter().product::<usize>() <= blocks
    };
    let stride = (1..)
        .find(|&s| fits(s))
        .expect("a stride as long as the grid fits");
    (stride, count(stride))
}

/// The largest magnitude of `component` anywhere in `fields`, layers and halo included, from
/// the staggered values as they are (no interpolation onto the nodes: a floor needs no more).
fn largest_anywhere(fields: &Fields, component: Component) -> f32 {
    let largest = |v: &[f32]| v.par_iter().map(|x| x.abs()).reduce(|| 0.0, f32::max);
    match component {
        Component::Vx => largest(&fields.vx),
        Component::Vy => largest(&fields.vy),
        Component::Vz => largest(&fields.vz),
        Component::P => (&fields.sxx, &fields.syy, &fields.szz)
            .into_par_iter()
            .map(|(a, b, c)| ((a + b + c) / 3.0).abs())
            .reduce(|| 0.0, f32::max),
    }
}

/// A section through values on the interior nodes of `grid`, on `plane` (xy, xz or yz) through
/// node `index` along its normal, row-major from the top, and its width and height.
fn cut(grid: &Grid, values: &[f32], plane: &str, index: usize) -> Result<(Vec<f32>, usize, usize)> {
    let normal = PlaneKind::plane(plane)?.normal().expect("a plane");
    // The other two axes, the first across the section and the second down it.
    let [across, down] = match normal {
        0 => [1, 2],
        1 => [0, 2],
        _ => [0, 1],
    };
    let n = grid.n;
    ensure!(
        index < n[normal],
        "plane index {index} is off the grid (0..{})",
        n[normal]
    );
    let (w, h) = (n[across], n[down]);
    let mut out = Vec::with_capacity(w * h);
    for r in 0..h {
        for c in 0..w {
            let mut ijk = [0; 3];
            ijk[normal] = index;
            ijk[across] = c;
            ijk[down] = r;
            out.push(values[grid.interior_idx(ijk[0], ijk[1], ijk[2])]);
        }
    }
    Ok((out, w, h))
}

/// A section scaled up for the screen as wavefield sections are, coloured by `colour`.
fn picture(
    grid: &Grid,
    values: &[f32],
    plane: &str,
    index: usize,
    colour: impl Fn(&[f32]) -> Vec<u8>,
) -> Result<(Vec<u8>, usize, usize)> {
    let (v, w, h) = cut(grid, values, plane, index)?;
    let (up, width, height) = upsample(&v, w, h, screen_factor(w, h));
    Ok((colour(&up), width, height))
}

/// What a picture of an inversion shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    /// The model as it stands.
    Model,
    /// Its change from the start.
    Update,
    /// The true model less the start: what the update would be if the inversion found it.
    TrueUpdate,
    /// The gradient's opposite, -m₀ ∂χ/∂m: the way the misfit falls fastest.
    Descent,
}

impl Show {
    pub fn parse(name: &str) -> Result<Self> {
        Ok(match name {
            "model" => Show::Model,
            "update" => Show::Update,
            "true-update" => Show::TrueUpdate,
            "descent" => Show::Descent,
            _ => bail!("unknown picture {name}; use model, update, true-update or descent"),
        })
    }
}

/// An inversion's models and gradient as they last stood, for pictures. Cloning shares them,
/// so a server can keep a copy to draw from while the inversion moves on.
#[derive(Clone)]
pub struct Pictures {
    start: Arc<Model>,
    truth: Option<Arc<Model>>,
    /// The model as it stands; the start's own until the first iteration.
    model: Arc<Model>,
    /// m₀ ∂χ/∂m for vp, vs and ρ, and ∂χ/∂(1/Q) for the quality factors (whose unknowns are
    /// the change of 1/Q itself), where inverted, once computed; indexed as `p as usize`.
    gradient: [Option<Arc<Vec<f32>>>; 5],
}

/// The values of `p` at every node of `m` as [`Model::values`] gives them, a quality factor's
/// as 1/Q, which is 0 everywhere in a model that loses nothing: a start that attenuates may be
/// inverted against a true model that doesn't, or the other way round.
fn values_of(m: &Model, p: Parameter) -> Cow<'_, [f32]> {
    match m.values(p) {
        [] if p.loss().is_some() => Cow::Owned(vec![0.0; m.values(Parameter::Vp).len()]),
        v => Cow::Borrowed(v),
    }
}

impl Pictures {
    /// `parameter` (vp, vs, rho, or a quality factor, qp or qs, as 1/Q) on `plane` (xy, xz or
    /// yz) through node `index`, showing `show` (model, update, true-update or descent).
    /// Models are coloured from the smallest to the largest value of the start and the truth,
    /// updates on one scale, the largest true change (or else the largest change so far)
    /// divided by `gain`, and the gradient on its largest value divided by `gain`; the signed
    /// ones in `map`'s colours (models keep their own sequential scale).
    pub fn section(
        &self,
        parameter_name: &str,
        show: &str,
        plane: &str,
        index: usize,
        gain: f32,
        map: Map,
    ) -> Result<Frame> {
        let p = Parameter::from_name(parameter_name)?;
        ensure!(gain > 0.0, "gain must be positive");
        let grid = &self.start.grid;
        let start = values_of(&self.start, p);
        let largest = |v: &mut dyn Iterator<Item = f32>| v.fold(0.0f32, |m, x| m.max(x.abs()));
        let difference = |m: &Model| -> Vec<f32> {
            values_of(m, p)
                .iter()
                .zip(start.iter())
                .map(|(a, b)| a - b)
                .collect()
        };
        let true_change = self.truth.as_ref().map(|t| difference(t));
        let update_clip = || {
            let true_largest = true_change
                .as_ref()
                .map_or(0.0, |d| largest(&mut d.iter().copied()));
            if true_largest > 0.0 {
                true_largest
            } else {
                largest(&mut difference(&self.model).into_iter())
            }
        };
        let signed = |v: &[f32], clip: f32| -> Result<Frame> {
            let clip = if clip > 0.0 { clip / gain } else { 1.0 };
            let (rgba, width, height) = picture(grid, v, plane, index, |u| {
                image::signed_rgba_mapped(u, clip, map)
            })?;
            Ok(Frame {
                width,
                height,
                rgba,
                clip,
                low: -clip,
            })
        };
        match Show::parse(show)? {
            Show::Model => {
                let mut range = [f32::INFINITY, f32::NEG_INFINITY];
                for m in std::iter::once(&self.start).chain(&self.truth) {
                    for &v in values_of(m, p).iter() {
                        range = [range[0].min(v), range[1].max(v)];
                    }
                }
                let [mut lo, mut hi] = range;
                if hi <= lo {
                    // A homogeneous model: a band around it.
                    (lo, hi) = (0.95 * lo, 1.05 * hi.max(1e-3));
                }
                let (rgba, width, height) =
                    picture(grid, &values_of(&self.model, p), plane, index, |u| {
                        image::sequential_rgba(u, lo, hi)
                    })?;
                Ok(Frame {
                    width,
                    height,
                    rgba,
                    clip: hi,
                    low: lo,
                })
            }
            Show::Update => signed(&difference(&self.model), update_clip()),
            Show::TrueUpdate => {
                let d = true_change
                    .as_ref()
                    .context("this inversion has no true model")?;
                signed(d, update_clip())
            }
            Show::Descent => {
                let g = self.gradient[p as usize]
                    .as_ref()
                    .with_context(|| format!("there is no gradient for {parameter_name} (yet)"))?;
                let descent: Vec<f32> = g.iter().map(|v| -v).collect();
                signed(&descent, largest(&mut descent.iter().copied()))
            }
        }
    }

    /// The model as it stands, `parameter` (vp, vs, rho, qp or qs) as an `.npy` file shaped
    /// (nz, ny, nx) like model files: a quality factor as Q, as they take it, infinite where
    /// nothing is lost (as [`Model::write`] writes it).
    pub fn npy(&self, parameter_name: &str) -> Result<Vec<u8>> {
        let p = Parameter::from_name(parameter_name)?;
        let values = values_of(&self.model, p);
        let values = match p.loss() {
            Some(_) => values.iter().map(|l| 1.0 / l).collect(),
            None => values,
        };
        npy::to_bytes(&self.model.grid.shape(), &values)
    }

    /// Bytes held: each model and gradient once, however many share it.
    pub fn memory_bytes(&self) -> usize {
        let mut bytes =
            self.start.memory_bytes() + self.truth.as_deref().map_or(0, Model::memory_bytes);
        if !Arc::ptr_eq(&self.model, &self.start) {
            bytes += self.model.memory_bytes();
        }
        bytes
            + self
                .gradient
                .iter()
                .flatten()
                .map(|g| 4 * g.len())
                .sum::<usize>()
    }
}

/// Where an inversion on synthetic data is: each stage is a unit of work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// The true model's traces of this shot (from 0).
    Observing(usize),
    /// The misfit and gradient at the start.
    Starting,
    /// L-BFGS iteration this (from 1, counted over every stage).
    Iterating(usize),
    /// The start of this stage of frequency continuation (from 1; stage 0 starts with the
    /// inversion): its misfit and gradient on its own filtered traces.
    Staging(usize),
    Done,
}

/// An inversion of synthetic data: a start (a configuration with `[inversion]`) and a true
/// model (the same configuration with another model), whose traces are the observed data. The
/// browser's solver and `vibe-rations serve` step it a unit at a time ([`Self::advance`]) so
/// they can report progress, picture it and stop between units.
pub struct InversionView {
    cfg: Config,
    truth: Config,
    base: PathBuf,
    settings: InversionConfig,
    /// The inversion's stages, each with its iterations and misfit.
    stages: Vec<StageConfig>,
    observed: Vec<Observed>,
    inversion: Option<Inversion>,
    stage: Stage,
    /// Iterations taken in all, and in the stage under way.
    iterations: usize,
    in_stage: usize,
    /// Why it stopped before its last iteration, if it did.
    stopped: Option<String>,
    first_misfit: Option<f64>,
    pub pictures: Pictures,
}

impl InversionView {
    /// Sets up nothing yet but the two models: `cfg` is the start, with its `[inversion]`;
    /// `truth` the same survey with the true model. Both must be sampled alike (the same time
    /// step: `settings::synthetic` in the web crate pins it for both).
    pub fn new(cfg: &Config, truth: &Config, base: &Path) -> Result<Self> {
        // No iterations (the page's Gradient): the gradient at the start of the first stage.
        let settings = cfg
            .inversion
            .clone()
            .context("the configuration has no [inversion] section")?
            .gradient_only();
        let stages = settings.stages()?;
        ensure!(
            truth.sources.len() == cfg.sources.len(),
            "the true model's survey has {} source(s), the start's {}",
            truth.sources.len(),
            cfg.sources.len()
        );
        let grid = Simulation::grid(cfg)?;
        ensure!(
            Simulation::grid(truth)? == grid,
            "the true model must be on the start's grid"
        );
        let start = Arc::new(Model::from_config(grid, &cfg.model, base)?);
        let true_model =
            Model::from_config(grid, &truth.model, base).context("in the true model")?;
        Ok(Self {
            cfg: cfg.clone(),
            truth: truth.clone(),
            base: base.to_path_buf(),
            observed: Vec::with_capacity(cfg.sources.len()),
            inversion: None,
            stage: Stage::Observing(0),
            stages,
            iterations: 0,
            in_stage: 0,
            stopped: None,
            first_misfit: None,
            pictures: Pictures {
                model: start.clone(),
                start,
                truth: Some(Arc::new(true_model)),
                gradient: Default::default(),
            },
            settings,
        })
    }

    pub fn stage(&self) -> Stage {
        self.stage
    }

    /// Whether the inversion is set up: its starting misfit and gradient computed.
    pub fn started(&self) -> bool {
        self.inversion.is_some()
    }

    /// Units of work in all: a forward run per shot, the start, every stage's iterations
    /// and the start of every stage after the first.
    pub fn units(&self) -> usize {
        self.cfg.sources.len() + 1 + self.planned_iterations() + self.stages.len() - 1
    }

    /// The iterations the stages ask for, in all.
    fn planned_iterations(&self) -> usize {
        self.stages.iter().map(|s| s.iterations).sum()
    }

    /// The stage under way (from 0).
    fn inversion_stage(&self) -> usize {
        self.inversion.as_ref().map_or(0, Inversion::stage)
    }

    /// Units done.
    pub fn done(&self) -> usize {
        let shots = self.cfg.sources.len();
        match self.stage {
            Stage::Observing(s) => s,
            Stage::Starting => shots,
            Stage::Iterating(_) | Stage::Staging(_) => {
                shots + 1 + self.iterations + self.inversion_stage()
            }
            Stage::Done => self.units(),
        }
    }

    /// What follows the end of the stage under way: the next stage's start, or the end.
    fn after_stage(&self) -> Stage {
        let next = self.inversion_stage() + 1;
        if next < self.stages.len() {
            Stage::Staging(next)
        } else {
            Stage::Done
        }
    }

    /// What follows the start of stage `s`: its first iteration, or, if it has none, what
    /// follows it.
    fn entering_stage(&self, s: usize) -> Stage {
        if self.stages[s].iterations > 0 {
            Stage::Iterating(self.iterations + 1)
        } else {
            self.after_stage()
        }
    }

    /// Does the next unit of work; false once there is none left.
    pub fn advance(&mut self) -> Result<bool> {
        let shots = self.cfg.sources.len();
        self.stage = match self.stage {
            Stage::Observing(s) => {
                let mut sim = Simulation::new(&self.truth.shot(s)?, &self.base)
                    .context("setting up the true model")?;
                sim.run(None, false)?;
                let r = &sim.receivers;
                let shape = vec![r.points.len(), r.samples];
                self.observed.push(Observed {
                    shapes: Some(vec![shape; r.components.len()]),
                    times: Some(sim.sample_times().iter().map(|&t| t as f32).collect()),
                    traces: std::mem::take(&mut sim.receivers.traces),
                    onsets: None,
                });
                if s + 1 < shots {
                    Stage::Observing(s + 1)
                } else {
                    Stage::Starting
                }
            }
            Stage::Starting => {
                let observed = std::mem::take(&mut self.observed);
                let inversion = Inversion::new(
                    &self.cfg,
                    (*self.pictures.start).clone(),
                    observed,
                    &self.settings,
                    Compute::Cpu,
                )?;
                self.first_misfit = Some(inversion.misfit());
                self.inversion = Some(inversion);
                self.picture();
                self.entering_stage(0)
            }
            Stage::Iterating(_) => {
                let inversion = self.inversion.as_mut().expect("set up at the start");
                let s = inversion.stage();
                let stepped = inversion.iterate()?;
                if stepped.is_some() {
                    self.iterations += 1;
                    self.in_stage += 1;
                } else {
                    self.stopped = Some(if self.stages.len() > 1 {
                        format!("no step lowers stage {}'s misfit further", s + 1)
                    } else {
                        "no step lowers the misfit further".into()
                    });
                }
                self.picture();
                if stepped.is_some() && self.in_stage < self.stages[s].iterations {
                    Stage::Iterating(self.iterations + 1)
                } else {
                    self.after_stage()
                }
            }
            Stage::Staging(s) => {
                let inversion = self.inversion.as_mut().expect("set up at the start");
                inversion.begin_stage(s)?;
                self.in_stage = 0;
                self.picture();
                self.entering_stage(s)
            }
            Stage::Done => Stage::Done,
        };
        Ok(self.stage != Stage::Done)
    }

    /// Takes the pictures of the inversion as it now stands.
    fn picture(&mut self) {
        let Some(inversion) = &self.inversion else {
            return;
        };
        // Freed first, so the old and the new are never held together.
        self.pictures.gradient = Default::default();
        for p in Parameter::ALL.into_iter().chain(Parameter::LOSSES) {
            self.pictures.gradient[p as usize] = inversion.gradient_of(p).map(Arc::new);
        }
        if inversion.iteration() > 0 {
            self.pictures.model = Arc::new(inversion.model().clone());
        }
    }

    /// Where it is, as JSON: the stage (`observing` with its `shot`, `starting`, `iterating`
    /// with its `iteration`, `done`), the units done of all, the misfit at the start and now,
    /// every iteration (`inversion::Iteration`), why it stopped early if it did, and the most
    /// memory it has held.
    pub fn status(&self) -> serde_json::Value {
        let (stage, shot, iteration) = match self.stage {
            Stage::Observing(s) => ("observing", Some(s), None),
            Stage::Starting => ("starting", None, None),
            Stage::Iterating(i) => ("iterating", None, Some(i)),
            Stage::Staging(_) => ("staging", None, None),
            Stage::Done => ("done", None, None),
        };
        let inv = self.inversion.as_ref();
        json!({
            "stage": stage,
            "shot": shot,
            "iteration": iteration,
            "shots": self.cfg.sources.len(),
            "iterations": self.planned_iterations(),
            "stages": self.stages,
            "inversion_stage": match self.stage {
                Stage::Staging(s) => s,
                _ => self.inversion_stage(),
            },
            "stage_misfits": inv.map_or(json!([]), |i| json!(i.stage_misfits())),
            "parameters": self.settings.parameters,
            "units": self.units(),
            "done": self.done(),
            "unknowns": inv.map(Inversion::unknowns),
            "starting_misfit": self.first_misfit,
            "misfit": inv.map(Inversion::misfit),
            "history": inv.map_or(json!([]), |i| json!(i.history())),
            "stopped": self.stopped,
            "memory_bytes": self.memory_bytes(),
        })
    }

    /// The most memory held at once so far: the inversion's ([`Inversion::memory_bytes`])
    /// with the pictures.
    pub fn memory_bytes(&self) -> usize {
        self.inversion.as_ref().map_or(0, |i| i.memory_bytes()) + self.pictures.memory_bytes()
    }

    /// Says that other work stepped on the machine's CPU while it ran ([`Inversion::shared_cpu`]);
    /// nothing before the inversion has started, whose runs are the ones timed.
    pub fn shared_cpu(&self) {
        if let Some(inversion) = &self.inversion {
            inversion.shared_cpu();
        }
    }

    /// What `invert` writes after each iteration ([`Inversion::write_outputs`]), once the
    /// inversion has started; nothing before.
    pub fn write_outputs(&self, out: &Path) -> Result<()> {
        match &self.inversion {
            Some(inversion) => inversion.write_outputs(out, self.stopped.as_deref()),
            None => Ok(()),
        }
    }
}

/// A section's values coloured as [`View::section`] colours them: scaled up for the screen,
/// in `map`'s colours over `shade` (on the same nodes), full colour at `clip`. A page that
/// can't colour values itself draws them through this.
pub fn colour_section(slice: &Slice, shade: &[f32], clip: f32, map: Map) -> Frame {
    let (cols, rows) = (slice.width, slice.height);
    let factor = screen_factor(cols, rows);
    let (values, width, height) = upsample(&slice.values, cols, rows, factor);
    let (shade, ..) = upsample(shade, cols, rows, factor);
    let section = image::Section {
        width,
        height,
        values: &values,
        clip,
        shade: &shade,
    };
    Frame {
        width,
        height,
        rgba: image::section_rgba_mapped(&section, map),
        clip,
        low: -clip,
    }
}

/// A model's section (one parameter's values on its nodes) coloured as an inversion's
/// pictures colour a model: viridis from `lo` to `hi`, scaled up for the screen as
/// [`colour_section`] scales a wavefield's. A page that can't colour values itself draws the
/// model under a run through this.
pub fn colour_model(slice: &Slice, lo: f32, hi: f32) -> Frame {
    let factor = screen_factor(slice.width, slice.height);
    let (values, width, height) = upsample(&slice.values, slice.width, slice.height, factor);
    Frame {
        width,
        height,
        rgba: image::sequential_rgba(&values, lo, hi),
        clip: hi,
        low: lo,
    }
}

/// How many times a section `w` × `h` nodes is scaled up for the screen: to about
/// [`SECTION_PIXELS`] along its longer side, at most 8.
fn screen_factor(w: usize, h: usize) -> usize {
    (SECTION_PIXELS / w.max(h)).clamp(1, 8)
}

/// Bilinear interpolation of a row-major w × h grid to (w - 1)·f + 1 × (h - 1)·f + 1, which
/// keeps the original values at every f-th point, and that width and height. An axis one node
/// long (xy and yz on a 2D grid) stays one pixel long: only the other is interpolated.
/// Interpolating values rather than colours keeps zero crossings smooth.
fn upsample(v: &[f32], w: usize, h: usize, f: usize) -> (Vec<f32>, usize, usize) {
    let (fw, fh) = ((w - 1) * f + 1, (h - 1) * f + 1);
    if f == 1 {
        return (v.to_vec(), fw, fh);
    }
    // The nodes either side of a fine index, and how far across; the last index ends the last
    // cell, and along an axis of one node both are that node.
    let cell = |i: usize, n: usize| {
        if n == 1 {
            return (0, 0, 0.0);
        }
        let c = (i / f).min(n - 2);
        (c, c + 1, (i - c * f) as f32 / f as f32)
    };
    let mut out = Vec::with_capacity(fw * fh);
    for y in 0..fh {
        let (r0, r1, ty) = cell(y, h);
        for x in 0..fw {
            let (c0, c1, tx) = cell(x, w);
            let at = |r: usize, c: usize| v[r * w + c];
            let top = at(r0, c0) * (1.0 - tx) + at(r0, c1) * tx;
            let bottom = at(r1, c0) * (1.0 - tx) + at(r1, c1) * tx;
            out.push(top * (1.0 - ty) + bottom * ty);
        }
    }
    (out, fw, fh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    pub(crate) const CONFIG: &str = r#"
        [grid]
        points = [24, 20, 16]
        spacing = 10.0
        [time]
        duration = 0.03
        [boundary]
        pml_width = 4
        [[model.layer]]
        top = 0.0
        vp = 2000.0
        vs = 1000.0
        rho = 2000.0
        [[source]]
        position = [120.0, 100.0, 50.0]
        explosion = 1e12
        wavelet = { kind = "ricker", frequency = 20.0 }
        [receivers]
        components = ["vx", "vz"]
        [[receivers.line]]
        from = [60.0, 100.0, 0.0]
        to = [180.0, 100.0, 0.0]
        count = 5
    "#;

    fn view() -> View {
        let cfg = Config::from_toml(CONFIG).unwrap();
        View::new(Simulation::new(&cfg, Path::new(".")).unwrap())
    }

    #[test]
    fn steps_and_stops_at_the_end() {
        let mut v = view();
        let total = v.sim.steps;
        assert_eq!(v.advance(5, None).unwrap(), 5);
        assert_eq!(v.advance(10_000, None).unwrap(), total - 5);
        assert_eq!(v.advance(1, None).unwrap(), 0);
        assert_eq!(v.sim.receivers.recorded(), v.sim.receivers.samples);
    }

    #[test]
    fn draws_sections_of_each_plane() {
        let mut v = view();
        v.advance(10, None).unwrap();
        // Scaled up by 600 / 24 = 25 → capped at 8, keeping the corner nodes.
        for (plane, index, w, h) in [("xz", 10, 24, 16), ("xy", 0, 24, 20), ("yz", 12, 20, 16)] {
            let f = v.section("vz", plane, index, 1.0, Map::Classic).unwrap();
            let (w, h) = ((w - 1) * 8 + 1, (h - 1) * 8 + 1);
            assert_eq!((f.width, f.height), (w, h), "{plane}");
            assert_eq!(f.rgba.len(), w * h * 4);
            assert!(f.clip > 0.0);
            assert!(f.png().unwrap().starts_with(b"\x89PNG"));
        }
        assert!(
            v.section("vz", "xz", 20, 1.0, Map::Classic).is_err(),
            "y has 20 nodes"
        );
        assert!(v.section("vq", "xz", 0, 1.0, Map::Classic).is_err());
        assert!(v.section("vz", "volume", 0, 1.0, Map::Classic).is_err());
        // More gain, a smaller clip.
        let one = v.section("p", "xz", 10, 1.0, Map::Classic).unwrap().clip;
        let four = v.section("p", "xz", 10, 4.0, Map::Classic).unwrap().clip;
        assert!((one / four - 4.0).abs() < 1e-4);
    }

    #[test]
    fn upsampling_keeps_the_nodes_and_interpolates_between() {
        let v = [0.0, 2.0, 4.0, 6.0]; // 2 × 2
        let up = upsample(&v, 2, 2, 2);
        assert_eq!(
            up,
            (vec![0.0, 1.0, 2.0, 2.0, 3.0, 4.0, 4.0, 5.0, 6.0], 3, 3)
        );
        assert_eq!(upsample(&v, 2, 2, 1), (v.to_vec(), 2, 2));
        // One node thick: a row or a column is interpolated along its length only.
        let line = [0.0, 2.0, 4.0];
        let up = vec![0.0, 1.0, 2.0, 3.0, 4.0];
        assert_eq!(upsample(&line, 3, 1, 2), (up.clone(), 5, 1), "a row");
        assert_eq!(upsample(&line, 1, 3, 2), (up, 1, 5), "a column");
        assert_eq!(upsample(&[5.0], 1, 1, 8), (vec![5.0], 1, 1), "a node");
    }

    /// [`CONFIG`]'s survey on a 2D grid of 40 × 1 × 30 nodes, everything on the plane y = 0.
    const CONFIG_2D: &str = r#"
        [grid]
        points = [40, 1, 30]
        spacing = 10.0
        [time]
        duration = 0.03
        [boundary]
        pml_width = 4
        [[model.layer]]
        top = 0.0
        vp = 2000.0
        vs = 1000.0
        rho = 2000.0
        [[source]]
        position = [200.0, 0.0, 100.0]
        explosion = 1e12
        wavelet = { kind = "ricker", frequency = 20.0 }
        [receivers]
        components = ["vx", "vz"]
        [[receivers.line]]
        from = [60.0, 0.0, 0.0]
        to = [330.0, 0.0, 0.0]
        count = 10
    "#;

    /// The planes of a 40 × 1 × 30 grid, with an index on each and their size in nodes
    /// (across, down): xy and yz are one node thick.
    const PLANES_2D: [(&str, usize, usize, usize); 3] =
        [("xy", 15, 40, 1), ("xz", 0, 40, 30), ("yz", 20, 1, 30)];

    /// The size of a section `w` × `h` nodes as drawn: scaled up by 600 / 40 → 8, but an axis
    /// one node long stays one pixel.
    fn drawn(w: usize, h: usize) -> (usize, usize) {
        ((w - 1) * 8 + 1, (h - 1) * 8 + 1)
    }

    /// On a 2D grid every field draws on every plane, including those one node thick (xy and
    /// yz), which used to read past the end of their single row or column.
    #[test]
    fn draws_every_plane_of_a_2d_grid() {
        let cfg = Config::from_toml(CONFIG_2D).unwrap();
        let mut v = View::new(Simulation::new(&cfg, Path::new(".")).unwrap());
        v.advance(20, None).unwrap();
        for field in ["vx", "vy", "vz", "p"] {
            for (plane, index, w, h) in PLANES_2D {
                let f = v.section(field, plane, index, 1.0, Map::Classic).unwrap();
                let (w, h) = drawn(w, h);
                assert_eq!((f.width, f.height), (w, h), "{field} on {plane}");
                assert_eq!(f.rgba.len(), w * h * 4, "{field} on {plane}");
                assert!(f.png().unwrap().starts_with(b"\x89PNG"));
            }
        }
        assert!(v.section("vz", "xz", 0, 1.0, Map::Classic).unwrap().clip > 0.0);
        assert!(
            v.section("vz", "xz", 1, 1.0, Map::Classic).is_err(),
            "y has one node"
        );
        assert!(
            v.section("vz", "yz", 40, 1.0, Map::Classic).is_err(),
            "x has 40 nodes"
        );
    }

    /// A start and a true model with a faster disc on the grid of [`CONFIG_2D`], sampled alike,
    /// asking for the gradient alone.
    fn inversion_pair_2d() -> (Config, Config) {
        inversion_pair_2d_with("", "", "vp = 2600.0\nvs = 1450.0\nrho = 2100.0")
    }

    /// [`inversion_pair_2d`] with `loss` added to the layer's keys and `inversion` to
    /// `[inversion]`'s, its disc's properties `disc`.
    fn inversion_pair_2d_with(loss: &str, inversion: &str, disc: &str) -> (Config, Config) {
        let config = |extra: &str| {
            Config::from_toml(&format!(
                r#"
                [grid]
                points = [40, 1, 30]
                spacing = 10.0
                [time]
                duration = 0.15
                dt = 5e-4
                [boundary]
                pml_width = 4
                pml_vp_max = 2700.0
                [scheme]
                coefficients = "taylor"
                [[model.layer]]
                top = 0.0
                vp = 2400.0
                vs = 1300.0
                rho = 2100.0
                {loss}
                [[source]]
                position = [150.0, 0.0, 30.0]
                force = [0.0, 0.0, 1e9]
                wavelet = {{ kind = "ricker", frequency = 15.0 }}
                [receivers]
                components = ["vx", "vz"]
                [[receivers.line]]
                from = [60.0, 0.0, 0.0]
                to = [330.0, 0.0, 0.0]
                count = 10
                {extra}
                "#
            ))
            .unwrap()
        };
        (
            config(&format!(
                "[inversion]\nobserved = \"observed\"\niterations = 0\nfixed_above = 40.0\n{inversion}"
            )),
            config(&format!(
                "[[model.sphere]]\ncenter = [200.0, 0.0, 150.0]\nradius = 40.0\n{disc}"
            )),
        )
    }

    /// An inversion on a 2D grid pictures every parameter, picture and plane; a plane one node
    /// thick is a row or column of the xz section's picture, which shares its colour scale.
    #[test]
    fn pictures_every_plane_of_a_2d_inversion() {
        let (start, truth) = inversion_pair_2d();
        let mut v = InversionView::new(&start, &truth, Path::new(".")).unwrap();
        while v.advance().unwrap() {}
        assert!(v.pictures.gradient.iter().any(Option::is_some));
        for parameter in ["vp", "vs"] {
            for show in ["model", "update", "true-update", "descent"] {
                for (plane, index, w, h) in PLANES_2D {
                    let f = v
                        .pictures
                        .section(parameter, show, plane, index, 1.0, Map::Classic)
                        .unwrap();
                    let (w, h) = drawn(w, h);
                    assert_eq!((f.width, f.height), (w, h), "{parameter} {show} on {plane}");
                    assert_eq!(f.rgba.len(), w * h * 4, "{parameter} {show} on {plane}");
                }
            }
        }
        let picture = |plane: &str, index: usize| {
            v.pictures
                .section("vs", "true-update", plane, index, 1.0, Map::Classic)
                .unwrap()
        };
        let xz = picture("xz", 0);
        let pixel = |x: usize, y: usize| &xz.rgba[4 * (y * xz.width + x)..][..4];
        // z node 15 is the xz picture's row 15 · 8, x node 20 its column 20 · 8.
        let xy = picture("xy", 15);
        let yz = picture("yz", 20);
        assert!(
            xy.rgba
                .chunks(4)
                .enumerate()
                .all(|(x, p)| p == pixel(x, 120))
        );
        assert!(
            yz.rgba
                .chunks(4)
                .enumerate()
                .all(|(y, p)| p == pixel(160, y))
        );
        let [r, g, b] = Map::Classic.colour(0.0);
        assert!(
            yz.rgba.chunks(4).any(|p| p != [r, g, b, 255]),
            "the column crosses the disc"
        );
    }

    /// An inversion for a quality factor pictures it as 1/Q, its −gradient among them, and
    /// downloads it as Q, as model files take it; one that loses nothing has 1/Q of 0.
    #[test]
    fn pictures_the_quality_factors_as_their_losses() {
        let (start, truth) = inversion_pair_2d_with(
            "qp = 60.0\nqs = 30.0",
            "parameters = [\"qs\"]",
            "vp = 2400.0\nvs = 1300.0\nrho = 2100.0\nqp = 30.0\nqs = 15.0",
        );
        let mut v = InversionView::new(&start, &truth, Path::new(".")).unwrap();
        while v.advance().unwrap() {}
        assert!(v.pictures.gradient[Parameter::Qs as usize].is_some());
        assert!(v.pictures.gradient[Parameter::Vs as usize].is_none());
        for parameter in ["qp", "qs"] {
            for show in ["model", "update", "true-update"] {
                let f = v
                    .pictures
                    .section(parameter, show, "xz", 0, 1.0, Map::Classic)
                    .unwrap();
                let (w, h) = drawn(40, 30);
                assert_eq!((f.width, f.height), (w, h), "{parameter} {show}");
            }
        }
        // The model from the rock's 1/Qs to the disc's; the true update the disc's less.
        let model = v
            .pictures
            .section("qs", "model", "xz", 0, 1.0, Map::Classic)
            .unwrap();
        assert!((model.low - 1.0 / 30.0).abs() < 1e-6 && (model.clip - 1.0 / 15.0).abs() < 1e-6);
        let truth = v
            .pictures
            .section("qs", "true-update", "xz", 0, 1.0, Map::Classic)
            .unwrap();
        assert!((truth.clip - (1.0 / 15.0 - 1.0 / 30.0)).abs() < 1e-6);
        let descent = v
            .pictures
            .section("qs", "descent", "xz", 0, 1.0, Map::Classic)
            .unwrap();
        assert!(descent.clip > 0.0);
        assert!(
            v.pictures
                .section("vs", "descent", "xz", 0, 1.0, Map::Classic)
                .is_err(),
            "vs isn't inverted"
        );
        // Downloaded as Q, at the start's 30 everywhere before an iteration.
        let bytes = v.pictures.npy("qs").unwrap();
        let qs = &bytes[bytes.len() - 4 * 40 * 30..];
        assert!(
            qs.chunks(4)
                .all(|b| (f32::from_le_bytes(b.try_into().unwrap()) - 30.0).abs() < 1e-3)
        );
        // In a model that loses nothing, 1/Q is 0 and Q infinite.
        let (start, truth) = inversion_pair_2d();
        let mut v = InversionView::new(&start, &truth, Path::new(".")).unwrap();
        while v.advance().unwrap() {}
        let model = v
            .pictures
            .section("qs", "model", "xz", 0, 1.0, Map::Classic)
            .unwrap();
        assert_eq!(model.low, 0.0);
        assert_eq!(
            v.pictures
                .section("qs", "true-update", "xz", 0, 1.0, Map::Classic)
                .unwrap()
                .low,
            -1.0
        );
        let bytes = v.pictures.npy("qp").unwrap();
        assert!(
            bytes[bytes.len() - 4 * 40 * 30..]
                .chunks(4)
                .all(|b| f32::from_le_bytes(b.try_into().unwrap()) == f32::INFINITY)
        );
        assert!(
            v.pictures
                .section("qq", "model", "xz", 0, 1.0, Map::Classic)
                .is_err()
        );
    }

    /// Mean relative luminance, 0 to 1, of RGBA pixels.
    fn luminance(rgba: &[u8]) -> f64 {
        let n = rgba.len() / 4;
        rgba.chunks(4)
            .map(|p| (0.2126 * p[0] as f64 + 0.7152 * p[1] as f64 + 0.0722 * p[2] as f64) / 255.0)
            .sum::<f64>()
            / n as f64
    }

    /// Sections, gathers and an inversion's signed pictures in each colour map: the same
    /// frame but its pixels, the dark map's dark on the whole.
    #[test]
    fn draws_in_each_colour_map() {
        let mut v = view();
        v.advance(20, None).unwrap();
        let classic = v.section("vz", "xz", 10, 1.0, Map::Classic).unwrap();
        for map in [Map::Dark, Map::Grey] {
            let f = v.section("vz", "xz", 10, 1.0, map).unwrap();
            assert_eq!(
                (f.width, f.height, f.clip),
                (classic.width, classic.height, classic.clip)
            );
            assert_ne!(f.rgba, classic.rgba, "{map:?}");
            let g = v.gather("vz", 7, map).unwrap();
            assert_ne!(
                g.rgba,
                v.gather("vz", 7, Map::Classic).unwrap().rgba,
                "{map:?}"
            );
        }
        let dark = v.section("vz", "xz", 10, 1.0, Map::Dark).unwrap();
        assert!(luminance(&dark.rgba) < 0.35, "{}", luminance(&dark.rgba));
        assert!(
            luminance(&classic.rgba) > 0.6,
            "{}",
            luminance(&classic.rgba)
        );
    }

    /// A plane the wave hasn't reached draws blank, not the stencil's precursors and round-off
    /// at full colour: layered.toml's surface, a kilometre above its source, once drew a
    /// ring of 1e-24 m/s as if it were the wave. Its scale is at least 1e-4 of the field's
    /// largest value anywhere.
    #[test]
    fn a_plane_the_wave_has_not_reached_draws_blank() {
        let deep = CONFIG
            .replace("points = [24, 20, 16]", "points = [24, 20, 48]")
            .replace(
                "position = [120.0, 100.0, 50.0]",
                "position = [120.0, 100.0, 400.0]",
            );
        let cfg = Config::from_toml(&deep).unwrap();
        let mut v = View::new(Simulation::new(&cfg, Path::new(".")).unwrap());
        v.advance(10, None).unwrap();
        let surface = Snapshot {
            component: Component::Vz,
            plane: PlaneKind::Xy,
            index: 0,
            every: 1,
            png: false,
            npy: false,
            clip: None,
        }
        .capture(&v.sim.solver);
        let reached = surface.values.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(reached > 0.0, "the precursors are there");
        let anywhere = v
            .sim
            .solver
            .fields
            .vz
            .iter()
            .fold(0.0f32, |m, x| m.max(x.abs()));
        let f = v.section("vz", "xy", 0, 1.0, Map::Classic).unwrap();
        assert!(f.clip >= 1e-4 * anywhere, "{} against {anywhere}", f.clip);
        // Under 3% colour (the square root of 1e-3) wherever it is.
        assert!(reached < 1e-3 * f.clip, "{reached} against {}", f.clip);
        // Through the source, the wave itself sets the scale.
        let through = v.section("vz", "xz", 10, 1.0, Map::Classic).unwrap();
        assert!(through.clip > f.clip, "{} against {}", through.clip, f.clip);
    }

    /// The page's first run, `explosion-2d.toml`, drawn as the page draws it (a picture every
    /// few steps), ends on its waves leaving through the layers, which its last picture draws
    /// at over half colour (they were gone by its 0.8 s before: it ended on what they left);
    /// run on until they have gone, what they leave draws faintly, at under a tenth of full
    /// colour (0.14 with `CLIP_MEMORY` at 0.05, which made it look like a wavefield).
    #[test]
    fn the_first_run_ends_on_its_waves() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/explosion-2d.toml");
        let text = std::fs::read_to_string(path).unwrap();
        // The strongest colour of the last picture inside the layers and in them.
        let last_picture = |cfg: Config| {
            let mut v = View::new(Simulation::new(&cfg, Path::new(".")).unwrap());
            let mut clip = 0.0;
            while v.advance(4, None).unwrap() > 0 {
                clip = v.section("vz", "xz", 0, 1.0, Map::Classic).unwrap().clip;
            }
            let capture = Snapshot {
                component: Component::Vz,
                plane: PlaneKind::Xz,
                index: 0,
                every: 1,
                png: false,
                npy: false,
                clip: None,
            }
            .capture(&v.sim.solver);
            let [nx, _, nz] = v.sim.solver.grid().n;
            let w = cfg.boundary.pml_width;
            let (mut inside, mut layers) = (0.0f32, 0.0f32);
            for k in 0..nz {
                for i in 0..nx {
                    let colour = (capture.values[k * nx + i].abs() / clip).sqrt().min(1.0);
                    let strongest = if i < w || i >= nx - w || k >= nz - w {
                        &mut layers
                    } else {
                        &mut inside
                    };
                    *strongest = strongest.max(colour);
                }
            }
            (inside, layers)
        };
        let cfg = Config::from_toml(&text).unwrap();
        let (_, layers) = last_picture(cfg.clone());
        assert!(layers > 0.5, "the waves in the layers at {layers}");
        let mut on = cfg;
        on.time.duration = 0.8;
        let (inside, layers) = last_picture(on);
        assert!(
            inside.max(layers) < 0.1,
            "what the waves left at {inside} inside the layers, {layers} in them"
        );
    }

    #[test]
    fn the_colour_scale_remembers_the_run() {
        let mut v = view();
        v.advance(12, None).unwrap();
        let busy = v.section("vz", "xz", 10, 1.0, Map::Classic).unwrap().clip;
        v.sim.solver.fields.vz.iter_mut().for_each(|x| *x *= 1e-6);
        let quiet = v.section("vz", "xz", 10, 1.0, Map::Classic).unwrap().clip;
        assert!(
            (quiet - CLIP_MEMORY * busy).abs() < 1e-6 * busy,
            "{quiet} vs {busy}"
        );
    }

    /// The values a page colours itself are the capture's, bit for bit, with the clip the
    /// picture is drawn at times the gain; coloured here (`colour_section`), they are the
    /// picture.
    #[test]
    fn section_values_are_the_pictures() {
        let mut v = view();
        v.advance(12, None).unwrap();
        for (field, plane, index) in [("vz", "xz", 10), ("p", "xy", 3), ("vx", "yz", 12)] {
            let picture = v.section(field, plane, index, 2.0, Map::Dark).unwrap();
            let values = v.section_values(field, plane, index).unwrap();
            assert_eq!(values.clip / 2.0, picture.clip, "{field} {plane}");
            let capture = Snapshot {
                component: Component::from_name(field).unwrap(),
                plane: PlaneKind::plane(plane).unwrap(),
                index,
                every: 1,
                png: false,
                npy: false,
                clip: None,
            }
            .capture(&v.sim.solver);
            assert_eq!(values.slice.values, capture.values);
            assert_eq!(
                [values.slice.height, values.slice.width],
                [capture.shape[0], capture.shape[1]]
            );
            let underlay = v.underlay(plane, index).unwrap();
            assert_eq!(underlay.shade, capture.shade);
            for values in [&underlay.vp, &underlay.vs, &underlay.rho] {
                assert_eq!(values.len(), capture.values.len());
            }
            let coloured = colour_section(&values.slice, &underlay.shade, picture.clip, Map::Dark);
            assert_eq!(coloured.rgba, picture.rgba, "{field} {plane}");
        }
        assert!(v.slice("vz", "xz", 20).is_err(), "y has 20 nodes");
        assert!(v.underlay("xy", 16).is_err(), "z has 16 nodes");
    }

    /// The model under a plane is worked out once and kept, for a few planes.
    #[test]
    fn keeps_the_underlays_of_recent_planes() {
        let mut v = view();
        let first = v.underlay("xz", 10).unwrap();
        assert!(Arc::ptr_eq(&first, &v.underlay("xz", 10).unwrap()));
        for index in 0..UNDERLAYS {
            v.underlay("xy", index).unwrap();
        }
        assert!(
            !Arc::ptr_eq(&first, &v.underlay("xz", 10).unwrap()),
            "pushed out"
        );
        assert_eq!(*first, *v.underlay("xz", 10).unwrap());
    }

    /// A volume's blocks: the smallest stride that makes at most so many, and no more than a
    /// 3D texture takes along an axis.
    #[test]
    fn a_volume_takes_the_smallest_stride_that_fits() {
        assert_eq!(volume_blocks([24, 20, 16], usize::MAX), (1, [24, 20, 16]));
        assert_eq!(volume_blocks([24, 20, 16], 7680), (1, [24, 20, 16]));
        assert_eq!(volume_blocks([24, 20, 16], 7679), (2, [12, 10, 8]));
        assert_eq!(volume_blocks([24, 20, 16], 960), (2, [12, 10, 8]));
        assert_eq!(volume_blocks([24, 20, 16], 959), (3, [8, 7, 6]));
        assert_eq!(volume_blocks([24, 20, 16], 0), (24, [1, 1, 1]));
        // Along an axis no more than VOLUME_SIDE, however many blocks are allowed.
        assert_eq!(volume_blocks([600, 10, 10], usize::MAX), (3, [200, 4, 4]));
        // Never more than VOLUME_BLOCKS: 400³ nodes in strides of 4 are 100³ blocks.
        assert_eq!(
            volume_blocks([400, 400, 400], usize::MAX),
            (4, [100, 100, 100])
        );
        assert_eq!(
            volume_blocks([400, 400, 401], usize::MAX),
            (4, [100, 100, 101])
        );
    }

    /// Each block holds the largest |v| of its nodes on a square-root scale from the largest
    /// anywhere, worked out here node by node; the scale is the blocks' 99.5th percentile and
    /// remembers the largest it has had, as a section's does.
    #[test]
    fn a_volume_holds_each_blocks_largest_speed() {
        let mut v = view();
        let quiet = v.volume(usize::MAX).unwrap();
        assert_eq!((quiet.max, quiet.clip), (0.0, 0.0));
        assert!(quiet.values.iter().all(|&b| b == 0));
        v.advance(40, None).unwrap();
        let g = v.sim.solver.grid();
        for blocks in [usize::MAX, 960, 1] {
            let vol = v.volume(blocks).unwrap();
            let f = &v.sim.solver.fields;
            let speed = |i, j, k| {
                let at = g.idx(i, j, k);
                (f.vx[at] * f.vx[at] + f.vy[at] * f.vy[at] + f.vz[at] * f.vz[at]).sqrt()
            };
            let (s, [bx, by, bz]) = (vol.stride, vol.shape);
            assert_eq!(vol.values.len(), bx * by * bz);
            let mut largest = vec![0.0f32; vol.values.len()];
            for k in 0..g.n[2] {
                for j in 0..g.n[1] {
                    for i in 0..g.n[0] {
                        let b = &mut largest[i / s + bx * (j / s + by * (k / s))];
                        *b = b.max(speed(i, j, k));
                    }
                }
            }
            let max = largest.iter().fold(0.0f32, |m, &x| m.max(x));
            assert!(max > 0.0);
            assert!(
                (vol.max - max).abs() <= 1e-6 * max,
                "{} against {max}",
                vol.max
            );
            for (got, want) in vol.values.iter().zip(&largest) {
                let want = 255.0 * (want / max).sqrt();
                assert!(
                    (*got as f32 - want).abs() <= 0.5 + 1e-3,
                    "{got} against {want}"
                );
            }
            assert_eq!(*vol.values.iter().max().unwrap(), 255);
            assert!(vol.clip > 0.0 && vol.clip <= vol.max);
        }
        // The scale doesn't fall below a fifth of the largest it has had, as the waves leave.
        let loud = v.volume(usize::MAX).unwrap().clip;
        v.advance(10_000, None).unwrap();
        let later = v.volume(usize::MAX).unwrap();
        assert!(
            later.clip >= CLIP_MEMORY * loud,
            "{} against {loud}",
            later.clip
        );
    }

    /// The peak after a chunk is the solver's.
    #[test]
    fn reports_the_peak_velocity() {
        let mut v = view();
        assert_eq!(v.peak(), 0.0);
        v.advance(12, None).unwrap();
        assert!(v.peak() > 0.0);
        assert_eq!(v.peak(), v.sim.solver.peak_velocity());
    }

    /// How long a section of a 200 × 200 × 150 grid takes a node at a time and from the
    /// weights of its rows and columns, the model under it once and kept, and the grid's
    /// volume of |v|: `cargo test
    /// --release --lib -- --ignored --nocapture slices_cheaply`.
    #[test]
    #[ignore]
    fn slices_cheaply() {
        let cfg = Config::from_toml(
            &CONFIG
                .replace("points = [24, 20, 16]", "points = [200, 200, 150]")
                .replace("duration = 0.03", "duration = 0.002"),
        )
        .unwrap();
        let mut v = View::new(Simulation::new(&cfg, Path::new(".")).unwrap());
        v.advance(2, None).unwrap();
        let solver = &v.sim.solver;
        let time = |f: &mut dyn FnMut()| {
            let t = std::time::Instant::now();
            for _ in 0..5 {
                f();
            }
            t.elapsed().as_secs_f64() * 1e3 / 5.0
        };
        let snap = Snapshot {
            component: Component::Vz,
            plane: PlaneKind::Xz,
            index: 100,
            every: 1,
            png: false,
            npy: false,
            clip: None,
        };
        let (_, nodes) = snap.nodes(solver);
        let per_node = time(&mut || {
            let values: Vec<f32> = nodes
                .iter()
                .map(|&n| solver.sample(Component::Vz, n))
                .collect();
            std::hint::black_box(values);
        });
        let rows = time(&mut || {
            std::hint::black_box(v.slice("vz", "xz", 100).unwrap());
        });
        println!("vz on 200 × 150 nodes: {per_node:.2} ms a node at a time, {rows:.2} ms by rows");
        let first = time(&mut || {
            v.underlays.clear();
            std::hint::black_box(v.underlay("xz", 100).unwrap());
        });
        let kept = time(&mut || {
            std::hint::black_box(v.underlay("xz", 100).unwrap());
        });
        let section = time(&mut || {
            std::hint::black_box(v.section("vz", "xz", 100, 1.0, Map::Classic).unwrap());
        });
        println!(
            "its model: {first:.2} ms worked out, {kept:.4} ms kept; the picture {section:.2} ms"
        );
        let volume = time(&mut || {
            std::hint::black_box(v.volume(VOLUME_BLOCKS).unwrap());
        });
        let (stride, shape) = volume_blocks(v.sim.solver.grid().n, VOLUME_BLOCKS);
        println!("|v| in {shape:?} blocks of {stride}³ nodes: {volume:.2} ms");
    }

    #[test]
    fn draws_gathers_and_exports_traces() {
        let mut v = view();
        v.advance(10, None).unwrap();
        let f = v.gather("vz", 7, Map::Classic).unwrap();
        assert_eq!((f.width, f.height, f.rgba.len()), (5, 7, 5 * 7 * 4));
        assert!(v.gather("p", 7, Map::Classic).is_err(), "p isn't recorded");
        let bytes = v.traces_npy("vx").unwrap();
        assert!(bytes.starts_with(b"\x93NUMPY"));
        assert_eq!(bytes.len(), 128 + 4 * 5 * v.sim.receivers.samples);
    }

    /// A start and a true model with a faster sphere: two shots, receivers on the surface,
    /// the top held fixed, sampled alike.
    fn inversion_pair(iterations: usize) -> (Config, Config) {
        let config = |sphere: &str, inversion: &str| {
            Config::from_toml(&format!(
                r#"
                [grid]
                points = [24, 20, 18]
                spacing = 10.0
                [time]
                duration = 0.15
                dt = 5e-4
                [boundary]
                pml_width = 4
                pml_vp_max = 2700.0
                [scheme]
                coefficients = "taylor"
                [[model.layer]]
                top = 0.0
                vp = 2400.0
                vs = 1300.0
                rho = 2100.0
                {sphere}
                [[source]]
                position = [80.0, 90.0, 30.0]
                force = [0.0, 0.0, 1e9]
                wavelet = {{ kind = "ricker", frequency = 15.0 }}
                [[source]]
                position = [150.0, 100.0, 30.0]
                force = [1e9, 0.0, 0.0]
                wavelet = {{ kind = "ricker", frequency = 15.0 }}
                [receivers]
                components = ["vx", "vz"]
                [[receivers.line]]
                from = [60.0, 70.0, 0.0]
                to = [170.0, 70.0, 0.0]
                count = 10
                [[receivers.line]]
                from = [60.0, 120.0, 0.0]
                to = [170.0, 120.0, 0.0]
                count = 10
                {inversion}
                "#
            ))
            .unwrap()
        };
        let sphere = "[[model.sphere]]\ncenter = [115.0, 95.0, 100.0]\nradius = 25.0\n\
                      vp = 2600.0\nvs = 1450.0\nrho = 2100.0";
        let inversion = format!(
            "[inversion]\nobserved = \"observed\"\niterations = {iterations}\nfixed_above = 40.0\n\
             memory = 1"
        );
        (config("", &inversion), config(sphere, ""))
    }

    /// With frequency continuation the inversion starts each later stage as a unit of its
    /// own and counts iterations over all of them; asked for none (the page's Gradient), it
    /// stops after the first stage's start.
    #[test]
    fn steps_an_inversion_in_stages() {
        let base = Path::new(".");
        let staged = |extra: &str| {
            let (mut start, truth) = inversion_pair(1);
            let inv = start.inversion.as_mut().unwrap();
            inv.iterations = None;
            inv.stages = toml::from_str::<StagesToml>(extra).unwrap().stage;
            (start, truth)
        };
        let (start, truth) = staged(
            "[[stage]]\nmax_frequency = 10.0\niterations = 1\n\
             [[stage]]\niterations = 1\nmisfit = \"traveltime\"",
        );
        let mut v = InversionView::new(&start, &truth, base).unwrap();
        // Two shots, the start, two iterations and the second stage's start.
        assert_eq!(v.units(), 6);
        let mut stages = vec![v.stage()];
        while v.advance().unwrap() {
            stages.push(v.stage());
            assert!(v.done() <= v.units());
        }
        stages.push(v.stage());
        assert_eq!(
            stages,
            [
                Stage::Observing(0),
                Stage::Observing(1),
                Stage::Starting,
                Stage::Iterating(1),
                Stage::Staging(1),
                Stage::Iterating(2),
                Stage::Done
            ]
        );
        let status = v.status();
        assert_eq!(status["stages"].as_array().unwrap().len(), 2);
        assert_eq!(status["stage_misfits"].as_array().unwrap().len(), 2);
        assert_eq!(status["history"][1]["stage"], 1);
        assert_eq!(status["done"], status["units"]);

        // No iterations: the gradient at the first stage's start.
        let (mut start, truth) =
            staged("[[stage]]\nmax_frequency = 10.0\niterations = 3\n[[stage]]\niterations = 2");
        start.inversion.as_mut().unwrap().iterations = Some(0);
        // The page plans the memory first, which must take it the same way (it refused the
        // iterations beside the stages once).
        crate::memory::estimate_synthetic_inversion(&start, base).unwrap();
        let mut v = InversionView::new(&start, &truth, base).unwrap();
        assert_eq!(v.units(), 3);
        while v.advance().unwrap() {}
        let status = v.status();
        assert_eq!(status["stages"][0]["max_frequency"], 10.0);
        assert!(status["history"].as_array().unwrap().is_empty());
        assert!(v.pictures.gradient.iter().any(Option::is_some));
    }

    /// `[[stage]]` tables, read on their own.
    #[derive(serde::Deserialize)]
    struct StagesToml {
        stage: Vec<StageConfig>,
    }

    /// The inversion goes through its stages a unit at a time, lowers the misfit, draws every
    /// picture, writes what `invert` writes, and holds what the estimate says.
    #[test]
    fn steps_an_inversion_of_synthetic_data() {
        let (start, truth) = inversion_pair(2);
        let base = Path::new(".");
        let mut v = InversionView::new(&start, &truth, base).unwrap();
        assert_eq!((v.units(), v.done()), (5, 0));
        assert!(
            v.pictures
                .section("vs", "descent", "xz", 9, 1.0, Map::Classic)
                .is_err()
        );
        let mut stages = vec![v.stage()];
        while v.advance().unwrap() {
            stages.push(v.stage());
        }
        stages.push(v.stage());
        assert_eq!(
            stages,
            [
                Stage::Observing(0),
                Stage::Observing(1),
                Stage::Starting,
                Stage::Iterating(1),
                Stage::Iterating(2),
                Stage::Done
            ]
        );
        assert!(!v.advance().unwrap(), "nothing left to do");
        let s = v.status();
        assert_eq!(
            (s["stage"].as_str(), s["done"].as_u64()),
            (Some("done"), Some(5))
        );
        let first = s["starting_misfit"].as_f64().unwrap();
        let last = s["misfit"].as_f64().unwrap();
        assert_eq!(s["history"].as_array().unwrap().len(), 2);
        assert!(last < 0.8 * first, "{last} vs {first}");

        // Pictures: the sizes of a wavefield section, models on the start and truth's range.
        let model = v
            .pictures
            .section("vs", "model", "xz", 9, 1.0, Map::Classic)
            .unwrap();
        assert_eq!((model.width, model.height), (23 * 8 + 1, 17 * 8 + 1));
        assert_eq!((model.low, model.clip), (1300.0, 1450.0));
        let truth = v
            .pictures
            .section("vs", "true-update", "xz", 9, 2.0, Map::Classic)
            .unwrap();
        assert_eq!(truth.clip, 75.0, "the largest true change over the gain");
        let update = v
            .pictures
            .section("vs", "update", "xz", 9, 2.0, Map::Classic)
            .unwrap();
        assert_eq!(update.clip, truth.clip, "on the same scale");
        let descent = v
            .pictures
            .section("vp", "descent", "xy", 10, 1.0, Map::Classic)
            .unwrap();
        assert!(descent.clip > 0.0 && descent.low == -descent.clip);
        assert!(
            v.pictures
                .section("rho", "descent", "xz", 9, 1.0, Map::Classic)
                .is_err(),
            "not inverted"
        );
        assert!(
            v.pictures
                .section("vs", "model", "xz", 20, 1.0, Map::Classic)
                .is_err(),
            "y has 20 nodes"
        );
        assert!(
            v.pictures
                .section("vq", "model", "xz", 0, 1.0, Map::Classic)
                .is_err()
        );
        assert!(v.pictures.npy("vs").unwrap().starts_with(b"\x93NUMPY"));

        // The memory planned for it, exactly, with the pictures it holds by now (and L-BFGS's
        // one pair, as full as the plan counts it).
        let planned = crate::memory::estimate_synthetic_inversion(&start, base).unwrap();
        assert_eq!(v.memory_bytes() as u64, planned.peak);

        let dir = std::env::temp_dir().join(format!("vibe-rations-view-{}", std::process::id()));
        v.write_outputs(&dir).unwrap();
        for f in ["vp.npy", "vs.npy", "rho.npy", "inversion.json"] {
            assert!(dir.join(f).is_file(), "{f}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A model that attenuates is inverted on synthetic data as any other. The operator the
    /// two runs share takes the time step of the fastest wave the scheme steps, the one of
    /// infinite frequency, as a run of the faster model does; the misfit falls; and the memory
    /// planned is what it holds, the pictures' models with their 1/Qp and 1/Qs.
    #[test]
    fn inverts_a_model_that_attenuates() {
        let base = Path::new(".");
        // Two iterations, so that the second's gradient is taken with L-BFGS's pair held.
        let (mut start, mut truth) = inversion_pair(2);
        for cfg in [&mut start, &mut truth] {
            (cfg.model.layers[0].qp, cfg.model.layers[0].qs) = (Some(80.0), Some(40.0));
            (cfg.time.dt, cfg.boundary.pml_vp_max) = (None, None);
        }
        let sphere = &mut truth.model.spheres[0];
        (sphere.qp, sphere.qs) = (Some(60.0), Some(30.0));
        let op = crate::inversion::shared_operator(&start, &truth, base).unwrap();
        let alone = Simulation::new(&truth.shot(0).unwrap(), base).unwrap();
        assert_eq!(op.dt, alone.solver.dt(), "the faster model's own time step");
        assert!(op.pml_vp_max > 2600.0, "{}", op.pml_vp_max);
        for cfg in [&mut start, &mut truth] {
            (cfg.time.dt, cfg.time.courant) = (Some(op.dt), None);
            cfg.boundary.pml_vp_max = Some(op.pml_vp_max);
        }
        let mut v = InversionView::new(&start, &truth, base).unwrap();
        while v.advance().unwrap() {}
        let status = v.status();
        let misfit = |key: &str| status[key].as_f64().unwrap();
        assert!(misfit("misfit") < misfit("starting_misfit"), "{status}");
        let planned = crate::memory::estimate_synthetic_inversion(&start, base).unwrap();
        assert_eq!(v.memory_bytes() as u64, planned.peak);
    }

    /// Observed traces sampled at other times than the synthetics are refused at the start.
    #[test]
    fn refuses_a_truth_sampled_otherwise() {
        let (start, mut truth) = inversion_pair(0);
        truth.time.dt = Some(4e-4);
        let mut v = InversionView::new(&start, &truth, Path::new(".")).unwrap();
        v.advance().unwrap();
        v.advance().unwrap();
        let e = format!("{:#}", v.advance().unwrap_err());
        assert!(e.contains("sampl"), "{e}");
        let mut other = truth.clone();
        other.grid.points = [24, 20, 16];
        assert!(InversionView::new(&start, &other, Path::new(".")).is_err());
    }

    #[test]
    fn describes_the_run_with_receiver_positions() {
        let v = view();
        let info = v.info();
        assert_eq!(info["points"], serde_json::json!([24, 20, 16]));
        assert_eq!(
            info["receiver_positions"][4],
            serde_json::json!([180.0, 100.0, 0.0])
        );
        // Four nodes of layer on every side but the free surface's.
        let top = if v.sim.info.free_surface { 0 } else { 4 };
        assert_eq!(
            info["layers"],
            serde_json::json!([[4, 4], [4, 4], [top, 4]])
        );
        // A 20 Hz Ricker centred on its default 1.2 / f0: quiet from 2.7 / f0.
        let until = info["sources_until"].as_f64().unwrap();
        assert!((until - 2.7 / 20.0).abs() < 1e-12, "{until}");
    }

    /// The model under a section, coloured on the page's thread, is an inversion's picture of
    /// the same model: the same nodes, scaled up the same way, the same viridis.
    #[test]
    fn colours_the_model_as_an_inversions_pictures_do() {
        let mut v = view();
        // Every node its own value, so a node out of place would show.
        for p in Parameter::ALL {
            for (m, x) in v
                .sim
                .solver
                .model_mut()
                .values_mut(p)
                .iter_mut()
                .enumerate()
            {
                *x = 1000.0 + (m % 1499) as f32;
            }
        }
        let model = v.sim.solver.model().clone();
        for (plane, index) in [("xz", 10), ("xy", 3), ("yz", 7)] {
            let u = v.underlay(plane, index).unwrap();
            for (p, values) in [
                (Parameter::Vp, &u.vp),
                (Parameter::Vs, &u.vs),
                (Parameter::Rho, &u.rho),
            ] {
                let [lo, hi] = [1000.0, 2500.0];
                let slice = Slice {
                    width: u.width,
                    height: u.height,
                    values: values.clone(),
                };
                let frame = colour_model(&slice, lo, hi);
                let (rgba, width, height) =
                    picture(&model.grid, model.values(p), plane, index, |u| {
                        image::sequential_rgba(u, lo, hi)
                    })
                    .unwrap();
                assert_eq!(
                    (frame.width, frame.height),
                    (width, height),
                    "{plane} {p:?}"
                );
                assert_eq!(frame.rgba, rgba, "{plane} {p:?}");
                assert_eq!((frame.low, frame.clip), (lo, hi));
            }
        }
    }
}
