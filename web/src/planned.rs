//! A run planned on the page before anything is set up: the info `View::info` gives, the model
//! under a plane as `View::underlay` gives it, and the traces as they are at step 0, from the
//! configuration, its plan (`memory::Preview`) and the model files the page holds
//! ([`ModelFiles`]), without building the model or a solver. A page `vibe-rations serve`
//! serves can show a configuration from these, so that the server sets nothing up until Run.
//!
//! The model is never built whole. A plane's nodes are a model of their own: their background
//! (a layered model's values at each depth, from a column one node across that
//! `Model::from_files` builds; a file's values at the plane's nodes, read where they lie in the
//! bytes held) and the spheres, filled in by the model's own `Model::fill_sphere` asked of a
//! model one node in size, its centre moved by the node's place, which leaves every distance
//! the same to the bit. The whole model's ranges, which the shade spans and the info carries,
//! and whether every node is physical come from one pass down the depths in the model's own
//! order, which reads a node only where its values may be new.
//!
//! What it repeats must follow what it repeats, and the tests hold it there bit for bit against
//! a set-up's `View` over every example, every fixture of the page's tests, cases made to trip
//! it and a seeded fuzz: `View::underlay` and the shade `snapshot` gives a section
//! (`FASTER_DARKER`, `LAYER_SHADE`, the absorbing layers' nodes); how `Model::from_files` reads
//! a model's files (the whole grid or a section the same at every y, float32 or float64) and the
//! order it checks a model in, with its words; `Model::validate`'s words; and `RunInfo`, which
//! is a literal here, so that a field added to it fails to compile until it is planned too.

use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use vibe_rations::config::{self, Config, LayerConfig, ModelConfig, PlaneKind, SphereConfig};
use vibe_rations::cpml;
use vibe_rations::grid::Grid;
use vibe_rations::memory::{self, Preview};
use vibe_rations::model::{Files, Model};
use vibe_rations::npy;
use vibe_rations::simd::{Kernels, Subnormals};
use vibe_rations::simulation::{RunInfo, Simulation, SourceInfo};
use vibe_rations::snapshot::{FASTER_DARKER, LAYER_SHADE};
use vibe_rations::source::Mechanism;
use vibe_rations::view::Underlay;

use crate::ModelFiles;

/// The most nodes a plane planned on the page has a model under: 4096 × 4096. A larger one's
/// four arrays would take more than 256 MiB of the page's 4 GiB at once, so it has none until
/// Run sets the run up and the solver sends it.
pub const MOST_NODES: u64 = 1 << 24;

/// The page can't plan a layered model with spheres whose layers alone are refused as
/// unphysical: whether the spheres hide every such node, and which node a set-up would name
/// first if not, only the model built whole can say. The set-up decides, in its own words,
/// where the run is made (a run server's).
#[derive(Debug)]
pub struct ServerDecides(anyhow::Error);

impl std::fmt::Display for ServerDecides {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:#}", self.0)
    }
}

impl std::error::Error for ServerDecides {}

/// A parameter's file as the page holds it: which of the files it is and how many bytes it
/// had, where its values start, whether they are float64 (else float32), and whether it is a
/// section (nz, nx), the same at every y, rather than the whole grid (nz, ny, nx).
#[derive(Clone, Copy, Debug)]
struct Held {
    file: usize,
    len: usize,
    start: usize,
    wide: bool,
    section: bool,
}

impl Held {
    /// Its value at node `[i, j, k]` of `grid`, as `npy` decodes it.
    fn at(&self, files: &[(String, Vec<u8>)], grid: Grid, [i, j, k]: [usize; 3]) -> f32 {
        let [nx, ny, _] = grid.n;
        let at = if self.section {
            k * nx + i
        } else {
            (k * ny + j) * nx + i
        };
        let values = &files[self.file].1[self.start..];
        if self.wide {
            let b = &values[8 * at..8 * at + 8];
            f64::from_le_bytes(b.try_into().expect("8 bytes")) as f32
        } else {
            let b = &values[4 * at..4 * at + 4];
            f32::from_le_bytes(b.try_into().expect("4 bytes"))
        }
    }
}

/// What a plane's nodes hold before the spheres: a layered model's values at each depth (a
/// model one node across and `nz` deep), or vp, vs and ρ's files.
enum Background {
    Column(Model),
    Files([Held; 3]),
}

/// A run of a configuration as a set-up would show it before its first step.
pub struct Planned {
    grid: Grid,
    /// The absorbing layers' nodes at each axis's start and end (`cpml::layer_widths`).
    widths: [(usize, usize); 3],
    background: Background,
    spheres: Vec<SphereConfig>,
    /// vp, vs and ρ's least and largest over every node, as `Model::vp_range` and the others
    /// give them.
    ranges: [[f64; 2]; 3],
    /// Which [`ModelFiles`] it was planned from ([`ModelFiles::id`]).
    files: u64,
    info: serde_json::Value,
    plan: String,
    /// The traces' receivers and samples.
    traces: [usize; 2],
}

impl Planned {
    /// The run `config` describes, its model files from `files`, as a set-up would show it, or
    /// what that set-up would refuse, in its words and in its order: the model first, the
    /// first unphysical node in the model's own order among it, then what its plan refuses.
    /// `plan` is the plan of the same text and files (`plan`'s JSON), if one was made: it is
    /// taken as it is. A layered model with spheres whose layers alone are unphysical is
    /// refused as a [`ServerDecides`].
    pub fn new(config: &str, files: &ModelFiles, plan: Option<&str>) -> Result<Self> {
        let mut planning = Planning::new(config, files, plan, None)?;
        planning.survey(files, usize::MAX)?;
        planning.finish(files)
    }

    /// The info a set-up gives (`View::info`): `RunInfo`'s fields, the receivers' positions,
    /// the absorbing layers and when the sources are quiet. `memory_bytes` and `memory` are
    /// the plan's run's, as a server's set-up records them; the keys only a set-up can fill
    /// (`kernels`, `setup_seconds`, `subnormals`, `device`, a speed, `slabs`) are absent.
    /// Where spheres hide a layer or another sphere, the time step and what follows from it
    /// (`dt`, `dt_stable`, `steps`, `duration`, `samples`, `sample_interval`,
    /// `first_sample_time`, the memory), `slowest_wave`, `points_per_wavelength` and the
    /// warnings are the plan's, which counts what they hide.
    pub fn info(&self) -> &serde_json::Value {
        &self.info
    }

    /// The plan it was made with (`memory::Preview`), as JSON.
    pub fn plan(&self) -> &str {
        &self.plan
    }

    /// The model under `plane` (xy, xz or yz) through node `index`, as `View::underlay` gives
    /// it: its shade, vp, vs and ρ on the plane's nodes, row by row from the top; none for a
    /// plane of more than [`MOST_NODES`]. `files` must be those it was planned from, the same
    /// [`ModelFiles`] unchanged: a model's values are read from them where they lie.
    pub fn underlay(
        &self,
        files: &ModelFiles,
        plane: &str,
        index: usize,
    ) -> Result<Option<Underlay>> {
        self.check_files(files)?;
        let kind = PlaneKind::plane(plane)?;
        let normal = kind.normal().expect("a plane");
        let g = self.grid;
        let n = g.n[normal];
        ensure!(index < n, "plane index {index} is off the grid (0..{n})");
        // Across the picture and down it, as `Snapshot::nodes` lays a section out.
        let (across, down) = match kind {
            PlaneKind::Xy => (0, 1),
            PlaneKind::Xz => (0, 2),
            _ => (1, 2),
        };
        let (width, height) = (g.n[across], g.n[down]);
        if width as u64 * height as u64 > MOST_NODES {
            return Ok(None);
        }
        let len = width * height;
        let (mut vp, mut vs, mut rho) = (vec![0.0; len], vec![0.0; len], vec![0.0; len]);
        let mut probe = Probe::new(g);
        for r in 0..height {
            let mut node = [0; 3];
            node[normal] = index;
            node[down] = r;
            let row = r * width;
            for c in 0..width {
                node[across] = c;
                [vp[row + c], vs[row + c], rho[row + c]] = self.background_at(&files.0, node);
            }
            // In their order, each over those before it, as `Model::from_files` fills them.
            for s in &self.spheres {
                if self.near(s, node, across)
                    && let Some((a, b)) = self.span(&mut probe, s, node, across)
                {
                    let at = row + a..=row + b;
                    vp[at.clone()].fill(s.vp as f32);
                    vs[at.clone()].fill(s.vs as f32);
                    rho[at].fill(s.rho as f32);
                }
            }
        }
        let [lo, hi] = self.ranges[0];
        let span = (hi - lo).max(1e-9);
        let mut shade = Vec::with_capacity(len);
        for r in 0..height {
            for c in 0..width {
                let mut node = [0; 3];
                node[normal] = index;
                node[down] = r;
                node[across] = c;
                let in_layer = (0..3).any(|a| {
                    let (l, h) = self.widths[a];
                    node[a] < l || node[a] >= g.n[a] - h
                });
                let s = 1.0 - FASTER_DARKER * (vp[r * width + c] as f64 - lo) / span;
                shade.push((if in_layer { LAYER_SHADE * s } else { s }) as f32);
            }
        }
        Ok(Some(Underlay {
            width,
            height,
            shade,
            vp,
            vs,
            rho,
        }))
    }

    /// The traces of any component as an `.npy` file, (receivers, samples), as
    /// `View::traces_npy` gives them before the first step: zeros.
    pub fn traces_npy(&self) -> Result<Vec<u8>> {
        let [receivers, samples] = self.traces;
        let count = receivers
            .checked_mul(samples)
            .context("too many traces to hold")?;
        npy::to_bytes(&self.traces, &vec![0.0; count])
    }

    /// Refuses `files` unless they are those it was planned from, where it reads files.
    fn check_files(&self, files: &ModelFiles) -> Result<()> {
        if let Background::Files(held) = &self.background {
            ensure!(
                files.1 == self.files
                    && held
                        .iter()
                        .all(|h| files.0.get(h.file).is_some_and(|(_, b)| b.len() == h.len)),
                "these aren't the model files the run was planned from"
            );
        }
        Ok(())
    }

    /// vp, vs and ρ at `node` before the spheres.
    fn background_at(&self, files: &[(String, Vec<u8>)], node: [usize; 3]) -> [f32; 3] {
        match &self.background {
            Background::Column(m) => [m.vp[node[2]], m.vs[node[2]], m.rho[node[2]]],
            Background::Files(h) => h.map(|h| h.at(files, self.grid, node)),
        }
    }

    /// Whether sphere `s` may hold a node of the row along `axis` through `node`: the row lies
    /// within its radius of its centre along both other axes, and a node more for rounding.
    fn near(&self, s: &SphereConfig, node: [usize; 3], axis: usize) -> bool {
        (0..3).filter(|&a| a != axis).all(|a| {
            let h = self.grid.h[a];
            (node[a] as f64 * h - s.center[a]).abs() <= s.radius + h
        })
    }

    /// The first and last nodes of the row along `axis` through `node` that sphere `s` holds,
    /// if any: an unbroken run, since a node's distance from the centre, rounded as it is,
    /// only falls and then only rises along a row. Whether it holds a node is the model's own
    /// `Model::fill_sphere`'s answer ([`Probe`]).
    fn span(
        &self,
        probe: &mut Probe,
        s: &SphereConfig,
        node: [usize; 3],
        axis: usize,
    ) -> Option<(usize, usize)> {
        let n = self.grid.n[axis];
        let mut at = node;
        let mut holds = |i: usize| {
            at[axis] = i;
            probe.holds(s, at)
        };
        // The node nearest the centre along the row is the nearest of all: one of these.
        let x = (s.center[axis] / self.grid.h[axis]).floor();
        let last = (n - 1) as f64;
        let near = [x - 1.0, x, x + 1.0, x + 2.0].map(|c| c.clamp(0.0, last) as usize);
        let inside = near.into_iter().find(|&i| holds(i))?;
        let (mut a, mut b) = (0, inside);
        while a < b {
            let m = (a + b) / 2;
            if holds(m) { b = m } else { a = m + 1 }
        }
        let first = a;
        let (mut a, mut b) = (inside, n - 1);
        while a < b {
            let m = (a + b).div_ceil(2);
            if holds(m) { a = m } else { b = m - 1 }
        }
        Some((first, a))
    }

    /// The model's least and largest vp, vs and ρ over `depths` (into `lo` and `hi`), from a
    /// pass down them in the model's own order (x fastest), refusing an unphysical node as
    /// `Model::validate` does, at the first such node. A node is read only where its values
    /// may be new: a layered model's background once a depth, where it first shows; a
    /// section's once a row a depth, where no sphere reaches, and before such a row the rows a
    /// sphere reaches whole; each sphere, where it first holds a node after those after it
    /// have filled theirs (`owned`: whether it has, over the depths before too). Every node of
    /// a whole grid's files is read.
    fn survey(
        &self,
        files: &[(String, Vec<u8>)],
        depths: std::ops::Range<usize>,
        owned: &mut [bool],
        lo: &mut [f32; 3],
        hi: &mut [f32; 3],
    ) -> Result<()> {
        let g = self.grid;
        let [nx, ny, _] = g.n;
        let mut take = |v: [f32; 3], [i, j, k]: [usize; 3]| -> Result<()> {
            let [vp, vs, rho] = v;
            let physical = vp.is_finite()
                && vs.is_finite()
                && rho.is_finite()
                && vp > 0.0
                && vs >= 0.0
                && rho > 0.0
                && 3.0 * vp * vp > 4.0 * vs * vs;
            ensure!(
                physical,
                "unphysical model at node ({i}, {j}, {k}): vp {vp}, vs {vs}, rho {rho}"
            );
            for p in 0..3 {
                lo[p] = lo[p].min(v[p]);
                hi[p] = hi[p].max(v[p]);
            }
            Ok(())
        };
        let layered = matches!(self.background, Background::Column(_));
        // A layered model's background is one a depth and a section's one row a depth, the
        // same at every y: once taken whole at a depth, it is all taken there.
        let once = layered
            || matches!(&self.background, Background::Files(h) if h.iter().all(|h| h.section));
        let mut probe = Probe::new(g);
        // The sphere (from 1) that holds each node of a row, 0 for none.
        let mut owner = vec![0u32; nx];
        let (mut reach, mut spans) = (Vec::new(), Vec::new());
        for k in depths {
            reach.clear();
            reach.extend((0..self.spheres.len()).filter(|&s| {
                let s = &self.spheres[s];
                (k as f64 * g.h[2] - s.center[2]).abs() <= s.radius + g.h[2]
            }));
            if layered && reach.is_empty() {
                take(self.background_at(files, [0, 0, k]), [0, 0, k])?;
                continue;
            }
            // Whether the depth's background has been taken whole.
            let mut taken = false;
            for j in 0..ny {
                spans.clear();
                for &s in &reach {
                    let sphere = &self.spheres[s];
                    if self.near(sphere, [0, j, k], 0)
                        && let Some((a, b)) = self.span(&mut probe, sphere, [0, j, k], 0)
                    {
                        spans.push((s, a, b));
                    }
                }
                if spans.is_empty() {
                    if !(once && taken) {
                        taken = true;
                        let row = if layered { 0..1 } else { 0..nx };
                        for i in row {
                            take(self.background_at(files, [i, j, k]), [i, j, k])?;
                        }
                    }
                    continue;
                }
                let from = spans.iter().map(|&(_, a, _)| a).min().expect("a span");
                let to = spans.iter().map(|&(_, _, b)| b).max().expect("a span");
                owner[from..=to].fill(0);
                for &(s, a, b) in &spans {
                    owner[a..=b].fill(s as u32 + 1);
                }
                // A layered model's background shows before the spheres' runs if they leave
                // the row's first node, else at the first node they leave, and is taken whole
                // there: only their runs and the node after them are read. A section's is
                // read where it shows until a row has taken it whole, then only the runs.
                if layered && from > 0 && !taken {
                    taken = true;
                    take(self.background_at(files, [0, j, k]), [0, j, k])?;
                }
                let nodes = match (layered, once && taken) {
                    (true, _) => from..(to + 2).min(nx),
                    (false, true) => from..to + 1,
                    (false, false) => 0..nx,
                };
                for i in nodes {
                    let mark = if (from..=to).contains(&i) {
                        owner[i]
                    } else {
                        0
                    };
                    if mark == 0 {
                        if !(once && taken) {
                            taken = layered;
                            take(self.background_at(files, [i, j, k]), [i, j, k])?;
                        }
                    } else {
                        let s = mark as usize - 1;
                        if !owned[s] {
                            owned[s] = true;
                            let sp = &self.spheres[s];
                            take([sp.vp as f32, sp.vs as f32, sp.rho as f32], [i, j, k])?;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// A run being planned ([`Planned::new`] a part at a time): made with everything but the
/// survey of its model and the plan, so that the survey, which reads every node of a whole
/// grid's files, can be made a few depths at a time ([`Planning::survey`]) with a page
/// answering between, before [`Planning::finish`] makes the plan and the info. In pieces of
/// any size it gives what it gives whole, bit for bit, and refuses at the same node in the
/// same words: what a survey carries from one depth to the next is here.
pub struct Planning {
    cfg: Config,
    plan: Option<String>,
    planned: Planned,
    /// The next depth to survey.
    depth: usize,
    /// vp, vs and ρ's least and largest so far.
    lo: [f32; 3],
    hi: [f32; 3],
    /// Whether each sphere's values have been taken.
    owned: Vec<bool>,
    /// The ranges once surveyed, or as given.
    ranges: Option<[[f64; 2]; 3]>,
}

impl Planning {
    /// [`Planned::new`]'s checks before the survey, in its order and words: the
    /// configuration, the grid, the model's layers or files, its spheres. `ranges`, if given,
    /// are those a survey of the same text and files found ([`Planning::ranges`]), taken as
    /// they are: there is nothing more to survey.
    pub fn new(
        config: &str,
        files: &ModelFiles,
        plan: Option<&str>,
        ranges: Option<[[f64; 2]; 3]>,
    ) -> Result<Self> {
        let cfg = Config::from_toml(config)?;
        let grid = Simulation::grid(&cfg)?;
        let b = &cfg.boundary;
        let widths = cpml::layer_widths(&grid, b.pml_width, b.free_surface);
        let model = &cfg.model;
        let background = match (&model.files, model.layers.is_empty()) {
            (Some(_), false) => bail!("the model takes either layers or files, not both"),
            (None, true) => bail!("the model needs [[model.layer]]s or [model.files]"),
            (None, false) => Background::Column(column(grid, model)?),
            (Some(names), true) => Background::Files(read(grid, names, &files.0)?),
        };
        check_spheres(grid, model)?;
        let planned = Planned {
            grid,
            widths,
            background,
            spheres: model.spheres.clone(),
            ranges: [[0.0; 2]; 3],
            files: files.1,
            info: serde_json::Value::Null,
            plan: String::new(),
            traces: [0; 2],
        };
        Ok(Planning {
            owned: vec![false; planned.spheres.len()],
            depth: if ranges.is_some() { grid.n[2] } else { 0 },
            cfg,
            plan: plan.map(str::to_string),
            planned,
            lo: [f32::INFINITY; 3],
            hi: [f32::NEG_INFINITY; 3],
            ranges,
        })
    }

    /// The depths surveyed, and how many there are.
    pub fn surveyed(&self) -> [usize; 2] {
        [self.depth, self.planned.grid.n[2]]
    }

    /// Surveys up to `depths` depths more, refusing an unphysical node as the whole survey
    /// would, there and in its words; after a refusal it is done with. Whether every depth is
    /// surveyed. `files` must be those it was made with.
    pub fn survey(&mut self, files: &ModelFiles, depths: usize) -> Result<bool> {
        self.planned.check_files(files)?;
        let nz = self.planned.grid.n[2];
        let to = self.depth.saturating_add(depths).min(nz);
        if self.depth < to {
            let (lo, hi) = (&mut self.lo, &mut self.hi);
            self.planned
                .survey(&files.0, self.depth..to, &mut self.owned, lo, hi)?;
            self.depth = to;
        }
        if self.depth == nz && self.ranges.is_none() {
            self.ranges = Some(std::array::from_fn(|p| {
                [self.lo[p] as f64, self.hi[p] as f64]
            }));
        }
        Ok(self.ranges.is_some())
    }

    /// vp, vs and ρ's least and largest over every node, once surveyed.
    pub fn ranges(&self) -> Option<[[f64; 2]; 3]> {
        self.ranges
    }

    /// The run planned, once surveyed: then the plan, if none was given, and the info.
    pub fn finish(self, files: &ModelFiles) -> Result<Planned> {
        let ranges = self.ranges.context("the model hasn't been surveyed yet")?;
        let Planning {
            cfg,
            plan,
            mut planned,
            ..
        } = self;
        planned.ranges = ranges;
        let (preview, plan) = match plan {
            Some(plan) => (
                serde_json::from_str::<Preview>(&plan).context("the plan must be plan's JSON")?,
                plan,
            ),
            None => {
                let preview = memory::preview(&cfg, Files::Memory(&files.0))?;
                let plan = serde_json::to_string(&preview)?;
                (preview, plan)
            }
        };
        let (grid, widths) = (planned.grid, planned.widths);
        planned.info = info(&cfg, &preview, grid, widths, ranges)?;
        planned.plan = plan;
        planned.traces = [preview.receivers, preview.samples];
        Ok(planned)
    }
}

/// A layered model's values at each depth: a model one node across, as `Model::from_files`
/// builds it without the spheres. Refused as the set-up refuses its layers; where the layers
/// alone are unphysical and there are spheres, the set-up's words are its sphere checks' if
/// they fail, which come first, and the set-up's to say otherwise ([`ServerDecides`]).
fn column(grid: Grid, model: &ModelConfig) -> Result<Model> {
    let column = Grid {
        n: [1, 1, grid.n[2]],
        ..grid
    };
    let layers = ModelConfig {
        spheres: Vec::new(),
        ..model.clone()
    };
    let refused = match Model::from_files(column, &layers, Files::Memory(&[])) {
        Ok(model) => return Ok(model),
        Err(e) => e,
    };
    // The layers read, so it is the column's nodes that are refused.
    let read = Model::extremes_in(column, &layers, Files::Memory(&[]), None).is_ok();
    if model.spheres.is_empty() || !read {
        return Err(refused);
    }
    check_spheres(grid, model)?;
    Err(ServerDecides(refused).into())
}

/// Where vp, vs and ρ's files hold their values, read as `Model::from_files` reads them, in
/// its order and words: vp, vs, the quality factors' and each node's quality factors, then
/// ρ.
fn read(grid: Grid, names: &config::ModelFiles, files: &[(String, Vec<u8>)]) -> Result<[Held; 3]> {
    let held = |name: &Path| -> Result<Held> {
        let file = files
            .iter()
            .position(|(n, _)| Path::new(n) == name)
            .with_context(|| format!("{} wasn't given", name.display()))?;
        let bytes = &files[file].1;
        let shape = npy::shape_in(bytes).with_context(|| format!("reading {}", name.display()))?;
        let [nx, _, nz] = grid.n;
        let section = if shape == grid.shape() {
            false
        } else if shape == [nz, nx] {
            true
        } else {
            bail!(
                "{} has shape {shape:?}; the grid needs (nz, ny, nx) = {:?}, or (nz, nx) = {:?} \
                 for a section the same at every y",
                name.display(),
                grid.shape(),
                [nz, nx]
            )
        };
        // After the preamble and the header, as the format's version puts them (1: a 2-byte
        // length, 2 and 3: a 4-byte one); `shape_in` has checked that exactly the values the
        // header announces follow, 4 or 8 bytes each.
        let start = match bytes[6] {
            1 => 10 + u16::from_le_bytes([bytes[8], bytes[9]]) as usize,
            _ => 12 + u32::from_le_bytes(bytes[8..12].try_into()?) as usize,
        };
        let count: u64 = shape.iter().map(|&n| n as u64).product();
        Ok(Held {
            file,
            len: bytes.len(),
            start,
            wide: (bytes.len() - start) as u64 == 8 * count,
            section,
        })
    };
    let (vp, vs) = (held(&names.vp)?, held(&names.vs)?);
    let qp = names.qp.as_deref().map(held).transpose()?;
    let qs = names.qs.as_deref().map(held).transpose()?;
    if qp.is_some() || qs.is_some() {
        check_losses(grid, files, [vp, vs], [qp, qs])?;
    }
    Ok([vp, vs, held(&names.rho)?])
}

/// Each node's quality factors from files, checked against its speeds as `Model::from_files`
/// checks them, in the model's order: by a model one node in size with them
/// (`Model::attenuating`), each set of values once in a row.
fn check_losses(
    grid: Grid,
    files: &[(String, Vec<u8>)],
    [vp, vs]: [Held; 2],
    [qp, qs]: [Option<Held>; 2],
) -> Result<()> {
    let [nx, ny, nz] = grid.n;
    let dot = Grid {
        n: [1, 1, 1],
        ..grid
    };
    // Files of sections are the same at every y: the first row of a depth is every row's.
    let sections = [Some(vp), Some(vs), qp, qs]
        .iter()
        .flatten()
        .all(|h| h.section);
    let rows = if sections { 1 } else { ny };
    let mut last = None;
    for k in 0..nz {
        for j in 0..rows {
            for i in 0..nx {
                let node = [i, j, k];
                let [p, s] = [vp, vs].map(|h| h.at(files, grid, node));
                let [lp, ls] = [qp, qs].map(|h| h.map(|h| h.at(files, grid, node)));
                let key = [Some(p), Some(s), lp, ls].map(|v| v.map(f32::to_bits));
                if last == Some(key) {
                    continue;
                }
                Model::homogeneous(dot, p as f64, s as f64, 0.0)
                    .attenuating(lp.map(f64::from), ls.map(f64::from))
                    .with_context(|| format!("at node {node:?}"))?;
                last = Some(key);
            }
        }
    }
    Ok(())
}

/// What `Model::from_files` checks of the spheres before the model is validated: each one's
/// radius, and in a model that attenuates its quality factors, against its speeds. Those are
/// asked of a model one node in size that attenuates, with the sphere holding no node of it.
fn check_spheres(grid: Grid, model: &ModelConfig) -> Result<()> {
    let attenuates = model.attenuates();
    for s in &model.spheres {
        ensure!(s.radius > 0.0, "a sphere's radius must be positive");
        if !attenuates {
            continue;
        }
        let dot = Grid {
            n: [1, 1, 1],
            ..grid
        };
        let probe = ModelConfig {
            layers: vec![LayerConfig {
                top: 0.0,
                vp: 2000.0,
                vs: 1000.0,
                rho: 2000.0,
                qp: None,
                qs: Some(100.0),
            }],
            files: None,
            spheres: vec![SphereConfig {
                center: [f64::MAX; 3],
                radius: f64::MIN_POSITIVE,
                ..s.clone()
            }],
            interfaces: model.interfaces,
        };
        Model::from_files(dot, &probe, Files::Memory(&[]))?;
    }
    Ok(())
}

/// The info `View::info` gives a set-up of `cfg` ([`Planned::info`]), from its plan `p` and
/// the model's `ranges`.
fn info(
    cfg: &Config,
    p: &Preview,
    grid: Grid,
    widths: [(usize, usize); 3],
    ranges: [[f64; 2]; 3],
) -> Result<serde_json::Value> {
    let place = |position: [f64; 3], what: &str| -> Result<[f64; 3]> {
        let point = grid
            .coordinates(position)
            .with_context(|| format!("{what} at {position:?} is off the grid"))?;
        Ok(std::array::from_fn(|a| point[a] * grid.h[a]))
    };
    let (mut sources, mut until) = (Vec::new(), 0.0f64);
    for s in &cfg.sources {
        let wavelet = s.wavelet.wavelet()?;
        until = until.max(wavelet.quiet_after());
        sources.push(SourceInfo {
            position: place(s.position, "source")?,
            mechanism: match s.mechanism()? {
                Mechanism::Moment(m) => format!("moment tensor {m:?}"),
                Mechanism::Force(f) => format!("force {f:?}"),
            },
            dominant_frequency: wavelet.dominant_frequency(),
        });
    }
    let b = &cfg.boundary;
    let run = RunInfo {
        points: p.points,
        spacing: p.spacing,
        extent: p.extent,
        vp_range: ranges[0],
        vs_range: ranges[1],
        rho_range: ranges[2],
        dt: p.dt,
        dt_stable: p.dt_stable,
        steps: p.steps,
        duration: p.duration,
        max_frequency: p.max_frequency,
        slowest_wave: p.slowest_wave,
        points_per_wavelength: p.points_per_wavelength,
        pml_width: b.pml_width,
        free_surface: b.free_surface,
        order: p.order,
        remove_time_dispersion: p.remove_time_dispersion,
        coefficients: p.coefficients,
        band: p.band,
        attenuation: p.attenuation.clone(),
        // The set-up's alone, taken out below.
        kernels: Kernels::chosen(),
        subnormals: Subnormals::Kept,
        device: None,
        setup_seconds: None,
        speed: None,
        // In 64 bits, below: the page's WebAssembly is 32-bit.
        memory_bytes: 0,
        memory: p.memory.run.clone(),
        sources,
        receivers: p.receivers,
        components: p.components.clone(),
        first_sample_time: 0.5 * p.dt,
        sample_interval: p.sample_interval,
        samples: p.samples,
        snapshots: cfg.snapshots.len(),
        slabs: None,
        warnings: p.warnings.clone(),
    };
    let mut info = serde_json::to_value(&run)?;
    let fields = info.as_object_mut().context("RunInfo is an object")?;
    fields.remove("kernels");
    fields.insert("memory_bytes".into(), p.memory.run.peak.into());
    let receivers = cfg
        .receivers
        .positions()?
        .into_iter()
        .map(|r| place(r, "receiver"))
        .collect::<Result<Vec<_>>>()?;
    fields.insert("receiver_positions".into(), serde_json::json!(receivers));
    let layers: Vec<[usize; 2]> = widths.iter().map(|&(l, h)| [l, h]).collect();
    fields.insert("layers".into(), serde_json::json!(layers));
    fields.insert("sources_until".into(), serde_json::json!(until));
    Ok(info)
}

/// Asks the model's own `Model::fill_sphere` whether a sphere holds a node, of a model one
/// node in size at the grid's origin: the sphere's centre moved by the node's place, which
/// leaves its distance from the node the same to the bit (0 less (c − i·h) is i·h − c
/// exactly).
struct Probe {
    dot: Model,
    h: [f64; 3],
}

impl Probe {
    fn new(g: Grid) -> Self {
        Probe {
            dot: Model::homogeneous(Grid { n: [1, 1, 1], ..g }, 0.0, 0.0, 0.0),
            h: g.h,
        }
    }

    fn holds(&mut self, s: &SphereConfig, node: [usize; 3]) -> bool {
        self.dot.vp[0] = 0.0;
        let centre = std::array::from_fn(|a| s.center[a] - node[a] as f64 * self.h[a]);
        self.dot.fill_sphere(centre, s.radius, [1.0, 0.0, 0.0]);
        self.dot.vp[0] == 1.0
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use vibe_rations::view::View;

    type Pairs = Vec<(String, Vec<u8>)>;

    /// What `ModelFiles` the page would hold of `pairs`.
    fn held(pairs: &[(String, Vec<u8>)]) -> ModelFiles {
        let mut files = ModelFiles::new();
        for (name, bytes) in pairs {
            files.add(name.clone(), bytes.clone());
        }
        files
    }

    /// The nodes along an axis of `n` to look at: every one up to 64, else the ends, the
    /// absorbing layers' edges (`lo`, `hi` nodes) and a spread between.
    fn indices(n: usize, (lo, hi): (usize, usize)) -> Vec<usize> {
        if n <= 64 {
            return (0..n).collect();
        }
        let mut v = vec![0, 1, 2, n / 2, n - 3, n - 2, n - 1];
        for x in [
            lo.saturating_sub(1),
            lo,
            lo + 1,
            n - hi - 1,
            n - hi,
            n - hi + 1,
        ] {
            v.push(x.min(n - 1));
        }
        v.extend((1..16).map(|t| t * n / 16));
        v.sort();
        v.dedup();
        v
    }

    /// The keys a set-up's info may have that a planned one hasn't: what only setting a run
    /// up, or running it, can say.
    const SET_UP_ONLY: [&str; 12] = [
        "kernels",
        "setup_seconds",
        "subnormals",
        "device",
        "slabs",
        "wall_seconds",
        "cell_updates",
        "forward_runs",
        "mcells_per_second",
        "threads",
        "finished",
        "shared",
    ];

    /// The info's fields that are the plan's and may differ from a set-up's: the time step
    /// and what follows from it, the slowest wave, how well the grid samples it and the band
    /// optimised coefficients are made for it, and the warnings. The plan takes them from
    /// every layer and every sphere that holds a node, those that others hide too, and an
    /// elastic sphere's speeds as the configuration gives them, where the model holds them in
    /// single precision (`Model::extremes_in`).
    const THE_PLANS: [&str; 13] = [
        "dt",
        "dt_stable",
        "steps",
        "duration",
        "samples",
        "sample_interval",
        "first_sample_time",
        "memory_bytes",
        "memory",
        "slowest_wave",
        "points_per_wavelength",
        "band",
        "warnings",
    ];

    /// `text` planned against it set up: the model under every plane through each node in
    /// [`indices`] (every plane of a 2D grid too) bit for bit, and the traces byte for byte;
    /// the info's fields that differ, every one a set-up's info has but [`SET_UP_ONLY`].
    fn check(name: &str, text: &str, files: &[(String, Vec<u8>)]) -> BTreeSet<String> {
        in_pieces(name, text, files);
        let given = held(files);
        let planned = Planned::new(text, &given, None).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        let cfg = Config::from_toml(text).unwrap();
        let sim = Simulation::with_files(&cfg, Files::Memory(files))
            .unwrap_or_else(|e| panic!("{name}: {e:#}"));
        let mut view = View::new(sim);
        let bits = |v: &[f32]| v.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        let n = planned.grid.n;
        for (plane, normal) in [("xy", 2), ("xz", 1), ("yz", 0)] {
            for index in indices(n[normal], planned.widths[normal]) {
                let a = planned.underlay(&given, plane, index).unwrap().unwrap();
                let b = view.underlay(plane, index).unwrap();
                assert_eq!(
                    (a.width, a.height),
                    (b.width, b.height),
                    "{name} {plane} {index}"
                );
                for (part, x, y) in [
                    ("shade", &a.shade, &b.shade),
                    ("vp", &a.vp, &b.vp),
                    ("vs", &a.vs, &b.vs),
                    ("rho", &a.rho, &b.rho),
                ] {
                    assert!(bits(x) == bits(y), "{name}: {part} under {plane} {index}");
                }
            }
        }
        let info = view.info();
        // Of the plan's samples where it counts another time step (`THE_PLANS`).
        let traces = planned.traces_npy().unwrap();
        if planned.info()["samples"] == info["samples"] {
            for c in &cfg.receivers.components {
                let npy = view.traces_npy(c.name()).unwrap();
                assert!(traces == npy, "{name}: {c:?}'s traces aren't the set-up's");
            }
        } else {
            let (shape, _) = npy::parse(&traces).unwrap();
            assert_eq!(shape, planned.traces, "{name}");
        }
        let (planned, set_up) = (
            planned.info().as_object().unwrap(),
            info.as_object().unwrap(),
        );
        for key in set_up.keys() {
            let ours = planned.contains_key(key) || SET_UP_ONLY.contains(&key.as_str());
            assert!(ours, "{name}: the planned info lacks {key}");
        }
        let mut differ = BTreeSet::new();
        for (key, value) in planned {
            let theirs = set_up.get(key);
            assert!(theirs.is_some(), "{name}: a set-up's info has no {key}");
            if theirs != Some(value) {
                differ.insert(key.clone());
            }
        }
        differ
    }

    /// `text` planned with its survey made a few depths at a time (one, two, three, one…)
    /// against it planned whole: the same ranges to the bit, the same info and plan, or the
    /// same refusal in the same words; and made again from the ranges it found, with nothing
    /// to survey, the same info.
    fn in_pieces(name: &str, text: &str, files: &[(String, Vec<u8>)]) {
        let given = held(files);
        let whole = Planned::new(text, &given, None);
        let pieced = (|| {
            let mut planning = Planning::new(text, &given, None, None)?;
            let mut piece = 0;
            while !planning.survey(&given, piece % 3 + 1)? {
                piece += 1;
            }
            planning.finish(&given)
        })();
        match (whole, pieced) {
            (Ok(a), Ok(b)) => {
                let bits = |p: &Planned| p.ranges.map(|r| r.map(f64::to_bits));
                assert_eq!(bits(&a), bits(&b), "{name}: the ranges");
                assert_eq!(
                    a.info().to_string(),
                    b.info().to_string(),
                    "{name}: the info"
                );
                assert_eq!(a.plan(), b.plan(), "{name}: the plan");
                let again = Planning::new(text, &given, Some(a.plan()), Some(a.ranges)).unwrap();
                let [at, of] = again.surveyed();
                assert_eq!(at, of, "{name}: surveyed again");
                let again = again.finish(&given).unwrap();
                assert_eq!(a.info().to_string(), again.info().to_string(), "{name}");
            }
            (Err(a), Err(b)) => assert_eq!(format!("{a:#}"), format!("{b:#}"), "{name}"),
            (a, b) => panic!(
                "{name}: whole {:?}, in pieces {:?}",
                a.err().map(|e| format!("{e:#}")),
                b.err().map(|e| format!("{e:#}"))
            ),
        }
    }

    /// The configurations in `dir`, by path, with the model files each names, read from
    /// there (none where one isn't).
    fn configurations(dir: &Path) -> Vec<(String, String, Option<Pairs>)> {
        let mut found: Vec<PathBuf> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "toml"))
            .collect();
        found.sort();
        let read = |text: &str| -> Option<Pairs> {
            let cfg = Config::from_toml(text).unwrap();
            let names = cfg.model.file_paths();
            names
                .map(|n| {
                    Some((
                        n.to_string_lossy().into_owned(),
                        fs::read(dir.join(n)).ok()?,
                    ))
                })
                .collect()
        };
        found
            .into_iter()
            .map(|path| {
                let text = fs::read_to_string(&path).unwrap();
                let files = read(&text);
                (path.display().to_string(), text, files)
            })
            .collect()
    }

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
    }

    /// Every example and every configuration of the page's end-to-end tests is planned as it
    /// sets up, its info whole: none of them hides a layer or a sphere. The Marmousi2
    /// examples only once `just marmousi2` has made their files, which a fresh checkout
    /// (CI's) hasn't got; every fixture has what it names.
    #[test]
    fn plans_every_example_and_fixture_as_it_sets_up() {
        for dir in ["examples", "web/e2e/fixtures"] {
            for (name, text, files) in configurations(&root().join(dir)) {
                let Some(files) = files else {
                    assert!(
                        dir == "examples" && name.contains("marmousi2"),
                        "{name}: its model files are missing"
                    );
                    eprintln!("{name}: no model files; `just marmousi2` makes them");
                    continue;
                };
                let differ = check(&name, &text, &files);
                assert!(differ.is_empty(), "{name}: the info's {differ:?} differ");
            }
        }
    }

    /// Marmousi2's studies, from its files, once for each grid, boundary and model among
    /// them; none until `just marmousi2` has made the files.
    #[test]
    fn plans_marmousi2_as_it_sets_up() {
        let mut seen = BTreeSet::new();
        for (name, text, files) in configurations(&root().join("examples/marmousi2")) {
            let Some(files) = files else {
                eprintln!("{name}: no model files; `just marmousi2` makes them");
                continue;
            };
            let cfg = Config::from_toml(&text).unwrap();
            let model = toml::to_string(&cfg.model).unwrap();
            if seen.insert(format!("{:?} {:?} {model}", cfg.grid, cfg.boundary)) {
                let differ = check(&name, &text, &files);
                assert!(differ.is_empty(), "{name}: the info's {differ:?} differ");
            }
        }
        eprintln!("{} of Marmousi2's planned as they set up", seen.len());
    }

    // Cases made to trip the planner, after those its prototype was checked on: spheres whose
    // edges pass through nodes, nested, off the grid, holding no node or hiding a layer;
    // model files of every shape and kind; refusals of every kind, in their order.

    /// A configuration's text: a grid (`3d` 41 × 37 × 33 nodes, `2d` 61 × 1 × 41, `files`
    /// 41 × 21 × 31, all 10 m apart; `+` for a free surface), the model `model` writes, a
    /// source in the middle and a line of nine receivers.
    fn case(grid: &str, words: &str) -> String {
        let (points, pml, source, from, to) = match grid.trim_end_matches('+') {
            "3d" => (
                "[41, 37, 33]",
                6,
                "[200.0, 180.0, 160.0]",
                "[80.0, 180.0, 0.0]",
                "[320.0, 180.0, 0.0]",
            ),
            "2d" => (
                "[61, 1, 41]",
                8,
                "[300.0, 0.0, 200.0]",
                "[100.0, 0.0, 0.0]",
                "[500.0, 0.0, 0.0]",
            ),
            _ => (
                "[41, 21, 31]",
                5,
                "[200.0, 100.0, 150.0]",
                "[80.0, 100.0, 50.0]",
                "[320.0, 100.0, 50.0]",
            ),
        };
        let free = grid.ends_with('+');
        format!(
            "[grid]\npoints = {points}\nspacing = 10.0\n[time]\nduration = 0.05\n[boundary]\n\
             pml_width = {pml}\nfree_surface = {free}\n{}[[source]]\nposition = {source}\n\
             explosion = 1e12\nwavelet = {{ kind = \"ricker\", frequency = 25.0 }}\n\
             [receivers]\ncomponents = [\"vz\"]\n[[receivers.line]]\nfrom = {from}\n\
             to = {to}\ncount = 9\n",
            model(words)
        )
    }

    /// A model's TOML from lines of words, `;` between them: `nodes` (interfaces at the
    /// nodes), `layer top vp vs rho [qp qs]`, `sphere x y z radius vp vs rho [qp qs]` (`-`
    /// for a quality factor left out) and `files vp vs rho [qp qs]` (`-` for none).
    fn model(words: &str) -> String {
        let float = |w: &str| -> String {
            let v: f64 = w.parse().unwrap();
            if v.is_nan() {
                "nan".into()
            } else {
                format!("{v:?}")
            }
        };
        let mut toml = String::new();
        for line in words.split(';').map(str::trim).filter(|l| !l.is_empty()) {
            let w: Vec<&str> = line.split_whitespace().collect();
            let (table, keys): (&str, &[&str]) = match w[0] {
                "nodes" => {
                    toml += "[model]\ninterfaces = \"nodes\"\n";
                    continue;
                }
                "layer" => ("[[model.layer]]", &["top", "vp", "vs", "rho", "qp", "qs"]),
                "sphere" => (
                    "[[model.sphere]]",
                    &["x", "y", "z", "radius", "vp", "vs", "rho", "qp", "qs"],
                ),
                _ => ("[model.files]", &["vp", "vs", "rho", "qp", "qs"]),
            };
            toml += table;
            toml.push('\n');
            for (key, value) in keys.iter().zip(&w[1..]) {
                match (*key, *value) {
                    (_, "-") | ("y" | "z", _) => {}
                    ("x", _) => {
                        toml += &format!(
                            "center = [{}, {}, {}]\n",
                            float(w[1]),
                            float(w[2]),
                            float(w[3])
                        )
                    }
                    _ if w[0] == "files" => toml += &format!("{key} = \"{value}\"\n"),
                    _ => toml += &format!("{key} = {}\n", float(value)),
                }
            }
        }
        toml
    }

    /// An `.npy` file of `shape` holding `values`, float64 if `wide`, with a header of format
    /// version `version` (1: a 2-byte length; 2 and 3: a 4-byte one).
    fn npy_file(shape: &[usize], values: &[f64], wide: bool, version: u8) -> Vec<u8> {
        let dims: Vec<String> = shape.iter().map(usize::to_string).collect();
        let descr = if wide { "<f8" } else { "<f4" };
        let mut dict = format!(
            "{{'descr': '{descr}', 'fortran_order': False, 'shape': ({}), }}",
            dims.join(", ")
        );
        let start = if version == 1 { 10 } else { 12 };
        dict += &" ".repeat((64 - (start + dict.len() + 1) % 64) % 64);
        dict.push('\n');
        let mut bytes = b"\x93NUMPY".to_vec();
        bytes.extend([version, 0]);
        match version {
            1 => bytes.extend((dict.len() as u16).to_le_bytes()),
            _ => bytes.extend((dict.len() as u32).to_le_bytes()),
        }
        bytes.extend(dict.as_bytes());
        for &v in values {
            match wide {
                true => bytes.extend(v.to_le_bytes()),
                false => bytes.extend((v as f32).to_le_bytes()),
            }
        }
        bytes
    }

    /// The model files the cases name: on the `files` grid, water above a surface dipping
    /// along x and y over rock whose speeds rise with depth, x and y, with -0.0 for the
    /// water's vs, and quality factors (qs infinite in the water); whole grids and sections
    /// (j = 0), float32 and float64, with headers of each version; a ρ with a node made
    /// unphysical, whole and as a section, and a qs with a quality factor too low.
    fn case_files() -> Pairs {
        let (nx, ny, nz) = (41, 21, 31);
        let mut a: [Vec<f64>; 5] = Default::default();
        for k in 0..nz {
            for j in 0..ny {
                for i in 0..nx {
                    let (x, y, z) = (10.0 * i as f64, 10.0 * j as f64, 10.0 * k as f64);
                    let water = z < 40.0 + 0.2 * x - 0.1 * y;
                    let vp = if water {
                        1500.0
                    } else {
                        2000.0 + 4.0 * z + 0.5 * x + 1.5 * y
                    };
                    let values = match water {
                        true => [vp, -0.0, 1000.0, 1000.0, f64::INFINITY],
                        false => [
                            vp,
                            vp / 1.9,
                            1800.0 + 0.3 * vp / 10.0,
                            80.0 + 0.1 * z,
                            40.0 + 0.05 * z + 0.1 * y,
                        ],
                    };
                    for (a, v) in a.iter_mut().zip(values) {
                        a.push(v);
                    }
                }
            }
        }
        let [vp, vs, rho, qp, qs] = a;
        let cut = |a: &[f64]| -> Vec<f64> {
            (0..nz)
                .flat_map(|k| a[k * ny * nx..][..nx].to_vec())
                .collect()
        };
        let (whole, section) = ([nz, ny, nx], [nz, nx]);
        let mut bad = rho.clone();
        bad[(17 * ny + 4) * nx + 9] = -5.0;
        let mut low = qs.clone();
        low[(20 * ny + 7) * nx + 11] = 3.0;
        let mut bad_section = cut(&rho);
        bad_section[17 * nx + 9] = -5.0;
        [
            ("whole/vp.npy", npy_file(&whole, &vp, true, 2)),
            ("whole/vs.npy", npy_file(&whole, &vs, true, 2)),
            ("whole/rho.npy", npy_file(&whole, &rho, false, 1)),
            ("section/vp.npy", npy_file(&section, &cut(&vp), false, 1)),
            ("section/vs.npy", npy_file(&section, &cut(&vs), false, 1)),
            ("section/rho.npy", npy_file(&section, &cut(&rho), true, 3)),
            ("bad/rho.npy", npy_file(&whole, &bad, false, 1)),
            (
                "bad/rho-section.npy",
                npy_file(&section, &bad_section, false, 1),
            ),
            ("mixed/rho.npy", npy_file(&whole, &rho, false, 3)),
            (
                "mixed/qp-section.npy",
                npy_file(&section, &cut(&qp), false, 1),
            ),
            ("mixed/qs.npy", npy_file(&whole, &qs, false, 1)),
            (
                "mixed/qs-section.npy",
                npy_file(&section, &cut(&qs), true, 2),
            ),
            ("mixed/qs-low.npy", npy_file(&whole, &low, false, 1)),
            ("fake/rho.npy", b"rho, not an array".to_vec()),
        ]
        .map(|(name, bytes)| (name.to_string(), bytes))
        .to_vec()
    }

    /// The model files `text` names, from `all`.
    fn named(text: &str, all: &[(String, Vec<u8>)]) -> Pairs {
        let cfg = Config::from_toml(text).unwrap();
        let names: Vec<&Path> = cfg.model.file_paths().collect();
        all.iter()
            .filter(|(n, _)| names.contains(&Path::new(n)))
            .cloned()
            .collect()
    }

    /// The cases a set-up takes: (name, grid, model).
    const CASES: [(&str, &str, &str); 12] = [
        // Water over rock, band-limited; spheres nested, overwritten, off the grid, and two
        // holding no node, whose values must reach nothing.
        (
            "a",
            "3d",
            "layer 0 1500 0 1000; layer 55 2400 1100 2100; layer 203.3 3300 1800 2400; \
            sphere 200 180 150 60 2800 1500 2200; sphere 203.7 177.2 151.9 33.3 3100 1700 2300; \
            sphere 0 0 0 45 1800 900 1900; sphere 395 365 325 4.9 9999 10 99; \
            sphere 100 100 100 20 2600 7 2050; sphere 100 100 100 30 2700 1400 2150",
        ),
        // A thin fast layer whose depths a sphere covers whole, just.
        (
            "b",
            "3d+",
            "layer 0 2000 1000 2000; layer 95 4800 2600 2600; layer 115 2200 1100 2050; \
            sphere 200 180 105 270.2313823384332 2500 1300 2100",
        ),
        // 2D, spheres centred off y = 0.
        (
            "c",
            "2d+",
            "layer 0 1800 900 1900; layer 151.7 3000 1700 2300; \
            sphere 300 0.4 250 50 3600 2000 2500; sphere 150 -3 100 30 1600 600 1800",
        ),
        // Layers and a sphere that attenuate, interfaces at the nodes.
        (
            "f",
            "3d+",
            "nodes; layer 0 2000 1000 2000 60 30; layer 122 3500 2000 2400 200 100; \
            sphere 200 180 160 70 3000 1600 2300 - 40",
        ),
        // A sphere of qs alone in an elastic model makes it attenuate.
        (
            "h",
            "3d",
            "layer 0 2000 1000 2000; sphere 200 180 160 40 2500 1200 2100 - 30",
        ),
        // Whole grids, float64 with version-2 headers, with spheres.
        (
            "d",
            "files",
            "files whole/vp.npy whole/vs.npy whole/rho.npy; \
            sphere 200 100 150 60 3300 1800 2400; sphere 10 190 290 35 2100 1000 2000",
        ),
        // Sections, float32 and a float64 ρ with a version-3 header, and a sphere.
        (
            "d2",
            "files+",
            "files section/vp.npy section/vs.npy section/rho.npy; \
            sphere 200 100 150 60 3300 1800 2400",
        ),
        // Sections whose fastest nodes a sphere covers at y = 0 and 10 m, and not from 20 m.
        (
            "d3",
            "files",
            "files section/vp.npy section/vs.npy section/rho.npy; \
            sphere 400 0 300 15 2100 1000 2000",
        ),
        // A node the files make unphysical, covered by a sphere.
        (
            "e-bad-file-covered",
            "files",
            "files whole/vp.npy whole/vs.npy bad/rho.npy; \
            sphere 90 40 170 15 3000 1600 2300",
        ),
        // Files of each shape, quality factors among them, and a sphere that attenuates.
        (
            "g",
            "files+",
            "files whole/vp.npy section/vs.npy mixed/rho.npy mixed/qp-section.npy mixed/qs.npy; \
            sphere 200 100 150 60 3300 1800 2400 - 50",
        ),
        (
            "g2",
            "files+",
            "files section/vp.npy section/vs.npy section/rho.npy - mixed/qs-section.npy",
        ),
        (
            "g3",
            "files+",
            "files section/vp.npy section/vs.npy mixed/rho.npy; sphere 200 100 150 60 3300 1800 2400",
        ),
    ];

    /// The cases are planned as they set up, bit for bit. Where spheres hide a layer or
    /// another sphere (a and b), the info's time step and what follows from it are the
    /// plan's: these fields and no more.
    #[test]
    fn plans_cases_made_to_trip_it_as_they_set_up() {
        let all = case_files();
        let plans: BTreeSet<String> = THE_PLANS.iter().map(|s| s.to_string()).collect();
        for (name, grid, words) in CASES {
            let text = case(grid, words);
            let differ = check(name, &text, &named(&text, &all));
            match name {
                "a" => assert_eq!(
                    differ,
                    ["points_per_wavelength", "slowest_wave", "warnings"]
                        .map(String::from)
                        .into()
                ),
                "b" => assert!(
                    differ.contains("dt") && differ.is_subset(&plans),
                    "{differ:?}"
                ),
                _ => assert!(differ.is_empty(), "{name}: the info's {differ:?} differ"),
            }
        }
    }

    /// What the page says of `text` before Run against what setting it up says: both take
    /// it, or refuse it in the same words, or the page leaves it to the set-up
    /// ([`ServerDecides`]), which only a layered model with spheres may be.
    fn refuses_alike(name: &str, text: &str, files: &[(String, Vec<u8>)]) -> &'static str {
        in_pieces(name, text, files);
        let cfg = Config::from_toml(text).unwrap();
        let page = Planned::new(text, &held(files), None);
        let set_up = Simulation::with_files(&cfg, Files::Memory(files));
        match (page, set_up) {
            (Ok(_), Ok(_)) => "both take it",
            (Err(e), _) if e.is::<ServerDecides>() => {
                let layered = cfg.model.files.is_none() && !cfg.model.spheres.is_empty();
                assert!(layered, "{name}: left to the set-up: {e:#}");
                "the server decides"
            }
            (Err(a), Err(b)) => {
                assert_eq!(format!("{a:#}"), format!("{b:#}"), "{name}");
                "refused alike"
            }
            (Err(a), Ok(_)) => panic!("{name}: only the page refuses it: {a:#}"),
            (Ok(_), Err(b)) => panic!("{name}: only setting it up refuses it: {b:#}"),
        }
    }

    /// Each refusal of a set-up is the page's, in its words and its order; the page leaves a
    /// layered model whose layers alone are unphysical to the set-up where it has spheres,
    /// whether or not they hide those nodes, once every check before is passed.
    #[test]
    fn refuses_a_model_as_setting_it_up_does() {
        let all = case_files();
        let rock = "layer 0 2000 1000 2000";
        let lossy = "layer 0 2000 1000 2000 - 40";
        let fast = "layer 100 3000 3000 2400";
        let cases = [
            ("e-bad-layer", "3d+", format!("{rock}; {fast}"), "refused alike"),
            ("e-bad-sphere", "3d+", format!("{rock}; sphere 200 180 150 30 2000 2000 2000"), "refused alike"),
            ("e-bad-sphere-no-node", "3d+", format!("{rock}; sphere 205 185 155 3 2000 2000 2000"), "both take it"),
            ("e-bad-radius", "3d+", format!("{rock}; sphere 200 180 150 0 2000 1000 2000"), "refused alike"),
            ("e-nan-radius", "3d+", format!("{rock}; sphere 200 180 150 nan 2000 1000 2000"), "refused alike"),
            ("e-bad-file", "files", "files whole/vp.npy whole/vs.npy bad/rho.npy".into(), "refused alike"),
            // Covered at y = 0 and 10 m, shown from 20 m.
            ("e-bad-section-shown", "files", "files section/vp.npy section/vs.npy bad/rho-section.npy; \
                sphere 90 0 170 15 3000 1600 2300".into(), "refused alike"),
            ("e-bad-q-file", "files+", "files whole/vp.npy section/vs.npy mixed/rho.npy - mixed/qs-low.npy".into(), "refused alike"),
            ("e-missing-file", "files", "files whole/vp.npy nowhere/vs.npy whole/rho.npy".into(), "refused alike"),
            ("e-wrong-shape", "3d", "files whole/vp.npy whole/vs.npy whole/rho.npy".into(), "refused alike"),
            ("e-not-npy", "files", "files whole/vp.npy whole/vs.npy fake/rho.npy".into(), "refused alike"),
            ("e-layers-and-files", "files", format!("{rock}; files whole/vp.npy whole/vs.npy whole/rho.npy"), "refused alike"),
            ("e-no-model", "3d", "nodes".into(), "refused alike"),
            ("e-layer-below", "3d", "layer 10 2000 1000 2000".into(), "refused alike"),
            ("e-layer-q", "3d", format!("layer 0 2000 1000 2000 - 3; {fast}; sphere 200 180 150 30 2000 1000 2000"), "refused alike"),
            ("e-sphere-q", "3d", format!("{rock}; sphere 200 180 150 30 2000 1000 2000 - 3"), "refused alike"),
            ("e-sphere-qp", "3d", format!("{lossy}; sphere 400 1 1 1 2000 1000 2000 900 20"), "refused alike"),
            ("e-sphere-still", "3d", format!("{lossy}; sphere 900 900 900 1 0 1000 2000"), "refused alike"),
            ("e-sphere-files-q", "files+", "files section/vp.npy section/vs.npy section/rho.npy - mixed/qs-section.npy; \
                sphere 1e4 1e4 1e4 5 0 0 1".into(), "refused alike"),
            ("e-radius-before-layers", "3d+", format!("{rock}; {fast}; sphere 200 180 150 -1 2000 1000 2000"), "refused alike"),
            ("e-q-before-layers", "3d+", format!("{lossy}; {fast}; sphere 200 180 150 30 2000 1000 2000 - 4"), "refused alike"),
            ("e-bad-layer-shown", "3d+", format!("{rock}; {fast}; sphere 200 180 40 30 2000 1000 2000"), "the server decides"),
            ("b2-hidden-unphysical", "3d+", "nodes; layer 0 2000 1000 2000; layer 95 3000 3000 2600; layer 115 2200 1100 2050; \
                sphere 200 180 105 270.2313823384332 2500 1300 2100".into(), "the server decides"),
        ];
        for (name, grid, words, expected) in cases {
            let text = case(grid, &words);
            assert_eq!(
                refuses_alike(name, &text, &named(&text, &all)),
                expected,
                "{name}"
            );
        }
        // The model first, then the plan: a source off the grid is refused after an
        // unphysical sphere, before a run that leaves the layers no room.
        let off = |t: String| {
            t.replace(
                "position = [200.0, 180.0, 160.0]",
                "position = [200.0, 180.0, 990.0]",
            )
        };
        let bad_sphere = format!("{rock}; sphere 200 180 150 30 2000 2000 2000");
        for (name, text) in [
            ("e-source-off", off(case("3d", rock))),
            ("e-source-off-bad-sphere", off(case("3d+", &bad_sphere))),
            ("e-no-room", NO_ROOM.to_string()),
        ] {
            assert_eq!(refuses_alike(name, &text, &[]), "refused alike", "{name}");
        }
    }

    /// A source and a receiver the absorbing layers leave no room between, found by fuzzing
    /// this planner under the design prototype's harness (not in the repository).
    const NO_ROOM: &str = "[grid]\npoints = [41, 16, 39]\nspacing = 10\n[time]\nduration = 0.02\n\
        [boundary]\npml_width = 6\nfree_surface = true\n[[model.layer]]\ntop = 0\n\
        vp = 3109.9529356327957\nvs = 2336.746569197582\nrho = 2217.6074275763785\n[[source]]\n\
        position = [200.0, 75.0, 190.0]\nexplosion = 1e12\n\
        wavelet = { kind = \"ricker\", frequency = 20.0 }\n[receivers]\ncomponents = [\"vz\"]\n\
        [[receivers.point]]\nposition = [200.0, 75.0, 0.0]\n";

    /// A small random number generator (xorshift), so the fuzz needs no crate.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }

        fn unit(&mut self) -> f64 {
            (self.next() >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// A random configuration: a grid (2D a third of the time), layers (a fluid on top at
    /// times, band-limited or at the nodes, an unphysical one at times, Q at times) or, with
    /// `files`, model files ([`random_files`]), and spheres whose edges pass through nodes,
    /// nested, off the grid or holding none, an unphysical one at times; with the files.
    fn random_config(r: &mut Rng, files: bool) -> (String, Pairs) {
        let two = r.below(3) == 0;
        let pml = 3 + r.below(4) as usize;
        let nx = 2 * pml + 4 + r.below(26) as usize;
        let ny = if two {
            1
        } else {
            2 * pml + 4 + r.below(20) as usize
        };
        let nz = 2 * pml + 4 + r.below(24) as usize;
        let h = [5.0, 10.0, 12.5, 7.3][r.below(4) as usize];
        let fs = r.below(2) == 0;
        let mut words = Vec::new();
        let q = r.below(4) == 0;
        let pairs = match files {
            true => random_files(r, [nx, ny, nz]),
            false => Vec::new(),
        };
        if files {
            let names = pairs.iter().map(|(n, _)| n.as_str());
            words.push(format!("files {}", names.collect::<Vec<_>>().join(" ")));
        } else if r.below(3) == 0 {
            words.push("nodes".to_string());
        }
        let mut top = 0.0;
        for l in 0..if files { 0 } else { 1 + r.below(4) } {
            let fluid = l == 0 && r.below(3) == 0 && !q;
            let vp = 1500.0 + 3000.0 * r.unit();
            let vs = if fluid {
                0.0
            } else {
                vp * (0.3 + 0.5 * r.unit())
            };
            let vs = if r.below(8) == 0 { vp } else { vs };
            let rho = 1000.0 + 1800.0 * r.unit();
            let qs = match q && vs > 0.0 {
                true => format!("{:?}", 20.0 + 100.0 * r.unit()),
                false => "-".into(),
            };
            words.push(format!("layer {top:?} {vp:?} {vs:?} {rho:?} - {qs}"));
            top += h * (0.5 + 8.0 * r.unit());
        }
        let ext = [
            (nx - 1) as f64 * h,
            if two { 0.0 } else { (ny - 1) as f64 * h },
            (nz - 1) as f64 * h,
        ];
        for _ in 0..r.below(7) {
            let kind = r.below(4);
            let mut c = [0.0; 3];
            for a in 0..3 {
                c[a] = match kind {
                    // On a node.
                    0 => (r.below((ext[a] / h) as u64 + 1) as f64) * h,
                    // Half way between nodes.
                    1 => (r.below((ext[a] / h) as u64 + 1) as f64 + 0.5) * h,
                    // Anywhere, off the grid too.
                    _ => -0.2 * ext[a] + 1.4 * ext[a] * r.unit(),
                };
            }
            // On y = 0 at times, where a section's rows begin.
            if (two || files) && r.below(2) == 0 {
                c[1] = 0.0;
            }
            // An edge through nodes, √(a² + b² + d²) of them, or any radius.
            let radius = if r.below(2) == 0 {
                let (a, b, d) = (r.below(6) as f64, r.below(6) as f64, r.below(4) as f64);
                h * (a * a + b * b + d * d).sqrt().max(0.5)
            } else {
                h * (0.3 + 12.0 * r.unit())
            };
            let vp = 1500.0 + 3000.0 * r.unit();
            let vs = if r.below(12) == 0 {
                vp
            } else {
                vp * (0.3 + 0.5 * r.unit())
            };
            let rho = 1000.0 + 1800.0 * r.unit();
            let qs = match q {
                true => format!("{:?}", 20.0 + 100.0 * r.unit()),
                false => "-".into(),
            };
            let [x, y, z] = c;
            words.push(format!(
                "sphere {x:?} {y:?} {z:?} {radius:?} {vp:?} {vs:?} {rho:?} - {qs}"
            ));
        }
        let s = [ext[0] / 2.0, ext[1] / 2.0, ext[2] / 2.0];
        let text = format!(
            "[grid]\npoints = [{nx}, {ny}, {nz}]\nspacing = {h:?}\n[time]\nduration = 0.02\n\
             [boundary]\npml_width = {pml}\nfree_surface = {fs}\n{}[[source]]\nposition = {s:?}\n\
             explosion = 1e12\nwavelet = {{ kind = \"ricker\", frequency = 20.0 }}\n[receivers]\n\
             components = [\"vz\"]\n[[receivers.point]]\nposition = [{:?}, {:?}, 0.0]\n",
            model(&words.join(";")),
            s[0],
            s[1]
        );
        (text, pairs)
    }

    /// Random vp, vs and ρ files for a grid of `n` nodes, each a section or the whole grid,
    /// float32 or float64, with a header of any version: a value of its own at every node, a
    /// fluid on top at times, and one node made unphysical a quarter of the time.
    fn random_files(r: &mut Rng, n: [usize; 3]) -> Pairs {
        let [nx, ny, nz] = n;
        let fluid = match r.below(3) {
            0 => r.below(nz as u64 / 2) as usize,
            _ => 0,
        };
        let mut pairs = Vec::new();
        let bad = (r.below(4) == 0).then(|| r.below(3) as usize);
        for (p, name) in ["vp", "vs", "rho"].into_iter().enumerate() {
            let shape = match r.below(2) {
                0 => vec![nz, nx],
                _ => vec![nz, ny, nx],
            };
            let count: usize = shape.iter().product();
            let mut values: Vec<f64> = (0..count)
                .map(|at| match p {
                    0 => 1600.0 + 2500.0 * r.unit(),
                    1 if at / (count / nz) < fluid => 0.0,
                    1 => 300.0 + 1000.0 * r.unit(),
                    _ => 1000.0 + 1500.0 * r.unit(),
                })
                .collect();
            if bad == Some(p) {
                let at = r.below(count as u64) as usize;
                values[at] = [f64::NAN, 5000.0, 0.0][p];
            }
            let (wide, version) = (r.below(2) == 0, 1 + r.below(3) as u8);
            let file = npy_file(&shape, &values, wide, version);
            pairs.push((format!("r/{name}.npy"), file));
        }
        pairs
    }

    /// Sixty random configurations: every plane of each that sets up is planned bit for bit,
    /// and every refusal is the set-up's but where the page leaves it to the set-up; none is
    /// refused by the page alone, nor by the set-up alone.
    #[test]
    fn plans_and_refuses_random_models_as_setting_them_up_does() {
        let mut r = Rng(0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(5));
        let plans: BTreeSet<String> = THE_PLANS.iter().map(|s| s.to_string()).collect();
        let mut counts = BTreeMap::<&str, usize>::new();
        for n in 0..60 {
            let (text, _) = random_config(&mut r, false);
            let name = format!("random {n}:\n{text}");
            let said = refuses_alike(&name, &text, &[]);
            if said == "both take it" {
                let differ = check(&name, &text, &[]);
                assert!(differ.is_subset(&plans), "{name}: {differ:?}");
            }
            *counts.entry(said).or_default() += 1;
        }
        // The seed meets every outcome.
        eprintln!("{counts:?}");
        assert_eq!(counts.len(), 3, "{counts:?}");
    }

    /// Sixty random models from files with spheres: every plane of each that sets up is
    /// planned bit for bit, and every refusal is the set-up's.
    #[test]
    fn plans_and_refuses_random_models_from_files_as_setting_them_up_does() {
        let mut r = Rng(0x2545_F491_4F6C_DD1D);
        let plans: BTreeSet<String> = THE_PLANS.iter().map(|s| s.to_string()).collect();
        let mut counts = BTreeMap::<&str, usize>::new();
        for n in 0..60 {
            let (text, files) = random_config(&mut r, true);
            let name = format!("random {n}:\n{text}");
            let said = refuses_alike(&name, &text, &files);
            if said == "both take it" {
                let differ = check(&name, &text, &files);
                assert!(differ.is_subset(&plans), "{name}: {differ:?}");
            }
            *counts.entry(said).or_default() += 1;
        }
        eprintln!("{counts:?}");
        assert_eq!(counts.len(), 2, "{counts:?}");
    }

    /// The traces before the first step are zeros of a set-up's shape (`check` holds them to
    /// its bytes).
    #[test]
    fn its_traces_are_zeros_before_the_first_step() {
        let planned = Planned::new(
            &case("2d+", "layer 0 2000 1000 2000"),
            &ModelFiles::new(),
            None,
        )
        .unwrap();
        let (shape, values) = npy::parse(&planned.traces_npy().unwrap()).unwrap();
        assert_eq!(
            shape,
            [9, planned.info()["samples"].as_u64().unwrap() as usize]
        );
        assert!(values.iter().all(|&v| v == 0.0));
    }

    /// A model's values are read from the files it was planned from, held as they were: a
    /// `ModelFiles` with another file added, or another one of the same files, is refused, so
    /// that a file let go or changed is never read. A layered model reads none.
    #[test]
    fn reads_only_the_files_it_was_planned_from() {
        let text = case(
            "files+",
            "files section/vp.npy section/vs.npy section/rho.npy",
        );
        let pairs = named(&text, &case_files());
        let mut given = held(&pairs);
        let planned = Planned::new(&text, &given, None).unwrap();
        assert!(planned.underlay(&given, "xz", 3).unwrap().is_some());
        let words = "these aren't the model files the run was planned from";
        let same = held(&pairs);
        assert_eq!(
            planned.underlay(&same, "xz", 3).err().unwrap().to_string(),
            words
        );
        given.add("extra.npy".to_string(), Vec::new());
        assert_eq!(
            planned.underlay(&given, "xz", 3).err().unwrap().to_string(),
            words
        );
        let layered = Planned::new(
            &case("3d", "layer 0 2000 1000 2000"),
            &ModelFiles::new(),
            None,
        )
        .unwrap();
        assert!(layered.underlay(&same, "yz", 3).unwrap().is_some());
        // As a set-up's view refuses them.
        let e = layered.underlay(&same, "xx", 3).err().unwrap();
        assert_eq!(e.to_string(), "unknown plane xx; use xy, xz or yz");
        let e = layered.underlay(&same, "xy", 33).err().unwrap();
        assert_eq!(e.to_string(), "plane index 33 is off the grid (0..33)");
    }

    /// A plane of up to 4096 × 4096 nodes has its model; a larger one has none, the plan and
    /// the info as they are.
    #[test]
    fn a_plane_over_the_cap_has_no_model_under_it() {
        let grid = |nx: usize, nz: usize| {
            let model = "nodes; layer 0 2000 1000 2000; layer 2000 3000 1500 2200";
            case("2d", model)
                .replace("[61, 1, 41]", &format!("[{nx}, 1, {nz}]"))
                .replace("10.0\n", "1.0\n")
        };
        let files = ModelFiles::new();
        let at = Planned::new(&grid(4096, 4096), &files, None).unwrap();
        let u = at.underlay(&files, "xz", 0).unwrap().unwrap();
        assert_eq!((u.width, u.height, u.vp.len()), (4096, 4096, 1 << 24));
        assert_eq!((u.vp[0], u.vp[(1 << 24) - 1]), (2000.0, 3000.0));
        let over = Planned::new(&grid(4097, 4096), &files, None).unwrap();
        assert!(over.underlay(&files, "xz", 0).unwrap().is_none());
        assert_eq!(
            over.underlay(&files, "xy", 7).unwrap().unwrap().vp.len(),
            4097
        );
        assert_eq!(over.info()["vp_range"], serde_json::json!([2000.0, 3000.0]));
    }

    /// A plan given is the one it takes and gives, its info as with the one it would make.
    #[test]
    fn takes_the_plan_it_is_given() {
        let text = case(
            "3d",
            "layer 0 2000 1000 2000; sphere 200 180 160 40 2500 1200 2100",
        );
        let files = ModelFiles::new();
        let made = Planned::new(&text, &files, None).unwrap();
        let plan = crate::plan_json(&text, &files.0).unwrap();
        assert_eq!(made.plan(), plan);
        let given = Planned::new(&text, &files, Some(&plan)).unwrap();
        assert_eq!((given.info(), given.plan()), (made.info(), plan.as_str()));
        let e = Planned::new(&text, &files, Some("{}")).err().unwrap();
        assert!(
            format!("{e:#}").starts_with("the plan must be plan's JSON"),
            "{e:#}"
        );
    }
}
