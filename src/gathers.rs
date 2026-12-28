//! Receiver gathers to an inversion's shots, by reciprocity (`vibe-rations gathers`).
//!
//! An ocean-bottom survey records every airgun shot at each of its seismometers (OBS):
//! thousands of shots, tens of receivers. An inversion steps a run a shot, so it takes them
//! the other way round: each OBS a source, every airgun shot a receiver of pressure, the same
//! receivers for every OBS. The data come as receiver gathers, a SEG-Y file an OBS and
//! component, a trace a shot. This reads them (crate::segy), places the OBS and the shots on
//! the line a 2D section runs along, and writes each gather as one shot of `invert`'s
//! observed traces, sampled at the times the run records.
//!
//! Reciprocity (Aki & Richards 2002, §2.3), with the airgun an explosion of moment rate w(t)
//! at A and the OBS at B, in the solver's conventions (z down, p = −tr σ/3):
//! - a hydrophone's pressure at B is K_B/K_A times the pressure at A of an explosion of
//!   moment rate w at B, K the bulk modulus: 1 with both in water;
//! - a geophone's velocity along i at B is −1/K_A times the pressure at A of a force w along
//!   i at B.
//!
//! So a hydrophone's gather becomes an explosion at its OBS, a vertical geophone's a force
//! down, a radial one's (rotated to the line, positive along it) a force along x, each shot
//! recording p at the airguns. The constants, the airgun's signature and a geophone's
//! polarity are left to the wavelet each source will be given; `scale` alone multiplies the
//! traces.
//!
//! In the scheme the geophone's pair holds wherever the OBS is: within 3.4e-5 of the peak
//! with it 5 m above the seabed between nodes or 20 m below it on one, on 10 m and 5 m grids,
//! and 2.8e-6 through SEG-Y and back in water (the physics test
//! `receiver_gathers_become_the_reciprocal_runs_shots`). The hydrophone's holds to round-off
//! only where the bulk modulus is the same over the nodes each end's explosion spreads over:
//! 1.6e-6 in that test, 1.1e-6 with the OBS on a node 20 m into rock (the ratio 3.9236, K's),
//! but 5 m above the seabed between nodes the traces differ by 12% after the best scale, as
//! the explosion spreads over water and rock. So put a hydrophone's OBS on a node in the
//! water; a source that is pressure's own transpose would end that.
//!
//! In 2D with the time-dispersion transform (the default), compare only well before a
//! record's end, which its un-warp spreads over the record: 3e-4 to 5e-4 of the peak over the
//! first 0.8 s of a 1 s run against one of 1.25 s, 5–10% at the end.
//!
//! The pressure a run records at sample m is that of time (m·r + 1)Δt (r = `record_every`),
//! the stresses' time, though `time.npy` labels it (m·r + ½)Δt, the velocities'. So the
//! traces are sampled at (m·r + 1)Δt and labelled as the run labels its own.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use rayon::prelude::*;
use serde::Deserialize;

use crate::config::{Config, WaveletConfig};
use crate::maths;
use crate::memory;
use crate::model::Files;
use crate::receiver::Component;
use crate::segy;

/// What `vibe-rations gathers` reads: the run, the line and the gathers (`gathers.toml`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// The run the shots are for, relative to the manifest: its grid, model, `[time]` and
    /// `[output] record_every` set the times the traces are sampled at. It has no sources or
    /// receivers: the gathers give them.
    pub config: PathBuf,
    /// The trace header naming a trace's shot, the same in every gather: `ffid` (bytes 9–12,
    /// the default) or `source_point` (17–20).
    #[serde(default)]
    pub shot_key: ShotKey,
    /// Every shot's depth below the sea surface in metres, in place of the headers' (bytes
    /// 49–52).
    pub shot_depth: Option<f64>,
    /// Seconds added to every trace's times: a delay common to the shots or the recorders.
    #[serde(default)]
    pub shift: f64,
    /// The speed in m/s the traces' times were reduced by (t − offset/v), undone: the offset
    /// is the headers' (bytes 37–40) where they give one, else the distance from the shot to
    /// the OBS.
    pub reduction_velocity: Option<f64>,
    /// The wavelet each OBS's source is given in the configuration, until one is estimated.
    pub wavelet: WaveletConfig,
    #[serde(default)]
    pub line: LineConfig,
    #[serde(rename = "gather")]
    pub gathers: Vec<GatherConfig>,
}

/// The trace header that names a trace's shot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShotKey {
    #[default]
    Ffid,
    SourcePoint,
}

impl ShotKey {
    fn of(self, h: &segy::TraceHeader) -> i32 {
        match self {
            ShotKey::Ffid => h.field_record,
            ShotKey::SourcePoint => h.source_point,
        }
    }
}

/// What coordinates are in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Units {
    /// Easting and northing.
    Metres,
    /// Longitude and latitude on the WGS 84 ellipsoid.
    Degrees,
}

/// The line the 2D section runs along (`[line]`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineConfig {
    /// Where it starts and where it heads, in the headers' coordinates after their scalar
    /// (metres, or degrees of longitude and latitude): by default the two OBS farthest
    /// apart, the first listed first.
    pub from: Option<[f64; 2]>,
    pub to: Option<[f64; 2]>,
    /// x on the grid of its start, in metres.
    #[serde(default)]
    pub origin: f64,
    /// What coordinates are in where the headers don't say (bytes 89–90 are 0): metres by
    /// default.
    pub units: Option<Units>,
}

/// One receiver gather (`[[gather]]`).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GatherConfig {
    /// The SEG-Y file, relative to the manifest: one component of one OBS, a trace a shot.
    pub file: PathBuf,
    /// What it recorded: `p` (a hydrophone), `vz` (a vertical geophone) or `vx` (a
    /// horizontal one rotated to the line, positive along it).
    pub component: Component,
    /// A name for the OBS; the file's stem by default.
    pub name: Option<String>,
    /// The OBS's position, in the headers' coordinates and metres below the sea surface, in
    /// place of the headers'.
    pub position: Option<[f64; 3]>,
    /// Seconds added to this gather's times: its clock's drift.
    #[serde(default)]
    pub shift: f64,
    /// A factor for its samples.
    #[serde(default = "one")]
    pub scale: f64,
}

fn one() -> f64 {
    1.0
}

impl Manifest {
    pub fn load(path: &Path) -> Result<Self> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let m: Self = toml::from_str(&text).with_context(|| format!("in {}", path.display()))?;
        ensure!(!m.gathers.is_empty(), "the manifest lists no [[gather]]");
        Ok(m)
    }
}

/// The WGS 84 ellipsoid's semi-major axis in metres and its flattening.
const WGS84: (f64, f64) = (6_378_137.0, 1.0 / 298.257_223_563);

/// The distance in metres between two points given as longitude and latitude in degrees, along
/// the geodesic of the WGS 84 ellipsoid: Vincenty's (1975) inverse method, to within a
/// millimetre for any two points not nearly antipodal.
pub fn geodesic(p: [f64; 2], q: [f64; 2]) -> f64 {
    let (a, f) = WGS84;
    let b = a * (1.0 - f);
    let rad = |d: f64| d.to_radians();
    let l = rad(q[0] - p[0]);
    let [u1, u2] = [p[1], q[1]].map(|lat| maths::atan((1.0 - f) * maths::tan(rad(lat))));
    let ((s1, c1), (s2, c2)) = (maths::sin_cos(u1), maths::sin_cos(u2));
    let mut lambda = l;
    let (mut sigma, mut ss, mut cs, mut c2a, mut c2m) = (0.0, 0.0, 1.0, 1.0, 0.0);
    for _ in 0..200 {
        let (sl, cl) = maths::sin_cos(lambda);
        ss = ((c2 * sl).powi(2) + (c1 * s2 - s1 * c2 * cl).powi(2)).sqrt();
        if ss == 0.0 {
            return 0.0;
        }
        cs = s1 * s2 + c1 * c2 * cl;
        sigma = maths::atan2(ss, cs);
        let sa = c1 * c2 * sl / ss;
        c2a = 1.0 - sa * sa;
        // On the equator c2a is 0, and so is the term it divides.
        c2m = if c2a == 0.0 {
            0.0
        } else {
            cs - 2.0 * s1 * s2 / c2a
        };
        let c = f / 16.0 * c2a * (4.0 + f * (4.0 - 3.0 * c2a));
        let last = lambda;
        lambda =
            l + (1.0 - c) * f * sa * (sigma + c * ss * (c2m + c * cs * (-1.0 + 2.0 * c2m * c2m)));
        if (lambda - last).abs() < 1e-13 {
            break;
        }
    }
    let u_sq = c2a * (a * a - b * b) / (b * b);
    let big_a = 1.0 + u_sq / 16384.0 * (4096.0 + u_sq * (-768.0 + u_sq * (320.0 - 175.0 * u_sq)));
    let big_b = u_sq / 1024.0 * (256.0 + u_sq * (-128.0 + u_sq * (74.0 - 47.0 * u_sq)));
    let delta = big_b
        * ss
        * (c2m
            + big_b / 4.0
                * (cs * (-1.0 + 2.0 * c2m * c2m)
                    - big_b / 6.0 * c2m * (-3.0 + 4.0 * ss * ss) * (-3.0 + 4.0 * c2m * c2m)));
    b * big_a * (sigma - delta)
}

/// The distance between two points in metres: on the plane, or along the ellipsoid.
pub fn distance(units: Units, p: [f64; 2], q: [f64; 2]) -> f64 {
    match units {
        Units::Metres => (q[0] - p[0]).hypot(q[1] - p[1]),
        Units::Degrees => geodesic(p, q),
    }
}

/// The line a 2D section runs along, from `a` towards `b`, in `units`.
#[derive(Debug, Clone, Copy)]
pub struct Line {
    pub units: Units,
    pub a: [f64; 2],
    pub b: [f64; 2],
    /// From `a` to `b`, in metres.
    pub length: f64,
}

impl Line {
    pub fn new(units: Units, a: [f64; 2], b: [f64; 2]) -> Result<Self> {
        let mut line = Self {
            units,
            a,
            b,
            length: 0.0,
        };
        line.length = line.distance(a, b);
        ensure!(
            line.length > 0.0,
            "the line starts where it ends, at {a:?}: give [line] from and to"
        );
        Ok(line)
    }

    /// The distance between two points in metres: on the plane, or along the ellipsoid.
    pub fn distance(&self, p: [f64; 2], q: [f64; 2]) -> f64 {
        distance(self.units, p, q)
    }

    /// Where `p` lies: metres along the line from its start to the foot of the perpendicular,
    /// and metres from the line, positive to the left looking along it. On the ellipsoid, from
    /// the point's distances to both ends, as on a plane: the triangle is thin, and curved over
    /// a few hundred kilometres its sides differ from a plane's by parts in a million.
    pub fn place(&self, p: [f64; 2]) -> (f64, f64) {
        let [a, b] = [self.a, self.b];
        match self.units {
            Units::Metres => {
                let u = [(b[0] - a[0]) / self.length, (b[1] - a[1]) / self.length];
                let d = [p[0] - a[0], p[1] - a[1]];
                (d[0] * u[0] + d[1] * u[1], u[0] * d[1] - u[1] * d[0])
            }
            Units::Degrees => {
                let (da, db, l) = (self.distance(a, p), self.distance(b, p), self.length);
                let along = (da * da - db * db + l * l) / (2.0 * l);
                let across = (da * da - along * along).max(0.0).sqrt();
                // Which side, from east and north on the plane tangent at the start.
                let cos = maths::cos(a[1].to_radians());
                let side =
                    (b[0] - a[0]) * cos * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]) * cos;
                (along, if side < 0.0 { -across } else { across })
            }
        }
    }
}

/// A header coordinate pair in `units` (degrees from arc-seconds or DDDMMSS.ss), from the
/// header's code (bytes 89–90) and the manifest's units where the code is 0.
fn coordinates(h: &segy::TraceHeader, x: i32, y: i32, unsaid: Units) -> Result<(Units, [f64; 2])> {
    let [x, y] = [x, y].map(|v| h.coordinate(v));
    let dms = |v: f64| {
        let a = v.abs();
        let d = (a / 1e4).trunc();
        let m = ((a - d * 1e4) / 1e2).trunc();
        let s = a - d * 1e4 - m * 1e2;
        v.signum() * (d + m / 60.0 + s / 3600.0)
    };
    Ok(match h.coordinate_units {
        0 => (unsaid, [x, y]),
        1 => (Units::Metres, [x, y]),
        2 => (Units::Degrees, [x / 3600.0, y / 3600.0]),
        3 => (Units::Degrees, [x, y]),
        4 => (Units::Degrees, [dms(x), dms(y)]),
        u => bail!("coordinate units {u} aren't SEG-Y's 1 to 4"),
    })
}

/// A trace's header, reduced to what placing it needs.
#[derive(Clone, Copy, Debug)]
struct Heard {
    key: i32,
    source: [f64; 2],
    /// Metres below the sea surface, if the header says.
    source_depth: Option<f64>,
    receiver: [f64; 2],
    receiver_depth: Option<f64>,
    offset: Option<f64>,
}

/// An OBS: one gather's source in the reciprocal run.
#[derive(Clone, Debug)]
pub struct Station {
    pub name: String,
    pub file: PathBuf,
    pub component: Component,
    /// Its position on the grid, in metres.
    pub position: [f64; 3],
    /// Metres from the line.
    pub across: f64,
    /// Its traces, and those that name no shot of the survey's because they came twice.
    pub traces: usize,
    pub repeated: usize,
}

/// An airgun shot: a receiver of pressure in the reciprocal runs.
#[derive(Clone, Debug)]
pub struct ShotPoint {
    /// The header's number for it ([`ShotKey`]).
    pub key: i32,
    /// Its position on the grid, in metres.
    pub position: [f64; 3],
    /// Metres from the line.
    pub across: f64,
    /// The gathers that recorded it, and how far the farthest of their positions for it lies
    /// from their mean, in metres.
    pub recorded: usize,
    pub spread: f64,
}

/// The survey the gathers make: its sources and receivers, the configuration they complete,
/// and the times the traces are sampled at.
#[derive(Clone, Debug)]
pub struct Survey {
    pub line: Line,
    pub stations: Vec<Station>,
    pub shots: Vec<ShotPoint>,
    /// The `[[source]]` and `[receivers]` tables, with comments: `survey.toml`.
    pub toml: String,
    /// The base configuration with them.
    pub config: Config,
    /// The run's time step, and the times its traces are labelled with (`time.npy`).
    pub dt: f64,
    pub times: Vec<f64>,
    /// What the run's plan warns about.
    pub warnings: Vec<String>,
    shift: f64,
    reduction: Option<f64>,
    key: ShotKey,
    scales: Vec<f64>,
    shifts: Vec<f64>,
    /// Each trace's offset where its header gives one, by gather, else the distance from its
    /// shot to the OBS; for undoing a reduction.
    offsets: Vec<Vec<f64>>,
    /// Each gather's receiver for each of its traces, or none for one already taken.
    receivers: Vec<Vec<Option<usize>>>,
}

/// One gather as the reciprocal run's observed traces: (receivers, samples), pressure, and
/// which receivers hold a trace.
#[derive(Clone, Debug)]
pub struct Shot {
    pub traces: Vec<f32>,
    pub live: Vec<f32>,
    /// Traces left out: dead (code 2) or silent.
    pub dead: usize,
}

/// Reads every gather's headers and lays the survey out on the line, its sources and
/// receivers in the base configuration; `base` is the manifest's directory.
pub fn survey(m: &Manifest, base: &Path) -> Result<Survey> {
    let unsaid = m.line.units.unwrap_or(Units::Metres);
    // Every gather's traces as placed by their headers.
    let mut heard: Vec<Vec<Heard>> = Vec::with_capacity(m.gathers.len());
    let mut units: Option<Units> = None;
    for g in &m.gathers {
        let path = base.join(&g.file);
        let file = segy::read(&path)?;
        ensure!(
            !file.traces.is_empty(),
            "{} holds no traces",
            path.display()
        );
        let mut traces = Vec::with_capacity(file.traces.len());
        for t in &file.traces {
            let h = &t.header;
            let (u, source) = coordinates(h, h.source_x, h.source_y, unsaid)
                .with_context(|| format!("in {}", path.display()))?;
            let (_, receiver) = coordinates(h, h.receiver_x, h.receiver_y, unsaid)?;
            ensure!(
                units.is_none_or(|v| v == u),
                "{} has coordinates in {u:?}, other gathers in {:?}",
                path.display(),
                units.expect("checked")
            );
            units = Some(u);
            let depth = |v: f64| (v > 0.0).then_some(v);
            let receiver_depth = depth(-h.elevation(h.receiver_elevation))
                .or(depth(h.elevation(h.receiver_water_depth)));
            traces.push(Heard {
                key: m.shot_key.of(h),
                source,
                source_depth: depth(h.elevation(h.source_depth)),
                receiver,
                receiver_depth,
                offset: (h.offset != 0).then_some(h.offset.unsigned_abs() as f64),
            });
        }
        heard.push(traces);
    }
    let units = units.expect("every gather has traces");

    // The OBS: the headers' position of their first trace, unless the manifest gives one.
    let obs: Vec<([f64; 2], f64)> = m
        .gathers
        .iter()
        .zip(&heard)
        .map(|(g, h)| match g.position {
            Some([x, y, z]) => Ok(([x, y], z)),
            None => {
                let first = h[0];
                let depth = first.receiver_depth.with_context(|| {
                    format!(
                        "{}'s headers give no depth for the OBS (bytes 41–44 or 65–68): \
                         give the gather a position",
                        g.file.display()
                    )
                })?;
                Ok((first.receiver, depth))
            }
        })
        .collect::<Result<_>>()?;

    let line = match (m.line.from, m.line.to) {
        (Some(a), Some(b)) => Line::new(units, a, b)?,
        (None, None) => {
            let mut best = (0, 0, -1.0);
            for i in 0..obs.len() {
                for j in i + 1..obs.len() {
                    let d = distance(units, obs[i].0, obs[j].0);
                    if d > best.2 {
                        best = (i, j, d);
                    }
                }
            }
            ensure!(
                best.2 > 0.0,
                "the OBS don't make a line: give [line] from and to"
            );
            Line::new(units, obs[best.0].0, obs[best.1].0)?
        }
        _ => bail!("[line] takes both from and to, or neither"),
    };

    // The shots: each key's position, the mean of the gathers' positions for it.
    let mut by_key: BTreeMap<i32, Vec<(usize, usize)>> = BTreeMap::new();
    for (g, traces) in heard.iter().enumerate() {
        for (t, h) in traces.iter().enumerate() {
            by_key.entry(h.key).or_default().push((g, t));
        }
    }
    let mut shots: Vec<(f64, ShotPoint)> = Vec::with_capacity(by_key.len());
    for (&key, traces) in &by_key {
        let n = traces.len() as f64;
        let mean = |f: &dyn Fn(&Heard) -> f64| {
            traces.iter().map(|&(g, t)| f(&heard[g][t])).sum::<f64>() / n
        };
        let at = [mean(&|h| h.source[0]), mean(&|h| h.source[1])];
        let spread = traces
            .iter()
            .map(|&(g, t)| line.distance(at, heard[g][t].source))
            .fold(0.0, f64::max);
        let depth = match m.shot_depth {
            Some(d) => d,
            None => {
                let depths: Vec<f64> = traces
                    .iter()
                    .filter_map(|&(g, t)| heard[g][t].source_depth)
                    .collect();
                ensure!(
                    !depths.is_empty(),
                    "the headers give no depth for shot {key} (bytes 49–52): give shot_depth"
                );
                depths.iter().sum::<f64>() / depths.len() as f64
            }
        };
        let (along, across) = line.place(at);
        let recorded = {
            let mut g: Vec<usize> = traces.iter().map(|&(g, _)| g).collect();
            g.dedup();
            g.len()
        };
        shots.push((
            along,
            ShotPoint {
                key,
                position: [m.line.origin + along, 0.0, depth],
                across,
                recorded,
                spread,
            },
        ));
    }
    shots.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.key.cmp(&b.1.key)));
    let shots: Vec<ShotPoint> = shots.into_iter().map(|(_, s)| s).collect();
    let receiver_of: BTreeMap<i32, usize> =
        shots.iter().enumerate().map(|(r, s)| (s.key, r)).collect();

    let mut stations = Vec::with_capacity(m.gathers.len());
    let mut receivers = Vec::with_capacity(m.gathers.len());
    let mut offsets = Vec::with_capacity(m.gathers.len());
    for ((g, traces), &(at, depth)) in m.gathers.iter().zip(&heard).zip(&obs) {
        ensure!(
            g.component != Component::Vy,
            "{}: a geophone across the line drives SH waves, which no pressure in a 2D run \
             sees; rotate the horizontals and give the radial one as vx",
            g.file.display()
        );
        let (along, across) = line.place(at);
        let mut taken = vec![false; shots.len()];
        let mut repeated = 0;
        let r: Vec<Option<usize>> = traces
            .iter()
            .map(|h| {
                let r = receiver_of[&h.key];
                if std::mem::replace(&mut taken[r], true) {
                    repeated += 1;
                    None
                } else {
                    Some(r)
                }
            })
            .collect();
        receivers.push(r);
        offsets.push(
            traces
                .iter()
                .map(|h| h.offset.unwrap_or_else(|| line.distance(h.source, at)))
                .collect(),
        );
        let name = g.name.clone().unwrap_or_else(|| {
            g.file
                .file_stem()
                .map_or_else(String::new, |s| s.to_string_lossy().into_owned())
        });
        stations.push(Station {
            name,
            file: g.file.clone(),
            component: g.component,
            position: [m.line.origin + along, 0.0, depth],
            across,
            traces: traces.len(),
            repeated,
        });
    }

    let toml = survey_toml(m, &stations, &shots);
    let config_path = base.join(&m.config);
    let text = std::fs::read_to_string(&config_path)
        .with_context(|| format!("reading {}", config_path.display()))?;
    let alone =
        Config::from_toml(&text).with_context(|| format!("in {}", config_path.display()))?;
    ensure!(
        alone.sources.is_empty()
            && alone.receivers.lines.is_empty()
            && alone.receivers.points.is_empty()
            && !text
                .lines()
                .any(|l| l.trim_start().starts_with("[receivers]")),
        "{} has sources or receivers of its own; the gathers give them",
        config_path.display()
    );
    let config = Config::from_toml(&format!("{text}\n{toml}"))
        .with_context(|| format!("in {} with the gathers' survey", config_path.display()))?;
    let dir = config_path.parent().unwrap_or(Path::new("."));
    let plan = memory::preview(&config, Files::Dir(dir)).with_context(|| {
        format!(
            "planning {} with the gathers' survey",
            config_path.display()
        )
    })?;
    ensure!(
        plan.is_2d,
        "the gathers make a 2D line; {} is a 3D grid",
        config_path.display()
    );
    let times = (0..plan.samples)
        .map(|s| s as f64 * plan.sample_interval + 0.5 * plan.dt)
        .collect();
    // A hydrophone's explosion between nodes spreads over several, which near the seabed differ
    // in bulk modulus: reciprocity then fails (12% 5 m above it; the module's notes).
    let grid = config.grid.grid()?;
    let mut warnings = plan.warnings;
    for st in stations.iter().filter(|s| s.component == Component::P) {
        if let Some(c) = grid.coordinates(st.position)
            && (c[0].fract() != 0.0 || c[2].fract() != 0.0)
        {
            warnings.push(format!(
                "{}'s hydrophone at x = {:.1} m, z = {:.1} m lies between nodes: reciprocity \
                 holds only where the bulk modulus is the same over the nodes its explosion \
                 spreads over, so give it a `position` (map coordinates and depth) that puts it on a \
                 node in the water",
                st.name, st.position[0], st.position[2]
            ));
        }
    }
    Ok(Survey {
        line,
        stations,
        shots,
        toml,
        config,
        dt: plan.dt,
        times,
        warnings,
        shift: m.shift,
        reduction: m.reduction_velocity,
        key: m.shot_key,
        scales: m.gathers.iter().map(|g| g.scale).collect(),
        shifts: m.gathers.iter().map(|g| g.shift).collect(),
        offsets,
        receivers,
    })
}

/// `survey.toml`: the receivers, a shot's position each, then a source an OBS.
fn survey_toml(m: &Manifest, stations: &[Station], shots: &[ShotPoint]) -> String {
    let wavelet = match m.wavelet {
        WaveletConfig::Ricker { frequency, delay } => ("ricker", frequency, delay),
        WaveletConfig::Gaussian { frequency, delay } => ("gaussian", frequency, delay),
    };
    let wavelet = match wavelet {
        (kind, f, None) => format!("{{ kind = \"{kind}\", frequency = {f:?} }}"),
        (kind, f, Some(d)) => {
            format!("{{ kind = \"{kind}\", frequency = {f:?}, delay = {d:?} }}")
        }
    };
    let mut s = String::new();
    s.push_str(
        "# The survey of receiver gathers by reciprocity (`vibe-rations gathers`): each OBS a\n\
         # source, every airgun shot a receiver of pressure. Append it to the configuration\n\
         # the manifest names, and point [inversion] observed at the observed traces.\n\n\
         [receivers]\ncomponents = [\"p\"]\n",
    );
    for p in shots {
        let _ = writeln!(
            s,
            "\n[[receivers.point]]  # shot {}, {:.1} m from the line\nposition = {:?}",
            p.key, p.across, p.position
        );
    }
    for st in stations {
        let mechanism = match st.component {
            Component::P => "explosion = 1.0".to_string(),
            Component::Vz => "force = [0.0, 0.0, 1.0]".to_string(),
            _ => "force = [1.0, 0.0, 0.0]".to_string(),
        };
        let _ = writeln!(
            s,
            "\n[[source]]  # {}, {} from {}, {:.1} m from the line\nposition = {:?}\n{mechanism}\nwavelet = {wavelet}",
            st.name,
            st.component.name(),
            st.file.display(),
            st.across,
            st.position
        );
    }
    s
}

/// Band-limited interpolation: a sinc under a Kaiser window (β = [`Interpolator::KAISER`])
/// reaching [`Interpolator::REACH`] input samples either side, its cut-off the lower of the two
/// Nyquist frequencies, tabulated [`Interpolator::TABLE`] times a sample and read between by
/// straight lines; each output is divided by its weights' sum. It passes up to about three
/// quarters of the cut-off. A Hann window's ripple moved a 10 Hz Ricker sampled at 2 ms by
/// 3.5e-5 of its amplitude, which the end-to-end reciprocity test saw; this one's moves it by
/// 7e-8.
#[derive(Clone, Debug)]
pub struct Interpolator {
    /// The cut-off as a fraction of the input's Nyquist frequency.
    cut: f64,
    table: Vec<f64>,
}

impl Interpolator {
    pub const REACH: usize = 16;
    pub const TABLE: usize = 1024;
    pub const KAISER: f64 = 12.0;

    /// For samples `input` seconds apart taken at times `output` seconds apart.
    pub fn new(input: f64, output: f64) -> Self {
        let a = Self::REACH as f64;
        let table = (0..=Self::REACH * Self::TABLE)
            .map(|i| {
                let v = i as f64 / Self::TABLE as f64;
                let sinc = if i == 0 {
                    1.0
                } else {
                    maths::sin(std::f64::consts::PI * v) / (std::f64::consts::PI * v)
                };
                let r = v / a;
                sinc * bessel_i0(Self::KAISER * (1.0 - r * r).max(0.0).sqrt())
                    / bessel_i0(Self::KAISER)
            })
            .collect();
        Self {
            cut: (input / output).min(1.0),
            table,
        }
    }

    fn kernel(&self, d: f64) -> f64 {
        let v = (d * self.cut).abs() * Self::TABLE as f64;
        let i = v as usize;
        if i >= self.table.len() - 1 {
            return 0.0;
        }
        let f = v - i as f64;
        self.cut * (self.table[i] * (1.0 - f) + self.table[i + 1] * f)
    }

    /// `x`, its first sample at `first` and `interval` seconds between them, at `times`: zero
    /// before and after it.
    pub fn sample(&self, x: &[f32], first: f64, interval: f64, times: &[f64]) -> Vec<f32> {
        let reach = Self::REACH as f64 / self.cut;
        let last = x.len() as f64 - 1.0;
        times
            .iter()
            .map(|&t| {
                let u = (t - first) / interval;
                let lo = (u - reach).ceil().max(0.0);
                let hi = (u + reach).floor().min(last);
                if lo > hi {
                    return 0.0;
                }
                // The weights over the kernel's whole reach, record or not, divide the sum, so
                // that a constant passes exactly wherever `t` falls between samples.
                let (mut whole, mut sum) = (0.0, 0.0);
                for k in (u - reach).ceil() as i64..=(u + reach).floor() as i64 {
                    let w = self.kernel(u - k as f64);
                    whole += w;
                    if k >= lo as i64 && k <= hi as i64 {
                        sum += x[k as usize] as f64 * w;
                    }
                }
                (sum / whole) as f32
            })
            .collect()
    }
}

/// The modified Bessel function of the first kind of order zero, by its series.
fn bessel_i0(x: f64) -> f64 {
    let q = 0.25 * x * x;
    let (mut term, mut sum, mut k) = (1.0, 1.0, 1.0);
    while term > 1e-17 * sum {
        term *= q / (k * k);
        sum += term;
        k += 1.0;
    }
    sum
}

/// Reads gather `g` again and samples its traces at the run's times, each in its shot's row.
pub fn shot(m: &Manifest, base: &Path, survey: &Survey, g: usize) -> Result<Shot> {
    let path = base.join(&m.gathers[g].file);
    let file = segy::read(&path)?;
    let receivers = &survey.receivers[g];
    ensure!(
        file.traces.len() == receivers.len(),
        "{} changed since its headers were read",
        path.display()
    );
    let samples = survey.times.len();
    // The pressure at sample m is the stresses', half a step after its label.
    let at: Vec<f64> = survey.times.iter().map(|t| t + 0.5 * survey.dt).collect();
    let output = survey
        .times
        .get(1)
        .map_or(survey.dt, |t| t - survey.times[0]);
    let (scale, shift) = (survey.scales[g], survey.shift + survey.shifts[g]);
    // One table for the file's interval; a trace with another of its own makes its own.
    let common = Interpolator::new(file.interval.max(1) as f64 * 1e-6, output);
    let rows: Vec<Option<(usize, Vec<f32>)>> = file
        .traces
        .par_iter()
        .zip(receivers)
        .zip(&survey.offsets[g])
        .map(|((t, &r), &offset)| -> Result<_> {
            let Some(r) = r else { return Ok(None) };
            let h = &t.header;
            if h.is_dead() || t.samples.iter().all(|&v| v == 0.0) {
                return Ok(None);
            }
            debug_assert_eq!(survey.key.of(h), survey.shots[r].key);
            let own = h.interval != 0 && h.interval != file.interval;
            let interval = if own { h.interval } else { file.interval };
            ensure!(
                interval > 0,
                "{}: no sample interval in the binary header or the trace's",
                path.display()
            );
            let interval = interval as f64 * 1e-6;
            let reduced = survey.reduction.map_or(0.0, |v| offset / v);
            let first = h.delay as f64 * 1e-3 + shift + reduced;
            let mut row = match own {
                true => {
                    Interpolator::new(interval, output).sample(&t.samples, first, interval, &at)
                }
                false => common.sample(&t.samples, first, interval, &at),
            };
            if scale != 1.0 {
                row.iter_mut().for_each(|v| *v = (*v as f64 * scale) as f32);
            }
            Ok(Some((r, row)))
        })
        .collect::<Result<_>>()?;
    let mut traces = vec![0.0f32; survey.shots.len() * samples];
    let mut live = vec![0.0f32; survey.shots.len()];
    let mut dead = 0;
    for (row, &r) in rows.into_iter().zip(receivers) {
        match row {
            Some((r, row)) => {
                traces[r * samples..(r + 1) * samples].copy_from_slice(&row);
                live[r] = 1.0;
            }
            None if r.is_some() => dead += 1,
            None => {}
        }
    }
    Ok(Shot { traces, live, dead })
}

/// Writes a shot's traces as `invert` reads them: `dir/p.npy` (receivers, samples), with
/// `time.npy`, the run's labels for its samples, and `live.npy`, 1 where a receiver holds a
/// trace and 0 where the gather has none for it.
pub fn write_shot(dir: &Path, survey: &Survey, shot: &Shot) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let samples = survey.times.len();
    crate::npy::write(
        &dir.join("p.npy"),
        &[survey.shots.len(), samples],
        &shot.traces,
    )?;
    let times: Vec<f32> = survey.times.iter().map(|&t| t as f32).collect();
    crate::npy::write(&dir.join("time.npy"), &[samples], &times)?;
    crate::npy::write(&dir.join("live.npy"), &[survey.shots.len()], &shot.live)?;
    Ok(())
}

/// `sources.csv` and `receivers.csv`: where each OBS and shot went, for checking.
pub fn tables(survey: &Survey, dead: &[usize]) -> (String, String) {
    let mut s = String::from("source,name,component,file,x,z,across,traces,repeated,dead\n");
    for (i, st) in survey.stations.iter().enumerate() {
        let _ = writeln!(
            s,
            "{i},{},{},{},{},{},{:.3},{},{},{}",
            st.name,
            st.component.name(),
            st.file.display(),
            st.position[0],
            st.position[2],
            st.across,
            st.traces,
            st.repeated,
            dead.get(i).copied().unwrap_or(0)
        );
    }
    let mut r = String::from("receiver,shot,x,z,across,recorded,spread\n");
    for (i, p) in survey.shots.iter().enumerate() {
        let _ = writeln!(
            r,
            "{i},{},{},{},{:.3},{},{:.3}",
            p.key, p.position[0], p.position[2], p.across, p.recorded, p.spread
        );
    }
    (s, r)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Vincenty's own example, as Geoscience Australia gives it: Flinders Peak to Buninyong,
    /// 54 972.271 m on GRS 80 (whose flattening differs from WGS 84's in the eleventh figure,
    /// a micrometre here).
    #[test]
    fn measures_a_geodesic_as_vincenty_did() {
        let dms = |d: f64, m: f64, s: f64| d.signum() * (d.abs() + m / 60.0 + s / 3600.0);
        let flinders = [dms(144.0, 25.0, 29.52440), dms(-37.0, 57.0, 3.72030)];
        let buninyong = [dms(143.0, 55.0, 35.38390), dms(-37.0, 39.0, 10.15610)];
        let d = geodesic(flinders, buninyong);
        assert!((d - 54_972.271).abs() < 1e-3, "{d}");
        assert_eq!(geodesic(flinders, flinders), 0.0);
        // A degree along the equator, a·π/180, and up a meridian from it, the meridian's radius
        // of curvature a(1 − e²)/(1 − e² sin²φ)^{3/2} integrated by Simpson's rule.
        let (a, f) = WGS84;
        let along = geodesic([0.0, 0.0], [1.0, 0.0]);
        assert!((along - a * 1f64.to_radians()).abs() < 1e-6, "{along}");
        let e2 = f * (2.0 - f);
        let m = |phi: f64| a * (1.0 - e2) / (1.0 - e2 * phi.sin().powi(2)).powf(1.5);
        let (n, h) = (1000, 1f64.to_radians() / 1000.0);
        let arc = (0..=n)
            .map(|i| {
                let w = if i == 0 || i == n {
                    1.0
                } else if i % 2 == 1 {
                    4.0
                } else {
                    2.0
                };
                w * m(i as f64 * h)
            })
            .sum::<f64>()
            * h
            / 3.0;
        let up = geodesic([0.0, 0.0], [0.0, 1.0]);
        assert!((up - arc).abs() < 1e-6, "{up} against {arc}");
    }

    /// Along and across a line in metres, and the same line on the ellipsoid: a point placed
    /// off a 300 km line comes back where it was put, to a metre.
    #[test]
    fn places_points_along_and_across_a_line() {
        let line = Line::new(Units::Metres, [10.0, 20.0], [40.0, 60.0]).unwrap();
        assert_eq!(line.length, 50.0);
        let (along, across) = line.place([10.0 + 30.0 - 8.0, 20.0 + 40.0 + 6.0]);
        assert!((along - 50.0).abs() < 1e-12 && (across - 10.0).abs() < 1e-12);
        assert!(line.place([10.0 + 8.0, 20.0 - 6.0]).1 < 0.0);

        // A line due north along 143° E from 37° N; points 100 km up it, 2 km east or west.
        let (a, b) = ([143.0, 37.0], [143.0, 39.7]);
        let line = Line::new(Units::Degrees, a, b).unwrap();
        let north = |km: f64| {
            // Walk north along the meridian until 100 km is reached (bisection).
            let (mut lo, mut hi) = (37.0, 39.0);
            for _ in 0..60 {
                let mid = 0.5 * (lo + hi);
                if geodesic(a, [143.0, mid]) < km * 1e3 {
                    lo = mid
                } else {
                    hi = mid
                }
            }
            lo
        };
        let lat = north(100.0);
        let (along, across) = line.place([143.0, lat]);
        assert!(
            (along - 100_000.0).abs() < 1e-3 && across.abs() < 1e-3,
            "{along} {across}"
        );
        // 2 km east at that latitude, along the parallel (nearly the geodesic at this size).
        let east = 2000.0 / geodesic([143.0, lat], [144.0, lat]);
        let (along, across) = line.place([143.0 + east, lat]);
        assert!((along - 100_000.0).abs() < 1.0, "{along}");
        assert!((across + 2000.0).abs() < 1.0, "{across}");
        let (_, across) = line.place([143.0 - east, lat]);
        assert!((across - 2000.0).abs() < 1.0, "{across}");
    }

    #[test]
    fn reads_coordinates_in_every_unit() {
        let h = segy::TraceHeader {
            coordinate_scalar: -100,
            ..Default::default()
        };
        let at = |units: i16, x: i32, y: i32| {
            coordinates(
                &segy::TraceHeader {
                    coordinate_units: units,
                    ..h
                },
                x,
                y,
                Units::Metres,
            )
            .unwrap()
        };
        assert_eq!(at(0, 12345, -100), (Units::Metres, [123.45, -1.0]));
        assert_eq!(at(1, 12345, -100), (Units::Metres, [123.45, -1.0]));
        let (u, [x, y]) = at(2, 360_000 * 143, 3600 * 3850);
        assert_eq!(u, Units::Degrees);
        assert!((x - 143.0).abs() < 1e-12 && (y - 38.5).abs() < 1e-12);
        assert_eq!(at(3, 14_350, 3_850).1, [143.5, 38.5]);
        // 143° 30′ 36″ E, 38° 15′ S in DDDMMSS.ss.
        let (_, [x, y]) = at(4, 143_303_600, -38_150_000);
        assert!(
            (x - 143.51).abs() < 1e-12 && (y + 38.25).abs() < 1e-12,
            "{x} {y}"
        );
        assert!(
            coordinates(
                &segy::TraceHeader {
                    coordinate_units: 5,
                    ..h
                },
                0,
                0,
                Units::Metres
            )
            .is_err()
        );
    }

    /// A band-limited signal sampled every 4 ms, taken at times 1 ms apart and offset from its
    /// samples, matches the signal itself away from the record's ends; sampled every 0.5 ms
    /// and taken every 4 ms, what lies above the new Nyquist frequency goes and what lies
    /// below stays. Measured: 5.3e-5 up (40 Hz is a third of the input's Nyquist frequency),
    /// 1.7e-5 down.
    #[test]
    fn interpolates_within_the_band() {
        let signal = |t: f64| {
            (2.0 * std::f64::consts::PI * 12.5 * t).sin()
                + 0.5 * (2.0 * std::f64::consts::PI * 40.0 * t + 0.3).cos()
        };
        let x: Vec<f32> = (0..2000)
            .map(|k| signal(0.1 + k as f64 * 4e-3) as f32)
            .collect();
        let times: Vec<f64> = (0..8000).map(|m| 0.10037 + m as f64 * 1e-3).collect();
        let y = Interpolator::new(4e-3, 1e-3).sample(&x, 0.1, 4e-3, &times);
        let worst = times
            .iter()
            .zip(&y)
            .filter(|(t, _)| **t > 0.1 + 0.2 && **t < 0.1 + 7.8)
            .map(|(&t, &v)| (v as f64 - signal(t)).abs())
            .fold(0.0, f64::max);
        assert!(worst < 2e-6, "{worst}");
        // Before and after the record: nothing.
        let edges = Interpolator::new(4e-3, 1e-3).sample(&x, 0.1, 4e-3, &[0.0, 0.03, 9.0]);
        assert_eq!(edges, [0.0, 0.0, 0.0]);

        let low = |t: f64| (2.0 * std::f64::consts::PI * 10.0 * t).sin();
        let high = |t: f64| (2.0 * std::f64::consts::PI * 300.0 * t).sin();
        let x: Vec<f32> = (0..8000)
            .map(|k| (low(k as f64 * 5e-4) + high(k as f64 * 5e-4)) as f32)
            .collect();
        let times: Vec<f64> = (0..1000).map(|m| m as f64 * 4e-3).collect();
        let y = Interpolator::new(5e-4, 4e-3).sample(&x, 0.0, 5e-4, &times);
        let worst = times
            .iter()
            .zip(&y)
            .filter(|(t, _)| **t > 0.3 && **t < 3.7)
            .map(|(&t, &v)| (v as f64 - low(t)).abs())
            .fold(0.0, f64::max);
        assert!(worst < 1e-6, "{worst}");

        // A constant passes as it is, wherever the times fall.
        let ones = vec![1.0f32; 100];
        let times: Vec<f64> = (0..300).map(|m| 0.0917 + m as f64 * 1e-3).collect();
        for (input, output, reach) in [(4e-3, 1e-3, 0.064), (5e-4, 4e-3, 0.064)] {
            let y = Interpolator::new(input, output).sample(&ones, 0.0, input, &times);
            for (t, v) in times.iter().zip(&y) {
                if *t > reach && *t < 99.0 * input - reach {
                    assert_eq!(*v, 1.0, "{t}");
                }
            }
        }

        // A Ricker wavelet of 10 Hz from 2 ms to 0.5 ms, as the end-to-end test resamples one:
        // within 4.1e-7 of its peak, single precision's rounding among it.
        let ricker = |t: f64| {
            let a = (std::f64::consts::PI * 10.0 * (t - 0.15)).powi(2);
            (1.0 - 2.0 * a) * (-a).exp()
        };
        let x: Vec<f32> = (0..500).map(|k| ricker(k as f64 * 2e-3) as f32).collect();
        let times: Vec<f64> = (0..1900).map(|m| 1e-3 + m as f64 * 5e-4).collect();
        let y = Interpolator::new(2e-3, 5e-4).sample(&x, 0.0, 2e-3, &times);
        let worst = times
            .iter()
            .zip(&y)
            .map(|(&t, &v)| (v as f64 - ricker(t)).abs())
            .fold(0.0, f64::max);
        assert!(worst < 1e-6, "{worst}");
    }
}
