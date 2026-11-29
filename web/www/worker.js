// Runs the solver off the main thread. The page sends it a configuration and view settings;
// it steps the simulation in chunks and sends back a picture of the section and of the gather
// after each chunk, so the page stays responsive and pausing is immediate. An inversion goes a
// unit at a time instead (a shot of observed traces, the start, an iteration), each sending
// its status and a picture. When what works is scheduler.js's; this file loads the
// WebAssembly and fetches model files.

import { Scheduler } from "./scheduler.js";

// Threads need SharedArrayBuffer, so a cross-origin-isolated page; otherwise one thread. The
// page can ask for a number with ?threads=N.
const asked = Number(new URL(self.location.href).searchParams.get("threads"));
const threads = self.crossOriginIsolated ? Math.max(1, asked || navigator.hardwareConcurrency || 1) : 1;

const send = (message, transfer = []) => postMessage(message, transfer);

// The model files configurations name, relative to the examples as the page's are; fetched
// once each, by URL.
const examples = new URL("examples/", self.location);
const fetched = new Map();

/// The model files `toml` names, fetched, for setting it up; free it afterwards.
async function modelFiles({ Simulator, ModelFiles }, toml) {
  const files = new ModelFiles();
  try {
    for (const name of Simulator.modelFiles(toml)) {
      const url = new URL(name, examples).href;
      if (!fetched.has(url)) {
        const bytes = fetch(url)
          .then(async (r) => {
            if (!r.ok) throw new Error(`${r.status} ${r.statusText}`);
            return new Uint8Array(await r.arrayBuffer());
          })
          // An answer that isn't the file, or none at all (fetch's TypeError, "Failed to
          // fetch"): say which file.
          .catch((e) => {
            throw new Error(`fetching the model file ${name}: ${e?.message ?? e}`);
          });
        fetched.set(url, bytes);
        bytes.catch(() => fetched.delete(url));
      }
      files.add(name, await fetched.get(url));
    }
    return files;
  } catch (e) {
    files.free();
    throw e;
  }
}

/// A Frame's pixels, taken at once, as an ImageBitmap the page can draw.
function picture(f) {
  const { width, height } = f;
  const pixels = new Uint8ClampedArray(f.take_rgba().buffer);
  return createImageBitmap(new ImageData(pixels, width, height)).then((bitmap) => ({ width, height, bitmap }));
}

// Messages that come before the WebAssembly is ready wait for it.
let scheduler = null;
const early = [];
onmessage = ({ data }) => (scheduler ? scheduler.handle(data) : early.push(data));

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
