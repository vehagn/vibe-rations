// The model under a run's sections, for the picture's Model and Both views: the model itself
// in viridis (an inversion's pictures' sequential scale, `lut("model")`), and its interfaces
// outlined where the material jumps between neighbouring nodes. Everything here is worked out
// from the underlays the solver sends (protocol.js's Underlay: vp, vs and ρ on a section's
// nodes), so the outlines are where the grid has the interfaces, steps and all, not where the
// configuration says they are.

/// The parameters the model view shows, their units and what they are in words.
export const PARAMETERS = {
  vp: { label: "vp", unit: "m/s", words: "P-wave speed" },
  vs: { label: "vs", unit: "m/s", words: "S-wave speed" },
  rho: { label: "ρ", unit: "kg/m³", words: "density" },
};

/// A jump between neighbouring nodes is an interface from this share of its parameter's
/// range over the whole model. A smooth model (a start smoothed over hundreds of metres, a
/// gradient with depth) changes by much less a node; a band-limited interface's largest jump
/// is about 0.6–0.9 of the step (`model::layer_profile`'s sinc), its side lobes a fifth of
/// that and less, and only the largest is a local maximum (below), so one line is drawn per
/// interface.
export const JUMP = 0.02;

/// The colour range of `parameter` (vp, vs or rho) over the whole model, from the run's info
/// ({vp_range, vs_range, rho_range}), as an inversion's picture of a model takes it: a
/// homogeneous model's is a band around its value, so it draws in the scale's middle.
export function rangeOf(info, parameter) {
  let [lo, hi] = info[`${parameter}_range`] ?? [0, 0];
  if (!(hi > lo)) [lo, hi] = [0.95 * lo, 1.05 * Math.max(hi, 1e-3)];
  return [lo, hi];
}

/// The model's `parameter` under `underlay` as a picture for field-view.js's renderers: the
/// values with their range's middle as `centre` and half its width as `clip`, on a linear
/// scale in the model's colours, so that the shader's lookup goes from the least value
/// (entry 0) to the largest (entry 255). Null if the underlay hasn't got it (an older server
/// sends vp alone).
export function modelPicture(underlay, parameter, range) {
  const values = underlay?.[parameter];
  if (!values) return null;
  const [lo, hi] = range;
  return { values, width: underlay.width, height: underlay.height, centre: (lo + hi) / 2, clip: (hi - lo) / 2, map: "model", scale: "linear" };
}

/// How far apart nodes `a` and `b` of `underlay` are, as the largest of each parameter's
/// difference over its range (`spans`).
const jumpOf = (models, spans, a, b) => {
  let d = 0;
  for (let p = 0; p < models.length; p++) d = Math.max(d, Math.abs(models[p][a] - models[p][b]) / spans[p]);
  return d;
};

const outlines = new WeakMap();

/// The interfaces in `underlay`, as segments [x0, y0, x1, y1] in node coordinates (column,
/// row: 0 to width − 1 and height − 1) along the cell boundaries halfway between nodes:
/// between two nodes whose jump (the largest of vp's, vs's and ρ's over their ranges in the
/// run's `info`) is at least JUMP and larger than the jumps next to it along the same row or
/// column (the first of two equal ones), merged where they continue one another. Kept per
/// underlay.
export function interfaces(underlay, info) {
  if (outlines.has(underlay)) return outlines.get(underlay);
  const { width: w, height: h } = underlay;
  const models = [];
  const spans = [];
  for (const p of Object.keys(PARAMETERS)) {
    const [lo, hi] = info[`${p}_range`] ?? [0, 0];
    if (underlay[p] && hi > lo) {
      models.push(underlay[p]);
      spans.push(hi - lo);
    }
  }
  const segments = [];
  if (models.length) {
    // Along each row, between columns c and c + 1 (lines down the picture); then along each
    // column, between rows (lines across). `at(i, k)` is the node k along line i.
    const sweep = (lines, length, at, segment) => {
      // Which lines have an edge after node k, as runs of lines: kept open while they last.
      const open = new Map();
      const close = (k, from, to) => segments.push(segment(k, from, to));
      for (let i = 0; i < lines; i++) {
        const jumps = new Float64Array(Math.max(0, length - 1));
        for (let k = 0; k + 1 < length; k++) jumps[k] = jumpOf(models, spans, at(i, k), at(i, k + 1));
        for (let k = 0; k + 1 < length; k++) {
          const d = jumps[k];
          const edge = d >= JUMP && (k === 0 || d > jumps[k - 1]) && (k + 2 >= length || d >= jumps[k + 1]);
          const from = open.get(k);
          if (edge && from === undefined) open.set(k, i);
          if (!edge && from !== undefined) {
            close(k, from, i - 1);
            open.delete(k);
          }
        }
      }
      for (const [k, from] of open) close(k, from, lines - 1);
    };
    const clampTo = (v, n) => Math.min(n - 1, Math.max(0, v));
    // Lines down the picture: between columns k and k + 1, rows `from` to `to`.
    sweep(h, w, (r, c) => r * w + c, (k, from, to) => [k + 0.5, clampTo(from - 0.5, h), k + 0.5, clampTo(to + 0.5, h)]);
    // Lines across it: between rows k and k + 1, columns `from` to `to`.
    sweep(w, h, (c, r) => r * w + c, (k, from, to) => [clampTo(from - 0.5, w), k + 0.5, clampTo(to + 0.5, w), k + 0.5]);
  }
  // A line of no length (a plane one node thick, as a 2D run's xy) draws nothing.
  const kept = segments.filter(([x0, y0, x1, y1]) => x0 !== x1 || y0 !== y1);
  outlines.set(underlay, kept);
  return kept;
}

/// The inner edges of the absorbing layers on a section of `plane` (xz, xy or yz) of `width` ×
/// `height` nodes, as segments in node coordinates like interfaces': half a node outside the
/// last node that is not in a layer (cpml.rs), from the run's `info.layers` ([lo, hi] nodes
/// for x, y and z). None at a free surface, nor across a 2D grid.
export function layerEdges(info, plane, width, height) {
  const layers = info.layers;
  if (!layers) return [];
  const [across, down] = { xz: [0, 2], xy: [0, 1], yz: [1, 2] }[plane];
  const segments = [];
  const edges = (axis, n) => {
    const [lo, hi] = layers[axis];
    return [...(lo > 0 ? [lo - 0.5] : []), ...(hi > 0 ? [n - hi - 0.5] : [])];
  };
  if (height > 1) for (const x of edges(across, width)) segments.push([x, 0, x, height - 1]);
  if (width > 1) for (const y of edges(down, height)) segments.push([0, y, width - 1, y]);
  return segments;
}

/// Strokes `segments` (node coordinates on a section `width` × `height` nodes) over the
/// picture at `box` ({left, top, width, height}, CSS pixels) on `ctx`: a line in `ink` on a
/// wider one in `halo`, so it shows on any colour of the picture under it; dashed with `dash`.
export function strokeSegments(ctx, segments, { width, height }, box, { ink, halo, dash = [] }) {
  if (!segments.length || width < 2 || height < 2) return;
  const sx = box.width / (width - 1);
  const sy = box.height / (height - 1);
  const path = new Path2D();
  for (const [x0, y0, x1, y1] of segments) {
    path.moveTo(box.left + x0 * sx, box.top + y0 * sy);
    path.lineTo(box.left + x1 * sx, box.top + y1 * sy);
  }
  ctx.save();
  ctx.beginPath();
  ctx.rect(box.left, box.top, box.width, box.height);
  ctx.clip();
  ctx.setLineDash(dash);
  ctx.lineCap = "square";
  ctx.strokeStyle = halo;
  ctx.lineWidth = 3;
  ctx.stroke(path);
  ctx.strokeStyle = ink;
  ctx.lineWidth = 1.25;
  ctx.stroke(path);
  ctx.restore();
}

/// `segments` on a 3D view's slice, whose corners in grid metres are `corners` (box.js's
/// sliceCorners: top left, top right, bottom left, bottom right) and whose section is `width`
/// × `height` nodes: as pairs of points in grid metres, for GlBox's lines.
export function onSlice(segments, corners, width, height) {
  if (width < 2 || height < 2) return [];
  const [a, b, c] = corners;
  const place = (x, y) => {
    const [u, v] = [x / (width - 1), y / (height - 1)];
    return a.map((m, i) => m + (b[i] - m) * u + (c[i] - m) * v);
  };
  return segments.map(([x0, y0, x1, y1]) => [place(x0, y0), place(x1, y1)]);
}
