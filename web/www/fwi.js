// The FWI tab and the inversion panel: an inversion of synthetic data (the configuration's model
// the start, the true model's traces the data), run by the solver (worker.js here, remote.js on
// the server) a unit at a time, with its misfit per iteration and pictures of the model, its
// update, the true update and the gradient.

import { editConfig, lut, readSettings, synthetic, ticks, truthAcross } from "./config.js";
import { aspectOf, clearCanvas, fitHeight, gradient, lengthAxis, misfitChart, plot } from "./plot.js";
import { $, el, download, formatBytesPair, formatLength, formatSigned, showMemory, writeText } from "./util.js";

const NORMAL_AXIS = { xy: 2, xz: 1, yz: 0 };
/// The quality factors are pictured as 1/Q, which a model holds and an inversion changes, and
/// which has no unit.
const UNITS = { vp: "m/s", vs: "m/s", rho: "kg/m³", qp: "", qs: "" };
const LABEL = { vp: "vp", vs: "vs", rho: "ρ", qp: "1/Qp", qs: "1/Qs" };
/// What red and blue mean in a signed picture of each parameter: more, and less.
const MORE = {
  vp: ["faster", "slower"],
  vs: ["faster", "slower"],
  rho: ["denser", "lighter"],
  qp: ["lossier", "less lossy"],
  qs: ["lossier", "less lossy"],
};

let hooks = {
  solver: () => null,
  text: () => "",
  // The true model to start from for a configuration (by default the one being edited).
  truthDefault: () => "",
  name: () => "run",
  gain: () => 1,
  map: () => "classic",
  markers: () => [],
  server: () => false,
  // The example to offer when the configuration can't be inverted here (or null), and loading it.
  instead: () => null,
  load: () => {},
};
const state = {
  status: null,
  running: false,
  grid: null,
  frame: null,
  view: { parameter: "vs", show: "update", plane: "xz", index: 0 },
  estimate: 0,
  // Why the configuration can't be inverted here, as far as its text says (model files), and
  // why it can't at all (that, or its memory): Invert and Gradient wait while there is a reason.
  cannot: null,
  blocked: null,
};

export function initFwi(h) {
  hooks = h;
  // Their own titles, for when they aren't saying why they can't start.
  for (const id of ["#fwi-run", "#fwi-gradient"]) $(id).dataset.title = $(id).title;
  $("#fwi-run").addEventListener("click", () => start(null));
  $("#fwi-gradient").addEventListener("click", () => start(0));
  $("#fwi-stop").addEventListener("click", () => {
    const solver = hooks.solver();
    if (state.running) solver.postMessage({ type: "stopInversion" });
    else solver.postMessage({ type: "resumeInversion" });
  });
  $("#truth-reset").addEventListener("click", () => {
    $("#truth").value = hooks.truthDefault();
    estimateFwi();
  });
  let typing;
  $("#truth").addEventListener("input", () => {
    clearTimeout(typing);
    typing = setTimeout(estimateFwi, 400);
  });
  for (const input of document.querySelectorAll('input[name="fwi-parameter"]')) {
    input.addEventListener("change", () => setView({ parameter: input.value }));
  }
  $("#fwi-show").addEventListener("change", (e) => setView({ show: e.target.value }));
  for (const input of document.querySelectorAll('input[name="fwi-plane"]')) {
    input.addEventListener("change", () => {
      state.view.plane = input.value;
      state.view.index = middle(input.value);
      updateSlider();
      sendView();
    });
  }
  $("#fwi-position").addEventListener("input", (e) => {
    state.view.index = Number(e.target.value);
    updateSlider();
    sendView();
  });
  $("#fwi-load-example").addEventListener("click", () => {
    const file = hooks.instead();
    if (file) hooks.load(file);
  });
  $("#fwi-download").addEventListener("click", () =>
    hooks.solver().postMessage({ type: "modelNpy", parameter: state.view.parameter }),
  );
  new ResizeObserver(() => {
    draw();
    drawMisfit();
  }).observe($("#inversion-panel"));
}

/// The true model for a new configuration: its own model with a sphere.
export function resetTruth() {
  $("#truth").value = hooks.truthDefault();
}

/// The 2D switch made the configuration `before` into `after`: the true model goes with it.
/// The default for the one becomes the default for the other; one written by hand keeps its
/// spheres, moved across y as the sources were (truthAcross). Left behind, a sphere off a 2D
/// grid's one plane makes the true model the start, and the gradient nothing.
export function followSwitch(before, after) {
  const truth = $("#truth").value;
  try {
    $("#truth").value = truth === hooks.truthDefault(before) ? hooks.truthDefault(after) : truthAcross(truth, after);
  } catch {
    return; // a true model that doesn't read stays as typed, for the inversion to say why
  }
  estimateFwi();
}

/// The inversion's two configurations, with the gradient's iterations if `iterations` is set.
function pair(iterations) {
  const observed = `${hooks.name()}-observed`;
  const { start, truth } = synthetic(hooks.text(), $("#truth").value, observed);
  return {
    start: iterations == null ? start : editConfig(start, [{ path: "inversion.iterations", value: iterations }]),
    truth,
  };
}

function start(iterations) {
  let configs;
  try {
    configs = pair(iterations);
  } catch (e) {
    return showError(e.message ?? String(e));
  }
  const s = readSettings(configs.start);
  state.grid = s.grid;
  fitPlanes();
  state.view.index = Math.min(state.view.index || middle(state.view.plane), s.grid.points[NORMAL_AXIS[state.view.plane]] - 1);
  if (!state.view.index) state.view.index = middle(state.view.plane);
  offerLosses(s, configs.truth);
  state.view.parameter = s.inversion.parameters.includes(state.view.parameter) ? state.view.parameter : s.inversion.parameters[0];
  document.querySelector(`input[name="fwi-parameter"][value="${state.view.parameter}"]`).checked = true;
  updateSlider();
  showError(null);
  // A gradient shows the gradient; an inversion, its update.
  state.view.show = iterations === 0 ? "descent" : "update";
  $("#fwi-show").value = state.view.show;
  state.status = null;
  state.frame?.section?.bitmap.close();
  state.frame = null;
  $("#inversion-panel").hidden = false;
  sendView();
  // The server lists it as an inversion; its name is the configuration's.
  hooks.solver().postMessage({ type: "invert", ...configs, name: `${hooks.name()}.toml` });
  showStatus({ status: null, running: true });
}

/// The grid an attached inversion runs on, from its start.
export function attached({ start, truth }) {
  const s = readSettings(start);
  state.grid = s.grid;
  fitPlanes();
  state.view.index = middle(state.view.plane);
  $("#truth").value = truth;
  offerLosses(s, truth);
  // A picture of what it inverts, as an inversion started here shows.
  if (!s.inversion.parameters.includes(state.view.parameter)) {
    state.view.parameter = s.inversion.parameters[0];
    document.querySelector(`input[name="fwi-parameter"][value="${state.view.parameter}"]`).checked = true;
  }
  $("#inversion-panel").hidden = false;
  updateSlider();
  sendView();
}

/// The quality factors' pictures (1/Qp, 1/Qs), where the start `s` (its settings) or the true
/// model (`truth`, its text) attenuates, or the inversion inverts for them; elsewhere 1/Q is
/// 0 at every node, and the view leaves them for the first parameter inverted for.
function offerLosses(s, truth) {
  let lossy = s.model.attenuates || s.inversion.parameters.some((p) => p === "qp" || p === "qs");
  try {
    lossy ||= readSettings(truth).model.attenuates;
  } catch {} // a true model that doesn't read: the inversion says why
  for (const label of document.querySelectorAll("#inversion-panel [data-loss]")) label.hidden = !lossy;
  if (!lossy && (state.view.parameter === "qp" || state.view.parameter === "qs")) state.view.parameter = s.inversion.parameters[0];
}

/// The planes a grid offers: a 2D one has its x–z plane alone (those across y are a node thick)
/// and no position along y to choose, as the View has it.
function fitPlanes() {
  const flat = state.grid.points[1] === 1;
  $("#fwi-planes").hidden = flat;
  $("#fwi-position").hidden = flat;
  if (flat && state.view.plane !== "xz") {
    state.view.plane = "xz";
    state.view.index = 0;
    document.querySelector('input[name="fwi-plane"][value="xz"]').checked = true;
  }
}

function middle(plane) {
  const n = state.grid?.points[NORMAL_AXIS[plane]] ?? 1;
  return Math.floor((n - 1) / 2);
}

function setView(change) {
  Object.assign(state.view, change);
  sendView();
}

export function sendView() {
  hooks.solver()?.postMessage({ type: "inversionView", view: { ...state.view, gain: hooks.gain(), map: hooks.map() } });
}

/// The page's gain or colour map changed: the inversion's pictures, which the solver draws,
/// follow them while there is an inversion to show; one started or attached later is sent the
/// view then (`invert`, `attached`). A run's sections the page recolours itself.
export function lookChanged() {
  if (!$("#inversion-panel").hidden) sendView();
}

function updateSlider() {
  if (!state.grid) return;
  const axis = NORMAL_AXIS[state.view.plane];
  const slider = $("#fwi-position");
  slider.max = state.grid.points[axis] - 1;
  slider.value = state.view.index;
  slider.title = `${["x", "y", "z"][axis]} = ${formatLength(state.view.index * state.grid.spacing[axis])}`;
}

/// The solver's report: { status, running, cleared } (status: InversionView::status, or null;
/// cleared when a new configuration's set-up dropped the inversion).
export function showStatus({ status, running, cleared }) {
  state.running = running;
  if (status) state.status = status;
  if (cleared) {
    state.status = null;
    state.frame?.section?.bitmap.close();
    state.frame = null;
    $("#inversion-panel").hidden = true;
  }
  const s = state.status;
  syncStart();
  const done = s?.stage === "done";
  const resumable = !running && s && !done;
  $("#fwi-stop").disabled = !running && !resumable;
  $("#fwi-stop").textContent = resumable ? "Continue" : "Stop";
  $("#fwi-download").disabled = !s?.unknowns;
  $("#fwi-progress").value = s ? s.done / s.units : 0;
  // A live region: unchanged text isn't written again, so it isn't announced again.
  writeText($("#fwi-stage"), s ? describe(s, running) : running ? "Setting up" : "");
  const history = s?.history ?? [];
  $("#fwi-history").hidden = s?.starting_misfit == null;
  if (s?.starting_misfit != null) {
    const first = s.starting_misfit;
    const row = (it, misfit, step, trials, change) =>
      el("tr", {}, [it, misfit, step, trials, change].map((v) => el("td", { textContent: v })));
    $("#fwi-history tbody").replaceChildren(
      row("0", "100%", "", "", ""),
      ...history.map((h) =>
        row(
          String(h.iteration),
          `${+((100 * h.misfit) / first).toPrecision(3)}%`,
          h.step.toFixed(2) + (h.restarted ? "*" : ""),
          String(h.trials),
          `${(100 * h.largest_change).toFixed(1)}%`,
        ),
      ),
    );
  }
  drawMisfit();
}

/// ", stage 2 of 3 (below 8 Hz)" when the inversion has stages.
function stageOf(s) {
  const n = s.stages?.length ?? 1;
  return n > 1 ? `, stage ${s.inversion_stage + 1} of ${n}${band(s.stages[s.inversion_stage])}` : "";
}

function band(stage) {
  return stage?.max_frequency ? ` (below ${stage.max_frequency} Hz, ${stage.misfit})` : stage?.misfit ? ` (${stage.misfit})` : "";
}

function describe(s, running) {
  const what = {
    observing: `the true model's traces, shot ${s.shot + 1} of ${s.shots}`,
    starting: `the misfit and gradient at the start (${s.shots} shot(s))`,
    iterating: `iteration ${s.iteration} of ${s.iterations}${stageOf(s)}`,
    staging: `the start of stage ${s.inversion_stage + 1} of ${s.stages?.length}${band(s.stages?.[s.inversion_stage])}`,
    done: s.stopped
      ? `stopped after ${s.history.length} iteration(s): ${s.stopped}`
      : s.iterations
        ? `done: ${s.history.length} iteration(s)`
        : "done: the gradient at the start",
  }[s.stage];
  const unknowns = s.unknowns ? `; ${s.unknowns.toLocaleString()} unknowns` : "";
  return s.stage === "done" ? what + unknowns : `${running ? "Computing" : "Stopped before"} ${what}${unknowns}`;
}

/// A picture from the solver: { section, clip, low, note }.
export function showFrame(f) {
  if (f.section) {
    state.frame?.section?.bitmap.close();
    state.frame = f;
    $("#fwi-picture-note").hidden = true;
  } else if (f.note) {
    $("#fwi-picture-note").textContent = f.note;
    $("#fwi-picture-note").hidden = false;
  }
  draw();
}

function draw() {
  const canvas = $("#inversion");
  const f = state.frame;
  $("#fwi-legend").hidden = true;
  if (!state.grid || !f?.section) return clearCanvas(canvas);
  const { points, spacing } = state.grid;
  const extents = { x: (points[0] - 1) * spacing[0], y: (points[1] - 1) * spacing[1], z: (points[2] - 1) * spacing[2] };
  const [h, v] = { xz: ["x", "z"], xy: ["x", "y"], yz: ["y", "z"] }[state.view.plane];
  const axis = NORMAL_AXIS[state.view.plane];
  const coord = { x: 0, y: 1, z: 2 };
  const near = (p) => Math.abs(p[axis] / spacing[axis] - state.view.index) <= 1;
  const markers = hooks
    .markers()
    .filter((m) => near(m.position))
    .map((m) => ({ x: m.position[coord[h]], y: m.position[coord[v]], kind: m.kind }));
  const aspect = aspectOf(extents[h], extents[v]);
  fitHeight(canvas, aspect);
  plot(canvas, f.section.bitmap, {
    x: lengthAxis(extents[h], h === "z" ? "depth" : h),
    y: lengthAxis(extents[v], v === "z" ? "depth" : v),
    aspect,
    smooth: true,
    markers,
  });
  const { parameter, show } = state.view;
  drawLegend(f, parameter, show);
  const what = { model: "the model", update: "the update, m − m₀", "true-update": "the true update", descent: "−gradient, the way the misfit falls fastest" }[show];
  $("#inversion-title").textContent =
    points[1] === 1
      ? `${LABEL[parameter]}: ${what}, on the x–z plane, in 2D`
      : `${LABEL[parameter]}: ${what}, on the ${state.view.plane} plane at ${["x", "y", "z"][axis]} = ${formatLength(state.view.index * spacing[axis])}`;
}

/// The picture's colour scale, as the section's: a bar of its colours, ticks under it and
/// what the colours mean. A model is viridis from its least to its largest value whatever the
/// page's colour map; the signed pictures (updates, the gradient) are in the map, from −clip
/// to +clip (Rust's `image::ticks`, linear).
function drawLegend(f, parameter, show) {
  const unit = UNITS[parameter];
  const bar = $("#fwi-legend-bar");
  bar.dataset.scale = show === "model" ? "sequential" : "signed";
  bar.style.background = show === "model" ? "" : gradient(lut(hooks.map()));
  const marks =
    show === "model"
      ? [0, 0.5, 1].map((position) => ({ position, text: `${formatSigned(f.low + position * (f.clip - f.low))}${unit && ` ${unit}`}` }))
      : ticks(f.clip, "linear").map((t) => ({
          position: t.position,
          // m/s takes a prefix (km/s, mm/s); kg/m³ doesn't, and neither do 1/Q and the
          // gradient, which have no unit.
          text: show === "descent" || !unit ? t.label : unit === "m/s" ? `${t.si}${unit}` : `${t.label} ${unit}`,
        }));
  $("#fwi-legend-ticks").replaceChildren(...marks.map((m) => el("span", { textContent: m.text, style: `left: ${100 * m.position}%` })));
  const [more, less] = MORE[parameter];
  writeText(
    $("#fwi-legend-caption"),
    show === "model"
      ? unit
        ? `${LABEL[parameter]} in ${unit}`
        : `${LABEL[parameter]}, the reciprocal of the quality factor`
      : show === "descent"
        ? `${LABEL[parameter]}: red where ${more} would fit the data better, blue ${less}`
        : `${LABEL[parameter]}: red ${more} than the start, blue ${less}`,
  );
  $("#fwi-legend").hidden = false;
}

function drawMisfit() {
  const s = state.status;
  const canvas = $("#misfit");
  canvas.hidden = !(s?.starting_misfit != null && s.history.length);
  if (canvas.hidden) return;
  misfitChart(canvas, [s.starting_misfit, ...s.history.map((h) => h.misfit)]);
}

/// The model the solver sent, as a file.
export function savedModel({ parameter, bytes }) {
  download(new Blob([bytes], { type: "application/octet-stream" }), `${hooks.name()}-${parameter}.npy`);
}

/// Asks the solver what the inversion would need in memory; the latest answer is shown.
export function estimateFwi() {
  if ($('[data-panel="fwi"]').hidden) return;
  // The browser's inversions read no model files; the server's do.
  state.cannot = null;
  try {
    if (readSettings(hooks.text()).model.files && !hooks.server())
      state.cannot = "The browser's inversions take layers and spheres, not model files.";
  } catch {} // not a configuration: the error below says so
  offerInstead(state.cannot);
  let start;
  try {
    start = pair(null).start;
    showError(null);
  } catch (e) {
    $("#fwi-memory").hidden = true;
    return showError(e.message ?? String(e));
  }
  state.estimate += 1;
  hooks.solver()?.postMessage({ type: "estimate", toml: start, id: `fwi-${state.estimate}`, kind: "inversion" });
}

export function showEstimate({ id, memory, error }) {
  if (id !== `fwi-${state.estimate}`) return;
  // Why it can't be estimated is said first in the tab already, when the page can't run it.
  if (error && state.cannot) {
    $("#fwi-memory").hidden = true;
    return offerInstead(state.cannot);
  }
  showMemory($("#fwi-memory"), memory, error, { what: "The inversion's memory" });
  const over = !error && memory.limit != null && memory.peak > memory.limit;
  if (!over) return offerInstead(state.cannot);
  const [need, limit] = formatBytesPair(memory.peak, memory.limit);
  const where = memory.where === "server" ? "the server has" : "a browser gives one at most";
  offerInstead(`This inversion needs ${need} of memory; ${where} ${limit}.`);
}

/// Says why the configuration can't be inverted here (`reason`), first in the tab, with an
/// example that can be to load instead, and holds Invert and Gradient back; or, with no
/// reason (null), offers nothing and lets them go.
function offerInstead(reason) {
  state.blocked = reason;
  syncStart();
  $("#fwi-instead").hidden = reason === null;
  if (reason === null) return;
  writeText($("#fwi-instead-why"), reason);
  $("#fwi-load-example").hidden = !hooks.instead();
}

/// Invert and Gradient: not while an inversion runs, nor while it couldn't (the reason, at the
/// top of the tab, says why on hover too).
function syncStart() {
  for (const id of ["#fwi-run", "#fwi-gradient"]) {
    const button = $(id);
    button.disabled = state.running || state.blocked !== null;
    button.title = state.blocked !== null ? `${state.blocked} (See the top of the tab.)` : button.dataset.title;
  }
}

/// Shows why the inversion can't be set up, or clears the last such message.
function showError(message) {
  const box = $("#fwi-stage");
  if (message) {
    writeText(box, message);
    box.classList.add("warn");
  } else if (box.classList.contains("warn")) {
    box.textContent = "";
    box.classList.remove("warn");
  }
}
