// The settings form: controls that show what the configuration sets and write changes back
// into its text (config.js), which stays the source of truth. Controls name what they edit:
// data-path (a dotted path, with data-index for an entry of an array), data-source (a key of
// the chosen source), data-inversion (a key of [inversion]; data-optional where empty leaves
// it out), data-range (an [inversion] range) and data-scale (an [inversion.scale] factor).

import { accuracy } from "./accuracy.js";
import { configError, editConfig, placed, readSettings, to2d, to3d } from "./config.js";
import { addHelp, renameHelp } from "./help.js";
import { $, el, formatLength, writeText } from "./util.js";

/// The tables' columns, as each input is named ("Layer 2, vp (m/s)"): a card on a narrow
/// screen shows each number under a name (style.css's `::before`s), which must be in the
/// input's (WCAG 2.5.3, Label in Name), so a voice user can say what they see.
const LAYER_COLUMNS = ["top (m)", "vp (m/s)", "vs (m/s)", "ρ (kg/m³)", "qp", "qs"];
const SPHERE_COLUMNS = ["centre x (m)", "centre y (m)", "centre z (m)", "radius (m)", "vp (m/s)", "vs (m/s)", "ρ (kg/m³)", "qp", "qs"];
const LINE_COLUMNS = ["from x (m)", "from y (m)", "from z (m)", "to x (m)", "to y (m)", "to z (m)", "count"];
const POINT_COLUMNS = ["x (m)", "y (m)", "z (m)"];

/// What a source's size is, by its wavelet, as config.rs's SourceConfig says: the wavelet is
/// the moment rate of a moment source (an explosion, a double couple, a moment tensor) and
/// the force of a force; a Ricker wavelet peaks at 1, so the size is a peak, and a Gaussian
/// has unit area, so it is the final moment or the impulse. [words, unit] for each.
const SIZES = {
  moment: { ricker: ["Peak moment rate", "N·m/s"], gaussian: ["Final moment", "N·m"] },
  force: { ricker: ["Peak force", "N"], gaussian: ["Impulse", "N·s"] },
};

let current = null;
let source = 0;
// The nodes across y a configuration had before the 2D switch made it 2D, to go back to; with
// none (a 2D example), going 3D takes as many as the smaller of x and z. to3d raises either to
// what leaves room between the absorbing layers across y.
let nyBefore = null;
let hooks = { text: () => "", change: () => {}, info: () => null, plan: () => null, planned: () => null, switched: () => {} };

/// Binds the controls. `text()` is the configuration being edited, `change(text)` takes the
/// edited text, `info()` is the applied run's info and `plan()` the plan of the text as it
/// stands (for their time steps), if any, `planned()` the latest plan made ({text, plan} or
/// {text, error}: the text's own, or the one before while its model files come), and
/// `switched(before, after)` follows the 2D switch's change of the configuration (the FWI
/// tab's true model goes with it). Every field the page writes with `data-help` gets its ⓘ.
export function initForm(h) {
  hooks = h;
  addHelp();
  // Before any of the handlers below, as the event goes down to its control.
  for (const root of [$("#settings"), $("#fwi-fields")]) {
    for (const type of ["change", "click"]) root.addEventListener(type, catchUp, true);
  }
  for (const input of document.querySelectorAll("[data-path]")) {
    input.addEventListener("change", () => editPath(input));
  }
  for (const input of document.querySelectorAll("[data-source]")) {
    input.addEventListener("change", () => editSource(input));
  }
  for (const input of document.querySelectorAll("[data-inversion]")) {
    input.addEventListener("change", () => editInversion(input));
  }
  for (const input of document.querySelectorAll("[data-range]")) {
    input.addEventListener("change", () => editRange(input));
  }
  for (const input of document.querySelectorAll("[data-scale]")) input.addEventListener("change", () => editScale(input));
  for (const input of document.querySelectorAll("[data-band]")) input.addEventListener("change", editBand);
  for (const input of document.querySelectorAll('input[name="dt-mode"]')) {
    input.addEventListener("change", () => switchTimeStep(input.value));
  }
  $("#courant").addEventListener("change", (e) =>
    apply([
      { path: "time.courant", value: number(e.target) },
      { path: "time.dt", value: null },
    ]),
  );
  $("#dt").addEventListener("change", (e) => {
    const dt = number(e.target);
    if (dt != null) apply([{ path: "time.dt", value: dt }, { path: "time.courant", value: null }]);
  });
  // A mechanism takes the place of the one before, its size kept (settings/form.rs's
  // set_mechanism): a source with two is one a run refuses.
  $("#mechanism").addEventListener("change", (e) => apply([{ path: `source.${source}`, mechanism: e.target.value }]));
  $("#source-pick").addEventListener("change", (e) => {
    source = Number(e.target.value);
    fill();
  });
  $("#source-copy").addEventListener("click", () => {
    const n = current.sources.length;
    if (apply([{ path: "source", copy: source }])) source = n;
    fill();
  });
  $("#source-remove").addEventListener("click", () => {
    if (current.sources.length < 2) return;
    apply([{ path: `source.${source}`, value: null }]);
    source = Math.max(0, source - 1);
    fill();
  });
  for (const box of document.querySelectorAll("#components input")) {
    box.addEventListener("change", () => {
      const picked = [...document.querySelectorAll("#components input:checked")].map((b) => b.value);
      if (!picked.length) return fill();
      apply([{ path: "receivers.components", value: picked }]);
    });
  }
  for (const box of document.querySelectorAll("#fwi-parameters input")) {
    box.addEventListener("change", () => {
      const picked = [...document.querySelectorAll("#fwi-parameters input:checked")].map((b) => b.value);
      if (!picked.length) return fill();
      apply([...inversionSection(), { path: "inversion.parameters", value: picked }]);
    });
  }
  $("#two-d").addEventListener("change", (e) => switchDimensions(e.target.checked));
  $("#layer-add").addEventListener("click", addLayer);
  $("#sphere-add").addEventListener("click", addSphere);
  $("#line-add").addEventListener("click", addLine);
  $("#point-add").addEventListener("click", addPoint);
  $("#fwi-stage-add").addEventListener("click", addStage);
  $("#fwi-stages").addEventListener("change", (e) => editStage(e.target));
  $("#fwi-stages").addEventListener("click", (e) => {
    const card = e.target.closest(".stage-remove") && e.target.closest(".stage");
    if (card) removeStage(card.stage);
  });
  $("#snapshot-add").addEventListener("click", addSnapshot);
  $("#snapshots").addEventListener("change", (e) => editSnapshot(e.target));
  $("#snapshots").addEventListener("click", (e) => {
    const card = e.target.closest(".snapshot-remove") && e.target.closest(".snapshot");
    if (card) apply([{ path: `snapshot.${card.snapshot}`, value: null }]);
  });
  // Disabled until there is a configuration to show: an edit needs one to write into.
  refreshForm(hooks.text());
}

/// Shows what `text` sets; a configuration that doesn't parse (or none) leaves the form as it
/// was, disabled, with the reason.
export function refreshForm(text) {
  let s;
  try {
    s = readSettings(text);
  } catch (e) {
    // The reason in one line, its place first, as the editor says it (config.js's
    // configError), not toml's lines with the source quoted, which a paragraph runs together.
    // Said on the Settings tab, where the editor is; the FWI tab's line, for refused edits,
    // goes.
    const why = configError(text);
    $("#settings-error").textContent = text.trim()
      ? `The form follows the configuration once it reads: ${why ? placed(why) : (e.message ?? e)}`
      : "The form follows the configuration once there is one: write it in the Configuration (TOML) box below, or choose an example";
    $("#settings-error").hidden = false;
    $("#fwi-error").hidden = true;
    setDisabled(true);
    return null;
  }
  for (const line of ERROR_LINES) $(line).hidden = true;
  setDisabled(false);
  current = s;
  readFrom = text;
  source = Math.min(source, s.sources.length - 1);
  fill();
  showAccuracy();
  return s;
}

/// The Settings tab's accuracy badge: how well the grid samples the waves, by the Plan tab's
/// rule and in its words (accuracy.js), from the plan the page made of the text as it is
/// edited, so a keystroke asks the WebAssembly for nothing more. Hidden without a plan (a
/// text that can't be planned says why in the memory line); the plan of the text before,
/// shown while this one's model files come, dimmed.
export function showAccuracy() {
  const planned = hooks.planned();
  const box = $("#settings-accuracy");
  box.hidden = !planned?.plan;
  if (planned?.plan) {
    const a = accuracy(planned.plan);
    const badge = $("#settings-accuracy-level");
    badge.dataset.level = a.level;
    writeText(badge, a.word);
    writeText($("#settings-accuracy-said"), a.said);
    box.dataset.pending = planned.text !== hooks.text();
  }
  // Last after a fill (refreshForm) and after a plan comes, as the badge's lines move what
  // is under them too.
  keepAddInView();
}

/// The buttons that put an entry in above themselves, keeping the focus.
const ADDS = ["#line-add", "#point-add", "#snapshot-add", "#layer-add", "#sphere-add", "#fwi-stage-add"];

/// An Add button that holds the focus stays in view: the entry it put in above it, a card a
/// few lines tall, pushed it and its focus ring below the window's foot on a laptop (Add a
/// line or a stage at 1280 × 900, reached by Tab), and a browser doesn't follow a focused
/// element that moves. `nearest` scrolls only that far, and the page's scroll-padding keeps
/// it clear of the sticky bars.
function keepAddInView() {
  const add = document.activeElement;
  if (ADDS.some((id) => $(id) === add)) add.scrollIntoView({ block: "nearest" });
}

/// The settings last read.
export const settings = () => current;

/// The text `current` was read from.
let readFrom = null;

/// The form follows the editor once typing has rested (app.js's `edited`, 300 ms), and an
/// edit builds on what the form read last (an array's other elements, a row's entry), so one
/// made before would write the text before over what was just typed: then the form reads the
/// text as it is first, the control acted on keeping what the visitor gave it (`change` fires
/// once the focus has left it, so the fill doesn't spare it).
function catchUp(e) {
  const text = hooks.text();
  if (text === readFrom) return;
  const control = e.target;
  const checks = control.type === "checkbox" || control.type === "radio";
  const kept = checks ? control.checked : control.value;
  refreshForm(text);
  if (!["INPUT", "SELECT", "TEXTAREA"].includes(control.tagName)) return;
  if (checks) control.checked = kept;
  else control.value = kept;
}

/// A configuration of its own (an example chosen): what the form remembered of the one
/// before (the source shown, the nodes across y before a 2D switch) goes.
export function newConfiguration() {
  source = 0;
  nyBefore = null;
}

/// The 2D switch: one node across y and every y at 0, or back to 3D with every y in the
/// middle of the grid (config.js's to2d and to3d, comments kept).
function switchDimensions(flat) {
  const [nx, ny, nz] = current.grid.points;
  let text;
  try {
    if (flat) {
      text = to2d(hooks.text());
      nyBefore = ny;
    } else {
      text = to3d(hooks.text(), nyBefore ?? Math.min(nx, nz));
    }
  } catch (e) {
    refuse(e);
    return;
  }
  const before = hooks.text();
  hooks.change(text);
  hooks.switched(before, text);
}

function setDisabled(disabled) {
  // A field's help still opens: it says what the field is for, which may be why it fails.
  for (const e of document.querySelectorAll("#settings input, #settings select, #settings button:not(.help-button), #fwi-fields input, #fwi-fields select, #fwi-fields button:not(.help-button)")) {
    e.disabled = disabled;
  }
}

/// Applies `edits` to the configuration; false (and the reason shown) if they fail.
function apply(edits) {
  try {
    hooks.change(editConfig(hooks.text(), edits));
    return true;
  } catch (e) {
    refuse(e);
    return false;
  }
}

/// The lines under the Settings and FWI tabs' headings that say why an edit was refused.
const ERROR_LINES = ["#settings-error", "#fwi-error"];

/// An edit the configuration refused: why, on both tabs' lines, so the one in view says it
/// (the other is hidden with its tab), until the next edit is written; and every field shows
/// what the configuration holds again, the one typed in too, rather than a value it hasn't.
function refuse(e) {
  for (const line of ERROR_LINES) {
    $(line).textContent = String(e.message ?? e);
    $(line).hidden = false;
  }
  restore();
}

/// While set, `setValue` writes the field being typed in too.
let restoring = false;

/// Puts what the configuration holds into every field, the focused one too: after an edit
/// refused, or a field left empty that can't be, it holds what isn't written.
function restore() {
  restoring = true;
  try {
    fill();
  } finally {
    restoring = false;
  }
}

/// A number input's value, or null when it is empty.
function number(input) {
  return input.value.trim() === "" ? null : Number(input.value);
}

function get(object, path) {
  return path.split(".").reduce((o, k) => o?.[k], object);
}

function editPath(input) {
  const path = input.dataset.path;
  // An empty text field, or a number one that may be left out (data-optional), is the
  // default: its key goes (output.dir's "out", the attenuation's reference frequency).
  if ((input.type === "text" || "optional" in input.dataset) && input.value.trim() === "") return apply([{ path, value: null }]);
  let value =
    input.type === "checkbox" ? input.checked : input.type === "number" || input.dataset.type === "int" ? number(input) : input.value;
  if (value === null) return restore();
  if (input.dataset.index !== undefined) {
    const array = [...get(current, path)];
    array[Number(input.dataset.index)] = value;
    // One spacing for all three axes is written as one number.
    value = path === "grid.spacing" && array.every((h) => h === array[0]) ? array[0] : array;
  }
  apply([{ path, value }]);
}

function editSource(input) {
  const key = input.dataset.source;
  const path = `source.${source}.${key}`;
  if (input.dataset.index !== undefined) {
    // One coordinate of a position or one component of a force, the others as they are.
    const array = [...current.sources[source][key]];
    const v = number(input);
    if (v === null) return restore();
    array[Number(input.dataset.index)] = v;
    return apply([{ path, value: array }]);
  }
  const value = input.type === "number" ? number(input) : input.value;
  if (value === null) return restore();
  apply([{ path, value }]);
}

/// An [inversion] section to write into, if there is none yet.
function inversionSection() {
  return current.inversion ? [] : [{ path: "inversion.observed", value: "observed" }];
}

function editInversion(input) {
  const key = input.dataset.inversion;
  const value = input.type === "checkbox" ? input.checked : input.tagName === "SELECT" ? choice(input.value) : number(input);
  // Empty, a key that may be left out goes (fixed_above and fixed_below: none; reconstruct:
  // by machine); other numbers can't be empty.
  if (value === null && !("optional" in input.dataset)) return restore();
  apply([...inversionSection(), { path: `inversion.${key}`, value }]);
}

/// A select's value as the TOML has it: none ("", the key left out), a boolean or words.
const choice = (v) => (v === "" ? null : v === "true" ? true : v === "false" ? false : v);

/// A parameter's step factor ([inversion.scale]): empty is 1, the default, and its key goes;
/// with every factor 1 the table goes too, rather than stay an empty header saying nothing.
function editScale(input) {
  const key = input.dataset.scale;
  const v = number(input);
  const scale = { ...(current.inversion ?? current.inversion_defaults).scale, [key]: v ?? 1 };
  if (Object.values(scale).every((w) => w === 1)) return current.inversion ? apply([{ path: "inversion.scale", value: null }]) : fill();
  apply([...inversionSection(), { path: `inversion.scale.${key}`, value: v }]);
}

function editRange(input) {
  const key = input.dataset.range;
  const pair = [...document.querySelectorAll(`[data-range="${key}"]`)].map(number);
  const value = pair.every((v) => v !== null) ? pair : null;
  if (value === null && pair.some((v) => v !== null)) return; // wait for the other end
  apply([...inversionSection(), { path: `inversion.${key}`, value }]);
}

/// The band Q is held over: both ends, or neither for the default; one alone waits for the
/// other, as an [inversion] range does.
function editBand() {
  const pair = [...document.querySelectorAll("[data-band]")].map(number);
  if (pair.every((v) => v === null)) return apply([{ path: "attenuation.band", value: null }]);
  if (pair.every((v) => v !== null)) apply([{ path: "attenuation.band", value: pair }]);
}

function switchTimeStep(mode) {
  const t = current.time;
  if (mode === "dt") {
    // Start from the step the configuration takes as it stands (its plan), or else the
    // applied run's.
    const dt = t.dt ?? hooks.plan()?.dt ?? hooks.info()?.dt;
    $("#dt-field").hidden = false;
    $("#courant-field").hidden = true;
    if (dt) apply([{ path: "time.dt", value: +dt.toPrecision(4) }, { path: "time.courant", value: null }]);
  } else {
    $("#dt-field").hidden = true;
    $("#courant-field").hidden = false;
    apply([{ path: "time.dt", value: null }]);
  }
}

/// A faster layer halfway from the last one's top to the bottom, with its quality factors.
function addLayer() {
  const layers = current.model.layers;
  const last = layers[layers.length - 1];
  const depth = (current.grid.points[2] - 1) * current.grid.spacing[2];
  const top = +(last ? (last.top + depth) / 2 : 0).toFixed(1);
  const props = last ?? { vp: 3000, vs: 1730, rho: 2400 };
  apply([
    {
      path: `model.layer.${layers.length}`,
      value: { top, vp: round(props.vp * 1.2), vs: round(props.vs * 1.2), rho: round(props.rho * 1.05), ...losses(props) },
    },
  ]);
}

/// The quality factors `m` (a layer, a sphere) gives, to write into another; none it leaves out.
const losses = (m) => Object.fromEntries(["qp", "qs"].filter((q) => m[q] != null).map((q) => [q, m[q]]));

function addSphere() {
  const { points, spacing } = current.grid;
  const extent = points.map((n, a) => (n - 1) * spacing[a]);
  const center = extent.map((e) => round(e / 2));
  // A 2D grid has no extent across y: its sphere is a disc, sized by x and z.
  const radius = round(Math.min(...extent.filter((_, a) => points[a] > 1)) / 8);
  const layers = current.model.layers;
  const at = [...layers].reverse().find((l) => l.top <= center[2]) ?? layers[0];
  apply([
    {
      path: `model.sphere.${current.model.spheres.length}`,
      value: { center, radius, vp: round(at.vp * 1.1), vs: round(at.vs * 1.1), rho: at.rho, ...losses(at) },
    },
  ]);
}

/// A line of receivers along x on the surface, one per node between the side layers, as
/// the forward examples have theirs, through the middle across y (y = 0 in 2D); in an
/// inversion, `clear()` nodes further in, as the inversion examples have theirs.
function addLine() {
  const { points, spacing } = current.grid;
  const [first, last] = [current.boundary.pml_width + clear(), points[0] - 1 - current.boundary.pml_width - clear()];
  let [from, to, count] = [first * spacing[0], last * spacing[0], last - first + 1];
  // A grid with no node between its side layers: one receiver in the middle.
  if (count < 1) [from, to, count] = [middle(0), middle(0), 1];
  const [y, z] = [middle(1), surface()];
  apply([{ path: `receivers.line.${current.receivers.lines.length}`, value: { from: [round(from), y, z], to: [round(to), y, z], count } }]);
}

/// A receiver above the middle of the grid, on the surface.
function addPoint() {
  apply([{ path: `receivers.point.${current.receivers.points.length}`, value: { position: [middle(0), middle(1), surface()] } }]);
}

/// The nodes a receiver added to an inversion keeps between itself and an absorbing layer:
/// the stencil's half length (order 8's 4), as sphere-inversion's and Marmousi2's lines do.
/// Nearer, it reads velocities the layer damps, and the gradient is then approximate (the
/// command line warns: `Simulation::receivers_next_to_layers`). A forward run's receivers
/// may go up to the layers, as the forward examples' do.
const clear = () => (current.inversion ? current.scheme.order / 2 : 0);

/// A vz section on the x–z plane through the first source (the middle across y without
/// one; y = 0 in 2D), ten over the run.
function addSnapshot() {
  const at = current.sources[0]?.position[1] ?? middle(1);
  const interval = Number((current.time.duration / 10).toPrecision(2));
  apply([{ path: `snapshot.${current.snapshots.length}`, value: { field: "vz", plane: "xz", at, interval } }]);
}

/// A snapshot's field, select or check box, written. A plane becoming a volume is written
/// as .npy alone, as a run writes one (snapshot.rs); an interval and a clip are positive,
/// and an empty clip leaves the run its own; a snapshot keeps one format at least. What is
/// refused shows what is written again.
function editSnapshot(control) {
  const card = control.closest(".snapshot");
  const i = card.snapshot;
  const snapshot = current.snapshots[i];
  const path = `snapshot.${i}`;
  if (control.type === "checkbox") {
    const formats = [...card.querySelectorAll(".checks input:checked")].map((box) => box.value);
    if (!formats.length) return void (control.checked = true);
    return apply([{ path: `${path}.formats`, value: formats }]);
  }
  const key = control.dataset.key;
  if (control.tagName === "SELECT") {
    const edits = [{ path: `${path}.${key}`, value: control.value }];
    if (control.value === "volume" && !snapshot.formats.includes("npy")) edits.push({ path: `${path}.formats`, value: ["npy"] });
    return apply(edits);
  }
  const value = number(control);
  if (key === "clip" && value === null) return apply([{ path: `${path}.clip`, value: null }]);
  if (value === null || (key !== "at" && !(value > 0))) return void (control.value = snapshot[key] ?? "");
  apply([{ path: `${path}.${key}`, value }]);
}

/// The snapshots, a card each from index.html's template, kept in place while there are as
/// many, so the field being typed in, and the focus, stay put. Each control is named for its
/// card ("Snapshot 2, interval (s)"), again on each fill, as a card kept in place may be the
/// next snapshot's after one above it goes; "at" names its axis, and a clip its unit.
function fillSnapshots(s) {
  const list = $("#snapshots");
  const at = focusIn(list);
  if (list.children.length !== s.snapshots.length) {
    list.replaceChildren(...s.snapshots.map(() => $("#snapshot-card").content.firstElementChild.cloneNode(true)));
  }
  s.snapshots.forEach((snapshot, i) => {
    const card = list.children[i];
    const what = `Snapshot ${i + 1}`;
    card.snapshot = i;
    card.setAttribute("aria-label", what);
    writeText(card.querySelector(".snapshot-name"), what);
    const volume = snapshot.plane === "volume";
    const at = card.querySelector(".snapshot-at");
    at.hidden = volume;
    writeText(at.querySelector("span"), volume ? "at" : `at ${NORMAL[snapshot.plane]} (m)`);
    writeText(card.querySelector('[data-key="clip"]').previousElementSibling, `clip (${snapshot.field === "p" ? "Pa" : "m/s"})`);
    for (const control of card.querySelectorAll("[data-key]")) {
      setValue(control, snapshot[control.dataset.key]);
      control.setAttribute("aria-label", `${what}, ${control.previousElementSibling.textContent}`);
    }
    for (const box of card.querySelectorAll(".checks input")) {
      box.checked = snapshot.formats.includes(box.value);
      // A volume is written as .npy alone.
      box.disabled = volume && box.value === "png";
      box.setAttribute("aria-label", `${what}, ${box.nextElementSibling.textContent}`);
    }
    card.querySelector(".snapshot-remove").setAttribute("aria-label", `Remove snapshot ${i + 1}`);
  });
  keepFocus(list, at, ".snapshot-remove", "#snapshot-add");
}

/// The axis along a plane's normal, along which its `at` is.
const NORMAL = { xy: "z", xz: "y", yz: "x" };

/// The middle of the grid along axis `a`.
const middle = (a) => round(((current.grid.points[a] - 1) * current.grid.spacing[a]) / 2);

/// The depth of the surface, z = 0, or without a free surface the first node under the
/// absorbing layer at the top, which would damp what a receiver in it reads (in an
/// inversion, `clear()` nodes under it).
const surface = () => (current.boundary.free_surface ? 0 : round((current.boundary.pml_width + clear()) * current.grid.spacing[2]));

const round = (v) => Math.round(v * 10) / 10;

/// Puts the settings into the controls.
function fill() {
  const s = current;
  if (!s) return;
  for (const input of document.querySelectorAll("[data-path]")) {
    let v = get(s, input.dataset.path);
    if (input.dataset.index !== undefined) v = v?.[Number(input.dataset.index)];
    setValue(input, v);
  }
  // The side layers' damping and the slope are the free surface's (config.rs).
  for (const id of ["#sponge-field", "#slope-field"]) $(id).hidden = !s.boundary.free_surface;
  const [nx, ny, nz] = s.grid.points;
  const flat = ny === 1;
  $("#two-d").checked = flat;
  const ext = s.grid.points.map((n, a) => formatLength((n - 1) * s.grid.spacing[a]));
  $("#grid-extent").textContent = flat
    ? `${ext[0]} × ${ext[2]} (x × z), ${(nx * nz / 1e3).toFixed(1)} k nodes`
    : `${ext.join(" × ")}, ${(nx * ny * nz / 1e6).toFixed(2)} M nodes`;

  // The time step: a Courant fraction (empty for the default) or dt.
  const mode = s.time.dt != null ? "dt" : "courant";
  document.querySelector(`input[name="dt-mode"][value="${mode}"]`).checked = true;
  $("#dt-field").hidden = mode !== "dt";
  $("#courant-field").hidden = mode !== "courant";
  // The default in words under the field, whole: "0.85 (default)" in the field was cut short
  // (96 px in CI's DejaVu Sans, "0.3 (default)" 87, where its 110 px show 81 beside the
  // arrows), and a placeholder is gone once typed over. The number alone (31 px) stays in
  // the field, as what an empty one runs at.
  $("#courant").placeholder = String(s.time.default_courant);
  writeText($("#courant-default"), courantDefault(s));
  $("#courant").value = s.time.courant ?? "";
  $("#dt").value = s.time.dt ?? "";

  // Sources.
  $("#source-pick").replaceChildren(
    ...s.sources.map((src, i) => el("option", { value: i, textContent: `Source ${i + 1} of ${s.sources.length}` })),
  );
  $("#source-pick").value = source;
  $("#source-remove").disabled = s.sources.length < 2;
  const src = s.sources[source];
  if (src) {
    showMechanism(src, flat);
    for (const input of document.querySelectorAll("[data-source]")) setValue(input, sourceValue(src, input));
  }

  // Receivers.
  for (const box of document.querySelectorAll("#components input")) box.checked = s.receivers.components.includes(box.value);
  const r = s.receivers;
  // The last line or point stays: a run without receivers records no traces.
  const last = r.lines.length + r.points.length < 2;
  fillRows(
    "#receiver-lines",
    r.lines,
    (l, i) => [
      ...l.from.map((v, a) => [`receivers.line.${i}.from`, v, a]),
      ...l.to.map((v, a) => [`receivers.line.${i}.to`, v, a]),
      [`receivers.line.${i}.count`, l.count, undefined, "count"],
    ],
    (i) => (last ? null : `receivers.line.${i}`),
    { what: "Line", columns: LINE_COLUMNS, add: "#line-add" },
  );
  $("#receiver-lines").hidden = !r.lines.length;
  fillRows(
    "#receiver-points",
    r.points,
    (p, i) => p.position.map((v, a) => [`receivers.point.${i}.position`, v, a]),
    (i) => (last ? null : `receivers.point.${i}`),
    { what: "Point", columns: POINT_COLUMNS, add: "#point-add" },
  );
  $("#receiver-points").hidden = !r.points.length;
  writeText($("#receiver-count"), `${r.count} receiver${r.count === 1 ? "" : "s"} in all.`);

  fillSnapshots(s);

  // The model.
  $("#model-files").hidden = !s.model.files;
  for (const id of ["#layers-field", "#spheres-field", "#interfaces-field"]) $(id).hidden = s.model.files;
  fillRows(
    "#layers",
    s.model.layers,
    (l, i) => [
      ...[
        ["top", l.top],
        ["vp", l.vp],
        ["vs", l.vs],
        ["rho", l.rho],
      ].map(([k, v]) => [`model.layer.${i}.${k}`, v]),
      ...qualities(`model.layer.${i}`, l),
    ],
    (i) => (s.model.layers.length > 1 ? `model.layer.${i}` : null),
    { what: "Layer", columns: LAYER_COLUMNS, add: "#layer-add" },
  );
  fillRows(
    "#spheres",
    s.model.spheres,
    (sp, i) => [
      ...sp.center.map((c, a) => [`model.sphere.${i}.center`, c, a]),
      [`model.sphere.${i}.radius`, sp.radius],
      [`model.sphere.${i}.vp`, sp.vp],
      [`model.sphere.${i}.vs`, sp.vs],
      [`model.sphere.${i}.rho`, sp.rho],
      ...qualities(`model.sphere.${i}`, sp),
    ],
    (i) => `model.sphere.${i}`,
    { what: "Sphere", columns: SPHERE_COLUMNS, add: "#sphere-add" },
  );
  $("#spheres").hidden = s.model.files || !s.model.spheres.length;
  fillAttenuation(s);

  // [inversion], or what it would be.
  const inv = s.inversion ?? s.inversion_defaults;
  for (const box of document.querySelectorAll("#fwi-parameters input")) box.checked = inv.parameters.includes(box.value);
  // The quality factors where the model attenuates, or where the TOML holds them already (one
  // ticked, a factor that isn't 1), so that what it holds can be seen and taken out.
  for (const label of document.querySelectorAll("#fwi-parameters [data-loss]")) {
    const box = label.querySelector("input");
    label.hidden = !s.model.attenuates && !box.checked;
  }
  for (const label of document.querySelectorAll("#fwi-fields .trio [data-loss]")) {
    const key = label.querySelector("input").dataset.scale;
    label.hidden = !s.model.attenuates && (inv.scale[key] ?? 1) === 1;
  }
  for (const input of document.querySelectorAll("[data-inversion]")) setValue(input, inv[input.dataset.inversion]);
  sayByMachine(s.model.attenuates);
  // The water level and the receivers' runs are the illumination's (Inversion::new takes the
  // level only to divide by it, and the receivers' side multiplies the sources').
  $("#fwi-water-level-field").hidden = !inv.precondition;
  $("#fwi-receiver-runs-field").hidden = !inv.precondition;
  fillStages(inv);
  for (const input of document.querySelectorAll("[data-range]")) setValue(input, inv[input.dataset.range]?.[Number(input.dataset.index)]);
  for (const input of document.querySelectorAll("[data-scale]")) setValue(input, inv.scale[input.dataset.scale]);
}

/// What "By machine" (reconstruct left out) does, under the select: the page's inversions run
/// alone on a CPU, which rebuilds an elastic model's forward wavefields (index.html's words,
/// kept); one that attenuates is replayed whatever the machine (Inversion::strategy), as a
/// step that loses can't be taken back, and reconstruct = true is refused.
const REPLAYED = "By machine: replayed from checkpoints, since the model attenuates (qp, qs) and a step that loses can't be taken back; Rebuilt is refused.";
let rebuilt = null;
function sayByMachine(attenuates) {
  const hint = $("#fwi-reconstruct-default");
  rebuilt ??= [...hint.childNodes];
  if (hint.dataset.attenuates === String(attenuates)) return;
  hint.dataset.attenuates = attenuates;
  if (attenuates) hint.textContent = REPLAYED;
  else hint.replaceChildren(...rebuilt);
}

/// The inversion's stages ([[inversion.stage]]), a card each from index.html's template,
/// kept in place while there are as many, as the snapshots' are, each control named for its
/// card ("Stage 2, below (Hz)"). With stages the inversion's own iterations field steps
/// aside, as a run refuses iterations beside them (InversionConfig::stages), and the total
/// is said under the cards, as the inversion counts its iterations over every stage.
function fillStages(inv) {
  const stages = inv.stage ?? [];
  const list = $("#fwi-stages");
  const at = focusIn(list);
  if (list.children.length !== stages.length) {
    list.replaceChildren(...stages.map(() => $("#fwi-stage-card").content.firstElementChild.cloneNode(true)));
  }
  stages.forEach((stage, i) => {
    const card = list.children[i];
    const what = `Stage ${i + 1}`;
    card.stage = i;
    card.setAttribute("aria-label", what);
    writeText(card.querySelector(".stage-name"), what);
    for (const control of card.querySelectorAll("[data-stage]")) {
      setValue(control, stage[control.dataset.stage]);
      control.setAttribute("aria-label", `${what}, ${control.previousElementSibling.textContent}`);
    }
    card.querySelector(".stage-remove").setAttribute("aria-label", `Remove stage ${i + 1}`);
    // Its mutes stay as the TOML has them; the form doesn't edit them.
    const mutes = stage.mute?.length ?? 0;
    const note = card.querySelector(".stage-mutes");
    note.hidden = !mutes;
    writeText(note, mutes === 1 ? "Its mute stays as the TOML has it." : `Its ${mutes} mutes stay as the TOML has them.`);
  });
  $("#fwi-iterations-field").hidden = stages.length > 0;
  const total = stages.reduce((n, s) => n + s.iterations, 0);
  writeText($("#fwi-stages-total"), stages.length ? `${total} iteration${total === 1 ? "" : "s"} over ${stages.length} stage${stages.length === 1 ? "" : "s"}` : "None: the iterations above, on the traces as recorded.");
  // Enabled with the form (refreshForm fills it after enabling it), unless there is no
  // corner to halve.
  const add = $("#fwi-stage-add");
  add.disabled = !lowerCorner();
  add.title = lowerCorner() ? "" : "A stage's corner halves the sources' dominant frequency: add a source first";
  keepFocus(list, at, ".stage-remove", "#fwi-stage-add");
}

/// The corner of a stage put in first: half the first stage's, or half the sources' dominant
/// frequency before the traces as recorded (settings/form.rs's source_frequency), to three
/// figures; none without a source.
function lowerCorner() {
  const first = (current?.inversion ?? current?.inversion_defaults)?.stage?.[0];
  const corner = first?.max_frequency ?? current?.source_frequency;
  return corner ? Number((corner / 2).toPrecision(3)) : null;
}

/// Puts a stage in first, with the first's iterations; with none, writes two, the first
/// low-passed and the second the traces as recorded, each with the inversion's iterations,
/// which go, as a run takes no iterations beside stages.
function addStage() {
  const corner = lowerCorner();
  if (!corner) return;
  const inv = current.inversion ?? current.inversion_defaults;
  const stages = inv.stage ?? [];
  if (stages.length) return apply([{ path: "inversion.stage.0", insert: { max_frequency: corner, iterations: stages[0].iterations } }]);
  apply([
    ...inversionSection(),
    { path: "inversion.stage.0", insert: { max_frequency: corner, iterations: inv.iterations } },
    { path: "inversion.stage.1", insert: { iterations: inv.iterations } },
    { path: "inversion.iterations", value: null },
  ]);
}

/// Takes stage `i` out, its mutes with it; the last one's iterations go back to the
/// inversion, so it runs as many on the traces as recorded.
function removeStage(i) {
  const stages = current.inversion.stage;
  const edits = [{ path: `inversion.stage.${i}`, value: null }];
  if (stages.length === 1) edits.push({ path: "inversion.iterations", value: stages[0].iterations });
  apply(edits);
}

/// A stage's field written: an empty corner is the traces as recorded and "As above" the
/// inversion's misfit, each a key left out; the iterations can't be empty.
function editStage(control) {
  const i = control.closest(".stage").stage;
  const key = control.dataset.stage;
  const value = control.tagName === "SELECT" ? choice(control.value) : number(control);
  if (value === null && key === "iterations") return restore();
  apply([{ path: `inversion.stage.${i}.${key}`, value }]);
}

/// A layer's or sphere's quality factors as cells of fillRows (`path` the layer's or sphere's),
/// empty where it gives none, which loses nothing that way: qs's placeholder ∞, and qp's what
/// an empty qp takes, P waves losing what their shear part does, 3/4 (vp/vs)² qs (model.rs's
/// `losses`), or ∞ without shear losses. That is also the most a qp may be, so it is cut to
/// a whole number, within the model's allowance of a millionth, not rounded: 67.7 or 68 for
/// 67.66 would be refused if typed.
function qualities(path, m) {
  const qp = m.qs != null && m.vs > 0 ? String(Math.floor(0.75 * (m.vp / m.vs) ** 2 * m.qs * (1 + 1e-6))) : "∞";
  return [
    [`${path}.qp`, m.qp, undefined, "q", qp],
    [`${path}.qs`, m.qs, undefined, "q", "∞"],
  ];
}

/// [attenuation], shown where the model attenuates alone (a model without qp or qs ignores
/// it, config.rs), with what a band and a reference frequency left out take, as placeholders
/// and in words under the fields (settings/form.rs's attenuation_defaults, a run's).
function fillAttenuation(s) {
  const a = s.attenuation;
  $("#attenuation-fields").hidden = !s.model.attenuates;
  for (const input of document.querySelectorAll("[data-band]")) {
    const i = Number(input.dataset.band);
    setValue(input, a.band?.[i]);
    input.placeholder = a.default_band ? figures(a.default_band[i]) : "";
  }
  $("#reference-frequency").placeholder = a.default_reference != null ? figures(a.default_reference) : "";
  writeText(
    $("#attenuation-default"),
    a.default_band
      ? `Empty: Q held over ${figures(a.default_band[0])}–${figures(a.default_band[1])} Hz, the two decades up to the sources' highest frequency, and the speeds given at ${figures(a.default_reference)} Hz, their dominant frequency.`
      : "Empty: from the sources' frequencies, once there is a source.",
  );
}

/// `v` to three figures, as few digits as say it: 0.3, 67.7, 156.
const figures = (v) => String(Number(v.toPrecision(3)));

/// The value of source `src` that `input` shows (its data-source, and data-index in an array).
function sourceValue(src, input) {
  const key = input.dataset.source;
  if (key === "wavelet.kind") return src.wavelet;
  if (key === "wavelet.frequency") return src.frequency;
  const v = get(src, key);
  return input.dataset.index === undefined ? v : v?.[Number(input.dataset.index)];
}

/// Source `src`'s mechanism in the picker, with its fields alone, and each size named with
/// its unit (SIZES), which follows the wavelet; in 2D a source is a line along y, its size
/// per metre of it. A source with none, or several, which a run refuses, says so, with the
/// fields of each it gives and none chosen in the picker: a choice of the one shown fires no
/// change, so the first given, shown chosen, couldn't be taken alone with its own size.
function showMechanism(src, flat) {
  const given = ["explosion", "force", "double_couple", "moment"].filter((m) => src[m] != null);
  $("#mechanism").value = given.length === 1 ? src.mechanism : "";
  for (const field of document.querySelectorAll("#settings [data-mechanism]")) field.hidden = !given.includes(field.dataset.mechanism);
  const hint = $("#source-mechanism");
  hint.hidden = src.mechanisms === 1;
  writeText(
    hint,
    src.mechanisms
      ? `This source gives ${src.mechanisms} mechanisms, and a run takes one: the one chosen below takes their place.`
      : "This source gives no mechanism, and a run needs one: choose it below.",
  );
  const per = flat ? " per\u00a0m" : "";
  const sizes = { moment: SIZES.moment[src.wavelet], force: SIZES.force[src.wavelet] };
  for (const name of document.querySelectorAll("#settings [data-size]")) {
    const size = name.dataset.size;
    const [what, unit] = sizes[size === "force" ? "force" : "moment"];
    const words = size === "tensor" ? "Moment tensor" : name.dataset.prefix ? `${name.dataset.prefix}${what.toLowerCase()}` : what;
    if (writeText(name, `${words} (${unit}${per})`)) renameHelp(name.closest("[data-help]"));
  }
  for (const input of document.querySelectorAll("#settings [data-label]")) {
    const [, unit] = sizes[input.dataset.source === "force" ? "force" : "moment"];
    input.setAttribute("aria-label", `${input.dataset.label} (${unit}${per})`);
  }
}

/// Table rows of number inputs, one per entry, with a remove button where `removable(i)`
/// gives the path to remove. `cells(entry, i)` gives each input's [path, value, index, kind,
/// placeholder]: with an index, the path is an array's, of which the input is that element;
/// a kind "count" takes whole numbers from 1, and a kind "q" (a quality factor) may be
/// emptied, which removes its key. Rows
/// that are already there are updated in place, so the input being typed in, and the focus,
/// stay put: an edit rewrites the text, which fills the form again. Every input is named for
/// its row and column ("Layer 2, vp (m/s)", `what` and `columns`) and every remove button
/// for its row ("Remove layer 2"), again on each fill, as a row kept in place may be another
/// entry's after one above it goes. `add` is the table's Add button, which the focus goes to
/// when a row's removal leaves no remove button to take it (keepFocus).
function fillRows(table, entries, cells, removable, { what, columns, add }) {
  const body = $(`${table} tbody`);
  const at = focusIn(body);
  const rows = entries.map((entry, i) => ({ entry, cells: cells(entry, i), remove: removable(i) }));
  const fits = (tr, row) => tr.querySelectorAll("input").length === row.cells.length;
  if (body.rows.length !== rows.length || ![...body.rows].every((tr, i) => fits(tr, rows[i]))) {
    body.replaceChildren(...rows.map((row) => tableRow(row.cells.length)));
  }
  rows.forEach((row, i) => {
    const tr = body.rows[i];
    tr.row = row;
    tr.querySelectorAll("input").forEach((input, c) => {
      setValue(input, row.cells[c][1]);
      input.setAttribute("aria-label", `${what} ${i + 1}, ${columns[c]}`);
      // A count is a whole number, 1 at least (config.rs's ReceiversConfig::positions); a
      // quality factor is 5 or more (model.rs), else the plan says why.
      if (row.cells[c][3] === "count") Object.assign(input, { min: 1, step: 1 });
      if (row.cells[c][3] === "q") input.min = 5;
      input.placeholder = row.cells[c][4] ?? "";
    });
    const remove = tr.querySelector("button");
    remove.disabled = !row.remove;
    remove.setAttribute("aria-label", `Remove ${what.toLowerCase()} ${i + 1}`);
  });
  keepFocus(body, at, "button", add);
}

/// The entry (a row or a card) of `list` that holds the focus, by its index; -1 for none.
const focusIn = (list) => [...list.children].findIndex((entry) => entry.contains(document.activeElement));

/// After `list` is filled with the focus in its entry `at` before: a remove button pressed
/// from the keyboard took its entry away, and the focus with it to the page's body, from
/// which Tab starts again at the top (WCAG 2.4.3, Focus Order). It goes to the remove button
/// (`remove` in an entry) now in that place, else the one before, else to `add`: with none
/// left, or the last kept (a layer, the receivers), whose button is disabled.
function keepFocus(list, at, remove, add) {
  if (at < 0 || list.contains(document.activeElement)) return;
  const entries = [...list.children];
  const button = [entries[at], entries[at - 1]].map((entry) => entry?.querySelector(remove)).find((b) => b && !b.disabled);
  (button ?? $(add)).focus();
}

/// A row of `n` number inputs and a remove button, acting on the entry fillRows gives it.
/// Every cell shows a number as `big` does, so a quality factor of 1e9, which a qp alone
/// may be, doesn't read as ten digits run past the cell.
function tableRow(n) {
  const tr = el("tr");
  const inputs = Array.from({ length: n }, (_, c) => {
    const input = el("input", { type: "number", step: "any" });
    input.dataset.big = "";
    input.addEventListener("change", () => {
      const { entry, cells } = tr.row;
      const [path, was, index, kind] = cells[c];
      const value = number(input);
      // An empty quality factor loses nothing: its key goes.
      if (kind === "q" && value === null) return apply([{ path, value: null }]);
      // Refused, the field shows what is written again: fill() leaves the focused one alone.
      if (value === null || (kind === "count" && !(Number.isInteger(value) && value >= 1))) {
        input.value = shown(input, was);
        return;
      }
      if (index === undefined) return apply([{ path, value }]);
      // One coordinate of a sphere's centre, a line's end or a point, the others as they are.
      const array = [...entry[path.slice(path.lastIndexOf(".") + 1)]];
      array[index] = value;
      apply([{ path, value: array }]);
    });
    return el("td", {}, [input]);
  });
  const remove = el("button", { type: "button", textContent: "×" });
  remove.addEventListener("click", () => tr.row.remove && apply([{ path: tr.row.remove, value: null }]));
  tr.append(...inputs, el("td", {}, [remove]));
  return tr;
}

/// What an empty Courant fraction runs at, and why that one (config.rs's default_courant):
/// with the time step's error taken out of the traces, or up to fourth order, a large step
/// costs no accuracy; longer stencils with the error kept need a small one.
function courantDefault(s) {
  const value = s.time.default_courant;
  const why = s.scheme.remove_time_dispersion
    ? "with the time step's error taken out of the traces"
    : s.scheme.order <= 4
      ? `at order ${s.scheme.order}`
      : `at order ${s.scheme.order} with the time step's error kept`;
  return `Empty: ${value}, the default ${why}.`;
}

function setValue(input, v) {
  // Leave alone what the visitor is typing, unless it was refused.
  if (!restoring && input === document.activeElement && input.type !== "checkbox") return;
  if (input.type === "checkbox") input.checked = Boolean(v);
  else input.value = shown(input, v);
}

/// What a number field shows of `v`: in exponent form where it is marked `data-big`.
const shown = (input, v) => ("big" in input.dataset && typeof v === "number" ? big(v) : (v ?? ""));

/// A size as the configurations write it, 1e10, where 10000000000 would run past what a
/// field shows (98 px in DejaVu Sans, of 81); a number input takes either.
const big = (v) => (v !== 0 && (Math.abs(v) >= 1e6 || Math.abs(v) < 1e-4) ? v.toExponential().replace("e+", "e") : String(v));
