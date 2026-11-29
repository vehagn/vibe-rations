// The pure parts of web/www/plot.js in Node: its axes and ticks (drawing needs a canvas).

import assert from "node:assert/strict";
import { test } from "node:test";
import { aspectOf, gatherAxes, ticks } from "../www/plot.js";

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
  assert.equal(y[2], "time");
  assert.equal(y[3](0.4), "0.4 s");
  // Its ticks start at 0 s, half a sample before the first, labelled at the top edge.
  assert.equal(y[4], 0);
  assert.deepEqual(ticks(y[4], y[1], 8).slice(0, 2).map(y[3]), ["0 s", "0.2 s"]);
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
});
