// The replay's pictures (web/www/replay.js): within the budget, covering the whole run, the
// newest always held, and every bitmap it drops closed once.

import assert from "node:assert/strict";
import { test } from "node:test";
import { BUDGET, Replay, budgetFor } from "../www/replay.js";

/// A frame of `n` (its step), 10 × 10 pixels (400 bytes), whose bitmap counts its closes.
const frame = (n) => ({ step: n, time: n / 100, clip: 1, width: 10, height: 10, bitmap: { n, closed: 0, close() { this.closed += 1; } } });

test("a replay within its budget keeps every picture", () => {
  const replay = new Replay(400 * 10);
  const frames = Array.from({ length: 10 }, (_, i) => frame(i));
  for (const f of frames) replay.add(f);
  assert.equal(replay.length, 10);
  assert.deepEqual(Array.from({ length: 10 }, (_, i) => replay.at(i).step), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
  assert.ok(frames.every((f) => f.bitmap.closed === 0));
  assert.equal(replay.last.step, 9);
});

test("a full replay thins to every other picture, still from the start to the newest", () => {
  const budget = 400 * 16;
  const replay = new Replay(budget);
  const frames = Array.from({ length: 1000 }, (_, i) => frame(i));
  for (const f of frames) {
    replay.add(f);
    assert.ok(replay.bytes <= budget, `${replay.bytes} bytes after ${f.step}`);
    // The newest is always there: it is on the screen.
    assert.equal(replay.last.step, f.step);
  }
  const steps = Array.from({ length: replay.length }, (_, i) => replay.at(i).step);
  assert.equal(steps[0], 0);
  assert.equal(steps.at(-1), 999);
  // Evenly spaced before the newest, and at least half the budget's worth.
  const gaps = new Set(steps.slice(1, -1).map((s, i) => s - steps[i]));
  assert.equal(gaps.size, 1, `gaps ${[...gaps]}`);
  assert.ok(replay.length >= 8, `${replay.length} pictures`);
  // What went was closed, once; what stays wasn't.
  const held = new Set(steps);
  for (const f of frames) assert.equal(f.bitmap.closed, held.has(f.step) ? 0 : 1, `frame ${f.step}`);
});

test("a picture held only for being the newest goes when the next comes", () => {
  const replay = new Replay(400 * 4);
  const frames = Array.from({ length: 9 }, (_, i) => frame(i));
  for (const f of frames) replay.add(f);
  // Every fourth by now: 0 and 4 kept, 8 the newest; 5, 6 and 7 came and went.
  assert.deepEqual(Array.from({ length: replay.length }, (_, i) => replay.at(i).step), [0, 4, 8]);
  for (const n of [5, 6, 7]) assert.equal(frames[n].bitmap.closed, 1);
});

test("restart keeps the newest picture until the next; clear drops them all", () => {
  const replay = new Replay();
  const frames = Array.from({ length: 5 }, (_, i) => frame(i));
  for (const f of frames) replay.add(f);
  replay.restart();
  assert.equal(replay.length, 1);
  assert.equal(replay.last.step, 4);
  assert.deepEqual(frames.map((f) => f.bitmap.closed), [1, 1, 1, 1, 0]);
  // The next picture (of the new view) takes its place, and is the first of the new run.
  const next = frame(5);
  replay.add(next);
  assert.equal(replay.length, 1);
  assert.equal(frames[4].bitmap.closed, 1);
  replay.add(frame(6));
  assert.equal(replay.length, 2);
  replay.clear();
  assert.equal(replay.length, 0);
  assert.equal(replay.last, null);
  assert.equal(replay.bytes, 0);
  assert.equal(next.bitmap.closed, 1);
});

test("a budget smaller than two pictures keeps the first and the newest", () => {
  const replay = new Replay(100);
  for (let i = 0; i < 20; i++) replay.add(frame(i));
  assert.deepEqual([replay.at(0).step, replay.last.step], [0, 19]);
  assert.equal(replay.length, 2);
});

test("the same moment drawn again takes the place of its picture", () => {
  const replay = new Replay();
  const first = frame(3);
  replay.add(frame(1));
  replay.add(first);
  const again = frame(3);
  replay.add(again);
  assert.equal(replay.length, 2);
  assert.equal(replay.last, replay.at(1));
  assert.equal(replay.last.bitmap, again.bitmap);
  assert.equal(first.bitmap.closed, 1);
  assert.equal(replay.bytes, 800);
});

test("find gives the last picture at or before a time", () => {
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
