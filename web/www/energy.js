// The run's energy over time, as a sparkline: the largest particle velocity anywhere on the
// grid after each chunk of steps (protocol.js's Frame `peak`, `View::peak`), against time, on
// a logarithmic scale; and whether it is growing as only an unstable run grows. Once every
// source is quiet (`info.sources_until`) the waves can only spread out, leave through the
// absorbing layers or bounce about: the largest velocity anywhere may rise as a wave runs into
// softer rock or onto the free surface (a few times), not by orders of magnitude. A blow-up
// grows exponentially from wherever it starts, and the solver only stops it once a value is no
// longer finite, often long after the picture has filled with noise.

/// Points kept at most: a sparkline is a hundred or so pixels across.
export const POINTS = 512;
/// The peak has grown this many times past the quietest it has been since the sources stopped.
export const GROWTH = 30;
/// Or this many times past the largest it was while they acted.
export const PAST_SOURCES = 10;
/// Peaks below this share of the largest so far are round-off and what the layers leave, too
/// small to count as the quietest the run has been.
export const FLOOR = 1e-6;

/// The peak velocity over a run: points {time, peak}, in time, thinned to every other once
/// there are POINTS (the first and newest always kept), so a run of any length fits.
export class Energy {
  constructor() {
    this.points = [];
    this.blewUp = false;
  }

  clear() {
    this.points = [];
    this.blewUp = false;
  }

  /// A frame's peak at `time`; one no later than the last point is a replaced run's, or the
  /// same moment again, and is left out, as is one past any number (a blow-up: `blewUp`).
  add(time, peak) {
    if (!Number.isFinite(time) || !Number.isFinite(peak) || peak < 0) return;
    const last = this.points.at(-1);
    if (last && time <= last.time) return;
    if (this.points.length >= POINTS) this.points = this.points.filter((_, i) => i % 2 === 0 || i === this.points.length - 1);
    this.points.push({ time, peak });
  }
}

/// Whether the peaks `points` ({time, peak}, in time) grow as an unstable run's do, the sources
/// quiet from `until` on: {growing: true, since, reference, at}, growing from the peak
/// `reference` at time `since` (the sources' end, or the quietest the run had been since)
/// until the point at `at` passed a limit, or {growing: false}. Without `until` (a server
/// that doesn't say) nothing is judged: a source's own rise would look like growth.
export function growth(points, until) {
  if (!Number.isFinite(until)) return { growing: false };
  let during = 0;
  let largest = 0;
  let quietest = null;
  for (const { time, peak } of points) {
    largest = Math.max(largest, peak);
    if (time <= until) {
      during = Math.max(during, peak);
      continue;
    }
    if (during > 0 && peak > PAST_SOURCES * during) return { growing: true, since: until, reference: during, at: time };
    if (quietest && peak > GROWTH * quietest.peak) return { growing: true, since: quietest.time, reference: quietest.peak, at: time };
    if (peak >= FLOOR * largest && (!quietest || peak < quietest.peak)) quietest = { time, peak };
  }
  return { growing: false };
}

/// A velocity for the page, in m/s: three figures, as a power of ten when very large or small.
export function formatPeak(v) {
  if (!(v > 0)) return "0 m/s";
  if (v >= 1e-3 && v < 1e5) return `${Number(v.toPrecision(3))} m/s`;
  const [mantissa, exponent] = v.toExponential(2).split("e");
  return `${mantissa} × 10${superscript(Number(exponent))} m/s`;
}

/// A growth's factor in words: "340 times", or "10¹² times" past a million.
export function formatTimes(factor) {
  if (!Number.isFinite(factor)) return "past any number";
  if (factor < 1e6) return `${Math.round(factor).toLocaleString("en")} times`;
  return `10${superscript(Math.floor(Math.log10(factor)))} times`;
}

function superscript(n) {
  return String(n).replace(/[-0-9]/g, (c) => "⁻⁰¹²³⁴⁵⁶⁷⁸⁹"["-0123456789".indexOf(c)]);
}

/// What the page says of a run whose peaks grow (`verdict`, from `growth`) or that `blewUp`, the
/// latest peak `now`: empty if neither. The factor is the latest peak's over the reference.
export function flagText(verdict, blewUp, now) {
  const grew = verdict?.growing
    ? ` Its largest velocity grew ${formatTimes(now / verdict.reference)} from ${verdict.since.toFixed(2)} s, with the sources quiet.`
    : "";
  if (blewUp) return `The wavefield blew up.${grew}`;
  if (!grew) return "";
  return `The run looks unstable:${grew.replace(" Its", " its")} A stable run's waves only spread and fade once the sources stop.`;
}

/// Draws `points` on `canvas` (sized to its box at the device's pixel ratio): log10 of the peak
/// against time from 0 to `duration`, from FLOOR of the largest peak while the sources acted
/// (or the first) up to the largest of all, so a blow-up's climb shows whole beside what came
/// before it; the sources' time shaded, the line in `ink` and, from where it started growing,
/// in `warn`; and a dot at `cursor` (a time: the picture shown), if any.
export function drawEnergy(canvas, points, { duration, until, ink, warn, shade, cursor = null, from = null }) {
  const dpr = window.devicePixelRatio || 1;
  const box = canvas.getBoundingClientRect();
  if (!box.width || !box.height) return;
  canvas.width = Math.round(box.width * dpr);
  canvas.height = Math.round(box.height * dpr);
  const ctx = canvas.getContext("2d");
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, box.width, box.height);
  const [w, h, pad] = [box.width, box.height, 2];
  const x = (t) => pad + (Math.min(Math.max(t, 0), duration) / (duration || 1)) * (w - 2 * pad);
  if (until > 0) {
    ctx.fillStyle = shade;
    ctx.fillRect(x(0), 0, x(until) - x(0), h);
  }
  const shown = points.filter((p) => p.peak > 0);
  if (!shown.length) return;
  const sources = shown.filter((p) => p.time <= until);
  const base = sources.length ? Math.max(...sources.map((p) => p.peak)) : shown[0].peak;
  const hi = Math.log10(Math.max(...shown.map((p) => p.peak)));
  const lo = Math.max(Math.log10(FLOOR * base), Math.min(...shown.map((p) => Math.log10(p.peak))));
  const span = Math.max(hi - lo, 1);
  const y = (peak) => h - pad - ((Math.max(Math.log10(peak), lo) - (hi - span)) / span) * (h - 2 * pad);
  const line = (list, colour) => {
    if (list.length < 2) return;
    ctx.beginPath();
    list.forEach((p, i) => (i ? ctx.lineTo(x(p.time), y(p.peak)) : ctx.moveTo(x(p.time), y(p.peak))));
    ctx.strokeStyle = colour;
    ctx.lineWidth = 1.5;
    ctx.lineJoin = "round";
    ctx.stroke();
  };
  const calm = from === null ? shown : shown.filter((p) => p.time <= from);
  line(calm, ink);
  if (from !== null) line([calm.at(-1), ...shown.filter((p) => p.time > from)].filter(Boolean), warn);
  if (cursor !== null) {
    const near = shown.reduce((best, p) => (best && Math.abs(best.time - cursor) <= Math.abs(p.time - cursor) ? best : p), null);
    if (near) {
      ctx.beginPath();
      ctx.arc(x(near.time), y(near.peak), 2.5, 0, 2 * Math.PI);
      ctx.fillStyle = from !== null && near.time > from ? warn : ink;
      ctx.fill();
    }
  }
}
