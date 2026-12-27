//! The solver in the browser. The web app's worker drives a [`Simulator`]: it sets a run up
//! from TOML, advances it a chunk of steps at a time, and asks for pictures of a section and
//! of the gather, as RGBA pixels, between chunks.
//!
//! The pictures come from [`vibe_rations::view::View`], which `vibe-rations serve` shares;
//! this crate only checks what a browser can't do and turns errors into JavaScript ones. A
//! browser has no files, so the page fetches the model files a configuration names and hands
//! them over as [`ModelFiles`].

use std::path::Path;

use anyhow::{Context, Result, ensure};
use vibe_rations::config::Config;
use vibe_rations::image;
use vibe_rations::memory::{self, Memory};
use vibe_rations::model::Files;
use vibe_rations::simulation::Simulation;
use vibe_rations::view::{self, InversionView, View};
use wasm_bindgen::prelude::*;

pub mod planned;
pub mod settings;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console)]
    fn error(message: &str);
}

/// Starts rayon's thread pool on Web Workers: `await initThreadPool(navigator.hardwareConcurrency)`
/// once before running anything.
#[cfg(feature = "threads")]
pub use wasm_bindgen_rayon::init_thread_pool;

/// The latest panic's message, until [`last_panic`] takes it.
static PANIC: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// Sends panics to the console, which otherwise shows only "unreachable", and keeps their
/// message for [`last_panic`].
#[wasm_bindgen(start)]
pub fn start() {
    std::panic::set_hook(Box::new(|info| {
        error(&info.to_string());
        if let Ok(mut last) = PANIC.lock() {
            *last = info.payload_as_str().unwrap_or("a panic").to_string();
        }
    }));
}

/// What the latest panic said ("capacity overflow"), taken, or "" since none: why a call
/// trapped (a `WebAssembly.RuntimeError: unreachable`), for the page to say. Memory run out
/// traps without a panic.
#[wasm_bindgen(js_name = lastPanic)]
pub fn last_panic() -> String {
    PANIC
        .lock()
        .map(|mut last| std::mem::take(&mut *last))
        .unwrap_or_default()
}

/// Pixels to draw.
#[wasm_bindgen]
pub struct Frame(view::Frame);

#[wasm_bindgen]
impl Frame {
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> usize {
        self.0.width
    }

    #[wasm_bindgen(getter)]
    pub fn height(&self) -> usize {
        self.0.height
    }

    /// The value drawn at full colour: the top of the colour scale.
    #[wasm_bindgen(getter)]
    pub fn clip(&self) -> f32 {
        self.0.clip
    }

    /// The bottom of the colour scale: -clip for signed pictures.
    #[wasm_bindgen(getter)]
    pub fn low(&self) -> f32 {
        self.0.low
    }

    /// The pixels, RGBA, row by row from the top; hands them over without copying.
    pub fn take_rgba(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.0.rgba)
    }
}

/// A section's values, for the page to colour itself (`Simulator.sectionValues`).
#[wasm_bindgen]
pub struct SectionValues(view::SectionValues);

#[wasm_bindgen]
impl SectionValues {
    /// Nodes across.
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> usize {
        self.0.slice.width
    }

    /// Nodes down.
    #[wasm_bindgen(getter)]
    pub fn height(&self) -> usize {
        self.0.slice.height
    }

    /// The value the colour scale reaches at gain 1.
    #[wasm_bindgen(getter)]
    pub fn clip(&self) -> f32 {
        self.0.clip
    }

    /// The values, row by row from the top, as a Float32Array of their own; taken, so a
    /// second call gives none.
    pub fn take_values(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.0.slice.values)
    }
}

/// The model under a section (`Simulator.underlay`): the shade its picture is drawn over,
/// and vp, vs and ρ, on the same nodes.
#[wasm_bindgen]
pub struct Underlay(std::sync::Arc<view::Underlay>);

#[wasm_bindgen]
impl Underlay {
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> usize {
        self.0.width
    }

    #[wasm_bindgen(getter)]
    pub fn height(&self) -> usize {
        self.0.height
    }

    /// Brightness under each value, 1 over the slowest rock: a copy, as a Float32Array.
    pub fn shade(&self) -> Vec<f32> {
        self.0.shade.clone()
    }

    /// vp at each node, m/s: a copy, as a Float32Array.
    pub fn vp(&self) -> Vec<f32> {
        self.0.vp.clone()
    }

    /// vs at each node, m/s: a copy, as a Float32Array.
    pub fn vs(&self) -> Vec<f32> {
        self.0.vs.clone()
    }

    /// ρ at each node, kg/m³: a copy, as a Float32Array.
    pub fn rho(&self) -> Vec<f32> {
        self.0.rho.clone()
    }
}

/// |v| over the grid in blocks (`Simulator.volume`): a byte a block, for a 3D texture.
#[wasm_bindgen]
pub struct Volume(view::Volume);

#[wasm_bindgen]
impl Volume {
    /// Blocks along x.
    #[wasm_bindgen(getter)]
    pub fn width(&self) -> usize {
        self.0.shape[0]
    }

    /// Blocks along y.
    #[wasm_bindgen(getter)]
    pub fn height(&self) -> usize {
        self.0.shape[1]
    }

    /// Blocks along z.
    #[wasm_bindgen(getter)]
    pub fn depth(&self) -> usize {
        self.0.shape[2]
    }

    /// Nodes a block spans along each axis.
    #[wasm_bindgen(getter)]
    pub fn stride(&self) -> usize {
        self.0.stride
    }

    /// The largest |v| anywhere, m/s: a byte of 255.
    #[wasm_bindgen(getter)]
    pub fn max(&self) -> f32 {
        self.0.max
    }

    /// The value the colour scale reaches at gain 1.
    #[wasm_bindgen(getter)]
    pub fn clip(&self) -> f32 {
        self.0.clip
    }

    /// The bytes, x fastest, then y, then z, as a Uint8Array of their own; taken, so a
    /// second call gives none.
    pub fn take_values(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.0.values)
    }
}

/// The traces of one component so far (`Simulator.traces`).
#[wasm_bindgen]
pub struct Traces {
    receivers: usize,
    samples: usize,
    recorded: usize,
    values: Vec<f32>,
}

#[wasm_bindgen]
impl Traces {
    #[wasm_bindgen(getter)]
    pub fn receivers(&self) -> usize {
        self.receivers
    }

    /// Samples in each trace, recorded or not.
    #[wasm_bindgen(getter)]
    pub fn samples(&self) -> usize {
        self.samples
    }

    /// Samples recorded so far.
    #[wasm_bindgen(getter)]
    pub fn recorded(&self) -> usize {
        self.recorded
    }

    /// Each receiver's samples in turn, those not recorded yet zero, as a Float32Array of
    /// their own; taken, so a second call gives none.
    pub fn take_values(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.values)
    }
}

/// The model files a configuration names (`Simulator.modelFiles`), by those names, as the
/// page fetched them, and which files they are: a number no other `ModelFiles` has had, new
/// with each file added, by which a [`Planned`] knows the files it was planned from.
#[wasm_bindgen]
pub struct ModelFiles(Vec<(String, Vec<u8>)>, u64);

/// The number the next `ModelFiles`, or the next file added to one, takes.
static FILES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_files() -> u64 {
    FILES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Default for ModelFiles {
    fn default() -> Self {
        ModelFiles(Vec::new(), next_files())
    }
}

#[wasm_bindgen]
impl ModelFiles {
    #[wasm_bindgen(constructor)]
    pub fn new() -> ModelFiles {
        ModelFiles::default()
    }

    /// Adds the `.npy` file the configuration calls `name`.
    pub fn add(&mut self, name: String, bytes: Vec<u8>) {
        self.0.push((name, bytes));
        self.1 = next_files();
    }
}

/// A simulation the page can step and look at.
#[wasm_bindgen]
pub struct Simulator(View);

fn js(e: anyhow::Error) -> JsError {
    JsError::new(&format!("{e:#}"))
}

#[wasm_bindgen]
impl Simulator {
    /// The model files a configuration names, as it names them (relative to it); none if it
    /// has none, or doesn't parse (setting it up then says why).
    #[wasm_bindgen(js_name = modelFiles)]
    pub fn model_files(config: &str) -> Vec<String> {
        model_files(config)
    }

    /// The memory a configuration would need, as JSON (`memory::Memory`: parts, resident,
    /// peak, plus [`LIMIT`], where set-up refuses), without setting it up; `files` holds its
    /// model files.
    #[wasm_bindgen(js_name = estimateMemory)]
    pub fn estimate_memory(config: &str, files: &ModelFiles) -> Result<String, JsError> {
        estimate(config, &files.0)
            .map(|m| with_limit(&m).to_string())
            .map_err(js)
    }

    /// The threads to run a configuration on in a browser with `cores` of them ([`threads`]);
    /// an error if it doesn't parse.
    pub fn threads(config: &str, cores: usize) -> Result<usize, JsError> {
        threads(config, cores).map_err(js)
    }

    /// Sets up a run from a TOML configuration and the model files it names.
    #[wasm_bindgen(constructor)]
    pub fn new(config: &str, files: &ModelFiles) -> Result<Simulator, JsError> {
        setup(config, &files.0).map(Simulator).map_err(js)
    }

    /// The run's settings as JSON: `run.json`'s fields, plus the receivers' positions.
    pub fn info(&self) -> String {
        self.0.info().to_string()
    }

    /// Takes up to `steps` steps, recording the receivers; returns how many it took. Fails if
    /// the wavefield has blown up.
    pub fn advance(&mut self, steps: usize) -> Result<usize, JsError> {
        self.0.advance(steps, None).map_err(js)
    }

    /// Steps taken.
    #[wasm_bindgen(getter)]
    pub fn step(&self) -> usize {
        self.0.sim.solver.step
    }

    /// Steps the run takes in all.
    #[wasm_bindgen(getter, js_name = totalSteps)]
    pub fn total_steps(&self) -> usize {
        self.0.sim.steps
    }

    /// Simulated time, in seconds.
    #[wasm_bindgen(getter)]
    pub fn time(&self) -> f64 {
        self.0.sim.solver.step as f64 * self.0.sim.solver.dt()
    }

    /// Interior grid nodes, for working out speeds.
    #[wasm_bindgen(getter)]
    pub fn cells(&self) -> usize {
        self.0.sim.solver.grid().interior_len()
    }

    /// `field` (vx, vy, vz or p) on `plane` (xy, xz or yz) through node `index` along its
    /// normal, scaled so `gain` 1 shows the 99.5th percentile at full colour, in the colour
    /// map `map` (classic, dark or grey; classic when left out) over the model.
    pub fn section(
        &mut self,
        field: &str,
        plane: &str,
        index: usize,
        gain: f32,
        map: Option<String>,
    ) -> Result<Frame, JsError> {
        let map = colour_map(map)?;
        self.0
            .section(field, plane, index, gain, map)
            .map(Frame)
            .map_err(js)
    }

    /// `field` (vx, vy, vz or p) on the nodes of `plane` (xy, xz or yz) through node `index`
    /// along its normal, with the value its colour scale reaches at gain 1: what `section`
    /// colours, for the page to colour itself.
    #[wasm_bindgen(js_name = sectionValues)]
    pub fn section_values(
        &mut self,
        field: &str,
        plane: &str,
        index: usize,
    ) -> Result<SectionValues, JsError> {
        self.0
            .section_values(field, plane, index)
            .map(SectionValues)
            .map_err(js)
    }

    /// The model under `plane` through node `index`: shade and vp on its nodes.
    pub fn underlay(&mut self, plane: &str, index: usize) -> Result<Underlay, JsError> {
        self.0.underlay(plane, index).map(Underlay).map_err(js)
    }

    /// |v| over the grid in at most `blocks` blocks (`view::View::volume`).
    pub fn volume(&mut self, blocks: usize) -> Result<Volume, JsError> {
        self.0.volume(blocks).map(Volume).map_err(js)
    }

    /// The traces of `component` so far.
    pub fn traces(&self, component: &str) -> Result<Traces, JsError> {
        let (receivers, samples, recorded, values) = self.0.traces(component).map_err(js)?;
        Ok(Traces {
            receivers,
            samples,
            recorded,
            values: values.to_vec(),
        })
    }

    /// The largest particle velocity anywhere after the last chunk of steps, m/s.
    #[wasm_bindgen(getter)]
    pub fn peak(&self) -> f32 {
        self.0.peak()
    }

    /// The gather of `component` so far, one column per receiver and `rows` rows of time, in
    /// the colour map `map` (classic when left out).
    pub fn gather(
        &self,
        component: &str,
        rows: usize,
        map: Option<String>,
    ) -> Result<Frame, JsError> {
        let map = colour_map(map)?;
        self.0.gather(component, rows, map).map(Frame).map_err(js)
    }

    /// The traces of `component` as an `.npy` file, (receivers, samples).
    #[wasm_bindgen(js_name = tracesNpy)]
    pub fn traces_npy(&self, component: &str) -> Result<Vec<u8>, JsError> {
        self.0.traces_npy(component).map_err(js)
    }
}

/// An inversion of synthetic data the page can step a unit at a time and look at.
#[wasm_bindgen]
pub struct Inverter(InversionView);

#[wasm_bindgen]
impl Inverter {
    /// The memory an inversion of the start `config` (with `[inversion]`) would need, as
    /// JSON like [`Simulator::estimate_memory`]'s.
    #[wasm_bindgen(js_name = estimateMemory)]
    pub fn estimate_memory(config: &str) -> Result<String, JsError> {
        estimate_inversion(config)
            .map(|m| with_limit(&m).to_string())
            .map_err(js)
    }

    /// An inversion of `start`'s model (with its `[inversion]`) against the traces of
    /// `truth` (the same survey with the true model), as [`settings::synthetic`] makes them.
    #[wasm_bindgen(constructor)]
    pub fn new(start: &str, truth: &str) -> Result<Inverter, JsError> {
        setup_inversion(start, truth).map(Inverter).map_err(js)
    }

    /// Does the next unit of work: a shot of observed traces, the start, an iteration. False
    /// once there is none left.
    pub fn advance(&mut self) -> Result<bool, JsError> {
        self.0.advance().map_err(js)
    }

    /// Where it is, as JSON (`InversionView::status`).
    pub fn status(&self) -> String {
        self.0.status().to_string()
    }

    /// A picture of `parameter` (vp, vs, rho, or qp or qs as 1/Q) showing `show` (model, update, true-update,
    /// descent) on `plane` through node `index`; the signed ones in the colour map `map`
    /// (classic when left out).
    pub fn picture(
        &self,
        parameter: &str,
        show: &str,
        plane: &str,
        index: usize,
        gain: f32,
        map: Option<String>,
    ) -> Result<Frame, JsError> {
        let map = colour_map(map)?;
        self.0
            .pictures
            .section(parameter, show, plane, index, gain, map)
            .map(Frame)
            .map_err(js)
    }

    /// The model as it stands, `parameter` as an `.npy` file (nz, ny, nx), a quality factor
    /// as Q.
    #[wasm_bindgen(js_name = modelNpy)]
    pub fn model_npy(&self, parameter: &str) -> Result<Vec<u8>, JsError> {
        self.0.pictures.npy(parameter).map_err(js)
    }
}

/// What the configuration `text` sets, defaults filled in, as JSON ([`settings::settings`]).
#[wasm_bindgen(js_name = readSettings)]
pub fn read_settings(text: &str) -> Result<String, JsError> {
    settings::settings(text).map(|v| v.to_string()).map_err(js)
}

/// Why the configuration `text` can't be read, and where, as JSON ([`settings::config_error`]:
/// `{message, line, column, from, to}`, the place in characters and in UTF-16 code units, or
/// `{message}` alone), or nothing when it reads.
#[wasm_bindgen(js_name = configError)]
pub fn config_error(text: &str) -> Option<String> {
    settings::config_error(text).map(|e| e.to_string())
}

/// The configuration `text` with `edits` (JSON: `[{path, value}]`) applied
/// ([`settings::edit`]).
#[wasm_bindgen(js_name = editConfig)]
pub fn edit_config(text: &str, edits: &str) -> Result<String, JsError> {
    let edits: serde_json::Value = serde_json::from_str(edits)
        .context("edits must be JSON")
        .map_err(js)?;
    settings::edit(text, &edits).map_err(js)
}

/// The commands that run a configuration without the page, as JSON ([`settings::commands`]).
#[wasm_bindgen]
pub fn commands(input: &str) -> Result<String, JsError> {
    let input: serde_json::Value = serde_json::from_str(input)
        .context("the input must be JSON")
        .map_err(js)?;
    settings::commands(&input)
        .map(|v| v.to_string())
        .map_err(js)
}

/// The steps [`commands`] gives for `input`, as a script for bash ([`settings::script`]): the
/// page's "Copy all as script".
#[wasm_bindgen]
pub fn script(input: &str) -> Result<String, JsError> {
    let input: serde_json::Value = serde_json::from_str(input)
        .context("the input must be JSON")
        .map_err(js)?;
    settings::script(&input).map_err(js)
}

/// A true model for a synthetic inversion of `text`: its model with a sphere added.
#[wasm_bindgen(js_name = defaultTruth)]
pub fn default_truth(text: &str) -> Result<String, JsError> {
    settings::default_truth(text).map_err(js)
}

/// The `[model]` of a configuration alone, as TOML ([`settings::model_of`]).
#[wasm_bindgen(js_name = modelOf)]
pub fn model_of(text: &str) -> Result<String, JsError> {
    settings::model_of(text).map_err(js)
}

/// The configuration without its `[inversion]`, as TOML ([`settings::forward_part`]): equal
/// for two configurations that differ in their inversion alone.
#[wasm_bindgen(js_name = forwardPart)]
pub fn forward_part(text: &str) -> Result<String, JsError> {
    settings::forward_part(text).map_err(js)
}

/// The configuration with the `[inversion]` of another in place of its own, as TOML
/// ([`settings::with_inversion_of`]): what Revert writes.
#[wasm_bindgen(js_name = withInversionOf)]
pub fn with_inversion_of(text: &str, from: &str) -> Result<String, JsError> {
    settings::with_inversion_of(text, from).map_err(js)
}

/// The configuration as a 2D run in the x–z plane, as TOML, comments kept
/// ([`settings::to_2d`]): one node along y, every y at 0, snapshots on the x–z plane.
/// Unchanged if it is 2D already.
#[wasm_bindgen(js_name = to2d)]
pub fn to_2d(text: &str) -> Result<String, JsError> {
    settings::to_2d(text).map_err(js)
}

/// The 2D configuration as a 3D run `ny` nodes across y, or as few more as leave room between
/// its layers, as TOML, comments kept ([`settings::to_3d`]): every y in the middle of the new
/// grid. Unchanged if it is 3D already. `ny` is a JavaScript number, checked to be a whole
/// one before it becomes a count (wasm-bindgen would wrap -1 round to 4294967295).
#[wasm_bindgen(js_name = to3d)]
pub fn to_3d(text: &str, ny: f64) -> Result<String, JsError> {
    nodes(ny)
        .and_then(|ny| settings::to_3d(text, ny))
        .map_err(js)
}

/// The true model (a `[model]`) moved across y as the 2D switch moved the configuration,
/// as TOML, comments kept ([`settings::truth_across`]): its spheres' centres at y = 0 on a 2D
/// grid, in the middle across y on a 3D one.
#[wasm_bindgen(js_name = truthAcross)]
pub fn truth_across(truth: &str, text: &str) -> Result<String, JsError> {
    settings::truth_across(truth, text).map_err(js)
}

/// A count of nodes JavaScript gave: a whole number from 1 to a million.
fn nodes(n: f64) -> Result<usize> {
    ensure!(
        n.fract() == 0.0 && (1.0..=1e6).contains(&n),
        "a number of nodes is a whole number from 1 to a million, not {n}"
    );
    Ok(n as usize)
}

/// What a configuration says about itself in its first comments, as JSON `{about, look_for}`
/// ([`settings::describe`]): its first paragraph, and what to look for in its run (or null).
#[wasm_bindgen(js_name = describe)]
pub fn describe_config(text: &str) -> String {
    settings::describe(text).to_string()
}

/// The plan of a run of `config`, without setting it up or allocating it, as JSON
/// (`memory::Preview`, what `vibe-rations plan --json` prints): its grid, time step, accuracy,
/// warnings, the memory of each way to run it and what it writes, however large it is.
/// `files` holds the model files it names, as for [`Simulator::new`]; it throws, naming the
/// file, if one isn't there, and as setting it up would for a configuration that can't run.
#[wasm_bindgen]
pub fn plan(config: &str, files: &ModelFiles) -> Result<String, JsError> {
    plan_json(config, &files.0).map_err(js)
}

/// [`plan`]'s JSON, natively.
pub fn plan_json(config: &str, files: &[(String, Vec<u8>)]) -> Result<String> {
    let cfg = Config::from_toml(config)?;
    let preview = memory::preview(&cfg, Files::Memory(files))?;
    Ok(serde_json::to_string(&preview)?)
}

/// A run planned before anything is set up ([`planned::Planned`]): the info, the model under
/// a plane and the traces a set-up would show before its first step, for a page that leaves
/// setting it up to a run server until Run.
#[wasm_bindgen]
pub struct Planned(planned::Planned);

/// What a refusal [`Planned::new`] leaves to the set-up ([`planned::ServerDecides`]) begins
/// with; config.js's `planned` knows it.
const SERVER_DECIDES: &str = "the server decides: ";

/// A planner's refusal in words, one left to the set-up marked ([`SERVER_DECIDES`]).
fn refused(e: anyhow::Error) -> JsError {
    match e.is::<planned::ServerDecides>() {
        true => JsError::new(&format!("{SERVER_DECIDES}{e:#}")),
        false => js(e),
    }
}

/// A run being planned a part at a time ([`planned::Planning`]): what [`Planned::new`] does,
/// with the survey of the model, which reads every node of a whole grid's files, made a few
/// depths at a time, so that the page can answer between them (config.js's `planned`).
#[wasm_bindgen]
pub struct Planning(planned::Planning);

#[wasm_bindgen]
impl Planning {
    /// The run `config` describes, its model files from `files`, checked as [`Planned::new`]
    /// checks it before the survey, in its words. `plan` is [`plan`]'s JSON of the same text
    /// and files, if made; `ranges`, what [`Planning::ranges`] gave for them, if surveyed:
    /// then there is nothing to survey.
    #[wasm_bindgen(constructor)]
    pub fn new(
        config: &str,
        files: &ModelFiles,
        plan: Option<String>,
        ranges: Option<Vec<f64>>,
    ) -> Result<Planning, JsError> {
        let ranges = match ranges {
            None => None,
            Some(r) if r.len() == 6 => Some(std::array::from_fn(|p| [r[2 * p], r[2 * p + 1]])),
            Some(r) => return Err(JsError::new(&format!("{} ranges, not 6", r.len()))),
        };
        planned::Planning::new(config, files, plan.as_deref(), ranges)
            .map(Planning)
            .map_err(refused)
    }

    /// Surveys up to `depths` depths more, refusing an unphysical node in a set-up's words.
    /// Whether every depth is surveyed.
    pub fn survey(&mut self, files: &ModelFiles, depths: usize) -> Result<bool, JsError> {
        self.0.survey(files, depths).map_err(js)
    }

    /// vp, vs and ρ's least and largest, six numbers, once surveyed.
    pub fn ranges(&self) -> Option<Vec<f64>> {
        self.0.ranges().map(|r| r.concat())
    }

    /// The run planned, once surveyed, with the plan made if none was given; this planning
    /// is used up.
    pub fn finish(self, files: &ModelFiles) -> Result<Planned, JsError> {
        self.0.finish(files).map(Planned).map_err(js)
    }
}

#[wasm_bindgen]
impl Planned {
    /// The run `config` describes, its model files from `files`, or what setting it up would
    /// refuse in its words; one only a set-up can judge is refused in words that begin "the
    /// server decides: ". `plan` is [`plan`]'s JSON of the same text and files, if made.
    #[wasm_bindgen(constructor)]
    pub fn new(config: &str, files: &ModelFiles, plan: Option<String>) -> Result<Planned, JsError> {
        planned::Planned::new(config, files, plan.as_deref())
            .map(Planned)
            .map_err(refused)
    }

    /// The info a set-up would give (`Simulator.info`'s fields, but those only a set-up
    /// fills), as JSON.
    pub fn info(&self) -> String {
        self.0.info().to_string()
    }

    /// The plan it was made with, as JSON ([`plan`]'s).
    pub fn plan(&self) -> String {
        self.0.plan().to_string()
    }

    /// The model under `plane` (xy, xz or yz) through node `index`: its shade, then vp, vs
    /// and ρ, each the plane's nodes row by row from the top, as a run server's `/underlay`
    /// sends them; none for a plane of more than 4096 × 4096 nodes. `files` must be those it
    /// was planned from.
    pub fn underlay(
        &self,
        files: &ModelFiles,
        plane: &str,
        index: usize,
    ) -> Result<Option<Vec<f32>>, JsError> {
        let underlay = self.0.underlay(files, plane, index).map_err(js)?;
        Ok(underlay.map(|u| [u.shade, u.vp, u.vs, u.rho].concat()))
    }

    /// The traces of any component as an `.npy` file before the first step: zeros, as
    /// `Simulator.tracesNpy` gives them.
    #[wasm_bindgen(js_name = tracesNpy)]
    pub fn traces_npy(&self) -> Result<Vec<u8>, JsError> {
        self.0.traces_npy().map_err(js)
    }
}

/// What the run a plan describes would hold in the browser, as JSON like
/// [`Simulator::estimate_memory`]'s (the page's memory line): the plan's `memory.run` less the
/// copy a volume snapshot makes while it is written, which the page doesn't write, with the
/// [`LIMIT`] set-up holds it to. `plan` is [`plan`]'s JSON.
#[wasm_bindgen(js_name = browserMemory)]
pub fn browser_memory_of(plan: &str) -> Result<String, JsError> {
    browser_memory_json(plan).map_err(js)
}

/// [`browser_memory_of`]'s JSON, natively.
pub fn browser_memory_json(plan: &str) -> Result<String> {
    let plan: memory::Preview =
        serde_json::from_str(plan).context("the plan must be plan's JSON")?;
    Ok(with_limit(&plan.memory.run.without_transients()).to_string())
}

/// The machines a run can be planned for, as JSON `[Profile]` ([`settings::profiles`]): `{id,
/// name, kind, speed: [slowest, fastest] Mcell/s, order, cores, ram, gpu_memory, host_speed,
/// doubles, source}`.
#[wasm_bindgen]
pub fn profiles() -> String {
    serde_json::to_string(&settings::profiles()).expect("profiles serialise")
}

/// The machine of the run server that served the page as profiles, as JSON `[Measured]`
/// ([`settings::server_profiles`]: each a profile with `machine`, `runs`, `guess` and
/// `drivers` besides), from what `GET /api/info` answered (`info`, JSON), timed by the runs it
/// finished of the work planned (`work`: `run`, `gradient` or `inversion`).
#[wasm_bindgen(js_name = serverProfiles)]
pub fn server_profiles(info: &str, work: &str) -> Result<String, JsError> {
    let info: serde_json::Value = serde_json::from_str(info)
        .context("the server's answer must be JSON")
        .map_err(js)?;
    Ok(serde_json::to_string(&settings::server_profiles(&info, work)).expect("profiles serialise"))
}

/// The speed a run's file records, as JSON ([`settings::Imported`]: `{kind, device,
/// mcells_per_second, order, finished, threads, kernels, from}`), for the page to keep: `text`
/// is the file (`run.json`, `gradient.json` or `inversion.json`) and `name` its name. Throws,
/// saying why in words, for one that records no speed a run could have.
#[wasm_bindgen(js_name = importedSpeed)]
pub fn imported_speed(name: &str, text: &str) -> Result<String, JsError> {
    let imported = settings::imported_speed(name, text).map_err(js)?;
    Ok(serde_json::to_string(&imported).expect("a speed serialises"))
}

/// The profile an imported speed (`record`, JSON: what [`imported_speed`] gave) stands for,
/// as JSON ([`settings::imported_profile`]: a profile, `measured`, with `machine`, `runs`,
/// `guess`, `drivers` and `taken`, what was taken from what in words). Throws for a record
/// that is no run's speed.
#[wasm_bindgen(js_name = importedProfile)]
pub fn imported_profile(record: &str) -> Result<String, JsError> {
    let record: serde_json::Value = serde_json::from_str(record)
        .context("an imported speed must be JSON")
        .map_err(js)?;
    let measured = settings::imported_profile(&record).map_err(js)?;
    Ok(serde_json::to_string(&measured).expect("a profile serialises"))
}

/// How long a run takes, as JSON ([`settings::TimeEstimate`]: `{low, high, text, cell_updates,
/// equivalents, speed, profile, notes}`), from its `plan` (JSON, [`plan`]'s), the `mode` (JSON:
/// `"run"`, or `{kind, strategy, reconstruct}`) and the `profile`: an id from [`profiles`], or a
/// profile as JSON (the speed measured in this browser, say). `watched`: drawn as it steps on
/// the run server.
#[wasm_bindgen(js_name = estimateTime)]
pub fn estimate_time(
    plan: &str,
    mode: &str,
    profile: &str,
    watched: bool,
) -> Result<String, JsError> {
    estimate_time_json(plan, mode, profile, watched).map_err(js)
}

/// [`estimate_time`]'s JSON, natively.
pub fn estimate_time_json(plan: &str, mode: &str, profile: &str, watched: bool) -> Result<String> {
    let plan: memory::Preview =
        serde_json::from_str(plan).context("the plan must be plan's JSON")?;
    let mode: serde_json::Value = serde_json::from_str(mode).context("the mode must be JSON")?;
    let profile = if profile.trim_start().starts_with('{') {
        serde_json::from_str(profile).context("the profile must be a profile's JSON")?
    } else {
        settings::profile(profile)?
    };
    let t = settings::estimate_time(&plan, settings::Mode::from_json(&mode)?, &profile, watched)?;
    Ok(serde_json::to_string(&t)?)
}

/// What a way of running the planned run writes, as JSON ([`settings::Written`]: `{total,
/// runs, model}`), from its `plan` (JSON, [`plan`]'s) and the `mode` (JSON, as
/// [`estimate_time`] takes it).
#[wasm_bindgen]
pub fn written(plan: &str, mode: &str) -> Result<String, JsError> {
    written_json(plan, mode).map_err(js)
}

/// [`written`]'s JSON, natively.
pub fn written_json(plan: &str, mode: &str) -> Result<String> {
    let plan: memory::Preview =
        serde_json::from_str(plan).context("the plan must be plan's JSON")?;
    let mode: serde_json::Value = serde_json::from_str(mode).context("the mode must be JSON")?;
    let w = settings::written(&plan, settings::Mode::from_json(&mode)?);
    Ok(serde_json::to_string(&w)?)
}

/// A zip to take the run of `config` away ([`settings::bundle`]), as the pieces the page joins
/// ([`Bundle`]): under a directory named after `file`, the configuration as `file`, the model
/// files it names from `files` at their paths, `run.sh` (the steps for `input`, JSON: what
/// [`commands`] takes, its `mode`, `target` and flags, and `profile` for the README's time)
/// and `README.md` (how to run it, its plan, what it writes). Stored, not compressed. Throws,
/// naming it, for a model file missing.
#[wasm_bindgen]
pub fn bundle(
    file: &str,
    config: &str,
    files: &ModelFiles,
    input: &str,
) -> Result<Bundle, JsError> {
    bundle_of(file, config, &files.0, input).map_err(js)
}

/// [`bundle`], natively.
pub fn bundle_of(
    file: &str,
    config: &str,
    files: &[(String, Vec<u8>)],
    input: &str,
) -> Result<Bundle> {
    let input: serde_json::Value = serde_json::from_str(input).context("the input must be JSON")?;
    let mut bytes = Vec::new();
    let mut layout = Vec::new();
    for piece in settings::bundle_pieces(file, config, files, &input)? {
        match piece {
            settings::Piece::Bytes(b) => {
                layout
                    .push(serde_json::json!({ "from": bytes.len(), "to": bytes.len() + b.len() }));
                bytes.extend(b);
            }
            settings::Piece::File(name) => layout.push(serde_json::json!({ "file": name })),
        }
    }
    Ok(Bundle {
        bytes,
        layout: serde_json::Value::from(layout).to_string(),
    })
}

/// A bundle in pieces: the bytes written here, and `layout`, JSON `[{from, to} | {file}]`, the
/// zip's pieces in order: a stretch of those bytes, or the model file the page gave by that
/// name, which it puts in place itself (a Blob of its own arrays), so that the files are
/// copied into WebAssembly no more than the plan copied them, and the zip not at all.
#[wasm_bindgen]
pub struct Bundle {
    bytes: Vec<u8>,
    layout: String,
}

#[wasm_bindgen]
impl Bundle {
    /// The zip's pieces, JSON `[{from, to} | {file}]`.
    #[wasm_bindgen(getter)]
    pub fn layout(&self) -> String {
        self.layout.clone()
    }

    /// The bytes written here, handed over (once).
    #[wasm_bindgen(js_name = takeBytes)]
    pub fn take_bytes(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.bytes)
    }
}

/// How large a run of `config` is, as JSON ([`size`]).
#[wasm_bindgen(js_name = sizeOf)]
pub fn size_of(config: &str) -> Result<String, JsError> {
    size(config).map(|v| v.to_string()).map_err(js)
}

/// The colour map called `name`, or classic without one.
fn colour_map(name: Option<String>) -> Result<image::Map, JsError> {
    name.map_or(Ok(image::Map::Classic), |n| {
        image::Map::parse(&n).map_err(js)
    })
}

/// A section's values (`width` × `height`, row by row from the top) coloured for the screen
/// over `shade` as `Simulator.section` colours them, full colour at `clip`, in the colour map
/// `map`: for a page that can't colour them on its GPU.
#[wasm_bindgen(js_name = colourSection)]
pub fn colour_section(
    values: Vec<f32>,
    width: usize,
    height: usize,
    shade: &[f32],
    clip: f32,
    map: &str,
) -> Result<Frame, JsError> {
    let map = image::Map::parse(map).map_err(js)?;
    ensure_shape(values.len(), shade.len(), width, height).map_err(js)?;
    let slice = view::Slice {
        width,
        height,
        values,
    };
    Ok(Frame(view::colour_section(&slice, shade, clip, map)))
}

/// A model's section, `width` × `height` values of one parameter, coloured as an inversion's
/// pictures colour a model (viridis from `lo` to `hi`) and scaled up for the screen
/// ([`view::colour_model`]): the CPU's model view where WebGL2 isn't.
#[wasm_bindgen(js_name = colourModel)]
pub fn colour_model(
    values: Vec<f32>,
    width: usize,
    height: usize,
    lo: f32,
    hi: f32,
) -> Result<Frame, JsError> {
    ensure_shape(values.len(), values.len(), width, height).map_err(js)?;
    let slice = view::Slice {
        width,
        height,
        values,
    };
    Ok(Frame(view::colour_model(&slice, lo, hi)))
}

fn ensure_shape(values: usize, shade: usize, width: usize, height: usize) -> Result<()> {
    ensure!(
        width > 0 && height > 0 && values == width * height,
        "{values} values aren't {width} × {height}"
    );
    ensure!(shade == values, "{shade} shades for {values} values");
    Ok(())
}

/// The colour maps the pictures can be drawn in, as JSON `[{name, faster, zero, unrecorded}]`:
/// `classic` (blue, white, red: light pages), `dark` (its zero the dark page's panel colour)
/// and `grey`; whether faster rock shows `darker` or `lighter` under a section; the colour of
/// zero, and of a gather's samples not recorded yet, as `[r, g, b]`; and, for a key, the
/// colour of zero over the absorbing layers in the slowest rock (`layers`) and over the
/// fastest rock (`fastest`); and `underlay`, how much lighter (or, negative, darker) the
/// model makes a section's zero per unit of 1 - shade (`image::Map::over`), for a page that
/// colours sections itself.
#[wasm_bindgen(js_name = colourMaps)]
pub fn colour_maps() -> String {
    use vibe_rations::snapshot::{FASTER_DARKER, LAYER_SHADE};
    let maps: Vec<serde_json::Value> = image::Map::ALL
        .iter()
        .map(|m| {
            serde_json::json!({
                "name": m.name(),
                "faster": m.faster(),
                "zero": m.colour(0.0),
                "unrecorded": m.unrecorded(),
                "layers": m.over(0.0, LAYER_SHADE as f32),
                "fastest": m.over(0.0, (1.0 - FASTER_DARKER) as f32),
                "underlay": m.underlay(),
            })
        })
        .collect();
    serde_json::Value::from(maps).to_string()
}

/// The 256 colours of the map `name`, from -1 to +1, as RGBA bytes (1024): for drawing its
/// colour bar, or as a texture. `model` is a model's sequential scale (viridis, as an
/// inversion's pictures of models have it) from its least value (-1) to its largest (+1).
#[wasm_bindgen]
pub fn lut(name: &str) -> Result<Vec<u8>, JsError> {
    let colours = if name == "model" {
        image::sequential_lut()
    } else {
        image::Map::parse(name).map_err(js)?.lut()
    };
    Ok(colours
        .iter()
        .flat_map(|&[r, g, b]| [r, g, b, 255])
        .collect())
}

/// The ticks of a signed picture's colour bar from -`clip` to +`clip`, as JSON
/// `[{value, position, label, si}]` ([`vibe_rations::image::ticks`]): the ends, the half
/// points and zero, `position` from 0 (-clip) to 1 (+clip). `scale` is `sqrt` for wavefield
/// sections (the half points are ±clip/4) or `linear` for an inversion's pictures (±clip/2).
#[wasm_bindgen]
pub fn ticks(clip: f32, scale: &str) -> Result<String, JsError> {
    let scale = image::Scale::parse(scale).map_err(js)?;
    Ok(serde_json::to_string(&image::ticks(clip, scale)).expect("ticks serialise"))
}

/// `v` with three significant digits and an SI prefix, then a space for the unit to follow
/// ("−3.21 µ", "0 "), as the colour bar's ticks have it ([`vibe_rations::image::engineering`]):
/// the section's readout.
#[wasm_bindgen(js_name = withPrefix)]
pub fn with_prefix(v: f64) -> String {
    image::engineering(v).1
}

/// The start and the truth of a synthetic inversion, as JSON `{start, truth}`
/// ([`settings::synthetic`]).
#[wasm_bindgen]
pub fn synthetic(text: &str, truth: &str, observed: &str) -> Result<String, JsError> {
    let (start, truth) = settings::synthetic(text, truth, observed).map_err(js)?;
    Ok(serde_json::json!({ "start": start, "truth": truth }).to_string())
}

/// What WebAssembly can address: 4 GiB.
pub const BROWSER_LIMIT: u64 = 4 << 30;
/// Room in it for the program and the pictures: a volume of |v| among them, which holds
/// 5 bytes a block at most while it is made (`view::VOLUME_BLOCKS`), whatever the grid.
const MARGIN: u64 = 128 << 20;
/// The most a run or an inversion may need in the browser: set-up refuses more before
/// allocating anything, and the page's memory line measures against it, so the two agree.
pub const LIMIT: u64 = BROWSER_LIMIT - MARGIN;

/// An estimate as the page takes it: `memory::Memory`'s JSON with the `limit` it is held to.
fn with_limit(m: &Memory) -> serde_json::Value {
    let mut value = serde_json::to_value(m).expect("Memory serialises");
    value["limit"] = serde_json::json!(LIMIT);
    value
}

/// Refuses what needs `m`, if that is more than [`LIMIT`]: `what` needs it, and `instead`
/// has room for it.
fn fits(m: &Memory, what: &str, instead: &str) -> Result<()> {
    let [need, limit] = memory::human_pair(m.peak, LIMIT);
    ensure!(
        m.peak <= LIMIT,
        "{what} needs {need} of memory, and a browser can give it at most {limit} (the {} \
         WebAssembly can address, less room for the program); use a smaller grid, or {instead}",
        memory::human(BROWSER_LIMIT)
    );
    Ok(())
}

/// Below this many nodes a run steps faster on one of the browser's threads than shared out
/// (decision D13). Measured in headless Chromium on 4 cores (`docs/notes/page.md`, "Threads by
/// the run's size"): a step is shared out a band at a time, and a band's hand-over between
/// WebAssembly's threads costs as much as tens of thousands of nodes' updates, so the 2D
/// examples, 7–35 thousand nodes, ran 3 to 10 times slower on 4 threads than on one, and 3D
/// grids of 30–50 thousand nodes no faster; from 77 thousand (2D) and 150 thousand (3D) up,
/// threads won.
pub const ONE_THREAD_BELOW: usize = 1 << 16;

/// The fewest nodes worth a thread of their own, so that a machine with many cores doesn't
/// spread a run just over [`ONE_THREAD_BELOW`] so thin that the hand-overs cost more again.
pub const NODES_PER_THREAD: usize = 1 << 14;

/// The threads to run `config` on in a browser with `cores`: one for a run under
/// [`ONE_THREAD_BELOW`] nodes, else as many as its step has tasks for
/// ([`solver::tasks`](vibe_rations::solver::tasks)), one per [`NODES_PER_THREAD`] at most,
/// and no more than `cores`.
pub fn threads(config: &str, cores: usize) -> Result<usize> {
    let grid = Config::from_toml(config)?.grid.grid()?;
    let nodes: usize = grid.n.iter().product();
    if nodes < ONE_THREAD_BELOW {
        return Ok(1);
    }
    Ok(cores
        .min(vibe_rations::solver::tasks(&grid))
        .min(nodes / NODES_PER_THREAD)
        .max(1))
}

/// The model files `config` names, in the order vp, vs, rho, each once.
pub fn model_files(config: &str) -> Vec<String> {
    let Ok(cfg) = Config::from_toml(config) else {
        return vec![];
    };
    let mut names = Vec::new();
    for f in cfg.model.file_paths() {
        let name = f.to_string_lossy().into_owned();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// The memory a configuration would need in the browser, part by part, without setting it
/// up; `files` holds its model files by name.
pub fn estimate(config: &str, files: &[(String, Vec<u8>)]) -> Result<Memory> {
    browser_memory(&Config::from_toml(config)?, files)
}

/// What a run of `cfg` holds in the browser: what it holds anywhere, less the copy a volume
/// snapshot makes while it is written, since the page writes no snapshots (it steps with
/// `View::advance(steps, None)`).
fn browser_memory(cfg: &Config, files: &[(String, Vec<u8>)]) -> Result<Memory> {
    Ok(memory::estimate_with(cfg, Files::Memory(files))?.without_transients())
}

/// A configuration for an inversion in the browser. Its models come from layers and spheres:
/// `InversionView` reads model files from a directory, which a browser hasn't got.
fn inversion_config(config: &str) -> Result<Config> {
    let cfg = Config::from_toml(config)?;
    ensure!(
        cfg.model.files.is_none(),
        "the browser's inversions can't read model files; use [[model.layer]]s and \
         [[model.sphere]]s, or the run server"
    );
    Ok(cfg)
}

/// The memory an inversion of synthetic data from the start `config` would need in the
/// browser.
pub fn estimate_inversion(config: &str) -> Result<Memory> {
    let cfg = inversion_config(config)?;
    memory::estimate_synthetic_inversion(&cfg, Path::new("."))
}

/// How large a run of `config` is, for the page's list of examples, as JSON `{points, nodes,
/// memory}`: `memory` is what it would need in the browser, as the memory line says ([`estimate`]),
/// or null when that depends on model files (their speeds set the time step, and so the
/// traces' length), which the list doesn't fetch.
pub fn size(config: &str) -> Result<serde_json::Value> {
    let cfg = Config::from_toml(config)?;
    let points = cfg.grid.points;
    let memory = if cfg.model.files.is_some() {
        None
    } else {
        Some(browser_memory(&cfg, &[])?.peak)
    };
    Ok(serde_json::json!({
        "points": points,
        "nodes": points.iter().product::<usize>(),
        "memory": memory,
    }))
}

/// Sets up an inversion of synthetic data for the browser, if it fits.
pub fn setup_inversion(start: &str, truth: &str) -> Result<InversionView> {
    let cfg = inversion_config(start)?;
    let truth = inversion_config(truth).context("in the true model")?;
    let m = memory::estimate_synthetic_inversion(&cfg, Path::new("."))?;
    fits(&m, "this inversion", "the run server")?;
    InversionView::new(&cfg, &truth, Path::new("."))
}

/// Sets a run up for the browser, its model files from `files`, if it fits ([`LIMIT`]).
pub fn setup(config: &str, files: &[(String, Vec<u8>)]) -> Result<View> {
    let cfg = Config::from_toml(config)?;
    let m = browser_memory(&cfg, files)?;
    fits(&m, "this run", "the command-line program")?;
    let mut sim = Simulation::with_files(&cfg, Files::Memory(files))?;
    // What it holds here, as the memory line said, for the page's info.
    sim.info.memory_bytes = m.peak as usize;
    sim.info.memory = m;
    Ok(View::new(sim))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = r#"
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

    /// The model view's colours: the shader's lookup in `lut("model")` (the entry nearest
    /// (v - lo) / (hi - lo) of 255) is within a unit of rounding of what an inversion's
    /// picture gives each value, which `colourModel` draws on the CPU.
    #[test]
    fn the_models_lookup_is_the_inversions_viridis() {
        let table = lut("model").ok().unwrap();
        assert_eq!(table.len(), 1024);
        let (lo, hi) = (1500.0f32, 4500.0f32);
        let values: Vec<f32> = (0..=600)
            .map(|i| lo + (hi - lo) * i as f32 / 600.0)
            .collect();
        let mut frame = colour_model(values.clone(), values.len(), 1, lo, hi)
            .ok()
            .unwrap();
        // One row of nodes stays one pixel high and is scaled up along its length only.
        assert_eq!((frame.width(), frame.height()), (values.len(), 1));
        let rgba = frame.take_rgba();
        for (n, v) in values.iter().enumerate() {
            let i = (((v - lo) / (hi - lo)) * 255.0).round() as usize;
            for c in 0..3 {
                let (a, b) = (table[4 * i + c] as i32, rgba[4 * n + c] as i32);
                assert!((a - b).abs() <= 2, "{v}: channel {c} {a} against {b}");
            }
        }
    }

    /// What the page colours itself (a section's values over its model's shade) is what the
    /// solver would have drawn, and the traces are the run's.
    #[test]
    fn the_page_colours_what_the_solver_would() {
        let mut sim = Simulator(setup(CONFIG, &[]).unwrap());
        sim.advance(12).ok().unwrap();
        for (field, plane, index, map) in [("vz", "xz", 10, "dark"), ("p", "xy", 3, "classic")] {
            let mut picture = sim
                .section(field, plane, index, 2.0, Some(map.into()))
                .ok()
                .unwrap();
            let mut values = sim.section_values(field, plane, index).ok().unwrap();
            let underlay = sim.underlay(plane, index).ok().unwrap();
            let (w, h, clip) = (values.width(), values.height(), values.clip());
            assert_eq!((underlay.width(), underlay.height()), (w, h));
            assert_eq!(underlay.vp(), vec![2000.0; w * h]);
            assert_eq!(underlay.vs(), vec![1000.0; w * h]);
            assert_eq!(underlay.rho(), vec![2000.0; w * h]);
            let shade = underlay.shade();
            let mut coloured = colour_section(values.take_values(), w, h, &shade, clip / 2.0, map)
                .ok()
                .unwrap();
            assert!(values.take_values().is_empty(), "taken");
            assert_eq!(coloured.take_rgba(), picture.take_rgba(), "{field} {plane}");
        }
        let mut traces = sim.traces("vz").ok().unwrap();
        let (receivers, samples, recorded) =
            (traces.receivers(), traces.samples(), traces.recorded());
        assert_eq!(receivers, 5);
        assert!(
            recorded > 0 && recorded < samples,
            "{recorded} of {samples}"
        );
        let values = traces.take_values();
        assert_eq!(
            values, sim.0.sim.receivers.traces[1],
            "vz is the second recorded"
        );
        assert!(sim.peak() > 0.0);
        assert!(ensure_shape(6, 6, 2, 3).is_ok());
        assert!(ensure_shape(6, 6, 3, 3).is_err());
        assert!(ensure_shape(6, 5, 2, 3).is_err());
        assert!(ensure_shape(0, 0, 0, 3).is_err());
    }

    #[test]
    fn sets_up_and_steps() {
        let mut v = setup(CONFIG, &[]).unwrap();
        assert_eq!(v.advance(5, None).unwrap(), 5);
    }

    #[test]
    fn small_runs_take_one_thread_and_larger_ones_as_many_as_they_have_tasks_for() {
        let sized =
            |points: &str| CONFIG.replace("points = [24, 20, 16]", &format!("points = [{points}]"));
        // The 2D examples, and 3D grids up to tiny.toml's.
        for points in ["101, 1, 67", "241, 1, 141", "41, 41, 31", "36, 32, 26"] {
            assert_eq!(threads(&sized(points), 10).unwrap(), 1, "{points}");
        }
        // explosion.toml: 26 bands; tiny.toml's grid made 61 × 61 × 41: 16 bands, 9 threads'
        // worth of nodes; a 2D grid of 1921 × 641: 41 blocks of 16 rows.
        assert_eq!(threads(&sized("101, 101, 67"), 4).unwrap(), 4);
        assert_eq!(threads(&sized("101, 101, 67"), 64).unwrap(), 26);
        assert_eq!(threads(&sized("61, 61, 41"), 64).unwrap(), 9);
        assert_eq!(threads(&sized("1921, 1, 641"), 10).unwrap(), 10);
        assert_eq!(threads(&sized("1921, 1, 641"), 64).unwrap(), 41);
        // A 2D grid 8 rows deep is one block; one core, one thread.
        assert_eq!(threads(&sized("65536, 1, 8"), 10).unwrap(), 1);
        assert_eq!(threads(&sized("101, 101, 67"), 1).unwrap(), 1);
        assert!(threads("points = oops", 4).is_err());
    }

    #[test]
    fn estimates_memory_and_refuses_runs_too_large_for_the_browser() {
        let m = estimate(CONFIG, &[]).unwrap();
        assert_eq!(m, setup(CONFIG, &[]).unwrap().sim.info.memory);
        let e = format!("{:#}", setup(&grown(CONFIG), &[]).err().unwrap());
        assert!(e.contains("at most 3.88 GiB"), "{e}");
        assert!(estimate(&grown(CONFIG), &[]).unwrap().peak > BROWSER_LIMIT);
    }

    /// The plan is the command line's (`plan --json`), for a run far too large for the browser
    /// too, and takes the model files the page holds, naming one it lacks.
    #[test]
    fn a_plans_browser_memory_is_the_memory_lines() {
        // With a volume snapshot, whose copy while it is written the browser never makes.
        let volume = format!(
            "{CONFIG}\n[[snapshot]]\nfield = \"vz\"\nplane = \"volume\"\ninterval = 0.01\n"
        );
        for text in [CONFIG, volume.as_str()] {
            let shown: serde_json::Value =
                serde_json::from_str(&browser_memory_json(&plan_json(text, &[]).unwrap()).unwrap())
                    .unwrap();
            assert_eq!(shown, with_limit(&estimate(text, &[]).unwrap()));
        }
        let planned: memory::Preview =
            serde_json::from_str(&plan_json(&volume, &[]).unwrap()).unwrap();
        assert!(planned.memory.run.peak > estimate(&volume, &[]).unwrap().peak);
        assert!(browser_memory_json("{}").is_err());
    }

    #[test]
    fn plans_what_it_would_not_set_up() {
        let planned: memory::Preview =
            serde_json::from_str(&plan_json(CONFIG, &[]).unwrap()).unwrap();
        let cfg = Config::from_toml(CONFIG).unwrap();
        assert_eq!(
            planned,
            memory::preview(&cfg, Files::Dir(Path::new("."))).unwrap()
        );
        assert_eq!(planned.memory.run, estimate(CONFIG, &[]).unwrap());
        let big: memory::Preview =
            serde_json::from_str(&plan_json(&grown(CONFIG), &[]).unwrap()).unwrap();
        assert!(big.memory.run.peak > BROWSER_LIMIT);
        assert!(setup(&grown(CONFIG), &[]).is_err());
        // A section of vp and vs in files, (nz, nx), its speeds the plan's extremes.
        let section = |v: f32| {
            let values: Vec<f32> = (0..16 * 24).map(|i| v + (i % 7) as f32).collect();
            vibe_rations::npy::to_bytes(&[16, 24], &values).unwrap()
        };
        let text = CONFIG.replace(
            "[[model.layer]]\n        top = 0.0\n        vp = 2000.0\n        vs = 1000.0\n        \
             rho = 2000.0",
            "[model.files]\nvp = \"m/vp.npy\"\nvs = \"m/vs.npy\"\nrho = \"m/rho.npy\"",
        );
        assert_ne!(text, CONFIG);
        let files = vec![
            ("m/vp.npy".to_string(), section(2400.0)),
            ("m/vs.npy".to_string(), section(1200.0)),
            ("m/rho.npy".to_string(), section(2000.0)),
        ];
        let p: memory::Preview = serde_json::from_str(&plan_json(&text, &files).unwrap()).unwrap();
        assert_eq!((p.vp_max, p.slowest_wave), (2406.0, 1200.0));
        assert_eq!(p.steps, setup(&text, &files).unwrap().sim.steps);
        let e = format!("{:#}", plan_json(&text, &files[1..]).unwrap_err());
        assert!(e.contains("m/vp.npy wasn't given"), "{e}");
    }

    /// The test configuration on a grid far too large for a browser.
    fn grown(text: &str) -> String {
        let start = text.find("points = [").unwrap();
        let end = start + text[start..].find(']').unwrap() + 1;
        format!("{}points = [800, 800, 800]{}", &text[..start], &text[end..])
    }

    /// The page's inversion: the settings module's pair of configurations, stepped to the end;
    /// one too large for the browser is refused before anything is allocated.
    #[test]
    fn inverts_synthetic_data_and_refuses_inversions_too_large() {
        let with = settings::edit(
            CONFIG,
            &serde_json::json!([
                { "path": "inversion.observed", "value": "observed" },
                { "path": "inversion.iterations", "value": 1 },
                { "path": "inversion.parameters", "value": ["vs"] },
                { "path": "scheme.coefficients", "value": "taylor" },
            ]),
        )
        .unwrap();
        let truth = settings::default_truth(&with).unwrap();
        let (start, truth) = settings::synthetic(&with, &truth, "observed").unwrap();
        let m = estimate_inversion(&start).unwrap();
        assert!(m.peak > estimate(&start, &[]).unwrap().peak);
        let mut inv = setup_inversion(&start, &truth).unwrap();
        while inv.advance().unwrap() {}
        let s = inv.status();
        assert_eq!(s["stage"], "done");
        assert!(s["misfit"].as_f64().unwrap() < s["starting_misfit"].as_f64().unwrap());
        let f = inv
            .pictures
            .section("vs", "update", "xz", 10, 1.0, image::Map::Dark)
            .unwrap();
        assert_eq!(f.rgba.len(), f.width * f.height * 4);
        let e = format!(
            "{:#}",
            setup_inversion(&grown(&start), &grown(&truth))
                .err()
                .unwrap()
        );
        assert!(e.contains("at most 3.88 GiB"), "{e}");
    }

    /// A volume of |v| is a byte a block, as many as the grid allows up to the most a
    /// volume may have, taken once; making one holds at most 5 bytes a block, a small share
    /// of the room set-up leaves for pictures.
    #[test]
    fn a_volume_is_a_byte_a_block_and_fits_in_the_margin() {
        assert!(5 * view::VOLUME_BLOCKS as u64 <= MARGIN / 10);
        let mut sim = Simulator(setup(CONFIG, &[]).unwrap());
        sim.advance(12).ok().unwrap();
        let mut v = sim.volume(view::VOLUME_BLOCKS).ok().unwrap();
        assert_eq!(
            (v.width(), v.height(), v.depth(), v.stride()),
            (24, 20, 16, 1)
        );
        assert!(v.max() > 0.0 && v.clip() > 0.0 && v.clip() <= v.max());
        assert_eq!(v.take_values().len(), 24 * 20 * 16);
        assert!(v.take_values().is_empty(), "taken");
        let v = sim.volume(100).ok().unwrap();
        assert_eq!((v.width(), v.height(), v.depth(), v.stride()), (5, 4, 4, 5));
    }

    /// The memory line's limit is where set-up refuses: a run between it and the 4 GiB
    /// WebAssembly can address used to show as fitting ("3.88 GiB of the browser's 4.00 GiB")
    /// and then be refused.
    #[test]
    fn the_estimates_limit_is_where_set_up_refuses() {
        let limit = with_limit(&estimate(CONFIG, &[]).unwrap())["limit"]
            .as_u64()
            .unwrap();
        assert_eq!(limit, LIMIT);
        let inversion = settings::edit(
            CONFIG,
            &serde_json::json!([{ "path": "inversion.observed", "value": "observed" }]),
        )
        .unwrap();
        let m = estimate_inversion(&inversion).unwrap();
        assert_eq!(with_limit(&m)["limit"], limit);
        // At the limit set-up goes ahead, a byte over it refuses.
        let at = |peak: u64| Memory {
            peak,
            ..Memory::default()
        };
        assert!(fits(&at(limit), "this run", "elsewhere").is_ok());
        assert!(fits(&at(limit + 1), "this run", "elsewhere").is_err());
        // A real run between the limit and WebAssembly's 4 GiB: the line shows it over (red),
        // and set-up refuses it, before allocating anything.
        let sized = |nz: usize| CONFIG.replace("[24, 20, 16]", &format!("[400, 400, {nz}]"));
        let between = (40..400)
            .map(sized)
            .find(|text| {
                let peak = estimate(text, &[]).unwrap().peak;
                peak > limit && peak <= BROWSER_LIMIT
            })
            .expect("a grid between the limit and 4 GiB");
        let shown = with_limit(&estimate(&between, &[]).unwrap());
        assert!(shown["peak"].as_u64() > shown["limit"].as_u64());
        // The first such grid is 3.1 MiB over: the need and the limit, both "3.88 GiB" to two
        // decimals, read differently.
        assert_eq!(between, sized(303));
        let e = format!("{:#}", setup(&between, &[]).err().unwrap());
        assert!(
            e.contains("needs 3971.1 MiB of memory") && e.contains("at most 3968.0 MiB"),
            "{e}"
        );
    }

    /// The page writes no snapshots, so a volume snapshot's copy, made while one is written,
    /// costs the browser nothing: not in the estimate, the refusal or the run's info.
    #[test]
    fn a_volume_snapshot_costs_the_browser_nothing() {
        let volume = format!(
            "{CONFIG}\n[[snapshot]]\nfield = \"vz\"\nplane = \"volume\"\ninterval = 0.01\n\
             formats = [\"npy\"]"
        );
        let cfg = Config::from_toml(&volume).unwrap();
        let anywhere = memory::estimate(&cfg, Path::new(".")).unwrap();
        assert!(
            anywhere.peak > anywhere.resident,
            "a transient copy elsewhere"
        );
        let here = estimate(&volume, &[]).unwrap();
        assert_eq!(here, estimate(CONFIG, &[]).unwrap());
        assert_eq!(
            (here.peak, here.resident),
            (anywhere.resident, anywhere.resident)
        );
        assert!(here.parts.iter().all(|p| !p.transient));
        let v = setup(&volume, &[]).unwrap();
        assert_eq!(v.sim.info.memory, here);
        assert_eq!(v.sim.info.memory_bytes as u64, here.peak);
    }

    /// A count of nodes from JavaScript is a whole number in range, not wrapped round.
    #[test]
    fn counts_nodes_from_javascript() {
        assert_eq!(nodes(39.0).unwrap(), 39);
        for bad in [-1.0, 0.0, 2.5, f64::NAN, f64::INFINITY, 4294967295.0] {
            let e = nodes(bad).unwrap_err().to_string();
            assert!(e.contains("whole number"), "{bad}: {e}");
        }
    }

    /// A run's size: its grid, and its memory unless its model is in files, which the size
    /// waits for.
    #[test]
    fn sizes_a_run_without_its_model_files() {
        let s = size(CONFIG).unwrap();
        assert_eq!(s["points"], serde_json::json!([24, 20, 16]));
        assert_eq!(s["nodes"], 24 * 20 * 16);
        assert_eq!(s["memory"], estimate(CONFIG, &[]).unwrap().peak);
        // With its model in files, the memory waits for them; the grid doesn't.
        let layer =
            &CONFIG[CONFIG.find("[[model.layer]]").unwrap()..CONFIG.find("[[source]]").unwrap()];
        let files = CONFIG.replace(
            layer,
            "[model.files]\nvp = \"vp.npy\"\nvs = \"vs.npy\"\nrho = \"rho.npy\"\n",
        );
        let s = size(&files).unwrap();
        assert_eq!(s["nodes"], 24 * 20 * 16);
        assert!(s["memory"].is_null(), "{s}");
        assert!(size("[grid]").is_err());
    }

    /// Every example fits in the browser, the page's run and, for one with `[inversion]`, the
    /// FWI tab's inversion of it. One whose model files aren't there (Marmousi2's, before
    /// `just marmousi2`) is left out, as `build.sh` leaves it out of the page.
    #[test]
    fn every_example_fits_the_browser() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples");
        let mut checked = Vec::new();
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "toml") {
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(&path).unwrap();
            let files: Option<Vec<(String, Vec<u8>)>> = model_files(&text)
                .into_iter()
                .map(|f| std::fs::read(dir.join(&f)).ok().map(|bytes| (f, bytes)))
                .collect();
            let Some(files) = files else {
                eprintln!("leaving out {name}: its model files aren't there");
                continue;
            };
            let m = estimate(&text, &files).unwrap();
            assert!(m.peak <= LIMIT, "{name} needs {}", memory::human(m.peak));
            // The list of examples says the same, where it can without the files.
            let listed = size(&text).unwrap()["memory"].as_u64();
            assert!(listed.is_none_or(|b| b == m.peak), "{name}: {listed:?}");
            if Config::from_toml(&text).unwrap().inversion.is_some() {
                let truth = settings::default_truth(&text).unwrap();
                let (start, _) = settings::synthetic(&text, &truth, "observed").unwrap();
                let m = estimate_inversion(&start).unwrap();
                let human = memory::human(m.peak);
                assert!(m.peak <= LIMIT, "{name}'s inversion needs {human}");
            }
            checked.push(name);
        }
        for always in [
            "explosion.toml",
            "explosion-2d.toml",
            "layered.toml",
            "layered-2d.toml",
            "sphere-inversion.toml",
        ] {
            assert!(checked.iter().any(|c| c == always), "{always}: {checked:?}");
        }
    }

    #[test]
    fn runs_model_files_it_is_given() {
        let text = CONFIG.replace(
            "[[model.layer]]\n        top = 0.0\n        vp = 2000.0\n        vs = 1000.0\n        rho = 2000.0",
            "[model.files]\nvp = \"m/vp.npy\"\nvs = \"m/vs.npy\"\nrho = \"m/rho.npy\"",
        );
        assert_eq!(model_files(&text), ["m/vp.npy", "m/vs.npy", "m/rho.npy"]);
        assert!(model_files(CONFIG).is_empty() && model_files("not toml").is_empty());
        // Sections, (nz, nx), the same as the layer at every y.
        let section = |v: f32| vibe_rations::npy::to_bytes(&[16, 24], &[v; 16 * 24]).unwrap();
        let files = vec![
            ("m/vp.npy".to_string(), section(2000.0)),
            ("m/vs.npy".to_string(), section(1000.0)),
            ("m/rho.npy".to_string(), section(2000.0)),
        ];
        let (mut from_files, mut layered) =
            (setup(&text, &files).unwrap(), setup(CONFIG, &[]).unwrap());
        assert_eq!(estimate(&text, &files).unwrap(), from_files.sim.info.memory);
        from_files.advance(5, None).unwrap();
        layered.advance(5, None).unwrap();
        assert_eq!(
            from_files.traces_npy("vz").unwrap(),
            layered.traces_npy("vz").unwrap()
        );
        let e = format!("{:#}", setup(&text, &files[..2]).err().unwrap());
        assert!(e.contains("m/rho.npy wasn't given"), "{e}");
    }

    /// The page joins a bundle from its layout and its own files: the zip `settings::bundle`
    /// writes, though the bytes written here hold none of the model files.
    #[test]
    fn a_bundle_is_joined_by_the_page_from_its_layout_and_files() {
        let text = CONFIG.replace(
            "[[model.layer]]\n        top = 0.0\n        vp = 2000.0\n        vs = 1000.0\n        rho = 2000.0",
            "[model.files]\nvp = \"m/vp.npy\"\nvs = \"m/vs.npy\"\nrho = \"m/rho.npy\"",
        );
        let section = |v: f32| vibe_rations::npy::to_bytes(&[16, 24], &[v; 16 * 24]).unwrap();
        let files = vec![
            ("m/vp.npy".to_string(), section(2000.0)),
            ("m/vs.npy".to_string(), section(1000.0)),
            ("m/rho.npy".to_string(), section(2000.0)),
        ];
        let input = r#"{"mode": "run", "target": "here"}"#;
        let mut made = bundle_of("a.toml", &text, &files, input).unwrap();
        let bytes = made.take_bytes();
        let layout: Vec<serde_json::Value> = serde_json::from_str(&made.layout()).unwrap();
        let mut zip: Vec<u8> = Vec::new();
        for piece in &layout {
            match piece["file"].as_str() {
                Some(name) => zip.extend(&files.iter().find(|(n, _)| n == name).unwrap().1),
                None => {
                    let (from, to) = (
                        piece["from"].as_u64().unwrap(),
                        piece["to"].as_u64().unwrap(),
                    );
                    zip.extend(&bytes[from as usize..to as usize]);
                }
            }
        }
        let input: serde_json::Value = serde_json::from_str(input).unwrap();
        assert_eq!(
            zip,
            settings::bundle("a.toml", &text, &files, &input).unwrap()
        );
        assert_eq!(layout.iter().filter(|p| p["file"].is_string()).count(), 3);
        assert!(bytes.len() < 8192, "{} bytes", bytes.len());
        assert!(made.take_bytes().is_empty(), "handed over once");
    }

    /// The page's time estimates: by a profile's id or its own profile, from the plan's JSON.
    #[test]
    fn estimates_time_from_the_plan_the_page_holds() {
        let plan = plan_json(CONFIG, &[]).unwrap();
        let read = |mode: &str, profile: &str| -> serde_json::Value {
            serde_json::from_str(&estimate_time_json(&plan, mode, profile, false).unwrap()).unwrap()
        };
        let t = read("\"run\"", "workstation");
        assert_eq!(t["profile"], "workstation");
        assert!(t["low"].as_f64().unwrap() <= t["high"].as_f64().unwrap());
        assert!(t["text"].as_str().unwrap().ends_with(" s"), "{t}");
        let own = r#"{"id": "here", "name": "This browser", "kind": "browser", "speed": [10, 20], "order": 8}"#;
        let mine = read(r#"{"kind": "gradient", "strategy": "reconstruct"}"#, own);
        assert_eq!(mine["profile"], "here");
        assert_eq!(mine["speed"], serde_json::json!([10.0, 20.0]));
        assert!(estimate_time_json(&plan, "\"run\"", "nowhere", false).is_err());
        assert!(estimate_time_json(&plan, "\"invert\"", "gpu", false).is_err());
        assert!(estimate_time_json("{}", "\"run\"", "gpu", false).is_err());
        let all: Vec<settings::Profile> = serde_json::from_str(&profiles()).unwrap();
        assert_eq!(all, settings::profiles());
    }
}
