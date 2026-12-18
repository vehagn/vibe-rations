// How well the grid samples the waves, from a plan (config.js's `plan`, the solver's
// memory::Preview): the one rule, and the words, of the Plan tab's Accuracy card and the
// Settings tab's badge. Pure, so Node tests it.

/// Within this factor of the fewest points per wavelength the order wants, just enough: a
/// little coarser and the waves come out dispersed.
export const CLOSE = 1.1;

/// The level's word, as the badges say it.
export const WORDS = { ok: "enough", close: "just enough", short: "too coarse" };

/// How each level's sentence sets the grid against the minimum.
const AGAINST = { ok: "more than", close: "within a tenth of", short: "fewer than" };

/// `{level, word, ppw, min, needs, said}` of a plan: `level` "ok", "close" or "short", against
/// `points_per_wavelength`'s minimum for the order and coefficients (`needs` says which);
/// `ppw` and `min` as written (one decimal, two where one would read as the minimum or more
/// while it is less); `said` the whole of it in a sentence, with the wave that is shortest,
/// and what to change when the grid is too coarse.
export function accuracy(plan) {
  const value = plan.points_per_wavelength;
  const least = plan.min_points_per_wavelength;
  // Under the minimum the waves are dispersed; within a tenth of it, just enough.
  const level = value < least ? "short" : value < CLOSE * least ? "close" : "ok";
  const ppw = written(value, least);
  const min = least.toFixed(1);
  const needs = `order ${plan.order} with ${plan.coefficients === "optimised" ? "optimised" : "Taylor"} coefficients`;
  // A no-break space before each unit, so a line never ends between a number and its unit.
  const wave = `${Math.round(plan.slowest_wave)}\u00a0m/s at ${+plan.max_frequency.toPrecision(3)}\u00a0Hz`;
  const said =
    `${ppw} points per shortest wavelength (${wave}), ${AGAINST[level]} the ${min} that ${needs} needs` +
    (level === "short" ? ": the waves will be dispersed. A finer spacing, a lower frequency or a higher order samples them." : ".");
  return { level, word: WORDS[level], ppw, min, needs, said };
}

/// Points per wavelength to one decimal, unless rounding would make a value under the
/// minimum read as the minimum (3.46 against 3.5): then cut, not rounded, to two.
function written(value, least) {
  const one = value.toFixed(1);
  return value < least && Number(one) >= least ? (Math.floor(value * 100) / 100).toFixed(2) : one;
}
