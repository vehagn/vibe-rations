// The Plan tab: the configuration being edited, planned without setting it up (app.js plans
// it, config.js's plan): how accurate its run is, the memory it needs on each machine, how long
// it takes on one, what it writes; and the steps that run it without the page, for the way and
// the place chosen, with Copy buttons and the whole as a script. Shown for every
// configuration, those far too large for a browser too. What it chooses is remembered here.

import { accuracy } from "./accuracy.js";
import { browserMemory, bundle, commands, estimateTime, importedProfile, importedSpeed, profiles, script, serverProfiles, synthetic, written } from "./config.js";
import { files } from "./files.js";
import { $, el, copy, download, formatBytes, formatBytesPair, formatCount } from "./util.js";

/// The choices made (mode, target, profile, flags), the machine typed, the speeds this
/// browser measured, per thread count, and the speed imported from a run's file, in
/// localStorage.
const CHOICES_KEY = "vibe-rations.plan";
const TARGET_KEY = "vibe-rations.command-target";
const SPEED_KEY = "vibe-rations.speed";
const IMPORTED_KEY = "vibe-rations.imported";
/// A run's file is a few kB (an inversion's grows a few hundred bytes an iteration): more than
/// this isn't one, and isn't read.
const IMPORT_LIMIT = 4 * 2 ** 20;
/// Speeds kept per thread count: the latest runs'.
const SPEEDS_KEPT = 5;
/// The speeds, in Mcell/s, a run in a browser can be believed to reach (one thread of a slow
/// phone to many of a fast desktop, with room both ways); and the stencil orders a run has.
const SPEED_RANGE = [0.1, 1e5];
const ORDERS = [2, 4, 6, 8, 10, 12, 14, 16];
const GIB = 2 ** 30;
/// What a consumer GPU holds, where the profile doesn't say.
const GPU_MEMORY = 8 * GIB;

/// Where the steps run, as the select offers them: the command builder's target, and the
/// machine profiles that time it until another is chosen, on its CPU and on its GPU (the dev
/// container sees none).
const TARGETS = {
  here: { target: { kind: "here" }, profile: "workstation", gpu: "gpu" },
  mac: { target: { kind: "mac" }, profile: "apple-laptop", gpu: "apple-gpu" },
  devcontainer: { target: { kind: "devcontainer" }, profile: "devcontainer", gpu: null },
  server: { target: { kind: "server" }, profile: "workstation", gpu: "gpu", host: true },
  ssh: { target: { kind: "ssh" }, profile: "workstation", gpu: "gpu", host: true },
};

/// How the runs reach a GPU, as the select offers them: commands()'s target.gpu.
const GPUS = ["none", "auto", "cuda", "opencl"];

/// The ways to run it, as the select offers them: commands()'s and estimateTime()'s mode.
const MODES = {
  run: "run",
  shots: "shots",
  gradient: { kind: "gradient", strategy: "checkpoints" },
  "gradient-reconstruct": { kind: "gradient", strategy: "reconstruct" },
  "gradient-surface": { kind: "gradient", strategy: "surface" },
  invert: { kind: "invert" },
};

/// The steps' groups, in order, as headings.
const GROUPS = { prepare: "Prepare", plan: "Plan", run: "Run", follow: "Follow", fetch: "Fetch the results" };

let hooks = {
  text: () => "",
  plan: () => null,
  files: () => [],
  run: () => null,
  inversionRun: () => null,
  server: () => false,
  serverInfo: () => null,
  threads: () => null,
  truth: () => "",
  exampleText: () => null,
  sources: () => 1,
  inversion: () => null,
  balance: () => true,
};
/// The machines measured for the project (settings/profiles.rs's profiles), by kind.
let builtins = null;

export function initPlan(h) {
  hooks = h;
  builtins = profiles();
  fillProfiles();
  const saved = read(CHOICES_KEY) ?? {};
  // A page served by `vibe-rations serve` plans for that server unless told otherwise; "Over
  // SSH, on a GPU", as an earlier page offered it, is SSH with any GPU.
  const target = saved.target === "ssh-gpu" ? "ssh" : saved.target in TARGETS ? saved.target : hooks.server() ? "server" : "here";
  $("#plan-target").value = target;
  $("#plan-gpu").value = GPUS.includes(saved.gpu) ? saved.gpu : saved.target === "ssh-gpu" ? "auto" : "none";
  $("#plan-cpu").checked = Boolean(saved.cpu);
  $("#plan-mode").value = saved.mode in MODES ? saved.mode : "run";
  offerGpus();
  // The server's profiles are timed by the work chosen.
  fillProfiles();
  $("#plan-profile").value = [...$("#plan-profile").options].some((o) => o.value === saved.profile) ? saved.profile : placeProfile();
  $("#plan-threads").value = saved.threads ?? "";
  $("#plan-out").value = saved.out ?? "";
  $("#plan-observed").value = saved.observed ?? "";
  $("#plan-quiet").checked = Boolean(saved.quiet);
  $("#plan-awake").checked = saved.keep_awake ?? true;
  $("#plan-flush").checked = Boolean(saved.flush_subnormals);
  let host = null;
  try {
    host = localStorage.getItem(TARGET_KEY);
  } catch {}
  $("#command-target").value = host ?? "";

  for (const id of ["#plan-target", "#plan-gpu"]) {
    $(id).addEventListener("change", () => {
      // A machine of the kind the place and its GPU are, until another is chosen: on the run
      // server that served the page, one of the GPUs it has.
      offerGpus();
      fillProfiles();
      $("#plan-profile").value = placeProfile();
      changed();
    });
  }
  // Names cut to what the select shows, again as it is resized.
  new ResizeObserver(() => fillProfiles()).observe($("#plan-profile"));
  $("#plan-import-button").addEventListener("click", () => $("#plan-import").click());
  $("#plan-import").addEventListener("change", (e) => {
    const [chosen] = e.target.files;
    // Cleared, so that the same file chosen again (rewritten by another run) is read again.
    e.target.value = "";
    if (chosen) importRun(chosen);
  });
  $("#plan-forget-import").addEventListener("click", () => {
    try {
      localStorage.removeItem(IMPORTED_KEY);
    } catch {}
    $("#plan-import-error").hidden = true;
    // The machine chosen goes with it, back to the place's own.
    fillProfiles();
    changed();
    $("#plan-import-button").focus();
    // The machine's whole name (its title), however the select cuts it.
    say(`Forgotten: the plan is timed on ${$("#plan-profile").selectedOptions[0]?.title} again.`);
  });
  for (const id of ["#plan-mode", "#plan-profile", "#plan-quiet", "#plan-awake", "#plan-flush", "#plan-cpu"]) $(id).addEventListener("change", changed);
  for (const id of ["#plan-threads", "#plan-out", "#plan-observed", "#command-file"]) $(id).addEventListener("input", changed);
  $("#command-target").addEventListener("input", (e) => {
    try {
      localStorage.setItem(TARGET_KEY, e.target.value);
    } catch {}
    refreshPlan();
  });
  $("#download-toml").addEventListener("click", () => download(new Blob([hooks.text()], { type: "text/plain" }), file()));
  $("#download-bundle").addEventListener("click", downloadBundle);
  $("#copy-script").addEventListener("click", (e) => {
    const input = stepsInput();
    if (input) copy(script(input), e.currentTarget, $("#script-text"));
  });
  $("#download-fwi").addEventListener("click", () => {
    const pair = fwiPair();
    if (!pair) return;
    download(new Blob([pair.start], { type: "text/plain" }), pair.files.start);
    // Two downloads at once are sometimes refused as one too many; space them.
    setTimeout(() => download(new Blob([pair.truth], { type: "text/plain" }), pair.files.truth), 400);
  });
}

/// A choice changed: remembered, and the plan shown for it.
function changed() {
  write(CHOICES_KEY, {
    mode: $("#plan-mode").value,
    target: $("#plan-target").value,
    gpu: $("#plan-gpu").value,
    cpu: $("#plan-cpu").checked,
    profile: $("#plan-profile").value,
    threads: $("#plan-threads").value,
    out: $("#plan-out").value,
    observed: $("#plan-observed").value,
    quiet: $("#plan-quiet").checked,
    keep_awake: $("#plan-awake").checked,
    flush_subnormals: $("#plan-flush").checked,
  });
  refreshPlan();
}

/// The run to take away: a zip of the configuration, its model files (the examples' or the
/// visitor's), run.sh with the steps chosen and a README of what it writes and how long it
/// takes on the machine chosen (config.js's bundle). Why it can't be made is said under it.
async function downloadBundle() {
  const error = $("#bundle-error");
  try {
    const pairs = await files.all(hooks.files());
    const input = { ...stepsInput(), profile: timedBy(profile()) };
    download(bundle(file(), hooks.text(), pairs, input), `${stem()}.zip`);
    error.hidden = true;
  } catch (e) {
    error.textContent = `No bundle: ${e?.message ?? e}`;
    error.hidden = false;
  }
}

/// A new configuration's file name: the example's, until the visitor names it.
export function nameCommands(name) {
  $("#command-file").value = name.endsWith(".toml") ? name : `${name}.toml`;
}

const file = () => $("#command-file").value.trim() || "run.toml";
const stem = () => file().replace(/\.toml$/, "");

/// The speed a run in this browser reached, unpaced, `speed` Mcell/s at stencil order `order` on
/// `threads` threads: kept, the latest few per thread count, for the browser's profile.
export function measuredSpeed({ speed, order, threads }) {
  const run = { speed: Math.round(speed), order };
  if (!believable(run) || !Number.isInteger(threads) || threads < 1) return;
  write(`${SPEED_KEY}.${threads}`, [...storedSpeeds(threads), run].slice(-SPEEDS_KEPT));
}

/// The speeds kept for `threads` threads, [{speed, order}], those measuredSpeed would keep
/// alone: whatever else the key holds (another version of the page's, a hand edit) is as good
/// as nothing measured, rather than a page that can't start or a time of 10³⁰⁰ hours.
function storedSpeeds(threads) {
  const runs = read(`${SPEED_KEY}.${threads}`);
  return Array.isArray(runs) ? runs.filter(believable) : [];
}

const believable = (run) =>
  typeof run?.speed === "number" && run.speed >= SPEED_RANGE[0] && run.speed <= SPEED_RANGE[1] && ORDERS.includes(run.order);

/// A profile as estimateTime() and bundle() take it: a built-in one by its id, one the page
/// made itself (this browser's, the run server's) whole.
const timedBy = (p) => (builtins.some((b) => b.id === p.id) ? p.id : p);

/// The work the way chosen is, as a run server's speeds are kept by: "run" for forward runs
/// and shots, "gradient", "inversion".
function work() {
  const chosen = MODES[$("#plan-mode").value];
  return chosen?.kind === "gradient" ? "gradient" : chosen?.kind === "invert" ? "inversion" : "run";
}

/// The machine of the run server that served the page as profiles (config.js's serverProfiles):
/// its CPU, then its GPUs, timed by the runs it finished of the work chosen, or as the nearest
/// built-in profile is, which they say. None on a static host, or from a server that says
/// nothing of its machine.
let servers = { info: null, work: null, list: [] };
function serverMachines() {
  const info = hooks.serverInfo();
  if (!info) return [];
  const w = work();
  if (servers.info !== info || servers.work !== w) {
    let list = [];
    try {
      list = serverProfiles(info, w);
    } catch {}
    servers = { info, work: w, list };
  }
  return servers.list;
}

/// This browser as a machine: the speeds measured here on as many threads as it has, at the
/// latest run's order; or, not measured yet, the speeds the README cites for one thread or ten.
function browserProfile() {
  const threads = hooks.threads() ?? 1;
  const cited = builtins.find((p) => p.id === (threads > 1 ? "browser" : "browser-1"));
  const runs = storedSpeeds(threads);
  const threadsText = `${threads} thread${threads === 1 ? "" : "s"}`;
  if (!runs.length) {
    return {
      ...cited,
      id: "this-browser",
      name: `This browser, ${threadsText} (not timed)`,
      source: `not measured here yet: timed as the README's ${cited.name.replace(/^Browser, /, "browser on ")}, ${cited.speed[0]} Mcell/s`,
      measured: false,
    };
  }
  const order = runs.at(-1).order;
  const speeds = runs.filter((r) => r.order === order).map((r) => r.speed);
  return {
    ...cited,
    id: "this-browser",
    name: `This browser, ${threadsText}`,
    speed: [Math.min(...speeds), Math.max(...speeds)],
    order,
    cores: threads,
    source: `measured on this page: ${speeds.length} run${speeds.length === 1 ? "" : "s"} at order ${order}`,
    measured: true,
  };
}

/// The speed imported from a run's file (config.js's importedSpeed, kept) as the machine it stands
/// for (config.js's importedProfile), or null. What the key holds that importedProfile refuses
/// (another version's, a hand edit), or that `believable` doesn't, as for the speeds this
/// browser measured, is as good as nothing imported.
let imported = { raw: undefined, profile: null };
function importedMachine() {
  let raw = null;
  try {
    raw = localStorage.getItem(IMPORTED_KEY);
  } catch {}
  if (raw !== imported.raw) {
    let profile = null;
    try {
      const record = JSON.parse(raw);
      if (believable({ speed: record?.mcells_per_second, order: record?.order })) profile = importedProfile(record);
    } catch {}
    imported = { raw, profile };
  }
  return imported.profile;
}

/// Reads a run's file the visitor chose (run.json, gradient.json, inversion.json) and keeps its
/// speed for a machine of its own, `measured`, which is then chosen; or says why not, in words.
/// One at a time: another replaces it.
async function importRun(file) {
  const error = $("#plan-import-error");
  try {
    if (file.size > IMPORT_LIMIT) throw new Error(`${file.name} is ${formatBytes(file.size)}, and a run's file is a few kB`);
    write(IMPORTED_KEY, importedSpeed(file.name, await file.text()));
    if (!importedMachine()) throw new Error("this browser keeps nothing for the page (its site data is blocked), so there is nowhere to keep it");
    error.hidden = true;
    fillProfiles();
    $("#plan-profile").value = "measured";
    changed();
    say(`Imported: ${importedMachine().taken}. The plan is timed on it.`);
  } catch (e) {
    error.textContent = `Not imported: ${e?.message ?? e}`;
    error.hidden = false;
  }
}

/// Tells a screen reader what an import or Forget did (`#plan-import-said`, a status). Emptied
/// first, so that the same words said twice are heard twice.
function say(words) {
  const said = $("#plan-import-said");
  said.textContent = "";
  requestAnimationFrame(() => (said.textContent = words));
}

/// What was imported, and Forget it, while it is kept.
function showImported() {
  const p = importedMachine();
  $("#plan-imported").hidden = !p;
  $("#plan-imported-text").textContent = p ? `Imported: ${p.taken}` : "";
}

/// The machines to time it on: this browser, the run server that served the page (its CPU and
/// GPUs), the one a run's file imported, then the measured kinds (not the README's two
/// browsers, which this one stands for).
const offered = () => [
  browserProfile(),
  ...serverMachines(),
  ...[importedMachine()].filter(Boolean),
  ...builtins.filter((p) => p.kind !== "browser"),
];

/// For measuring names in a select's font.
let measure = null;

/// Profile `p`'s name as `select` shows it: whole, or with the machine's words in it (a run
/// server's CPU or GPU, an imported file's name: `machine`) cut short (…) where the name is
/// wider than the select shows, measured in its own font. A closed select shows its width
/// less 36 px in Chromium (docs/notes/server.md, "The page's runs on the server"), and 4 more are
/// kept to spare. The words around a machine's fit beside three letters of it in the
/// narrowest select, 264 px on a 320 px phone (288 in a window 900–1099 px wide), less those
/// 40: in DejaVu Sans at 14 px "Run server, GTX… (not timed)" measures 210 px, "Measured
/// (run…, 128 threads)" 215.
function shown(p, select) {
  const room = select.clientWidth ? select.clientWidth - 40 : Infinity;
  if (!p.machine || room === Infinity) return p.name;
  measure ??= document.createElement("canvas").getContext("2d");
  measure.font = getComputedStyle(select).font;
  const width = (text) => measure.measureText(text).width;
  const at = p.name.indexOf(p.machine);
  if (at < 0) return p.name;
  const [before, after] = [p.name.slice(0, at), p.name.slice(at + p.machine.length)];
  let label = p.name;
  for (let keep = p.machine.length - 1; keep >= 3 && width(label) > room; keep--) label = `${before}${p.machine.slice(0, keep).trimEnd()}…${after}`;
  return label;
}

function fillProfiles() {
  const select = $("#plan-profile");
  const chosen = select.value;
  const all = offered();
  const labels = all.map((p) => shown(p, select));
  // As they were: left alone, so that a list open in the visitor's hand stays open.
  if (all.map((p, i) => `${p.id}=${labels[i]}`).join("|") === [...select.options].map((o) => `${o.value}=${o.textContent}`).join("|")) return;
  select.replaceChildren(...all.map((p, i) => el("option", { value: p.id, textContent: labels[i], title: p.name })));
  select.value = chosen;
  if (!chosen || select.value !== chosen) select.value = placeProfile();
}

/// The GPU choices a run server that served the page can take, once it has asked its drivers:
/// one it has no GPU for (none at all, none CUDA lists, none OpenCL lists) is offered no
/// more, saying why, and a choice of it goes back to the CPU. Every choice elsewhere, and
/// while the server is still asking. Whether the choice changed.
function offerGpus() {
  const select = $("#plan-gpu");
  const info = hooks.serverInfo();
  const known = place().target.kind === "server" && info?.gpu_search?.finished === true && Array.isArray(info.gpus);
  const has = (driver) => info.gpus.some((g) => g.kind === driver);
  const why = known
    ? {
        auto: info.gpus.length ? null : "The run server has no GPU",
        cuda: has("cuda") ? null : "The run server has no GPU that CUDA lists",
        opencl: has("opencl") ? null : "The run server has no GPU that OpenCL lists",
      }
    : {};
  for (const option of select.options) {
    option.disabled = Boolean(why[option.value]);
    option.title = why[option.value] ?? "";
  }
  if (!select.selectedOptions[0]?.disabled) return false;
  select.value = "none";
  return true;
}

/// The place chosen, as TARGETS has it.
const place = () => TARGETS[$("#plan-target").value] ?? TARGETS.here;

/// The GPU chosen, as commands() takes it: "none" where the place has none.
const gpu = () => (place().gpu ? $("#plan-gpu").value : "none");

/// Whether the GPU chosen takes an inversion's shots, so that the CPU can take some beside it
/// (a Mac's makes no gradients).
const cpuBeside = () => gpu() !== "none" && place().target.kind !== "mac";

/// The machine that times the place and GPU chosen, until another is chosen: the place's, or
/// its GPU's (a Mac's reached through OpenCL, not CUDA); on the run server that served the
/// page, its own CPU, or its GPU that the driver chosen lists (any: CUDA's first, as
/// `--gpu` takes them).
function placeProfile() {
  const p = place();
  const g = gpu();
  const own = p.target.kind === "server" ? serverMachines() : [];
  if (own.length) {
    if (g === "none") return own[0].id;
    const cards = own.slice(1);
    const card = g === "auto" ? (cards.find((c) => c.drivers.includes("cuda")) ?? cards[0]) : cards.find((c) => c.drivers.includes(g));
    if (card) return card.id;
  }
  return g === "none" || (p.target.kind === "mac" && g === "cuda") ? p.profile : p.gpu;
}

/// The profile chosen.
function profile() {
  const id = $("#plan-profile").value;
  return offered().find((p) => p.id === id) ?? builtins.find((p) => p.id === "workstation");
}

/// The way to run it chosen, as commands() and estimateTime() take it, with where the
/// gradient's traces are, once typed (until then its run step says to name them and stays out
/// of a script), or what the configuration's [inversion] says the inversion's are.
function mode() {
  const chosen = MODES[$("#plan-mode").value] ?? "run";
  if (typeof chosen === "string") return chosen;
  if (chosen.kind === "gradient") {
    const observed = $("#plan-observed").value.trim();
    return { ...chosen, ...(observed ? { observed } : {}), balance: hooks.balance() };
  }
  const inversion = hooks.inversion();
  const invert = { ...chosen, cpu: cpuBeside() && $("#plan-cpu").checked };
  return inversion?.observed ? { ...invert, observed: inversion.observed } : invert;
}

/// The place chosen, as commands() takes it: with the machine typed, and the profile's memory
/// and cores, so that the steps warn of more than it has.
function target() {
  const { target: t } = place();
  const p = profile();
  const typed = $("#command-target").value.trim();
  const host = typed || (t.kind === "server" && hooks.server() ? location.origin : null);
  return { ...t, gpu: gpu(), host, ram: p.ram ?? null, cores: p.cores ?? null, gpu_memory: p.gpu_memory ?? null };
}

/// The plan of the configuration as it is now ({text, plan} or {text, error}), or null while
/// it is on its way (its model files being fetched; app.js keeps the one before meanwhile).
function current() {
  const planned = hooks.plan();
  return planned?.text === hooks.text() ? planned : null;
}

/// What commands() and script() take for the choices, or null.
function stepsInput(plan = current()?.plan ?? null) {
  const threads = Number($("#plan-threads").value);
  const out = $("#plan-out").value.trim();
  const place = target();
  const name = file();
  return {
    file: name,
    // One of the page's examples as it is served: on a Mac or in the dev container, which
    // run from the checkout, commands() names it from examples/.
    example: hooks.exampleText(name) === hooks.text(),
    mode: mode(),
    target: place,
    threads: Number.isInteger(threads) && threads > 0 ? threads : null,
    out: out || null,
    quiet: $("#plan-quiet").checked,
    // caffeinate is a Mac's.
    keep_awake: place.kind === "mac" && $("#plan-awake").checked,
    // A Mac's CPU hasn't the flags (the box is hidden there).
    flush_subnormals: place.kind !== "mac" && $("#plan-flush").checked,
    files: hooks.files(),
    plan,
  };
}

/// Shows the plan and the steps for the choices; nothing while the tab is hidden.
export function refreshPlan() {
  if ($('[data-panel="plan"]').hidden) return;
  // The plan of the text before stays, dimmed, until the one of this text comes.
  const now = current();
  const planned = now ?? hooks.plan();
  const pending = Boolean(planned) && !now;
  const plan = planned?.plan ?? null;
  $("#plan-pending").hidden = !pending;
  $("#plan-pending").textContent = `Planning the configuration as it is now${hooks.files().length ? ": fetching its model files…" : "…"}`;
  $("#plan-facts").dataset.pending = pending;
  // This browser's name says its threads, which the solver gives once it is ready; the run
  // server's are timed by the work chosen.
  if (offerGpus()) $("#plan-profile").value = placeProfile();
  fillProfiles();
  showImported();
  offerModes(plan);
  const where = place();
  $("#plan-host-field").hidden = !where.host;
  $("#command-target").placeholder = where.target.kind === "server" ? "user@host, or the server's URL" : "user@host";
  $("#plan-awake-field").hidden = where.target.kind !== "mac";
  $("#plan-flush-field").hidden = where.target.kind === "mac";
  $("#plan-gpu-field").hidden = !where.gpu;
  $("#plan-cpu-field").hidden = !(cpuBeside() && $("#plan-mode").value === "invert");
  $("#plan-observed-field").hidden = MODES[$("#plan-mode").value]?.kind !== "gradient";

  $("#plan-error").hidden = !planned?.error || pending;
  $("#plan-error-text").textContent = planned?.error ?? "";
  $("#plan-facts").hidden = !plan;
  // With the run's warnings, why the way chosen is refused, if it is.
  const refused = $("#plan-mode").value === "invert" ? plan?.memory.invert_refused : null;
  const warnings = [...(plan?.warnings ?? []), ...(refused ? [`invert refuses its [inversion]: ${refused}`] : [])];
  $("#plan-warnings").replaceChildren(...warnings.map((w) => el("li", { textContent: w })));
  if (plan) {
    showAccuracy(plan);
    showMemoryBars(plan, where.target);
    showTime(plan);
    showDisk(plan, where.target.kind);
  }
  showSteps(now?.plan ?? null);
  showFwiSteps();
}

/// The ways the configuration can be run: as shots with more than one source, inverted with an
/// [inversion], a gradient rebuilding the forward wavefield where the model doesn't attenuate,
/// inside a surface where one fits too. One that can't falls back to a forward run; why, in
/// its title. An [inversion] `invert` refuses stays offered, its steps and time saying why.
function offerModes(plan) {
  const select = $("#plan-mode");
  // Where the model attenuates nothing is rebuilt (a step that loses can't be taken back): the
  // plan has no memory for it, and says why in the surface's refusal.
  const gradient = plan?.memory.gradient;
  const lossy = gradient && !gradient.reconstruct;
  const why = {
    shots: hooks.sources() > 1 ? null : "One source: a run is its one shot",
    invert: (plan ? plan.memory.invert || plan.memory.invert_refused : hooks.inversion()) ? null : "The configuration has no [inversion]",
    "gradient-reconstruct": lossy ? `Refused: ${gradient.surface_refused}` : null,
    "gradient-surface": gradient?.surface_refused ? `Refused${lossy ? "" : " on this grid"}: ${gradient.surface_refused}` : null,
  };
  for (const option of select.options) {
    option.disabled = Boolean(why[option.value]);
    option.title = why[option.value] ?? "";
  }
  if (select.selectedOptions[0]?.disabled) select.value = "run";
}

// ---------------------------------------------------------------------------- the facts

/// How well the grid samples the waves, and the time step, the steps and the waves it holds.
function showAccuracy(p) {
  // The Settings tab's badge says the same, by the same rule.
  const a = accuracy(p);
  const badge = $("#plan-accuracy-level");
  badge.dataset.level = a.level;
  badge.textContent = a.word;
  $("#plan-accuracy").dataset.level = a.level;
  $("#plan-ppw").textContent = a.ppw;
  const [nx, ny, nz] = p.points;
  const rows = [
    ["Needed", `${a.min}, at ${a.needs}`, "plan-min"],
    ["Time step", `${(p.dt * 1e3).toFixed(3)} ms, ${Math.round((100 * p.dt) / p.dt_stable)}% of the stable step`, "plan-dt"],
    ["Steps", `${p.steps.toLocaleString("en")} to ${p.duration.toFixed(3)} s`, "plan-steps"],
    ["Waves", `up to ${+p.max_frequency.toPrecision(3)} Hz (peak ${+p.dominant_frequency.toPrecision(3)} Hz), the slowest at ${Math.round(p.slowest_wave)} m/s`],
    [
      "Grid",
      `${nx} × ${ny} × ${nz}: ${formatCount(p.nodes.interior)} nodes, ${formatCount(p.nodes.padded)} with the layers${p.is_2d ? " (2D)" : ""}`,
    ],
    ["Records", `${p.receivers} receiver${p.receivers === 1 ? "" : "s"} × ${p.samples.toLocaleString("en")} samples of ${p.components.join(", ")}`],
  ];
  if (p.remove_time_dispersion) rows.push(["Time error", "taken out of the traces when the run ends"]);
  $("#plan-accuracy-rows").replaceChildren(...rows.flatMap(([k, v, id]) => [el("dt", { textContent: k }), el("dd", { textContent: v, ...(id ? { id } : {}) })]));
}

/// The memory the way chosen needs, at its peak, from the plan.
function need(p, m = mode()) {
  const memory = p.memory;
  if (m === "run") return memory.run.peak;
  if (m === "shots") return memory.shot.peak;
  if (m.kind === "gradient") return memory.gradient[m.strategy]?.peak ?? null;
  const i = memory.invert;
  return i ? (i.reconstructs ? i.reconstruct.peak : i.checkpoints.peak) : null;
}

/// What the way chosen holds on a GPU at `kind` of place, {need, note}, or null where no GPU
/// there takes it: the dev container has none, a Mac's takes forward runs only (through
/// OpenCL, not CUDA), and a gradient that rebuilds the forward wavefield stays on the CPU.
function onGpu(p, m, kind) {
  const forward = m === "run" || m === "shots";
  if (kind === "devcontainer" || (kind === "mac" && (!forward || gpu() === "cuda"))) return null;
  if (forward) return { need: p.memory.gpu_device, note: "--gpu: the wavefield, material and layers on the card" };
  if (m.kind === "gradient") {
    return m.strategy === "checkpoints"
      ? { need: p.memory.gradient.gpu_device, note: "gradient --gpu: the forward and adjoint runs and the strains they correlate on the card, the checkpoints on the host" }
      : null;
  }
  return p.memory.invert ? { need: p.memory.invert.gpu_device, note: "invert --gpu: a shot's gradient at a time on the card" } : null;
}

/// Bars of the memory needed against what each place has: this browser (a forward run, as the
/// page sets it up, said so under another way), this page's server, the machine timed (not
/// the server's own again), and a GPU's where the place can have one that takes the way
/// chosen (onGpu): the run server's own, on the server that served the page.
function showMemoryBars(p, place) {
  const m = mode();
  const peak = need(p, m);
  const machine = profile();
  const browser = browserMemory(p);
  const forward = m === "run" || m === "shots";
  $("#plan-memory-mode").textContent = $("#plan-mode").selectedOptions[0]?.textContent.replace(/^A /, "a ") ?? "";
  const bars = [
    { what: forward ? "This browser" : "This browser (a forward run)", note: "a forward run, as the page sets it up", need: browser.peak, limit: browser.limit, id: "browser" },
  ];
  const info = hooks.serverInfo();
  const serverBar = hooks.server() && info?.available && peak != null;
  if (serverBar) bars.push({ what: "This page's server", note: "available now", need: peak, limit: info.available, id: "server" });
  // The server's own profile has what it has available, which its bar shows already.
  const own = serverMachines().some((s) => s.id === machine.id);
  if (machine.kind !== "browser" && peak != null && !(own && serverBar)) {
    // Its memory, as the profile gives it (a laptop's is a common size, not measured).
    const what = machine.id === "apple-laptop" ? "The machine (a common size)" : "The machine";
    bars.push({ what, note: machine.name, need: peak, limit: machine.ram, id: "machine" });
  }
  const card = onGpu(p, m, place.kind);
  // On the run server that served the page, its own card: the one timed, else the one `--gpu`
  // takes; none once it has said it has none.
  const cards = place.kind === "server" ? serverMachines().slice(1) : [];
  const theirs = own && machine.kind === "gpu" ? machine : (cards.find((c) => c.drivers.includes("cuda")) ?? cards[0]);
  const none = place.kind === "server" && serverMachines().length > 0 && !cards.length && hooks.serverInfo()?.gpu_search?.finished === true;
  if (card && !none) {
    // Else one of the size the profile says (8 GiB where it doesn't).
    const limit = theirs?.gpu_memory ?? machine.gpu_memory ?? GPU_MEMORY;
    const size = `${+(limit / GIB).toFixed(1)} GiB`;
    const what = theirs ? `The server's GPU (${size})` : `A GPU (${size})`;
    bars.push({ what, note: theirs ? `${theirs.name}: ${card.note}` : card.note, need: card.need, limit, id: "gpu" });
  }
  $("#plan-memory-bars").replaceChildren(...bars.map(bar));
}

function bar({ what, note, need, limit, id }) {
  const over = limit != null && need > limit;
  const [n, l] = limit == null ? [formatBytes(need), null] : formatBytesPair(need, limit);
  const amount = l == null ? n : over ? `${n}, more than its ${l}` : `${n} of ${l}`;
  const share = limit ? Math.min(1, need / limit) : 0;
  return el("li", { className: "bar", data: { over: String(over), place: id } }, [
    el("span", { className: "bar-what", textContent: what, title: note }),
    el("span", { className: "bar-amount", textContent: amount }),
    el("span", { className: "bar-track", ariaHidden: "true" }, [el("span", { className: "bar-fill", style: `width: ${(100 * share).toFixed(1)}%` })]),
  ]);
}

/// How long the way chosen takes on the machine chosen: a range, and the work it rests on.
function showTime(p) {
  const machine = profile();
  $("#plan-time-on").textContent = `on ${machine.name}`;
  let t;
  try {
    t = estimateTime(p, mode(), timedBy(machine), false);
  } catch (e) {
    $("#plan-time-text").textContent = "–";
    $("#plan-time-work").textContent = String(e?.message ?? e);
    $("#plan-time-notes").replaceChildren();
    return;
  }
  $("#plan-time-text").textContent = t.text;
  const [few, many] = t.equivalents;
  const runs = few === many ? (few === 1 ? "A forward run's" : `${+few.toFixed(2)} forward runs'`) : `${+few.toFixed(1)}–${+many.toFixed(1)} forward runs'`;
  // Whole numbers, but two figures under 10 Mcell/s: a slow run's 0.31 isn't 0.
  const [slow, fast] = t.speed.map((s) => (s >= 10 ? Math.round(s) : +s.toPrecision(2)));
  const speed = slow === fast ? `${slow}` : `${slow}–${fast}`;
  $("#plan-time-work").textContent = `${runs} work: ${formatCount(t.cell_updates[1])} cell updates at ${speed} Mcell/s, and setting each run up`;
  const notes = [...t.notes];
  // Where the page's own profiles' speeds come from: measured, or a guess and from what.
  if (timedBy(machine) !== machine.id) notes.push(machine.source);
  if (machine.id === "this-browser" && !machine.measured) notes.push("a 3D run on this page measures this browser's own speed");
  $("#plan-time-notes").replaceChildren(...notes.map((n) => el("li", { textContent: n })));
}

/// What the way chosen writes (config.js's written): a forward run's files, once or per shot,
/// a gradient's arrays besides, or the model an inversion ends with; and what comes back over
/// the network from another machine.
function showDisk(p, place) {
  const d = p.disk;
  const m = mode();
  const w = written(p, m);
  const gradient = m.kind === "gradient";
  $("#plan-disk-mode").textContent =
    w.runs > 1 ? `${w.runs} shots, a forward run's files each` : w.runs === 0 ? "the model it ends with" : gradient ? "the run and its gradient" : "a forward run";
  $("#plan-disk-total").textContent = formatBytes(w.total);
  const runs = w.runs > 0;
  const rows = [
    ...(runs
      ? [
          ["Traces", d.traces, `${p.components.length} .npy file${p.components.length === 1 ? "" : "s"}, ${p.receivers} × ${p.samples.toLocaleString("en")}`],
          ["Gathers", d.gathers, "PNG"],
          ...d.snapshots.map((s) => [
            "Snapshots",
            s.bytes,
            `${s.count} ${s.format.toUpperCase()} of ${s.field} ${s.plane === "volume" ? "in the volume" : `on ${s.plane}`}`,
          ]),
          ["run.json", d.run_json, "the settings and timings"],
        ]
      : []),
    ...(w.runs > 1 ? [["Each shot", d.total, `the files above, in a directory per source, ${w.runs} of them`]] : []),
    ...(w.model ? [["Model", d.model, gradient ? "grad_vp, grad_vs, grad_rho as .npy" : "vp, vs, ρ as .npy, and inversion.json"]] : []),
  ].filter(([, bytes]) => bytes > 0);
  $("#plan-disk-rows").replaceChildren(
    ...rows.flatMap(([what, bytes, detail]) => [el("dt", { textContent: what }), el("dd", { textContent: `${formatBytes(bytes)} · ${detail}` })]),
  );
  const remote = place === "server" || place === "ssh";
  $("#plan-fetch").hidden = !remote;
  $("#plan-fetch").textContent = remote ? `Copied back over the network: ${formatBytes(w.total)}` : "";
}

// ---------------------------------------------------------------------------- the steps

/// The steps for the choices, by group, each with what it does, a Copy button and its warning;
/// and the run this page has on its server, to follow or fetch.
function showSteps(plan) {
  let steps = [];
  try {
    steps = commands(stepsInput(plan));
  } catch (e) {
    steps = [{ group: "run", what: "No steps", command: "", warning: String(e?.message ?? e), script: false }];
  }
  list("#commands", steps);
  $("#copy-script").disabled = !steps.some((s) => s.script);
  // The script shown where the clipboard couldn't take it: the steps as they are now.
  if (!$("#script-text").hidden) {
    try {
      $("#script-text").value = script(stepsInput(plan));
    } catch {
      $("#script-text").hidden = true;
    }
  }
  const run = hooks.run();
  $("#page-run").hidden = !run;
  if (run) {
    const server = { kind: "server", host: $("#command-target").value.trim() || location.origin };
    list("#page-run-commands", commands({ file: file(), target: server, run }).filter((c) => / (attach|fetch) /.test(c.command)));
  }
}

/// The inversion's two files and their contents, or null (and why, shown) if they can't be made.
function fwiPair() {
  const files = { start: `${stem()}-start.toml`, truth: `${stem()}-truth.toml`, observed: `${stem()}-observed` };
  try {
    const pair = synthetic(hooks.text(), hooks.truth(), files.observed);
    $("#fwi-commands-error").hidden = true;
    return { ...pair, files };
  } catch (e) {
    $("#fwi-commands-error").textContent = `No inversion files yet: ${e.message ?? e}`;
    $("#fwi-commands-error").hidden = false;
    return null;
  }
}

/// The FWI tab's inversion as two files and the commands that run it here; its gradient alone
/// for one source; and the inversion on this page's server, to follow or fetch.
function showFwiSteps() {
  const pair = fwiPair();
  $("#download-fwi").disabled = !pair;
  const inRun = (steps) => steps.filter((c) => c.group === "run");
  const fwi = pair ? commands({ file: pair.files.start, truth: pair.files.truth, mode: "invert" }) : [];
  if (pair && hooks.sources() === 1) {
    const gradient = { kind: "gradient", observed: `${pair.files.observed}/shot-000`, balance: hooks.balance() };
    fwi.push(...inRun(commands({ file: pair.files.start, mode: gradient })).map((c) => ({ ...c, what: "The gradient at the start only" })));
  }
  const id = hooks.inversionRun?.();
  if (id) {
    const server = { kind: "server", host: $("#command-target").value.trim() || location.origin };
    for (const c of commands({ file: file(), target: server, run: id })) {
      if (/ (attach|fetch) /.test(c.command)) fwi.push({ ...c, what: c.what.replace("this run", "this inversion") });
    }
  }
  list("#fwi-commands", fwi);
}

/// Steps under their groups' headings: what each does, its command with a Copy button, a tag
/// on those a script leaves to people, and its warning.
function list(selector, steps) {
  const items = [];
  let group = null;
  for (const step of steps) {
    if (step.group !== group && selector === "#commands") {
      group = step.group;
      items.push(el("li", { className: "group", textContent: GROUPS[group] ?? group }));
    }
    // Named for its step: a screen reader hears which of a dozen Copy buttons it is on.
    const button = el("button", { className: "copy", textContent: "Copy", title: "Copy the command" });
    button.setAttribute("aria-label", `Copy: ${capital(step.what)}`);
    button.addEventListener("click", () => copy(step.command, button, button.previousElementSibling));
    const what = [el("span", { textContent: capital(step.what) })];
    if (step.script === false && selector === "#commands") {
      what.push(el("span", { className: "tag", textContent: "by hand", title: "Not in the script: for watching, it waits for Ctrl-C, or it needs what its warning says" }));
    }
    const children = [el("p", { className: "what" }, what)];
    if (step.command) children.push(el("div", { className: "line" }, [el("code", { textContent: step.command }), button]));
    if (step.warning) children.push(el("p", { className: "step-warning", textContent: step.warning }));
    items.push(el("li", { className: "step", data: { group: step.group } }, children));
  }
  $(selector).replaceChildren(...items);
}

const capital = (s) => s.charAt(0).toUpperCase() + s.slice(1);

/// JSON in localStorage, or null: a private window may have none, or refuse.
function read(key) {
  try {
    return JSON.parse(localStorage.getItem(key) ?? "null");
  } catch {
    return null;
  }
}

function write(key, value) {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {}
}
