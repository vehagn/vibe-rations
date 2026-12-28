// The page: picks a configuration, hands it to a solver, and draws what comes back. The solver
// is WebAssembly in worker.js, on this machine, or, when `vibe-rations serve` served the page,
// the server (remote.js); both answer the same messages. The configuration's text is the source
// of truth: the settings form (form.js) and the inversion (fwi.js) edit it through config.js,
// and the Plan tab (plan.js) plans it and shows how to run it without the page.

import { ENDED, RemoteSolver, findServer, listOutputs, listRuns, outputUrl, runLabel, sendingWords, serverInfo } from "./remote.js";
import {
  ready as configReady,
  browserMemory,
  colourMaps,
  defaultTruth,
  describe,
  editConfig,
  forwardPart,
  lut,
  modelFiles,
  modelOf,
  plan,
  planned,
  withPrefix,
  readSettings,
  sizeOf,
  threadsOf,
  ticks,
  withInversionOf,
} from "./config.js";
import { initForm, newConfiguration, refreshForm, settings, showAccuracy } from "./form.js";
import { followText, forgetLink, initEditor, linked } from "./editor.js";
import { initPlan, measuredSpeed, nameCommands, refreshPlan } from "./plan.js";
import { files } from "./files.js";
import * as fwi from "./fwi.js";
import { renderer } from "./field-view.js";
import { CAMERA, axisEdges, pick, projection, sliceCorners, turned } from "./box.js";
import { PARAMETERS, interfaces, layerEdges, modelPicture, onSlice, rangeOf, strokeSegments } from "./model-view.js";
import { AGC_FULL, colours, layout, SCALES, scale, traceLine, wiggles } from "./gather.js";
import {
  aspectOf,
  clearCanvas,
  colourBar,
  drawMarks,
  fitHeight,
  gatherAxes,
  lengthAxis,
  MARKER,
  atRatio,
  pixelRatio,
  plot,
  prepare,
  ticks as roundTicks,
} from "./plot.js";
import { Replay, budgetFor } from "./replay.js";
import { Energy, drawEnergy, flagText, formatPeak, growth } from "./energy.js";
import { measure, render } from "./export.js";
import {
  $,
  bilinearAt,
  el,
  download,
  exampleTitle,
  formatBytes,
  formatCount,
  formatDuration,
  formatGain,
  formatLength,
  formatSigned,
  listNames,
  nearestAt,
  remember,
  showMemory,
  writeText,
} from "./util.js";

const UNITS = { vx: "m/s", vy: "m/s", vz: "m/s", p: "Pa" };
/// What red and blue mean for each field: positive is red (image.rs), z points down, and p is
/// -(σxx + σyy + σzz)/3 (receiver.rs), positive in compression.
const MEANING = {
  vx: "red moves toward +x, blue toward −x",
  vy: "red moves toward +y, blue toward −y",
  vz: "red moves down (+z), blue up",
  p: "red is compression, blue tension",
};
/// What each field is, in words, for the section's title.
const FIELD_WORDS = { vx: "velocity along x", vy: "velocity along y", vz: "vertical velocity", p: "pressure" };
const NORMAL_AXIS = { xy: 2, xz: 1, yz: 0 };
/// The models under planes the page keeps: those shown (three in 3D), and a few recent ones
/// that the sections of a view kept with Live pictures off may still show.
const UNDERLAYS = 8;
/// The slices of a 3D view, by the axis each is across.
const SLICES = ["yz", "xz", "xy"];
/// The 3D view's canvas, width over height: taller than most sections, since the box must
/// fit whichever way it is turned.
const BOX_ASPECT = 1.2;
/// What a click does with "Click moves the source" on, on a plane and on the box.
const MOVE_HINT = {
  plane: "Click the picture to move the nearest source there; the run is set up again.",
  box: "Click a slice to move the nearest source there; the run is set up again. Drag still turns the box.",
};
/// What the hint under a 3D view says, with slices and with |v| alone.
const BOX_HINT = {
  slices: "Drag to turn the box (arrow keys too), double-click to set it back; click a slice to move the other two through that point.",
  volume: "Drag to turn the box (arrow keys too), double-click to set it back.",
};
/// Degrees the box turns for a pixel dragged, and for an arrow key.
const TURN_PER_PIXEL = 0.4;
const TURN_PER_KEY = 5;
/// An example this small (cells × steps) plays by itself when chosen, as a 2D one does.
const AUTOPLAY_CELL_STEPS = 5e8;
const params = new URLSearchParams(location.search);
const reducedMotion = matchMedia("(prefers-reduced-motion: reduce)");
/// The pictures follow the page's theme: blue, white and red on a light page; on a dark one
/// the dark map, whose zero is the panel's colour, nothing near white. The theme is the
/// visitor's choice (#theme, kept under THEME_KEY), else the system's; theme.js sets it before
/// the page paints, as `data-theme` on the root, which style.css follows.
const darkScheme = matchMedia("(prefers-color-scheme: dark)");
const THEME_KEY = "vibe-rations.theme";
const schemeMap = () => (document.documentElement.dataset.theme === "dark" ? "dark" : "classic");

/// The theme chosen, "light" or "dark", or null to follow the system's.
function chosenTheme() {
  try {
    const theme = localStorage.getItem(THEME_KEY);
    return theme === "light" || theme === "dark" ? theme : null;
  } catch {
    return null;
  }
}

const state = {
  info: null,
  // What the info list says of how the configuration is shown before Run (remote.js's `note`:
  // set up on the server to show it, a plane's model drawn once Run sets the run up), until
  // the run runs, when it is no longer so.
  infoNote: null,
  running: false,
  // What the solver sends values of (field, plane, index, gather: protocol.js's View), and how
  // the page colours them (gain, map), which the solver never hears of.
  // `at` is the node a 3D view's three slices go through (plane "3d"). `picture` is what the
  // section shows (the wavefield, the model or both: model-view.js), `parameter` the model's.
  view: {
    field: "vz",
    plane: "xz",
    index: 0,
    at: [0, 0, 0],
    show: "slices",
    gain: 1,
    gather: null,
    map: schemeMap(),
    picture: "wavefield",
    parameter: "vp",
  },
  // How a 3D view's box is turned (box.js), the page's alone.
  camera: { ...CAMERA },
  // The run's sections so far, {step, time, clip, view, width, height, values} (replay.js),
  // the newest on the screen unless `scrub` (an index) picks another, all of the view
  // `replayView` names; and the replay playing in a loop, if it is.
  replay: new Replay(budgetFor(navigator.deviceMemory)),
  scrub: null,
  replayView: null,
  loop: null,
  // The replay being recorded as a video (export.js), and the key to the section's marks as
  // drawKey last made it, which an exported picture draws too.
  recording: false,
  key: [],
  // The model under the last few planes the run has shown, by "plane index" (protocol.js's
  // Underlay; UNDERLAYS of them: a position dragged through a large grid would otherwise keep
  // megabytes a plane), the gather's traces as last sent, and the largest velocity anywhere.
  underlays: new Map(),
  gather: null,
  peak: 0,
  // That largest velocity over the run (energy.js), and whether it has grown as only an
  // unstable run's grows (`growth`'s verdict, kept once it has).
  energy: new Energy(),
  unstable: null,
  // How the gather is scaled and drawn (gather.js), the receiver whose trace is plotted under
  // it, if any, and where its picture is on its canvas.
  gatherLook: { scale: "trace", mode: "image", trace: null },
  gatherBox: null,
  // Where the section's picture is on its canvas, {left, top, width, height}, for the readout.
  sectionBox: null,
  // The run's progress as the solver last sent it.
  progress: null,
  step: 0,
  totalSteps: 0,
  // The configuration the solver has set up, to tell edits from it, and the one it is setting
  // up, if any; and the example and file name the page showed with each, for Revert.
  loaded: null,
  loading: null,
  loadedAs: null,
  loadingAs: null,
  // Said once the next set-up is done, where the error box would be cleared: why the link
  // the page was opened with wasn't, under the example set up in its place.
  notice: null,
  // A link's configuration put in the editor on a run server's page and not set up there
  // until applied, as the page can't plan it (`openShared`), which the Apply bar says while it
  // is the text; and one being planned to find out, the Apply bar hidden meanwhile.
  linkWaits: null,
  linkPlanning: null,
  // The run on the server, and the inversion there, for the commands; and the one of them the
  // list of the server's runs shows, the one set up or attached last.
  runId: null,
  inversionId: null,
  listed: null,
  // Run and pause requests so far, and the one whose answer is awaited, if any.
  requests: 0,
  asked: null,
  // Set-ups so far, and the one that plays by itself once the hidden page is seen, if any.
  setups: 0,
  autoplay: null,
  // The threads the browser's solver runs on (null with the server's), and whether it was
  // started again for a set-up it hasn't said it is ready for yet (threadsFor).
  workerThreads: null,
  respawned: false,
  // Whether an inversion is under way, as the solver last said, and which of a run and an
  // inversion was asked for last ("run", "inversion"), which the status line follows.
  inverting: false,
  lead: "run",
};

/// ?debug: the messages the page has posted to its solver, by type, and what colours the
/// sections ("webgl2" or "cpu"), in window.__vr, for the page's tests (web/e2e).
const debug = params.has("debug")
  ? {
      posted: {},
      renderer: () => sections.kind,
      // The step the next Run pauses at (pauseAt), whatever the machine's speed: a test that
      // pressed Pause once it saw a step could find the run over by then, on a slow machine,
      // and Run again then. The browser's solver alone (`run`'s `until`, protocol.js).
      stop: null,
      pauseAt: (step) => {
        debug.stop = step;
      },
      // Where a plane's picture is on #section, in CSS pixels ({left, top, width, height}).
      picture: () => (state.sectionBox && state.sectionBox.kind !== "3d" ? { ...state.sectionBox } : null),
      // And the gather's on #gather.
      gather: () => (state.gatherBox ? { ...state.gatherBox } : null),
    }
  : null;
if (debug) window.__vr = debug;
/// What colours the sections: WebGL2 unless ?gl=0 or the browser hasn't got it (field-view.js).
const sections = renderer({ gl: params.get("gl") !== "0" });

/// The threads this browser can give the solver: one per core where the page is cross-origin
/// isolated (threads share memory through SharedArrayBuffer), else one. ?threads=N fixes the
/// count, e.g. 1 to compare.
const isolated = self.crossOriginIsolated === true;
const cores = isolated ? navigator.hardwareConcurrency || 1 : 1;
const askedThreads = Math.floor(Number(params.get("threads"))) || null;
let worker;

/// The threads a configuration runs on here (decision D13): as ?threads=N asks, else one for
/// a run so small that sharing its steps out costs more than it gains, else as many as its
/// step has tasks for, up to the cores (config.js's threadsOf). The worker is started again
/// when this changes. A text that doesn't parse keeps the worker's: setting it up says why.
function threadsFor(text) {
  if (!isolated) return 1;
  if (askedThreads) return Math.max(1, askedThreads);
  if (cores < 2) return 1;
  try {
    return threadsOf(text, cores);
  } catch {
    return state.workerThreads ?? 1;
  }
}

/// Starts the solver: "browser" (WebAssembly here, on `threads` threads) or "server" (the one
/// that served the page). Only the solver started last is listened to.
function useSolver(kind, threads = state.workerThreads ?? 1) {
  worker?.terminate();
  const url = new URL("./worker.js", import.meta.url);
  url.searchParams.set("threads", threads);
  // The server's solver shows a configuration as planned here, with its model files, until Run.
  const solver =
    kind === "server"
      ? new RemoteSolver({ planned: async (text, options) => planned(text, await files.all(modelFiles(text)), options) })
      : new Worker(url, { type: "module" });
  worker = solver;
  counted(solver);
  // The browser's inversion was this solver's configuration's; the server keeps its own.
  dropInverter();
  // The visitor's model files, which a worker keeps (started again, it has none).
  if (kind === "browser" && files.openedFiles().length) solver.postMessage({ type: "open", files: files.openedFiles() });
  solver.onmessage = ({ data }) => solver === worker && on[data.type]?.(data);
  // An exception the worker didn't catch, or a script that didn't load (an Event, no message).
  solver.onerror = (e) => {
    e.preventDefault?.();
    if (solver === worker) died(e.message || "its script didn't load");
  };
  // Another kind of solver may start where the last one couldn't.
  if (state.dead === "solver") {
    state.dead = null;
    for (const id of ASKING) $(id).disabled = false;
  }
  state.compute = kind;
  state.workerThreads = kind === "server" ? null : threads;
  state.ready = false;
  state.running = false;
  state.runId = state.inversionId = state.listed = null;
  state.asked = null;
  $("#server-runs-field").hidden = kind !== "server";
  $("#server-run").hidden = true;
  // The memory line measures against this solver's room: the browser's, or the server's.
  if (state.plan) planText(editor().value);
}

/// ?debug: counts what is posted to `solver`, by type (debug.posted).
function counted(solver) {
  if (!debug) return;
  const post = solver.postMessage.bind(solver);
  solver.postMessage = (message, transfer) => {
    debug.posted[message.type] = (debug.posted[message.type] ?? 0) + 1;
    return transfer ? post(message, transfer) : post(message);
  };
}

/// The browser's inversion, in a worker of its own (D13): started for each inversion, on the
/// threads its start wants, so that a unit of it (a shot, the start, an iteration: seconds to
/// minutes in which its worker hears nothing) never holds up the run's messages. A set-up
/// ends it at once, its memory with it. With the server's solver the server keeps both.
let inverter = null;

function startInverter(start) {
  dropInverter();
  const url = new URL("./worker.js", import.meta.url);
  url.searchParams.set("threads", threadsFor(start));
  // Told apart from the run's in the browser's tools; the worker doesn't read it.
  url.searchParams.set("for", "inversion");
  const solver = new Worker(url, { type: "module" });
  inverter = solver;
  counted(solver);
  solver.onmessage = ({ data }) => solver === inverter && onInverter[data.type]?.(data);
  solver.onerror = (e) => {
    e.preventDefault?.();
    if (solver === inverter) inverterBroke(e.message || "its script didn't load");
  };
  return solver;
}

/// Ends the inversion's worker, if any; `cleared`: and the FWI tab forgets the inversion.
function dropInverter({ cleared = false } = {}) {
  inverter?.terminate();
  inverter = null;
  state.inverting = false;
  if (cleared) fwi.showStatus({ status: null, running: false, cleared: true });
}

/// The inversion's worker broke (WebAssembly that trapped, an exception it didn't catch, or
/// one that didn't start): the inversion stops, and the next starts another worker.
function inverterBroke(message) {
  dropInverter();
  fwi.showStatus({ status: null, running: false });
  on.error({ during: "invert", message: message.replace(/^Uncaught (\w*Error: )?/, "") });
}

/// What the inversion's worker says: about the inversion only. Its `ready` is not the page's,
/// whose solver is the run's.
const onInverter = {
  ready() {},
  inversion: (m) => on.inversion(m),
  inversionFrame: (m) => on.inversionFrame(m),
  modelNpy: (m) => on.modelNpy(m),
  error({ during, message, fatal }) {
    if (fatal || during === "init") return inverterBroke(message);
    on.error({ during, message });
  },
};

/// What fwi.js posts its messages to. In the browser an inversion goes to a worker of its
/// own, and the rest of what concerns it follows it there (to the run's solver while there
/// is none, which answers that there is no inversion); its memory is estimated by the run's
/// solver. One runs at a time, as when they shared a worker: an inversion started or resumed
/// pauses the run, and a run stops the inversion (after its unit: ask). The server's solver
/// takes all of it.
const inversionSolver = {
  // The FWI tab's latest view, which a new worker is given before its inversion.
  view: null,
  postMessage(message, transfer) {
    if (["invert", "resumeInversion", "stopInversion"].includes(message.type)) state.lead = "inversion";
    if (state.compute !== "browser" || message.type === "estimate") return worker?.postMessage(message, transfer);
    if (message.type === "inversionView") this.view = message;
    if ((message.type === "invert" || message.type === "resumeInversion") && state.running) ask("pause");
    let to = inverter ?? worker;
    if (message.type === "invert") {
      to = startInverter(message.start);
      if (this.view) to.postMessage(this.view);
    }
    to?.postMessage(message, transfer);
  },
};

/// The solver broke: an exception it didn't catch, or WebAssembly that trapped, after which
/// nothing in it can be trusted. A new one takes its place and sets up the configuration the
/// old one had, unless the old one never started, or broke again before setting it up.
function died(message) {
  // An exception thrown in the worker reaches onerror as "Uncaught Error: …" (Chrome).
  message = message.replace(/^Uncaught (\w*Error: )?/, "");
  if (!state.ready || state.restarting) return couldNotStart(message);
  state.restarting = message;
  setInfo(null);
  $("#run").disabled = true;
  fwi.showStatus({ status: null, running: false, cleared: true });
  setStatus("busy", "Starting the solver again");
  showError(`The solver stopped (${message}); starting it again`);
  useSolver(state.compute);
}

function couldNotStart(message) {
  giveUp("solver", `The solver could not start: ${message}`);
}

/// The controls that ask the solver to set something up or invert it.
const ASKING = ["#reset", "#apply", "#revert", "#example", "#fwi-run", "#fwi-gradient"];

/// Nothing can be set up: the solver (`dead` "solver") or the page's own WebAssembly ("page")
/// didn't start. The controls that would ask for a set-up are disabled, so that the status
/// keeps saying so rather than "Setting up" for ever; the configuration can still be edited
/// and, with the page's WebAssembly, run from the commands.
function giveUp(dead, message) {
  state.dead = dead;
  state.restarting = null;
  setInfo(null);
  $("#run").disabled = true;
  for (const id of ASKING) $(id).disabled = true;
  setStatus("error", "Could not start");
  showError(`${message}; reload the page to try again`);
}

// The example list; set at the end of this module, before any message can arrive.
let examplesLoaded;

const on = {
  async ready({ threads, isolated, server }) {
    await examplesLoaded;
    state.ready = true;
    // The threads this worker runs on, which its speeds are measured on (the Plan tab's profile).
    if (!server) state.workerThreads = threads;
    showThreads(threads, { isolated, server });
    sendLive();
    if (server) refreshRuns();
    // Started again for a set-up's threads: the set-up went to it already, and says how it went.
    if (state.respawned) {
      state.respawned = false;
      return;
    }
    setStatus("ready", "Solver ready");
    // A solver started again sets up what the one before had; switching solvers keeps the
    // configuration being edited; without the list of examples there may be nothing yet.
    const text = state.restarting ? state.loaded ?? editor().value : state.switched ? editor().value : null;
    if (text) load(text);
    else if (text === null) {
      // The page's first: the configuration its address carries, else the example chosen.
      if (!(await openLink()) && $("#example").value) loadExample($("#example").value);
    } else state.restarting = null;
    state.switched = true;
  },
  loaded({ info, toml, name, id, note }) {
    if (toml !== undefined) {
      // An attached run: show its configuration, and its example if it is one, where it looks.
      state.fresh = true;
      forgetLink();
      if ([...$("#example").options].some((o) => o.value === name)) $("#example").value = name;
      setText(toml);
      showDescription(toml);
    }
    state.loaded = toml ?? state.loading ?? state.loaded;
    state.loadedAs = (toml === undefined && state.loadingAs) || shownAs();
    state.loading = state.loadingAs = null;
    state.runId = state.listed = id ?? null;
    if (state.compute === "server") refreshRuns();
    setInfo(info);
    if (state.restarting) {
      showError(`The solver stopped (${state.restarting}) and was started again with the configuration it had: the run starts from its first step`);
      state.restarting = null;
    } else if (state.notice) {
      showError(state.notice);
      state.notice = null;
    } else {
      clearError();
    }
    const fresh = state.fresh;
    setupView(info, { fresh });
    state.fresh = false;
    state.infoNote = note ?? null;
    showInfo(info, note);
    state.step = 0;
    state.totalSteps = info.steps;
    state.done = false;
    updateProgress({ step: 0, totalSteps: info.steps, time: 0, speed: 0 });
    // The other examples' sizes, now that the page has its first run.
    sizeExamples();
    $("#run").textContent = "Run";
    setStatus("ready", "Ready to run");
    markEdited();
    refreshPlan();
    sendView();
    state.setups += 1;
    if (state.runAfterLoad) {
      state.runAfterLoad = false;
      ask("run");
    } else if (fresh && playsItself(info)) {
      // In a tab opened behind this one, it waits to be seen: hidden, it would run to the end
      // without a picture, and be over when the tab is looked at.
      if (document.hidden) state.autoplay = state.setups;
      else ask("run");
    }
  },
  /// The first Run of a configuration on the server has made its run and started it: the run
  /// the page is on from now on, with the server's info, which may count other steps than the
  /// plan where spheres hide a layer (docs/notes/page-forms.md, "The model before Run is
  /// planned on the page").
  started({ id, info }) {
    state.runId = state.listed = id;
    setInfo(info);
    state.infoNote = null;
    showInfo(info);
    state.totalSteps = info.steps;
    state.done = false;
    updateProgress({ step: state.step, totalSteps: info.steps, time: state.progress?.time ?? 0, speed: 0 });
    refreshRuns();
    refreshPlan();
  },
  /// Run's model files on their way to the server, once they have taken a second: which one,
  /// its name cut to the status line's room (`statusRoom`), or counted, or, where not even
  /// that fits (a phone's header in a wide font), the set-up's word alone; then the set-up.
  sending({ file, index, count }) {
    if (!state.running) return;
    const { room, width } = statusRoom();
    setStatus("busy", (file && sendingWords({ file, index, count }, room, width)) || "Setting up");
  },
  state({ running, done, id, forgotten }) {
    // Asked to run a run the solver has let go, never started and gone from the server or
    // interrupted (remote.js's `remake`): the configuration is set up again, as Run again
    // does, and run if Run is still the latest request (`ask` set `running` so). Even with a
    // later request on its way: the solver has no run now, so this answer is the page's one
    // word of it, and Pause pressed before Run's answer left Run doing nothing until a reload.
    if (forgotten) {
      const run = state.running;
      if (id === state.asked) state.asked = null;
      load(state.loaded ?? editor().value);
      state.runAfterLoad = run;
      return;
    }
    // While a run or pause is on its way, states sent before it was handled are out of date.
    if (state.asked !== null) {
      if (id !== state.asked) return;
      state.asked = null;
    }
    // Stopped on the server: the list says so, and the Plan tab is timed by the run's speed
    // once it has finished, which the server lists among its runs' speeds before it says so.
    if (state.compute === "server" && state.running && !running) {
      refreshRuns();
      askServerInfo().then(refreshPlan);
    }
    state.running = running;
    // Running, the run is no longer only set up to show the configuration, as the info list's
    // note said: a run set up so is resumed, with no new info to show in its place.
    if (running && state.infoNote) {
      state.infoNote = null;
      showInfo(state.info);
    }
    // A finished run can be run again: set up afresh, then run. With nothing set up (a set-up
    // under way, or one that failed), there is no run to run again or resume.
    state.done = Boolean(state.info) && !running && Boolean(done || (state.totalSteps && state.step >= state.totalSteps));
    $("#run").textContent = running ? "Pause" : state.done ? "Run again" : state.info && state.step > 0 ? "Resume" : "Run";
    $("#run").disabled = !state.info;
    // Paused for an inversion, the run leaves it the status line.
    if (running) setStatus("running", "Running");
    else if (state.lead !== "inversion") {
      if (state.done) setStatus("done", "Done");
      else if (state.info) setStatus("ready", state.step > 0 ? "Paused" : "Ready to run");
    }
    syncReplay();
    if (!running) sizeWaiting();
    // Stopped: the speed line no longer says it is paced.
    if (!running) updateProgress(state.progress);
    if (!running && state.speedSeen) {
      measuredSpeed({ speed: state.speedSeen, order: state.info?.order, threads: state.workerThreads });
      state.speedSeen = null;
      refreshPlan();
    }
  },
  frame(f) {
    // Frames sent while a set-up is under way are the replaced run's, sent before the solver
    // took the load: its progress and pictures went with it.
    if (state.loading !== null) return;
    // Without live pictures, progress only: the last pictures stay. The replay holds the
    // sections' values; another field, plane or position starts it again.
    for (const u of f.underlays ?? []) remember(state.underlays, u.key, u, UNDERLAYS);
    if (f.section || f.slices || f.volume) {
      // Each section keeps the view it is of, which its title, axes and scale say.
      const of = f.view ?? { ...state.view };
      // The ones under these sections stay, however long ago they came.
      for (const key of planesOf(of)) remember(state.underlays, key, undefined, UNDERLAYS);
      const view = viewKey(of);
      if (view !== state.replayView) {
        state.replay.restart();
        state.replayView = view;
        toLive();
      }
      const moment = { step: f.step, time: f.time, clip: f.clip, view: of };
      state.replay.add(of.plane === "3d" ? { ...moment, slices: f.slices ?? null, volume: f.volume ?? null } : { ...moment, ...f.section });
    }
    if (f.gather) state.gather = f.gather;
    if (f.peak !== undefined) {
      state.peak = f.peak;
      state.energy.add(f.time, f.peak);
      state.unstable ??= ((v) => (v.growing ? v : null))(growth(state.energy.points, state.info?.sources_until));
    }
    state.step = f.step;
    // This browser's own speed, unpaced, on a 3D grid, once the run is under way: kept when it
    // stops, for the Plan tab (2D grids run slower, and are timed as such).
    if (state.compute === "browser" && !f.paced && f.speed > 0 && state.info?.points[1] > 1 && f.step >= 0.1 * f.totalSteps) {
      state.speedSeen = f.speed;
    }
    updateProgress(f);
    draw();
  },
  /// The inversion's memory (the FWI tab's); the run's comes from its plan, on this thread.
  estimate(message) {
    if (String(message.id).startsWith("fwi-")) fwi.showEstimate(message);
  },
  inversion(message) {
    if (message.id) state.inversionId = message.id;
    // Ended on the server, the inversion's speed times the Plan tab's inversions there.
    if (state.compute === "server" && state.inverting && !message.running) askServerInfo().then(refreshPlan);
    state.inverting = Boolean(message.running);
    fwi.showStatus(message);
    // A run started since has the status line: the browser's inversion, in a worker of its
    // own, stops only after the unit it was in, and says so then.
    if (state.lead === "inversion") {
      if (message.running) setStatus("running", "Inverting");
      else if (message.status?.stage === "done") setStatus("done", "Inversion done");
      else if (message.status) setStatus("ready", "Inversion stopped");
    }
    refreshPlan();
  },
  inversionFrame(f) {
    fwi.showFrame(f);
  },
  inversionAttached(message) {
    state.lead = "inversion";
    state.inversionId = state.listed = message.id;
    refreshRuns();
    setText(message.start);
    let truth = message.truth;
    try {
      truth = modelOf(truth);
    } catch {}
    fwi.attached({ ...message, truth });
    showTab("fwi");
  },
  modelNpy(message) {
    fwi.savedModel(message);
  },
  /// A run deleted from the server (its list's Delete). The one on the screen gone, the
  /// configuration it was of is set up afresh, as a run of its own. Its Delete, about to be
  /// hidden with what is under the list, gives the focus to the list rather than to the page,
  /// where a keyboard's place is lost (and Space runs the run set up afresh).
  deleted({ id }) {
    if ($("#server-run").contains(document.activeElement)) $("#server-runs").focus();
    if (id === state.inversionId) {
      state.inversionId = null;
      fwi.showStatus({ status: null, running: false, cleared: true });
    }
    if (id === state.listed) state.listed = null;
    if (id === state.runId) {
      state.runId = null;
      load(state.loaded ?? editor().value);
    }
    refreshRuns();
    refreshPlan();
  },
  /// The server didn't answer (remote.js): it tries again until it does, and the state or
  /// inversion it then sends puts the status back.
  reconnecting({ message }) {
    setStatus("busy", "Reconnecting…");
    $("#status").title = message;
  },
  npy({ component, bytes }) {
    download(new Blob([bytes], { type: "application/octet-stream" }), `${component}.npy`);
  },
  error({ during, message, fatal }) {
    // WebAssembly that trapped: this worker is done for.
    if (fatal && state.compute === "browser") return died(message);
    if (during === "init") return couldNotStart(message);
    const what = {
      load: "The configuration has a problem",
      run: "The run stopped",
      invert: "The inversion stopped",
      view: "The picture failed",
      download: "The download failed",
      delete: "The run wasn't deleted",
      start: "The run didn't start",
    }[during];
    showError(what ? `${what}: ${message}` : message);
    if (during === "load") {
      state.restarting = null;
      state.runAfterLoad = false;
      // Nothing is set up now: the run before went first. Its numbers go with it.
      if (state.loading !== null) {
        state.loading = state.loadingAs = null;
        showInfo(null);
        updateProgress(null);
      }
      markEdited();
      setStatus("error", "Configuration error");
      // A run that couldn't be attached isn't the one the list shows.
      if (state.compute === "server") refreshRuns();
    }
    if (during === "run" || during === "invert") setStatus("error", "Stopped");
    // Refused by the server at Run: nothing is left there, and Run can be pressed again.
    if (during === "start") setStatus("error", "Not started");
    if (during === "run" && /blew up/.test(message)) {
      state.energy.blewUp = true;
      drawSpark();
    }
  },
};

const editor = () => $("#editor");

// ---------------------------------------------------------------------------- scenarios

/// Fills the list of examples; without it, the page says so and waits for a configuration.
async function loadExamples() {
  const select = $("#example");
  let files;
  try {
    const response = await fetch("examples/index.json");
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    files = await response.json();
  } catch (e) {
    showError(`The list of examples didn't load (${e.message ?? e}): write a configuration in the Configuration (TOML) box under Settings and apply it`);
    return;
  }
  for (const file of files) select.append(el("option", { value: file, textContent: exampleTitle(file) }));
  // The first is the one to start with: build.sh lists the 2D explosion first, small enough
  // to play by itself.
  const wanted = params.get("example");
  select.value = files.includes(`${wanted}.toml`) ? `${wanted}.toml` : files[0];
}

/// The examples, by file: {text, size, peak} as loadExample and sizeExamples find them (size
/// null until sized, false if it can't be; peak, the memory line's estimate of its own text,
/// once there is one), and whether sizing has begun.
const examples = new Map();
let sizing = false;

/// Puts each example's size in the list ("Explosion 2D · 6.8 k nodes · 1.19 MiB"), once: their
/// texts are fetched one at a time after the first set-up, not in the burst of the page's
/// loading, and sized (`sizeOf`, which may design a stencil, a tenth of a second on this
/// thread) while no run plays, or all at once when the list is opened. One whose model is in
/// files gets its memory once it has been set up (on.estimate).
async function sizeExamples() {
  if (sizing || state.dead === "page") return;
  sizing = true;
  for (const option of [...$("#example").options].filter(isExample)) {
    if (examples.has(option.value)) continue; // set up already
    try {
      const response = await fetch(`examples/${option.value}`);
      const text = response.ok ? await response.text() : null;
      if (text !== null && !examples.has(option.value)) examples.set(option.value, { text, size: null });
    } catch {} // the list keeps the name alone
  }
  sizeWaiting();
}

/// Sizes the examples fetched and not yet sized: one now and the next later while no run plays
/// (`all`: every one, at once).
function sizeWaiting({ all = false } = {}) {
  for (const option of $("#example").options) {
    const example = examples.get(option.value);
    if (!example || example.size !== null) continue;
    if (state.running && !all) return;
    try {
      example.size = sizeOf(example.text);
    } catch {
      example.size = false; // not a configuration this page can size: the name alone
      continue;
    }
    example.size.memory ??= example.peak ?? null;
    labelExample(option, example.size);
    if (!all) return void setTimeout(sizeWaiting, 50);
  }
}
for (const type of ["pointerdown", "focus", "keydown"]) $("#example").addEventListener(type, () => sizeWaiting({ all: true }));

/// An example's entry in the list: its name, whether it is 2D or 3D (unless the name says),
/// its nodes and, when known, the memory it needs.
function labelExample(option, size) {
  const title = exampleTitle(option.value);
  const parts = [/\b[23]D\b/.test(title) ? title : `${title} ${size.points[1] === 1 ? "2D" : "3D"}`, `${formatCount(size.nodes)} nodes`];
  if (size.memory != null) parts.push(formatBytes(size.memory));
  option.textContent = parts.join(" · ");
}

/// Whether an example just set up plays by itself: a small one (2D, or under
/// AUTOPLAY_CELL_STEPS), in this browser, unless the visitor prefers reduced motion or the
/// page was opened with ?autoplay=0. The server's runs are shared: none starts unasked.
function playsItself(info) {
  if (params.get("autoplay") === "0" || reducedMotion.matches || state.compute !== "browser") return false;
  const [nx, ny, nz] = info.points;
  return ny === 1 || nx * ny * nz * info.steps < AUTOPLAY_CELL_STEPS;
}

/// Examples asked for so far: only the latest one chosen is set up, whichever arrives last.
let exampleLoads = 0;

async function loadExample(file) {
  const ticket = ++exampleLoads;
  state.autoplay = null;
  forgetLink();
  // One the visitor opened: its text is here, and its model files.
  if (file.startsWith(OPENED)) {
    useFiles(filesOf(file), { replace: true });
    return useConfiguration(file.slice(OPENED.length), opened.get(file).text);
  }
  let toml;
  try {
    const response = await fetch(`examples/${file}`);
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    toml = await response.text();
  } catch (e) {
    if (ticket === exampleLoads) showError(`The example ${file} didn't load (${e.message ?? e})`);
    return;
  }
  if (ticket !== exampleLoads) return;
  // Its text is the list's too, with the memory line's estimate of it once that comes.
  if (!examples.has(file)) examples.set(file, { text: toml, size: null });
  // The page's own example has its own model files, whatever the visitor opened before.
  useFiles([], { replace: true });
  useConfiguration(file, toml);
}

/// A configuration of its own, `toml` saved as `file` (an example's, or the visitor's): said
/// what it is, edited from scratch, and set up where its first snapshot looks.
function useConfiguration(file, toml, { setUp = true } = {}) {
  showDescription(toml);
  newConfiguration();
  nameCommands(file);
  editor().value = toml;
  fwi.resetTruth();
  state.linkWaits = setUp ? null : toml;
  setText(toml);
  if (setUp) load(toml, { fresh: true });
}

// ---------------------------------------------------------------------------- the visitor's files

/// The configurations the visitor opened, by their entries' values in the list of examples
/// (OPENED and the file's name): {text, files}, its model files a Map of name to bytes.
const OPENED = "opened:";
const opened = new Map();

/// Whether an entry in the list of examples is one of the page's own (not the visitor's).
const isExample = (option) => !option.value.startsWith(OPENED);

/// The model files a configuration names, or none if it doesn't read.
function named(text) {
  try {
    return modelFiles(text);
  } catch {
    return [];
  }
}

/// The visitor's model files for the entry `value` in the list of examples, as [name, bytes]
/// pairs: those opened with or for it if it is the visitor's own, none for the page's own
/// examples, which fetch theirs.
const filesOf = (value) => [...(opened.get(value)?.files ?? [])];

/// Makes `pairs` the visitor's model files (`replace`), or adds them, here and in the browser's
/// solver (the server's takes the page's: remote.js), and says which they are. Returns the
/// names whose bytes changed.
function useFiles(pairs, { replace = false } = {}) {
  const before = new Map(files.openedFiles());
  const after = new Map(replace ? [] : before);
  for (const [name, bytes] of pairs) after.set(name, bytes);
  const changed = [...new Set([...before.keys(), ...after.keys()])].filter((n) => before.get(n) !== after.get(n));
  if (changed.length) {
    files.forget();
    for (const [name, bytes] of after) files.open(name, bytes);
    if (state.compute === "browser") worker?.postMessage({ type: "open", files: replace ? [...after] : pairs, replace });
  }
  showOpened();
  return changed;
}

/// The plan, the memory line and the run follow model files the visitor changed (`changed`,
/// their names): a run set up (or being set up) from a configuration that names one is set up
/// again with them, and a configuration that couldn't be set up without them (nothing is) is
/// set up with them.
function followFiles(changed) {
  if (!changed.length) return;
  planText(editor().value, { again: true });
  if (state.dead) return;
  const setUp = state.loading ?? (state.info ? state.loaded : null);
  if (setUp === null) return load(editor().value);
  if (named(setUp).some((name) => changed.includes(name))) load(setUp, { fresh: state.loading !== null && state.fresh });
}

/// Files the visitor opened or dropped: model files (.npy) kept by the names the configuration
/// gives them (a file called vp.npy is the one it names …/vp.npy), for the plan and the solver
/// here or on the server, with that configuration (an example's own files come back with it);
/// then a configuration (.toml), the last if several, set up as an example is, under "Yours" in
/// the list. Model files it doesn't name, and other files, are said and left.
async function openFiles(list) {
  const all = [...list];
  const tomls = all.filter((f) => /\.toml$/i.test(f.name));
  const npys = all.filter((f) => /\.npy$/i.test(f.name));
  const toml = tomls.at(-1);
  const text = toml ? await toml.text() : null;
  const names = named(text ?? editor().value);
  const given = [];
  const unnamed = [];
  for (const f of npys) {
    const as = names.filter((n) => n.split("/").pop() === f.name);
    if (!as.length) {
      unnamed.push(f.name);
      continue;
    }
    const bytes = new Uint8Array(await f.arrayBuffer());
    for (const name of as) given.push([name, bytes]);
  }
  const left = all.filter((f) => !tomls.includes(f) && !npys.includes(f)).map((f) => f.name);
  const notes = [];
  if (left.length) notes.push(`${listNames(left)}: not a configuration (.toml) or a model file (.npy)`);
  if (unnamed.length) notes.push(`${listNames(unnamed)}: left, as the configuration names no model file by that name`);
  if (notes.length) showError(`Opened, with a word: ${notes.join("; ")}`);
  if (text !== null) {
    forgetLink();
    return openConfiguration(toml.name, text, given);
  }
  if (!given.length) return;
  // Kept with the visitor's configuration shown, to come back with it.
  const record = opened.get($("#example").value);
  for (const [name, bytes] of given) record?.files.set(name, bytes);
  followFiles(useFiles(given));
}

/// The visitor's configuration, `text` from the file `name`, with the model files `given` with
/// it: chosen in the list, under "Yours", and set up. Files it names that the visitor opened
/// before (for it, or for the configuration shown) are its too: an edited copy opened alone
/// keeps them. Not `setUp`, it waits for Apply.
function openConfiguration(name, text, given, { setUp = true } = {}) {
  const value = `${OPENED}${name}`;
  const names = named(text);
  const before = [...filesOf(value), ...files.openedFiles()].filter(([n]) => names.includes(n));
  opened.set(value, { text, files: new Map([...before, ...given]) });
  const select = $("#example");
  let yours = select.querySelector("optgroup.yours");
  if (!yours) {
    yours = el("optgroup", { className: "yours", label: "Yours" });
    select.append(yours);
  }
  if (![...yours.children].some((o) => o.value === value)) yours.append(el("option", { value, textContent: name }));
  select.value = value;
  // A new configuration: the plan of the one before goes with its files' meaning.
  state.plan = null;
  exampleLoads += 1;
  useFiles(filesOf(value), { replace: true });
  useConfiguration(name, text, { setUp });
}

// ---------------------------------------------------------------------------- a link's configuration

/// The configuration the page's address carried as it loaded (editor.js's `linked`), read
/// while the solver starts; taken by the first set-up.
let linkRead = null;

/// The name a configuration opened from a link goes by: under "Yours" in the list, and the
/// commands' file.
const SHARED = "shared.toml";

/// Opens the configuration the page's address carried, as the page's first: whether it did.
/// One that can't be read is refused in words, said again once the example set up in its
/// place is (`state.notice`), and taken out of the address.
async function openLink() {
  // The latest read: a link pasted while the page started took the place of the one read as
  // it loaded (the `hashchange` below), even while this one was being read.
  let read, link;
  do {
    read = linkRead;
    link = await read;
  } while (read !== linkRead);
  linkRead = null;
  if (!link) return false;
  if (link.error) {
    refuseLink(link.error);
    return false;
  }
  openShared(link.text);
  return true;
}

function refuseLink(why) {
  state.notice = `The link's configuration wasn't opened: ${why}. The example in the list is set up instead`;
  showError(state.notice);
  forgetLink();
}

/// A configuration from a link, set up as an opened file is (`openConfiguration`): listed
/// under "Yours" and chosen, edited from scratch, and set up where it looks. On a run
/// server's page too, as set up there is planned on the page and asks nothing of the server
/// until Run (remote.js's `load`), unless the page can't plan it (`serverDecides`): that one
/// the server would set up, paused, to show it, so it waits for Apply, as an edit does.
/// Whoever sent the link chose its size, not whoever opens it, and a run set up there takes
/// the server's memory, which other people's runs share (short of it, the server lets their
/// finished runs' wavefields go first), so nothing is asked of the server until the visitor
/// asks. It stays in the address, so a reload opens it again.
async function openShared(text) {
  if (state.compute !== "server") return openConfiguration(SHARED, text, []);
  // Shown first, with the model files the visitor opened for it, which its plan takes.
  openConfiguration(SHARED, text, [], { setUp: false });
  const ticket = exampleLoads;
  state.linkPlanning = text;
  markEdited();
  // Anything put in its place since (an example, a file, Apply, another link) or an edit
  // has the last word.
  const current = () => ticket === exampleLoads && editor().value === text;
  const waits = await serverDecides(text, () => !current());
  if (state.linkPlanning === text) state.linkPlanning = null;
  if (waits || !current()) return markEdited();
  load(text, { fresh: true });
}

/// Whether the page can't plan `text` though it may run (config.js's `planned`, its error's
/// `fallback`): model files too large for its WebAssembly, or layers that are unphysical under
/// spheres that may hide them. A run server's page would set such a configuration up on the
/// server to show it (remote.js's `setUpToShow`). Any other refusal is said by the set-up, as
/// in the browser. The plan and the survey it makes are planned()'s next, not made again.
async function serverDecides(text, abandoned) {
  try {
    (await planned(text, await files.all(modelFiles(text)), { abandoned })).free();
    return false;
  } catch (e) {
    return Boolean(e?.fallback);
  }
}

// A link pasted over the page's own address changes only its hash: no reload, so it is opened
// here. The page's own changes to the hash (Copy link) go through replaceState, which fires
// nothing. While the page starts, before the first set-up has opened what the address
// carried (`linkRead` is still to be taken), the new one is read for it to open instead:
// opened here, it would be set up before the solver is there, and the first set-up would
// then take it for an example, out of the address.
addEventListener("hashchange", async () => {
  if (linkRead) {
    linkRead = linked();
    return;
  }
  const link = await linked();
  if (!link) return;
  if (link.error) {
    showError(`The link's configuration wasn't opened: ${link.error}`);
    forgetLink();
  } else {
    openShared(link.text);
  }
});

/// Says which model files are the visitor's, and offers to forget them.
function showOpened() {
  const mine = files.openedFiles().map(([name]) => name);
  $("#opened").hidden = !mine.length;
  $("#opened-names").textContent = `Your model files: ${listNames(mine)}`;
  $("#opened-names").title = mine.join("\n");
}

// Forgotten: the configuration's model files are the page's to fetch again (or found missing).
$("#forget-files").addEventListener("click", () => {
  opened.get($("#example").value)?.files.clear();
  followFiles(useFiles([], { replace: true }));
});
$("#open-button").addEventListener("click", () => $("#open-files").click());
$("#open-files").addEventListener("change", (e) => {
  openFiles(e.target.files);
  e.target.value = "";
});
// Files dragged anywhere over the page: dropped, they are opened (not shown by the browser in
// the page's place).
let dragging = 0;
const carriesFiles = (e) => [...(e.dataTransfer?.types ?? [])].includes("Files");
document.addEventListener("dragenter", (e) => {
  if (!carriesFiles(e)) return;
  e.preventDefault();
  dragging += 1;
  $("#drop").hidden = false;
});
document.addEventListener("dragover", (e) => {
  if (carriesFiles(e)) e.preventDefault();
});
document.addEventListener("dragleave", (e) => {
  if (!carriesFiles(e)) return;
  dragging = Math.max(0, dragging - 1);
  if (!dragging) $("#drop").hidden = true;
});
document.addEventListener("drop", (e) => {
  if (!carriesFiles(e)) return;
  e.preventDefault();
  dragging = 0;
  $("#drop").hidden = true;
  openFiles(e.dataTransfer.files);
});

/// Says what a configuration is and what to look for in its run, from the comments it starts
/// with (`describe`).
function showDescription(text) {
  let d = { about: "", look_for: null };
  try {
    d = describe(text);
  } catch {} // without the page's WebAssembly, nothing
  $("#example-description").textContent = d.about;
  $("#example-look").hidden = !d.look_for;
  $("#example-look-text").textContent = d.look_for ?? "";
  // Under the section: whole where the gather is beside it, and on a phone its first clause
  // alone, the whole in the sidebar under the pictures (style.css).
  const look = d.look_for ?? "";
  const first = look.split(/[;.](?:\s|$)/)[0];
  $("#section-look").hidden = !d.look_for;
  $("#section-look-text").textContent = first;
  $("#section-look-rest").textContent = look.slice(first.length);
}

/// Puts a configuration in the editor and has everything that follows it catch up.
function setText(text) {
  editor().value = text;
  edited();
}

/// The configuration has changed: the form, the memory, the commands and the inversion's memory
/// follow it, at once for small changes and after a pause in typing.
let following;
function edited({ wait = 0 } = {}) {
  clearTimeout(following);
  // Without the page's WebAssembly nothing follows the text.
  if (state.dead === "page") return;
  const run = () => {
    const text = editor().value;
    followText(text);
    planText(text);
    refreshForm(text);
    markEdited();
    refreshPlan();
    fwi.estimateFwi();
  };
  if (wait) following = setTimeout(run, wait);
  else run();
}

/// Shows Apply and Revert while the configuration would run differently from the one set up
/// (or being set up; with nothing set up yet, while there is one). An edit to [inversion]
/// alone changes nothing to apply: the FWI tab reads the text as it is. With nothing ever set
/// up there is nothing to revert to. A link's configuration waiting on a run server's page
/// says why it waits, and one being planned to find out whether it must shows nothing yet.
function markEdited() {
  $("#changes").hidden = state.linkPlanning === editor().value || sameRun(editor().value, state.loading ?? state.loaded ?? "");
  writeText($("#changes-said"), state.linkWaits === editor().value ? "From a link, not set up yet" : "Edited, not applied yet");
  $("#revert").hidden = state.loaded === null;
}

/// The example and file name the page shows, which go with the configuration it sets up.
const shownAs = () => ({ example: $("#example").value, file: $("#command-file").value });

/// Whether two configurations run the same forward simulation.
function sameRun(a, b) {
  if (a === b) return true;
  try {
    return forwardPart(a) === forwardPart(b);
  } catch {
    return false; // not TOML
  }
}

/// Plans were asked for so far: only the latest is shown.
let plans = 0;

/// Plans `text` on this thread (config.js's plan, allocating nothing, however large): its model
/// files from files.js, the visitor's or fetched beside the examples. The plan, or why there is
/// none, is `state.plan` ({text, plan} or {text, error}), the latest asked for; the memory
/// line shows it. The same text is planned once, unless `again` (the visitor's files changed).
async function planText(text, { again = false } = {}) {
  const ticket = ++plans;
  if (again || state.plan?.text !== text) {
    // Said while its model files are fetched (in the same task when there is nothing to fetch,
    // so never drawn then); the plan before stays, dimmed.
    if (state.plan?.text !== text && state.plan?.text.trim() && !$("#memory").hidden) {
      $("#memory").dataset.pending = true;
      $("#memory-total").textContent = "Memory: planning, once its model files arrive…";
    }
    let planned;
    try {
      planned = { text, plan: plan(text, await files.all(modelFiles(text))) };
    } catch (e) {
      planned = { text, error: String(e?.message ?? e) };
    }
    if (ticket !== plans) return;
    state.plan = planned;
  }
  showPlanned();
  // On the server, measured against what it has available now.
  if (state.compute === "server") {
    await askServerInfo();
    if (ticket === plans) showPlanned();
  }
}

/// `GET /api/info` asked for so far: only the latest answer is kept.
let infos = 0;

/// Asks the run server again what it says of itself (`state.serverInfo`): the memory it has
/// available now, and its finished runs' speeds, which time the Plan tab's server profiles.
/// An answer asked for before another is dropped when it comes after it, as it would take a
/// run's speed away again; one that fails keeps what the page had.
async function askServerInfo() {
  const ticket = ++infos;
  const info = await serverInfo();
  if (info && ticket === infos) state.serverInfo = info;
}

/// The memory line, from the plan: what the run would hold in this browser (as set-up counts
/// it, against its limit), or on the server (all of it, against what the server has available);
/// or why it can't be planned.
function showPlanned() {
  const planned = state.plan;
  // The Settings tab's accuracy badge follows the plan as the memory line does.
  showAccuracy();
  $("#memory").dataset.pending = false;
  if (!planned || !planned.text.trim()) return void ($("#memory").hidden = true);
  if (planned.error) {
    showMemory($("#memory"), null, planned.error);
    return refreshPlan();
  }
  const memory =
    state.compute === "server"
      ? { ...planned.plan.memory.run, limit: state.serverInfo?.available ?? null, where: "server" }
      : browserMemory(planned.plan);
  showMemory($("#memory"), memory, null);
  refreshPlan();
  // An example's own text, whose memory the list can't give without its model files: kept
  // for it, sized yet or not (the first example set up is planned before the list is sized),
  // when planned from its own files, not the visitor's.
  const example = examples.get($("#example").value);
  if (example?.text === planned.text && !named(planned.text).some((name) => files.opened(name))) {
    example.peak = memory.peak;
    if (example.size) {
      example.size.memory ??= example.peak;
      labelExample($("#example").selectedOptions[0], example.size);
    }
  }
}

/// Sets `toml` up. A `fresh` configuration (an example chosen) is looked at where its first
/// snapshot looks; otherwise the view stays as it was, through the first source.
function load(toml, { fresh = false } = {}) {
  if (state.dead) return;
  state.runAfterLoad = false;
  state.autoplay = null;
  state.fresh = fresh;
  // What is set up now is the latest word: an example still on its way is dropped.
  exampleLoads += 1;
  // Nothing is set up until the solver says so: no run to resume or run again meanwhile.
  setInfo(null);
  state.step = state.totalSteps = 0;
  state.done = false;
  $("#run").textContent = "Run";
  state.loading = toml;
  state.loadingAs = shownAs();
  state.linkWaits = null;
  markEdited();
  // The pictures of the run before go with it, set-up or not, their scale and their replay.
  clearPictures();
  draw();
  $("#run").disabled = true;
  setStatus("busy", "Setting up");
  // The browser's inversion was of the configuration before: it goes, as the server's does
  // when its solver sets another up.
  state.lead = "run";
  if (state.compute === "browser") dropInverter({ cleared: true });
  // A run that wants another number of threads gets a worker of its own (D13). The worker
  // takes messages before it is ready, so the set-up goes to it at once.
  const threads = state.compute === "browser" ? threadsFor(toml) : null;
  if (threads !== null && threads !== state.workerThreads) {
    useSolver("browser", threads);
    state.respawned = true;
    sendLive();
    // What the one before was asked and hadn't answered, asked again.
    fwi.estimateFwi();
  }
  // The run is named after the Plan tab's file, as the command line would name it.
  worker.postMessage({ type: "load", toml, name: `${stem()}.toml` });
}

/// The threads line: the solver's threads, and the cores it might have had if fewer.
function showThreads(threads, { isolated, server }) {
  const out = $("#stat-threads");
  out.textContent = server
    ? `${threads} on the server`
    : !isolated
      ? "1 (page not isolated)"
      : threads < cores && !askedThreads
        ? `${threads} of ${cores}`
        : `${threads}`;
  out.title =
    !server && isolated && threads < cores && !askedThreads
      ? "A run this small steps faster on fewer threads: handing its parts between threads costs more than they gain"
      : "";
}

/// Fills the list of runs on the server, to attach to, showing the one the page is on; and
/// what is under it.
let listings = 0;
let runsListed = [];
async function refreshRuns() {
  const select = $("#server-runs");
  const ticket = ++listings;
  try {
    // Those set up: one still taking its model files has nothing to show yet.
    const runs = (await listRuns()).filter((r) => r.info);
    if (ticket !== listings) return;
    runsListed = runs;
    const count = runs.length ? `${runs.length} run${runs.length === 1 ? "" : "s"} on the server` : "No runs on the server";
    select.replaceChildren(el("option", { value: "", textContent: count }), ...runs.map((r) => el("option", { value: r.id })));
    labelRuns();
    const shown = runs.find((r) => r.id === state.listed) ?? null;
    select.value = shown?.id ?? "";
    showServerRun(shown);
  } catch (e) {
    showError(`Listing the server's runs: ${e.message}`);
  }
}

/// Words for each run in the list (remote.js's `runLabel`) that fit it as it is drawn now: in
/// its font, in what the closed select shows of its text, its width less its padding and 20 px
/// of Chromium's own (the text starts 4 px further in, and the arrow keeps 16: measured from
/// pixels, 36 px in all with its padding), and 4 px to spare; while it isn't drawn (another
/// tab), the room of the sidebar's on a laptop (288 px wide), the narrowest it is drawn.
function labelRuns() {
  const select = $("#server-runs");
  const style = getComputedStyle(select);
  const ctx = document.createElement("canvas").getContext("2d");
  ctx.font = style.font;
  const padding = parseFloat(style.paddingLeft) + parseFloat(style.paddingRight);
  const room = (select.clientWidth || 288) - padding - 24;
  const width = (text) => ctx.measureText(text).width;
  for (const r of runsListed) {
    const option = [...select.options].find((o) => o.value === r.id);
    if (option) option.textContent = runLabel(r, room, width);
  }
}

/// Under the list, the run it shows once that has ended: whether it has its results only (the
/// server let its wavefield go, for memory or by a restart), its files to download, and Delete.
/// Not one a restart interrupted before anyone started it: it has no results and no files, and
/// the server forgets it in its time, as it does one set up and never started.
async function showServerRun(r) {
  const box = $("#server-run");
  box.hidden = !r || !ENDED.has(r.phase) || !r.started;
  if (box.hidden) return void (box.dataset.key = "");
  Object.assign(box.dataset, { id: r.id, name: r.name.replace(/\.toml$/, "") });
  $("#server-run-note").hidden = r.live;
  // Its outputs, listed again only when what they can be has changed.
  const key = `${r.id} ${r.phase}`;
  if (box.dataset.key === key) return;
  box.dataset.key = key;
  $("#server-run-summary").textContent = "Outputs";
  $("#server-run-files").replaceChildren();
  try {
    const outputs = await listOutputs(r.id);
    if (box.dataset.key !== key) return;
    const bytes = outputs.reduce((sum, f) => sum + f.bytes, 0);
    $("#server-run-summary").textContent = `Outputs: ${outputs.length} file${outputs.length === 1 ? "" : "s"}, ${formatBytes(bytes)}`;
    $("#server-run-files").replaceChildren(
      ...outputs.map((f) =>
        el("li", {}, [
          el("a", { href: outputUrl(r.id, f.path), download: f.path.split("/").at(-1), textContent: f.path }),
          el("span", { className: "hint", textContent: formatBytes(f.bytes) }),
        ]),
      ),
    );
  } catch (e) {
    box.dataset.key = "";
    showError(`Listing the run's outputs: ${e.message}`);
  }
}

// ---------------------------------------------------------------------------- tabs

/// Shows the tab `name`: the one tab of the list that Tab stops at (the arrow keys move
/// between them, as in any tab list).
function showTab(name) {
  for (const tab of document.querySelectorAll('[role="tab"]')) {
    tab.setAttribute("aria-selected", tab.dataset.tab === name);
    tab.tabIndex = tab.dataset.tab === name ? 0 : -1;
  }
  for (const panel of document.querySelectorAll(".tab-panel")) panel.hidden = panel.dataset.panel !== name;
  // The layout by tab (style.css) reads this, not the tabs through `:has()`: see there.
  $("main").dataset.tab = name;
  if (name === "plan") refreshPlan();
  if (name === "fwi") fwi.estimateFwi();
  try {
    localStorage.setItem("vibe-rations.tab", name);
  } catch {}
}

for (const tab of document.querySelectorAll('[role="tab"]')) {
  tab.addEventListener("click", () => showTab(tab.dataset.tab));
}
// Left and Right (round from either end), Home and End: the tab there, focused and shown.
$('[role="tablist"]').addEventListener("keydown", (e) => {
  const tabs = [...document.querySelectorAll('[role="tab"]')];
  const at = tabs.indexOf(document.activeElement);
  const to = { ArrowRight: at + 1, ArrowLeft: at - 1, Home: 0, End: tabs.length - 1 }[e.key];
  if (at < 0 || to === undefined) return;
  e.preventDefault();
  const tab = tabs[(to + tabs.length) % tabs.length];
  tab.focus();
  showTab(tab.dataset.tab);
});

// ---------------------------------------------------------------------------- view

/// The view of a run set up: a `fresh` one (an example) where its first snapshot of a plane
/// looks, or without one on the x–z plane; otherwise on the plane chosen before. Either way
/// through the first source unless the snapshot says where.
function setupView(info, { fresh = false } = {}) {
  const look = fresh ? firstLook(state.loaded) : null;
  if (look) {
    setField(look.field);
    setPlane(look.plane);
  } else if (fresh) {
    setPlane("xz");
  }
  // A 2D run is the x–z plane: the planes across y are a node thick, there is no position to
  // choose along y, and vy is SH, which only a force along y drives.
  const flat = info.points[1] === 1;
  for (const plane of ["yz", "xy"]) $(`input[name="plane"][value="${plane}"]`).closest("label").hidden = flat;
  // The box needs a third dimension, and WebGL2.
  $("#plane-3d").hidden = flat || !sections.boxes;
  // Not a lone "xz" bar the width of the sidebar: the plane, said.
  $("#planes").hidden = flat;
  $("#plane-2d").hidden = !flat;
  if (flat || (state.view.plane === "3d" && !sections.boxes)) setPlane("xz");
  // What the picture shows stays across runs; a browser that kept the radios' state on a
  // reload is set back to the page's.
  $(`input[name="picture"][value="${state.view.picture}"]`).checked = true;
  $(`input[name="model-parameter"][value="${state.view.parameter}"]`).checked = true;
  syncPictureControls();
  $("#field-vy .sh").hidden = !flat;
  $("#field-vy").title = flat ? "SH: motion across the plane, zero unless a force along y drives it" : "";
  const source = info.sources[0]?.position ?? [0, 0, 0];
  // Through the source along the plane's normal; in 3D, the slices through the source.
  const nodeOf = (a) => Math.min(info.points[a] - 1, Math.max(0, Math.round(source[a] / info.spacing[a])));
  state.view.at = [0, 1, 2].map(nodeOf);
  state.view.index =
    look && look.plane === state.view.plane ? look.index : state.view.plane === "3d" ? 0 : nodeOf(NORMAL_AXIS[state.view.plane]);
  const gather = $("#gather-component");
  gather.replaceChildren(
    ...info.components.map((c) => el("option", { value: c, textContent: flat && c === "vy" ? "vy (SH)" : c })),
  );
  state.view.gather = info.components.includes(state.view.field) ? state.view.field : info.components[0] ?? null;
  gather.value = state.view.gather ?? "";
  gather.disabled = !state.view.gather;
  $("#gather-panel").hidden = info.receivers < 2;
  updatePositionSlider();
}

/// Where a configuration's first snapshot of a plane on the grid looks, {field, plane,
/// index}, or null: how an example says what to watch.
function firstLook(text) {
  let snapshots;
  try {
    snapshots = readSettings(text ?? "").snapshots;
  } catch {
    return null;
  }
  const first = snapshots.find((s) => s.index !== null && UNITS[s.field] && NORMAL_AXIS[s.plane] !== undefined);
  return first ? { field: first.field, plane: first.plane, index: first.index } : null;
}

/// Shows `field` as the one chosen, and views it.
function setField(field) {
  state.view.field = field;
  $(`input[name="field"][value="${field}"]`).checked = true;
}

/// Shows `plane` as the one chosen, and views it.
function setPlane(plane) {
  state.view.plane = plane;
  $(`input[name="plane"][value="${plane}"]`).checked = true;
}

/// The position slider for a plane, or the three slices' for the 3D view, as the view has
/// them, with what each is in metres.
function updatePositionSlider() {
  const info = state.info;
  const box = state.view.plane === "3d";
  $("#position-field").hidden = !info || info.points[1] === 1 || box;
  $("#slices-field").hidden = !info || !box;
  // |v| alone has no slices to move.
  $("#slice-sliders").hidden = boxShows() === "volume";
  syncMoveSource();
  $("#box-hint").hidden = !info || !box || moving();
  $("#box-hint").textContent = boxShows() === "volume" ? BOX_HINT.volume : BOX_HINT.slices;
  $("#section").tabIndex = box ? 0 : -1;
  if (!info) return;
  const name = (a) => (a === 2 ? "depth" : "xyz"[a]);
  if (box) {
    for (const a of [0, 1, 2]) {
      const slider = $(`#at-${"xyz"[a]}`);
      slider.max = info.points[a] - 1;
      state.view.at[a] = Math.min(state.view.at[a], info.points[a] - 1);
      slider.value = state.view.at[a];
      sliderSays(slider, `${name(a)} ${formatLength(state.view.at[a] * info.spacing[a])}`);
    }
    return;
  }
  const axis = NORMAL_AXIS[state.view.plane];
  const slider = $("#position");
  slider.max = info.points[axis] - 1;
  state.view.index = Math.min(state.view.index, info.points[axis] - 1);
  slider.value = state.view.index;
  sliderSays(slider, `${["x", "y", "z"][axis]} = ${formatLength(state.view.index * info.spacing[axis])}`);
}

/// Shows what a slider's position means beside it (its `-label` output), and says the same to
/// a screen reader, which would otherwise read a node's number.
function sliderSays(slider, text) {
  $(`#${slider.id}-label`).textContent = text;
  slider.setAttribute("aria-valuetext", text);
}

/// What the solver sends values of: the section's field, plane and position (or, in 3D, the
/// node the slices go through), and the gather's component, none while its panel is hidden (a
/// run with fewer than two receivers). How they are coloured, and how the box is turned, is
/// the page's.
function sendView() {
  const { field, plane, index, at } = state.view;
  const gather = $("#gather-panel").hidden ? null : state.view.gather;
  worker.postMessage({ type: "view", view: { field, plane, index, at: [...at], show: boxShows(), gather } });
}

/// What a 3D view's box shows: as the view says, but slices alone while it shows the model,
/// which lies on the slices (no |v| in the volume to hide it).
const boxShows = () => (state.view.picture === "model" ? "slices" : state.view.show);

/// The picture's controls as the view has it: while it shows the model, the model's parameter
/// in place of the field, and in 3D nothing to choose but where the slices are.
function syncPictureControls() {
  const model = state.view.picture === "model";
  $("#parameter-field").hidden = !model;
  $("#field-field").hidden = model;
  $("#box-show-field").hidden = model;
}

/// Live pictures as the switch says, and none while the page can't be seen: the run goes on,
/// in longer chunks (on the server, headless), and the pictures come back with the page.
function sendLive() {
  worker?.postMessage({ type: "live", on: $("#live").checked && !document.hidden });
}

/// An example that would have played by itself while the page was hidden plays once it is
/// seen, if it is still the run set up, at its first step, and nothing else was asked since.
function playWhenSeen() {
  const waiting = state.autoplay;
  if (document.hidden || waiting == null) return;
  state.autoplay = null;
  if (waiting === state.setups && state.info && state.loading === null && state.step === 0 && !state.running) ask("run");
}

for (const input of document.querySelectorAll('input[name="field"]')) {
  input.addEventListener("change", () => {
    state.view.field = input.value;
    sendView();
  });
}

for (const input of document.querySelectorAll('input[name="plane"]')) {
  input.addEventListener("change", () => {
    state.view.plane = input.value;
    if (state.info && input.value !== "3d") {
      const axis = NORMAL_AXIS[input.value];
      const source = state.info.sources[0]?.position ?? [0, 0, 0];
      state.view.index = Math.round(source[axis] / state.info.spacing[axis]);
    }
    updatePositionSlider();
    sendView();
  });
}

for (const input of document.querySelectorAll('input[name="picture"]')) {
  input.addEventListener("change", () => {
    const shows = boxShows();
    state.view.picture = input.value;
    syncPictureControls();
    updatePositionSlider();
    // In 3D the model shows on slices, which |v| alone hasn't got: the solver sends them.
    if (state.view.plane === "3d" && boxShows() !== shows) sendView();
    drawSection();
  });
}

for (const input of document.querySelectorAll('input[name="model-parameter"]')) {
  input.addEventListener("change", () => {
    state.view.parameter = input.value;
    drawSection();
  });
}

for (const input of document.querySelectorAll('input[name="show"]')) {
  input.addEventListener("change", () => {
    state.view.show = input.value;
    updatePositionSlider();
    sendView();
  });
}

for (const slider of document.querySelectorAll("#slice-sliders input")) {
  slider.addEventListener("input", () => {
    state.view.at[Number(slider.dataset.axis)] = Number(slider.value);
    updatePositionSlider();
    sendView();
  });
}

$("#position").addEventListener("input", (e) => {
  state.view.index = Number(e.target.value);
  updatePositionSlider();
  sendView();
});

$("#gain").addEventListener("input", (e) => {
  state.view.gain = 2 ** Number(e.target.value);
  sliderSays(e.target, `×${formatGain(state.view.gain)}`);
  // The section and the gather are recoloured here; the inversion's pictures are the solver's.
  fwi.lookChanged();
  draw();
});

$("#gather-component").addEventListener("change", (e) => {
  state.view.gather = e.target.value;
  sendView();
});

// ---------------------------------------------------------------------------- controls

$("#example").addEventListener("change", (e) => loadExample(e.target.value));
$("#apply").addEventListener("click", () => {
  showDescription(editor().value);
  load(editor().value);
});
$("#revert").addEventListener("click", () => {
  // Nothing was ever set up (the button is hidden then): nothing to go back to.
  if (state.loaded === null) return;
  // Back to the run set up, with the example and file name it came with. The FWI tab's edits
  // to [inversion] stay: they were never shown as waiting to be applied.
  let text = state.loaded;
  try {
    text = withInversionOf(state.loaded, editor().value);
  } catch {} // the text being edited isn't TOML: there is no inversion in it to keep
  if (state.loadedAs) {
    // Another configuration's model files come back with it.
    if (state.loadedAs.example !== $("#example").value) useFiles(filesOf(state.loadedAs.example), { replace: true });
    $("#example").value = state.loadedAs.example;
    $("#command-file").value = state.loadedAs.file;
  }
  showDescription(text);
  setText(text);
  // After a set-up that failed nothing is set up: set the last one that worked up again.
  if (!state.info && state.loading === null) load(state.loaded);
});
$("#reset").addEventListener("click", () => load(editor().value));
for (const input of document.querySelectorAll('input[name="compute"]')) {
  input.addEventListener("change", () => {
    if (!input.checked) return;
    state.running = false;
    setStatus("busy", "Switching the solver");
    useSolver(input.value, threadsFor(editor().value));
  });
}
$("#server-runs").addEventListener("focus", refreshRuns);
// Drawn wider or narrower (a phone turned, the tab shown), its words are fitted again.
new ResizeObserver(labelRuns).observe($("#server-runs"));
$("#live").addEventListener("change", sendLive);
document.addEventListener("visibilitychange", () => {
  sendLive();
  playWhenSeen();
});
// Going, the page has the server forget the run it set up and never started; a started one,
// running or paused, carries on without it (remote.js's `leave`; the browser's solver has none).
let left = false;
addEventListener("pagehide", () => (left = worker?.leave?.() ?? false));
// Brought back from the browser's back-forward cache, the page sets up again the run that went
// as it left.
addEventListener("pageshow", (e) => {
  if (e.persisted && left) load(state.loaded ?? editor().value);
  left = false;
});
$("#server-runs").addEventListener("change", (e) => {
  // The count says how many there are; the list goes on showing the run the page is on.
  if (!e.target.value) return void (e.target.value = state.listed ?? "");
  clearPictures();
  setStatus("busy", "Attaching");
  state.lead = "run";
  worker.postMessage({ type: "attach", id: e.target.value });
});
$("#server-run-delete").addEventListener("click", () => {
  const { id, name } = $("#server-run").dataset;
  if (id && confirm(`Delete the run “${name}” and all its results from the server? This can't be undone.`)) {
    worker.postMessage({ type: "delete", id });
  }
});
// The memory estimate, the form and the commands follow the configuration as it is typed.
editor().addEventListener("input", () => edited({ wait: 300 }));
$("#run").addEventListener("click", () => {
  // Each click asks for the opposite of the one before, at once: the solver's answers come
  // later, and two quick clicks must not both ask it to run. Run again sets the run up afresh
  // and runs it once it is.
  if (state.running) return ask("pause");
  if (!state.done) return ask("run");
  load(state.loaded);
  state.runAfterLoad = true;
});

// The play button over the section and the phone's run bar do what #run does, and follow
// what it reads and whether it can be pressed.
$("#play-overlay").addEventListener("click", () => $("#run").click());
$("#run-bar-play").addEventListener("click", () => $("#run").click());
new MutationObserver(syncRunControls).observe($("#run"), {
  childList: true,
  characterData: true,
  subtree: true,
  attributes: true,
  attributeFilter: ["disabled"],
});

function syncRunControls() {
  const run = $("#run");
  const label = run.textContent;
  const overlay = $("#play-overlay");
  // Not over a picture of the replay: Run, Space or the run bar resume from where the run is.
  overlay.hidden = run.disabled || state.running || state.done || replaying();
  overlay.setAttribute("aria-label", label);
  // Over the middle of the picture only before the run's first step; paused, the picture is
  // what was paused for, so the button keeps to its corner (style.css).
  overlay.toggleAttribute("data-paused", state.step > 0);
  const play = $("#run-bar-play");
  play.disabled = run.disabled;
  play.setAttribute("aria-label", label);
  $("#run-bar").dataset.show = state.running ? "pause" : state.done ? "again" : "play";
}

/// Asks the solver to run or pause; the answer to the latest request carries its id.
function ask(type) {
  // Asked for: an autoplay waiting for the page to be seen is overtaken.
  state.autoplay = null;
  // Running again: what went wrong before (a solver started again, say) is past, and the
  // picture is the run's own again, not one of its replay.
  if (type === "run") {
    clearError();
    if (state.scrub !== null || state.loop) {
      toLive();
      draw();
      updateProgress(state.progress);
    }
  }
  state.running = type === "run";
  state.asked = (state.requests += 1);
  // Asked to run, the button pauses (or, on a run server before its start, calls Run off), so
  // it says so at once, as the run bar's does: a run server makes the run at the first Run,
  // which takes seconds, and the button read "Run" meanwhile.
  if (type === "run") $("#run").textContent = "Pause";
  if (type === "run") state.lead = "run";
  // The first Run of a configuration on the server makes its run there, which takes a moment.
  if (type === "run" && state.compute === "server" && !state.runId && state.info) setStatus("busy", "Setting up");
  // The browser's inversion has a worker of its own: it stops after the unit under way.
  if (type === "run" && inverter && state.inverting) inverter.postMessage({ type: "stopInversion" });
  const until = type === "run" ? debug?.stop ?? undefined : undefined;
  if (until !== undefined) debug.stop = null;
  worker.postMessage({ type, id: state.asked, ...(until === undefined ? {} : { until }) });
  syncReplay();
  syncRunControls();
}
/// Whether Space does something of its own to what has the focus: types, ticks, presses or
/// opens it. A slider has no use for Space, so the scrubber clicked to go back through a
/// paused run still lets Space go on with it.
function spaceIsTaken(element) {
  if (element?.tagName === "INPUT") return element.type !== "range";
  return ["TEXTAREA", "SELECT", "BUTTON", "SUMMARY"].includes(element?.tagName);
}
document.addEventListener("keydown", (e) => {
  if (e.key === " " && !spaceIsTaken(document.activeElement)) {
    e.preventDefault();
    // A held key repeats: one toggle per press.
    if (!e.repeat && !$("#run").disabled) $("#run").click();
  }
});
/// A file name for the picture on the screen: what it shows and where.
function pictureName() {
  const { field, plane, index, at, show } = shown()?.view ?? state.view;
  const what = state.view.picture === "model" ? state.view.parameter : field;
  const where = plane === "3d" ? `3d_${at.join("_")}${show === "both" ? "_speed" : ""}` : `${plane}${index}`;
  return plane === "3d" && show === "volume" && state.view.picture !== "model" ? "speed_3d" : `${what}_${where}`;
}

/// What the section's file holds (export.js's Parts): the picture as the screen shows it, its
/// canvas drawn at `ratio` pixels per CSS pixel, with its title, time, scales and key.
function exportParts(ratio) {
  const style = getComputedStyle(document.documentElement);
  const css = (name) => style.getPropertyValue(name).trim();
  const canvas = $("#section");
  const box = canvas.getBoundingClientRect();
  const legends = ["#section-legend", "#volume-legend"]
    .map((id) => $(id))
    .filter((legend) => !legend.hidden)
    .map((legend) => ({
      bar: legend.querySelector(".bar"),
      // A label a narrow screen hides (style.css) keeps its tick alone, as there.
      ticks: [...legend.querySelectorAll(".ticks span")].map((span) => ({
        text: getComputedStyle(span).fontSize === "0px" ? "" : span.textContent,
        at: parseFloat(span.style.left) / 100,
      })),
      caption: legend.querySelector(".caption").textContent,
    }));
  return {
    title: $("#section-title").textContent,
    time: $("#section-time").textContent,
    picture: canvas,
    width: box.width,
    height: box.height,
    ratio,
    legends,
    key: $("#key").hidden ? [] : (state.key ?? []),
    look: { font: css("--font"), ink: css("--ink"), muted: css("--muted"), line: css("--line"), panel: css("--panel") },
  };
}

/// The picture as a PNG: drawn again at twice the CSS pixels at least (or the screen's, if
/// more; at most 4096 across), with its title, scales and key around it, then as before.
$("#download-section").addEventListener("click", () => {
  const width = $("#section").getBoundingClientRect().width;
  const ratio = Math.min(Math.max(2, window.devicePixelRatio || 1), 4096 / Math.max(width, 1));
  const file = atRatio(ratio, () => {
    drawSection();
    return render(exportParts(ratio));
  });
  drawSection();
  const step = shown()?.step ?? state.step;
  file.toBlob((blob) => download(blob, `${pictureName()}_${String(step).padStart(6, "0")}.png`));
});

/// Whether this browser records a canvas as video, and in what: WebM, VP9 or VP8.
const VIDEO = (() => {
  if (typeof MediaRecorder === "undefined" || !HTMLCanvasElement.prototype.captureStream) return null;
  return ["video/webm;codecs=vp9", "video/webm;codecs=vp8", "video/webm"].find((t) => MediaRecorder.isTypeSupported(t)) ?? null;
})();
$("#download-replay").hidden = !VIDEO;

/// Frames a second in the replay's video.
const FPS = 30;

/// Records the replay as a WebM: through its time evenly, as Loop plays it, each picture with
/// its title, scales and key as the PNG has them, at the screen's resolution; then back to the
/// picture that was shown. Given up, saying so, if the replay starts afresh meanwhile.
async function recordReplay() {
  const replay = state.replay;
  if (!VIDEO || state.recording || replay.length < 2) return;
  stopLoop();
  const was = state.scrub;
  const view = state.replayView;
  state.recording = true;
  syncReplay();
  const button = $("#download-replay");
  button.textContent = "Recording…";
  try {
    const ratio = window.devicePixelRatio || 1;
    const [first, last] = [replay.at(0).time, replay.last.time];
    const seconds = Math.min(8, Math.max(3, replay.length / 30));
    const frames = Math.round(seconds * FPS);
    // Every frame one size, the larger of the first's and the last's: the first may have no
    // scale yet (nothing to scale), and a later one's caption may wrap.
    scrubTo(replay.length - 1);
    const end = measure(exportParts(ratio))[1];
    scrubTo(0);
    const height = Math.max(end, measure(exportParts(ratio))[1]);
    const canvas = render(exportParts(ratio), { height });
    const stream = canvas.captureStream(0);
    const track = stream.getVideoTracks()[0];
    const recorder = new MediaRecorder(stream, { mimeType: VIDEO, videoBitsPerSecond: 8e6 });
    const chunks = [];
    recorder.ondataavailable = (e) => e.data.size && chunks.push(e.data);
    const stopped = new Promise((resolve) => (recorder.onstop = resolve));
    recorder.start();
    const t0 = performance.now();
    // The last picture held a moment, as the loop holds it.
    for (let k = 0; k <= frames + Math.round(0.6 * FPS); k++) {
      if (state.replayView !== view || state.running) break;
      const i = replay.find(first + Math.min(1, k / frames) * (last - first));
      if (i !== (state.scrub ?? replay.length - 1)) scrubTo(i);
      render(exportParts(ratio), { height, canvas });
      track.requestFrame();
      const wait = t0 + ((k + 1) * 1000) / FPS - performance.now();
      await new Promise((resolve) => setTimeout(resolve, Math.max(0, wait)));
    }
    recorder.stop();
    await stopped;
    track.stop();
    if (state.replayView !== view || state.running) return showError("The replay changed while it was being recorded: record it again once the run is paused or done");
    download(new Blob(chunks, { type: "video/webm" }), `${pictureName()}_replay.webm`);
  } catch (e) {
    showError(`The replay couldn't be recorded: ${e.message ?? e}`);
  } finally {
    state.recording = false;
    button.textContent = "Replay (WebM)";
    if (state.replayView === view && !state.running && replay.length) scrubTo(was === null ? replay.length - 1 : Math.min(was, replay.length - 1));
    syncReplay();
  }
}
$("#download-replay").addEventListener("click", recordReplay);
$("#download-traces").addEventListener("click", () => {
  if (state.view.gather) worker.postMessage({ type: "npy", component: state.view.gather });
});
new ResizeObserver(() => draw()).observe($("#views"));
// The block kept in view at the top (Apply and Revert, the error): fields focused or
// scrolled to stop below it (style.css, scroll-padding-top), not under it.
new ResizeObserver(() => {
  document.documentElement.style.setProperty("--pending", `${Math.ceil($(".pending").getBoundingClientRect().height)}px`);
}).observe($(".pending"));

// ---------------------------------------------------------------------------- drawing

function draw() {
  drawSection();
  drawGather();
  drawSpark();
  syncReplay();
}

/// The run's largest velocity over time under its numbers, a dot at the picture shown, and
/// what it says of the run's stability (energy.js).
function drawSpark() {
  const canvas = $("#energy");
  const { points, blewUp } = state.energy;
  const unstable = state.unstable;
  const style = getComputedStyle(document.documentElement);
  const colour = (name) => style.getPropertyValue(name).trim();
  const cursor = shown()?.time ?? points.at(-1)?.time ?? null;
  drawEnergy(canvas, points, {
    duration: state.info?.duration ?? 0,
    until: state.info?.sources_until ?? 0,
    ink: colour("--muted"),
    warn: colour("--warn"),
    shade: colour("--line"),
    cursor,
    from: unstable ? unstable.since : blewUp ? (points.at(-1)?.time ?? null) : null,
  });
  const now = points.at(-1)?.peak ?? 0;
  const top = Math.max(0, ...points.map((p) => p.peak));
  const flag = flagText(unstable, blewUp, now);
  writeText($("#energy-flag"), flag);
  canvas.setAttribute(
    "aria-label",
    points.length
      ? `The largest velocity over the run, on a logarithmic scale: ${formatPeak(now)} at ${points.at(-1).time.toFixed(2)} s, ${formatPeak(top)} at most.` +
          (flag ? ` ${flag}` : "")
      : "The largest velocity over the run: no run yet",
  );
}

function drawSection() {
  const { info } = state;
  const section = shown();
  // The view the values are of: with Live pictures off, a change of view draws nothing new,
  // and the section there is stays what it was. Its gain and colours are the page's own.
  const view = { ...state.view, ...section?.view };
  const canvas = $("#section");
  state.sectionBox = null;
  // No scale before there is a wavefield to scale, and no key without a picture.
  $("#section-legend").hidden = !(info && section?.clip > 0);
  $("#volume-legend").hidden = true;
  $("#key").hidden = !(info && section);
  // Nothing set up: no title for a picture there isn't, nor a time.
  if (!info) $("#section-title").textContent = "Wavefield";
  writeText($("#section-time"), info && section ? `t = ${section.time.toFixed(3)} s` : "");
  if (!info || !section) {
    showReadout();
    return clearCanvas(canvas);
  }
  if (view.plane === "3d" && (section.slices || section.volume)) return drawBoxView(canvas, info, view, section);
  const [nx, ny, nz] = info.points;
  const [dx, dy, dz] = info.spacing;
  const extents = { x: (nx - 1) * dx, y: (ny - 1) * dy, z: (nz - 1) * dz };
  const [h, v] = { xz: ["x", "z"], xy: ["x", "y"], yz: ["y", "z"] }[view.plane];
  const axis = NORMAL_AXIS[view.plane];
  const near = (p) => Math.abs(p[axis] / info.spacing[axis] - view.index) <= 1;
  const coord = { x: 0, y: 1, z: 2 };
  const markers = [
    ...info.receiver_positions.filter(near).map((p) => ({ x: p[coord[h]], y: p[coord[v]], kind: "receiver" })),
    ...info.sources.map((s) => s.position).filter(near).map((p) => ({ x: p[coord[h]], y: p[coord[v]], kind: "source" })),
  ];
  const aspect = aspectOf(extents[h], extents[v]);
  fitHeight(canvas, aspect);
  const clip = section.clip / view.gain;
  const model = underlayOf(section, view);
  const parameter = parameterOf(model, view);
  const picture = (parameter && modelPicture(model, parameter, rangeOf(info, parameter))) ?? {
    values: section.values,
    width: section.width,
    height: section.height,
    shade: model?.shade,
    clip,
    map: view.map,
    scale: "sqrt",
  };
  // The interfaces over the model or the wavefield, and over the model, where the absorbing
  // layers begin (the wavefield's shade shows them).
  const lines = view.picture !== "wavefield" && model ? interfaces(model, info) : [];
  const edges = parameter ? layerEdges(info, view.plane, model.width, model.height) : [];
  const box = plot(canvas, (pixels) => sections.draw(picture, pixels), {
    x: lengthAxis(extents[h], h === "z" ? "depth" : h),
    y: lengthAxis(extents[v], v === "z" ? "depth" : v),
    aspect,
    markers,
    overlay: (ctx, at) => {
      const look = outlineLook();
      strokeSegments(ctx, edges, model ?? {}, at, { ...look, dash: [5, 4] });
      strokeSegments(ctx, lines, model ?? {}, at, look);
    },
  });
  state.sectionBox = box && { ...box, along: [h, v], extents: [extents[h], extents[v]] };
  $("#section-legend").hidden = !(parameter || section.clip > 0);
  if (parameter) drawModelLegend(parameter, rangeOf(info, parameter));
  else if (section.clip > 0) drawLegend(view.field, clip, view.map);
  drawKey(info, markers, view.map, { parameter, interfaces: lines.length > 0, edges: edges.length > 0 });
  showReadout();
  $("#section-title").textContent = sectionTitle(info, view, parameter);
}

/// The model's parameter the section shows, if it shows the model and the solver sent it:
/// the one chosen, or vp where the solver sent no other (an older server). Null otherwise.
function parameterOf(model, view) {
  if (view.picture !== "model" || !model) return null;
  return model[view.parameter] ? view.parameter : "vp";
}

/// How the model's lines are drawn over a picture: in the page's ink on a halo of its panel's
/// colour, so they show over any colour of the map or the model.
function outlineLook() {
  const style = getComputedStyle(document.documentElement);
  const css = ([r, g, b, a]) => `rgb(${Math.round(r * 255)} ${Math.round(g * 255)} ${Math.round(b * 255)} / ${a})`;
  return { ink: css(colourOf(style.getPropertyValue("--ink").trim(), 0.9)), halo: css(colourOf(style.getPropertyValue("--panel").trim(), 0.55)) };
}

/// The grid's size in metres, [x, y, z], from its first node to its last.
const extentsOf = (info) => info.points.map((n, a) => (n - 1) * info.spacing[a]);

/// A 3D view's picture: the three slices of `frame` in a box turned as `state.camera` says,
/// |v| in its volume in front of them or alone, as the view shows, the axes' ticks along the
/// box's outline, and the sources and receivers where they are.
function drawBoxView(canvas, info, view, frame) {
  fitHeight(canvas, BOX_ASPECT);
  const p = prepare(canvas);
  if (!p) return;
  const { ctx, box, style, ink } = p;
  const extents = extentsOf(info);
  const narrow = box.width < 520;
  // Room around the box for the ticks' labels and the axes' names: the box fits inside
  // whichever way it is turned (box.js), so most of the time it leaves more.
  const room = narrow ? 38 : 58;
  const viewport = { left: room, top: 8, width: Math.max(1, box.width - 2 * room), height: Math.max(1, box.height - 8 - room) };
  const project = projection(extents, state.camera, viewport);
  const at = view.at.map((n, a) => n * info.spacing[a]);
  // The model under each slice, if the solver has sent all three; the model itself on them
  // while the view shows it.
  const models = frame.slices && SLICES.map((plane, a) => underlayFor(plane, view.at[a], frame.slices[plane]));
  const parameter = models?.every(Boolean) ? parameterOf(models[0], view) : null;
  const range = parameter && rangeOf(info, parameter);
  const slices =
    frame.slices &&
    Object.fromEntries(
      SLICES.map((plane, a) => {
        const slice = frame.slices[plane];
        const model = models[a];
        if (parameter) return [plane, { ...modelPicture(model, parameter, range), shade: null }];
        return [plane, { values: slice.values, width: slice.width, height: slice.height, shade: model?.shade }];
      }),
    );
  const volume = !parameter && frame.volume && { ...frame.volume, spacing: info.spacing, clip: frame.volume.clip / view.gain };
  const corners = sliceCorners(at, extents);
  const lines =
    view.picture !== "wavefield" && slices
      ? SLICES.flatMap((plane, a) => (models[a] ? onSlice(interfaces(models[a], info), corners[plane], models[a].width, models[a].height) : []))
      : [];
  const dpr = pixelRatio();
  const scene = {
    project,
    dpr,
    at,
    slices,
    volume,
    clip: parameter ? (range[1] - range[0]) / 2 : (frame.slices?.clip ?? 0) / view.gain,
    centre: parameter ? (range[0] + range[1]) / 2 : 0,
    map: parameter ? "model" : view.map,
    scale: parameter ? "linear" : "sqrt",
    ink: colourOf(style.getPropertyValue("--muted").trim(), 0.8),
    outline: colourOf(style.getPropertyValue("--ink").trim(), 0.9),
    lines,
    lineInk: colourOf(style.getPropertyValue("--ink").trim(), 0.85),
  };
  let image;
  try {
    image = sections.box(scene, [canvas.width, canvas.height]);
  } catch (e) {
    // No 3D here after all (a lost context, a slice too large): back to a plane, saying why.
    $("#plane-3d").hidden = true;
    showError(`The 3D view can't be drawn here (${e.message}): showing the x–z plane`);
    setPlane("xz");
    updatePositionSlider();
    sendView();
    return;
  }
  ctx.drawImage(image, 0, 0, box.width, box.height);
  const marks = [
    ...(info.receiver_positions ?? []).map((q) => ({ kind: "receiver", q })),
    ...info.sources.map((s) => ({ kind: "source", q: s.position })),
  ].map(({ kind, q }) => {
    const [x, y, near] = project.place(q);
    // Behind a slice, a mark is drawn faint: where it is, but not as if it were in front.
    const hit = slices && pick(project, [x, y], at);
    const faint = Boolean(hit) && project.place(hit.place)[2] > near + 1e-6 * project.reach;
    return { kind, x, y, faint };
  });
  boxAxes(ctx, project, style, ink, narrow);
  drawMarks(ctx, marks, style);
  state.sectionBox = { kind: "3d", project, at, nodes: [...view.at], slices: Boolean(slices) };
  $("#section-legend").hidden = !(parameter || frame.slices?.clip > 0);
  if (parameter) drawModelLegend(parameter, range);
  else if (frame.slices?.clip > 0) drawLegend(view.field, frame.slices.clip / view.gain, view.map);
  $("#volume-legend").hidden = !(volume?.clip > 0);
  if (volume?.clip > 0) drawVolumeLegend(volume.clip, view.map);
  drawKey(info, marks, view.map, { parameter, interfaces: lines.length > 0, edges: false });
  showReadout();
  $("#section-title").textContent = sectionTitle(info, view, parameter);
}

/// The axes of a 3D view: each along the edge of the box's outline that box.js picks, its
/// ticks pointing away from the box and labelled in one unit, as a section's are, its name
/// beyond them; a label that would touch one already drawn (at the corners where the axes
/// meet) is left out.
function boxAxes(ctx, project, style, ink, narrow) {
  const size = narrow ? 11 : 12;
  ctx.font = `${size}px ${style.getPropertyValue("--font").trim()}`;
  ctx.fillStyle = ink;
  ctx.strokeStyle = ink;
  ctx.lineWidth = 1;
  const taken = [];
  const touches = (b) => taken.some((t) => b.left < t.right + 3 && t.left < b.right + 3 && b.top < t.bottom + 3 && t.top < b.bottom + 3);
  const align = ([ox, oy]) => {
    ctx.textAlign = ox > 0.35 ? "left" : ox < -0.35 ? "right" : "center";
    ctx.textBaseline = oy > 0.35 ? "top" : oy < -0.35 ? "bottom" : "middle";
  };
  const boxOf = (label, x, y) => {
    const w = ctx.measureText(label).width;
    const left = ctx.textAlign === "left" ? x : ctx.textAlign === "right" ? x - w : x - w / 2;
    const top = ctx.textBaseline === "top" ? y : ctx.textBaseline === "bottom" ? y - size : y - size / 2;
    return { left, right: left + w, top, bottom: top + size };
  };
  for (const edge of axisEdges(project)) {
    if (!edge) continue;
    const a = edge.axis;
    const extent = project.extents[a];
    const [, , name, format] = lengthAxis(extent, a === 2 ? "depth" : "xyz"[a]);
    const [p, q] = edge.screen;
    const length = Math.hypot(q[0] - p[0], q[1] - p[1]);
    const [ox, oy] = edge.outward;
    align(edge.outward);
    let reach = 0;
    for (const t of roundTicks(0, extent, Math.max(2, Math.floor(length / 60)))) {
      const place = [...edge.ends[0]];
      place[a] = t;
      const [x, y] = project.place(place);
      ctx.beginPath();
      ctx.moveTo(x + ox, y + oy);
      ctx.lineTo(x + ox * 5, y + oy * 5);
      ctx.stroke();
      const [lx, ly] = [x + ox * 8, y + oy * 8];
      const label = format(t);
      const b = boxOf(label, lx, ly);
      if (touches(b)) continue;
      ctx.fillText(label, lx, ly);
      taken.push(b);
      reach = Math.max(reach, Math.abs(ox) * (b.right - b.left) + Math.abs(oy) * size);
    }
    // The axis's name beyond its labels and along its edge, turned no further than upright:
    // at the edge's middle, or where along it it touches no label (by another axis's corner).
    let angle = Math.atan2(q[1] - p[1], q[0] - p[0]);
    if (angle > Math.PI / 2) angle -= Math.PI;
    if (angle <= -Math.PI / 2) angle += Math.PI;
    const width = ctx.measureText(name).width;
    const [cos, sin] = [Math.abs(Math.cos(angle)), Math.abs(Math.sin(angle))];
    const [half, high] = [(width * cos + size * sin) / 2, (width * sin + size * cos) / 2];
    const away = reach + 10 + size / 2;
    const placeAt = (f) => {
      const [x, y] = [p[0] + (q[0] - p[0]) * f + ox * away, p[1] + (q[1] - p[1]) * f + oy * away];
      return { x, y, box: { left: x - half, right: x + half, top: y - high, bottom: y + high } };
    };
    const spot = [0.5, 0.35, 0.65, 0.2, 0.8].map(placeAt).find((s) => !touches(s.box)) ?? placeAt(0.5);
    ctx.save();
    ctx.translate(spot.x, spot.y);
    ctx.rotate(angle);
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.fillText(name, 0, 0);
    ctx.restore();
    taken.push(spot.box);
  }
}

/// A CSS colour as [r, g, b, a] from 0 to 1, its alpha times `alpha`, read back through a
/// canvas so that any form CSS takes works; kept by colour.
const cssColours = new Map();
function colourOf(css, alpha = 1) {
  if (!cssColours.has(css)) {
    const c = document.createElement("canvas").getContext("2d", { willReadFrequently: true });
    c.fillStyle = css;
    c.fillRect(0, 0, 1, 1);
    cssColours.set(css, [...c.getImageData(0, 0, 1, 1).data].map((v) => v / 255));
  }
  const [r, g, b, a] = cssColours.get(css);
  return [r, g, b, a * alpha];
}

/// Where the pointer is over the section, in its canvas's CSS pixels, or null; and, in 3D,
/// the drag that turns the box, if one is under way.
const pointer = { at: null, drag: null };
$("#section").addEventListener("pointermove", (e) => {
  const box = e.currentTarget.getBoundingClientRect();
  pointer.at = [e.clientX - box.left, e.clientY - box.top];
  const drag = pointer.drag;
  if (drag && drag.id === e.pointerId) {
    const [dx, dy] = [e.clientX - drag.x, e.clientY - drag.y];
    drag.moved = Math.max(drag.moved, Math.hypot(dx, dy));
    if (drag.moved >= CLICK_SLOP) {
      state.camera = turned(drag.camera, [-dx * TURN_PER_PIXEL, dy * TURN_PER_PIXEL]);
      redrawSoon();
      return;
    }
  }
  showReadout();
});
$("#section").addEventListener("pointerleave", () => {
  pointer.at = null;
  showReadout();
});

/// A drag shorter than this, in CSS pixels, is a click.
const CLICK_SLOP = 4;
$("#section").addEventListener("pointerdown", (e) => {
  if (state.sectionBox?.kind !== "3d" || e.button !== 0) return;
  pointer.drag = { id: e.pointerId, x: e.clientX, y: e.clientY, camera: { ...state.camera }, moved: 0 };
  e.currentTarget.setPointerCapture(e.pointerId);
  e.preventDefault();
});
const endDrag = (e) => {
  const drag = pointer.drag;
  if (!drag || drag.id !== e.pointerId) return;
  pointer.drag = null;
  if (e.type === "pointerup" && drag.moved < CLICK_SLOP) (moving() ? moveSourceTo : moveSlicesTo)(pointer.at);
  showReadout();
};
// On a plane a click is a click: only the box turns under a drag.
$("#section").addEventListener("click", () => {
  if (moving() && state.sectionBox && state.sectionBox.kind !== "3d") moveSourceTo(pointer.at);
});

/// Whether a click on the picture moves the source: the mode is on, and there is one to move.
const moving = () => $("#move-source").checked && !$("#move-source").disabled;

/// "Click moves the source": offered once a run with sources is set up; while it is on, the
/// picture says what a click does, and its cursor is a crosshair.
function syncMoveSource() {
  const box = $("#move-source");
  box.disabled = !state.info?.sources.length;
  const on = moving();
  $("#section").dataset.mode = on ? "source" : "";
  $("#move-hint").hidden = !on;
  $("#move-hint").textContent = state.view.plane === "3d" ? MOVE_HINT.box : MOVE_HINT.plane;
  $("#box-hint").hidden = !state.info || state.view.plane !== "3d" || on;
}
$("#move-source").addEventListener("change", syncMoveSource);

/// Moves the source nearest the point clicked on the picture (`at`, in the canvas's CSS
/// pixels) there, on the nearest node clear of the absorbing layers, keeping its coordinate
/// across a plane; writes it into the configuration (config.js's editConfig, as the form
/// does) and sets the run up again, as Apply would. A click off the picture does nothing.
function moveSourceTo(at) {
  const { info } = state;
  const box = state.sectionBox;
  if (!info?.sources.length || !box || !at) return;
  // The coordinates the click gives, in metres, by axis.
  const known = new Map();
  if (box.kind === "3d") {
    const hit = box.slices && pick(box.project, at, box.at);
    if (!hit) return;
    hit.place.forEach((m, a) => known.set(a, m));
  } else {
    const [u, v] = [(at[0] - box.left) / box.width, (at[1] - box.top) / box.height];
    if (!(u >= 0 && u <= 1 && v >= 0 && v <= 1)) return;
    const axis = { x: 0, y: 1, z: 2 };
    known.set(axis[box.along[0]], u * box.extents[0]);
    known.set(axis[box.along[1]], v * box.extents[1]);
  }
  const distance = (p) => Math.hypot(...[...known].map(([a, m]) => p[a] - m));
  const nearest = info.sources.reduce((best, s, i) => (distance(s.position) < distance(info.sources[best].position) ? i : best), 0);
  const position = info.sources[nearest].position.map((m, a) => {
    if (!known.has(a)) return m;
    const [lo, hi] = info.layers?.[a] ?? [0, 0];
    const node = Math.round(known.get(a) / info.spacing[a]);
    return Math.min(info.points[a] - 1 - hi, Math.max(lo, node)) * info.spacing[a];
  });
  if (position.every((m, a) => m === info.sources[nearest].position[a])) return;
  let text;
  try {
    text = editConfig(editor().value, [{ path: `source.${nearest}.position`, value: position }]);
  } catch (e) {
    return showError(`The source couldn't be moved: ${e.message ?? e}`);
  }
  setText(text);
  load(text);
}
$("#section").addEventListener("pointerup", endDrag);
$("#section").addEventListener("pointercancel", endDrag);
$("#section").addEventListener("dblclick", () => {
  if (state.sectionBox?.kind !== "3d") return;
  state.camera = { ...CAMERA };
  redrawSoon();
});
$("#section").addEventListener("keydown", (e) => {
  if (state.sectionBox?.kind !== "3d") return;
  const turn = { ArrowLeft: [TURN_PER_KEY, 0], ArrowRight: [-TURN_PER_KEY, 0], ArrowUp: [0, -TURN_PER_KEY], ArrowDown: [0, TURN_PER_KEY] }[e.key];
  if (turn) state.camera = turned(state.camera, turn);
  else if (e.key === "Home") state.camera = { ...CAMERA };
  else return;
  e.preventDefault();
  redrawSoon();
});

/// Draws the section again at the next frame, once however many ask before it.
let redrawing = false;
function redrawSoon() {
  if (redrawing) return;
  redrawing = true;
  requestAnimationFrame(() => {
    redrawing = false;
    drawSection();
  });
}

/// In 3D, moves the two slices that the one under screen point `at` crosses so that they go
/// through the point clicked, to the nearest node.
function moveSlicesTo(at) {
  const box = state.sectionBox;
  const info = state.info;
  if (box?.kind !== "3d" || !box.slices || !info || !at) return;
  const hit = pick(box.project, at, box.at);
  if (!hit) return;
  const across = SLICES.indexOf(hit.plane);
  const nodes = hit.place.map((m, a) => Math.min(info.points[a] - 1, Math.max(0, Math.round(m / info.spacing[a]))));
  const next = state.view.at.map((n, a) => (a === across ? n : nodes[a]));
  if (next.every((n, a) => n === state.view.at[a])) return;
  state.view.at = next;
  updatePositionSlider();
  sendView();
}

/// What is under the pointer, beside it: where (along the picture's axes), the field's value
/// there, read between the nodes as the picture draws it, and vp at the nearest node.
function showReadout() {
  const out = $("#readout");
  const box = state.sectionBox;
  if (box?.kind === "3d") return showBoxReadout(out, box);
  const section = shown();
  const [px, py] = pointer.at ?? [NaN, NaN];
  const u = box ? (px - box.left) / box.width : NaN;
  const v = box ? (py - box.top) / box.height : NaN;
  if (!section || !(u >= 0 && u <= 1 && v >= 0 && v <= 1)) {
    out.hidden = true;
    return;
  }
  const view = { ...state.view, ...section.view };
  const [x, y] = [u * (section.width - 1), v * (section.height - 1)];
  const [h, w] = box.along;
  const where = (axis, at, n, extent) => `${axis === "z" ? "depth" : axis} = ${formatLength(n > 1 ? (at / (n - 1)) * extent : 0)}`;
  const value = bilinearAt(section.values, section.width, section.height, x, y);
  const model = underlayOf(section, view);
  const lines = [
    `${where(h, x, section.width, box.extents[0])}, ${where(w, y, section.height, box.extents[1])}`,
    `${view.field} = ${withPrefix(value)}${UNITS[view.field]}`,
  ];
  lines.push(...modelReadout(model, x, y, view));
  placeReadout(out, lines, [px, py]);
}

/// showReadout in 3D: where on the slice under the pointer (all three coordinates), the
/// field's value there and vp at the nearest node; nothing while the box is being turned.
function showBoxReadout(out, box) {
  const frame = shown();
  const hit = pointer.at && !pointer.drag && frame?.slices ? pick(box.project, pointer.at, box.at) : null;
  if (!hit) {
    out.hidden = true;
    return;
  }
  const view = { ...state.view, ...frame.view };
  const slice = frame.slices[hit.plane];
  const [x, y] = [hit.across * (slice.width - 1), hit.down * (slice.height - 1)];
  const value = bilinearAt(slice.values, slice.width, slice.height, x, y);
  const model = underlayFor(hit.plane, box.nodes[SLICES.indexOf(hit.plane)], slice);
  const [px, py, pz] = hit.place.map((m) => formatLength(Math.max(0, m)));
  const lines = [`x = ${px}, y = ${py}, depth = ${pz}`, `${view.field} = ${withPrefix(value)}${UNITS[view.field]}`];
  lines.push(...modelReadout(model, x, y, view));
  placeReadout(out, lines, pointer.at);
}

/// The readout's lines for the model at the node nearest (x, y) of a section: vp over the
/// wavefield alone, and with the model or its interfaces shown, vs and ρ too.
function modelReadout(model, x, y, view) {
  if (!model) return [];
  const at = (values) => nearestAt(values, model.width, model.height, x, y);
  const lines = [`vp = ${Math.round(at(model.vp))} m/s`];
  if (view.picture === "wavefield") return lines;
  if (model.vs) lines.push(`vs = ${Math.round(at(model.vs))} m/s`);
  if (model.rho) lines.push(`ρ = ${Math.round(at(model.rho))} kg/m³`);
  return lines;
}

/// Shows `lines` in the readout beside point `at` of the section's canvas: below and right of
/// it, or on its other side near the canvas's edges.
function placeReadout(out, lines, [px, py]) {
  out.replaceChildren(...lines.flatMap((line, i) => (i ? [el("br"), line] : [line])));
  out.hidden = false;
  const gap = 14;
  const canvas = $("#section").getBoundingClientRect();
  const [ow, oh] = [out.offsetWidth, out.offsetHeight];
  // Beside the pointer, on the side with room, and never off the picture: on a phone a 3D
  // view's readout is wider than either side.
  const beside = (p, size, room) => Math.max(0, Math.min(p + gap + size > room ? p - gap - size : p + gap, room - size));
  out.style.left = `${beside(px, ow, canvas.width)}px`;
  out.style.top = `${beside(py, oh, canvas.height)}px`;
}

/// The section's title, in words: the example (unless its configuration was edited), the field
/// and the plane: "Explosion 2D · vertical velocity (vz) on the x–z plane".
function sectionTitle(info, view, parameter = null) {
  const flat = info.points[1] === 1;
  const axis = NORMAL_AXIS[view.plane];
  const words = flat && view.field === "vy" ? "SH velocity" : FIELD_WORDS[view.field];
  const length = (a, n) => formatLength(n * info.spacing[a]);
  const where = flat
    ? "on the x–z plane"
    : view.plane === "3d"
      ? `on slices through x = ${length(0, view.at[0])}, y = ${length(1, view.at[1])}, depth ${length(2, view.at[2])}`
      : `on the ${view.plane} plane at ${"xyz"[axis]} = ${length(axis, view.index)}`;
  const speed = "particle speed (|v|) in the volume";
  const show = view.plane === "3d" && !flat ? (view.show ?? "slices") : "slices";
  const outlined = view.picture === "both" ? ", interfaces outlined" : "";
  const what = parameter
    ? `${PARAMETERS[parameter].words} (${PARAMETERS[parameter].label}) ${where}`
    : show === "volume"
      ? speed
      : `${words} (${view.field}) ${where}${show === "both" ? `, and ${speed}` : ""}${outlined}`;
  const file = state.loadedAs?.example;
  if (file && examples.get(file)?.text === state.loaded) {
    return `${exampleTitle(file).replace(/\s*\b[23]D\b/, "")} ${flat ? "2D" : "3D"} · ${what}`;
  }
  return `${what[0].toUpperCase()}${what.slice(1)}${flat ? ", in 2D" : ""}`;
}

/// A colour map the pictures are drawn in (`name`, by default the page's), as colourMaps()
/// describes it.
function colourMap(name = state.view.map) {
  state.maps ??= colourMaps();
  return state.maps.find((m) => m.name === name);
}

/// The pictures stay in view beside the controls (style.css's `.views.stays`) while they fit
/// in the window; taller (an inversion and a trace under them, a short window), they scroll.
const views = $("#views");
const keepViews = () => views.classList.toggle("stays", views.offsetHeight + 32 <= innerHeight);
new ResizeObserver(keepViews).observe(views);
addEventListener("resize", keepViews);

/// Puts the page in the theme chosen, or the system's, and draws everything again in it: the
/// pictures' colours come from the theme's map and the page's colours at each drawing.
function applyTheme(theme = chosenTheme()) {
  document.documentElement.dataset.theme = theme ?? (darkScheme.matches ? "dark" : "light");
  $("#theme").value = theme ?? "";
  if (state.view.map === schemeMap()) return;
  state.view.map = schemeMap();
  fwi.lookChanged();
  draw();
}
// The system went dark, say: a page that follows it goes with it.
darkScheme.addEventListener("change", () => applyTheme());
$("#theme").addEventListener("change", (e) => {
  const theme = e.target.value || null;
  try {
    if (theme) localStorage.setItem(THEME_KEY, theme);
    else localStorage.removeItem(THEME_KEY);
  } catch {} // not kept for the next visit, but this page has it
  applyTheme(theme);
});
// theme.js set the theme already; the list says which was chosen.
$("#theme").value = chosenTheme() ?? "";

/// The colour scale: the map's colours, ticks at ±clip, ±clip/4 (half colour, under the
/// square root) and 0, from Rust's `image::ticks`, and what the colours mean.
function drawLegend(field, clip, mapName) {
  const map = colourMap(mapName);
  const bar = $("#legend-bar");
  if (bar.dataset.map !== map.name) {
    colourBar(bar, lut(map.name));
    bar.dataset.map = map.name;
  }
  const unit = UNITS[field];
  $("#legend-ticks").replaceChildren(
    ...ticks(clip, "sqrt").map((t) => el("span", { textContent: `${t.si}${unit}`, style: `left: ${100 * t.position}%` })),
  );
  const caption = $("#legend-caption");
  if (caption.textContent !== `${field}: ${MEANING[field]} · colour ∝ √|${field}|`) {
    // "colour ∝ √|vz|" on one line: a phone's width broke it before "√|vz|".
    caption.replaceChildren(`${field}: ${MEANING[field]} · `, el("span", { className: "nowrap", textContent: `colour ∝ √|${field}|` }));
  }
  $("#legend-caption").title = "The colour follows the square root of the value, so that weak waves show beside strong ones";
}

/// The model's colour scale: viridis from the least value of `parameter` anywhere in the model
/// to its largest (`range`), as an inversion's pictures of a model have it, and what the
/// lines over it are.
function drawModelLegend(parameter, [lo, hi]) {
  const bar = $("#legend-bar");
  if (bar.dataset.map !== "model") {
    colourBar(bar, lut("model"));
    bar.dataset.map = "model";
  }
  const { label, unit, words } = PARAMETERS[parameter];
  $("#legend-ticks").replaceChildren(
    ...[0, 0.5, 1].map((t) => el("span", { textContent: `${formatSigned(lo + t * (hi - lo))} ${unit}`, style: `left: ${100 * t}%` })),
  );
  const caption = $("#legend-caption");
  writeText(caption, `${label}: ${words}, over the whole model's range`);
  caption.title = "The model as the solver has it on its nodes; the lines are where it jumps between neighbouring nodes";
}

/// |v|'s colour scale in a 3D view's volume, `clip` at full colour: the colour map's upper
/// half, from no speed to `clip`, on the same square-root scale as the slices'.
function drawVolumeLegend(clip, mapName) {
  const map = colourMap(mapName);
  const bar = $("#volume-legend-bar");
  if (bar.dataset.map !== map.name) {
    colourBar(bar, lut(map.name).slice(128 * 4));
    bar.dataset.map = map.name;
  }
  // The colour bar's ticks from 0 up, spread over the whole bar.
  $("#volume-legend-ticks").replaceChildren(
    ...ticks(clip, "sqrt")
      .filter((t) => t.position >= 0.5 - 1e-9)
      .map((t) => el("span", { textContent: `${t.si}m/s`, style: `left: ${100 * (2 * t.position - 1)}%` })),
  );
  const caption = $("#volume-legend-caption");
  const text = "|v|: particle speed, the largest in each block · colour ∝ √|v|, fainter where slower";
  if (caption.textContent !== text) caption.textContent = text;
  caption.title = "The volume holds each block of nodes' largest speed; weak speeds are nearly clear, so the waves show through it";
}

/// What the marks, shades and lines in the section are: those it shows. With the model shown
/// (`parameter`), no shade under it; `interfaces` and `edges`: whether its interfaces and the
/// absorbing layers' edges are outlined.
function drawKey(info, markers, mapName, { parameter = null, interfaces = false, edges = false } = {}) {
  const map = colourMap(mapName);
  const swatch = (rgb) => el("span", { className: "swatch", style: `background: rgb(${rgb.join(" ")})` });
  const svg = (kind) => {
    const icon = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    icon.setAttribute("viewBox", MARKER[kind].box);
    icon.setAttribute("aria-hidden", "true");
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", MARKER[kind].path);
    path.setAttribute("fill", MARKER[kind].fill);
    // Outlined as on the picture (the panel's colour unless the mark has its own).
    path.setAttribute("stroke", MARKER[kind].stroke ?? "var(--panel)");
    icon.append(path);
    return icon;
  };
  const line = (dashed) => el("span", { className: `swatch line${dashed ? " dashed" : ""}` });
  // Each as export.js draws it too: {mark} a source's or receiver's, {swatch} a colour,
  // {line} an outline, dashed or not.
  const items = [];
  if (markers.some((m) => m.kind === "source")) items.push({ mark: "source", label: "source" });
  if (markers.some((m) => m.kind === "receiver")) items.push({ mark: "receiver", label: "receivers" });
  if (!parameter && info.pml_width > 0) items.push({ swatch: map.layers, label: `${map.faster} band: absorbing layers` });
  if (!parameter && info.vp_range[1] > info.vp_range[0]) items.push({ swatch: map.fastest, label: `${map.faster}: faster rock` });
  if (interfaces) items.push({ line: "solid", label: "interfaces" });
  if (edges) items.push({ line: "dashed", label: "absorbing layers' edge" });
  state.key = items;
  const text = items.map((i) => i.label).join("|");
  const key = $("#key");
  if (key.dataset.text === text) return;
  key.dataset.text = text;
  const shown = (i) => (i.mark ? svg(i.mark) : i.swatch ? swatch(i.swatch) : line(i.line === "dashed"));
  key.replaceChildren(...items.map((i) => el("li", {}, [shown(i), i.label])));
}

/// Where the run's receivers are along their line from its first source (gather.js's layout),
/// kept for the run.
function receiverLayout(info) {
  if (state.layoutOf !== info) {
    state.layout = layout(info.receiver_positions ?? [], info.sources[0]?.position);
    state.layoutOf = info;
  }
  return state.layout;
}

/// The gather's x axis, for plot(): offset from the source where the receivers lie evenly
/// along a line, each column's middle at its receiver's offset; otherwise receivers numbered
/// from 1. Its ticks bare numbers with a minus sign, the unit in its title.
function gatherX(where, n) {
  if (!where.offsets) return gatherAxes({ receivers: n, first_sample_time: 0, sample_interval: 1, samples: 1 }).x;
  const [lo, hi] = [where.first - where.step / 2, where.first + (n - 0.5) * where.step];
  const km = Math.max(Math.abs(lo), Math.abs(hi)) >= 2000;
  const number = (v) => {
    const text = `${+(km ? v / 1000 : v).toFixed(km ? 2 : 1)}`;
    return text === "-0" ? "0" : text.replace("-", "−");
  };
  return [lo, hi, `offset (${km ? "km" : "m"})`, number];
}

/// A colour map's 256 colours as RGBA bytes, kept.
function lutOf(name) {
  state.luts ??= new Map();
  if (!state.luts.has(name)) state.luts.set(name, lut(name));
  return state.luts.get(name);
}

/// What a canvas draws with, from the page's style: its ink, lines and panel.
function inks() {
  const style = getComputedStyle(document.documentElement);
  const get = (name) => style.getPropertyValue(name).trim();
  return { ink: get("--ink"), line: get("--muted"), background: get("--panel") };
}

/// Canvases off the page, one per use, for pictures to copy onto the page's.
const scratch = {};
const scratchCanvas = (name, width, height) => {
  const canvas = (scratch[name] ??= document.createElement("canvas"));
  if (canvas.width !== width || canvas.height !== height) [canvas.width, canvas.height] = [width, height];
  return canvas;
};

/// The gather: its traces, scaled and drawn as the toolbar says, with the gain; offset across
/// where the receivers lie along a line, time down; the replay's moment marked across it.
function drawGather() {
  const { info, gather } = state;
  const look = state.gatherLook;
  const canvas = $("#gather");
  writeText($("#gather-title"), `Gather: ${SCALES[look.scale]}`);
  state.gatherBox = null;
  if (!info || !gather || info.receivers < 2 || gather.receivers !== info.receivers) {
    $("#gather-legend").hidden = true;
    drawTrace();
    return clearCanvas(canvas);
  }
  const where = receiverLayout(info);
  const { values: scaled, clip } = scale(gather, look.scale, state.view.gain);
  const map = colourMap();
  const n = gather.receivers;
  const picture =
    look.mode === "image"
      ? ([, height]) => {
          const rows = Math.max(1, Math.min(gather.samples, height));
          const image = scratchCanvas("gather", n, rows);
          const rgba = colours(gather, scaled, where.order, rows, lutOf(map.name), map.unrecorded);
          image.getContext("2d").putImageData(new ImageData(rgba, n, rows), 0, 0);
          return { image, smooth: false };
        }
      : (pixels) => {
          const image = scratchCanvas("gather", ...pixels);
          wiggles(image.getContext("2d"), pixels, gather, scaled, where.order, { ...inks(), fill: look.mode === "area" });
          return { image, smooth: false };
        };
  state.gatherBox = plot(canvas, picture, {
    x: gatherX(where, n),
    y: gatherAxes(info).y,
    // A picture of the replay: the moment it shows, across the traces.
    cursor: replaying() ? shown()?.time : undefined,
    // Offsets are short numbers: a tick every 60 pixels or so, so that a narrow gather beside
    // the section has more than its zero.
    count: where.offsets ? { x: Math.max(3, Math.floor(canvas.clientWidth / 60)) } : {},
  });
  drawGatherLegend(gather.component, look, clip, map);
  drawTrace();
}

/// The gather's colour scale, for its colours (not its wiggles): in the field's unit under true
/// amplitude, else as a share of what each trace is scaled by.
function drawGatherLegend(field, look, clip, map) {
  const legend = $("#gather-legend");
  legend.hidden = look.mode !== "image" || clip === 0;
  if (legend.hidden) return;
  const bar = $("#gather-legend-bar");
  if (bar.dataset.map !== map.name) {
    colourBar(bar, lutOf(map.name));
    bar.dataset.map = map.name;
  }
  const unit = UNITS[field];
  const full = look.scale === "true" ? clip : (look.scale === "agc" ? AGC_FULL : 1) / state.view.gain;
  // Its ends and zero: the half points' labels crowd a scale as narrow as the gather's.
  const labels = ticks(full, "linear")
    .filter((t) => t.position !== 0.25 && t.position !== 0.75)
    .map((t) => ({ position: t.position, text: look.scale === "true" ? `${t.si}${unit}` : formatSigned(t.value) }));
  $("#gather-legend-ticks").replaceChildren(...labels.map((t) => el("span", { textContent: t.text, style: `left: ${100 * t.position}%` })));
  const against = { true: field, trace: `${field} / its trace's peak`, agc: `${field} / the RMS around it` }[look.scale];
  writeText($("#gather-legend-caption"), `${field}: ${MEANING[field]} · colour ∝ ${against}`);
}

/// The trace clicked in the gather, against time, under it: its values as recorded.
function drawTrace() {
  const { info, gather } = state;
  const r = state.gatherLook.trace;
  const panel = $("#trace-panel");
  const show = Boolean(info && gather && r !== null && r < gather.receivers && info.receivers >= 2);
  panel.hidden = !show;
  if (!show) return;
  const where = receiverLayout(info);
  const { samples, recorded, component } = gather;
  const values = gather.values.subarray(r * samples, (r + 1) * samples);
  let peak = 0;
  for (let m = 0; m < Math.min(recorded, samples); m++) peak = Math.max(peak, Math.abs(values[m]));
  // From the next round number above the peak to its negative, ticked there and at 0.
  const range = peak > 0 ? roundUp(peak * 1.02) : 1;
  const unit = UNITS[component];
  writeText(
    $("#trace-title"),
    `Receiver ${r + 1}${where.offsets ? ` at offset ${formatLength(where.offsets[r]).replace("-", "−")}` : ""}: ${component}`,
  );
  const [t0, dt] = [info.first_sample_time, info.sample_interval];
  const time = replaying() ? shown()?.time : null;
  const cursor = time === null || time === undefined ? null : (time - t0) / dt;
  const axes = gatherAxes(info).y;
  plot(
    $("#trace"),
    (pixels) => {
      const image = scratchCanvas("trace", ...pixels);
      traceLine(image.getContext("2d"), pixels, { samples, recorded, values }, range, cursor, inks());
      return { image, smooth: false };
    },
    { x: axes, y: [-range, range, component, (v) => `${withPrefix(v)}${unit}`], up: true, count: { x: Math.max(3, Math.floor($("#trace").clientWidth / 70)), y: 3 } },
  );
}

/// The least of 1, 2 and 5 times a power of ten at or above `v` (> 0).
function roundUp(v) {
  const mag = 10 ** Math.floor(Math.log10(v));
  return [1, 2, 5, 10].map((m) => m * mag).find((r) => r >= v * (1 - 1e-12));
}

$("#gather").addEventListener("click", (e) => {
  const box = state.gatherBox;
  if (!box || !state.gather || !state.info) return;
  const at = e.clientX - e.currentTarget.getBoundingClientRect().left;
  const u = (at - box.left) / box.width;
  if (!(u >= 0 && u <= 1)) return;
  const { order } = receiverLayout(state.info);
  state.gatherLook.trace = order[Math.min(order.length - 1, Math.floor(u * order.length))];
  drawTrace();
});
$("#trace-close").addEventListener("click", () => {
  state.gatherLook.trace = null;
  drawTrace();
});
$("#gather-scale").addEventListener("change", (e) => {
  state.gatherLook.scale = e.target.value;
  drawGather();
});
for (const input of document.querySelectorAll('input[name="gather-mode"]')) {
  input.addEventListener("change", () => {
    state.gatherLook.mode = input.value;
    drawGather();
  });
}

// ---------------------------------------------------------------------------- replay

/// What tells one view's sections from another's: a change of gain or colours recolours them,
/// and turning the box changes nothing in them.
const viewKey = (v) => {
  if (v.plane !== "3d") return [v.field, v.plane, v.index].join(" ");
  // |v| alone is the same picture whatever the field and wherever the slices would be.
  const show = v.show ?? "slices";
  return show === "volume" ? "3d volume" : [v.field, v.plane, show, ...v.at].join(" ");
};

/// The planes and positions ("xz 3") a view's sections are on: its plane's, or its slices'.
const planesOf = (v) => (v.plane === "3d" ? SLICES.map((plane, a) => `${plane} ${v.at[a]}`) : [`${v.plane} ${v.index}`]);

/// The model under `section` (its shade and vp at the nodes), if the solver has sent it and it
/// fits: the page keeps the last few planes and positions'.
function underlayOf(section, view) {
  return underlayFor(view.plane, view.index, section);
}

/// The model under a section on `plane` through node `index`, if the page has it and it fits.
function underlayFor(plane, index, section) {
  const model = state.underlays.get(`${plane} ${index}`);
  return model && model.width === section.width && model.height === section.height ? model : null;
}

/// The section on the screen: the newest, or the replay's picture scrubbed to; null if none.
const shown = () => (state.scrub === null ? state.replay.last : state.replay.at(state.scrub));

/// Whether a picture of the replay is on the screen rather than the run as it stands.
const replaying = () => state.scrub !== null || state.loop !== null;

/// Drops every picture: a new run, or none.
function clearPictures() {
  toLive();
  state.replay.clear();
  state.replayView = null;
  state.underlays.clear();
  state.gather = null;
  state.gatherLook.trace = null;
  state.peak = 0;
  state.energy.clear();
  state.unstable = null;
}

/// Back to the newest picture, the loop stopped; the play button comes back over it.
function toLive() {
  stopLoop();
  state.scrub = null;
  syncRunControls();
}

/// Shows the replay's `i`th picture (the newest: the run as it stands).
function scrubTo(i) {
  state.scrub = i >= state.replay.length - 1 && !state.loop ? null : i;
  drawSection();
  drawGather();
  drawSpark();
  updateProgress(state.progress);
  syncReplay();
  syncRunControls();
}

/// The scrubber and Loop: while the run is paused or done, with pictures to go back through.
function syncReplay() {
  const replay = state.replay;
  const show = Boolean(state.info) && !state.running && replay.length > 1 && (state.done || state.step > 0);
  $("#replay").hidden = !show;
  $("#download-replay").disabled = !show || state.recording;
  if (!show) return;
  const scrub = $("#scrub");
  scrub.max = replay.length - 1;
  scrub.value = state.scrub ?? replay.length - 1;
  const frame = shown();
  const text = `${frame.time.toFixed(3)} s`;
  writeText($("#scrub-time"), text);
  scrub.setAttribute("aria-valuetext", `${text}, step ${frame.step}`);
  $("#loop").setAttribute("aria-pressed", String(state.loop !== null));
}

$("#scrub").addEventListener("input", (e) => {
  stopLoop();
  scrubTo(Number(e.target.value));
});
$("#loop").addEventListener("click", () => (state.loop ? stopLoop({ settle: true }) : startLoop()));

/// Plays the replay again and again from where the scrubber is: through its time evenly
/// (the pictures kept may be sparser early on), over a few seconds, holding the last a moment.
function startLoop() {
  const replay = state.replay;
  if (replay.length < 2) return;
  const [first, last] = [replay.at(0).time, replay.last.time];
  const seconds = Math.min(8, Math.max(3, replay.length / 30));
  const hold = 0.6;
  const at = state.scrub === null ? 0 : (replay.at(state.scrub).time - first) / (last - first || 1);
  const t0 = performance.now() - at * seconds * 1000;
  const loop = { frame: 0 };
  state.loop = loop;
  const tick = (now) => {
    if (state.loop !== loop) return;
    const t = ((now - t0) / 1000) % (seconds + hold);
    const i = replay.find(first + Math.min(1, t / seconds) * (last - first));
    if (i !== state.scrub) scrubTo(i);
    loop.frame = requestAnimationFrame(tick);
  };
  scrubTo(replay.find(first + at * (last - first)));
  loop.frame = requestAnimationFrame(tick);
}

/// Stops the loop; `settle`: on the picture it shows (the newest is the run as it stands).
function stopLoop({ settle = false } = {}) {
  if (!state.loop) return;
  cancelAnimationFrame(state.loop.frame);
  state.loop = null;
  if (settle) scrubTo(state.scrub ?? state.replay.length - 1);
}

// ---------------------------------------------------------------------------- panels

/// The run set up (its info), or none (null): the downloads are of a run there is.
function setInfo(info) {
  state.info = info;
  $("#download-section").disabled = $("#download-traces").disabled = !info;
  syncMoveSource();
}

/// The run's grid, model and accuracy; none (null) when nothing is set up. `note`: what the
/// server's solver says of how it is shown (remote.js: set up on the server to show it, or a
/// plane too large for the page to draw the model under before Run).
function showInfo(info, note = null) {
  if (!info) {
    $("#info").replaceChildren();
    $("#warnings").replaceChildren();
    return;
  }
  const [nx, ny, nz] = info.points;
  // A 2D run has one node across y, whose spacing (1 m: sources are per metre of line) and
  // extent mean nothing.
  const flat = ny === 1;
  const across = (values) => (flat ? [values[0], values[2]] : values);
  const axes = flat ? " (x × z)" : "";
  const rows = [
    ["Grid", `${nx} × ${ny} × ${nz} nodes` + (flat ? ": 2D plane strain, sources per metre of line" : "")],
    ["Spacing", across(info.spacing).map((h) => `${h}`).join(" × ") + ` m${axes}`],
    ["Extent", across(info.extent).map(formatLength).join(" × ") + axes],
    ["vp", `${info.vp_range.map(Math.round).join("–")} m/s`],
    ["vs", `${info.vs_range.map(Math.round).join("–")} m/s`],
    ["Time step", `${(info.dt * 1e3).toFixed(3)} ms`],
    ["Steps", `${info.steps} to ${info.duration.toFixed(3)} s`],
    [
      "Accuracy",
      `${info.points_per_wavelength.toFixed(1)} points per wavelength, order ${info.order}` +
        (info.band ? ", optimised coefficients" : "") +
        (info.remove_time_dispersion ? ", time dispersion removed" : ""),
    ],
    ["Boundary", `${info.pml_width}-node layers${info.free_surface ? ", free surface" : ""}`],
    ["Receivers", `${info.receivers} × ${info.samples} samples`],
    ["Memory", formatBytes(info.memory_bytes)],
    // What steps it: the compiled update loops (plain, or AVX2 on the server's CPU), or a GPU.
    ["Kernels", info.device ?? `${info.kernels} loops`],
    ...(note ? [["Note", note]] : []),
  ];
  $("#info").replaceChildren(...rows.flatMap(([k, v]) => [el("dt", { textContent: k }), el("dd", { textContent: v })]));
  $("#warnings").replaceChildren(...info.warnings.map((w) => el("li", { textContent: w })));
}

/// The run's progress; none (null) when nothing is set up. The time and step are those of the
/// picture on the screen, which may be one of the replay's.
function updateProgress(progress) {
  state.progress = progress;
  if (!progress) {
    $("#progress").value = $("#run-bar-progress").value = 0;
    for (const id of ["#stat-time", "#stat-step", "#stat-speed", "#stat-left", "#stat-peak", "#run-bar-time"]) $(id).textContent = "–";
    return;
  }
  const { step, totalSteps, speed, paced } = progress;
  const duration = state.info?.duration ?? 0;
  const at = replaying() ? shown() : progress;
  // The bars agree with the time beside them: the replay's picture's, while one shows.
  $("#progress").value = $("#run-bar-progress").value = totalSteps ? at.step / totalSteps : 0;
  $("#stat-time").textContent = `${at.time.toFixed(3)} / ${duration.toFixed(3)} s`;
  $("#run-bar-time").textContent = `${at.time.toFixed(2)} / ${duration.toFixed(2)} s`;
  $("#stat-step").textContent = `${at.step} / ${totalSteps}`;
  // A small run watched is slowed to be seen (scheduler.js): its speed says so while it runs,
  // not how fast the machine is; paused or done, nothing is paced, and there is no speed.
  const pacing = paced && state.running;
  $("#stat-speed").textContent = pacing ? "paced to watch" : speed > 0 && !paced ? `${speed.toFixed(0)} Mcells/s` : "–";
  $("#stat-speed").title = paced ? "A small run plays over a few seconds; with Live pictures off it runs flat out" : "";
  const cells = state.info ? state.info.points.reduce((a, b) => a * b, 1) : 0;
  const left = speed > 0 ? ((totalSteps - step) * cells) / (speed * 1e6) : NaN;
  $("#stat-left").textContent = Number.isFinite(left) && step < totalSteps ? formatDuration(left) : "–";
  // The largest velocity when the picture shown was, as near as the sparkline has it.
  const peaks = state.energy.points;
  const near = peaks.reduce((best, p) => (best && Math.abs(best.time - at.time) <= Math.abs(p.time - at.time) ? best : p), null);
  $("#stat-peak").textContent = near ? formatPeak(near.peak) : "–";
}

/// The status line, a live region: the same text again isn't written, or a screen reader may
/// announce it again (server mode reports "Running" on every poll).
/// The room the status line has for words, in its font (`width`): no more than the widest it
/// says otherwise ("Starting the solver again"), and on a phone, where it shares a line with
/// the page's name, no more than leaves the name its letters and the column's gap after them
/// (the status's right edge stays put, its dot before the words).
function statusRoom() {
  const status = $("#status");
  const ctx = document.createElement("canvas").getContext("2d");
  ctx.font = getComputedStyle(status).font;
  const width = (text) => ctx.measureText(text).width;
  const name = document.createRange();
  name.selectNodeContents($(".brand h1"));
  const dot = parseFloat(getComputedStyle(status, "::before").width) + parseFloat(getComputedStyle(status).columnGap);
  const beside = status.getBoundingClientRect().right - name.getBoundingClientRect().right - parseFloat(getComputedStyle($("header")).columnGap) - dot;
  return { room: Math.min(width("Starting the solver again"), beside), width };
}

function setStatus(kind, text) {
  const status = $("#status");
  status.dataset.kind = kind;
  writeText(status, text);
  status.title = "";
}

function showError(message) {
  const box = $("#error");
  // A parse error quotes the configuration ("10 | durration = 0.3") with a caret under the
  // place: those lines go in a monospace block, so the caret lines up.
  const parts = [];
  for (const line of String(message).replace(/\n+$/, "").split("\n")) {
    const quoted = /^ *\d* \|/.test(line);
    if (parts.at(-1)?.quoted === quoted) parts.at(-1).lines.push(line);
    else parts.push({ quoted, lines: [line] });
  }
  box.replaceChildren(...parts.map(({ quoted, lines }) => el(quoted ? "pre" : "div", { textContent: lines.join("\n") })));
  box.hidden = false;
}

function clearError() {
  $("#error").hidden = true;
}

// ---------------------------------------------------------------------------- start

const stem = () => ($("#command-file").value.trim() || "run.toml").replace(/\.toml$/, "");

examplesLoaded = loadExamples();
linkRead = linked();
if (await configReady.then(() => true, couldNotLoad)) await start();

/// The page's own WebAssembly (the form, the commands) didn't load; nor would the solver's.
function couldNotLoad(e) {
  giveUp("page", `The page could not load its WebAssembly: ${e.message ?? e}`);
  return false;
}

/// Binds the tabs to the configuration and starts the solver.
async function start() {
  // Served by `vibe-rations serve`: its solver is offered, and used (and planned for).
  const server = await findServer();
  state.serverInfo = server;
  initForm({
    text: () => editor().value,
    change: setText,
    info: () => state.info,
    plan: () => (state.plan?.text === editor().value ? state.plan.plan ?? null : null),
    planned: () => state.plan,
    switched: fwi.followSwitch,
  });
  initEditor({
    text: () => editor().value,
    // Served by the run server: a link opened from this page sets its run up there, once applied.
    server: () => Boolean(state.serverInfo),
  });
  initPlan({
    text: () => editor().value,
    plan: () => state.plan,
    files: () => modelFiles(editor().value),
    run: () => state.runId,
    inversionRun: () => state.inversionId,
    // Served by the run server: its solver may be the browser's now, but its plan is for it.
    server: () => Boolean(state.serverInfo),
    serverInfo: () => state.serverInfo,
    // The threads the configuration would run on here, whose speeds time it.
    threads: () => threadsFor(editor().value),
    truth: () => $("#truth").value,
    // An example's text as served, which the repository's checkout has in examples/.
    exampleText: (file) => examples.get(file)?.text ?? null,
    sources: () => settings()?.sources.length ?? 1,
    inversion: () => settings()?.inversion ?? null,
    balance: () => (settings()?.inversion ?? settings()?.inversion_defaults)?.balance ?? true,
  });
  fwi.initFwi({
    solver: () => inversionSolver,
    text: () => editor().value,
    truthDefault: (text = editor().value) => {
      try {
        return defaultTruth(text);
      } catch (e) {
        return `# ${e.message ?? e}\n`;
      }
    },
    name: stem,
    gain: () => state.view.gain,
    map: () => state.view.map,
    server: () => state.compute === "server",
    // A small inversion, to offer when the configuration's is too large, unless it is that one.
    instead: () => {
      const file = "sphere-inversion.toml";
      const listed = [...$("#example").options].some((o) => o.value === file);
      return listed && !(editor().value === examples.get(file)?.text) ? file : null;
    },
    load: (file) => {
      $("#example").value = file;
      loadExample(file);
    },
    markers: () => [
      ...(settings()?.sources ?? []).map((s) => ({ position: s.position, kind: "source" })),
      ...(state.info?.receiver_positions ?? []).map((p) => ({ position: p, kind: "receiver" })),
    ],
  });
  try {
    const tab = localStorage.getItem("vibe-rations.tab");
    if (tab && document.querySelector(`[data-panel="${tab}"]`)) showTab(tab);
  } catch {}

  if (server) {
    $("#compute").hidden = false;
    $('input[name="compute"][value="server"]').checked = true;
    useSolver("server");
  } else {
    // One thread until a configuration asks for more: the first example is a small 2D one.
    useSolver("browser", askedThreads && isolated ? askedThreads : 1);
  }
}
