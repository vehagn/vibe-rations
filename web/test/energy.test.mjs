// The run's largest velocity over time (web/www/energy.js): the points kept, whether they grow
// as only an unstable run's do, and what the page says of it.

import { test } from "node:test";
import assert from "node:assert/strict";
import { Energy, FLOOR, GROWTH, PAST_SOURCES, POINTS, flagText, formatPeak, formatTimes, growth } from "../www/energy.js";

/// Peaks every `dt` to `end` from `f(t)`.
const series = (f, end, dt = 0.01) => Array.from({ length: Math.round(end / dt) }, (_, i) => ({ time: (i + 1) * dt, peak: f((i + 1) * dt) }));

/// A source acting to 0.3 s, then waves spreading and fading: what a stable run's peak does.
const stable = (t) => (t <= 0.3 ? Math.sin((Math.PI * t) / 0.3) + 0.1 : 0.5 * Math.exp(-(t - 0.3) / 0.4));

test("keeps points in time, and a run of any length in POINTS", () => {
  const e = new Energy();
  e.add(0.1, 1);
  e.add(0.1, 2);
  e.add(0.05, 3);
  e.add(NaN, 1);
  e.add(0.2, -1);
  e.add(0.3, Infinity);
  assert.deepEqual(e.points, [{ time: 0.1, peak: 1 }]);
  for (let i = 1; i <= 5000; i++) e.add(0.1 + i * 1e-3, i);
  assert.ok(e.points.length <= POINTS);
  assert.ok(e.points.length > POINTS / 2);
  assert.equal(e.points[0].time, 0.1);
  assert.equal(e.points.at(-1).peak, 5000);
  for (let i = 1; i < e.points.length; i++) assert.ok(e.points[i].time > e.points[i - 1].time);
  e.blewUp = true;
  e.clear();
  assert.deepEqual([e.points, e.blewUp], [[], false]);
});

test("a stable run doesn't grow, even where a wave runs into softer rock", () => {
  assert.equal(growth(series(stable, 3), 0.3).growing, false);
  // A wave doubling at the free surface and again in a soft layer, late on.
  const softened = (t) => stable(t) * (t > 1.5 ? 4 : 1);
  assert.equal(growth(series(softened, 3), 0.3).growing, false);
});

test("growth from the quietest since the sources stopped is flagged once it passes GROWTH", () => {
  // Fading to 1.2 s, then growing tenfold every half second.
  const unstable = (t) => (t <= 1.2 ? stable(t) : stable(1.2) * 10 ** ((t - 1.2) / 0.5));
  const v = growth(series(unstable, 3), 0.3);
  assert.equal(v.growing, true);
  assert.ok(Math.abs(v.since - 1.2) < 0.011, `${v.since}`);
  assert.ok(Math.abs(v.reference - stable(1.2)) < 1e-3 * stable(1.2));
  const expected = 1.2 + 0.5 * Math.log10(GROWTH);
  assert.ok(v.at > expected - 0.011 && v.at < expected + 0.011, `${v.at}`);
});

test("or past PAST_SOURCES times the largest while the sources acted", () => {
  const v = growth([{ time: 0.1, peak: 1 }, { time: 0.4, peak: 0.5 * PAST_SOURCES }, { time: 0.5, peak: 2 * PAST_SOURCES }], 0.3);
  // The second point is half the limit; the third passes it, and is counted from the
  // sources' largest, not from the second (the quietest since), which it is only 4 times.
  assert.deepEqual(v, { growing: true, since: 0.3, reference: 1, at: 0.5 });
});

test("round-off below FLOOR of the largest isn't the quietest a run has been", () => {
  const points = [
    { time: 0.1, peak: 1 },
    { time: 0.5, peak: 0.1 * FLOOR },
    { time: 0.6, peak: 1e-3 },
    { time: 0.7, peak: 1e-3 * (GROWTH - 1) },
  ];
  assert.equal(growth(points, 0.3).growing, false);
  points.push({ time: 0.8, peak: 1e-3 * (GROWTH + 1) });
  assert.equal(growth(points, 0.3).growing, true);
});

test("nothing is judged without the sources' end, nor while they act", () => {
  const rising = series((t) => t ** 4, 1);
  assert.equal(growth(rising, undefined).growing, false);
  assert.equal(growth(rising, 2).growing, false);
});

test("says what it saw in words", () => {
  assert.equal(formatPeak(2.41e-7), "2.41 × 10⁻⁷ m/s");
  assert.equal(formatPeak(0.0123), "0.0123 m/s");
  assert.equal(formatPeak(694.4), "694 m/s");
  assert.equal(formatPeak(0), "0 m/s");
  assert.equal(formatTimes(340.4), "340 times");
  assert.equal(formatTimes(12345), "12,345 times");
  assert.equal(formatTimes(2e12), "10¹² times");
  const v = { growing: true, since: 1.2, reference: 1e-3, at: 3 };
  assert.equal(flagText({ growing: false }, false, 1), "");
  assert.equal(flagText(null, false, 1), "");
  assert.match(flagText(v, false, 0.34), /^The run looks unstable: its largest velocity grew 340 times from 1\.20 s, with the sources quiet\./);
  assert.equal(flagText(null, true, 1), "The wavefield blew up.");
  assert.match(flagText(v, true, 0.34), /^The wavefield blew up\. Its largest velocity grew 340 times/);
});
