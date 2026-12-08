// The 3D view's geometry (box.js): the camera, the projection, which edges carry the axes,
// and what is under the pointer.

import { test } from "node:test";
import assert from "node:assert/strict";
import { CAMERA, ELEVATION, axisEdges, basis, edges, fromWorld, pick, projection, sliceCorners, toWorld, turned } from "../www/box.js";

const close = (a, b, tolerance = 1e-9) => assert.ok(Math.abs(a - b) <= tolerance, `${a} is not ${b}`);
const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const EXTENTS = [4000, 1500, 2000];
const VIEWPORT = { left: 50, top: 20, width: 600, height: 400 };

test("the camera's axes are a right-handed orthonormal frame, and level in front is the x–z plane", () => {
  for (const camera of [CAMERA, { azimuth: 0, elevation: 0 }, { azimuth: 120, elevation: -60 }, { azimuth: -170, elevation: 85 }]) {
    const { right, up, toward } = basis(camera);
    for (const v of [right, up, toward]) close(dot(v, v), 1, 1e-12);
    close(dot(right, up), 0, 1e-12);
    close(dot(right, toward), 0, 1e-12);
    close(dot(up, toward), 0, 1e-12);
    // right × up = toward
    const cross = [right[1] * up[2] - right[2] * up[1], right[2] * up[0] - right[0] * up[2], right[0] * up[1] - right[1] * up[0]];
    cross.forEach((c, i) => close(c, toward[i], 1e-12));
  }
  // From in front, level: x to the right, depth down the screen, y away from the viewer.
  const p = projection(EXTENTS, { azimuth: 0, elevation: 0 }, VIEWPORT);
  const [x0, y0, d0] = p.place([0, 0, 0]);
  const [x1] = p.place([1000, 0, 0]);
  const [, y1] = p.place([0, 0, 1000]);
  const [x2, y2, d2] = p.place([0, 1000, 0]);
  assert.ok(x1 > x0);
  assert.ok(y1 > y0, "deeper is lower on the screen");
  close(x2, x0);
  close(y2, y0);
  assert.ok(d2 < d0, "further along y is further away");
});

test("places go to the world and back", () => {
  for (const p of [
    [0, 0, 0],
    [4000, 1500, 2000],
    [1234, 56, 789],
  ]) {
    fromWorld(toWorld(p, EXTENTS), EXTENTS).forEach((v, i) => close(v, p[i], 1e-9));
  }
  // The box's centre is the world's origin.
  toWorld([2000, 750, 1000], EXTENTS).forEach((v) => close(v, 0));
});

test("the box fits its viewport whichever way it is turned, centred, its size the same all round", () => {
  for (let elevation = -ELEVATION; elevation <= ELEVATION; elevation += 17) {
    const scales = new Set();
    let touches = false;
    for (let azimuth = -180; azimuth < 180; azimuth += 5) {
      const p = projection(EXTENTS, { azimuth, elevation }, VIEWPORT);
      scales.add(p.scale.toFixed(12));
      // Some way round, the box reaches the viewport's edge: no smaller than it need be.
      const corners = edges(EXTENTS).flatMap((e) => e.ends.map((end) => p.place(end)));
      const [xs, ys] = [corners.map((c) => c[0]), corners.map((c) => c[1])];
      if (Math.max(...xs) - Math.min(...xs) > VIEWPORT.width - 3 || Math.max(...ys) - Math.min(...ys) > VIEWPORT.height - 3) touches = true;
      const [cx, cy] = p.place(EXTENTS.map((e) => e / 2));
      close(cx, VIEWPORT.left + VIEWPORT.width / 2);
      close(cy, VIEWPORT.top + VIEWPORT.height / 2);
      for (const { ends } of edges(EXTENTS)) {
        for (const end of ends) {
          const [x, y] = p.place(end);
          assert.ok(x >= VIEWPORT.left - 1e-9 && x <= VIEWPORT.left + VIEWPORT.width + 1e-9, `x ${x} at ${azimuth}, ${elevation}`);
          assert.ok(y >= VIEWPORT.top - 1e-9 && y <= VIEWPORT.top + VIEWPORT.height + 1e-9, `y ${y} at ${azimuth}, ${elevation}`);
        }
      }
    }
    assert.equal(scales.size, 1, `turning the box about the vertical doesn't zoom it (elevation ${elevation})`);
    assert.ok(touches, `the box fills its viewport somewhere round (elevation ${elevation})`);
  }
});

test("turning wraps the azimuth and keeps the camera off the vertical", () => {
  assert.deepEqual(turned({ azimuth: 170, elevation: 10 }, [20, 0]), { azimuth: -170, elevation: 10 });
  assert.deepEqual(turned({ azimuth: -170, elevation: 10 }, [-30, 0]), { azimuth: 160, elevation: 10 });
  assert.equal(turned({ azimuth: 0, elevation: 80 }, [0, 30]).elevation, ELEVATION);
  assert.equal(turned({ azimuth: 0, elevation: -80 }, [0, -30]).elevation, -ELEVATION);
});

test("the box has twelve edges, four along each axis, each its full length", () => {
  const all = edges(EXTENTS);
  assert.equal(all.length, 12);
  for (const a of [0, 1, 2]) {
    const along = all.filter((e) => e.axis === a);
    assert.equal(along.length, 4);
    for (const { ends } of along) {
      close(ends[1][a] - ends[0][a], EXTENTS[a]);
      for (const b of [0, 1, 2].filter((b) => b !== a)) {
        assert.equal(ends[0][b], ends[1][b]);
        assert.ok(ends[0][b] === 0 || ends[0][b] === EXTENTS[b]);
      }
    }
  }
});

test("the axes go along the box's outline: from the start, x along the front's foot, depth up the back-left edge", () => {
  const p = projection(EXTENTS, CAMERA, VIEWPORT);
  const [x, y, z] = axisEdges(p);
  // Seen from in front, to the left and above: the top, front and left faces show.
  assert.deepEqual([x.ends[0][1], x.ends[0][2]], [0, EXTENTS[2]], "x: the front face's bottom edge");
  assert.deepEqual([y.ends[0][0], y.ends[0][2]], [0, EXTENTS[2]], "y: the left face's bottom edge");
  assert.deepEqual([z.ends[0][0], z.ends[0][1]], [0, EXTENTS[1]], "z: the back-left edge");
  // Labels go away from the box: below the x and y axes, left of z.
  assert.ok(x.outward[1] > 0);
  assert.ok(y.outward[1] > 0);
  assert.ok(z.outward[0] < 0);
  for (const e of [x, y, z]) close(Math.hypot(...e.outward), 1, 1e-12);
  // Seen level from in front, y runs straight at the viewer: no axis to draw.
  const front = axisEdges(projection(EXTENTS, { azimuth: 0, elevation: 0 }, VIEWPORT));
  assert.equal(front[1], null);
  assert.ok(front[0] && front[2]);
});

test("each slice's corners are in its section's order, on its plane", () => {
  const at = [1000, 300, 700];
  const corners = sliceCorners(at, EXTENTS);
  // Section rows run along their first axis from the smallest y or z: (0, 0), (1, 0), (0, 1).
  assert.deepEqual(corners.xz, [
    [0, 300, 0],
    [4000, 300, 0],
    [0, 300, 2000],
    [4000, 300, 2000],
  ]);
  for (const c of corners.yz) assert.equal(c[0], 1000);
  assert.deepEqual(corners.yz[1], [1000, 1500, 0], "yz's columns run along y");
  for (const c of corners.xy) assert.equal(c[2], 700);
  assert.deepEqual(corners.xy[2], [0, 1500, 700], "xy's rows run along y");
});

/// Every slice the ray through `point` crosses inside its bounds, with how near (world units
/// towards the viewer): what pick() must take the nearest of.
function crossings(p, point, at) {
  const { from, along } = p.ray(point);
  const out = [];
  const planes = [
    ["yz", 0],
    ["xz", 1],
    ["xy", 2],
  ];
  for (const [plane, a] of planes) {
    // Points of the ray at many depths: where its grid coordinate `a` passes at[a].
    const world = (t) => fromWorld([0, 1, 2].map((i) => from[i] + along[i] * t), p.extents);
    const [g0, g1] = [world(-1e5)[a], world(1e5)[a]];
    if (Math.abs(g1 - g0) < 1e-9) continue;
    const t = -1e5 + ((at[a] - g0) / (g1 - g0)) * 2e5;
    const place = world(t);
    if (place.every((v, i) => v >= -1e-6 && v <= p.extents[i] + 1e-6)) out.push({ plane, t, place });
  }
  return out;
}

test("the pointer picks the nearest slice under it, and where on it", () => {
  const at = [1500, 600, 900];
  for (const camera of [CAMERA, { azimuth: 40, elevation: 50 }, { azimuth: -120, elevation: -20 }, { azimuth: 0, elevation: 0 }]) {
    const p = projection(EXTENTS, camera, VIEWPORT);
    let hits = 0;
    for (let sx = VIEWPORT.left; sx <= VIEWPORT.left + VIEWPORT.width; sx += 23) {
      for (let sy = VIEWPORT.top; sy <= VIEWPORT.top + VIEWPORT.height; sy += 19) {
        const hit = pick(p, [sx, sy], at);
        const all = crossings(p, [sx, sy], at);
        if (!all.length) {
          assert.equal(hit, null, `nothing under ${sx}, ${sy}`);
          continue;
        }
        hits += 1;
        assert.ok(hit, `a slice under ${sx}, ${sy}`);
        const nearest = all.reduce((a, b) => (b.t > a.t ? b : a));
        assert.equal(hit.plane, nearest.plane);
        hit.place.forEach((v, i) => close(v, nearest.place[i], 1e-6));
        // The place is under the pointer, on its slice.
        const [x, y] = p.place(hit.place);
        close(x, sx, 1e-6);
        close(y, sy, 1e-6);
        const across = { yz: 0, xz: 1, xy: 2 }[hit.plane];
        close(hit.place[across], at[across], 1e-6);
        // Across and down are the section's columns and rows, 0 to 1.
        const [c, r] = { yz: [1, 2], xz: [0, 2], xy: [0, 1] }[hit.plane];
        close(hit.across, hit.place[c] / EXTENTS[c], 1e-9);
        close(hit.down, hit.place[r] / EXTENTS[r], 1e-9);
      }
    }
    assert.ok(hits > 20, `the slices are under the pointer somewhere (${hits})`);
  }
  // In front, level, the middle of the screen is on the x–z slice, at its middle.
  const p = projection(EXTENTS, { azimuth: 0, elevation: 0 }, VIEWPORT);
  const hit = pick(p, [VIEWPORT.left + VIEWPORT.width / 2, VIEWPORT.top + VIEWPORT.height / 2], at);
  assert.equal(hit.plane, "xz");
  close(hit.across, 0.5);
  close(hit.down, 0.5);
});
