// Drawing pictures with axes, and line charts, on canvases.

// Room around a plot for the tick labels: the y label sits left of them, and the last x label
// reaches past the edge. The left is the most `fitHeight` allows for; `plot` takes what its y
// labels need (`leftFor`).
export const MARGIN = { left: 74, right: 30, top: 10, bottom: 42 };
// On a canvas as narrow as a phone's, less: the picture is what the screen is for.
const NARROW = 520;
export const NARROW_MARGIN = { left: 56, right: 22, top: 10, bottom: 40 };
// The least room left of a plot: a paused run's play button (38 px, 6 px in, style.css's
// `.play-overlay[data-paused]`) sits there, off the picture.
const LEAST_LEFT = 48;

/// The room around a plot `width` pixels wide.
export const marginFor = (width) => (width < NARROW ? NARROW_MARGIN : MARGIN);

/// Makes a canvas as tall as an image of this aspect needs at its width, within limits, so
/// there's no empty band under a wide section. Beside the sidebar (a laptop's screen, wider
/// than 860 px) at most 52% of the window's height, so that the gather under it starts on the
/// first screen (at 1440 × 900 its first third of a second, where the 2D explosion's hyperbola
/// is); 65% when the pictures have the width to themselves.
export function fitHeight(canvas, aspect) {
  const width = canvas.getBoundingClientRect().width;
  const m = marginFor(width);
  const fit = (width - m.left - m.right) / aspect + m.top + m.bottom;
  const max = Math.min(window.innerHeight * (window.innerWidth > 860 ? 0.52 : 0.65), 680);
  canvas.style.height = `${Math.round(Math.max(180, Math.min(max, fit)))}px`;
}

/// Pixels per CSS pixel the canvases are drawn at: the screen's, or an export's while it draws
/// (`atRatio`).
let ratio = null;
export const pixelRatio = () => ratio ?? (window.devicePixelRatio || 1);

/// Runs `draw` with every canvas drawn at `r` pixels per CSS pixel (a picture exported at more
/// than the screen's), then as before.
export function atRatio(r, draw) {
  const was = ratio;
  ratio = r;
  try {
    return draw();
  } finally {
    ratio = was;
  }
}

export function clearCanvas(canvas) {
  const ctx = canvas.getContext("2d");
  ctx.clearRect(0, 0, canvas.width, canvas.height);
}

/// A canvas sized to its box at the screen's resolution, with its context and style.
export function prepare(canvas) {
  const dpr = pixelRatio();
  const box = canvas.getBoundingClientRect();
  if (box.width === 0) return null;
  canvas.width = Math.round(box.width * dpr);
  canvas.height = Math.round(box.height * dpr);
  const ctx = canvas.getContext("2d");
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, box.width, box.height);
  const style = getComputedStyle(document.documentElement);
  return { ctx, box, style, ink: style.getPropertyValue("--muted").trim() };
}

/// Draws `image` into `canvas` with axes. `x` and `y` are [first, last, label, format?, from?]:
/// ticks run from `from` (default `first`; a round number just before it, labelled at the
/// edge) to `last`. With `aspect` (width / height) the image keeps its proportions. A
/// `cursor`, a value along y, is marked by a dashed line across the image (a gather's time).
/// `image` may be a function of the picture's size in device pixels, [width, height], giving
/// {image, smooth}: drawn for the screen at its own resolution (field-view.js). Returns where
/// the picture went, {left, top, width, height} in CSS pixels, or null if the canvas has no
/// size. With `up`, y grows upwards (a trace's values) rather than down (depth, time).
/// `count` {x, y} asks for about so many ticks along an axis rather than one per 85 pixels
/// along x and 45 along y (a narrow gather's offsets, a short trace's values). `overlay(ctx,
/// box)` draws over the picture, under the marks, `box` being where the picture went.
export function plot(canvas, image, { x, y, aspect, smooth, markers = [], cursor, up = false, count = {}, overlay }) {
  const p = prepare(canvas);
  if (!p) return null;
  const { ctx, box, style, ink } = p;
  const narrow = marginFor(box.width) !== MARGIN;
  const size = narrow ? 11 : 12;
  ctx.font = `${size}px ${style.getPropertyValue("--font").trim()}`;
  const fx = x[3] ?? String;
  const fy = y[3] ?? String;
  const yTicks = (h) => ticks(y[4] ?? y[0], y[1], count.y ?? Math.max(2, Math.floor(h / 45)));
  // As much room on the left as the y axis's labels and its title take (7 px to the labels,
  // 8 between them and the title), and no more: "250" needs 51 px where "-0.0012" needs 76.
  const leftFor = (h) => {
    const widest = Math.max(0, ...yTicks(h).map((t) => ctx.measureText(fy(t)).width));
    return Math.max(LEAST_LEFT, Math.ceil(7 + widest + 8 + size + 4));
  };
  const margin = { ...marginFor(box.width) };
  const fit = () => {
    let w = box.width - margin.left - margin.right;
    let h = box.height - margin.top - margin.bottom;
    if (aspect) {
      if (w / h > aspect) w = h * aspect;
      else h = w / aspect;
    }
    return [w, h];
  };
  margin.left = leftFor(box.height - margin.top - margin.bottom);
  let [w, h] = fit();
  // Kept in proportion, the picture may be shorter, with ticks of another step.
  const again = leftFor(h);
  if (again > margin.left) {
    margin.left = again;
    [w, h] = fit();
  }
  const left = margin.left + (box.width - margin.left - margin.right - w) / 2;
  const top = margin.top;
  if (typeof image === "function") {
    const dpr = pixelRatio();
    ({ image, smooth } = image([Math.max(1, Math.round(w * dpr)), Math.max(1, Math.round(h * dpr))]));
  }
  ctx.imageSmoothingEnabled = smooth;
  ctx.imageSmoothingQuality = "high";
  ctx.drawImage(image, left, top, w, h);

  ctx.strokeStyle = style.getPropertyValue("--line").trim();
  ctx.lineWidth = 1;
  ctx.strokeRect(left + 0.5, top + 0.5, w - 1, h - 1);
  ctx.fillStyle = ink;

  // A tick before the first value sits at the edge.
  const px = (v) => left + ((Math.max(v, x[0]) - x[0]) / (x[1] - x[0] || 1)) * w;
  const down = (v) => ((Math.max(v, y[0]) - y[0]) / (y[1] - y[0] || 1)) * h;
  const py = (v) => (up ? top + h - down(v) : top + down(v));
  ctx.textAlign = "center";
  ctx.textBaseline = "top";
  // The x axis's labels, kept so the y axis's keep clear of them where the two start.
  const taken = [];
  // A format that gives "" leaves the tick out.
  for (const t of ticks(x[4] ?? x[0], x[1], count.x ?? Math.max(2, Math.floor(w / 85)))) {
    const label = fx(t);
    if (label === "") continue;
    ctx.fillRect(px(t), top + h, 1, 4);
    ctx.fillText(label, px(t), top + h + 6);
    const half = ctx.measureText(label).width / 2;
    taken.push({ left: px(t) - half, right: px(t) + half, top: top + h + 6, bottom: top + h + 6 + size });
  }
  ctx.fillText(x[2], left + w / 2, top + h + (narrow ? 22 : 24));
  ctx.textAlign = "right";
  ctx.textBaseline = "middle";
  let widest = 0;
  for (const t of yTicks(h)) {
    const label = fy(t);
    if (label === "") continue;
    ctx.fillRect(left - 4, py(t), 4, 1);
    const width = ctx.measureText(label).width;
    const box = { left: left - 7 - width, right: left - 7, top: py(t) - size / 2, bottom: py(t) + size / 2 };
    if (taken.some((b) => overlap(b, box, 2))) continue; // the tick stays, unlabelled
    ctx.fillText(label, left - 7, py(t));
    widest = Math.max(widest, width);
  }
  // Its title just left of its widest label, wherever the picture sits in the canvas.
  ctx.save();
  ctx.translate(Math.max(size / 2 + 2, left - 7 - widest - 8 - size / 2), top + h / 2);
  ctx.rotate(-Math.PI / 2);
  ctx.textAlign = "center";
  ctx.fillText(y[2], 0, 0);
  ctx.restore();

  if (cursor !== undefined && cursor >= y[0] && cursor <= y[1]) {
    const at = Math.round(py(cursor)) + 0.5;
    ctx.save();
    ctx.strokeStyle = style.getPropertyValue("--ink").trim();
    ctx.lineWidth = 1.5;
    ctx.setLineDash([6, 4]);
    ctx.beginPath();
    ctx.moveTo(left, at);
    ctx.lineTo(left + w, at);
    ctx.stroke();
    ctx.restore();
  }

  overlay?.(ctx, { left, top, width: w, height: h });
  drawMarks(
    ctx,
    markers.map((m) => ({ ...m, x: px(m.x), y: py(m.y) })),
    style,
  );
  return { left, top, width: w, height: h };
}

/// Draws the marks of sources and receivers, {kind, x, y, faint?} in the canvas's CSS pixels
/// (`faint`: behind something, in a 3D view). Receivers closer than a mark's width merge into a
/// band (71 across a phone's 186 px): every so many is drawn instead, the line's ends always.
/// Sources go on top.
export function drawMarks(ctx, placed, style) {
  const receivers = spaced(
    placed.filter((m) => m.kind === "receiver"),
    MARK_GAP,
  );
  const panel = style.getPropertyValue("--panel").trim();
  for (const m of [...receivers, ...placed.filter((m) => m.kind !== "receiver")]) {
    ctx.save();
    ctx.translate(m.x, m.y);
    if (m.faint) ctx.globalAlpha = 0.35;
    const path = new Path2D(MARKER[m.kind].path);
    ctx.fillStyle = MARKER[m.kind].fill;
    ctx.fill(path);
    ctx.strokeStyle = MARKER[m.kind].stroke ?? panel;
    ctx.lineWidth = 1;
    ctx.stroke(path);
    ctx.restore();
  }
}

/// Whether two boxes {left, right, top, bottom} come within `gap` of each other.
const overlap = (a, b, gap = 0) => a.left < b.right + gap && b.left < a.right + gap && a.top < b.bottom + gap && b.top < a.bottom + gap;

/// An axis of lengths from 0 to `extent` metres, for plot(): its ticks bare numbers in one
/// unit, kilometres from 2 km on, with the unit in its title ("x (km)", "depth (m)"), rather
/// than "1000 m" beside "2 km" on one axis.
export function lengthAxis(extent, name) {
  const km = Math.abs(extent) >= 2000;
  return [0, extent, `${name} (${km ? "km" : "m"})`, km ? (m) => `${+(m / 1000).toFixed(2)}` : (m) => `${+m.toFixed(1)}`];
}

/// The marks of sources and receivers, as SVG paths around the point marked, for the
/// pictures and their key alike, with their outlines (null: the panel's colour). The source's
/// yellow is 1.8:1 on a white picture, too faint alone (WCAG 1.4.11 asks 3:1 of a mark): its
/// dark rim is 8:1 there and sets it off from any colour. Receivers are outlined in the
/// panel's colour, which parts neighbours without the white edges that drew a white zigzag on
/// a dark page. `box` is the view box the key draws each in: around the mark itself, so that
/// the receivers' small triangle (above the point it marks) is as large as the star there and
/// sits on its word's line.
export const MARKER = {
  source: { path: star(9, 4), fill: "#f5b400", stroke: "rgb(0 0 0 / 0.7)", box: "-10 -10 20 20" },
  receiver: { path: "M-4 -5H4L0 2Z", fill: "#1f8a4c", stroke: null, box: "-5.5 -7 11 11" },
};

/// The least distance between the receivers drawn, in CSS pixels: a mark's width and a gap.
export const MARK_GAP = 10;

/// Of points {x, y} in a line's order, some at least `gap` apart, the first and last among
/// them: along a line, evenly by index (every k-th, k from the typical spacing, spread so the
/// last gap is like the others); otherwise (a grid, say) each that is that far from every one
/// kept so far, in order. Points far enough apart all stay.
export function spaced(points, gap) {
  const n = points.length;
  if (n < 3) return points;
  const steps = points.slice(1).map((p, i) => Math.hypot(p.x - points[i].x, p.y - points[i].y)).sort((a, b) => a - b);
  const k = Math.ceil(gap / Math.max(steps[Math.floor(steps.length / 2)], 1e-9));
  if (k <= 1 && steps[0] >= gap) return points;
  const m = Math.max(2, Math.floor((n - 1) / k) + 1);
  const even = Array.from({ length: m }, (_, j) => points[Math.round((j * (n - 1)) / (m - 1))]);
  const cells = new Cells(gap);
  if (even.every((p) => cells.keep(p))) return even;
  // Not a line: the first and last, then each in turn that has room.
  const kept = new Cells(gap);
  kept.keep(points[0]);
  kept.keep(points[n - 1]);
  return [points[0], ...points.slice(1, -1).filter((p) => kept.keep(p)), points[n - 1]];
}

/// Points kept in cells `size` wide, so that those near a point are found without looking at
/// them all.
class Cells {
  constructor(size) {
    this.size = size;
    this.cells = new Map();
  }

  /// Keeps `p` unless one kept is nearer than `size`; whether it did.
  keep(p) {
    const [i, j] = [Math.floor(p.x / this.size), Math.floor(p.y / this.size)];
    for (let di = -1; di <= 1; di++) {
      for (let dj = -1; dj <= 1; dj++) {
        for (const q of this.cells.get(`${i + di} ${j + dj}`) ?? []) if (Math.hypot(p.x - q.x, p.y - q.y) < this.size) return false;
      }
    }
    const key = `${i} ${j}`;
    this.cells.set(key, [...(this.cells.get(key) ?? []), p]);
    return true;
  }
}

/// A CSS gradient through a map's colours (lut(): RGBA, from -1 to +1), at `stops` of them.
export function gradient(rgba, stops = 17) {
  const n = rgba.length / 4;
  const colours = Array.from({ length: stops }, (_, i) => {
    const k = Math.round((i * (n - 1)) / (stops - 1)) * 4;
    return `rgb(${rgba[k]} ${rgba[k + 1]} ${rgba[k + 2]}) ${((100 * i) / (stops - 1)).toFixed(2)}%`;
  });
  return `linear-gradient(to right, ${colours.join(", ")})`;
}

/// Paints a colour bar from a map's colours (lut(): RGBA, from -1 to +1) into a canvas a
/// colour wide and a pixel high, which CSS stretches.
export function colourBar(canvas, rgba) {
  const n = rgba.length / 4;
  canvas.width = n;
  canvas.height = 1;
  canvas.getContext("2d").putImageData(new ImageData(new Uint8ClampedArray(rgba), n, 1), 0, 0);
}

/// A line of `values` against their index from 0, on a logarithmic axis of share of the first
/// value, with a dot per value: an inversion's misfit per iteration.
export function misfitChart(canvas, values) {
  const p = prepare(canvas);
  if (!p) return;
  const { ctx, box, style, ink } = p;
  const margin = { left: 74, right: 30, top: 14, bottom: 36 };
  const w = box.width - margin.left - margin.right;
  const h = box.height - margin.top - margin.bottom;
  const shares = values.map((v) => v / values[0]);
  const low = Math.min(...shares.filter((s) => s > 0), 1);
  const decades = Math.max(1, Math.ceil(-Math.log10(low) + 1e-9));
  const last = Math.max(1, values.length - 1);
  const px = (i) => margin.left + (i / last) * w;
  const py = (s) => margin.top + (-Math.log10(Math.max(s, 10 ** -decades)) / decades) * h;
  ctx.strokeStyle = style.getPropertyValue("--line").trim();
  ctx.strokeRect(margin.left + 0.5, margin.top + 0.5, w - 1, h - 1);
  ctx.fillStyle = ink;
  ctx.font = `12px ${style.getPropertyValue("--font").trim()}`;
  ctx.textAlign = "right";
  ctx.textBaseline = "middle";
  let widest = 0;
  for (let d = 0; d <= decades; d++) {
    const s = 10 ** -d;
    const label = d === 0 ? "100%" : d <= 3 ? `${+(100 * s).toPrecision(1)}%` : `1e${2 - d}%`;
    ctx.fillRect(margin.left - 4, py(s), 4, 1);
    ctx.fillText(label, margin.left - 7, py(s));
    widest = Math.max(widest, ctx.measureText(label).width);
  }
  ctx.textAlign = "center";
  ctx.textBaseline = "top";
  for (let i = 0; i < values.length; i++) {
    if (values.length > 12 && i % Math.ceil(values.length / 12)) continue;
    ctx.fillRect(px(i), margin.top + h, 1, 4);
    ctx.fillText(String(i), px(i), margin.top + h + 6);
  }
  ctx.fillText("iteration", margin.left + w / 2, margin.top + h + 20);
  ctx.save();
  ctx.translate(Math.max(8, margin.left - 7 - widest - 14), margin.top + h / 2);
  ctx.rotate(-Math.PI / 2);
  ctx.textBaseline = "middle";
  ctx.fillText("misfit", 0, 0);
  ctx.restore();
  const accent = style.getPropertyValue("--accent").trim();
  ctx.strokeStyle = accent;
  ctx.fillStyle = accent;
  ctx.lineWidth = 2;
  ctx.beginPath();
  shares.forEach((s, i) => ctx[i ? "lineTo" : "moveTo"](px(i), py(s)));
  ctx.stroke();
  for (const [i, s] of shares.entries()) {
    ctx.beginPath();
    ctx.arc(px(i), py(s), 3.5, 0, 2 * Math.PI);
    ctx.fill();
  }
}

/// A five-pointed star's SVG path around the origin.
function star(outer, inner) {
  const points = Array.from({ length: 10 }, (_, i) => {
    const r = i % 2 ? inner : outer;
    const a = (Math.PI / 5) * i - Math.PI / 2;
    return `${(r * Math.cos(a)).toFixed(2)} ${(r * Math.sin(a)).toFixed(2)}`;
  });
  return `M${points.join("L")}Z`;
}

/// The axes of a gather picture for a run's `info`: a column per receiver, numbered from 1 at
/// its middle, and a row per sample from the first sample's time, each held until the next.
/// The first sample comes half a step after 0, which is labelled at the top edge.
export function gatherAxes({ receivers, first_sample_time: t0, sample_interval: dt, samples }) {
  return {
    x: [0.5, receivers + 0.5, "receiver", (v) => (Number.isInteger(v) ? String(v) : "")],
    y: [t0, t0 + samples * dt, "time (s)", (v) => `${+v.toFixed(3)}`, t0 > 0 && t0 <= dt ? 0 : t0],
  };
}

/// Width over height for a picture of extents `h` by `v`, kept between 1/20 and 20: a 2D
/// grid's plane across y has no extent there, and shows as a strip.
export function aspectOf(h, v) {
  const ratio = h / v;
  return Number.isNaN(ratio) ? 1 : Math.min(20, Math.max(1 / 20, ratio));
}

/// About `count` round numbers between `lo` and `hi`, two at least where they differ.
export function ticks(lo, hi, count) {
  const span = hi - lo;
  if (!(span > 0)) return [lo];
  const raw = span / Math.min(count, 8);
  const mag = 10 ** Math.floor(Math.log10(raw));
  const steps = [0.5, 1, 2, 5, 10].map((m) => m * mag);
  const along = (step) => {
    const out = [];
    for (let t = Math.ceil(lo / step) * step; t <= hi + step * 1e-9; t += step) out.push(+t.toPrecision(12));
    return out;
  };
  let i = steps.findIndex((s) => s >= raw);
  let out = along(steps[i]);
  // A step about as long as the span can leave one tick, which says nothing of the scale (a
  // narrow gather's offsets, -420 to 420 m, had 0 alone): the next shorter step.
  while (out.length < 2 && i > 0) out = along(steps[--i]);
  return out;
}
