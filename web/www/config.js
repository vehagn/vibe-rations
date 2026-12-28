// The configuration's text, read and edited on the page's own thread by the single-threaded
// WebAssembly build (web/src/settings/), whichever solver runs it: the form, the commands
// and the inversion's pair of configurations all go through here.

import init, * as first from "./pkg/vibe_rations_web.js";

/// The page's WebAssembly: the first instance, or a fresh one after a trap (`guarded`).
let wasm = first;
let instances = 0;

export const ready = init();

/// Calls `call` into the page's WebAssembly and gives its result. A trap (a
/// `WebAssembly.RuntimeError`: a panic, or its 4 GiB of memory run out) leaves the instance
/// unsound, its objects borrowed for good: it is said in words, the model files it held are let
/// go unfreed, and a fresh instance takes its place for the calls after.
function guarded(call) {
  try {
    return call();
  } catch (e) {
    if (!(e instanceof WebAssembly.RuntimeError)) throw e;
    let why = "";
    try {
      why = wasm.lastPanic();
    } catch {}
    kept = null;
    renew();
    throw new Error(
      `too large for the page's WebAssembly (${why || "out of the 4 GiB it can address"}); it has been started afresh`,
      { cause: e },
    );
  }
}

/// A fresh instance of the page's WebAssembly (its module imported again, with its own
/// memory), for the calls after a trap; until it is ready they go to the old one.
async function renew() {
  try {
    const fresh = await import(`./pkg/vibe_rations_web.js?instance=${++instances}`);
    await fresh.default();
    wasm = fresh;
  } catch (e) {
    console.error("the page's WebAssembly could not be started afresh", e);
  }
}

/// The model files last handed to WebAssembly, kept there while plans (and bundles) are given
/// the same ones, the same bytes by the same names: an edit plans without copying them in
/// again, and a bundle copies none. Others take their place, freed.
let kept = null;

function held(files) {
  const pairs = [...files];
  if (kept?.wasm === wasm && samePairs(kept.pairs, pairs)) return kept.files;
  if (kept?.wasm === wasm) kept.files.free();
  kept = null;
  const given = new wasm.ModelFiles();
  for (const [name, bytes] of pairs) given.add(name, bytes);
  kept = { wasm, pairs, files: given };
  return given;
}

/// Whether two lists of [name, bytes] pairs are the same files: the same bytes by the same names.
const samePairs = (a, b) => a.length === b.length && a.every(([n, bytes], i) => n === b[i][0] && bytes === b[i][1]);

/// What a configuration sets, defaults filled in; throws if it doesn't parse. Its `snapshots`
/// are [{field, plane, at, index, interval, formats, clip}]: `index` is the node along the
/// plane's normal a run takes for `at` (null for a volume or a plane off the grid).
export const readSettings = (text) => JSON.parse(wasm.readSettings(text));

/// Why a configuration can't be read, and where (settings/form.rs's config_error): {message, line,
/// column, from, to}, the place as a line and column in characters from 1 and, for a
/// textarea's selection, as offsets in UTF-16 code units; {message} alone for an error at no
/// one place; null when it reads, or when there is no text, which has its own words where it
/// is said. A failure of the reading itself is the reason, in its own words, so that what
/// follows the text (the form, the plan) still runs after it.
export function configError(text) {
  if (!text.trim()) return null;
  try {
    const error = wasm.configError(text);
    return error == null ? null : JSON.parse(error);
  } catch (e) {
    return { message: String(e.message ?? e) };
  }
}

/// An error from configError in words, its place first: "Line 12, column 5: …".
export const placed = (error) => (error.line ? `Line ${error.line}, column ${error.column}: ${error.message}` : error.message);

/// The configuration with `edits` ([{path, value}] or [{path, copy}]) applied, comments kept.
export const editConfig = (text, edits) => wasm.editConfig(text, JSON.stringify(edits));

/// The steps that run a configuration without the page, [{group, what, command, warning?,
/// script}] in order: `group` is "prepare", "plan", "run", "follow" or "fetch"; `script` says
/// whether it belongs in a script of them (run.sh: not watching by hand, nor a tunnel that
/// waits for Ctrl-C); `command` is for bash or zsh. `input`: {file, mode ("run", "shots",
/// {kind: "gradient", strategy, observed, balance} or {kind: "invert", reconstruct, observed,
/// cpu (the CPU takes shots beside the GPU, --cpu)}), target ("here", "mac", "devcontainer",
/// "server", "ssh", or {kind, host, port, gpu ("auto", "cuda", "opencl" or "none"; true is
/// "auto"), gpu_memory, ram, cores, dir}), threads, out, quiet, keep_awake, run (a run already
/// on the server, to follow and fetch), files (modelFiles(text), to copy over SSH), truth (a
/// synthetic inversion's true model, whose traces it observes), plan (plan()'s, to warn of more
/// memory than the target's ram or gpu_memory)}. A GPU steps forward runs, gradients that replay
/// checkpoints and inversions (--gpu, --gpu=cuda, --gpu=opencl); a run step's warning says
/// where it can't (a Mac's GPU takes forward runs only, the dev container has none). --gpu,
/// --shots, gradients and inversions go to a server over SSH, in tmux; a server's --threads
/// goes on the line that starts it.
export const commands = (input) => JSON.parse(wasm.commands(JSON.stringify(input)));

/// The steps commands(input) gives, as a script for bash to paste where the configuration is:
/// those that belong in one, each after what it does, the others as comments, under `set -euo
/// pipefail` (a bundle's run.sh holds the same).
export const script = (input) => wasm.script(JSON.stringify(input));

/// The configuration's model with a faster sphere added, as TOML: a true model to start from.
export const defaultTruth = (text) => wasm.defaultTruth(text);

/// The [model] of a configuration alone, as TOML.
export const modelOf = (text) => wasm.modelOf(text);

/// The configuration without its [inversion], as TOML: equal for two configurations that differ
/// in their inversion alone. Throws if it isn't valid TOML.
export const forwardPart = (text) => wasm.forwardPart(text);

/// The configuration `text` with the [inversion] of `from` in place of its own (none if `from`
/// has none): the run of one with the inversion of the other. Throws if either isn't valid TOML.
export const withInversionOf = (text, from) => wasm.withInversionOf(text, from);

/// The configuration as a 2D run in the x–z plane, comments kept: one node along y, every y
/// position at 0, every snapshot of a plane on the x–z plane through it, and the
/// time-dispersion transform off (a 2D trace's tail never ends). The same text if it is 2D
/// already; throws if it isn't a valid configuration.
export const to2d = (text) => wasm.to2d(text);

/// The 2D configuration as a 3D run `ny` nodes across y, or as many more as leave room between
/// the absorbing layers, comments kept: every y position, and the x–z snapshots, in the middle
/// of the new grid, and the transform to2d turned off back on. The same text if it is 3D
/// already; throws if it isn't a valid configuration or `ny` isn't a whole number.
export const to3d = (text, ny) => wasm.to3d(text, ny);

/// The true model `truth` (a [model]) moved across y as to2d or to3d moved the configuration
/// `text`, comments kept: its spheres' centres at y = 0 in 2D, in the middle across y in 3D.
/// Throws if either isn't valid, or the truth has no [model].
export const truthAcross = (truth, text) => wasm.truthAcross(truth, text);

/// What a configuration says about itself in the comments it starts with: {about, look_for},
/// its first paragraph and its "# Look for:" paragraph (null without one), each on one line.
export const describe = (text) => JSON.parse(wasm.describe(text));

/// The model files the configuration names, as it names them (relative to it), each once: what
/// `plan` and the solver need. None if it has none, or doesn't parse.
export const modelFiles = (text) => wasm.Simulator.modelFiles(text);

/// The threads the solver runs a configuration on in a browser with `cores` (decision D13):
/// one for a small run, else as many as its step has tasks for, up to `cores`. Throws if the
/// text doesn't parse.
export const threadsOf = (text, cores) => wasm.Simulator.threads(text, cores);

/// The run's plan, allocating nothing, however large: what `vibe-rations plan --json` prints and
/// the server's POST /api/plan answers (memory::Preview). {points, spacing, extent, is_2d,
/// nodes: {interior, padded, halo, layers, in_layers}, order, coefficients, band,
/// remove_time_dispersion, dt, dt_stable, courant, steps, duration, samples, sample_interval,
/// points_per_wavelength, min_points_per_wavelength, max_frequency, dominant_frequency,
/// slowest_wave, vp_max, cell_updates, sources, receivers, components, warnings, memory: {run,
/// shot, gradient: {checkpoints, reconstruct and surface (each null where the run refuses it),
/// surface_refused (why, or null), gpu_device (gradient --gpu's bytes on the card),
/// gpu_reconstruct_device (gradient --gpu --reconstruct's)}, invert:
/// null or {reconstruct (null where the model attenuates), checkpoints, reconstructs, shots,
/// iterations, stages, guessed_steps (the iterations whose step a forward run per shot tries
/// first), receiver_runs, hessian_probes, unknowns, gpu_device (invert --gpu's, a shot at a
/// time)}, invert_refused
/// (why `invert` refuses the [inversion] there is, or null), gpu_device (run --gpu's)}, disk:
/// {traces, gathers, snapshots: [{field, plane, index, format, count, bytes}], run_json, model,
/// total}}; each memory is {parts, resident, peak} in bytes. `files` holds the model files it
/// names, as [name, bytes] pairs (a Map will do), bytes a Uint8Array. On the page's own thread,
/// so it answers while the solver is busy and in server mode; the files stay in WebAssembly for
/// the plans after (`held`), and the plan of the same text and files as the last, here or by
/// planned(), is that one, not made again. Throws if the configuration can't run, in set-up's
/// words, or a model file is missing, naming it, or it is too large for the page's WebAssembly
/// (`guarded`).
export function plan(text, files = []) {
  return JSON.parse(
    guarded(() => {
      const given = held(files);
      const json = planOf(text, given) ?? wasm.plan(text, given);
      lastPlan = { wasm, text, files: given, json };
      return json;
    }),
  );
}

/// The last plan made, as JSON, and of what: the text and the model files held for it
/// (`held`), so that plan() and planned() plan a configuration once between them. A plan is
/// the text's and the files' alone.
let lastPlan = null;

const planOf = (text, files) => (lastPlan?.wasm === wasm && lastPlan.text === text && lastPlan.files === files ? lastPlan.json : undefined);

/// What a refusal only setting the run up can judge begins with (lib.rs's `Planned`).
const SERVER_DECIDES = "the server decides: ";

/// The run of `text` as a set-up would show it before its first step, planned on the page's
/// thread (web/src/planned.rs) with its model files `files` (as plan() takes them), so that a
/// page a run server serves sets nothing up there until Run: a promise of {info,
/// underlay(plane, index), tracesNpy(), free(), pieces}. `info` is Simulator.info's but for
/// what only a set-up says (kernels, setup_seconds, subnormals, device, speed, slabs), its
/// memory the plan's run's, and where spheres hide a layer or another sphere its time step and
/// what follows from it the plan's; `underlay` the model under a plane (xy, xz or yz) through
/// node `index` as the server's /underlay sends it, {width, height, values}: shade, vp, vs and
/// ρ one after another, each row by row from the top, or null for a plane of more than 4096 ×
/// 4096 nodes; `tracesNpy` the traces of any component as an .npy file before the first step,
/// zeros. Its plan is plan()'s, made once for both. The survey of the model, which reads every
/// node of a whole grid's files (0.8 s for 301³ nodes in Chromium on a cloud core), is made in
/// pieces of about PIECE_MS with a turn of the page's between (`pieces`: how many; 0 where the
/// same text and files were surveyed last, which is taken as it is), and given up between them
/// when `abandoned()` says so (another configuration has taken its place), rejecting with
/// `abandoned` set. Rejects as plan() throws, in set-up's words, and its errors carry
/// `fallback` where the server must decide: "spheres" for a layered model whose layers alone
/// are unphysical, which its spheres may hide, and "large" for one with model files too large
/// for the page's WebAssembly (`guarded`). Made again on the fresh WebAssembly after a trap, or with the files
/// held again once others were, when next asked, from the survey it made.
export async function planned(text, files = [], { abandoned = () => false } = {}) {
  const pairs = [...files];
  let ranges = lastSurvey?.text === text && samePairs(lastSurvey.pairs, pairs) ? lastSurvey.ranges : undefined;
  let one = null;
  const call = (use) => {
    try {
      return guarded(use);
    } catch (e) {
      if (e.cause instanceof WebAssembly.RuntimeError) {
        // Its objects are the old instance's, borrowed for good: let go unfreed.
        one = null;
        // Only model files the page's WebAssembly can't hold make it the server's to show:
        // a configuration without any that traps (a billion receivers) is refused in the
        // trap's words, as plan() refuses it, not set up on the server.
        if (pairs.length) e.fallback = "large";
        throw e;
      }
      if (!String(e.message).startsWith(SERVER_DECIDES)) throw e;
      throw Object.assign(new Error(e.message.slice(SERVER_DECIDES.length), { cause: e }), { fallback: "spheres" });
    }
  };
  // A piece at a time, each on the WebAssembly and the files held there as they are then:
  // begun again where another instance or other files have taken their place meanwhile.
  let survey = null;
  let pieces = 0;
  try {
    while (!ranges) {
      if (pieces > 0) await aTurn();
      if (abandoned()) throw Object.assign(new Error("another configuration has taken this one's place"), { abandoned: true });
      call(() => {
        const given = held(pairs);
        if (survey?.wasm !== wasm || survey.files !== given) {
          if (survey?.wasm === wasm) survey.planning.free();
          survey = { wasm, files: given, planning: new wasm.Planning(text, given) };
        }
        const start = performance.now();
        while (!survey.planning.survey(given, 1)) if (performance.now() - start >= PIECE_MS) return;
        ranges = survey.planning.ranges();
      });
      pieces += 1;
    }
  } catch (e) {
    if (e.cause instanceof WebAssembly.RuntimeError) survey = null;
    throw e;
  } finally {
    if (survey?.wasm === wasm) survey.planning.free();
  }
  lastSurvey = { text, pairs, ranges };
  const make = () => {
    const given = held(pairs);
    if (one?.wasm === wasm && one.files === given) return one;
    if (one?.wasm === wasm) one.planned.free();
    one = null;
    const plan = planOf(text, given);
    const made = new wasm.Planning(text, given, plan, ranges).finish(given);
    lastPlan = { wasm, text, files: given, json: plan ?? made.plan() };
    one = { wasm, files: given, planned: made };
    return one;
  };
  const info = JSON.parse(call(() => make().planned.info()));
  const [nx, ny, nz] = info.points;
  const sizes = { xy: [nx, ny], xz: [nx, nz], yz: [ny, nz] };
  return {
    info,
    pieces,
    underlay(plane, index) {
      const values = call(() => {
        const p = make();
        return p.planned.underlay(p.files, plane, index);
      });
      if (values == null) return null;
      const [width, height] = sizes[plane];
      return { width, height, values };
    },
    tracesNpy: () => call(() => make().planned.tracesNpy()),
    free() {
      if (one?.wasm === wasm) one.planned.free();
      one = null;
    },
  };
}

/// The survey last made (planned()'s), and of what: the text and the model files, by name and
/// bytes, whichever WebAssembly holds them: vp, vs and ρ's least and largest, which a
/// configuration planned again (shown again, the page brought back, made afresh after a trap)
/// takes rather than surveying again.
let lastSurvey = null;

/// How long a piece of a survey runs on the page's thread before the page has a turn: two
/// frames at most.
const PIECE_MS = 30;

/// A turn of the page's event loop: a task of its own, so that what waits (an input, a paint)
/// goes first. A message, not a timer, which a browser holds back 4 ms once nested.
const aTurn = () =>
  new Promise((resolve) => {
    const { port1, port2 } = new MessageChannel();
    port1.onmessage = () => {
      port1.close();
      resolve();
    };
    port2.postMessage(null);
  });

/// What the run `plan` (plan()'s result) describes would hold in this browser, as the memory line
/// shows it: memory::Memory's {parts, resident, peak} less the copy a volume snapshot makes
/// while it is written (the page writes none), with `limit`, the most set-up allows (4 GiB less
/// 128 MiB): what the solver's Simulator.estimateMemory gives, without a second plan.
export const browserMemory = (plan) => JSON.parse(wasm.browserMemory(JSON.stringify(plan)));

/// The machines a run can be planned for, as measured: [{id, name, kind ("browser", "cpu" or
/// "gpu"), speed: [slowest, fastest] in Mcell/s at stencil order `order`, cores, ram and
/// gpu_memory in bytes (or null), host_speed (a GPU's CPU, which steps what the GPU doesn't),
/// doubles (whether a GPU makes gradients: Apple's has no double precision), source}]. Ids:
/// browser-1, browser, devcontainer, apple-laptop, workstation, gpu, apple-gpu.
export const profiles = () => JSON.parse(wasm.profiles());

/// The run server's machine as profiles to time runs on, from what it says of itself (`info`,
/// GET /api/info's answer), timed by the runs it finished of the work planned (`work`: "run",
/// "gradient" or "inversion"): its CPU (id this-server) and each GPU (this-server-gpu-N, a card
/// listed by CUDA and OpenCL once), each a profile as profiles() gives them with `machine` (its
/// model, short, which `name` holds), `runs` (how many its speed rests on: 0 for a guess),
/// `guess` (the profile it was guessed from) and `drivers` (a GPU's: "cuda", "opencl").
/// Empty for a server that says nothing of its machine.
export const serverProfiles = (info, work) => JSON.parse(wasm.serverProfiles(JSON.stringify(info), work));

/// The speed a run's file records (`text`, the file named `name`: run.json, gradient.json or
/// inversion.json): {kind, device, mcells_per_second, order, finished, threads, kernels, from},
/// for the page to keep. Throws, saying why in words, for one that records no speed a run could
/// have (an older version's, 0 Mcell/s, not JSON).
export const importedSpeed = (name, text) => JSON.parse(wasm.importedSpeed(name, text));

/// The machine an imported speed (importedSpeed's) stands for: a profile, `measured`, as
/// profiles() gives them, with `machine` (the file's name, which `name` holds), `drivers` (a
/// GPU's) and `taken` (what was taken from what, in words). Throws for one that is no run's.
export const importedProfile = (record) => JSON.parse(wasm.importedProfile(JSON.stringify(record)));

/// How long a way of running the planned run takes on a machine: {low, high} in seconds, `text`
/// for people ("20–25 min", "about 3 s", "50 min – 1 h 10 min": s, min and h, never "180
/// min"), cell_updates and equivalents (the work in forward runs) as [least, most], `speed`
/// [slowest, fastest] used in Mcell/s, `profile` (its id) and `notes`. `plan` is plan()'s
/// result; `mode` is "run", "shots", {kind: "gradient", strategy: "checkpoints" | "reconstruct"
/// | "surface"} or {kind: "invert", reconstruct} (as [inversion] says when left out);
/// `profile` an id from profiles() or a profile of the page's own (the speed it measured
/// here); `watched` for a run drawn as it steps on the run server. Throws for an inversion
/// without [inversion].
export const estimateTime = (plan, mode, profile, watched = false) =>
  JSON.parse(wasm.estimateTime(JSON.stringify(plan), JSON.stringify(mode), typeof profile === "string" ? profile : JSON.stringify(profile), watched));

/// What a way of running the planned run writes: {total (bytes, all of it: what comes back
/// from another machine), runs (the forward runs whose files, the plan's disk.total each, it
/// writes: 1, one per source for "shots", none for an inversion), model (whether it writes the
/// model's three arrays besides, disk.model: a gradient's, or the model an inversion ends
/// with)}. `plan` is plan()'s result, `mode` as estimateTime() takes it.
export const written = (plan, mode) => JSON.parse(wasm.written(JSON.stringify(plan), JSON.stringify(mode)));

/// A zip (a Blob) to take the run away: under a directory named after `file`, the
/// configuration `text` as `file`, its model files from `files` ([name, Uint8Array] pairs or a
/// Map, as plan() takes them) at the paths it names them by, run.sh (the commands() steps for
/// `input`'s mode, target and flags that belong in a script, `set -euo pipefail`, the others as
/// comments) and README.md (how to run it, its plan, what it writes and, with `input.profile`
/// (an id or a profile), how long it takes). For a Mac or the dev container run.sh runs from
/// the repository's checkout, where the bundle is unzipped. Stored, not compressed. Rust
/// writes the headers, CRCs and files of its own; the Blob takes the model files from `files`
/// as they are: neither they (`held`, as the plan has them) nor the zip are copied into
/// WebAssembly for it. Throws for a model file missing, naming it, or a configuration that
/// can't run.
export function bundle(file, text, files = [], input = {}) {
  const pairs = [...files];
  const made = guarded(() => wasm.bundle(file, text, held(pairs), JSON.stringify(input)));
  try {
    const written = made.takeBytes();
    const given = new Map(pairs);
    const pieces = JSON.parse(made.layout).map((p) => (p.file === undefined ? written.subarray(p.from, p.to) : given.get(p.file)));
    return new Blob(pieces, { type: "application/zip" });
  } finally {
    made.free();
  }
}

/// How large a run of the configuration is: {points, nodes, memory}, `memory` the bytes the
/// memory line would give, or null when its model is in files (which set its time step, and so
/// its traces' length). Throws if it isn't a valid configuration.
export const sizeOf = (text) => JSON.parse(wasm.sizeOf(text));

/// The ticks of a signed picture's colour bar, [{value, position, label, si}]: -clip, the half
/// points, 0 and +clip, `position` from 0 (-clip) to 1 (+clip). `scale` is "sqrt" for wavefield
/// sections, whose half points are ±clip/4, or "linear" (an inversion's updates), ±clip/2.
/// `label` is engineering notation ("−92.5e-9"); `si` has an SI prefix and a space for the unit
/// to follow (`${t.si}m/s` gives "−92.5 nm/s", "0 m/s").
export const ticks = (clip, scale) => JSON.parse(wasm.ticks(clip, scale));

/// `v` with three significant digits and an SI prefix, then a space for the unit to follow:
/// "−3.21 µ" (then "m/s"), as the colour bar's ticks have it.
export const withPrefix = (v) => wasm.withPrefix(v);

/// The colour maps sections, gathers and an inversion's signed pictures can be drawn in:
/// [{name, faster, zero, unrecorded}], "classic" (blue, white, red, the default: light pages),
/// "dark" (its zero the dark panel's colour) and "grey"; `faster` says whether faster rock shows
/// "darker" or "lighter" under a section, `zero` and `unrecorded` (a gather's samples not
/// recorded yet) are [r, g, b], and `underlay` how the model under a section changes its
/// lightness (`image::Map::underlay`: negative darkens faster rock). The solver's `section`, `gather` and `picture` take the name
/// as their last argument, and the server's pictures as `?map=`.
export const colourMaps = () => JSON.parse(wasm.colourMaps());

/// The map's 256 colours from -1 to +1 as RGBA bytes (a Uint8Array of 1024): its colour bar.
/// "model" is a model's viridis, from its least value to its largest.
export const lut = (name) => wasm.lut(name);

/// A section's raw values coloured as the solver colours them (`view::colour_section`), the
/// model's shade under them (null for none: a shade of 1 lifts nothing), as a frame
/// {width, height, rgba} scaled up for the screen as the solver's pictures were: the page's
/// picture where WebGL2 isn't there, the same colours as the WebGL2 one at its nodes.
export function colourSection(values, width, height, shade, clip, map) {
  const frame = guarded(() =>
    wasm.colourSection(values, width, height, shade ?? new Float32Array(width * height).fill(1), clip, map),
  );
  try {
    return { width: frame.width, height: frame.height, rgba: frame.take_rgba() };
  } finally {
    frame.free();
  }
}

/// A model's section, one parameter's values, coloured as an inversion's pictures colour a
/// model (viridis from `lo` to `hi`; `view::colour_model`), as a frame {width, height, rgba}
/// scaled up for the screen: the model view where WebGL2 isn't there.
export function colourModel(values, width, height, lo, hi) {
  const frame = guarded(() => wasm.colourModel(values, width, height, lo, hi));
  try {
    return { width: frame.width, height: frame.height, rgba: frame.take_rgba() };
  } finally {
    frame.free();
  }
}

/// {start, truth}: the two configurations of an inversion of synthetic data.
export const synthetic = (text, truth, observed) => JSON.parse(wasm.synthetic(text, truth, observed));
