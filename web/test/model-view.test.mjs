// The model view's helpers (web/www/model-view.js): the model as a picture, its interfaces
// found from the jumps between nodes, the absorbing layers' edges, and lines on a 3D slice.

import { test } from "node:test";
import assert from "node:assert/strict";
import { JUMP, interfaces, layerEdges, modelPicture, onSlice, rangeOf } from "../www/model-view.js";

/// An underlay `w` × `h` nodes whose vp, vs and ρ at column c, row r are `f(c, r)`'s.
function underlay(w, h, f) {
  const [vp, vs, rho] = [0, 1, 2].map(() => new Float32Array(w * h));
  for (let r = 0; r < h; r++) {
    for (let c = 0; c < w; c++) {
      const [a, b, d] = f(c, r);
      [vp[r * w + c], vs[r * w + c], rho[r * w + c]] = [a, b, d];
    }
  }
  return { key: "xz 0", width: w, height: h, shade: new Float32Array(w * h).fill(1), vp, vs, rho };
}

const INFO = { vp_range: [1500, 4500], vs_range: [0, 2500], rho_range: [1000, 2600] };
const layered = (depth) => (c, r) => (r < depth ? [2000, 1000, 2000] : [3500, 2000, 2400]);

test("a step between two rows is one line across the picture, on the cell boundary", () => {
  const u = underlay(12, 9, layered(5));
  assert.deepEqual(interfaces(u, INFO), [[0, 4.5, 11, 4.5]]);
  // Kept: the same array for the same underlay.
  assert.equal(interfaces(u, INFO), interfaces(u, INFO));
});

test("a step between two columns is one line down the picture", () => {
  const u = underlay(10, 7, (c) => (c <= 3 ? [2000, 1000, 2000] : [2000, 1000, 2500]));
  assert.deepEqual(interfaces(u, INFO), [[3.5, 0, 3.5, 6]]);
});

test("a band-limited step, side lobes and all, is one line at its largest jump", () => {
  // A step at depth s smoothed as a sinc tapered over ±4 nodes, as model::layer_profile does.
  const sinc = (x) => (x === 0 ? 1 : Math.sin(Math.PI * x) / (Math.PI * x));
  for (const s of [10.5, 10.0, 10.25, 10.8]) {
    const smooth = (r) => {
      let v = 0;
      // The step's samples, low-passed: a sum of sincs over nodes, tapered.
      for (let k = -40; k <= 40; k++) {
        const x = r + k;
        const step = x >= s ? 1 : 0;
        const taper = Math.abs(k) <= 4 ? Math.cos((Math.PI * k) / 10) ** 2 : 0;
        v += step * sinc(k) * taper;
      }
      return v;
    };
    const norm = smooth(40) || 1;
    const u = underlay(6, 22, (c, r) => {
      const t = smooth(r) / norm;
      return [2000 + 1500 * t, 1000 + 1000 * t, 2000 + 400 * t];
    });
    const found = interfaces(u, INFO);
    assert.equal(found.length, 1, `step at ${s}: ${JSON.stringify(found)}`);
    const [[x0, y0, x1, y1]] = found;
    assert.deepEqual([x0, x1], [0, 5]);
    assert.equal(y0, y1);
    // On the boundary nearest the step, or the one before it when the step is on a node.
    assert.ok(Math.abs(y0 - s) <= 0.5, `step at ${s}, line at ${y0}`);
  }
});

test("a smooth model has no interfaces, nor has a homogeneous one", () => {
  const gradient = underlay(8, 40, (c, r) => [1500 + 20 * r, 800 + 10 * r, 1800 + 5 * r]);
  assert.deepEqual(interfaces(gradient, INFO), []);
  const plain = underlay(8, 8, () => [2000, 1000, 2000]);
  assert.deepEqual(interfaces(plain, INFO), []);
  // Nor one whose jumps are below JUMP of every range.
  const faint = underlay(8, 8, (c, r) => (r < 4 ? [2000, 1000, 2000] : [2000 + 0.9 * JUMP * 3000, 1000, 2000]));
  assert.deepEqual(interfaces(faint, INFO), []);
});

test("water on rock is found by vs alone, and a parameter's range of nothing is left out", () => {
  const u = underlay(6, 6, (c, r) => (r < 2 ? [1500, 0, 1000] : [1520, 0.5 * 2500, 1010]));
  assert.deepEqual(interfaces(u, { ...INFO, vp_range: [1500, 1500] }), [[0, 1.5, 5, 1.5]]);
  // An older server's underlay: vp alone.
  const old = { ...underlay(6, 6, layered(3)), vs: null, rho: null };
  assert.deepEqual(interfaces(old, INFO), [[0, 2.5, 5, 2.5]]);
});

test("a disk's outline is a closed staircase along cell boundaries", () => {
  const [w, h, cx, cy, radius] = [30, 30, 14.3, 15.1, 8.2];
  const u = underlay(w, h, (c, r) => (Math.hypot(c - cx, r - cy) <= radius ? [3000, 1500, 2300] : [2000, 1000, 2000]));
  const found = interfaces(u, INFO);
  assert.ok(found.length > 8);
  const half = (v) => Math.abs(v - Math.round(v)) === 0.5;
  // Each segment runs along one cell boundary, from corner to corner of cells.
  for (const [x0, y0, x1, y1] of found) {
    if (x0 === x1) assert.ok(half(x0) && half(y0) && half(y1), `${[x0, y0, x1, y1]}`);
    else assert.ok(y0 === y1 && half(y0) && half(x0) && half(x1), `${[x0, y0, x1, y1]}`);
  }
  // Closed: every corner is the end of an even number of segments.
  const ends = new Map();
  for (const [x0, y0, x1, y1] of found) {
    for (const key of [`${x0} ${y0}`, `${x1} ${y1}`]) ends.set(key, (ends.get(key) ?? 0) + 1);
  }
  for (const [corner, n] of ends) assert.equal(n % 2, 0, `corner ${corner} ends ${n} segments`);
});

test("the absorbing layers' inner edges are half a node outside the first node not in them", () => {
  const info = { layers: [[4, 4], [4, 4], [0, 4]] };
  // An xz section, 24 × 16 nodes, with a free surface: no edge at the top.
  assert.deepEqual(layerEdges(info, "xz", 24, 16), [
    [3.5, 0, 3.5, 15],
    [19.5, 0, 19.5, 15],
    [0, 11.5, 23, 11.5],
  ]);
  // yz: y across.
  assert.deepEqual(layerEdges({ layers: [[4, 4], [2, 3], [5, 5]] }, "yz", 20, 16).slice(0, 2), [
    [1.5, 0, 1.5, 15],
    [16.5, 0, 16.5, 15],
  ]);
  // A 2D run's: none across y, and a plane one node high has no lines down it.
  assert.deepEqual(layerEdges({ layers: [[4, 4], [0, 0], [0, 4]] }, "xy", 24, 1), []);
  assert.deepEqual(layerEdges({}, "xz", 24, 16), []);
});

test("the model as a picture: its range's middle and half-width, on a linear scale", () => {
  const u = underlay(4, 3, layered(1));
  const p = modelPicture(u, "vs", rangeOf(INFO, "vs"));
  assert.deepEqual([p.centre, p.clip, p.map, p.scale, p.width, p.height], [1250, 1250, "model", "linear", 4, 3]);
  assert.equal(p.values, u.vs);
  assert.equal(modelPicture({ ...u, rho: null }, "rho", [0, 1]), null);
  // A homogeneous model is a band around its value.
  assert.deepEqual(rangeOf({ vp_range: [2000, 2000] }, "vp"), [1900, 2100]);
  assert.deepEqual(rangeOf(INFO, "rho"), [1000, 2600]);
});

test("segments on a 3D slice go to grid metres through its corners", () => {
  // The xz slice through y = 300 m of a 1000 × 600 × 800 m box, 11 × 9 nodes.
  const corners = [
    [0, 300, 0],
    [1000, 300, 0],
    [0, 300, 800],
    [1000, 300, 800],
  ];
  assert.deepEqual(onSlice([[0, 4.5, 10, 4.5]], corners, 11, 9), [
    [
      [0, 300, 450],
      [1000, 300, 450],
    ],
  ]);
  assert.deepEqual(onSlice([[2.5, 0, 2.5, 8]], corners, 11, 9), [
    [
      [250, 300, 0],
      [250, 300, 800],
    ],
  ]);
  assert.deepEqual(onSlice([[0, 0, 1, 0]], corners, 1, 9), []);
});
