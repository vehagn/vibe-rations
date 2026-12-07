// The replay's sections (web/www/replay.js): within the budget, covering the whole run, the
// newest always held, its count of bytes those of the frames it holds.

import assert from "node:assert/strict";
import { test } from "node:test";
import { BUDGET, Replay, budgetFor } from "../www/replay.js";

/// A frame of `n` (its step): a section of 10 × 10 values (400 bytes).
const frame = (n) => ({ step: n, time: n / 100, clip: 1, width: 10, height: 10, values: new Float32Array(100).fill(n) });

const steps = (replay) => Array.from({ length: replay.length }, (_, i) => replay.at(i).step);

/// The bytes of the frames a replay holds, which it must count as its own.
const held = (replay) => Array.from({ length: replay.length }, (_, i) => replay.at(i).values.byteLength).reduce((a, b) => a + b, 0);

test("a replay within its budget keeps every section", () => {
  const replay = new Replay(400 * 10);
  for (let i = 0; i < 10; i++) replay.add(frame(i));
  assert.equal(replay.length, 10);
  assert.deepEqual(steps(replay), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
  assert.equal(replay.bytes, 4000);
  assert.equal(replay.last.step, 9);
  // The values themselves, not copies.
  assert.equal(replay.at(3).values[0], 3);
});

test("a full replay thins to every other section, still from the start to the newest", () => {
  const budget = 400 * 16;
  const replay = new Replay(budget);
  for (let i = 0; i < 1000; i++) {
    replay.add(frame(i));
    assert.ok(replay.bytes <= budget, `${replay.bytes} bytes after ${i}`);
    assert.equal(replay.bytes, held(replay));
    // The newest is always there: it is on the screen.
    assert.equal(replay.last.step, i);
  }
  const kept = steps(replay);
  assert.equal(kept[0], 0);
  assert.equal(kept.at(-1), 999);
  // Evenly spaced before the newest, and at least half the budget's worth.
  const gaps = new Set(kept.slice(1, -1).map((s, i) => s - kept[i]));
  assert.equal(gaps.size, 1, `gaps ${[...gaps]}`);
  assert.ok(replay.length >= 8, `${replay.length} sections`);
});

test("a section held only for being the newest goes when the next comes", () => {
  const replay = new Replay(400 * 4);
  for (let i = 0; i < 9; i++) replay.add(frame(i));
  // Every fourth by now: 0 and 4 kept, 8 the newest; 5, 6 and 7 came and went.
  assert.deepEqual(steps(replay), [0, 4, 8]);
  assert.equal(replay.bytes, held(replay));
});

test("restart keeps the newest section until the next; clear drops them all", () => {
  const replay = new Replay();
  for (let i = 0; i < 5; i++) replay.add(frame(i));
  replay.restart();
  assert.deepEqual(steps(replay), [4]);
  assert.equal(replay.bytes, 400);
  // The next (of the new view) takes its place, and is the first of the new run.
  replay.add(frame(5));
  assert.deepEqual(steps(replay), [5]);
  replay.add(frame(6));
  assert.deepEqual(steps(replay), [5, 6]);
  assert.equal(replay.bytes, 800);
  replay.clear();
  assert.equal(replay.length, 0);
  assert.equal(replay.last, null);
  assert.equal(replay.bytes, 0);
});

test("a budget smaller than two sections keeps the first and the newest", () => {
  const replay = new Replay(100);
  for (let i = 0; i < 20; i++) replay.add(frame(i));
  assert.deepEqual([replay.at(0).step, replay.last.step], [0, 19]);
  assert.equal(replay.length, 2);
});

test("the same moment sent again takes the place of its section", () => {
  const replay = new Replay();
  replay.add(frame(1));
  replay.add(frame(3));
  const again = frame(3);
  again.values.fill(-3);
  replay.add(again);
  assert.equal(replay.length, 2);
  assert.equal(replay.last.values, again.values);
  assert.equal(replay.bytes, 800);
});

test("sections of different sizes are counted by their own bytes", () => {
  const replay = new Replay(1000);
  replay.add({ ...frame(0), width: 5, height: 5, values: new Float32Array(25) });
  replay.add(frame(1));
  assert.equal(replay.bytes, 500);
  replay.add(frame(2));
  assert.ok(replay.bytes <= 1000);
  assert.equal(replay.bytes, held(replay));
});

test("find gives the last section at or before a time", () => {
  const replay = new Replay();
  for (const n of [0, 2, 4, 6]) replay.add(frame(n));
  // Times are n / 100.
  assert.deepEqual([-1, 0, 0.01, 0.02, 0.035, 0.06, 1].map((t) => replay.find(t)), [0, 0, 0, 1, 1, 3, 3]);
});

test("a device with little memory gets a smaller budget", () => {
  assert.equal(budgetFor(undefined), BUDGET);
  assert.equal(budgetFor(8), BUDGET);
  assert.equal(budgetFor(4), BUDGET);
  assert.equal(budgetFor(2), BUDGET / 2);
  assert.equal(budgetFor(0.5), BUDGET / 8);
});

test("a 3D view's frames are counted by their three slices' bytes", () => {
  const slice = (n, w, h) => ({ width: w, height: h, clip: 1, values: new Float32Array(w * h).fill(n) });
  const box = (n) => ({ step: n, time: n / 100, clip: 1, slices: { yz: slice(n, 10, 5), xz: slice(n, 20, 5), xy: slice(n, 20, 10), clip: 1 } });
  // 50 + 100 + 200 values: 1400 bytes a frame.
  const replay = new Replay(1400 * 4);
  for (let i = 0; i < 4; i++) replay.add(box(i));
  assert.equal(replay.bytes, 1400 * 4);
  assert.equal(replay.length, 4);
  replay.add(box(4));
  assert.ok(replay.bytes <= 1400 * 4, `${replay.bytes} bytes held`);
  assert.equal(replay.last.step, 4);
  assert.equal(replay.last.slices.xy.values[0], 4);
  replay.clear();
  assert.equal(replay.bytes, 0);
});

test("a 3D view's frames count |v|'s volume too, with its slices or without", () => {
  const slice = (n, w, h) => ({ width: w, height: h, clip: 1, values: new Float32Array(w * h).fill(n) });
  const volume = (n) => ({ width: 10, height: 10, depth: 10, stride: 1, max: 1, clip: 1, values: new Uint8Array(1000).fill(n) });
  const both = (n) => ({ step: n, time: n / 100, clip: 1, slices: { yz: slice(n, 10, 5), xz: slice(n, 20, 5), xy: slice(n, 20, 10), clip: 1 }, volume: volume(n) });
  const alone = (n) => ({ step: n, time: n / 100, clip: 1, slices: null, volume: volume(n) });
  const replay = new Replay(1e6);
  replay.add(both(0));
  assert.equal(replay.bytes, 1400 + 1000);
  replay.add(alone(1));
  assert.equal(replay.bytes, 1400 + 2000);
  assert.equal(replay.last.volume.values[0], 1);
});
