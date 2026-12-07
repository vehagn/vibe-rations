// The gather's layout and scaling (web/www/gather.js), which only the page does: display only,
// so its checks are of what a reader of the gather would rely on.

import assert from "node:assert/strict";
import { test } from "node:test";
import { AGC_FULL, colours, layout, scale } from "../www/gather.js";

test("receivers along a line go by offset from the source, either way along it", () => {
  // A line along x at the surface, the source in its middle.
  const line = [0, 1, 2, 3, 4].map((i) => [100 + 50 * i, 200, 0]);
  const forward = layout(line, [200, 200, 30]);
  assert.deepEqual(forward.order, [0, 1, 2, 3, 4]);
  assert.deepEqual(forward.offsets, [-100, -50, 0, 50, 100]);
  assert.deepEqual([forward.first, forward.step], [-100, 50]);
  // Listed the other way round, the columns still run from the smallest offset, and a line
  // along y, at depth, reads the same.
  const backward = layout([...line].reverse(), [200, 200, 30]);
  assert.deepEqual(backward.order, [4, 3, 2, 1, 0]);
  assert.deepEqual([backward.first, backward.step], [-100, 50]);
  const alongY = layout(line.map(([x, , z]) => [0, x, z + 40]), [0, 200, 0]);
  assert.deepEqual([alongY.first, alongY.step], [-100, 50]);
  // Off to one side of the line, the source's offsets are along it.
  assert.deepEqual(layout(line, [125, 900, 0]).offsets, [-25, 25, 75, 125, 175]);
});

test("receivers not evenly along a line keep their order and are numbered", () => {
  const own = { order: [0, 1, 2], offsets: null, first: null, step: null };
  // Unevenly spaced, a grid of them, one place twice, and a line straight down (no horizontal
  // extent): none has an offset axis.
  assert.deepEqual(layout([[0, 0, 0], [10, 0, 0], [30, 0, 0]], [0, 0, 0]), own);
  assert.deepEqual(layout([[0, 0, 0], [10, 0, 0], [0, 10, 0]], [0, 0, 0]), own);
  assert.deepEqual(layout([[0, 0, 0], [0, 0, 10], [0, 0, 20]], [0, 0, 0]), own);
  assert.deepEqual(layout([[0, 0, 0]], [0, 0, 0]).offsets, null);
  assert.deepEqual(layout([[0, 0, 0], [5, 0, 0], [10, 0, 0]], undefined).offsets, null);
});

/// Two receivers of four samples, three recorded: a strong trace and a weak one.
const traces = { receivers: 2, samples: 4, recorded: 3, values: Float32Array.from([2, -4, 1, 99, 0.5, 0.25, -0.5, 99]) };

test("each trace to its peak, or one scale for all, with the gain", () => {
  const each = scale(traces, "trace");
  assert.deepEqual([...each.values], [0.5, -1, 0.25, 0, 1, 0.5, -1, 0], "the unrecorded sample counts for nothing");
  assert.equal(each.clip, null);
  const all = scale(traces, "true", 2);
  assert.deepEqual([...all.values], [1, -2, 0.5, 0, 0.25, 0.125, -0.25, 0]);
  assert.equal(all.clip, 2, "the largest value over the gain is full colour");
  // A trace with nothing on it yet is scaled as a thousandth of the largest, not amplified.
  const quiet = scale({ ...traces, values: Float32Array.from([1, 0, 0, 0, 1e-9, 0, 0, 0]) }, "trace");
  assert.ok(Math.abs(quiet.values[4] - 1e-6) < 1e-12);
  // Nothing recorded at all: zeros, and no scale.
  assert.deepEqual([...scale({ ...traces, recorded: 0 }, "true").values], Array(8).fill(0));
  assert.equal(scale({ ...traces, recorded: 0 }, "true").clip, 0);
});

test("AGC scales each sample by the RMS around it, so a late weak arrival shows as an early strong one", () => {
  // One trace: a loud pulse early and the same pulse a hundred times weaker late.
  const samples = 400;
  const values = new Float32Array(samples);
  for (const [at, size] of [
    [50, 1],
    [300, 0.01],
  ]) {
    for (let k = -5; k <= 5; k++) values[at + k] = size * Math.cos((k / 5) * (Math.PI / 2));
  }
  const agc = scale({ receivers: 1, samples, recorded: samples, values }, "agc").values;
  const peak = (from, to) => Math.max(...agc.slice(from, to).map(Math.abs));
  assert.ok(Math.abs(peak(40, 60) / peak(290, 310) - 1) < 1e-6, `${peak(40, 60)} against ${peak(290, 310)}`);
  // A sample as large as the RMS around it is 1 / AGC_FULL of full colour.
  const flat = scale({ receivers: 1, samples: 50, recorded: 50, values: new Float32Array(50).fill(2) }, "agc").values;
  assert.ok(flat.every((v) => Math.abs(v - 1 / AGC_FULL) < 1e-6));
});

test("the colours are the map's, by the sample each row starts in, and the unrecorded samples grey", () => {
  // A map of 256 colours whose red is its index: a sample's red says where on the bar it fell.
  const lut = new Uint8Array(1024);
  for (let i = 0; i < 256; i++) lut.set([i, 0, 0, 255], 4 * i);
  const scaled = scale(traces, "trace").values;
  // Four rows, the columns swapped (the second receiver on the left).
  const rgba = colours(traces, scaled, [1, 0], 4, lut, [7, 8, 9]);
  const red = (row, column) => rgba[(row * 2 + column) * 4];
  // -1 is the bar's first colour, +1 its last, 0 its middle (127.5, rounded up).
  assert.deepEqual([red(0, 0), red(0, 1)], [255, 191]);
  assert.deepEqual([red(1, 1), red(2, 0)], [0, 0]);
  assert.deepEqual([...rgba.slice((3 * 2 + 1) * 4, (3 * 2 + 2) * 4)], [7, 8, 9, 255], "not recorded yet");
  // Half the rows: each row the sample it starts in, the first and the third.
  const half = colours(traces, scaled, [0, 1], 2, lut, [7, 8, 9]);
  assert.deepEqual([half[0], half[(1 * 2) * 4]], [191, 159]);
});
