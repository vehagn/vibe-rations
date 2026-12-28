//! Elastic models on the grid's nodes: P- and S-wave speed and density, and what each wave
//! loses where the medium attenuates.

use std::path::Path;

use std::f64::consts::PI;
use std::sync::OnceLock;

use anyhow::{Context, Result, bail, ensure};

use crate::attenuation::{MIN_Q, Mechanisms};
use crate::config::{Interfaces, LayerConfig, ModelConfig, ModelFiles, Parameter};
use crate::grid::Grid;
use crate::maths;
use crate::npy;

/// How far either side of an interface its band-limited step reaches, in nodes. Measured with
/// plane waves at an interface (`just interfaces`): ±2 doubles the error of ±4, ±8 barely
/// improves on it.
pub const BAND_HALF_WIDTH: f64 = 4.0;

/// The most band-limiting may stiffen a modulus beyond the stiffer layer's, as a factor. The
/// band-limited step overshoots by 7.3%, which across a contrast of r in compliance takes the
/// stiffer side's compliance c to c(1 - 0.073(r - 1)): tiny or negative for r near 14.7 (a soft
/// sediment on rock, water on rock), and stiff enough to cut the time step long before. An
/// interface whose contrast would stiffen beyond this, r above 3.7, is cell-averaged instead
/// (`band_limits`), which never overshoots and still puts it where it lies. Measured with
/// plane waves (`just interfaces`): at a contrast of 48 in shear modulus, cell averages
/// reflected S within 2.4–9.1% where a sinc step clamped to keep the moduli in range was
/// off by 6.1–11.9%; at 2.8 in P modulus, the sinc's 1.2% (P) and 12.6% (S) beat cell
/// averages' 2.9–4.2% and 18–22%.
const MAX_STIFFENING: f64 = 1.25;

/// The unit step at u = 0 (u in nodes), band-limited to the grid's Nyquist wavenumber: the
/// integral of a sinc tapered by a Hann window over ±[`BAND_HALF_WIDTH`] nodes, normalised.
/// 0 below -w and 1 above w, ½ + (½ - f(-u)) between, and it overshoots by 7.3% a node either
/// side of the interface. Band-limiting the model to the grid this way is Mittet's (2017)
/// remedy for interfaces between nodes; the taper and its width are ours.
pub fn band_limited_step(u: f64) -> f64 {
    let w = BAND_HALF_WIDTH;
    if u <= -w {
        return 0.0;
    }
    if u >= w {
        return 1.0;
    }
    static TOTAL: OnceLock<f64> = OnceLock::new();
    let total = *TOTAL.get_or_init(|| 2.0 * kernel_integral(w));
    0.5 + u.signum() * kernel_integral(u.abs()) / total
}

/// ∫ from 0 to `a` of the tapered sinc, by Simpson's rule on 64 intervals or more per node.
fn kernel_integral(a: f64) -> f64 {
    let w = BAND_HALF_WIDTH;
    let kernel = |x: f64| {
        let sinc = if x == 0.0 {
            1.0
        } else {
            maths::sin(PI * x) / (PI * x)
        };
        sinc * (0.5 + 0.5 * maths::cos(PI * x / w))
    };
    let n = 2 * ((32.0 * a).ceil() as usize).max(1);
    let h = a / n as f64;
    let inner: f64 = (1..n)
        .map(|m| kernel(m as f64 * h) * if m % 2 == 1 { 4.0 } else { 2.0 })
        .sum();
    (kernel(0.0) + kernel(a) + inner) * h / 3.0
}

/// [1/Qp, 1/Qs] of a medium with the speeds `vp` and `vs` and the quality factors `qp` and
/// `qs`, as a layer gives them ([`LayerConfig`]): without `qs` shear loses nothing (and in a
/// fluid there is none), without `qp` the bulk modulus loses nothing. An error names `what`.
fn losses(vp: f64, vs: f64, qp: Option<f64>, qs: Option<f64>, what: &str) -> Result<[f64; 2]> {
    let loss = |q: Option<f64>, name: &str| -> Result<f64> {
        let Some(q) = q else { return Ok(0.0) };
        ensure!(
            q >= MIN_Q,
            "{what} has {name} = {q}: a quality factor is {MIN_Q} or more (inf where nothing \
             is lost)"
        );
        Ok(1.0 / q)
    };
    let s = if vs > 0.0 { loss(qs, "qs")? } else { 0.0 };
    // What P waves lose through their shear part alone.
    let shear_part = 4.0 / 3.0 * (vs * vs) / (vp * vp) * s;
    let p = match qp {
        Some(_) => loss(qp, "qp")?,
        None => shear_part,
    };
    ensure!(
        p >= shear_part * (1.0 - 1e-6),
        "{what} has qp = {:.4}, more than 3/4 (vp/vs)² qs = {:.4}: its bulk modulus would \
         have to amplify",
        1.0 / p,
        1.0 / shear_part
    );
    Ok([p, s])
}

/// Whether the interface between `above` and `below` takes the band-limited step: unless
/// the largest ratio of the compliances it averages (P, and S between two solids) would let
/// the step's overshoot stiffen a modulus by more than [`MAX_STIFFENING`].
fn band_limits(above: &LayerConfig, below: &LayerConfig) -> bool {
    let ratio = |a: f64, b: f64| a.max(b) / a.min(b);
    let p = |l: &LayerConfig| l.rho * l.vp * l.vp;
    let s = |l: &LayerConfig| l.rho * l.vs * l.vs;
    let mut r = ratio(p(above), p(below));
    if above.vs > 0.0 && below.vs > 0.0 {
        r = r.max(ratio(s(above), s(below)));
    }
    let overshoot = band_limited_step(1.0) - 1.0;
    1.0 - overshoot * (r - 1.0) >= 1.0 / MAX_STIFFENING
}

/// The layers `cfg` describes on a grid's depths of nodes ([`Layers::at`]).
struct Layers {
    /// From the shallowest down.
    layers: Vec<LayerConfig>,
    /// The spacing in depth.
    h: f64,
    /// Interfaces sampled at the nodes, not band-limited.
    nodes: bool,
    /// Whether the interface at each layer's top (from the second) takes the band-limited
    /// step ([`band_limits`]).
    sinc: Vec<bool>,
    /// Each layer's [1/Qp, 1/Qs] ([`losses`]).
    losses: Vec<[f64; 2]>,
}

impl Layers {
    fn new(grid: Grid, cfg: &ModelConfig) -> Result<Self> {
        let mut layers = cfg.layers.clone();
        layers.sort_by(|a, b| a.top.total_cmp(&b.top));
        ensure!(
            layers[0].top <= 0.0,
            "the shallowest layer must start at depth 0 or above"
        );
        let sinc = layers
            .windows(2)
            .map(|pair| band_limits(&pair[0], &pair[1]))
            .collect();
        let losses = layers
            .iter()
            .map(|l| losses(l.vp, l.vs, l.qp, l.qs, &format!("the layer at {} m", l.top)))
            .collect::<Result<_>>()?;
        Ok(Self {
            layers,
            h: grid.h[2],
            nodes: cfg.interfaces == Interfaces::Nodes,
            sinc,
            losses,
        })
    }

    /// The deepest layer whose top is at or above depth z; a node exactly on an interface
    /// takes the layer below it.
    fn lies_in(&self, z: f64) -> usize {
        self.layers
            .iter()
            .rposition(|l| l.top <= z + 1e-6 * self.h)
            .expect("the first layer starts at the surface")
    }

    /// [vp, vs, ρ] at the depth of nodes k.
    ///
    /// Band-limited, each layer weighs the difference of the steps at its top and its bottom
    /// ([`band_limited_step`], or the cell's share where the contrast is too large for its
    /// overshoot: [`MAX_STIFFENING`]), so the weights sum to one; density is their weighted
    /// mean and so is each compliance, the average that puts an interface where it lies (moduli
    /// or their logarithms leave it off by up to 0.13 node). A fluid stays where node sampling
    /// puts it: a node is fluid if the layer it lies in is. A solid node takes the S compliance
    /// of the solids alone, since a fluid's is infinite, and near a fluid at most half its P
    /// modulus as shear modulus, so that its bulk modulus stays positive (λ ≥ 0) where the
    /// fluid's P compliance softens it.
    fn at(&self, k: usize) -> [f64; 3] {
        let (layers, h) = (&self.layers, self.h);
        let z = k as f64 * h;
        if self.nodes {
            let l = &layers[self.lies_in(z)];
            return [l.vp, l.vs, l.rho];
        }
        let weights = self.weights(z);
        let sum = |f: &dyn Fn(&LayerConfig) -> f64, solid_only: bool| -> f64 {
            layers
                .iter()
                .zip(&weights)
                .filter(|(l, _)| !solid_only || l.vs > 0.0)
                .map(|(l, w)| w * f(l))
                .sum()
        };
        let rho = sum(&|l| l.rho, false);
        let p_modulus = 1.0 / sum(&|l| 1.0 / (l.rho * l.vp * l.vp), false);
        let vs = if layers[self.lies_in(z)].vs == 0.0 {
            0.0
        } else {
            let solid = sum(&|_| 1.0, true);
            let mut mu = solid / sum(&|l| 1.0 / (l.rho * l.vs * l.vs), true);
            if solid != 1.0 && layers.iter().any(|l| l.vs == 0.0) {
                mu = mu.min(0.5 * p_modulus);
            }
            (mu / rho).sqrt()
        };
        [(p_modulus / rho).sqrt(), vs, rho]
    }

    /// Each layer's weight at depth `z`, band-limited: the difference of the steps at its top
    /// and its bottom.
    fn weights(&self, z: f64) -> Vec<f64> {
        let (layers, h) = (&self.layers, self.h);
        // The step at layer j's top, j ≥ 1; the first layer reaches up forever.
        let step = |j: usize| -> f64 {
            if j == 0 {
                return 1.0;
            }
            if j == layers.len() {
                return 0.0;
            }
            let u = (z - layers[j].top) / h;
            if self.sinc[j - 1] {
                band_limited_step(u)
            } else {
                // The cell's share below the interface: a node on it is half each.
                (u + 0.5).clamp(0.0, 1.0)
            }
        };
        (0..layers.len()).map(|j| step(j) - step(j + 1)).collect()
    }

    /// [1/Qp, 1/Qs] at the depth of nodes k: the layer's it lies in, or band-limited each
    /// compliance's own weighted mean, since a compliance's imaginary part averages as the
    /// compliance does: 1/Qp weighted by the layers' shares of the P compliance, 1/Qs by the
    /// solids' shares of the S compliance. Kept within the layers' own values, which the
    /// step's overshoot would leave beside an interface.
    fn loss_at(&self, k: usize) -> [f64; 2] {
        let z = k as f64 * self.h;
        let within = self.lies_in(z);
        if self.nodes {
            return self.losses[within];
        }
        let weights = self.weights(z);
        let mean = |which: usize, solid_only: bool| -> f64 {
            let (mut lost, mut all) = (0.0, 0.0);
            let (mut least, mut most) = (f64::INFINITY, 0.0f64);
            for ((l, w), loss) in self.layers.iter().zip(&weights).zip(&self.losses) {
                if solid_only && l.vs == 0.0 {
                    continue;
                }
                let v = if which == 0 { l.vp } else { l.vs };
                let compliance = w / (l.rho * v * v);
                lost += compliance * loss[which];
                all += compliance;
                least = least.min(loss[which]);
                most = most.max(loss[which]);
            }
            (lost / all).clamp(least, most)
        };
        let s = if self.layers[within].vs == 0.0 {
            0.0
        } else {
            mean(1, true)
        };
        [mean(0, false), s]
    }

    /// Depths of nodes, of the `nz`, that between them take every value the layers do: each
    /// within reach of an interface, and one of each run of nodes beyond reach of all, whose
    /// weights are all exactly 0 or 1 and so whose values are alike. A few per interface,
    /// however deep the grid, so a plan needs no profile of every depth.
    fn distinct(&self, nz: usize) -> Vec<usize> {
        // Beyond the band-limited step's half width, and the cell's half, every step is flat.
        let reach = BAND_HALF_WIDTH + 1.0;
        let tops: Vec<f64> = self.layers[1..].iter().map(|l| l.top / self.h).collect();
        let mut ks = Vec::new();
        let mut k = 0;
        while k < nz {
            ks.push(k);
            let z = k as f64;
            // The first interface that doesn't lie wholly above this node's reach.
            k = match tops.iter().find(|&&t| t + reach >= z) {
                Some(&t) if t - reach <= z => k + 1,
                Some(&t) => ((t - reach).ceil() as usize).max(k + 1),
                None => nz,
            };
        }
        ks
    }
}

/// Where a configuration's `[model.files]` come from: the disk, relative to a directory, or
/// bytes held in memory under the names the configuration gives them, as in a browser, which
/// has no files.
#[derive(Clone, Copy, Debug)]
pub enum Files<'a> {
    Dir(&'a Path),
    Memory(&'a [(String, Vec<u8>)]),
}

impl Files<'_> {
    /// The array `name` holds, and its shape.
    fn read(&self, name: &Path) -> Result<(Vec<usize>, Vec<f32>)> {
        match self {
            Files::Dir(base) => {
                let path = base.join(name);
                npy::read(&path).with_context(|| format!("reading {}", path.display()))
            }
            Files::Memory(_) => {
                npy::parse(self.held(name)?).with_context(|| format!("reading {}", name.display()))
            }
        }
    }

    /// The shape of the array `name` holds, its values unread: an error where reading it
    /// would give one.
    fn shape(&self, name: &Path) -> Result<Vec<usize>> {
        match self {
            Files::Dir(base) => {
                let path = base.join(name);
                npy::shape_of(&path).with_context(|| format!("reading {}", path.display()))
            }
            Files::Memory(_) => npy::shape_in(self.held(name)?)
                .with_context(|| format!("reading {}", name.display())),
        }
    }

    /// The bytes held under `name`.
    fn held(&self, name: &Path) -> Result<&[u8]> {
        let Files::Memory(files) = self else {
            unreachable!("only memory holds files")
        };
        files
            .iter()
            .find(|(n, _)| Path::new(n) == name)
            .map(|(_, bytes)| &bytes[..])
            .with_context(|| format!("{} wasn't given", name.display()))
    }
}

/// Whether an array of `shape` is a section, (nz, nx), the same at every y, rather than the
/// whole grid, (nz, ny, nx); an error if it is neither.
fn is_section(shape: &[usize], grid: Grid, name: &Path) -> Result<bool> {
    let [nx, _, nz] = grid.n;
    if shape == grid.shape() {
        Ok(false)
    } else if shape == [nz, nx] {
        Ok(true)
    } else {
        bail!(
            "{} has shape {shape:?}; the grid needs (nz, ny, nx) = {:?}, or (nz, nx) = {:?} \
             for a section the same at every y",
            name.display(),
            grid.shape(),
            [nz, nx]
        )
    }
}

/// The files a configured model is read from, or None if it is layered: it takes one or the
/// other.
fn model_files(cfg: &ModelConfig) -> Result<Option<&ModelFiles>> {
    match (&cfg.files, cfg.layers.is_empty()) {
        (Some(_), false) => bail!("the model takes either layers or files, not both"),
        (None, true) => bail!("the model needs [[model.layer]]s or [model.files]"),
        (files, _) => Ok(files.as_ref()),
    }
}

/// One of a model's files read a row of nodes along x at a time: the whole grid's rows, or a
/// section's, each the row at every y.
struct Rows<R> {
    stream: npy::Stream<R>,
    section: bool,
    row: Vec<f32>,
}

/// Hands `take` each node's (vp, vs, 1/Qp, 1/Qs) from the files' arrays on `grid`, read a row
/// at a time. Each file is the whole grid or a section by itself, as [`Model::from_files`]
/// reads them, so a section of Q may lie beside whole grids of speeds; where every file is a
/// section its nodes are handed over once, not again for every y. `open` opens a file's array.
fn scan<R: std::io::Read>(
    grid: Grid,
    open: impl Fn(&Path) -> Result<npy::Stream<R>>,
    names: &ModelFiles,
    take: &mut impl FnMut(f64, f64, f64, f64),
) -> Result<()> {
    let [nx, ny, nz] = grid.n;
    let rows = |name: &Path| -> Result<Rows<R>> {
        let stream = open(name)?;
        let section = is_section(&stream.shape, grid, name)?;
        Ok(Rows {
            stream,
            section,
            row: Vec::new(),
        })
    };
    let quality = |name: &Option<std::path::PathBuf>| name.as_deref().map(rows).transpose();
    let (mut vp, mut vs) = (rows(&names.vp)?, rows(&names.vs)?);
    let (mut qp, mut qs) = (quality(&names.qp)?, quality(&names.qs)?);
    let sections = [Some(&vp), Some(&vs), qp.as_ref(), qs.as_ref()]
        .into_iter()
        .flatten()
        .all(|f| f.section);
    for _ in 0..nz {
        for j in 0..if sections { 1 } else { ny } {
            for f in [Some(&mut vp), Some(&mut vs), qp.as_mut(), qs.as_mut()]
                .into_iter()
                .flatten()
            {
                if j == 0 || !f.section {
                    f.stream.next_chunk(&mut f.row, nx)?;
                }
            }
            let at = |f: &Option<Rows<R>>, i: usize| f.as_ref().map(|f| f.row[i]);
            for (i, (&p, &s)) in vp.row.iter().zip(&vs.row).enumerate() {
                let [lp, ls] = file_losses(p, s, at(&qp, i), at(&qs, i), "a node")?;
                take(p as f64, s as f64, lp as f64, ls as f64);
            }
        }
    }
    Ok(())
}

/// A node's [1/Qp, 1/Qs] as the model stores them, from the values its files hold
/// ([`losses`]).
fn file_losses(vp: f32, vs: f32, qp: Option<f32>, qs: Option<f32>, what: &str) -> Result<[f32; 2]> {
    if qp.is_none() && qs.is_none() {
        return Ok([0.0; 2]);
    }
    let wide = |q: Option<f32>| q.map(f64::from);
    let [p, s] = losses(vp as f64, vs as f64, wide(qp), wide(qs), what)?;
    Ok([p as f32, s as f32])
}

/// What a model loses: 1/Q of P and S waves at every node, for waves at the reference
/// frequency of the run's attenuation (`crate::attenuation`).
#[derive(Clone, Debug, PartialEq)]
pub struct Loss {
    /// 1/Qp.
    pub p: Vec<f32>,
    /// 1/Qs; 0 in a fluid.
    pub s: Vec<f32>,
}

/// Isotropic elastic properties at every interior node, x fastest.
#[derive(Clone, Debug)]
pub struct Model {
    pub grid: Grid,
    /// P-wave speed, m/s.
    pub vp: Vec<f32>,
    /// S-wave speed, m/s; 0 in a fluid.
    pub vs: Vec<f32>,
    /// Density, kg/m³.
    pub rho: Vec<f32>,
    /// What the waves lose, if the model attenuates; the speeds are then those at the
    /// reference frequency.
    pub loss: Option<Loss>,
}

impl Model {
    pub fn homogeneous(grid: Grid, vp: f64, vs: f64, rho: f64) -> Self {
        let n = grid.interior_len();
        Self {
            grid,
            vp: vec![vp as f32; n],
            vs: vec![vs as f32; n],
            rho: vec![rho as f32; n],
            loss: None,
        }
    }

    /// The same model with the quality factors `qp` and `qs` at every node, as a layer's
    /// (`LayerConfig`).
    pub fn attenuating(mut self, qp: Option<f64>, qs: Option<f64>) -> Result<Self> {
        let n = self.vp.len();
        let (mut p, mut s) = (Vec::with_capacity(n), Vec::with_capacity(n));
        for (&vp, &vs) in self.vp.iter().zip(&self.vs) {
            let [lp, ls] = losses(vp as f64, vs as f64, qp, qs, "the model")?;
            p.push(lp as f32);
            s.push(ls as f32);
        }
        self.loss = Some(Loss { p, s });
        Ok(self)
    }

    /// Builds the model a configuration describes; `base` is the directory `.npy` paths are
    /// relative to.
    pub fn from_config(grid: Grid, cfg: &ModelConfig, base: &Path) -> Result<Self> {
        Self::from_files(grid, cfg, Files::Dir(base))
    }

    /// Builds the model a configuration describes, its files from `files`. A file is either
    /// the whole grid, (nz, ny, nx), or a section, (nz, nx), repeated along y: a 2.5D model.
    pub fn from_files(grid: Grid, cfg: &ModelConfig, files: Files) -> Result<Self> {
        let mut model = match model_files(cfg)? {
            None => Self::layered(grid, cfg)?,
            Some(names) => {
                let load = |p: &Path| -> Result<Vec<f32>> {
                    let (shape, data) = files.read(p)?;
                    if !is_section(&shape, grid, p)? {
                        return Ok(data);
                    }
                    let mut all = Vec::with_capacity(grid.interior_len());
                    for row in data.chunks_exact(grid.n[0]) {
                        for _ in 0..grid.n[1] {
                            all.extend_from_slice(row);
                        }
                    }
                    Ok(all)
                };
                let (vp, vs) = (load(&names.vp)?, load(&names.vs)?);
                let loss = if names.qp.is_some() || names.qs.is_some() {
                    let quality =
                        |name: &Option<std::path::PathBuf>| name.as_deref().map(load).transpose();
                    let (qp, qs) = (quality(&names.qp)?, quality(&names.qs)?);
                    let at = |q: &Option<Vec<f32>>, n: usize| q.as_ref().map(|q| q[n]);
                    let (mut p, mut s) =
                        (Vec::with_capacity(vp.len()), Vec::with_capacity(vp.len()));
                    for n in 0..vp.len() {
                        let what = || format!("node {:?}", node_of(grid, n));
                        let [lp, ls] =
                            file_losses(vp[n], vs[n], at(&qp, n), at(&qs, n), "the model")
                                .with_context(|| format!("at {}", what()))?;
                        p.push(lp);
                        s.push(ls);
                    }
                    Some(Loss { p, s })
                } else {
                    None
                };
                Self {
                    grid,
                    vp,
                    vs,
                    rho: load(&names.rho)?,
                    loss,
                }
            }
        };
        if model.loss.is_none() && cfg.attenuates() {
            let n = grid.interior_len();
            model.loss = Some(Loss {
                p: vec![0.0; n],
                s: vec![0.0; n],
            });
        }
        for s in &cfg.spheres {
            ensure!(s.radius > 0.0, "a sphere's radius must be positive");
            model.fill_sphere(s.center, s.radius, [s.vp, s.vs, s.rho]);
            if let Some(loss) = &mut model.loss {
                let [lp, ls] = losses(s.vp, s.vs, s.qp, s.qs, "a sphere")?;
                for_sphere(grid, s.center, s.radius, |n| {
                    loss.p[n] = lp as f32;
                    loss.s[n] = ls as f32;
                });
            }
        }
        model.validate()?;
        Ok(model)
    }

    /// The fastest P speed and the slowest wave (S in solids, P in fluids) of the model `cfg`
    /// describes, found without building it, so that a model too large to hold can still be
    /// planned: from the layers that reach a node and the spheres that contain one, or from
    /// the files, read through a piece at a time. A layer that spheres cover entirely still
    /// counts, so in that rare case the answer is conservative. A model that attenuates
    /// is taken as elastic here ([`Model::extremes_in`] takes its mechanisms).
    pub fn extremes(grid: Grid, cfg: &ModelConfig, base: &Path) -> Result<[f64; 2]> {
        Self::extremes_in(grid, cfg, Files::Dir(base), None)
    }

    /// [`Model::extremes`] with the files from `files`: files on disk are streamed, files in
    /// memory read whole. With `mechanisms`, the fastest P speed is the scheme's, that of a
    /// wave of infinite frequency where the model attenuates ([`Model::fastest`]); the slowest
    /// wave is still the model's, at the reference frequency.
    pub fn extremes_in(
        grid: Grid,
        cfg: &ModelConfig,
        files: Files,
        mechanisms: Option<&Mechanisms>,
    ) -> Result<[f64; 2]> {
        let slow = |vp: f64, vs: f64| if vs > 0.0 { vs } else { vp };
        let (mut fast, mut slowest) = (f64::NEG_INFINITY, f64::INFINITY);
        let mut take = |vp: f64, vs: f64, lp: f64, ls: f64| {
            fast = fast.max(match mechanisms {
                Some(m) => m.unrelaxed(vp, vs, lp, ls).vp,
                None => vp,
            });
            slowest = slowest.min(slow(vp, vs));
        };
        match model_files(cfg)? {
            None => {
                // The depths that differ, not every one: a plan of a deep grid holds no profile.
                let layers = Layers::new(grid, cfg)?;
                for k in layers.distinct(grid.n[2]) {
                    let [vp, vs, _] = layers.at(k);
                    let [lp, ls] = layers.loss_at(k);
                    // As the model stores them.
                    let narrow = |v: f64| v as f32 as f64;
                    take(narrow(vp), narrow(vs), narrow(lp), narrow(ls));
                }
            }
            // A section's values are the grid's, so its extremes are too. Read through a row
            // at a time, on disk or in memory (a page's 32-bit WebAssembly holds the files
            // once, not decoded again).
            Some(names) => match files {
                Files::Dir(base) => {
                    let open = |p: &Path| -> Result<npy::Stream> {
                        let path = base.join(p);
                        npy::stream(&path).with_context(|| format!("reading {}", path.display()))
                    };
                    scan(grid, open, names, &mut take)?;
                }
                Files::Memory(_) => {
                    let open = |p: &Path| -> Result<npy::Stream<&[u8]>> {
                        npy::stream_in(files.held(p)?)
                            .with_context(|| format!("reading {}", p.display()))
                    };
                    scan(grid, open, names, &mut take)?;
                }
            },
        }
        // rho sets no speed, but setting up reads it: one it would refuse is refused here.
        if let Some(names) = model_files(cfg)? {
            is_section(&files.shape(&names.rho)?, grid, &names.rho)?;
        }
        for s in &cfg.spheres {
            // The node nearest the centre: the distance is a sum over the axes, so the nearest
            // index along each one.
            let r2: f64 = (0..3)
                .map(|a| {
                    let i = (s.center[a] / grid.h[a])
                        .round()
                        .clamp(0.0, (grid.n[a] - 1) as f64);
                    (i * grid.h[a] - s.center[a]).powi(2)
                })
                .sum();
            if r2 <= s.radius * s.radius {
                if mechanisms.is_some() {
                    let [lp, ls] = losses(s.vp, s.vs, s.qp, s.qs, "a sphere")?;
                    // As the model stores them.
                    let narrow = |v: f64| v as f32 as f64;
                    take(narrow(s.vp), narrow(s.vs), narrow(lp), narrow(ls));
                } else {
                    take(s.vp, s.vs, 0.0, 0.0);
                }
            }
        }
        Ok([fast, slowest])
    }

    /// The fastest P speed the scheme steps, which bounds its time step: the model's, or with
    /// `mechanisms` that of a wave of infinite frequency, the unrelaxed moduli's, where the
    /// model attenuates.
    pub fn fastest(&self, mechanisms: Option<&Mechanisms>) -> f64 {
        let (Some(loss), Some(m)) = (&self.loss, mechanisms) else {
            return self.vp_range()[1];
        };
        // Most nodes are their neighbour's medium again: keep the last answer.
        let mut last = ([0.0f32; 4], 0.0);
        let mut fast = f64::NEG_INFINITY;
        for n in 0..self.vp.len() {
            let node = [self.vp[n], self.vs[n], loss.p[n], loss.s[n]];
            if node != last.0 {
                let [vp, vs, lp, ls] = node.map(f64::from);
                last = (node, m.unrelaxed(vp, vs, lp, ls).vp);
            }
            fast = fast.max(last.1);
        }
        fast
    }

    /// The most the fastest wave the scheme steps at a node, of infinite frequency, outruns
    /// the model's vp there with `mechanisms`: 1 where nothing attenuates. An inversion's
    /// bound on vp, which the time step sets for the scheme's speeds, is that much lower.
    pub fn stiffening(&self, mechanisms: Option<&Mechanisms>) -> f64 {
        let (Some(loss), Some(m)) = (&self.loss, mechanisms) else {
            return 1.0;
        };
        let mut last = ([0.0f32; 4], 1.0);
        let mut most = 1.0f64;
        for n in 0..self.vp.len() {
            let node = [self.vp[n], self.vs[n], loss.p[n], loss.s[n]];
            if node != last.0 {
                let [vp, vs, lp, ls] = node.map(f64::from);
                last = (node, m.unrelaxed(vp, vs, lp, ls).vp / vp);
            }
            most = most.max(last.1);
        }
        most
    }

    /// [`Model::stiffening`] at its most while 1/Qp and 1/Qs stay at or below `most` where
    /// one is given, each node's own otherwise: an inversion with the quality factors among
    /// its unknowns bounds vp by it. A node's is taken at its own losses and at the bounds,
    /// each alone and together; it grows with what P waves lose, whichever modulus loses it.
    pub fn stiffening_up_to(&self, mechanisms: Option<&Mechanisms>, most: [Option<f64>; 2]) -> f64 {
        let (Some(loss), Some(m)) = (&self.loss, mechanisms) else {
            return 1.0;
        };
        if most == [None; 2] {
            return self.stiffening(mechanisms);
        }
        let mut last = ([0.0f32; 4], 1.0);
        let mut largest = 1.0f64;
        for n in 0..self.vp.len() {
            let node = [self.vp[n], self.vs[n], loss.p[n], loss.s[n]];
            if node != last.0 {
                let [vp, vs, lp, ls] = node.map(f64::from);
                let mut stiffest = 1.0f64;
                for p in [Some(lp), most[0]].into_iter().flatten() {
                    for s in [Some(ls), most[1].filter(|_| vs > 0.0)]
                        .into_iter()
                        .flatten()
                    {
                        stiffest = stiffest.max(m.unrelaxed(vp, vs, p, s).vp / vp);
                    }
                }
                last = (node, stiffest);
            }
            largest = largest.max(last.1);
        }
        largest
    }

    fn layered(grid: Grid, cfg: &ModelConfig) -> Result<Self> {
        let mut model = Self::homogeneous(grid, 0.0, 0.0, 0.0);
        let plane = grid.n[0] * grid.n[1];
        let layers = Layers::new(grid, cfg)?;
        if cfg.attenuates() {
            let n = grid.interior_len();
            model.loss = Some(Loss {
                p: vec![0.0; n],
                s: vec![0.0; n],
            });
        }
        for k in 0..grid.n[2] {
            let [vp, vs, rho] = layers.at(k);
            let range = k * plane..(k + 1) * plane;
            model.vp[range.clone()].fill(vp as f32);
            model.vs[range.clone()].fill(vs as f32);
            model.rho[range.clone()].fill(rho as f32);
            if let Some(loss) = &mut model.loss {
                let [lp, ls] = layers.loss_at(k);
                loss.p[range.clone()].fill(lp as f32);
                loss.s[range].fill(ls as f32);
            }
        }
        Ok(model)
    }

    /// Sets [vp, vs, rho] at every node within `radius` of `center`.
    pub fn fill_sphere(&mut self, center: [f64; 3], radius: f64, props: [f64; 3]) {
        let g = self.grid;
        for_sphere(g, center, radius, |n| {
            self.vp[n] = props[0] as f32;
            self.vs[n] = props[1] as f32;
            self.rho[n] = props[2] as f32;
        });
    }

    /// Checks that every node is physical: positive density and P speed, a non-negative S
    /// speed, and a positive bulk modulus (vp² > 4/3 vs²).
    pub fn validate(&self) -> Result<()> {
        let n = self.grid.interior_len();
        ensure!(
            self.vp.len() == n && self.vs.len() == n && self.rho.len() == n,
            "model arrays don't match the grid"
        );
        for idx in 0..n {
            let (vp, vs, rho) = (self.vp[idx], self.vs[idx], self.rho[idx]);
            let ok = vp.is_finite()
                && vs.is_finite()
                && rho.is_finite()
                && vp > 0.0
                && vs >= 0.0
                && rho > 0.0
                && 3.0 * vp * vp > 4.0 * vs * vs;
            if !ok {
                let [i, j, k] = node_of(self.grid, idx);
                anyhow::bail!(
                    "unphysical model at node ({i}, {j}, {k}): vp {vp}, vs {vs}, rho {rho}"
                );
            }
        }
        if let Some(loss) = &self.loss {
            ensure!(
                loss.p.len() == n && loss.s.len() == n,
                "the model's quality factors don't match the grid"
            );
            // A little above 1/MIN_Q, for the rounding of one stored as 1/Q.
            let most = (1.0 / MIN_Q * (1.0 + 1e-6)) as f32;
            for idx in 0..n {
                let (p, s) = (loss.p[idx], loss.s[idx]);
                ensure!(
                    (0.0..=most).contains(&p) && (0.0..=most).contains(&s),
                    "unphysical attenuation at node {:?}: 1/Qp {p}, 1/Qs {s} (a quality factor \
                     is {MIN_Q} or more)",
                    node_of(self.grid, idx)
                );
            }
        }
        Ok(())
    }

    /// The values of `p` at every node: of a quality factor 1/Q, as the model holds it, and
    /// nothing in a model that doesn't attenuate; nothing for an impedance or a Lamé
    /// parameter, which the model doesn't hold ([`crate::parametrisation`] derives them).
    pub fn values(&self, p: Parameter) -> &[f32] {
        match p {
            Parameter::Vp => &self.vp,
            Parameter::Vs => &self.vs,
            Parameter::Rho => &self.rho,
            Parameter::Qp => self.loss.as_ref().map_or(&[], |l| &l.p),
            Parameter::Qs => self.loss.as_ref().map_or(&[], |l| &l.s),
            Parameter::Ip | Parameter::Is | Parameter::Lambda | Parameter::Mu => &[],
        }
    }

    /// The values of `p` at every node, to change.
    pub fn values_mut(&mut self, p: Parameter) -> &mut [f32] {
        match p {
            Parameter::Vp => &mut self.vp,
            Parameter::Vs => &mut self.vs,
            Parameter::Rho => &mut self.rho,
            Parameter::Qp => self.loss.as_mut().map_or(&mut [], |l| &mut l.p),
            Parameter::Qs => self.loss.as_mut().map_or(&mut [], |l| &mut l.s),
            Parameter::Ip | Parameter::Is | Parameter::Lambda | Parameter::Mu => &mut [],
        }
    }

    /// vp, vs and ρ at node `n`.
    pub fn medium(&self, n: usize) -> [f64; 3] {
        [self.vp[n] as f64, self.vs[n] as f64, self.rho[n] as f64]
    }

    /// Bytes its arrays hold.
    pub fn memory_bytes(&self) -> usize {
        let loss = self.loss.as_ref().map_or(0, |l| l.p.len() + l.s.len());
        4 * (self.vp.len() + self.vs.len() + self.rho.len() + loss)
    }

    /// The model on the nodes `xs` along x alone, on a grid of those nodes with the same
    /// spacing and halo: a slab's window of it (crate::slabs).
    pub fn window(&self, xs: std::ops::Range<usize>) -> Self {
        let g = self.grid;
        assert!(
            xs.end <= g.n[0] && !xs.is_empty(),
            "the window is off the model"
        );
        let take = |v: &[f32]| -> Vec<f32> {
            v.chunks(g.n[0])
                .flat_map(|row| row[xs.clone()].iter().copied())
                .collect()
        };
        Self {
            grid: Grid {
                n: [xs.len(), g.n[1], g.n[2]],
                ..g
            },
            vp: take(&self.vp),
            vs: take(&self.vs),
            rho: take(&self.rho),
            loss: self.loss.as_ref().map(|loss| Loss {
                p: take(&loss.p),
                s: take(&loss.s),
            }),
        }
    }

    /// Writes `vp.npy`, `vs.npy` and `rho.npy` into `dir`, shaped (nz, ny, nx), ready for
    /// `[model.files]`; and `qp.npy` and `qs.npy` if the model attenuates, infinite where
    /// nothing is lost.
    pub fn write(&self, dir: &Path) -> Result<()> {
        for p in Parameter::ALL {
            npy::write(
                &dir.join(format!("{}.npy", p.name())),
                &self.grid.shape(),
                self.values(p),
            )?;
        }
        if let Some(loss) = &self.loss {
            for (name, loss) in [("qp", &loss.p), ("qs", &loss.s)] {
                let q: Vec<f32> = loss.iter().map(|l| 1.0 / l).collect();
                npy::write(&dir.join(format!("{name}.npy")), &self.grid.shape(), &q)?;
            }
        }
        Ok(())
    }

    pub fn vp_range(&self) -> [f64; 2] {
        range(&self.vp)
    }

    pub fn vs_range(&self) -> [f64; 2] {
        range(&self.vs)
    }

    pub fn rho_range(&self) -> [f64; 2] {
        range(&self.rho)
    }

    /// The slowest wave anywhere: S in solids, P in fluids. It sets the shortest wavelength.
    pub fn slowest_wave(&self) -> f64 {
        self.vp
            .iter()
            .zip(&self.vs)
            .map(|(&vp, &vs)| if vs > 0.0 { vs } else { vp })
            .fold(f32::INFINITY, f32::min) as f64
    }
}

/// The node (i, j, k) whose interior index is `idx`.
fn node_of(grid: Grid, idx: usize) -> [usize; 3] {
    let [nx, ny, _] = grid.n;
    [idx % nx, idx / nx % ny, idx / (nx * ny)]
}

/// Hands `take` the interior index of every node within `radius` of `center`.
fn for_sphere(g: Grid, center: [f64; 3], radius: f64, mut take: impl FnMut(usize)) {
    for k in 0..g.n[2] {
        for j in 0..g.n[1] {
            for i in 0..g.n[0] {
                let p = g.position([i, j, k]);
                let r2: f64 = (0..3).map(|a| (p[a] - center[a]).powi(2)).sum();
                if r2 <= radius * radius {
                    take(g.interior_idx(i, j, k));
                }
            }
        }
    }
}

fn range(v: &[f32]) -> [f64; 2] {
    let (lo, hi) = v
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &x| {
            (lo.min(x), hi.max(x))
        });
    [lo as f64, hi as f64]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Interfaces, LayerConfig, SphereConfig};

    fn layer(top: f64, vp: f64) -> LayerConfig {
        LayerConfig {
            top,
            vp,
            vs: vp / 2.0,
            rho: 2000.0,
            qp: None,
            qs: None,
        }
    }

    /// A layer that attenuates.
    fn lossy(top: f64, vp: f64, qp: Option<f64>, qs: Option<f64>) -> LayerConfig {
        LayerConfig {
            qp,
            qs,
            ..layer(top, vp)
        }
    }

    #[test]
    fn layers_cover_the_nodes_below_their_tops() {
        let g = Grid::new([4, 4, 10], [10.0; 3]);
        let cfg = ModelConfig {
            // Out of order on purpose.
            layers: vec![layer(30.0, 3000.0), layer(0.0, 2000.0)],
            files: None,
            spheres: vec![],
            interfaces: Interfaces::Nodes,
        };
        let m = Model::from_config(g, &cfg, Path::new(".")).unwrap();
        assert_eq!(m.vp[g.interior_idx(0, 0, 2)], 2000.0);
        assert_eq!(m.vp[g.interior_idx(0, 0, 3)], 3000.0); // on the interface: the layer below
        assert_eq!(m.vp[g.interior_idx(3, 3, 9)], 3000.0);
        assert_eq!(m.vp_range(), [2000.0, 3000.0]);
        assert_eq!(m.slowest_wave(), 1000.0);
    }

    #[test]
    fn the_band_limited_step_is_odd_and_overshoots_by_seven_percent() {
        assert_eq!(band_limited_step(0.0), 0.5);
        assert_eq!(band_limited_step(-BAND_HALF_WIDTH), 0.0);
        assert_eq!(band_limited_step(BAND_HALF_WIDTH), 1.0);
        for u in [0.3, 0.5, 1.0, 1.7, 2.5, 3.9] {
            let (a, b) = (band_limited_step(u), band_limited_step(-u));
            assert!((a + b - 1.0).abs() < 1e-12, "{u}: {a} + {b}");
        }
        let peak = (0..=800)
            .map(|m| band_limited_step(m as f64 / 200.0))
            .fold(0.0, f64::max);
        assert!((peak - 1.0733).abs() < 1e-4, "{peak}");
        // Smooth enough that the step doesn't jump where the quadrature gains an interval.
        let (a, b) = (band_limited_step(0.999_999), band_limited_step(1.000_001));
        assert!((a - b).abs() < 1e-9, "{a} {b}");
    }

    fn band_limited(layers: Vec<LayerConfig>, nz: usize) -> (Grid, ModelConfig, Model) {
        let g = Grid::new([2, 2, nz], [10.0; 3]);
        let cfg = ModelConfig {
            layers,
            files: None,
            spheres: vec![],
            interfaces: Interfaces::BandLimited,
        };
        let m = Model::from_config(g, &cfg, Path::new(".")).unwrap();
        // What a run is planned with is what it gets.
        let extremes = Model::extremes(g, &cfg, Path::new(".")).unwrap();
        assert_eq!(extremes, [m.vp_range()[1], m.slowest_wave()]);
        (g, cfg, m)
    }

    fn at(m: &Model, k: usize) -> [f64; 3] {
        let n = m.grid.interior_idx(0, 0, k);
        [m.vp[n], m.vs[n], m.rho[n]].map(f64::from)
    }

    fn compliances([vp, vs, rho]: [f64; 3]) -> [f64; 2] {
        [1.0 / (rho * vp * vp), 1.0 / (rho * vs * vs)]
    }

    #[test]
    fn band_limited_layers_follow_their_interfaces_between_the_nodes() {
        let (upper, lower) = (layer(0.0, 2000.0), layer(100.0, 3000.0));
        let (_, _, m) = band_limited(vec![upper.clone(), lower.clone()], 21);
        let props = |l: &LayerConfig| [l.vp, l.vs, l.rho];
        // Beyond four nodes either side, each layer as it is.
        for k in [0, 5, 15, 20] {
            let want = props(if k < 10 { &upper } else { &lower });
            for (a, b) in at(&m, k).iter().zip(want) {
                assert!((a - b).abs() < 1e-3 * b, "node {k}: {a} vs {b}");
            }
        }
        // On the interface, the mean density and the mean compliances.
        let [c, d] = compliances(at(&m, 10));
        let [c1, d1] = compliances(props(&upper));
        let [c2, d2] = compliances(props(&lower));
        assert!((c / (0.5 * (c1 + c2)) - 1.0).abs() < 1e-6);
        assert!((d / (0.5 * (d1 + d2)) - 1.0).abs() < 1e-6);
        assert!((at(&m, 10)[2] - 2000.0).abs() < 1e-3);
        // Moved by a node, the profile moves by a node; moved by part of one, it changes.
        let moved = |top: f64| {
            let (_, _, m) = band_limited(vec![upper.clone(), layer(top, 3000.0)], 21);
            m
        };
        let (a, b) = (moved(100.0), moved(110.0));
        for k in 1..21 {
            assert_eq!(at(&a, k - 1), at(&b, k));
        }
        assert_ne!(at(&moved(103.0), 10), at(&a, 10));
    }

    #[test]
    fn a_few_depths_take_every_value_the_layers_do() {
        let fluid = LayerConfig {
            top: 0.0,
            vp: 1500.0,
            vs: 0.0,
            rho: 1000.0,
            qp: None,
            qs: None,
        };
        let cases = [
            vec![layer(0.0, 2000.0)],
            vec![
                layer(-20.0, 2000.0),
                layer(123.4, 2600.0),
                layer(127.0, 1800.0),
            ],
            // A contrast cell-averaged, one band-limited, interfaces on nodes and between.
            vec![
                layer(0.0, 1500.0),
                layer(300.0, 6000.0),
                layer(455.0, 6500.0),
            ],
            vec![fluid.clone(), layer(41.3, 3000.0), layer(800.0, 3500.0)],
            vec![
                fluid.clone(),
                lossy(41.3, 3000.0, Some(80.0), Some(30.0)),
                lossy(263.0, 3300.0, None, Some(55.0)),
                layer(800.0, 3500.0),
            ],
            // Interfaces below the grid, and close together.
            (0..30)
                .map(|i| layer(i as f64 * 17.3, 2000.0 + 50.0 * i as f64))
                .collect(),
            vec![layer(0.0, 2000.0), layer(5000.0, 3000.0)],
        ];
        for layers in cases {
            for interfaces in [Interfaces::Nodes, Interfaces::BandLimited] {
                for nz in [1, 7, 60, 333] {
                    let grid = Grid::new([2, 1, nz], [10.0; 3]);
                    let cfg = ModelConfig {
                        layers: layers.clone(),
                        files: None,
                        spheres: vec![],
                        interfaces,
                    };
                    let l = Layers::new(grid, &cfg).unwrap();
                    // What the layers lose with them.
                    let bits =
                        |k: usize| (l.at(k).map(f64::to_bits), l.loss_at(k).map(f64::to_bits));
                    let every: std::collections::BTreeSet<_> = (0..nz).map(bits).collect();
                    let few: std::collections::BTreeSet<_> =
                        l.distinct(nz).into_iter().map(bits).collect();
                    assert_eq!(few, every, "{interfaces:?} {nz} {layers:?}");
                }
            }
        }
        // A hundred million depths: a few dozen of them, and the extremes in no time.
        let deep = Grid::new([101, 1, 100_000_000], [10.0; 3]);
        let cfg = ModelConfig {
            layers: vec![layer(0.0, 2000.0), layer(1234.5, 3000.0)],
            files: None,
            spheres: vec![],
            interfaces: Interfaces::BandLimited,
        };
        assert!(Layers::new(deep, &cfg).unwrap().distinct(deep.n[2]).len() < 20);
        let shallow = Grid::new([101, 1, 300], [10.0; 3]);
        assert_eq!(
            Model::extremes(deep, &cfg, Path::new(".")).unwrap(),
            Model::extremes(shallow, &cfg, Path::new(".")).unwrap()
        );
    }

    #[test]
    fn band_limited_layers_keep_a_fluid_where_the_nodes_put_it() {
        let water = LayerConfig {
            top: 0.0,
            vp: 1500.0,
            vs: 0.0,
            rho: 1000.0,
            qp: None,
            qs: None,
        };
        // 2.7 times water's P modulus, so the interface takes the sinc step.
        let sediment = LayerConfig {
            top: 50.0,
            vp: 1800.0,
            vs: 1000.0,
            rho: 1900.0,
            qp: None,
            qs: None,
        };
        let (_, _, m) = band_limited(vec![water, sediment], 15);
        for k in 0..5 {
            assert_eq!(at(&m, k)[1], 0.0, "node {k} should be water");
        }
        // The node on the seafloor is sediment, its shear modulus held to half its P modulus;
        // further down the sediment's own.
        let [vp, vs, _] = at(&m, 5);
        assert!(
            vs > 0.0 && vs * vs <= 0.5 * vp * vp * (1.0 + 1e-6),
            "{vp} {vs}"
        );
        assert!((at(&m, 9)[1] - 1000.0).abs() < 1e-3 * 1000.0);
        // Water's P compliance reaches into the sediment and the sediment's into the water.
        assert!(at(&m, 5)[0] < 1800.0 && at(&m, 4)[0] > 1500.0);
    }

    #[test]
    fn band_limiting_stiffens_no_modulus_much_at_a_large_contrast() {
        // A soft sediment on rock: 48 times the shear modulus. The sinc step's overshoot would
        // make the rock's shear compliance negative next to the interface, so it is
        // cell-averaged: nothing stiffer than the rock, and the node 3 m above the interface
        // takes 20% rock.
        let sediment = LayerConfig {
            top: 0.0,
            vp: 1800.0,
            vs: 400.0,
            rho: 1900.0,
            qp: None,
            qs: None,
        };
        let rock = LayerConfig {
            top: 103.0,
            vp: 4500.0,
            vs: 2600.0,
            rho: 2600.0,
            qp: None,
            qs: None,
        };
        let (_, _, m) = band_limited(vec![sediment.clone(), rock.clone()], 21);
        let [c_rock, d_rock] = compliances([rock.vp, rock.vs, rock.rho]);
        for k in 0..21 {
            let [c, d] = compliances(at(&m, k));
            assert!(
                c >= c_rock * (1.0 - 1e-6) && d >= d_rock * (1.0 - 1e-6),
                "node {k}"
            );
        }
        let [_, d_sediment] = compliances([sediment.vp, sediment.vs, sediment.rho]);
        let [_, d] = compliances(at(&m, 10));
        assert!((d / (0.8 * d_sediment + 0.2 * d_rock) - 1.0).abs() < 1e-5);
        assert_eq!(at(&m, 9)[1], sediment.vs);
        assert_eq!(at(&m, 11)[1], rock.vs);
    }

    #[test]
    fn spheres_overwrite_the_layers() {
        let g = Grid::new([11, 11, 11], [1.0; 3]);
        let cfg = ModelConfig {
            layers: vec![layer(0.0, 2000.0)],
            files: None,
            spheres: vec![SphereConfig {
                center: [5.0, 5.0, 5.0],
                radius: 2.0,
                vp: 1500.0,
                vs: 0.0,
                rho: 1000.0,
                qp: None,
                qs: None,
            }],
            interfaces: Interfaces::Nodes,
        };
        let m = Model::from_config(g, &cfg, Path::new(".")).unwrap();
        assert_eq!(m.vs[g.interior_idx(5, 5, 7)], 0.0);
        assert_eq!(m.vs[g.interior_idx(5, 5, 8)], 1000.0);
        assert_eq!(m.slowest_wave(), 1000.0);
    }

    #[test]
    fn rejects_unphysical_speeds() {
        let g = Grid::new([8, 8, 8], [1.0; 3]);
        assert!(
            Model::homogeneous(g, 1000.0, 900.0, 2000.0)
                .validate()
                .is_err()
        );
        assert!(
            Model::homogeneous(g, 1000.0, 500.0, 0.0)
                .validate()
                .is_err()
        );
        assert!(
            Model::homogeneous(g, 1500.0, 0.0, 1000.0)
                .validate()
                .is_ok()
        );
    }

    use crate::config::ModelFiles;

    #[test]
    fn loads_npy_files_relative_to_the_configuration() {
        let dir = std::env::temp_dir().join(format!("vibe-rations-model-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let g = Grid::new([4, 3, 2], [10.0; 3]);
        let ramp = |base: f32| (0..24).map(|n| base + n as f32).collect::<Vec<_>>();
        for (name, base) in [("vp", 3000.0), ("vs", 1500.0), ("rho", 2500.0)] {
            npy::write(&dir.join(format!("{name}.npy")), &[2, 3, 4], &ramp(base)).unwrap();
        }
        let cfg = ModelConfig {
            layers: vec![],
            files: Some(ModelFiles {
                vp: "vp.npy".into(),
                vs: "vs.npy".into(),
                rho: "rho.npy".into(),
                qp: None,
                qs: None,
            }),
            spheres: vec![],
            interfaces: Interfaces::Nodes,
        };
        let m = Model::from_config(g, &cfg, &dir).unwrap();
        // x fastest: node (3, 2, 1) is the last value.
        assert_eq!(m.vp[g.interior_idx(3, 2, 1)], 3023.0);
        assert_eq!(m.rho[g.interior_idx(1, 0, 0)], 2501.0);
        let wrong = Grid::new([3, 4, 2], [10.0; 3]);
        let e = format!("{:#}", Model::from_config(wrong, &cfg, &dir).unwrap_err());
        assert!(e.contains("shape"), "{e}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn repeats_a_section_along_y_from_disk_or_memory() {
        let dir = std::env::temp_dir().join(format!("vibe-rations-section-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let g = Grid::new([4, 3, 2], [10.0; 3]);
        // (nz, nx) = (2, 4): a value per x and z.
        let section = |base: f32| (0..8).map(|n| base + n as f32).collect::<Vec<_>>();
        let mut held = Vec::new();
        for (name, base) in [("vp", 3000.0), ("vs", 1500.0), ("rho", 2500.0)] {
            let path = dir.join(format!("{name}.npy"));
            npy::write(&path, &[2, 4], &section(base)).unwrap();
            held.push((format!("{name}.npy"), std::fs::read(&path).unwrap()));
        }
        let cfg = ModelConfig {
            layers: vec![],
            files: Some(ModelFiles {
                vp: "vp.npy".into(),
                vs: "vs.npy".into(),
                rho: "rho.npy".into(),
                qp: None,
                qs: None,
            }),
            spheres: vec![],
            interfaces: Interfaces::Nodes,
        };
        let from_disk = Model::from_config(g, &cfg, &dir).unwrap();
        let from_memory = Model::from_files(g, &cfg, Files::Memory(&held)).unwrap();
        for m in [&from_disk, &from_memory] {
            for j in 0..3 {
                assert_eq!(m.vp[g.interior_idx(3, j, 1)], 3007.0);
                assert_eq!(m.vs[g.interior_idx(1, j, 0)], 1501.0);
            }
        }
        assert_eq!(from_disk.rho, from_memory.rho);
        let extremes = [
            Model::extremes(g, &cfg, &dir).unwrap(),
            Model::extremes_in(g, &cfg, Files::Memory(&held), None).unwrap(),
        ];
        assert_eq!(extremes, [[3007.0, 1500.0]; 2]);
        // A file the configuration names but memory doesn't hold.
        let e = format!(
            "{:#}",
            Model::from_files(g, &cfg, Files::Memory(&held[..2])).unwrap_err()
        );
        assert!(e.contains("rho.npy wasn't given"), "{e}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn needs_either_layers_or_files() {
        let g = Grid::new([8, 8, 8], [1.0; 3]);
        let files = Some(ModelFiles {
            vp: "a".into(),
            vs: "b".into(),
            rho: "c".into(),
            qp: None,
            qs: None,
        });
        let none = ModelConfig {
            layers: vec![],
            files: None,
            spheres: vec![],
            interfaces: Interfaces::Nodes,
        };
        assert!(Model::from_config(g, &none, Path::new(".")).is_err());
        let both = ModelConfig {
            layers: vec![layer(0.0, 2000.0)],
            files,
            spheres: vec![],
            interfaces: Interfaces::Nodes,
        };
        let e = format!(
            "{:#}",
            Model::from_config(g, &both, Path::new(".")).unwrap_err()
        );
        assert!(e.contains("not both"), "{e}");
        let deep = ModelConfig {
            layers: vec![layer(10.0, 2000.0)],
            files: None,
            spheres: vec![],
            interfaces: Interfaces::Nodes,
        };
        assert!(Model::from_config(g, &deep, Path::new(".")).is_err());
    }

    /// The mechanisms of LOH.3's runs (Petersson & Sjögreen 2012).
    fn mechanisms() -> Mechanisms {
        Mechanisms::new(3, [0.15, 15.0], 2.5).unwrap()
    }

    #[test]
    fn layers_lose_what_their_quality_factors_say() {
        let g = Grid::new([2, 2, 30], [10.0; 3]);
        let water = LayerConfig {
            top: 0.0,
            vp: 1500.0,
            vs: 0.0,
            rho: 1000.0,
            qp: Some(1000.0),
            // A fluid has no shear to lose.
            qs: Some(7.0),
        };
        let cfg = |interfaces| ModelConfig {
            layers: vec![
                water.clone(),
                lossy(100.0, 2000.0, Some(120.0), Some(40.0)),
                // Elastic, among layers that attenuate.
                layer(200.0, 3000.0),
            ],
            files: None,
            spheres: vec![],
            interfaces,
        };
        assert!(cfg(Interfaces::Nodes).attenuates());
        let loss = |m: &Model, k: usize| {
            let l = m.loss.as_ref().unwrap();
            let n = g.interior_idx(1, 1, k);
            [l.p[n], l.s[n]]
        };
        let nodes = Model::from_config(g, &cfg(Interfaces::Nodes), Path::new(".")).unwrap();
        assert_eq!(loss(&nodes, 9), [1e-3, 0.0]);
        assert_eq!(loss(&nodes, 10), [(1.0f64 / 120.0) as f32, 0.025]);
        assert_eq!(loss(&nodes, 19), loss(&nodes, 10));
        assert_eq!(loss(&nodes, 20), [0.0, 0.0]);
        // Band-limited, the layers as they are away from the interfaces, and between their
        // values beside them; the water has no shear loss up to the node the fluid ends at.
        let smooth = Model::from_config(g, &cfg(Interfaces::BandLimited), Path::new(".")).unwrap();
        for k in [0, 4, 15, 25, 29] {
            assert_eq!(loss(&smooth, k), loss(&nodes, k), "node {k}");
        }
        for k in 5..10 {
            assert_eq!(loss(&smooth, k)[1], 0.0);
        }
        for k in 16..25 {
            let [p, s] = loss(&smooth, k);
            assert!((0.0..=1.0 / 120.0).contains(&p) && (0.0..=0.025).contains(&s));
        }
        let [p, s] = loss(&smooth, 20);
        assert!(p > 1e-3 && p < 8e-3 && s > 5e-3 && s < 0.02, "{p} {s}");
        // What a run is planned with is what it gets: the fastest wave is one of infinite
        // frequency in the rock that attenuates, or the elastic rock's.
        let m = mechanisms();
        for interfaces in [Interfaces::Nodes, Interfaces::BandLimited] {
            let model = Model::from_config(g, &cfg(interfaces), Path::new(".")).unwrap();
            let planned =
                Model::extremes_in(g, &cfg(interfaces), Files::Dir(Path::new(".")), Some(&m));
            assert_eq!(
                planned.unwrap(),
                [model.fastest(Some(&m)), model.slowest_wave()]
            );
            assert!(model.fastest(Some(&m)) >= model.fastest(None));
        }
        // An elastic model has nothing to lose, with mechanisms or without.
        let elastic = Model::homogeneous(g, 3000.0, 1500.0, 2000.0);
        assert_eq!(elastic.fastest(Some(&m)), 3000.0);
        assert!(elastic.loss.is_none());
    }

    #[test]
    fn a_wave_of_infinite_frequency_is_the_fastest() {
        let g = Grid::new([3, 3, 3], [10.0; 3]);
        let m = mechanisms();
        let model = Model::homogeneous(g, 4000.0, 2000.0, 2600.0)
            .attenuating(Some(120.0), Some(40.0))
            .unwrap();
        model.validate().unwrap();
        // LOH.3's layer: shear alone relaxes, and 4/3 of its stiffening reaches the P modulus,
        // to first order in 1/Q (a phase speed is the modulus's real part's only to that).
        let fast = model.fastest(Some(&m));
        let stiff = m.stiffening(1.0 / 40.0);
        let expected = (4000.0f64.powi(2) + 4.0 / 3.0 * 2000.0f64.powi(2) * (stiff - 1.0)).sqrt();
        assert!((fast / expected - 1.0).abs() < 1e-4, "{fast} {expected}");
        assert!(fast > 4030.0 && fast < 4040.0, "{fast}");
        assert_eq!(model.fastest(None), 4000.0);
        assert_eq!(model.memory_bytes(), 4 * 5 * 27);
    }

    #[test]
    fn quality_factors_are_checked() {
        let g = Grid::new([2, 2, 4], [10.0; 3]);
        let build = |qp: Option<f64>, qs: Option<f64>| {
            let cfg = ModelConfig {
                layers: vec![lossy(0.0, 2000.0, qp, qs)],
                files: None,
                spheres: vec![],
                interfaces: Interfaces::Nodes,
            };
            Model::from_config(g, &cfg, Path::new(".")).map(|m| {
                let l = m.loss.unwrap();
                [l.p[0] as f64, l.s[0] as f64]
            })
        };
        let near =
            |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9;
        assert!(near(build(Some(100.0), Some(50.0)).unwrap(), [0.01, 0.02]));
        // Without qp the bulk modulus loses nothing: 1/Qp = 4/3 (vs/vp)² / Qs, vp = 2 vs.
        assert!(near(build(None, Some(50.0)).unwrap(), [0.02 / 3.0, 0.02]));
        // Without qs shear loses nothing; infinity says the same.
        assert!(near(build(Some(100.0), None).unwrap(), [0.01, 0.0]));
        assert!(near(
            build(Some(f64::INFINITY), Some(f64::INFINITY)).unwrap(),
            [0.0, 0.0]
        ));
        // The most P waves may keep: Qp = 3/4 (vp/vs)² Qs = 3 Qs here.
        assert!(build(Some(150.0), Some(50.0)).is_ok());
        let e = format!("{:#}", build(Some(151.0), Some(50.0)).unwrap_err());
        assert!(
            e.contains("the layer at 0 m") && e.contains("amplify"),
            "{e}"
        );
        for (qp, qs) in [
            (Some(4.9), None),
            (None, Some(0.0)),
            (Some(-3.0), None),
            (Some(f64::NAN), None),
        ] {
            let e = format!("{:#}", build(qp, qs).unwrap_err());
            assert!(e.contains("5 or more"), "{e}");
        }
        assert!(build(Some(15.0), Some(5.0)).is_ok());
        // A model changed by hand is checked too.
        let mut model = Model::homogeneous(g, 2000.0, 1000.0, 2000.0)
            .attenuating(Some(100.0), Some(50.0))
            .unwrap();
        model.loss.as_mut().unwrap().s[3] = 0.25;
        let e = format!("{:#}", model.validate().unwrap_err());
        assert!(e.contains("[1, 1, 0]") && e.contains("attenuation"), "{e}");
    }

    #[test]
    fn spheres_bring_their_own_losses() {
        let g = Grid::new([11, 11, 11], [1.0; 3]);
        let sphere = |qp, qs| SphereConfig {
            center: [5.0, 5.0, 5.0],
            radius: 2.0,
            vp: 1800.0,
            vs: 900.0,
            rho: 1900.0,
            qp,
            qs,
        };
        let cfg = |layer: LayerConfig, sphere: SphereConfig| ModelConfig {
            layers: vec![layer],
            files: None,
            spheres: vec![sphere],
            interfaces: Interfaces::Nodes,
        };
        let (inside, outside) = (g.interior_idx(5, 5, 6), g.interior_idx(0, 0, 0));
        // A sphere that attenuates in an elastic layer.
        let c = cfg(layer(0.0, 2000.0), sphere(Some(60.0), Some(20.0)));
        let m = Model::from_config(g, &c, Path::new(".")).unwrap();
        let l = m.loss.as_ref().unwrap();
        assert_eq!([l.p[inside], l.s[inside]], [(1.0f64 / 60.0) as f32, 0.05]);
        assert_eq!([l.p[outside], l.s[outside]], [0.0, 0.0]);
        let mech = mechanisms();
        let planned = Model::extremes_in(g, &c, Files::Dir(Path::new(".")), Some(&mech)).unwrap();
        assert_eq!(planned, [m.fastest(Some(&mech)), m.slowest_wave()]);
        // An elastic sphere in a layer that attenuates.
        let c = cfg(
            lossy(0.0, 2000.0, Some(60.0), Some(20.0)),
            sphere(None, None),
        );
        let m = Model::from_config(g, &c, Path::new(".")).unwrap();
        let l = m.loss.as_ref().unwrap();
        assert_eq!([l.p[inside], l.s[inside]], [0.0, 0.0]);
        assert_eq!(l.s[outside], 0.05);
        // Neither attenuates: no losses are held.
        let c = cfg(layer(0.0, 2000.0), sphere(None, None));
        assert!(
            Model::from_config(g, &c, Path::new("."))
                .unwrap()
                .loss
                .is_none()
        );
        let c = cfg(layer(0.0, 2000.0), sphere(Some(2.0), None));
        let e = format!(
            "{:#}",
            Model::from_config(g, &c, Path::new(".")).unwrap_err()
        );
        assert!(e.contains("a sphere"), "{e}");
    }

    #[test]
    fn quality_factors_come_from_files_and_go_back() {
        let dir = std::env::temp_dir().join(format!("vibe-rations-q-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let g = Grid::new([4, 3, 2], [10.0; 3]);
        let ramp =
            |base: f32, step: f32| (0..24).map(|n| base + step * n as f32).collect::<Vec<_>>();
        let mut held = Vec::new();
        let mut write = |name: &str, shape: &[usize], values: &[f32]| {
            let path = dir.join(name);
            npy::write(&path, shape, values).unwrap();
            held.push((name.to_string(), std::fs::read(&path).unwrap()));
        };
        write("vp.npy", &[2, 3, 4], &ramp(3000.0, 1.0));
        write("vs.npy", &[2, 3, 4], &ramp(1500.0, 1.0));
        write("rho.npy", &[2, 3, 4], &ramp(2500.0, 1.0));
        // Q rising with the node, and nothing lost at the last one.
        let mut qs = ramp(20.0, 2.0);
        qs[23] = f32::INFINITY;
        write("qs.npy", &[2, 3, 4], &qs);
        write("qp.npy", &[2, 3, 4], &ramp(40.0, 4.0));
        // A section of Q, (nz, nx), beside whole grids of speeds.
        write(
            "qs-section.npy",
            &[2, 4],
            &[20.0, 30.0, 40.0, 50.0, 60.0, 70.0, 80.0, 90.0],
        );
        // And sections of vs and qp, to lie beside whole grids of vp and qs.
        let section = |base: f32, step: f32| ramp(base, step)[..8].to_vec();
        write("vs-section.npy", &[2, 4], &section(1500.0, 1.0));
        write("qp-section.npy", &[2, 4], &section(40.0, 4.0));
        let cfg = |qp: Option<&str>, qs: Option<&str>| ModelConfig {
            layers: vec![],
            files: Some(ModelFiles {
                vp: "vp.npy".into(),
                vs: "vs.npy".into(),
                rho: "rho.npy".into(),
                qp: qp.map(Into::into),
                qs: qs.map(Into::into),
            }),
            spheres: vec![],
            interfaces: Interfaces::Nodes,
        };
        let both = cfg(Some("qp.npy"), Some("qs.npy"));
        assert_eq!(both.file_paths().count(), 5);
        assert!(both.attenuates() && !cfg(None, None).attenuates());
        let m = Model::from_config(g, &both, &dir).unwrap();
        let l = m.loss.clone().unwrap();
        assert_eq!([l.p[0], l.s[0]], [0.025, 0.05]);
        assert_eq!([l.p[5], l.s[5]], [1.0 / 60.0, 1.0 / 30.0]);
        assert_eq!(l.s[23], 0.0);
        // From memory the same, and the plan's fastest wave is the model's, streamed.
        let mech = mechanisms();
        let memory = Model::from_files(g, &both, Files::Memory(&held)).unwrap();
        assert_eq!(memory.loss, m.loss);
        for files in [Files::Dir(&dir), Files::Memory(&held)] {
            let planned = Model::extremes_in(g, &both, files, Some(&mech)).unwrap();
            assert_eq!(planned, [m.fastest(Some(&mech)), m.slowest_wave()]);
            assert!(planned[0] > 3023.0 + 10.0, "{planned:?}");
        }
        // qs alone: the bulk modulus loses nothing.
        let shear = Model::from_config(g, &cfg(None, Some("qs.npy")), &dir).unwrap();
        let ls = shear.loss.unwrap();
        let (vp, vs) = (3000.0f64, 1500.0f64);
        assert!((ls.p[0] as f64 - 4.0 / 3.0 * (vs / vp).powi(2) / 20.0).abs() < 1e-9);
        assert_eq!(ls.s, l.s);
        // A section repeats along y.
        let section = Model::from_config(g, &cfg(None, Some("qs-section.npy")), &dir).unwrap();
        let lsec = section.loss.unwrap();
        for j in 0..3 {
            assert_eq!(lsec.s[g.interior_idx(2, j, 1)], 1.0 / 80.0);
        }
        // Written out, the quality factors read back as the same losses to rounding.
        let out = dir.join("written");
        std::fs::create_dir_all(&out).unwrap();
        m.write(&out).unwrap();
        let back = Model::from_config(g, &both, &out).unwrap();
        assert_eq!((back.vp, back.rho), (m.vp.clone(), m.rho.clone()));
        for (a, b) in back.loss.unwrap().s.iter().zip(&l.s) {
            assert!((a - b).abs() <= 2.0 * f32::EPSILON * b, "{a} {b}");
        }
        // A quality factor no medium has names its node.
        let mut bad = ramp(40.0, 4.0);
        bad[6] = 3.0;
        npy::write(&dir.join("qp.npy"), &[2, 3, 4], &bad).unwrap();
        let e = format!("{:#}", Model::from_config(g, &both, &dir).unwrap_err());
        assert!(e.contains("[2, 1, 0]") && e.contains("qp = 3"), "{e}");
        assert!(Model::extremes_in(g, &both, Files::Dir(&dir), Some(&mech)).is_err());
        // Each file is the whole grid or a section by itself, and the plan pairs their nodes
        // as the model does: here every node is a medium of its own, so its fastest wave is
        // the model's only if they are paired so.
        let mixed = ModelConfig {
            files: Some(ModelFiles {
                vp: "vp.npy".into(),
                vs: "vs-section.npy".into(),
                rho: "rho.npy".into(),
                qp: Some("qp-section.npy".into()),
                qs: Some("qs.npy".into()),
            }),
            ..cfg(None, None)
        };
        let m = Model::from_config(g, &mixed, &dir).unwrap();
        let (vs, lp) = (&m.vs, &m.loss.as_ref().unwrap().p);
        assert!(vs[g.interior_idx(1, 2, 1)] == 1505.0 && lp[g.interior_idx(3, 1, 0)] > 0.0);
        for files in [Files::Dir(&dir), Files::Memory(&held)] {
            let planned = Model::extremes_in(g, &mixed, files, Some(&mech)).unwrap();
            assert_eq!(planned, [m.fastest(Some(&mech)), m.slowest_wave()]);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
