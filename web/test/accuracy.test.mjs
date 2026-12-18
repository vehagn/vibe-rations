// How well the grid samples the waves (accuracy.js): the one rule and the words of the Plan
// tab's Accuracy card and the Settings tab's badge.

import { test } from "node:test";
import assert from "node:assert/strict";
import { CLOSE, WORDS, accuracy } from "../www/accuracy.js";

/// A plan's fields the rule reads, as the solver's memory::Preview gives them: the 2D
/// explosion's (1730 m/s at 30 Hz, order 8, optimised coefficients) with `points` per wavelength.
const plan = (points, more = {}) => ({
  points_per_wavelength: points,
  min_points_per_wavelength: 3.5,
  order: 8,
  coefficients: "optimised",
  slowest_wave: 1730.2,
  max_frequency: 30,
  ...more,
});

test("the level: under the minimum too coarse, within a tenth of it just enough, else enough", () => {
  assert.equal(CLOSE, 1.1);
  for (const [points, level] of [
    [2, "short"],
    [3.4999, "short"],
    [3.5, "close"],
    [3.84, "close"],
    [3.86, "ok"],
    [4.8, "ok"],
    [40, "ok"],
  ]) {
    const a = accuracy(plan(points));
    assert.equal(a.level, level, `${points} points`);
    assert.equal(a.word, WORDS[level]);
  }
  assert.deepEqual(WORDS, { ok: "enough", close: "just enough", short: "too coarse" });
});

test("it says the numbers in words, against what and why, not by colour alone", () => {
  assert.equal(
    accuracy(plan(4.83)).said,
    "4.8 points per shortest wavelength (1730\u00a0m/s at 30\u00a0Hz), more than the 3.5 that order 8 with optimised coefficients needs.",
  );
  assert.equal(
    accuracy(plan(3.6)).said,
    "3.6 points per shortest wavelength (1730\u00a0m/s at 30\u00a0Hz), within a tenth of the 3.5 that order 8 with optimised coefficients needs.",
  );
  const short = accuracy(plan(2.4, { order: 4, coefficients: "taylor", min_points_per_wavelength: 5, max_frequency: 37.5 }));
  assert.equal(short.needs, "order 4 with Taylor coefficients");
  assert.equal(
    short.said,
    "2.4 points per shortest wavelength (1730\u00a0m/s at 37.5\u00a0Hz), fewer than the 5.0 that order 4 with Taylor coefficients needs: " +
      "the waves will be dispersed. A finer spacing, a lower frequency or a higher order samples them.",
  );
  // A frequency to three figures, as the Plan tab's Waves row gives it.
  assert.match(accuracy(plan(5, { max_frequency: 2.5 * 1.2345 })).said, /at 3\.09\u00a0Hz/);
});

test("a number keeps its unit on its line", () => {
  // A line that wraps between "30" and "Hz" was seen at 412 px: the space before a unit is a
  // no-break space, as the form's "per\u00a0m" is.
  const { said } = accuracy(plan(4.8));
  assert.match(said, /1730\u00a0m\/s at 30\u00a0Hz/);
  assert.doesNotMatch(said, /\d (m\/s|Hz)/);
});

test("a grid under the minimum never reads as the minimum or more", () => {
  // 3.46 to one decimal is 3.5, the minimum it falls short of: two decimals, cut, not rounded.
  assert.deepEqual([accuracy(plan(3.46)).ppw, accuracy(plan(3.46)).level], ["3.46", "short"]);
  assert.equal(accuracy(plan(3.4999)).ppw, "3.49");
  assert.equal(accuracy(plan(3.44)).ppw, "3.4");
  // At or over it, one decimal as before, even where that rounds down to the minimum.
  assert.equal(accuracy(plan(3.5)).ppw, "3.5");
  assert.equal(accuracy(plan(3.54)).ppw, "3.5");
  assert.equal(accuracy(plan(4.83)).ppw, "4.8");
  assert.equal(accuracy(plan(4.83)).min, "3.5");
});
