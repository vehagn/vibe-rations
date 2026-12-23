// The page's config.js (web/dist's, as built) in Node, loading its WebAssembly as the page
// does, through a fetch of files: the model files kept in WebAssembly from one plan to the
// next, a bundle made without copying them (or the zip) in, and a trap said in words, the
// WebAssembly started afresh.

import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import { pathToFileURL } from "node:url";

const dist = process.env.WEB_DIST ? pathToFileURL(`${process.env.WEB_DIST}/`) : new URL("../dist/", import.meta.url);
if (!existsSync(new URL("config.js", dist))) throw new Error(`no ${dist.pathname}config.js: build the page first (just web)`);
// The page's WebAssembly comes by fetch, which Node's doesn't do for files.
globalThis.fetch = async (url) => new Response(await readFile(new URL(url)), { headers: { "Content-Type": "application/wasm" } });
const config = await import(new URL("config.js", dist));
const exports = await config.ready;
// The same instance as config.js's first.
const pkg = await import(new URL("pkg/vibe_rations_web.js", dist));

const example = (name) => readFileSync(new URL(`../../examples/${name}`, import.meta.url), "utf8");
const MiB = 2 ** 20;
/// The page's WebAssembly's memory now (it only grows).
const heap = () => exports.memory.buffer.byteLength;

/// An .npy file of float32 `value`s of `shape`.
function npy(shape, value) {
  let dict = `{'descr': '<f4', 'fortran_order': False, 'shape': (${shape.join(", ")}), }`;
  dict += " ".repeat((64 - ((10 + dict.length + 1) % 64)) % 64) + "\n";
  const count = shape.reduce((a, b) => a * b, 1);
  const bytes = new Uint8Array(10 + dict.length + 4 * count);
  bytes.set([0x93, ...new TextEncoder().encode("NUMPY"), 1, 0]);
  new DataView(bytes.buffer).setUint16(8, dict.length, true);
  bytes.set(new TextEncoder().encode(dict), 10);
  new Float32Array(bytes.buffer, 10 + dict.length).fill(value);
  return bytes;
}

/// Marmousi2 2D on a grid of `nx` by `nz` nodes, and model files of that shape: [text, [name,
/// bytes] pairs].
function largeModel(nx, nz) {
  const text = example("marmousi2-2d.toml").replace(/^points = \[\d+, 1, \d+\]/m, `points = [${nx}, 1, ${nz}]`);
  const names = config.modelFiles(text);
  assert.equal(names.length, 3, text);
  return [text, names.map((name, i) => [name, npy([nz, nx], [2000, 800, 2100][i])])];
}

/// The names in a zip's central directory, and its bytes, from a Blob.
async function unzip(blob) {
  const zip = new Uint8Array(await blob.arrayBuffer());
  const view = new DataView(zip.buffer);
  const end = zip.length - 22;
  assert.equal(view.getUint32(end, true), 0x06054b50);
  const names = [];
  let at = view.getUint32(end + 16, true);
  for (let i = 0; i < view.getUint16(end + 10, true); i++) {
    const n = view.getUint16(at + 28, true);
    names.push(new TextDecoder().decode(zip.subarray(at + 46, at + 46 + n)));
    at += 46 + n + view.getUint16(at + 30, true) + view.getUint16(at + 32, true);
  }
  return { names, zip };
}

test("the model files are copied into WebAssembly once, not decoded, and a bundle copies none of them", async () => {
  // Three sections of 24 MB each.
  const [text, files] = largeModel(4000, 1500);
  const size = files.reduce((n, [, b]) => n + b.length, 0);
  const before = heap();
  const planned = config.plan(text, files);
  assert.equal(planned.points[0], 4000);
  const held = heap() - before;
  // The files once, and no array of their values decoded beside them.
  assert.ok(held < size + 16 * MiB, `the plan grew the heap by ${held / MiB} MiB for ${size / MiB} MiB of files`);
  // Edits that change the run, not its files.
  for (const duration of ["1.0", "2.0", "3.0"]) config.plan(text.replace(/^duration = [\d.]+/m, `duration = ${duration}`), files);
  assert.ok(heap() - before < size + 16 * MiB, `plans again grew the heap to ${(heap() - before) / MiB} MiB`);
  const grown = heap();
  const blob = config.bundle("big.toml", text, files, { mode: "run", target: "here" });
  assert.ok(blob instanceof Blob);
  assert.ok(heap() - grown < 4 * MiB, `the bundle grew the heap by ${(heap() - grown) / MiB} MiB`);
  const { names, zip } = await unzip(blob);
  assert.deepEqual(names, ["big/big.toml", ...files.map(([n]) => `big/${n}`), "big/run.sh", "big/README.md"]);
  assert.ok(zip.length > size, `${zip.length} bytes`);
});

test("a plan or bundle that traps says why in words, and the page's WebAssembly starts afresh", async () => {
  const base = example("explosion-2d.toml");
  // A billion receivers: listed by the plan, more than 32-bit WebAssembly can address.
  const many = base.replace(/^count = \d+/m, "count = 1000000000");
  assert.notEqual(many, base);
  const words = /^too large for the page's WebAssembly \((capacity overflow|out of the 4 GiB it can address)\); it has been started afresh$/;
  assert.throws(() => config.plan(many), (e) => words.test(e.message) && e.cause instanceof WebAssembly.RuntimeError);
  assert.throws(() => config.bundle("a.toml", many, [], { target: "here" }), (e) => words.test(e.message));
  // With model files held when it traps: let go, and planned again from scratch.
  const [text, files] = largeModel(300, 100);
  assert.equal(config.plan(text, files).points[0], 300);
  assert.throws(() => config.plan(text.replace(/^count = \d+/m, "count = 1000000000"), files), (e) => words.test(e.message));
  // The fresh instance in place (imported in the background): what was planned before plans
  // as before.
  await new Promise((r) => setTimeout(r, 500));
  assert.equal(config.plan(base).points[0], 101);
  assert.equal(config.plan(text, files).points[0], 300);
  const { names } = await unzip(config.bundle("a.toml", text, files, { target: "here" }));
  assert.equal(names.length, 6);
});

test("planned shows a run as set up before it is, its plan plan()'s, and marks what the server must decide", async () => {
  const text = example("explosion-2d.toml");
  const plan = config.plan(text);
  const one = await config.planned(text);
  try {
    assert.deepEqual(one.info.points, plan.points);
    assert.deepEqual([one.info.dt, one.info.steps, one.info.samples], [plan.dt, plan.steps, plan.samples]);
    assert.equal(one.info.memory_bytes, plan.memory.run.peak);
    assert.equal(one.info.kernels, undefined);
    const [nx, , nz] = plan.points;
    const under = one.underlay("xz", 0);
    assert.deepEqual([under.width, under.height, under.values.length], [nx, nz, 4 * nx * nz]);
    assert.deepEqual([one.underlay("xy", 3).width, one.underlay("xy", 3).height], [nx, 1]);
    assert.throws(() => one.underlay("xz", 1), /plane index 1 is off the grid \(0\.\.1\)/);
    const npy = one.tracesNpy();
    const header = new TextDecoder().decode(npy.subarray(10, 10 + new DataView(npy.buffer, npy.byteOffset).getUint16(8, true)));
    assert.match(header, new RegExp(`'shape': \\(${plan.receivers}, ${plan.samples}\\)`));
  } finally {
    one.free();
  }
  // Refused in set-up's words; where layers alone are unphysical and spheres may hide them,
  // marked for the server to decide.
  const unphysical = text.replace(/^vs = 1730\.0/m, "vs = 9000.0");
  await assert.rejects(config.planned(unphysical), (e) => /^unphysical model at node \(0, 0, 0\)/.test(e.message) && e.fallback === undefined);
  const hidden = `${unphysical}\n[[model.sphere]]\ncenter = [600.0, 0.0, 400.0]\nradius = 30.0\nvp = 3000.0\nvs = 1700.0\nrho = 2400.0\n`;
  await assert.rejects(config.planned(hidden), (e) => /^unphysical model at node \(0, 0, 0\)/.test(e.message) && e.fallback === "spheres");
  // Too large for the page's WebAssembly with model files: marked, for the server to set it
  // up and show it; one planned before is planned again on the fresh instance, with its files
  // held again. With none, nothing is the server's to show: refused in the trap's words.
  const [large, files] = largeModel(300, 100);
  const before = await config.planned(large, files);
  assert.equal(before.underlay("xz", 0).values[1 * 300 * 100], 2000);
  const words = /^too large for the page's WebAssembly \((capacity overflow|out of the 4 GiB it can address)\); it has been started afresh$/;
  const many = (t) => t.replace(/^count = \d+/m, "count = 1000000000");
  await assert.rejects(config.planned(many(text)), (e) => words.test(e.message) && e.fallback === undefined);
  await new Promise((r) => setTimeout(r, 500));
  await assert.rejects(config.planned(many(large), files), (e) => words.test(e.message) && e.fallback === "large");
  await new Promise((r) => setTimeout(r, 500));
  const under = before.underlay("xz", 0);
  assert.deepEqual([under.width, under.height, under.values[1 * 300 * 100], under.values[3 * 300 * 100]], [300, 100, 2000, 2100]);
  before.free();
});

test("planned surveys a model in pieces with the page's turns between, once for the same text and files, and gives up when told", async () => {
  // A whole grid of 201 × 201 × 151 nodes from files, a sphere in it: every node read.
  const n = [201, 201, 151];
  const text = `[grid]
points = [${n.join(", ")}]
spacing = 25.0
[time]
duration = 1.0
[boundary]
pml_width = 20
free_surface = true
[model.files]
vp = "m/vp.npy"
vs = "m/vs.npy"
rho = "m/rho.npy"
[[model.sphere]]
center = [2500.0, 2500.0, 2000.0]
radius = 500.0
vp = 4500.0
vs = 2600.0
rho = 2500.0
[[source]]
position = [2500.0, 2500.0, 500.0]
explosion = 1e15
wavelet = { kind = "ricker", frequency = 5.0 }
[receivers]
components = ["vz"]
[[receivers.line]]
from = [600.0, 2500.0, 0.0]
to = [4400.0, 2500.0, 0.0]
count = 40
`;
  const shape = [...n].reverse();
  const files = [
    ["m/vp.npy", npy(shape, 3000)],
    ["m/vs.npy", npy(shape, 1700)],
    ["m/rho.npy", npy(shape, 2300)],
  ];
  // The survey whole, as the server's page did it before.
  const given = new pkg.ModelFiles();
  for (const [name, bytes] of files) given.add(name, bytes);
  const whole = new pkg.Planned(text, given);
  const info = whole.info();
  whole.free();
  given.free();
  // Turns of the page's between pieces: a timer set as the survey begins goes off before it ends.
  let turns = 0;
  const ticking = setInterval(() => (turns += 1), 0);
  const one = await config.planned(text, files);
  clearInterval(ticking);
  try {
    assert.ok(one.pieces > 1, `${one.pieces} pieces`);
    assert.ok(turns > 0, "no turn of the page's between the pieces");
    assert.deepEqual(one.info, JSON.parse(info));
    // The same text and files again: the survey taken as it was, the same info.
    const again = await config.planned(text, files);
    assert.equal(again.pieces, 0);
    assert.deepEqual(again.info, one.info);
    again.free();
    // Given up between pieces when told.
    const other = text.replace(/^duration = [\d.]+/m, "duration = 0.5");
    let asked = 0;
    await assert.rejects(
      config.planned(other, files, { abandoned: () => ++asked > 1 }),
      (e) => e.abandoned === true,
    );
    assert.equal(asked, 2);
    const after = await config.planned(other, files);
    assert.ok(after.pieces > 1, `${after.pieces} pieces`);
    after.free();
  } finally {
    one.free();
  }
});
