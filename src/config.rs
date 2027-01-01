//! The TOML run configuration. `examples/` has annotated configurations.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::grid::Grid;
use crate::parametrisation::Family;
use crate::receiver::Component;
use crate::source::{Mechanism, Wavelet, double_couple};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub grid: GridConfig,
    pub time: TimeConfig,
    #[serde(default)]
    pub boundary: BoundaryConfig,
    #[serde(default)]
    pub scheme: SchemeConfig,
    /// How a model's Q becomes relaxation mechanisms; a model without `qp` or `qs` ignores it.
    #[serde(default)]
    pub attenuation: AttenuationConfig,
    pub model: ModelConfig,
    #[serde(default, rename = "source")]
    pub sources: Vec<SourceConfig>,
    #[serde(default)]
    pub receivers: ReceiversConfig,
    #[serde(default, rename = "snapshot")]
    pub snapshots: Vec<SnapshotConfig>,
    #[serde(default)]
    pub output: OutputConfig,
    /// What `invert` does; nothing else reads it.
    pub inversion: Option<InversionConfig>,
}

impl Config {
    pub fn from_toml(text: &str) -> Result<Self> {
        Ok(toml::from_str(text)?)
    }

    /// The configuration written out, for another process to read back with
    /// [`Config::from_toml`] as the same configuration, every number to the bit.
    pub fn to_toml(&self) -> Result<String> {
        Ok(toml::to_string(self)?)
    }

    pub fn load(path: &Path) -> Result<Self> {
        let text =
            fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        Self::from_toml(&text).with_context(|| format!("in {}", path.display()))
    }

    /// The same run with only source `s`: one shot of a survey whose sources fire one at a
    /// time, as an inversion takes them.
    pub fn shot(&self, s: usize) -> Result<Self> {
        ensure!(
            s < self.sources.len(),
            "there is no source {s}; the configuration has {}",
            self.sources.len()
        );
        let mut shot = Self {
            sources: vec![self.sources[s].clone()],
            ..self.clone()
        };
        // One medium for every shot: left to themselves, a shot's mechanisms would follow
        // its own wavelet, and the model's speeds would be those at another frequency in
        // each.
        if self.model.attenuates() {
            let (band, reference) = self.attenuation_band()?;
            shot.attenuation.band = Some(band);
            shot.attenuation.reference_frequency = Some(reference);
        }
        Ok(shot)
    }

    /// The band Q is held over and the frequency the model's speeds are given at, in Hz, as
    /// a run of every source takes them (`[attenuation]`): as written, else the two decades
    /// up to the sources' highest frequency, and their dominant frequency.
    pub fn attenuation_band(&self) -> Result<([f64; 2], f64)> {
        ensure!(
            !self.sources.is_empty(),
            "the configuration has no [[source]]"
        );
        let mut f_max = 0.0f64;
        let mut f_dominant = 0.0f64;
        for source in &self.sources {
            let wavelet = source.wavelet.wavelet()?;
            f_max = f_max.max(wavelet.max_frequency());
            f_dominant = f_dominant.max(wavelet.dominant_frequency());
        }
        let a = &self.attenuation;
        Ok((
            a.band.unwrap_or([f_max / 100.0, f_max]),
            a.reference_frequency.unwrap_or(f_dominant),
        ))
    }

    /// Writes `[attenuation]`'s band and reference frequency out as a run of every source
    /// takes them, so that a run of fewer of them (a shot of an inversion) steps the same
    /// medium.
    pub fn pin_attenuation(&mut self) -> Result<()> {
        let (band, reference) = self.attenuation_band()?;
        self.attenuation.band = Some(band);
        self.attenuation.reference_frequency = Some(reference);
        Ok(())
    }
}

/// The directory, under a run's output directory, of shot `s`'s results.
pub fn shot_dir(s: usize) -> String {
    format!("shot-{s:03}")
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct GridConfig {
    /// Nodes along x, y and z. One along y makes a 2D run in the x–z plane (plane strain:
    /// nothing varies along y), whose sources are line sources per metre along y
    /// ([`crate::grid`]).
    pub points: [usize; 3],
    /// Node spacing in metres: one number, or one per axis (along y ignored in 2D).
    pub spacing: Spacing,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Spacing {
    Uniform(f64),
    PerAxis([f64; 3]),
}

impl GridConfig {
    pub fn grid(&self) -> Result<Grid> {
        let h = match self.spacing {
            Spacing::Uniform(h) => [h; 3],
            Spacing::PerAxis(h) => h,
        };
        ensure!(h.iter().all(|&h| h > 0.0), "grid spacing must be positive");
        ensure!(
            self.points.iter().all(|&n| n >= 8)
                || self.points[1] == 1 && self.points[0] >= 8 && self.points[2] >= 8,
            "the grid needs at least 8 nodes along each axis, or one along y for a 2D run"
        );
        Ok(Grid::new(self.points, h))
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TimeConfig {
    /// Simulated time, in seconds.
    pub duration: f64,
    /// Time step, in seconds. By default `courant` times the stability limit.
    pub dt: Option<f64>,
    /// Fraction of the stability limit to step at when `dt` is not given; by default
    /// [`default_courant`] for the stencil order.
    pub courant: Option<f64>,
}

/// The time step that suits the scheme, as a fraction of the stability limit. With the time
/// error removed from the traces (`remove_time_dispersion`, the default) a large step costs no
/// accuracy. Without it, up to fourth order a large step is still best, because its time error
/// partly cancels the spatial one, but longer stencils need a small one (README, "Accuracy").
pub fn default_courant(order: usize, remove_time_dispersion: bool) -> f64 {
    if order <= 4 || remove_time_dispersion {
        0.85
    } else {
        0.3
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BoundaryConfig {
    /// Thickness of the absorbing layers, in nodes.
    #[serde(default = "default_pml_width")]
    pub pml_width: usize,
    /// A free surface at z = 0 instead of an absorbing layer.
    #[serde(default = "default_true")]
    pub free_surface: bool,
    /// Theoretical reflection coefficient of the layers; by default from their width.
    pub pml_reflection: Option<f64>,
    #[serde(default = "default_kappa_max")]
    pub pml_kappa_max: f64,
    #[serde(default = "default_pml_power")]
    pub pml_power: f64,
    /// Frequency, in Hz, that sets α_max = π f; by default the sources' dominant frequency.
    pub pml_alpha_frequency: Option<f64>,
    /// Plain damping in the side layers, with a free surface, as a fraction of theirs: it keeps
    /// them stable for surface waves in soft, high-Poisson's-ratio media. 0 turns it off.
    #[serde(default = "default_pml_sponge")]
    pub pml_sponge: f64,
    /// The P-wave speed that sets the layers' damping, in m/s; by default the model's
    /// fastest. An inversion holds it at the starting model's, so the layers don't change
    /// as the model does.
    pub pml_vp_max: Option<f64>,
    /// Sources and receivers near the free surface read the fields mirrored evenly above it
    /// continued with their slope at the surface, estimated from the values below, rather
    /// than as if flat (`Solver::continue_with_slope`). Off by default: it removes the
    /// mirror's kink, which made a Rayleigh wave about 11% too strong per unit kh at each end
    /// on the surface, but reaches six nodes down and misreads steep waves near the band's top.
    #[serde(default)]
    pub surface_slope: bool,
}

impl Default for BoundaryConfig {
    fn default() -> Self {
        Self {
            pml_width: default_pml_width(),
            free_surface: true,
            pml_reflection: None,
            pml_kappa_max: default_kappa_max(),
            pml_power: default_pml_power(),
            pml_alpha_frequency: None,
            pml_sponge: default_pml_sponge(),
            pml_vp_max: None,
            surface_slope: false,
        }
    }
}

fn default_pml_width() -> usize {
    20
}
fn default_true() -> bool {
    true
}
fn default_kappa_max() -> f64 {
    1.0
}
fn default_pml_power() -> f64 {
    2.0
}
fn default_pml_sponge() -> f64 {
    0.2
}

/// The numerical scheme.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SchemeConfig {
    /// Order of the staggered spatial derivatives: 2, 4, ..., 16. Eighth order with the time
    /// step at 0.3 of the limit needs about half the grid points per wavelength of fourth
    /// order for the same accuracy (README, "Accuracy").
    #[serde(default = "default_order")]
    pub order: usize,
    /// Remove leapfrog's time error with the time-dispersion transform (Wang & Xu 2015;
    /// Koene et al. 2018): pre-warp the source wavelets and un-warp the traces after the run
    /// (`tdt`). The traces are then as if time were continuous, so a large time step costs no
    /// accuracy. On by default; snapshots stay warped, and traces are final only after the
    /// last step. `false` records what leapfrog computes, at a small time step.
    #[serde(default = "default_true")]
    pub remove_time_dispersion: bool,
    /// The derivative coefficients: optimised for every wavenumber the run's grid and wavelets
    /// need (`Stencil::optimised`, the default), or Taylor's, exact for the longest waves.
    #[serde(default)]
    pub coefficients: Coefficients,
    /// Optimise for this many grid points per shortest wavelength instead of the run's own,
    /// which depends on the model's slowest wave. An inversion should fix it, so that the
    /// operator stays the same while the model changes.
    pub optimised_for: Option<f64>,
}

impl Default for SchemeConfig {
    fn default() -> Self {
        Self {
            order: default_order(),
            remove_time_dispersion: true,
            coefficients: Coefficients::default(),
            optimised_for: None,
        }
    }
}

/// How the stencil's coefficients are chosen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Coefficients {
    /// Exact for polynomials up to the order: best for the longest waves.
    Taylor,
    /// Least phase error per node over every direction and every wavenumber up to the run's
    /// shortest wavelength, in the manner of Holberg (1987), with leapfrog's time error
    /// assumed removed.
    #[default]
    Optimised,
}

fn default_order() -> usize {
    8
}

/// How attenuation is modelled where the model has a `qp` or a `qs`: a generalised standard
/// linear solid whose relaxation mechanisms keep Q nearly constant over a band of frequencies
/// (`crate::attenuation`). The model's speeds are those of waves at the reference frequency;
/// lower frequencies run slower and higher ones faster, as they must where waves attenuate.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AttenuationConfig {
    /// Relaxation mechanisms at every node, 1 to 5. Three keep Q within 5% over two decades
    /// of frequency and 2.4% over one; each costs six arrays the size of the grid.
    #[serde(default = "default_mechanisms")]
    pub mechanisms: usize,
    /// The band Q is held over, in Hz: by default the two decades up to the sources' highest
    /// frequency. Mechanisms closer than about a factor of three are refused.
    pub band: Option<[f64; 2]>,
    /// The frequency the model's speeds are given at, in Hz: by default the sources' dominant
    /// frequency.
    pub reference_frequency: Option<f64>,
}

impl Default for AttenuationConfig {
    fn default() -> Self {
        Self {
            mechanisms: default_mechanisms(),
            band: None,
            reference_frequency: None,
        }
    }
}

fn default_mechanisms() -> usize {
    3
}

/// The elastic model: horizontal layers or `.npy` files, then optional spheres on top.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelConfig {
    #[serde(default, rename = "layer")]
    pub layers: Vec<LayerConfig>,
    pub files: Option<ModelFiles>,
    #[serde(default, rename = "sphere")]
    pub spheres: Vec<SphereConfig>,
    /// How the layers' interfaces meet the nodes.
    #[serde(default)]
    pub interfaces: Interfaces,
}

impl ModelConfig {
    /// The files it names, vp, vs and rho and any of qp and qs, if it is read from files.
    pub fn file_paths(&self) -> impl Iterator<Item = &Path> {
        self.files.iter().flat_map(|f| {
            [
                Some(&f.vp),
                Some(&f.vs),
                Some(&f.rho),
                f.qp.as_ref(),
                f.qs.as_ref(),
            ]
            .into_iter()
            .flatten()
            .map(PathBuf::as_path)
        })
    }

    /// Whether anything in it attenuates: a layer, a sphere or the files give a Q.
    pub fn attenuates(&self) -> bool {
        self.layers.iter().any(|l| l.qp.is_some() || l.qs.is_some())
            || self
                .spheres
                .iter()
                .any(|s| s.qp.is_some() || s.qs.is_some())
            || self
                .files
                .as_ref()
                .is_some_and(|f| f.qp.is_some() || f.qs.is_some())
    }
}

/// How the interfaces between `[[model.layer]]`s are put onto the nodes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Interfaces {
    /// Each node takes the layer it lies in, a node on an interface the layer below. An
    /// interface then acts midway between the nodes either side of it, wherever it lies: up
    /// to half a node off: a first-order error in the reflection's timing.
    Nodes,
    /// Band-limited to the grid (the default): each interface's step is smoothed by a sinc
    /// tapered over four nodes either side, applied to density and to the compliances
    /// 1/(ρvp²) and 1/(ρvs²), so an interface acts where it lies, between nodes too
    /// (`crate::model::band_limited_step`). Its overshoot makes a few nodes beside an
    /// interface faster than either layer, which shortens Δt by up to about 8%.
    #[default]
    BandLimited,
}

/// A layer from depth `top` down to the next layer's top. Speeds in m/s, density in kg/m³.
///
/// `qp` and `qs` are the quality factors of P and S waves, which make the layer attenuate
/// (`[attenuation]`); the speeds are then those at its reference frequency. Without `qs`
/// shear loses nothing, and without `qp` the bulk modulus loses nothing, so P waves lose
/// only what their shear part does: 1/Qp = 4/3 (vs/vp)² / Qs. A `qp` above 3/4 (vp/vs)² Qs
/// would need a bulk modulus that amplifies, and is refused.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LayerConfig {
    pub top: f64,
    pub vp: f64,
    pub vs: f64,
    pub rho: f64,
    pub qp: Option<f64>,
    pub qs: Option<f64>,
}

/// `.npy` arrays of shape (nz, ny, nx), float32 or float64, relative to the configuration.
/// `qp` and `qs` hold quality factors, as a layer's; infinity where nothing is lost.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelFiles {
    pub vp: PathBuf,
    pub vs: PathBuf,
    pub rho: PathBuf,
    pub qp: Option<PathBuf>,
    pub qs: Option<PathBuf>,
}

/// A sphere of other material; `qp` and `qs` as a layer's, and without them it loses nothing.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SphereConfig {
    pub center: [f64; 3],
    pub radius: f64,
    pub vp: f64,
    pub vs: f64,
    pub rho: f64,
    pub qp: Option<f64>,
    pub qs: Option<f64>,
}

/// A point source: exactly one of `explosion`, `moment`, `double_couple` and `force`.
///
/// The wavelet is the moment rate of a moment-tensor source and the force of a force
/// source. A Ricker wavelet peaks at 1, so its amplitude is the peak moment rate (N·m/s) or
/// force (N); a Gaussian has unit area, so its amplitude is the final moment (N·m) or impulse.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceConfig {
    /// Position in metres, anywhere on the grid: between nodes the source spreads onto the
    /// values around it with the receivers' interpolation weights.
    pub position: [f64; 3],
    pub wavelet: WaveletConfig,
    /// An isotropic moment tensor with this amplitude on the diagonal.
    pub explosion: Option<f64>,
    pub moment: Option<MomentConfig>,
    pub double_couple: Option<DoubleCoupleConfig>,
    /// Force along x, y and z.
    pub force: Option<[f64; 3]>,
}

impl SourceConfig {
    pub fn mechanism(&self) -> Result<Mechanism> {
        let given = [
            self.explosion.is_some(),
            self.moment.is_some(),
            self.double_couple.is_some(),
            self.force.is_some(),
        ];
        match given.iter().filter(|&&g| g).count() {
            1 => {}
            0 => bail!("a source needs one of explosion, moment, double_couple and force"),
            _ => bail!("a source takes only one of explosion, moment, double_couple and force"),
        }
        Ok(if let Some(m0) = self.explosion {
            Mechanism::Moment([m0, m0, m0, 0.0, 0.0, 0.0])
        } else if let Some(m) = &self.moment {
            Mechanism::Moment([m.xx, m.yy, m.zz, m.xy, m.xz, m.yz])
        } else if let Some(dc) = &self.double_couple {
            Mechanism::Moment(double_couple(dc.strike, dc.dip, dc.rake, dc.m0))
        } else {
            Mechanism::Force(self.force.expect("checked above"))
        })
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum WaveletConfig {
    /// Peak frequency `frequency`; centred at `delay` seconds, by default 1.2 / frequency.
    Ricker { frequency: f64, delay: Option<f64> },
    /// exp(-(π f (t - delay))²), scaled to unit area.
    Gaussian { frequency: f64, delay: Option<f64> },
}

impl WaveletConfig {
    pub fn wavelet(&self) -> Result<Wavelet> {
        let (WaveletConfig::Ricker { frequency, delay }
        | WaveletConfig::Gaussian { frequency, delay }) = *self;
        ensure!(frequency > 0.0, "wavelet frequency must be positive");
        let t0 = delay.unwrap_or(1.2 / frequency);
        Ok(match self {
            WaveletConfig::Ricker { .. } => Wavelet::Ricker { f0: frequency, t0 },
            WaveletConfig::Gaussian { .. } => Wavelet::Gaussian { f0: frequency, t0 },
        })
    }
}

/// Moment-tensor components in N·m (or N·m/s with a Ricker wavelet).
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields, default)]
pub struct MomentConfig {
    pub xx: f64,
    pub yy: f64,
    pub zz: f64,
    pub xy: f64,
    pub xz: f64,
    pub yz: f64,
}

/// A shear dislocation, angles in degrees (Aki & Richards; x north, y east, z down).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DoubleCoupleConfig {
    pub strike: f64,
    pub dip: f64,
    pub rake: f64,
    pub m0: f64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReceiversConfig {
    #[serde(default = "default_components")]
    pub components: Vec<Component>,
    #[serde(default, rename = "line")]
    pub lines: Vec<LineConfig>,
    #[serde(default, rename = "point")]
    pub points: Vec<PointConfig>,
}

impl Default for ReceiversConfig {
    fn default() -> Self {
        Self {
            components: default_components(),
            lines: Vec::new(),
            points: Vec::new(),
        }
    }
}

fn default_components() -> Vec<Component> {
    vec![Component::Vx, Component::Vy, Component::Vz]
}

/// `count` receivers evenly spaced from `from` to `to`, both included.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LineConfig {
    pub from: [f64; 3],
    pub to: [f64; 3],
    pub count: usize,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PointConfig {
    pub position: [f64; 3],
}

impl ReceiversConfig {
    /// Every receiver position, lines first.
    pub fn positions(&self) -> Result<Vec<[f64; 3]>> {
        let mut out = Vec::new();
        for line in &self.lines {
            ensure!(
                line.count >= 1,
                "a receiver line needs a count of at least 1"
            );
            for r in 0..line.count {
                let f = if line.count == 1 {
                    0.0
                } else {
                    r as f64 / (line.count - 1) as f64
                };
                out.push(std::array::from_fn(|a| {
                    line.from[a] + f * (line.to[a] - line.from[a])
                }));
            }
        }
        out.extend(self.points.iter().map(|p| p.position));
        Ok(out)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotConfig {
    pub field: Component,
    pub plane: PlaneKind,
    /// Coordinate of the plane along its normal, in metres; unused for a volume.
    #[serde(default)]
    pub at: f64,
    /// Time between snapshots, in seconds.
    pub interval: f64,
    #[serde(default = "default_formats")]
    pub formats: Vec<Format>,
    /// Colour scale limit for PNGs; by default the 99.5th percentile of the snapshot's
    /// magnitudes.
    pub clip: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaneKind {
    Xy,
    Xz,
    Yz,
    Volume,
}

impl PlaneKind {
    /// The plane (not the volume) called `name`: xy, xz or yz.
    pub fn plane(name: &str) -> Result<Self> {
        Ok(match name {
            "xy" => PlaneKind::Xy,
            "xz" => PlaneKind::Xz,
            "yz" => PlaneKind::Yz,
            _ => bail!("unknown plane {name}; use xy, xz or yz"),
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            PlaneKind::Xy => "xy",
            PlaneKind::Xz => "xz",
            PlaneKind::Yz => "yz",
            PlaneKind::Volume => "volume",
        }
    }

    /// The axis normal to the plane (0 for x), or None for a volume.
    pub fn normal(self) -> Option<usize> {
        match self {
            PlaneKind::Xy => Some(2),
            PlaneKind::Xz => Some(1),
            PlaneKind::Yz => Some(0),
            PlaneKind::Volume => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Png,
    Npy,
}

fn default_formats() -> Vec<Format> {
    vec![Format::Png]
}

/// A model parameter an inversion can update.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Parameter {
    Vp,
    Vs,
    Rho,
    /// The quality factor of P waves, where the model attenuates: updated as 1/Qp.
    Qp,
    /// The quality factor of S waves, updated as 1/Qs.
    Qs,
    /// The P impedance ρ vp, with the S impedance ([`Parameter::Is`]) in place of vp and vs:
    /// the model changes as [`crate::parametrisation::Family::Impedances`] says.
    Ip,
    /// The S impedance ρ vs.
    Is,
    /// The Lamé parameter λ = ρ (vp² - 2 vs²), with μ in place of vp and vs
    /// ([`crate::parametrisation::Family::Lame`]).
    Lambda,
    /// The shear modulus μ = ρ vs².
    Mu,
}

impl Parameter {
    /// The parameters every model has, in the order of their indices (`p as usize`).
    pub const ALL: [Parameter; 3] = [Parameter::Vp, Parameter::Vs, Parameter::Rho];

    /// The quality factors, which a model that attenuates has besides.
    pub const LOSSES: [Parameter; 2] = [Parameter::Qp, Parameter::Qs];

    /// The parameter called `name` (vp, vs, rho, qp or qs), as configurations name it.
    pub fn from_name(name: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .chain(Self::LOSSES)
            .find(|p| p.name() == name)
            .with_context(|| format!("unknown parameter {name}; use vp, vs, rho, qp or qs"))
    }

    pub fn name(self) -> &'static str {
        match self {
            Parameter::Vp => "vp",
            Parameter::Vs => "vs",
            Parameter::Rho => "rho",
            Parameter::Qp => "qp",
            Parameter::Qs => "qs",
            Parameter::Ip => "ip",
            Parameter::Is => "is",
            Parameter::Lambda => "lambda",
            Parameter::Mu => "mu",
        }
    }

    /// The parametrisation of the model's speeds and density it belongs to, if it is one of
    /// them: ρ belongs to every one, so to none here.
    pub fn family(self) -> Option<Family> {
        match self {
            Parameter::Vp | Parameter::Vs => Some(Family::Velocities),
            Parameter::Ip | Parameter::Is => Some(Family::Impedances),
            Parameter::Lambda | Parameter::Mu => Some(Family::Lame),
            Parameter::Rho | Parameter::Qp | Parameter::Qs => None,
        }
    }

    /// Its place among its family's three parameters ([`Family::parameters`]): 0 for vp, Ip
    /// and λ, 1 for vs, Is and μ, 2 for ρ; none for a quality factor.
    pub fn slot(self) -> Option<usize> {
        match self {
            Parameter::Vp | Parameter::Ip | Parameter::Lambda => Some(0),
            Parameter::Vs | Parameter::Is | Parameter::Mu => Some(1),
            Parameter::Rho => Some(2),
            Parameter::Qp | Parameter::Qs => None,
        }
    }

    /// The model's own parameter in its place: vp for Ip and λ, vs for Is and μ, itself for
    /// the rest. Bounds are kept in the model's own.
    pub fn held_as(self) -> Parameter {
        match self.slot() {
            Some(slot) if slot < 2 => Parameter::ALL[slot],
            _ => self,
        }
    }

    /// Which of [`Parameter::LOSSES`] it is, if it is a quality factor.
    pub fn loss(self) -> Option<usize> {
        match self {
            Parameter::Qp => Some(0),
            Parameter::Qs => Some(1),
            _ => None,
        }
    }
}

/// What an inversion's misfit compares (`crate::misfit`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MisfitKind {
    /// Half the weighted sum of squared differences, sample by sample.
    #[default]
    L2,
    /// Half the sum of each trace's squared cross-correlation time shift (Luo & Schuster
    /// 1991).
    Traveltime,
    /// The time–frequency phase misfit (Fichtner et al. 2008).
    Phase,
    /// Half the weighted sum of squared differences of the traces' envelopes (Bozdağ et al.
    /// 2011; Wu et al. 2014), weighted as `l2` weighs the traces themselves.
    Envelope,
    /// Half the sum over traces of the squared quadratic Wasserstein distance between each
    /// trace's positive parts, and between its negative parts, each scaled to unit mass
    /// (Engquist & Froese 2014): optimal transport along the time axis, trace by trace.
    Wasserstein,
    /// Adaptive waveform inversion (Warner & Guasch 2016): each trace's Wiener filter that
    /// matches the synthetic trace to the observed one, its energy weighted by lag squared.
    Awi,
}

impl MisfitKind {
    pub fn name(self) -> &'static str {
        match self {
            MisfitKind::L2 => "l2",
            MisfitKind::Traveltime => "traveltime",
            MisfitKind::Phase => "phase",
            MisfitKind::Envelope => "envelope",
            MisfitKind::Wasserstein => "wasserstein",
            MisfitKind::Awi => "awi",
        }
    }
}

/// Which side of a mute's line a trace keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MuteSide {
    /// What arrives before the line: muting what comes later, e.g. slow surface waves.
    Before,
    /// What arrives after it: muting what comes earlier, e.g. direct waves.
    After,
}

/// How a mute goes from the side it keeps to the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MuteShape {
    /// A half cosine over `taper` seconds, then `weight`.
    #[default]
    Cosine,
    /// exp(-τ/taper), τ the time past the line, falling towards `weight`: the time damping
    /// of frequency-domain FWI, applied from a line instead of a first-arrival pick.
    Exponential,
}

/// A mute: a weight on every trace's samples, set by the time t from the run's start and
/// the receiver's horizontal offset x from the shot's source, the same for observed and
/// synthetic traces (`crate::misfit::mute_weight`). It keeps one side of the line
/// t = x / velocity + delay, multiplies the other by `weight`, and goes from one to the other
/// beginning at the line, over `taper` seconds with a half cosine or with an exponential of
/// that time constant (`shape`). A mute keeping what comes after one line and another keeping
/// what comes before a later one make a window. It may act on one shot alone (`shot`) and
/// spare a range of offsets (`spare`), which is still a fixed weight by time and receiver.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MuteConfig {
    pub keep: MuteSide,
    /// The line's speed, m/s; without one the line is flat, t = delay.
    pub velocity: Option<f64>,
    /// The line's time at zero offset, s: including the wavelet's own delay (1.2/f₀ for a
    /// Ricker by default), since times count from the run's start.
    #[serde(default)]
    pub delay: f64,
    /// The taper's length, s: at least half the traces' dominant period and better a whole
    /// one, so the mute adds little at frequencies the data don't have and doesn't bias the
    /// time shift of an arrival near the line.
    pub taper: f64,
    /// What the muted side is multiplied by: 0 (the default) removes it (the exponential shape
    /// only tends to it), between 0 and 1 down-weights it. The L2 misfit counts it squared; for the time shifts a strong arrival
    /// down-weighted by less than its amplitude over the kept one's can still win the
    /// correlation.
    #[serde(default)]
    pub weight: f64,
    /// `cosine` (the default) or `exponential`.
    #[serde(default)]
    pub shape: MuteShape,
    /// Only this shot's traces, counting the `[[source]]`s from 0; every shot's by default.
    pub shot: Option<usize>,
    /// The signed offsets [a, b] (m, negative towards −x) the mute spares: within them it
    /// takes nothing, and beyond them it comes in over `spare_taper`, so that it can remove
    /// an arrival only where the data show the start predicts it too badly to fit.
    pub spare: Option<[f64; 2]>,
    /// How far beyond `spare`'s ends the mute takes to come in fully, m, with a half cosine:
    /// 0 (the default) brings it in at once.
    #[serde(default)]
    pub spare_taper: f64,
    /// Begin the line at each trace's own onset instead of at |offset| / velocity: the
    /// observed shot's `onset.npy` (s from the run's start, one a receiver, as
    /// `examples/overthrust-elastic/first_breaks.py` writes them), plus `delay`. The time
    /// damping of frequency-domain FWI from each trace's first-arrival time; it takes no
    /// `velocity`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub onsets: bool,
}

/// One stage of an inversion: its iterations, on traces low-pass filtered up to
/// `max_frequency`, with its own misfit if it names one.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StageConfig {
    /// The corner of the low-pass filter applied to observed and synthetic traces alike, in
    /// Hz: where its amplitude halves. None: the traces as recorded.
    pub max_frequency: Option<f64>,
    pub iterations: usize,
    /// The stage's misfit, instead of the inversion's.
    pub misfit: Option<MisfitKind>,
    /// The stage's mutes (`[[inversion.stage.mute]]`), besides the inversion's.
    #[serde(default, rename = "mute", skip_serializing_if = "Vec::is_empty")]
    pub mutes: Vec<MuteConfig>,
    /// A gain with offset, as Brossier, Operto & Virieux (2009) used: each
    /// trace, observed and synthetic alike, multiplied by (|x| / 1 km) to this power before
    /// the filter, x its horizontal offset from the shot's source, so that the L2 misfit
    /// weighs it by twice the power and long offsets, whose diving waves reach deepest, count
    /// for more. Positive; none by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_gain: Option<f64>,
}

/// An L-BFGS inversion of the observed traces for the model (`invert`).
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InversionConfig {
    /// The observed traces, relative to the configuration: `<component>.npy` as `run` writes
    /// them for one source; with several, each source is a shot, in `shot-NNN/` as
    /// `run --shots` writes them. They must be sampled like the synthetics: same dt.
    pub observed: PathBuf,
    /// What to update; the rest stays as the configuration's model has it. vp, vs and ρ,
    /// or the impedances `ip` and `is`, or the Lamé parameters `lambda` and `mu`, in place
    /// of vp and vs, both, with ρ or without it (one parametrisation at a time,
    /// [`Parameter::family`]); and `qp` and `qs` beside vp, vs and ρ.
    #[serde(default = "default_parameters")]
    pub parameters: Vec<Parameter>,
    /// Iterations, when there are no stages: 10 by default.
    pub iterations: Option<usize>,
    /// What the misfit compares: `l2` (the default), `traveltime`, `phase`, `envelope`,
    /// `wasserstein` or `awi`.
    #[serde(default)]
    pub misfit: MisfitKind,
    /// For the `traveltime` misfit: the largest time shift sought, in seconds. For `awi`:
    /// the matching filters' longest lag, a quarter of the record by default.
    pub max_shift: Option<f64>,
    /// The order of the stages' Butterworth low-pass filters (each of its two passes).
    #[serde(default = "default_filter_order")]
    pub filter_order: usize,
    /// Frequency continuation (Bunks et al. 1995): stages run in turn, each with its own
    /// low-pass filter, iterations and misfit, L-BFGS starting afresh in each. Without them,
    /// one stage of `iterations` on the traces as recorded.
    #[serde(default, rename = "stage")]
    pub stages: Vec<StageConfig>,
    /// Mutes applied in every stage (`[[inversion.mute]]`): weights by time and offset on
    /// observed and synthetic traces alike, before the stage's filter, e.g. to leave out slow
    /// surface waves, or, two together, to window one arrival for the time shifts.
    #[serde(default, rename = "mute", skip_serializing_if = "Vec::is_empty")]
    pub mutes: Vec<MuteConfig>,
    /// Model changes and gradient changes L-BFGS remembers.
    #[serde(default = "default_memory")]
    pub memory: usize,
    /// The largest change of any value in the first iteration (and after a restart), as a
    /// fraction of its starting value: the scale L-BFGS starts from.
    #[serde(default = "default_initial_step")]
    pub initial_step: f64,
    /// No value changes by more than this fraction of its starting value in one iteration.
    #[serde(default = "default_max_step")]
    pub max_step: f64,
    /// Weigh each component of each shot by 1/(its observed energy), so pressure and
    /// velocity, and loud and quiet shots, count alike.
    #[serde(default = "default_true")]
    pub balance: bool,
    /// Hold the model fixed above this depth in metres, e.g. a known water layer.
    pub fixed_above: Option<f64>,
    /// Hold the model fixed at and below this depth in metres: an inversion of the shallow
    /// part alone, as layer stripping starts, so that what the data say about it can't be
    /// put deeper.
    pub fixed_below: Option<f64>,
    /// Hold the model fixed wherever the start is fluid (vs 0), e.g. water whose speed and
    /// density are known, however deep its bottom lies. Off, only vs is held there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fixed_fluids: bool,
    /// Taper the update to nothing at each source over this many metres: the preconditioner
    /// takes a factor sin²(π d / 2r) at a distance d < r from a source (several sources
    /// within reach, the product of theirs), a change of variables as `scale`'s factors
    /// are. The gradient grows without bound towards a source, so its nodes otherwise take
    /// every step's largest change, which `max_step` then caps for the whole model.
    pub source_taper: Option<f64>,
    /// Divide the gradient by the forward wavefield's energy at each node (a source-side
    /// pseudo-Hessian), so that poorly lit nodes aren't starved and the sources' surroundings
    /// don't take every update.
    #[serde(default = "default_true")]
    pub precondition: bool,
    /// The fraction of the largest energy added to every node's before dividing by it.
    #[serde(default = "default_water_level")]
    pub water_level: f64,
    /// Also divide by the receivers' side of the illumination: the energy, at each node, of
    /// waves sent out from every receiver at once with random signs, averaged over this many
    /// runs at the start of each stage (a receiver-side pseudo-Hessian). 0, the default, for
    /// the source side alone.
    #[serde(default)]
    pub receiver_runs: usize,
    /// Divide by the Gauss–Newton Hessian's diagonal instead of the illumination: estimated at
    /// each stage's start from this many gradient runs per shot with random residuals
    /// ([`crate::misfit::Misfit::probe`]), for each parameter at each node, so that it sets
    /// the parameters' shares of the step as well as where it goes. 0, the default, for the
    /// illumination. Not with `receiver_runs`, whose receivers' side it already holds.
    #[serde(default)]
    pub hessian_probes: usize,
    /// The width (σ, in metres) of the Gaussian the estimated diagonal is smoothed with: each
    /// node's estimate scatters by about √(2/probes) of its value. 0 leaves it as estimated.
    #[serde(default)]
    pub hessian_smoothing: f64,
    /// Scale the diagonal parameter by parameter, each by its own largest value, so that it
    /// sets where each parameter's step goes, as the illumination does, but not the
    /// parameters' shares of it (the relative unknowns and `scale` set those).
    #[serde(default)]
    pub hessian_balance: bool,
    /// Smooth every step with a Gaussian of this width (σ, in metres) along every axis, each
    /// parameter's apart, as Brossier, Operto & Virieux (2009) smoothed their updates: the
    /// initial inverse Hessian of L-BFGS becomes G P G, P the diagonal preconditioner and G a
    /// Gaussian of width σ/√2 over the whole grid, so that it stays symmetric and positive
    /// semi-definite and the pairs keep their meaning ([`crate::inversion::Smoothing`]). Not
    /// on truncated Newton's steps, which take the diagonal alone. None by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update_smoothing: Option<f64>,
    /// Factors on the preconditioner for the inverted parameters: a change of variables that
    /// sets each one's share of the steps, e.g. `rho = 0.3` where density takes up what the
    /// velocities should explain. Positive, 1 by default. Only their ratios matter: one
    /// factor on every inverted parameter, or on the only one, changes nothing (limit the
    /// steps with `initial_step` and `max_step`).
    #[serde(default)]
    pub scale: ParameterScale,
    /// Get each shot's forward wavefield back for its gradient by rebuilding it backwards
    /// from the band around the absorbing layers, as `gradient --reconstruct` does
    /// ([`crate::gradient::Strategy::Reconstruct`], segments of the length that needs least
    /// memory), instead of replaying it from checkpoints: exact only up to single-precision
    /// round-off. On by default: on Marmousi2's central part five iterations reach the
    /// checkpointed model to about 10⁻⁵ of the update in 45% less memory and about 16% more
    /// time (the research log, 2026-11-24); `false` replays checkpoints, bit for bit.
    /// Left out, it is on for an inversion alone on the CPU and off on a GPU or with its
    /// shots spread over workers (`invert --gpu`, `--cpu`, `--worker`), whose gradients then
    /// replay checkpoints; `true` or `false` holds for every worker alike, a GPU's rebuild
    /// being the CPU's bit for bit ([`InversionConfig::reconstructs`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reconstruct: Option<bool>,
    /// Bounds on the inverted values; by default half the smallest (non-zero, for vs) and twice
    /// the largest of the starting model's, and for vp no faster than the time step allows.
    /// λ ≥ 0 too: vs stays below vp/√2, or vp above √2 vs where vs isn't inverted. The
    /// starting model must lie within them.
    pub vp_range: Option<[f64; 2]>,
    pub vs_range: Option<[f64; 2]>,
    pub rho_range: Option<[f64; 2]>,
    /// Bounds on an inverted quality factor, as Q: the smallest (5 or more) and the largest
    /// (`inf` lets a node lose nothing). By default from half the starting model's smallest
    /// up. The bulk modulus's own 1/Q stays at or above zero besides, and the bound on vp is
    /// lower by as much as the smallest Q stiffens the medium the scheme steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qp_range: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qs_range: Option<[f64; 2]>,
}

/// A factor for each parameter an inversion can update.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ParameterScale {
    #[serde(default = "one")]
    pub vp: f64,
    #[serde(default = "one")]
    pub vs: f64,
    #[serde(default = "one")]
    pub rho: f64,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub qp: f64,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub qs: f64,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub ip: f64,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub is: f64,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub lambda: f64,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub mu: f64,
}

impl Default for ParameterScale {
    fn default() -> Self {
        Self {
            vp: 1.0,
            vs: 1.0,
            rho: 1.0,
            qp: 1.0,
            qs: 1.0,
            ip: 1.0,
            is: 1.0,
            lambda: 1.0,
            mu: 1.0,
        }
    }
}

impl ParameterScale {
    pub fn of(&self, p: Parameter) -> f64 {
        match p {
            Parameter::Vp => self.vp,
            Parameter::Vs => self.vs,
            Parameter::Rho => self.rho,
            Parameter::Qp => self.qp,
            Parameter::Qs => self.qs,
            Parameter::Ip => self.ip,
            Parameter::Is => self.is,
            Parameter::Lambda => self.lambda,
            Parameter::Mu => self.mu,
        }
    }
}

fn one() -> f64 {
    1.0
}

fn is_one(v: &f64) -> bool {
    *v == 1.0
}

impl InversionConfig {
    /// Whether its gradient runs rebuild the forward wavefield from the band rather than
    /// replay it from checkpoints, `alone` saying whether the inversion runs alone on the CPU
    /// (`reconstruct`, which by default rebuilds only then).
    pub fn reconstructs(&self, alone: bool) -> bool {
        self.reconstruct.unwrap_or(alone)
    }

    /// As the page's Gradient asks for it, `iterations = 0` beside stages: the first stage
    /// alone, with no iterations, so the gradient is that stage's, as it measures the misfit.
    /// Anything else as it is.
    pub fn gradient_only(mut self) -> Self {
        if self.iterations == Some(0) && !self.stages.is_empty() {
            self.stages.truncate(1);
            self.stages[0].iterations = 0;
            self.iterations = None;
        }
        self
    }

    /// The stages to run, each with its misfit: the configured ones, or one of `iterations`
    /// (10 by default) on the traces as recorded.
    pub fn stages(&self) -> Result<Vec<StageConfig>> {
        if self.stages.is_empty() {
            return Ok(vec![StageConfig {
                max_frequency: None,
                iterations: self.iterations.unwrap_or(10),
                misfit: Some(self.misfit),
                mutes: Vec::new(),
                offset_gain: None,
            }]);
        }
        ensure!(
            self.iterations.is_none(),
            "give the iterations of each [[inversion.stage]], not of [inversion]"
        );
        Ok(self
            .stages
            .iter()
            .map(|s| StageConfig {
                misfit: Some(s.misfit.unwrap_or(self.misfit)),
                ..s.clone()
            })
            .collect())
    }

    /// Whether any mute, the inversion's or a stage's, begins at the traces' onsets, which
    /// the observed traces must then bring and the inversion holds for every shot.
    pub fn uses_onsets(&self) -> bool {
        self.mutes
            .iter()
            .chain(self.stages.iter().flat_map(|s| &s.mutes))
            .any(|m| m.onsets)
    }
}

fn default_parameters() -> Vec<Parameter> {
    vec![Parameter::Vp, Parameter::Vs]
}
fn default_filter_order() -> usize {
    4
}
fn default_memory() -> usize {
    5
}
fn default_initial_step() -> f64 {
    0.02
}
fn default_max_step() -> f64 {
    0.1
}
fn default_water_level() -> f64 {
    1e-3
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct OutputConfig {
    /// Where results go, relative to the working directory.
    #[serde(default = "default_out")]
    pub dir: PathBuf,
    /// Record the receivers every this many steps.
    #[serde(default = "default_record_every")]
    pub record_every: usize,
}

impl Default for OutputConfig {
    fn default() -> Self {
        Self {
            dir: default_out(),
            record_every: default_record_every(),
        }
    }
}

fn default_out() -> PathBuf {
    PathBuf::from("out")
}
fn default_record_every() -> usize {
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every example, and every shot of it, reads back from its TOML as itself: a worker
    /// process gets an inversion's shots this way.
    #[test]
    fn configurations_read_back_as_written() {
        let mut read = 0;
        for entry in walk(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/examples"))) {
            let cfg = Config::load(&entry).unwrap();
            let shots = (0..cfg.sources.len()).map(|s| cfg.shot(s).unwrap());
            for c in std::iter::once(cfg.clone()).chain(shots) {
                let text = c.to_toml().unwrap();
                let back = Config::from_toml(&text).unwrap_or_else(|e| panic!("{e:#}\n{text}"));
                assert_eq!(format!("{back:?}"), format!("{c:?}"), "{}", entry.display());
            }
            read += 1;
        }
        assert!(read >= 10, "only {read} examples");
    }

    fn walk(dir: &Path) -> Vec<std::path::PathBuf> {
        let mut found = Vec::new();
        for e in fs::read_dir(dir).unwrap() {
            let path = e.unwrap().path();
            if path.is_dir() {
                found.extend(walk(&path));
            } else if path.extension().is_some_and(|x| x == "toml") {
                found.push(path);
            }
        }
        found
    }

    const MINIMAL: &str = r#"
        [grid]
        points = [20, 20, 20]
        spacing = 10.0
        [time]
        duration = 0.1
        [[model.layer]]
        top = 0.0
        vp = 2000.0
        vs = 1000.0
        rho = 2000.0
        [[source]]
        position = [100.0, 100.0, 100.0]
        explosion = 1.0
        wavelet = { kind = "ricker", frequency = 10.0 }
    "#;

    #[test]
    fn a_shot_keeps_one_source() {
        let two = MINIMAL.to_string()
            + r#"
        [[source]]
        position = [50.0, 100.0, 100.0]
        force = [0.0, 0.0, 1.0]
        wavelet = { kind = "ricker", frequency = 12.0 }
        "#;
        let c = Config::from_toml(&two).unwrap();
        let shot = c.shot(1).unwrap();
        assert_eq!(shot.sources.len(), 1);
        assert_eq!(shot.sources[0].position, [50.0, 100.0, 100.0]);
        assert_eq!(shot.grid.points, c.grid.points);
        assert!(c.shot(2).is_err());
        assert_eq!(shot_dir(7), "shot-007");
    }

    /// Every shot of a model that attenuates steps one medium: its mechanisms are those of a
    /// run of every source, not of its own wavelet, whose band and dominant frequency would
    /// make the model's speeds those at another frequency in each shot. What is written
    /// stays, and a model that loses nothing keeps its `[attenuation]` as it is.
    #[test]
    fn a_shot_of_a_model_that_attenuates_keeps_the_surveys_mechanisms() {
        let two = MINIMAL.to_string()
            + r#"
        [[source]]
        position = [50.0, 100.0, 100.0]
        force = [0.0, 0.0, 1.0]
        wavelet = { kind = "ricker", frequency = 25.0 }
        "#;
        let elastic = Config::from_toml(&two).unwrap();
        for s in 0..2 {
            assert_eq!(
                elastic.shot(s).unwrap().attenuation,
                AttenuationConfig::default()
            );
        }
        let lossy = two.replace("rho = 2000.0", "rho = 2000.0\nqp = 80.0\nqs = 40.0");
        let c = Config::from_toml(&lossy).unwrap();
        let (band, reference) = c.attenuation_band().unwrap();
        // The faster wavelet's: its highest frequency ends the band, its dominant one is
        // the reference.
        let fast = c.shot(1).unwrap();
        assert_eq!(c.shot(0).unwrap().attenuation, fast.attenuation);
        assert_eq!(fast.attenuation.band, Some(band));
        assert_eq!(fast.attenuation.reference_frequency, Some(reference));
        assert_eq!(fast.attenuation_band().unwrap(), (band, reference));
        let mut alone = c.clone();
        alone.sources.truncate(1);
        let (slow_band, slow_reference) = alone.attenuation_band().unwrap();
        assert!(slow_band[1] < band[1] && slow_reference < reference);
        assert!((band[1] / band[0] - 100.0).abs() < 1e-9);
        // Written, they stay.
        let written = lossy + "[attenuation]\nband = [0.3, 30.0]\nreference_frequency = 5.0\n";
        let c = Config::from_toml(&written).unwrap();
        let shot = c.shot(0).unwrap();
        assert_eq!(shot.attenuation, c.attenuation);
        assert_eq!(shot.attenuation.band, Some([0.3, 30.0]));
        let mut pinned = alone;
        pinned.pin_attenuation().unwrap();
        assert_eq!(pinned.attenuation.band, Some(slow_band));
    }

    #[test]
    fn fills_in_defaults() {
        let c = Config::from_toml(MINIMAL).unwrap();
        assert_eq!(c.boundary.pml_width, 20);
        assert!(c.boundary.free_surface);
        assert_eq!(c.scheme.order, 8);
        assert_eq!(c.time.courant, None);
        assert!(c.scheme.remove_time_dispersion);
        assert_eq!(c.scheme.coefficients, Coefficients::Optimised);
        assert_eq!(c.scheme.optimised_for, None);
        assert_eq!(default_courant(8, false), 0.3);
        assert_eq!(default_courant(4, false), 0.85);
        assert_eq!(default_courant(8, true), 0.85);
        assert_eq!(c.receivers.components.len(), 3);
        assert_eq!(c.output.dir, PathBuf::from("out"));
        let w = c.sources[0].wavelet.wavelet().unwrap();
        assert!(matches!(w, Wavelet::Ricker { f0, t0 } if f0 == 10.0 && (t0 - 0.12).abs() < 1e-12));
        assert!(matches!(c.sources[0].mechanism().unwrap(), Mechanism::Moment(m) if m[0] == 1.0));
    }

    #[test]
    fn quality_factors_and_their_mechanisms_read_and_write_back() {
        let c = Config::from_toml(MINIMAL).unwrap();
        assert!(!c.model.attenuates());
        assert_eq!(c.attenuation, AttenuationConfig::default());
        assert_eq!((c.attenuation.mechanisms, c.attenuation.band), (3, None));
        let text = MINIMAL.replace("rho = 2000.0", "rho = 2000.0\nqp = 120.0\nqs = inf")
            + r#"
        [[model.sphere]]
        center = [100.0, 100.0, 100.0]
        radius = 30.0
        vp = 1800.0
        vs = 900.0
        rho = 1900.0
        qs = 25.0
        [attenuation]
        mechanisms = 4
        band = [0.1, 20.0]
        reference_frequency = 1.0
        "#;
        let c = Config::from_toml(&text).unwrap();
        assert!(c.model.attenuates());
        assert_eq!(c.model.layers[0].qp, Some(120.0));
        assert_eq!(c.model.layers[0].qs, Some(f64::INFINITY));
        assert_eq!(
            (c.model.spheres[0].qp, c.model.spheres[0].qs),
            (None, Some(25.0))
        );
        let a = &c.attenuation;
        assert_eq!(
            (a.mechanisms, a.band, a.reference_frequency),
            (4, Some([0.1, 20.0]), Some(1.0))
        );
        // As a worker process gets it.
        let back = Config::from_toml(&c.to_toml().unwrap()).unwrap();
        assert_eq!(format!("{back:?}"), format!("{c:?}"));
        let typo = text.replace("reference_frequency", "reference");
        assert!(Config::from_toml(&typo).is_err());
    }

    #[test]
    fn rejects_typos() {
        let text = MINIMAL.replace("duration", "durration");
        assert!(Config::from_toml(&text).is_err());
    }

    #[test]
    fn a_source_needs_exactly_one_mechanism() {
        let both = MINIMAL.replace(
            "explosion = 1.0",
            "explosion = 1.0\nforce = [0.0, 0.0, 1.0]",
        );
        let c = Config::from_toml(&both).unwrap();
        assert!(c.sources[0].mechanism().is_err());
        let none = MINIMAL.replace("explosion = 1.0", "");
        let c = Config::from_toml(&none).unwrap();
        assert!(c.sources[0].mechanism().is_err());
    }

    #[test]
    fn spacing_can_differ_per_axis() {
        let text = MINIMAL.replace("spacing = 10.0", "spacing = [10.0, 20.0, 5.0]");
        let g = Config::from_toml(&text).unwrap().grid.grid().unwrap();
        assert_eq!(g.h, [10.0, 20.0, 5.0]);
    }

    #[test]
    fn one_node_across_y_makes_a_2d_grid() {
        let grid = |points: &str| {
            let text = MINIMAL.replace("points = [20, 20, 20]", points);
            Config::from_toml(&text).unwrap().grid.grid()
        };
        let g = grid("points = [20, 1, 20]").unwrap();
        assert!(g.is_2d());
        assert_eq!(g.h, [10.0, 1.0, 10.0]);
        let e = grid("points = [20, 2, 20]").unwrap_err().to_string();
        assert!(e.contains("one along y"), "{e}");
        assert!(grid("points = [1, 20, 20]").is_err());
    }

    #[test]
    fn spreads_receivers_along_lines() {
        let r = ReceiversConfig {
            lines: vec![LineConfig {
                from: [0.0, 0.0, 0.0],
                to: [100.0, 50.0, 0.0],
                count: 3,
            }],
            points: vec![PointConfig {
                position: [1.0, 2.0, 3.0],
            }],
            ..Default::default()
        };
        let p = r.positions().unwrap();
        assert_eq!(
            p,
            vec![
                [0.0, 0.0, 0.0],
                [50.0, 25.0, 0.0],
                [100.0, 50.0, 0.0],
                [1.0, 2.0, 3.0]
            ]
        );
    }
}
