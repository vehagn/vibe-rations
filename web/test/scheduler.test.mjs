// The worker's scheduling (web/www/scheduler.js) in Node, with fake simulations and inversions
// that behave as the WebAssembly's do where it matters: a freed one throws when used, and
// stepping is synchronous. The page's messages come faster than the loops yield; these check
// that no more than one loop runs, that nothing touches a freed simulation, and that pictures
// asked for while nothing runs are drawn once.

import assert from "node:assert/strict";
import { test } from "node:test";
import { FRAME_MS, PACE_MS, Scheduler, VOLUME_BLOCKS } from "../www/scheduler.js";

/// Like a wasm-bindgen object: any use after free() throws.
class Freeable {
  constructor(log) {
    this.log = log;
    this.freed = false;
  }
  check(what) {
    if (this.freed) throw new Error(`null pointer passed to rust (${what} after free)`);
    this.log.push(what);
  }
  free() {
    this.check("free");
    this.freed = true;
  }
}

class FakeFrame extends Freeable {
  constructor(log) {
    super(log);
    this.width = 4;
    this.height = 3;
    this.clip = 1;
    this.low = -1;
  }
}

/// A section's values, the model under it, a gather's traces: what a run's frame carries.
class FakeValues extends Freeable {
  constructor(log, clip = 1) {
    super(log);
    this.width = 4;
    this.height = 3;
    this.clip = clip;
  }
  take_values() {
    this.check("take_values");
    return new Float32Array(12);
  }
}

class FakeUnderlay extends Freeable {
  constructor(log) {
    super(log);
    this.width = 4;
    this.height = 3;
  }
  shade() {
    return new Float32Array(12).fill(1);
  }
  vp() {
    return new Float32Array(12).fill(2000);
  }
  vs() {
    return new Float32Array(12).fill(1000);
  }
  rho() {
    return new Float32Array(12).fill(2200);
  }
}

/// |v| in blocks: 5 × 4 × 3 of them.
class FakeVolume extends Freeable {
  constructor(log, blocks) {
    super(log);
    Object.assign(this, { width: 5, height: 4, depth: 3, stride: 2, max: 4, clip: 3, blocks });
  }
  take_values() {
    this.check("take_values");
    return new Uint8Array(60).fill(7);
  }
}

class FakeTraces extends Freeable {
  constructor(log) {
    super(log);
    this.receivers = 2;
    this.samples = 5;
    this.recorded = 3;
  }
  take_values() {
    this.check("take_values");
    return new Float32Array(10);
  }
}

/// Fake WebAssembly classes sharing one log of what was called, in order.
function fakes({ steps = 1e9 } = {}) {
  const log = [];
  class Simulator extends Freeable {
    static modelFiles() {
      return [];
    }
    static estimateMemory() {
      return JSON.stringify({ peak: 1, parts: [] });
    }
    constructor(toml) {
      super(log);
      if (toml.includes("bad")) throw new Error("the configuration has a problem");
      this.name = toml;
      this.at = 0;
      this.cells = 1000;
      Simulator.made.push(this);
    }
    get step() {
      this.check("step");
      return this.at;
    }
    get totalSteps() {
      this.check("totalSteps");
      return steps;
    }
    get time() {
      return this.at * 1e-3;
    }
    info() {
      this.check("info");
      return JSON.stringify({ steps });
    }
    advance(n) {
      this.check(`advance ${this.name}`);
      const taken = Math.min(n, steps - this.at);
      this.at += taken;
      return taken;
    }
    get peak() {
      this.check("peak");
      return 1;
    }
    // Logged as "section": what the page shows of the run. Each plane its own clip, as the
    // solver's are, so that a 3D view's shared one can be told from them.
    sectionValues(field, plane) {
      this.check("section");
      return new FakeValues(log, { xz: 1, yz: 2, xy: 0.5 }[plane] ?? 1);
    }
    underlay() {
      this.check("underlay");
      return new FakeUnderlay(log);
    }
    volume(blocks) {
      this.check("volume");
      this.volumeBlocks = blocks;
      return new FakeVolume(log, blocks);
    }
    traces() {
      this.check("gather");
      return new FakeTraces(log);
    }
  }
  Simulator.made = [];
  class Inverter extends Freeable {
    static estimateMemory() {
      return JSON.stringify({ peak: 1, parts: [] });
    }
    constructor(start) {
      super(log);
      this.name = start;
      this.units = 0;
      Inverter.made.push(this);
    }
    advance() {
      this.check(`invert ${this.name}`);
      this.units += 1;
      return this.units < 1000;
    }
    status() {
      this.check("status");
      return JSON.stringify({ stage: "iterating", done: this.units });
    }
    picture() {
      this.check("picture");
      return new FakeFrame(log);
    }
  }
  Inverter.made = [];
  return { log, Simulator, Inverter };
}

/// A scheduler on fakes whose ticks wait until the test releases them, so a test decides when
/// the loops move on; `waiting()` is how many loops (or redraws) are waiting on a tick.
function harness(options = {}) {
  const { log, Simulator, Inverter } = fakes(options);
  const sent = [];
  let ticks = [];
  const pictures = [];
  const scheduler = new Scheduler({
    Simulator,
    Inverter,
    files: options.files ?? (async () => ({ free() {} })),
    picture: (frame) => {
      frame.check("take_rgba");
      const p = options.holdPictures ? new Promise((resolve) => pictures.push(resolve)) : Promise.resolve();
      return p.then(() => ({ width: frame.width, height: frame.height, bitmap: { close() {} } }));
    },
    send: (message) => sent.push(message),
    tick: () => new Promise((resolve) => ticks.push(resolve)),
    now: options.now ?? (() => 0),
    sleep: options.sleep,
  });
  return {
    scheduler,
    log,
    sent,
    Simulator,
    Inverter,
    handle: (type, rest = {}) => scheduler.handle({ type, ...rest }),
    waiting: () => ticks.length,
    /// Lets every loop waiting on a tick take its next turn.
    release: async () => {
      const waiting = ticks;
      ticks = [];
      for (const resolve of waiting) resolve();
      await settle();
    },
    /// Lets the pictures in progress finish.
    finishPictures: async () => {
      for (const resolve of pictures.splice(0)) resolve();
      await settle();
    },
  };
}

/// Runs every promise callback that can run now.
const settle = () => new Promise((resolve) => setImmediate(resolve));

/// Collects unhandled rejections while `body` runs.
async function rejections(body) {
  const seen = [];
  const record = (e) => seen.push(e);
  process.on("unhandledRejection", record);
  try {
    await body();
    await settle();
  } finally {
    process.off("unhandledRejection", record);
  }
  return seen;
}

const errors = (sent) => sent.filter((m) => m.type === "error");
const lastState = (sent) => sent.filter((m) => m.type === "state").at(-1);

test("ten fast pause-and-run pairs leave one run loop", async () => {
  const h = harness();
  await h.handle("load", { toml: "a" });
  h.handle("run");
  for (let i = 0; i < 10; i++) {
    h.handle("pause");
    h.handle("run");
  }
  await settle();
  // Each loop that is alive waits on a tick after its chunk and picture.
  for (let round = 0; round < 3; round++) await h.release();
  assert.equal(h.waiting(), 1, "loops alive");
  // And each turn steps the simulation once.
  const before = h.log.filter((c) => c.startsWith("advance")).length;
  await h.release();
  assert.equal(h.log.filter((c) => c.startsWith("advance")).length - before, 1);
  assert.deepEqual(errors(h.sent), []);
  // A pause stops it.
  await h.handle("pause");
  await h.release();
  assert.equal(h.waiting(), 0);
  assert.equal(h.sent.at(-1).type, "state");
  assert.equal(h.sent.at(-1).running, false);
});

test("a load while a picture is being made touches nothing it freed", async () => {
  const h = harness({ holdPictures: true });
  const seen = await rejections(async () => {
    await h.handle("load", { toml: "a" });
    await h.handle("view", { view: { gather: "vz" } });
    h.handle("run");
    await settle();
    // The loop has stepped and is waiting for its pictures; a new configuration comes in.
    assert.ok(h.log.includes("advance a"));
    await h.handle("load", { toml: "b" });
    await h.finishPictures();
    for (let round = 0; round < 3; round++) await h.release();
  });
  assert.deepEqual(seen, []);
  assert.deepEqual(errors(h.sent), []);
  const [a, b] = h.Simulator.made;
  assert.ok(a.freed);
  assert.ok(!b.freed);
  // Nothing was asked of the first simulation after it was freed, nor stepped the second.
  assert.equal(h.log.indexOf("advance b"), -1);
  // No picture of the freed run reached the page after the second was set up.
  const loaded = h.sent.flatMap((m, i) => (m.type === "loaded" ? [i] : []));
  assert.equal(loaded.length, 2);
  assert.deepEqual(h.sent.slice(loaded[1]).filter((m) => m.type === "frame"), []);
  assert.equal(h.waiting(), 0, "no loop left");
});

test("a load during a run stops it, and the new run starts from its first step", async () => {
  const h = harness();
  await h.handle("load", { toml: "a" });
  h.handle("run");
  await settle();
  await h.release();
  await h.handle("load", { toml: "b" });
  await h.release();
  assert.equal(h.waiting(), 0);
  h.handle("run");
  await settle();
  for (let round = 0; round < 3; round++) await h.release();
  assert.equal(h.waiting(), 1);
  assert.ok(!h.log.slice(h.log.indexOf("advance b")).includes("advance a"));
});

test("a stale inversion loop stops: one loop after invert, stop and resume in quick succession", async () => {
  const h = harness();
  const seen = await rejections(async () => {
    h.handle("invert", { start: "first", truth: "t" });
    await settle();
    h.handle("invert", { start: "second", truth: "t" });
    h.handle("stopInversion");
    h.handle("resumeInversion");
    await settle();
    for (let round = 0; round < 3; round++) await h.release();
  });
  assert.deepEqual(seen, []);
  assert.deepEqual(errors(h.sent), []);
  assert.equal(h.waiting(), 1, "inversion loops alive");
  const [first, second] = h.Inverter.made;
  assert.ok(first.freed);
  const units = second.units;
  await h.release();
  assert.equal(second.units, units + 1, "one unit per turn");
});

test("running stops an inversion, and inverting pauses a run", async () => {
  const h = harness();
  await h.handle("load", { toml: "a" });
  h.handle("invert", { start: "s", truth: "t" });
  await settle();
  h.handle("run");
  await settle();
  for (let round = 0; round < 3; round++) await h.release();
  assert.equal(h.waiting(), 1);
  const inv = h.Inverter.made[0];
  const units = inv.units;
  await h.release();
  assert.equal(inv.units, units, "the inversion stepped while the run did");
  h.handle("resumeInversion");
  await settle();
  for (let round = 0; round < 3; round++) await h.release();
  assert.equal(h.waiting(), 1);
  const steps = h.Simulator.made[0].at;
  await h.release();
  assert.equal(h.Simulator.made[0].at, steps, "the run stepped while the inversion did");
  assert.ok(inv.units > units);
});

test("a load drops the inversion and says so", async () => {
  const h = harness();
  h.handle("invert", { start: "s", truth: "t" });
  await settle();
  await h.handle("load", { toml: "a" });
  await h.release();
  assert.equal(h.waiting(), 0);
  assert.ok(h.Inverter.made[0].freed);
  assert.ok(h.sent.some((m) => m.type === "inversion" && m.cleared && !m.running));
});

test("pictures asked for while nothing runs are drawn once, with the latest view", async () => {
  const h = harness({ holdPictures: true });
  await h.handle("load", { toml: "a" });
  for (let i = 0; i < 20; i++) await h.handle("view", { view: { index: i } });
  await h.release();
  // One picture in progress, of the latest view by then.
  assert.equal(h.log.filter((c) => c === "section").length, 1);
  for (let i = 20; i < 40; i++) await h.handle("view", { view: { index: i } });
  await h.finishPictures();
  await h.release();
  await h.finishPictures();
  await h.release();
  // Then one more, for the views that came in meanwhile.
  assert.equal(h.log.filter((c) => c === "section").length, 2);
  assert.equal(h.sent.filter((m) => m.type === "frame").length, 2);
  // Each says the view it was drawn in, for the page's replay.
  assert.deepEqual(h.sent.filter((m) => m.type === "frame").map((m) => m.view.index), [19, 39]);
  assert.equal(h.waiting(), 0);
});

test("a run to its end says it's done; running it again does nothing", async () => {
  const h = harness({ steps: 3 });
  await h.handle("load", { toml: "a" });
  h.handle("run");
  await settle();
  for (let round = 0; round < 5; round++) await h.release();
  assert.deepEqual(h.sent.at(-1), { type: "state", running: false, done: true });
  await h.handle("run", { id: 7 });
  assert.deepEqual(h.sent.at(-1), { type: "state", running: false, done: true, id: 7 });
  assert.equal(h.waiting(), 0);
});

test("a run asked to pause at a step pauses there, whatever its chunks, and runs on from there", async () => {
  const h = harness({ steps: 100 });
  await h.handle("load", { toml: "a" });
  const sim = h.Simulator.made[0];
  // Chunks of 30 steps (not watched, so not paced) would pass step 37 by 23.
  await h.handle("live", { on: false });
  h.scheduler.chunk = 30;
  const advance = sim.advance.bind(sim);
  sim.advance = (n) => advance(Math.min(n, 30));
  await h.handle("run", { id: 1, until: 37 });
  assert.deepEqual(lastState(h.sent), { type: "state", running: true, id: 1 });
  for (let round = 0; round < 5; round++) await h.release();
  assert.equal(sim.at, 37);
  assert.deepEqual(lastState(h.sent), { type: "state", running: false });
  assert.equal(h.sent.filter((m) => m.type === "frame").at(-1).step, 37);
  assert.equal(h.waiting(), 0);
  // At the step already: nothing runs.
  await h.handle("run", { id: 2, until: 37 });
  assert.deepEqual(lastState(h.sent), { type: "state", running: false, id: 2 });
  assert.equal(h.waiting(), 0);
  // Run on without it: to the end.
  await h.handle("run", { id: 3 });
  for (let round = 0; round < 10; round++) await h.release();
  assert.equal(sim.at, 100);
  assert.deepEqual(lastState(h.sent), { type: "state", running: false, done: true });
  assert.deepEqual(errors(h.sent), []);
});

test("a fatal error says so and drops the simulation", async () => {
  const h = harness();
  await h.handle("load", { toml: "a" });
  const sim = h.Simulator.made[0];
  sim.advance = () => {
    throw new WebAssembly.RuntimeError("unreachable");
  };
  h.handle("run");
  await settle();
  const [error] = errors(h.sent);
  assert.deepEqual(error, { type: "error", during: "run", message: "unreachable", fatal: true });
  assert.equal(h.scheduler.sim, null);
  assert.equal(h.sent.filter((m) => m.type === "state").at(-1).running, false);
  // A JavaScript error is not fatal.
  await h.handle("load", { toml: "bad" });
  assert.equal(errors(h.sent).at(-1).fatal, false);
  assert.equal(errors(h.sent).at(-1).during, "load");
});

test("a trap while setting up or estimating is fatal, though the model files then can't be freed", async () => {
  // As wasm-bindgen's: a call that traps never gives back its borrow of the files, and
  // freeing them afterwards throws an error of its own.
  let borrowed = false;
  const files = async () => ({
    free() {
      if (borrowed) throw new Error("attempted to take ownership of Rust value while it was borrowed");
    },
  });
  const h = harness({ files });
  h.Simulator.estimateMemory = () => {
    borrowed = true;
    throw new WebAssembly.RuntimeError("unreachable");
  };
  await h.handle("estimate", { toml: "a", id: 1 });
  assert.deepEqual(errors(h.sent), [{ type: "error", during: "estimate", message: "unreachable", fatal: true }]);
  const Simulator = h.scheduler.Simulator;
  h.scheduler.Simulator = function () {
    borrowed = true;
    throw new WebAssembly.RuntimeError("unreachable");
  };
  await h.handle("load", { toml: "huge" });
  assert.deepEqual(errors(h.sent).at(-1), { type: "error", during: "load", message: "unreachable", fatal: true });
  assert.equal(lastState(h.sent).running, false);
  // A configuration's own error still frees them, and isn't fatal.
  borrowed = false;
  h.scheduler.Simulator = Simulator;
  await h.handle("load", { toml: "bad" });
  assert.deepEqual(errors(h.sent).at(-1), { type: "error", during: "load", message: "the configuration has a problem", fatal: false });
});

test("a picture that fails pauses the run and says why", async () => {
  const h = harness();
  await h.handle("load", { toml: "a" });
  h.Simulator.made[0].sectionValues = () => {
    throw new Error("no such plane");
  };
  h.handle("run");
  await settle();
  assert.deepEqual(errors(h.sent), [{ type: "error", during: "view", message: "no such plane", fatal: false }]);
  assert.equal(h.sent.filter((m) => m.type === "state").at(-1).running, false);
  assert.equal(h.waiting(), 0);
});

test("the answer to a run or a pause carries the request's id", async () => {
  const h = harness();
  await h.handle("load", { toml: "a" });
  await h.handle("run", { id: 1 });
  assert.deepEqual(lastState(h.sent), { type: "state", running: true, id: 1 });
  await h.handle("run", { id: 2 });
  assert.deepEqual(lastState(h.sent), { type: "state", running: true, id: 2 });
  await h.handle("pause", { id: 3 });
  assert.deepEqual(lastState(h.sent), { type: "state", running: false, id: 3 });
  await h.handle("pause", { id: 4 });
  assert.deepEqual(lastState(h.sent), { type: "state", running: false, id: 4 });
});

test("the speed counts the time pictures take and not pauses, so the time left is honest", async () => {
  // A clock that only steps and pictures move: 10 ms a step, 40 ms a section.
  let clock = 0;
  const h = harness({ now: () => clock });
  await h.handle("load", { toml: "a" });
  const sim = h.Simulator.made[0];
  const [advance, section] = [sim.advance.bind(sim), sim.sectionValues.bind(sim)];
  const starts = [];
  sim.advance = (n) => {
    starts.push(clock);
    clock += 10 * n;
    return advance(n);
  };
  sim.sectionValues = (...view) => {
    clock += 40;
    return section(...view);
  };
  const frames = () => h.sent.filter((m) => m.type === "frame");
  h.handle("run");
  await settle();
  for (let round = 0; round < 10; round++) await h.release();
  // Each frame's speed is the steps of the chunks before it over all the time they took.
  const [before, last] = frames().slice(-2);
  const expected = (sim.cells * before.step) / (starts.at(-1) * 1e3);
  assert.ok(Math.abs(last.speed - expected) < 1e-12 * expected, `${last.speed} against ${expected}`);
  // Stepping alone would be 0.1 Mcells/s; a picture after each chunk of five steps makes it 5/9 of that.
  assert.ok(last.speed < 0.06, `speed ${last.speed}`);
  // A pause isn't part of the pace.
  await h.handle("pause");
  await h.release();
  clock += 10_000;
  h.handle("run");
  await settle();
  assert.ok(frames().at(-1).speed > 0.05, `speed ${frames().at(-1).speed} after a pause`);
});

/// Pictures a run plays over at PACE_MS when each takes FRAME_MS.
const PACE_FRAMES = PACE_MS / FRAME_MS;

test("a small run watched is paced: over PACE_MS, a picture every FRAME_MS", async () => {
  const slept = [];
  const steps = 2 * PACE_FRAMES;
  const h = harness({ steps, sleep: async (ms) => slept.push(ms) });
  await h.handle("load", { toml: "a" });
  h.handle("run");
  await settle();
  const [sim] = h.Simulator.made;
  let before = sim.at;
  for (let round = 0; round < 10; round++) {
    await h.release();
    assert.ok(sim.at - before <= 2, `${sim.at - before} steps in a picture`);
    before = sim.at;
  }
  const frames = h.sent.filter((m) => m.type === "frame");
  // The chunks would have grown past two steps: the pace held them, and says so.
  assert.ok(frames.at(-1).paced);
  // Each paced picture waits out the rest of its FRAME_MS (no time passes on this clock).
  assert.ok(slept.length >= 8, `slept ${slept.length} times`);
  assert.ok(slept.every((ms) => ms === FRAME_MS));
  await h.handle("pause");
  await h.release();
});

/// A run of `steps` on a clock that `ms` a step and `picture` ms a picture move (a number, or
/// a function of the picture's index), sleeps included, released until it is done: its
/// frames, sleeps and the time it took.
async function timedRun({ steps, ms, picture }) {
  let clock = 0;
  const slept = [];
  const h = harness({
    steps,
    now: () => clock,
    sleep: async (wait) => {
      slept.push(wait);
      clock += wait;
    },
  });
  await h.handle("load", { toml: "a" });
  const [sim] = h.Simulator.made;
  const { advance, sectionValues: section } = sim;
  sim.advance = (n) => {
    const taken = advance.call(sim, n);
    clock += ms * taken;
    return taken;
  };
  let pictures = 0;
  sim.sectionValues = (...view) => {
    clock += typeof picture === "function" ? picture(pictures++) : picture;
    return section.apply(sim, view);
  };
  h.handle("run");
  await settle();
  const done = () => h.sent.some((m) => m.type === "state" && m.done);
  for (let round = 0; round < 5000 && !done(); round++) await h.release();
  assert.ok(done(), `${sim.at} of ${steps} steps`);
  return { frames: h.sent.filter((m) => m.type === "frame"), slept, took: clock };
}

test("pictures slower than FRAME_MS don't slow a paced run further: it still takes PACE_MS", async () => {
  // 1 s of stepping and pictures of 40 ms: at a fixed number of pictures, 480 of them, it
  // took 17 s.
  const { frames, slept, took } = await timedRun({ steps: 2000, ms: 0.5, picture: 40 });
  // Within the rounding of whole steps to a picture (twelve here).
  assert.ok(Math.abs(took - PACE_MS) < 0.05 * PACE_MS, `took ${took} ms`);
  assert.ok(frames.slice(5).every((f) => f.paced), "not paced");
  assert.deepEqual(slept, [], "slept though each picture took longer than FRAME_MS");
});

test("a run that takes longer than PACE_MS by itself isn't paced", async () => {
  // 10 s of stepping in chunks of 50 ms, 40 ms a picture: 18 s, paced or not.
  const { frames, slept, took } = await timedRun({ steps: 20_000, ms: 0.5, picture: 40 });
  assert.ok(frames.every((f) => !f.paced), `paced at step ${frames.find((f) => f.paced)?.step}`);
  assert.deepEqual(slept, []);
  assert.ok(took < 18_500, `took ${took} ms`);
});

test("a run about as long as the pace by itself doesn't say it is paced for an odd picture", async () => {
  // 6 s of stepping in chunks of 50 ms, 25 ms a picture, but every seventh in 10: about 9 s by
  // itself, and the quick pictures' chunks come in under the pace, one at a time. The speed
  // line flashed "paced to watch" for each of them.
  const { frames, took } = await timedRun({ steps: 10_000, ms: 0.6, picture: (i) => (i % 7 === 3 ? 10 : 25) });
  assert.ok(took > PACE_MS, `took ${took} ms`);
  const flashes = frames.filter((f, i) => f.paced && !frames[i - 1]?.paced && !frames[i + 1]?.paced);
  assert.deepEqual(flashes.map((f) => f.step), [], "paced for one picture");
  // Past its first pictures, while the chunks find their size, it isn't paced at all.
  const later = frames.slice(10);
  assert.ok(later.every((f) => !f.paced), `paced at step ${later.find((f) => f.paced)?.step}`);
});

test("a run not watched (live pictures off) isn't paced", async () => {
  const slept = [];
  const h = harness({ steps: 2 * PACE_FRAMES, sleep: async (ms) => slept.push(ms) });
  await h.handle("load", { toml: "a" });
  await h.handle("live", { on: false });
  h.handle("run");
  await settle();
  for (let round = 0; round < 3; round++) await h.release();
  const [sim] = h.Simulator.made;
  assert.ok(sim.at > 100, `${sim.at} steps in four chunks`);
  assert.deepEqual(slept, []);
  assert.ok(!h.sent.filter((m) => m.type === "frame").at(-1).paced);
});

test("a picture asked for before a set-up isn't drawn of the run set up after it", async () => {
  // The page's view of the run before (a plane through x = 600 m, index 50) arrives, then a
  // configuration whose grid is smaller; the redraw waiting for its tick must not draw the new
  // run in the old view (it would be off its grid), but wait for the view the page sends once
  // the new run is set up.
  const h = harness();
  await h.handle("load", { toml: "a" });
  await h.handle("view", { view: { plane: "yz", index: 50 } });
  assert.equal(h.waiting(), 1, "the redraw waits on a tick");
  await h.handle("load", { toml: "b" });
  await h.release();
  const [, b] = h.Simulator.made;
  assert.ok(!b.freed);
  assert.equal(h.log.slice(h.log.lastIndexOf("info")).filter((c) => c === "section").length, 0, "b drawn in a's view");
  assert.deepEqual(errors(h.sent), []);
  // The page's view for b, once b is set up, is drawn.
  await h.handle("view", { view: { plane: "xz", index: 16 } });
  await h.release();
  const frames = h.sent.filter((m) => m.type === "frame");
  assert.deepEqual(frames.at(-1).view.index, 16);
  assert.equal(frames.filter((f) => f.view.index === 50).length, 0);
});

test("the model under a section goes once per plane and position, and again for a new run", async () => {
  const h = harness();
  await h.handle("load", { toml: "a" });
  const frames = () => h.sent.filter((m) => m.type === "frame");
  const draw = async (view) => {
    await h.handle("view", { view });
    await h.release();
    return frames().at(-1);
  };
  const keys = (f) => f.underlays.map((u) => u.key);
  let f = await draw({ plane: "xz", index: 3, gather: "vz" });
  assert.deepEqual(keys(f), ["xz 3"]);
  const [u] = f.underlays;
  assert.deepEqual([u.width, u.height, u.shade.length], [4, 3, 12]);
  // The model itself under it, each parameter, for the model view.
  assert.deepEqual([u.vp[0], u.vs[0], u.rho[0], u.rho.length], [2000, 1000, 2200, 12]);
  // The values themselves, and the gather's traces, with what they are of.
  assert.deepEqual([f.section.width, f.section.height, f.section.values.length, f.clip], [4, 3, 12, 1]);
  assert.equal(f.slices, null);
  assert.deepEqual(f.view, { field: "vz", plane: "xz", index: 3, at: [0, 0, 0], show: "slices", gather: "vz" });
  assert.deepEqual([f.gather.component, f.gather.receivers, f.gather.samples, f.gather.recorded], ["vz", 2, 5, 3]);
  f = await draw({ field: "p" });
  assert.deepEqual(keys(f), [], "the same plane's model sent again");
  f = await draw({ index: 4 });
  assert.deepEqual(keys(f), ["xz 4"]);
  // Gain and colours, and the 3D view's camera, are the page's: a view carries only what the
  // values are of.
  f = await draw({ gain: 8, map: "dark", gatherRows: 100, camera: { azimuth: 10 } });
  assert.deepEqual(Object.keys(f.view).sort(), ["at", "field", "gather", "index", "plane", "show"]);
  await h.handle("load", { toml: "b" });
  f = await draw({ index: 4 });
  assert.deepEqual(keys(f), ["xz 4"], "a new run's model not sent");
  // Nothing of a freed object was used: each was freed once its contents were taken.
  assert.equal(h.log.filter((c) => c === "free").length, h.log.filter((c) => /^(section|underlay|gather)$/.test(c)).length + 1);
  assert.deepEqual(errors(h.sent), []);
});

test("a 3D view's frames carry its three slices on one scale, and each model once", async () => {
  const h = harness();
  await h.handle("load", { toml: "a" });
  const frames = () => h.sent.filter((m) => m.type === "frame");
  const draw = async (view) => {
    await h.handle("view", { view });
    await h.release();
    return frames().at(-1);
  };
  const keys = (f) => f.underlays.map((u) => u.key);
  let f = await draw({ plane: "xz", index: 2 });
  f = await draw({ plane: "3d", at: [1, 2, 3] });
  assert.equal(f.section, null);
  assert.deepEqual(Object.keys(f.slices).sort(), ["clip", "xy", "xz", "yz"]);
  // Each slice keeps its own clip; the scale they share is the largest.
  assert.deepEqual([f.slices.yz.clip, f.slices.xz.clip, f.slices.xy.clip, f.slices.clip, f.clip], [2, 1, 0.5, 2, 2]);
  for (const s of ["yz", "xz", "xy"]) assert.equal(f.slices[s].values.length, 12);
  // The xz slice through y node 2 was the plane on the screen before: its model is there.
  assert.deepEqual(keys(f), ["yz 1", "xy 3"]);
  assert.deepEqual(f.view.at, [1, 2, 3]);
  // One slice moved: its model alone.
  f = await draw({ at: [1, 2, 4] });
  assert.deepEqual(keys(f), ["xy 4"]);
  // Back to a plane the last frame had: one section, and nothing new under it; then another.
  f = await draw({ plane: "yz", index: 1 });
  assert.equal(f.slices, null);
  assert.deepEqual(keys(f), []);
  f = await draw({ plane: "xy", index: 0 });
  assert.deepEqual(keys(f), ["xy 0"]);
  assert.deepEqual(errors(h.sent), []);
});

test("a 3D view's frames carry |v| in the volume when it shows it, with its slices or alone", async () => {
  const h = harness();
  await h.handle("load", { toml: "a" });
  const frames = () => h.sent.filter((m) => m.type === "frame");
  const draw = async (view) => {
    await h.handle("view", { view });
    await h.release();
    return frames().at(-1);
  };
  let f = await draw({ plane: "3d", at: [1, 2, 3] });
  assert.equal(f.volume, null, "slices alone");
  assert.deepEqual(f.view.show, "slices");
  f = await draw({ show: "both" });
  assert.deepEqual([f.volume.width, f.volume.height, f.volume.depth, f.volume.stride, f.volume.max, f.volume.clip], [5, 4, 3, 2, 4, 3]);
  assert.equal(f.volume.values.length, 60);
  assert.deepEqual(Object.keys(f.slices).sort(), ["clip", "xy", "xz", "yz"]);
  assert.equal(f.clip, 2, "the slices' scale");
  // |v| alone: no slices asked for, and the frame's scale is the volume's.
  const before = h.log.filter((c) => c === "section").length;
  f = await draw({ show: "volume" });
  assert.equal(h.log.filter((c) => c === "section").length, before);
  assert.equal(f.slices, null);
  assert.equal(f.section, null);
  assert.deepEqual(f.underlays, []);
  assert.equal(f.clip, 3);
  assert.equal(f.volume.values.length, 60);
  // A plane's view has none, whatever `show` says.
  f = await draw({ plane: "xz", index: 1 });
  assert.equal(f.volume, null);
  assert.ok(f.section);
  // Asked for at the most the worker sends, twice.
  assert.equal(h.log.filter((c) => c === "volume").length, 2);
  assert.equal(h.Simulator.made[0].volumeBlocks, VOLUME_BLOCKS);
  assert.deepEqual(errors(h.sent), []);
});
