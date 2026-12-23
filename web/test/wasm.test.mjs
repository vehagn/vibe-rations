// The single-threaded WebAssembly the page loads (web/dist/pkg, from web/build.sh) in Node:
// what its wasm-bindgen wrappers hand JavaScript, which the Rust tests can't see. The page
// parses these JSON strings; these checks pin their shapes.

import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { pathToFileURL } from "node:url";

// The build under test: web/dist, or WEB_DIST's, as for the end-to-end tests.
const dist = process.env.WEB_DIST ? pathToFileURL(`${process.env.WEB_DIST}/`) : new URL("../dist/", import.meta.url);
const pkg = new URL("pkg/", dist);
const wasmFile = new URL("vibe_rations_web_bg.wasm", pkg);
if (!existsSync(wasmFile)) throw new Error(`no ${wasmFile.pathname}: build the page first (just web)`);
const wasm = await import(new URL("vibe_rations_web.js", pkg));
const exports = wasm.initSync({ module: readFileSync(wasmFile) });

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

test("configError places an error in a textarea's code units, and gives nothing for a text that reads", () => {
  assert.equal(wasm.configError(explosion), undefined);
  // Words of more than one byte, and a character of two UTF-16 units, before the error, and
  // CRLF line ends, which a textarea's value has as LF: JavaScript's string indices are the
  // selection's offsets.
  const text = `# ρ in kg/m³, 😀\n${explosion.replace(/^duration =/m, "durration =")}`.replace(/\n/g, "\r\n");
  const error = JSON.parse(wasm.configError(text));
  assert.deepEqual(Object.keys(error).sort(), ["column", "from", "line", "message", "to"]);
  assert.match(error.message, /^unknown field `durration`, expected /);
  const value = text.replace(/\r\n?/g, "\n");
  assert.equal(value.slice(error.from, error.to), "durration");
  const lines = value.slice(0, error.from).split("\n");
  assert.equal(error.line, lines.length);
  assert.equal(error.column, [...lines.at(-1)].length + 1);
  assert.equal(error.line, 20);
  // An error found after the reading has no place.
  assert.deepEqual(JSON.parse(wasm.configError(explosion.replace("count = 71", "count = 0"))), {
    message: "a receiver line needs a count of at least 1",
  });
});

test("commands are {group, what, command, script} steps, with odd file names quoted", () => {
  const steps = JSON.parse(wasm.commands(JSON.stringify({ file: "my run.toml", target: { kind: "server", host: "me@box" } })));
  for (const s of steps) {
    assert.deepEqual(Object.keys(s).filter((k) => k !== "warning").sort(), ["command", "group", "script", "what"]);
    assert.ok(["prepare", "plan", "run", "follow", "fetch"].includes(s.group), s.group);
  }
  const commands = steps.map((l) => l.command);
  assert.ok(commands.includes("vibe-rations plan 'my run.toml'"), JSON.stringify(commands));
  assert.ok(commands.includes("id=$(vibe-rations run --remote me@box --detach 'my run.toml')"), JSON.stringify(commands));
  const gpu = JSON.parse(wasm.commands(JSON.stringify({ file: "a.toml", target: { kind: "server", host: "me@box", gpu: true } })));
  assert.ok(gpu.some((s) => s.command.includes("tmux new -d") && s.command.includes("--gpu")), JSON.stringify(gpu));
  assert.ok(!gpu.some((s) => s.command.includes("--remote")));
  // An inversion on the GPU, through OpenCL, the CPU taking shots beside it.
  const opencl = JSON.parse(wasm.commands(JSON.stringify({ file: "a.toml", mode: { kind: "invert", cpu: true }, target: { kind: "ssh", gpu: "opencl" } })));
  assert.ok(opencl.some((s) => s.command.includes("vibe-rations invert --gpu=opencl --cpu --out out/a a.toml")), JSON.stringify(opencl));
  assert.throws(() => wasm.commands("not JSON"), /JSON/);
});

test("script gives the steps a script holds, for bash, the others as comments", () => {
  const input = { file: "my run.toml", target: { kind: "server", host: "me@box" } };
  const text = wasm.script(JSON.stringify(input));
  const steps = JSON.parse(wasm.commands(JSON.stringify(input)));
  assert.match(text, /^#!\/usr\/bin\/env bash\n/);
  assert.match(text, /\nset -euo pipefail\n/);
  const lines = text.split("\n");
  for (const s of steps) assert.equal(lines.includes(s.command), s.script, s.command);
  assert.throws(() => wasm.script("not JSON"), /JSON/);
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

test("browserMemory gives what estimateMemory does, from the plan", () => {
  const files = new wasm.ModelFiles();
  try {
    // With a volume snapshot, whose copy while written the page never makes: the plan counts it,
    // the browser's memory doesn't.
    const volume = `${explosion}\n[[snapshot]]\nfield = "vz"\nplane = "volume"\ninterval = 0.1\n`;
    for (const text of [explosion, volume, explosion.replace("[101, 101, 67]", "[801, 801, 535]")]) {
      const plan = wasm.plan(text, files);
      assert.deepEqual(JSON.parse(wasm.browserMemory(plan)), JSON.parse(wasm.Simulator.estimateMemory(text, files)));
    }
    const plan = JSON.parse(wasm.plan(volume, files));
    assert.ok(plan.memory.run.peak > JSON.parse(wasm.browserMemory(JSON.stringify(plan))).peak);
    assert.throws(() => wasm.browserMemory("{}"), /plan's JSON/);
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
      // The page's own colouring of the raw values (field-view.js's fallback) is the solver's
      // picture, at any gain and in any map.
      const values = sim.sectionValues("vz", "xz", 20);
      const underlay = sim.underlay("xz", 20);
      try {
        assert.deepEqual([values.width, values.height], [underlay.width, underlay.height]);
        assert.equal(sim.peak > 0, true);
        const [w, h, clip, v, shade] = [values.width, values.height, values.clip, values.take_values(), underlay.shade()];
        assert.ok(v instanceof Float32Array && v.length === w * h && shade.length === w * h);
        for (const p of ["vp", "vs", "rho"]) assert.equal(underlay[p]().length, w * h, p);
        for (const map of ["classic", "dark", "grey"]) {
          const ours = wasm.colourSection(v, w, h, shade, clip / 4, map);
          const theirs = sim.section("vz", "xz", 20, 4, map);
          try {
            assert.deepEqual([ours.width, ours.height, ours.take_rgba()], [theirs.width, theirs.height, theirs.take_rgba()], map);
          } finally {
            ours.free();
            theirs.free();
          }
        }
        assert.throws(() => wasm.colourSection(v, w + 1, h, shade, clip, "classic"), /aren't/);
      } finally {
        values.free();
        underlay.free();
      }
      // The traces as recorded, receiver by receiver: the .npy download's values.
      const traces = sim.traces("vz");
      try {
        assert.deepEqual([traces.receivers, traces.recorded], [info.receivers, sim.step]);
        const npy = sim.tracesNpy("vz");
        const header = 10 + new DataView(npy.buffer, npy.byteOffset).getUint16(8, true);
        assert.deepEqual(traces.take_values(), new Float32Array(npy.slice(header).buffer));
      } finally {
        traces.free();
      }
      assert.equal(wasm.withPrefix(-3.214e-6), "−3.21 µ");
      assert.equal(wasm.withPrefix(0), "0 ");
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

/// An .npy file of float32 `values` in `shape`, as numpy writes one.
function npy(shape, values) {
  let dict = `{'descr': '<f4', 'fortran_order': False, 'shape': (${shape.join(", ")}${shape.length === 1 ? "," : ""}), }`;
  dict += " ".repeat((64 - ((10 + dict.length + 1) % 64)) % 64) + "\n";
  const bytes = new Uint8Array(10 + dict.length + 4 * values.length);
  bytes.set([0x93, ...new TextEncoder().encode("NUMPY"), 1, 0]);
  new DataView(bytes.buffer).setUint16(8, dict.length, true);
  bytes.set(new TextEncoder().encode(dict), 10);
  new Float32Array(bytes.buffer, 10 + dict.length).set(values);
  return bytes;
}

test("plan gives a run's plan, allocating nothing, in memory::Preview's shape", () => {
  const files = new wasm.ModelFiles();
  try {
    const p = JSON.parse(wasm.plan(explosion, files));
    assert.deepEqual(Object.keys(p).sort(), [
      "band", "cell_updates", "coefficients", "components", "courant", "disk", "dominant_frequency", "dt",
      "dt_stable", "duration", "extent", "is_2d", "max_frequency", "memory", "min_points_per_wavelength",
      "nodes", "order", "points", "points_per_wavelength", "receivers", "remove_time_dispersion",
      "sample_interval", "samples", "slowest_wave", "sources", "spacing", "steps", "vp_max", "warnings",
    ]);
    assert.deepEqual(p.points, [101, 101, 67]);
    assert.equal(p.is_2d, false);
    assert.deepEqual(Object.keys(p.nodes).sort(), ["halo", "in_layers", "interior", "layers", "padded"]);
    assert.equal(p.nodes.interior, 101 * 101 * 67);
    assert.equal(p.cell_updates, p.nodes.interior * p.steps);
    assert.ok(Number.isInteger(p.steps) && p.steps > 0);
    assert.ok(p.dt > 0 && p.dt < p.dt_stable && Math.abs(p.courant - p.dt / p.dt_stable) < 1e-12);
    assert.ok(p.points_per_wavelength >= p.min_points_per_wavelength);
    assert.deepEqual(p.warnings, []);
    assert.deepEqual(p.components, ["vx", "vz"]);
    assert.deepEqual(Object.keys(p.memory).sort(), ["gpu_device", "gradient", "invert", "invert_refused", "run", "shot"]);
    assert.deepEqual(Object.keys(p.memory.gradient).sort(), [
      "checkpoints", "gpu_device", "gpu_reconstruct_device", "reconstruct", "surface", "surface_refused",
    ]);
    assert.equal(p.memory.gradient.surface_refused, null);
    assert.equal(p.memory.invert_refused, null);
    for (const m of [p.memory.run, p.memory.shot, p.memory.gradient.checkpoints, p.memory.gradient.reconstruct, p.memory.gradient.surface]) {
      assert.deepEqual(Object.keys(m).sort(), ["parts", "peak", "resident"]);
    }
    // The memory line's estimate is the run's (it writes no volume snapshot).
    assert.equal(p.memory.run.peak, JSON.parse(wasm.Simulator.estimateMemory(explosion, files)).peak);
    assert.ok(p.memory.gradient.checkpoints.peak > p.memory.gradient.reconstruct.peak);
    assert.equal(p.memory.invert, null);
    assert.ok(p.memory.gpu_device > 17 * 4 * p.nodes.padded);
    // A gradient on the card holds two solvers' wavefields and the strains it correlates.
    assert.ok(p.memory.gradient.gpu_device > 2 * p.memory.gpu_device);
    // Rebuilt from the band, it holds one copy of the velocities where a replay holds a segment's.
    const rebuilt = p.memory.gradient.gpu_reconstruct_device;
    assert.ok(rebuilt > 2 * p.memory.gpu_device && rebuilt < p.memory.gradient.gpu_device, `${rebuilt}`);
    assert.deepEqual(Object.keys(p.disk).sort(), ["gathers", "model", "run_json", "snapshots", "total", "traces"]);
    assert.deepEqual(p.disk.snapshots.map((f) => Object.keys(f).sort()), [["bytes", "count", "field", "format", "index", "plane"]]);
    assert.deepEqual(
      p.disk.snapshots.map(({ field, plane, index, format }) => [field, plane, index, format]),
      [["vz", "xz", 50, "png"]],
    );

    // An inversion's both ways, with its size.
    const inversion = JSON.parse(wasm.plan(example("sphere-inversion.toml"), files)).memory.invert;
    assert.deepEqual(Object.keys(inversion).sort(), [
      "checkpoints", "gpu_device", "guessed_steps", "hessian_probes", "iterations", "receiver_runs", "reconstruct", "reconstructs", "shots",
      "stages", "unknowns",
    ]);
    assert.deepEqual([inversion.shots, inversion.iterations, inversion.stages, inversion.reconstructs], [2, 5, 1, true]);
    // One stage: its first step is the one guess, tried with a forward run per shot.
    assert.equal(inversion.guessed_steps, 1);
    // On a card, a shot at a time: as much as one shot's gradient, less than two.
    const shotGradient = JSON.parse(wasm.plan(example("sphere-inversion.toml"), files)).memory.gradient.gpu_device;
    assert.ok(inversion.gpu_device > 0 && inversion.gpu_device < shotGradient, `${inversion.gpu_device} ${shotGradient}`);

    // Far beyond the browser, and beyond 32 bits of nodes: counted, not wrapped round.
    const huge = JSON.parse(wasm.plan(explosion.replace("[101, 101, 67]", "[2000, 2000, 2000]"), files));
    assert.equal(huge.nodes.interior, 8e9);
    assert.ok(huge.memory.run.peak > 68 * 8e9, `${huge.memory.run.peak}`);
    assert.ok(huge.memory.gradient.checkpoints.peak > huge.memory.run.peak);

    // What set-up would refuse, in its words.
    assert.throws(() => wasm.plan(explosion.replace("[600.0, 600.0, 300.0]", "[600.0, 600.0, 3000.0]"), files), /off the grid/);

    // A grid deeper than the browser could hold a profile of: planned, the heap hardly grown
    // (each depth's speeds took 24 bytes, and a hundred million of them didn't fit).
    const twoD = example("explosion-2d.toml");
    assert.match(twoD, /points = \[101, 1, 67\]/);
    const heap = exports.memory.buffer.byteLength;
    for (const nz of [20_000_000, 100_000_000]) {
      const deep = JSON.parse(wasm.plan(twoD.replace("[101, 1, 67]", `[101, 1, ${nz}]`), files));
      assert.equal(deep.nodes.interior, 101 * nz);
    }
    assert.ok(exports.memory.buffer.byteLength - heap < 32 * MiB, `${heap} -> ${exports.memory.buffer.byteLength}`);
    // An axis near 2³² nodes long: its halo counted, not wrapped round.
    const long = JSON.parse(wasm.plan(twoD.replace("[101, 1, 67]", "[4294967295, 1, 67]"), files));
    const h = long.nodes.halo;
    assert.equal(long.nodes.padded, (4294967295 + 2 * h) * (67 + 2 * h));
  } finally {
    files.free();
  }
});

test("profiles and estimateTime give a time range in the shapes the page reads", () => {
  const profiles = JSON.parse(wasm.profiles());
  assert.deepEqual(
    profiles.map((p) => p.id),
    ["browser-1", "browser", "devcontainer", "apple-laptop", "workstation", "gpu", "apple-gpu"],
  );
  for (const p of profiles) {
    assert.deepEqual(Object.keys(p).sort(), ["cores", "doubles", "gpu_memory", "host_speed", "id", "kind", "name", "order", "ram", "source", "speed"]);
    assert.ok(p.speed[0] > 0 && p.speed[0] <= p.speed[1], p.id);
  }
  const files = new wasm.ModelFiles();
  try {
    const plan = wasm.plan(example("sphere-inversion.toml"), files);
    const t = JSON.parse(wasm.estimateTime(plan, JSON.stringify("run"), "workstation", false));
    assert.deepEqual(Object.keys(t).sort(), ["cell_updates", "equivalents", "high", "low", "notes", "profile", "speed", "text"]);
    assert.ok(0 < t.low && t.low <= t.high, JSON.stringify(t));
    assert.deepEqual(t.equivalents, [1, 1]);
    assert.equal(t.cell_updates[0], JSON.parse(plan).cell_updates);
    // An inversion: two shots, five iterations, in seconds, minutes or hours, never 60 min or more.
    const own = { id: "here", name: "This browser", kind: "browser", speed: [20, 25], order: 8 };
    const inv = JSON.parse(wasm.estimateTime(plan, JSON.stringify({ kind: "invert" }), JSON.stringify(own), false));
    assert.equal(inv.profile, "here");
    assert.ok(inv.equivalents[0] > 20, JSON.stringify(inv));
    assert.match(inv.text, /^(about )?[0-9]+(–[0-9]+)? (s|min|h)|[0-9] (s|min|h) – [0-9]/);
    assert.doesNotMatch(inv.text, /\b([6-9][0-9]|[0-9]{3,}) min/);
    assert.throws(() => wasm.estimateTime(plan, JSON.stringify("fly"), "gpu", false), /run, shots, gradient or invert/);
    // On a GPU the inversion steps there, its gradients slower against its forward runs than a
    // CPU's; with --cpu the CPU takes shots too.
    const gpu = (mode) => JSON.parse(wasm.estimateTime(plan, JSON.stringify(mode), "gpu", false));
    const onCard = gpu({ kind: "invert" });
    assert.ok(onCard.equivalents[1] > inv.equivalents[1], JSON.stringify(onCard));
    assert.ok(onCard.notes.some((n) => n.startsWith("a gradient on the GPU takes")), JSON.stringify(onCard.notes));
    const beside = gpu({ kind: "invert", cpu: true });
    assert.equal(beside.high, onCard.high, "two shots: the GPU takes both");
    assert.ok(beside.notes.includes("--cpu: the GPU takes all 2 shots, since the CPU, 4 times slower as measured, would end a round later"), JSON.stringify(beside.notes));
  } finally {
    files.free();
  }
});

test("serverProfiles makes the run server's CPU and GPUs profiles, timed by its runs or said to be a guess", () => {
  const ran = (kind, device, mcells_per_second, order, finished) => ({
    kind,
    device,
    mcells_per_second,
    wall_seconds: 10,
    forward_runs: 1,
    cell_updates: 1e9,
    order,
    points: [101, 101, 67],
    threads: 8,
    kernels: "avx2",
    finished,
  });
  const info = {
    threads: 8,
    available: 12 * GiB,
    machine: { cpu: "Intel(R) Xeon(R) CPU E5-1650 v3 @ 3.50GHz", cores: 6, threads: 12, memory: 64 * GiB, kernels: "avx2", os: "linux", arch: "x86_64" },
    gpus: [
      { kind: "cuda", name: "NVIDIA GeForce GTX 1080", memory: 8 * GiB, free: null, checked: null, doubles: true },
      { kind: "opencl", name: "NVIDIA GeForce GTX 1080", memory: 8 * GiB, free: null, checked: null, doubles: true },
    ],
    gpu_search: { finished: true, cuda: "gpus", opencl: "gpus" },
    speeds: [ran("run", "cpu", 110, 8, 20), ran("run", "cpu", 105, 8, 10), ran("gradient", "cuda: NVIDIA GeForce GTX 1080", 500, 8, 30)],
  };
  const [cpu, card, ...more] = JSON.parse(wasm.serverProfiles(JSON.stringify(info), "run"));
  assert.deepEqual(more, []);
  assert.deepEqual(
    { ...cpu, source: undefined },
    {
      id: "this-server",
      name: "Run server, Xeon E5-1650 v3",
      kind: "cpu",
      speed: [105, 110],
      order: 8,
      cores: 6,
      ram: 12 * GiB,
      gpu_memory: null,
      host_speed: null,
      doubles: true,
      source: undefined,
      machine: "Xeon E5-1650 v3",
      runs: 2,
      guess: null,
      drivers: [],
    },
  );
  assert.equal(cpu.source, "measured on the run server: 2 forward runs at order 8, 105–110 Mcell/s");
  // The card once, with both drivers; no forward run on it, so a gradient's speed stands in.
  assert.equal(card.id, "this-server-gpu-0");
  assert.deepEqual(card.drivers, ["cuda", "opencl"]);
  assert.equal(card.gpu_memory, 8 * GiB);
  assert.equal(card.name, "Run server, GTX 1080");
  assert.match(card.source, /^measured on the run server: 1 finished run at order 8 \(none a forward run yet\), 500 Mcell\/s$/);
  // An inversion's speed has its runs' set-up in it, which the planner then adds no more of.
  const inverted = JSON.parse(wasm.serverProfiles(JSON.stringify({ ...info, speeds: [ran("inversion", "cpu", 40, 8, 40)] }), "inversion"));
  assert.equal(inverted[0].set_up_in_speed, true);
  // Nothing on the device: a guess, said so.
  const bare = JSON.parse(wasm.serverProfiles(JSON.stringify({ ...info, speeds: [] }), "inversion"));
  assert.equal(bare[0].name, "Run server, Xeon E5-1650 v3 (not timed)");
  assert.match(bare[0].guess, /^Workstation CPU/);
  assert.match(bare[0].source, /^a guess: no 3D run has finished on the run server's CPU yet, so it is timed as the Workstation CPU/);
  // A server that says nothing of its machine has no profile; one that isn't JSON is an error.
  assert.deepEqual(JSON.parse(wasm.serverProfiles(JSON.stringify({ threads: 4 }), "run")), []);
  assert.throws(() => wasm.serverProfiles("{", "run"), /must be JSON/);
});

test("importedSpeed reads a run's file, importedProfile makes it a machine; nonsense is refused in words", () => {
  const fixture = (path) => readFileSync(new URL(`../e2e/fixtures/speeds/${path}`, import.meta.url), "utf8");
  const record = JSON.parse(wasm.importedSpeed("run.json", fixture("run.json")));
  assert.deepEqual(Object.keys(record).sort(), ["device", "finished", "from", "kernels", "kind", "mcells_per_second", "order", "points", "threads"]);
  assert.equal(record.kind, "run");
  assert.equal(record.device, "cpu");
  assert.equal(record.from, "run.json");
  const p = JSON.parse(wasm.importedProfile(JSON.stringify(record)));
  assert.equal(p.id, "measured");
  assert.equal(p.name, "Measured (run.json, 4 threads)");
  assert.deepEqual(p.speed, [record.mcells_per_second, record.mcells_per_second]);
  assert.equal(p.machine, "run.json");
  assert.equal(p.taken, "35.5 Mcell/s at order 8, 4 threads, AVX2 loops; from run.json");
  // It times a run as any profile does.
  const files = new wasm.ModelFiles();
  try {
    const t = JSON.parse(wasm.estimateTime(wasm.plan(tiny, files), JSON.stringify("run"), JSON.stringify(p), false));
    assert.equal(t.profile, "measured");
    assert.deepEqual(t.speed, p.speed);
  } finally {
    files.free();
  }
  // Refused: an older version's file, one cut short, a speed of nothing, a record edited.
  assert.throws(() => wasm.importedSpeed("run.json", fixture("old/run.json")), /^Error: run\.json records no speed: a version of vibe-rations from before/);
  assert.throws(() => wasm.importedSpeed("run.json", fixture("broken/run.json")), /^Error: run\.json isn't JSON/);
  assert.throws(() => wasm.importedSpeed("run.json", fixture("run.json").replace(/"mcells_per_second": [0-9.]+/, '"mcells_per_second": 0')), /records 0 Mcell\/s/);
  assert.throws(() => wasm.importedProfile(JSON.stringify({ ...record, order: 9 })), /is no run's speed/);
  // A 2D run's would time 3D runs several times too long.
  const flat = fixture("run.json").replace(/"points": \[\s*41,\s*41,/, '"points": [41, 1,');
  assert.throws(() => wasm.importedSpeed("run.json", flat), /^Error: run\.json is a 2D run's \(41 × 1 × 31 nodes\)/);
  assert.throws(() => wasm.importedProfile(JSON.stringify({ ...record, points: [41, 1, 31] })), /a 3D run's/);
  assert.throws(() => wasm.importedProfile("{"), /must be JSON/);
});

/// The names in a zip's central directory.
function zipNames(zip) {
  const view = new DataView(zip.buffer, zip.byteOffset, zip.byteLength);
  const end = zip.length - 22;
  assert.equal(view.getUint32(end, true), 0x06054b50);
  const names = [];
  let at = view.getUint32(end + 16, true);
  for (let i = 0; i < view.getUint16(end + 10, true); i++) {
    assert.equal(view.getUint32(at, true), 0x02014b50);
    const n = view.getUint16(at + 28, true);
    names.push(new TextDecoder().decode(zip.subarray(at + 46, at + 46 + n)));
    at += 46 + n + view.getUint16(at + 30, true) + view.getUint16(at + 32, true);
  }
  return names;
}

test("bundle is a zip of the configuration, its model files, run.sh and a README, in pieces the page joins", () => {
  const text = example("marmousi2-2d.toml");
  const names = wasm.Simulator.modelFiles(text);
  const s = JSON.parse(wasm.readSettings(text));
  const [nx, , nz] = s.grid.points;
  const files = new wasm.ModelFiles();
  try {
    const given = new Map(names.map((name, i) => [name, npy([nz, nx], new Array(nz * nx).fill([2000, 800, 2100][i]))]));
    for (const [name, bytes] of given) files.add(name, bytes);
    const input = { mode: "run", target: { kind: "ssh", host: "me@box", gpu: true }, profile: "gpu" };
    const made = wasm.bundle("marmousi2-2d.toml", text, files, JSON.stringify(input));
    const written = made.takeBytes();
    const layout = JSON.parse(made.layout);
    made.free();
    // The model files are the page's to put in place: none of their bytes were written.
    assert.deepEqual(layout.filter((p) => p.file).map((p) => p.file), names);
    assert.ok(written.length < 64 * 1024, `${written.length} bytes`);
    const pieces = layout.map((p) => (p.file ? given.get(p.file) : written.subarray(p.from, p.to)));
    const zip = new Uint8Array(pieces.reduce((n, p) => n + p.length, 0));
    pieces.reduce((at, p) => (zip.set(p, at), at + p.length), 0);
    assert.deepEqual([...zip.subarray(0, 4)], [0x50, 0x4b, 3, 4]);
    assert.deepEqual(zipNames(zip), [
      "marmousi2-2d/marmousi2-2d.toml",
      ...names.map((n) => `marmousi2-2d/${n}`),
      "marmousi2-2d/run.sh",
      "marmousi2-2d/README.md",
    ]);
    const all = new TextDecoder().decode(zip);
    assert.match(all, /set -euo pipefail/);
    assert.match(all, /tmux new -d -s marmousi2-2d '\\''\{ vibe-rations run --gpu --out out\/marmousi2-2d marmousi2-2d.toml; /);
    const fewer = new wasm.ModelFiles();
    try {
      assert.throws(() => wasm.bundle("a.toml", text, fewer, "{}"), new RegExp(`${names[0]} wasn't given`));
    } finally {
      fewer.free();
    }
  } finally {
    files.free();
  }
});

test("plan reads the model files the page holds, and names one it lacks", () => {
  const text = example("marmousi2-2d.toml");
  const names = wasm.Simulator.modelFiles(text);
  assert.equal(names.length, 3);
  // Sections (nz, nx) of the grid's size: vp, vs, rho.
  const s = JSON.parse(wasm.readSettings(text));
  const [nx, , nz] = s.grid.points;
  const section = (base) => npy([nz, nx], Array.from({ length: nz * nx }, (_, i) => base + (i % 11)));
  const given = [section(2000), section(800), section(2100)];
  const files = new wasm.ModelFiles();
  try {
    names.forEach((name, i) => files.add(name, given[i]));
    const p = JSON.parse(wasm.plan(text, files));
    assert.equal(p.vp_max, 2010);
    assert.equal(p.slowest_wave, 800);
  } finally {
    files.free();
  }
  const fewer = new wasm.ModelFiles();
  try {
    fewer.add(names[1], given[1]);
    fewer.add(names[2], given[2]);
    assert.throws(() => wasm.plan(text, fewer), new RegExp(`${names[0]} wasn't given`));
  } finally {
    fewer.free();
  }
  // A header that claims to be longer than its file is said to be cut short. A version 2
  // header says its length in four bytes, and that length added to where the header starts
  // wrapped round in the page's 32 bits, so the plan read past the file's end and stopped
  // the solver.
  const cut = new wasm.ModelFiles();
  try {
    const claiming = new Uint8Array(112).fill(0x20);
    claiming.set([0x93, ...new TextEncoder().encode("NUMPY"), 2, 0, 0xff, 0xff, 0xff, 0xff]);
    cut.add(names[0], claiming);
    cut.add(names[1], given[1]);
    cut.add(names[2], given[2]);
    assert.throws(() => wasm.plan(text, cut), /truncated header/);
  } finally {
    cut.free();
  }
});

test("a Planned run is what a Simulator sets up shows before its first step", () => {
  // A model from files: Marmousi2's 2D grid, sections of speeds that change along x and down.
  const marmousi = example("marmousi2-2d.toml");
  const [nx, , nz] = JSON.parse(wasm.readSettings(marmousi)).grid.points;
  const section = (base, step) => npy([nz, nx], Array.from({ length: nz * nx }, (_, i) => base + step * ((i % nx) + 3 * Math.floor(i / nx))));
  const sections = [section(1500, 2), section(700, 1), section(1900, 0.5)];
  const cases = [
    ["explosion-2d", example("explosion-2d.toml"), []],
    ["tiny", tiny, []],
    ["marmousi2-2d", marmousi, wasm.Simulator.modelFiles(marmousi).map((name, i) => [name, sections[i]])],
  ];
  for (const [name, text, pairs] of cases) {
    const files = new wasm.ModelFiles();
    for (const [n, bytes] of pairs) files.add(n, bytes);
    const planned = new wasm.Planned(text, files);
    const sim = new wasm.Simulator(text, files);
    try {
      const ours = JSON.parse(planned.info());
      const theirs = JSON.parse(sim.info());
      // The memory a set-up records is the plan's run's; the Simulator's is this browser's,
      // and only a set-up knows its kernels.
      assert.equal(ours.memory_bytes, JSON.parse(planned.plan()).memory.run.peak, name);
      assert.equal(ours.memory_bytes, JSON.parse(wasm.plan(text, files)).memory.run.peak, name);
      for (const info of [ours, theirs]) {
        delete info.memory_bytes;
        delete info.memory;
      }
      assert.equal(typeof theirs.kernels, "string");
      delete theirs.kernels;
      assert.deepEqual(ours, theirs, name);
      const [px, py, pz] = ours.points;
      for (const [plane, n] of [["xy", pz], ["xz", py], ["yz", px]]) {
        for (const index of [0, n >> 1, n - 1]) {
          const values = planned.underlay(files, plane, index);
          const underlay = sim.underlay(plane, index);
          try {
            const w = underlay.width * underlay.height;
            assert.ok(values instanceof Float32Array && values.length === 4 * w, `${name} ${plane}`);
            ["shade", "vp", "vs", "rho"].forEach((part, i) => {
              assert.deepEqual(values.subarray(i * w, (i + 1) * w), underlay[part](), `${name}: ${part} under ${plane} ${index}`);
            });
          } finally {
            underlay.free();
          }
        }
      }
      for (const component of ours.components) assert.deepEqual(planned.tracesNpy(), sim.tracesNpy(component), `${name} ${component}`);
    } finally {
      sim.free();
      planned.free();
      files.free();
    }
  }
});

test("a Planned run reads only the files it was planned from, and leaves to the server what only it can say", () => {
  const files = new wasm.ModelFiles();
  const text = example("marmousi2-2d.toml");
  const [nx, , nz] = JSON.parse(wasm.readSettings(text)).grid.points;
  const names = wasm.Simulator.modelFiles(text);
  [2000, 800, 2100].forEach((v, i) => files.add(names[i], npy([nz, nx], new Array(nz * nx).fill(v))));
  const planned = new wasm.Planned(text, files);
  const again = new wasm.ModelFiles();
  try {
    assert.equal(planned.underlay(files, "xz", 0).length, 4 * nx * nz);
    files.add("more.npy", npy([1], [1]));
    assert.throws(() => planned.underlay(files, "xz", 0), /these aren't the model files the run was planned from/);
    assert.throws(() => planned.underlay(again, "xz", 0), /these aren't the model files the run was planned from/);
  } finally {
    planned.free();
    files.free();
    again.free();
  }
  // Layers whose speeds alone are unphysical, under a sphere that may hide them.
  const hidden = explosion.replace(/(\[\[model\.layer\]\][^[]*)/, "$1[[model.layer]]\ntop = 300.0\nvp = 3000.0\nvs = 3000.0\nrho = 2400.0\n[[model.sphere]]\ncenter = [600.0, 600.0, 300.0]\nradius = 50.0\nvp = 3000.0\nvs = 1500.0\nrho = 2400.0\n");
  assert.notEqual(hidden, explosion);
  const none = new wasm.ModelFiles();
  try {
    assert.throws(() => new wasm.Planned(hidden, none), /^Error: the server decides: unphysical model at node/);
  } finally {
    none.free();
  }
});

// The command line, natively, 64 bits wide: what the browser's 32-bit WebAssembly must count
// as it does. Built by `cargo build --release`; the test skips without it.
const bin = new URL("../../target/release/vibe-rations", import.meta.url);

test(
  "the browser counts an inversion's memory as the command line does",
  { skip: !existsSync(bin) && "no target/release/vibe-rations (cargo build --release)" },
  () => {
    // A gradient run's segments were chosen by sums of bytes in 32 bits, which wrapped round:
    // the explosion's inversion read 4.51 GiB (and set up as much) where it needs 0.78.
    const dir = mkdtempSync(join(tmpdir(), "vibe-rations-wasm-"));
    try {
      for (const name of ["explosion.toml", "layered.toml"]) {
        const text = example(name);
        const { start } = JSON.parse(wasm.synthetic(text, wasm.defaultTruth(text), "observed"));
        const path = join(dir, name);
        writeFileSync(path, start);
        const native = JSON.parse(execFileSync(bin.pathname, ["plan", "--json", path], { encoding: "utf8" }));
        const browser = JSON.parse(wasm.Inverter.estimateMemory(start));
        // The browser's adds its pictures of the models, and holds indices in 4 bytes, not 8.
        const indices = ["the band's index runs", "the free nodes' indices"];
        const counted = browser.parts
          .filter((p) => !p.what.startsWith("pictures"))
          .map((p) => (indices.includes(p.what) ? { ...p, bytes: 2 * p.bytes } : p));
        assert.deepEqual(counted, native.memory.invert.reconstruct.parts, name);
      }
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  },
);
