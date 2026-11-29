// The single-threaded WebAssembly the page loads (web/dist/pkg, from web/build.sh) in Node:
// what its wasm-bindgen wrappers hand JavaScript, which the Rust tests can't see. The page
// parses these JSON strings; these checks pin their shapes.

import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { pathToFileURL } from "node:url";

// The build under test: web/dist, or WEB_DIST's, as for the end-to-end tests.
const dist = process.env.WEB_DIST ? pathToFileURL(`${process.env.WEB_DIST}/`) : new URL("../dist/", import.meta.url);
const pkg = new URL("pkg/", dist);
const wasmFile = new URL("vibe_rations_web_bg.wasm", pkg);
if (!existsSync(wasmFile)) throw new Error(`no ${wasmFile.pathname}: build the page first (just web)`);
const wasm = await import(new URL("vibe_rations_web.js", pkg));
wasm.initSync({ module: readFileSync(wasmFile) });

const example = (name) => readFileSync(new URL(`../../examples/${name}`, import.meta.url), "utf8");
const explosion = example("explosion.toml");
const tiny = readFileSync(new URL("../e2e/fixtures/tiny.toml", import.meta.url), "utf8");
const GiB = 2 ** 30;
const MiB = 2 ** 20;

test("readSettings fills in what the form shows", () => {
  const s = JSON.parse(wasm.readSettings(explosion));
  assert.deepEqual(s.grid, { points: [101, 101, 67], spacing: [12, 12, 12] });
  assert.equal(s.time.duration, 0.8);
  assert.equal(typeof s.time.default_courant, "number");
  assert.equal(s.scheme.order, 8);
  assert.equal(s.boundary.free_surface, true);
  assert.equal(s.sources.length, 1);
  assert.deepEqual(s.sources[0].position, [600, 600, 300]);
  assert.equal(s.sources[0].mechanism, "explosion");
  assert.equal(s.sources[0].wavelet, "ricker");
  assert.deepEqual(s.receivers.components, ["vx", "vz"]);
  assert.equal(s.receivers.count, 71);
  assert.equal(s.model.files, false);
  assert.equal(s.model.layers.length, 1);
  assert.equal(s.inversion, null);
  assert.equal(typeof s.inversion_defaults.iterations, "number");
  // Where the example looks: the page starts its picture there.
  assert.deepEqual(s.snapshots, [
    { field: "vz", plane: "xz", at: 600, index: 50, interval: 0.05, formats: ["png"], clip: null },
  ]);
});

test("readSettings throws a JavaScript Error naming a misspelt key", () => {
  assert.throws(() => wasm.readSettings(explosion.replace(/^duration =/m, "durration =")), (e) => {
    assert.ok(e instanceof Error);
    assert.match(e.message, /unknown field `durration`/);
    return true;
  });
});

test("commands are {what, command} lines, with odd file names quoted", () => {
  const lines = JSON.parse(wasm.commands(JSON.stringify({ file: "my run.toml", target: "me@box", sources: 1 })));
  assert.ok(lines.length > 0);
  for (const line of lines) assert.deepEqual(Object.keys(line).sort(), ["command", "what"]);
  const commands = lines.map((l) => l.command);
  assert.ok(commands.includes("vibe-rations run 'my run.toml'"), JSON.stringify(commands));
  assert.ok(commands.includes("vibe-rations run --remote me@box --detach 'my run.toml'"), JSON.stringify(commands));
  assert.throws(() => wasm.commands("not JSON"), /JSON/);
});

test("forwardPart leaves out the inversion and nothing else", () => {
  const fwi = wasm.editConfig(explosion, JSON.stringify([{ path: "inversion.observed", value: "observed" }]));
  assert.notEqual(fwi, explosion);
  assert.equal(wasm.forwardPart(fwi), explosion);
  assert.equal(wasm.forwardPart(explosion), explosion);
  const run = wasm.editConfig(fwi, JSON.stringify([{ path: "time.duration", value: 0.5 }]));
  assert.notEqual(wasm.forwardPart(run), explosion);
  assert.throws(() => wasm.forwardPart("points = [1"), /valid TOML/);
});

test("withInversionOf puts one configuration's inversion into another", () => {
  const fwi = wasm.editConfig(explosion, JSON.stringify([{ path: "inversion.observed", value: "observed" }]));
  const run = wasm.editConfig(fwi, JSON.stringify([{ path: "time.duration", value: 0.5 }]));
  // Revert: the run as set up, the inversion as edited.
  assert.equal(wasm.withInversionOf(explosion, run), fwi);
  assert.equal(wasm.withInversionOf(fwi, explosion), explosion);
  assert.throws(() => wasm.withInversionOf(explosion, "points = [1"), /valid TOML/);
});

test("to2d and to3d switch a configuration between 2D and 3D, comments kept", () => {
  const flat = wasm.to2d(explosion);
  const s = JSON.parse(wasm.readSettings(flat));
  assert.deepEqual(s.grid.points, [101, 1, 67]);
  assert.deepEqual(s.sources[0].position, [600, 0, 300]);
  assert.match(flat, /^points = \[101, 1, 67\]  # nodes along x, y and z$/m);
  // A 2D trace's tail never ends: the time-dispersion transform goes off, saying why.
  assert.equal(s.scheme.remove_time_dispersion, false);
  assert.match(flat, /^remove_time_dispersion = false  # 2D: /m);
  assert.equal(wasm.to2d(flat), flat);
  // Back around the middle of 101 nodes of 12 m: the example as it was.
  assert.equal(wasm.to3d(flat, 101), explosion);
  assert.equal(wasm.to3d(explosion, 41), explosion);
  const deep = JSON.parse(wasm.readSettings(wasm.to3d(flat, 51)));
  assert.deepEqual(deep.grid.points, [101, 51, 67]);
  assert.deepEqual(deep.sources[0].position, [600, 300, 300]);
  // Fewer nodes than leave room between y's 15-node layers: 39, with 9 between them.
  for (const ny of [4, 21]) assert.deepEqual(JSON.parse(wasm.readSettings(wasm.to3d(flat, ny))).grid.points, [101, 39, 67]);
  // A count that isn't one isn't wrapped round to billions of nodes.
  for (const ny of [-1, 2.5, NaN]) assert.throws(() => wasm.to3d(flat, ny), /whole number/);
  assert.throws(() => wasm.to2d("points = [1"), Error);
});

test("truthAcross takes the true model's spheres across y with the 2D switch", () => {
  const truth = wasm.defaultTruth(explosion);
  const [, x, y, z] = truth.match(/center = \[([\d.]+), ([\d.]+), ([\d.]+)\]/);
  assert.equal(Number(y), 600);
  const flat = wasm.to2d(explosion);
  const moved = wasm.truthAcross(truth, flat);
  assert.ok(moved.includes(`center = [${x}, 0.0, ${z}]`), moved);
  // Back in the middle of 101 nodes of 12 m: as it was.
  assert.equal(wasm.truthAcross(moved, wasm.to3d(flat, 101)), truth);
  assert.throws(() => wasm.truthAcross("radius = 1", flat), /no \[model\]/);
});

test("describe gives an example's first paragraph and what to look for", () => {
  const d = JSON.parse(wasm.describe(example("explosion-2d.toml")));
  assert.match(d.about, /^An explosion 300 m under a free surface in 2D: .* so you can watch\.$/);
  assert.match(d.look_for, /^the P wave's circle growing from the source; .* direct P wave's hyperbola\.$/);
  assert.deepEqual(JSON.parse(wasm.describe("[grid]")), { about: "", look_for: null });
});

test("sizeOf gives a run's grid and the memory the memory line gives", () => {
  const files = new wasm.ModelFiles();
  for (const name of ["explosion-2d.toml", "explosion.toml", "tiny"]) {
    const text = name === "tiny" ? tiny : example(name);
    const size = JSON.parse(wasm.sizeOf(text));
    assert.equal(size.nodes, size.points.reduce((a, b) => a * b));
    assert.equal(size.memory, JSON.parse(wasm.Simulator.estimateMemory(text, files)).peak, name);
  }
  assert.deepEqual(JSON.parse(wasm.sizeOf(example("explosion-2d.toml"))).points, [101, 1, 67]);
  // Its model in files the page hasn't fetched: no memory yet.
  const marmousi = JSON.parse(wasm.sizeOf(example("marmousi2-2d.toml")));
  assert.deepEqual([marmousi.nodes, marmousi.memory], [241 * 141, null]);
  assert.throws(() => wasm.sizeOf("[grid]"), Error);
  files.free();
});

test("ticks label a colour bar where its colours are", () => {
  const t = JSON.parse(wasm.ticks(2e-6, "sqrt"));
  assert.deepEqual(
    t.map((t) => [t.position, t.label, t.si]),
    [[0, "−2e-6", "−2 µ"], [0.25, "−500e-9", "−500 n"], [0.5, "0", "0 "], [0.75, "500e-9", "500 n"], [1, "2e-6", "2 µ"]],
  );
  assert.ok(Math.abs(t[3].value - 0.5e-6) < 1e-12);
  assert.equal(JSON.parse(wasm.ticks(4, "linear"))[3].value, 2);
  assert.equal(JSON.parse(wasm.ticks(0, "sqrt")).length, 1);
  assert.throws(() => wasm.ticks(1, "log"), /unknown colour scale/);
});

test("colourMaps names the maps, and lut gives each one's 256 colours", () => {
  const maps = JSON.parse(wasm.colourMaps());
  assert.deepEqual(
    maps.map((m) => [m.name, m.faster]),
    [["classic", "darker"], ["dark", "lighter"], ["grey", "darker"]],
  );
  const lightness = ([r, g, b]) => 0.2126 * r + 0.7152 * g + 0.0722 * b;
  for (const m of maps) {
    assert.equal(m.zero.length, 3);
    assert.equal(m.unrecorded.length, 3);
    // A key's colours: the absorbing layers and the fastest rock, darker or lighter than zero
    // as `faster` says.
    for (const key of ["layers", "fastest"]) {
      const sign = Math.sign(lightness(m[key]) - lightness(m.zero));
      assert.equal(sign, m.faster === "darker" ? -1 : 1, `${m.name} ${key}: ${m[key]} against ${m.zero}`);
    }
    const lut = wasm.lut(m.name);
    assert.ok(lut instanceof Uint8Array);
    assert.equal(lut.length, 1024);
    // The middle of the table is the map's zero (entries 127 and 128 are ∓1/255).
    assert.ok(m.zero.every((c, k) => Math.abs(c - lut[128 * 4 + k]) <= 1), m.name);
  }
  assert.deepEqual([...wasm.lut("classic").slice(0, 4)], [0, 0, 255, 255]);
  // The dark map's zero is the dark page's panel colour (--panel, #1b2027), within a level.
  assert.ok(maps[1].zero.every((c, k) => Math.abs(c - [27, 32, 39][k]) <= 1), `${maps[1].zero}`);
  assert.throws(() => wasm.lut("rainbow"), /unknown colour map/);
});

test("Simulator.estimateMemory gives the parts, the peak and the limit set-up refuses at", () => {
  const files = new wasm.ModelFiles();
  try {
    const m = JSON.parse(wasm.Simulator.estimateMemory(explosion, files));
    // WebAssembly's 4 GiB less room for the program: where set-up refuses (lib.rs, LIMIT).
    assert.equal(m.limit, 4 * GiB - 128 * MiB);
    assert.ok(m.parts.length > 0);
    for (const part of m.parts) {
      assert.equal(typeof part.what, "string");
      assert.ok(part.bytes > 0, part.what);
      assert.equal(typeof part.transient, "boolean");
    }
    assert.ok(m.resident > 0 && m.peak >= m.resident && m.peak < m.limit, JSON.stringify(m));
    // Over what WebAssembly can address: estimated, not refused, so the page can say so.
    const big = JSON.parse(wasm.Simulator.estimateMemory(explosion.replace("[101, 101, 67]", "[801, 801, 535]"), files));
    assert.ok(big.peak > big.limit, `${big.peak} bytes`);
  } finally {
    files.free();
  }
});

test("a Simulator sets up, steps and draws; one too big is refused", () => {
  const files = new wasm.ModelFiles();
  try {
    assert.deepEqual(wasm.Simulator.modelFiles(tiny), []);
    const sim = new wasm.Simulator(tiny, files);
    try {
      const info = JSON.parse(sim.info());
      assert.deepEqual(info.points, [41, 41, 31]);
      assert.equal(info.receivers, 25);
      assert.equal(sim.totalSteps, info.steps);
      assert.equal(sim.advance(10), 10);
      assert.equal(sim.step, 10);
      const frame = sim.section("vz", "xz", 20, 1);
      const rgba = frame.take_rgba();
      assert.equal(rgba.length, frame.width * frame.height * 4);
      frame.free();
      // In a colour map: classic when none is named; the same frame, other pixels otherwise.
      const pixels = (map) => {
        const f = sim.section("vz", "xz", 20, 1, map);
        try {
          return [f.width, f.height, f.clip, f.take_rgba()];
        } finally {
          f.free();
        }
      };
      const classic = pixels("classic");
      assert.deepEqual(classic[3], rgba);
      const dark = pixels("dark");
      assert.deepEqual(dark.slice(0, 3), classic.slice(0, 3));
      assert.notDeepEqual(dark[3], rgba);
      assert.throws(() => sim.section("vz", "xz", 20, 1, "rainbow"), /unknown colour map rainbow/);
      const gather = (map) => {
        const f = sim.gather("vz", 20, map);
        try {
          return f.take_rgba();
        } finally {
          f.free();
        }
      };
      assert.notDeepEqual(gather("dark"), gather());
    } finally {
      sim.free();
    }
    assert.throws(
      () => new wasm.Simulator(explosion.replace("[101, 101, 67]", "[801, 801, 535]"), files),
      /a browser can give it at most 3\.88 GiB/,
    );
  } finally {
    files.free();
  }
});
