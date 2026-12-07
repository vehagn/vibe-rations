// The gather: the receivers' traces of one component side by side, time down, drawn on the
// page from the raw traces the solver sends (protocol.js's Traces), so how they are scaled and
// drawn is the page's alone and asks the solver for nothing. Display only: the traces
// downloaded are the solver's as they are.
//
// Columns go by offset from the first source, along the line the receivers lie on, when they
// lie evenly along one (the axis then reads offset); otherwise in the receivers' own order,
// numbered. Each sample is scaled one of three ways (`SCALES`) and drawn as colours, wiggles
// or wiggles with their positive lobes filled (`MODES`). Nothing here touches the page at
// import, so Node tests it (web/test/gather.test.mjs).

/// How the traces are scaled, with the gather's caption for each.
export const SCALES = {
  trace: "each trace scaled to its own peak",
  true: "true amplitude, one scale for all",
  agc: "automatic gain control (AGC)",
};

/// How they are drawn.
export const MODES = ["image", "wiggle", "area"];

/// Under automatic gain control a sample this many times the RMS around it is full colour.
export const AGC_FULL = 3;

/// The share of the record each side of a sample that its AGC window spans: a tenth of the
/// record all told, at least two samples each side.
const AGC_SHARE = 0.05;

/// A trace whose peak is below this share of the largest is scaled as if it were this large,
/// so that one that has recorded nothing yet (or nearly) shows no amplified round-off; as
/// image.rs's gather did.
const FLOOR = 1e-3;

/// Under AGC, an RMS below this share of the largest trace's is taken as this large: the
/// stencil's precursors and round-off before the first arrival, a thousandth of the waves
/// and less, stay faint rather than drawn at full colour.
const AGC_FLOOR = 1e-2;

/// Where the receivers are along their line, from `source` [x, y, z]: `order` (receiver
/// indices from the column on the left) and, if they lie evenly along one horizontal line,
/// `offsets` (each receiver's signed horizontal distance from the source along it, in metres,
/// positive towards +x, or +y for a line along y),
/// `first` and `step` (the leftmost column's offset and the spacing). Otherwise `offsets` is
/// null and `order` the receivers' own.
export function layout(positions, source) {
  const n = positions.length;
  const own = { order: [...Array(n).keys()], offsets: null, first: null, step: null };
  if (n < 2 || !source) return own;
  const [a, b] = [positions[0], positions[n - 1]];
  const length = Math.hypot(b[0] - a[0], b[1] - a[1]);
  if (!(length > 0)) return own;
  // Towards +x (or +y, for a line along y), as the section's axes run, whichever end the
  // receivers are listed from.
  const sense = b[0] - a[0] < 0 || (b[0] === a[0] && b[1] < a[1]) ? -1 : 1;
  const dir = [(sense * (b[0] - a[0])) / length, (sense * (b[1] - a[1])) / length];
  const tolerance = 0.01 * (length / (n - 1));
  // On the line: horizontally (a line of receivers may follow the surface's depth).
  const across = (p) => Math.abs(-(p[0] - a[0]) * dir[1] + (p[1] - a[1]) * dir[0]);
  if (positions.some((p) => across(p) > tolerance)) return own;
  const offsets = positions.map((p) => (p[0] - source[0]) * dir[0] + (p[1] - source[1]) * dir[1]);
  const order = [...own.order].sort((i, j) => offsets[i] - offsets[j]);
  const first = offsets[order[0]];
  const step = (offsets[order[n - 1]] - first) / (n - 1);
  const even = step > 0 && order.every((r, k) => Math.abs(offsets[r] - (first + k * step)) <= tolerance);
  return even ? { order, offsets, first, step } : own;
}

/// The traces' samples scaled for drawing, `how` (a key of SCALES), times `gain`: 1 is full
/// colour, or a trace spacing of excursion; samples not recorded yet are 0. `clip` is the
/// value (in the traces' own unit) drawn at full colour under true amplitude, else null.
export function scale({ receivers, samples, recorded, values }, how, gain = 1) {
  const out = new Float32Array(receivers * samples);
  recorded = Math.min(recorded, samples);
  const peak = (r) => {
    let m = 0;
    for (let i = r * samples; i < r * samples + recorded; i++) m = Math.max(m, Math.abs(values[i]));
    return m;
  };
  const peaks = Array.from({ length: receivers }, (_, r) => peak(r));
  const largest = Math.max(0, ...peaks);
  if (!(largest > 0)) return { values: out, clip: how === "true" ? 0 : null };
  if (how === "agc") {
    const half = Math.max(2, Math.round(AGC_SHARE * samples));
    const rms = Array.from({ length: receivers }, (_, r) => Math.sqrt(meanSquare(values, r * samples, recorded)));
    const floor = AGC_FLOOR * Math.max(...rms);
    const squares = new Float64Array(recorded + 1);
    for (let r = 0; r < receivers; r++) {
      const at = r * samples;
      for (let m = 0; m < recorded; m++) squares[m + 1] = squares[m] + values[at + m] ** 2;
      for (let m = 0; m < recorded; m++) {
        const [lo, hi] = [Math.max(0, m - half), Math.min(recorded, m + half + 1)];
        const local = Math.sqrt(Math.max(0, squares[hi] - squares[lo]) / (hi - lo));
        out[at + m] = (values[at + m] * gain) / (AGC_FULL * Math.max(local, floor));
      }
    }
    return { values: out, clip: null };
  }
  for (let r = 0; r < receivers; r++) {
    const by = how === "true" ? largest : Math.max(peaks[r], FLOOR * largest);
    for (let m = 0; m < recorded; m++) out[r * samples + m] = (values[r * samples + m] * gain) / by;
  }
  return { values: out, clip: how === "true" ? largest / gain : null };
}

/// The mean square of `n` values from `at`.
function meanSquare(values, at, n) {
  let sum = 0;
  for (let i = at; i < at + n; i++) sum += values[i] ** 2;
  return n > 0 ? sum / n : 0;
}

/// The gather as colours, a column per receiver in `order` and `rows` rows of time, each row
/// the sample it starts in (image.rs's gather did the same): RGBA bytes. `scaled` holds the
/// scaled samples (scale()); `lut` is the colour map's 256 colours from -1 to +1 as RGBA bytes
/// and `unrecorded` the colour [r, g, b] of samples not recorded yet.
export function colours({ samples, recorded }, scaled, order, rows, lut, unrecorded) {
  const n = order.length;
  const rgba = new Uint8ClampedArray(n * rows * 4);
  for (let y = 0; y < rows; y++) {
    const m = Math.floor((y * samples) / rows);
    for (let k = 0; k < n; k++) {
      const o = (y * n + k) * 4;
      if (m < recorded) {
        const c = scaled[order[k] * samples + m];
        const i = Math.round(((Number.isNaN(c) ? 0 : Math.min(1, Math.max(-1, c))) + 1) * 127.5) * 4;
        rgba[o] = lut[i];
        rgba[o + 1] = lut[i + 1];
        rgba[o + 2] = lut[i + 2];
      } else {
        [rgba[o], rgba[o + 1], rgba[o + 2]] = unrecorded;
      }
      rgba[o + 3] = 255;
    }
  }
  return rgba;
}

/// The wiggles of the scaled traces, on a 2D context `width` × `height` (device pixels) that
/// the picture fills: a column per receiver in `order`, each sample at its own time from the
/// top (sample m at m / samples of the height, as the gather's time axis has it), a sample of 1
/// a column's width from its middle; with `fill`, the lobes on the positive side filled. Past
/// a sample per pixel row each row draws the least and largest of its samples.
export function wiggles(ctx, [width, height], { samples, recorded }, scaled, order, { ink, background, fill }) {
  ctx.fillStyle = background;
  ctx.fillRect(0, 0, width, height);
  const n = order.length;
  const column = width / n;
  const y = (m) => (m / samples) * height;
  ctx.lineWidth = Math.max(1, Math.min(1.5, column / 6));
  ctx.strokeStyle = ink;
  ctx.fillStyle = ink;
  for (let k = 0; k < n; k++) {
    const at = order[k] * samples;
    const x0 = (k + 0.5) * column;
    const x = (c) => x0 + (Number.isNaN(c) ? 0 : c) * column;
    const points = trace(scaled, at, recorded, y, height);
    if (points.length < 2) continue;
    if (fill) {
      ctx.beginPath();
      ctx.moveTo(x0, points[0][0]);
      for (const [py, c] of points) ctx.lineTo(x(Math.max(0, c)), py);
      ctx.lineTo(x0, points.at(-1)[0]);
      ctx.closePath();
      ctx.fill();
    }
    ctx.beginPath();
    points.forEach(([py, c], i) => ctx[i ? "lineTo" : "moveTo"](x(c), py));
    ctx.stroke();
  }
}

/// One trace against time, left to right, on a 2D context `width` × `height` (device
/// pixels) that the picture fills: sample m at m / samples of the width, from -`range` at the
/// bottom to +`range` at the top, the zero line under it, and a dashed line at sample `cursor`
/// if there is one (the replay's moment).
export function traceLine(ctx, [width, height], { samples, recorded, values }, range, cursor, { ink, line, background }) {
  ctx.fillStyle = background;
  ctx.fillRect(0, 0, width, height);
  const dpr = globalThis.devicePixelRatio || 1;
  ctx.strokeStyle = line;
  ctx.lineWidth = dpr;
  ctx.beginPath();
  ctx.moveTo(0, height / 2);
  ctx.lineTo(width, height / 2);
  ctx.stroke();
  const x = (m) => (m / samples) * width;
  const y = (v) => height / 2 - (v / range) * (height / 2);
  const points = trace(values, 0, Math.min(recorded, samples), x, width);
  ctx.strokeStyle = ink;
  ctx.lineWidth = 1.5 * dpr;
  ctx.beginPath();
  points.forEach(([px, v], i) => ctx[i ? "lineTo" : "moveTo"](px, y(v)));
  ctx.stroke();
  if (cursor !== null && cursor !== undefined) {
    ctx.setLineDash([6 * dpr, 4 * dpr]);
    ctx.strokeStyle = line;
    ctx.beginPath();
    ctx.moveTo(x(cursor), 0);
    ctx.lineTo(x(cursor), height);
    ctx.stroke();
    ctx.setLineDash([]);
  }
}

/// A trace's recorded samples (`recorded` from `from` in `values`) as [position, value] points
/// along an axis `length` pixels long, `at(m)` the position of sample m: every sample, or,
/// past one a pixel, each pixel's least and largest in the order they come.
function trace(values, from, recorded, at, length) {
  const points = [];
  if (recorded <= length) {
    for (let m = 0; m < recorded; m++) points.push([at(m), values[from + m]]);
    return points;
  }
  let pixel = -1;
  let low;
  let high;
  const flush = () => {
    if (pixel >= 0) points.push(...(low[0] <= high[0] ? [low, high] : [high, low]));
  };
  for (let m = 0; m < recorded; m++) {
    const point = [at(m), values[from + m]];
    const p = Math.floor(point[0]);
    if (p !== pixel) {
      flush();
      pixel = p;
      low = high = point;
    } else {
      if (point[1] < low[1]) low = point;
      if (point[1] > high[1]) high = point;
    }
  }
  flush();
  return points;
}
