// @ts-check
// Runs the solver off the main thread. The page sends it a configuration and what to show;
// it steps the simulation in chunks and sends back the section's values and the gather's
// traces after each chunk, which the page colours, so the page stays responsive and pausing
// is immediate. An inversion goes a unit at a time instead (a shot of observed traces, the
// start, an iteration), each sending its status and a picture. When what works is
// scheduler.js's; this file loads the WebAssembly and gets model files (files.js). The
// messages: protocol.js.
//
// @implements {import("./protocol.js").Solver} (to the page, as a Worker)

import { files } from "./files.js";
import { Scheduler } from "./scheduler.js";

// Threads need SharedArrayBuffer, so a cross-origin-isolated page; otherwise one thread. The
// page can ask for a number with ?threads=N.
const asked = Number(new URL(self.location.href).searchParams.get("threads"));
const threads = self.crossOriginIsolated ? Math.max(1, asked || navigator.hardwareConcurrency || 1) : 1;

// A worker's postMessage, which takes the transfer list where a window's takes an origin.
const scope = /** @type {{ postMessage(message: unknown, transfer: Transferable[]): void }} */ (/** @type {unknown} */ (self));
/** @type {(message: import("./protocol.js").FromSolver, transfer?: Transferable[]) => void} */
const send = (message, transfer = []) => scope.postMessage(message, transfer);

/// The model files `toml` names (files.js: the visitor's, or fetched beside the examples), for
/// setting it up; free it afterwards.
async function modelFiles({ Simulator, ModelFiles }, toml) {
  const held = new ModelFiles();
  try {
    for (const [name, bytes] of await files.all(Simulator.modelFiles(toml))) held.add(name, bytes);
    return held;
  } catch (e) {
    held.free();
    throw e;
  }
}

/// An inversion's Frame's pixels, taken at once, as an ImageBitmap the page can draw.
function picture(f) {
  const { width, height } = f;
  const pixels = new Uint8ClampedArray(f.take_rgba().buffer);
  return createImageBitmap(new ImageData(pixels, width, height)).then((bitmap) => ({ width, height, bitmap }));
}

// Messages that come before the WebAssembly is ready wait for it.
let scheduler = null;
const early = [];
// The visitor's own model files, which the page sends as they are opened (and to a worker
// started again), are kept at once: a set-up that names them may follow. `replace`: these are
// all of them now (another configuration's, or none).
onmessage = ({ data }) => {
  if (data.type === "open") {
    if (data.replace) files.forget();
    for (const [name, bytes] of data.files) files.open(name, bytes);
    return;
  }
  if (scheduler) scheduler.handle(data);
  else early.push(data);
};

try {
  const pkg = await import(threads > 1 ? "./pkg-threads/vibe_rations_web.js" : "./pkg/vibe_rations_web.js");
  await pkg.default();
  if (threads > 1) await pkg.initThreadPool(threads);
  scheduler = new Scheduler({
    Simulator: pkg.Simulator,
    Inverter: pkg.Inverter,
    files: (toml) => modelFiles(pkg, toml),
    picture,
    send,
    tick: () => new Promise((resolve) => setTimeout(resolve, 0)),
    now: () => performance.now(),
    sleep: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
  });
  send({ type: "ready", threads, isolated: self.crossOriginIsolated });
  for (const data of early.splice(0)) scheduler.handle(data);
} catch (e) {
  send({ type: "error", during: "init", message: String(e?.message ?? e) });
}
