// The pure parts of web/www/plot.js in Node: its axes and ticks (drawing needs a canvas).

import assert from "node:assert/strict";
import { test } from "node:test";
import { MARK_GAP, aspectOf, gatherAxes, lengthAxis, spaced, ticks } from "../www/plot.js";

test("a gather's receiver axis puts each number at its column's middle", () => {
  const { x } = gatherAxes({ receivers: 71, first_sample_time: 7.5e-4, sample_interval: 1.5e-3, samples: 534 });
  // 71 columns from 0.5 to 71.5: receiver 1 is in the middle of the first.
  assert.deepEqual(x.slice(0, 3), [0.5, 71.5, "receiver"]);
  const label = x[3];
  assert.equal(label(1), "1");
  assert.equal(label(70), "70");
  // Between receivers there is nothing to label.
  assert.equal(label(1.5), "");
  // Every label ticks() offers is a whole receiver, numbered once.
  const few = gatherAxes({ receivers: 2, first_sample_time: 0, sample_interval: 1, samples: 1 });
  const labels = ticks(few.x[0], few.x[1], 10).map(few.x[3]).filter(Boolean);
  assert.deepEqual(labels, ["1", "2"]);
});

test("a gather's time axis starts at the first sample and holds the last for an interval", () => {
  const { y } = gatherAxes({ receivers: 71, first_sample_time: 7.5e-4, sample_interval: 1.5e-3, samples: 534 });
  assert.equal(y[0], 7.5e-4);
  assert.ok(Math.abs(y[1] - (7.5e-4 + 534 * 1.5e-3)) < 1e-12);
  // The unit in the title, the ticks bare numbers, as on the section's axes.
  assert.equal(y[2], "time (s)");
  assert.equal(y[3](0.4), "0.4");
  // Its ticks start at 0 s, half a sample before the first, labelled at the top edge.
  assert.equal(y[4], 0);
  assert.deepEqual(ticks(y[4], y[1], 8).slice(0, 2).map(y[3]), ["0", "0.2"]);
  // A record that starts later starts its ticks where it starts.
  const late = gatherAxes({ receivers: 2, first_sample_time: 0.5, sample_interval: 1e-3, samples: 100 });
  assert.equal(late.y[4], 0.5);
});

test("a picture's aspect is its extents', kept between 1/20 and 20", () => {
  assert.equal(aspectOf(1200, 800), 1.5);
  // A 2D grid's xy and yz planes have no extent across y.
  assert.equal(aspectOf(1600, 0), 20);
  assert.equal(aspectOf(0, 1000), 1 / 20);
  assert.equal(aspectOf(0, 0), 1);
});

test("ticks are round numbers within the range", () => {
  assert.deepEqual(ticks(0, 1000, 5), [0, 200, 400, 600, 800, 1000]);
  assert.deepEqual(ticks(0.5, 71.5, 8), [10, 20, 30, 40, 50, 60, 70]);
  assert.deepEqual(ticks(3, 3, 5), [3]);
  // Never one alone where the range has two ends: a narrow gather's offsets, whose step of
  // 500 m for 840 left 0 alone, and a range shorter than any step from its count.
  assert.deepEqual(ticks(-420, 420, 2), [-400, -200, 0, 200, 400]);
  assert.deepEqual(ticks(0.6, 1.4, 1), [0.6, 0.8, 1, 1.2, 1.4]);
});

test("receivers closer than a mark are drawn every so many, the line's ends always", () => {
  // 71 receivers across 186 px of a phone's picture, 2.6 px apart, under marks 8 px wide.
  const line = Array.from({ length: 71 }, (_, i) => ({ x: 60 + (i * 186) / 70, y: 10 }));
  const drawn = spaced(line, MARK_GAP);
  assert.equal(drawn[0], line[0]);
  assert.equal(drawn.at(-1), line.at(-1));
  for (let i = 1; i < drawn.length; i++) assert.ok(drawn[i].x - drawn[i - 1].x >= MARK_GAP, `${drawn[i - 1].x} and ${drawn[i].x}`);
  // Evenly: the last gap is like the others.
  const gaps = drawn.slice(1).map((p, i) => p.x - drawn[i].x);
  assert.ok(Math.max(...gaps) / Math.min(...gaps) < 1.3, `gaps from ${Math.min(...gaps)} to ${Math.max(...gaps)} px`);
  // As many as fit: none dropped that had room.
  assert.ok(drawn.length >= Math.floor(186 / (MARK_GAP + 3)), `${drawn.length} drawn`);
  // Apart already, every one stays, in order.
  const wide = Array.from({ length: 20 }, (_, i) => ({ x: 12 * i, y: 0 }));
  assert.deepEqual(spaced(wide, MARK_GAP), wide);
  // A grid of them thins across and along.
  const grid = [];
  for (let j = 0; j < 30; j++) for (let i = 0; i < 30; i++) grid.push({ x: 3 * i, y: 3 * j });
  const kept = spaced(grid, MARK_GAP);
  for (const [a, p] of kept.entries()) for (const q of kept.slice(a + 1)) assert.ok(Math.hypot(p.x - q.x, p.y - q.y) >= MARK_GAP || q === grid.at(-1));
});

test("a length axis has one unit, in its title, from its extent", () => {
  // Under 2 km, metres: "1000", never "1000 m" beside "2 km".
  const [first, last, title, label] = lengthAxis(1200, "x");
  assert.deepEqual([first, last, title], [0, 1200, "x (m)"]);
  assert.deepEqual(ticks(0, 1200, 6).map(label), ["0", "200", "400", "600", "800", "1000", "1200"]);
  // From 2 km, kilometres throughout.
  const depth = lengthAxis(3500, "depth");
  assert.equal(depth[2], "depth (km)");
  assert.deepEqual(ticks(0, 3500, 8).map(depth[3]), ["0", "0.5", "1", "1.5", "2", "2.5", "3", "3.5"]);
  assert.deepEqual(ticks(0, 6000, 6).map(lengthAxis(6000, "x")[3]), ["0", "1", "2", "3", "4", "5", "6"]);
  assert.equal(lengthAxis(792, "depth")[3](12.5), "12.5");
});
