// The 3D view's geometry: the grid as a box, seen from a camera that turns about its centre,
// in parallel projection, so a length along an axis reads the same anywhere on the box and the
// axes' ticks are evenly spaced. Pure functions of numbers, so Node tests them
// (web/test/box.test.mjs); field-view.js draws with them on the GPU, app.js puts the axes and
// marks around the picture and finds what is under the pointer.
//
// Places are in metres from the grid's first node, [x, y, z], z down, as the solver has them.
// The world the camera sees has X along x, Y up (−z) and Z towards a camera at azimuth 0
// (−y): from there the x–z plane faces the viewer as the 2D section shows it, x to the right
// and depth down, and y runs away from the viewer.

/// Where the camera starts: in front, a little to the left and above, so that the top and
/// the front and left faces show.
export const CAMERA = Object.freeze({ azimuth: -35, elevation: 25 });

/// The camera's elevation stays within this many degrees of level: straight down, its "up" on
/// the screen would be undefined.
export const ELEVATION = 85;

const rad = (degrees) => (degrees * Math.PI) / 180;
const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];

/// A camera `turned` by [azimuth, elevation] degrees, its elevation kept within ELEVATION and
/// its azimuth within ±180.
export function turned({ azimuth, elevation }, [da, de]) {
  const a = ((((azimuth + da + 180) % 360) + 360) % 360) - 180;
  return { azimuth: a, elevation: Math.max(-ELEVATION, Math.min(ELEVATION, elevation + de)) };
}

/// The screen's axes in the world for `camera`: `right` and `up` on the screen, and `toward`
/// the viewer (a world point's distance along it says how near it is).
export function basis({ azimuth, elevation }) {
  const [a, e] = [rad(azimuth), rad(elevation)];
  const toward = [Math.cos(e) * Math.sin(a), Math.sin(e), Math.cos(e) * Math.cos(a)];
  const right = [Math.cos(a), 0, -Math.sin(a)];
  // up = toward × right
  const up = [
    toward[1] * right[2] - toward[2] * right[1],
    toward[2] * right[0] - toward[0] * right[2],
    toward[0] * right[1] - toward[1] * right[0],
  ];
  return { right, up, toward };
}

/// The world place of grid place `p`, metres from the first node, in a box of `extents`.
export const toWorld = ([x, y, z], [ex, ey, ez]) => [x - ex / 2, ez / 2 - z, ey / 2 - y];

/// The grid place of world place `w`.
export const fromWorld = ([X, Y, Z], [ex, ey, ez]) => [X + ex / 2, ey / 2 - Z, ez / 2 - Y];

/// The world direction of each grid axis: x, y, z (down).
const AXES = [
  [1, 0, 0],
  [0, 0, -1],
  [0, -1, 0],
];

/// The projection of a box of `extents` [x, y, z] metres for `camera` into `viewport`
/// {left, top, width, height} (pixels, y down), centred: scaled so that the box fits at the
/// camera's elevation whatever its azimuth, so that turning the box about the vertical, the
/// usual way to look round it, never changes its size (tilting it does, a little). Across the
/// screen the box reaches at most its half diagonal in plan; up it, cos e times half its height
/// and sin e times that half diagonal. `place(p)` gives a grid place's [x, y] on the screen and
/// its nearness (larger is nearer); `ray([x, y])` the world line through a point on the screen,
/// {from, along}, `along` towards the viewer.
export function projection(extents, camera, viewport) {
  const { right, up, toward } = basis(camera);
  const reach = Math.hypot(...extents) / 2 || 1;
  const plan = Math.hypot(extents[0], extents[1]) / 2;
  const e = rad(camera.elevation);
  const across = plan || reach;
  const along = Math.abs(Math.cos(e)) * (extents[2] / 2) + Math.abs(Math.sin(e)) * plan || reach;
  const scale = Math.min(viewport.width / (2 * across), viewport.height / (2 * along));
  const centre = [viewport.left + viewport.width / 2, viewport.top + viewport.height / 2];
  return {
    extents,
    camera,
    right,
    up,
    toward,
    reach,
    scale,
    centre,
    place(p) {
      const w = toWorld(p, extents);
      return [centre[0] + dot(w, right) * scale, centre[1] - dot(w, up) * scale, dot(w, toward)];
    },
    ray([sx, sy]) {
      const [a, b] = [(sx - centre[0]) / scale, (centre[1] - sy) / scale];
      return { from: [0, 1, 2].map((i) => right[i] * a + up[i] * b), along: toward };
    },
  };
}

/// The box's 12 edges, [from, to] as grid places.
export function edges([ex, ey, ez]) {
  const out = [];
  const corner = (a, along, s, t) => {
    const p = [0, 0, 0];
    const [b, c] = [0, 1, 2].filter((i) => i !== a);
    p[b] = s ? [ex, ey, ez][b] : 0;
    p[c] = t ? [ex, ey, ez][c] : 0;
    p[a] = along;
    return p;
  };
  for (let a = 0; a < 3; a++) {
    for (const [s, t] of [
      [0, 0],
      [1, 0],
      [0, 1],
      [1, 1],
    ]) {
      out.push({ axis: a, ends: [corner(a, 0, s, t), corner(a, [ex, ey, ez][a], s, t)], sides: [s, t] });
    }
  }
  return out;
}

/// Which edge carries each axis's ticks: for x, y and z, an edge on the box's outline (one
/// face beside it towards the viewer, the other away), the lower on the screen for x and y and
/// the further left for z, with the direction on the screen its labels go (away from the box),
/// or null for an axis seen end on (shorter than `shortest` pixels on the screen).
export function axisEdges(project, shortest = 24) {
  const { extents, toward } = project;
  const centre = project.place(extents.map((e) => e / 2));
  // Whether the face of the box across grid axis `a` at its far (1) or near (0) side faces the
  // viewer.
  const facing = (a, side) => (side ? 1 : -1) * dot(AXES[a], toward) > 1e-9;
  return [0, 1, 2].map((a) => {
    const [b, c] = [0, 1, 2].filter((i) => i !== a);
    const candidates = edges(extents)
      .filter((e) => e.axis === a)
      .map((e) => {
        const [p, q] = e.ends.map((end) => project.place(end));
        return { ...e, screen: [p, q], middle: [(p[0] + q[0]) / 2, (p[1] + q[1]) / 2], length: Math.hypot(q[0] - p[0], q[1] - p[1]) };
      });
    if (candidates[0].length < shortest) return null;
    const outline = candidates.filter((e) => facing(b, e.sides[0]) !== facing(c, e.sides[1]));
    const pool = outline.length ? outline : candidates;
    const best = pool.reduce((x, y) => {
      const better = a === 2 ? y.middle[0] < x.middle[0] - 1e-6 : y.middle[1] > x.middle[1] + 1e-6;
      return better ? y : x;
    });
    // Outward: across the edge on the screen, on the side away from the box's centre.
    const [p, q] = best.screen;
    const len = best.length || 1;
    let normal = [(q[1] - p[1]) / len, -(q[0] - p[0]) / len];
    if ((best.middle[0] - centre[0]) * normal[0] + (best.middle[1] - centre[1]) * normal[1] < 0) normal = [-normal[0], -normal[1]];
    return { axis: a, ends: best.ends, screen: best.screen, outward: normal };
  });
}

/// The slices of a 3D view through grid place `at` (metres): the yz slice at x = at[0], xz at
/// y = at[1], xy at z = at[2], each with its four corners as grid places in the order of the
/// section's values (its first row's ends, then its last row's), so that a corner's texture
/// place is (0, 0), (1, 0), (0, 1), (1, 1).
export function sliceCorners(at, [ex, ey, ez]) {
  const [x, y, z] = at;
  return {
    yz: [
      [x, 0, 0],
      [x, ey, 0],
      [x, 0, ez],
      [x, ey, ez],
    ],
    xz: [
      [0, y, 0],
      [ex, y, 0],
      [0, y, ez],
      [ex, y, ez],
    ],
    xy: [
      [0, 0, z],
      [ex, 0, z],
      [0, ey, z],
      [ex, ey, z],
    ],
  };
}

/// Which slice is nearest the viewer under screen point `point`, and where on it: {plane,
/// place (grid metres), across, down (0 to 1 along the section's columns and rows)}, or null
/// where the point misses all three.
export function pick(project, point, at) {
  const { extents } = project;
  const { from, along } = project.ray(point);
  // Each slice: the world axis it is across, where, and its section's axes in the grid.
  const slices = [
    { plane: "yz", world: 0, value: toWorld(at, extents)[0], across: 1, down: 2 },
    { plane: "xz", world: 2, value: toWorld(at, extents)[2], across: 0, down: 2 },
    { plane: "xy", world: 1, value: toWorld(at, extents)[1], across: 0, down: 1 },
  ];
  let best = null;
  for (const s of slices) {
    if (Math.abs(along[s.world]) < 1e-9) continue;
    const t = (s.value - from[s.world]) / along[s.world];
    const place = fromWorld([0, 1, 2].map((i) => from[i] + along[i] * t), extents);
    const share = (axis) => (extents[axis] > 0 ? place[axis] / extents[axis] : 0);
    const [u, v] = [share(s.across), share(s.down)];
    const slack = 1e-9;
    if (!(u >= -slack && u <= 1 + slack && v >= -slack && v <= 1 + slack)) continue;
    if (best && t <= best.t) continue;
    best = { t, plane: s.plane, place, across: Math.min(1, Math.max(0, u)), down: Math.min(1, Math.max(0, v)) };
  }
  if (!best) return null;
  const { t, ...hit } = best;
  return hit;
}
